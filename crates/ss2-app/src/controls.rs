//! The keys of the game (T10-049): which key, mouse button or gamepad button does what, where they come from and how the options screen shows them.
//!
//! **Where the bindings come from**, later ones over earlier ones, action by action:
//! 1. [`KeyMap::standard`]: the original's usual keys (W A S D, Space, Ctrl or C to crouch, Shift to sprint, E or F to use, the mouse buttons, `1` to `9`, `B` and
//!    `V` for the weapon before and after, F6 and F9 for the quick save and load) and the gamepad buttons the game has always used.
//! 2. The player's own profile in the install (`Content/SeriousSam2/PlayerProfiles/<profile>/Profile.dat`, the one `plp_strActiveProfile` of `Sam2.ini` names):
//!    for every action the profile gives a keyboard or mouse key, that key replaces the standard one ([`import_profile`]). The gamepad buttons stay.
//! 3. `bindings.toml` beside the settings file: what the player rebound on the Controls tab. An action it names replaces everything of that action; an
//!    empty list unbinds it. A file saved before a standard binding was added is given it as it is read ([`ADDED`], T10-167).
//!
//! The keys of the **Controls** tab are rows of `ss2_ui::settings_model::RowKind::Key`: the text of a row is the names of its keyboard and mouse keys joined
//! by ` / ` (at most two). The pad's buttons are rows of their own on the **Controller** page (T10-054), as the original has a screen for each; their names
//! differ from every key's, so a button taken for one action leaves the keys alone.

use std::collections::BTreeMap;
use std::path::Path;

use ss2_meta::{Container, Value};
use ss2_platform_api::{
    ActionMap, Binding, GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton,
};
use ss2_ui::options_panel::{KEY_SEPARATOR, PAD_ROW_PREFIX, split_keys};
use ss2_ui::settings_model::{RowKind, RowSpec};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use crate::weapon_keys::SLOT_ACTIONS;

/// What the player plays with, for the lines that name the way to do something (T10-166, T03-112).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum InHand {
    /// The keyboard and the mouse.
    #[default]
    Keys,
    /// A gamepad.
    Pad,
    /// The buttons on the screen.
    Finger,
}

impl InHand {
    /// `pad` while a gamepad is in use, else `touch` when the touch controls are on: a pad attached to a phone comes first.
    pub(crate) fn of(touch: bool, pad: bool) -> Self {
        match (pad, touch) {
            (true, _) => Self::Pad,
            (false, true) => Self::Finger,
            (false, false) => Self::Keys,
        }
    }
}

/// What a saved `bindings.toml` knows of the standard bindings: raise it with every line added to [`ADDED`].
const REVISION: i64 = 2;

/// The standard bindings that came after players could save theirs, and the revision they came with. A file names every action,
/// so without this list whoever had ever changed a key would never get a button that is new (T10-167).
const ADDED: [(i64, &str, Binding); 9] = [
    (1, FIRE, Binding::Key(KeyCode::ControlRight)),
    (1, ALT_FIRE, Binding::Key(KeyCode::Slash)),
    (1, GRENADE, Binding::Key(KeyCode::Period)),
    (
        1,
        THIRD_PERSON,
        Binding::GamepadButton(GamepadButton::North),
    ),
    (
        1,
        TOGGLE_DUAL,
        Binding::GamepadButton(GamepadButton::DPadLeft),
    ),
    (
        1,
        SCOREBOARD,
        Binding::GamepadButton(GamepadButton::RightStick),
    ),
    (1, CHAT, Binding::GamepadButton(GamepadButton::DPadRight)),
    (2, RELOAD, Binding::Key(KeyCode::R)),
    (2, TOGGLE_SPRINT, Binding::Key(KeyCode::X)),
];

/// Whether `binding` is a pad's.
fn is_pads(binding: &Binding) -> bool {
    matches!(
        binding,
        Binding::GamepadButton(_) | Binding::GamepadAxis { .. }
    )
}

/// One action of the Controls tab.
pub(crate) struct ActionInfo {
    /// The name in `bindings.toml`.
    pub(crate) id: &'static str,
    /// What the row says.
    pub(crate) label: &'static str,
    /// The command of the original's profile this action is (`ETRSPlayerCommand.<name>`), if it has one.
    profile: Option<&'static str>,
}

const fn action(
    id: &'static str,
    label: &'static str,
    profile: Option<&'static str>,
) -> ActionInfo {
    ActionInfo { id, label, profile }
}

pub(crate) const MOVE_FORWARD: &str = "move_forward";
pub(crate) const MOVE_BACKWARD: &str = "move_backward";
pub(crate) const MOVE_LEFT: &str = "move_left";
pub(crate) const MOVE_RIGHT: &str = "move_right";
pub(crate) const LOOK_LEFT: &str = "look_left";
pub(crate) const LOOK_RIGHT: &str = "look_right";
pub(crate) const LOOK_UP: &str = "look_up";
pub(crate) const LOOK_DOWN: &str = "look_down";
pub(crate) const JUMP: &str = "jump";
pub(crate) const CROUCH: &str = "crouch";
pub(crate) const SPRINT: &str = "sprint";
pub(crate) const TOGGLE_SPRINT: &str = "toggle_sprint";
pub(crate) const USE: &str = "use";
pub(crate) const RELOAD: &str = "reload";
pub(crate) const FIRE: &str = "fire";
pub(crate) const ALT_FIRE: &str = "alt_fire";
pub(crate) const GRENADE: &str = "grenade";
pub(crate) const THIRD_PERSON: &str = "third_person";
pub(crate) const TOGGLE_DUAL: &str = "toggle_dual_wield";
pub(crate) const CHOOSE_LEFT: &str = "choose_left";
pub(crate) const QUICK_SAVE: &str = "quick_save";
pub(crate) const QUICK_LOAD: &str = "quick_load";
pub(crate) const FLY: &str = "fly";
pub(crate) const SCOREBOARD: &str = "scoreboard";
pub(crate) const PING: &str = "ping";
pub(crate) const CHAT: &str = "chat";
pub(crate) const DISPLAY_NETRICSA: &str = "display_netricsa";

