//! Hitscan firing: the pellet pattern, the scatter ring, the ray cast and the damage it delivers
//! (roadmap T09-035, half (c) of the original `XL` T09-005). Pure logic, like
//! [`crate::projectile`]: given a already-resolved [`ScatterClass`] (the data half is
//! [`crate::hitscan_data`]) and a source of uniform random pairs, [`fire_hitscan`] casts every
//! pellet of one shot and returns what each one did; the same inputs (including the same
//! sequence from the [`ScatterRng`]) always give the same [`HitscanHit`]s.
//!
//! Source: `docs/re/hitscan-shot.md`, sections 2 ("The owned shooter"), 2.4 ("The two pellet
//! tables") and 4 ("Scatter and pattern"); section 5's own confidence is **medium** throughout,
//! inherited here.
//!
//! ## What is simplified, by design
//!
//! - **The placement is the caller's**, typically the player's own eye
//!   (`docs/re/weapon-view.md` section 3's full muzzle-attachment chain — the weapon-in-view
//!   matrix, the bob/lag, the view-damping spring — is a rendering concern this module does not
//!   model; the task's own brief allows "the player's eye or muzzle placement"). The muzzle-behind-a-wall
//!   test of `docs/re/hitscan-shot.md` section 5.1 point 2 is the caller's ([`wall_hits`], T09-212, used by
//!   [`crate::weapon_fire::fire_weapon_from`]); [`fire_hitscan`] casts from the origin it is given.
//! - **The ray is thin for solids and thick for bodies** (T09-295), as the original's: the centre
//!   line stops at anything, and a sphere of [`ScatterClass::ray_radius`] sweeps the `bodies` of the
//!   targets only. A stand-in: the original's geometric test is not specified, so a thick hit is
//!   also dropped when level geometry lies between the line and the point of the body it met.
//! - **No impulse, no trail, no bullet-type-0 flying bullet.** The impulse vector and its up
//!   ratio (section 5.1 step 5) need a `ReceiveForceImpulse` hook no [`crate::projectile::DamageTarget`]
//!   has yet; the trail (section 6) is a cosmetic entity, out of scope for a sim-safe module; and
//!   `BT_PHYSICAL` (bullet type 0) is never used by a player weapon in the retail data (section
//!   8), only by one enemy attack this module does not reach.
//! - **The sniper's zoom damage switch** (`docs/re/hitscan-shot.md` section 2.5) is the caller's
//!   business — [`ScatterClass::damage`] is always the one value [`crate::hitscan_data`] loads.
//! - **The wall test's own ray** (section 5.1 step 2, cast from the owner's eye to the shot's
//!   origin) is [`wall_hits`]'s, against the static world only.

use std::f32::consts::TAU;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::ballistics::{ignore_collider, ray_hit};
use ss2_physics::query::{ColliderId, Hit, QueryFilter, Shape, SpatialQuery};

use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};

