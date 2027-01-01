//! Play controls (T03-037): platform input events in, one [`PlayInput`] per frame out.
//!
//! Which key does what is the [`KeyMap`] of [`crate::controls`] (the standard keys, then the player's profile, then their own `bindings.toml`): W/A/S/D move,
//! Space jumps (rises while flying), Ctrl or C crouches while walking and sinks while flying, Shift sprints while walking and flies faster while flying
//! (T09-007: both are context-sensitive on the same keys, since the walker only does one or the other depending on mode), L switches between walking and flying,
//! E or F uses what is looked at, H turns the view behind the player on and off (T09-222), the middle mouse button (D-pad up on a gamepad) throws a hand
//! grenade, the left button fires and the right one fires the left hand. The mouse looks. Gamepad: the left stick moves, the right stick looks and the buttons
//! are bound like keys. The weapon keys are [`crate::weapon_keys`]'s.

use std::collections::BTreeSet;

use ss2_core::math::{Vec2, Vec3};
use ss2_game::play::PlayInput;
use ss2_game::weapon_switch::SwitchRequest;
use ss2_platform_api::{Binding, GamepadAxis, GamepadId, InputEvent, TouchPhase};
use ss2_ui::accessibility::{HoldMode, HoldToggle};

use crate::controls::{
    ALT_FIRE, CHOOSE_LEFT, CROUCH, FIRE, FLY, GRENADE, InHand, JUMP, KeyMap, LOOK_DOWN, LOOK_LEFT,
    LOOK_RIGHT, LOOK_UP, MOVE_BACKWARD, MOVE_FORWARD, MOVE_LEFT, MOVE_RIGHT, RELOAD, SPRINT,
    THIRD_PERSON, TOGGLE_SPRINT, USE,
};
use crate::weapon_keys::{WeaponInput, WeaponKeys};

/// How fast the look keys turn, in look units (mouse pixels) per second: the original turns the view by 10 radians per second times the profile's sensitivity,
/// a mouse count by 0.01 radian times it, so a held key is 1000 counts a second (T10-097).
pub(crate) const LOOK_KEY_SPEED: f32 = 1000.0;

/// How fast a fully pushed right stick turns: the original feeds each stick direction in as the same 0 to 1 command value as a held look key, so full deflection turns as fast as the key (10 radians a second times the sensitivity, linear in the push, no ramp-up).
pub(crate) const STICK_LOOK_SPEED: f32 = LOOK_KEY_SPEED;

/// The pad the touch controls' stick pretends to be (`app_touch`). Its left stick is kept apart from a real pad's (T03-144):
/// a finger that lifts says "centred" and must not cancel a stick the other hand still holds.
pub(crate) const TOUCH_PAD: GamepadId = GamepadId(u32::MAX);

/// How far an analog trigger must be pulled to count as pressed (T10-115).
const TRIGGER_PRESS: f32 = 0.5;
/// How far it must be let go to count as released again.
const TRIGGER_RELEASE: f32 = 0.3;

/// The key, mouse button or gamepad button an event is about, whether it went down and whether it is a repeat of a held key.
pub(crate) fn binding_of(event: &InputEvent) -> Option<(Binding, bool, bool)> {
    match *event {
        InputEvent::Key {
            key,
            pressed,
            repeat,
        } => Some((Binding::Key(key), pressed, repeat)),
        InputEvent::MouseButton { button, pressed } => {
            Some((Binding::Mouse(button), pressed, false))
        }
        InputEvent::GamepadButton {
            button, pressed, ..
        } => Some((Binding::GamepadButton(button), pressed, false)),
        _ => None,
    }
}

/// Whether `event` shows that a pad is in use (`Some(true)`) or that the keyboard, mouse or screen is
/// (`Some(false)`); `None` says nothing. The mouse moving does not count, so a nudged mouse changes no picture, and nor
/// does a finger that has been on the screen all along.
pub(crate) fn device_of(event: &InputEvent) -> Option<bool> {
    match *event {
        InputEvent::GamepadButton { pressed: true, .. } => Some(true),
        InputEvent::GamepadAxis { value, .. } if value.abs() >= TRIGGER_PRESS => Some(true),
        InputEvent::Key { pressed: true, .. }
        | InputEvent::MouseButton { pressed: true, .. }
        | InputEvent::Scroll { .. }
        | InputEvent::Touch {
            phase: TouchPhase::Started,
            ..
        } => Some(false),
        _ => None,
    }
}

/// Whether the first fire button fires the left hand (T09-891): with a weapon of the player's own choice in `each_hand`,
/// as his option "Flip fire buttons" says with a mouse, and the other way round on a gamepad, where the first button is
/// the right trigger (`docs/re/players-session-classes.md`). The buttons on a screen, which the original has not, are
/// taken as a gamepad's.
pub(crate) fn flips_fire(option: bool, hand: InHand, each_hand: bool) -> bool {
    each_hand && (option == (hand == InHand::Keys))
}

/// A frame's mouse movement `current` after the smoothing: the original averages it with the frame before's `previous` when "Mouse smoothing" is on.
fn smoothed(current: Vec2, previous: Vec2, on: bool) -> Vec2 {
    if on {
        (current + previous) * 0.5
    } else {
        current
    }
}

