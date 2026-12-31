//! Gamepads on Android (T03-111), the part without Android in it: `gilrs` has no Android half, and `winit` passes on
//! neither sticks nor triggers. Android tells of a pad in the app's one input queue: its buttons are key events, its
//! sticks, triggers and D-pad one motion event that carries every axis. [`AndroidPads`] turns both into the
//! [`PadEvent`]s that [`GamepadTranslator`] knows from `gilrs`, so that the dead zones and the rest are the PC's.
//!
//! The queue itself is read by `android_queue` (Android only). The numbers here are Android's public key codes, input
//! sources and axes (`android.view.KeyEvent`, `InputDevice`, `MotionEvent`).

use std::collections::{BTreeMap, BTreeSet};

use gilrs::{Axis, Button};
use ss2_platform_api::{GamepadId, InputEvent, KeyCode};

use super::{GamepadTranslator, PadEvent, PadMake};

/// The bit that tells a gamepad among the sources of an event or a device (`SOURCE_GAMEPAD` without its class).
const GAMEPAD_BIT: u32 = 0x400;

/// The bit that tells a joystick, which is what a pad's sticks are (`SOURCE_JOYSTICK` without its class).
const JOYSTICK_BIT: u32 = 0x0100_0000;

/// Whether a device or an event with these sources is a gamepad's.
pub fn is_pad_source(sources: u32) -> bool {
    sources & (GAMEPAD_BIT | JOYSTICK_BIT) != 0
}

/// `MotionEvent.AXIS_*` numbers a pad's layout is worked out from.
pub const AXIS_Z: i32 = 11;
pub const AXIS_RX: i32 = 12;
pub const AXIS_RY: i32 = 13;
pub const AXIS_RZ: i32 = 14;
/// The triggers under both of their names (`AXIS_LTRIGGER`, `AXIS_RTRIGGER`, `AXIS_GAS`, `AXIS_BRAKE`).
pub const TRIGGER_AXES: [i32; 4] = [17, 18, 22, 23];

/// Which axes a pad's right stick and triggers are on (T03-145). Android has no one answer: a pad with its own key layout
/// (a Bluetooth Xbox Series pad, say) says it one way, one under the generic layout another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadLayout {
    /// The right stick is `AXIS_Z`, `AXIS_RZ`; the triggers are `AXIS_LTRIGGER`, `AXIS_RTRIGGER`, `AXIS_BRAKE`, `AXIS_GAS`.
    /// What a pad is taken for when nothing says otherwise.
    #[default]
    Standard,
    /// The right stick is `AXIS_RX`, `AXIS_RY`; the triggers are `AXIS_Z`, `AXIS_RZ`.
    Generic,
}

impl PadLayout {
    /// Its name for the log.
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard (right stick Z/RZ, triggers LTRIGGER/RTRIGGER/BRAKE/GAS)",
            Self::Generic => "generic (right stick RX/RY, triggers Z/RZ)",
        }
    }
}

/// The layout of a pad that has these axes (`InputDevice.getMotionRange` is not null for them), and whether its triggers
/// are analog. A pad that has `RX` and `RY` and none of the real trigger axes has its right stick there and its triggers
/// on `Z` and `RZ`; all else is as Android's own layouts have it.
pub fn layout_of(axes: &[i32]) -> (PadLayout, bool) {
    let has = |axis: i32| axes.contains(&axis);
    let real_triggers = TRIGGER_AXES.into_iter().any(has);
    if has(AXIS_RX) && has(AXIS_RY) && !real_triggers {
        (PadLayout::Generic, has(AXIS_Z) && has(AXIS_RZ))
    } else {
        (PadLayout::Standard, real_triggers)
    }
}

/// The axes of a pad for the log: `X,Y,Z,RZ,17` (Android's names where there are any, the number where not).
pub fn describe_axes(axes: &[i32]) -> String {
    const NAMES: [(i32, &str); 12] = [
        (0, "X"),
        (1, "Y"),
        (AXIS_Z, "Z"),
        (AXIS_RX, "RX"),
        (AXIS_RY, "RY"),
        (AXIS_RZ, "RZ"),
        (15, "HAT_X"),
        (16, "HAT_Y"),
        (17, "LTRIGGER"),
        (18, "RTRIGGER"),
        (22, "GAS"),
        (23, "BRAKE"),
    ];
    let names: Vec<String> = axes
        .iter()
        .map(|axis| {
            NAMES
                .iter()
                .find(|(number, _)| number == axis)
                .map_or_else(|| axis.to_string(), |(_, name)| (*name).to_owned())
        })
        .collect();
    names.join(",")
}

/// A gamepad the system knows of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadDevice {
    /// The number its events carry. A pad that is connected again gets another one.
    pub id: i32,
    /// Its triggers say how far they are pulled. One without says it with two buttons.
    pub analog_triggers: bool,
    /// Where its right stick and its triggers are.
    pub layout: PadLayout,
    /// Whose names its buttons have.
    pub make: PadMake,
}

