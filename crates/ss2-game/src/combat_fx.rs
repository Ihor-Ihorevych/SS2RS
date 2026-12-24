//! What a fight looks like, as events (roadmap T04-054): the gameplay notes **what happened where**, and a
//! presentation layer (the app's particle wiring) decides what to draw for it from the data ([`crate::combat_fx_data`]).
//!
//! **Presentation only.** Nothing in the game reads any of this back: taking the events or never taking them changes
//! no outcome, and every queue is bounded ([`MAX_QUEUED`], the oldest dropped), so a session nobody watches (a
//! server, a comparison run) does not grow.
//!
//! * a **projectile** that bursts ([`ProjectileBurst`]) and every live one ([`ProjectileView`], its trail follows);
//! * a **hitscan pellet** that meets a surface ([`SurfaceImpact`]), and a weapon that touches one
//!   ([`CombatFx::Touch`]);
//! * a **puppet that explodes** as it dies ([`DeathBurst`], `pdp_bExplodes`);
//! * a **flame** that takes hold of a puppet ([`CombatFx::Ignite`]) and which puppets burn ([`BurningPuppet`]);
//! * the player's **water** (T07-063): a wading step ([`CombatFx::Wade`]) and a diver's bubbles
//!   ([`CombatFx::Bubbles`]); and a prop's splash as it goes into water ([`CombatFx::PropSplash`], T07-064).
//!   A shot that meets water makes no event: the original's rays and flying things go
//!   straight through a water surface (`crate::fluids`, "What touches water").

use std::collections::VecDeque;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::ballistics::{ignore_collider, ray_hit};
use ss2_physics::query::{ColliderId, PhysMaterialId, SpatialQuery};
use ss2_sim::EntityId;

use crate::debris::ModelBreak;
use crate::enemy_bullets::{BulletKind, RayShot};
use crate::entities::GameplayWorld;
use crate::hitscan::HitscanHit;
use crate::projectile::ProjectileId;

/// The most events (or bursts) a queue holds; beyond it the oldest is dropped.
pub const MAX_QUEUED: usize = 512;

/// Which projectile parameter file a [`crate::projectile::ProjectileClass`] was read from: a hash of its path
/// (compared without regard to case), so the class stays a plain value.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct ProjectileSource(pub u64);

impl ProjectileSource {
    /// A class made by hand: nothing to look up.
    pub const NONE: Self = Self(0);

    /// The source of the file at `path`.
    #[must_use]
    pub fn of(path: &str) -> Self {
        // FNV-1a, 64 bits.
        let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            let b = if b == b'\\' { b'/' } else { b };
            (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
        });
        Self(hash.max(1))
    }
}

/// A live projectile as the presentation sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileView {
    /// Which one.
    pub id: ProjectileId,
    /// Its parameter file.
    pub source: ProjectileSource,
    /// Where it is.
    pub position: Vec3,
    /// How fast it flies, and which way.
    pub velocity: Vec3,
    /// Its fire power, 0 to 1 (its model's stretch grows with it).
    pub fire_power: f32,
    /// The direction it was launched along, a unit vector (its model looks that way).
    pub facing: Vec3,
    /// Seconds it has flown (its model's spin and animation).
    pub age: f32,
    /// Whether it steers itself at a target.
    pub homing: bool,
    /// How its body has turned since its first touch, by the spin the touches gave it (a ball that
    /// bounces and rolls; identity for a body that never touched), applied after its own look.
    pub turned: Quat,
    /// Its age at the first touch that did not end it; its own spin in the air stops there.
    pub touched_at: Option<f32>,
}

/// What a bursting projectile touched.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectileContact {
    /// The point touched.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// The static triangle's physical material (`ss2_world::collision::physical_materials`).
    pub material: PhysMaterialId,
    /// The dynamic collider touched; `None` for the static level.
    pub collider: Option<ColliderId>,
}

/// A projectile that burst.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectileBurst {
    /// Which one.
    pub id: ProjectileId,
    /// Its parameter file.
    pub source: ProjectileSource,
    /// Its fire power, 0 to 1.
    pub fire_power: f32,
    /// Where it was.
    pub position: Vec3,
    /// Which way it flew (unit).
    pub direction: Vec3,
    /// What it touched; `None` when it burst in the open (its life time ran out, or it reached the player).
    pub contact: Option<ProjectileContact>,
}

