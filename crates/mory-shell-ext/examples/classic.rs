//! Prints the classic context menu ("Show more options") Explorer builds for
//! a file, top level only: `cargo run -p mory-shell-ext --example classic -- <file>`.
//! Used to check that morytools shows up once, not twice, there.

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        IContextMenu, IShellFolder, SHBindToParent, SHParseDisplayName, CMF_EXTENDEDVERBS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, MF_BYPOSITION,
    };
    use windows_core::HSTRING;

    let file = std::env::args().nth(1).expect("usage: classic <file>");
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(file.as_str()), None, &mut pidl, 0, None)?;
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        let folder: IShellFolder = SHBindToParent(pidl, Some(&mut child))?;
        let menu: IContextMenu =
            folder.GetUIObjectOf(windows::Win32::Foundation::HWND::default(), &[child as *const _], None)?;
        let hmenu = CreatePopupMenu()?;
        menu.QueryContextMenu(hmenu, 0, 1, 0x7fff, CMF_EXTENDEDVERBS).ok()?;
        for i in 0..GetMenuItemCount(Some(hmenu)) {
            let mut buf = [0u16; 256];
            let n = GetMenuStringW(hmenu, i as u32, Some(&mut buf), MF_BYPOSITION);
            if n > 0 {
                println!("{}", String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        let _ = DestroyMenu(hmenu);
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
