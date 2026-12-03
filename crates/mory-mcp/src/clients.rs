//! Writes `morytools.exe mcp` into the MCP configs of the common agents, for
//! the Configure keys in Settings (D-074).
//!
//! Every client keeps its servers in its own file under the user's profile:
//! JSON for most, TOML for Codex. The server is always registered under the
//! name `morytools`; configuring again replaces that entry (it may point at an
//! older exe, such as the standalone `mcp-morytools.exe`), and nothing else in
//! the file changes. Before a file is rewritten its previous text is kept as
//! `<file>.morytools.bak`, and the new text goes in through a temporary file
//! and a rename, so a crash never leaves half a config behind.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Map, Value};

/// The name the server is registered under in every client.
pub const SERVER_KEY: &str = "morytools";

/// Where the per-user configs live. Built from the environment by
/// [`Env::from_system`]; tests point it at a temporary folder.
#[derive(Debug, Clone)]
pub struct Env {
    /// `%USERPROFILE%`; `$HOME` on a Mac.
    pub home: PathBuf,
    /// `%APPDATA%` (Roaming); `~/Library/Application Support` on a Mac.
    pub appdata: PathBuf,
    /// `%CODEX_HOME%`, when set; otherwise `~/.codex`.
    pub codex_home: Option<PathBuf>,
}

impl Env {
    pub fn from_system() -> Option<Env> {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
        let appdata = if cfg!(windows) {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join("AppData").join("Roaming"))
        } else if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support")
        } else {
            home.join(".config")
        };
        let codex_home = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(Env { home, appdata, codex_home })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    /// `{ "<key>": { "morytools": { … } } }`.
    Json { key: &'static str, typed: bool },
    /// `[mcp_servers.morytools]` in `config.toml`.
    CodexToml,
}

/// One agent the Settings page offers to configure.
#[derive(Debug, Clone, Copy)]
pub struct Client {
    pub id: &'static str,
    pub name: &'static str,
    format: Format,
}

pub const CLIENTS: &[Client] = &[
    Client {
        id: "claude-code",
        name: "Claude Code",
        format: Format::Json { key: "mcpServers", typed: true },
    },
    Client { id: "codex", name: "Codex", format: Format::CodexToml },
    Client {
        id: "claude-desktop",
        name: "Claude Desktop",
        format: Format::Json { key: "mcpServers", typed: false },
    },
    Client { id: "cursor", name: "Cursor", format: Format::Json { key: "mcpServers", typed: false } },
    Client { id: "vscode", name: "VS Code", format: Format::Json { key: "servers", typed: true } },
    Client { id: "windsurf", name: "Windsurf", format: Format::Json { key: "mcpServers", typed: false } },
    Client { id: "gemini-cli", name: "Gemini CLI", format: Format::Json { key: "mcpServers", typed: false } },
];

impl Client {
    pub fn by_id(id: &str) -> Option<&'static Client> {
        CLIENTS.iter().find(|c| c.id == id)
    }

    /// The config file the server goes into.
    pub fn config_path(&self, env: &Env) -> PathBuf {
        match self.id {
            "claude-code" => env.home.join(".claude.json"),
            "codex" => self.codex_dir(env).join("config.toml"),
            "claude-desktop" => env.appdata.join("Claude").join("claude_desktop_config.json"),
            "cursor" => env.home.join(".cursor").join("mcp.json"),
            "vscode" => env.appdata.join("Code").join("User").join("mcp.json"),
            "windsurf" => env.home.join(".codeium").join("windsurf").join("mcp_config.json"),
            _ => env.home.join(".gemini").join("settings.json"),
        }
    }

    fn codex_dir(&self, env: &Env) -> PathBuf {
        env.codex_home.clone().unwrap_or_else(|| env.home.join(".codex"))
    }

    /// Whether the agent looks installed: its folder (or file) exists.
    fn installed(&self, env: &Env) -> bool {
        match self.id {
            "claude-code" => env.home.join(".claude.json").exists() || env.home.join(".claude").is_dir(),
            "codex" => self.codex_dir(env).is_dir(),
            "claude-desktop" => env.appdata.join("Claude").is_dir(),
            "cursor" => env.home.join(".cursor").is_dir(),
            "vscode" => env.appdata.join("Code").is_dir(),
            "windsurf" => env.home.join(".codeium").join("windsurf").is_dir(),
            _ => env.home.join(".gemini").is_dir(),
        }
    }
}

