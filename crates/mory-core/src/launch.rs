//! The command-line contract of `morytools.exe`.
//!
//! Explorer's right-click menu, "Open with", dropping files on the .exe and a
//! second launch (forwarded by the single-instance plugin) all speak it:
//!
//! ```text
//! morytools.exe                                         → home screen
//! morytools.exe a.png b.png                             → home, files queued
//! morytools.exe --tool crop-stretch -- a.png            → Crop & Stretch, a.png loaded
//! morytools.exe --tool crop-stretch --action half --quick -- a.png
//!                                                       → headless quick action
//! morytools.exe --register-shell | --unregister-shell   → installer hooks
//! ```
//!
//! Everything after `--` is a file, even if it starts with `-`. Before `--`,
//! unknown flags are ignored (WebView2 and Tauri sometimes add their own).

use std::path::PathBuf;

use serde::Serialize;

use crate::tool::ToolId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShellCommand {
    Register,
    Unregister,
    /// The Windows 11 menu package (stage B): needs administrator rights,
    /// asks for them itself.
    RegisterWin11,
    UnregisterWin11,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    pub tool: Option<ToolId>,
    /// Tool-specific preset for quick actions: `half`, `x2`, `to:webp`, …
    pub action: Option<String>,
    /// Run without showing the window and save per Settings → Output.
    pub quick: bool,
    pub files: Vec<PathBuf>,
    #[serde(skip)]
    pub shell: Option<ShellCommand>,
}

impl LaunchRequest {
    /// Parses arguments *without* the program name.
    pub fn parse(args: impl IntoIterator<Item = String>) -> LaunchRequest {
        let mut req = LaunchRequest::default();
        let mut it = args.into_iter();
        let mut files_only = false;
        while let Some(arg) = it.next() {
            if files_only {
                req.files.push(PathBuf::from(arg));
                continue;
            }
            match arg.as_str() {
                "--" => files_only = true,
                "--tool" => req.tool = it.next().and_then(|t| ToolId::parse(&t)),
                "--action" => req.action = it.next(),
                "--quick" => req.quick = true,
                "--register-shell" => req.shell = Some(ShellCommand::Register),
                "--unregister-shell" => req.shell = Some(ShellCommand::Unregister),
                "--register-win11-menu" => req.shell = Some(ShellCommand::RegisterWin11),
                "--unregister-win11-menu" => req.shell = Some(ShellCommand::UnregisterWin11),
                a if a.starts_with("--") => {}
                _ => req.files.push(PathBuf::from(arg)),
            }
        }
        req
    }

    /// The inverse of `parse`, files last after `--`.
    pub fn to_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(t) = self.tool {
            out.push("--tool".into());
            out.push(t.as_str().into());
        }
        if let Some(a) = &self.action {
            out.push("--action".into());
            out.push(a.clone());
        }
        if self.quick {
            out.push("--quick".into());
        }
        out.push("--".into());
        out.extend(self.files.iter().map(|f| f.to_string_lossy().into_owned()));
        out
    }

    /// Nothing to do beyond showing the window.
    pub fn is_empty(&self) -> bool {
        self.tool.is_none() && self.files.is_empty() && self.shell.is_none()
    }

    /// Same tool, action and mode — files aside. Requests that agree on this
    /// are merged into one batch (Explorer starts one process per file).
    pub fn same_intent(&self, other: &LaunchRequest) -> bool {
        self.tool == other.tool && self.action == other.action && self.quick == other.quick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> LaunchRequest {
        LaunchRequest::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn empty() {
        assert!(p(&[]).is_empty());
    }

    #[test]
    fn bare_files() {
        let r = p(&[r"C:\a.png", r"C:\b c.jpg"]);
        assert_eq!(r.tool, None);
        assert_eq!(r.files.len(), 2);
    }

    #[test]
    fn full_quick_action() {
        let r = p(&["--tool", "crop-stretch", "--action", "half", "--quick", "--", "-weird.png"]);
        assert_eq!(r.tool, Some(ToolId::CropStretch));
        assert_eq!(r.action.as_deref(), Some("half"));
        assert!(r.quick);
        assert_eq!(r.files, vec![PathBuf::from("-weird.png")]);
    }

    #[test]
    fn unknown_flags_and_tools_are_ignored() {
        let r = p(&["--flag-from-webview", "--tool", "nope", "a.png"]);
        assert_eq!(r.tool, None);
        assert_eq!(r.files, vec![PathBuf::from("a.png")]);
    }

    #[test]
    fn shell_commands() {
        assert_eq!(p(&["--register-shell"]).shell, Some(ShellCommand::Register));
        assert_eq!(p(&["--unregister-shell"]).shell, Some(ShellCommand::Unregister));
        assert_eq!(p(&["--register-win11-menu"]).shell, Some(ShellCommand::RegisterWin11));
        assert_eq!(p(&["--unregister-win11-menu", "--elevated"]).shell, Some(ShellCommand::UnregisterWin11));
    }

    #[test]
    fn round_trip() {
        let r = LaunchRequest {
            tool: Some(ToolId::Converter),
            action: Some("to:webp".into()),
            quick: true,
            files: vec![PathBuf::from("a b.png")],
            shell: None,
        };
        assert_eq!(LaunchRequest::parse(r.to_args()), r);
        assert!(r.same_intent(&LaunchRequest { files: vec![], ..r.clone() }));
    }
}
