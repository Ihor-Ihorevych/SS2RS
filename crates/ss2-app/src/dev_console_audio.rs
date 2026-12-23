//! The developer console's sound part (T06-025): the original's sound variables, `play <path>`, `sfxInfo` and the
//! `snd_show_info` overlay.
//!
//! The variables are not a second copy of the settings: the app shows the values of the options screen in them every
//! frame ([`DevConsole::show_audio`]) and takes back what the player typed ([`DevConsole::audio_edit`]), which then goes
//! the same way as a change made on the options screen.

use std::cell::RefCell;
use std::rc::Rc;

use ss2_audio_api::SoundId;
use ss2_core::Error;
use ss2_core::console::{CVarSpec, CVarValue, Console};
use ss2_game::settings::AudioSettings;

use super::{ConsoleRequest, DevConsole};

const MASTER: &str = "sfx_fMasterVolume";
const EFFECTS: &str = "snd_fEffectsVolume";
const MUSIC: &str = "snd_fMusicVolume";
const MOVIE: &str = "snd_fMovieVolume";
const MAX_SOUNDS: &str = "sfx_iMaxActiveSounds";
const BY_VOICE: &str = "sfx_fAttenuationByVoice";
const SHOW_INFO: &str = "snd_show_info";

/// The values of the sound variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AudioVars {
    pub(crate) master: f32,
    pub(crate) effects: f32,
    pub(crate) music: f32,
    pub(crate) movie: f32,
    pub(crate) max_sounds: i64,
    pub(crate) by_voice: f32,
}

impl AudioVars {
    /// What the variables show for these settings.
    pub(crate) fn of(audio: &AudioSettings) -> Self {
        Self {
            master: audio.master,
            effects: audio.sfx,
            music: audio.music,
            movie: audio.movie,
            max_sounds: i64::from(audio.max_sounds),
            by_voice: audio.voice_attenuation(),
        }
    }
}

/// The sound state the console keeps between frames.
#[derive(Default)]
pub(crate) struct ConsoleAudio {
    /// What the variables were last given; `None` until the first frame, so that the variables' defaults never
    /// overwrite the player's settings.
    shown: Option<AudioVars>,
    /// The sound of a `play` that is still loading, and its path.
    pub(crate) loading: Option<(SoundId, String)>,
    /// The lines of the `snd_show_info` overlay.
    pub(super) info: Vec<String>,
}

/// A number as the player would type it (`0.8`, not `0.800000011920929`).
fn short(value: f32) -> f64 {
    value.to_string().parse().unwrap_or_default()
}

pub(super) fn register(
    console: &mut Console,
    requests: &Rc<RefCell<Vec<ConsoleRequest>>>,
) -> ss2_core::Result<()> {
    let defaults = AudioVars::of(&AudioSettings::default());
    let volume = |name, default, help: &str| {
        CVarSpec::new(name, CVarValue::Float(short(default)), help).range(0.0, 1.0)
    };
    console.register_cvar(volume(
        MASTER,
        defaults.master,
        "master volume, 0 to 1 (the options screen's)",
    ))?;
    console.register_cvar(volume(
        EFFECTS,
        defaults.effects,
        "sound effects volume, 0 to 1 (the options screen's)",
    ))?;
    console.register_cvar(volume(
        MUSIC,
        defaults.music,
        "music volume, 0 to 1 (the options screen's)",
    ))?;
    console.register_cvar(volume(
        MOVIE,
        defaults.movie,
        "movie volume, 0 to 1 (the options screen's)",
    ))?;
    console.register_cvar(
        CVarSpec::new(
            MAX_SOUNDS,
            CVarValue::Int(defaults.max_sounds),
            "most sounds playing at once: 10, 15, 20, 25 or 30 (the options screen's)",
        )
        .range(10.0, 30.0),
    )?;
    console.register_cvar(
        CVarSpec::new(
            BY_VOICE,
            CVarValue::Float(short(defaults.by_voice)),
            "how far speech lowers the effects: 0.6 or 0.9 (the options screen's Voice)",
        )
        .range(0.0, 1.0),
    )?;
    console.register_cvar(CVarSpec::new(
        SHOW_INFO,
        CVarValue::Bool(false),
        "show the sound device, voices, underruns and mix-ahead in a corner of the screen",
    ))?;
    let queue = Rc::clone(requests);
    console.register_command(
        "play",
        "play <path>: play a sound of the game data",
        move |_, args| {
            if args.is_empty() {
                return Err(Error::invalid("console command", "usage: play <path>"));
            }
            queue
                .borrow_mut()
                .push(ConsoleRequest::Play(args.join(" ")));
            Ok(String::new())
        },
    )?;
    let queue = Rc::clone(requests);
    console.register_command(
        "sfxInfo",
        "show the sound device, voices, underruns and mix-ahead",
        move |_, _| {
            queue.borrow_mut().push(ConsoleRequest::SoundInfo);
            Ok(String::new())
        },
    )?;
    Ok(())
}

impl DevConsole {
    fn audio_vars(&self) -> Option<AudioVars> {
        let cvars = self.console.cvars();
        #[allow(clippy::cast_possible_truncation)] // the ranges are small
        let float = |name| cvars.get_float(name).map(|v| v as f32);
        Some(AudioVars {
            master: float(MASTER)?,
            effects: float(EFFECTS)?,
            music: float(MUSIC)?,
            movie: float(MOVIE)?,
            max_sounds: cvars.get_int(MAX_SOUNDS)?,
            by_voice: float(BY_VOICE)?,
        })
    }

    /// What the player typed since [`Self::show_audio`]: the values then shown and those now; `None` without a change.
    pub(crate) fn audio_edit(&self) -> Option<(AudioVars, AudioVars)> {
        let shown = self.audio.shown?;
        let now = self.audio_vars()?;
        (shown != now).then_some((shown, now))
    }

    /// Show the settings in force in the variables.
    pub(crate) fn show_audio(&mut self, vars: AudioVars) {
        if self.audio.shown == Some(vars) && self.audio_vars() == Some(vars) {
            return;
        }
        let cvars = self.console.cvars_mut();
        for (name, text) in [
            (MASTER, vars.master.to_string()),
            (EFFECTS, vars.effects.to_string()),
            (MUSIC, vars.music.to_string()),
            (MOVIE, vars.movie.to_string()),
            (MAX_SOUNDS, vars.max_sounds.to_string()),
            (BY_VOICE, vars.by_voice.to_string()),
        ] {
            // The names are registered above and the values are numbers.
            let _ = cvars.set(name, &text);
        }
        // What the variables hold, which is clamped to their ranges: a value out of range is not an edit.
        self.audio.shown = self.audio_vars();
    }

    /// Whether the `snd_show_info` overlay is on.
    pub(crate) fn sound_info_on(&self) -> bool {
        self.flag(SHOW_INFO)
    }

    /// The lines of the `snd_show_info` overlay, cut to what its panel holds.
    pub(crate) fn set_sound_info(&mut self, lines: &[String]) {
        const COLUMNS: usize = 36;
        self.audio.info = lines
            .iter()
            .map(|line| line.chars().take(COLUMNS).collect())
            .collect();
    }

    /// Remember a sound that is loading for `play`.
    pub(crate) fn set_loading_sound(&mut self, sound: Option<(SoundId, String)>) {
        self.audio.loading = sound;
    }

    /// The sound `play` waits for.
    pub(crate) fn loading_sound(&self) -> Option<&(SoundId, String)> {
        self.audio.loading.as_ref()
    }
}
