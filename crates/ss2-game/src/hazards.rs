//! Killers and freezing zones (roadmap T09-142; `docs/re/trigger-area-rules.md` sections 3 and 4).
//!
//! **Killers** (`CKillerEntity`, 104 in the retail worlds) are volumes that hurt or kill what
//! stands in them: lava, abysses, crushers. One with `ep_bKillInstantly` 0 and a damaging period
//! above 0 deals its amount (`DMT_KILLER`) once a period, the first time one period after the
//! first touch ([`Killer::periodic_damage`]); every other one deals lethal damage to puppets
//! ([`Killer::lethal_type`]). The volume is a primitive that stands where the killer's entity does
//! ([`Killer::touches`]), and a killer a mover carries moves with it. It meets characters and the
//! player only: props, items, scenery and corpses pass through it unhurt (T09-318).
//!
//! **Freezing zones** (`CEnvironmentDamagerEntity`, 23 in two worlds) are boxes read only by the
//! player: its centre inside a damaging box, and inside no healing one, freezes it over
//! [`FREEZE_SECONDS`]; outside it thaws over [`THAW_SECONDS`]; frozen through it loses one point
//! of `DMT_COLD` [`COLD_DAMAGE_PER_SECOND`] times a second ([`Freezing`]).
//!
//! The campaign player is the `PlayerPuppet` parameter file (what the shipped demos' player
//! creates name), whose freezing time is 60 s.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::EntityId;

use crate::projectile::DamageType;
use crate::triggers::{AreaShape, Toucher, TriggerArea};

/// `ppp_fFreezeTime` of `playerpuppet.ep`, seconds.
pub const FREEZE_SECONDS: f32 = 60.0;
/// `ppp_fUnfrezeTime`, seconds.
pub const THAW_SECONDS: f32 = 5.0;
/// `ppp_fFreezingDamagePerSec`.
pub const COLD_DAMAGE_PER_SECOND: f32 = 1.5;

/// One killer: its volume and what it does to what touches it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Killer {
    /// The kind of the volume's primitive (`CPrimitiveDesc`, [`AreaShape::from_primitive`]).
    pub kind: i64,
    /// Its three sizes.
    pub sizes: [f32; 3],
    /// `ep_bKillInstantly`.
    pub instant: bool,
    /// `ep_fDamagingPeriod`, seconds.
    pub period: f32,
    /// `ep_slDamageAmount`.
    pub amount: f32,
    /// `ep_bAbyss`.
    pub abyss: bool,
    /// For a periodic killer: when each entity that touched it was last damaged (or first seen).
    times: BTreeMap<EntityId, f64>,
}

impl Killer {
    /// An instant killer with the primitive `kind` of `sizes`.
    #[must_use]
    pub fn new(kind: i64, sizes: [f32; 3]) -> Self {
        Self {
            kind,
            sizes,
            instant: true,
            period: 1.0,
            amount: 0.0,
            abyss: false,
            times: BTreeMap::new(),
        }
    }

    /// Whether it deals its amount once a period (otherwise it kills).
    #[must_use]
    pub fn is_periodic(&self) -> bool {
        !self.instant && self.period > 0.0
    }

    /// The type of the lethal damage of a killer that is not periodic.
    #[must_use]
    pub fn lethal_type(&self) -> DamageType {
        if self.abyss {
            DamageType::Abyss
        } else {
            DamageType::Killer
        }
    }

    /// Whether `toucher` touches the volume of a killer whose entity stands at `placement`.
    #[must_use]
    pub fn touches(&self, placement: Mat4, toucher: &Toucher) -> bool {
        volume_touches(self.kind, self.sizes, Mat4::IDENTITY, placement, toucher)
    }

    /// A periodic killer touched by `entity` at `now`: the amount to deal now, if a period has
    /// gone by since it was first seen or last damaged.
    pub fn periodic_damage(&mut self, entity: EntityId, now: f64) -> Option<f32> {
        let last = self.times.entry(entity).or_insert(now);
        if now - *last < f64::from(self.period) - 1e-6 {
            return None;
        }
        *last = now;
        Some(self.amount)
    }

    /// Forget the entities `alive` does not know.
    pub fn forget(&mut self, alive: impl Fn(EntityId) -> bool) {
        self.times.retain(|&id, _| alive(id));
    }
}

