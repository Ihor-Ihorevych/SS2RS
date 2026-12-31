//! User-adjustable settings shared by the UI, platform layer and app.
//!
//! The settings file is TOML. Every file written by this build carries `version = N`
//! ([`SCHEMA_VERSION`]); older files are upgraded in memory by the [`MIGRATIONS`] chain when they
//! are loaded, and a file from a newer build still loads the fields this build knows. Defaults
//! depend on the platform class ([`PlatformClass`]), and individual values can be overridden
//! from the command line ([`Settings::apply_overrides`], `--set KEY=VALUE`).

use crate::{Error, Result};

/// The version of the settings file format written by this build.
pub const SCHEMA_VERSION: u32 = 2;

/// One step of the migration chain: rewrites the table of a file by one version.
pub type Migration = fn(&mut toml::Table);

/// `MIGRATIONS[n]` upgrades a version-`n` file to version `n + 1`. Add a function here (and bump
/// [`SCHEMA_VERSION`]) whenever a key is renamed, removed or changes meaning; adding a field with
/// a default needs no migration.
pub const MIGRATIONS: [Migration; SCHEMA_VERSION as usize] = [v0_to_v1, v1_to_v2];

/// Version 0 files had no version stamp and the same fields as version 1.
fn v0_to_v1(_table: &mut toml::Table) {}

/// T10-202: the combo weapons were off unless chosen, and a file names every value, chosen or not: an "off" of then is no
/// choice, and takes the default of now.
fn v1_to_v2(table: &mut toml::Table) {
    if table.get("combo_weapons").and_then(toml::Value::as_bool) == Some(false) {
        table.remove("combo_weapons");
    }
}

/// Run the migrations from version `from` on and return the version the table has now. A
/// table that is already at or beyond `migrations.len()` is left alone.
pub fn migrate_table(table: &mut toml::Table, from: u32, migrations: &[Migration]) -> u32 {
    let mut version = from;
    while let Some(step) = usize::try_from(version)
        .ok()
        .and_then(|index| migrations.get(index))
    {
        step(table);
        version += 1;
    }
    version
}

/// The kind of device, for defaults that differ between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformClass {
    /// Windows, Linux and macOS: windowed by default.
    Desktop,
    /// Android and iOS: always fullscreen.
    Mobile,
}

impl PlatformClass {
    /// The class of the platform this build runs on.
    pub fn current() -> Self {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            Self::Mobile
        } else {
            Self::Desktop
        }
    }
}

/// The settings [`Settings::apply_override`] knows.
pub const OVERRIDE_KEYS: [&str; 9] = [
    "vsync",
    "fullscreen",
    "master_volume",
    "music_volume",
    "sfx_volume",
    "sky_fog",
    "difficulty",
    "combo_weapons",
    "vertical_weapons_list",
];

/// The five stable, lower-case difficulty names [`Settings::difficulty`] accepts (`ss2_game::difficulty::Difficulty::name`,
/// duplicated here rather than taken by dependency: `ss2-core` sits below `ss2-game` in the crate graph, `docs/re/player-rules.md`).
pub const DIFFICULTY_NAMES: [&str; 5] = ["tourist", "easy", "normal", "hard", "serious"];

/// The default difficulty name ([`Difficulty::Normal`](../../ss2_game/difficulty/enum.Difficulty.html) — not in the data,
/// **Chosen**, `ss2_game::difficulty` module docs).
pub const DEFAULT_DIFFICULTY: &str = "normal";

/// Video/audio/gameplay settings.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Synchronize presentation with the display refresh.
    pub vsync: bool,
    /// Borderless fullscreen.
    pub fullscreen: bool,
    /// Master volume, 0.0..=1.0.
    pub master_volume: f32,
    /// Music volume, 0.0..=1.0.
    pub music_volume: f32,
    /// Sound-effects volume, 0.0..=1.0.
    pub sfx_volume: f32,
    /// Draw the sky as the flat fog colour while a haze is active, as the original does (`docs/re/environment.md`,
    /// T01-429); off keeps the sky visible in fog.
    pub sky_fog: bool,
    /// The campaign difficulty, one of [`DIFFICULTY_NAMES`] (`ss2_game::difficulty::Difficulty::name`): the single-player
    /// game-rules choice (T09-002, `docs/re/player-rules.md`). A name outside the five is replaced by
    /// [`DEFAULT_DIFFICULTY`] on load/clamp, never rejected at parse time (the same "never fails" rule as the rest of
    /// this type).
    pub difficulty: String,
    /// The session option that lets a different weapon be held in each hand (`sgp_bUseComboWeapons`, T09-192; the
    /// `--combo-weapons` command line option turns it on for one run). On by default (T10-202, the owner's choice; the
    /// original has it off).
    pub combo_weapons: bool,
    /// The profile option "weapons list" (T09-186): `false` is `HORIZONTAL`, the original's default, the list across the
    /// top of the screen; `true` is `VERTICAL`, the list at the right edge.
    pub vertical_weapons_list: bool,
}