/// One action the accessibility options let the player hold or toggle (crouch, sprint).
#[derive(Debug)]
struct Latch(HoldMode, HoldToggle);

impl Default for Latch {
    fn default() -> Self {
        Self(HoldMode::Hold, HoldToggle::new(HoldMode::Hold))
    }
}

impl Latch {
    /// Take the option's mode; a change switches the action off.
    fn set_mode(&mut self, mode: HoldMode) {
        if self.0 != mode {
            self.0 = mode;
            self.1.set_mode(mode);
        }
    }

    /// This frame's button state; whether the action is on. `tapped`: the button went down and up again since the last frame
    /// (T08-182), which switches a toggled action and is no hold.
    fn update(&mut self, down: bool, tapped: bool) -> bool {
        if tapped && self.0 == HoldMode::Toggle {
            self.1.update(false);
            self.1.update(true);
        }
        self.1.update(down)
    }

    /// Switch it off (keeps the mode).
    fn cancel(&mut self) {
        self.1.cancel();
    }
}

/// The actions that ask for one thing each (a shot, a jump) and so must not be lost to a press that is shorter than a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tapped {
    fire: bool,
    alt_fire: bool,
    jump: bool,
}

/// What is held and what happened since the last frame.
#[derive(Debug, Default)]
pub(crate) struct PlayControls {
    /// The crouch and sprint options' hold-or-toggle state.
    crouch_latch: Latch,
    sprint_latch: Latch,
    keys: KeyMap,
    /// The keys and buttons that are down.
    held: BTreeSet<Binding>,
    /// The keys and buttons that went down since the last frame, held still or not (T03-107): one that went up again before
    /// the frame read the keys would be lost, and with it the shot or the jump it asked for. Ages out in [`Self::frame`].
    pressed_since_frame: BTreeSet<Binding>,
    /// What was tapped (down and up again between two frames) and counts as held for the frame just taken.
    tapped: Tapped,
    /// The two fire buttons change places ([`Self::set_flip_fire`]).
    flip_fire: bool,
    /// The two fire keys of a recording that is played ([`Self::set_recorded_fire`]).
    recorded_fire: Option<[bool; 2]>,
    look: Vec2,
    /// Average each frame's mouse movement with the frame before's (the options' "Mouse smoothing"); [`Self::set_mouse_smoothing`].
    smoothing: bool,
    /// The mouse movement of the last frame, for the smoothing.
    previous_look: Vec2,
    left_stick: Vec2,
    /// The stick of the touch controls (T03-144), added to the pad's.
    touch_stick: Vec2,
    right_stick: Vec2,
    toggle_fly: bool,
    /// The use key was pressed since the last frame.
    use_object: bool,
    /// The hand grenade button was pressed since it was last taken (T09-206).
    throw_grenade: bool,
    /// The reload key was pressed since it was last taken (T09-892).
    reload: bool,
    /// The sprint switch's key was pressed since it was last taken (T09-892).
    sprint_switched: bool,
    /// The co-op mark key was pressed since it was last taken (T09-012).
    ping: bool,
    /// The chat key was pressed since it was last taken (T10-014b).
    chat: bool,
    /// The "3rd person view" key was pressed since the last frame (T09-222).
    toggle_view: bool,
    /// The weapon keys (T09-186), which survive [`Self::release_all`].
    weapons: WeaponInput,
    /// The touch controls' sprint switch is on (T03-105): it stays so until it is tapped again, whatever is let go meanwhile.
    touch_sprint: bool,
    /// The touch controls' left hand switch is on: as if the choose-left-weapon key were held.
    touch_choose_left: bool,
    /// The touch controls' score table is up (T03-161): until the button is tapped again, or a menu opens.
    touch_scores: bool,
}

impl PlayControls {
    /// Controls with these bindings.
    pub(crate) fn with_keys(keys: KeyMap) -> Self {
        Self {
            weapons: WeaponInput::new(WeaponKeys::from_map(keys.action_map().clone())),
            keys,
            ..Self::default()
        }
    }

    /// The bindings in force.
    pub(crate) fn keys(&self) -> &KeyMap {
        &self.keys
    }

    /// Use other bindings from now on (the player rebound a key); what is held is forgotten.
    pub(crate) fn set_keys(&mut self, keys: KeyMap) {
        *self = Self::with_keys(keys);
    }

    /// Whether `binding` is bound to `action`.
    pub(crate) fn is_bound(&self, action: &str, binding: Binding) -> bool {
        self.keys.has(action, binding)
    }

    /// Whether the analog trigger `axis` counts as pressed.
    pub(crate) fn trigger_down(&self, axis: GamepadAxis) -> bool {
        self.held.contains(&Binding::GamepadAxis {
            axis,
            positive: true,
        })
    }