/// A key event of the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
    /// The device it came from.
    pub device: i32,
    /// Its input source bits.
    pub source: u32,
    /// Android's key code.
    pub code: u32,
    /// Down or up.
    pub pressed: bool,
    /// Down again because it is held.
    pub repeat: bool,
}

/// The axes of a pad's motion event, as Android gives them: right and **down** are positive, an axis the pad does not
/// have is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawAxes {
    /// The left stick (`AXIS_X`, `AXIS_Y`).
    pub left: (f32, f32),
    /// `AXIS_Z`, `AXIS_RZ`: the right stick of a standard layout, the triggers of a generic one.
    pub z_rz: (f32, f32),
    /// `AXIS_RX`, `AXIS_RY`: the right stick of a generic layout.
    pub rx_ry: (f32, f32),
    /// The D-pad (`AXIS_HAT_X`, `AXIS_HAT_Y`).
    pub hat: (f32, f32),
    /// The left trigger under both of its names (`AXIS_LTRIGGER`, `AXIS_BRAKE`).
    pub left_trigger: (f32, f32),
    /// The right trigger under both of its names (`AXIS_RTRIGGER`, `AXIS_GAS`).
    pub right_trigger: (f32, f32),
}

/// The button of a key code that only a gamepad has (`KEYCODE_BUTTON_*`).
pub fn pad_button(code: u32) -> Option<Button> {
    Some(match code {
        96 => Button::South,
        97 => Button::East,
        98 => Button::C,
        99 => Button::West,
        100 => Button::North,
        101 => Button::Z,
        102 => Button::LeftTrigger,
        103 => Button::RightTrigger,
        104 => Button::LeftTrigger2,
        105 => Button::RightTrigger2,
        106 => Button::LeftThumb,
        107 => Button::RightThumb,
        108 => Button::Start,
        109 => Button::Select,
        110 => Button::Mode,
        _ => return None,
    })
}

/// The button of a key code that other devices have too, when it comes from a gamepad: the D-pad of a pad that sends
/// keys for it, and Back and Menu, which is what some pads call their two small buttons.
fn shared_button(code: u32) -> Option<Button> {
    Some(match code {
        4 => Button::Select,
        19 => Button::DPadUp,
        20 => Button::DPadDown,
        21 => Button::DPadLeft,
        22 => Button::DPadRight,
        82 => Button::Start,
        _ => return None,
    })
}

/// The gamepads of an Android device.
pub struct AndroidPads {
    translator: GamepadTranslator,
    /// The pads the system listed last.
    listed: BTreeMap<i32, PadDevice>,
    /// Where the D-pad of each was in its last motion event.
    hats: BTreeMap<i32, (f32, f32)>,
    /// Whether a generic pad's triggers rest at -1 (an axis that is centred), as its first motion event told: left, right.
    centred: BTreeMap<i32, [Option<bool>; 2]>,
    /// A pad's button came before the system listed one.
    seen: bool,
    /// The pads whose first key event and first motion event are in the log.
    first_key: BTreeSet<i32>,
    first_motion: BTreeSet<i32>,
    /// The pad that spoke last.
    last_device: Option<i32>,
}

/// The number the app knows a device by: never the one its touch stick has (`u32::MAX`), whatever Android's is (a
/// device of the system's own has -1).
fn pad_id(device: i32) -> GamepadId {
    GamepadId(device as u32 & 0x7fff_ffff)
}

impl AndroidPads {
    /// No pads yet.
    pub fn new(translator: GamepadTranslator) -> Self {
        Self {
            translator,
            listed: BTreeMap::new(),
            hats: BTreeMap::new(),
            centred: BTreeMap::new(),
            seen: false,
            first_key: BTreeSet::new(),
            first_motion: BTreeSet::new(),
            last_device: None,
        }
    }

    /// Whether there is a pad to listen to.
    pub fn any(&self) -> bool {
        self.seen || !self.listed.is_empty()
    }

    /// The make of the pad that spoke last (T10-207).
    pub fn make(&self) -> PadMake {
        self.last_device
            .and_then(|device| self.listed.get(&device))
            .map_or(PadMake::default(), |pad| pad.make)
    }

    /// A pad's button was pressed though none is listed.
    pub fn saw_one(&mut self) {
        self.seen = true;
    }

