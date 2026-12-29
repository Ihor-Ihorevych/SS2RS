//! What the settings files hold while something else is in force (T10-193).
//!
//! Three things are in force for a while without being what the player chose to keep, and none of them may reach the disk by the next save of
//! some other option:
//!
//! * a window mode, resolution or monitor in its "Keep these settings?" countdown: the files keep the old display until the player keeps the new one,
//!   so that a black or out-of-range picture and a killed game start again in the mode that worked;
//! * a `--set KEY=VALUE` of the command line: it is for this run, and goes to a file only when the player changes that very option in the menu;
//! * a `--set RULE=VALUE` of a game rule, in the same way.

use ss2_core::settings::Settings;
use ss2_game::settings::{GameSettings, RULE_ROWS};
use ss2_platform_api::WindowMode;

/// The display part of the settings: what a countdown holds back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Display {
    pub(crate) mode: WindowMode,
    pub(crate) resolution: (u32, u32),
    pub(crate) monitor: String,
}

impl Display {
    /// The display of `game`.
    pub(crate) fn of(game: &GameSettings) -> Self {
        Self {
            mode: game.video.window_mode,
            resolution: game.video.resolution,
            monitor: game.video.monitor.clone(),
        }
    }
}

/// A rule the command line set: what the files have, and what the command line made of it.
#[derive(Clone, Debug)]
struct ForcedRule {
    id: &'static str,
    file: String,
    forced: String,
}

/// What to keep out of the files, see the module documentation.
#[derive(Debug)]
pub(crate) struct OnDisk {
    /// The settings file as it was read, without the command line.
    file: Settings,
    /// The settings in force at start, with the command line; a field the player has changed since is put back to `file`'s here, so that it is not held any more.
    forced: Settings,
    /// The window mode the files give without the command line, and the one the command line made of it while it is still in force.
    file_mode: WindowMode,
    forced_mode: Option<WindowMode>,
    forced_rules: Vec<ForcedRule>,
    /// The display the files keep while the player has not answered the countdown.
    countdown: Option<Display>,
}

impl OnDisk {
    /// For a start with `forced` in force (the settings file `file` and the command line over it) and `file_mode` the window mode the files alone give.
    /// `mode_forced` is the window mode in force when the command line changed whether the window is fullscreen.
    pub(crate) fn new(
        file: Settings,
        forced: Settings,
        file_mode: WindowMode,
        mode_forced: WindowMode,
    ) -> Self {
        let forced_mode = (file.fullscreen != forced.fullscreen).then_some(mode_forced);
        Self {
            file,
            forced,
            file_mode,
            forced_mode,
            forced_rules: Vec::new(),
            countdown: None,
        }
    }

    /// Nothing is held back: the files will hold what is in force.
    pub(crate) fn nothing(settings: &Settings) -> Self {
        Self::new(
            settings.clone(),
            settings.clone(),
            WindowMode::Windowed,
            WindowMode::Windowed,
        )
    }

    /// The command line set rules: those of `forced` that differ from `file` are for this run only.
    pub(crate) fn force_rules(&mut self, file: &GameSettings, forced: &GameSettings) {
        for id in RULE_ROWS {
            if let (Some(file), Some(forced)) = (file.rule_text(id), forced.rule_text(id))
                && file != forced
            {
                self.forced_rules.push(ForcedRule { id, file, forced });
            }
        }
    }

    /// A window mode or resolution was changed under a countdown: until it is answered the files keep `old`.
    pub(crate) fn hold_display(&mut self, old: Display) {
        if self.countdown.is_none() {
            self.countdown = Some(old);
        }
    }

    /// Whether the files keep an old display now.
    #[cfg(test)]
    pub(crate) fn is_holding(&self) -> bool {
        self.countdown.is_some()
    }

    /// The countdown was answered (kept, put back or timed out): the files hold what is in force again. Returns whether it was held.
    pub(crate) fn release_display(&mut self) -> bool {
        self.countdown.take().is_some()
    }

