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
//!   screen at the player's subtitle size (a word longer than the screen is cut). The width of a line is estimated
//!   ([`CHAR_WIDTH`] of the size per character): there is no text measure at this level.

use ss2_game::entities::Speaker;
use ss2_game::settings::SpeechSettings;
use ss2_video::Cue;

/// The width of one character as a share of the lettering's size (an estimate, as the bars behind the lines use).
pub(crate) const CHAR_WIDTH: f32 = 0.5;

/// The widest a subtitle line gets on the 640 unit text screen: a margin of 20 units at each side.
pub(crate) const MAX_WIDTH: f32 = 600.0;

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

/// Break `text` into lines of at most `max_chars` characters at its spaces (its own line breaks stay). A word longer than
/// a line is cut.
pub(crate) fn wrap(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        let mut len = 0usize;
        for word in paragraph.split_whitespace() {
            let mut word: Vec<char> = word.chars().collect();
            // A word that cannot fit on a line of its own is cut into pieces that do.
            while word.len() > max_chars {
                if len > 0 {
                    out.push(std::mem::take(&mut line));
                    len = 0;
                }
                let rest = word.split_off(max_chars);
                out.push(word.iter().collect());
                word = rest;
            }
            if len > 0 && len + 1 + word.len() > max_chars {
                out.push(std::mem::take(&mut line));
                len = 0;
            }
            if len > 0 {
                line.push(' ');
                len += 1;
            }
            line.extend(word.iter());
            len += word.len();
        }
        if len > 0 {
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
    let max_chars = (MAX_WIDTH / (size.max(1.0) * CHAR_WIDTH)).floor() as usize;
    cues.iter()
        .filter(|c| c.start <= clock && clock < c.end && is_written(c, speech))
        .flat_map(|c| wrap(&c.text, max_chars))
        .collect()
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
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("one two three", 13), ["one two three"]);
        assert_eq!(wrap("one two three", 12), ["one two", "three"]);
        assert_eq!(wrap("ab\ncd ef", 20), ["ab", "cd ef"]);
        assert_eq!(wrap("  spaced   out  ", 20), ["spaced out"]);
        assert!(wrap("", 10).is_empty());
        assert!(wrap("   ", 10).is_empty());
    }

    #[test]
    fn a_word_longer_than_a_line_is_cut() {
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a abcdefghij b", 4), ["a", "abcd", "efgh", "ij b"]);
    }

    #[test]
    fn no_wrapped_line_is_longer_than_the_limit_and_no_word_is_lost() {
        let text = "Hi Sam! No no, don't look around. It's me, Netricsa; I have a lot of things to tell you about";
        for max in [1usize, 2, 5, 10, 17, 40, 200] {
            let lines = wrap(text, max);
            assert!(lines.iter().all(|l| l.chars().count() <= max), "{max}");
            let joined: String = lines.concat().replace(' ', "");
            assert_eq!(joined, text.replace(' ', ""), "{max}");
        }
    }

    #[test]
    fn bigger_lettering_wraps_sooner_and_stays_on_the_screen() {
        let text = "x".repeat(10) + &" word".repeat(12);
        let all = SpeechSettings::default();
        let cues = [cue(0.0, 5.0, &text, None)];
        let medium = lines_at(&cues, 1.0, &all, 22.0);
        let huge = lines_at(&cues, 1.0, &all, 22.0 * 1.7);
        assert!(huge.len() > medium.len());
        for (lines, size) in [(&medium, 22.0f32), (&huge, 22.0 * 1.7)] {
            for line in lines {
                assert!(line.chars().count() as f32 * size * CHAR_WIDTH <= MAX_WIDTH + 0.01);
            }
        }
    }
}