/// Every action of the Controls tab, in the order of its rows.
pub(crate) const ACTIONS: [ActionInfo; 39] = [
    action(MOVE_FORWARD, "Move forward", Some("MoveForward")),
    action(MOVE_BACKWARD, "Move backward", Some("MoveBackward")),
    action(MOVE_LEFT, "Strafe left", Some("StrafeLeft")),
    action(MOVE_RIGHT, "Strafe right", Some("StrafeRight")),
    action(LOOK_LEFT, "Look left", Some("LookLeft")),
    action(LOOK_RIGHT, "Look right", Some("LookRight")),
    action(LOOK_UP, "Look up", Some("LookUp")),
    action(LOOK_DOWN, "Look down", Some("LookDown")),
    action(JUMP, "Jump / up", Some("UpJump")),
    action(CROUCH, "Crouch / down", Some("DownDuck")),
    action(SPRINT, "Sprint", Some("Sprint")),
    action(
        TOGGLE_SPRINT,
        "Toggle sprint (when enabled)",
        Some("ToggleSprint"),
    ),
    action(USE, "Use", Some("Use")),
    action(FIRE, "Primary fire", Some("PrimaryFire")),
    action(ALT_FIRE, "Secondary fire", Some("SecondaryFire")),
    action(GRENADE, "Throw hand grenade", Some("TertiaryFire")),
    action(RELOAD, "Reload weapon(s)", Some("ReloadWeapon")),
    action("next_weapon", "Next weapon", Some("NextWeapon")),
    action("previous_weapon", "Previous weapon", Some("PreviousWeapon")),
    action(
        "toggle_last_weapon",
        "Toggle last weapon",
        Some("ToggleLastWeapon"),
    ),
    action(SLOT_ACTIONS[0], "Circular saw", Some("CircularSaw")),
    action(SLOT_ACTIONS[1], "Colt / Zap gun", Some("ColtZapGun")),
    action(
        SLOT_ACTIONS[2],
        "Auto shotgun / Double shotgun",
        Some("AutoShotgunDoubleShotgun"),
    ),
    action(SLOT_ACTIONS[3], "Uzi / Minigun", Some("UziMinigun")),
    action(
        SLOT_ACTIONS[4],
        "Rocket / Grenade launcher",
        Some("RocketLauncherGrenadeLauncher"),
    ),
    action(SLOT_ACTIONS[5], "Plasma rifle", Some("PlasmaRifle")),
    action(SLOT_ACTIONS[6], "Sniper / Klodovik", Some("SniperKlodovik")),
    action(SLOT_ACTIONS[7], "Cannon", Some("Cannon")),
    action(SLOT_ACTIONS[8], "Serious bomb", Some("SeriousBomb")),
    action(THIRD_PERSON, "Third person view", Some("ThirdPersonView")),
    action(
        TOGGLE_DUAL,
        "Toggle combo weapons",
        Some("ToggleDualWielding"),
    ),
    action(CHOOSE_LEFT, "Choose left weapon", Some("ChooseLeftWeapon")),
    action(QUICK_SAVE, "Quick save", Some("QuickSave")),
    action(QUICK_LOAD, "Quick load", Some("QuickLoad")),
    action(FLY, "Fly (developer)", Some("CheatFly")),
    action(SCOREBOARD, "Scoreboard (co-op)", None),
    action(PING, "Mark a place (co-op)", None),
    action(CHAT, "Chat (co-op)", None),
    action(
        DISPLAY_NETRICSA,
        "Display Netricsa",
        Some("DisplayNetricsa"),
    ),
];

/// The id of the options row of `action`.
pub(crate) fn row_id(action: &str) -> String {
    format!("{}{action}", ss2_game::settings::KEY_ROW_PREFIX)
}

/// The id of the options row of `action`'s pad buttons.
pub(crate) fn pad_row_id(action: &str) -> String {
    format!("{PAD_ROW_PREFIX}{action}")
}

// ------------------------------------------------------------------------ names

