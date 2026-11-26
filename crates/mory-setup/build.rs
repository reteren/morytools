//! Packs what the installer window carries (D-091), from three variables that
//! `tools/build-installer.mjs` sets after the NSIS bundle is built:
//!
//! - `MORY_SETUP_PAYLOAD`: the NSIS setup exe the window runs silently;
//! - `MORY_SETUP_UI`: the built page (`vite.setup.config.ts`);
//! - `MORY_SETUP_SIZE`: bytes the install writes, for the progress bar.
//!
//! Without them (`cargo build`, clippy, tests) the crate still builds: an
//! empty payload and a one-line page, so the workspace checks stay whole.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Run as the user (the app installs per user, D-091), sharp on any monitor.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    for var in ["MORY_SETUP_PAYLOAD", "MORY_SETUP_UI", "MORY_SETUP_SIZE"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let mut code = String::new();

    match given("MORY_SETUP_PAYLOAD") {
        Some(path) => {
            let path = absolute(&path);
            println!("cargo:rerun-if-changed={}", path.display());
            writeln!(code, "pub const PAYLOAD: &[u8] = include_bytes!({:?});", path).unwrap();
        }
        None => code.push_str("pub const PAYLOAD: &[u8] = &[];\n"),
    }

    let size: u64 = given("MORY_SETUP_SIZE").and_then(|s| s.parse().ok()).unwrap_or(0);
    writeln!(code, "pub const EXPECTED_SIZE: u64 = {size};").unwrap();

    code.push_str("pub const UI: &[(&str, &[u8])] = &[\n");
    match given("MORY_SETUP_UI") {
        Some(dir) => {
            let dir = absolute(&dir);
            println!("cargo:rerun-if-changed={}", dir.display());
            let mut files = Vec::new();
            walk(&dir, &mut files);
            files.sort();
            for file in files {
                let rel = file.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
                println!("cargo:rerun-if-changed={}", file.display());
                writeln!(code, "    ({rel:?}, include_bytes!({file:?})),").unwrap();
            }
        }
        None => code.push_str(
            "    (\"index.html\", b\"<!doctype html><body style='background:#2b2926;color:#ccc;font:13px Tahoma'>This build of morytools-setup has no page: build it with tools/build-installer.mjs.</body>\"),\n",
        ),
    }
    code.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out.join("bundle.rs"), code).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = tauri_winres::WindowsResource::new();
        res.set_icon("../../src-tauri/icons/icon.ico");
        res.set("FileDescription", "morytools setup");
        res.set("ProductName", "morytools");
        res.set("OriginalFilename", "morytools-setup.exe");
        res.set_manifest(MANIFEST);
        res.compile().expect("Windows resources of the installer");
    }
}

fn given(var: &str) -> Option<String> {
    env::var(var).ok().filter(|v| !v.trim().is_empty())
}

fn absolute(path: &str) -> PathBuf {
    let p = Path::new(path);
    let p = if p.is_absolute() { p.to_path_buf() } else { env::current_dir().unwrap().join(p) };
    assert!(p.exists(), "{} does not exist", p.display());
    p
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}
