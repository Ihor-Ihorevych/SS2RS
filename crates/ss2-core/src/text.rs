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
    /// No mark and not UTF-8: one byte a character, Windows-1252.
    EightBit,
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
        TextEncoding::EightBit => body
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => CP1252_HIGH[usize::from(b - 0x80)],
                _ => char::from(b),
            })
            .collect(),
    }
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