/// One hitscan weapon's own data (`docs/re/hitscan-shot.md` sections 1-2; loaded by
/// [`crate::hitscan_data::load_hitscan_for_weapon`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScatterClass {
    /// `en_ctBulletsToFire`: how many pellets one shot fires (1 for the Colt, Uzi, minigun and
    /// sniper; 7 or 14 for the two shotguns).
    pub pellets: u32,
    /// The weapon's own per-pellet damage, before the owner's serious-damage multiplier (section
    /// 5.3: `trunc(en_slBulletDamage * multiplier)` — the multiplier is the caller's job, like
    /// [`crate::projectile::ProjectileSpawn::damage_multiplier`]).
    pub damage: f32,
    /// Shared by every pellet of this weapon (section 1's table; `en_dtDamageType`).
    pub damage_type: DamageType,
    /// `bswp_fScatterDistance` (`D`): the distance at which the two radii below apply.
    pub scatter_distance: f32,
    /// `bswp_fScatterRadiusMin`.
    pub radius_min: f32,
    /// `bswp_fScatterRadiusMax`.
    pub radius_max: f32,
    /// The pellet pattern (section 2.4): empty for the four weapons with no pattern (Colt, Uzi,
    /// minigun, sniper), 7 or 14 entries for the two shotguns. Pellet `i` takes entry `i %
    /// pattern.len()` — the retail data never has more pellets than entries, but the formula
    /// still repeats the table if it ever did.
    pub pattern: &'static [(f32, f32)],
    /// `bswp_vPatternStretch`: scales each pattern entry per axis before the scatter ring is
    /// added. `(1.0, 1.0)` when the weapon has no pattern (section 4 step 1: "zero when the
    /// shooter has no pattern" — stretch plays no role there either way).
    pub stretch: (f32, f32),
    /// `bswp_fBulletRange` (`en_fBulletShootDistance`): how far the ray reaches when nothing is
    /// hit.
    pub range: f32,
    /// `en_fRayRadius`: how far beside the line a pellet still meets a body (0 for the sniper).
    pub ray_radius: f32,
}

/// A source of uniform random pairs in `[0, 1)` (`docs/re/hitscan-shot.md` section 4's own
/// generator: "the sequence of a run cannot be reproduced, only its distribution" — so this
/// module asks only for that distribution, through this trait, rather than reproducing the
/// original's own two-state generator).
pub trait ScatterRng {
    /// `(u1, u2)` for one pellet (section 4 step 3): `u1` picks the ring radius, `u2` the angle
    /// around it.
    fn next_pair(&mut self) -> (f32, f32);
}

/// A small, deterministic, seedable [`ScatterRng`] (module docs: the original's own sequence is
/// explicitly unreproducible, so any uniform generator satisfies the spec — this one exists so
/// tests, and a caller that wants repeatable play, can fix a seed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScatterLcg(u64);

impl ScatterLcg {
    /// A generator starting from `seed` (any value; two different seeds give different
    /// sequences, the same seed always gives the same one).
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_f32(&mut self) -> f32 {
        // A standard 64-bit LCG (the constants of Knuth's MMIX); the top 31 bits, scaled to
        // `[0, 1)`, give a well-distributed float.
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as f32) / (1u64 << 31) as f32
    }
}

impl ScatterRng for ScatterLcg {
    fn next_pair(&mut self) -> (f32, f32) {
        (self.next_f32(), self.next_f32())
    }
}

/// Pellet `index`'s own offset direction in the shot's own local frame (`docs/re/hitscan-shot.md`
/// section 4 steps 1 to 4): forward is `-Z`, up is `+Y`, matching this engine's own convention
/// (`ss2_core::math` module docs) exactly, so no extra axis conversion is needed. `u1`/`u2` are
/// one [`ScatterRng::next_pair`] call, each expected in `[0, 1)` (a value outside that range is
/// not rejected, only clamped where the formula itself needs it, e.g. a negative `u1`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn pellet_local_direction(
    pattern: &[(f32, f32)],
    stretch: (f32, f32),
    scatter_distance: f32,
    radius_min: f32,
    radius_max: f32,
    u1: f32,
    u2: f32,
    index: u32,
) -> Vec3 {
    let (px, py) = if pattern.is_empty() {
        (0.0, 0.0)
    } else {
        let entry = pattern[(index as usize) % pattern.len()];
        (entry.0 * stretch.0, entry.1 * stretch.1)
    };
    let (r0, r1) = if scatter_distance > 0.001 {
        (radius_min / scatter_distance, radius_max / scatter_distance)
    } else {
        (0.0, 0.0)
    };
    let r = r0 + (r1 - r0) * u1.max(0.0).sqrt();
    let a = TAU * u2;
    let x = px + r * a.cos();
    let y = py + r * a.sin();
    Vec3::new(x, y, -1.0).try_normalize().unwrap_or(Vec3::NEG_Z)
}

