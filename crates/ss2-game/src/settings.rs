//! The **settings screen's contents** (roadmap T10-012, `docs/SETTINGS_SCREEN.md`): which rows there are, how the game's real settings fill them, and how the values the
//! player applied turn back into those settings.
//!
//! The generic model (tabs, pending edits, apply, revert, the confirmation countdown) is [`ss2_ui::settings_model`]; it knows nothing about graphics or sound. This module
//! is the **adapter**: it describes the real option sets as rows and reads them back. It lives here, not in `ss2-ui`, because `ss2-render-api` (which owns
//! `QualitySettings`) depends on `ss2-ui`, so `ss2-ui` cannot name it; `ss2-game` already depends on the render API and sits at the top of the dependency graph with the audio,
//! platform and UI contracts below it. (`ss2-app` is a binary crate: it has no library target to test, and an unused public API in a binary is dead code.)
//!
//! Five tabs: **Video** (window mode, resolution, vsync, anti-aliasing, field of view, UI aspect and scale), **Graphics** (every `QualitySettings` option), **Audio** (one volume per
//! `ss2_audio_api::Bus`), **Gameplay** (the campaign difficulty, T09-002) and **Accessibility** (every `AccessibilitySettings` option). Row names are the option names
//! the console and files already use ("difficulty" is `sgp_gdGameDifficulty`'s own name, `docs/re/helper-classes-params.md` §4).
//!
//! ```
//! use ss2_game::settings::{GameSettings, applied_settings, build_screen};
//! use ss2_ui::settings_model::Step;
//!
//! let mut screen = build_screen(&GameSettings::default(), &[(1280, 720), (1920, 1080)], 15.0).unwrap();
//! screen.step("shadows", Step::Decrease).unwrap(); // pending only
//! assert_eq!(applied_settings(&screen).unwrap(), GameSettings::default());
//! screen.apply(0.0).unwrap();
//! assert_ne!(applied_settings(&screen).unwrap(), GameSettings::default());
//! ```

use ss2_audio_api::{Audio, Bus};
use ss2_core::settings::Settings;

use crate::difficulty::Difficulty;
use crate::entities::Speaker;
use crate::radar::RadarPlace;
use crate::rules::GameRuleToggles;
use crate::weapon_switch::AutoChangeWeapon;
use ss2_platform_api::{DisplayRequest, WindowMode};
use ss2_render_api::quality::{OptionDesc, OptionKind, QualitySettings, QualityTier};
use ss2_ui::accessibility::{AccessibilitySettings, OPTION_NAMES};
use ss2_ui::options_hub::{OptionsHub, OptionsPage};
use ss2_ui::options_panel::PAD_ROW_PREFIX;
use ss2_ui::scale::{AspectMode, ScaleSettings};
use ss2_ui::settings_model::{
    Change, PresetSpec, RowKind, RowSpec, SettingsError, SettingsScreen, TabSpec, ValueFormat,
};

/// The smallest and largest field of view the screen offers, in degrees (the range of the `r_fov` console variable).
pub const FOV_RANGE: (f32, f32) = (30.0, 120.0);
/// The field of view of a fresh install (the default of `r_fov`).
pub const DEFAULT_FOV: f32 = 80.0;

/// The part of the game a setting belongs to; what to re-apply when one of its rows changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    /// Window, resolution, vsync, field of view, UI scale: the window layer and the camera.
    Video,
    /// `QualitySettings`: the renderer.
    Graphics,
    /// Bus volumes: the mixer.
    Audio,
    /// The campaign difficulty (T09-002, [`GameplaySettings`]).
    Gameplay,
    /// The mouse and the keys (T10-049): the look speed and the rebindable actions.
    Controls,
    /// `AccessibilitySettings`: the HUD, subtitles, effects and input.
    Accessibility,
    /// The connection and its bandwidth limits ([`NetworkSettings`]).
    Network,
}

impl Section {
    /// The tab title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Graphics => "Graphics",
            Self::Audio => "Audio",
            Self::Gameplay => "Gameplay",
            Self::Controls => "Controls",
            Self::Accessibility => "Accessibility",
            Self::Network => "Network",
        }
    }
}

/// Window, resolution and camera settings.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoSettings {
    /// Windowed, borderless or exclusive fullscreen.
    pub window_mode: WindowMode,
    /// The window or fullscreen resolution in pixels.
    pub resolution: (u32, u32),
    /// The monitor (its name) a borderless or exclusive window was last put on, so that the next start opens it there (T10-193); empty is the primary
    /// one, and so is a name no monitor has now. No row of the screen: the app sets it when the player changes the window mode.
    pub monitor: String,
    /// Wait for the display refresh.
    pub vsync: bool,
    /// The field of view in degrees, within [`FOV_RANGE`] (the meaning of the `r_fov` console variable).
    pub fov: f32,
    /// How the UI meets the window (aspect mode and the player's smaller-UI scale).
    pub ui: ScaleSettings,
    /// The multisampling level of the original's `gfx_iAntiAliasing` (0 to 4, `1 << level` samples; [`AA_FXAA_LEVEL`]), or `None` when the player has not chosen
    /// one: the level then comes from the install's `Sam2.ini`, as the original reads it, or is a cheaper one where the graphics chip is slow. Applied when the next level loads.
    pub anti_aliasing: Option<u8>,
    /// The most frames a second the game draws (the original's "Maximum FPS" box: 30, 60, 90, 120, 144 or 240), or `0` for no limit. The game waits out
    /// the rest of a frame's time (T10-130).
    pub max_fps: u32,
    /// The original's "Crumbs" box (0 none, 1 low, 2 optimal, 3 high, 4 maximum): how far and how thick grass and pebbles are
    /// drawn, or `None` when the player has not chosen: the install's `Sam2.ini` then decides. Applied when the next level loads.
    pub crumbs: Option<u8>,
    /// The most pieces of broken things that lie about (the original's `sam_ctMaxDebris`, 15 to 40), or `0` for none
    /// (its `sam_bEnableDebris` off). [`DEBRIS_WORDS`] lists the choices.
    pub max_debris: u32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            window_mode: WindowMode::Windowed,
            resolution: (1920, 1080),
            monitor: String::new(),
            vsync: true,
            fov: DEFAULT_FOV,
            ui: ScaleSettings::default(),
            anti_aliasing: None,
            max_fps: 0,
            crumbs: None,
            max_debris: crate::debris::MAX_PIECES as u32,
        }
    }
}

/// The values of the "Debris pieces" row: none, then the numbers the original's menu offers.
pub const DEBRIS_WORDS: [&str; 7] = ["off", "15", "20", "25", "30", "35", "40"];

/// The row text of a debris limit; a number the row does not list reads as the default.
fn debris_text(max_debris: u32) -> String {
    let text = if max_debris == 0 {
        DEBRIS_WORDS[0].to_owned()
    } else {
        max_debris.to_string()
    };
    if DEBRIS_WORDS.contains(&text.as_str()) {
        text
    } else {
        crate::debris::MAX_PIECES.to_string()
    }
}

/// The values of the "Maximum FPS" row, as the original's box lists them: no limit, then the frame rates it offers.
pub const MAX_FPS_WORDS: [&str; 7] = ["no limit", "30", "60", "90", "120", "144", "240"];

/// The row text of a frame-rate limit (`0` is no limit); a number the row does not list reads as no limit.
fn max_fps_text(max_fps: u32) -> &'static str {
    MAX_FPS_WORDS
        .iter()
        .skip(1)
        .find(|w| w.parse() == Ok(max_fps))
        .copied()
        .unwrap_or(MAX_FPS_WORDS[0])
}

fn max_fps_of(text: &str) -> Option<u32> {
    let word = MAX_FPS_WORDS
        .iter()
        .find(|w| w.eq_ignore_ascii_case(text.trim()))?;
    Some(word.parse().unwrap_or(0))
}

/// The words of the anti-aliasing row, by level: level `n` up to 4 is `1 << n` samples, the original's own levels, then [`AA_FXAA_LEVEL`], the post-process
/// smoothing (T04-029b). The row lists only the multisampling levels the device has (see [`offer_anti_aliasing`]).
pub const AA_LEVEL_WORDS: [&str; 6] = ["off", "2x", "4x", "8x", "16x", "FXAA"];
/// The level of the FXAA word: no multisampling, a pass over the finished picture instead.
pub const AA_FXAA_LEVEL: u8 = 5;
/// The level the install's `Sam2.ini` ships with (`4x`): what the row shows before the player has chosen one, until the host says
/// which level it draws with then ([`offer_anti_aliasing`]).
pub const DEFAULT_AA_LEVEL: u8 = 2;

/// The level the row shows before the player has chosen one.
static UNCHOSEN_AA_LEVEL: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(DEFAULT_AA_LEVEL);

/// The word of the row before the player has chosen a level.
fn unchosen_aa_word() -> &'static str {
    shown_aa_word(UNCHOSEN_AA_LEVEL.load(std::sync::atomic::Ordering::Relaxed))
}

/// Which multisampling levels (bit `n` for `1 << n` samples) the anti-aliasing row offers: all of them until the host says what the device has.
static OFFERED_AA_LEVELS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0b1_1111);

/// The bits of the multisampling levels a device with these sample `counts` offers: "off" always, and level `n` when `1 << n` is in `counts`.
fn aa_level_bits(counts: &[u32]) -> u8 {
    (1..=4u8)
        .filter(|n| counts.contains(&(1u32 << n)))
        .fold(1, |bits, n| bits | (1 << n))
}

/// Tell the anti-aliasing row which sample counts the device can multisample the world with (`Renderer::msaa_counts`): the row then lists "off", those levels
/// and FXAA, so that each word does what it says (T04-029b). Call before the options screen is built. A level the player saved that the device lacks shows
/// as the nearest lower one, as the renderer lowers it. `unchosen` is the level the host draws with while the player has chosen none.
pub fn offer_anti_aliasing(counts: &[u32], unchosen: u8) {
    UNCHOSEN_AA_LEVEL.store(unchosen, std::sync::atomic::Ordering::Relaxed);
    OFFERED_AA_LEVELS.store(aa_level_bits(counts), std::sync::atomic::Ordering::Relaxed);
}

/// The word of the row for `level` among the levels with `bits` offered: the level itself when offered (FXAA always is), else the nearest lower one.
fn aa_word(level: u8, bits: u8) -> &'static str {
    let level = usize::from(level).min(AA_LEVEL_WORDS.len() - 1);
    if level == usize::from(AA_FXAA_LEVEL) {
        return AA_LEVEL_WORDS[level];
    }
    let level = (0..=level)
        .rev()
        .find(|n| bits & (1 << n) != 0)
        .unwrap_or(0);
    AA_LEVEL_WORDS[level]
}

/// [`aa_word`] with the levels the host offered.
fn shown_aa_word(level: u8) -> &'static str {
    aa_word(
        level,
        OFFERED_AA_LEVELS.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// The words the row lists for the levels with `bits` offered, FXAA last.
fn aa_words(bits: u8) -> Vec<String> {
    AA_LEVEL_WORDS
        .iter()
        .enumerate()
        .filter(|(n, _)| *n == usize::from(AA_FXAA_LEVEL) || bits & (1 << n) != 0)
        .map(|(_, w)| (*w).to_owned())
        .collect()
}

impl VideoSettings {
    /// What to ask the window layer for when the game starts (`ss2_platform_api::plan_display` turns it into a plan): the mode and the resolution, on the
    /// monitor the player last put the game on, or the primary one when none is remembered or it is not there now.
    pub fn display_request(&self) -> DisplayRequest {
        DisplayRequest {
            mode: self.window_mode,
            monitor: (!self.monitor.is_empty()).then(|| self.monitor.clone()),
            resolution: Some(self.resolution),
            refresh_hz: None,
        }
    }

    /// What to ask for when the player changes the mode or the size in the menu: the same, on the monitor the window is on now (the window layer's
    /// `set_display` takes a request with no monitor for that one).
    pub fn display_request_here(&self) -> DisplayRequest {
        DisplayRequest {
            monitor: None,
            ..self.display_request()
        }
    }
}

/// One volume per mixer bus, each 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioSettings {
    /// Scales everything.
    pub master: f32,
    /// Music.
    pub music: f32,
    /// Sound effects.
    pub sfx: f32,
    /// Voice-overs and voice chat.
    pub voice: f32,
    /// Menu and HUD sounds.
    pub ui: f32,
    /// The story movies' sound (the original's `snd_fMovieVolume`, T06-062). It is not a mixer bus: the movie player
    /// reads it ([`AudioSettings::movie`]) and sets its own voice from it.
    pub movie: f32,
    /// The menus' music (the original's "Menu music" box, on by default): off leaves the main menu and the level list silent.
    pub menu_music: bool,
    /// The original's "Voice" box (LOW or HIGH, high by default): how far speech lowers the other effects, 0.9 for high and 0.6 for low
    /// ([`VOICE_ATTENUATION_LOW`], [`VOICE_ATTENUATION_HIGH`]).
    pub voice_high: bool,
    /// The original's "Max sounds" box (`sfx_iMaxActiveSounds`): the most sounds playing at once, one of [`SOUND_COUNT_WORDS`].
    pub max_sounds: u32,
}

/// The "Max sounds" of a fresh install and of the original's restore-defaults button.
pub const DEFAULT_MAX_SOUNDS: u32 = 25;
/// The values of the "Max sounds" row, as the original's box lists them.
pub const SOUND_COUNT_WORDS: [&str; 5] = ["10", "15", "20", "25", "30"];
/// The words of the "Crumbs" row: no choice (the install's own), then the original's five levels from 0.
pub const CRUMB_WORDS: [&str; 6] = ["as installed", "none", "low", "optimal", "high", "maximum"];

/// How far speech lowers the effects at the original's "Voice: low" setting (`sfx_fAttenuationByVoice`).
pub const VOICE_ATTENUATION_LOW: f32 = 0.6;
/// How far speech lowers the effects at the original's "Voice: high" setting, which is also the start-up default.
pub const VOICE_ATTENUATION_HIGH: f32 = 0.9;

/// The movie volume of a fresh install: the original's default of its audio page (0.9; its restore-defaults button
/// sets the same).
pub const DEFAULT_MOVIE_VOLUME: f32 = 0.9;

