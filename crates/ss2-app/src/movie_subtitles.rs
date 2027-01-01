//! Which subtitle lines a story movie shows at its clock, and how they are laid out (T06-012b).
//!
//! The `.srt` file of a movie says when each line is on screen; the movie's clock (which follows the sound's play
//! position, `movie_screen`) says what is shown. Two things sit on top of that:
//!
//! * **Who speaks.** A cue names its voice-over file, and the original keeps its voices in one folder per kind of
//!   speaker (`Sounds/Netricsa`, `Sounds/Player`, `Sounds/Npc`). The Game options page has a subtitle box for each of
//!   the three kinds (`SpeechSettings`), so a cue whose speaker's box is off is not shown. A cue with no voice-over
//!   names nobody and is always shown. **Stand-in:** the original's movie player has not been seen to read those
//!   boxes; they are applied here because the player asked for that speaker's subtitles to be off.
//! * **Wrapping.** A line longer than the text screen is broken at spaces so that it stays on the 640 unit wide
//!   screen at the player's subtitle size (a word longer than the screen is cut). The width of a line is estimated by
//!   `text_fit`, which knows a capital, a wide letter and a Cyrillic or CJK one from a narrow one (T10-196; a flat half of the
//!   size per character was too narrow for capitals and cut a full line at the edges): there is no real text measure here.

use ss2_game::entities::Speaker;
use ss2_game::settings::SpeechSettings;
use ss2_video::Cue;

/// The widest a subtitle line gets on the 640 unit text screen: a margin of 20 units at each side.
pub(crate) const MAX_WIDTH: f32 = 600.0;

/// What the bar behind a line is wider than the line, in the same units.
pub(crate) const BAR_PAD: f32 = 12.0;

/// How wide `line` is at lettering `size` (the estimate the bars and the wrapping use).
pub(crate) fn width(line: &str, size: f32) -> f32 {
    crate::text_fit::width(line, size)
}

/// Who speaks a cue, from the folder of its voice-over; `None` for a cue without one.
pub(crate) fn speaker_of(sound: Option<&str>) -> Option<Speaker> {
    let sound = sound?.replace('\\', "/").to_ascii_lowercase();
    Some(if sound.contains("/netricsa/") {
        Speaker::Netricsa
    } else if sound.contains("/player/") {
        Speaker::Player
    } else {
        Speaker::Puppet
    })
}

/// Whether `cue` is written under the player's speaker choices.
pub(crate) fn is_written(cue: &Cue, speech: &SpeechSettings) -> bool {
    speaker_of(cue.sound.as_deref()).is_none_or(|speaker| speech.subtitles_of(speaker))
}

