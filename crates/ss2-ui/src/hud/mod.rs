//! The in-game HUD (roadmap T10-003): health, armour, the air left while diving, the ammunition of the weapon in hand, the hand grenades,
//! lives and score, the crosshair, the damage edges, the weapon list ([`weapons`]), the lines scripts make people say and the
//! "picked up" line; while the player rides, the vehicle element (the ride's picture and health, T09-230) in place of
//! his health and armour.
//!
//! **Where the layout comes from.** `docs/re/hud-classes.md`, `hud-classes-params.md` and `hud-classes-simple.md`
//! describe the original's HUD: 44 elements, each with a position on a 640 x 480 canvas, an icon, a number and up
//! to two bars, all read from `Databases/HudParams.rsc`. The numbers in this module are those of that file
//! (`hud_params_data` in `ss2-app` checks them against the install); what the spec could not give (the crosshair's size,
//! some fallbacks) is marked **chosen** where it is used. Nothing here reads a file:
//! `ss2-app` loads the textures and fonts and hands the HUD their sizes ([`HudResources`]).
//!
//! The module is renderer independent: [`Hud::draw`] fills a [`HudFrame`] of quads, pictures and text in window
//! pixels, which the app turns into the renderer's own commands.

pub mod damage;
mod fold;
mod frame;
pub mod messages;
mod metrics;
pub mod netricsa;
pub mod overlays;
pub mod radar;
pub mod scope;
#[cfg(test)]
mod tests;
pub mod text;
pub mod textfx;
pub mod weapons;

pub use damage::{DamageFlashes, Edge, edge_for};
pub use frame::{AmmoIcon, HudCmd, HudFrame, HudImage, PadPicture};
pub use messages::{MessageLog, PickupLine, Talker};
pub use metrics::{HUD_H, HUD_W, HudMetrics, Insets, MAX_ASPECT, NARROW_ASPECT};
pub use netricsa::{NetricsaLevel, NetricsaPage, ObjectiveLine, PadPrompts};
pub use overlays::{BossShown, PowerUpShown, StackExtras};
pub use radar::{RadarDot, RadarShown};
pub use scope::ScopeShown;
pub use text::{
    BitmapFont, COUNT_BUF, GlyphRect, HAlign, format_count, strip_key, vital_text_value,
};
use textfx::LetterState;
pub use textfx::{FxState, TextEffects, TextFx};
pub use weapons::{ListedWeapon, VERTICAL_ROWS, WEAPON_COLUMNS, WeaponListShown};

use std::borrow::Cow;

use crate::accessibility::{AccessibilitySettings, StatusPalette, SubtitleStyle};
use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

/// The height of a bar in texels of its pictures (32) times `cshep_fBarStretchY` (0.5), in canvas units: what an
/// element with a bar takes in its stack.
const BAR_HEIGHT: f32 = 16.0;
/// Canvas units per texel of a bar's pictures (`cshep_fBarStretchY`; `CSimpleHudElement::RenderBar` sizes every part by
/// it, both ways).
const BAR_STRETCH: f32 = 0.5;
/// How much shorter than its share the second fill and its tip are drawn, canvas units (`RenderBar`).
const BAR_SECOND_SHORT: f32 = 2.0;
/// The scale of the counters' font (`shbp_fiFont`, 0.2) and of the ammunition text.
const NUMBER_SCALE: f32 = 0.2;
/// `CCommonSimpleHudElmParams`: the number's shake frequencies, damping.
const SHAKE_FREQ: (f32, f32) = (30.0, 42.0);
const SHAKE_DAMP: f32 = 5.0;
/// Seconds after which a number has stopped shaking (**chosen**: the amplitude is below 0.1 % by then).
const SHAKE_END: f32 = 1.4;
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);

/// The message box (the `*Conversation.tfx` files): centre of the box, its width, and the font scale.
const MESSAGE_CENTER: (f32, f32) = (320.0, 386.0);
const MESSAGE_BOX: (f32, f32) = (400.0, 60.0);
const MESSAGE_SCALE: f32 = 0.175;
/// What the HUD writes while the left hand's weapon is chosen, and what the sprint switch says, off and on (T09-892), in English: the
/// original gives these texts no key; the app puts the player's language in with [`Hud::set_hand_labels`] (T10-196).
const CHOOSE_LEFT: &str = "Choose left weapon";
const SPRINT_ALWAYS: [&str; 2] = ["Sprint always: OFF", "Sprint always: ON"];
/// Seconds that is written.
pub const SPRINT_ALWAYS_STAY: f32 = 3.0;

/// The pickup line (`ItemPicked.tfx`): where it is centred and its font scale.
const PICKUP_CENTER: (f32, f32) = (320.0, 280.0);
const PICKUP_SCALE: f32 = 0.225;
/// Seconds the "Saving..." text stays after a save (`CSavingHudElement`).
pub const SAVING_STAY: f32 = 1.0;
/// The notes the app tells the player (a game loaded, one that could not be saved, T10-196): where they are centred, how wide
/// the line may be and its font scale. **Chosen:** between the pickup line and the conversation's box, so that a note neither
/// waits behind a conversation nor takes a script's line's place.
const NOTE_CENTER: (f32, f32) = (320.0, 330.0);
const NOTE_WIDTH: f32 = 480.0;
const NOTE_SCALE: f32 = 0.16;
/// Where the "Saving..." text is drawn: the element's position is (50, 100); its text is centred a little to the right.
const SAVING_CENTER: (f32, f32) = (90.0, 100.0);
const SAVING_SCALE: f32 = 0.13;

/// How a simple element shows a bar: where, how long, and in which colours.
#[derive(Clone, Copy)]
struct BarCfg {
    /// Offset from the element's position.
    rel: (f32, f32),
    /// `hbc_fBarLength`: the length of the bar with its rounded end, canvas units.
    length: f32,
    /// `hbc_fTilingHolderLength`: the length of the holder's piece in front of the fill, canvas units.
    lead: f32,
    /// `hbc_colHolder`.
    holder: [f32; 4],
    /// `hbc_grPhase1`: the colour of the first bar (the lower half of the value).
    phase1: [f32; 4],
    /// `hbc_grPhase2`: the colour of the second bar (the upper half).
    phase2: [f32; 4],
    /// `hbc_bFlipH`: the bar is mirrored about its whole length (the front piece and the bar), its fill growing
    /// from its right end leftwards.
    flip: bool,
}

/// One simple element (`SSimpleHudElementParams` and its records).
#[derive(Clone, Copy)]
struct SimpleCfg {
    pos: (f32, f32),
    /// Text offset and the shake power (`htc_fShakePower`).
    text: (f32, f32, f32),
    icon: (f32, f32, f32),
    bar: Option<BarCfg>,
}

const fn argb(c: u32) -> [f32; 4] {
    [
        ((c >> 16) & 0xFF) as f32 / 255.0,
        ((c >> 8) & 0xFF) as f32 / 255.0,
        (c & 0xFF) as f32 / 255.0,
        ((c >> 24) & 0xFF) as f32 / 255.0,
    ]
}

/// `SHealthSimpleHudElementParams`.
const HEALTH: SimpleCfg = SimpleCfg {
    pos: (5.0, 429.0),
    text: (30.0, 7.0, 4.0),
    icon: (0.0, 0.0, 0.2),
    bar: Some(BarCfg {
        rel: (24.0, 14.0),
        length: 120.0,
        lead: 10.0,
        holder: argb(0xFFFF_0000),
        phase1: argb(0xAFFF_0000),
        phase2: argb(0xEFFF_FFFF),
        flip: false,
    }),
};

/// `SArmorSimpleHudElementParams`.
const ARMOR: SimpleCfg = SimpleCfg {
    pos: (5.0, 397.0),
    text: (30.0, 7.0, 4.0),
    icon: (0.0, 0.0, 0.2),
    bar: Some(BarCfg {
        rel: (24.0, 14.0),
        length: 120.0,
        lead: 10.0,
        holder: argb(0xFFDF_DFDF),
        phase1: argb(0xC300_FF22),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }),
};

/// `SVehicleSimpleHudElementParams` (T09-230): while the player rides, the ride's health in place of his
/// health and armour (`CVehicleSimpleHudElement`, `docs/re/hud-classes-simple.md`): the mirror of the health
/// element in the right bottom corner, the ride's own picture at the right, one bar of the ride's health of its
/// maximum growing leftwards from it and the number right aligned over the bar's right end.
const VEHICLE: SimpleCfg = SimpleCfg {
    pos: (420.0, 430.0),
    text: (155.0, 2.307, 4.0),
    icon: (150.5, 0.0, 0.185),
    bar: Some(BarCfg {
        rel: (39.982, 9.87),
        length: 120.0,
        lead: 10.0,
        holder: argb(0xFFDF_DFDF),
        phase1: argb(0xAF00_FF00),
        phase2: argb(0xFFFF_FFFF),
        flip: true,
    }),
};

