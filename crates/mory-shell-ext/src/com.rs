//! The COM side: a class factory, the root `morytools ▸` command, its
//! entries and their enumerators.

#![allow(non_snake_case)] // COM names

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use std::process::Command as Process;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOTIMPL, E_POINTER, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl,
    IShellItemArray, SHStrDupW, ECF_DEFAULT, ECF_HASSUBCOMMANDS, ECF_ISSEPARATOR, ECS_ENABLED, ECS_HIDDEN,
    SIGDN_FILESYSPATH,
};
use windows_core::{implement, IUnknown, Interface, Ref, BOOL, GUID, HRESULT, HSTRING, PWSTR};

use crate::command;
use crate::menu::{self, Node};

/// COM objects of this DLL alive right now; it may unload at zero.
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// A field of every object: counts it while it lives.
pub(crate) struct Live;

impl Live {
    pub(crate) fn new() -> Live {
        LIVE.fetch_add(1, Ordering::SeqCst);
        Live
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The class the package registers (`AppxManifest.xml`, `com:Class Id`).
pub const CLSID: GUID = GUID::from_u128(0xd4fdf1b9_2e2e_4c4a_96c1_1aa2f7cd2147);

fn dup(text: &str) -> windows_core::Result<PWSTR> {
    unsafe { SHStrDupW(&HSTRING::from(text)) }
}

/// Paths of the selected files, in Explorer's order.
fn paths(items: &IShellItemArray) -> Vec<String> {
    let mut out = Vec::new();
    let count = unsafe { items.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(item) = (unsafe { items.GetItemAt(i) }) else { continue };
        let Ok(name) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else { continue };
        if let Ok(path) = unsafe { name.to_string() } {
            out.push(path);
        }
        unsafe { CoTaskMemFree(Some(name.0 as *const c_void)) };
    }
    out
}

fn extension(path: &str) -> Option<String> {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
}

fn enumerate(nodes: &[Node]) -> IEnumExplorerCommand {
    let mut items: Vec<IExplorerCommand> = Vec::new();
    for n in nodes {
        if n.separator_before && !items.is_empty() {
            items.push(Separator { _live: Live::new() }.into());
        }
        items.push(Entry { node: n.clone(), _live: Live::new() }.into());
    }
    Commands { items, next: Cell::new(0), _live: Live::new() }.into()
}

// ---- the root: "morytools ▸" -------------------------------------------------

#[implement(IExplorerCommand)]
struct Root {
    /// Read when Explorer asks for the state with the selection in hand:
    /// `EnumSubCommands` does not get the selection.
    nodes: RefCell<Vec<Node>>,
    icon: RefCell<Option<String>>,
    _live: Live,
}

impl IExplorerCommand_Impl for Root_Impl {
    fn GetTitle(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        dup("morytools")
    }

    fn GetIcon(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        match self.icon.borrow().as_deref() {
            Some(icon) => dup(icon),
            None => Err(E_NOTIMPL.into()),
        }
    }

    fn GetToolTip(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        Ok(CLSID)
    }

    fn GetState(&self, items: Ref<'_, IShellItemArray>, _slow: BOOL) -> windows_core::Result<u32> {
        // The classic menu is per extension: the first selected file's decides.
        let ext = items.as_ref().and_then(|items| paths(items).first().and_then(|p| extension(p)));
        let (nodes, icon) = ext.map(|e| menu::for_extension(&e)).unwrap_or_default();
        let hidden = nodes.is_empty();
        *self.nodes.borrow_mut() = nodes;
        *self.icon.borrow_mut() = icon;
        Ok(if hidden { ECS_HIDDEN.0 as u32 } else { ECS_ENABLED.0 as u32 })
    }

    fn Invoke(&self, _items: Ref<'_, IShellItemArray>, _pbc: Ref<'_, IBindCtx>) -> windows_core::Result<()> {
        Ok(())
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(ECF_HASSUBCOMMANDS.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Ok(enumerate(&self.nodes.borrow()))
    }
}

// ---- an entry: a submenu or something to run ------------------------------------

#[implement(IExplorerCommand)]
struct Entry {
    node: Node,
    _live: Live,
}

impl IExplorerCommand_Impl for Entry_Impl {
    fn GetTitle(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        dup(&self.node.label)
    }

    fn GetIcon(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetToolTip(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        Err(E_NOTIMPL.into())
    }

    fn GetState(&self, _items: Ref<'_, IShellItemArray>, _slow: BOOL) -> windows_core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    /// One process for the whole selection.
    fn Invoke(&self, items: Ref<'_, IShellItemArray>, _pbc: Ref<'_, IBindCtx>) -> windows_core::Result<()> {
        let Some(line) = &self.node.command else { return Ok(()) };
        let Some((exe, args)) = command::parse(line) else { return Ok(()) };
        let files = items.as_ref().map(paths).unwrap_or_default();
        Process::new(exe)
            .args(args)
            .args(files)
            .spawn()
            .map(|_| ())
            .map_err(|e| windows_core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(if self.node.children.is_empty() { ECF_DEFAULT.0 as u32 } else { ECF_HASSUBCOMMANDS.0 as u32 })
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Ok(enumerate(&self.node.children))
    }
}

// ---- a line between groups ------------------------------------------------------

#[implement(IExplorerCommand)]
struct Separator {
    _live: Live,
}

impl IExplorerCommand_Impl for Separator_Impl {
    fn GetTitle(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        dup("")
    }

    fn GetIcon(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetToolTip(&self, _items: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        Err(E_NOTIMPL.into())
    }

    fn GetState(&self, _items: Ref<'_, IShellItemArray>, _slow: BOOL) -> windows_core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(&self, _items: Ref<'_, IShellItemArray>, _pbc: Ref<'_, IBindCtx>) -> windows_core::Result<()> {
        Ok(())
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(ECF_ISSEPARATOR.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

// ---- the list of entries Explorer walks ----------------------------------------

#[implement(IEnumExplorerCommand)]
struct Commands {
    items: Vec<IExplorerCommand>,
    next: Cell<usize>,
    _live: Live,
}

impl IEnumExplorerCommand_Impl for Commands_Impl {
    fn Next(&self, celt: u32, out: *mut Option<IExplorerCommand>, fetched: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let mut n = 0usize;
        while n < celt as usize {
            let Some(item) = self.items.get(self.next.get()) else { break };
            unsafe { out.add(n).write(Some(item.clone())) };
            self.next.set(self.next.get() + 1);
            n += 1;
        }
        if !fetched.is_null() {
            unsafe { *fetched = n as u32 };
        }
        if n == celt as usize {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> windows_core::Result<()> {
        self.next.set((self.next.get() + celt as usize).min(self.items.len()));
        Ok(())
    }

    fn Reset(&self) -> windows_core::Result<()> {
        self.next.set(0);
        Ok(())
    }

    fn Clone(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Ok(Commands { items: self.items.clone(), next: Cell::new(self.next.get()), _live: Live::new() }
            .into())
    }
}

// ---- the class factory and the DLL's exports ------------------------------------

#[implement(IClassFactory)]
struct Factory {
    /// The classic menu's handler (`context_menu::CLSID`) or the command.
    context_menu: bool,
    _live: Live,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        if self.context_menu {
            let handler: IUnknown = crate::context_menu::Handler::new().into();
            return unsafe { handler.query(iid, object) }.ok();
        }
        let root: IExplorerCommand =
            Root { nodes: RefCell::new(Vec::new()), icon: RefCell::new(None), _live: Live::new() }.into();
        unsafe { root.query(iid, object) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> windows_core::Result<()> {
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    let context_menu = *clsid == crate::context_menu::CLSID;
    if *clsid != CLSID && !context_menu {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory { context_menu, _live: Live::new() }.into();
    factory.query(iid, object)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if LIVE.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
