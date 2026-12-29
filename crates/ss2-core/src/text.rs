//! Reading a text file of the install in whatever way it is stored (T10-169).
//!
//! The original opens a text file and looks at its first bytes (`ReadTextHeader_t`): `FF FE` is UTF-16 with the low byte first,
//! `FE FF` UTF-16 with the high byte first, `EF BB BF` UTF-8, and anything else is read byte by byte as ASCII. A copy in another
//! language therefore keeps its texts in UTF-16 or in UTF-8 with the mark, as the engine's strings are Unicode and its fonts are
//! indexed by Unicode code points (`docs/re/fnt.md`). It has no code page: a byte above 0x7E of a file with no mark comes out as a
//! control character there.
//!
//! [`decode_text`] reads the same three marks. **Stand-in:** for a file with no mark, UTF-8 when it is valid (what the
//! English files and our own tables are), else Windows-1252, so that the four `.dsc` and one `.nfo` of the retail install that are
//! in an 8-bit code page show their accents instead of a replacement character (the original shows nothing for them). Which code
//! page a pack in Russian or Polish would use is not known, so none is guessed: such a file should carry a mark.
//!
//! **Since T10-197** a Russian (or other Cyrillic) edition's files are read as Windows-1251 when that is told: [`EightBitPage`] says
//! which code page a file with no mark and no UTF-8 is read in, [`decode_text_in`] reads with it, and
//! [`EightBitPage::for_locale`] and [`EightBitPage::for_path`] tell it from a language or from where the file lies. Without a hint
//! the page stays Windows-1252, so every file that was read before is read as it was.

/// How the bytes of a text file are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    /// `EF BB BF` and UTF-8.
    Utf8Marked,
    /// No mark, valid UTF-8 (plain ASCII included).
    Utf8,
    /// `FF FE` and UTF-16, the low byte first.
    Utf16Le,
    /// `FE FF` and UTF-16, the high byte first.
    Utf16Be,
    /// No mark and not UTF-8: one byte a character, in the code page asked for ([`EightBitPage`], Windows-1252 by default).
    EightBit,
}

/// The code page of a text file that has no mark and is not UTF-8 (one byte a character).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EightBitPage {
    /// Windows-1252: Western European, what the retail install's few 8-bit files use. The default.
    #[default]
    Windows1252,
    /// Windows-1251: Russian, Ukrainian, Belarusian and Bulgarian.
    Windows1251,
}

/// The language codes (the folder names of `Locales/` and the system's short codes) whose 8-bit files are Windows-1251. Lower
/// case. Macedonian and Serbian are left out: they use other scripts as well, and a guess would turn a Latin file into Cyrillic.
const CYRILLIC_CODES: [&str; 12] = [
    "rus",
    "ru",
    "russian",
    "ukr",
    "uk",
    "ukrainian",
    "bel",
    "be",
    "belarusian",
    "bul",
    "bg",
    "bulgarian",
];

impl EightBitPage {
    /// The page of the language `locale` (a folder name of `Locales/` such as `rus`, or a system tag such as `ru-RU`); Windows-1252
    /// for any other and for none.
    #[must_use]
    pub fn for_locale(locale: &str) -> Self {
        let lower = locale.trim().to_ascii_lowercase();
        let code = lower.split(['-', '_', '.']).next().unwrap_or_default();
        if CYRILLIC_CODES.contains(&code) {
            Self::Windows1251
        } else {
            Self::Windows1252
        }
    }

    /// The page a file's place says, or `None` when it says nothing: the file is under `Locales/<language>/` (that language's page),
    /// or in a folder named by a Cyrillic language code, or its name ends in `_rus` (`Game_RUS.tbl`, `ReadMe_RUS.html`) or the
    /// code of another Cyrillic language. `path` may use either separator and any case.
    #[must_use]
    pub fn for_path(path: &str) -> Option<Self> {
        let lower = path.to_ascii_lowercase();
        let parts: Vec<&str> = lower.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        let (file, folders) = parts.split_last()?;
        if let Some(at) = folders.iter().position(|p| *p == "locales")
            && let Some(language) = folders.get(at + 1)
        {
            return Some(Self::for_locale(language));
        }
        if folders.iter().any(|p| CYRILLIC_CODES.contains(p)) {
            return Some(Self::Windows1251);
        }
        let stem = file.rsplit_once('.').map_or(*file, |(stem, _)| stem);
        let (_, code) = stem.rsplit_once(['_', '-'])?;
        CYRILLIC_CODES.contains(&code).then_some(Self::Windows1251)
    }
}

