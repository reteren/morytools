//! Prints the classic context menu ("Show more options") Explorer builds for
//! files: `cargo run -p mory-shell-ext --example classic -- <file>[|<file>…] [Label]`.
//! With a label, the submenus under the entry of that label are printed too,
//! as Explorer fills them when they open (the classic registry cascade keeps
//! only 16 entries in its whole tree; 2.3.5). `CLASSIC_INVOKE=<label>`
//! clicks the entry of that label.

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::CMINVOKECOMMANDINFO;
    use windows::Win32::UI::Shell::{
        IContextMenu, IContextMenu3, IShellFolder, SHBindToParent, SHParseDisplayName, CMF_EXTENDEDVERBS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSubMenu, HMENU,
        MF_BYPOSITION, WM_INITMENUPOPUP,
    };
    use windows_core::{Interface, HSTRING, PCSTR};

    thread_local! {
        static INVOKE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    }

    unsafe fn walk(menu3: Option<&IContextMenu3>, hmenu: HMENU, depth: usize, open: Option<&str>) {
        for i in 0..GetMenuItemCount(Some(hmenu)) {
            let mut buf = [0u16; 256];
            let n = GetMenuStringW(hmenu, i as u32, Some(&mut buf), MF_BYPOSITION);
            let label = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            let sub = GetSubMenu(hmenu, i);
            if n > 0 {
                println!("{}{}{}", "  ".repeat(depth), label, if sub.is_invalid() { "" } else { " ▸" });
            } else if depth > 0 {
                println!("{}────", "  ".repeat(depth));
            }
            if depth > 0 && std::env::var("CLASSIC_INVOKE").ok().as_deref() == Some(label.as_str()) {
                INVOKE.with(|c| c.set(Some(GetMenuItemID(hmenu, i))));
            }
            let wanted = depth > 0 || open.is_some_and(|o| o == label);
            if !sub.is_invalid() && wanted {
                if let Some(m) = menu3 {
                    let _ =
                        m.HandleMenuMsg2(WM_INITMENUPOPUP, WPARAM(sub.0 as usize), LPARAM(i as isize), None);
                }
                walk(menu3, sub, depth + 1, open);
            }
        }
    }

    let file = std::env::args().nth(1).expect("usage: classic <file> [Label]");
    let open = std::env::args().nth(2);
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let mut folder: Option<IShellFolder> = None;
        let mut children: Vec<*const ITEMIDLIST> = Vec::new();
        for file in file.split('|') {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(file), None, &mut pidl, 0, None)?;
            let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
            folder = Some(SHBindToParent(pidl, Some(&mut child))?);
            children.push(child);
        }
        let folder = folder.expect("a file");
        let menu: IContextMenu =
            folder.GetUIObjectOf(windows::Win32::Foundation::HWND::default(), &children, None)?;
        let hmenu = CreatePopupMenu()?;
        menu.QueryContextMenu(hmenu, 0, 1, 0x7fff, CMF_EXTENDEDVERBS).ok()?;
        let menu3 = menu.cast::<IContextMenu3>().ok();
        walk(menu3.as_ref(), hmenu, 0, open.as_deref());
        if let Some(id) = INVOKE.with(|c| c.get()) {
            let info = CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                lpVerb: PCSTR((id - 1) as usize as *const u8),
                nShow: 1,
                ..Default::default()
            };
            menu.InvokeCommand(&info)?;
            println!("invoked id {id}");
        }
        let _ = DestroyMenu(hmenu);
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("This Explorer menu example runs on Windows only");
    std::process::ExitCode::FAILURE
}