/// The surface a shot met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Surface {
    /// The static level: the triangle's physical material (0: none known).
    World(PhysMaterialId),
    /// A puppet: its parameter file, whose model says what it is made of.
    Puppet(String),
    /// A prop, a door or a part of a mover: its model file, whose default mechanism template names
    /// the material ([`crate::combat_fx_data::model_surface`]).
    Model(String),
}

/// A hitscan pellet that met a surface.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceImpact {
    /// What it met.
    pub surface: Surface,
    /// Where.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// Which way the pellet flew (unit).
    pub direction: Vec3,
}

/// The material event of a prop's hard touch.
pub const PROP_LAND_EVENT: &str = "Dust";

/// A prop that met something hard enough to raise dust and be heard (T09-299): the `Dust` event
/// of the material met.
#[derive(Clone, Debug, PartialEq)]
pub struct PropLanding {
    /// What it met.
    pub surface: Surface,
    /// Where.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// How much bigger than the effect's own size.
    pub stretch: f32,
    /// How hard, 0 to 1: the volume of the sound.
    pub strength: f32,
}

/// A puppet that exploded as it died.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DeathBurst {
    /// The puppet (already gone from the roster by the time this is read).
    pub entity: EntityId,
    /// Its parameter file.
    pub params_path: String,
    /// Where its model stood (model to world, with its stretch).
    pub transform: Mat4,
    /// Its stretch.
    pub stretch: f32,
    /// `pdp_fExplosionForceImpulse`: the push the blast gives the pieces it throws (T09-303).
    pub impulse: f32,
    /// `pdp_fExplosionForceImpulseUpRatio`.
    pub up_ratio: f32,
    /// `pdp_fExplosionHotSpot`: the push is at full strength up to here, metres (T09-319).
    #[serde(default)]
    pub hotspot: f32,
    /// `pdp_fExplosionFallOff`: the push is 0 from here, metres (T09-319).
    #[serde(default)]
    pub falloff: f32,
}

/// A corpse that starts to sink into the floor (`StartCorpseSinkingEffect`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CorpseSink {
    /// Where the body lies.
    pub position: Vec3,
    /// The size of its disappear effect.
    pub size: f32,
}

/// A puppet that burns.
#[derive(Clone, Debug, PartialEq)]
pub struct BurningPuppet {
    /// The puppet.
    pub entity: EntityId,
    /// Its parameter file.
    pub params_path: Option<String>,
    /// Where it stands.
    pub transform: Mat4,
    /// Its stretch.
    pub stretch: f32,
    /// How many flames it carries.
    pub flames: usize,
}

/// One thing of a fight to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum CombatFx {
    /// A model broke: its particles and debris (T09-160).
    Broke(ModelBreak),
    /// A projectile burst.
    Burst(ProjectileBurst),
    /// A hitscan pellet met a surface.
    Impact(SurfaceImpact),
    /// A pellet of the player's left its tracer (T09-014).
    Trail(BulletTrail),
    /// A puppet exploded as it died.
    Death(DeathBurst),
    /// A corpse started to sink.
    CorpseSink(CorpseSink),
    /// A weapon touched a surface and plays that material's `event` (the circular saw's
    /// `ChainSaw`, [`crate::weapon_contact`]).
    Touch {
        /// The event of the material's particle scheme.
        event: &'static str,
        /// The surface, where and from which way.
        impact: SurfaceImpact,
    },
    /// The player or a puppet put a foot down in shallow water (T07-063, T07-065): the `Step` effect of the
    /// world's shallow-water material ([`crate::world_sounds::SHALLOW_WATER_MATERIAL`]) at the surface.
    Wade {
        /// Where the leg meets the surface.
        point: Vec3,
        /// How much the effect is stretched: 1 for the player, the puppet's `pfx_fStepEffectStretch`.
        stretch: f32,
    },
    /// The player or a puppet put a foot down on the ground (T04-110): the `Step` effect of the material under the
    /// foot, a puff of dust or grass (`OnAnimEventStep`'s `samSpawnEffectForMaterial`, the same call as the step's
    /// sound).
    Step {
        /// The ground under the foot, `normal` up and `direction` down.
        impact: SurfaceImpact,
        /// How much the effect is stretched: 1 for the player, the puppet's `pfx_fStepEffectStretch`.
        stretch: f32,
    },
    /// A prop touched water (T07-064): its splash effect (`en_pfxSplash`, `propsplash.pfx`) at the surface.
    PropSplash {
        /// Where: over the prop, at the height of the surface.
        point: Vec3,
        /// How much bigger than the effect's own size: grown with the prop's size.
        stretch: f32,
    },
    /// A prop landed, or hit a puppet, hard (T09-299).
    PropLand(PropLanding),
    /// The diving player breathes out (T07-063): the `UnderWaterBubbles` effect of the player model's particle
    /// scheme at the eye.
    Bubbles {
        /// The eye.
        position: Vec3,
        /// Which way it looks.
        rotation: Quat,
    },
    /// A puppet that is out of breath under water, or breathing out (T09-410): the `UnderWaterBubbles` or `Drown`
    /// effect of its model's particle scheme at its view origin.
    PuppetWater(PuppetWater),
    /// A character's tool flew off as a piece of debris (T09-215: the neanderthal's shield when
    /// it broke, what a dead character held).
    ToolFlew(crate::puppet_tools::FlungTool),
    /// A flame touched something that is not a puppet (T09-328): `ffp_pefModelFlame` plays at
    /// `point`.
    ModelFlame {
        /// Where it touched.
        point: Vec3,
    },
    /// A flame took hold of a puppet at `point`.
    Ignite {
        /// The puppet.
        entity: EntityId,
        /// Where the flame hit it.
        point: Vec3,
    },
}

