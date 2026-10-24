//! Installing, verifying and removing packs (docs/ARCHITECTURE.md, "Пакеты").
//!
//! A pack lands in `packs\<id>\` with a `pack.json` listing every file and
//! its SHA-256. Two kinds of archive install:
//! - a **known upstream release** (e.g. the official Real-ESRGAN-ncnn-vulkan
//!   zip from xinntao), recognised by the SHA-256 of the whole archive and
//!   laid out by a fixed map. This is also what "Download" fetches, while
//!   morytools' own release assets are private;
//! - a **morytools pack zip** that carries its own `pack.json`; every listed
//!   file must match its hash.
//!
//! Extraction goes to a temporary sibling folder that replaces the old pack
//! only once everything checked out, so a failed install never leaves half a
//! pack behind.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::packs::{Packs, REALESRGAN};

pub const MANIFEST: &str = "pack.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackFile {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub files: Vec<PackFile>,
    /// License files inside the pack, relative paths.
    pub licenses: Vec<String>,
    /// Total size of `files` in bytes.
    pub size: u64,
}

/// An upstream archive we know how to install.
pub struct Source {
    pub id: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// Archive entry → path inside the pack, or `None` to skip it.
    pub map: fn(&str) -> Option<String>,
    /// License texts we add, since the upstream zip carries none.
    pub licenses: &'static [(&'static str, &'static str)],
}

fn realesrgan_map(entry: &str) -> Option<String> {
    match entry {
        "realesrgan-ncnn-vulkan.exe" | "vcomp140.dll" => Some(format!("bin/{entry}")),
        e if e.starts_with("models/") && (e.ends_with(".param") || e.ends_with(".bin")) => {
            Some(e.to_string())
        }
        _ => None,
    }
}

pub const SOURCES: &[Source] = &[Source {
    id: REALESRGAN,
    version: "20220424",
    url: "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip",
    sha256: "abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d",
    size: 45_474_481,
    map: realesrgan_map,
    licenses: &[
        ("LICENSE-Real-ESRGAN.txt", include_str!("../licenses/Real-ESRGAN-BSD-3-Clause.txt")),
        ("LICENSE-realesrgan-ncnn-vulkan.txt", include_str!("../licenses/Real-ESRGAN-ncnn-vulkan-MIT.txt")),
    ],
}];

pub fn source(id: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.id == id)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn pack_err(message: impl Into<String>) -> MoryError {
    MoryError::Other(message.into())
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path, ctx: &JobContext) -> MoryResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        ctx.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Only plain relative paths: an archive must not write outside the pack.
fn safe_relative(path: &str) -> MoryResult<PathBuf> {
    let p = Path::new(path);
    if p.components().all(|c| matches!(c, Component::Normal(_))) && !path.is_empty() {
        Ok(p.to_path_buf())
    } else {
        Err(pack_err(format!("unsafe path in pack: {path}")))
    }
}

