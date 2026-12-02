//! Asks the registered Explorer menu what it would show for a file, the way
//! Explorer does: create the class, ask its state with the file selected,
//! walk the entries. `cargo run -p mory-shell-ext --example probe -- <file>…`;
//! with `PROBE_INVOKE=<label>` it also clicks the entries with that label,
//! with all the files selected.

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        IExplorerCommand, ILCreateFromPathW, IShellItemArray, SHCreateShellItemArrayFromIDLists,
    };
    use windows_core::HSTRING;

    fn walk(cmd: &IExplorerCommand, items: &IShellItemArray, depth: usize) -> windows_core::Result<()> {
        unsafe {
            let title = cmd.GetTitle(items)?;
            let state = cmd.GetState(items, true)?;
            let flags = cmd.GetFlags()?;
            let title = title.to_string().unwrap_or_default();
            println!("{}{} (state {state}, flags {flags})", "  ".repeat(depth), title);
            if std::env::var("PROBE_INVOKE").ok().as_deref() == Some(title.as_str()) && flags & 1 == 0 {
                cmd.Invoke(items, None)?;
                println!("{}  ^ invoked", "  ".repeat(depth));
            }
            if flags & 1 != 0 {
                let list = cmd.EnumSubCommands()?;
                loop {
                    let mut out = [None];
                    let mut n = 0;
                    let _ = list.Next(&mut out, Some(&mut n));
                    if n == 0 {
                        break;
                    }
                    if let Some(child) = &out[0] {
                        walk(child, items, depth + 1)?;
                    }
                }
            }
        }
        Ok(())
    }

    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: probe <file>…");
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let pidls: Vec<_> =
            files.iter().map(|f| ILCreateFromPathW(&HSTRING::from(f.as_str())) as *const _).collect();
        let items: IShellItemArray = SHCreateShellItemArrayFromIDLists(&pidls)?;
        // PROBE_INPROC: the classic menu's in-process registration (D-055).
        let context = if std::env::var_os("PROBE_INPROC").is_some() {
            CLSCTX_INPROC_SERVER
        } else {
            CLSCTX_LOCAL_SERVER
        };
        let root: IExplorerCommand = CoCreateInstance(&morytools_shell::CLSID, None, context)?;
        walk(&root, &items, 0)
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("This Explorer menu example runs on Windows only");
    std::process::ExitCode::FAILURE
}
