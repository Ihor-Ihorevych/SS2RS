//! What a level script says out loud (roadmap T06-030): the speech sound of `SayNetricsa`,
//! `SayPlayer` and `SayPuppet` (`ss2_game::entities::ScriptMessage::sound`), on the voice bus.
//!
//! As in the original, each speaker has one source: its next line cuts the one before, and two
//! speakers may talk at once. A line whose file is still being read from disk starts when it is
//! there (given up after [`PATIENCE`] seconds).
//!
//! Presentation only.

use std::time::Duration;

use ss2_audio_api::{Audio, Bus, PlayParams, Priority, SoundId, VoiceId};
use ss2_game::entities::Speaker;

/// How long a line waits for its file, seconds.
const PATIENCE: f32 = 5.0;
/// How long a line that is cut off fades out.
const CUT: Duration = Duration::from_millis(30);
/// Netricsa, the player and a puppet.
const SPEAKERS: usize = 3;
/// The line a jingle takes, after the speakers'.
const JINGLE: usize = SPEAKERS;

/// One speaker's line.
#[derive(Clone, Copy, Default)]
struct Line {
    voice: Option<VoiceId>,
    /// A sound not there yet, and how long it has been waited for.
    waiting: Option<(SoundId, f32)>,
}

/// The script speech of the level being played.
#[derive(Default)]
pub(crate) struct SpeechAudio {
    lines: [Line; SPEAKERS + 1],
}

fn slot(speaker: Speaker) -> usize {
    match speaker {
        Speaker::Netricsa => 0,
        Speaker::Player => 1,
        Speaker::Puppet => 2,
    }
}

impl SpeechAudio {
    /// `speaker` says the sound file `path`.
    pub(crate) fn say(&mut self, audio: &mut dyn Audio, speaker: Speaker, path: &str) {
        let line = &mut self.lines[slot(speaker)];
        if let Some(old) = line.voice.take() {
            audio.stop(old, CUT);
        }
        line.waiting = Some((audio.resources().sound(path), 0.0));
        start(audio, line, Bus::Voice);
    }

    /// `ClearConversation`: Netricsa and the player stop talking at once, and a line still being
    /// waited for is given up (a puppet's voice goes on: the original stops its player's two
    /// channels only).
    pub(crate) fn clear(&mut self, audio: &mut dyn Audio) {
        for speaker in [Speaker::Netricsa, Speaker::Player] {
            let line = &mut self.lines[slot(speaker)];
            line.waiting = None;
            if let Some(old) = line.voice.take() {
                audio.stop(old, CUT);
            }
        }
    }

    /// The sound file `path` played once beside what is said (a found secret's jingle).
    pub(crate) fn jingle(&mut self, audio: &mut dyn Audio, path: &str) {
        let line = &mut self.lines[JINGLE];
        line.waiting = Some((audio.resources().sound(path), 0.0));
        start(audio, line, Bus::Sfx);
    }

    /// Time passes: start the lines whose files have arrived.
    pub(crate) fn frame(&mut self, audio: &mut dyn Audio, dt: f32) {
        for (slot, line) in self.lines.iter_mut().enumerate() {
            let bus = if slot == JINGLE { Bus::Sfx } else { Bus::Voice };
            if let Some((_, waited)) = &mut line.waiting {
                *waited += dt;
                if *waited > PATIENCE {
                    line.waiting = None;
                } else {
                    start(audio, line, bus);
                }
            }
        }
    }

    /// Whether anybody talks or is about to.
    #[cfg(test)]
    pub(crate) fn has_a_line(&self) -> bool {
        let busy = |l: &Line| l.waiting.is_some() || l.voice.is_some();
        self.lines.iter().any(busy)
    }

    /// How many speakers are talking.
    #[cfg(test)]
    pub(crate) fn talking(&self, audio: &dyn Audio) -> usize {
        self.lines
            .iter()
            .filter_map(|l| l.voice)
            .filter(|v| audio.is_playing(*v))
            .count()
    }
}

fn start(audio: &mut dyn Audio, line: &mut Line, bus: Bus) {
    let Some((sound, _)) = line.waiting else {
        return;
    };
    let params = PlayParams {
        bus,
        priority: Priority::CRITICAL,
        ..PlayParams::sfx()
    };
    match audio.play(sound, &params) {
        // A sound not read yet is refused: its voice never plays.
        Ok(voice) if audio.is_playing(voice) => {
            line.voice = Some(voice);
            line.waiting = None;
        }
        Ok(_) => {}
        Err(why) => {
            tracing::warn!("speech not played: {why}");
            line.waiting = None;
        }
    }
}

#[cfg(test)]
#[path = "speech_sound_tests.rs"]
mod tests;