/// What one pellet did (`docs/re/hitscan-shot.md` section 5.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitscanHit {
    /// Which pellet of the shot this is (0-based).
    pub pellet: u32,
    /// Where it started.
    pub origin: Vec3,
    /// Its own scattered direction (unit).
    pub direction: Vec3,
    /// Where it ended: the hit point, or `origin + direction * range` when nothing was hit
    /// (section 5.1 step 6: "with no hit it is the full range" — the trail's own length, kept
    /// here for a caller that wants to draw or log one).
    pub point: Vec3,
    /// Distance travelled to [`point`](Self::point).
    pub distance: f32,
    /// The [`TargetId`] actually touched and damaged, if the collider hit matched one of the
    /// `targets` [`fire_hitscan`] was given.
    pub target: Option<TargetId>,
    /// Whether this pellet's own hit was fatal (T09-003; `false` for a pellet that hit nothing a
    /// [`DamageTarget`] owns, or that dealt 0 resolved damage) — a caller builds a
    /// `crate::damage::KillCredit` from this plus [`Self::target`] and its own knowledge of the
    /// weapon's damage type and the shooter's own [`TargetId`].
    pub killed: bool,
    /// What the thick part of the ray met, when that is what stopped the pellet: the thin line
    /// does not pass through it, so an effect cannot find it by casting again.
    pub thick: Option<Hit>,
}

/// The pellets of one shot whose muzzle is behind a wall (T09-212; `docs/re/hitscan-shot.md` section 5.1 point 2):
/// the line from the eye to the muzzle met the world `distance` metres from `eye` along the unit vector `along`, and
/// that hit **is** the pellet's hit; no other ray is cast ([`strike_wall`] damages what was met).
/// The pellets keep the eye as their start and the line's direction, so the surface effect finds the wall again.
#[must_use]
pub fn wall_hits(class: &ScatterClass, eye: Vec3, along: Vec3, distance: f32) -> Vec<HitscanHit> {
    (0..class.pellets)
        .map(|pellet| HitscanHit {
            pellet,
            origin: eye,
            direction: along,
            point: eye + along * distance,
            distance,
            target: None,
            killed: false,
            thick: None,
        })
        .collect()
}

/// Deal the pellets `hits` of [`wall_hits`] to whichever of `targets` the wall test `met`: a door, a prop or a
/// puppet between the eye and the muzzle takes every pellet. Level geometry takes nothing.
pub fn strike_wall(
    class: &ScatterClass,
    hits: &mut [HitscanHit],
    met: Hit,
    owner: TargetId,
    damage_multiplier: f32,
    targets: &mut [&mut dyn DamageTarget],
) {
    let Some(target) = targets
        .iter_mut()
        .find(|t| crate::projectile::met(&***t, &met))
    else {
        return;
    };
    let amount = (class.damage * damage_multiplier).trunc();
    for hit in hits {
        hit.target = Some(target.target_id());
        // The thin line from the eye finds it again only by luck of rounding: keep it for the effect.
        hit.thick = Some(met);
        hit.killed = amount != 0.0
            && target.receive_damage(DamageHit {
                impulse: None,
                amount,
                damage_type: class.damage_type,
                dealer: owner,
                direction: hit.direction,
                point: hit.point,
            });
    }
}

/// The body the thick part of a pellet's ray meets: a sphere of `radius` swept along the line
/// through `bodies` alone. `None` when `world`'s level geometry stands between the line and the
/// point met, so the thickness never reaches behind a wall.
fn thick_hit(
    world: &dyn SpatialQuery,
    bodies: &dyn SpatialQuery,
    radius: f32,
    origin: Vec3,
    direction: Vec3,
    range: f32,
    exclude: Option<ColliderId>,
) -> Option<Hit> {
    if radius <= 0.0 {
        return None;
    }
    let filter = QueryFilter {
        exclude,
        statics: false,
        ..QueryFilter::default()
    };
    let hit = bodies
        .shapecast(
            &Shape::Sphere { radius },
            origin,
            direction * range,
            &filter,
        )
        .ok()
        .flatten()?;
    let centre = origin + direction * hit.distance;
    let to_body = hit.point - centre;
    let geometry = QueryFilter {
        dynamics: false,
        front_only: true,
        ..QueryFilter::default()
    };
    let blocked = ray_hit(world, centre, to_body, to_body.length() - 0.01, &geometry);
    blocked.is_none().then_some(hit)
}