impl Default for AudioSettings {
    /// The master, music and effects defaults of `ss2_core::settings::Settings` (0.8, 0.6, 0.8); voice and UI at full.
    fn default() -> Self {
        let core = Settings::default();
        Self {
            master: core.master_volume,
            music: core.music_volume,
            sfx: core.sfx_volume,
            voice: 1.0,
            ui: 1.0,
            movie: DEFAULT_MOVIE_VOLUME,
            menu_music: true,
            voice_high: true,
            max_sounds: DEFAULT_MAX_SOUNDS,
        }
    }
}

impl AudioSettings {
    /// The volume of a bus, or `None` for a bus this build does not know (`Bus` is `#[non_exhaustive]`).
    pub fn volume(&self, bus: Bus) -> Option<f32> {
        match bus {
            Bus::Master => Some(self.master),
            Bus::Music => Some(self.music),
            Bus::Sfx => Some(self.sfx),
            Bus::Voice => Some(self.voice),
            Bus::Ui => Some(self.ui),
            _ => None,
        }
    }

    /// Set every bus volume on the mixer.
    pub fn apply(&self, audio: &mut dyn Audio) {
        for bus in Bus::ALL {
            if let Some(v) = self.volume(bus) {
                audio.set_bus_volume(bus, v);
            }
        }
    }

    /// The gain speech leaves the effects at with this setting of the "Voice" box.
    pub fn voice_attenuation(&self) -> f32 {
        if self.voice_high {
            VOICE_ATTENUATION_HIGH
        } else {
            VOICE_ATTENUATION_LOW
        }
    }

    /// The volume of the audio page's row `id` ([`AUDIO_ROWS`]; 1 for a name it does not have).
    fn volume_of_row(&self, id: &str) -> f32 {
        match id {
            "master_volume" => self.master,
            "music_volume" => self.music,
            "sfx_volume" => self.sfx,
            "voice_volume" => self.voice,
            "ui_volume" => self.ui,
            "movie_volume" => self.movie,
            _ => 1.0,
        }
    }

    /// The volumes the mixer has now.
    pub fn read(audio: &dyn Audio) -> Self {
        Self {
            master: audio.bus_volume(Bus::Master),
            music: audio.bus_volume(Bus::Music),
            sfx: audio.bus_volume(Bus::Sfx),
            voice: audio.bus_volume(Bus::Voice),
            ui: audio.bus_volume(Bus::Ui),
            movie: DEFAULT_MOVIE_VOLUME,
            ..Self::default()
        }
    }
}

/// Who speaks in a level: the voice and the subtitle of each of the three kinds of speaker, as the original's Game options page has them (`sam_bNetricsaVoice`,
/// `sam_bNetricsaSubtitles`, `sam_bSamVoice`, `sam_bSamSubtitles`, `sam_bNpcVoice`, `sam_bNpcSubtitles`). A level script's `SayNetricsa`, `SayPlayer` and
/// `SayPuppet` lines are played and written only where their kind is on. All six are on by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechSettings {
    /// Netricsa's spoken lines are played.
    pub netricsa_voice: bool,
    /// Netricsa's lines are written on the HUD.
    pub netricsa_subtitles: bool,
    /// Sam's spoken lines are played.
    pub sam_voice: bool,
    /// Sam's lines are written on the HUD.
    pub sam_subtitles: bool,
    /// The other characters' spoken lines are played.
    pub npc_voice: bool,
    /// The other characters' lines are written on the HUD.
    pub npc_subtitles: bool,
}

impl Default for SpeechSettings {
    fn default() -> Self {
        Self {
            netricsa_voice: true,
            netricsa_subtitles: true,
            sam_voice: true,
            sam_subtitles: true,
            npc_voice: true,
            npc_subtitles: true,
        }
    }
}

impl SpeechSettings {
    /// Whether the voice of `speaker`'s lines is played.
    pub fn voice_of(&self, speaker: Speaker) -> bool {
        match speaker {
            Speaker::Netricsa => self.netricsa_voice,
            Speaker::Player => self.sam_voice,
            Speaker::Puppet => self.npc_voice,
        }
    }

    /// Whether the text of `speaker`'s lines is written on the HUD.
    pub fn subtitles_of(&self, speaker: Speaker) -> bool {
        match speaker {
            Speaker::Netricsa => self.netricsa_subtitles,
            Speaker::Player => self.sam_subtitles,
            Speaker::Puppet => self.npc_subtitles,
        }
    }
}

/// The controller dead zone slider's position when nothing else decides: the original's default of 50 of 100.
pub const DEFAULT_CONTROLLER_DEAD_ZONE: f32 = 0.5;

/// The mouse sensitivity the screen offers, as a multiplier of the look speed (`1` is the engine's own).
pub const SENSITIVITY_RANGE: (f32, f32) = (0.25, 4.0);

/// How the game plays: the campaign difficulty (T09-002, `sgp_gdGameDifficulty`, `docs/re/helper-classes-params.md` §4), the two weapon options the
/// menu has had since T09-192 and T09-186, and how the mouse turns the view. The rest of the session options (`crate::rules::GameRules`) have no
/// settings-screen row yet (follow-up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameplaySettings {
    /// `sgp_gdGameDifficulty`: **Spec** default Normal (`docs/re/helper-classes-params.md` §4).
    pub difficulty: Difficulty,
    /// `sgp_bUseComboWeapons`: a different weapon in each hand (T09-192). On (T10-202; the original has it off).
    pub combo_weapons: bool,
    /// `sgp_bEnableSprinting`: the sprint key works (the original's "Enable sprinting" option of the game page, T10-130). On (T10-202;
    /// the original has it off).
    pub sprinting: bool,
    /// The profile's "Auto aim" (`en_bAutoAiming`, `opslAutoAim`; T09-240): shots bend towards a puppet near the view ray (`crate::auto_aim`). On unless
    /// chosen otherwise, which is the engine's own choice: a new profile of the original has it off (T09-891, `T09-893`).
    pub auto_aiming: bool,
    /// The profile's "Auto weapon change" (`opslAutoWeaponChange`, T09-891): whether a weapon picked up comes to hand. Always, unless chosen
    /// otherwise, as in a new profile of the original.
    pub auto_weapon_change: AutoChangeWeapon,
    /// The profile's "View bobbing" (`opslViewBobbing`, T09-891): the view leans as Sam goes sideways. On, as in the original.
    pub view_bobbing: bool,
    /// The profile's "Use auto jump" (`opslUseAutoJump`, T09-891): Sam jumps onto what is in his way by himself. On, as in the original.
    pub auto_jump: bool,
    /// The profile's "Flip fire buttons" (`opslFlipFireButtons`, T09-891): with a weapon of his choice in each hand, the first fire button fires
    /// the left hand and the second the right one. On, as in the original; on a gamepad it means the opposite, there too.
    pub flip_fire_buttons: bool,
    /// The profile's "Prefers third person view" (`en_bPrefersThirdPersonView`, `opslPrefersThirdPersonView`; T09-224): a level starts with the camera behind Sam.
    pub prefers_third_person: bool,
    /// The profile option "weapons list": `false` is the list across the top of the screen (the original's default), `true` the list at the right edge
    /// (T09-186).
    pub vertical_weapons_list: bool,
    /// The game option "puppet radar" (`opslShowPuppetRadar`, T09-291): off, the default as in the original, or where
    /// the radar stands.
    pub puppet_radar: RadarPlace,
    /// The original's "Puppet radar offset Y" box (its profile's advanced options): how far down the radar is moved on
    /// the 640 x 480 HUD canvas, negative up.
    pub puppet_radar_offset: i16,
    /// How much a mouse movement turns the view, within [`SENSITIVITY_RANGE`]; `1` is the original's speed at its default profile: 0.003 radian per mouse count (T10-096).
    pub mouse_sensitivity: f32,
    /// Moving the mouse up looks down.
    pub invert_mouse: bool,
    /// Each frame's mouse movement is averaged with the frame before's (`inp_bMouseSmoothing`, the profile's "Mouse smoothing", on in the original;
    /// T10-097).
    pub mouse_smoothing: bool,
    /// The profile's controller dead zone slider as a fraction `0.0..=1.0` of its 0 to 100 (`sldDeadZone`); the original's default is 50, `0.5`. It sets the
    /// dead zone of the pad sticks (5000 to 25000 of 32767, `ss2_platform::gamepad::stick_dead_zone_of_slider`), live.
    pub controller_dead_zone: f32,
}

impl Default for GameplaySettings {
    fn default() -> Self {
        Self {
            difficulty: Difficulty::default(),
            combo_weapons: true,
            sprinting: true,
            auto_aiming: true,
            auto_weapon_change: AutoChangeWeapon::On,
            view_bobbing: true,
            auto_jump: true,
            flip_fire_buttons: true,
            prefers_third_person: false,
            vertical_weapons_list: false,
            puppet_radar: RadarPlace::Off,
            puppet_radar_offset: 0,
            mouse_sensitivity: 1.0,
            invert_mouse: false,
            mouse_smoothing: true,
            controller_dead_zone: DEFAULT_CONTROLLER_DEAD_ZONE,
        }
    }
}

/// The session rules the Game page lets the player set (the `sgp_*` options of `crate::rules::GameRuleToggles`), apart from sprinting and the combo weapons
/// which have rows of their own in [`GameplaySettings`]. Values as the original holds them (`-1` is its "not set"); the defaults are those of
/// [`GameRuleToggles::SINGLE_PLAYER`]. The rows shown for a field are in [`RULE_ROWS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RulesSettings {
    /// `sgp_bEnableRocketJumping`.
    pub rocket_jumping: bool,
    /// `sgp_bInfiniteAmmo`.
    pub infinite_ammo: bool,
    /// `sgp_bUseLives`.
    pub use_lives: bool,
    /// `sgp_ctMaxLives`.
    pub max_lives: u32,
    /// `sgp_iEnemyMultiplier`: the row shows 1 for anything below 1 ("not set").
    pub enemy_multiplier: i32,
    /// `sgp_iExtraEnemyStrength`, per cent.
    pub extra_enemy_strength: i32,
    /// `sgp_bFriendlyFire` (co-op).
    pub friendly_fire: bool,
    /// `sgp_iEnemyMultiplierPerPlayer`, per cent of one more enemy per player (co-op): the row shows 0 for the "not set" `-1`.
    pub enemy_multiplier_per_player: i32,
    /// `sgp_iEnemyStrengthPerPlayer`, per cent of extra toughness per extra player (co-op).
    pub enemy_strength_per_player: i32,
    /// `sgp_iEnemyMaxMultiplier`, per cent (T09-788): no row yet; kept as it is.
    pub enemy_max_multiplier: i32,
    /// `sgp_bRespawnInPlaceInCoop` (co-op, T10-151).
    pub respawn_in_place: bool,
    /// `sgp_bWeaponStaysInCoop` (co-op, T10-151).
    pub weapons_stay: bool,
    /// `sgp_bAmmoStaysInCoop` (co-op, T10-151).
    pub ammo_stays: bool,
    /// `sgp_bHealthAndArmorStayInCoop` (co-op, T10-151).
    pub health_armor_stay: bool,
    /// `sgp_bDisableSeriousBombs` (co-op, T10-151).
    pub disable_serious_bombs: bool,
}

impl Default for RulesSettings {
    fn default() -> Self {
        let d = GameRuleToggles::SINGLE_PLAYER;
        Self {
            rocket_jumping: d.rocket_jumping_enabled,
            infinite_ammo: d.infinite_ammo,
            use_lives: d.use_lives,
            max_lives: d.max_lives,
            enemy_multiplier: d.enemy_multiplier,
            extra_enemy_strength: d.extra_enemy_strength,
            friendly_fire: d.friendly_fire,
            enemy_multiplier_per_player: d.enemy_multiplier_per_player,
            enemy_strength_per_player: d.enemy_strength_per_player,
            enemy_max_multiplier: d.enemy_max_multiplier,
            respawn_in_place: d.respawn_in_place,
            weapons_stay: d.weapons_stay,
            ammo_stays: d.ammo_stays,
            health_armor_stay: d.health_armor_stay,
            disable_serious_bombs: d.disable_serious_bombs,
        }
    }
}

impl RulesSettings {
    /// `base` (the toggles in force, which also hold sprinting and the combo weapons) with these rules over it.
    #[must_use]
    pub fn over(&self, base: GameRuleToggles) -> GameRuleToggles {
        GameRuleToggles {
            rocket_jumping_enabled: self.rocket_jumping,
            infinite_ammo: self.infinite_ammo,
            use_lives: self.use_lives,
            max_lives: self.max_lives,
            enemy_multiplier: self.enemy_multiplier,
            extra_enemy_strength: self.extra_enemy_strength,
            friendly_fire: self.friendly_fire,
            enemy_multiplier_per_player: self.enemy_multiplier_per_player,
            enemy_strength_per_player: self.enemy_strength_per_player,
            enemy_max_multiplier: self.enemy_max_multiplier,
            respawn_in_place: self.respawn_in_place,
            weapons_stay: self.weapons_stay,
            ammo_stays: self.ammo_stays,
            health_armor_stay: self.health_armor_stay,
            disable_serious_bombs: self.disable_serious_bombs,
            ..base
        }
    }
}