/// Break `text` into lines that are at most `room` units wide at lettering `size` (by [`width`]), at its spaces (its own line
/// breaks stay). A word wider than a line is cut where it no longer fits.
pub(crate) fn wrap_to_width(text: &str, size: f32, room: f32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word;
            // A word that cannot fit on a line of its own is cut into pieces that do.
            while width(word, size) > room {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                let mut cut = 0;
                for (at, c) in word.char_indices() {
                    let end = at + c.len_utf8();
                    if cut > 0 && width(&word[..end], size) > room {
                        break;
                    }
                    cut = end;
                }
                out.push(word[..cut].to_owned());
                word = &word[cut..];
            }
            if word.is_empty() {
                continue;
            }
            if !line.is_empty() && width(&format!("{line} {word}"), size) > room {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// The lines on screen at `clock`, oldest cue first: every cue that is under way and whose speaker's subtitles are on,
/// wrapped to the text screen at lettering `size` (units of the 640 by 480 screen).
pub(crate) fn lines_at(
    cues: &[Cue],
    clock: f64,
    speech: &SpeechSettings,
    size: f32,
) -> Vec<String> {
    let size = size.max(1.0);
    let room = MAX_WIDTH - BAR_PAD;
    cues.iter()
        .filter(|c| c.start <= clock && clock < c.end && is_written(c, speech))
        .flat_map(|c| wrap_to_width(&c.text, size, room))
        .collect()
}

/// [`lines_at`] in letters of `size`, or as much smaller as it takes for all of them, each `gap` apart, to fit in `height` (T10-223: the
/// largest of the player's sizes ran off the top of the screen). With the size they fit in.
pub(crate) fn fitting(
    cues: &[Cue],
    clock: f64,
    speech: &SpeechSettings,
    mut size: f32,
    (height, gap): (f32, f32),
) -> (Vec<String>, f32) {
    loop {
        let lines = lines_at(cues, clock, speech, size);
        if size <= 8.0 || lines.len() as f32 * (size + gap) <= height {
            return (lines, size);
        }
        size *= 0.93;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: f64, end: f64, text: &str, sound: Option<&str>) -> Cue {
        Cue {
            start,
            end,
            text: text.to_owned(),
            sound: sound.map(str::to_owned),
            pos: None,
        }
    }

    const NET: &str = "Content/SeriousSam2/Sounds/Netricsa/NG_Hi.wav";
    const SAM: &str = "Content/SeriousSam2/Sounds/Player/Sam_Hi.wav";
    const NPC: &str = "Content/SeriousSam2/Sounds/Npc/Mental_Hi.wav";

    #[test]
    fn the_voice_folder_names_the_speaker() {
        assert_eq!(speaker_of(Some(NET)), Some(Speaker::Netricsa));
        assert_eq!(speaker_of(Some(SAM)), Some(Speaker::Player));
        assert_eq!(speaker_of(Some(NPC)), Some(Speaker::Puppet));
        assert_eq!(
            speaker_of(Some("content\\serioussam2\\sounds\\netricsa\\a.wav")),
            Some(Speaker::Netricsa)
        );
        assert_eq!(speaker_of(None), None);
    }

    #[test]
    fn a_speakers_box_turns_off_only_that_speakers_lines() {
        let cues = [
            cue(0.0, 5.0, "net", Some(NET)),
            cue(0.0, 5.0, "sam", Some(SAM)),
            cue(0.0, 5.0, "npc", Some(NPC)),
            cue(0.0, 5.0, "nobody", None),
        ];
        let all = SpeechSettings::default();
        assert_eq!(
            lines_at(&cues, 1.0, &all, 22.0),
            ["net", "sam", "npc", "nobody"]
        );
        let no_net = SpeechSettings {
            netricsa_subtitles: false,
            ..all
        };
        assert_eq!(
            lines_at(&cues, 1.0, &no_net, 22.0),
            ["sam", "npc", "nobody"]
        );
        let none = SpeechSettings {
            netricsa_subtitles: false,
            sam_subtitles: false,
            npc_subtitles: false,
            ..all
        };
        // A line with no voice-over names nobody, so no box can turn it off.
        assert_eq!(lines_at(&cues, 1.0, &none, 22.0), ["nobody"]);
        // The voice boxes do not matter.
        let mute = SpeechSettings {
            netricsa_voice: false,
            sam_voice: false,
            npc_voice: false,
            ..all
        };
        assert_eq!(lines_at(&cues, 1.0, &mute, 22.0).len(), 4);
    }

    #[test]
    fn lines_show_from_their_start_to_before_their_end() {
        let cues = [cue(1.0, 2.0, "x", None)];
        let all = SpeechSettings::default();
        assert!(lines_at(&cues, 0.99, &all, 22.0).is_empty());
        assert_eq!(lines_at(&cues, 1.0, &all, 22.0), ["x"]);
        assert_eq!(lines_at(&cues, 1.99, &all, 22.0), ["x"]);
        assert!(lines_at(&cues, 2.0, &all, 22.0).is_empty());
    }

    #[test]
    fn wrapping_breaks_at_spaces_and_keeps_the_texts_own_breaks() {
        let wrap = |text: &str, room: f32| wrap_to_width(text, 22.0, room);
        let w = |text: &str| width(text, 22.0);
        assert_eq!(wrap("one two three", w("one two")), ["one two", "three"]);
        assert_eq!(wrap("one two three", w("one two three")), ["one two three"]);
        assert_eq!(wrap("ab\ncd ef", 1000.0), ["ab", "cd ef"]);
        assert_eq!(wrap("  spaced   out  ", 1000.0), ["spaced out"]);
        assert!(wrap("", 100.0).is_empty());
        assert!(wrap("   ", 100.0).is_empty());
    }

    #[test]
    fn no_wrapped_line_is_wider_than_the_room_and_no_word_is_lost() {
        let text = "Hi Sam! No no, don't look around. It's me, Netricsa; I have a lot of things to tell you about";
        for room in [30.0f32, 60.0, 120.0, 400.0, 2000.0] {
            let lines = wrap_to_width(text, 22.0, room);
            assert!(
                lines
                    .iter()
                    .all(|l| width(l, 22.0) <= room || l.chars().count() == 1),
                "{room}"
            );
            let joined: String = lines.concat().replace(' ', "");
            assert_eq!(joined, text.replace(' ', ""), "{room}");
        }
    }

    #[test]
    fn bigger_lettering_wraps_sooner_and_stays_on_the_screen() {
        let text = "x".repeat(10) + &" word".repeat(36);
        let all = SpeechSettings::default();
        let cues = [cue(0.0, 5.0, &text, None)];
        let medium = lines_at(&cues, 1.0, &all, 22.0);
        let huge = lines_at(&cues, 1.0, &all, 22.0 * 1.7);
        assert!(huge.len() > medium.len());
        for (lines, size) in [(&medium, 22.0f32), (&huge, 22.0 * 1.7)] {
            for line in lines {
                assert!(width(line, size) + BAR_PAD <= MAX_WIDTH + 0.01);
            }
        }
    }

    /// T10-223: what does not fit above the foot of the screen is written smaller, and nothing else is.
    #[test]
    fn the_largest_lettering_does_not_leave_the_top_of_the_screen() {
        let all = SpeechSettings::default();
        let text = "word ".repeat(24);
        let cues = [cue(0.0, 5.0, &text, None), cue(0.0, 5.0, &text, None)];
        let largest = 22.0 * 3.4;
        let room = (420.0, 2.0);
        let plain = lines_at(&cues, 1.0, &all, largest);
        assert!(plain.len() as f32 * (largest + 2.0) > 420.0);
        let (lines, size) = fitting(&cues, 1.0, &all, largest, room);
        assert!(size < largest && lines.len() as f32 * (size + 2.0) <= 420.0);
        assert_eq!(lines, lines_at(&cues, 1.0, &all, size));
        assert_eq!(fitting(&cues, 1.0, &all, 22.0, room).1, 22.0);
        assert_eq!(fitting(&[], 1.0, &all, largest, room).1, largest);
    }

    /// T10-196: a long line of capitals, of Cyrillic and of wide letters is as wide as it is measured, and so a full line
    /// is not cut at the screen's edges (half the size per character was too narrow for all three).
    #[test]
    fn a_long_russian_or_capital_line_stays_inside_the_text_screen() {
        let russian = "Самурай Сэм, внимательно слушай: орды Ментала уже пересекли реку и идут к деревне, \
                       а у нас совсем мало времени, чтобы закрыть ворота и разрушить мост";
        let capitals = "WARNING THE BRIDGE WILL COLLAPSE IN TEN SECONDS GET OUT OF THERE NOW WITH EVERYTHING YOU CAN CARRY";
        for text in [russian, capitals] {
            for size in [22.0f32, 22.0 * 1.7] {
                let lines = wrap_to_width(text, size, MAX_WIDTH - BAR_PAD);
                assert!(lines.len() > 1, "{text}");
                for line in &lines {
                    assert!(width(line, size) + BAR_PAD <= MAX_WIDTH + 0.01, "{line}");
                }
                let words: Vec<_> = lines.iter().flat_map(|l| l.split(' ')).collect();
                assert_eq!(
                    words.join(" "),
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                );
            }
        }
    }

    #[test]
    fn a_word_wider_than_the_screen_is_cut_by_its_width() {
        let word = "W".repeat(60);
        let lines = wrap_to_width(&word, 22.0, 200.0);
        assert!(lines.len() > 2);
        assert!(lines.iter().all(|l| width(l, 22.0) <= 200.0));
        assert_eq!(lines.concat(), word);
        assert!(wrap_to_width("   ", 22.0, 200.0).is_empty());
    }
}