/// The names of the keys, as the original's controls screen and profiles spell them (a slash is written out, because it parts the
/// keys of a row; the original has no name for the key by the left Shift).
const KEY_NAMES: [(KeyCode, &str); 102] = [
    (KeyCode::A, "A"),
    (KeyCode::B, "B"),
    (KeyCode::C, "C"),
    (KeyCode::D, "D"),
    (KeyCode::E, "E"),
    (KeyCode::F, "F"),
    (KeyCode::G, "G"),
    (KeyCode::H, "H"),
    (KeyCode::I, "I"),
    (KeyCode::J, "J"),
    (KeyCode::K, "K"),
    (KeyCode::L, "L"),
    (KeyCode::M, "M"),
    (KeyCode::N, "N"),
    (KeyCode::O, "O"),
    (KeyCode::P, "P"),
    (KeyCode::Q, "Q"),
    (KeyCode::R, "R"),
    (KeyCode::S, "S"),
    (KeyCode::T, "T"),
    (KeyCode::U, "U"),
    (KeyCode::V, "V"),
    (KeyCode::W, "W"),
    (KeyCode::X, "X"),
    (KeyCode::Y, "Y"),
    (KeyCode::Z, "Z"),
    (KeyCode::Digit0, "0"),
    (KeyCode::Digit1, "1"),
    (KeyCode::Digit2, "2"),
    (KeyCode::Digit3, "3"),
    (KeyCode::Digit4, "4"),
    (KeyCode::Digit5, "5"),
    (KeyCode::Digit6, "6"),
    (KeyCode::Digit7, "7"),
    (KeyCode::Digit8, "8"),
    (KeyCode::Digit9, "9"),
    (KeyCode::F1, "F1"),
    (KeyCode::F2, "F2"),
    (KeyCode::F3, "F3"),
    (KeyCode::F4, "F4"),
    (KeyCode::F5, "F5"),
    (KeyCode::F6, "F6"),
    (KeyCode::F7, "F7"),
    (KeyCode::F8, "F8"),
    (KeyCode::F9, "F9"),
    (KeyCode::F10, "F10"),
    (KeyCode::F11, "F11"),
    (KeyCode::F12, "F12"),
    (KeyCode::ArrowUp, "Arrow Up"),
    (KeyCode::ArrowDown, "Arrow Down"),
    (KeyCode::ArrowLeft, "Arrow Left"),
    (KeyCode::ArrowRight, "Arrow Right"),
    (KeyCode::Space, "Space"),
    (KeyCode::Enter, "Enter"),
    (KeyCode::Escape, "Escape"),
    (KeyCode::Tab, "Tab"),
    (KeyCode::Backspace, "Backspace"),
    (KeyCode::Delete, "Delete"),
    (KeyCode::Insert, "Insert"),
    (KeyCode::Home, "Home"),
    (KeyCode::End, "End"),
    (KeyCode::PageUp, "Page Up"),
    (KeyCode::PageDown, "Page Down"),
    (KeyCode::ShiftLeft, "Left Shift"),
    (KeyCode::ShiftRight, "Right Shift"),
    (KeyCode::ControlLeft, "Left Ctrl"),
    (KeyCode::ControlRight, "Right Ctrl"),
    (KeyCode::AltLeft, "Left Alt"),
    (KeyCode::AltRight, "Right Alt"),
    (KeyCode::Backquote, "`"),
    (KeyCode::Minus, "-"),
    (KeyCode::Equal, "="),
    (KeyCode::Comma, ","),
    (KeyCode::Period, "."),
    (KeyCode::Slash, "Slash"),
    (KeyCode::Backslash, "\\"),
    (KeyCode::Semicolon, ";"),
    (KeyCode::Quote, "'"),
    (KeyCode::BracketLeft, "["),
    (KeyCode::BracketRight, "]"),
    (KeyCode::IntlBackslash, "Key by Left Shift"),
    (KeyCode::Numpad0, "Num 0"),
    (KeyCode::Numpad1, "Num 1"),
    (KeyCode::Numpad2, "Num 2"),
    (KeyCode::Numpad3, "Num 3"),
    (KeyCode::Numpad4, "Num 4"),
    (KeyCode::Numpad5, "Num 5"),
    (KeyCode::Numpad6, "Num 6"),
    (KeyCode::Numpad7, "Num 7"),
    (KeyCode::Numpad8, "Num 8"),
    (KeyCode::Numpad9, "Num 9"),
    (KeyCode::NumpadEnter, "Num Enter"),
    (KeyCode::NumpadAdd, "Num +"),
    (KeyCode::NumpadSubtract, "Num -"),
    (KeyCode::NumpadMultiply, "Num *"),
    (KeyCode::NumpadDivide, "Num Slash"),
    (KeyCode::NumpadDecimal, "Num ."),
    (KeyCode::CapsLock, "Caps Lock"),
    (KeyCode::NumLock, "Num Lock"),
    (KeyCode::ScrollLock, "Scroll Lock"),
    (KeyCode::Pause, "Pause"),
    (KeyCode::ContextMenu, "Right App"),
];

/// Other spellings the profile files or an edited `bindings.toml` may use.
const KEY_ALIASES: [(&str, KeyCode); 5] = [
    ("Left Control", KeyCode::ControlLeft),
    ("Right Control", KeyCode::ControlRight),
    ("/", KeyCode::Slash),
    ("Num /", KeyCode::NumpadDivide),
    ("Return", KeyCode::Enter),
];

/// The mouse buttons by number, as the original counts them.
const MOUSE_NAMES: [(MouseButton, &str); 5] = [
    (MouseButton::Left, "Mouse Button 1"),
    (MouseButton::Right, "Mouse Button 2"),
    (MouseButton::Middle, "Mouse Button 3"),
    (MouseButton::Back, "Mouse Button 4"),
    (MouseButton::Forward, "Mouse Button 5"),
];

/// The pad's buttons that can be bound. Start opens the menu and Guide is the system's: neither is here.
const PAD_NAMES: [(GamepadButton, &str); 13] = [
    (GamepadButton::South, "Pad A"),
    (GamepadButton::East, "Pad B"),
    (GamepadButton::West, "Pad X"),
    (GamepadButton::North, "Pad Y"),
    (GamepadButton::LeftBumper, "Left Bumper"),
    (GamepadButton::RightBumper, "Right Bumper"),
    (GamepadButton::LeftStick, "Left Stick Click"),
    (GamepadButton::RightStick, "Right Stick Click"),
    (GamepadButton::DPadUp, "D-Pad Up"),
    (GamepadButton::DPadDown, "D-Pad Down"),
    (GamepadButton::DPadLeft, "D-Pad Left"),
    (GamepadButton::DPadRight, "D-Pad Right"),
    (GamepadButton::Select, "Pad Back"),
];

/// The pad's triggers, which count as buttons.
const TRIGGER_NAMES: [(GamepadAxis, &str); 2] = [
    (GamepadAxis::LeftTrigger, "Left Trigger"),
    (GamepadAxis::RightTrigger, "Right Trigger"),
];

