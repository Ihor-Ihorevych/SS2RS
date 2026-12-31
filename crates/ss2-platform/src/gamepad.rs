//! Gamepads for the platform contract (roadmap T03-003): `gilrs` events become the
//! [`ss2_platform_api::InputEvent`]s of `ss2-platform-api`, in the standard layout, with dead zones.
//!
//! The translation is pure and tested without a pad: [`GamepadTranslator`] takes a [`PadEvent`]
//! (what `gilrs` said, reduced to values that can be built anywhere) and returns the events the app
//! should see. [`GamepadSource`] is the thin shell around a real `gilrs` instance (the mapping
//! database of `gilrs`, which knows hundreds of pads, plus any mappings the player adds) and force
//! feedback. What the contract promises (`ss2-platform-api`):
//!
//! - buttons are the **standard layout** (`South` is `A` on Xbox, `Cross` on PlayStation);
//! - sticks run `-1..=1` with **up and right positive**, triggers `0..=1`;
//! - values are **dead-zone filtered**: a stick at rest reads exactly 0, and the usable range is
//!   stretched to the full `-1..=1` so a small dead zone costs no top speed;
//! - a pad that disconnects **releases** everything it held.
//!
//! Android's pads do not come from `gilrs`: see `android_pads`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

/// The original's stick dead zone at the profile slider's default position of 50: 15000 out of the 32767 a thumb stick reports.
pub const ORIGINAL_STICK_DEAD_ZONE: f32 = 15000.0 / 32767.0;

/// What a thumb stick reports at full deflection in the original (the scale of its dead zone numbers).
const STICK_FULL_SCALE: f32 = 32767.0;
/// The original's dead zone at the bottom of the profile slider (0), and what each of the slider's 100 steps adds: the slider reaches 25000 at 100.
const SLIDER_DEAD_ZONE_BASE: f32 = 5000.0;
const SLIDER_DEAD_ZONE_SPAN: f32 = 20000.0;

/// The stick dead zone (a fraction of full deflection) of the profile's dead zone slider, given as the fraction `0.0..=1.0` of its 0 to 100 (the slider's
/// default, 50, is `0.5`). The original maps the slider linearly onto 5000 to 25000 of 32767 and rounds to a whole number. A value outside `0..=1` or not
/// a number is limited (NaN reads as the default).
pub fn stick_dead_zone_of_slider(slider: f32) -> f32 {
    let slider = if slider.is_nan() { 0.5 } else { slider };
    let raw = (slider * SLIDER_DEAD_ZONE_SPAN + SLIDER_DEAD_ZONE_BASE).round();
    raw.clamp(SLIDER_DEAD_ZONE_BASE, 25000.0) / STICK_FULL_SCALE
}

/// The stick dead zone as a number several parts of the program can share: the options screen sets it, the translator in the window loop reads it, with no
/// message between them. Cloning gives another handle to the same value.
#[derive(Clone, Debug)]
pub struct StickDeadZone(Arc<AtomicU32>);

impl StickDeadZone {
    /// A new, unshared value.
    pub fn new(dead_zone: f32) -> Self {
        Self(Arc::new(AtomicU32::new(dead_zone.to_bits())))
    }

    /// The dead zone now, a fraction of full deflection.
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    /// Change the dead zone for everyone holding this value.
    pub fn set(&self, dead_zone: f32) {
        self.0.store(dead_zone.to_bits(), Ordering::Relaxed);
    }
}

/// The program-wide stick dead zone that [`GamepadSource`] (the pad reader of the window loop) follows; starts at [`ORIGINAL_STICK_DEAD_ZONE`].
pub fn shared_stick_dead_zone() -> &'static StickDeadZone {
    static SHARED: OnceLock<StickDeadZone> = OnceLock::new();
    SHARED.get_or_init(|| StickDeadZone::new(ORIGINAL_STICK_DEAD_ZONE))
}

/// Whose names a pad's buttons have (T10-207). The buttons themselves are the standard layout's on every pad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadMake {
    /// A, B, X and Y: an Xbox pad, and any that is not known.
    #[default]
    Xbox,
    /// Cross, circle, square and triangle.
    PlayStation,
}

impl PadMake {
    /// The make of the pad that the system calls `name` and whose USB vendor is `vendor`.
    pub fn of(vendor: Option<u16>, name: &str) -> Self {
        /// Sony's.
        const SONY: u16 = 0x054c;
        /// What the names of other makers' pads for a PlayStation have in them.
        const NAMES: [&str; 6] = ["playstation", "dualshock", "dualsense", "ps3", "ps4", "ps5"];
        let name = name.to_lowercase();
        if vendor == Some(SONY) || NAMES.iter().any(|theirs| name.contains(theirs)) {
            Self::PlayStation
        } else {
            Self::Xbox
        }
    }
}

/// Whether the pad that was used last is a PlayStation's.
static PLAYSTATION: AtomicBool = AtomicBool::new(false);

/// The make of the pad that the player used last, of those [`GamepadSource`] (or Android's reader) reads.
pub fn last_pad_make() -> PadMake {
    if PLAYSTATION.load(Ordering::Relaxed) {
        PadMake::PlayStation
    } else {
        PadMake::Xbox
    }
}

/// A pad of this make was used.
#[cfg(feature = "gamepad")]
fn used(make: PadMake) {
    PLAYSTATION.store(make == PadMake::PlayStation, Ordering::Relaxed);
}

/// How the raw values are filtered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GamepadConfig {
    /// The dead zone of each stick axis, as a fraction of full deflection (limited to `0.0..=0.95`).
    pub stick_dead_zone: f32,
    /// The dead zone of each analog trigger (limited to `0.0..=0.95`).
    pub trigger_dead_zone: f32,
}

impl Default for GamepadConfig {
    /// The original's stick dead zone (15000 of 32767, the profile's default slider position) and a trigger dead zone of 0.05.
    fn default() -> Self {
        Self {
            stick_dead_zone: ORIGINAL_STICK_DEAD_ZONE,
            trigger_dead_zone: 0.05,
        }
    }
}

// The pads themselves need `gilrs` (libudev on Linux): the `gamepad` feature. A build without it (the dedicated server's) has no pads.
#[cfg(feature = "gamepad")]
mod pads;
#[cfg(feature = "gamepad")]
pub use pads::*;
// Android's own way to a pad (T03-111); `gilrs` has none there.
#[cfg(feature = "gamepad")]
pub mod android_pads;
#[cfg(all(target_os = "android", feature = "gamepad"))]
mod android_queue;
#[cfg(all(target_os = "android", feature = "gamepad"))]
pub use android_queue::AndroidInput;

/// The pad reader of a build without the `gamepad` feature: it never starts, so there are no pads.
#[cfg(not(feature = "gamepad"))]
pub struct GamepadSource;

#[cfg(not(feature = "gamepad"))]
impl GamepadSource {
    /// Always an error: this build has no gamepad support.
    pub fn new(_config: GamepadConfig, _mappings: Option<&str>) -> Result<Self, String> {
        Err("this build has no gamepad support".to_owned())
    }

    /// Nothing to read.
    pub fn poll(&mut self, _out: &mut Vec<ss2_platform_api::InputEvent>) {}

    /// Nothing to read.
    pub fn poll_unfocused(&mut self, _out: &mut Vec<ss2_platform_api::InputEvent>) {}

    /// Nothing is held.
    pub fn release_all(&mut self, _out: &mut Vec<ss2_platform_api::InputEvent>) {}
}