/// What Settings shows for one agent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub config_path: String,
    /// The agent's folder exists.
    pub installed: bool,
    /// A `morytools` server is registered.
    pub configured: bool,
    /// …and it starts this very exe with `mcp`.
    pub current: bool,
}

/// A config could not be read or written; the message names the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

fn err(path: &Path, what: impl std::fmt::Display) -> ConfigError {
    ConfigError(format!("{}: {what}", path.display()))
}

/// The registered command and arguments, if any.
fn registered(client: &Client, env: &Env) -> Result<Option<(String, Vec<String>)>, ConfigError> {
    let path = client.config_path(env);
    let Some(text) = read(&path)? else { return Ok(None) };
    match client.format {
        Format::Json { key, .. } => {
            let root = parse_json(&path, &text)?;
            let Some(entry) = root.get(key).and_then(|s| s.get(SERVER_KEY)) else { return Ok(None) };
            let command = entry.get("command").and_then(Value::as_str).unwrap_or("").to_string();
            let args = entry
                .get("args")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            Ok(Some((command, args)))
        }
        Format::CodexToml => Ok(toml_entry(&text)),
    }
}

pub fn status(client: &Client, env: &Env, exe: &Path) -> ClientStatus {
    let entry = registered(client, env).ok().flatten();
    let current = entry.as_ref().is_some_and(|(command, args)| {
        same_path(Path::new(command), exe) && args.len() == 1 && args[0] == crate::MCP_ARG
    });
    ClientStatus {
        id: client.id,
        name: client.name,
        config_path: client.config_path(env).display().to_string(),
        installed: client.installed(env),
        configured: entry.is_some(),
        current,
    }
}

pub fn statuses(env: &Env, exe: &Path) -> Vec<ClientStatus> {
    CLIENTS.iter().map(|c| status(c, env, exe)).collect()
}

/// Registers `exe mcp` as the `morytools` server of `client`, replacing an
/// older `morytools` entry. Returns the file it wrote.
pub fn configure(client: &Client, env: &Env, exe: &Path) -> Result<PathBuf, ConfigError> {
    let path = client.config_path(env);
    let old = read(&path)?;
    let exe_text = exe.display().to_string();
    let text = match client.format {
        Format::Json { key, typed } => {
            let mut root = match &old {
                Some(t) if !t.trim().is_empty() => parse_json(&path, t)?,
                _ => Value::Object(Map::new()),
            };
            let Some(obj) = root.as_object_mut() else { return Err(err(&path, "not a JSON object")) };
            let servers = obj.entry(key).or_insert_with(|| Value::Object(Map::new()));
            let Some(servers) = servers.as_object_mut() else {
                return Err(err(&path, format!("\"{key}\" is not an object")));
            };
            let mut entry = Map::new();
            if typed {
                entry.insert("type".into(), json!("stdio"));
            }
            entry.insert("command".into(), json!(exe_text));
            entry.insert("args".into(), json!([crate::MCP_ARG]));
            if client.id == "claude-code" {
                entry.insert("env".into(), json!({}));
            }
            servers.insert(SERVER_KEY.into(), Value::Object(entry));
            let mut s = serde_json::to_string_pretty(&root).map_err(|e| err(&path, e))?;
            s.push('\n');
            s
        }
        Format::CodexToml => {
            let mut s = toml_without_entry(old.as_deref().unwrap_or(""));
            if !s.is_empty() && !s.ends_with("\n\n") {
                s.push_str(if s.ends_with('\n') { "\n" } else { "\n\n" });
            }
            s.push_str(&format!(
                "[mcp_servers.{SERVER_KEY}]\ncommand = {}\nargs = [\"{}\"]\n",
                toml_string(&exe_text),
                crate::MCP_ARG
            ));
            s
        }
    };
    write(&path, old.as_deref(), &text)?;
    Ok(path)
}