/// `CVehicleAmmoSimpleHudElementParams` (T09-246): while the player rides a ride whose shot count is not
/// -1, the shots left (`CVehicleAmmoSimpleHudElement`): the ride's own ammunition picture (`mpp_ptxRideAmmoIcon`)
/// at the position and the count right aligned 23 units right of it; no bar.
const VEHICLE_AMMO: SimpleCfg = SimpleCfg {
    pos: (565.0, 380.0),
    text: (23.0, 0.0, 4.0),
    icon: (0.0, 0.0, 0.2),
    bar: None,
};

/// `SAirSimpleHudElementParams`; the fill takes its colour from [`AIR_GRADIENT`].
const AIR: SimpleCfg = SimpleCfg {
    pos: (195.0, 55.0),
    text: (0.0, 0.0, 0.0),
    icon: (0.0, 0.0, 0.25),
    bar: Some(BarCfg {
        rel: (30.0, 20.0),
        length: 200.0,
        lead: 30.0,
        holder: argb(0xFF82_A0C5),
        phase1: argb(0xFF20_FF00),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }),
};

/// The air bar's `hbc_grPhase1`: how full, and the colour there.
const AIR_GRADIENT: [(f32, u32); 3] = [
    (0.229_166_67, 0xAFFF_0006),
    (0.534_722_2, 0xAFEC_FF00),
    (1.0, 0xFF20_FF00),
];

/// The colour of `keys` at `at`: held beyond the ends, mixed linearly between two keys.
fn gradient(keys: &[(f32, u32)], at: f32) -> [f32; 4] {
    let mut before = keys[0];
    for &(position, color) in keys {
        if at <= position {
            let t = if position > before.0 {
                ((at - before.0) / (position - before.0)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let (a, b) = (argb(before.1), argb(color));
            return std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        }
        before = (position, color);
    }
    argb(before.1)
}

/// `SFrozenSimpleHudElementParams`: how frozen the player is as one bar, the frost picture at its left.
const FROZEN: SimpleCfg = SimpleCfg {
    pos: (195.0, 45.0),
    text: (0.0, 0.0, 0.0),
    icon: (-2.0, 8.0, 0.2),
    bar: Some(BarCfg {
        rel: (30.0, 20.0),
        length: 200.0,
        lead: 15.0,
        holder: argb(0xFFDF_DFDF),
        phase1: argb(0xAFCF_EAFF),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }),
};

/// The running height of the flagged simple elements (T10-162): an element stands lower by it only when the element
/// drawn last has the same place, and then by the heights of all drawn before it, whatever their places.
#[derive(Default)]
pub(crate) struct SimpleStack {
    height: f32,
    last: Option<(f32, f32)>,
}

impl SimpleStack {
    /// How far under `pos` the next element of that place is drawn, canvas units.
    pub(crate) fn under(&self, pos: (f32, f32)) -> f32 {
        if self.last == Some(pos) {
            self.height
        } else {
            0.0
        }
    }

    /// An element of place `pos` and `height` was drawn.
    pub(crate) fn drew(&mut self, pos: (f32, f32), height: f32) {
        self.last = Some(pos);
        self.height += height;
    }
}

/// `STimeSimpleHudElementParams`: the clock, one bar of the time left and the seconds as its text. It stacks under
/// the air element (the same position, `docs/re/hud-classes.md` section 8).
const TIME: SimpleCfg = SimpleCfg {
    pos: (195.0, 55.0),
    text: (40.0, 10.0, 4.0),
    icon: (0.0, 0.0, 0.25),
    bar: Some(BarCfg {
        rel: (30.0, 20.0),
        length: 200.0,
        lead: 30.0,
        holder: argb(0xFFDF_DFDF),
        phase1: argb(0xAFB6_00FF),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }),
};

/// `SCounterSimpleHudElementParams`: the script counter, its picture, one bar of count over target and the count as
/// its text, right-aligned and not shaking. It stacks under the frozen element (the same position).
const COUNTER: SimpleCfg = SimpleCfg {
    pos: (195.0, 45.0),
    text: (40.0, 10.0, 0.0),
    icon: (0.0, 0.0, 1.0),
    bar: Some(BarCfg {
        rel: (30.0, 20.0),
        length: 200.0,
        lead: 30.0,
        holder: argb(0xFFDF_DFDF),
        phase1: argb(0xAFFF_00FC),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }),
};

/// `SLivesSimpleHudElementParams`.
const LIVES: SimpleCfg = SimpleCfg {
    pos: (12.0, 27.0),
    text: (18.22, 33.9, 4.0),
    icon: (-15.0, 0.0, 0.25),
    bar: None,
};

/// `SBombsSimpleHudElementParams`: the number of hand grenades, **right** aligned at its offset.
const BOMBS: SimpleCfg = SimpleCfg {
    pos: (450.0, 420.0),
    text: (34.85, 23.87, 4.0),
    icon: (0.0, 0.0, 0.225),
    bar: None,
};

/// `SRightAmmoHudElementParams` (`SAmmoHudElementParams` members): the icon sits 40 units left of and 20 above the
/// position with a stretch of 0.2, the text at the position, **right** aligned (`ahep_haHorizontalAlign` 2).
const AMMO_POS: (f32, f32) = (610.0, 445.0);
/// `SLeftAmmoHudElementParams`: the same element for the left hand's weapon (T09-037).
const LEFT_AMMO_POS: (f32, f32) = (510.0, 445.0);
/// How far to the left the hand grenades stand while the left hand's ammunition shows (T10-201): their number then as far from its as its
/// is from the right hand's. The original keeps them where they are, with the two icons one over the other.
const BOMBS_BESIDE_LEFT_AMMO: f32 =
    2.0 * LEFT_AMMO_POS.0 - AMMO_POS.0 - (BOMBS.pos.0 + BOMBS.text.0);
const AMMO_ICON_REL: (f32, f32) = (-40.0, -20.0);
const AMMO_ICON_STRETCH: f32 = 0.2;
/// `SPointsSimpleHudElementParams`: the score's text, centred.
const POINTS_POS: (f32, f32) = (320.0, 32.0);

/// The positions this module draws its elements at, by the data class of the entry in `Databases/HudParams.rsc`
/// (so a test with the install can compare them with the file).
pub fn element_positions() -> [(&'static str, (f32, f32)); 12] {
    [
        ("SHorizontalWeaponsListHudElementParams", weapons::POSITION),
        ("SWeaponsListHudElementParams", weapons::VERTICAL_POSITION),
        ("SHealthSimpleHudElementParams", HEALTH.pos),
        ("SArmorSimpleHudElementParams", ARMOR.pos),
        ("SAirSimpleHudElementParams", AIR.pos),
        ("SLivesSimpleHudElementParams", LIVES.pos),
        ("SPointsSimpleHudElementParams", POINTS_POS),
        ("SBombsSimpleHudElementParams", BOMBS.pos),
        ("SVehicleSimpleHudElementParams", VEHICLE.pos),
        ("CVehicleAmmoSimpleHudElementParams", VEHICLE_AMMO.pos),
        ("SRightAmmoHudElementParams", AMMO_POS),
        ("SLeftAmmoHudElementParams", LEFT_AMMO_POS),
    ]
}

/// The ammunition of the weapon in hand, as the HUD shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmmoShown {
    /// Which icon.
    pub icon: AmmoIcon,
    /// The quantity; `None` draws the icon alone (an unlimited weapon, `GetAmmoQuantityForWeapon` of -1).
    pub count: Option<u32>,
}

/// The ride the player sits in, as the vehicle element shows it (T09-230).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleShown {
    /// The ride's health.
    pub health: f32,
    /// Its maximum (the bar is full there).
    pub max_health: f32,
    /// Its picture: number `n` of the app's vehicle pictures ([`HudImage::Vehicle`]).
    pub icon: u8,
}

/// The shots left of the ride the player sits in, as the vehicle ammunition element shows them (T09-246).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleAmmoShown {
    /// The shots left (the element is not there for a ride without a limit).
    pub count: i64,
    /// Its picture: number `n` of the app's ride ammunition pictures ([`HudImage::RideAmmo`]); `None` for a ride that
    /// names none (the element then shows the count alone).
    pub icon: Option<u8>,
}