    /// [`Self::release_all`], except that a pulled trigger stays pulled: it tells of every small movement, so the next one would
    /// count as a new pull (T10-211).
    pub(crate) fn release_all_but_triggers(&mut self) {
        let pulled: Vec<Binding> = [GamepadAxis::LeftTrigger, GamepadAxis::RightTrigger]
            .into_iter()
            .filter(|axis| self.trigger_down(*axis))
            .map(|axis| Binding::GamepadAxis {
                axis,
                positive: true,
            })
            .collect();
        self.release_all();
        self.held.extend(pulled);
    }

    fn action_held(&self, action: &str) -> bool {
        self.keys
            .bindings(action)
            .iter()
            .any(|b| self.held.contains(b))
    }

    /// What one press of `binding` asks for once, however long it stays down.
    fn pressed_once(&mut self, binding: Binding) {
        if self.keys.has(FLY, binding) {
            self.toggle_fly = true;
        }
        if self.keys.has(USE, binding) {
            self.use_object = true;
        }
        if self.keys.has(THIRD_PERSON, binding) {
            self.toggle_view = true;
        }
        if self.keys.has(GRENADE, binding) {
            self.throw_grenade = true;
        }
        if self.keys.has(RELOAD, binding) {
            self.reload = true;
        }
        if self.keys.has(TOGGLE_SPRINT, binding) {
            self.sprint_switched = true;
        }
        if self.keys.has(crate::controls::PING, binding) {
            self.ping = true;
        }
        if self.keys.has(crate::controls::CHAT, binding) {
            self.chat = true;
        }
    }

    /// Follow a stick of the pad. The app does so in menus too: a pad says where a stick is only when it moves, so one
    /// held through a pause would stand still after it.
    pub(crate) fn follow_stick(&mut self, event: &InputEvent) {
        let InputEvent::GamepadAxis { pad, axis, value } = *event else {
            return;
        };
        let value = if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        match axis {
            GamepadAxis::LeftStickX if pad == TOUCH_PAD => self.touch_stick.x = value,
            GamepadAxis::LeftStickY if pad == TOUCH_PAD => self.touch_stick.y = value,
            GamepadAxis::LeftStickX => self.left_stick.x = value,
            GamepadAxis::LeftStickY => self.left_stick.y = value,
            GamepadAxis::RightStickX => self.right_stick.x = value,
            GamepadAxis::RightStickY => self.right_stick.y = value,
            _ => {}
        }
    }

