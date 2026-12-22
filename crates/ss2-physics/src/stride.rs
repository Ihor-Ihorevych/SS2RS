//! How far apart a walking player's footsteps are (T06-047).
//!
//! The original has no stride: a footstep is an event of the move animation, and the animation plays at the player's speed
//! over the speed it is made for (`docs/re/puppet-moving-anim.md`). That makes the way from one step to the next a length of
//! its own for each animation: its speed times its duration over its steps. The lengths here are worked out from the player
//! model's own animations and rounded; where the weapons have their own (1.58 to 1.76 m running) it is one number.

use ss2_core::math::Vec3;

/// The player's body is 0.9 of the size the animations are made for, and so are its steps.
const STRETCH: f32 = 0.9;
/// Below this speed, metres per second, the player walks; from it on he runs.
const RUN: f32 = 2.5;
/// Below this speed nobody walks at all.
const STANDING: f32 = 0.05;
/// How much of a step has passed when the feet start to move (the animations start in the middle of one, roughly).
const START: f32 = 0.5;

/// Metres from one step to the next for a body that moves with `velocity` and looks along `yaw` (0: down -Z).
#[must_use]
pub fn step_length(velocity: Vec3, yaw: f32, crouched: bool) -> f32 {
    let (sin, cos) = yaw.sin_cos();
    let forward = -velocity.x * sin - velocity.z * cos;
    let side = velocity.x * cos - velocity.z * sin;
    let sideways = side.abs() > forward.abs();
    let running = velocity.x * velocity.x + velocity.z * velocity.z >= RUN * RUN;
    let length = match (crouched, sideways, running) {
        (true, false, _) => 0.97,
        (true, true, _) => 0.75,
        (false, true, true) => 1.46,
        (false, false, true) if forward < 0.0 => 1.96,
        (false, false, true) => 1.7,
        (false, false, false) if forward < 0.0 => 0.7,
        // A weapon in the hand; empty hands take shorter steps (1.0).
        (false, _, false) => 1.34,
    };
    length * STRETCH
}

/// The feet of one walking body. Saved as the plain number, as saves have had it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Feet {
    /// How much of the way to the next step is done, 0 to 1.
    done: f32,
}

impl Default for Feet {
    fn default() -> Self {
        Self { done: START }
    }
}

impl Feet {
    /// `dt` seconds on the ground: how many feet came down. Standing still starts the next walk afresh.
    pub fn walk(&mut self, velocity: Vec3, yaw: f32, crouched: bool, dt: f32) -> usize {
        let speed = Vec3::new(velocity.x, 0.0, velocity.z).length();
        if speed.is_nan() || speed <= STANDING {
            *self = Self::default();
            return 0;
        }
        self.done += speed * dt.max(0.0) / step_length(velocity, yaw, crouched);
        let steps = self.done.floor();
        self.done -= steps;
        steps as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(velocity: Vec3, yaw: f32, crouched: bool, seconds: usize) -> usize {
        let mut feet = Feet::default();
        (0..seconds * 60)
            .map(|_| feet.walk(velocity, yaw, crouched, 1.0 / 60.0))
            .sum()
    }

    #[test]
    fn each_way_of_moving_has_its_own_rhythm() {
        let run = Vec3::new(0.0, 0.0, -7.5);
        assert_eq!(steps(run, 0.0, false, 10), 49, "4.9 steps a second");
        assert_eq!(steps(run * 1.5, 0.0, false, 10), 74, "sprinting");
        assert_eq!(steps(run * 0.5, 0.0, true, 10), 43, "crouching");
        assert_eq!(steps(-run, 0.0, false, 10), 43, "backwards");
        // Looking to the side turns the same way into a strafe.
        let side = std::f32::consts::FRAC_PI_2;
        assert_eq!(steps(run, side, false, 10), 57);
        assert_eq!(steps(run, -side, false, 10), 57);
    }

    #[test]
    fn standing_is_silent_and_a_walk_starts_with_a_step_soon() {
        let mut feet = Feet::default();
        assert_eq!(feet.walk(Vec3::ZERO, 0.0, false, 1.0), 0);
        let run = Vec3::new(0.0, 0.0, -7.5);
        let first = (1..60).find(|_| feet.walk(run, 0.0, false, 1.0 / 60.0) > 0);
        assert_eq!(first, Some(7), "half a step in");
    }
}