/// [`CombatFx::PuppetWater`].
#[derive(Clone, Debug, PartialEq)]
pub struct PuppetWater {
    /// The puppet's parameter file, the key of its model.
    pub params_path: String,
    /// The `Drown` effect; else the bubbles.
    pub drown: bool,
    /// Its view origin.
    pub position: Vec3,
    /// Which way it faces.
    pub rotation: Quat,
}

impl CombatFx {
    /// Whether a co-op host copies it for its clients. Every kind is named here, so that a new one cannot be forgotten
    /// (T08-093); the rest a client works out from what it draws.
    fn for_clients(&self) -> bool {
        match self {
            Self::Broke(_)
            | Self::Burst(_)
            | Self::Impact(_)
            | Self::Trail(_)
            | Self::Death(_)
            | Self::CorpseSink(_)
            | Self::Touch { .. }
            | Self::PropSplash { .. }
            | Self::PropLand(_)
            | Self::Bubbles { .. }
            | Self::PuppetWater(_)
            | Self::ToolFlew(_)
            | Self::ModelFlame { .. } => true,
            // Steps come from the bodies a client animates, the flames from who burns in the snapshot.
            Self::Wade { .. } | Self::Step { .. } | Self::Ignite { .. } => false,
        }
    }
}

/// The events waiting for the presentation, bounded (module docs).
#[derive(Clone, Debug, Default)]
pub struct FxQueue {
    waiting: VecDeque<CombatFx>,
    /// The copy for the co-op clients, each with the seat whose machine shows it already.
    tap: Option<Vec<(CombatFx, Option<u8>)>>,
    /// The seat whose doing the events pushed now are ([`Self::set_seat`]).
    seat: Option<u8>,
}

impl FxQueue {
    /// Add `event`, dropping the oldest when [`MAX_QUEUED`] wait.
    pub fn push(&mut self, event: CombatFx) {
        if let Some(tap) = &mut self.tap
            && tap.len() < MAX_QUEUED
            && event.for_clients()
        {
            tap.push((event.clone(), self.seat));
        }
        if self.waiting.len() >= MAX_QUEUED {
            self.waiting.pop_front();
        }
        self.waiting.push_back(event);
    }

    /// What is pushed from now on is the doing of the player in `seat`, whose own machine shows it by itself; `None`:
    /// of nobody's machine (T08-093).
    pub(crate) fn set_seat(&mut self, seat: Option<u8>) {
        self.seat = seat;
    }

    /// Forget what was added since `len` events waited (a replayed step's, T08-071).
    pub(crate) fn truncate(&mut self, len: usize) {
        self.waiting.truncate(len);
    }

    /// How many wait.
    #[must_use]
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    /// Whether none waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Start or stop copying the shared kinds of events for the co-op clients (T08-037).
    pub fn set_tap(&mut self, on: bool) {
        match (on, self.tap.is_some()) {
            (true, false) => self.tap = Some(Vec::new()),
            (false, true) => self.tap = None,
            _ => {}
        }
    }