/// The name of a pad button or trigger, `None` for anything else.
pub(crate) fn pad_name_of(binding: Binding) -> Option<String> {
    let name = match binding {
        Binding::GamepadButton(b) => PAD_NAMES.iter().find(|(c, _)| *c == b)?.1,
        Binding::GamepadAxis {
            axis,
            positive: true,
        } => TRIGGER_NAMES.iter().find(|(c, _)| *c == axis)?.1,
        _ => return None,
    };
    Some(name.to_owned())
}

/// Whether the game keeps `binding` for itself, so that it never reaches an action (T10-168): F12 takes a screenshot wherever the player is, in a level
/// too, where everything else goes to the controls. A key bound to an action would do nothing when pressed.
pub(crate) fn is_reserved(binding: Binding) -> bool {
    matches!(binding, Binding::Key(KeyCode::F12))
}

/// What an input means to a key row that waits for something to bind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Capture {
    /// The row has nothing to do with it: it goes on to the menu.
    Pass,
    /// Swallowed: the row keeps waiting.
    Wait,
    /// The row takes this name, or (`None`) stops waiting and keeps what it had.
    Take(Option<String>),
    /// The row's bindings are taken away.
    Clear,
}

/// What `input` means to a waiting row, of pad buttons (`pad`) or of keys. Esc stops the wait and Delete
/// clears either kind; a pad row also stops at Start and at a click, and waits through other keys.
pub(crate) fn capture_of(input: &InputEvent, pad: bool) -> Capture {
    let named = |name: Option<String>| name.map_or(Capture::Wait, |n| Capture::Take(Some(n)));
    match *input {
        // The key of the screenshot stays the game's: the row goes on waiting and the screenshot is taken (T10-168).
        InputEvent::Key {
            key, pressed: true, ..
        } if is_reserved(Binding::Key(key)) => Capture::Pass,
        InputEvent::Key {
            key: KeyCode::Escape,
            pressed: true,
            ..
        } => Capture::Take(None),
        InputEvent::Key {
            key, pressed: true, ..
        } if is_delete(key, cfg!(target_os = "macos")) => Capture::Clear,
        InputEvent::Key {
            key,
            pressed: true,
            repeat: false,
        } if !pad => named(name_of(Binding::Key(key))),
        InputEvent::Key { pressed: true, .. } if pad => Capture::Wait,
        InputEvent::MouseButton {
            button,
            pressed: true,
        } => {
            if pad {
                Capture::Take(None)
            } else {
                named(name_of(Binding::Mouse(button)))
            }
        }
        InputEvent::GamepadButton {
            button: GamepadButton::Start,
            pressed: true,
            ..
        } if pad => Capture::Take(None),
        InputEvent::GamepadButton {
            button,
            pressed: true,
            ..
        } if pad => named(pad_name_of(Binding::GamepadButton(button))),
        InputEvent::GamepadAxis { axis, value, .. } if pad && value >= 0.5 => {
            let trigger = Binding::GamepadAxis {
                axis,
                positive: true,
            };
            // A pushed stick is not taken: it moves the menu's focus, which stops the wait.
            pad_name_of(trigger).map_or(Capture::Pass, |n| Capture::Take(Some(n)))
        }
        _ => Capture::Pass,
    }
}

/// The name of a keyboard key or mouse button, `None` for a gamepad input or a mouse button without a number.
pub(crate) fn name_of(binding: Binding) -> Option<String> {
    match binding {
        Binding::Key(k) => KEY_NAMES
            .iter()
            .find(|(c, _)| *c == k)
            .map(|(_, n)| (*n).to_owned()),
        Binding::Mouse(b) => MOUSE_NAMES
            .iter()
            .find(|(c, _)| *c == b)
            .map(|(_, n)| (*n).to_owned()),
        _ => None,
    }
}

/// Every name of a key, a mouse button or a pad's button.
#[cfg(test)]
pub(crate) fn every_name() -> impl Iterator<Item = &'static str> {
    (KEY_NAMES.iter().map(|(_, n)| *n))
        .chain(MOUSE_NAMES.iter().map(|(_, n)| *n))
        .chain(PAD_NAMES.iter().map(|(_, n)| *n))
        .chain(TRIGGER_NAMES.iter().map(|(_, n)| *n))
}

/// The key, mouse button or pad button called `name` (any case).
pub(crate) fn binding_named(name: &str) -> Option<Binding> {
    let name = name.trim();
    let same = |n: &str| n.eq_ignore_ascii_case(name);
    KEY_NAMES
        .iter()
        .find(|(_, n)| same(n))
        .map(|(k, _)| Binding::Key(*k))
        .or_else(|| {
            KEY_ALIASES
                .iter()
                .find(|(n, _)| same(n))
                .map(|(_, k)| Binding::Key(*k))
        })
        .or_else(|| {
            MOUSE_NAMES
                .iter()
                .find(|(_, n)| same(n))
                .map(|(b, _)| Binding::Mouse(*b))
        })
        .or_else(|| {
            PAD_NAMES
                .iter()
                .find(|(_, n)| same(n))
                .map(|(b, _)| Binding::GamepadButton(*b))
        })
        .or_else(|| {
            TRIGGER_NAMES
                .iter()
                .find(|(_, n)| same(n))
                .map(|(axis, _)| Binding::GamepadAxis {
                    axis: *axis,
                    positive: true,
                })
        })
}

pub(crate) fn is_pad(binding: Binding) -> bool {
    matches!(
        binding,
        Binding::GamepadButton(_) | Binding::GamepadAxis { .. }
    )
}