/// Fire one shot of `class`: every pellet (module docs: a thin line through `world` and a thick
/// one through `bodies`, the colliders of the `targets`; the nearer of the two stops it), scattered
/// per `docs/re/hitscan-shot.md` section 4, damaging whichever [`DamageTarget`] in `targets` its
/// ray's collider resolves to (section 5.1 step 5's damage record, `amount = trunc(class.damage *
/// damage_multiplier)` — truncated toward zero, matching section 5.3's own rounding rule exactly;
/// a pellet that hits nothing a [`DamageTarget`] owns does not call
/// [`DamageTarget::receive_damage`] at all). `owner` is the shooter's own [`TargetId`] (T09-003:
/// the hit's own dealer, for kill credit and the knockback direction, which is this pellet's own
/// travel direction); `owner_exclude` is the shooter's own collider, if it has one in `world`
/// (excluded from every pellet's ray, `QueryFilter::exclude`); `rng` supplies every pellet's own
/// `(u1, u2)` pair, in pellet order.
#[allow(clippy::too_many_arguments)]
pub fn fire_hitscan(
    class: &ScatterClass,
    origin: Vec3,
    orientation: Quat,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    rng: &mut dyn ScatterRng,
    world: &dyn SpatialQuery,
    bodies: &dyn SpatialQuery,
    targets: &mut [&mut dyn DamageTarget],
) -> Vec<HitscanHit> {
    let filter = ignore_collider(owner_exclude);
    let mut hits = Vec::with_capacity(class.pellets as usize);
    for index in 0..class.pellets {
        let (u1, u2) = rng.next_pair();
        let local = pellet_local_direction(
            class.pattern,
            class.stretch,
            class.scatter_distance,
            class.radius_min,
            class.radius_max,
            u1,
            u2,
            index,
        );
        let direction = (orientation * local).try_normalize().unwrap_or(Vec3::NEG_Z);
        let range = class.range.max(0.0);
        let thin = ray_hit(world, origin, direction, range, &filter);
        let thick = thick_hit(
            world,
            bodies,
            class.ray_radius,
            origin,
            direction,
            range,
            owner_exclude,
        )
        // A body the line itself runs into is met where the line enters it.
        .filter(|t| thin.is_none_or(|h| h.collider != t.collider && t.distance < h.distance));
        let hit = thick.or(thin);
        let (point, distance) = match hit {
            Some(h) => (h.point, h.distance),
            None => (origin + direction * range, range),
        };
        let target = hit.and_then(|h| {
            targets
                .iter()
                .find(|t| crate::projectile::met(&***t, &h))
                .map(|t| t.target_id())
        });
        let mut killed = false;
        if let Some(id) = target {
            let amount = (class.damage * damage_multiplier).trunc();
            if amount != 0.0
                && let Some(t) = targets.iter_mut().find(|t| t.target_id() == id)
            {
                let hit = DamageHit {
                    impulse: None,
                    amount,
                    damage_type: class.damage_type,
                    dealer: owner,
                    direction,
                    point,
                };
                killed = t.receive_damage(hit);
            }
        }
        hits.push(HitscanHit {
            pellet: index,
            origin,
            direction,
            point,
            distance,
            target,
            killed,
            thick,
        });
    }
    hits
}

#[cfg(test)]
#[path = "hitscan_tests.rs"]
mod tests;