/// The script timer the time bar shows (`CTimeSimpleHudElement`, T10-039).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimerShown {
    /// Seconds left.
    pub left: f32,
    /// Seconds the timer was started with (the bar is full there).
    pub total: f32,
}

/// The script counter the counter element shows (`CCounterSimpleHudElement`, T10-055).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterShown {
    /// The count now.
    pub count: i32,
    /// The number it counts to (the bar is full there).
    pub target: i32,
}

/// The crosshair as the player chose it (`en_ptxCrosshairTexture`, `en_fCrosshairSize`, `en_colCrosshairColor`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrosshairShown {
    /// Which of the 20 pictures (`PlayerCrosshairs.rsc`).
    pub index: u8,
    /// The side of the picture as a share of the window's height. **Chosen:** [`DEFAULT_CROSSHAIR_SIZE`].
    pub size: f32,
    /// The colour it is tinted with.
    pub color: Color,
}

/// The crosshair's side as a share of the window height when the player chose none (**chosen**).
pub const DEFAULT_CROSSHAIR_SIZE: f32 = 0.065;

/// What the HUD shows this frame; the app fills it from the game.
#[derive(Clone, Debug, PartialEq)]
pub struct HudState {
    /// `false` draws none of the player's elements: a cutscene camera is the view, or no player is
    /// playing.
    pub visible: bool,
    /// A cutscene camera is the view: while not `visible`, the conversation line is still drawn (the
    /// original's "render on camera" elements, T09-582).
    pub on_camera: bool,
    /// The player's health.
    pub health: f32,
    /// The most the health can be (the two bars each cover half of it).
    pub max_health: f32,
    /// The player's armour; the armour element is shown only while it is above 0.
    pub armor: f32,
    /// The most the armour can be.
    pub max_armor: f32,
    /// How full the air bar is, 0 to 1; `None` when there is none (not diving, or air enough).
    pub air: Option<f32>,
    /// How frozen the player is, 0 to 1 (T09-144); 0 draws nothing.
    pub freezing: f32,
    /// The world info's countdown while a script timer runs (T10-039); `None` draws no time bar.
    pub timer: Option<TimerShown>,
    /// The world info's script counter while one runs (T10-055); `None` draws no counter element.
    pub counter: Option<CounterShown>,
    /// The weapon in hand's ammunition, when it has any.
    pub ammo: Option<AmmoShown>,
    /// The left hand's ammunition, when it holds a weapon with another kind than the right's.
    pub left_ammo: Option<AmmoShown>,
    /// The hand grenades carried; the element is shown only while there is one, and not in a ride.
    pub grenades: Option<u32>,
    /// The lives left; `None` in a mode without lives (the element is not shown).
    pub lives: Option<u32>,
    /// The score; `None` shows no score.
    pub score: Option<i64>,
    /// The crosshair, or the sight of the ride; `None` draws none (the player is dead, carries a thing or zoomed, or turned it off).
    pub crosshair: Option<CrosshairShown>,
    /// The weapon list, while it is up.
    pub weapons: Option<WeaponListShown>,
    /// The ride the player sits in (T09-230): its element replaces the health and armour.
    pub vehicle: Option<VehicleShown>,
    /// The shots left of the ride the player sits in (T09-246).
    pub vehicle_ammo: Option<VehicleAmmoShown>,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            visible: true,
            on_camera: false,
            health: 100.0,
            max_health: 200.0,
            armor: 0.0,
            max_armor: 200.0,
            air: None,
            freezing: 0.0,
            timer: None,
            counter: None,
            ammo: None,
            left_ammo: None,
            grenades: None,
            lives: None,
            score: None,
            crosshair: None,
            weapons: None,
            vehicle: None,
            vehicle_ammo: None,
        }
    }
}

/// What the HUD needs from the loaded assets.
pub struct HudResources<'a> {
    /// The counters' font (`SeriousZurich_HD`); `None` draws counters in the fallback text.
    pub numbers: Option<&'a BitmapFont>,
    /// The messages' font (`SeriousVerdana_HD`); `None` draws messages in the fallback text.
    pub messages: Option<&'a BitmapFont>,
    /// The size in texels of a picture; `None` when it could not be loaded (it is then not drawn).
    pub image_size: &'a dyn Fn(HudImage) -> Option<(u32, u32)>,
}

/// The number of values whose change shakes their text.
const SHAKING: usize = 8;
/// Indexes into the shake table.
const S_HEALTH: usize = 0;
const S_ARMOR: usize = 1;
const S_LIVES: usize = 2;
const S_SCORE: usize = 3;
const S_BOMBS: usize = 4;
const S_VEHICLE: usize = 5;
const S_VEHICLE_AMMO: usize = 6;
const S_TIME: usize = 7;

/// The HUD's own state: the shakes of changing numbers, the damage flashes and the message lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Hud {
    /// The lines scripts made people say.
    pub messages: MessageLog,
    /// The "picked up" line.
    pub pickup: PickupLine,
    /// The damage edges.
    pub damage: DamageFlashes,
    /// The text effect files of the message and pickup lines, when they were read (T10-058).
    pub effects: TextEffects,
    /// The extra life message while it is up: its text and the seconds since it appeared (`CExtraLifeHudElement`).
    extra_life: Option<(String, f32)>,
    /// Seconds since the player began to choose the left hand's weapon, while the choice lasts.
    choose_left: Option<f32>,
    /// What the sprint switch was set to and the seconds since, while that is written ([`Self::sprint_always`]).
    sprint_always: Option<(bool, f32)>,
    /// The words of the choose-left and sprint lines in the player's language: choose left, sprint off, sprint on.
    hand_labels: [String; 3],
    /// The "Saving..." text while it is up: its text and the seconds since the save (`CSavingHudElement`).
    saving: Option<(String, f32)>,
    /// The app's note while it is up: its text, the seconds since it was told and how long it stays (T10-196).
    note: Option<(String, f32, f32)>,
    /// Seconds since the last life was added and whether the score gave it (`en_tmLifeAdded`,
    /// `en_bLifeAddedByScore`): the lives icon and the score pulse from it.
    life_added: Option<(f32, bool)>,
    /// Seconds into the flash of an invulnerable boss's bar; it runs all the time, as the original's sim clock does.
    flash_clock: f32,
    last: [Option<i64>; SHAKING],
    since: [f32; SHAKING],
    /// How the player wants subtitles drawn (T06-012b): the conversation lines follow its size and box.
    subtitle: SubtitleStyle,
    /// The status colours of the accessibility options, `None` for the original's (T10-010b).
    status_palette: Option<StatusPalette>,
}

impl Default for Hud {
    fn default() -> Self {
        Self::new()
    }
}

impl Hud {
    /// A HUD with nothing on it.
    pub fn new() -> Self {
        Self {
            messages: MessageLog::default(),
            pickup: PickupLine::default(),
            damage: DamageFlashes::default(),
            effects: TextEffects::default(),
            extra_life: None,
            choose_left: None,
            sprint_always: None,
            hand_labels: [
                CHOOSE_LEFT.to_owned(),
                SPRINT_ALWAYS[0].to_owned(),
                SPRINT_ALWAYS[1].to_owned(),
            ],
            saving: None,
            note: None,
            life_added: None,
            flash_clock: 0.0,
            last: [None; SHAKING],
            since: [SHAKE_END; SHAKING],
            subtitle: AccessibilitySettings::default().subtitle_style([1.0; 3]),
            status_palette: None,
        }
    }

    /// The texts of the "Choose left weapon" line and of the sprint switch's two lines in the player's language (T10-196).
    pub fn set_hand_labels(&mut self, choose_left: &str, sprint_off: &str, sprint_on: &str) {
        self.hand_labels = [
            choose_left.to_owned(),
            sprint_off.to_owned(),
            sprint_on.to_owned(),
        ];
    }

    /// The colours that say how much health or air is left, for a player who sees some colours alike (T10-010b);
    /// `None` keeps the original's.
    pub fn set_status_palette(&mut self, palette: Option<StatusPalette>) {
        self.status_palette = palette;
    }

    /// The player's subtitle size and box (`AccessibilitySettings::subtitle_style`): the conversation lines, which are the
    /// game's subtitles, are drawn at that size and with that box (T06-012b).
    pub fn set_subtitle_style(&mut self, style: SubtitleStyle) {
        self.subtitle = style;
    }

    /// Forget every line, flash and shake (a new level, a respawn).
    pub fn reset(&mut self) {
        self.messages.clear();
        self.pickup.clear();
        self.damage.clear();
        self.extra_life = None;
        self.choose_left = None;
        self.sprint_always = None;
        self.saving = None;
        self.note = None;
        self.life_added = None;
        self.last = [None; SHAKING];
        self.since = [SHAKE_END; SHAKING];
    }

