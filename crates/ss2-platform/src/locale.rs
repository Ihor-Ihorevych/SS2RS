//! The language the system is set to (T10-085), for the game's locale when the player has chosen none.
//!
//! On Windows it is the abbreviated language name of the user's locale (`ENU`, `DEU`), which is what the original asks
//! for and names its language folders by. Elsewhere it is the language of `LC_ALL`, `LC_MESSAGES` or `LANG` (`de` of
//! `de_DE.UTF-8`). Both are lower case.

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
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .and_then(|value| language_of(&value))
}

/// The language of a POSIX locale name; `None` for `C`, `POSIX` and anything that names no language.
#[cfg_attr(windows, allow(dead_code))]
fn language_of(locale: &str) -> Option<String> {
    let language = locale.split(['_', '.', '@', '-']).next()?;
    ((2..=3).contains(&language.len()) && language.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| language.to_ascii_lowercase())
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
        assert_eq!(language_of("C"), None);
        assert_eq!(language_of("POSIX"), None);
        assert_eq!(language_of(""), None);
    }
}