// ------------------------------------------------------------------------ the map

/// The actions of the text of a `bindings.toml`. An action whose line is not understood (a key of a newer build, a typing mistake) is left out and keeps its
/// standard keys, the others are read as they stand (T10-168); only text that is no TOML at all, or has no `actions`, is refused.
fn read_bindings(text: &str) -> Result<ActionMap, String> {
    let whole = toml::from_str::<ActionMap>(text);
    let Err(first) = whole else {
        return whole.map_err(|e| e.to_string());
    };
    let table: toml::Table = text.parse().map_err(|_| first.to_string())?;
    let Some(toml::Value::Table(actions)) = table.get("actions") else {
        return Err(first.to_string());
    };
    let mut kept = toml::Table::new();
    for (name, value) in actions {
        let mut one = toml::Table::new();
        one.insert(name.clone(), value.clone());
        let mut file = toml::Table::new();
        file.insert("actions".to_owned(), toml::Value::Table(one));
        if file.try_into::<ActionMap>().is_ok() {
            kept.insert(name.clone(), value.clone());
        } else {
            tracing::warn!(
                "the bindings of {name:?} are not understood; it keeps its standard keys"
            );
        }
    }
    let mut file = toml::Table::new();
    file.insert("actions".to_owned(), toml::Value::Table(kept));
    file.try_into::<ActionMap>().map_err(|e| e.to_string())
}

/// The bindings of every action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyMap {
    map: ActionMap,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self::standard()
    }
}

impl KeyMap {
    /// The standard bindings.
    pub(crate) fn standard() -> Self {
        let mut map = crate::weapon_keys::WeaponKeys::standard().into_map();
        let key = Binding::Key;
        let pad = Binding::GamepadButton;
        let mouse = Binding::Mouse;
        let trigger = |axis| Binding::GamepadAxis {
            axis,
            positive: true,
        };
        for (action, bindings) in [
            (MOVE_FORWARD, vec![key(KeyCode::W)]),
            (MOVE_BACKWARD, vec![key(KeyCode::S)]),
            (MOVE_LEFT, vec![key(KeyCode::A)]),
            (MOVE_RIGHT, vec![key(KeyCode::D)]),
            // The original binds the arrow keys to the same four commands as the mouse's axes (T10-097).
            (LOOK_LEFT, vec![key(KeyCode::ArrowLeft)]),
            (LOOK_RIGHT, vec![key(KeyCode::ArrowRight)]),
            (LOOK_UP, vec![key(KeyCode::ArrowUp)]),
            (LOOK_DOWN, vec![key(KeyCode::ArrowDown)]),
            (JUMP, vec![key(KeyCode::Space), pad(GamepadButton::South)]),
            (
                CROUCH,
                vec![
                    key(KeyCode::ControlLeft),
                    key(KeyCode::C),
                    pad(GamepadButton::East),
                ],
            ),
            (
                SPRINT,
                vec![
                    key(KeyCode::ShiftLeft),
                    key(KeyCode::ShiftRight),
                    pad(GamepadButton::LeftStick),
                ],
            ),
            (
                USE,
                vec![key(KeyCode::E), key(KeyCode::F), pad(GamepadButton::West)],
            ),
            // T10-166: the keys by the arrow keys, which look, are for a player without a mouse, who could not fire (or
            // come back to life, or skip a cutscene) at all. The original has none.
            (
                FIRE,
                vec![
                    mouse(MouseButton::Left),
                    key(KeyCode::ControlRight),
                    trigger(GamepadAxis::RightTrigger),
                ],
            ),
            (
                ALT_FIRE,
                vec![
                    mouse(MouseButton::Right),
                    key(KeyCode::Slash),
                    trigger(GamepadAxis::LeftTrigger),
                ],
            ),
            (
                GRENADE,
                vec![
                    mouse(MouseButton::Middle),
                    key(KeyCode::Period),
                    pad(GamepadButton::DPadUp),
                ],
            ),
            // T10-166: what a pad could not do at all has one of its free buttons. The combo weapons' is the original's.
            (
                THIRD_PERSON,
                vec![key(KeyCode::H), pad(GamepadButton::North)],
            ),
            (
                TOGGLE_DUAL,
                vec![key(KeyCode::Z), pad(GamepadButton::DPadLeft)],
            ),
            (RELOAD, vec![key(KeyCode::R)]),
            (TOGGLE_SPRINT, vec![key(KeyCode::X)]),
            (CHOOSE_LEFT, vec![key(KeyCode::AltLeft)]),
            (QUICK_SAVE, vec![key(KeyCode::F6)]),
            (QUICK_LOAD, vec![key(KeyCode::F9)]),
            (FLY, vec![key(KeyCode::L)]),
            (
                SCOREBOARD,
                vec![key(KeyCode::F2), pad(GamepadButton::RightStick)],
            ),
            (PING, vec![key(KeyCode::G), pad(GamepadButton::DPadDown)]),
            (CHAT, vec![key(KeyCode::T), pad(GamepadButton::DPadRight)]),
            (
                DISPLAY_NETRICSA,
                vec![key(KeyCode::Tab), pad(GamepadButton::Select)],
            ),
        ] {
            for b in bindings {
                map.bind(action, b);
            }
        }
        Self { map }
    }

    /// The map as an [`ActionMap`].
    pub(crate) fn action_map(&self) -> &ActionMap {
        &self.map
    }

    /// The bindings of `action`.
    pub(crate) fn bindings(&self, action: &str) -> &[Binding] {
        self.map.bindings(action)
    }

    /// Whether `binding` is one of the bindings of `action`.
    pub(crate) fn has(&self, action: &str, binding: Binding) -> bool {
        self.map.bindings(action).contains(&binding)
    }

