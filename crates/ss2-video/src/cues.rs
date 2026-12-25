//! The timed text files that go with a movie: `.srt` subtitles (which also schedule the voice-over sounds) and `.crt`
//! credits (T06-011, `docs/re/misc-types.md`).
//!
//! Both are SubRip-style cues:
//!
//! ```text
//! 1
//! 00:00:13,914 --> 00:00:17,584
//! <B sound="Content/SeriousSam2/Sounds/Netricsa/NG_Hi_Sam_No_No.wav">Hi Sam! No no, don't look around.
//! ```
//!
//! The `<B ...>` tag is the only markup and has no closing tag; its attribute is `sound` (a voice-over played with the
//! cue) in `.srt` files and `pos="x,y"` (a place on the 640 by 480 screen of the original) in `.crt` files. Cues are found
//! by their time line, not by blank lines: a cue's text may hold a blank line, and an index may repeat.

/// One cue of a subtitle or credits file.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// When the cue starts, in seconds from the start of the movie.
    pub start: f64,
    /// When it ends.
    pub end: f64,
    /// The text, without the tag, lines joined by `\n`, trailing blank lines removed.
    pub text: String,
    /// The voice-over sound the cue plays when it starts (an install path), if it names one.
    pub sound: Option<String>,
    /// Where the credits draw the cue, on the original's 640 by 480 screen, if the cue says.
    pub pos: Option<(f32, f32)>,
}

/// Read the cues of a file's bytes as `ss2_vfs::decode_text` does: UTF-16 or UTF-8 by the byte-order mark, else UTF-8, or Windows-1252 when it is not UTF-8.
/// Lines that belong to no cue are ignored; the cues come back in the order of the file.
#[must_use]
pub fn parse_cues(bytes: &[u8]) -> Vec<Cue> {
    let text = ss2_vfs::decode_text(bytes);
    let lines: Vec<&str> = ss2_vfs::text_lines(&text).collect();
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((start, end)) = parse_time_line(lines[i]) else {
            i += 1;
            continue;
        };
        i += 1;
        let mut body = Vec::new();
        while i < lines.len() {
            // The next cue begins with its index line, then its time line.
            if parse_time_line(lines[i]).is_some() {
                break;
            }
            if i + 1 < lines.len()
                && lines[i].trim().bytes().all(|b| b.is_ascii_digit())
                && !lines[i].trim().is_empty()
                && parse_time_line(lines[i + 1]).is_some()
            {
                break;
            }
            body.push(lines[i]);
            i += 1;
        }
        while body.last().is_some_and(|l| l.trim().is_empty()) {
            body.pop();
        }
        let joined = body.join("\n");
        let (sound, pos, text) = split_tag(&joined);
        cues.push(Cue {
            start,
            end,
            text,
            sound,
            pos,
        });
    }
    cues
}

/// `HH:MM:SS,mmm --> HH:MM:SS,mmm`.
fn parse_time_line(line: &str) -> Option<(f64, f64)> {
    let (a, b) = line.split_once("-->")?;
    Some((parse_time(a)?, parse_time(b)?))
}

fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim();
    let (hms, ms) = s.split_once([',', '.'])?;
    let mut parts = hms.split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let sec: u32 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() || m >= 60 || sec >= 60 {
        return None;
    }
    let ms: u32 = ms.trim().parse().ok()?;
    Some(f64::from(h) * 3600.0 + f64::from(m) * 60.0 + f64::from(sec) + f64::from(ms) / 1000.0)
}

