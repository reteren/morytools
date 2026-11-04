//! The classic menu's command lines, read back.

/// Splits a classic menu command, `"C:\…\morytools.exe" --tool compress
/// --quick -- "%1"`, into the program and its arguments; the `%1` Explorer
/// would fill in is dropped (the selected files are appended instead).
/// `None` for an empty line.
pub fn parse(line: &str) -> Option<(String, Vec<String>)> {
    let mut parts = split(line).into_iter().filter(|p| p != "%1");
    let exe = parts.next()?;
    Some((exe, parts.collect()))
}

/// Whitespace-separated words; double quotes group (the classic menu never
/// writes escaped quotes).
fn split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

/// A menu label as written for the registry: `&&` is a literal ampersand,
/// a lone `&` marks an accelerator, which the new menu does not show.
pub fn label(muiverb: &str) -> String {
    muiverb.replace("&&", "\u{0}").replace('&', "").replace('\u{0}', "&")
}

/// The resource string for an icon from the classic `Icon` value,
/// `"C:\…\morytools.exe",0` → `C:\…\morytools.exe,0`.
pub fn icon(value: &str) -> String {
    value.replace('"', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_mory_shell_writes() {
        let (exe, args) =
            parse(r#""C:\Users\me\AppData\Local\morytools\morytools.exe" --tool crop-stretch --action half --quick -- "%1""#)
                .unwrap();
        assert_eq!(exe, r"C:\Users\me\AppData\Local\morytools\morytools.exe");
        assert_eq!(args, ["--tool", "crop-stretch", "--action", "half", "--quick", "--"]);
    }

    #[test]
    fn program_paths_with_spaces_stay_whole() {
        let (exe, args) =
            parse(r#""C:\Program Files\morytools\morytools.exe" --tool converter -- "%1""#).unwrap();
        assert_eq!(exe, r"C:\Program Files\morytools\morytools.exe");
        assert_eq!(args, ["--tool", "converter", "--"]);
        assert!(parse("   ").is_none());
    }

    #[test]
    fn labels_and_icons() {
        assert_eq!(label("Crop && Stretch"), "Crop & Stretch");
        assert_eq!(label("&Open"), "Open");
        assert_eq!(icon(r#""C:\x\morytools.exe",0"#), r"C:\x\morytools.exe,0");
    }
}
