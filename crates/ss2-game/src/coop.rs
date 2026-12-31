//! The co-op contract (T08-034): the few types the game, the network and the app agree on.
//!
//! Model: **the host decides everything** (enemies, damage, pickups, scripts, progress). A client
//! runs the same [`crate::play::PlaySession`] as a *replica*: no AI, no spawners, no scripts; its
//! world is overwritten by what the host sends, and only the local player is predicted.
//!
//! What crosses the wire between the two is opaque here on purpose: a snapshot and an event are
//! byte blobs that the game encodes and decodes ([`CoopHost::snapshot`],
//! [`CoopReplica::apply_snapshot`]). The network layer may compress, delta and split them, and
//! never looks inside, so the game can change what it replicates without a protocol change
//! elsewhere.

use serde::{Deserialize, Serialize};

/// The most players a session holds.
pub const MAX_PLAYERS: usize = 8;

/// The player limit a host starts with unless told otherwise.
pub const DEFAULT_PLAYERS: usize = 4;

/// The simulation and input rate of a co-op session, steps per second.
pub const TICK_HZ: u32 = 60;

/// How many snapshots a second the host sends to each client.
pub const SNAPSHOT_HZ: u32 = 30;

/// A seat in the session, `0..MAX_PLAYERS`. Slot 0 is the host's own player.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct PlayerSlot(pub u8);

impl PlayerSlot {
    /// The host's own player.
    pub const HOST: Self = Self(0);

    /// The slot as an index.
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// Bits of [`NetInput::buttons`]: keys that are held.
pub mod held {
    /// Jump.
    pub const JUMP: u16 = 1 << 0;
    /// Crouch.
    pub const CROUCH: u16 = 1 << 1;
    /// Sprint.
    pub const SPRINT: u16 = 1 << 2;
    /// Fire.
    pub const FIRE: u16 = 1 << 3;
    /// Secondary fire.
    pub const ALT_FIRE: u16 = 1 << 4;
    /// The player's view is behind him (T08-092): his shots go where that crosshair points.
    pub const THIRD_PERSON: u16 = 1 << 5;
    /// He looks through the sniper rifle's scope (T08-092): its shots do the zoomed damage.
    pub const ZOOMED: u16 = 1 << 6;
    /// His "Auto aim" option is on (T08-092): the host bends his shots as his own screen marks them.
    pub const AUTO_AIM: u16 = 1 << 7;
    /// His [`SPRINT`] counts in the water too (T09-896). A client says so only to a host that said that it knows of it, and an
    /// older host passes over the bit, so both sides always step the same body.
    pub const SPRINTS_IN_WATER: u16 = 1 << 8;
    /// His option "Use auto jump" is off (T09-894). Said under the same condition as [`SPRINTS_IN_WATER`].
    pub const NO_AUTO_JUMP: u16 = 1 << 9;
}

/// Bits of [`NetInput::pressed`]: keys that went down on this tick.
pub mod pressed {
    /// Use.
    pub const USE: u16 = 1 << 0;
    /// Reload.
    pub const RELOAD: u16 = 1 << 1;
    /// Throw a hand grenade.
    pub const GRENADE: u16 = 1 << 2;
    /// Set off a serious bomb.
    pub const BOMB: u16 = 1 << 3;
    /// Respawn (the fire key of a dead player).
    pub const RESPAWN: u16 = 1 << 4;
    /// T08-075: a fire press while a camera sequence plays on this client (the original's `UserBreak` call to the
    /// host): the host breaks the camera as if its own player had pressed fire.
    pub const SKIP_CAMERA: u16 = 1 << 5;
    /// T09-012: mark the place the player looks at for the team.
    pub const PING: u16 = 1 << 6;
}

/// Revision of the bytes of [`NetInput`] on the wire. Raise it (never lower it) when a field or the meaning of a bit
/// changes: it is part of the number the connect handshake carries (T08-080).
pub const INPUT_LAYOUT: u16 = 3;

/// What one player does on one tick, as sent to the host.
///
/// The view is **absolute** (not a mouse delta), so a lost packet cannot turn a player the wrong
/// way, and the host can check it. Movement is quantized so both sides step the same numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetInput {
    /// Right, up, forward; each `-127..=127` for -1 to 1.
    pub movement: [i8; 3],
    /// View yaw, radians.
    pub yaw: f32,
    /// View pitch, radians.
    pub pitch: f32,
    /// [`held`] bits.
    pub buttons: u16,
    /// [`pressed`] bits.
    pub pressed: u16,
    /// The weapon the player has chosen, its index plus one; `0` when he has not said. Sent with every input and not as
    /// a key press, so that the host's hand and the client's cannot part (T08-092).
    pub weapon: u8,
    /// The weapon chosen for the left hand while the hands fire on their own (combo weapons), its index plus one; `0`
    /// when they do not (T08-092).
    pub left_weapon: u8,
    /// The host tick whose world the player was looking at when they fired (lag compensation);
    /// `0` when unknown.
    pub view_tick: u32,
    /// The fire sequence the next shot of the player's weapon carries (T08-067): the host stamps the missiles of a shot it
    /// makes from this input with it, the client matches its own predicted missile by it. `0` for none.
    pub fire_seq: u8,
}