/// The rule rows at the end of the Game page, in screen order, and those of them that only a co-op game uses ([`COOP_ONLY_ROWS`]).
pub const RULE_ROWS: [&str; 14] = [
    "rocket_jumping",
    "infinite_ammo",
    "use_lives",
    "max_lives",
    "enemy_multiplier",
    "extra_enemy_strength",
    "friendly_fire",
    "enemy_multiplier_per_player",
    "enemy_strength_per_player",
    "respawn_in_place",
    "weapons_stay",
    "ammo_stays",
    "health_armor_stay",
    "disable_serious_bombs",
];
/// The rows of [`RULE_ROWS`] that matter only in a co-op game: a host leaves them in `hidden` of [`build_screen_without`] unless the player is hosting.
pub const COOP_ONLY_ROWS: [&str; 8] = [
    "friendly_fire",
    "enemy_multiplier_per_player",
    "enemy_strength_per_player",
    "respawn_in_place",
    "weapons_stay",
    "ammo_stays",
    "health_armor_stay",
    "disable_serious_bombs",
];
/// The rows that change nothing in the game today, which the app leaves off its screens (`hidden` of [`build_screen_without`]) so that no player moves a row that
/// does nothing; the values stay in the settings and in `options.toml`, and the screen reads them back from the settings in force (T10-168).
///
/// * `max_decals`: the original leaves no bullet hole, scorch or stain on a surface (`QualitySettings::max_decals`), so there is nothing to cap.
/// * `connection_type`, `max_bps_down`, `max_bps_up`: the original's limits of a connection; the co-op game's own netcode (`ss2_game::coop`) does not read them (a
///   snapshot has its own byte budget, `coop_relevancy::Budget`), and the figures, 7,500 bytes a second up by default, would only starve it.
pub const UNUSED_ROWS: [&str; 4] = [
    "max_decals",
    "connection_type",
    "max_bps_down",
    "max_bps_up",
];
/// The largest values of the rule rows (their ends).
const MAX_LIVES_ROW: u32 = 99;
const ENEMY_MULTIPLIER_ROW: u32 = 11;
/// The options file's line for [`RulesSettings::enemy_max_multiplier`].
const MAX_MULTIPLIER_LINE: &str = "enemy_max_multiplier";
/// The options line of the level started last (T10-164).
const LAST_LEVEL_LINE: &str = "last_level";
/// The options line of the monitor a fullscreen window was last put on (T10-193).
const MONITOR_LINE: &str = "monitor";
const STRENGTH_ROW: u32 = 300;
const PER_PLAYER_MULTIPLIER_ROW: u32 = 500;
const PER_PLAYER_STRENGTH_ROW: u32 = 200;
fn row_end(max: u32) -> i32 {
    i32::try_from(max).unwrap_or(i32::MAX)
}

/// How many crosshair pictures the options screen offers (`PlayerCrosshairs.rsc` holds twenty).
pub const CROSSHAIR_PICTURES: u8 = 20;
/// The words of the crosshair colour row, in the order of the original's colour box.
pub const CROSSHAIR_COLOR_WORDS: [&str; 8] = [
    "white", "red", "green", "blue", "yellow", "cyan", "magenta", "black",
];
/// The smallest and largest crosshair size the screen offers (the size the original's options store; its slider starts at 0.75).
pub const CROSSHAIR_SIZE_RANGE: (f32, f32) = (0.25, 2.0);
/// The crosshair size the row shows when nothing else decides (the original's slider default).
pub const DEFAULT_CROSSHAIR_SIZE: f32 = 0.75;

/// The crosshair choices the player made on the settings screen. A `None` is **not chosen**: the active profile of the player's own install decides it (the app
/// shows that value on the row and keeps the field `None` until the player picks something else), so it is not written to the options file either.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CrosshairSettings {
    /// The picture, 0 to [`CROSSHAIR_PICTURES`] minus one (the row shows it from 1).
    pub picture: Option<u8>,
    /// The colour, an index into [`CROSSHAIR_COLOR_WORDS`].
    pub color: Option<u8>,
    /// The size, within [`CROSSHAIR_SIZE_RANGE`].
    pub size: Option<f32>,
}

/// The connection types of the original's network options (`CMSNetworkOptions`), by the words of the row.
pub const CONNECTION_WORDS: [&str; 4] = ["56k modem", "ISDN", "Cable/ADSL", "Custom"];
/// What each of the first three connection types allows, as (upstream, downstream) bytes per second: the original's presets (`docs/re/menu-classes-options.md`
/// section 6).
pub const CONNECTION_PRESETS: [(u32, u32); 3] =
    [(3_000, 12_000), (5_000, 65_536), (7_500, 100_000)];
/// The smallest and largest upstream limit of the custom connection, and the step of its row (the original's integer box).
pub const UPSTREAM_RANGE: (u32, u32, u32) = (2_000, 10_000, 500);
/// The smallest and largest downstream limit of the custom connection, and the step of its row.
pub const DOWNSTREAM_RANGE: (u32, u32, u32) = (10_000, 200_000, 5_000);
/// The connection type of a fresh install: `Cable/ADSL`, whose preset is the original's default pair.
pub const DEFAULT_CONNECTION: usize = 2;

/// The network options (the original's `cli_iMaxOutBPS` and `cli_iMaxBPS` through its connection type box). Nothing in the game connects yet, so nothing
/// reads them: they are kept in the options file for the multiplayer to come (T10-018b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkSettings {
    /// The connection type, an index into [`CONNECTION_WORDS`]; the last one, `Custom`, uses the two limits below.
    pub connection: usize,
    /// The upstream limit of `Custom`, bytes per second.
    pub max_up_bps: u32,
    /// The downstream limit of `Custom`, bytes per second.
    pub max_down_bps: u32,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        let (up, down) = CONNECTION_PRESETS[DEFAULT_CONNECTION];
        Self {
            connection: DEFAULT_CONNECTION,
            max_up_bps: up,
            max_down_bps: down,
        }
    }
}

impl NetworkSettings {
    /// The (upstream, downstream) limits in force: the connection type's preset, or for `Custom` the two chosen limits.
    pub fn limits(&self) -> (u32, u32) {
        CONNECTION_PRESETS
            .get(self.connection)
            .copied()
            .unwrap_or((self.max_up_bps, self.max_down_bps))
    }
}

/// How many steps the gamma, brightness and contrast sliders have, and the one they start on (the original's sliders run 0 to 100 in steps of 2 and start in the
/// middle, which is the engine's own gamma 1, brightness 0 and contrast 1).
pub const DISPLAY_SLIDER: (u32, u32, u32) = (0, 100, 2);
/// The slider position of the shipped values.
pub const DISPLAY_SLIDER_DEFAULT: u32 = 50;

/// The picture's display ramp the player chose (T04-107): the original's `gfx_fGamma`, `gfx_fBrightness` and `gfx_fContrast`. The rows show the original's slider
/// positions (0 to 100); a position `s` stands for a gamma of `0.5 + s / 100` (0.5 to 1.5), a brightness of `s / 100 - 0.5` (-0.5 to 0.5) and a contrast of
/// `s / 50` (0 to 2, the engine holds it to 0.1 or more). The defaults are the shipped values, which make the ramp the identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySettings {
    /// `gfx_fGamma`, 0.5 to 1.5.
    pub gamma: f32,
    /// `gfx_fBrightness`, -0.5 to 0.5.
    pub brightness: f32,
    /// `gfx_fContrast`, 0 to 2.
    pub contrast: f32,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            gamma: 1.0,
            brightness: 0.0,
            contrast: 1.0,
        }
    }
}

impl DisplaySettings {
    /// The values of an install's options file, put on the sliders' grid (a value past the slider's end is held at it), so that reading the rows back never
    /// changes what the file said by more than one slider step.
    pub fn from_install(gamma: f32, brightness: f32, contrast: f32) -> Self {
        Self {
            gamma: Self::gamma_of(Self::gamma_slider(gamma)),
            brightness: Self::brightness_of(Self::brightness_slider(brightness)),
            contrast: Self::contrast_of(Self::contrast_slider(contrast)),
        }
    }

    /// The slider position (0 to 100) of a gamma.
    pub fn gamma_slider(gamma: f32) -> u32 {
        slider_position((gamma - 0.5) * 100.0)
    }

    /// The gamma of a slider position.
    pub fn gamma_of(slider: u32) -> f32 {
        0.5 + slider as f32 / 100.0
    }

    /// The slider position of a brightness.
    pub fn brightness_slider(brightness: f32) -> u32 {
        slider_position((brightness + 0.5) * 100.0)
    }

    /// The brightness of a slider position.
    pub fn brightness_of(slider: u32) -> f32 {
        slider as f32 / 100.0 - 0.5
    }

    /// The slider position of a contrast.
    pub fn contrast_slider(contrast: f32) -> u32 {
        slider_position(contrast * 50.0)
    }

    /// The contrast of a slider position.
    pub fn contrast_of(slider: u32) -> f32 {
        slider as f32 / 50.0
    }
}

/// A slider position from a value in slider units: whole, within the slider.
fn slider_position(units: f32) -> u32 {
    if units.is_finite() {
        (units.round().max(0.0) as u32).min(DISPLAY_SLIDER.1)
    } else {
        DISPLAY_SLIDER_DEFAULT
    }
}

/// Everything the settings screen edits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameSettings {
    /// The gamma, brightness and contrast the player chose (T04-107).
    pub display: DisplaySettings,
    /// The crosshair picture, colour and size the player chose.
    pub crosshair: CrosshairSettings,
    /// Window, resolution, camera.
    pub video: VideoSettings,
    /// Graphics quality.
    pub quality: QualitySettings,
    /// Bus volumes.
    pub audio: AudioSettings,
    /// The name of the sound device the player chose to play on (T06-023); `None` is the system's default. A name that no
    /// device has at the moment is kept.
    pub output_device: Option<String>,
    /// The campaign difficulty (T09-002).
    pub gameplay: GameplaySettings,
    /// The session rules of the Game page (lives, rocket jumping, enemy multipliers, ...).
    pub rules: RulesSettings,
    /// Which speakers are heard and written.
    pub speech: SpeechSettings,
    /// The language the player chose: a language folder of the install or `english`; empty is automatic.
    pub language: String,
    /// The id of the level started last, which the level list opens on (T10-164); empty before the first. No row of the
    /// screen.
    pub last_level: String,
    /// Accessibility options.
    pub accessibility: AccessibilitySettings,
    /// The connection type and its limits.
    pub network: NetworkSettings,
}

impl GameSettings {
    /// The settings of the existing settings file (`vsync`, `fullscreen` as borderless, the master, music and effects volumes, the difficulty and the two
    /// weapon options) on top of the defaults. An unrecognised `core.difficulty` name (should not happen: `Settings::clamped` already normalizes it) falls back to the default difficulty rather
    /// than refusing the whole file.
    pub fn from_core(core: &Settings) -> Self {
        let mut s = Self::default();
        s.video.vsync = core.vsync;
        s.video.window_mode = if core.fullscreen {
            WindowMode::Borderless
        } else {
            WindowMode::Windowed
        };
        s.audio.master = core.master_volume;
        s.audio.music = core.music_volume;
        s.audio.sfx = core.sfx_volume;
        s.gameplay.difficulty = Difficulty::from_name(&core.difficulty).unwrap_or_default();
        s.gameplay.combo_weapons = core.combo_weapons;
        s.gameplay.vertical_weapons_list = core.vertical_weapons_list;
        s
    }

    /// Write the eight values the settings file has into `core` (fullscreen is true for borderless and exclusive); everything else in `core` is left alone.
    pub fn write_core(&self, core: &mut Settings) {
        core.vsync = self.video.vsync;
        core.fullscreen = self.video.window_mode != WindowMode::Windowed;
        core.master_volume = self.audio.master;
        core.music_volume = self.audio.music;
        core.sfx_volume = self.audio.sfx;
        core.difficulty = self.gameplay.difficulty.name().to_owned();
        core.combo_weapons = self.gameplay.combo_weapons;
        core.vertical_weapons_list = self.gameplay.vertical_weapons_list;
    }
}

// ------------------------------------------------------------------------ names

const WINDOW_MODES: [(&str, WindowMode); 3] = [
    ("windowed", WindowMode::Windowed),
    ("borderless", WindowMode::Borderless),
    ("exclusive", WindowMode::Exclusive),
];
const ASPECTS: [(&str, AspectMode); 2] = [
    ("letterbox", AspectMode::Letterbox),
    ("expand", AspectMode::Expand),
];

/// The UI scale the screen offers (the smaller-UI range of `ss2_ui::scale`).
const UI_SCALE_RANGE: (f32, f32) = (0.5, 1.0);

/// The words of the "Voice" row, low first.
pub const VOICE_WORDS: [&str; 2] = ["low", "high"];

/// The names of the rows of the Video tab, in screen order.
pub const VIDEO_ROWS: [&str; 13] = [
    "window_mode",
    "resolution",
    "msaa",
    "texture_detail",
    "quality_preset",
    "crumbs",
    "debris",
    "vsync",
    "max_fps",
    "fov",
    "gamma",
    "aspect",
    "ui_scale",
];

/// The two rows of the Video page that belong to the graphics quality: the original's texture size box and its quality preset box (T10-140). Their
/// section is [`Section::Graphics`] although they stand on the Video page.
pub const VIDEO_PAGE_QUALITY_ROWS: [&str; 2] = ["texture_detail", "quality_preset"];

/// The id of the quality preset selector: a row of the Video page whose words are the preset names of [`QualityTier`] and `custom`. It has no value of its
/// own: it shows the preset the graphics rows equal (see `quality_link`), so it is not saved.
pub const QUALITY_PRESET_ROW: &str = "quality_preset";

/// The anti-aliasing level (an index of [`AA_LEVEL_WORDS`]) each quality preset sets with the graphics rows, as the original's presets set `gfx_iAntiAliasing`
/// (0, 0, 1, 2, 2 over its five levels): off for the lowest preset, 2x for the middle one, 4x for the two best.
const TIER_AA_LEVEL: [u8; 4] = [0, 1, 2, 2];

/// The rows the Graphics tab (the original's advanced video options) has besides every quality option, after them: the original's brightness and contrast
/// sliders (T04-107). Its gamma slider stands on the Video page, as in the original's video options.
pub const GRAPHICS_EXTRA_ROWS: [&str; 2] = ["brightness", "contrast"];

/// The rows of the Audio page that are no volume: the original's "Menu music", "Voice" (T10-141) and "Max sounds" boxes, and
/// our own "Output device" box (T06-023).
pub const AUDIO_EXTRA_ROWS: [&str; 4] = [
    "menu_music",
    "voice_level",
    "sound_count",
    OUTPUT_DEVICE_ROW,
];

/// The id of the "Output device" row.
pub const OUTPUT_DEVICE_ROW: &str = "output_device";
/// The first word of the "Output device" row: play on whatever the system plays on.
pub const SYSTEM_DEFAULT_DEVICE: &str = "System default";