pub fn read_manifest(packs: &Packs, id: &str) -> Option<Manifest> {
    let text = fs::read_to_string(packs.dir(id).join(MANIFEST)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Installs `archive` (an upstream release or a morytools pack zip).
/// Progress runs from `from` to 1.0 so a download can report before it.
pub fn install_zip(packs: &Packs, archive: &Path, ctx: &JobContext, from: f32) -> MoryResult<Manifest> {
    let digest = sha256_file(archive, ctx)?;
    let known = SOURCES.iter().find(|s| s.sha256 == digest);
    let mut zip =
        zip::ZipArchive::new(File::open(archive)?).map_err(|e| pack_err(format!("not a zip: {e}")))?;
    let embedded: Option<Manifest> = match zip.by_name(MANIFEST) {
        Ok(mut entry) => {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            Some(serde_json::from_str(&text).map_err(|e| pack_err(format!("bad pack.json: {e}")))?)
        }
        Err(_) => None,
    };
    let (id, version) = match (known, &embedded) {
        (Some(s), _) => (s.id.to_string(), s.version.to_string()),
        (None, Some(m)) => (m.id.clone(), m.version.clone()),
        (None, None) => return Err(pack_err("this archive is not a morytools pack nor a known release")),
    };
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(pack_err(format!("bad pack id: {id}")));
    }

    fs::create_dir_all(packs.root())?;
    let staging = packs.root().join(format!(".install-{id}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let result = (|| -> MoryResult<Manifest> {
        let count = zip.len();
        let mut files = Vec::new();
        for i in 0..count {
            ctx.check()?;
            let mut entry = zip.by_index(i).map_err(|e| pack_err(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|e| pack_err(e.to_string()))?.replace('\\', "/");
            let dest = match known {
                Some(s) => match (s.map)(&name) {
                    Some(dest) => dest,
                    None => continue,
                },
                None if name == MANIFEST => continue,
                None => name,
            };
            let rel = safe_relative(&dest)?;
            let path = staging.join(&rel);
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut out = File::create(&path)?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 1 << 20];
            loop {
                ctx.check()?;
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
            files.push(PackFile { path: dest, sha256: hex(&hasher.finalize()) });
            ctx.progress(from + (1.0 - from) * 0.9 * (i + 1) as f32 / count as f32);
        }
        let mut licenses = Vec::new();
        if let Some(s) = known {
            for (name, text) in s.licenses {
                fs::write(staging.join(name), text)?;
                licenses.push(name.to_string());
            }
        }
        if let Some(m) = &embedded {
            // Every file the pack promises must be there, byte for byte.
            for want in &m.files {
                let got = files.iter().find(|f| f.path == want.path);
                if got.map(|f| f.sha256.as_str()) != Some(want.sha256.as_str()) {
                    return Err(pack_err(format!("checksum mismatch: {}", want.path)));
                }
            }
            licenses.extend(m.licenses.iter().cloned());
        }
        if files.is_empty() {
            return Err(pack_err("the archive holds no pack files"));
        }
        let size =
            files.iter().map(|f| fs::metadata(staging.join(&f.path)).map(|m| m.len()).unwrap_or(0)).sum();
        let manifest = Manifest { id: id.clone(), version, files, licenses, size };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    match result {
        Ok(manifest) => {
            let dest = packs.dir(&id);
            if dest.exists() {
                fs::remove_dir_all(&dest)?;
            }
            fs::rename(&staging, &dest)?;
            ctx.progress(1.0);
            tracing::info!("pack {id} {} installed", manifest.version);
            Ok(manifest)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

/// Downloads a known source to `dest` (verifying size and SHA-256 as it
/// goes), reporting progress 0.0–`share`.
pub fn download(source: &Source, dest: &Path, ctx: &JobContext, share: f32) -> MoryResult<()> {
    let net = |e: ureq::Error| MoryError::Other(format!("download failed: {e}"));
    let response = ureq::get(source.url).call().map_err(net)?;
    let mut reader = response.into_body().into_reader();
    let mut out = File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    let result = (|| -> MoryResult<()> {
        loop {
            ctx.check()?;
            let n = reader.read(&mut buf).map_err(|e| MoryError::Other(format!("download failed: {e}")))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            done += n as u64;
            ctx.progress(share * (done as f32 / source.size as f32).min(1.0));
        }
        out.flush()?;
        if hex(&hasher.finalize()) != source.sha256 {
            return Err(pack_err("the download does not match its checksum"));
        }
        Ok(())
    })();
    if result.is_err() {
        drop(out);
        let _ = fs::remove_file(dest);
    }
    result
}

pub fn remove(packs: &Packs, id: &str) -> MoryResult<()> {
    match fs::remove_dir_all(packs.dir(id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, data) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn sha(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn installs_a_pack_zip_and_checks_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path().join("packs"));
        let manifest = Manifest {
            id: "demo".into(),
            version: "1".into(),
            files: vec![PackFile { path: "bin/tool.exe".into(), sha256: sha(b"exe") }],
            licenses: vec!["LICENSE".into()],
            size: 3,
        };
        let good = dir.path().join("good.zip");
        let json = serde_json::to_vec(&manifest).unwrap();
        zip_with(&good, &[("pack.json", &json), ("bin/tool.exe", b"exe"), ("LICENSE", b"MIT")]);
        let installed = install_zip(&packs, &good, &JobContext::detached(), 0.0).unwrap();
        assert_eq!(installed.id, "demo");
        assert!(packs.is_installed("demo"));
        assert_eq!(read_manifest(&packs, "demo").unwrap().files.len(), 2);

        let bad = dir.path().join("bad.zip");
        zip_with(&bad, &[("pack.json", &json), ("bin/tool.exe", b"tampered")]);
        assert!(install_zip(&packs, &bad, &JobContext::detached(), 0.0).is_err());
        // The previous good install survives a failed one.
        assert!(packs.dir("demo").join("bin/tool.exe").is_file());
        remove(&packs, "demo").unwrap();
        assert!(!packs.is_installed("demo"));
    }

    #[test]
    fn rejects_unknown_archives_and_escaping_paths() {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path().join("packs"));
        let plain = dir.path().join("plain.zip");
        zip_with(&plain, &[("readme.txt", b"hi")]);
        assert!(install_zip(&packs, &plain, &JobContext::detached(), 0.0).is_err());
        assert!(safe_relative("../evil.exe").is_err());
        assert!(safe_relative("C:/evil.exe").is_err());
        assert!(safe_relative("models/x.bin").is_ok());
    }

    #[test]
    fn realesrgan_map_keeps_exe_runtime_and_models() {
        assert_eq!(
            realesrgan_map("realesrgan-ncnn-vulkan.exe").as_deref(),
            Some("bin/realesrgan-ncnn-vulkan.exe")
        );
        assert_eq!(realesrgan_map("vcomp140.dll").as_deref(), Some("bin/vcomp140.dll"));
        assert_eq!(
            realesrgan_map("models/realesrgan-x4plus.bin").as_deref(),
            Some("models/realesrgan-x4plus.bin")
        );
        assert_eq!(realesrgan_map("input.jpg"), None);
        assert_eq!(realesrgan_map("vcomp140d.dll"), None);
    }
}
