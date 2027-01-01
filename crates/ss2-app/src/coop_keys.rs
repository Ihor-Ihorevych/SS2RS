//! The keys a co-op player presses that are not part of [`ss2_game::play::PlayInput`] (T08-043), the hand grenade
//! first, and the weapons he has chosen (T08-092). The single-player path reads these keys as events; the net input is a state
//! sent every tick, so a press is held for a short while ([`HOLD`]) and the host acts on its rising edge.

use ss2_game::coop::{NetInput, pressed};

/// How long a press stays in the input, in seconds (a few ticks, so one lost packet does not eat it).
const HOLD: f32 = 0.12;

/// A weapon as [`NetInput::weapon`] carries it: the index plus one, `0` for none.
#[must_use]
pub fn code_of(weapon: Option<u16>) -> u8 {
    weapon
        .and_then(|w| u8::try_from(w + 1).ok())
        .unwrap_or_default()
}

/// The weapon a [`NetInput::weapon`] code stands for.
#[must_use]
pub fn weapon_of(code: u8) -> Option<u16> {
    code.checked_sub(1).map(u16::from)
}

/// The presses of the last moments.
#[derive(Default)]
pub struct CoopKeys {
    /// The weapon chosen for each hand (T08-092).
    weapons: (u8, u8),
    grenade_left: f32,
    /// T08-075: how long the camera skip stays in the input.
    skip_left: f32,
    /// T09-012: how long the mark key stays in the input.
    ping_left: f32,
    /// T09-892: how long the reload key stays in the input.
    reload_left: f32,
    /// T08-070: the fire sequence of the predicted grenade of the press, until the input that carries the press took it.
    grenade_seq: u8,
}

impl CoopKeys {
    /// What the player has chosen for the right hand, and for the left one while the hands fire on their own
    /// (T08-092). It is sent with every input until something else is chosen.
    pub fn note_weapons(&mut self, right: Option<u16>, left: Option<u16>) {
        self.weapons = (code_of(right), code_of(left));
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

    /// T09-892: the reload key went down.
    pub fn note_reload(&mut self) {
        self.reload_left = HOLD;
    }

    /// T09-012: the key that marks a place for the team went down.
    pub fn note_ping(&mut self) {
        self.ping_left = HOLD;
    }

    /// Whether a press waits to be told.
    #[cfg(test)]
    pub(crate) fn holds_a_press(&self) -> bool {
        self.grenade_left > 0.0 || self.reload_left > 0.0
    }

    /// Age the presses by `dt` and write what is still held into `input`.
    pub fn apply(&mut self, input: &mut NetInput, dt: f32) {
        (input.weapon, input.left_weapon) = self.weapons;
        if self.grenade_left > 0.0 {
            input.pressed |= pressed::GRENADE;
            if self.grenade_seq != 0 {
                input.fire_seq = std::mem::take(&mut self.grenade_seq);
            }
            self.grenade_left -= dt;
        }
        if self.reload_left > 0.0 {
            input.pressed |= pressed::RELOAD;
            self.reload_left -= dt;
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
        for weapon in [None, Some(0), Some(13), Some(31)] {
            assert_eq!(weapon_of(code_of(weapon)), weapon);
        }
        assert_eq!(code_of(None), 0, "what an input with nothing to say holds");
    }

    #[test]
    fn a_press_is_held_a_short_while() {
        let mut keys = CoopKeys::default();
        keys.note_weapons(Some(4), None);
        keys.note_grenade(0);
        let mut input = NetInput::default();
        keys.apply(&mut input, 0.05);
        assert_eq!((input.weapon, input.left_weapon), (5, 0));
        assert_eq!(input.pressed, pressed::GRENADE);
        let mut later = NetInput::default();
        keys.apply(&mut later, 0.05);
        keys.apply(&mut later, 0.05);
        let mut gone = NetInput::default();
        keys.apply(&mut gone, 0.05);
        assert_eq!(gone.weapon, 5, "a choice stays");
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
    fn a_reload_is_held_a_short_while() {
        let mut keys = CoopKeys::default();
        keys.note_reload();
        let mut seen = Vec::new();
        for _ in 0..4 {
            let mut input = NetInput::default();
            keys.apply(&mut input, 0.05);
            seen.push(input.pressed);
        }
        let on = pressed::RELOAD;
        assert_eq!(seen, [on, on, on, 0]);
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
