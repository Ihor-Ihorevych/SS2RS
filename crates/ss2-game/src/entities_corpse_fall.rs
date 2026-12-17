//! The body of a dead puppet moves (T09-585). In the original the body stays a body of the
//! physics after its death: it keeps the speed it had and gravity takes it to the floor.
//!
//! **Stand-ins**, there being no rigid-body solver here: the body is stepped with the walkers'
//! own [`Ground`] (floor, walls, fall), keeps the hull it stood in, does not tumble, and slides on
//! the floor against a fixed friction.

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::query::SpatialQuery;

use super::{GameplayWorld, PuppetRuntime};
use crate::ground::{Ground, GroundEnv, Limits, Walls};
use crate::hull::Hull;
use ss2_format_cb::Medium;

/// The fastest a body is thrown or carries on, metres per second (**stand-in**).
const MAX_SPEED: f32 = 20.0;
/// How hard the floor slows a sliding body, as a share of gravity (**stand-in**).
const FRICTION: f32 = 0.8;
/// A body on the floor slower than this lies still, metres per second.
const STILL: f32 = 0.3;
/// The longest a body is stepped, seconds: one that has found no floor by then is left be.
const LONGEST: f32 = 6.0;

/// What a living puppet keeps for the body it may leave.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DeathMotion {
    /// Where it was at the last tick.
    last: Option<Vec3>,
    /// How fast it moved over the last tick, metres per second.
    velocity: Vec3,
}

impl DeathMotion {
    /// One tick of the living puppet, now at `at`.
    pub(super) fn tick(&mut self, at: Vec3, dt: f32) {
        if dt > 0.0 {
            self.velocity = self
                .last
                .map_or(Vec3::ZERO, |last| (at - last) / dt)
                .clamp_length_max(MAX_SPEED);
        }
        self.last = Some(at);
    }

    /// The living puppet was moved by hand by `shift`: that is not speed of its own.
    pub(super) fn shoved(&mut self, shift: Vec3) {
        if let Some(last) = &mut self.last {
            *last += shift;
        }
    }

    /// The speed its body starts with.
    fn launch(&self) -> Vec3 {
        self.velocity
    }
}

/// A body that has not come to rest yet.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct CorpseFall {
    /// Its horizontal speed, and until [`Self::started`] its vertical one too.
    velocity: Vec3,
    ground: Ground,
    hull: Hull,
    started: bool,
    age: f32,
}

impl CorpseFall {
    /// The motion of the body `p` leaves; `None` for one that stays where it died (a fixed mount,
    /// a boss, a ball, a swimmer, a class that neither walks nor flies).
    pub(super) fn of(p: &PuppetRuntime) -> Option<Self> {
        let flies = p.medium() == Medium::Air;
        if p.fixed_mount
            || p.script.boss
            || p.vigour.is_ball()
            || p.medium() == Medium::Water
            || !(p.walks_on_ground() || (flies && p.motion.is_some()))
        {
            return None;
        }
        Some(Self::new(p.death_motion.launch(), p.hull))
    }

    fn new(velocity: Vec3, hull: Hull) -> Self {
        Self {
            velocity,
            ground: Ground::default(),
            hull,
            started: false,
            age: 0.0,
        }
    }

    /// Whether it is still in the air.
    pub(super) fn airborne(&self) -> bool {
        self.ground.is_falling()
    }

    /// One step from `from`: where the body is after it, and whether it has come to rest.
    fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        from: Vec3,
        dt: f32,
    ) -> (Vec3, bool) {
        // A body has no legs: nothing is an edge to it and it jumps onto nothing.
        let limits = Limits {
            step_up: 0.3,
            step_down: 1000.0,
            fall: 1000.0,
            jump: 0.0,
            jump_slope_cos: 1.0,
        };
        if !self.started {
            self.started = true;
            if self.velocity.y > 0.5 {
                self.ground.leap(from, self.velocity.y);
            }
            self.velocity.y = 0.0;
        }
        let to = from + self.velocity * dt;
        let landed =
            self.ground
                .resolve_with(env, &limits, Some(Walls::of(&self.hull)), from, to, dt);
        if let Some(wall) = self.ground.last_block() {
            let into = self.velocity.dot(wall).min(0.0);
            self.velocity -= wall * into;
        }
        let standing = matches!(self.ground.footing(), crate::ground::Footing::Standing(_));
        if standing {
            let speed = self.velocity.length();
            let left = (speed - FRICTION * env.gravity * dt).max(0.0);
            self.velocity = self.velocity.normalize_or_zero() * left;
        }
        self.age += dt;
        let still = standing && self.velocity.length() < STILL;
        (landed, still || self.age >= LONGEST)
    }
}

impl GameplayWorld {
    /// Move the bodies that have not come to rest for `dt` seconds against `physics` (module
    /// docs). The session calls it every frame, before [`Self::tick_corpses`].
    pub fn step_corpses<S: SpatialQuery + ?Sized>(&mut self, physics: &S, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) || self.corpses.iter().all(|c| c.fall.is_none()) {
            return;
        }
        let platforms = self.has_mover_parts();
        let env = GroundEnv {
            physics,
            nav: None,
            gravity: self.gravity,
            platforms,
        };
        for corpse in &mut self.corpses {
            let Some(mut fall) = corpse.fall.take() else {
                continue;
            };
            let (at, rests) = fall.step(&env, corpse.position, dt.min(0.05));
            let shift = at - corpse.position;
            if shift != Vec3::ZERO {
                corpse.position = at;
                corpse.model_transform = Mat4::from_translation(shift) * corpse.model_transform;
                if let Some(body) = corpse.body.as_mut() {
                    for (volume, _) in &mut body.volumes {
                        *volume += shift;
                    }
                }
            }
            if !rests {
                corpse.fall = Some(fall);
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_corpse_fall_tests.rs"]
mod tests;