    /// The player died: the conversation element wants to be shown only for a living one, and the lines of the dead
    /// are gone by the time he is back (`CHudElement::Reset` at the boot).
    pub fn player_died(&mut self) {
        self.messages.clear();
    }

    /// The player was booted again: every element is reset, so no pickup or extra life line stays and no number
    /// shakes for having changed with the boot.
    pub fn player_booted(&mut self) {
        self.pickup.clear();
        self.damage.clear();
        self.extra_life = None;
        self.last = [None; SHAKING];
        self.since = [SHAKE_END; SHAKING];
    }

    /// What [`overlays::boss`] takes as its flash for a boss that is or is not `invulnerable` now.
    #[must_use]
    pub fn boss_flash(&self, invulnerable: bool) -> Option<f32> {
        invulnerable.then_some(self.flash_clock)
    }

    /// A life was added: show `text` by `ExtraLife.tfx`, from the effect's beginning.
    /// `by_score` is whether the score's threshold gave it (the score text then pulses, too).
    pub fn extra_life(&mut self, text: &str, by_score: bool) {
        self.extra_life = Some((text.to_owned(), 0.0));
        self.life_added = Some((0.0, by_score));
    }

    /// Whether the player is choosing the left hand's weapon: while it is so, "Choose left weapon" is written by
    /// `ChangeLeftWeapon.tfx`, from the effect's beginning each time the choice starts.
    pub fn set_choosing_left(&mut self, choosing: bool) {
        self.choose_left = choosing.then(|| self.choose_left.unwrap_or(0.0));
    }

    /// The sprint switch was set: "Sprint always: ON" or "OFF" is written by the effect and in the place of
    /// "Choose left weapon", for [`SPRINT_ALWAYS_STAY`] seconds.
    pub fn sprint_always(&mut self, on: bool) {
        self.sprint_always = Some((on, 0.0));
    }

    /// The lives number shown: one lower than the real count until [`LIVES_PULSE_DELAY`] seconds after a life was
    /// added, so the number counts up as the icon begins to pulse.
    fn lives_shown(&self, lives: u32) -> i64 {
        let held = self
            .life_added
            .is_some_and(|(age, _)| age < LIVES_PULSE_DELAY);
        i64::from(lives) - i64::from(held && lives > 0)
    }

    /// The lives icon's stretch factor now (1 at rest).
    fn lives_stretch(&self) -> f32 {
        self.life_added.map_or(1.0, |(age, _)| {
            half_sine_stretch(
                age - LIVES_PULSE_DELAY,
                LIVES_PULSE_PERIOD,
                LIVES_PULSE_EXTRA,
            )
        })
    }

    /// The score text's stretch factor now (1 at rest; only a life given by score pulses it).
    fn points_stretch(&self) -> f32 {
        self.life_added
            .filter(|&(_, by_score)| by_score)
            .map_or(1.0, |(age, _)| {
                half_sine_stretch(age, POINTS_PULSE_PERIOD, POINTS_PULSE_EXTRA)
            })
    }

    /// The game was saved (a quick save, a named one, the automatic one at a chapter start): show `text`
    /// ("Saving...") for [`SAVING_STAY`] seconds.
    pub fn saving(&mut self, text: &str) {
        self.saving = Some((text.to_owned(), 0.0));
    }