    /// A pad's button that the window library took from the queue before this could read it (T03-145): what it comes to
    /// when it is told here instead, so that neither the press nor what the player holds is lost. The library does not say
    /// which device it was, so this is for the one pad there is: the one listed, or the one that spoke last when none is
    /// listed. With none known nothing is held and nothing is told; with several `None`: which one is not known, and the
    /// caller lets go of everything.
    pub fn missed_key(
        &mut self,
        code: u32,
        pressed: bool,
        repeat: bool,
    ) -> Option<Vec<InputEvent>> {
        self.seen = true;
        let mut known: BTreeSet<i32> = self.listed.keys().copied().collect();
        known.extend(self.last_device);
        let mut known = known.into_iter();
        let Some(device) = known.next() else {
            return Some(Vec::new());
        };
        if known.next().is_some() {
            return None;
        }
        let key = RawKey {
            device,
            source: GAMEPAD_BIT,
            code,
            pressed,
            repeat,
        };
        Some(self.key(key).unwrap_or_default())
    }

    /// The pads the system has now. One that is no longer among them has gone: everything it held is let go. (A pad says
    /// nothing until it is used, so one that is only listed is not announced: some phones list their fingerprint reader.)
    ///
    /// A pad that was seen though the system lists none (T03-145) stays on while the list is empty: it is only the
    /// system that does not know it, and nothing tells when such a pad goes. A list with pads in it covers it, and when
    /// those go the pad is off until another button is seen.
    pub fn list(&mut self, now: &[PadDevice]) -> Vec<InputEvent> {
        let now: BTreeMap<i32, PadDevice> = now.iter().map(|p| (p.id, *p)).collect();
        let before = std::mem::replace(&mut self.listed, now);
        if !self.listed.is_empty() {
            self.seen = false;
        }
        let mut out = Vec::new();
        for id in before.keys().filter(|id| !self.listed.contains_key(id)) {
            self.hats.remove(id);
            self.centred.remove(id);
            self.first_key.remove(id);
            self.first_motion.remove(id);
            if self.last_device == Some(*id) {
                self.last_device = None;
            }
            out.extend(
                self.translator
                    .translate(pad_id(*id), PadEvent::Disconnected),
            );
        }
        out
    }

    /// Releases of everything the pads hold ([`GamepadTranslator::release_all`]).
    pub fn release_all(&mut self) -> Vec<InputEvent> {
        // A D-pad direction still held is news again at the pad's next motion event.
        self.hats.clear();
        self.translator.release_all()
    }

    /// A key event: what it comes to when a gamepad sent it, `None` when it is another device's.
    pub fn key(&mut self, key: RawKey) -> Option<Vec<InputEvent>> {
        let button = pad_button(key.code).or_else(|| {
            (key.source & GAMEPAD_BIT != 0)
                .then(|| shared_button(key.code))
                .flatten()
        })?;
        // The repeats of a held button are no presses: one that was let go of for the player stays so.
        if key.repeat {
            return Some(Vec::new());
        }
        self.last_device = Some(key.device);
        if self.first_key.insert(key.device) {
            tracing::info!(
                "gamepad {}: first key event: key code {}, source {:#x}, {}",
                key.device,
                key.code,
                key.source,
                if key.pressed { "down" } else { "up" }
            );
        }
        let event = match button {
            Button::LeftTrigger2 | Button::RightTrigger2 => {
                // A pad with analog triggers sends these beside them, and earlier than half of the way.
                if self
                    .listed
                    .get(&key.device)
                    .is_some_and(|p| p.analog_triggers)
                {
                    return Some(Vec::new());
                }
                let value = if key.pressed { 1.0 } else { 0.0 };
                PadEvent::ButtonValue { button, value }
            }
            _ => PadEvent::Button {
                button,
                pressed: key.pressed,
            },
        };
        Some(self.translator.translate(pad_id(key.device), event))
    }

    /// A motion event of a pad's sticks: every axis there is.
    pub fn axes(&mut self, device: i32, raw: &RawAxes) -> Vec<InputEvent> {
        let pad = pad_id(device);
        self.last_device = Some(device);
        let listed = self.listed.get(&device).copied();
        let layout = listed.map_or(PadLayout::Standard, |pad| pad.layout);
        if self.first_motion.insert(device) {
            tracing::info!(
                "gamepad {device}: first motion event, layout {}: {raw:?}",
                layout.name()
            );
        }
        let right = match layout {
            PadLayout::Standard => raw.z_rz,
            PadLayout::Generic => raw.rx_ry,
        };
        let mut events = vec![
            (Axis::LeftStickX, raw.left.0),
            (Axis::LeftStickY, -raw.left.1),
            (Axis::RightStickX, right.0),
            (Axis::RightStickY, -right.1),
        ];
        // A pad whose D-pad and triggers are keys has nothing here: "at rest" would let go of what the keys hold.
        if self.hats.insert(device, raw.hat).unwrap_or_default() != raw.hat {
            events.push((Axis::DPadX, raw.hat.0));
            events.push((Axis::DPadY, -raw.hat.1));
        }
        if listed.is_none_or(|pad| pad.analog_triggers) {
            let (left, right) = match layout {
                PadLayout::Standard => (
                    raw.left_trigger.0.max(raw.left_trigger.1),
                    raw.right_trigger.0.max(raw.right_trigger.1),
                ),
                PadLayout::Generic => (
                    self.generic_trigger(device, 0, raw.z_rz.0),
                    self.generic_trigger(device, 1, raw.z_rz.1),
                ),
            };
            events.push((Axis::LeftZ, left));
            events.push((Axis::RightZ, right));
        }
        events
            .into_iter()
            .flat_map(|(axis, value)| {
                self.translator
                    .translate(pad, PadEvent::Axis { axis, value })
            })
            .collect()
    }

