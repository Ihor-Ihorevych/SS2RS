//! Play controls (T03-037): platform input events in, one [`PlayInput`] per frame out.
//!
//! Keyboard and mouse: W/A/S/D move, the mouse looks, Space jumps (rises while flying), Ctrl or C crouches while
//! walking and sinks while flying, Shift sprints while walking and flies faster while flying (T09-007: both are
//! context-sensitive on the same keys, since the walker only does one or the other depending on mode), F switches
//! between walking and flying, E uses what is looked at, H turns the view behind the player on and off (T09-222:
//! the original's default key of "3rd person view"), the middle mouse button (D-pad up on a gamepad) throws a
//! hand grenade, as the original binds it. Gamepad: the left stick moves, the right stick looks, South (A/Cross) jumps or
//! rises, East (B/Circle) crouches or sinks, a click of the left stick sprints or flies faster, North (Y/Triangle)
//! switches flying, West (X/Square) uses, the shoulder buttons choose the next and previous weapon. The weapon
//! keys are [`crate::weapon_keys`]'s and rebindable.

use std::collections::BTreeSet;

use ss2_core::math::{Vec2, Vec3};
use ss2_game::play::PlayInput;
use ss2_game::weapon_switch::SwitchRequest;
use ss2_platform_api::{Binding, GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton};

use crate::weapon_keys::{WeaponInput, WeaponKeys};

/// How fast a fully pushed right stick turns, in look units (mouse pixels) per second.
pub(crate) const STICK_LOOK_SPEED: f32 = 1400.0;

/// What is held and what happened since the last frame.
#[derive(Debug, Default)]
pub(crate) struct PlayControls {
    keys: BTreeSet<KeyCode>,
    look: Vec2,
    left_stick: Vec2,
    right_stick: Vec2,
    pad_south: bool,
    /// East (B/Circle): crouch while walking, sink while flying (T09-007).
    pad_east: bool,
    /// A click of the left stick: sprint while walking, faster flying (T09-007).
    pad_sprint: bool,
    toggle_fly: bool,
    /// E or West (X/Square) was pressed since the last frame.
    use_object: bool,
    /// The left mouse button, held (T09-036: the weapon's own fire key; `crate::app::App::play_input`
    /// also recaptures the cursor on the same press, independently of this).
    fire_held: bool,
    /// The right mouse button, held: the left hand's fire with combo weapons (T09-037).
    alt_fire_held: bool,
    /// The hand grenade button was pressed since it was last taken (T09-206).
    throw_grenade: bool,
    /// The "3rd person view" key (`H`, the original's default) was pressed since the last frame
    /// (T09-222).
    toggle_view: bool,
    /// The weapon keys (T09-186), which survive [`Self::release_all`].
    weapons: WeaponInput,
}