impl NetInput {
    /// Whether the values are ones an honest client can send.
    pub fn is_sane(&self) -> bool {
        self.yaw.is_finite()
            && self.yaw.abs() <= 1.0e6
            && self.pitch.is_finite()
            && self.pitch.abs() <= std::f32::consts::FRAC_PI_2 + 0.01
            && self.movement.iter().all(|m| *m != i8::MIN)
    }
}

/// The host side of a session: what the app calls on the authoritative game.
pub trait CoopHost {
    /// Seats a player and spawns their body. `false` when the slot is taken or out of range.
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool;

    /// Removes a player and their body.
    fn remove_player(&mut self, slot: PlayerSlot);

    /// The host tick the coming [`Self::step`] is (T12-027): the one its snapshots are sent under, and the one clients
    /// name with a shot as what they saw. It goes on over a level change, unlike the steps of a game, which is a new
    /// one for each level. A game that ignores it (the default) must not judge shots by the named tick.
    fn set_host_tick(&mut self, _tick: u32) {}

    /// Steps the whole game one tick with every seated player's input. A seated player with no
    /// entry repeats their last input.
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32);

    /// The state of the world as `viewer` needs it, whole (not a delta).
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8>;

    /// The snapshots of one tick for each of `viewers`, in their order (T08-119). The default asks [`Self::snapshot`] for
    /// each; a game that can make what the snapshots have in common once for all of them does.
    fn snapshots(&self, viewers: &[PlayerSlot]) -> Vec<Vec<u8>> {
        viewers.iter().map(|v| self.snapshot(*v)).collect()
    }

    /// Tells the host game, before each [`Self::snapshot`] of `slot`, which snapshots that client
    /// confirmed (T08-056): `send_tick` is the host tick the coming snapshot is sent under, and
    /// `acked_ticks` are the ticks of the confirmed ones (oldest first). A game that ignores it
    /// (the default) must resend blindly.
    fn set_client_ack(&mut self, _slot: u8, _send_tick: u32, _acked_ticks: &[u32]) {}

    /// The client in `slot` is ready for its stream (T08-013b): its game is built for the level and can take a snapshot.
    /// The next snapshot of that client must be a whole one. A game that ignores it (the default) must make the
    /// first snapshot of a seat whole by itself.
    fn resync_client(&mut self, _slot: u8) {}

    /// Called every tick for a seat whose client is still loading the level (T08-013b): its body stands in the world
    /// and must not be hurt before the player can even see it.
    fn protect_joiner(&mut self, _slot: u8) {}

    /// Nothing has been heard of the client in `slot` for ten seconds (T08-114): what he holds and rides is for the
    /// others to use; his body stays until his seat is given up. May be called again while he is silent.
    fn let_go(&mut self, _slot: PlayerSlot) {}

    /// Whether the player in `slot` is `away` now: his game loads, or nothing was heard of him for some seconds (T08-180).
    /// Called every tick; nobody waits for the vote of one who is.
    fn set_away(&mut self, _slot: PlayerSlot, _away: bool) {}

    /// The player in `slot` said `text` (T10-014b): everybody is told.
    fn say(&mut self, _slot: PlayerSlot, _text: &str) {}

    /// One-shot things that happened since the last call and must reach every client once and in
    /// order (a sound, an effect, a death, a message).
    fn take_events(&mut self) -> Vec<Vec<u8>>;
}

/// The client side of a session: what the app calls on a replica game.
pub trait CoopReplica {
    /// Turns the game into a replica that plays `local`.
    fn become_replica(&mut self, local: PlayerSlot);

    /// Predicts the local player one tick ahead of the host with `input`.
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32);

    /// Applies the host's state of tick `tick`. `acked_input_tick` is the last local input the
    /// host had used by then: later predicted inputs are replayed on top.
    fn apply_snapshot(&mut self, tick: u32, acked_input_tick: u32, bytes: &[u8]);

    /// Applies one host event ([`CoopHost::take_events`]).
    fn apply_event(&mut self, bytes: &[u8]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sane_input_is_accepted_and_a_broken_one_refused() {
        assert!(NetInput::default().is_sane());
        assert!(
            !NetInput {
                yaw: f32::NAN,
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !NetInput {
                pitch: 3.0,
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !NetInput {
                movement: [i8::MIN, 0, 0],
                ..Default::default()
            }
            .is_sane()
        );
    }
}
