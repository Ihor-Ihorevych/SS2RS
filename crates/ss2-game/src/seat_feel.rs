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
//! **Water** (T08-065): how deep a body stands in water is read from the level's own water boxes at its
//! feet (nothing is replicated for it), and goes through the same rules as the walker's: a step in
//! shallow water splashes at the surface, deeper it is silent ([`crate::fluids::step_in`]), going
//! under and coming up play `DiveIn`, `DiveOut` and the inhale, and a body under water blows bubbles
//! ([`crate::fluids::Breath`], the same clock as the local player's).
//!
//! Stand-ins: the surface under the feet is read from the level by the app; a jump is a leaving of
//! the ground with an upward speed, a ledge walked off is silent as the local one's is; a jump out of
//! the water is not told from a jump, the dive sounds wait [`WATER_GAP`] seconds between two, so a body
//! bobbing at the surface does not chatter.
//!
//! Presentation only.

use ss2_core::math::Vec3;
use ss2_physics::stride::Feet;

use crate::fluids::{Breath, PLAYER_BREATH_SECONDS, StepIn, Wading, step_in};
use crate::world_sounds::{Jump, PlayerVoice, VoiceStep};

/// The least time, seconds, between two dive sounds of one body.
pub const WATER_GAP: f32 = 0.8;

/// The least upward speed, metres per second, with which leaving the ground counts as a jump.
pub const JUMP_SPEED: f32 = 2.0;
/// More of a body than this under water is swimming, which has no jump cry and no landing.
const SWIM_FROM: f32 = 0.5;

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
    /// Where it looks, radians.
    pub yaw: f32,
    /// Whether it crouches.
    pub crouched: bool,
    /// Whether it stands on the ground.
    pub grounded: bool,
    /// Whether it lives and walks (not flying, not dead).
    pub walking: bool,
    /// How deep in water the feet stand, if they do.
    pub wading: Option<Wading>,
}

/// What a body did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatSounds {
    /// Feet put down on the ground: where.
    pub steps: [Option<Vec3>; MAX_STEPS],
    /// Feet put down in shallow water: where (at the surface).
    pub splashes: [Option<Vec3>; MAX_STEPS],
    /// The scheme events of the dive: going under, coming up (with the inhale), bubbles.
    pub water: [Option<&'static str>; 2],
    /// The scheme event of a jump or a landing, when there is one.
    pub voice: Option<&'static str>,
}

/// The state of one other seat's stepping.
#[derive(Clone, Copy, Debug, Default)]
pub struct SeatFeel {
    feet: Feet,
    voice: PlayerVoice,
    was_grounded: bool,
    seen: bool,
    breath: Breath,
    water_idle: f32,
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
        self.water_idle = if first {
            WATER_GAP
        } else {
            self.water_idle + dt
        };
        // The dive: a body first seen under water went under before we looked, silently.
        let ratio = body.wading.map_or(0.0, |w| w.ratio);
        let events = self.breath.step(
            ratio,
            dt,
            PLAYER_BREATH_SECONDS,
            crate::player::NOMINAL_HEALTH,
        );
        if !first && self.water_idle >= WATER_GAP {
            let mut n = 0;
            let mut say = |event: &'static str| {
                if n < out.water.len() {
                    out.water[n] = Some(event);
                    n += 1;
                }
            };
            if events.dived {
                say("DiveIn");
            }
            if let Some(inhale) = events.surfaced {
                say("DiveOut");
                say(inhale.event());
            }
            if events.bubbles {
                say("UnderWaterBubbles");
            }
            if n > 0 {
                self.water_idle = 0.0;
            }
        }
        let jumped = !first && self.was_grounded && !body.grounded && body.velocity.y > JUMP_SPEED;
        // A body first seen is as good as newly born: no landing out of nothing.
        let swimming = ratio > SWIM_FROM;
        out.voice = self.voice.moved(VoiceStep {
            grounded: body.grounded,
            swimming,
            crouched: body.crouched,
            jump: jumped.then_some(if swimming { Jump::Quiet } else { Jump::Loud }),
        });
        self.was_grounded = body.grounded;
        if body.grounded {
            let surface = body.wading.map(|w| w.surface);
            let steps = self.feet.walk(body.velocity, body.yaw, body.crouched, dt);
            for n in 0..steps.min(MAX_STEPS) {
                match step_in(body.wading) {
                    StepIn::Ground => out.steps[n] = Some(body.feet),
                    StepIn::Splash(at) => {
                        out.splashes[n] =
                            Some(Vec3::new(body.feet.x, surface.unwrap_or(at), body.feet.z));
                    }
                    StepIn::Silent => {}
                }
            }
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
            velocity: Vec3::new(0.0, vy, -speed),
            yaw: 0.0,
            crouched: false,
            grounded,
            walking: true,
            wading: None,
        }
    }

    fn wet(ratio: f32) -> SeatBody {
        SeatBody {
            wading: Some(Wading {
                surface: 0.3,
                ratio,
            }),
            ..body(4.5, true, 0.0)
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
        // 4.5 m/s for 2 s is 9 m: six running steps of 1.53 m, give or take the one in flight.
        let n = count(&mut feel, &body(4.5, true, 0.0), 2.0);
        assert!((5..=6).contains(&n), "{n} steps");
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

    #[test]
    fn a_step_in_shallow_water_splashes_at_the_surface_and_a_deep_one_is_silent() {
        let mut feel = SeatFeel::default();
        let (mut ground, mut splash) = (0, 0);
        for _ in 0..120 {
            let s = feel.frame(&wet(0.3), 1.0 / 60.0);
            ground += s.steps.iter().flatten().count();
            for at in s.splashes.iter().flatten() {
                assert_eq!(at.y, 0.3);
                splash += 1;
            }
        }
        assert_eq!((ground, splash > 5), (0, true));
        let mut deep = SeatFeel::default();
        for _ in 0..120 {
            let s = deep.frame(&wet(0.9), 1.0 / 60.0);
            assert!(s.steps.iter().all(Option::is_none));
            assert!(s.splashes.iter().all(Option::is_none));
        }
    }

    #[test]
    fn diving_and_coming_up_are_heard_once_each() {
        let mut feel = SeatFeel::default();
        feel.frame(&body(0.0, true, 0.0), 0.016);
        let mut heard = Vec::new();
        let under = SeatBody {
            wading: Some(Wading {
                surface: 2.0,
                ratio: 1.0,
            }),
            ..body(0.0, true, 0.0)
        };
        heard.extend(feel.frame(&under, 0.016).water.into_iter().flatten());
        assert_eq!(heard, ["DiveIn"]);
        // Coming up at once is held back by the gap, then heard.
        let up = body(0.0, true, 0.0);
        assert!(feel.frame(&up, 0.016).water.iter().all(Option::is_none));
        let mut feel = SeatFeel::default();
        feel.frame(&body(0.0, true, 0.0), 0.016);
        feel.frame(&under, 0.016);
        for _ in 0..60 {
            feel.frame(&under, 0.016);
        }
        let out = feel.frame(&up, 0.016).water;
        assert_eq!(out[0], Some("DiveOut"));
        assert!(out[1].is_some_and(|e| e.starts_with("Inhale")));
    }

    #[test]
    fn a_body_first_seen_under_water_does_not_dive() {
        let mut feel = SeatFeel::default();
        let under = SeatBody {
            wading: Some(Wading {
                surface: 2.0,
                ratio: 1.0,
            }),
            ..body(0.0, true, 0.0)
        };
        assert!(feel.frame(&under, 0.016).water.iter().all(Option::is_none));
    }
}
