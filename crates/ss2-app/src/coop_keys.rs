//! The keys a co-op player presses that are not part of [`ss2_game::play::PlayInput`] (T08-043): a weapon
//! choice and the hand grenade. The single-player path reads these keys as events; the net input is a state
//! sent every tick, so a press is held for a short while ([`HOLD`]) and the host acts on its rising edge.

use ss2_game::coop::{NetInput, pressed};
use ss2_game::weapon_switch::SwitchRequest;

/// How long a press stays in the input, in seconds (a few ticks, so one lost packet does not eat it).
const HOLD: f32 = 0.12;

const NEXT: u8 = 250;
const PREVIOUS: u8 = 251;
const LAST: u8 = 252;
const BEST: u8 = 253;

/// The [`NetInput::weapon`] code of a switch request (`0` for one that cannot be sent).
#[must_use]
pub fn code_of(req: SwitchRequest) -> u8 {
    match req {
        SwitchRequest::Slot(n @ 1..=9) => n,
        SwitchRequest::Next => NEXT,
        SwitchRequest::Previous => PREVIOUS,
        SwitchRequest::Last => LAST,
        SwitchRequest::Best => BEST,
        SwitchRequest::Slot(_) | SwitchRequest::Index(_) => 0,
    }
}

/// The switch request a [`NetInput::weapon`] code stands for.
#[must_use]
pub fn request_of(code: u8) -> Option<SwitchRequest> {
    match code {
        1..=9 => Some(SwitchRequest::Slot(code)),
        NEXT => Some(SwitchRequest::Next),
        PREVIOUS => Some(SwitchRequest::Previous),
        LAST => Some(SwitchRequest::Last),
        BEST => Some(SwitchRequest::Best),
        _ => None,
    }
}

/// The presses of the last moments.
#[derive(Default)]
pub struct CoopKeys {
    weapon: u8,
    weapon_left: f32,
    grenade_left: f32,
    /// T08-075: how long the camera skip stays in the input.
    skip_left: f32,
    /// T09-012: how long the mark key stays in the input.
    ping_left: f32,
    /// T08-070: the fire sequence of the predicted grenade of the press, until the input that carries the press took it.
    grenade_seq: u8,
}

impl CoopKeys {
    /// A weapon key or the wheel asked for `req`.
    pub fn note_switch(&mut self, req: SwitchRequest) {
        let code = code_of(req);
        if code != 0 {
            self.weapon = code;
            self.weapon_left = HOLD;
        }
    }

    /// The grenade key went down.
    ///
    /// `seq` is the fire sequence of the grenade this client predicted for the press (`0`: none); the input that first
    /// carries the press carries it too, for the host to stamp its grenade with (T08-070).
    pub fn note_grenade(&mut self, seq: u8) {
        self.grenade_left = HOLD;
        self.grenade_seq = seq;
    }

    /// T08-075: the fire key went down while the host's camera sequence plays.
    pub fn note_skip(&mut self) {
        self.skip_left = HOLD;
    }

    /// T09-012: the key that marks a place for the team went down.
    pub fn note_ping(&mut self) {
        self.ping_left = HOLD;
    }

    /// Age the presses by `dt` and write what is still held into `input`.
    pub fn apply(&mut self, input: &mut NetInput, dt: f32) {
        if self.weapon_left > 0.0 {
            input.weapon = self.weapon;
            self.weapon_left -= dt;
        }
        if self.grenade_left > 0.0 {
            input.pressed |= pressed::GRENADE;
            if self.grenade_seq != 0 {
                input.fire_seq = std::mem::take(&mut self.grenade_seq);
            }
            self.grenade_left -= dt;
        }
        if self.skip_left > 0.0 {
            input.pressed |= pressed::SKIP_CAMERA;
            self.skip_left -= dt;
        }
        if self.ping_left > 0.0 {
            input.pressed |= pressed::PING;
            self.ping_left -= dt;
        }
    }
}

/// Whether `bit` of `now` is down and was not in `before`.
#[must_use]
pub fn rising(before: u16, now: u16, bit: u16) -> bool {
    now & bit != 0 && before & bit == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for req in [
            SwitchRequest::Slot(1),
            SwitchRequest::Slot(9),
            SwitchRequest::Next,
            SwitchRequest::Previous,
            SwitchRequest::Last,
            SwitchRequest::Best,
        ] {
            assert_eq!(request_of(code_of(req)), Some(req));
        }
        assert_eq!(code_of(SwitchRequest::Slot(0)), 0);
        assert_eq!(request_of(0), None);
    }

    #[test]
    fn a_press_is_held_a_short_while() {
        let mut keys = CoopKeys::default();
        keys.note_switch(SwitchRequest::Slot(4));
        keys.note_grenade(0);
        let mut input = NetInput::default();
        keys.apply(&mut input, 0.05);
        assert_eq!(input.weapon, 4);
        assert_eq!(input.pressed, pressed::GRENADE);
        let mut later = NetInput::default();
        keys.apply(&mut later, 0.05);
        keys.apply(&mut later, 0.05);
        let mut gone = NetInput::default();
        keys.apply(&mut gone, 0.05);
        assert_eq!(gone.weapon, 0);
        assert_eq!(gone.pressed, 0);
    }

    #[test]
    fn a_camera_skip_is_held_a_short_while() {
        let mut keys = CoopKeys::default();
        keys.note_skip();
        let mut input = NetInput::default();
        keys.apply(&mut input, 0.05);
        assert_eq!(input.pressed, pressed::SKIP_CAMERA);
        keys.apply(&mut NetInput::default(), 0.05);
        keys.apply(&mut NetInput::default(), 0.05);
        let mut gone = NetInput::default();
        keys.apply(&mut gone, 0.05);
        assert_eq!(gone.pressed, 0);
    }

    #[test]
    fn rising_edge() {
        assert!(rising(0, pressed::GRENADE, pressed::GRENADE));
        assert!(!rising(
            pressed::GRENADE,
            pressed::GRENADE,
            pressed::GRENADE
        ));
    }
}
