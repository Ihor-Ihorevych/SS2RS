//! The keys of weapon selection (T09-186): which key, mouse button or gamepad button asks for which weapon,
//! rebindable from the player's `bindings.toml`.
//!
//! **The original's way.** A number key asks for its slot at once. Next and previous weapon act when the key is
//! **released** (a tap is the same as a click of the wheel, which the original sees as a press and a release
//! together); holding either key for a quarter of a second was meant to open the radial weapon menu, but the
//! call that opens it is an empty function in the retail game, so a held key only waits for its release.
//! "Toggle last weapon" has no key in the original's defaults.
//!
//! **Defaults here.** `1` to `9` for the slots, `B` next, `V` previous, no key for toggle last weapon; on a gamepad
//! the right shoulder button is next and the left one previous. The wheel is always next (up) and previous (down).
//!
//! **Rebinding.** `bindings.toml` next to `settings.toml` holds an [`ActionMap`]; an action it names replaces the
//! default bindings of that action (an empty list unbinds it), the others keep theirs:
//!
//! ```toml
//! [actions]
//! toggle_last_weapon = [{ Key = "Q" }]
//! next_weapon = [{ Key = "E" }, { GamepadButton = "RightBumper" }]
//! previous_weapon = []
//! ```
//!
//! The action names are `weapon_slot_1` to `weapon_slot_9`, `next_weapon`, `previous_weapon` and
//! `toggle_last_weapon`. There is no screen for it yet (T10-012b).

use std::path::Path;

use ss2_game::weapon_switch::SwitchRequest;
use ss2_platform_api::{ActionMap, Binding, GamepadButton, KeyCode};

/// The action names of the nine slots, key `1` first.
pub(crate) const SLOT_ACTIONS: [&str; 9] = [
    "weapon_slot_1",
    "weapon_slot_2",
    "weapon_slot_3",
    "weapon_slot_4",
    "weapon_slot_5",
    "weapon_slot_6",
    "weapon_slot_7",
    "weapon_slot_8",
    "weapon_slot_9",
];
/// The action of the next weapon.
pub(crate) const NEXT_ACTION: &str = "next_weapon";
/// The action of the previous weapon.
pub(crate) const PREVIOUS_ACTION: &str = "previous_weapon";
/// The action of the last weapon.
pub(crate) const LAST_ACTION: &str = "toggle_last_weapon";

/// What a weapon key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponCommand {
    /// A number key's slot, `1` to `9`.
    Slot(u8),
    /// The next weapon.
    Next,
    /// The previous weapon.
    Previous,
    /// The weapon chosen before this one.
    Last,
}

impl WeaponCommand {
    /// The request that goes to the player's weapons.
    pub(crate) fn request(self) -> SwitchRequest {
        match self {
            Self::Slot(n) => SwitchRequest::Slot(n),
            Self::Next => SwitchRequest::Next,
            Self::Previous => SwitchRequest::Previous,
            Self::Last => SwitchRequest::Last,
        }
    }
}

/// The weapon actions and their bindings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WeaponKeys {
    map: ActionMap,
}

impl Default for WeaponKeys {
    fn default() -> Self {
        Self::standard()
    }
}

