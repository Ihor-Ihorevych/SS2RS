//! Gamepads on Android (T03-111), the part without Android in it: `gilrs` has no Android half, and `winit` passes on
//! neither sticks nor triggers. Android tells of a pad in the app's one input queue: its buttons are key events, its
//! sticks, triggers and D-pad one motion event that carries every axis. [`AndroidPads`] turns both into the
//! [`PadEvent`]s that [`GamepadTranslator`] knows from `gilrs`, so that the dead zones and the rest are the PC's.
//!
//! The queue itself is read by `android_queue` (Android only). The numbers here are Android's public key codes, input
//! sources and axes (`android.view.KeyEvent`, `InputDevice`, `MotionEvent`).

use std::collections::BTreeMap;

use gilrs::{Axis, Button};
use ss2_platform_api::{GamepadId, InputEvent, KeyCode};

use super::{GamepadTranslator, PadEvent};

/// The bit that tells a gamepad among the sources of an event or a device (`SOURCE_GAMEPAD` without its class).
const GAMEPAD_BIT: u32 = 0x400;

/// The bit that tells a joystick, which is what a pad's sticks are (`SOURCE_JOYSTICK` without its class).
const JOYSTICK_BIT: u32 = 0x0100_0000;

/// Whether a device or an event with these sources is a gamepad's.
pub fn is_pad_source(sources: u32) -> bool {
    sources & (GAMEPAD_BIT | JOYSTICK_BIT) != 0
}

/// A gamepad the system knows of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadDevice {
    /// The number its events carry. A pad that is connected again gets another one.
    pub id: i32,
    /// Its triggers say how far they are pulled. One without says it with two buttons.
    pub analog_triggers: bool,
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
    /// The right stick (`AXIS_Z`, `AXIS_RZ`).
    pub right: (f32, f32),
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
    /// The pads the system listed last, and whether their triggers are analog.
    listed: BTreeMap<i32, bool>,
    /// Where the D-pad of each was in its last motion event.
    hats: BTreeMap<i32, (f32, f32)>,
    /// A pad's button came before the system listed one.
    seen: bool,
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
            seen: false,
        }
    }

    /// Whether there is a pad to listen to.
    pub fn any(&self) -> bool {
        self.seen || !self.listed.is_empty()
    }

    /// A pad's button was pressed though none is listed.
    pub fn saw_one(&mut self) {
        self.seen = true;
    }

    /// The pads the system has now. One that is no longer among them has gone: everything it held is let go. (A pad says
    /// nothing until it is used, so one that is only listed is not announced: some phones list their fingerprint reader.)
    pub fn list(&mut self, now: &[PadDevice]) -> Vec<InputEvent> {
        let now: BTreeMap<i32, bool> = now.iter().map(|p| (p.id, p.analog_triggers)).collect();
        let before = std::mem::replace(&mut self.listed, now);
        self.seen = false;
        let mut out = Vec::new();
        for id in before.keys().filter(|id| !self.listed.contains_key(id)) {
            self.hats.remove(id);
            out.extend(
                self.translator
                    .translate(pad_id(*id), PadEvent::Disconnected),
            );
        }
        out
    }

    /// Releases of everything the pads hold ([`GamepadTranslator::release_all`]).
    pub fn release_all(&mut self) -> Vec<InputEvent> {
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
        let event = match button {
            Button::LeftTrigger2 | Button::RightTrigger2 => {
                // A pad with analog triggers sends these beside them, and earlier than half of the way.
                if self.listed.get(&key.device) == Some(&true) {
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
        let mut events = vec![
            (Axis::LeftStickX, raw.left.0),
            (Axis::LeftStickY, -raw.left.1),
            (Axis::RightStickX, raw.right.0),
            (Axis::RightStickY, -raw.right.1),
        ];
        // A pad whose D-pad and triggers are keys has nothing here: "at rest" would let go of what the keys hold.
        if self.hats.insert(device, raw.hat).unwrap_or_default() != raw.hat {
            events.push((Axis::DPadX, raw.hat.0));
            events.push((Axis::DPadY, -raw.hat.1));
        }
        if self.listed.get(&device) != Some(&false) {
            events.push((Axis::LeftZ, raw.left_trigger.0.max(raw.left_trigger.1)));
            events.push((Axis::RightZ, raw.right_trigger.0.max(raw.right_trigger.1)));
        }
        events
            .into_iter()
            .flat_map(|(axis, value)| {
                self.translator
                    .translate(pad, PadEvent::Axis { axis, value })
            })
            .collect()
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
            right: (-0.25, 0.75),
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
            id: 7,
            analog_triggers: false,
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
}