    /// The app tells the player something short (a game was loaded, or could not be saved): `text` for `stay` seconds, at once, in
    /// a place of its own. A note does not wait for the conversation's lines, does not take their place and drops none of
    /// them; a newer note replaces the older one.
    pub fn note(&mut self, text: &str, stay: f32) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let stay = if stay.is_finite() && stay > 0.0 {
            stay
        } else {
            messages::DEFAULT_STAY
        };
        self.note = Some((text.to_owned(), 0.0, stay));
    }

    /// The note on show and its opacity.
    #[must_use]
    pub fn shown_note(&self) -> Option<(&str, f32)> {
        self.note
            .as_ref()
            .map(|(text, age, stay)| (text.as_str(), messages::fade(*age, *stay)))
    }

    /// Seconds the extra life message lasts: its effect file's, or the pickup line's stand-in.
    fn extra_life_stay(&self) -> f32 {
        self.effects
            .extra_life
            .as_ref()
            .map_or(messages::PICKUP_STAY, TextFx::duration)
    }

    /// Use the text effect files `ss2-app` read: the pickup line takes the times of `ItemPicked.tfx`.
    pub fn set_effects(&mut self, effects: TextEffects) {
        if let Some(fx) = &effects.pickup {
            self.pickup.set_timing(fx.duration(), fx.timing[0]);
        }
        self.effects = effects;
    }

    /// The sound is held (a lost focus) or goes on: the conversation waits with it ([`MessageLog::hold`]).
    pub fn hold_lines(&mut self, held: bool) {
        self.messages.hold(held);
    }

    /// A screen covers the game while it goes on (a co-op level under the pause menu or Netricsa's page, T10-196): the
    /// conversation ages as its voices go on, so no line is left to show for its whole stay after the speech is over, and
    /// what flashed, was picked up or earned under the screen is dropped, not shown on the way back.
    pub fn under_a_screen(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.messages.update(dt);
        self.pickup.clear();
        // The flashes' limiter keeps time by this clock.
        self.damage.update(dt);
        self.damage.clear();
        self.extra_life = None;
    }

    /// Advance `dt` seconds with this frame's values: ages the lines and flashes and starts the shake of every
    /// number that changed (the first value seen does not shake).
    pub fn update(&mut self, dt: f32, state: &HudState) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.messages.update(dt);
        self.pickup.update(dt);
        self.damage.update(dt);
        self.flash_clock = (self.flash_clock + dt).rem_euclid(overlays::BOSS_FLASH_PERIOD);
        if let Some((_, age)) = &mut self.saving {
            *age += dt;
            if *age >= SAVING_STAY {
                self.saving = None;
            }
        }
        if let Some((_, age, stay)) = &mut self.note {
            *age += dt;
            if *age >= *stay {
                self.note = None;
            }
        }
        if let Some((age, _)) = &mut self.life_added {
            *age = (*age + dt).min(LIFE_PULSE_END);
        }
        if let Some(age) = &mut self.choose_left {
            *age += dt;
        }
        if let Some((_, age)) = &mut self.sprint_always {
            *age += dt;
            if *age > SPRINT_ALWAYS_STAY {
                self.sprint_always = None;
            }
        }
        let stay = self.extra_life_stay();
        if let Some((_, age)) = &mut self.extra_life {
            *age += dt;
            if *age >= stay {
                self.extra_life = None;
            }
        }
        let now = [
            Some(vital_text_value(state.health, state.max_health)),
            Some(vital_text_value(state.armor, state.max_armor)),
            state.lives.map(|n| self.lives_shown(n)),
            state.score,
            state.grenades.map(i64::from),
            state
                .vehicle
                .map(|v| vital_text_value(v.health, v.max_health)),
            state.vehicle_ammo.map(|a| a.count),
            state.timer.map(|t| t.left.max(0.0).ceil() as i64),
        ];
        for ((last, since), now) in self.last.iter_mut().zip(&mut self.since).zip(now) {
            *since = (*since + dt).min(SHAKE_END);
            if last.is_some() && now.is_some() && *last != now {
                *since = 0.0;
            }
            *last = now;
        }
    }

    /// The shake offset of number `i` in canvas units: a sine in x and y at the common frequencies whose
    /// amplitude (`power` units at the start) dies out with the damping.
    fn shake(&self, i: usize, power: f32) -> (f32, f32) {
        let t = self.since[i];
        if t >= SHAKE_END {
            return (0.0, 0.0);
        }
        let amp = power * (-SHAKE_DAMP * t).exp();
        (
            amp * (SHAKE_FREQ.0 * t).sin(),
            amp * (SHAKE_FREQ.1 * t).sin(),
        )
    }

    /// Draw the HUD of `state` into `out` (cleared first) for a window of `window` pixels.
    pub fn draw(
        &self,
        window: (u32, u32),
        state: &HudState,
        res: &HudResources<'_>,
        out: &mut HudFrame,
    ) {
        out.clear();
        let Some(m) = HudMetrics::new(window.0, window.1) else {
            return;
        };
        self.draw_in(&m, state, res, out);
    }

    /// Like [`Hud::draw`], on metrics the caller made (one that keeps the HUD out of a phone's notch, T03-008).
    pub fn draw_in(
        &self,
        m: &HudMetrics,
        state: &HudState,
        res: &HudResources<'_>,
        out: &mut HudFrame,
    ) {
        self.draw_in_with(m, state, &StackExtras::default(), res, out);
    }

    /// Like [`Hud::draw_in`], with the elements of the stacks that are not part of the state: the boss' bar and the
    /// power-ups.
    pub fn draw_in_with(
        &self,
        m: &HudMetrics,
        state: &HudState,
        extras: &StackExtras<'_>,
        res: &HudResources<'_>,
        out: &mut HudFrame,
    ) {
        out.clear();
        let m = *m;
        if !state.visible {
            if state.on_camera {
                // The simple text elements flagged "render on camera" (`hep_bRenderOnCamera`): over a shot
                // the save message shows as the conversation line does.
                self.conversation_line(&m, res, out);
                self.saving_line(&m, res, out);
                self.note_line(&m, res, out);
            }
            return;
        }
        if let Some(c) = state.crosshair {
            self.crosshair(&m, c, res, out);
        }
        let arrow = (res.image_size)(HudImage::ArrowSide).map(|(w, h)| (w as f32, h as f32));
        damage::draw_frost(&m, out, state.freezing);
        self.damage.draw(&m, out, arrow);
        if let Some(lives) = state.lives {
            let pulsing = SimpleCfg {
                icon: (
                    LIVES.icon.0,
                    LIVES.icon.1,
                    LIVES.icon.2 * self.lives_stretch(),
                ),
                ..LIVES
            };
            self.simple(
                &m.anchored(LIVES.pos),
                res,
                out,
                &pulsing,
                S_LIVES,
                Some(HudImage::Lives),
                0.0,
                0.0,
                Some(self.lives_shown(lives)),
            );
        }
        if let Some(v) = state.vehicle {
            let m = m.anchored((HUD_W, VEHICLE.pos.1));
            // One bar of the ride's health of its maximum; the number right aligned, so drawn here.
            let max = v.max_health.max(1.0);
            let image = Some(HudImage::Vehicle(v.icon));
            let bare = SimpleCfg {
                bar: None,
                ..VEHICLE
            };
            self.simple(&m, res, out, &bare, S_VEHICLE, image, 0.0, 0.0, None);
            if let Some(bar) = &VEHICLE.bar {
                let fill = (vital_text_value(v.health, max) as f32 / max).clamp(0.0, 1.0);
                draw_bar(&m, res, out, VEHICLE.pos, bar, fill, 0.0);
            }
            let (sx, sy) = self.shake(S_VEHICLE, VEHICLE.text.2);
            let at = m.point(
                VEHICLE.pos.0 + VEHICLE.text.0 + sx,
                VEHICLE.pos.1 + VEHICLE.text.1 + sy,
            );
            let n = vital_text_value(v.health, v.max_health);
            number_text(&m, res, out, n, at, HAlign::Right, NUMBER_SCALE, WHITE);
        }
        if let Some(a) = state.vehicle_ammo {
            let m = m.anchored(VEHICLE_AMMO.pos);
            // T09-246: the ride's own picture and the shots left, right aligned.
            let image = a.icon.map(HudImage::RideAmmo);
            let bare = SimpleCfg {
                bar: None,
                ..VEHICLE_AMMO
            };
            self.simple(&m, res, out, &bare, S_VEHICLE_AMMO, image, 0.0, 0.0, None);
            let (sx, sy) = self.shake(S_VEHICLE_AMMO, VEHICLE_AMMO.text.2);
            let at = m.point(
                VEHICLE_AMMO.pos.0 + VEHICLE_AMMO.text.0 + sx,
                VEHICLE_AMMO.pos.1 + VEHICLE_AMMO.text.1 + sy,
            );
            number_text(
                &m,
                res,
                out,
                a.count,
                at,
                HAlign::Right,
                NUMBER_SCALE,
                WHITE,
            );
        }
        // The health and armour elements hide while the player rides (`CHealthSimpleHudElement`).
        if state.armor > 0.0 && state.vehicle.is_none() {
            let value = vital_text_value(state.armor, state.max_armor);
            self.simple(
                &m.anchored(ARMOR.pos),
                res,
                out,
                &ARMOR,
                S_ARMOR,
                Some(HudImage::Armor),
                state.armor,
                state.max_armor,
                Some(value),
            );
        }
        if state.vehicle.is_none() {
            let value = vital_text_value(state.health, state.max_health);
            self.simple(
                &m.anchored(HEALTH.pos),
                res,
                out,
                &HEALTH,
                S_HEALTH,
                Some(HudImage::Health),
                state.health,
                state.max_health,
                Some(value),
            );
        }
        self.stacked(&m, state, extras, res, out);
        if let Some(score) = state.score {
            self.points(&m.anchored(POINTS_POS), res, out, score);
        }
        if let Some(ammo) = state.ammo {
            self.ammo(&m.anchored(AMMO_POS), res, out, ammo, AMMO_POS);
        }
        if let Some(ammo) = state.left_ammo {
            self.ammo(&m.anchored(LEFT_AMMO_POS), res, out, ammo, LEFT_AMMO_POS);
        }
        if let Some(count) = state.grenades.filter(|&n| n > 0) {
            let m = m.anchored(BOMBS.pos);
            let mut cfg = BOMBS;
            if state.left_ammo.is_some() {
                cfg.pos.0 += BOMBS_BESIDE_LEFT_AMMO;
            }
            // The icon is a simple element's; its number is right aligned, so drawn here.
            let image = Some(HudImage::Grenade);
            self.simple(&m, res, out, &cfg, S_BOMBS, image, 0.0, 0.0, None);
            let (sx, sy) = self.shake(S_BOMBS, cfg.text.2);
            let at = m.point(cfg.pos.0 + cfg.text.0 + sx, cfg.pos.1 + cfg.text.1 + sy);
            let (n, scale) = (i64::from(count), NUMBER_SCALE);
            number_text(&m, res, out, n, at, HAlign::Right, scale, WHITE);
        }
        if let Some(list) = &state.weapons {
            weapons::draw(&m, res, out, list);
        }
        self.message_lines(&m, res, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn simple(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        cfg: &SimpleCfg,
        shake_slot: usize,
        icon: Option<HudImage>,
        value: f32,
        max: f32,
        number: Option<i64>,
    ) {
        if let Some(image) = icon
            && let Some((w, h)) = (res.image_size)(image)
        {
            let (ix, iy, stretch) = cfg.icon;
            out.image(
                image,
                m.rect(
                    cfg.pos.0 + ix,
                    cfg.pos.1 + iy,
                    w as f32 * stretch,
                    h as f32 * stretch,
                ),
                WHITE,
            );
        }
        if let Some(bar) = &cfg.bar {
            // Two bars, each covering half of the maximum: the first the lower half, the second the upper. The
            // original's health and armour are whole numbers, so the bars show the number the text does.
            let half = (max / 2.0).floor().max(1.0);
            let whole = vital_text_value(value, max) as f32;
            let first = (whole / half).clamp(0.0, 1.0);
            let second = ((whole - half) / half).clamp(0.0, 1.0);
            let status = self
                .status_palette
                .filter(|_| matches!(shake_slot, S_HEALTH | S_VEHICLE) && max > 0.0);
            let bar = status.map_or(*bar, |p| status_bar(bar, p, value / max));
            draw_bar(m, res, out, cfg.pos, &bar, first, second);
        }
        if let Some(n) = number {
            let (sx, sy) = self.shake(shake_slot, cfg.text.2);
            let at = m.point(cfg.pos.0 + cfg.text.0 + sx, cfg.pos.1 + cfg.text.1 + sy);
            number_text(m, res, out, n, at, HAlign::Left, NUMBER_SCALE, WHITE);
        }
    }

    /// T10-162: the elements flagged to stand under the one before (`hud-classes.md` 8), in the original's order of
    /// creation, on one running height: Air, Frozen, Boss, Time, the power-ups, Counter.
    fn stacked(
        &self,
        m: &HudMetrics,
        state: &HudState,
        extras: &StackExtras<'_>,
        res: &HudResources<'_>,
        out: &mut HudFrame,
    ) {
        // Health is drawn just before and is not flagged, so every frame starts from nothing.
        let mut stack = SimpleStack::default();
        if let Some(air) = state.air {
            let dy = stack.under(AIR.pos);
            let at = m.anchored((HUD_W / 2.0, AIR.pos.1));
            let height = self.air(&at, res, out, air.clamp(0.0, 1.0), dy);
            stack.drew(AIR.pos, height);
        }
        if state.freezing > 0.0 {
            let cfg = SimpleCfg {
                pos: (FROZEN.pos.0, FROZEN.pos.1 + stack.under(FROZEN.pos)),
                ..FROZEN
            };
            let height = self.bar_element(
                &m.anchored((HUD_W / 2.0, FROZEN.pos.1)),
                res,
                out,
                &cfg,
                Some(HudImage::Frost),
                state.freezing.clamp(0.0, 1.0),
                None,
                HAlign::Left,
            );
            stack.drew(FROZEN.pos, height);
        }
        if let Some(boss) = &extras.boss {
            let dy = stack.under(overlays::BOSS_POS);
            let height = overlays::boss_under(m, res, out, boss, dy);
            stack.drew(overlays::BOSS_POS, height);
        }
        if let Some(t) = state.timer {
            let fill = if t.total > 0.0 { t.left / t.total } else { 0.0 };
            let cfg = SimpleCfg {
                pos: (TIME.pos.0, TIME.pos.1 + stack.under(TIME.pos)),
                ..TIME
            };
            let height = self.bar_element(
                &m.anchored((HUD_W / 2.0, TIME.pos.1)),
                res,
                out,
                &cfg,
                Some(HudImage::Clock),
                fill.clamp(0.0, 1.0),
                Some(t.left.max(0.0).ceil() as i64),
                HAlign::Left,
            );
            stack.drew(TIME.pos, height);
        }
        overlays::power_ups_under(m, res, out, extras.power_ups, &mut stack);
        if let Some(c) = state.counter {
            let fill = if c.target > 0 {
                c.count as f32 / c.target as f32
            } else {
                0.0
            };
            let cfg = SimpleCfg {
                pos: (COUNTER.pos.0, COUNTER.pos.1 + stack.under(COUNTER.pos)),
                ..COUNTER
            };
            let height = self.bar_element(
                &m.anchored((HUD_W / 2.0, COUNTER.pos.1)),
                res,
                out,
                &cfg,
                Some(HudImage::Counter),
                fill.clamp(0.0, 1.0),
                Some(i64::from(c.count)),
                HAlign::Right,
            );
            stack.drew(COUNTER.pos, height);
        }
    }

    /// An element of an icon, one bar of `fill` (0 to 1) and optionally a number at the text's place (the frozen, time,
    /// counter and air elements); returns the height it takes in its stack, canvas units.
    #[allow(clippy::too_many_arguments)]
    fn bar_element(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        cfg: &SimpleCfg,
        icon: Option<HudImage>,
        fill: f32,
        number: Option<i64>,
        align: HAlign,
    ) -> f32 {
        // The icon is a simple element's; its bar is not one of halves, so drawn here. The original draws the bar,
        // the icon and then the text over both.
        let bare = SimpleCfg { bar: None, ..*cfg };
        if let Some(bar) = &cfg.bar {
            draw_bar(m, res, out, cfg.pos, bar, fill, 0.0);
        }
        self.simple(m, res, out, &bare, S_HEALTH, icon, 0.0, 0.0, None);
        if let Some(n) = number {
            let (sx, sy) = self.shake(S_TIME, cfg.text.2);
            let at = m.point(cfg.pos.0 + cfg.text.0 + sx, cfg.pos.1 + cfg.text.1 + sy);
            number_text(m, res, out, n, at, align, NUMBER_SCALE, WHITE);
        }
        let icon_bottom = icon
            .and_then(|image| (res.image_size)(image))
            .map_or(0.0, |(_, h)| cfg.icon.1 + h as f32 * cfg.icon.2);
        icon_bottom.max(BAR_HEIGHT + 14.0)
    }

    /// The air element: an icon and one bar, coloured by how full it is, `dy` under its place; returns its height.
    fn air(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        left: f32,
        dy: f32,
    ) -> f32 {
        let mut cfg = AIR;
        cfg.pos.1 += dy;
        if let Some(bar) = &mut cfg.bar {
            bar.phase1 = air_color(self.status_palette, left);
        }
        self.bar_element(
            m,
            res,
            out,
            &cfg,
            Some(HudImage::Oxygen),
            left,
            None,
            HAlign::Left,
        )
    }

    fn points(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame, score: i64) {
        let (sx, sy) = self.shake(S_SCORE, 4.0);
        let at = m.point(POINTS_POS.0 + sx, POINTS_POS.1 + sy);
        let scale = NUMBER_SCALE * self.points_stretch();
        number_text(m, res, out, score, at, HAlign::Center, scale, WHITE);
    }

    fn ammo(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        ammo: AmmoShown,
        pos: (f32, f32),
    ) {
        if let Some((w, h)) = (res.image_size)(HudImage::Ammo(ammo.icon)) {
            out.image(
                HudImage::Ammo(ammo.icon),
                m.rect(
                    pos.0 + AMMO_ICON_REL.0,
                    pos.1 + AMMO_ICON_REL.1,
                    w as f32 * AMMO_ICON_STRETCH,
                    h as f32 * AMMO_ICON_STRETCH,
                ),
                WHITE,
            );
        }
        if let Some(count) = ammo.count {
            // `CAmmoHudElement::Render` writes its number itself, without the simple elements' shake.
            let at = m.point(pos.0, pos.1);
            number_text(
                m,
                res,
                out,
                i64::from(count),
                at,
                HAlign::Right,
                NUMBER_SCALE,
                WHITE,
            );
        }
    }

    fn crosshair(
        &self,
        m: &HudMetrics,
        c: CrosshairShown,
        res: &HudResources<'_>,
        out: &mut HudFrame,
    ) {
        let side = (m.window.1 * c.size).max(20.0);
        let centre = m.center();
        if (res.image_size)(HudImage::Crosshair(c.index)).is_none() {
            // T10-196: no picture to draw (its file is missing or did not load, and so is the default's): a plain cross, so that
            // the player still has something to aim by.
            let thick = (side * 0.08).max(2.0);
            let (gap, arm) = (side * 0.14, side * 0.36);
            for (x, y, w, h) in [
                (-gap - arm, -thick / 2.0, arm, thick),
                (gap, -thick / 2.0, arm, thick),
                (-thick / 2.0, -gap - arm, thick, arm),
                (-thick / 2.0, gap, thick, arm),
            ] {
                out.quad(
                    Rect {
                        x: centre.x + x,
                        y: centre.y + y,
                        w,
                        h,
                    },
                    c.color,
                );
            }
            return;
        }
        out.image(
            HudImage::Crosshair(c.index),
            Rect {
                x: centre.x - side / 2.0,
                y: centre.y - side / 2.0,
                w: side,
                h: side,
            },
            c.color,
        );
    }

    fn message_lines(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        self.conversation_line(m, res, out);
        self.pickup_line(m, res, out);
        self.extra_life_line(m, res, out);
        self.choose_left_line(m, res, out);
        self.saving_line(m, res, out);
        self.note_line(m, res, out);
    }

    /// The app's note (T10-196): a small line of its own, in the conversation's font, that fades in and out.
    fn note_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        let Some((text, opacity)) = self.shown_note() else {
            return;
        };
        paragraph(
            m,
            out,
            text,
            &Look {
                font: res.messages,
                center: NOTE_CENTER,
                width: NOTE_WIDTH,
                scale: NOTE_SCALE,
                stretch: [1.0, 1.0],
                color: [1.0, 1.0, 1.0, opacity],
                shadow: Color([0.0, 0.0, 0.0, 1.0]),
                background: None,
                letters: None,
            },
        );
    }

    /// `CSavingHudElement`: the text at (50, 100) of the canvas, one second, in a small font. Stand-in: the
    /// alignment of the text (it is centred on a point a little right of the position) and its plain white look.
    fn saving_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        let Some((text, _)) = &self.saving else {
            return;
        };
        paragraph(
            m,
            out,
            text,
            &Look {
                font: res.messages,
                center: SAVING_CENTER,
                width: 160.0,
                scale: SAVING_SCALE,
                stretch: [1.0, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
                shadow: Color([0.0, 0.0, 0.0, 1.0]),
                background: None,
                letters: None,
            },
        );
    }

    fn extra_life_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        let Some((text, age)) = &self.extra_life else {
            return;
        };
        let look = match &self.effects.extra_life {
            Some(fx) => fx
                .at(*age, false)
                .map(|s| Look::of(fx, s, *age, false, res)),
            None => Some(Look {
                font: res.messages,
                center: PICKUP_CENTER,
                width: 400.0,
                scale: PICKUP_SCALE,
                stretch: [1.0, 1.0],
                color: [1.0, 1.0, 1.0, messages::fade(*age, messages::PICKUP_STAY)],
                shadow: Color([0.0, 0.0, 0.0, 1.0]),
                background: None,
                letters: None,
            }),
        };
        if let Some(look) = look {
            paragraph(m, out, text, &look);
        }
    }

    fn choose_left_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        // One line for both: the one written last.
        let sprint = self
            .sprint_always
            .map(|(on, age)| (self.hand_labels[1 + usize::from(on)].as_str(), age));
        let choose = self
            .choose_left
            .map(|age| (self.hand_labels[0].as_str(), age));
        let (Some((text, age)), Some(fx)) = (
            sprint
                .into_iter()
                .chain(choose)
                .min_by(|a, b| a.1.total_cmp(&b.1)),
            &self.effects.choose_left,
        ) else {
            return;
        };
        if let Some(s) = fx.at(age, false) {
            let look = Look::of(fx, s, age, false, res);
            paragraph(m, out, text, &look);
        }
    }

    fn conversation_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        if let Some(shown) = self.messages.shown() {
            let shadow = messages::shadow_of(shown.talker);
            let fx = match shown.talker {
                Talker::Netricsa => &self.effects.netricsa,
                Talker::Player => &self.effects.player,
                Talker::Puppet => &self.effects.puppet,
            };
            // A conversation line stays for the seconds its script gave (the file's own time is only a repeat of
            // its held state).
            let look = match fx {
                Some(fx) => fx
                    .at(shown.age, true)
                    .map(|s| Look::of(fx, s, shown.age, true, res)),
                None => Some(Look {
                    font: res.messages,
                    center: MESSAGE_CENTER,
                    width: MESSAGE_BOX.0,
                    scale: MESSAGE_SCALE,
                    stretch: [1.0, 1.0],
                    color: [1.0, 1.0, 1.0, shown.opacity()],
                    shadow,
                    background: None,
                    letters: None,
                }),
            };
            if let Some(mut look) = look {
                // T06-012b: the player's subtitle size and box.
                look.scale *= self.subtitle.size_factor;
                look.background = conversation_box(look.background, &self.subtitle);
                // The style's factor has the text size in it already.
                let m = m.with_text_scale(1.0);
                // T10-223: the largest sizes need more lines than there is room for below the line's own place.
                let (top, bottom) = (m.area.y, m.area.y + m.area.h);
                let between = (
                    top + m.len(CONVERSATION_EDGE),
                    bottom - m.len(CONVERSATION_EDGE),
                );
                paragraph_between(&m, out, &shown.text, &look, Some(between));
            }
        }
    }

    fn pickup_line(&self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        if let Some((text, age)) = self.pickup.shown_age() {
            let look = match &self.effects.pickup {
                Some(fx) => fx.at(age, false).map(|s| Look::of(fx, s, age, false, res)),
                None => {
                    let (_, a) = self.pickup.shown().unwrap_or(("", 0.0));
                    Some(Look {
                        font: res.messages,
                        center: PICKUP_CENTER,
                        width: 400.0,
                        scale: PICKUP_SCALE,
                        stretch: [1.0, 1.0],
                        color: [1.0, 1.0, 1.0, a],
                        shadow: Color([0.0, 0.0, 0.0, 1.0]),
                        background: None,
                        letters: None,
                    })
                }
            };
            if let Some(look) = look {
                paragraph(m, out, text, &look);
            }
        }
    }
}