impl WeaponKeys {
    /// The default bindings.
    pub(crate) fn standard() -> Self {
        let mut map = ActionMap::default();
        let digits = [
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
        for (action, key) in SLOT_ACTIONS.into_iter().zip(digits) {
            map.bind(action, Binding::Key(key));
        }
        map.bind(NEXT_ACTION, Binding::Key(KeyCode::B));
        map.bind(
            NEXT_ACTION,
            Binding::GamepadButton(GamepadButton::RightBumper),
        );
        map.bind(PREVIOUS_ACTION, Binding::Key(KeyCode::V));
        map.bind(
            PREVIOUS_ACTION,
            Binding::GamepadButton(GamepadButton::LeftBumper),
        );
        Self { map }
    }

    /// The defaults with the actions `file` names replaced by the file's bindings.
    pub(crate) fn with_file(file: &ActionMap) -> Self {
        let mut keys = Self::standard();
        let named: Vec<String> = file.actions().map(|a| a.as_str().to_owned()).collect();
        for action in named {
            if !is_weapon_action(&action) {
                continue;
            }
            keys.map.clear(&action);
            for &binding in file.bindings(&action) {
                keys.map.bind(action.as_str(), binding);
            }
        }
        keys
    }

    /// The bindings of the player's `bindings.toml` over the defaults. A missing file gives the defaults; a file
    /// that cannot be read is logged and ignored.
    pub(crate) fn load(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::standard();
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::standard(),
            Err(e) => {
                tracing::warn!("cannot read the bindings {}: {e}", path.display());
                return Self::standard();
            }
        };
        match toml::from_str::<ActionMap>(&text) {
            Ok(file) => Self::with_file(&file),
            Err(e) => {
                tracing::warn!(
                    "the bindings {} are not understood ({e}); using the defaults",
                    path.display()
                );
                Self::standard()
            }
        }
    }

    /// What `binding` asks for, if it is bound to a weapon action. When one input is bound to two actions the first
    /// in the order slots, next, previous, last wins.
    pub(crate) fn command(&self, binding: Binding) -> Option<WeaponCommand> {
        let bound = |action: &str| self.map.bindings(action).contains(&binding);
        let slot = (1u8..).zip(SLOT_ACTIONS).find(|&(_, a)| bound(a));
        if let Some((n, _)) = slot {
            return Some(WeaponCommand::Slot(n));
        }
        if bound(NEXT_ACTION) {
            Some(WeaponCommand::Next)
        } else if bound(PREVIOUS_ACTION) {
            Some(WeaponCommand::Previous)
        } else if bound(LAST_ACTION) {
            Some(WeaponCommand::Last)
        } else {
            None
        }
    }
}

fn is_weapon_action(name: &str) -> bool {
    SLOT_ACTIONS.contains(&name) || [NEXT_ACTION, PREVIOUS_ACTION, LAST_ACTION].contains(&name)
}

/// The weapon keys and what is held of them: next and previous wait for their release.
#[derive(Clone, Debug, Default)]
pub(crate) struct WeaponInput {
    keys: WeaponKeys,
    next_held: bool,
    previous_held: bool,
}

impl WeaponInput {
    /// Input with the given bindings.
    pub(crate) fn new(keys: WeaponKeys) -> Self {
        Self {
            keys,
            ..Self::default()
        }
    }

    /// Whether `binding` is one of the weapon keys; the caller then gives it to [`Self::event`] and to nothing else.
    pub(crate) fn is_bound(&self, binding: Binding) -> bool {
        self.keys.command(binding).is_some()
    }

    /// `binding` went down (`pressed`) or up. The request to make now, if any: a slot or "last" on the press (once:
    /// a held key's repeats are dropped), next or previous on the release of a press that was seen.
    pub(crate) fn event(
        &mut self,
        binding: Binding,
        pressed: bool,
        repeat: bool,
    ) -> Option<SwitchRequest> {
        let command = self.keys.command(binding)?;
        if repeat {
            return None;
        }
        let held = match command {
            WeaponCommand::Next => &mut self.next_held,
            WeaponCommand::Previous => &mut self.previous_held,
            WeaponCommand::Slot(_) | WeaponCommand::Last => {
                return pressed.then(|| command.request());
            }
        };
        if pressed {
            *held = true;
            None
        } else {
            std::mem::take(held).then(|| command.request())
        }
    }

    /// Forget what is held (pausing, losing focus): a release that comes later asks for nothing.
    pub(crate) fn release_all(&mut self) {
        self.next_held = false;
        self.previous_held = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: KeyCode) -> Binding {
        Binding::Key(k)
    }