    /// Whether `binding` is bound to anything.
    pub(crate) fn in_use(&self, binding: Binding) -> bool {
        !self.map.actions_using(binding).is_empty()
    }

    /// The names of the keyboard and mouse bindings of `action`.
    pub(crate) fn names(&self, action: &str) -> Vec<String> {
        self.map
            .bindings(action)
            .iter()
            .filter_map(|b| name_of(*b))
            .collect()
    }

    /// The names of the pad bindings of `action`.
    pub(crate) fn pad_names(&self, action: &str) -> Vec<String> {
        self.map
            .bindings(action)
            .iter()
            .filter_map(|b| pad_name_of(*b))
            .collect()
    }

    /// The name of the first keyboard or mouse binding of `action`, as the prompts spell it
    /// (`fallback` when it has none).
    pub(crate) fn first_name(&self, action: &str, fallback: &str) -> String {
        self.names(action)
            .into_iter()
            .next()
            .unwrap_or_else(|| fallback.to_owned())
    }

    /// What a prompt calls the way to `action`: the button on the screen or that of the pad when that is what the player has
    /// in the hands and there is one for it, else the key or mouse button.
    pub(crate) fn prompt_name(&self, action: &str, hand: InHand, fallback: &str) -> String {
        let button = match hand {
            InHand::Keys => None,
            InHand::Pad => (self.pad_names(action).first())
                .map(|name| ss2_ui::pad_words::shown(name).into_owned()),
            InHand::Finger => match action {
                FIRE => Some("FIRE"),
                ALT_FIRE => Some("ALT FIRE"),
                USE => Some("USE"),
                JUMP => Some("JUMP"),
                _ => None,
            }
            .map(|name| ss2_ui::key_words::word(name).into_owned()),
        };
        // T10-213: a key by what is printed on it.
        button.unwrap_or_else(|| {
            ss2_ui::key_words::shown(&self.first_name(action, fallback)).into_owned()
        })
    }

    /// Replace the keyboard and mouse bindings of `action` by `keys`; the gamepad buttons stay.
    fn set_keys(&mut self, action: &str, keys: &[Binding]) {
        let pads: Vec<Binding> = self
            .map
            .bindings(action)
            .iter()
            .copied()
            .filter(|b| is_pad(*b))
            .collect();
        self.map.clear(action);
        for b in keys
            .iter()
            .copied()
            .filter(|b| !is_reserved(*b))
            .chain(pads)
        {
            self.map.bind(action, b);
        }
    }

    /// Replace the pad bindings of `action` by `pads`; the keys and mouse buttons stay.
    fn set_pads(&mut self, action: &str, pads: &[Binding]) {
        let keys: Vec<Binding> = self
            .map
            .bindings(action)
            .iter()
            .copied()
            .filter(|b| !is_pad(*b))
            .collect();
        self.map.clear(action);
        for b in keys.into_iter().chain(pads.iter().copied()) {
            self.map.bind(action, b);
        }
    }

    /// The keys of a profile over these: an action the profile gives a key replaces its keyboard and mouse keys.
    #[must_use]
    pub(crate) fn with_profile(mut self, profile: &BTreeMap<String, Vec<Binding>>) -> Self {
        for info in &ACTIONS {
            if let Some(keys) = profile.get(info.id).filter(|k| !k.is_empty()) {
                self.set_keys(info.id, keys);
            }
        }
        // T03-120: a standard key that came later is not taken from what the player's own profile does with it.
        let given = |action: &str| profile.get(action).is_some_and(|k| !k.is_empty());
        for (_, action, binding) in ADDED.iter().filter(|(_, action, _)| !given(action)) {
            if self.is_used_by(*binding, given) {
                self.map.unbind(action, *binding);
            }
        }
        self
    }

    /// Whether one of the actions `chosen` says yes to uses `binding`.
    fn is_used_by(&self, binding: Binding, chosen: impl Fn(&str) -> bool) -> bool {
        let using = self.map.actions_using(binding);
        using.iter().any(|a| chosen(a.as_str()))
    }

    /// The actions `file` names replace what these have, gamepad buttons included. An action it says nothing of is newer than
    /// the file, or its line was not understood: it keeps what it has but for the inputs that do something the file names
    /// (T03-120).
    #[must_use]
    pub(crate) fn with_file(mut self, file: &ActionMap) -> Self {
        let named: Vec<String> = file.actions().map(|a| a.as_str().to_owned()).collect();
        for name in &named {
            if ACTIONS.iter().any(|a| a.id == name) {
                self.map.clear(name);
                for &b in file.bindings(name).iter().filter(|b| !is_reserved(**b)) {
                    self.map.bind(name.as_str(), b);
                }
            }
        }
        let own = |action: &str| named.iter().any(|n| n == action);
        for info in ACTIONS.iter().filter(|a| !own(a.id)) {
            for binding in self.map.bindings(info.id).to_vec() {
                if self.is_used_by(binding, own) {
                    self.map.unbind(info.id, binding);
                }
            }
        }
        self
    }

    /// These bindings, just read from a file of `revision`, with the standard ones it could not know. The player's own choices
    /// come first: nothing is added to an action they unbound, no input that already does something is taken for another action,
    /// and an action has at most two keys and two buttons, as its row has room for.
    fn with_added(mut self, revision: i64) -> Self {
        for (_, action, binding) in ADDED.iter().filter(|(since, _, _)| *since > revision) {
            let has = self.map.bindings(action);
            let alike = has.iter().filter(|b| is_pads(b) == is_pads(binding));
            if !has.is_empty() && alike.count() < 2 && !self.in_use(*binding) {
                self.map.bind(*action, *binding);
            }
        }
        self
    }