/// Takes the `morytools` server out of `client`'s config. Nothing to do when
/// it is not there.
pub fn remove(client: &Client, env: &Env) -> Result<(), ConfigError> {
    let path = client.config_path(env);
    let Some(old) = read(&path)? else { return Ok(()) };
    let text = match client.format {
        Format::Json { key, .. } => {
            let mut root = parse_json(&path, &old)?;
            let Some(servers) = root.get_mut(key).and_then(Value::as_object_mut) else { return Ok(()) };
            if servers.remove(SERVER_KEY).is_none() {
                return Ok(());
            }
            let mut s = serde_json::to_string_pretty(&root).map_err(|e| err(&path, e))?;
            s.push('\n');
            s
        }
        Format::CodexToml => {
            if toml_entry(&old).is_none() {
                return Ok(());
            }
            let mut s = toml_without_entry(&old);
            while s.ends_with("\n\n") {
                s.pop();
            }
            s
        }
    };
    write(&path, Some(&old), &text)
}

// ---- files --------------------------------------------------------------

fn read(path: &Path) -> Result<Option<String>, ConfigError> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(path, e)),
    }
}

fn parse_json(path: &Path, text: &str) -> Result<Value, ConfigError> {
    serde_json::from_str(text).map_err(|e| {
        err(
            path,
            format!("cannot read it as JSON ({e}); comments or trailing commas have to be edited by hand"),
        )
    })
}

fn write(path: &Path, old: Option<&str>, text: &str) -> Result<(), ConfigError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| err(dir, e))?;
    }
    if let Some(old) = old {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".morytools.bak");
        fs::write(PathBuf::from(bak), old).map_err(|e| err(path, e))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".morytools.tmp");
    let tmp = PathBuf::from(tmp);
    // These files can hold keys: the new ones must be as private as the old one.
    #[cfg(unix)]
    if old.is_some() {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".morytools.bak");
        fs::copy(path, &tmp).map_err(|e| err(&tmp, e))?;
        let mode = fs::metadata(path).map_err(|e| err(path, e))?.permissions();
        fs::set_permissions(PathBuf::from(bak), mode).map_err(|e| err(path, e))?;
    }
    fs::write(&tmp, text).map_err(|e| err(&tmp, e))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        err(path, e)
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.display().to_string().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

// ---- Codex's config.toml, edited as text --------------------------------
//
// Only our own table is touched, so comments and the order of everything
// else stay exactly as the user left them.

const TOML_HEADER: &str = "mcp_servers.morytools";

/// The table name of a `[header]` line, or None for any other line.
fn toml_header(line: &str) -> Option<String> {
    let t = line.trim();
    if t.starts_with("[[") {
        return Some(t.trim_matches(|c| c == '[' || c == ']').trim().to_string());
    }
    let inner = t.strip_prefix('[')?;
    let end = inner.find(']')?;
    Some(inner[..end].trim().replace(['"', '\''], ""))
}

fn is_ours(table: &str) -> bool {
    table == TOML_HEADER || table.starts_with(&format!("{TOML_HEADER}."))
}

/// The text with `[mcp_servers.morytools]` and its sub-tables taken out.
fn toml_without_entry(text: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        if let Some(table) = toml_header(line) {
            skipping = is_ours(&table);
        }
        if !skipping {
            out.push_str(line);
        }
    }
    out
}

