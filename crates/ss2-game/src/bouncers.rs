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
//! **Stand-ins, labelled.** The air control the pad hands over (`ep_fAirControlTime`, `Factor`
//! and the velocity multiplier) is not modelled: the player steers in the air as the walker
//! always does, and a thrown puppet flies its arc as any thrown puppet does
//! ([`crate::entities`]'s flights). A puppet's own velocity is not tracked, so a pad with a normal
//! multiplier (one pad of `7_1_city_part_i`) sees it as 0.
//!
//! Sim-safe: deterministic, no clock of its own, no hash maps.

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::EntityId;

use crate::hazards::volume_touches;
use crate::triggers::Toucher;

/// Below this a direction counts as none (the original's own tiny constant, `1e-6`-ish).
const TINY: f32 = 1.0e-6;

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
            active: true,
            last: None,
        }
    }

    /// Whether `toucher` is in the volume of a bouncer whose entity stands at `placement`.
    #[must_use]
    pub fn touches(&self, placement: Mat4, toucher: &Toucher) -> bool {
        self.active && volume_touches(self.kind, self.sizes, self.offset, placement, toucher)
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
