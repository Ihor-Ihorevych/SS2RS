//! The body of a dead puppet moves (T09-585, T09-586). In the original the body stays a body of
//! the physics after its death: it keeps the speed it had, gravity takes it to the floor, and the
//! impulse of the hits that killed it (`docs/re/puppet-damage.md` section 4) throws it.
//!
//! **Stand-ins**, there being no rigid-body solver here: the body is stepped with the walkers'
//! own [`Ground`] (floor, walls, fall), keeps the hull it stood in, does not tumble, and slides on
//! the floor against a fixed friction.

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::query::SpatialQuery;

use super::{GameplayWorld, PuppetRuntime};
use crate::damage::is_impact_exempt;
use crate::ground::{Ground, GroundEnv, Limits, Walls};
use crate::hull::Hull;
use crate::projectile::{DamageHit, DamageType};
use ss2_format_cb::Medium;

/// Hits no further apart than this are one burst, seconds (`puppet-damage.md` section 1).
const BURST_SECONDS: f32 = 0.25;
/// The most damage of one hit that counts towards the push (section 4).
const MOST_DAMAGE: f32 = 5000.0;
/// The impulse of a burst is this times the square root of its scaled damage (section 4).
const IMPULSE_SCALE: f32 = 200.0;
/// The mass of a puppet whose model was not read, kilograms (**stand-in**).
const DEFAULT_MASS: f32 = 100.0;
/// The fastest a body is thrown or carries on, metres per second (**stand-in**).
const MAX_SPEED: f32 = 20.0;
/// How hard the floor slows a sliding body, as a share of gravity (**stand-in**).
const FRICTION: f32 = 0.8;
/// The fastest a living puppet is shoved by a hit, metres per second (**stand-in**).
const MAX_SHOVE: f32 = 4.0;
/// How fast a shoved living puppet slows down, metres per second squared (**stand-in**).
const SHOVE_DRAG: f32 = 6.0;
/// A body on the floor slower than this lies still, metres per second.
const STILL: f32 = 0.3;
/// The longest a body is stepped, seconds: one that has found no floor by then is left be.
const LONGEST: f32 = 6.0;

/// The part of a hit's damage that pushes, by its type (section 4).
fn push_scale(damage_type: DamageType) -> f32 {
    match damage_type {
        DamageType::Explosion | DamageType::Impact => 1.5,
        DamageType::Drowning | DamageType::Cutting => 0.1,
        _ => 1.0,
    }
}

/// What a living puppet keeps for the body it may leave.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct DeathMotion {
    /// The speed the hits on the living puppet gave it, along the floor, metres per second.
    shove: Vec3,
    /// Where it was at the last tick.
    last: Option<Vec3>,
    /// How fast it moved over the last tick, metres per second.
    velocity: Vec3,
    /// The scaled damage of the running burst of hits, along their directions.
    burst: Vec3,
    /// Seconds since the burst's last hit.
    quiet: f32,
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
        self.quiet += dt;
    }

    /// A hit landed on it.
    pub(super) fn hit(&mut self, hit: &DamageHit) {
        if hit.amount <= 0.0 || hit.amount.is_nan() || is_impact_exempt(hit.damage_type) {
            return;
        }
        if self.quiet > BURST_SECONDS {
            self.burst = Vec3::ZERO;
        }
        self.quiet = 0.0;
        if let Some(direction) = hit.direction.try_normalize() {
            self.burst += direction * hit.amount.min(MOST_DAMAGE) * push_scale(hit.damage_type);
        }
    }

    /// A hit's impulse `impulse` (`ApplyDamageImpact`'s units) on a living puppet of `mass`
    /// kilograms: a change of speed of impulse over mass, along the floor. The original has no
    /// immunity list of its own: a heavy body just barely moves (the caller leaves bosses out).
    pub(super) fn push(&mut self, impulse: Vec3, mass: Option<f32>) {
        let mass = mass.unwrap_or(DEFAULT_MASS).max(1.0);
        let dv = Vec3::new(impulse.x, 0.0, impulse.z) / mass;
        self.shove = (self.shove + dv).clamp_length_max(MAX_SHOVE);
    }

    /// How far the shove carries the puppet over `dt` seconds; the shove slows by the drag.
    pub(super) fn shove_step(&mut self, dt: f32) -> Vec3 {
        let speed = self.shove.length();
        if speed <= 0.0 || dt.is_nan() || dt <= 0.0 {
            return Vec3::ZERO;
        }
        let left = (speed - SHOVE_DRAG * dt).max(0.0);
        let step = self.shove * ((speed + left) * 0.5 * dt / speed);
        self.shove *= left / speed;
        step
    }

    /// The shove is over (the puppet met a wall).
    pub(super) fn stop_shove(&mut self) {
        self.shove = Vec3::ZERO;
    }

    /// The living puppet was moved by hand by `shift`: that is not speed of its own.
    pub(super) fn shoved(&mut self, shift: Vec3) {
        if let Some(last) = &mut self.last {
            *last += shift;
        }
    }

    /// The speed a body of `mass` kilograms starts with: what it had, and the burst's impulse.
    fn launch(&self, mass: Option<f32>) -> Vec3 {
        let mass = mass.unwrap_or(DEFAULT_MASS).max(1.0);
        let thrown = self.burst.try_normalize().map_or(Vec3::ZERO, |along| {
            let mut push = along * (IMPULSE_SCALE * self.burst.length().sqrt() / mass);
            // A shot from above does not drive the body into the floor.
            push.y = push.y.max(0.0);
            push
        });
        (self.velocity + thrown).clamp_length_max(MAX_SPEED)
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
        Some(Self::new(p.death_motion.launch(p.mass), p.hull))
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
            // A dead body has its friction back: it stands where it lands.
            brake: f32::INFINITY,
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
