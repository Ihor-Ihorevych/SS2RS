//! What another player's body sounds like, derived from what is replicated about it (T08-063).
//!
//! The local player's footsteps, jump and landing come from its own walker ([`crate::play`]'s
//! `hear_walk`: the walker's stride, [`crate::world_sounds::PlayerVoice`]). Another player's walker runs
//! on the host only, and a client sees just its feet, velocity and "on the ground" flag. So **every
//! machine** (host and clients alike) feeds those three things of each other seat through a
//! [`SeatFeel`] each frame, with the same stride as the walker and the same voice rules
//! (`PlayerVoice`), and hears the steps, jump and landing once, at that player's place. Nothing of it
//! crosses the network: no bytes per step.
//!
//! Stand-ins: a step in water is not told from one on ground (the seat's fluid state is not
//! replicated); the surface is read from the level under the feet by the app; a jump is a leaving of
//! the ground with an upward speed, a ledge walked off is silent as the local one's is.
//!
//! Presentation only.

use ss2_core::math::Vec3;
use ss2_physics::controller::WalkConfig;

use crate::world_sounds::PlayerVoice;

/// The least upward speed, metres per second, with which leaving the ground counts as a jump.
pub const JUMP_SPEED: f32 = 2.0;

/// The least horizontal speed at which feet step (the walker's own limit).
const MIN_STEP_SPEED: f32 = 0.05;

/// The longest frame time fed in, seconds (a stall must not make a burst of steps).
const MAX_DT: f32 = 0.1;

/// The most steps one call reports.
const MAX_STEPS: usize = 2;

/// What one body shows this frame.
#[derive(Clone, Copy, Debug)]
pub struct SeatBody {
    /// Where the feet are.
    pub feet: Vec3,
    /// How fast the body moves.
    pub velocity: Vec3,
    /// Whether it stands on the ground.
    pub grounded: bool,
    /// Whether it lives and walks (not flying, not dead).
    pub walking: bool,
}

/// What a body did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatSounds {
    /// Feet put down: where.
    pub steps: [Option<Vec3>; MAX_STEPS],
    /// The scheme event of a jump or a landing, when there is one.
    pub voice: Option<&'static str>,
}

/// The state of one other seat's stepping.
#[derive(Clone, Copy, Debug, Default)]
pub struct SeatFeel {
    phase: f32,
    voice: PlayerVoice,
    was_grounded: bool,
    seen: bool,
}

impl SeatFeel {
    /// One frame of `dt` seconds with `body` as it is now.
    pub fn frame(&mut self, body: &SeatBody, dt: f32) -> SeatSounds {
        let dt = dt.clamp(0.0, MAX_DT);
        let mut out = SeatSounds::default();
        if !body.walking {
            // Dead, flying: nothing to hear, and the next walk starts fresh.
            *self = Self::default();
            return out;
        }
        self.voice.tick(dt);
        let first = !self.seen;
        self.seen = true;
        let jumped = !first && self.was_grounded && !body.grounded && body.velocity.y > JUMP_SPEED;
        // A body first seen in the air is not "landing" later out of nothing: PlayerVoice counts the air time itself.
        out.voice = self.voice.moved(body.grounded, jumped, dt);
        self.was_grounded = body.grounded;
        let speed = Vec3::new(body.velocity.x, 0.0, body.velocity.z).length();
        let stride = WalkConfig::default().footstep_stride;
        if body.grounded && speed > MIN_STEP_SPEED {
            self.phase += speed * dt;
            let mut n = 0;
            while self.phase >= stride && n < MAX_STEPS {
                self.phase -= stride;
                out.steps[n] = Some(body.feet);
                n += 1;
            }
            self.phase = self.phase.min(stride);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(speed: f32, grounded: bool, vy: f32) -> SeatBody {
        SeatBody {
            feet: Vec3::new(1.0, 0.0, 2.0),
            velocity: Vec3::new(speed, vy, 0.0),
            grounded,
            walking: true,
        }
    }

    fn count(feel: &mut SeatFeel, b: &SeatBody, seconds: f32) -> usize {
        let mut n = 0;
        let mut t = 0.0;
        while t < seconds {
            n += feel.frame(b, 1.0 / 60.0).steps.iter().flatten().count();
            t += 1.0 / 60.0;
        }
        n
    }

    #[test]
    fn walking_steps_at_the_walkers_stride() {
        let mut feel = SeatFeel::default();
        // 4.5 m/s for 2 s is 9 m: ten strides of 0.9 m, give or take the frame in flight.
        let n = count(&mut feel, &body(4.5, true, 0.0), 2.0);
        assert!((9..=10).contains(&n), "{n} steps");
        // Twice as fast, twice the steps.
        let mut fast = SeatFeel::default();
        let m = count(&mut fast, &body(9.0, true, 0.0), 2.0);
        assert!(m >= 2 * n - 2, "{m} vs {n}");
    }

    #[test]
    fn standing_or_flying_or_the_air_is_silent() {
        let mut feel = SeatFeel::default();
        assert_eq!(count(&mut feel, &body(0.0, true, 0.0), 1.0), 0);
        assert_eq!(count(&mut feel, &body(5.0, false, 0.0), 1.0), 0);
        let mut dead = body(5.0, true, 0.0);
        dead.walking = false;
        assert_eq!(count(&mut feel, &dead, 1.0), 0);
    }

    #[test]
    fn a_step_is_at_the_feet() {
        let mut feel = SeatFeel::default();
        let b = body(20.0, true, 0.0);
        let at = (0..10)
            .find_map(|_| feel.frame(&b, 0.1).steps[0])
            .expect("a step");
        assert_eq!(at, b.feet);
    }

    #[test]
    fn a_jump_cries_once_and_a_long_fall_cries_on_landing() {
        let mut feel = SeatFeel::default();
        assert_eq!(feel.frame(&body(0.0, true, 0.0), 0.016).voice, None);
        assert_eq!(
            feel.frame(&body(0.0, false, 6.0), 0.016).voice,
            Some("Jump")
        );
        // Still rising: no second cry.
        assert_eq!(feel.frame(&body(0.0, false, 5.0), 0.016).voice, None);
        for _ in 0..40 {
            assert_eq!(feel.frame(&body(0.0, false, -3.0), 0.016).voice, None);
        }
        assert_eq!(feel.frame(&body(0.0, true, 0.0), 0.016).voice, Some("Land"));
        assert_eq!(feel.frame(&body(0.0, true, 0.0), 0.016).voice, None);
    }

    #[test]
    fn a_hop_is_not_a_landing_and_a_slow_rise_is_not_a_jump() {
        let mut feel = SeatFeel::default();
        feel.frame(&body(0.0, true, 0.0), 0.016);
        // Pushed up slowly (a step, a slope): no jump.
        assert_eq!(feel.frame(&body(0.0, false, 0.5), 0.016).voice, None);
        // Back down within a blink: no landing.
        assert_eq!(feel.frame(&body(0.0, true, 0.0), 0.016).voice, None);
    }

    #[test]
    fn a_body_first_seen_in_the_air_does_not_jump() {
        let mut feel = SeatFeel::default();
        assert_eq!(feel.frame(&body(0.0, false, 8.0), 0.016).voice, None);
    }

    #[test]
    fn a_stalled_frame_makes_no_burst_of_steps() {
        let mut feel = SeatFeel::default();
        let s = feel.frame(&body(30.0, true, 0.0), 5.0);
        assert!(s.steps.iter().flatten().count() <= MAX_STEPS);
    }
}