impl PlayControls {
    /// Take one input event.
    pub(crate) fn on_event(&mut self, event: &InputEvent) {
        match *event {
            InputEvent::Key {
                key,
                pressed,
                repeat,
            } => {
                if pressed {
                    if !repeat && key == KeyCode::F {
                        self.toggle_fly = true;
                    }
                    if !repeat && key == KeyCode::E {
                        self.use_object = true;
                    }
                    if !repeat && key == KeyCode::H {
                        self.toggle_view = true;
                    }
                    self.keys.insert(key);
                } else {
                    self.keys.remove(&key);
                }
            }
            InputEvent::MouseMotion { dx, dy } => {
                if dx.is_finite() && dy.is_finite() {
                    self.look += Vec2::new(dx, dy);
                }
            }
            InputEvent::GamepadAxis { axis, value, .. } => {
                let value = if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                match axis {
                    GamepadAxis::LeftStickX => self.left_stick.x = value,
                    GamepadAxis::LeftStickY => self.left_stick.y = value,
                    GamepadAxis::RightStickX => self.right_stick.x = value,
                    GamepadAxis::RightStickY => self.right_stick.y = value,
                    _ => {}
                }
            }
            InputEvent::GamepadButton {
                button, pressed, ..
            } => match button {
                GamepadButton::South => self.pad_south = pressed,
                GamepadButton::East => self.pad_east = pressed,
                GamepadButton::LeftStick => self.pad_sprint = pressed,
                GamepadButton::North if pressed => self.toggle_fly = true,
                GamepadButton::West if pressed => self.use_object = true,
                GamepadButton::DPadUp if pressed => self.throw_grenade = true,
                _ => {}
            },
            InputEvent::GamepadDisconnected(_) => {
                self.left_stick = Vec2::ZERO;
                self.right_stick = Vec2::ZERO;
                self.pad_south = false;
                self.pad_east = false;
                self.pad_sprint = false;
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => {
                self.fire_held = pressed;
            }
            InputEvent::MouseButton {
                button: MouseButton::Right,
                pressed,
            } => {
                self.alt_fire_held = pressed;
            }
            InputEvent::MouseButton {
                button: MouseButton::Middle,
                pressed: true,
            } => {
                self.throw_grenade = true;
            }
            _ => {}
        }
    }

    /// The fire key, held (T09-036).
    pub(crate) fn fire_held(&self) -> bool {
        self.fire_held
    }

    /// The alternative fire key, held.
    pub(crate) fn alt_fire_held(&self) -> bool {
        self.alt_fire_held
    }

    /// Whether the hand grenade button was pressed since the last call. One press, one throw:
    /// holding it does nothing more.
    pub(crate) fn take_throw_grenade(&mut self) -> bool {
        std::mem::take(&mut self.throw_grenade)
    }

    /// The choose-left-weapon key (Left Alt), held.
    pub(crate) fn choose_left_held(&self) -> bool {
        self.keys.contains(&KeyCode::AltLeft)
    }

    /// Controls with these weapon keys.
    pub(crate) fn with_weapon_keys(keys: WeaponKeys) -> Self {
        Self {
            weapons: WeaponInput::new(keys),
            ..Self::default()
        }
    }

    /// Whether `binding` is one of the weapon keys.
    pub(crate) fn is_weapon_key(&self, binding: Binding) -> bool {
        self.weapons.is_bound(binding)
    }

    /// A weapon key went down or up: the weapon switch it asks for now, if any (T09-186,
    /// [`crate::weapon_keys`]).
    pub(crate) fn weapon_event(
        &mut self,
        binding: Binding,
        pressed: bool,
        repeat: bool,
    ) -> Option<SwitchRequest> {
        self.weapons.event(binding, pressed, repeat)
    }

    /// Forget everything held (pausing, losing focus).
    pub(crate) fn release_all(&mut self) {
        let mut weapons = std::mem::take(&mut self.weapons);
        weapons.release_all();
        *self = Self {
            weapons,
            ..Self::default()
        };
    }

    fn held(&self, key: KeyCode) -> f32 {
        if self.keys.contains(&key) { 1.0 } else { 0.0 }
    }

    /// This frame's input after `dt` seconds; the look and the fly switch are used up.
    pub(crate) fn frame(&mut self, dt: f32) -> PlayInput {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let keys_x = self.held(KeyCode::D) - self.held(KeyCode::A);
        let keys_z = self.held(KeyCode::W) - self.held(KeyCode::S);
        let up = self
            .held(KeyCode::Space)
            .max(f32::from(u8::from(self.pad_south)));
        // The same "crouch or sink" key(s) serve both roles, walking or flying (T09-007 module docs).
        let down = self
            .held(KeyCode::ControlLeft)
            .max(self.held(KeyCode::C))
            .max(f32::from(u8::from(self.pad_east)));
        let mut movement = Vec3::new(
            keys_x + self.left_stick.x,
            up - down,
            keys_z + self.left_stick.y,
        );
        movement.x = movement.x.clamp(-1.0, 1.0);
        movement.z = movement.z.clamp(-1.0, 1.0);
        // The same "sprint or fly faster" key(s) serve both roles (T09-007 module docs).
        let faster = self.keys.contains(&KeyCode::ShiftLeft)
            || self.keys.contains(&KeyCode::ShiftRight)
            || self.pad_sprint;
        // Stick up (positive) looks up, which is a negative look.y.
        let stick = Vec2::new(self.right_stick.x, -self.right_stick.y) * STICK_LOOK_SPEED * dt;
        PlayInput {
            movement,
            look: std::mem::take(&mut self.look) + stick,
            jump: self.held(KeyCode::Space) > 0.0 || self.pad_south,
            crouch: down > 0.0,
            sprint: faster,
            boost: faster,
            toggle_fly: std::mem::take(&mut self.toggle_fly),
            use_object: std::mem::take(&mut self.use_object),
            fire: self.fire_held,
            alt_fire: self.alt_fire_held,
            toggle_view: std::mem::take(&mut self.toggle_view),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_platform_api::GamepadId;

    fn key(key: KeyCode, pressed: bool) -> InputEvent {
        InputEvent::Key {
            key,
            pressed,
            repeat: false,
        }
    }

    #[test]
    fn held_keys_move_and_a_release_stops() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::W, true));
        c.on_event(&key(KeyCode::D, true));
        let i = c.frame(0.016);
        assert_eq!(i.movement, Vec3::new(1.0, 0.0, 1.0));
        assert_eq!(
            c.frame(0.016).movement,
            Vec3::new(1.0, 0.0, 1.0),
            "still held"
        );
        c.on_event(&key(KeyCode::W, false));
        c.on_event(&key(KeyCode::A, true));
        assert_eq!(c.frame(0.016).movement, Vec3::ZERO, "A and D cancel");
        c.on_event(&key(KeyCode::S, true));
        assert_eq!(c.frame(0.016).movement.z, -1.0);
    }

