//! Drag a staged result out of the window using an OLE CF_HDROP data object.

use std::cell::Cell;
use std::path::Path;

use mory_core::{MoryError, MoryResult};
use windows::core::{implement, BOOL, HRESULT};
use windows::Win32::Foundation::{
    GlobalFree, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL,
    E_OUTOFMEMORY, E_POINTER, OLE_E_ADVISENOTSUPPORTED, S_FALSE,
};
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA,
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_HDROP, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};

use crate::clipboard::build_cf_hdrop;

struct OleScope;

impl OleScope {
    fn init() -> windows::core::Result<Self> {
        unsafe {
            OleInitialize(None)?;
        }
        Ok(Self)
    }
}

impl Drop for OleScope {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}

#[implement(IDataObject)]
struct DragDataObject {
    buffer: Vec<u8>,
    format: FORMATETC,
}

impl IDataObject_Impl for DragDataObject_Impl {
    fn GetData(&self, request: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let requested = unsafe { *request };
        if requested.cfFormat != CF_HDROP.0 || requested.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
            return Err(DV_E_FORMATETC.into());
        }
        let global = unsafe { GlobalAlloc(GMEM_MOVEABLE, self.buffer.len())? };
        let ptr = unsafe { GlobalLock(global) };
        if ptr.is_null() {
            unsafe {
                let _ = GlobalFree(Some(global));
            }
            return Err(E_OUTOFMEMORY.into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(self.buffer.as_ptr(), ptr.cast::<u8>(), self.buffer.len());
            let _ = GlobalUnlock(global);
        }
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: global },
            pUnkForRelease: core::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryGetData(&self, request: *const FORMATETC) -> HRESULT {
        let requested = unsafe { *request };
        if requested.cfFormat == CF_HDROP.0 && requested.tymed & TYMED_HGLOBAL.0 as u32 != 0 {
            HRESULT(0)
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }

    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        Ok(IEnumFORMATETC::from(FormatEnum { format: self.format, consumed: Cell::new(false) }))
    }

    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: windows::core::Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[implement(IEnumFORMATETC)]
struct FormatEnum {
    format: FORMATETC,
    consumed: Cell<bool>,
}

impl IEnumFORMATETC_Impl for FormatEnum_Impl {
    fn Next(&self, count: u32, out: *mut FORMATETC, fetched: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let available = count > 0 && !self.consumed.get();
        if available {
            unsafe {
                *out = self.format;
            }
            self.consumed.set(true);
        }
        if !fetched.is_null() {
            unsafe {
                *fetched = u32::from(available);
            }
        }
        if available && count == 1 {
            HRESULT(0)
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, count: u32) -> windows::core::Result<()> {
        if count == 0 {
            return Ok(());
        }
        if self.consumed.replace(true) || count > 1 {
            Err(S_FALSE.into())
        } else {
            Ok(())
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.consumed.set(false);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        Ok(IEnumFORMATETC::from(FormatEnum { format: self.format, consumed: Cell::new(self.consumed.get()) }))
    }
}

#[implement(IDropSource)]
struct DragDropSource;

impl IDropSource_Impl for DragDropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            HRESULT(0)
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Starts a copy-only drag on the window's own UI thread. Windows gives mouse
/// capture only to the thread whose window took the button press, so a drag
/// started on a spare thread never sees the held button and ends at once.
/// DoDragDrop runs its own message loop there, so the window keeps painting.
pub fn begin_drag(app: &tauri::AppHandle, path: &Path) -> MoryResult<()> {
    let buffer = build_cf_hdrop(&[path.to_path_buf()])?;
    app.run_on_main_thread(move || run_drag(buffer))
        .map_err(|e| MoryError::Other(format!("could not start drag: {e}")))
}

fn run_drag(buffer: Vec<u8>) {
    let _ole = match OleScope::init() {
        Ok(ole) => ole,
        Err(error) => {
            tracing::error!("OLE drag initialization failed: {error}");
            return;
        }
    };
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let data: IDataObject = DragDataObject { buffer, format }.into();
    let source: IDropSource = DragDropSource.into();
    let mut effect = DROPEFFECT_NONE;
    let result = unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) };
    if result.is_err() {
        tracing::warn!("OLE drag failed: {result}");
    }
    drop(data);
    drop(source);
}
