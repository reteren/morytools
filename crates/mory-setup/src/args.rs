//! The command line of the installer window.
//!
//! People start it without one. The app starts it to update itself (D-100,
//! src-tauri/src/updates.rs): `--update --dir <folder> --wait <pid> --lang <code>`.

use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// The folder the window starts with.
    pub dir: Option<PathBuf>,
    /// Update the copy in `dir` at once, without asking, and open it again.
    /// Never without a folder: that would be a plain install.
    pub update: bool,
    /// The app that started the update: it is closing.
    pub wait: Option<u32>,
    /// The language the app runs in; without it, the Windows one.
    pub lang: Option<String>,
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Args {
        let mut out = Args::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--update") => out.update = true,
                Some("--dir") => out.dir = args.next().map(PathBuf::from),
                Some("--wait") => out.wait = args.next().and_then(|v| v.to_str()?.parse().ok()),
                Some("--lang") => out.lang = args.next().and_then(|v| v.into_string().ok()),
                _ => {}
            }
        }
        out.update &= out.dir.is_some();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Args {
        Args::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn started_by_a_person() {
        assert_eq!(parse(&[]), Args::default());
    }

    #[test]
    fn started_by_the_app() {
        let args =
            parse(&["--update", "--dir", r"C:\Program Files\mory tools", "--wait", "42", "--lang", "ru"]);
        assert!(args.update);
        assert_eq!(args.dir, Some(PathBuf::from(r"C:\Program Files\mory tools")));
        assert_eq!(args.wait, Some(42));
        assert_eq!(args.lang.as_deref(), Some("ru"));
    }

    #[test]
    fn an_update_without_a_folder_is_a_plain_start() {
        assert!(!parse(&["--update"]).update);
        assert!(!parse(&["--update", "--dir"]).update);
    }

    #[test]
    fn broken_values_are_left_out() {
        assert_eq!(parse(&["--wait", "soon"]).wait, None);
        assert_eq!(parse(&["--what", "--dir", "D:\\m"]).dir, Some(PathBuf::from("D:\\m")));
    }
}