    /// These bindings with the player's `bindings.toml` over them. A missing file changes nothing, nor does one that cannot be read, which is kept under
    /// another name (T10-208).
    #[must_use]
    pub(crate) fn load_over(self, path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return self;
        };
        let Some(bytes) = ss2_core::replace::read_or_set_aside(path) else {
            return self;
        };
        let text = ss2_core::text::decode_text(&bytes);
        // One without a number is of a build that wrote none, or was written by hand.
        let revision = |text: &str| {
            text.parse::<toml::Table>()
                .ok()?
                .get("revision")?
                .as_integer()
        };
        match read_bindings(&text) {
            Ok(file) => self
                .with_file(&file)
                .with_added(revision(&text).unwrap_or(0)),
            Err(e) => {
                ss2_core::replace::set_aside(path, &e);
                self
            }
        }
    }

    /// Write every action to `path` (so that an unbound one stays unbound): to a temporary file first, then renamed.
    ///
    /// # Errors
    /// The reason, with the path.
    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        let mut actions = toml::Table::new();
        for info in &ACTIONS {
            let list = self
                .map
                .bindings(info.id)
                .iter()
                .filter_map(|b| toml::Value::try_from(b).ok())
                .collect();
            actions.insert(info.id.to_owned(), toml::Value::Array(list));
        }
        let mut file = toml::Table::new();
        file.insert("revision".to_owned(), toml::Value::Integer(REVISION));
        file.insert("actions".to_owned(), toml::Value::Table(actions));
        let text = toml::to_string(&file).map_err(|e| format!("cannot write the bindings: {e}"))?;
        ss2_core::replace::replace_file(path, text.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// The key rows of the Controls tab and then the pad's; `self` is what **Defaults** returns to.
    pub(crate) fn rows(&self) -> Vec<RowSpec> {
        ACTIONS
            .iter()
            .map(|a| {
                RowSpec::new(
                    &row_id(a.id),
                    a.label,
                    RowKind::Key,
                    &self.names(a.id).join(KEY_SEPARATOR),
                )
            })
            .chain(ACTIONS.iter().map(|a| {
                RowSpec::new(
                    &pad_row_id(a.id),
                    a.label,
                    RowKind::Key,
                    &self.pad_row_text(a.id),
                )
            }))
            .collect()
    }

    /// The text of `action`'s row for these bindings.
    pub(crate) fn row_text(&self, action: &str) -> String {
        self.names(action).join(KEY_SEPARATOR)
    }

    /// The text of `action`'s row of pad buttons.
    pub(crate) fn pad_row_text(&self, action: &str) -> String {
        self.pad_names(action).join(KEY_SEPARATOR)
    }

    /// These bindings with the keys and the pad buttons of every action taken from the rows' texts (`text` gives the text of a row id).
    #[must_use]
    pub(crate) fn with_rows(mut self, text: impl Fn(&str) -> Option<String>) -> Self {
        let bindings = |t: String| -> Vec<Binding> {
            split_keys(&t)
                .iter()
                .filter_map(|n| binding_named(n))
                .collect()
        };
        for info in &ACTIONS {
            if let Some(t) = text(&row_id(info.id)) {
                self.set_keys(info.id, &bindings(t));
            }
            if let Some(t) = text(&pad_row_id(info.id)) {
                self.set_pads(info.id, &bindings(t));
            }
        }
        self
    }
}

// ------------------------------------------------------------------------ the original's profile

const INSTALL_OPTIONS: &str = "Content/SeriousSam2/Sam2.ini";
const PROFILES_DIR: &str = "Content/SeriousSam2/PlayerProfiles";

/// What the player's install says about the controls.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Imported {
    /// Per action, the keyboard and mouse keys of the active profile.
    pub(crate) keys: BTreeMap<String, Vec<Binding>>,
    /// `inp_fMouseSensitivity` of `Sam2.ini`.
    pub(crate) sensitivity: Option<f32>,
    /// `inp_bInvertMouseY` of `Sam2.ini`.
    pub(crate) invert: Option<bool>,
    /// `inp_bMouseSmoothing` of `Sam2.ini`.
    pub(crate) smoothing: Option<bool>,
    /// `hud_bShowCrosshair` of `Sam2.ini` (T10-040).
    pub(crate) show_crosshair: Option<bool>,
    /// The crosshair of the active profile's options (T10-040).
    pub(crate) crosshair: Option<ProfileCrosshair>,
}

/// The crosshair the player chose on the options screen, as the profile stores it (T10-040).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProfileCrosshair {
    /// Which of the 20 pictures of `PlayerCrosshairs.rsc`.
    pub(crate) texture: u8,
    /// Which of the 8 colours (white, red, green, blue, yellow, cyan, magenta, black).
    pub(crate) color: u8,
    /// The size slider as a fraction (the slider's percent over 100).
    pub(crate) size: f32,
}

pub(crate) fn ini_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_end_matches(';').trim())
    })
}