/// The words of the "Output device" row: the system's default, the `devices` that are there, and the `chosen` one if it is
/// not among them; each once.
pub fn output_device_words(devices: &[String], chosen: Option<&str>) -> Vec<String> {
    let mut words = vec![SYSTEM_DEFAULT_DEVICE.to_owned()];
    for name in devices.iter().map(String::as_str).chain(chosen) {
        if !words.iter().any(|w| w == name) {
            words.push(name.to_owned());
        }
    }
    words
}

fn output_device_row(chosen: Option<&str>) -> RowSpec {
    RowSpec::new(
        OUTPUT_DEVICE_ROW,
        "Output device",
        RowKind::Choice(output_device_words(&[], chosen)),
        SYSTEM_DEFAULT_DEVICE,
    )
    .format(ValueFormat::Verbatim)
}

/// The names of the rows of the Audio tab (the bus order of `Bus::ALL`, then the movie volume, which is no bus).
pub const AUDIO_ROWS: [&str; 6] = [
    "master_volume",
    "music_volume",
    "sfx_volume",
    "voice_volume",
    "ui_volume",
    "movie_volume",
];

/// The names of the rows of the Gameplay tab (T09-002, T09-192, T09-186, T04-052), in screen order.
pub const GAMEPLAY_ROWS: [&str; 36] = [
    "difficulty",
    "netricsa_voice",
    "netricsa_subtitles",
    "sam_voice",
    "sam_subtitles",
    "npc_voice",
    "npc_subtitles",
    "puppet_radar",
    "puppet_radar_offset",
    "combo_weapons",
    "sprinting",
    "auto_aim",
    "auto_weapon_change",
    "view_bobbing",
    "auto_jump",
    "flip_fire_buttons",
    "prefers_third_person",
    "vertical_weapons_list",
    "crosshair_picture",
    "crosshair_color",
    "crosshair_size",
    "rocket_jumping",
    "infinite_ammo",
    "use_lives",
    "max_lives",
    "enemy_multiplier",
    "extra_enemy_strength",
    "friendly_fire",
    "enemy_multiplier_per_player",
    "enemy_strength_per_player",
    "respawn_in_place",
    "weapons_stay",
    "ammo_stays",
    "health_armor_stay",
    "disable_serious_bombs",
    LANGUAGE_ROW,
];
/// The row of the game's language: [`LANGUAGE_WORDS`] and, added by the host ([`language_words`]), the language folders
/// of the install.
pub const LANGUAGE_ROW: &str = "language";
/// The two words the language row always has: the install's and the system's choice, and English.
pub const LANGUAGE_WORDS: [&str; 2] = ["auto", "english"];
/// The longest name of a language folder an options file may hold.
const LANGUAGE_MAX: usize = 16;

/// The words of the language row for an install with the language folders `folders`, with `current`
/// ([`GameSettings::language`]) among them.
pub fn language_words(folders: &[String], current: &str) -> Vec<String> {
    let mut words: Vec<String> = LANGUAGE_WORDS.iter().map(|w| (*w).to_owned()).collect();
    for name in folders.iter().map(String::as_str).chain([current]) {
        if !name.is_empty() && !words.iter().any(|w| w == name) {
            words.push(name.to_owned());
        }
    }
    words
}

fn language_word(language: &str) -> &str {
    if language.is_empty() {
        LANGUAGE_WORDS[0]
    } else {
        language
    }
}

/// The setting a word of the language row stands for.
fn language_of(word: &str) -> String {
    if word == LANGUAGE_WORDS[0] {
        String::new()
    } else {
        word.to_owned()
    }
}

