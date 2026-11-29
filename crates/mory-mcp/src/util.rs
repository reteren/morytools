//! Shared plumbing: argument access, output paths, replies, errors.

use std::fmt;
use std::path::{Path, PathBuf};

use mory_core::naming::{render_template, NameParts, DEFAULT_TEMPLATE};
use mory_core::MoryError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// What a tool call failed with.
#[derive(Debug)]
pub enum ToolError {
    Unknown,
    Bad(String),
    Mory(MoryError),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolError::Unknown => write!(f, "unknown tool"),
            ToolError::Bad(m) => write!(f, "error [invalidParams]: {m}"),
            ToolError::Mory(e) => {
                write!(f, "error [{}]: {e}", e.code())?;
                if let MoryError::PackMissing(id) = e {
                    write!(
                        f,
                        "\nInstall it with the `packs` tool (action \"download\", id \"{}\") or in the morytools app (Settings → Packs).",
                        pack_for(id)
                    )?;
                }
                Ok(())
            }
        }
    }
}

/// Some errors name an inner piece (a model id); the pack to install.
fn pack_for(id: &str) -> &str {
    if id.starts_with("birefnet") {
        mory_sidecar::packs::BIREFNET
    } else {
        id
    }
}

impl From<MoryError> for ToolError {
    fn from(e: MoryError) -> Self {
        ToolError::Mory(e)
    }
}

impl From<std::io::Error> for ToolError {
    fn from(e: std::io::Error) -> Self {
        ToolError::Mory(MoryError::Io(e))
    }
}

pub type ToolResult = Result<Reply, ToolError>;

pub fn bad(msg: impl Into<String>) -> ToolError {
    ToolError::Bad(msg.into())
}

/// MCP `CallToolResult` content.
#[derive(Default)]
pub struct Reply {
    pub content: Vec<Value>,
}

impl Reply {
    pub fn text(s: impl Into<String>) -> Self {
        let mut r = Reply::default();
        r.push_text(s);
        r
    }

    pub fn json(v: &impl Serialize) -> Self {
        Self::text(serde_json::to_string(v).unwrap_or_default())
    }

    pub fn push_text(&mut self, s: impl Into<String>) {
        self.content.push(json!({ "type": "text", "text": s.into() }));
    }

    pub fn push_png(&mut self, png: &[u8]) {
        self.content
            .push(json!({ "type": "image", "data": crate::b64::encode(png), "mimeType": "image/png" }));
    }

    /// `None` for an unknown tool (a protocol error rather than a tool error).
    pub fn into_json(self, is_error: bool) -> Option<Value> {
        Some(json!({ "content": self.content, "isError": is_error }))
    }
}

/// Typed access to `arguments`.
pub struct Args<'a>(pub &'a Value);

impl Args<'_> {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name).filter(|v| !v.is_null())
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn req_str(&self, name: &str) -> Result<&str, ToolError> {
        self.str(name).ok_or_else(|| bad(format!("`{name}` is required")))
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(Value::as_bool)
    }

    pub fn f64(&self, name: &str) -> Result<Option<f64>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .filter(|n| n.is_finite())
                .map(Some)
                .ok_or_else(|| bad(format!("`{name}` must be a number"))),
        }
    }

    pub fn u32(&self, name: &str) -> Result<Option<u32>, ToolError> {
        match self.f64(name)? {
            None => Ok(None),
            Some(n) if n >= 0.0 && n <= f64::from(u32::MAX) => Ok(Some(n.round() as u32)),
            Some(_) => Err(bad(format!("`{name}` must be a non-negative integer"))),
        }
    }

    pub fn path(&self, name: &str) -> Result<PathBuf, ToolError> {
        Ok(to_path(self.req_str(name)?))
    }

    /// An input that must exist.
    pub fn input(&self, name: &str) -> Result<PathBuf, ToolError> {
        let p = self.path(name)?;
        if !p.exists() {
            return Err(bad(format!("`{name}`: file not found: {}", p.display())));
        }
        Ok(p)
    }

    pub fn opt_path(&self, name: &str) -> Option<PathBuf> {
        self.str(name).map(to_path)
    }

    pub fn str_list(&self, name: &str) -> Vec<String> {
        match self.get(name) {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => Vec::new(),
        }
    }

    pub fn num_list(&self, name: &str) -> Result<Vec<f64>, ToolError> {
        match self.get(name) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| v.as_f64().ok_or_else(|| bad(format!("`{name}` must be a list of numbers"))))
                .collect(),
            Some(v) => v.as_f64().map(|n| vec![n]).ok_or_else(|| bad(format!("`{name}` must be numbers"))),
        }
    }

    /// The tool's `params` (raw engine parameters, camelCase) merged over
    /// what the friendly arguments built: everything the app can set is
    /// reachable, the common cases stay short.
    pub fn with_params<T: Serialize + DeserializeOwned>(&self, built: T) -> Result<T, ToolError> {
        let Some(extra) = self.get("params") else { return Ok(built) };
        if !extra.is_object() {
            return Err(bad("`params` must be an object"));
        }
        let mut base = serde_json::to_value(&built).map_err(|e| bad(e.to_string()))?;
        merge(&mut base, extra);
        serde_json::from_value(base).map_err(|e| bad(format!("`params`: {e}")))
    }
}