    /// What was copied since the last call, each with the seat whose machine shows it already.
    pub fn take_tap(&mut self) -> Vec<(CombatFx, Option<u8>)> {
        self.tap.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Everything waiting, oldest first.
    pub fn take(&mut self) -> Vec<CombatFx> {
        std::mem::take(&mut self.waiting).into()
    }
}

/// The tracer of one hitscan pellet (`docs/re/hitscan-shot.md` section 5.1 point 6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BulletTrail {
    /// Where the pellet's ray started.
    pub start: Vec3,
    /// Which way it flew.
    pub direction: Vec3,
    /// How far: to what it hit, else the weapon's range.
    pub length: f32,
    /// A moving trail, else a static one.
    pub moving: bool,
}

/// Whether the trail of the player's hitscan weapon `weapon_index` moves (section 6: the Colt's, the Uzi's and the
/// sniper's are static, the minigun's and both shotguns' moving); `None` for a weapon without one.
fn trail_moves(weapon_index: u16) -> Option<bool> {
    match weapon_index {
        4 | 12 | 13 => Some(false),
        2 | 3 | 5 => Some(true),
        _ => None,
    }
}

/// The tracers of the pellets `hits` of one shot of weapon `weapon_index`, queued.
pub fn hitscan_trails(weapon_index: u16, hits: &[HitscanHit], queue: &mut FxQueue) {
    let Some(moving) = trail_moves(weapon_index) else {
        return;
    };
    for hit in hits {
        queue.push(CombatFx::Trail(BulletTrail {
            start: hit.origin,
            direction: hit.direction,
            length: hit.distance.max(0.001),
            moving,
        }));
    }
}

/// How far past a pellet's own end point the second cast looks, metres.
const SLACK: f32 = 0.05;

/// The surfaces the pellets `hits` of one shot met, queued: for each pellet the ray is cast once more (a pure query)
/// to learn the surface's normal and material. Call it while the colliders are still those the shot saw (before the
/// dead are taken out). A pellet that met nothing, or a collider with no surface known (a barrier, a pickup), queues
/// nothing.
pub fn hitscan_impacts(
    hits: &[HitscanHit],
    world: &dyn SpatialQuery,
    gameplay: &GameplayWorld,
    queue: &mut FxQueue,
) {
    for hit in hits {
        let Some(met) = hit.thick.or_else(|| {
            ray_hit(
                world,
                hit.origin,
                hit.direction,
                hit.distance + SLACK,
                &ignore_collider(None),
            )
        }) else {
            continue;
        };
        let Some(surface) = gameplay.surface_of_collider(met.collider, met.material) else {
            continue;
        };
        queue.push(CombatFx::Impact(SurfaceImpact {
            surface,
            point: met.point,
            normal: met.normal,
            direction: hit.direction,
        }));
    }
}

/// The trails and the surfaces of an enemy's (or a ride's) ray bullets, queued: a trail of `kind`
/// ([`BulletKind::RayStaticTrail`] and [`BulletKind::RayMovingTrail`] leave one), and the
/// `BulletHit` of the level's material or of the puppet met.
pub fn bullet_effects(
    kind: BulletKind,
    rays: &[RayShot],
    gameplay: &GameplayWorld,
    queue: &mut FxQueue,
) {
    let trail = match kind {
        BulletKind::RayStaticTrail => Some(false),
        BulletKind::RayMovingTrail => Some(true),
        BulletKind::Physical | BulletKind::RayNoTrail => None,
    };
    for ray in rays {
        if let Some(moving) = trail
            && ray.distance > 0.0
        {
            queue.push(CombatFx::Trail(BulletTrail {
                start: ray.origin,
                direction: ray.direction,
                length: ray.distance,
                moving,
            }));
        }
        let Some(met) = ray.hit else {
            continue;
        };
        let Some(surface) = gameplay.surface_of_collider(met.collider, met.material) else {
            continue;
        };
        queue.push(CombatFx::Impact(SurfaceImpact {
            surface,
            point: met.point,
            normal: met.normal,
            direction: ray.direction,
        }));
    }
}

#[cfg(test)]
#[path = "combat_fx_tests.rs"]
mod tests;
