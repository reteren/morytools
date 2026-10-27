//! HEIC / HEIF and AVIF through Windows Imaging Component: the codecs come
//! with Windows or the free Store extensions, so nothing (libheif, dav1d) has
//! to be bundled. A missing codec is `CodecMissing`, which the UI explains.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use image::RgbaImage;
use mory_core::{media, MoryError, MoryResult};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GENERIC_READ, WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_UNKNOWNIMAGEFORMAT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

/// The first image of `path`, straight RGBA, turned as stored.
pub fn decode(path: &Path) -> MoryResult<RgbaImage> {
    // WIC does not resolve a relative path against the current folder.
    let absolute = std::path::absolute(path)?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().chain([0]).collect();
    let fail = |e: windows::core::Error| {
        if e.code() == WINCODEC_ERR_COMPONENTNOTFOUND || e.code() == WINCODEC_ERR_UNKNOWNIMAGEFORMAT {
            MoryError::CodecMissing(media::extension(path))
        } else {
            MoryError::Image(format!("Windows codec: {e}"))
        }
    };
    // SAFETY: COM calls on interfaces created here; the buffer outlives
    // CopyPixels and has exactly stride × height bytes.
    unsafe {
        // Already initialised on this thread (in another mode) is fine.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(fail)?;
        let frame = decoder.GetFrame(0).map_err(fail)?;
        let converter = factory.CreateFormatConverter().map_err(fail)?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(fail)?;
        let (mut w, mut h) = (0u32, 0u32);
        converter.GetSize(&mut w, &mut h).map_err(fail)?;
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        converter.CopyPixels(std::ptr::null(), w * 4, &mut pixels).map_err(fail)?;
        RgbaImage::from_raw(w, h, pixels).ok_or_else(|| MoryError::Image("Windows codec: bad buffer".into()))
    }
}