    /// The window mode the files get when `in_force` is the one in force: the held one during a countdown, and the files' own where the command line
    /// still decides it.
    fn mode(&mut self, in_force: WindowMode) -> WindowMode {
        let mode = self.countdown.as_ref().map_or(in_force, |held| held.mode);
        match self.forced_mode {
            Some(forced) if forced == mode => self.file_mode,
            Some(_) => {
                self.forced_mode = None;
                mode
            }
            None => mode,
        }
    }

    /// `now` (the settings file's share of what is in force) as the settings file gets it.
    pub(crate) fn core(&mut self, now: &Settings, game: &GameSettings) -> Settings {
        let mut out = now.clone();
        // One field at a time: still what the command line made it, the file's own is written; changed since, it is the player's.
        macro_rules! keep {
            ($($field:ident),*) => {$(
                if self.forced.$field != self.file.$field {
                    if now.$field == self.forced.$field {
                        out.$field.clone_from(&self.file.$field);
                    } else {
                        self.forced.$field.clone_from(&self.file.$field);
                    }
                }
            )*};
        }
        keep!(
            vsync,
            master_volume,
            music_volume,
            sfx_volume,
            sky_fog,
            difficulty,
            combo_weapons,
            vertical_weapons_list
        );
        if self.countdown.is_some() || self.forced_mode.is_some() {
            out.fullscreen = self.mode(game.video.window_mode) != WindowMode::Windowed;
        }
        out
    }

    /// The text of the options file for `game`.
    pub(crate) fn options_text(&mut self, game: &GameSettings) -> String {
        let mut disk = game.clone();
        if let Some(held) = &self.countdown {
            disk.video.resolution = held.resolution;
            disk.video.monitor.clone_from(&held.monitor);
        }
        disk.video.window_mode = self.mode(game.video.window_mode);
        let mut text = disk.options_text();
        self.forced_rules.retain(|rule| {
            // Changed since: the player's value is written, and the rule is no longer held.
            game.rule_text(rule.id).as_deref() == Some(rule.forced.as_str())
        });
        for rule in &self.forced_rules {
            text = put_line_back(&text, rule.id, &rule.file);
        }
        text
    }
}

/// `text` (an options text) with the line of `id` giving `value`, the file's own.
fn put_line_back(text: &str, id: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let name = line.split_once('=').map(|(name, _)| name.trim());
        if name == Some(id) {
            out.push_str(&format!("{id} = \"{value}\"\n"));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// The longest a change waits for a slider to be let go before it is written anyway (a release the window never saw must not keep the files back).
const LONGEST_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Files with a change waiting to be written because a slider is in the player's hand: it is applied at once, and written when it is let go (T10-193),
/// and in any case before the game ends or goes to the background.
#[derive(Debug, Default)]
pub(crate) struct Unwritten {
    /// `options.toml`.
    pub(crate) options: bool,
    /// `settings.toml`.
    pub(crate) settings: bool,
    /// `touch.toml`.
    pub(crate) touch: bool,
    /// `coop.toml`.
    pub(crate) coop: bool,
    since: Option<std::time::Instant>,
}

impl Unwritten {
    /// Remember that a change waits (call after setting the flag of its file).
    pub(crate) fn started(&mut self) {
        self.since.get_or_insert_with(std::time::Instant::now);
    }

    /// Whether any file waits.
    pub(crate) fn any(&self) -> bool {
        self.options || self.settings || self.touch || self.coop
    }

    /// Whether the files should be written now: something waits, and the slider is let go (or has been held a long time).
    pub(crate) fn due(&self, slider_in_hand: bool) -> bool {
        self.any() && (!slider_in_hand || self.since.is_some_and(|at| at.elapsed() >= LONGEST_WAIT))
    }

    /// Everything that waited is being written: take the flags.
    pub(crate) fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

#[cfg(test)]
#[path = "on_disk_tests.rs"]
mod tests;