/// How a line of text is drawn this frame.
struct Look<'a> {
    font: Option<&'a BitmapFont>,
    center: (f32, f32),
    width: f32,
    scale: f32,
    /// The factors the drawn line is stretched by, across and down.
    stretch: [f32; 2],
    /// Colour with its alpha.
    color: [f32; 4],
    shadow: Color,
    /// The colour of the box behind the text, if any.
    background: Option<[f32; 4]>,
    /// A configuration with per-letter effects, the line's age and whether it repeats.
    letters: Option<(&'a TextFx, f32, bool)>,
}

impl<'a> Look<'a> {
    /// A configuration's line in the state `s`.
    fn of(fx: &'a TextFx, s: FxState, age: f32, repeat: bool, res: &HudResources<'a>) -> Self {
        Self {
            font: match fx.font {
                textfx::FxFont::Numbers => res.numbers,
                textfx::FxFont::Messages => res.messages,
            },
            center: s.position,
            width: fx.box_width,
            scale: s.scale,
            stretch: s.stretch,
            color: s.color,
            shadow: Color([fx.shadow[0], fx.shadow[1], fx.shadow[2], 1.0]),
            background: (fx.background[3] > 0.0).then_some(fx.background),
            letters: (!fx.letters.is_empty()).then_some((fx, age, repeat)),
        }
    }
}

