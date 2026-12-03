//! The system's display languages for the `"system"` language setting.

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

/// Preferred macOS languages as BCP-47 tags, in priority order.
#[cfg(target_os = "macos")]
pub fn system_ui_languages() -> Vec<String> {
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
    out.map(|o| apple_languages(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// The tags of a printed list: `(\n    "ru-RU",\n    en\n)`.
#[cfg(any(target_os = "macos", test))]
fn apple_languages(text: &str) -> Vec<String> {
    text.split(['(', ')', ',', '\n'])
        .map(|tag| tag.trim().trim_matches('"').to_string())
        .filter(|tag| !tag.is_empty())
        .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_ui_languages() -> Vec<String> {
    Vec::new()
}

/// The strings Rust shows itself (Explorer menu, quick actions) in the
/// language of a `general.language` setting.
pub fn texts(language: &str) -> mory_core::i18n::Texts {
    mory_core::i18n::Texts::new(mory_core::i18n::resolve(language, &system_ui_languages()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_macos_prints() {
        assert_eq!(
            apple_languages("(\n    \"ru-RU\",\n    \"zh-Hans-CN\",\n    en\n)\n"),
            ["ru-RU", "zh-Hans-CN", "en"]
        );
        assert!(apple_languages("").is_empty());
    }
}