/// The names of the rows of the Network tab, in screen order.
pub const NETWORK_ROWS: [&str; 3] = ["connection_type", "max_bps_down", "max_bps_up"];
/// The rows of the Controls tab that are plain settings, before the key rows.
pub const CONTROLS_ROWS: [&str; 4] = [
    "mouse_sensitivity",
    "invert_mouse",
    "mouse_smoothing",
    "controller_dead_zone",
];
/// What the id of a key row starts with (`RowKind::Key`, added by the host).
pub const KEY_ROW_PREFIX: &str = "key_";
/// The title of the tab of the pad's buttons, the original's "controller controls". It is there only when the
/// host gives key rows whose ids start with [`PAD_ROW_PREFIX`], is the
/// last one, and takes the pad's dead zone with it. Its rows are of [`Section::Controls`].
pub const CONTROLLER_TAB: &str = "Controller";

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn name_of<T: Copy + PartialEq>(table: &[(&'static str, T)], v: T) -> &'static str {
    table.iter().find(|(_, x)| *x == v).map_or("?", |(n, _)| n)
}

fn size_text(size: (u32, u32)) -> String {
    format!("{}x{}", size.0, size.1)
}

fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Which part of the game a row belongs to, or `None` for a name the screen does not have.
pub fn section_of(id: &str) -> Option<Section> {
    if VIDEO_PAGE_QUALITY_ROWS.contains(&id) {
        Some(Section::Graphics)
    } else if VIDEO_ROWS.contains(&id) {
        Some(Section::Video)
    } else if AUDIO_ROWS.contains(&id) || AUDIO_EXTRA_ROWS.contains(&id) {
        Some(Section::Audio)
    } else if GAMEPLAY_ROWS.contains(&id) {
        Some(Section::Gameplay)
    } else if CONTROLS_ROWS.contains(&id) || id.starts_with(KEY_ROW_PREFIX) {
        Some(Section::Controls)
    } else if NETWORK_ROWS.contains(&id) {
        Some(Section::Network)
    } else if OPTION_NAMES.contains(&id) {
        Some(Section::Accessibility)
    } else if GRAPHICS_EXTRA_ROWS.contains(&id)
        || QualitySettings::options().iter().any(|o| o.name == id)
    {
        Some(Section::Graphics)
    } else {
        None
    }
}

/// The parts of the game a list of changes touches, in a fixed order, each once: what to re-apply.
pub fn affected_sections(changes: &[Change]) -> Vec<Section> {
    let mut out: Vec<Section> = changes.iter().filter_map(|c| section_of(&c.id)).collect();
    out.sort();
    out.dedup();
    out
}

// ------------------------------------------------------------------------ rows

fn humanize_id(id: &str) -> String {
    let mut s = id.replace('_', " ");
    if let Some(first) = s.get(..1) {
        let up = first.to_uppercase();
        s.replace_range(..1, &up);
    }
    s
}

fn quality_label(id: &str) -> String {
    match id {
        "shadows" => "Shadows".to_owned(),
        "texture_detail" => "Texture detail".to_owned(),
        "anisotropy" => "Anisotropic filtering".to_owned(),
        "lod_bias" => "Model detail bias".to_owned(),
        "view_distance" => "View distance".to_owned(),
        "particle_density" => "Particle density".to_owned(),
        "bloom" => "Bloom".to_owned(),
        "render_scale" => "Render scale".to_owned(),
        "dynamic_resolution" => "Dynamic resolution".to_owned(),
        "max_decals" => "Maximum decals".to_owned(),
        other => humanize_id(other),
    }
}

fn quality_row(desc: &OptionDesc) -> RowSpec {
    let id = desc.name;
    let defaults = QualitySettings::default();
    let (kind, format) = match &desc.kind {
        OptionKind::Choice(words) => (
            RowKind::Choice(words.iter().map(|w| (*w).to_owned()).collect()),
            if id == "anisotropy" {
                ValueFormat::Suffix("x")
            } else {
                ValueFormat::Plain
            },
        ),
        OptionKind::Range { min, max } => {
            let step = match id {
                "lod_bias" => 0.25,
                "view_distance" => 0.1,
                "particle_density" | "render_scale" => 0.05,
                _ => (max - min) / 20.0,
            };
            let format = match id {
                "view_distance" | "particle_density" | "render_scale" => ValueFormat::Percent,
                _ => ValueFormat::Plain,
            };
            (
                RowKind::Range {
                    min: *min,
                    max: *max,
                    step,
                },
                format,
            )
        }
        OptionKind::Count { min, max } => (
            RowKind::Count {
                min: *min,
                max: *max,
                step: if id == "max_decals" {
                    50
                } else {
                    ((max - min) / 20).max(1)
                },
            },
            ValueFormat::Plain,
        ),
        OptionKind::Toggle => (RowKind::Toggle, ValueFormat::Plain),
    };
    // An option this build does not know has no default of ours: use the lowest value.
    let default = defaults.get(id).unwrap_or_else(|| match &desc.kind {
        OptionKind::Choice(words) => words.first().map_or_else(String::new, |w| (*w).to_owned()),
        OptionKind::Range { min, .. } => min.to_string(),
        OptionKind::Count { min, .. } => min.to_string(),
        OptionKind::Toggle => "off".to_owned(),
    });
    RowSpec::new(id, &quality_label(id), kind, &default).format(format)
}

fn accessibility_row(id: &str) -> Option<RowSpec> {
    let words = |w: &[&str]| RowKind::Choice(w.iter().map(|s| (*s).to_owned()).collect());
    let hold = || words(&["hold", "toggle"]);
    let (label, kind, format) = match id {
        "text_scale" => (
            "Text size",
            RowKind::Range {
                min: 0.8,
                max: 2.0,
                step: 0.1,
            },
            ValueFormat::Percent,
        ),
        "colorblind" => (
            "Colour-blind mode",
            words(&["off", "protanopia", "deuteranopia", "tritanopia"]),
            ValueFormat::Plain,
        ),
        "subtitle_size" => (
            "Subtitle size",
            words(&["small", "medium", "large", "extra_large"]),
            ValueFormat::Plain,
        ),
        "subtitle_background" => (
            "Subtitle background",
            words(&["none", "translucent", "opaque"]),
            ValueFormat::Plain,
        ),
        "reduce_flashing" => ("Reduce flashing", RowKind::Toggle, ValueFormat::Plain),
        "reduce_motion" => ("Reduce motion", RowKind::Toggle, ValueFormat::Plain),
        "high_contrast" => ("High contrast", RowKind::Toggle, ValueFormat::Plain),
        "crouch" => ("Crouch", hold(), ValueFormat::Plain),
        "sprint" => ("Sprint", hold(), ValueFormat::Plain),
        "scope" => ("Sniper scope", hold(), ValueFormat::Plain),
        _ => return None,
    };
    let default = AccessibilitySettings::default().get(id)?;
    Some(RowSpec::new(id, label, kind, &default).format(format))
}

/// The resolutions to offer: the monitor's list (see `ss2_platform_api::resolution_list`) and `current`, each once, smallest first.
fn resolution_words(resolutions: &[(u32, u32)], current: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = resolutions.to_vec();
    sizes.push(current);
    sizes.sort_by_key(|&(w, h)| (u64::from(w) * u64::from(h), w));
    sizes.dedup();
    sizes
}

fn video_rows(resolutions: &[(u32, u32)], current: (u32, u32)) -> Vec<RowSpec> {
    let sizes = resolution_words(resolutions, current);
    let defaults = VideoSettings::default();
    // The default resolution is the one of a fresh install if the monitor offers it, else the largest it offers.
    let default_size = if sizes.contains(&defaults.resolution) {
        defaults.resolution
    } else {
        sizes.last().copied().unwrap_or(defaults.resolution)
    };
    vec![
        RowSpec::new(
            "window_mode",
            "Display mode",
            RowKind::Choice(WINDOW_MODES.iter().map(|(n, _)| (*n).to_owned()).collect()),
            name_of(&WINDOW_MODES, defaults.window_mode),
        )
        .risky(),
        RowSpec::new(
            "resolution",
            "Resolution",
            RowKind::Choice(sizes.iter().map(|s| size_text(*s)).collect()),
            &size_text(default_size),
        )
        .risky()
        // Borderless fullscreen takes the screen's own size, so the row has nothing to say there (T10-193).
        .quiet_when("window_mode", name_of(&WINDOW_MODES, WindowMode::Borderless))
        .hint("The size of a window, or of exclusive fullscreen. Borderless fullscreen always has the screen's own size."),
        RowSpec::new(
            "msaa",
            "Anti-aliasing",
            RowKind::Choice(aa_words(
                OFFERED_AA_LEVELS.load(std::sync::atomic::Ordering::Relaxed),
            )),
            unchosen_aa_word(),
        )
        .hint("Multisampling (2x to 16x) or FXAA; takes effect when the next level loads."),
        // The original's texture size and quality boxes (its Video page lists them after the anti-aliasing box); the texture row is the same setting the
        // advanced page used to list (T10-103).
        QualitySettings::options()
            .iter()
            .find(|o| o.name == "texture_detail")
            .map(quality_row)
            .expect("the quality options have the texture detail"),
        RowSpec::new(
            QUALITY_PRESET_ROW,
            "Quality",
            RowKind::Choice(quality_preset_words()),
            &default_quality_word(),
        ),
        // The original's "Crumbs" box (T04-091), of its advanced video options.
        RowSpec::new(
            "crumbs",
            "Crumbs",
            RowKind::Choice(CRUMB_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            CRUMB_WORDS[0],
        )
        .hint("Grass and pebbles. From the next level."),
        RowSpec::new(
            "debris",
            "Debris pieces",
            RowKind::Choice(DEBRIS_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            &debris_text(defaults.max_debris),
        )
        .hint("How many pieces of broken things lie about."),
        RowSpec::new(
            "vsync",
            "Vertical sync",
            RowKind::Toggle,
            on_off(defaults.vsync),
        ),
        RowSpec::new(
            "max_fps",
            "Maximum FPS",
            RowKind::Choice(MAX_FPS_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            MAX_FPS_WORDS[0],
        ),
        RowSpec::new(
            "fov",
            "Field of view",
            RowKind::Range {
                min: FOV_RANGE.0,
                max: FOV_RANGE.1,
                step: 5.0,
            },
            // In degrees, without the sign: the menu's font has none and drew a question mark (T10-215).
            &defaults.fov.to_string(),
        ),
        slider_row("gamma", "Gamma"),
        RowSpec::new(
            "aspect",
            "HUD on wide screens",
            RowKind::Choice(ASPECTS.iter().map(|(n, _)| (*n).to_owned()).collect()),
            name_of(&ASPECTS, defaults.ui.aspect),
        )
        .format(ValueFormat::Words(&[
            ("letterbox", "Centred"),
            ("expand", "Spread out"),
        ]))
        .hint("Where the HUD sits on a screen wider than 16:9: near the middle, or out to 21:9."),
        RowSpec::new(
            "ui_scale",
            "Menu and HUD size",
            RowKind::Range {
                min: UI_SCALE_RANGE.0,
                max: UI_SCALE_RANGE.1,
                step: 0.05,
            },
            &defaults.ui.user_scale.to_string(),
        )
        .format(ValueFormat::Percent)
        .hint("The size of the HUD, the menus, the chat and the scoreboard."),
    ]
}

/// The words of the quality row: the preset names, lowest first, then `custom`.
fn quality_preset_words() -> Vec<String> {
    QualityTier::ALL
        .iter()
        .map(|t| t.name().to_owned())
        .chain(["custom".to_owned()])
        .collect()
}

/// The word the quality row shows for the default settings (the default quality is a preset's).
fn default_quality_word() -> String {
    QualitySettings::default()
        .tier_matching()
        .map_or_else(|| "custom".to_owned(), |t| t.name().to_owned())
}

/// What each quality preset stands for: every graphics row of the preset ([`QualitySettings::preset`]) and the anti-aliasing level of the Video page. The
/// original's quality box sets the same kind of list (texture size, anti-aliasing, anisotropy, shadows, crumbs, effects, ...) through its 28 variables
/// (`docs/re/menu-classes-options.md`, section 3.1); ours has the four tiers of `ss2-render-api` rather than the original's five levels.
fn quality_link() -> PresetSpec {
    PresetSpec {
        row: QUALITY_PRESET_ROW.to_owned(),
        custom: "custom".to_owned(),
        presets: QualityTier::ALL
            .iter()
            .zip(TIER_AA_LEVEL)
            .map(|(tier, aa)| {
                let preset = QualitySettings::preset(*tier);
                let mut values: Vec<(String, String)> = QualitySettings::options()
                    .iter()
                    .map(|o| (o.name.to_owned(), preset.get(o.name).unwrap_or_default()))
                    .collect();
                values.push(("msaa".to_owned(), shown_aa_word(aa).to_owned()));
                (tier.name().to_owned(), values)
            })
            .collect(),
    }
}

/// The connection types that stand for a pair of bandwidth limits; `Custom` is any other pair.
fn connection_link() -> PresetSpec {
    PresetSpec {
        row: "connection_type".to_owned(),
        custom: CONNECTION_WORDS[CONNECTION_PRESETS.len()].to_owned(),
        presets: CONNECTION_WORDS
            .iter()
            .zip(CONNECTION_PRESETS)
            .map(|(word, (up, down))| {
                let values = vec![
                    ("max_bps_down".to_owned(), down.to_string()),
                    ("max_bps_up".to_owned(), up.to_string()),
                ];
                ((*word).to_owned(), values)
            })
            .collect(),
    }
}

/// One of the display sliders: the original's 0 to 100 in steps of 2, starting in the middle.
fn slider_row(id: &str, label: &str) -> RowSpec {
    let (min, max, step) = DISPLAY_SLIDER;
    RowSpec::new(
        id,
        label,
        RowKind::Count { min, max, step },
        &DISPLAY_SLIDER_DEFAULT.to_string(),
    )
}

fn audio_rows() -> Vec<RowSpec> {
    let defaults = AudioSettings::default();
    let labels = [
        "Master volume",
        "Music volume",
        "Effects volume",
        "Voice volume",
        "Interface volume",
        "Movie volume",
    ];
    let mut rows: Vec<RowSpec> = AUDIO_ROWS
        .iter()
        .zip(labels)
        .map(|(id, label)| {
            RowSpec::new(
                id,
                label,
                RowKind::Range {
                    min: 0.0,
                    max: 1.0,
                    step: 0.1,
                },
                &defaults.volume_of_row(id).to_string(),
            )
            .format(ValueFormat::Percent)
        })
        .collect();
    // The original's audio page lists master, effects, music, movie; ours has the voice and interface volumes besides, after them.
    rows.swap(1, 2);
    let movie = rows.remove(5);
    rows.insert(3, movie);
    // The original's two boxes after its four sliders.
    rows.insert(
        4,
        RowSpec::new(
            "menu_music",
            "Menu music",
            RowKind::Toggle,
            on_off(defaults.menu_music),
        ),
    );
    rows.insert(
        5,
        RowSpec::new(
            "voice_level",
            "Voice affects volume",
            RowKind::Choice(VOICE_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            VOICE_WORDS[usize::from(defaults.voice_high)],
        ),
    );
    rows.insert(
        6,
        RowSpec::new(
            "sound_count",
            "Max sounds",
            RowKind::Choice(SOUND_COUNT_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            &defaults.max_sounds.to_string(),
        ),
    );
    rows
}

fn network_rows() -> Vec<RowSpec> {
    let defaults = NetworkSettings::default();
    let count = |id: &str, label: &str, (min, max, step): (u32, u32, u32), default: u32| {
        RowSpec::new(
            id,
            label,
            RowKind::Count { min, max, step },
            &default.to_string(),
        )
        .wrapping()
    };
    // The original's order: the connection type, then the downstream and the upstream limit.
    vec![
        RowSpec::new(
            "connection_type",
            "Connection type",
            RowKind::Choice(CONNECTION_WORDS.iter().map(|w| (*w).to_owned()).collect()),
            CONNECTION_WORDS[defaults.connection],
        ),
        count(
            "max_bps_down",
            "Max BPS (down)",
            DOWNSTREAM_RANGE,
            defaults.max_down_bps,
        ),
        count(
            "max_bps_up",
            "Max BPS (up)",
            UPSTREAM_RANGE,
            defaults.max_up_bps,
        ),
    ]
}

/// One of the six yes-or-no boxes of the Game page's speech options (all on by default).
fn speech_row(id: &str, label: &str) -> RowSpec {
    RowSpec::new(id, label, RowKind::Toggle, on_off(true))
}

fn gameplay_rows(language: &str) -> Vec<RowSpec> {
    let defaults = GameplaySettings::default();
    vec![
        RowSpec::new(
            "difficulty",
            "Difficulty",
            RowKind::Choice(
                Difficulty::ALL
                    .iter()
                    .map(|d| d.name().to_owned())
                    .collect(),
            ),
            defaults.difficulty.name(),
        ),
        // The original's Game page starts with these six boxes, in this order.
        speech_row("netricsa_voice", "Netricsa voice"),
        speech_row("netricsa_subtitles", "Netricsa subtitles"),
        speech_row("sam_voice", "Sam voice"),
        speech_row("sam_subtitles", "Sam subtitles"),
        speech_row("npc_voice", "NPC voice"),
        speech_row("npc_subtitles", "NPC subtitles"),
        RowSpec::new(
            "puppet_radar",
            "Puppet radar",
            RowKind::Choice(RadarPlace::WORDS.iter().map(|w| w.0.to_owned()).collect()),
            defaults.puppet_radar.word(),
        ),
        RowSpec::new(
            "puppet_radar_offset",
            "Puppet radar offset Y",
            RowKind::Range {
                min: -200.0,
                max: 200.0,
                step: 5.0,
            },
            &defaults.puppet_radar_offset.to_string(),
        )
        .wrapping(),
        RowSpec::new(
            "combo_weapons",
            "Combo weapons",
            RowKind::Toggle,
            on_off(defaults.combo_weapons),
        ),
        RowSpec::new(
            "sprinting",
            "Enable sprinting",
            RowKind::Toggle,
            on_off(defaults.sprinting),
        ),
        RowSpec::new(
            "auto_aim",
            "Auto aim",
            RowKind::Toggle,
            on_off(defaults.auto_aiming),
        ),
        RowSpec::new(
            "auto_weapon_change",
            "Auto weapon change",
            RowKind::Choice(
                AutoChangeWeapon::WORDS
                    .iter()
                    .map(|w| w.0.to_owned())
                    .collect(),
            ),
            defaults.auto_weapon_change.word(),
        )
        .hint("A weapon you pick up comes to your hand at once."),
        RowSpec::new(
            "view_bobbing",
            "View bobbing",
            RowKind::Toggle,
            on_off(defaults.view_bobbing),
        )
        .hint("The view leans as you go sideways."),
        RowSpec::new(
            "auto_jump",
            "Use auto jump",
            RowKind::Toggle,
            on_off(defaults.auto_jump),
        )
        .hint("Sam jumps onto low things by himself."),
        RowSpec::new(
            "flip_fire_buttons",
            "Flip fire buttons",
            RowKind::Toggle,
            on_off(defaults.flip_fire_buttons),
        )
        .hint("Combo weapons: the first fire button is the left hand's. On a gamepad it is the reverse."),
        RowSpec::new(
            "prefers_third_person",
            "Prefers third person view",
            RowKind::Toggle,
            on_off(defaults.prefers_third_person),
        )
        .hint("The view a level or a new life starts with."),
        RowSpec::new(
            "vertical_weapons_list",
            "Vertical weapons list",
            RowKind::Toggle,
            on_off(defaults.vertical_weapons_list),
        ),
        RowSpec::new(
            "crosshair_picture",
            "Crosshair picture",
            RowKind::Choice((1..=CROSSHAIR_PICTURES).map(|n| n.to_string()).collect()),
            "1",
        ),
        RowSpec::new(
            "crosshair_color",
            "Crosshair colour",
            RowKind::Choice(
                CROSSHAIR_COLOR_WORDS
                    .iter()
                    .map(|w| (*w).to_owned())
                    .collect(),
            ),
            CROSSHAIR_COLOR_WORDS[0],
        ),
        RowSpec::new(
            "crosshair_size",
            "Crosshair size",
            RowKind::Range {
                min: CROSSHAIR_SIZE_RANGE.0,
                max: CROSSHAIR_SIZE_RANGE.1,
                step: 0.05,
            },
            &DEFAULT_CROSSHAIR_SIZE.to_string(),
        )
        .format(ValueFormat::Percent),
    ]
    .into_iter()
    .chain(rule_rows())
    .chain([RowSpec::new(
        LANGUAGE_ROW,
        "Language",
        RowKind::Choice(language_words(&[], language)),
        LANGUAGE_WORDS[0],
    )
    .hint("Of the game's texts. Auto takes the language of the install or of the system.")])
    .collect()
}

/// The rule rows of the Game page, with the original's default values and a line of hint each.
fn rule_rows() -> Vec<RowSpec> {
    let d = RulesSettings::default();
    let count = |id: &str, label: &str, (min, max, step): (u32, u32, u32), default: i64, hint| {
        RowSpec::new(
            id,
            label,
            RowKind::Count { min, max, step },
            &default.to_string(),
        )
        .hint(hint)
    };
    let toggle = |id: &str, label: &str, default: bool, hint| {
        RowSpec::new(id, label, RowKind::Toggle, on_off(default)).hint(hint)
    };
    vec![
        toggle(
            "rocket_jumping",
            "Rocket jumping",
            d.rocket_jumping,
            "Your own rockets throw you into the air. Applies at once.",
        ),
        toggle(
            "infinite_ammo",
            "Infinite ammo",
            d.infinite_ammo,
            "Shooting costs no ammunition. Applies at once.",
        ),
        toggle(
            "use_lives",
            "Use lives",
            d.use_lives,
            "Off: you come back after every death without losing anything but time.",
        ),
        count(
            "max_lives",
            "Lives",
            (1, MAX_LIVES_ROW, 1),
            i64::from(d.max_lives),
            "How many lives a new game starts with (only when lives are used).",
        ),
        count(
            "enemy_multiplier",
            "Enemy multiplier",
            (1, ENEMY_MULTIPLIER_ROW, 1),
            i64::from(d.enemy_multiplier.max(1)),
            "How many times each spawner makes its enemies. From the next level.",
        ),
        count(
            "extra_enemy_strength",
            "Extra enemy strength %",
            (0, STRENGTH_ROW, 10),
            i64::from(d.extra_enemy_strength),
            "Per cent of extra toughness of every enemy. From the next level.",
        ),
        toggle(
            "friendly_fire",
            "Friendly fire (co-op)",
            d.friendly_fire,
            "Co-op only: players can hurt each other.",
        ),
        count(
            "enemy_multiplier_per_player",
            "Enemies per player % (co-op)",
            (0, PER_PLAYER_MULTIPLIER_ROW, 25),
            i64::from(d.enemy_multiplier_per_player.max(0)),
            "Co-op only: per cent of one more enemy for each player in the game.",
        ),
        count(
            "enemy_strength_per_player",
            "Strength per player % (co-op)",
            (0, PER_PLAYER_STRENGTH_ROW, 10),
            i64::from(d.enemy_strength_per_player),
            "Co-op only: per cent of extra enemy toughness for each extra player.",
        ),
        toggle(
            "respawn_in_place",
            "Respawn in place (co-op)",
            d.respawn_in_place,
            "Co-op only: you come back where you died, not where the chapter starts.",
        ),
        toggle(
            "weapons_stay",
            "Weapons stay (co-op)",
            d.weapons_stay,
            "Co-op only: every player can take each weapon once. Off: the first one takes it.",
        ),
        toggle(
            "ammo_stays",
            "Ammo stays (co-op)",
            d.ammo_stays,
            "Co-op only: every player can take each ammunition pack once.",
        ),
        toggle(
            "health_armor_stay",
            "Health and armor stay (co-op)",
            d.health_armor_stay,
            "Co-op only: every player can take each health and armor item once.",
        ),
        toggle(
            "disable_serious_bombs",
            "Disable Serious Bombs (co-op)",
            d.disable_serious_bombs,
            "Co-op only: nobody finds or gets a Serious Bomb.",
        ),
    ]
}

/// The row text of a crosshair picture (counted from 1), or `None` for one the screen does not have.
fn picture_text(picture: u8) -> Option<String> {
    (picture < CROSSHAIR_PICTURES).then(|| (u16::from(picture) + 1).to_string())
}

fn picture_of(text: &str) -> Option<u8> {
    let n: u8 = text.trim().parse().ok()?;
    (1..=CROSSHAIR_PICTURES).contains(&n).then(|| n - 1)
}

fn color_of_word(text: &str) -> Option<u8> {
    let at = CROSSHAIR_COLOR_WORDS
        .iter()
        .position(|w| w.eq_ignore_ascii_case(text.trim()))?;
    u8::try_from(at).ok()
}

fn size_text_of(size: f32) -> String {
    size.clamp(CROSSHAIR_SIZE_RANGE.0, CROSSHAIR_SIZE_RANGE.1)
        .to_string()
}

fn controls_rows() -> Vec<RowSpec> {
    let defaults = GameplaySettings::default();
    vec![
        RowSpec::new(
            "mouse_sensitivity",
            "Look sensitivity",
            RowKind::Range {
                min: SENSITIVITY_RANGE.0,
                max: SENSITIVITY_RANGE.1,
                step: 0.25,
            },
            &defaults.mouse_sensitivity.to_string(),
        )
        .format(ValueFormat::Percent),
        RowSpec::new(
            "invert_mouse",
            "Invert look",
            RowKind::Toggle,
            on_off(defaults.invert_mouse),
        ),
        RowSpec::new(
            "mouse_smoothing",
            "Mouse smoothing",
            RowKind::Toggle,
            on_off(defaults.mouse_smoothing),
        ),
        RowSpec::new(
            "controller_dead_zone",
            "Controller dead zone",
            RowKind::Range {
                min: 0.0,
                max: 1.0,
                step: 0.05,
            },
            &defaults.controller_dead_zone.to_string(),
        )
        .format(ValueFormat::Percent),
    ]
}

/// The current values as text, in the spelling the rows use.
fn values_of(settings: &GameSettings) -> Vec<(String, String)> {
    let v = &settings.video;
    let mut out = vec![
        (
            LANGUAGE_ROW.to_owned(),
            language_word(&settings.language).to_owned(),
        ),
        (
            "window_mode".to_owned(),
            name_of(&WINDOW_MODES, v.window_mode).to_owned(),
        ),
        ("resolution".to_owned(), size_text(v.resolution)),
        ("vsync".to_owned(), on_off(v.vsync).to_owned()),
        ("max_fps".to_owned(), max_fps_text(v.max_fps).to_owned()),
        (
            "msaa".to_owned(),
            v.anti_aliasing
                .map_or_else(unchosen_aa_word, shown_aa_word)
                .to_owned(),
        ),
        (
            "crumbs".to_owned(),
            CRUMB_WORDS[v.crumbs.map_or(0, |level| usize::from(level.min(4)) + 1)].to_owned(),
        ),
        ("debris".to_owned(), debris_text(v.max_debris)),
        ("fov".to_owned(), v.fov.to_string()),
        (
            "gamma".to_owned(),
            DisplaySettings::gamma_slider(settings.display.gamma).to_string(),
        ),
        (
            "brightness".to_owned(),
            DisplaySettings::brightness_slider(settings.display.brightness).to_string(),
        ),
        (
            "contrast".to_owned(),
            DisplaySettings::contrast_slider(settings.display.contrast).to_string(),
        ),
        (
            "aspect".to_owned(),
            name_of(&ASPECTS, v.ui.aspect).to_owned(),
        ),
        ("ui_scale".to_owned(), v.ui.user_scale.to_string()),
    ];
    for desc in QualitySettings::options() {
        out.push((
            desc.name.to_owned(),
            settings.quality.get(desc.name).unwrap_or_default(),
        ));
    }
    for id in AUDIO_ROWS {
        out.push((id.to_owned(), settings.audio.volume_of_row(id).to_string()));
    }
    out.push((
        "menu_music".to_owned(),
        on_off(settings.audio.menu_music).to_owned(),
    ));
    out.push((
        "voice_level".to_owned(),
        VOICE_WORDS[usize::from(settings.audio.voice_high)].to_owned(),
    ));
    out.push((
        "sound_count".to_owned(),
        settings.audio.max_sounds.to_string(),
    ));
    out.push((
        OUTPUT_DEVICE_ROW.to_owned(),
        settings
            .output_device
            .clone()
            .unwrap_or_else(|| SYSTEM_DEFAULT_DEVICE.to_owned()),
    ));
    let sp = &settings.speech;
    for (id, on) in [
        ("netricsa_voice", sp.netricsa_voice),
        ("netricsa_subtitles", sp.netricsa_subtitles),
        ("sam_voice", sp.sam_voice),
        ("sam_subtitles", sp.sam_subtitles),
        ("npc_voice", sp.npc_voice),
        ("npc_subtitles", sp.npc_subtitles),
    ] {
        out.push((id.to_owned(), on_off(on).to_owned()));
    }
    let g = &settings.gameplay;
    out.push(("difficulty".to_owned(), g.difficulty.name().to_owned()));
    out.push((
        "combo_weapons".to_owned(),
        on_off(g.combo_weapons).to_owned(),
    ));
    out.push(("sprinting".to_owned(), on_off(g.sprinting).to_owned()));
    out.push(("auto_aim".to_owned(), on_off(g.auto_aiming).to_owned()));
    for (id, word) in [
        ("auto_weapon_change", g.auto_weapon_change.word()),
        ("view_bobbing", on_off(g.view_bobbing)),
        ("auto_jump", on_off(g.auto_jump)),
        ("flip_fire_buttons", on_off(g.flip_fire_buttons)),
    ] {
        out.push((id.to_owned(), word.to_owned()));
    }
    out.push((
        "prefers_third_person".to_owned(),
        on_off(g.prefers_third_person).to_owned(),
    ));
    let r = &settings.rules;
    let clamped = |v: i32, max: u32| v.clamp(0, i32::try_from(max).unwrap_or(i32::MAX));
    for (id, text) in [
        ("rocket_jumping", on_off(r.rocket_jumping).to_owned()),
        ("infinite_ammo", on_off(r.infinite_ammo).to_owned()),
        ("use_lives", on_off(r.use_lives).to_owned()),
        ("max_lives", r.max_lives.clamp(1, MAX_LIVES_ROW).to_string()),
        (
            "enemy_multiplier",
            r.enemy_multiplier
                .clamp(1, i32::try_from(ENEMY_MULTIPLIER_ROW).unwrap_or(1))
                .to_string(),
        ),
        (
            "extra_enemy_strength",
            clamped(r.extra_enemy_strength, STRENGTH_ROW).to_string(),
        ),
        ("friendly_fire", on_off(r.friendly_fire).to_owned()),
        (
            "enemy_multiplier_per_player",
            clamped(r.enemy_multiplier_per_player, PER_PLAYER_MULTIPLIER_ROW).to_string(),
        ),
        (
            "enemy_strength_per_player",
            clamped(r.enemy_strength_per_player, PER_PLAYER_STRENGTH_ROW).to_string(),
        ),
        ("respawn_in_place", on_off(r.respawn_in_place).to_owned()),
        ("weapons_stay", on_off(r.weapons_stay).to_owned()),
        ("ammo_stays", on_off(r.ammo_stays).to_owned()),
        ("health_armor_stay", on_off(r.health_armor_stay).to_owned()),
        (
            "disable_serious_bombs",
            on_off(r.disable_serious_bombs).to_owned(),
        ),
    ] {
        out.push((id.to_owned(), text));
    }
    out.push(("puppet_radar".to_owned(), g.puppet_radar.word().to_owned()));
    out.push((
        "puppet_radar_offset".to_owned(),
        g.puppet_radar_offset.to_string(),
    ));
    out.push((
        "vertical_weapons_list".to_owned(),
        on_off(g.vertical_weapons_list).to_owned(),
    ));
    out.push((
        "mouse_sensitivity".to_owned(),
        g.mouse_sensitivity.to_string(),
    ));
    out.push(("invert_mouse".to_owned(), on_off(g.invert_mouse).to_owned()));
    out.push((
        "mouse_smoothing".to_owned(),
        on_off(g.mouse_smoothing).to_owned(),
    ));
    out.push((
        "controller_dead_zone".to_owned(),
        g.controller_dead_zone.to_string(),
    ));
    let c = &settings.crosshair;
    out.push((
        "crosshair_picture".to_owned(),
        c.picture
            .and_then(picture_text)
            .unwrap_or_else(|| "1".to_owned()),
    ));
    out.push((
        "crosshair_color".to_owned(),
        CROSSHAIR_COLOR_WORDS[c
            .color
            .map_or(0, usize::from)
            .min(CROSSHAIR_COLOR_WORDS.len() - 1)]
        .to_owned(),
    ));
    out.push((
        "crosshair_size".to_owned(),
        size_text_of(c.size.unwrap_or(DEFAULT_CROSSHAIR_SIZE)),
    ));
    for id in OPTION_NAMES {
        out.push((
            id.to_owned(),
            settings.accessibility.get(id).unwrap_or_default(),
        ));
    }
    let n = &settings.network;
    out.push((
        "connection_type".to_owned(),
        CONNECTION_WORDS[n.connection.min(CONNECTION_WORDS.len() - 1)].to_owned(),
    ));
    out.push(("max_bps_down".to_owned(), n.max_down_bps.to_string()));
    out.push(("max_bps_up".to_owned(), n.max_up_bps.to_string()));
    out
}

/// Build the settings screen showing `current`.
///
/// `resolutions` is the list the window layer offers (`ss2_platform_api::resolution_list` of the monitor); the current resolution is added if it is not in it.
/// `confirm_secs` is how long a change of window mode or resolution is shown before it is put back unless the player keeps it.
///
/// # Errors
/// [`SettingsError`] if a value of `current` is outside what its row takes (for example a quality field assigned out of range), or `confirm_secs` is not above 0.
pub fn build_screen(
    current: &GameSettings,
    resolutions: &[(u32, u32)],
    confirm_secs: f32,
) -> Result<SettingsScreen, SettingsError> {
    build_screen_without(current, resolutions, confirm_secs, &[])
}

/// [`build_screen`] without the rows named in `hidden`, for a host that cannot apply them yet (the app does not offer the UI aspect and size rows, which nothing
/// in it reads). A hidden row keeps the value of `current` through [`applied_settings_over`] and [`pending_settings_over`]. A name that is not a row is ignored.
///
/// # Errors
/// As [`build_screen`]; also if hiding leaves a tab with no row.
pub fn build_screen_without(
    current: &GameSettings,
    resolutions: &[(u32, u32)],
    confirm_secs: f32,
    hidden: &[&str],
) -> Result<SettingsScreen, SettingsError> {
    build_screen_with_keys(current, resolutions, confirm_secs, hidden, Vec::new())
}

/// [`build_screen_without`] with the key rows of the host (`RowKind::Key`, ids starting with [`KEY_ROW_PREFIX`]) after the mouse rows of the Controls
/// tab, those of pad buttons on [`CONTROLLER_TAB`]. Their current values are the host's to [`SettingsScreen::load`]; [`applied_settings_over`] does not read them.
///
/// # Errors
/// As [`build_screen_without`]; also if a key row's id does not start with [`KEY_ROW_PREFIX`].
pub fn build_screen_with_keys(
    current: &GameSettings,
    resolutions: &[(u32, u32)],
    confirm_secs: f32,
    hidden: &[&str],
    key_rows: Vec<RowSpec>,
) -> Result<SettingsScreen, SettingsError> {
    build_screen_with_host_rows(
        current,
        resolutions,
        confirm_secs,
        hidden,
        key_rows,
        Vec::new(),
    )
}

/// [`build_screen_with_keys`] with `host_rows` more rows of the host's own on the Controls tab, between the mouse rows and the key rows (the touch controls'
/// size, opacity, hand and look speed on a phone, T03-052). Their values are the host's to [`SettingsScreen::load`] and to read back from
/// [`SettingsScreen::applied`]; [`applied_settings_over`] does not read them, so their ids must not be one of the settings screen's own.
///
/// # Errors
/// As [`build_screen_with_keys`]; also if a host row's id is one the screen already has.
pub fn build_screen_with_host_rows(
    current: &GameSettings,
    resolutions: &[(u32, u32)],
    confirm_secs: f32,
    hidden: &[&str],
    key_rows: Vec<RowSpec>,
    host_rows: Vec<RowSpec>,
) -> Result<SettingsScreen, SettingsError> {
    build_screen_with_all_rows(
        current,
        resolutions,
        confirm_secs,
        hidden,
        key_rows,
        host_rows,
        Vec::new(),
    )
}

/// [`build_screen_with_host_rows`] with `network_rows_of_host` more rows of the host's own at the end of the Network tab (the player name, host port and the
/// other co-op preferences the host keeps in its own file, T10-012b). Their values are the host's to [`SettingsScreen::load`] and to read back from
/// [`SettingsScreen::applied`]; [`applied_settings_over`] does not read them, so their ids must not be one of the settings screen's own.
///
/// # Errors
/// As [`build_screen_with_host_rows`].
pub fn build_screen_with_all_rows(
    current: &GameSettings,
    resolutions: &[(u32, u32)],
    confirm_secs: f32,
    hidden: &[&str],
    key_rows: Vec<RowSpec>,
    host_rows: Vec<RowSpec>,
    network_rows_of_host: Vec<RowSpec>,
) -> Result<SettingsScreen, SettingsError> {
    if let Some(bad) = key_rows.iter().find(|r| !r.id.starts_with(KEY_ROW_PREFIX)) {
        return Err(SettingsError::Build(format!(
            "key row {:?} must start with {KEY_ROW_PREFIX:?}",
            bad.id
        )));
    }
    // The quality row stands for the graphics rows: without one of them (a host left it out) it would show a value it cannot set.
    // A row nothing reads ([`UNUSED_ROWS`]) may be left out all the same: the presets have nothing to set there.
    let mut link = quality_link();
    for (_, values) in &mut link.presets {
        values.retain(|(id, _)| {
            !(UNUSED_ROWS.contains(&id.as_str()) && hidden.contains(&id.as_str()))
        });
    }
    let quality_row_fits = link
        .presets
        .iter()
        .all(|(_, values)| values.iter().all(|(id, _)| !hidden.contains(&id.as_str())));
    let visible = |rows: Vec<RowSpec>| -> Vec<RowSpec> {
        rows.into_iter()
            .filter(|r| !hidden.contains(&r.id.as_str()))
            .filter(|r| quality_row_fits || r.id != QUALITY_PRESET_ROW)
            .collect()
    };
    let (pad_rows, key_rows): (Vec<RowSpec>, Vec<RowSpec>) = key_rows
        .into_iter()
        .partition(|r| r.id.starts_with(PAD_ROW_PREFIX));
    let mut controls = visible(controls_rows());
    // The pad's dead zone goes where the pad's buttons are.
    let dead_zone = if pad_rows.is_empty() {
        None
    } else {
        controls
            .iter()
            .position(|r| r.id == "controller_dead_zone")
            .map(|at| controls.remove(at))
    };
    controls.extend(host_rows);
    controls.extend(key_rows);
    let mut tabs = vec![
        TabSpec::new(
            Section::Video.title(),
            visible(video_rows(resolutions, current.video.resolution)),
        ),
        TabSpec::new(
            Section::Graphics.title(),
            visible(
                QualitySettings::options()
                    .iter()
                    .filter(|o| !VIDEO_PAGE_QUALITY_ROWS.contains(&o.name))
                    .map(quality_row)
                    .chain([
                        slider_row("brightness", "Brightness"),
                        slider_row("contrast", "Contrast"),
                    ])
                    .collect(),
            ),
        ),
        TabSpec::new(Section::Audio.title(), {
            let mut rows = audio_rows();
            rows.push(output_device_row(current.output_device.as_deref()));
            visible(rows)
        }),
        TabSpec::new(
            Section::Gameplay.title(),
            visible(gameplay_rows(&current.language)),
        ),
        TabSpec::new(Section::Controls.title(), controls),
        TabSpec::new(
            Section::Accessibility.title(),
            visible(
                OPTION_NAMES
                    .iter()
                    .filter_map(|id| accessibility_row(id))
                    .collect(),
            ),
        ),
        TabSpec::new(Section::Network.title(), {
            let mut rows = visible(network_rows());
            rows.extend(network_rows_of_host);
            rows
        }),
    ];
    if !pad_rows.is_empty() {
        let rows = dead_zone.into_iter().chain(pad_rows).collect();
        tabs.push(TabSpec::new(CONTROLLER_TAB, rows));
    }
    let mut screen = SettingsScreen::new(tabs, confirm_secs)?;
    for (id, text) in values_of(current) {
        if screen.row(&id).is_some() {
            screen.load(&id, &text)?;
        }
    }
    // The quality row follows the graphics rows and sets them when chosen.
    if quality_row_fits && screen.row(QUALITY_PRESET_ROW).is_some() {
        screen.link_preset(link)?;
    }
    if current.video.anti_aliasing.is_none() {
        screen.leave_unchosen("msaa");
    }
    // The two limits follow the connection type, and editing one makes the type Custom (the original's connection box).
    if NETWORK_ROWS.iter().all(|id| screen.row(id).is_some()) {
        let (up, down) = current.network.limits();
        screen.load("max_bps_down", &down.to_string())?;
        screen.load("max_bps_up", &up.to_string())?;
        screen.link_preset(connection_link())?;
    }
    Ok(screen)
}

/// The options hub of the original (`CMSOptionsSelection`, T10-092) over a screen from [`build_screen`]: its four links, in the order they stand on the original's
/// screen (Game, Video, Audio, Network), each opening the page of the matching tab. Two pages open from another page, as the original's advanced video options
/// do from the video page: **Controls** and **Accessibility** from the Game page (the original keeps the player's controls in the profile's advanced options
/// behind its game link; it has no accessibility page), and **Advanced video options** (the Graphics tab) from the Video page.
///
/// # Errors
/// If the screen lacks one of the tabs ([`Section`]).
pub fn options_hub(screen: &SettingsScreen) -> Result<OptionsHub, String> {
    let tabs = screen.tab_names();
    let page = |section: Section, title: &str, links: Vec<usize>| -> Result<OptionsPage, String> {
        let tab = tabs
            .iter()
            .position(|t| *t == section.title())
            .ok_or_else(|| format!("the screen has no {} tab", section.title()))?;
        Ok(OptionsPage {
            title: title.to_owned(),
            tab,
            links,
        })
    };
    // Pages, by index: 0 video, 1 advanced video, 2 audio, 3 game, 4 controls, 5 accessibility, 6 network,
    // 7 controller (with the pad's rows only), which opens from the controls.
    let controller = tabs.iter().position(|t| *t == CONTROLLER_TAB);
    let mut pages = vec![
        page(Section::Video, "VIDEO OPTIONS", vec![1])?,
        page(Section::Graphics, "ADVANCED VIDEO OPTIONS", vec![])?,
        page(Section::Audio, "AUDIO OPTIONS", vec![])?,
        page(Section::Gameplay, "GAME OPTIONS", vec![4, 5])?,
        page(
            Section::Controls,
            "CONTROLS",
            controller.iter().map(|_| 7).collect(),
        )?,
        page(Section::Accessibility, "ACCESSIBILITY", vec![])?,
        page(Section::Network, "NETWORK OPTIONS", vec![])?,
    ];
    if let Some(tab) = controller {
        pages.push(OptionsPage {
            title: "CONTROLLER".to_owned(),
            tab,
            links: Vec::new(),
        });
    }
    OptionsHub::new(vec![3, 0, 2, 6], pages)
}

// ------------------------------------------------------------------------ reading back

fn read_back(
    screen: &SettingsScreen,
    base: &GameSettings,
    msaa_unchosen: bool,
    value: impl Fn(&SettingsScreen, &str) -> Option<String>,
) -> Result<GameSettings, String> {
    // A row the screen does not have (see `build_screen_without`) keeps the value of `base`.
    let fallback = values_of(base);
    let get = |id: &str| {
        value(screen, id)
            .or_else(|| {
                fallback
                    .iter()
                    .find(|(name, _)| name == id)
                    .map(|(_, text)| text.clone())
            })
            .ok_or_else(|| format!("the screen has no row {id}"))
    };
    let number = |id: &str| -> Result<f32, String> {
        get(id)?
            .parse::<f32>()
            .map_err(|_| format!("{id} is not a number"))
    };
    let mut s = GameSettings {
        language: language_of(&get(LANGUAGE_ROW)?),
        // No row of the screen (T10-164): kept as it was.
        last_level: base.last_level.clone(),
        ..GameSettings::default()
    };
    // No row of the screen either (T10-193).
    s.video.monitor.clone_from(&base.video.monitor);
    let mode = get("window_mode")?;
    s.video.window_mode = WINDOW_MODES
        .iter()
        .find(|(n, _)| *n == mode)
        .map(|(_, m)| *m)
        .ok_or_else(|| format!("window_mode {mode:?} is not a mode"))?;
    let size = get("resolution")?;
    s.video.resolution =
        parse_size(&size).ok_or_else(|| format!("resolution {size:?} is not WIDTHxHEIGHT"))?;
    s.video.vsync = get("vsync")? == "on";
    let max_fps = get("max_fps")?;
    s.video.max_fps =
        max_fps_of(&max_fps).ok_or_else(|| format!("max_fps {max_fps:?} is not a frame rate"))?;
    s.video.fov = number("fov")?;
    let slider = |id: &str| -> Result<u32, String> {
        get(id)?
            .parse::<u32>()
            .map_err(|_| format!("{id} is not a whole number"))
    };
    s.display = DisplaySettings {
        gamma: DisplaySettings::gamma_of(slider("gamma")?),
        brightness: DisplaySettings::brightness_of(slider("brightness")?),
        contrast: DisplaySettings::contrast_of(slider("contrast")?),
    };
    let msaa = get("msaa")?;
    let level = AA_LEVEL_WORDS
        .iter()
        .position(|w| *w == msaa)
        .and_then(|level| u8::try_from(level).ok())
        .ok_or_else(|| format!("msaa {msaa:?} is not an anti-aliasing level"))?;
    // A level nobody chose is not saved (the install's own level applies); choosing a quality preset chooses one.
    s.video.anti_aliasing = if msaa_unchosen { None } else { Some(level) };
    let crumbs = get("crumbs")?;
    let word = CRUMB_WORDS
        .iter()
        .position(|w| *w == crumbs)
        .ok_or_else(|| format!("crumbs {crumbs:?} is not a crumbs level"))?;
    s.video.crumbs = word
        .checked_sub(1)
        .and_then(|level| u8::try_from(level).ok());
    let debris = get("debris")?;
    if !DEBRIS_WORDS.contains(&debris.as_str()) {
        return Err(format!("debris {debris:?} is not a number of pieces"));
    }
    s.video.max_debris = debris.parse().unwrap_or(0);
    let aspect = get("aspect")?;
    s.video.ui.aspect = ASPECTS
        .iter()
        .find(|(n, _)| *n == aspect)
        .map(|(_, a)| *a)
        .ok_or_else(|| format!("aspect {aspect:?} is not an aspect mode"))?;
    s.video.ui.user_scale = number("ui_scale")?;
    for desc in QualitySettings::options() {
        s.quality
            .set(desc.name, &get(desc.name)?)
            .map_err(|e| e.to_string())?;
    }
    s.audio.master = number(AUDIO_ROWS[0])?;
    s.audio.music = number(AUDIO_ROWS[1])?;
    s.audio.sfx = number(AUDIO_ROWS[2])?;
    s.audio.voice = number(AUDIO_ROWS[3])?;
    s.audio.ui = number(AUDIO_ROWS[4])?;
    s.audio.movie = number(AUDIO_ROWS[5])?;
    s.audio.menu_music = get("menu_music")? == "on";
    s.audio.voice_high = get("voice_level")? == VOICE_WORDS[1];
    let sounds = get("sound_count")?;
    s.audio.max_sounds = sounds
        .parse()
        .map_err(|_| format!("sound_count {sounds:?} is not a number"))?;
    let device = get(OUTPUT_DEVICE_ROW)?;
    s.output_device = (device != SYSTEM_DEFAULT_DEVICE).then_some(device);
    s.speech = SpeechSettings {
        netricsa_voice: get("netricsa_voice")? == "on",
        netricsa_subtitles: get("netricsa_subtitles")? == "on",
        sam_voice: get("sam_voice")? == "on",
        sam_subtitles: get("sam_subtitles")? == "on",
        npc_voice: get("npc_voice")? == "on",
        npc_subtitles: get("npc_subtitles")? == "on",
    };
    let difficulty = get("difficulty")?;
    s.gameplay.difficulty = Difficulty::from_name(&difficulty)
        .ok_or_else(|| format!("difficulty {difficulty:?} is not a difficulty level"))?;
    s.gameplay.combo_weapons = get("combo_weapons")? == "on";
    s.gameplay.sprinting = get("sprinting")? == "on";
    s.gameplay.auto_aiming = get("auto_aim")? == "on";
    let change = get("auto_weapon_change")?;
    s.gameplay.auto_weapon_change = AutoChangeWeapon::from_word(&change)
        .ok_or_else(|| format!("auto_weapon_change {change:?} is not a rule"))?;
    s.gameplay.view_bobbing = get("view_bobbing")? == "on";
    s.gameplay.auto_jump = get("auto_jump")? == "on";
    s.gameplay.flip_fire_buttons = get("flip_fire_buttons")? == "on";
    s.gameplay.prefers_third_person = get("prefers_third_person")? == "on";
    s.gameplay.vertical_weapons_list = get("vertical_weapons_list")? == "on";
    let radar = get("puppet_radar")?;
    s.gameplay.puppet_radar = RadarPlace::from_word(&radar)
        .ok_or_else(|| format!("puppet_radar {radar:?} is not a place"))?;
    let offset = get("puppet_radar_offset")?;
    s.gameplay.puppet_radar_offset = offset
        .parse()
        .map_err(|_| format!("puppet_radar_offset {offset:?} is not a number"))?;
    let whole_i = |id: &str| -> Result<i32, String> {
        get(id)?
            .parse::<i32>()
            .map_err(|_| format!("{id} is not a whole number"))
    };
    // A value the row cannot show (the original's "not set" -1, or a number past the row's end) stays as `base` has it until the player moves the row.
    let kept = |shown: i32, base_value: i32, id: &str| -> Result<i32, String> {
        let now = whole_i(id)?;
        Ok(if now == shown { base_value } else { now })
    };
    s.rules = RulesSettings {
        rocket_jumping: get("rocket_jumping")? == "on",
        infinite_ammo: get("infinite_ammo")? == "on",
        use_lives: get("use_lives")? == "on",
        max_lives: get("max_lives")?
            .parse::<u32>()
            .map_err(|_| "max_lives is not a whole number".to_owned())?,
        enemy_multiplier: kept(
            base.rules
                .enemy_multiplier
                .clamp(1, i32::try_from(ENEMY_MULTIPLIER_ROW).unwrap_or(1)),
            base.rules.enemy_multiplier,
            "enemy_multiplier",
        )?,
        extra_enemy_strength: kept(
            base.rules
                .extra_enemy_strength
                .clamp(0, row_end(STRENGTH_ROW)),
            base.rules.extra_enemy_strength,
            "extra_enemy_strength",
        )?,
        friendly_fire: get("friendly_fire")? == "on",
        enemy_multiplier_per_player: kept(
            base.rules
                .enemy_multiplier_per_player
                .clamp(0, row_end(PER_PLAYER_MULTIPLIER_ROW)),
            base.rules.enemy_multiplier_per_player,
            "enemy_multiplier_per_player",
        )?,
        enemy_strength_per_player: kept(
            base.rules
                .enemy_strength_per_player
                .clamp(0, row_end(PER_PLAYER_STRENGTH_ROW)),
            base.rules.enemy_strength_per_player,
            "enemy_strength_per_player",
        )?,
        enemy_max_multiplier: base.rules.enemy_max_multiplier,
        respawn_in_place: get("respawn_in_place")? == "on",
        weapons_stay: get("weapons_stay")? == "on",
        ammo_stays: get("ammo_stays")? == "on",
        health_armor_stay: get("health_armor_stay")? == "on",
        disable_serious_bombs: get("disable_serious_bombs")? == "on",
    };
    s.gameplay.mouse_sensitivity = number("mouse_sensitivity")?;
    s.gameplay.invert_mouse = get("invert_mouse")? == "on";
    s.gameplay.mouse_smoothing = get("mouse_smoothing")? == "on";
    s.gameplay.controller_dead_zone = number("controller_dead_zone")?;
    // A crosshair value nobody has chosen (the base has none and the row still shows its default) stays unchosen, so the profile keeps deciding.
    let picture = get("crosshair_picture")?;
    let picture = picture_of(&picture)
        .ok_or_else(|| format!("crosshair_picture {picture:?} is not a picture"))?;
    let color = get("crosshair_color")?;
    let color = color_of_word(&color)
        .ok_or_else(|| format!("crosshair_color {color:?} is not a colour"))?;
    let size = number("crosshair_size")?;
    s.crosshair = CrosshairSettings {
        picture: (base.crosshair.picture.is_some() || picture != 0).then_some(picture),
        color: (base.crosshair.color.is_some() || color != 0).then_some(color),
        size: (base.crosshair.size.is_some() || size != DEFAULT_CROSSHAIR_SIZE).then_some(size),
    };
    for id in OPTION_NAMES {
        s.accessibility
            .set(id, &get(id)?)
            .map_err(|e| e.to_string())?;
    }
    let connection = get("connection_type")?;
    s.network.connection = CONNECTION_WORDS
        .iter()
        .position(|w| *w == connection)
        .ok_or_else(|| format!("connection_type {connection:?} is not a connection type"))?;
    let whole = |id: &str| -> Result<u32, String> {
        get(id)?
            .parse::<u32>()
            .map_err(|_| format!("{id} is not a whole number"))
    };
    s.network.max_down_bps = whole("max_bps_down")?;
    s.network.max_up_bps = whole("max_bps_up")?;
    Ok(s)
}

/// The settings the player has **applied** (what the game is using).
///
/// # Errors
/// A message if a row's text cannot be read back; cannot happen for a screen from [`build_screen`] (tested over every row).
pub fn applied_settings(screen: &SettingsScreen) -> Result<GameSettings, String> {
    applied_settings_over(screen, &GameSettings::default())
}

/// [`applied_settings`] for a screen that may lack rows ([`build_screen_without`]): a missing row keeps its value from `base`.
///
/// # Errors
/// As [`applied_settings`].
pub fn applied_settings_over(
    screen: &SettingsScreen,
    base: &GameSettings,
) -> Result<GameSettings, String> {
    let msaa_unchosen = screen.is_unchosen_applied("msaa") || hidden_unchosen(screen, base);
    read_back(screen, base, msaa_unchosen, |s, id| {
        s.applied(id).map(str::to_owned)
    })
}

/// Whether a screen without the anti-aliasing row reads over a `base` whose level nobody chose.
fn hidden_unchosen(screen: &SettingsScreen, base: &GameSettings) -> bool {
    screen.row("msaa").is_none() && base.video.anti_aliasing.is_none()
}

/// The settings with the player's **pending** edits: for a live preview (the UI scale, the text size) before Apply.
///
/// # Errors
/// As [`applied_settings`].
pub fn pending_settings(screen: &SettingsScreen) -> Result<GameSettings, String> {
    pending_settings_over(screen, &GameSettings::default())
}

/// [`pending_settings`] for a screen that may lack rows: a missing row keeps its value from `base`.
///
/// # Errors
/// As [`applied_settings`].
pub fn pending_settings_over(
    screen: &SettingsScreen,
    base: &GameSettings,
) -> Result<GameSettings, String> {
    let msaa_unchosen = screen.is_unchosen("msaa") || hidden_unchosen(screen, base);
    read_back(screen, base, msaa_unchosen, |s, id| {
        s.pending(id).map(str::to_owned)
    })
}

// ------------------------------------------------------------------------ the options file

/// The rows whose values live in the settings file of `ss2_core::settings::Settings` ([`GameSettings::from_core`]); every other row goes in the options text.
const CORE_ROWS: [&str; 7] = [
    "vsync",
    "master_volume",
    "music_volume",
    "sfx_volume",
    "difficulty",
    "combo_weapons",
    "vertical_weapons_list",
];

/// The longest monitor name an options file may hold.
const MONITOR_NAME_MAX: usize = 200;

/// A line of an options file: its "sprinting" was written by a version that starts with it on (T10-202). Before, "off" was what
/// everybody started with, and it was written down with the first change of any option. (A file that no version of the game wrote,
/// a server owner's own, has no [`OPTIONS_HEAD`] and is taken at its word.)
const SPRINTING_KNOWN: &str = "# sprinting is this player's own choice";

/// How every options file that the game wrote begins.
const OPTIONS_HEAD: &str = "# SS2RS options that settings.toml has no room for.";

/// The smallest and largest window size an options file may ask for, per side, in pixels (a hand-edited file is limited, never trusted).
const RESOLUTION_LIMITS: (u32, u32) = (320, 16384);

impl GameSettings {
    /// The values the settings file of `ss2_core::settings::Settings` has no room for (the resolution and exact window mode, the field of view, the graphics
    /// quality, the voice and interface volumes, the mouse and the accessibility options) as `name = "value"` lines, in the spelling the screen's rows use. The
    /// app keeps them in a second file beside the settings file; [`GameSettings::with_options_text`] reads them back.
    pub fn options_text(&self) -> String {
        let mut out = format!("{OPTIONS_HEAD} Values are the ones of the options screen.\n");
        out.push_str(SPRINTING_KNOWN);
        out.push('\n');
        for (id, text) in values_of(self) {
            // An anti-aliasing level the player has not chosen stays out, so the install's `Sam2.ini` still decides.
            if id == "msaa" && self.video.anti_aliasing.is_none() {
                continue;
            }
            // Likewise a crosshair value not chosen stays out, so the profile still decides.
            let c = &self.crosshair;
            if (id == "crosshair_picture" && c.picture.is_none())
                || (id == "crosshair_color" && c.color.is_none())
                || (id == "crosshair_size" && c.size.is_none())
            {
                continue;
            }
            // No line is the system's default.
            if id == OUTPUT_DEVICE_ROW && self.output_device.is_none() {
                continue;
            }
            if !CORE_ROWS.contains(&id.as_str()) {
                out.push_str(&format!(
                    "{id} = \"{text}\"
"
                ));
            }
        }
        // T10-164: no row of the screen; the single player set-up chooses it.
        let limit = self.rules.enemy_max_multiplier;
        if limit != RulesSettings::default().enemy_max_multiplier {
            out.push_str(&format!("{MAX_MULTIPLIER_LINE} = \"{limit}\"\n"));
        }
        if !self.last_level.is_empty() && !self.last_level.contains(['"', '\n', '\r']) {
            out.push_str(&format!("{LAST_LEVEL_LINE} = \"{}\"\n", self.last_level));
        }
        // T10-193: the monitor of a fullscreen window (the primary one is no line).
        let monitor = &self.video.monitor;
        if !monitor.is_empty() && !monitor.contains(['"', '\n', '\r']) {
            out.push_str(&format!("{MONITOR_LINE} = \"{monitor}\"\n"));
        }
        out
    }

    /// These settings with the rule `id` ([`RULE_ROWS`]) set to `value`, spelled as the options file spells it (T08-132).
    ///
    /// # Errors
    /// There is no such rule, or it does not take that value: what it takes, to be shown to whoever typed it.
    pub fn with_rule(&self, id: &str, value: &str) -> Result<GameSettings, String> {
        if !RULE_ROWS.contains(&id) {
            return Err(format!("there is no rule called {id:?}"));
        }
        let mut screen = build_screen(self, &[], 15.0).map_err(|e| e.to_string())?;
        screen.load(id, value).map_err(|e| e.to_string())?;
        Ok(self
            .clone()
            .with_options_text(&format!("{id} = \"{value}\"")))
    }

    /// The value of the rule `id` ([`RULE_ROWS`]) spelled as the options file spells it, `None` for a name that is no rule.
    pub fn rule_text(&self, id: &str) -> Option<String> {
        if !RULE_ROWS.contains(&id) {
            return None;
        }
        values_of(self)
            .into_iter()
            .find_map(|(name, value)| (name == id).then_some(value))
    }

    /// The rules that are not as they normally are, each as `rule=value`.
    pub fn changed_rules(&self) -> Vec<String> {
        let normal = values_of(&GameSettings::default());
        values_of(self)
            .into_iter()
            .filter(|row| RULE_ROWS.contains(&row.0.as_str()) && !normal.contains(row))
            .map(|(id, value)| format!("{id}={value}"))
            .collect()
    }

    /// These settings with the values of an options text ([`GameSettings::options_text`]) put over them. **Never fails**: a line that is not `name = "value"`, a
    /// name this build does not know, one of the rows the settings file keeps, and a value its row refuses are all skipped. The window mode of the text is
    /// taken only when it agrees with the settings file about being fullscreen (so a `fullscreen` edited in the settings file wins, and `exclusive` is
    /// kept).
    #[must_use]
    pub fn with_options_text(self, text: &str) -> GameSettings {
        let Ok(mut screen) = build_screen(&self, &[], 15.0) else {
            return self;
        };
        let mut mode = None;
        let mut size = None;
        let mut connection = None;
        let mut language = None;
        let mut device = None;
        let mut crosshair = CrosshairSettings::default();
        let mut limit = None;
        let mut last_level = None;
        let mut monitor = None;
        let sprinting_chosen = text.contains(SPRINTING_KNOWN) || !text.contains(OPTIONS_HEAD);
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((id, value)) = line.split_once('=') else {
                continue;
            };
            let (id, value) = (id.trim(), value.trim().trim_matches('"'));
            match id {
                _ if CORE_ROWS.contains(&id) => {}
                "sprinting" if value == "off" && !sprinting_chosen => {}
                MAX_MULTIPLIER_LINE => {
                    limit = value.parse().ok().filter(|v| (50..=1000).contains(v));
                }
                LAST_LEVEL_LINE => {
                    last_level = (!value.is_empty()).then(|| value.to_owned());
                }
                // A monitor's name is what the system calls it: any plain text of a sensible length is kept.
                MONITOR_LINE => {
                    monitor = (!value.is_empty() && value.len() <= MONITOR_NAME_MAX)
                        .then(|| value.to_owned());
                }
                // The install's folders are not known here: any plain name is kept.
                LANGUAGE_ROW => {
                    let plain = value.len() <= LANGUAGE_MAX
                        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
                    language = plain.then(|| language_of(value));
                }
                // Any name is taken: the device may be unplugged, and the screen here has no list of them.
                OUTPUT_DEVICE_ROW => {
                    device = (!value.is_empty() && value != SYSTEM_DEFAULT_DEVICE)
                        .then(|| value.to_owned());
                }
                "window_mode" => mode = WINDOW_MODES.iter().find(|(n, _)| *n == value),
                // The screen's row follows the limits, so the type is put to them after all lines.
                "connection_type" => {
                    connection = CONNECTION_WORDS.iter().position(|w| *w == value);
                }
                "resolution" => {
                    size = parse_size(value).filter(|&(w, h)| {
                        [w, h].iter().all(|&side| {
                            (RESOLUTION_LIMITS.0..=RESOLUTION_LIMITS.1).contains(&side)
                        })
                    });
                }
                // A refused value leaves the row as it was.
                _ if screen.row(id).is_some() && screen.load(id, value).is_ok() => {
                    // A crosshair line is a choice even when it spells the row's default.
                    match id {
                        "crosshair_picture" => crosshair.picture = picture_of(value),
                        "crosshair_color" => crosshair.color = color_of_word(value),
                        "crosshair_size" => crosshair.size = value.parse().ok(),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        // A type with fixed limits wins over the limit lines, which older files saved apart from it.
        if let Some(&(up, down)) = connection.and_then(|c| CONNECTION_PRESETS.get(c)) {
            // Both values are in their rows' ranges, and a screen without the rows has nothing to set.
            let _ = screen.load("max_bps_down", &down.to_string());
            let _ = screen.load("max_bps_up", &up.to_string());
        }
        let Ok(mut out) = applied_settings_over(&screen, &self) else {
            return self;
        };
        out.video.resolution = size.unwrap_or(self.video.resolution);
        out.rules.enemy_max_multiplier = limit.unwrap_or(self.rules.enemy_max_multiplier);
        out.language = language.unwrap_or_else(|| self.language.clone());
        out.last_level = last_level.unwrap_or_else(|| self.last_level.clone());
        out.video.monitor = monitor.unwrap_or_else(|| self.video.monitor.clone());
        out.output_device = device.or_else(|| self.output_device.clone());
        out.crosshair = CrosshairSettings {
            picture: crosshair.picture.or(self.crosshair.picture),
            color: crosshair.color.or(self.crosshair.color),
            size: crosshair.size.or(self.crosshair.size),
        };
        if let Some((_, m)) = mode
            && (*m == WindowMode::Windowed) == (self.video.window_mode == WindowMode::Windowed)
        {
            out.video.window_mode = *m;
        }
        out
    }
}

/// Whether an options text ([`GameSettings::options_text`]) has a line for the row `id`.
pub fn options_text_has_row(text: &str, id: &str) -> bool {
    text.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(name, _)| name.trim() == id)
    })
}

/// Whether an options text has any graphics quality value, that is, the player has chosen a quality before (otherwise the app starts from the tier its adapter
/// suggests).
pub fn options_text_has_quality(text: &str) -> bool {
    QualitySettings::options()
        .iter()
        .any(|o| options_text_has_row(text, o.name))
}

// ------------------------------------------------------------------------ presets

/// Set the pending value of every graphics row to the preset (it still needs Apply).
///
/// # Errors
/// [`SettingsError::Locked`] while a confirmation is open (nothing changes).
pub fn set_quality_preset(
    screen: &mut SettingsScreen,
    tier: QualityTier,
) -> Result<(), SettingsError> {
    // The screen's quality row sets the graphics rows and the anti-aliasing level together.
    if screen.row(QUALITY_PRESET_ROW).is_some() {
        return screen.set_text(QUALITY_PRESET_ROW, tier.name()).map(drop);
    }
    let preset = QualitySettings::preset(tier);
    for desc in QualitySettings::options() {
        let text = preset.get(desc.name).unwrap_or_default();
        screen.set_text(desc.name, &text)?;
    }
    Ok(())
}

/// The name of the preset the **pending** graphics values equal, or `Custom` (what a settings screen shows beside the graphics rows).
pub fn quality_label_of(screen: &SettingsScreen) -> String {
    pending_settings(screen)
        .ok()
        .and_then(|s| s.quality.tier_matching())
        .map_or_else(|| "Custom".to_owned(), |t| t.name().to_owned())
}

pub mod labels;

#[cfg(test)]
mod tests;