    #[test]
    fn the_defaults_are_the_original_s_keys_and_the_shoulder_buttons() {
        let keys = WeaponKeys::standard();
        assert_eq!(
            keys.command(key(KeyCode::Digit1)),
            Some(WeaponCommand::Slot(1))
        );
        assert_eq!(
            keys.command(key(KeyCode::Digit9)),
            Some(WeaponCommand::Slot(9))
        );
        assert_eq!(keys.command(key(KeyCode::B)), Some(WeaponCommand::Next));
        assert_eq!(keys.command(key(KeyCode::V)), Some(WeaponCommand::Previous));
        assert_eq!(
            keys.command(Binding::GamepadButton(GamepadButton::RightBumper)),
            Some(WeaponCommand::Next)
        );
        assert_eq!(
            keys.command(Binding::GamepadButton(GamepadButton::LeftBumper)),
            Some(WeaponCommand::Previous)
        );
        // Zero has no weapon, and "toggle last weapon" has no key.
        assert_eq!(keys.command(key(KeyCode::Digit0)), None);
        assert_eq!(keys.command(key(KeyCode::A)), None);
        assert!(keys.map.bindings(LAST_ACTION).is_empty());
    }

    #[test]
    fn next_and_previous_act_on_the_release_and_a_slot_on_the_press() {
        let mut input = WeaponInput::default();
        // A slot key asks once, on the press; the repeats and the release ask nothing.
        assert_eq!(
            input.event(key(KeyCode::Digit3), true, false),
            Some(SwitchRequest::Slot(3))
        );
        assert_eq!(input.event(key(KeyCode::Digit3), true, true), None);
        assert_eq!(input.event(key(KeyCode::Digit3), false, false), None);
        // Next waits, however long it is held, and asks when it comes up.
        assert_eq!(input.event(key(KeyCode::B), true, false), None);
        assert_eq!(input.event(key(KeyCode::B), true, true), None);
        assert_eq!(
            input.event(key(KeyCode::B), false, false),
            Some(SwitchRequest::Next)
        );
        // A release without a press seen (the press came while paused) asks nothing.
        assert_eq!(input.event(key(KeyCode::V), false, false), None);
        input.event(key(KeyCode::V), true, false);
        input.release_all();
        assert_eq!(input.event(key(KeyCode::V), false, false), None);
        input.event(key(KeyCode::V), true, false);
        assert_eq!(
            input.event(key(KeyCode::V), false, false),
            Some(SwitchRequest::Previous)
        );
    }

    #[test]
    fn a_file_replaces_only_the_actions_it_names() {
        let text = r#"
            [actions]
            toggle_last_weapon = [{ Key = "Q" }]
            next_weapon = [{ Key = "E" }, { Mouse = "Forward" }]
            previous_weapon = []
            fire = [{ Key = "Space" }]
        "#;
        let file: ActionMap = toml::from_str(text).unwrap();
        let keys = WeaponKeys::with_file(&file);
        assert_eq!(keys.command(key(KeyCode::Q)), Some(WeaponCommand::Last));
        assert_eq!(keys.command(key(KeyCode::E)), Some(WeaponCommand::Next));
        assert_eq!(
            keys.command(Binding::Mouse(ss2_platform_api::MouseButton::Forward)),
            Some(WeaponCommand::Next)
        );
        // The old keys of a replaced action are gone, an emptied action has none, the rest are as they were.
        assert_eq!(keys.command(key(KeyCode::B)), None);
        assert_eq!(keys.command(key(KeyCode::V)), None);
        assert_eq!(
            keys.command(key(KeyCode::Digit2)),
            Some(WeaponCommand::Slot(2))
        );
        // Other actions of the file are not weapon actions: not taken.
        assert_eq!(keys.command(key(KeyCode::Space)), None);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bindings.toml");
        assert_eq!(WeaponKeys::load(Some(&path)), WeaponKeys::standard());
        assert_eq!(WeaponKeys::load(None), WeaponKeys::standard());
        std::fs::write(&path, "this is [not valid").unwrap();
        assert_eq!(WeaponKeys::load(Some(&path)), WeaponKeys::standard());
        std::fs::write(&path, "[actions]\nnext_weapon = [{ Key = \"N\" }]\n").unwrap();
        let keys = WeaponKeys::load(Some(&path));
        assert_eq!(keys.command(key(KeyCode::N)), Some(WeaponCommand::Next));
    }
}