    /// Take one input event.
    pub(crate) fn on_event(&mut self, event: &InputEvent) {
        if let Some((binding, pressed, repeat)) = binding_of(event) {
            if pressed {
                if !repeat && !self.held.contains(&binding) {
                    self.pressed_once(binding);
                    self.pressed_since_frame.insert(binding);
                }
                self.held.insert(binding);
            } else {
                self.held.remove(&binding);
            }
            return;
        }
        match *event {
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
                self.follow_stick(event);
                match axis {
                    GamepadAxis::LeftTrigger | GamepadAxis::RightTrigger => {
                        // T10-115: a trigger is a button that is down while it is pulled far enough
                        // (with a gap so it does not chatter at the edge).
                        let binding = Binding::GamepadAxis {
                            axis,
                            positive: true,
                        };
                        let down = self.held.contains(&binding);
                        if value >= TRIGGER_PRESS || (down && value > TRIGGER_RELEASE) {
                            if !down {
                                self.pressed_once(binding);
                                self.pressed_since_frame.insert(binding);
                            }
                            self.held.insert(binding);
                        } else {
                            self.held.remove(&binding);
                        }
                    }
                    _ => {}
                }
            }
            InputEvent::GamepadDisconnected(_) => {
                self.left_stick = Vec2::ZERO;
                self.right_stick = Vec2::ZERO;
                self.held.retain(|b| {
                    !matches!(b, Binding::GamepadButton(_) | Binding::GamepadAxis { .. })
                });
            }
            _ => {}
        }
    }

    /// T08-025b: the fire and the alternative fire key of a recording that is played, in place of the player's own; `None` in a
    /// live game.
    pub(crate) fn set_recorded_fire(&mut self, held: Option<[bool; 2]>) {
        self.recorded_fire = held;
    }

    /// The fire key, held (T09-036); with a weapon of the player's choice in each hand, the button of the right one.
    pub(crate) fn fire_held(&self) -> bool {
        self.fire_buttons()[usize::from(self.flip_fire)]
    }

    /// The alternative fire key, held; with a weapon of the player's choice in each hand, the button of the left one.
    pub(crate) fn alt_fire_held(&self) -> bool {
        self.fire_buttons()[usize::from(!self.flip_fire)]
    }

    /// The first and the second fire button.
    fn fire_buttons(&self) -> [bool; 2] {
        if let Some(held) = self.recorded_fire {
            // As the buttons say it before the flip.
            return if self.flip_fire {
                [held[1], held[0]]
            } else {
                held
            };
        }
        [
            self.action_held(FIRE) || self.tapped.fire,
            self.action_held(ALT_FIRE) || self.tapped.alt_fire,
        ]
    }

    /// Whether the two fire buttons change places now ([`flips_fire`]): said before each frame, so that the weapons in
    /// hand and what a co-op host is told (which hand fires) agree.
    pub(crate) fn set_flip_fire(&mut self, on: bool) {
        self.flip_fire = on;
    }

    /// Whether the hand grenade button was pressed since the last call. One press, one throw:
    /// holding it does nothing more.
    pub(crate) fn take_throw_grenade(&mut self) -> bool {
        std::mem::take(&mut self.throw_grenade)
    }

    /// Whether the reload key was pressed since the last call (T09-892).
    pub(crate) fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload)
    }

    /// The key of the sprint switch (T09-892): when it was pressed since the last call and this game lets a player sprint
    /// (`enabled`), the switch goes over, and this says whether Sam now sprints without the key.
    pub(crate) fn take_sprint_switched(&mut self, enabled: bool) -> Option<bool> {
        if !std::mem::take(&mut self.sprint_switched) || !enabled {
            return None;
        }
        self.switch_touch_sprint();
        Some(self.touch_sprint)
    }

    /// Whether the co-op mark key was pressed since the last call (T09-012).
    pub(crate) fn take_ping(&mut self) -> bool {
        std::mem::take(&mut self.ping)
    }

    /// Whether the chat key was pressed since the last call (T10-014b).
    pub(crate) fn take_chat(&mut self) -> bool {
        std::mem::take(&mut self.chat)
    }

    /// The co-op scoreboard key, held (T08-048), or the touch controls' switch for it.
    pub(crate) fn scoreboard_held(&self) -> bool {
        self.touch_scores || self.action_held(crate::controls::SCOREBOARD)
    }

    /// Set the touch controls' switch for the score table (T03-161).
    pub(crate) fn set_touch_scores(&mut self, on: bool) {
        self.touch_scores = on;
    }

    /// Whether the touch controls' score table is up.
    pub(crate) fn touch_scores(&self) -> bool {
        self.touch_scores
    }

    /// The choose-left-weapon key, held, or the touch controls' switch for it.
    pub(crate) fn choose_left_held(&self) -> bool {
        self.touch_choose_left || self.action_held(CHOOSE_LEFT)
    }

    /// The combo weapons key or button, held (T10-206).
    pub(crate) fn toggle_dual_held(&self) -> bool {
        self.action_held(crate::controls::TOGGLE_DUAL)
    }

    /// The touch controls' sprint button was tapped, or the key of the same switch was pressed (T09-892).
    pub(crate) fn switch_touch_sprint(&mut self) {
        self.touch_sprint = !self.touch_sprint;
    }

    /// Whether the touch controls' sprint switch is on.
    pub(crate) fn touch_sprint(&self) -> bool {
        self.touch_sprint
    }

    /// Set the touch controls' left hand switch.
    pub(crate) fn set_touch_choose_left(&mut self, on: bool) {
        self.touch_choose_left = on;
    }

    /// Whether the touch controls' left hand switch is on.
    pub(crate) fn touch_choose_left(&self) -> bool {
        self.touch_choose_left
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

    /// Forget the mouse's movement and the single presses that gathered; what is held stays held.
    pub(crate) fn forget_presses(&mut self) {
        self.pressed_since_frame.clear();
        self.tapped = Tapped::default();
        self.look = Vec2::ZERO;
        self.previous_look = Vec2::ZERO;
        self.toggle_fly = false;
        self.toggle_view = false;
        self.use_object = false;
        self.throw_grenade = false;
        self.reload = false;
        self.sprint_switched = false;
        self.ping = false;
        self.chat = false;
        self.weapons.release_all();
    }

    /// Forget everything held (pausing, losing focus). The sticks stay where they are: they are not pressed again.
    pub(crate) fn release_all(&mut self) {
        let mut weapons = std::mem::take(&mut self.weapons);
        weapons.release_all();
        let (mut crouch_latch, mut sprint_latch) = (
            std::mem::take(&mut self.crouch_latch),
            std::mem::take(&mut self.sprint_latch),
        );
        crouch_latch.cancel();
        sprint_latch.cancel();
        let keys = std::mem::take(&mut self.keys);
        let smoothing = self.smoothing;
        *self = Self {
            weapons,
            keys,
            smoothing,
            crouch_latch,
            sprint_latch,
            left_stick: self.left_stick,
            touch_stick: self.touch_stick,
            right_stick: self.right_stick,
            touch_sprint: self.touch_sprint,
            ..Self::default()
        };
    }

    /// The accessibility options' hold-or-toggle modes for crouch and sprint: in toggle mode a press switches the action and releasing keeps it.
    pub(crate) fn set_hold_modes(&mut self, crouch: HoldMode, sprint: HoldMode) {
        self.crouch_latch.set_mode(crouch);
        self.sprint_latch.set_mode(sprint);
    }

    /// Whether the mouse's movement is averaged with the last frame's from now on (T10-097).
    pub(crate) fn set_mouse_smoothing(&mut self, on: bool) {
        self.smoothing = on;
    }

    fn held_axis(&self, action: &str) -> f32 {
        if self.action_held(action) { 1.0 } else { 0.0 }
    }

    /// This frame's input after `dt` seconds; the look and the fly switch are used up.
    pub(crate) fn frame(&mut self, dt: f32) -> PlayInput {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        // T03-107: a key that went down and up again since the last frame was down for part of it. A shot or a jump asks for
        // one thing, so such a tap counts; walking is read as it is (a tap is a short step, as likely too short as too long).
        let tapped = |this: &Self, action: &str| {
            !this.action_held(action)
                && (this.keys.bindings(action).iter()).any(|b| this.pressed_since_frame.contains(b))
        };
        self.tapped = Tapped {
            fire: tapped(self, FIRE),
            alt_fire: tapped(self, ALT_FIRE),
            jump: tapped(self, JUMP),
        };
        let (crouch_tapped, sprint_tapped) = (tapped(self, CROUCH), tapped(self, SPRINT));
        self.pressed_since_frame.clear();
        let keys_x = self.held_axis(MOVE_RIGHT) - self.held_axis(MOVE_LEFT);
        let keys_z = self.held_axis(MOVE_FORWARD) - self.held_axis(MOVE_BACKWARD);
        let up = self
            .held_axis(JUMP)
            .max(f32::from(u8::from(self.tapped.jump)));
        // The same "crouch or sink" key(s) serve both roles, walking or flying (T09-007 module docs).
        let down = if (self.crouch_latch).update(self.action_held(CROUCH), crouch_tapped) {
            1.0
        } else {
            0.0
        };
        let mut movement = Vec3::new(
            keys_x + self.left_stick.x + self.touch_stick.x,
            up - down,
            keys_z + self.left_stick.y + self.touch_stick.y,
        );
        movement.x = movement.x.clamp(-1.0, 1.0);
        movement.z = movement.z.clamp(-1.0, 1.0);
        // The same "sprint or fly faster" key(s) serve both roles (T09-007 module docs).
        let mut faster = (self.sprint_latch).update(self.action_held(SPRINT), sprint_tapped);
        // A toggled sprint ends when the player stops moving.
        if faster
            && self.sprint_latch.0 == HoldMode::Toggle
            && movement.x == 0.0
            && movement.z == 0.0
        {
            self.sprint_latch.cancel();
            faster = false;
        }
        // The switch on the touch screen shows that it is on, so it waits for the player to move again.
        let faster = faster || self.touch_sprint;
        // Stick up (positive) looks up, which is a negative look.y.
        let stick = Vec2::new(self.right_stick.x, -self.right_stick.y) * STICK_LOOK_SPEED * dt;
        // T10-097: the look keys (right and down are positive).
        let look_keys = Vec2::new(
            self.held_axis(LOOK_RIGHT) - self.held_axis(LOOK_LEFT),
            self.held_axis(LOOK_DOWN) - self.held_axis(LOOK_UP),
        ) * LOOK_KEY_SPEED
            * dt;
        let raw = std::mem::take(&mut self.look);
        let mouse = smoothed(raw, self.previous_look, self.smoothing);
        self.previous_look = raw;
        PlayInput {
            movement,
            look: mouse + look_keys + stick,
            jump: up > 0.0,
            crouch: down > 0.0,
            sprint: faster,
            boost: faster,
            toggle_fly: std::mem::take(&mut self.toggle_fly),
            use_object: std::mem::take(&mut self.use_object),
            fire: self.fire_held(),
            alt_fire: self.alt_fire_held(),
            toggle_view: std::mem::take(&mut self.toggle_view),
            ..PlayInput::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_platform_api::{GamepadButton, GamepadId, KeyCode, MouseButton};

    fn key(key: KeyCode, pressed: bool) -> InputEvent {
        InputEvent::Key {
            key,
            pressed,
            repeat: false,
        }
    }

    /// T09-891: which hand each button fires, and that nothing else takes them for one another.
    #[test]
    fn the_fire_buttons_change_places_with_a_weapon_in_each_hand() {
        for hand in [InHand::Keys, InHand::Pad, InHand::Finger] {
            assert!(!flips_fire(true, hand, false) && !flips_fire(false, hand, false));
            let mouse = hand == InHand::Keys;
            assert_eq!(flips_fire(true, hand, true), mouse, "{hand:?}");
            assert_eq!(flips_fire(false, hand, true), !mouse, "{hand:?}");
        }
        let mut c = PlayControls::with_keys(KeyMap::standard());
        let button = |button, pressed| InputEvent::MouseButton { button, pressed };
        c.on_event(&button(MouseButton::Left, true));
        assert_eq!((c.fire_held(), c.alt_fire_held()), (true, false));
        c.set_flip_fire(true);
        assert_eq!((c.fire_held(), c.alt_fire_held()), (false, true));
        let input = c.frame(0.016);
        assert_eq!((input.fire, input.alt_fire), (false, true));
        // A tap shorter than a frame is of the same hand.
        c.on_event(&button(MouseButton::Left, false));
        assert!(!c.frame(0.016).alt_fire);
        c.on_event(&button(MouseButton::Right, true));
        c.on_event(&button(MouseButton::Right, false));
        let input = c.frame(0.016);
        assert_eq!((input.fire, input.alt_fire), (true, false));
    }

    /// T09-892: the reload key and the sprint switch, each once a press.
    #[test]
    fn the_reload_and_the_sprint_switch_are_taken_once_a_press() {
        let mut c = PlayControls::with_keys(KeyMap::standard());
        assert!(!c.take_reload() && c.take_sprint_switched(true).is_none());
        c.on_event(&key(KeyCode::R, true));
        assert!(c.take_reload());
        assert!(!c.take_reload(), "held: once");
        c.on_event(&key(KeyCode::X, true));
        c.on_event(&key(KeyCode::X, false));
        assert_eq!(c.take_sprint_switched(true), Some(true));
        assert_eq!(c.take_sprint_switched(true), None);
        assert!(c.frame(0.016).sprint, "on with the key let go");
        c.on_event(&key(KeyCode::X, true));
        assert_eq!(c.take_sprint_switched(true), Some(false));
        assert!(!c.frame(0.016).sprint);
        // In a game without sprinting the key does nothing, then or later.
        c.on_event(&key(KeyCode::X, false));
        c.on_event(&key(KeyCode::X, true));
        assert_eq!(c.take_sprint_switched(false), None);
        assert_eq!(c.take_sprint_switched(true), None);
        assert!(!c.touch_sprint());
        // A press in a menu is no order for the game after it.
        c.on_event(&key(KeyCode::R, false));
        c.on_event(&key(KeyCode::R, true));
        c.on_event(&key(KeyCode::X, false));
        c.on_event(&key(KeyCode::X, true));
        c.forget_presses();
        assert!(!c.take_reload());
        assert_eq!(c.take_sprint_switched(true), None);
    }

    /// T03-105: the sprint switch of the touch controls stays on when the player stops, pauses or lets go of the stick, whatever the
    /// option says of the key; the left hand's does not outlive a pause.
    #[test]
    fn the_touch_switches_stay_on_until_they_are_tapped_again() {
        let mut c = PlayControls::with_keys(KeyMap::standard());
        for mode in [HoldMode::Hold, HoldMode::Toggle] {
            c.set_hold_modes(HoldMode::Hold, mode);
            assert!(!c.frame(0.016).sprint);
            c.switch_touch_sprint();
            assert!(c.frame(0.016).sprint, "standing still too");
            c.release_all();
            assert!(c.frame(0.016).sprint && c.touch_sprint());
            c.switch_touch_sprint();
            assert!(!c.frame(0.016).sprint);
        }
        assert!(!c.choose_left_held());
        c.set_touch_choose_left(true);
        assert!(c.choose_left_held());
        c.release_all();
        assert!(!c.choose_left_held());
    }

    /// T10-104: with crouch and sprint on "toggle", a press keeps the action on after the key is released and a second press ends it; "hold" is as before.
    #[test]
    fn crouch_and_sprint_toggle_when_the_options_say_so() {
        let mut c = PlayControls::with_keys(KeyMap::default());
        let crouch_key = c.keys().bindings(CROUCH)[0];
        let sprint_key = c.keys().bindings(SPRINT)[0];
        let ev = |b: Binding, pressed: bool| match b {
            Binding::Key(code) => key(code, pressed),
            _ => panic!("a key binding"),
        };
        // Hold (the default): released means off.
        c.on_event(&ev(crouch_key, true));
        assert!(c.frame(0.016).crouch);
        c.on_event(&ev(crouch_key, false));
        assert!(!c.frame(0.016).crouch);
        // Toggle.
        c.set_hold_modes(HoldMode::Toggle, HoldMode::Toggle);
        c.on_event(&ev(crouch_key, true));
        assert!(c.frame(0.016).crouch);
        c.on_event(&ev(crouch_key, false));
        assert!(c.frame(0.016).crouch, "still crouched after the release");
        c.on_event(&ev(crouch_key, true));
        assert!(!c.frame(0.016).crouch, "the second press ends it");
        c.on_event(&ev(crouch_key, false));
        // A toggled sprint holds while moving and ends when the player stops.
        let forward = c.keys().bindings(MOVE_FORWARD)[0];
        c.on_event(&ev(forward, true));
        c.on_event(&ev(sprint_key, true));
        assert!(c.frame(0.016).sprint);
        c.on_event(&ev(sprint_key, false));
        assert!(c.frame(0.016).sprint, "kept after the release");
        c.on_event(&ev(forward, false));
        assert!(!c.frame(0.016).sprint, "stopping ends it");
        assert!(!c.frame(0.016).sprint);
    }

    /// T08-182: on "toggle" a tap that is down and up again between two frames switches too; on "hold" it is no hold.
    #[test]
    fn a_tap_shorter_than_a_frame_switches_a_toggled_action() {
        let mut c = PlayControls::with_keys(KeyMap::default());
        let bound = |c: &PlayControls, action: &str| match c.keys().bindings(action)[0] {
            Binding::Key(code) => code,
            _ => panic!("a key binding"),
        };
        let (crouch, sprint) = (bound(&c, CROUCH), bound(&c, SPRINT));
        let forward = bound(&c, MOVE_FORWARD);
        let tap = |c: &mut PlayControls, code| {
            c.on_event(&key(code, true));
            c.on_event(&key(code, false));
        };
        tap(&mut c, crouch);
        assert!(!c.frame(0.1).crouch);
        c.set_hold_modes(HoldMode::Toggle, HoldMode::Toggle);
        c.on_event(&key(forward, true));
        for on in [true, false, true] {
            tap(&mut c, crouch);
            tap(&mut c, sprint);
            for _ in 0..2 {
                let input = c.frame(0.1);
                assert_eq!((input.crouch, input.sprint), (on, on));
            }
        }
    }

    /// T10-097: with smoothing a frame's mouse movement is averaged with the frame before's (half now, half next frame); without it, taken as it is.
    #[test]
    fn mouse_smoothing_spreads_a_movement_over_two_frames() {
        let motion = |dx: f32| InputEvent::MouseMotion { dx, dy: 0.0 };
        let mut c = PlayControls::default();
        c.set_mouse_smoothing(true);
        c.on_event(&motion(10.0));
        assert_eq!(c.frame(0.016).look, Vec2::new(5.0, 0.0));
        assert_eq!(c.frame(0.016).look, Vec2::new(5.0, 0.0), "the other half");
        assert_eq!(c.frame(0.016).look, Vec2::ZERO);
        c.set_mouse_smoothing(false);
        c.on_event(&motion(10.0));
        assert_eq!(c.frame(0.016).look, Vec2::new(10.0, 0.0));
        assert_eq!(c.frame(0.016).look, Vec2::ZERO);
    }

    /// T03-107: a press that is down and up again between two frames (a quick click at a low frame rate, or a tap on a key) was lost: the frame
    /// read the keys and found none down. A shot and a jump ask for one thing each, so the frame counts them as held; and only that one frame.
    #[test]
    fn a_tap_shorter_than_a_frame_still_fires_and_jumps_for_one_frame() {
        let mut c = PlayControls::default();
        let fire = InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        };
        let up = InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        };
        c.on_event(&fire);
        c.on_event(&up);
        assert!(!c.action_held(FIRE), "the key is up by the frame");
        let input = c.frame(0.066);
        assert!(input.fire && c.fire_held(), "the tap fires");
        assert!(!c.alt_fire_held() && !input.alt_fire);
        let input = c.frame(0.066);
        assert!(!input.fire && !c.fire_held(), "and fires once");
        // The jump key the same.
        c.on_event(&key(KeyCode::Space, true));
        c.on_event(&key(KeyCode::Space, false));
        let input = c.frame(0.066);
        assert!(input.jump && input.movement.y > 0.0, "the tap jumps");
        assert!(!c.frame(0.066).jump);
        // A key held through the frame is not counted twice, and its release makes no tap.
        c.on_event(&fire);
        assert!(c.frame(0.016).fire);
        assert!(c.frame(0.016).fire);
        c.on_event(&up);
        assert!(!c.frame(0.016).fire);
        // What gathered before the level began (a click at its loading screen) does not shoot in it.
        c.on_event(&fire);
        c.on_event(&up);
        c.forget_presses();
        assert!(!c.frame(0.016).fire);
    }

    /// T10-097: the arrow keys turn the view at a thousand counts a second, right and down positive, and cancel when both of a pair are held.
    #[test]
    fn the_arrow_keys_turn_the_view() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::ArrowRight, true));
        c.on_event(&key(KeyCode::ArrowUp, true));
        let look = c.frame(0.01).look;
        assert!((look - Vec2::new(10.0, -10.0)).length() < 1e-4, "{look:?}");
        c.on_event(&key(KeyCode::ArrowLeft, true));
        assert_eq!(c.frame(0.01).look.x, 0.0, "left and right cancel");
        c.on_event(&key(KeyCode::ArrowRight, false));
        c.on_event(&key(KeyCode::ArrowLeft, false));
        c.on_event(&key(KeyCode::ArrowUp, false));
        c.on_event(&key(KeyCode::ArrowDown, true));
        assert!(c.frame(0.01).look.y > 9.9);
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
    fn l_switches_flying_once_per_press_and_space_jumps_or_rises() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::L, true));
        c.on_event(&InputEvent::Key {
            key: KeyCode::L,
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
            Vec2::new(500.0, -500.0),
            "right and up, for half a second"
        );
        // T10-152: no pad button flies unless the player binds one.
        assert!(i.jump && !i.toggle_fly);
        c.on_event(&InputEvent::GamepadDisconnected(pad));
        let i = c.frame(0.5);
        assert_eq!(
            (i.movement, i.look, i.jump),
            (Vec3::ZERO, Vec2::ZERO, false)
        );
    }

    /// T03-144: the touch stick and a pad's stick are two sticks: a finger that lifts does not centre the pad's.
    #[test]
    fn a_finger_letting_go_does_not_centre_a_stick_the_pad_holds() {
        let axis = |pad, axis, value| InputEvent::GamepadAxis { pad, axis, value };
        let mut c = PlayControls::default();
        c.on_event(&axis(GamepadId(0), GamepadAxis::LeftStickY, 1.0));
        c.on_event(&axis(TOUCH_PAD, GamepadAxis::LeftStickX, 0.5));
        let i = c.frame(0.016);
        assert_eq!((i.movement.x, i.movement.z), (0.5, 1.0));
        c.on_event(&axis(TOUCH_PAD, GamepadAxis::LeftStickX, 0.0));
        c.on_event(&axis(TOUCH_PAD, GamepadAxis::LeftStickY, 0.0));
        let i = c.frame(0.016);
        assert_eq!(
            (i.movement.x, i.movement.z),
            (0.0, 1.0),
            "the pad's stick holds"
        );
        // And the finger alone still walks, to full at most.
        c.on_event(&axis(GamepadId(0), GamepadAxis::LeftStickY, 0.0));
        c.on_event(&axis(TOUCH_PAD, GamepadAxis::LeftStickY, 1.0));
        c.on_event(&axis(GamepadId(0), GamepadAxis::LeftStickY, 1.0));
        assert_eq!(c.frame(0.016).movement.z, 1.0);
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
    fn forgetting_the_presses_drops_movement_and_one_shots_and_keeps_what_is_held() {
        let mut c = PlayControls::default();
        c.on_event(&key(KeyCode::W, true));
        c.on_event(&key(KeyCode::E, true));
        c.on_event(&key(KeyCode::H, true));
        c.on_event(&InputEvent::MouseMotion { dx: 9.0, dy: 9.0 });
        c.forget_presses();
        assert!(!c.take_throw_grenade());
        let input = c.frame(0.016);
        assert_eq!(input.look, Vec2::ZERO);
        assert!(!input.use_object && !input.toggle_view);
        assert_eq!(input.movement.z, 1.0, "the held key still walks");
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
    fn the_right_trigger_fires_the_left_trigger_fires_the_left_hand() {
        let mut c = PlayControls::default();
        let pad = GamepadId(0);
        let pull = |axis, value| InputEvent::GamepadAxis { pad, axis, value };
        c.on_event(&pull(GamepadAxis::RightTrigger, 0.4));
        assert!(!c.fire_held(), "a light touch does not fire");
        c.on_event(&pull(GamepadAxis::RightTrigger, 0.8));
        assert!(c.fire_held());
        assert!(!c.alt_fire_held());
        c.on_event(&pull(GamepadAxis::RightTrigger, 0.4));
        assert!(
            c.fire_held(),
            "held until it is let go below the release point"
        );
        c.on_event(&pull(GamepadAxis::RightTrigger, 0.1));
        assert!(!c.fire_held());
        c.on_event(&pull(GamepadAxis::LeftTrigger, 1.0));
        assert!(c.alt_fire_held());
        c.on_event(&InputEvent::GamepadDisconnected(pad));
        assert!(!c.alt_fire_held(), "a pad that goes away lets go");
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
        let keys = KeyMap::standard().with_file(&file);
        let mut c = PlayControls::with_keys(keys);
        let n = Binding::Key(KeyCode::N);
        c.weapon_event(n, true, false);
        c.release_all();
        assert!(c.is_weapon_key(n), "the bindings stay");
        assert_eq!(c.weapon_event(n, false, false), None);
    }

    #[test]
    fn a_button_or_a_pull_means_a_pad_and_a_key_or_click_does_not() {
        let pad = GamepadId(0);
        let button = |pressed| InputEvent::GamepadButton {
            pad,
            button: GamepadButton::South,
            pressed,
        };
        let axis = |value| InputEvent::GamepadAxis {
            pad,
            axis: GamepadAxis::LeftStickX,
            value,
        };
        assert_eq!(device_of(&button(true)), Some(true));
        assert_eq!(device_of(&button(false)), None);
        assert_eq!(device_of(&axis(-0.9)), Some(true));
        assert_eq!(device_of(&axis(0.1)), None, "a resting stick");
        assert_eq!(device_of(&key(KeyCode::W, true)), Some(false));
        assert_eq!(
            device_of(&InputEvent::MouseMotion { dx: 3.0, dy: 0.0 }),
            None
        );
        let wheel = InputEvent::Scroll { dx: 0.0, dy: 1.0 };
        assert_eq!(device_of(&wheel), Some(false));
    }

    #[test]
    fn a_trigger_bound_to_a_single_press_action_asks_once_a_pull() {
        let trigger = Binding::GamepadAxis {
            axis: GamepadAxis::RightTrigger,
            positive: true,
        };
        let keys = KeyMap::standard().with_rows(|id| {
            (id == crate::controls::pad_row_id(GRENADE) || id == crate::controls::pad_row_id(USE))
                .then(|| "Right Trigger".to_owned())
        });
        assert!(keys.has(GRENADE, trigger) && keys.has(USE, trigger));
        let mut controls = PlayControls::with_keys(keys);
        let mut pull = |value| {
            controls.on_event(&InputEvent::GamepadAxis {
                pad: GamepadId(0),
                axis: GamepadAxis::RightTrigger,
                value,
            });
            (
                controls.take_throw_grenade(),
                std::mem::take(&mut controls.use_object),
            )
        };
        assert_eq!(pull(0.9), (true, true));
        assert_eq!(pull(1.0), (false, false), "held");
        assert_eq!(pull(0.0), (false, false));
        assert_eq!(pull(0.9), (true, true), "pulled again");
    }
}