/// Free-function form of [`Settings::default_path`].
pub fn default_path() -> Option<std::path::PathBuf> {
    directories::BaseDirs::new().map(|d| d.config_dir().join("SS2RS").join("settings.toml"))
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            vsync: true,
            fullscreen: false,
            master_volume: 0.8,
            music_volume: 0.6,
            sfx_volume: 0.8,
            sky_fog: false,
            difficulty: DEFAULT_DIFFICULTY.to_owned(),
            combo_weapons: true,
            vertical_weapons_list: false,
        }
    }
}

impl Settings {
    /// `<config dir>/SS2RS/settings.toml` (for example `%APPDATA%\SS2RS\settings.toml` on
    /// Windows), or `None` if the platform has no config directory.
    pub fn default_path() -> Option<std::path::PathBuf> {
        default_path()
    }

    /// The defaults for a kind of device: mobile is always fullscreen.
    pub fn for_platform(class: PlatformClass) -> Settings {
        match class {
            PlatformClass::Desktop => Settings::default(),
            PlatformClass::Mobile => Settings {
                fullscreen: true,
                ..Settings::default()
            },
        }
    }

    /// Set one value from a `KEY=VALUE` text such as `vsync=off` or `master_volume=0.5` (the
    /// keys are the field names; booleans accept on/off, 1/0, true/false). Volumes are clamped.
    ///
    /// # Errors
    /// [`Error::Invalid`] naming the problem: no `=`, an unknown key (the valid ones are listed)
    /// or a value that does not parse. A failed override changes nothing.
    pub fn apply_override(&mut self, text: &str) -> Result<()> {
        let bad = |detail: String| Error::invalid("settings override", detail);
        let (key, value) = text
            .split_once('=')
            .ok_or_else(|| bad(format!("{text:?} is not KEY=VALUE")))?;
        let (key, value) = (key.trim(), value.trim());
        let parse_bool = || match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => Ok(true),
            "0" | "false" | "off" | "no" => Ok(false),
            _ => Err(bad(format!(
                "{key}: {value:?} is not on/off, 1/0 or true/false"
            ))),
        };
        let parse_volume = || {
            value
                .parse::<f32>()
                .map_err(|_| bad(format!("{key}: {value:?} is not a number")))
        };
        let mut next = self.clone();
        match key {
            "vsync" => next.vsync = parse_bool()?,
            "fullscreen" => next.fullscreen = parse_bool()?,
            "master_volume" => next.master_volume = parse_volume()?,
            "music_volume" => next.music_volume = parse_volume()?,
            "sfx_volume" => next.sfx_volume = parse_volume()?,
            "sky_fog" => next.sky_fog = parse_bool()?,
            "combo_weapons" => next.combo_weapons = parse_bool()?,
            "vertical_weapons_list" => next.vertical_weapons_list = parse_bool()?,
            "difficulty" => {
                let lower = value.to_ascii_lowercase();
                if !DIFFICULTY_NAMES.contains(&lower.as_str()) {
                    return Err(bad(format!(
                        "difficulty: {value:?} is not one of {}",
                        DIFFICULTY_NAMES.join(", ")
                    )));
                }
                next.difficulty = lower;
            }
            _ => {
                return Err(bad(format!(
                    "unknown setting {key:?}; valid settings: {}",
                    OVERRIDE_KEYS.join(", ")
                )));
            }
        }
        *self = next.clamped();
        Ok(())
    }

    /// Apply several overrides; if any of them is invalid nothing is changed.
    ///
    /// # Errors
    /// The first [`Error::Invalid`] from [`Settings::apply_override`].
    pub fn apply_overrides<I, S>(&mut self, overrides: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut trial = self.clone();
        for text in overrides {
            trial.apply_override(text.as_ref())?;
        }
        *self = trial;
        Ok(())
    }

    /// Load settings from `path`. Never fails: a missing, unreadable or malformed file yields
    /// the platform defaults (with a warning for the latter two), files from older builds are
    /// migrated, and values are clamped.
    pub fn load_from(path: &std::path::Path) -> Settings {
        let defaults = || Settings::for_platform(PlatformClass::current());
        // T10-169: a file saved by hand in another editor may be UTF-16 or have a byte-order mark or an 8-bit code page.
        let text = match std::fs::read(path) {
            Ok(bytes) => crate::text::decode_text(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return defaults(),
            Err(e) => {
                tracing::warn!(
                    "cannot read settings {}: {e}; using defaults",
                    path.display()
                );
                return defaults();
            }
        };
        let parsed = text
            .parse::<toml::Table>()
            .map_err(|e| e.to_string())
            .and_then(|mut table| {
                let version = table
                    .get("version")
                    .and_then(toml::Value::as_integer)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
                if version > SCHEMA_VERSION {
                    tracing::warn!(
                        "settings {} were written by a newer build (version {version}); \
                         reading the fields this build knows",
                        path.display()
                    );
                }
                migrate_table(&mut table, version, &MIGRATIONS);
                // One value that is not what its field takes (a word where a volume goes) costs that field only, not the whole file (T10-168).
                if table.clone().try_into::<Settings>().is_err() {
                    let keys: Vec<String> = table.keys().cloned().collect();
                    for key in keys {
                        let Some(value) = table.get(&key).cloned() else {
                            continue;
                        };
                        let mut one = toml::Table::new();
                        one.insert(key.clone(), value);
                        if one.try_into::<Settings>().is_err() {
                            tracing::warn!(
                                "setting {key:?} of {} is not understood; using its default",
                                path.display()
                            );
                            table.remove(&key);
                        }
                    }
                }
                table.try_into::<Settings>().map_err(|e| e.to_string())
            });
        match parsed {
            Ok(settings) => settings.clamped(),
            Err(e) => {
                tracing::warn!("malformed settings {}: {e}; using defaults", path.display());
                defaults()
            }
        }
    }

    /// Save settings to `path`, creating parent directories. The file is written to a
    /// temporary sibling and renamed, so a crash cannot leave a half-written settings file.
    pub fn save_to(&self, path: &std::path::Path) -> crate::Result<()> {
        let mut table = toml::Table::try_from(self)
            .map_err(|e| crate::Error::invalid("settings", e.to_string()))?;
        table.insert(
            "version".to_owned(),
            toml::Value::Integer(i64::from(SCHEMA_VERSION)),
        );
        let text = toml::to_string_pretty(&table)
            .map_err(|e| crate::Error::invalid("settings", e.to_string()))?;
        crate::replace::replace_file(path, text.as_bytes()).map_err(|e| crate::Error::io(path, e))
    }

    /// Clamp volumes into `0.0..=1.0` (`NaN` volumes fall back to their default) and replace an unknown difficulty
    /// name with [`DEFAULT_DIFFICULTY`] (a hand-edited or future-build file is never rejected, only normalized).
    pub fn clamped(self) -> Settings {
        let d = Settings::default();
        let fix = |v: f32, default: f32| {
            if v.is_nan() {
                default
            } else {
                v.clamp(0.0, 1.0)
            }
        };
        let lower = self.difficulty.to_ascii_lowercase();
        let difficulty = if DIFFICULTY_NAMES.contains(&lower.as_str()) {
            lower
        } else {
            DEFAULT_DIFFICULTY.to_owned()
        };
        Settings {
            master_volume: fix(self.master_volume, d.master_volume),
            music_volume: fix(self.music_volume, d.music_volume),
            sfx_volume: fix(self.sfx_volume, d.sfx_volume),
            difficulty,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_documented_values() {
        let s = Settings::default();
        assert!(s.vsync && !s.fullscreen);
        assert_eq!(
            (s.master_volume, s.music_volume, s.sfx_volume),
            (0.8, 0.6, 0.8)
        );
    }

    /// T10-168: a value its field cannot take costs that field, not the whole file; a file that is not TOML at all is still the defaults.
    #[test]
    fn one_bad_value_loses_that_setting_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(
            &path,
            "vsync = \"maybe\"\nmaster_volume = 0.3\nfullscreen = true\nmusic_volume = \"loud\"\ndifficulty = \"hard\"\n",
        )
        .unwrap();
        let s = Settings::load_from(&path);
        let d = Settings::default();
        assert_eq!(s.master_volume, 0.3, "the good values stay");
        assert!(s.fullscreen);
        assert_eq!(s.difficulty, "hard");
        assert_eq!(s.vsync, d.vsync, "the bad ones are the defaults");
        assert_eq!(s.music_volume, d.music_volume);
        std::fs::write(&path, "master_volume = 0.3\n[broken").unwrap();
        assert_eq!(
            Settings::load_from(&path),
            Settings::for_platform(PlatformClass::current())
        );
    }

    #[test]
    fn clamped_limits_volumes_and_replaces_nan() {
        let s = Settings {
            master_volume: 7.0,
            music_volume: -1.0,
            sfx_volume: f32::NAN,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(s.master_volume, 1.0);
        assert_eq!(s.music_volume, 0.0);
        assert_eq!(s.sfx_volume, Settings::default().sfx_volume);
    }

    #[test]
    fn clamped_normalizes_case_and_replaces_an_unknown_difficulty() {
        let mixed_case = Settings {
            difficulty: "SeRiOuS".to_owned(),
            ..Settings::default()
        }
        .clamped();
        assert_eq!(mixed_case.difficulty, "serious");
        let unknown = Settings {
            difficulty: "nightmare".to_owned(),
            ..Settings::default()
        }
        .clamped();
        assert_eq!(unknown.difficulty, DEFAULT_DIFFICULTY);
    }

    #[test]
    fn difficulty_override_accepts_a_known_name_and_refuses_the_rest() {
        let mut s = Settings::default();
        s.apply_override("difficulty=Hard").unwrap();
        assert_eq!(s.difficulty, "hard");
        let err = s
            .apply_override("difficulty=nightmare")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("nightmare") && err.contains("tourist"),
            "{err}"
        );
        assert_eq!(s.difficulty, "hard", "a refused override changes nothing");
    }
}
