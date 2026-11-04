//! The classic menu ("Show more options"): an `IContextMenu` shell extension
//! (2.3.5, D-055).
//!
//! A registry cascade, static or `ExplorerCommandHandler`, keeps only 16
//! entries in its whole tree; Windows drops the rest silently (the author
//! saw Compress, Crop, Convert, Images and 12 formats, and no Upscale). A
//! context menu handler builds the menu itself, so the tree has no limit,
//! as in 7-Zip or WinRAR. Registered by `mory_shell::registry` under
//! `SystemFileAssociations\.<ext>\shellex\ContextMenuHandlers\morytools`.

#![allow(non_snake_case)] // COM names

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::process::Command as Process;

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, HGLOBAL};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{ReleaseStgMedium, CF_HDROP};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, ExtractIconExW, IContextMenu, IContextMenu_Impl, IShellExtInit, IShellExtInit_Impl,
    CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, HDROP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DrawIconEx, GetSystemMetrics, InsertMenuItemW, DI_NORMAL,
    HICON, HMENU, MENUITEMINFOW, MF_POPUP, MF_SEPARATOR, MF_STRING, MIIM_BITMAP, MIIM_STRING, MIIM_SUBMENU,
    SM_CXSMICON,
};
use windows_core::{implement, HRESULT, HSTRING, PCWSTR, PSTR};

use crate::com::Live;
use crate::command;
use crate::menu::{self, Node};

/// The handler's class (`mory_shell::registry::MENU_HANDLER_CLSID`).
pub const CLSID: windows_core::GUID = windows_core::GUID::from_u128(0x7b3f9e2a_5c41_4d8e_9a6f_2e1c0b8d4f63);

#[implement(IShellExtInit, IContextMenu)]
pub struct Handler {
    files: RefCell<Vec<String>>,
    /// Command lines by menu id offset, filled by `QueryContextMenu`.
    commands: RefCell<Vec<String>>,
    /// The app icon on the root entry; deleted with the handler.
    icon: Cell<HBITMAP>,
    _live: Live,
}

impl Handler {
    pub fn new() -> Handler {
        Handler {
            files: RefCell::new(Vec::new()),
            commands: RefCell::new(Vec::new()),
            icon: Cell::new(HBITMAP::default()),
            _live: Live::new(),
        }
    }
}

impl Default for Handler {
    fn default() -> Self {
        Handler::new()
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        let icon = self.icon.get();
        if !icon.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(icon.0));
            }
        }
    }
}

/// The paths in a drop, as Explorer hands the selection over.
fn dropped_files(data: &IDataObject) -> Vec<String> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else { return out };
        let drop = HDROP(HGLOBAL(medium.u.hGlobal.0).0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            out.push(String::from_utf16_lossy(&buf[..n]));
        }
        ReleaseStgMedium(&mut medium);
    }
    out
}

/// The app icon, small, as a 32-bit bitmap a menu item can show.
fn icon_bitmap(resource: &str) -> Option<HBITMAP> {
    let (file, index) = match resource.rsplit_once(',') {
        Some((f, i)) => (f, i.trim().parse().unwrap_or(0)),
        None => (resource, 0),
    };
    unsafe {
        let mut small = HICON::default();
        if ExtractIconExW(&HSTRING::from(file), index, None, Some(&mut small), 1) == 0 || small.is_invalid() {
            return None;
        }
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        if let Some(bitmap) = bitmap {
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));
            let _ = DrawIconEx(dc, 0, 0, small, size, size, 0, None, DI_NORMAL);
            SelectObject(dc, old);
        }
        let _ = DeleteDC(dc);
        let _ = DestroyIcon(small);
        bitmap
    }
}

/// Adds `nodes` to `menu`; leaves take ids `first + commands.len()` while
/// they fit under `last`.
fn fill(menu: HMENU, nodes: &[Node], first: u32, last: u32, commands: &mut Vec<String>) {
    for (n, node) in nodes.iter().enumerate() {
        unsafe {
            if node.separator_before && n > 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            // The registry label: `&&` is a literal ampersand, as menus want it.
            let label = HSTRING::from(node.label.replace('&', "&&"));
            if node.children.is_empty() {
                let Some(line) = &node.command else { continue };
                let id = first + commands.len() as u32;
                if id > last {
                    return;
                }
                commands.push(line.clone());
                let _ = AppendMenuW(menu, MF_STRING, id as usize, &label);
            } else if let Ok(sub) = CreatePopupMenu() {
                fill(sub, &node.children, first, last, commands);
                let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &label);
            }
        }
    }
}

fn extension(path: &str) -> Option<String> {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
}

impl IShellExtInit_Impl for Handler_Impl {
    fn Initialize(
        &self,
        _folder: *const ITEMIDLIST,
        data: windows_core::Ref<'_, IDataObject>,
        _progid: HKEY,
    ) -> windows_core::Result<()> {
        let data = data.ok()?;
        *self.files.borrow_mut() = dropped_files(data);
        Ok(())
    }
}

impl IContextMenu_Impl for Handler_Impl {
    fn QueryContextMenu(&self, hmenu: HMENU, index: u32, first: u32, last: u32, flags: u32) -> HRESULT {
        if flags & CMF_DEFAULTONLY != 0 {
            return HRESULT(0);
        }
        // The menu is per extension: the first selected file's decides.
        let ext = self.files.borrow().first().and_then(|p| extension(p));
        let Some(ext) = ext else { return HRESULT(0) };
        let (nodes, icon) = menu::for_extension(&ext);
        if nodes.is_empty() {
            return HRESULT(0);
        }
        let mut commands = Vec::new();
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return HRESULT(0) };
            fill(sub, &nodes, first, last, &mut commands);
            let title = HSTRING::from("morytools");
            let mut item = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_STRING | MIIM_SUBMENU,
                hSubMenu: sub,
                dwTypeData: windows_core::PWSTR(title.as_ptr() as *mut u16),
                ..Default::default()
            };
            if self.icon.get().is_invalid() {
                if let Some(bitmap) = icon.as_deref().and_then(icon_bitmap) {
                    self.icon.set(bitmap);
                }
            }
            if !self.icon.get().is_invalid() {
                item.fMask |= MIIM_BITMAP;
                item.hbmpItem = self.icon.get();
            }
            if InsertMenuItemW(hmenu, index, true, &item).is_err() {
                return HRESULT(0);
            }
        }
        let used = commands.len() as i32;
        *self.commands.borrow_mut() = commands;
        // MAKE_HRESULT(SEVERITY_SUCCESS, 0, ids used).
        HRESULT(used)
    }

    /// One process for the whole selection.
    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows_core::Result<()> {
        let info = unsafe { info.as_ref() }.ok_or(windows_core::Error::from(E_INVALIDARG))?;
        let verb = info.lpVerb.0 as usize;
        // A verb by name, not by our offset.
        if verb >> 16 != 0 {
            return Err(E_FAIL.into());
        }
        let line = self.commands.borrow().get(verb).cloned().ok_or(windows_core::Error::from(E_FAIL))?;
        let (exe, args) = command::parse(&line).ok_or(windows_core::Error::from(E_FAIL))?;
        Process::new(exe)
            .args(args)
            .args(self.files.borrow().iter())
            .spawn()
            .map(|_| ())
            .map_err(|e| windows_core::Error::new(E_FAIL, e.to_string()))
    }

    fn GetCommandString(
        &self,
        _id: usize,
        _kind: u32,
        _reserved: *const u32,
        _name: PSTR,
        _max: u32,
    ) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
}