/// Whether `toucher` touches the primitive `kind` of `sizes` that sits at `offset` in an entity
/// standing at `placement` (the volume of a killer, a bouncer).
#[must_use]
pub fn volume_touches(
    kind: i64,
    sizes: [f32; 3],
    offset: Mat4,
    placement: Mat4,
    toucher: &Toucher,
) -> bool {
    let at = placement * offset;
    let (_, rotation, position) = at.to_scale_rotation_translation();
    let Some((shape, radius)) = AreaShape::from_primitive(kind, sizes, rotation) else {
        return false;
    };
    let mut area = TriggerArea::new(position, radius);
    area.shape = shape;
    area.touches(toucher)
}

/// [`volume_touches`] for a box of the world's axes from `low` to `high`. A box volume is tested
/// as it is turned; another shape is taken by its own box ([`TriggerArea::touches_box`]).
#[must_use]
pub fn volume_touches_box(
    kind: i64,
    sizes: [f32; 3],
    offset: Mat4,
    placement: Mat4,
    low: Vec3,
    high: Vec3,
) -> bool {
    let at = placement * offset;
    let (_, rotation, position) = at.to_scale_rotation_translation();
    let Some((shape, radius)) = AreaShape::from_primitive(kind, sizes, rotation) else {
        return false;
    };
    if let AreaShape::Box {
        half_extents,
        rotation,
    } = shape
    {
        return boxes_meet(position, rotation, half_extents, low, high);
    }
    let mut area = TriggerArea::new(position, radius);
    area.shape = shape;
    area.touches_box(low, high)
}

/// Whether the turned box (`centre`, `rotation`, `half`) meets the box of the world's axes from
/// `low` to `high`: they do unless one of the fifteen separating axes parts them.
fn boxes_meet(centre: Vec3, rotation: Quat, half: Vec3, low: Vec3, high: Vec3) -> bool {
    let other = (high - low) * 0.5;
    let apart = centre - (low + high) * 0.5;
    let own = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z];
    let world = [Vec3::X, Vec3::Y, Vec3::Z];
    let crossed = own.iter().flat_map(|a| world.iter().map(|b| a.cross(*b)));
    own.iter().copied().chain(world).chain(crossed).all(|axis| {
        let reach: f32 = (0..3)
            .map(|k| half[k] * own[k].dot(axis).abs() + other[k] * axis[k].abs())
            .sum();
        apart.dot(axis).abs() <= reach + 1.0e-5
    })
}

/// One freezing or healing box.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Zone {
    /// The box's lowest corner, in the zone's own placement.
    pub min: Vec3,
    /// Its highest corner.
    pub max: Vec3,
    /// The inverse of the zone's placement.
    pub to_local: Mat4,
    /// `ep_bHealing`: a shelter.
    pub healing: bool,
}

impl Zone {
    /// Whether the point is in the box.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        let p = self.to_local.transform_point3(point);
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }
}

/// Whether a player whose hull's centre is `centre` is freezing among `zones`: in a damaging box
/// and in no healing one (a shelter wins over any number of cold boxes).
#[must_use]
pub fn is_freezing(zones: &[Zone], centre: Vec3) -> bool {
    let mut cold = false;
    for zone in zones.iter().filter(|z| z.contains(centre)) {
        if zone.healing {
            return false;
        }
        cold = true;
    }
    cold
}

/// How frozen the player is (`en_fFreezingRatio`) and its damage schedule.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Freezing {
    ratio: f32,
    now: f64,
    last: f64,
}

impl Freezing {
    /// From 0 (warm) to 1 (frozen through).
    #[must_use]
    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    /// One step of `dt` seconds, in the cold or not: whether one point of cold damage is due.
    pub fn step(&mut self, cold: bool, dt: f32) -> bool {
        if !(dt.is_finite() && dt > 0.0) {
            return false;
        }
        self.now += f64::from(dt);
        if cold {
            if self.ratio < 1.0 {
                self.ratio += dt / FREEZE_SECONDS;
            }
        } else {
            self.ratio -= dt / THAW_SECONDS;
        }
        if self.ratio > 1.0 {
            self.last = self.now;
        }
        self.ratio = self.ratio.clamp(0.0, 1.0);
        if self.ratio < 1.0 {
            return false;
        }
        let period = f64::from(1.0 / COLD_DAMAGE_PER_SECOND);
        if self.now - self.last > period {
            self.last += period;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "hazards_tests.rs"]
mod tests;