/// Windows-1251 from 0x80 to 0xBF (0xC0 to 0xFF are the letters `А` to `я` in order). The one byte it leaves open, 0x98, stays the
/// control character of that number, as in Windows-1252 above.
const CP1251_HIGH: [char; 64] = [
    '\u{402}', '\u{403}', '\u{201A}', '\u{453}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{20AC}', '\u{2030}', '\u{409}', '\u{2039}', '\u{40A}', '\u{40C}', '\u{40B}', '\u{40F}',
    '\u{452}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{98}', '\u{2122}', '\u{459}', '\u{203A}', '\u{45A}', '\u{45C}', '\u{45B}', '\u{45F}',
    '\u{A0}', '\u{40E}', '\u{45E}', '\u{408}', '\u{A4}', '\u{490}', '\u{A6}', '\u{A7}', '\u{401}',
    '\u{A9}', '\u{404}', '\u{AB}', '\u{AC}', '\u{AD}', '\u{AE}', '\u{407}', '\u{B0}', '\u{B1}',
    '\u{406}', '\u{456}', '\u{491}', '\u{B5}', '\u{B6}', '\u{B7}', '\u{451}', '\u{2116}',
    '\u{454}', '\u{BB}', '\u{458}', '\u{405}', '\u{455}', '\u{457}',
];

fn eight_bit_char(byte: u8, page: EightBitPage) -> char {
    match (page, byte) {
        (EightBitPage::Windows1252, 0x80..=0x9F) => CP1252_HIGH[usize::from(byte - 0x80)],
        (EightBitPage::Windows1251, 0x80..=0xBF) => CP1251_HIGH[usize::from(byte - 0x80)],
        (EightBitPage::Windows1251, 0xC0..=0xFF) => {
            char::from_u32(0x410 + u32::from(byte - 0xC0)).unwrap_or('\u{FFFD}')
        }
        _ => char::from(byte),
    }
}

/// How `bytes` are stored, and where the text starts.
#[must_use]
pub fn sniff_text(bytes: &[u8]) -> (TextEncoding, usize) {
    match bytes {
        [0xFF, 0xFE, ..] => (TextEncoding::Utf16Le, 2),
        [0xFE, 0xFF, ..] => (TextEncoding::Utf16Be, 2),
        [0xEF, 0xBB, 0xBF, ..] => (TextEncoding::Utf8Marked, 3),
        _ if std::str::from_utf8(bytes).is_ok() => (TextEncoding::Utf8, 0),
        _ => (TextEncoding::EightBit, 0),
    }
}

/// The characters of Windows-1252 from 0x80 to 0x9F (the bytes it leaves open stay the control character of that number).
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

/// The text of a file: its mark (if any) taken off, the bytes read as the mark says; see the module. Never fails: a piece that
/// does not fit its encoding (a lone half of a UTF-16 pair) becomes U+FFFD, and an odd last byte of UTF-16 is dropped.
#[must_use]
pub fn decode_text(bytes: &[u8]) -> String {
    decode_text_in(bytes, EightBitPage::Windows1252)
}

