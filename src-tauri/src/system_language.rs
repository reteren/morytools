//! Windows display languages for the `"system"` language setting.

/// Preferred Windows UI languages as BCP-47 tags, in priority order.
#[cfg(windows)]
pub fn system_ui_languages() -> Vec<String> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    let mut count = 0u32;
    let mut chars = 0u32;
    // SAFETY: A missing buffer asks Windows for the required UTF-16 length.
    let sized =
        unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut chars).is_ok() };
    if !sized || chars == 0 {
        return Vec::new();
    }

    let mut buf = vec![0u16; chars as usize];
    // SAFETY: The buffer has the exact length reported by the sizing call.
    let filled = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(buf.as_mut_ptr())), &mut chars)
            .is_ok()
    };
    if !filled {
        return Vec::new();
    }

    buf.split(|unit| *unit == 0).filter(|tag| !tag.is_empty()).map(String::from_utf16_lossy).collect()
}

#[cfg(not(windows))]
pub fn system_ui_languages() -> Vec<String> {
    Vec::new()
}

/// The strings Rust shows itself (Explorer menu, quick actions) in the
/// language of a `general.language` setting.
pub fn texts(language: &str) -> mory_core::i18n::Texts {
    mory_core::i18n::Texts::new(mory_core::i18n::resolve(language, &system_ui_languages()))
}