/// Deep merge: objects key by key, anything else replaced.
pub fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// Paths as an agent writes them: quotes stripped, `/` allowed, relative to
/// the server's working directory.
pub fn to_path(s: &str) -> PathBuf {
    let s = s.trim().trim_matches('"');
    let p = PathBuf::from(s);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

/// `explicit`, or `<stem>_<suffix>.<ext>` next to `input` that does not
/// overwrite anything.
pub fn output_for(explicit: Option<PathBuf>, input: &Path, suffix: &str, ext: Option<&str>) -> PathBuf {
    if let Some(p) = explicit {
        return p;
    }
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let ext = ext
        .map(str::to_string)
        .unwrap_or_else(|| input.extension().and_then(|e| e.to_str()).unwrap_or("png").to_string());
    let name =
        render_template(DEFAULT_TEMPLATE, &NameParts { stem, tool_suffix: suffix, ..Default::default() });
    unique(input.with_file_name(format!("{name}.{ext}")))
}

/// `path`, or `name-2.ext`, `name-3.ext`… when it exists.
pub fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("output").to_string();
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    (2..10_000).map(|n| path.with_file_name(format!("{stem}-{n}{ext}"))).find(|p| !p.exists()).unwrap_or(path)
}

/// Creates the output's folder; refuses to write over the input.
pub fn prepare_output(input: &Path, output: &Path) -> Result<(), ToolError> {
    if same_file(input, output) {
        return Err(bad("`output` is the input file; choose another path"));
    }
    if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// `%LOCALAPPDATA%\morytools\packs`, the folder the app uses.
pub fn packs() -> mory_sidecar::packs::Packs {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    mory_sidecar::packs::Packs::new(base.join("morytools").join("packs"))
}

/// `%TEMP%\morytools-mcp\<sub>`, created.
pub fn work_dir(sub: &str) -> Result<PathBuf, ToolError> {
    let dir = std::env::temp_dir().join("morytools-mcp").join(sub);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// A scratch folder for one call, removed on drop.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(what: &str) -> Result<Self, ToolError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = work_dir("jobs")?.join(format!("{what}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub fn parse_hex(s: &str) -> Result<[u8; 3], ToolError> {
    let t = s.trim().trim_start_matches('#');
    let t = if t.len() == 3 { t.chars().flat_map(|c| [c, c]).collect::<String>() } else { t.to_string() };
    if t.len() != 6 {
        return Err(bad(format!("colour {s:?}: expected #RRGGBB")));
    }
    let n = u32::from_str_radix(&t, 16).map_err(|_| bad(format!("colour {s:?}: expected #RRGGBB")))?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// `{"output": path, ...the outcome's fields}`, nulls left out: what a
/// file-producing tool answers.
pub fn outcome(output: &Path, out: &impl Serialize) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("output".into(), json!(output));
    if let Ok(Value::Object(fields)) = serde_json::to_value(out) {
        for (k, v) in fields {
            if !v.is_null() && k != "path" && k != "output" {
                m.insert(k, v);
            }
        }
    }
    Value::Object(m)
}

/// The app's settings (`%APPDATA%\morytools\settings.json`), read only.
pub fn settings() -> mory_core::settings::Settings {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    settings_at(&base.join("morytools").join("settings.json"))
}

/// Never `settings::load`: that renames a broken file, and the app owns it.
pub fn settings_at(path: &Path) -> mory_core::settings::Settings {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The app's Allow network switch (D-074, D-101).
pub fn online(s: &mory_core::settings::Settings) -> Result<(), ToolError> {
    if s.privacy.allow_network {
        Ok(())
    } else {
        Err(MoryError::NetworkOff.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_without_touching_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = settings_at(&dir.path().join("none.json"));
        assert!(missing.privacy.allow_network);
        let broken = dir.path().join("settings.json");
        std::fs::write(&broken, b"{not json").unwrap();
        assert_eq!(settings_at(&broken), mory_core::settings::Settings::default());
        assert!(broken.is_file(), "a broken file stays where the app left it");
        std::fs::write(&broken, br#"{"privacy":{"allowNetwork":false}}"#).unwrap();
        let off = settings_at(&broken);
        assert!(matches!(online(&off), Err(ToolError::Mory(MoryError::NetworkOff))));
    }

    #[test]
    fn an_outcome_is_flat() {
        let v = outcome(Path::new("C:/a.png"), &json!({ "width": 4, "path": "x", "gone": null }));
        assert_eq!(v, json!({ "output": "C:/a.png", "width": 4 }));
    }

    #[test]
    fn json_replies_are_compact() {
        let r = Reply::json(&json!({ "a": 1, "b": [1, 2] }));
        assert_eq!(r.content[0]["text"], "{\"a\":1,\"b\":[1,2]}");
    }
}