    /// A trigger that is on `AXIS_Z` or `AXIS_RZ`, as 0 to 1. Android reads those as centred axes: one whose pad rests
    /// at its lowest value says -1 at rest and 1 pulled right through. Which kind this is, the first thing it says tells
    /// (at rest, so near -1); a pad that rests at 0 says 0. (A trigger that was pulled at the first event is taken for
    /// the second kind, where it only reads from half way: the harmless mistake.)
    fn generic_trigger(&mut self, device: i32, side: usize, value: f32) -> f32 {
        let slot = &mut self.centred.entry(device).or_default()[side];
        if *slot.get_or_insert(value <= -0.9) {
            ((value + 1.0) / 2.0).clamp(0.0, 1.0)
        } else {
            value
        }
    }
}

/// The key of the contract for one of Android's key codes: what an attached keyboard sends while the queue is read here
/// and not by `winit`. Android's Back is not among them (it is Escape, see `input::back_button_event`).
pub fn keyboard_key(code: u32) -> Option<KeyCode> {
    const LETTERS: [KeyCode; 26] = [
        KeyCode::A,
        KeyCode::B,
        KeyCode::C,
        KeyCode::D,
        KeyCode::E,
        KeyCode::F,
        KeyCode::G,
        KeyCode::H,
        KeyCode::I,
        KeyCode::J,
        KeyCode::K,
        KeyCode::L,
        KeyCode::M,
        KeyCode::N,
        KeyCode::O,
        KeyCode::P,
        KeyCode::Q,
        KeyCode::R,
        KeyCode::S,
        KeyCode::T,
        KeyCode::U,
        KeyCode::V,
        KeyCode::W,
        KeyCode::X,
        KeyCode::Y,
        KeyCode::Z,
    ];
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    const F_KEYS: [KeyCode; 12] = [
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
    ];
    const NUMPAD: [KeyCode; 10] = [
        KeyCode::Numpad0,
        KeyCode::Numpad1,
        KeyCode::Numpad2,
        KeyCode::Numpad3,
        KeyCode::Numpad4,
        KeyCode::Numpad5,
        KeyCode::Numpad6,
        KeyCode::Numpad7,
        KeyCode::Numpad8,
        KeyCode::Numpad9,
    ];
    let of = |keys: &[KeyCode], first: u32| keys.get((code - first) as usize).copied();
    match code {
        7..=16 => of(&DIGITS, 7),
        29..=54 => of(&LETTERS, 29),
        131..=142 => of(&F_KEYS, 131),
        144..=153 => of(&NUMPAD, 144),
        _ => Some(match code {
            19 => KeyCode::ArrowUp,
            20 => KeyCode::ArrowDown,
            21 => KeyCode::ArrowLeft,
            22 => KeyCode::ArrowRight,
            55 => KeyCode::Comma,
            56 => KeyCode::Period,
            57 => KeyCode::AltLeft,
            58 => KeyCode::AltRight,
            59 => KeyCode::ShiftLeft,
            60 => KeyCode::ShiftRight,
            61 => KeyCode::Tab,
            62 => KeyCode::Space,
            66 => KeyCode::Enter,
            67 => KeyCode::Backspace,
            68 => KeyCode::Backquote,
            69 => KeyCode::Minus,
            // Plus and equals are one key on most keyboards.
            70 | 81 => KeyCode::Equal,
            71 => KeyCode::BracketLeft,
            72 => KeyCode::BracketRight,
            73 => KeyCode::Backslash,
            74 => KeyCode::Semicolon,
            75 => KeyCode::Quote,
            76 => KeyCode::Slash,
            92 => KeyCode::PageUp,
            93 => KeyCode::PageDown,
            111 => KeyCode::Escape,
            112 => KeyCode::Delete,
            113 => KeyCode::ControlLeft,
            114 => KeyCode::ControlRight,
            115 => KeyCode::CapsLock,
            116 => KeyCode::ScrollLock,
            121 => KeyCode::Pause,
            122 => KeyCode::Home,
            123 => KeyCode::End,
            124 => KeyCode::Insert,
            143 => KeyCode::NumLock,
            154 => KeyCode::NumpadDivide,
            155 => KeyCode::NumpadMultiply,
            156 => KeyCode::NumpadSubtract,
            157 => KeyCode::NumpadAdd,
            158 => KeyCode::NumpadDecimal,
            160 => KeyCode::NumpadEnter,
            _ => return None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use ss2_platform_api::{GamepadAxis, GamepadButton};

    use super::*;
    use crate::gamepad::GamepadConfig;

    /// The sources of an Xbox pad's keys, of a keyboard's, and of the Back gesture's.
    const PAD: u32 = 0x701;
    const KEYBOARD: u32 = 0x101;

    const XBOX: PadDevice = PadDevice {
        id: 7,
        analog_triggers: true,
        layout: PadLayout::Standard,
        make: PadMake::Xbox,
    };

    /// A pad under Android's generic layout: its right stick on `RX`/`RY`, its triggers on `Z`/`RZ`.
    const GENERIC: PadDevice = PadDevice {
        id: 7,
        analog_triggers: true,
        layout: PadLayout::Generic,
        make: PadMake::Xbox,
    };

    fn pads(listed: &[PadDevice]) -> AndroidPads {
        let mut pads = AndroidPads::new(GamepadTranslator::new(GamepadConfig {
            stick_dead_zone: 0.0,
            trigger_dead_zone: 0.0,
        }));
        assert!(pads.list(listed).is_empty());
        pads
    }

    fn key(code: u32, source: u32, pressed: bool) -> RawKey {
        RawKey {
            device: 7,
            source,
            code,
            pressed,
            repeat: false,
        }
    }

    /// What was pressed (or let go) in `events`.
    fn buttons(events: &[InputEvent]) -> Vec<(GamepadButton, bool)> {
        events
            .iter()
            .filter_map(|e| match e {
                InputEvent::GamepadButton {
                    button, pressed, ..
                } => Some((*button, *pressed)),
                _ => None,
            })
            .collect()
    }

    fn axes(events: &[InputEvent]) -> Vec<(GamepadAxis, f32)> {
        events
            .iter()
            .filter_map(|e| match e {
                InputEvent::GamepadAxis { axis, value, .. } => Some((*axis, *value)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_button_of_an_xbox_pad_is_the_standard_layouts() {
        let expect = [
            (96, GamepadButton::South),
            (97, GamepadButton::East),
            (99, GamepadButton::West),
            (100, GamepadButton::North),
            (102, GamepadButton::LeftBumper),
            (103, GamepadButton::RightBumper),
            (106, GamepadButton::LeftStick),
            (107, GamepadButton::RightStick),
            (108, GamepadButton::Start),
            (109, GamepadButton::Select),
            (110, GamepadButton::Guide),
            (4, GamepadButton::Select),
            (82, GamepadButton::Start),
            (19, GamepadButton::DPadUp),
            (20, GamepadButton::DPadDown),
            (21, GamepadButton::DPadLeft),
            (22, GamepadButton::DPadRight),
        ];
        for (code, button) in expect {
            let mut pads = pads(&[XBOX]);
            let down = pads.key(key(code, PAD, true)).unwrap();
            assert_eq!(down[0], InputEvent::GamepadConnected(GamepadId(7)));
            assert_eq!(buttons(&down), [(button, true)], "{code}");
            let held = RawKey {
                repeat: true,
                ..key(code, PAD, true)
            };
            assert_eq!(pads.key(held), Some(vec![]), "{code} held");
            let up = pads.key(key(code, PAD, false)).unwrap();
            assert_eq!(buttons(&up), [(button, false)], "{code}");
        }
    }

    #[test]
    fn a_keyboards_arrows_and_the_back_gesture_are_not_a_pads() {
        let mut pads = pads(&[XBOX]);
        for code in [4, 19, 20, 21, 22, 82, 29, 66] {
            assert_eq!(pads.key(key(code, KEYBOARD, true)), None, "{code}");
        }
        // Letters are never a pad's, whatever else the device is.
        assert_eq!(pads.key(key(29, PAD, true)), None);
        // What only a pad has is one's, whatever the device says it is.
        assert!(pads.key(key(96, KEYBOARD, true)).is_some());
    }

    #[test]
    fn the_sticks_point_up_when_pushed_up() {
        let mut pads = pads(&[XBOX]);
        let raw = RawAxes {
            left: (0.5, -1.0),
            z_rz: (-0.25, 0.75),
            ..RawAxes::default()
        };
        assert_eq!(
            axes(&pads.axes(7, &raw)),
            [
                (GamepadAxis::LeftStickX, 0.5),
                (GamepadAxis::LeftStickY, 1.0),
                (GamepadAxis::RightStickX, -0.25),
                (GamepadAxis::RightStickY, -0.75),
            ]
        );
        // The same again is no news, and the middle is told.
        assert!(pads.axes(7, &raw).is_empty());
        let middle = axes(&pads.axes(7, &RawAxes::default()));
        assert_eq!(middle.len(), 4);
        assert!(middle.iter().all(|(_, value)| *value == 0.0));
    }

    #[test]
    fn a_trigger_is_read_under_either_of_its_names() {
        for raw in [(0.5, 0.0), (0.0, 0.5), (0.5, 0.5)] {
            let mut pads = pads(&[XBOX]);
            let pulled = RawAxes {
                left_trigger: raw,
                ..RawAxes::default()
            };
            assert_eq!(
                axes(&pads.axes(7, &pulled)),
                [(GamepadAxis::LeftTrigger, 0.5)]
            );
            let pulled = RawAxes {
                right_trigger: raw,
                ..RawAxes::default()
            };
            assert_eq!(
                axes(&pads.axes(7, &pulled)),
                [
                    (GamepadAxis::LeftTrigger, 0.0),
                    (GamepadAxis::RightTrigger, 0.5)
                ]
            );
        }
    }

    #[test]
    fn a_trigger_with_an_axis_is_not_also_a_button() {
        // Half way, not yet a shot; the key that comes with it must not make it a whole pull.
        let mut analog = pads(&[XBOX]);
        assert_eq!(analog.key(key(105, PAD, true)), Some(vec![]));
        // A pad that has no axis for them fires with the key, and moving a stick does not let go of it.
        let mut digital = pads(&[PadDevice {
            analog_triggers: false,
            ..XBOX
        }]);
        let down = digital.key(key(105, PAD, true)).unwrap();
        assert_eq!(axes(&down), [(GamepadAxis::RightTrigger, 1.0)]);
        let raw = RawAxes {
            left: (1.0, 0.0),
            ..RawAxes::default()
        };
        assert_eq!(
            axes(&digital.axes(7, &raw)),
            [(GamepadAxis::LeftStickX, 1.0)]
        );
        let up = digital.key(key(105, PAD, false)).unwrap();
        assert_eq!(axes(&up), [(GamepadAxis::RightTrigger, 0.0)]);
    }

    #[test]
    fn the_d_pad_works_as_an_axis_and_as_keys() {
        let mut pads = pads(&[XBOX]);
        let hat = |x, y| RawAxes {
            hat: (x, y),
            ..RawAxes::default()
        };
        assert_eq!(
            buttons(&pads.axes(7, &hat(0.0, -1.0))),
            [(GamepadButton::DPadUp, true)]
        );
        assert_eq!(
            buttons(&pads.axes(7, &hat(1.0, 0.0))),
            [
                (GamepadButton::DPadRight, true),
                (GamepadButton::DPadUp, false)
            ]
        );
        assert_eq!(
            buttons(&pads.axes(7, &hat(0.0, 0.0))),
            [(GamepadButton::DPadRight, false)]
        );
        // As keys: a stick that moves meanwhile does not let go of it.
        pads.key(key(21, PAD, true));
        let raw = RawAxes {
            left: (0.0, 1.0),
            ..RawAxes::default()
        };
        assert!(buttons(&pads.axes(7, &raw)).is_empty());
        assert_eq!(
            buttons(&pads.key(key(21, PAD, false)).unwrap()),
            [(GamepadButton::DPadLeft, false)]
        );
    }

    #[test]
    fn a_pad_that_goes_lets_go_of_everything_and_one_never_used_says_nothing() {
        let other = PadDevice {
            id: 3,
            analog_triggers: false,
            ..XBOX
        };
        let mut pads = pads(&[XBOX, other]);
        assert!(pads.any());
        pads.key(key(96, PAD, true));
        pads.axes(
            7,
            &RawAxes {
                left: (1.0, 0.0),
                ..RawAxes::default()
            },
        );
        assert!(pads.list(&[XBOX, other]).is_empty());
        let pad = GamepadId(7);
        assert_eq!(
            pads.list(&[]),
            [
                InputEvent::GamepadButton {
                    pad,
                    button: GamepadButton::South,
                    pressed: false,
                },
                InputEvent::GamepadAxis {
                    pad,
                    axis: GamepadAxis::LeftStickX,
                    value: 0.0,
                },
                InputEvent::GamepadDisconnected(pad),
            ]
        );
        assert!(!pads.any());
    }

    #[test]
    fn a_pad_the_system_does_not_list_works_and_does_not_come_and_go() {
        let mut pads = pads(&[]);
        assert!(!pads.any());
        pads.saw_one();
        assert!(pads.any());
        let own = RawKey {
            device: -1,
            ..key(96, PAD, true)
        };
        let down = pads.key(own).unwrap();
        assert_eq!(buttons(&down), [(GamepadButton::South, true)]);
        // Not the number the touch controls' stick has.
        assert!(!down.contains(&InputEvent::GamepadConnected(GamepadId(u32::MAX))));
        assert!(pads.list(&[XBOX]).is_empty());
        assert!(pads.list(&[]).is_empty());
    }

    #[test]
    fn a_pad_seen_but_not_listed_stays_on_when_the_system_lists_none() {
        // The real flow (T03-145): the window library gets the button, the reader is told, and its next look asks the
        // system, which still lists nothing. The pad must not go off then, or every button after is the library's.
        let mut pads = pads(&[]);
        pads.saw_one();
        assert!(pads.list(&[]).is_empty());
        assert!(pads.any(), "an empty list switched a pad that was seen off");
        assert!(pads.list(&[]).is_empty());
        assert!(pads.any());
        // A list with pads covers it; when those go, so does the pad.
        assert!(pads.list(&[XBOX]).is_empty());
        assert!(pads.any());
        pads.list(&[]);
        assert!(!pads.any());
        // And a button the library takes brings it back.
        pads.saw_one();
        assert!(pads.any());
    }

    #[test]
    fn a_d_pad_still_held_after_a_release_is_pressed_again() {
        let mut pads = pads(&[XBOX]);
        let up = RawAxes {
            hat: (0.0, -1.0),
            ..RawAxes::default()
        };
        assert_eq!(buttons(&pads.axes(7, &up)), [(GamepadButton::DPadUp, true)]);
        assert_eq!(
            buttons(&pads.release_all()),
            [(GamepadButton::DPadUp, false)]
        );
        // The thumb never left it: the next motion event of the pad still says up.
        assert_eq!(buttons(&pads.axes(7, &up)), [(GamepadButton::DPadUp, true)]);
    }

    #[test]
    fn a_generic_pads_right_stick_is_rx_ry_and_z_rz_are_its_triggers() {
        let mut pads = pads(&[GENERIC]);
        let raw = RawAxes {
            rx_ry: (0.5, -0.75),
            z_rz: (0.25, 1.0),
            ..RawAxes::default()
        };
        assert_eq!(
            axes(&pads.axes(7, &raw)),
            [
                (GamepadAxis::RightStickX, 0.5),
                (GamepadAxis::RightStickY, 0.75),
                (GamepadAxis::LeftTrigger, 0.25),
                (GamepadAxis::RightTrigger, 1.0),
            ]
        );
        // The standard layout reads the same event the other way: Z/RZ is the stick, RX/RY nothing.
        let mut standard = self::pads(&[XBOX]);
        assert_eq!(
            axes(&standard.axes(7, &raw)),
            [
                (GamepadAxis::RightStickX, 0.25),
                (GamepadAxis::RightStickY, -1.0)
            ]
        );
    }

    #[test]
    fn a_generic_pads_triggers_may_rest_at_minus_one() {
        let mut pads = pads(&[GENERIC]);
        let at = |left, right| RawAxes {
            z_rz: (left, right),
            ..RawAxes::default()
        };
        // At rest nothing is pulled (and nothing is told: the translator has them at 0).
        assert!(axes(&pads.axes(7, &at(-1.0, -1.0))).is_empty());
        assert_eq!(
            axes(&pads.axes(7, &at(0.0, -1.0))),
            [(GamepadAxis::LeftTrigger, 0.5)]
        );
        assert_eq!(
            axes(&pads.axes(7, &at(1.0, 1.0))),
            [
                (GamepadAxis::LeftTrigger, 1.0),
                (GamepadAxis::RightTrigger, 1.0)
            ]
        );
        assert_eq!(
            axes(&pads.axes(7, &at(-1.0, -1.0))),
            [
                (GamepadAxis::LeftTrigger, 0.0),
                (GamepadAxis::RightTrigger, 0.0)
            ]
        );
    }

    #[test]
    fn the_layout_is_worked_out_from_the_axes_a_pad_has() {
        // X Y Z RZ, hat, LTRIGGER RTRIGGER: the Bluetooth Xbox Series pad, as the emulator's made-up one has it.
        let bluetooth_xbox = [0, 1, 11, 14, 15, 16, 17, 18];
        assert_eq!(layout_of(&bluetooth_xbox), (PadLayout::Standard, true));
        // The same with BRAKE and GAS for the triggers.
        assert_eq!(
            layout_of(&[0, 1, 11, 14, 15, 16, 22, 23]),
            (PadLayout::Standard, true)
        );
        // X Y Z RX RY RZ, hat: the generic layout.
        assert_eq!(
            layout_of(&[0, 1, 11, 12, 13, 14, 15, 16]),
            (PadLayout::Generic, true)
        );
        // RX and RY and no Z, RZ: a right stick and digital triggers.
        assert_eq!(
            layout_of(&[0, 1, 12, 13, 15, 16]),
            (PadLayout::Generic, false)
        );
        // RX and RY beside the real trigger axes: Android's own layout, as before.
        assert_eq!(
            layout_of(&[0, 1, 11, 12, 13, 14, 17, 18]),
            (PadLayout::Standard, true)
        );
        // Nothing to go by: as before.
        assert_eq!(layout_of(&[0, 1]), (PadLayout::Standard, false));
        assert_eq!(layout_of(&[0, 1, 11, 14]), (PadLayout::Standard, false));
        assert_eq!(
            describe_axes(&[0, 1, 11, 14, 17, 40]),
            "X,Y,Z,RZ,LTRIGGER,40"
        );
    }

    #[test]
    fn a_button_the_library_took_is_told_here() {
        // One pad, listed: the press and the release come through, and what was held stays held.
        let mut pads = pads(&[XBOX]);
        pads.axes(
            7,
            &RawAxes {
                left: (1.0, 0.0),
                ..RawAxes::default()
            },
        );
        let down = pads.missed_key(96, true, false).unwrap();
        assert_eq!(buttons(&down), [(GamepadButton::South, true)]);
        assert!(axes(&down).is_empty(), "the stick was let go of");
        assert_eq!(
            buttons(&pads.missed_key(96, false, false).unwrap()),
            [(GamepadButton::South, false)]
        );
        assert!(pads.missed_key(96, true, true).unwrap().is_empty());
        // The stick still counts as held: moving it a little is a change from 1, not from 0.
        let raw = RawAxes {
            left: (0.5, 0.0),
            ..RawAxes::default()
        };
        assert_eq!(axes(&pads.axes(7, &raw)), [(GamepadAxis::LeftStickX, 0.5)]);
    }

    #[test]
    fn a_missed_button_of_a_pad_nobody_listed_goes_to_the_one_that_spoke() {
        let mut pads = pads(&[]);
        // Nobody known yet: nothing is held, so nothing is told, but the pad is on.
        assert_eq!(pads.missed_key(96, true, false), Some(vec![]));
        assert!(pads.any());
        pads.key(key(97, PAD, true)).unwrap();
        let down = pads.missed_key(96, true, false).unwrap();
        assert_eq!(buttons(&down), [(GamepadButton::South, true)]);
        // And it is still on after the system has said it lists none.
        assert!(pads.list(&[]).is_empty());
        assert!(pads.any());
    }

    #[test]
    fn a_missed_button_with_two_pads_is_not_guessed() {
        let other = PadDevice { id: 3, ..XBOX };
        let mut pads = pads(&[XBOX, other]);
        assert_eq!(pads.missed_key(96, true, false), None);
        // A pad listed and another that spoke: also two.
        let mut pads = self::pads(&[XBOX]);
        pads.key(RawKey {
            device: 3,
            ..key(96, PAD, true)
        });
        assert_eq!(pads.missed_key(96, false, false), None);
    }

    #[test]
    fn sources_with_a_pad_in_them_are_pads() {
        for pad in [0x401, 0x501, 0x701, 0x0100_0010, 0x0100_0511] {
            assert!(is_pad_source(pad), "{pad:#x}");
        }
        // Keyboard, D-pad, touch screen, mouse, stylus, touch pad, HDMI, sensor, rotary encoder.
        for other in [
            0x101, 0x201, 0x1002, 0x2002, 0x4002, 0x10_0008, 0x200_0001, 0x400_0000, 0x40_0000,
        ] {
            assert!(!is_pad_source(other), "{other:#x}");
        }
    }

    #[test]
    fn an_attached_keyboard_has_its_keys() {
        for (code, want) in [
            (7, KeyCode::Digit0),
            (16, KeyCode::Digit9),
            (29, KeyCode::A),
            (51, KeyCode::W),
            (54, KeyCode::Z),
            (62, KeyCode::Space),
            (66, KeyCode::Enter),
            (67, KeyCode::Backspace),
            (111, KeyCode::Escape),
            (131, KeyCode::F1),
            (142, KeyCode::F12),
            (144, KeyCode::Numpad0),
            (153, KeyCode::Numpad9),
        ] {
            assert_eq!(keyboard_key(code), Some(want), "{code}");
        }
        let all: Vec<KeyCode> = (0..400).filter_map(keyboard_key).collect();
        let distinct: std::collections::BTreeSet<KeyCode> = all.iter().copied().collect();
        assert_eq!(
            all.len(),
            distinct.len() + 1,
            "only plus and equals share one"
        );
        // Neither Back nor the volume keys nor a pad's buttons are a keyboard's.
        for code in [0, 4, 24, 25, 96, 110, 164] {
            assert_eq!(keyboard_key(code), None, "{code}");
        }
    }

    /// T10-207: the names follow the pad that was used last, not one that is only listed.
    #[test]
    fn the_make_is_that_of_the_pad_used_last() {
        let other = PadDevice {
            id: 3,
            make: PadMake::PlayStation,
            ..XBOX
        };
        let mut pads = pads(&[XBOX, other]);
        assert_eq!(pads.make(), PadMake::Xbox);
        pads.axes(3, &RawAxes::default());
        assert_eq!(pads.make(), PadMake::PlayStation);
        pads.key(key(96, PAD, true));
        assert_eq!(pads.make(), PadMake::Xbox);
    }
}
