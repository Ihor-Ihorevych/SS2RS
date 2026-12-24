//! Bouncers, the launch pads (roadmap T09-166; `docs/re/bouncer-motor-joint-rules.md` section 1,
//! `docs/re/mechanism-classes-movers.md` section 6).
//!
//! A `CBouncerEntity` (71 in 15 retail worlds) is a volume that throws whatever touches it. The
//! rule is the spec's: the toucher's velocity `v` is split along the unit bounce direction `d`
//! into its part along `d` (`vn`) and the rest (`vt`), and the new velocity is
//! `vt * parallel - vn * normal + speed * d`, scaled down to `max_exit` if it is longer. 70 of the
//! 71 pads have both multipliers 0, so they set the velocity to `speed * d` whatever came in.
//! The same entity touching again inside `ignore_period` seconds (0.1 in all 71) is let be.
//!
//! **Air control** (T07-089). The pad hands the player three numbers with the throw
//! (`en_fAirControlTime`, `Factor` and `VelocityMultiplier`, [`Bouncer::air_control`]) that the
//! walker's air window then uses until it lands ([`ss2_physics::controller::Walker::launch`]):
//! 10000 s is the whole flight, 0 s no window, a factor of 0 no steering at all.
//!
//! A puppet that walks the level is thrown on its arc ([`crate::entities`]'s flights) with the
//! same numbers and steers by its brain's walk while the window lasts ([`crate::puppet_air`],
//! T09-253); the velocity the multipliers act on is the puppet's own last-tick velocity.
//!
//! **Items and props** (T09-253). Any other entity the pad's hull meets only has its velocity
//! set: no mass, no air window. The original's hull categories pair a bouncer with items, props
//! and the characters, so projectiles, corpses, debris and floating items are never thrown.
//!
//! **Stand-ins, labelled.** A puppet's steering force numbers are the player's air numbers, not
//! its own record's. A prop touches by the box of its hulls, an item by its pickup hull. A body
//! that lies still in a pad's volume counts as touching it. The data has stray velocity multipliers (a NaN, a denormal and one of 1e32). A NaN
//! counts as 0, for the original takes such a wished speed for no wish to move (T01-384: no steering, it may brake);
//! an infinite one or one over [`MAX_AIR_VELOCITY_MULTIPLIER`] counts as 1.
//!
//! Sim-safe: deterministic, no clock of its own, no hash maps.

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::controller::AirControl;
use ss2_sim::EntityId;

use crate::hazards::{volume_touches, volume_touches_box};
use crate::triggers::Toucher;

/// Below this a direction counts as none (the original's own tiny constant, `1e-6`-ish).
const TINY: f32 = 1.0e-6;

/// The largest air-control velocity multiplier taken as written (T07-089): the data has one far
/// stray number (1e32), which no pad can mean, and a value over this counts as 1.
pub const MAX_AIR_VELOCITY_MULTIPLIER: f32 = 100.0;

/// One bouncer: its volume and what it does to what touches it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bouncer {
    /// The kind of the volume's primitive (`CPrimitiveDesc`).
    pub kind: i64,
    /// Its three sizes.
    pub sizes: [f32; 3],
    /// The primitive's placement in the bouncer's own.
    pub offset: Mat4,
    /// The launch direction in the bouncer's own frame, with its stored length (the code uses the
    /// length: it is 1 in the retail data).
    pub local_direction: Vec3,
    /// `ep_fBounceSpeed`.
    pub speed: f32,
    /// `ep_fNormalComponentMultiplier`.
    pub normal: f32,
    /// `ep_fParallelComponentMultiplier`.
    pub parallel: f32,
    /// `ep_fMaxExitSpeed`.
    pub max_exit: f32,
    /// `en_fIgnoreSameEntityPeriod`, seconds.
    pub ignore_period: f32,
    /// `en_fAirControlTime`, `Factor` and `VelocityMultiplier`: the air window the pad hands the
    /// player it throws (T07-089). A save from before the field has the ordinary window.
    #[serde(default)]
    pub air_control: AirControl,
    /// Whether the volume exists: the pads that are not `ep_bAutoActivated` have no hull until a
    /// script's `Activate`, and `Deactivate` takes it away.
    pub active: bool,
    /// Who it threw last and when.
    last: Option<(EntityId, f64)>,
}

impl Bouncer {
    /// A pad with the primitive `kind` of `sizes` at `offset` that throws along `direction`
    /// (in its own frame) at `speed`, with no multipliers and no cap.
    #[must_use]
    pub fn new(kind: i64, sizes: [f32; 3], offset: Mat4, direction: Vec3, speed: f32) -> Self {
        Self {
            kind,
            sizes,
            offset,
            local_direction: direction,
            speed,
            normal: 0.0,
            parallel: 0.0,
            max_exit: f32::INFINITY,
            ignore_period: 0.1,
            // A pad that says nothing hands over the ordinary window (0.5 s, 0.5, 1).
            air_control: AirControl::default(),
            active: true,
            last: None,
        }
    }

    /// Whether `toucher` is in the volume of a bouncer whose entity stands at `placement`.
    #[must_use]
    pub fn touches(&self, placement: Mat4, toucher: &Toucher) -> bool {
        self.active && volume_touches(self.kind, self.sizes, self.offset, placement, toucher)
    }

    /// Whether the box of the world's axes from `low` to `high` (a prop's hulls) is in the volume
    /// of a bouncer whose entity stands at `placement` (a turned box as it is turned).
    #[must_use]
    pub fn touches_box(&self, placement: Mat4, low: Vec3, high: Vec3) -> bool {
        self.active && volume_touches_box(self.kind, self.sizes, self.offset, placement, low, high)
    }

    /// The velocity a toucher that moves at `v` leaves with when the bounce direction is
    /// `direction` (module docs).
    #[must_use]
    pub fn exit_velocity(&self, direction: Vec3, v: Vec3) -> Vec3 {
        let length_squared = direction.length_squared();
        let (normal_part, tangent) = if length_squared >= TINY {
            let along = direction * (v.dot(direction) / length_squared);
            (along, v - along)
        } else {
            (Vec3::ZERO, Vec3::ZERO)
        };
        let out = tangent * self.parallel - normal_part * self.normal + direction * self.speed;
        let length = out.length();
        if length > self.max_exit && length > 0.0 {
            out * (self.max_exit / length)
        } else {
            out
        }
    }

    /// The air window of this pad as the walker takes it: a NaN velocity multiplier is 0, another stray one 1.
    #[must_use]
    pub fn thrown_air_control(&self) -> AirControl {
        let m = self.air_control.velocity_multiplier;
        AirControl {
            velocity_multiplier: if m.is_nan() {
                0.0
            } else if m.is_finite() && m <= MAX_AIR_VELOCITY_MULTIPLIER {
                m
            } else {
                1.0
            },
            ..self.air_control
        }
        .sanitised()
    }

    /// `entity` touches it at `now`: whether it is thrown (the same entity is not thrown twice
    /// inside the ignore period), noting it if so.
    pub fn throw(&mut self, entity: EntityId, now: f64) -> bool {
        if let Some((who, then)) = self.last
            && who == entity
            && now - then < f64::from(self.ignore_period)
        {
            return false;
        }
        self.last = Some((entity, now));
        true
    }
}

#[cfg(test)]
#[path = "bouncers_tests.rs"]
mod tests;