/// Take the leading `<B ...>` tag off a cue's text (and any other tag left in it).
fn split_tag(body: &str) -> (Option<String>, Option<(f32, f32)>, String) {
    let mut sound = None;
    let mut pos = None;
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        let Some(close) = after.find('>') else {
            // Not a tag after all: keep the text.
            out.push_str(after);
            rest = "";
            break;
        };
        let tag = &after[1..close];
        if tag.starts_with(['B', 'b']) && tag[1..].starts_with([' ', '\t']) {
            if let Some(v) = attribute(tag, "sound") {
                sound.get_or_insert(v.to_owned());
            }
            if let Some(v) = attribute(tag, "pos") {
                pos = pos.or_else(|| parse_pos(v));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    (sound, pos, out.trim().to_owned())
}

/// The value of `name="..."` inside a tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

fn parse_pos(v: &str) -> Option<(f32, f32)> {
    let (x, y) = v.split_once(',')?;
    let (x, y): (f32, f32) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
    // `nan` and `inf` read as numbers but are no place on a screen.
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// The path of the subtitle file that belongs to a movie: the movie's name with `.srt`, in the folder above the movie's
/// (`Movies/Ntsc/1_1_intro.ogv` goes with `Movies/1_1_intro.srt`). `extension` is `"srt"` or `"crt"`.
#[must_use]
pub fn companion_path(movie: &str, extension: &str) -> Option<String> {
    let movie = movie.replace('\\', "/");
    let (dir, file) = movie.rsplit_once('/')?;
    let (stem, _) = file.rsplit_once('.')?;
    let parent = dir.rsplit_once('/').map_or("", |(p, _)| p);
    if parent.is_empty() {
        Some(format!("{stem}.{extension}"))
    } else {
        Some(format!("{parent}/{stem}.{extension}"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_place_that_is_not_a_number_is_no_place() {
        for pos in ["nan,1", "1,inf", "-inf,-inf"] {
            let file = format!("00:00:01,000 --> 00:00:02,000\n<B pos=\"{pos}\">x\n");
            assert_eq!(super::parse_cues(file.as_bytes())[0].pos, None, "{pos}");
        }
    }

    use super::*;

    const SAMPLE: &str = "\u{feff}1\r\n00:00:13,914 --> 00:00:17,584\r\n<B sound=\"Content/SeriousSam2/Sounds/Netricsa/NG_Hi_Sam_No_No.wav\">Hi Sam! No no, don't look around.\r\nIt's me, Nettie.\r\n\r\n2\r\n00:00:17,751 --> 00:00:18,452\r\nNettie?\r\n\r\n3\r\n00:01:00,000 --> 00:01:01,500\r\n<B pos=\"140,200\">TECHNICAL DIRECTOR\r\nAlen Ladavac\r\n\r\n\r\n";

    #[test]
    fn a_cue_decodes_to_its_documented_values() {
        let cues = parse_cues(SAMPLE.as_bytes());
        assert_eq!(cues.len(), 3);
        assert!((cues[0].start - 13.914).abs() < 1e-9);
        assert!((cues[0].end - 17.584).abs() < 1e-9);
        assert_eq!(
            cues[0].sound.as_deref(),
            Some("Content/SeriousSam2/Sounds/Netricsa/NG_Hi_Sam_No_No.wav")
        );
        assert_eq!(
            cues[0].text,
            "Hi Sam! No no, don't look around.\nIt's me, Nettie."
        );
        assert_eq!(cues[0].pos, None);
        assert_eq!(cues[1].sound, None);
        assert_eq!(cues[1].text, "Nettie?");
        assert_eq!(cues[2].pos, Some((140.0, 200.0)));
        assert_eq!(cues[2].text, "TECHNICAL DIRECTOR\nAlen Ladavac");
        assert!((cues[2].start - 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_blank_line_inside_a_cue_and_repeated_indices_do_not_split_it() {
        let text = "6\n00:00:01,000 --> 00:00:02,000\n<B pos=\"1,2\">HEAD\n\nafter the blank\n\n6\n00:00:03,000 --> 00:00:04,000\nsecond\n";
        let cues = parse_cues(text.as_bytes());
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "HEAD\n\nafter the blank");
        assert_eq!(cues[1].text, "second");
    }

    #[test]
    fn latin_1_files_read_and_junk_is_ignored() {
        let mut bytes = b"1\n00:00:01,000 --> 00:00:02,000\nRibari\xE6\n".to_vec();
        let cues = parse_cues(&bytes);
        assert_eq!(cues[0].text, "Ribari\u{e6}");
        bytes = b"not a cue file at all\n\n00:00 --> nonsense\n".to_vec();
        assert!(parse_cues(&bytes).is_empty());
        assert!(parse_cues(b"").is_empty());
    }

    /// T10-169: the subtitles of a language with its own alphabet are UTF-16 (either byte order) or UTF-8 with the mark, and a file
    /// from a Macintosh breaks its lines at a lone CR.
    #[test]
    fn subtitles_in_utf16_or_with_lone_carriage_returns_are_read() {
        let text = "1\r00:00:01,000 --> 00:00:02,000\r<B sound=\"a.wav\">Привет, Сэм!\rЁж\r\r2\r00:00:03,000 --> 00:00:04,000\rZażółć\r";
        for little in [true, false] {
            let mut bytes = if little {
                vec![0xFF, 0xFE]
            } else {
                vec![0xFE, 0xFF]
            };
            for unit in text.encode_utf16() {
                bytes.extend(if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            let cues = parse_cues(&bytes);
            assert_eq!(cues.len(), 2, "little {little}");
            assert_eq!(cues[0].text, "Привет, Сэм!\nЁж");
            assert_eq!(cues[0].sound.as_deref(), Some("a.wav"));
            assert_eq!(cues[1].text, "Zażółć");
        }
    }

    #[test]
    fn the_companion_file_is_one_folder_up() {
        assert_eq!(
            companion_path("Content/SeriousSam2/Movies/Ntsc/1_1_intro.ogv", "srt").as_deref(),
            Some("Content/SeriousSam2/Movies/1_1_intro.srt")
        );
        assert_eq!(
            companion_path("Content\\SeriousSam2\\Movies\\Ntsc\\END.ogv", "crt").as_deref(),
            Some("Content/SeriousSam2/Movies/END.crt")
        );
        assert_eq!(companion_path("x.ogv", "srt"), None);
        assert_eq!(companion_path("a/noext", "srt"), None);
    }

    /// Data-gated: the install's 72 subtitle files hold about 640 cues (about 520 with a voice-over), in time order,
    /// and its credits files cue each with a place (`docs/re/misc-types.md`).
    #[test]
    fn the_real_install_files_read_as_documented() {
        use ss2_vfs::{Vfs, VfsPath};
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let movies = VfsPath::new("Content/SeriousSam2/Movies").unwrap();
        let mut srt = (0, 0, 0);
        let mut crt = (0, 0);
        for entry in vfs.list(&movies).unwrap() {
            let lower = entry.name.to_ascii_lowercase();
            let path = VfsPath::new(&format!("Content/SeriousSam2/Movies/{}", entry.name)).unwrap();
            if lower.ends_with(".srt") {
                let cues = parse_cues(&vfs.read(&path).unwrap());
                srt.0 += 1;
                srt.1 += cues.len();
                srt.2 += cues.iter().filter(|c| c.sound.is_some()).count();
                assert!(
                    cues.iter()
                        .all(|c| c.end > c.start && (!c.text.is_empty() || c.sound.is_some())),
                    "{lower}"
                );
                assert!(cues.windows(2).all(|w| w[0].start <= w[1].start), "{lower}");
            } else if lower.ends_with(".crt") {
                let cues = parse_cues(&vfs.read(&path).unwrap());
                crt.0 += 1;
                crt.1 += cues.len();
                assert!(cues.iter().all(|c| c.pos.is_some()), "{lower}");
            }
        }
        eprintln!("srt files, cues, with sound: {srt:?}; crt files, cues: {crt:?}");
        assert_eq!(srt.0, 72);
        assert!((630..=660).contains(&srt.1), "{}", srt.1);
        assert!((500..=530).contains(&srt.2), "{}", srt.2);
        assert!(crt.0 >= 3 && crt.1 >= 50, "{crt:?}");
    }
}