    #[test]
    fn mouse_motion_adds_up_until_the_frame_takes_it() {
        let mut c = PlayControls::default();
        c.on_event(&InputEvent::MouseMotion { dx: 3.0, dy: -1.0 });
        c.on_event(&InputEvent::MouseMotion { dx: 2.0, dy: 4.0 });
        c.on_event(&InputEvent::MouseMotion {
            dx: f32::NAN,
            dy: 1.0,
        });
        assert_eq!(c.frame(0.016).look, Vec2::new(5.0, 3.0));
        assert_eq!(c.frame(0.016).look, Vec2::ZERO);
    }

    #[test]
    fn h_turns_the_view_over_once_per_press() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::H, true));
        c.on_event(&InputEvent::Key {
            key: KeyCode::H,
            pressed: true,
            repeat: true,
        });
        assert!(c.frame(0.016).toggle_view);
        assert!(!c.frame(0.016).toggle_view, "used up; repeats do not count");
    }

    #[test]
    fn f_switches_flying_once_per_press_and_space_jumps_or_rises() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::F, true));
        c.on_event(&InputEvent::Key {
            key: KeyCode::F,
            pressed: true,
            repeat: true,
        });
        assert!(c.frame(0.016).toggle_fly);
        assert!(!c.frame(0.016).toggle_fly, "used up; repeats do not count");
        c.on_event(&key(KeyCode::Space, true));
        c.on_event(&key(KeyCode::ShiftLeft, true));
        let i = c.frame(0.016);
        assert!(
            i.jump && i.boost && i.sprint,
            "shift sprints and flies faster"
        );
        assert_eq!(i.movement.y, 1.0);
        c.on_event(&key(KeyCode::Space, false));
        c.on_event(&key(KeyCode::ControlLeft, true));
        let i = c.frame(0.016);
        assert_eq!(i.movement.y, -1.0);
        assert!(i.crouch, "ctrl crouches and sinks");
    }

    #[test]
    fn the_gamepad_moves_looks_jumps_and_switches_flying() {
        let mut c = PlayControls::default();
        let pad = GamepadId(0);
        let axis = |axis, value| InputEvent::GamepadAxis { pad, axis, value };
        c.on_event(&axis(GamepadAxis::LeftStickY, 1.0));
        c.on_event(&axis(GamepadAxis::LeftStickX, -0.5));
        c.on_event(&axis(GamepadAxis::RightStickX, 1.0));
        c.on_event(&axis(GamepadAxis::RightStickY, 1.0));
        c.on_event(&InputEvent::GamepadButton {
            pad,
            button: GamepadButton::South,
            pressed: true,
        });
        c.on_event(&InputEvent::GamepadButton {
            pad,
            button: GamepadButton::North,
            pressed: true,
        });
        let i = c.frame(0.5);
        assert_eq!(i.movement, Vec3::new(-0.5, 1.0, 1.0));
        assert_eq!(
            i.look,
            Vec2::new(700.0, -700.0),
            "right and up, for half a second"
        );
        assert!(i.jump && i.toggle_fly);
        c.on_event(&InputEvent::GamepadDisconnected(pad));
        let i = c.frame(0.5);
        assert_eq!(
            (i.movement, i.look, i.jump),
            (Vec3::ZERO, Vec2::ZERO, false)
        );
    }

    #[test]
    fn gamepad_east_crouches_and_a_left_stick_click_sprints() {
        let mut c = PlayControls::default();
        let pad = GamepadId(0);
        c.on_event(&InputEvent::GamepadButton {
            pad,
            button: GamepadButton::East,
            pressed: true,
        });
        c.on_event(&InputEvent::GamepadButton {
            pad,
            button: GamepadButton::LeftStick,
            pressed: true,
        });
        let i = c.frame(0.016);
        assert!(i.crouch && i.sprint && i.boost, "{i:?}");
        assert_eq!(i.movement.y, -1.0, "East also sinks while flying");
        c.on_event(&InputEvent::GamepadDisconnected(pad));
        let i = c.frame(0.016);
        assert!(
            !i.crouch && !i.sprint,
            "a disconnect forgets the held buttons"
        );
    }

    #[test]
    fn release_all_forgets_everything() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::W, true));
        c.on_event(&InputEvent::MouseMotion { dx: 9.0, dy: 9.0 });
        c.release_all();
        assert_eq!(c.frame(0.016), PlayInput::default());
    }

    #[test]
    fn the_left_mouse_button_held_is_the_fire_key_and_other_buttons_are_ignored() {
        let mut c = PlayControls::default();
        assert!(!c.fire_held());
        c.on_event(&InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        });
        assert!(c.fire_held());
        // Still held across frames (a level, not an edge-triggered one-shot like `toggle_fly`).
        c.frame(0.016);
        assert!(c.fire_held());
        c.on_event(&InputEvent::MouseButton {
            button: MouseButton::Right,
            pressed: true,
        });
        assert!(c.fire_held(), "the right button is not the fire key");
        c.on_event(&InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        });
        assert!(!c.fire_held());
    }

    #[test]
    fn the_middle_button_or_pad_up_throws_once_per_press() {
        let mut c = PlayControls::default();
        let middle = |pressed| InputEvent::MouseButton {
            button: MouseButton::Middle,
            pressed,
        };
        c.on_event(&middle(true));
        assert!(!c.fire_held(), "not the fire key");
        assert!(c.take_throw_grenade());
        assert!(!c.take_throw_grenade(), "held: no second throw");
        c.on_event(&middle(false));
        assert!(!c.take_throw_grenade());
        c.on_event(&InputEvent::GamepadButton {
            pad: GamepadId(0),
            button: GamepadButton::DPadUp,
            pressed: true,
        });
        assert!(c.take_throw_grenade());
    }

    #[test]
    fn release_all_also_releases_the_fire_key() {
        let mut c = PlayControls::default();
        c.on_event(&InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        });
        c.release_all();
        assert!(!c.fire_held());
    }

    #[test]
    fn the_shoulder_buttons_are_the_weapon_keys_and_no_longer_sprint() {
        let mut c = PlayControls::default();
        let left = Binding::GamepadButton(GamepadButton::LeftBumper);
        let right = Binding::GamepadButton(GamepadButton::RightBumper);
        assert!(c.is_weapon_key(left) && c.is_weapon_key(right));
        c.on_event(&InputEvent::GamepadButton {
            pad: GamepadId(0),
            button: GamepadButton::LeftBumper,
            pressed: true,
        });
        assert!(!c.frame(0.016).sprint);
        assert_eq!(c.weapon_event(right, true, false), None);
        assert_eq!(
            c.weapon_event(right, false, false),
            Some(SwitchRequest::Next)
        );
    }

    #[test]
    fn release_all_keeps_the_weapon_bindings_but_forgets_a_held_next_key() {
        let file = toml::from_str(
            "[actions]
next_weapon = [{ Key = \"N\" }]
",
        )
        .unwrap();
        let keys = WeaponKeys::with_file(&file);
        let mut c = PlayControls::with_weapon_keys(keys);
        let n = Binding::Key(KeyCode::N);
        c.weapon_event(n, true, false);
        c.release_all();
        assert!(c.is_weapon_key(n), "the bindings stay");
        assert_eq!(c.weapon_event(n, false, false), None);
    }
}