/// `command` and `args` of `[mcp_servers.morytools]`.
fn toml_entry(text: &str) -> Option<(String, Vec<String>)> {
    let mut inside = false;
    let mut found = false;
    let (mut command, mut args) = (String::new(), Vec::new());
    for line in text.lines() {
        if let Some(table) = toml_header(line) {
            inside = table == TOML_HEADER;
            found |= inside;
            continue;
        }
        if !inside {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "command" => command = toml_unquote(v.trim()),
            "args" => {
                let v = v.trim().trim_start_matches('[').trim_end_matches(']');
                args = v.split(',').map(|a| toml_unquote(a.trim())).filter(|a| !a.is_empty()).collect();
            }
            _ => {}
        }
    }
    found.then_some((command, args))
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn toml_unquote(v: &str) -> String {
    if let Some(inner) = v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return inner.to_string();
    }
    if let Some(inner) = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return inner.replace("\\\\", "\\").replace("\\\"", "\"");
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &Path) -> Env {
        Env { home: dir.join("home"), appdata: dir.join("appdata"), codex_home: None }
    }

    const EXE: &str = r"C:\Program Files\morytools\morytools.exe";

    #[test]
    fn json_client_keeps_other_servers_and_keys() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let c = Client::by_id("claude-code").unwrap();
        let path = c.config_path(&env);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"zeta": 1, "mcpServers": {"other": {"command": "x"}, "morytools": {"command": "old.exe", "args": []}}, "alpha": 2}"#,
        )
        .unwrap();
        assert!(!status(c, &env, Path::new(EXE)).current);
        configure(c, &env, Path::new(EXE)).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["zeta"], 1);
        assert_eq!(v["alpha"], 2);
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["morytools"]["command"], EXE);
        assert_eq!(v["mcpServers"]["morytools"]["args"], json!(["mcp"]));
        assert_eq!(v["mcpServers"]["morytools"]["type"], "stdio");
        // The keys keep their order (serde_json preserve_order).
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.find("zeta").unwrap() < text.find("alpha").unwrap());
        assert!(PathBuf::from(format!("{}.morytools.bak", path.display())).exists());
        let s = status(c, &env, Path::new(EXE));
        assert!(s.configured && s.current && s.installed);
        remove(c, &env).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v["mcpServers"].get("morytools").is_none());
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let c = Client::by_id("claude-code").unwrap();
        let path = c.config_path(&env);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        configure(c, &env, Path::new(EXE)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(Path::new(&format!("{}.morytools.bak", path.display()))), 0o600);
    }

    #[test]
    fn json_client_creates_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let c = Client::by_id("vscode").unwrap();
        assert!(!status(c, &env, Path::new(EXE)).configured);
        configure(c, &env, Path::new(EXE)).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(c.config_path(&env)).unwrap()).unwrap();
        assert_eq!(v["servers"]["morytools"]["command"], EXE);
        assert!(status(c, &env, Path::new(EXE)).current);
    }

    #[test]
    fn json_with_comments_is_refused_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let c = Client::by_id("vscode").unwrap();
        let path = c.config_path(&env);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = "{\n  // mine\n  \"servers\": {}\n}\n";
        fs::write(&path, text).unwrap();
        assert!(configure(c, &env, Path::new(EXE)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn codex_toml_replaces_only_our_table() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let c = Client::by_id("codex").unwrap();
        let path = c.config_path(&env);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let before = "model = \"gpt-5\"  # mine\n\n[mcp_servers.morytools]\ncommand = 'C:\\old\\mcp-morytools.exe'\nargs = []\n\n[mcp_servers.morytools.env]\nA = \"1\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        fs::write(&path, before).unwrap();
        assert!(status(c, &env, Path::new(EXE)).configured);
        assert!(!status(c, &env, Path::new(EXE)).current);
        configure(c, &env, Path::new(EXE)).unwrap();
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.starts_with("model = \"gpt-5\"  # mine\n\n[mcp_servers.other]\ncommand = \"x\"\n"));
        assert!(!after.contains("old"));
        assert!(!after.contains("A = \"1\""));
        assert!(after.ends_with("[mcp_servers.morytools]\ncommand = \"C:\\\\Program Files\\\\morytools\\\\morytools.exe\"\nargs = [\"mcp\"]\n"));
        assert!(status(c, &env, Path::new(EXE)).current);
        remove(c, &env).unwrap();
        let removed = fs::read_to_string(&path).unwrap();
        assert!(!removed.contains("morytools"));
        assert!(removed.contains("[mcp_servers.other]"));
    }

    #[test]
    fn codex_home_is_respected() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env(dir.path());
        env.codex_home = Some(dir.path().join("ch"));
        let c = Client::by_id("codex").unwrap();
        configure(c, &env, Path::new(EXE)).unwrap();
        assert!(dir.path().join("ch").join("config.toml").exists());
    }
}
