//! The language the system is set to (T10-085), for the game's locale when the player has chosen none.
//!
//! On Windows it is the abbreviated language name of the user's locale (`ENU`, `DEU`), which is what the original asks
//! for and names its language folders by. Android is asked for its language tag (`de-DE`, T10-175: an app has none of the variables);
//! elsewhere it is the language of `LC_ALL`, `LC_MESSAGES` or `LANG` (`de` of `de_DE.UTF-8`). All are lower case.

/// The system's language, or `None` when it does not say.
#[cfg(windows)]
#[must_use]
pub fn system_language() -> Option<String> {
    win32::abbreviated_language()
}

/// The system's language, or `None` when it does not say.
#[cfg(not(windows))]
#[must_use]
pub fn system_language() -> Option<String> {
    if let Some(tag) = crate::system_ui::system_ui().and_then(|ui| ui.language()) {
        return language_of(&tag);
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .and_then(|value| language_of(&value))
}

/// The language of a POSIX locale name or a language tag; `None` for `C`, `POSIX` and anything that names no language. A language the Windows abbreviation does
/// not begin with the letters of (`zh`, `ja`, `ko`, `nb`) is given as the Windows one, since a language folder is named like that (T10-169).
#[cfg_attr(windows, allow(dead_code))]
fn language_of(locale: &str) -> Option<String> {
    let mut parts = locale.split(['_', '.', '@', '-']);
    let language = parts.next()?;
    if !((2..=3).contains(&language.len()) && language.chars().all(|c| c.is_ascii_alphabetic())) {
        return None;
    }
    let language = language.to_ascii_lowercase();
    // "Undetermined", a tag's word for none.
    if language == "und" {
        return None;
    }
    let traditional = parts
        .next()
        .is_some_and(|r| ["tw", "hk", "mo", "hant"].contains(&r.to_ascii_lowercase().as_str()));
    Some(
        match language.as_str() {
            "zh" if traditional => "cht",
            "zh" => "chs",
            "ja" => "jpn",
            "ko" => "kor",
            "nb" | "nn" => "nor",
            other => other,
        }
        .to_owned(),
    )
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use windows_sys::Win32::Globalization::{
        GetLocaleInfoW, LOCALE_SABBREVLANGNAME, LOCALE_USER_DEFAULT,
    };

    pub(super) fn abbreviated_language() -> Option<String> {
        let mut name = [0u16; 10];
        // SAFETY: the buffer is writable for the length passed with it.
        let length = unsafe {
            GetLocaleInfoW(
                LOCALE_USER_DEFAULT,
                LOCALE_SABBREVLANGNAME,
                name.as_mut_ptr(),
                name.len() as i32,
            )
        };
        // The length counts the closing zero.
        let length = usize::try_from(length).ok()?.checked_sub(1)?;
        let name = String::from_utf16_lossy(name.get(..length)?);
        (!name.is_empty()).then(|| name.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_posix_locale_names_its_language() {
        assert_eq!(language_of("de_DE.UTF-8").as_deref(), Some("de"));
        assert_eq!(language_of("FR").as_deref(), Some("fr"));
        // The languages whose Windows abbreviation does not start with their two letters.
        assert_eq!(language_of("zh_CN.UTF-8").as_deref(), Some("chs"));
        assert_eq!(language_of("zh_TW.UTF-8").as_deref(), Some("cht"));
        assert_eq!(language_of("ja_JP").as_deref(), Some("jpn"));
        assert_eq!(language_of("ko").as_deref(), Some("kor"));
        assert_eq!(language_of("nb_NO").as_deref(), Some("nor"));
        assert_eq!(language_of("ru_RU.UTF-8").as_deref(), Some("ru"));
        // Android's tags.
        assert_eq!(language_of("ru-RU").as_deref(), Some("ru"));
        assert_eq!(language_of("zh-Hans-CN").as_deref(), Some("chs"));
        assert_eq!(language_of("zh-Hant-TW").as_deref(), Some("cht"));
        assert_eq!(language_of("fil-PH").as_deref(), Some("fil"));
        assert_eq!(language_of("und"), None);
        assert_eq!(language_of("C"), None);
        assert_eq!(language_of("POSIX"), None);
        assert_eq!(language_of(""), None);
    }
}