/// What the original's `Sam2.ini` and the active profile give: the mouse settings and the keys. Never fails: whatever is missing or not understood is left out.
pub(crate) fn import_profile(vfs: &dyn Vfs) -> Imported {
    let mut out = Imported::default();
    let Some(ini) = VfsPath::new(INSTALL_OPTIONS)
        .ok()
        .and_then(|p| vfs.read(&p).ok())
    else {
        return out;
    };
    let ini_text = ss2_vfs::decode_text(&ini);
    out.sensitivity = ini_value(&ini_text, "inp_fMouseSensitivity")
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0);
    out.invert = ini_value(&ini_text, "inp_bInvertMouseY").and_then(|v| match v {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    });
    out.smoothing = ini_value(&ini_text, "inp_bMouseSmoothing").and_then(|v| match v {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    });
    out.show_crosshair = ini_value(&ini_text, "hud_bShowCrosshair").and_then(|v| match v {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    });
    // The profile's name is compared as bytes: it may hold characters of no code page.
    let wanted = ini
        .split(|&b| b == b'\n')
        .find_map(|line| {
            let line = line.strip_prefix(b"plp_strActiveProfile")?;
            let start = line.iter().position(|&b| b == b'"')? + 1;
            let end = line.iter().rposition(|&b| b == b'"')?;
            (end >= start).then(|| line[start..end].to_vec())
        })
        .unwrap_or_default();
    if wanted.is_empty() {
        return out;
    }
    let Some(dir) = VfsPath::new(PROFILES_DIR).ok() else {
        return out;
    };
    for entry in vfs.list(&dir).unwrap_or_default() {
        if entry.kind != EntryKind::Dir {
            continue;
        }
        let file = |name: &str| VfsPath::new(&format!("{PROFILES_DIR}/{}/{name}", entry.name)).ok();
        let Some(name) = file("Profile.txt").and_then(|p| vfs.read(&p).ok()) else {
            continue;
        };
        if name.trim_ascii() != wanted.as_slice() {
            continue;
        }
        if let Some(bytes) = file("Profile.dat").and_then(|p| vfs.read(&p).ok()) {
            out.keys = profile_keys(&bytes);
            out.crosshair = profile_crosshair(&bytes);
        }
        break;
    }
    out
}

/// The data of a signed stream: a header of 16 bytes, then blocks of 8192 bytes each followed by a 4-byte check value (the last block may be shorter); the
/// profile is padded after the end mark of the metadata.
fn unsign(file: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 8192;
    let mut out = Vec::with_capacity(file.len());
    let mut rest = file.get(16..).unwrap_or_default();
    while rest.len() > 4 {
        let n = (rest.len() - 4).min(BLOCK);
        out.extend_from_slice(&rest[..n]);
        rest = &rest[n + 4..];
    }
    if let Some(end) = out.windows(8).rposition(|w| w == b"METAEND ") {
        out.truncate(end + 8);
    }
    out
}

/// The crosshair of the options in the profile file `bytes`: the picture, colour and size of the options
/// screen's crosshair rows. The options are the fourth member of the profile object and keep the crosshair in
/// their 15th, 16th and 17th values (the files carry no member names, only their order). `None` for a profile of
/// an older version that stops before them, or one that cannot be read.
pub(crate) fn profile_crosshair(bytes: &[u8]) -> Option<ProfileCrosshair> {
    let data = unsign(bytes);
    let container = Container::parse(&data).ok()?;
    let decoded = container.decode_objects().ok()?;
    let profile = decoded
        .objects
        .iter()
        .find(|o| decoded.types.type_name(o.type_id) == Some("CPlayerProfile"))?;
    let options = profile.value.as_struct()?.values.get(3)?.as_struct()?;
    let texture = options.values.get(14)?.as_i64()?;
    let color = options.values.get(15)?.as_i64()?;
    let size = options.values.get(16)?.as_f64()? as f32;
    Some(ProfileCrosshair {
        texture: u8::try_from(texture).ok()?,
        color: u8::try_from(color).ok()?,
        size: size.is_finite().then_some(size)?,
    })
}

/// The keyboard and mouse keys of every command of the profile file `bytes`; empty if it cannot be read.
pub(crate) fn profile_keys(bytes: &[u8]) -> BTreeMap<String, Vec<Binding>> {
    let data = unsign(bytes);
    let Ok(container) = Container::parse(&data) else {
        return BTreeMap::new();
    };
    let Ok(decoded) = container.decode_objects() else {
        return BTreeMap::new();
    };
    // The profile holds two sets of bindings; the fuller one is the player's.
    let mut best: Vec<&Value> = Vec::new();
    for object in &decoded.objects {
        if decoded.types.type_name(object.type_id) != Some("CInputBindingsData") {
            continue;
        }
        let Some(Value::List(commands)) = object.value.as_struct().and_then(|s| s.values.first())
        else {
            continue;
        };
        if commands.len() >= best.len() {
            best = commands.iter().collect();
        }
    }
    let mut keys = BTreeMap::new();
    for command in best {
        let Some(fields) = command.as_struct().map(|s| &s.values) else {
            continue;
        };
        // The text reads `ETRSPlayerCommand.<command>=<label>`.
        let Some(name) = fields
            .get(2)
            .and_then(Value::as_str)
            .and_then(|t| t.strip_prefix("ETRSPlayerCommand."))
            .map(|t| t.split('=').next().unwrap_or(t))
        else {
            continue;
        };
        let Some(info) = ACTIONS.iter().find(|a| a.profile == Some(name)) else {
            continue;
        };
        let Some(Value::List(inputs)) = fields.get(1) else {
            continue;
        };
        let list: Vec<Binding> = inputs
            .iter()
            .filter_map(Value::as_struct)
            .filter_map(|s| {
                let text = |i: usize| s.values.get(i).and_then(Value::as_str).unwrap_or_default();
                // A key that needs a second one held (the cheats of a pad) is no plain key.
                (text(0) == "Keyboard+Mouse" && text(2).is_empty())
                    .then(|| binding_named(text(1)))?
            })
            .collect();
        keys.insert(info.id.to_owned(), list);
    }
    keys
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;

/// Whether `key` is the one that has "delete" on it: on a Mac's keyboard that is the one above Return, Backspace elsewhere (T03-175).
fn is_delete(key: KeyCode, mac: bool) -> bool {
    key == KeyCode::Delete || (mac && key == KeyCode::Backspace)
}