/// `bar` in the status colour of a `share` (0 to 1) of health: its holder and first fill, their opacity kept.
fn status_bar(bar: &BarCfg, palette: StatusPalette, share: f32) -> BarCfg {
    let [r, g, b] = if share > 0.5 {
        palette.good
    } else if share > 0.25 {
        palette.caution
    } else {
        palette.danger
    };
    BarCfg {
        holder: [r, g, b, bar.holder[3]],
        phase1: [r, g, b, bar.phase1[3]],
        ..*bar
    }
}

/// [`AIR_GRADIENT`] at `left`, in the palette's colours when there is one.
fn air_color(palette: Option<StatusPalette>, left: f32) -> [f32; 4] {
    let original = gradient(&AIR_GRADIENT, left);
    let Some(p) = palette else {
        return original;
    };
    let [low, middle, full] = AIR_GRADIENT.map(|(at, _)| at);
    let (from, to, t) = if left <= middle {
        (p.danger, p.caution, (left - low) / (middle - low))
    } else {
        (p.caution, p.good, (left - middle) / (full - middle))
    };
    let t = t.clamp(0.0, 1.0);
    let mix = |i: usize| from[i] + (to[i] - from[i]) * t;
    [mix(0), mix(1), mix(2), original[3]]
}

/// A bar of `cfg` at `pos`, its two fills `first` and `second` (0 to 1), as `CSimpleHudElement::RenderBar` draws it:
/// the fills and their tips first, then the frame over them. Each part has its picture's size times [`BAR_STRETCH`]
/// and is centred on the bar's middle line; the fills, the frame's strip and the highlight are stretched along it.
#[allow(clippy::too_many_arguments)]
fn draw_bar(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    pos: (f32, f32),
    cfg: &BarCfg,
    first: f32,
    second: f32,
) {
    let size = |image| {
        (res.image_size)(image).map(|(w, h)| (w as f32 * BAR_STRETCH, h as f32 * BAR_STRETCH))
    };
    let (Some((_, lead_height)), Some((cap, _))) =
        (size(HudImage::BarHolderTile), size(HudImage::BarCorner))
    else {
        return;
    };
    let total = cfg.lead + cfg.length;
    // The stretched parts run over the bar less its rounded end.
    let usable = (cfg.length - cap).max(0.0);
    // The bar starts at a canvas position; everything along it is a length, scaled like every other size (T10-042).
    let start = m.point(pos.0 + cfg.rel.0, pos.1 + cfg.rel.1);
    // `lift` raises a part by that share of its own height. A flipped bar counts `at` from its right end leftwards,
    // and its pictures are mirrored.
    let mut part = |image, at: f32, w: f32, lift: f32, color: [f32; 4]| {
        let Some((_, h)) = size(image) else {
            return;
        };
        if w <= 0.0 {
            return;
        }
        let rect = Rect {
            x: start.x + m.len(if cfg.flip { total - at - w } else { at }),
            y: start.y + m.len(lead_height / 2.0 - h * (0.5 + lift)),
            w: m.len(w),
            h: m.len(h),
        };
        let uv = if cfg.flip {
            [1.0, 0.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        out.image_uv(image, rect, uv, Color(color));
    };
    let width = |image| size(image).map_or(0.0, |(w, _)| w);

    if first > 0.0 {
        let fill = usable * first;
        part(HudImage::BarFillTile, cfg.lead, fill, 0.0, cfg.phase1);
        // A tip past a fill still filling, the rounded end once it is full.
        if first < 1.0 {
            let tip = HudImage::BarFillBoxCorner;
            part(tip, cfg.lead + fill, width(tip), 0.0, cfg.phase1);
        } else {
            let tip = HudImage::BarFillCorner;
            part(tip, cfg.lead + usable, cap, 0.0, cfg.phase1);
        }
    }
    if second > 0.0 {
        let fill = (usable * second - BAR_SECOND_SHORT).max(0.0);
        part(HudImage::BarFillTile2, cfg.lead, fill, 0.0, cfg.phase2);
        let tip = HudImage::BarFillCorner2;
        part(
            tip,
            cfg.lead + fill,
            width(tip) - BAR_SECOND_SHORT,
            0.0,
            cfg.phase2,
        );
    }
    let white = WHITE.0;
    part(HudImage::BarTile, cfg.lead, usable, 0.0, white);
    part(HudImage::BarCorner, cfg.lead + usable, cap, 0.0, white);
    part(HudImage::BarHighlight, cfg.lead, usable, 0.5, white);
    part(HudImage::BarHolderTile, 0.0, cfg.lead, 0.0, cfg.holder);
    let holder = HudImage::BarHolder;
    part(holder, cfg.lead, width(holder), 0.0, cfg.holder);
}

/// Seconds after a life was added when the lives icon starts to pulse and its number counts up
/// (`lshep_fStretchingDelay`).
const LIVES_PULSE_DELAY: f32 = 1.5;
/// Seconds the lives icon pulses (`lshep_fStretchingPeriod`).
const LIVES_PULSE_PERIOD: f32 = 0.7;
/// How much bigger the lives icon gets at the top of its pulse (`lshep_fExtraStretch`).
const LIVES_PULSE_EXTRA: f32 = 0.6;
/// Seconds the score text pulses after a life given by score (`pshep_fStretchingPeriod`).
const POINTS_PULSE_PERIOD: f32 = 0.6;
/// How much bigger the score text gets at the top of its pulse (`pshep_fAdditionalStretch`).
const POINTS_PULSE_EXTRA: f32 = 0.6;
/// Past this many seconds since a life was added nothing pulses any more.
const LIFE_PULSE_END: f32 = 10.0;

/// `1 + extra * sin(pi * t / period)` while `t` is inside `(0, period)`, else 1.
fn half_sine_stretch(t: f32, period: f32, extra: f32) -> f32 {
    if t > 0.0 && t < period {
        1.0 + extra * (std::f32::consts::PI * t / period).sin()
    } else {
        1.0
    }
}

/// A counter's text at `at` (window pixels, top of the line).
#[allow(clippy::too_many_arguments)]
fn number_text(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    n: i64,
    at: Vec2,
    align: HAlign,
    scale: f32,
    color: Color,
) {
    let mut buf = [0u8; COUNT_BUF];
    let text = format_count(n, &mut buf);
    let grow = m.text.min(MAX_COUNTER_TEXT);
    if let Some(font) = res.numbers {
        let px = m.font_px(scale, font.line_height(), grow);
        font.draw_line(out, text, at, px, align, color);
    } else {
        out.cmds.push(HudCmd::Text {
            pos: at,
            text: Cow::Owned(text.to_owned()),
            px: m.font_px(NUMBER_FALLBACK_PX, 1, grow),
            color,
            align,
        });
    }
}

/// The most the text size makes a counter bigger: it stands at a fixed place between its icon and its bar.
const MAX_COUNTER_TEXT: f32 = 1.25;
/// The size of a counter in the fallback font, in canvas units (**chosen**).
const NUMBER_FALLBACK_PX: f32 = 20.0;
/// The size of a message in the fallback font, in canvas units (**chosen**).
const MESSAGE_FALLBACK_PX: f32 = 18.0;

/// Wrapped, centred text in a box of `look.width` canvas units centred horizontally at `look.center.0`, its block
/// centred vertically at `look.center.1`, in the look's colour with a one-pixel shadow.
fn paragraph(m: &HudMetrics, out: &mut HudFrame, text: &str, look: &Look<'_>) {
    paragraph_between(m, out, text, look, None);
}

/// [`paragraph`] kept between the heights `between`, window pixels (T10-223): moved up when it would end below the lower one,
/// and in smaller letters when it is taller than the room there is.
fn paragraph_between(
    m: &HudMetrics,
    out: &mut HudFrame,
    text: &str,
    look: &Look<'_>,
    between: Option<(f32, f32)>,
) {
    let a = look.color[3].clamp(0.0, 1.0);
    let [sx, sy] = look.stretch;
    if a <= 0.0 || look.scale <= 0.0 || sx <= 0.0 || sy <= 0.0 {
        return;
    }
    let m = &m.anchored(look.center);
    let mid = m.point(look.center.0, look.center.1);
    let tint = Color([look.color[0], look.color[1], look.color[2], a]);
    let shade = Color([
        look.shadow.0[0],
        look.shadow.0[1],
        look.shadow.0[2],
        a * 0.75,
    ]);
    let Some(font) = look.font else {
        let px = m.font_px(MESSAGE_FALLBACK_PX, 1, m.text);
        out.cmds.push(HudCmd::Text {
            pos: Vec2 {
                x: mid.x,
                y: mid.y - px / 2.0,
            },
            text: Cow::Owned(text.to_owned()),
            px,
            color: tint,
            align: HAlign::Center,
        });
        return;
    };
    let mut px = m.font_px(look.scale, font.line_height(), m.text);
    let (highest, lowest) = between.unwrap_or((f32::NEG_INFINITY, f32::INFINITY));
    for _ in 0..FITTING_STEPS {
        let mut lines = 0usize;
        font.wrap(text, (m.len(look.width) / px).max(1.0) as i32, |_| {
            lines += 1
        });
        if lines as f32 * font.line_height() as f32 * px * sy <= lowest - highest {
            break;
        }
        px *= FITTING_SHRINK;
    }
    let max_texels = (m.len(look.width) / px).max(1.0) as i32;
    // The lines are broken at the configuration's own scale; the effects then stretch the block about its place.
    let glyph = Vec2 {
        x: px * sx,
        y: px * sy,
    };
    let line_px = font.line_height() as f32 * glyph.y;
    let mut lines = 0usize;
    let mut widest = 0i32;
    font.wrap(text, max_texels, |line| {
        lines += 1;
        widest = widest.max(font.width(line));
    });
    let height = lines as f32 * line_px;
    let top = (mid.y - height / 2.0).min(lowest - height);
    if let Some(bg) = look.background {
        // The box behind the text, `CTextInQueue::Render`'s: the text's rectangle, wider by the margin on each side
        // and taller by it at the bottom only, in the file's own colour.
        let side = m.len(BACKGROUND_SIDE);
        let w = widest as f32 * glyph.x + 2.0 * side;
        out.quad(
            Rect {
                x: mid.x - w / 2.0,
                y: top,
                w,
                h: lines as f32 * line_px + m.len(BACKGROUND_BOTTOM),
            },
            Color([bg[0], bg[1], bg[2], bg[3] * a]),
        );
    }
    let mut y = top;
    font.wrap(text, max_texels, |line| {
        let shadow_at = Vec2 {
            x: mid.x + 1.0,
            y: y + 1.0,
        };
        // A letter's place is counted in the whole text, not in the wrapped line, which is a slice of it.
        let skipped = (line.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
        let first = text.get(..skipped).map_or(0, |s| s.chars().count());
        let letter = |i: usize| match look.letters {
            Some((fx, age, repeat)) => {
                let l = fx.letter(first + i, age, repeat);
                LetterState {
                    offset: [m.len(l.offset[0]), m.len(l.offset[1])],
                    ..l
                }
            }
            None => LetterState::PLAIN,
        };
        font.draw_letters(out, line, shadow_at, glyph, HAlign::Center, shade, letter);
        font.draw_letters(
            out,
            line,
            Vec2 { x: mid.x, y },
            glyph,
            HAlign::Center,
            tint,
            letter,
        );
        y += line_px;
    });
}

/// The box behind a conversation line under the player's subtitle choice (T06-012b): none when the player wants none; a
/// solid black one when the player wants it solid (or needs high contrast); otherwise what the line's own effect file
/// gives (the original's three conversation files have a translucent black one), so the default look is the original's.
pub fn conversation_box(own: Option<[f32; 4]>, style: &SubtitleStyle) -> Option<[f32; 4]> {
    if style.background_alpha <= 0.0 {
        None
    } else if style.background_alpha >= 1.0 {
        Some([0.0, 0.0, 0.0, 1.0])
    } else {
        own
    }
}

/// How far from the top and the bottom of the screen a conversation line stays, canvas units (**chosen**).
const CONVERSATION_EDGE: f32 = 8.0;
/// What the letters of a text that is too tall for its room are made smaller by at a time, and how often at most.
const FITTING_SHRINK: f32 = 0.93;
const FITTING_STEPS: usize = 32;

/// How much wider on each side than its text the box behind a line is, canvas units.
const BACKGROUND_SIDE: f32 = 5.0;
/// How much lower than its text the box ends, canvas units.
const BACKGROUND_BOTTOM: f32 = 2.0;
