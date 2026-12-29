//! What the developer console's sound variables and commands do in the app (T06-025, `dev_console_audio.rs`).

use ss2_audio::DeviceState;
use ss2_audio::bank::SoundStatus;
use ss2_audio_api::{Audio, PlayParams};
use ss2_game::settings::{
    SOUND_COUNT_WORDS, VOICE_ATTENUATION_HIGH, VOICE_ATTENUATION_LOW, VOICE_WORDS,
};
use ss2_ui::devconsole::LineKind;

use super::App;
use crate::dev_console::AudioVars;

impl App {
    /// Once a frame: take what the player typed into the sound variables, show the settings in force in them, start a
    /// `play` whose file has loaded and keep the `snd_show_info` lines current.
    pub(super) fn console_audio_tick(&mut self) {
        if let Some((shown, typed)) = self.dev.audio_edit() {
            self.apply_console_audio(shown, typed);
        }
        self.dev.show_audio(AudioVars::of(&self.game.audio));
        self.start_loaded_sound();
        if self.dev.sound_info_on() {
            let lines = self.sound_info_lines();
            self.dev.set_sound_info(&lines);
        }
    }

    /// The variables that differ between `shown` and `typed`, put into the settings the options screen edits.
    fn apply_console_audio(&mut self, shown: AudioVars, typed: AudioVars) {
        let mut new = self.game.clone();
        let audio = &mut new.audio;
        for (was, is, setting) in [
            (shown.master, typed.master, &mut audio.master),
            (shown.effects, typed.effects, &mut audio.sfx),
            (shown.music, typed.music, &mut audio.music),
            (shown.movie, typed.movie, &mut audio.movie),
        ] {
            if was != is {
                *setting = is;
            }
        }
        if shown.max_sounds != typed.max_sounds {
            // The options screen has a list, not a range: take the nearest of it.
            let nearest = SOUND_COUNT_WORDS
                .iter()
                .filter_map(|word| word.parse::<u32>().ok())
                .min_by_key(|n| i64::from(*n).abs_diff(typed.max_sounds));
            if let Some(nearest) = nearest {
                audio.max_sounds = nearest;
                if i64::from(nearest) != typed.max_sounds {
                    self.dev.print(
                        format!(
                            "sfx_iMaxActiveSounds is {nearest}: it takes {}",
                            SOUND_COUNT_WORDS.join(", ")
                        ),
                        LineKind::Output,
                    );
                }
            }
        }
        if shown.by_voice != typed.by_voice {
            audio.voice_high =
                typed.by_voice >= (VOICE_ATTENUATION_LOW + VOICE_ATTENUATION_HIGH) / 2.0;
            let taken = audio.voice_attenuation();
            if taken != typed.by_voice {
                self.dev.print(
                    format!(
                        "sfx_fAttenuationByVoice is {taken}: it takes {VOICE_ATTENUATION_LOW} or \
                         {VOICE_ATTENUATION_HIGH}"
                    ),
                    LineKind::Output,
                );
            }
        }
        self.apply_game_settings(new);
        self.reload_audio_rows();
    }

    /// An options screen that is up still has the old values, and its next change would put them back.
    fn reload_audio_rows(&mut self) {
        let audio = &self.game.audio;
        for (row, value) in [
            ("master_volume", audio.master.to_string()),
            ("music_volume", audio.music.to_string()),
            ("sfx_volume", audio.sfx.to_string()),
            ("movie_volume", audio.movie.to_string()),
            ("sound_count", audio.max_sounds.to_string()),
            (
                "voice_level",
                VOICE_WORDS[usize::from(audio.voice_high)].to_owned(),
            ),
        ] {
            self.menu.load_option(row, &value);
        }
    }

    /// `play <path>`: ask the sound bank for the file; [`Self::console_audio_tick`] plays it once it has loaded.
    pub(super) fn console_play(&mut self, path: &str) {
        let Some(audio) = self.sound.game_audio() else {
            self.dev
                .print("there is no sound system".to_owned(), LineKind::Error);
            return;
        };
        let id = audio.resources().sound(path);
        self.dev.set_loading_sound(Some((id, path.to_owned())));
    }

    fn start_loaded_sound(&mut self) {
        let Some((id, path)) = self.dev.loading_sound().cloned() else {
            return;
        };
        let held = self.sound.is_suspended();
        let Some(audio) = self.sound.game_audio() else {
            return;
        };
        let (text, kind) = match audio.bank().status(id) {
            Some(SoundStatus::Pending) => return,
            // The engine and not `Audio::play`, which is silent about a refusal.
            Some(SoundStatus::Ready { .. }) => match audio.engine().play(id, &PlayParams::sfx()) {
                Ok(_) if held => (
                    format!(
                        "{path}: it plays when the effects go on (they are held in a pause; a sound that waits more than 2 s is dropped)"
                    ),
                    LineKind::Output,
                ),
                Ok(_) => (format!("playing {path}"), LineKind::Output),
                Err(e) => (format!("cannot play {path}: {e}"), LineKind::Error),
            },
            Some(SoundStatus::Streamed { .. }) => (
                format!("{path} is streamed (long files, music): play does not play those"),
                LineKind::Error,
            ),
            Some(SoundStatus::Failed(e)) => (format!("cannot play {path}: {e}"), LineKind::Error),
            None => (
                format!("{path} was dropped with its level: try again"),
                LineKind::Error,
            ),
        };
        self.dev.set_loading_sound(None);
        self.dev.print(text, kind);
    }

    /// The device, its rate, the voices, the underruns and the mix-ahead.
    fn sound_info_lines(&mut self) -> Vec<String> {
        let max = self.game.audio.max_sounds;
        let Some(audio) = self.sound.game_audio() else {
            return vec!["sound: no sound system".to_owned()];
        };
        let status = audio.status();
        let (device, format) = match status.device {
            DeviceState::Open {
                name,
                sample_rate,
                channels,
            } => (name, format!("{sample_rate} Hz, {channels} ch, ")),
            DeviceState::Closed { reason } => (format!("no device ({reason})"), String::new()),
        };
        let mut lines = vec![
            format!("sound: {device}"),
            format!("{format}mix-ahead {:.0} ms", status.latency_ms),
            format!(
                "voices {}/{max} ({} more not mixed)",
                status.mixer.audible, status.mixer.virtualized
            ),
            format!(
                "underruns {}, called late {}",
                status.underruns, status.late
            ),
        ];
        if let Some(delay) = status.output_delay_ms {
            lines.push(format!(
                "callback to playback {delay:.0} ms (the audio API's own figure)"
            ));
        }
        lines
    }

    /// `sfxInfo`.
    pub(super) fn print_sound_info(&mut self) {
        let line = self.sound_info_lines().join("; ");
        self.dev.print(line, LineKind::Output);
    }
}

#[cfg(test)]
#[path = "app_console_audio_tests.rs"]
mod tests;