/// [`decode_text`] with the code page a file that has no mark and is not UTF-8 is read in (T10-197). A mark, and valid UTF-8, win over
/// the page.
#[must_use]
pub fn decode_text_in(bytes: &[u8], page: EightBitPage) -> String {
    let (encoding, skip) = sniff_text(bytes);
    let body = &bytes[skip..];
    match encoding {
        TextEncoding::Utf8Marked | TextEncoding::Utf8 => String::from_utf8_lossy(body).into_owned(),
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let little = encoding == TextEncoding::Utf16Le;
            let units: Vec<u16> = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| {
                    if little {
                        u16::from_le_bytes(c)
                    } else {
                        u16::from_be_bytes(c)
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        TextEncoding::EightBit => body.iter().map(|&b| eight_bit_char(b, page)).collect(),
    }
}

/// `bytes` as UTF-8 bytes when they are a file with no mark that is not UTF-8 and `page` is not Windows-1252, so that every later
/// reader, which takes Windows-1252 for such a file, reads the letters right; `None` for any other file (it is read as it is).
#[must_use]
pub fn recode_to_utf8(bytes: &[u8], page: EightBitPage) -> Option<Vec<u8>> {
    (page != EightBitPage::Windows1252 && sniff_text(bytes).0 == TextEncoding::EightBit)
        .then(|| decode_text_in(bytes, page).into_bytes())
}

/// The lines of a text the way the original cuts them: at a CR, at an LF, and at a CR LF or LF CR pair as one break (a file from a
/// Macintosh, with a lone CR, has lines too). A trailing break gives no empty last line.
pub fn text_lines(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= bytes.len() {
            return None;
        }
        let start = at;
        while at < bytes.len() && bytes[at] != b'\r' && bytes[at] != b'\n' {
            at += 1;
        }
        let end = at;
        if at < bytes.len() {
            let first = bytes[at];
            at += 1;
            // A pair of the two different breaks is one.
            if at < bytes.len() && (bytes[at] == b'\r' || bytes[at] == b'\n') && bytes[at] != first
            {
                at += 1;
            }
        }
        Some(&text[start..end])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        let mut out = if little {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            out.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        out
    }

    #[test]
    fn the_three_marks_are_read_as_the_original_reads_them() {
        let text = "Привет, Zażółć gęślą jaźń, Grüße\r\n";
        assert_eq!(decode_text(&utf16(text, true)), text);
        assert_eq!(decode_text(&utf16(text, false)), text);
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend(text.as_bytes());
        assert_eq!(decode_text(&marked), text);
        assert_eq!(sniff_text(&marked), (TextEncoding::Utf8Marked, 3));
        assert_eq!(decode_text(text.as_bytes()), text);
        assert_eq!(sniff_text(b"plain"), (TextEncoding::Utf8, 0));
        assert_eq!(decode_text(b""), "");
    }

    #[test]
    fn a_file_with_no_mark_and_no_utf8_is_one_byte_a_character() {
        // The accents of the retail install's 8-bit files, and the quotes of Windows-1252.
        let bytes = b"Caf\xE9 f\xFCr \x93Sam\x94 \x96 caf\xE9";
        assert_eq!(sniff_text(bytes).0, TextEncoding::EightBit);
        assert_eq!(
            decode_text(bytes),
            "Caf\u{e9} f\u{fc}r \u{201C}Sam\u{201D} \u{2013} caf\u{e9}"
        );
    }

    #[test]
    fn a_broken_file_reads_with_what_it_has() {
        // An odd last byte and a lone half of a pair.
        let mut bytes = utf16("ab", true);
        bytes.push(0x41);
        assert_eq!(decode_text(&bytes), "ab");
        let mut lone = vec![0xFF, 0xFE, 0x3D, 0xD8];
        lone.extend([0x61, 0x00]);
        assert_eq!(decode_text(&lone), "\u{FFFD}a");
        // A mark and nothing after it.
        assert_eq!(decode_text(&[0xFF, 0xFE]), "");
        assert_eq!(decode_text(&[0xFE]), "\u{fe}");
    }

    /// What a Russian edition's file is: the bytes Windows-1251 gives for the letters, which are not UTF-8.
    fn russian_1251(text: &str) -> Vec<u8> {
        text.chars()
            .map(|c| match c {
                'А'..='я' => (c as u32 - 0x410 + 0xC0) as u8,
                'Ё' => 0xA8,
                'ё' => 0xB8,
                '№' => 0xB9,
                '«' => 0xAB,
                '»' => 0xBB,
                '\u{2014}' => 0x97,
                c => u8::try_from(c as u32).unwrap(),
            })
            .collect()
    }

    #[test]
    fn windows_1251_reads_the_russian_letters_the_way_the_page_has_them() {
        // Known bytes of the page: "Привет" is CF F0 E8 E2 E5 F2, and the two letters that sit apart from the run.
        assert_eq!(
            decode_text_in(b"\xCF\xF0\xE8\xE2\xE5\xF2", EightBitPage::Windows1251),
            "Привет"
        );
        assert_eq!(
            decode_text_in(
                &[0xA8, 0xB8, 0xB9, 0xAB, 0xBB, 0x97],
                EightBitPage::Windows1251
            ),
            "Ёё№«»\u{2014}"
        );
        // The whole run of letters, in order, and the whole table once: no byte is lost or doubled.
        let bytes: Vec<u8> = (0xC0..=0xFF).collect();
        assert_eq!(
            decode_text_in(&bytes, EightBitPage::Windows1251),
            "АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя"
        );
        let table: Vec<char> = (0x80..=0xFF)
            .map(|b| eight_bit_char(b, EightBitPage::Windows1251))
            .collect();
        let mut distinct = table.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 128, "every byte is a character of its own");
        // The same bytes are other letters in Windows-1252: that is the fault this page fixes.
        assert_eq!(decode_text(b"\xCF\xF0\xE8"), "\u{cf}\u{f0}\u{e8}");
        // ASCII is the same, and a mark or valid UTF-8 beats the page.
        assert_eq!(
            decode_text_in(b"key=Text\n", EightBitPage::Windows1251),
            "key=Text\n"
        );
        assert_eq!(
            decode_text_in("Привет".as_bytes(), EightBitPage::Windows1251),
            "Привет"
        );
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend("Мир".as_bytes());
        assert_eq!(decode_text_in(&marked, EightBitPage::Windows1251), "Мир");
        assert_eq!(
            russian_1251("Привет, Ёё!").len(),
            "Привет, Ёё!".chars().count()
        );
        assert_eq!(
            decode_text_in(&russian_1251("Привет, Ёё!"), EightBitPage::Windows1251),
            "Привет, Ёё!"
        );
    }

    #[test]
    fn the_page_comes_from_the_language_or_from_where_the_file_lies() {
        use EightBitPage::{Windows1251 as W51, Windows1252 as W52};
        for locale in [
            "rus", "RUS", "ru", "ru-RU", "ru_RU", "ukr", "uk-UA", "bel", "bul", " rus ",
        ] {
            assert_eq!(EightBitPage::for_locale(locale), W51, "{locale}");
        }
        for locale in ["", "deu", "enu", "fra", "pol", "rustic", "english", "ruby"] {
            assert_eq!(EightBitPage::for_locale(locale), W52, "{locale}");
        }
        let path = EightBitPage::for_path;
        assert_eq!(path("Content/SeriousSam2/Locales/rus/Game.tbl"), Some(W51));
        assert_eq!(
            path("content\\serioussam2\\LOCALES\\RUS\\Content\\x.dsc"),
            Some(W51)
        );
        // A folder of another language says Windows-1252, even in an edition that also has a Russian one.
        assert_eq!(path("Content/SeriousSam2/Locales/deu/Game.tbl"), Some(W52));
        assert_eq!(
            path("Content/SeriousSam2/Movies/rus/1_1_intro.srt"),
            Some(W51)
        );
        assert_eq!(path("ReadMe_RUS.html"), Some(W51));
        assert_eq!(path("Content/SeriousSam2/Locales/Game_rus.tbl"), Some(W51));
        assert_eq!(path("Content/SeriousSam2/Locales/Game_deu.tbl"), None);
        assert_eq!(path("Content/SeriousSam2/Levels/a.dsc"), None);
        assert_eq!(
            path("cirrus.txt"),
            None,
            "a name that merely ends in the letters"
        );
        assert_eq!(path(""), None);
        assert_eq!(path("rus"), None, "a file called rus is no folder");
    }

    #[test]
    fn recoding_changes_only_a_file_that_would_be_read_wrong() {
        let russian = russian_1251("Здравствуй");
        let page = EightBitPage::Windows1251;
        assert_eq!(
            recode_to_utf8(&russian, page),
            Some("Здравствуй".as_bytes().to_vec())
        );
        assert_eq!(recode_to_utf8(&russian, EightBitPage::Windows1252), None);
        assert_eq!(recode_to_utf8(b"plain ascii", page), None);
        assert_eq!(recode_to_utf8("Здравствуй".as_bytes(), page), None);
        assert_eq!(recode_to_utf8(&utf16("ab", true), page), None);
        // What came out reads the same through the plain reader, which is why later readers need no hint.
        let out = recode_to_utf8(&russian, page).unwrap();
        assert_eq!(decode_text(&out), "Здравствуй");
    }

    #[test]
    fn lines_end_at_cr_lf_or_either_pair() {
        let lines = |t| text_lines(t).collect::<Vec<_>>();
        assert_eq!(lines("a\r\nb\nc\rd\n\re"), ["a", "b", "c", "d", "e"]);
        assert_eq!(lines("a\n\nb"), ["a", "", "b"]);
        assert_eq!(lines("a\r\r\nb"), ["a", "", "b"]);
        assert_eq!(lines("a\n"), ["a"]);
        assert!(lines("").is_empty());
    }
}
