//! Weapon ballistics queries (roadmap T07-010): the physics-layer entry points a hitscan shot or
//! a flying projectile asks of the world — a thin ray (a bullet pellet), a swept sphere (a
//! projectile's own touch test) and a splash query (an explosion's area damage). This module adds
//! **no new geometry**: every function here is a thin, named wrapper over
//! [`crate::query::SpatialQuery`]/[`crate::query::QueryWorld`], so gameplay code (`ss2-game`'s
//! `hitscan.rs` and `projectile.rs`) can ask for "the nearest thing a bullet meets" or "what is in
//! the blast" without re-deriving a [`QueryFilter`] and a [`Shape`] at every call site.
//!
//! ## Penetration, ricochet and hit zones: not modelled, and not in the original
//!
//! The clean-room specs this crate is built from were read specifically for these three
//! mechanics, and **none of the six hitscan weapons, nor the generic projectile, has any of
//! them**:
//!
//! - **Penetration.** `docs/re/hitscan-shot.md` section 5.1 describes exactly one ray per pellet,
//!   stopped by the first thing it meets (`cldCheckRay`); nothing in that section, or in
//!   `docs/re/projectile-classes.md` section 5.1's `CollisionCheck`, lets a *bullet* pass through
//!   a target and keep going. `projectile-classes.md` section 4 does name a **piercing power**
//!   member (`bp_slPiercingPowerMin`/`Max`) that lets a **projectile** fly through an entity whose
//!   own "piercing resilience" is lower (arrows and similar, 7 of 94 files) — that is a
//!   projectile-class mechanic already modelled by `ss2_game::projectile` as a documented "not
//!   modelled" gap (its module docs list "piercing"), not a hitscan one, and this module does not
//!   add it either: a ray here always stops at the first solid thing it meets, same as the spec.
//! - **Ricochet.** No bullet, pellet or ray description in `hitscan-shot.md`, `projectile-classes.md`
//!   or `weapon-runtime-behaviour.md` deflects off a surface and keeps travelling; a ray either
//!   hits (and, for a bullet, stops there) or reaches its range. Not in the original: not
//!   implemented here.
//! - **Hit zones (head/limbs).** No spec of this family names a body sub-region, a headshot
//!   multiplier or any per-limb damage scaling; `hitscan-shot.md` section 5.1's damage record
//!   carries one amount, one damage type and one hull, period. The "hull" field it does carry
//!   (`en_fRayRadius`'s own hit; `docs/re/puppet-damage.md` is the spec for what a *target* does
//!   with a hull on its own body, out of this crate's scope) is the closest analogue, and it is
//!   about which part of a multi-hull **model** was hit for effect placement, not a damage
//!   multiplier. Not in the original: not implemented here.
//!
//! ## Splash and line of sight
//!
//! `docs/re/projectile-classes.md` section 5.1's `OnExplode` and
//! `docs/re/weapon-runtime-behaviour.md` sections 3-4 describe the area damage as a pure function
//! of **distance** from the blast centre (full damage inside the hot spot, falling off to zero
//! over the fall-off distance, provisional curve per `ss2_game::projectile`'s own module docs) —
//! neither spec gates it on a line-of-sight test to the target. [`splash_query`] still reports a
//! `line_of_sight` flag per candidate because it is a query any caller of area damage may want
//! (e.g. "don't throw a gib effect through a wall"), but nothing in this crate uses it to decide
//! whether `ss2_game::projectile::apply_explosion`-style damage is dealt: that stays pure
//! distance falloff, matching the spec exactly.

use crate::geometry::Ray;
use crate::query::{ColliderId, Hit, QueryError, QueryFilter, QueryWorld, Shape, SpatialQuery};
use ss2_core::math::Vec3;

/// The default filter, but ignoring `exclude` (the shooter's own collider) when it is `Some` —
/// every ray or sweep a weapon casts starts at the shooter's own body, and the shooter must never
/// hit itself (`docs/re/hitscan-shot.md` section 5.1: the ray's "owner as the avatar, never hit by
/// its own ray"). `None` excludes nothing. A face of the level stops a shot at its front only, as in the original
/// (T07-062): its back is not drawn, and what is not seen does not stop a bullet.
#[must_use]
pub fn ignore_collider(exclude: Option<ColliderId>) -> QueryFilter {
    QueryFilter {
        exclude,
        front_only: true,
        ..QueryFilter::default()
    }
}

/// The nearest thing a ray from `origin` towards `dir` meets within `range` (a hitscan pellet,
/// `docs/re/hitscan-shot.md` section 5.1 step 4: "a ray is cast from the origin along the
/// scattered direction for `en_fBulletShootDistance` metres"). `None` for a zero `dir`, a
/// negative `range` or no hit; `range` is clamped to `0.0` and above before the cast (a caller
/// that computed a negative range by mistake gets "no hit", not a panic).
pub fn ray_hit(
    world: &dyn SpatialQuery,
    origin: Vec3,
    dir: Vec3,
    range: f32,
    filter: &QueryFilter,
) -> Option<Hit> {
    let ray = Ray::new(origin, dir)?;
    world.raycast(&ray, range.max(0.0), filter)
}

/// The first thing a sphere of `radius` meets while moving from `from` to `to` (a projectile's own
/// touch test, `docs/re/projectile-classes.md` section 5.1's `OnHullTouched`/`CollisionCheck`: the
/// continuous sweep is what keeps a fast-moving projectile from tunnelling through a thin wall in
/// one step — `ss2_game::projectile::ProjectileWorld::step_one` casts exactly this each tick).
/// `Err` only for a bad `radius` or non-finite position (never "no hit": that is `Ok(None)`).
pub fn sweep_hit(
    world: &dyn SpatialQuery,
    radius: f32,
    from: Vec3,
    to: Vec3,
    filter: &QueryFilter,
) -> Result<Option<Hit>, QueryError> {
    world.shapecast(&Shape::Sphere { radius }, from, to - from, filter)
}

/// One collider an explosion's blast radius reaches (`docs/re/projectile-classes.md` section 5.1's
/// area damage: "applied within the hot spot and fall-off").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplashHit {
    /// The collider found within the radius.
    pub collider: ColliderId,
    /// Its distance from the blast centre (the input to the area-damage falloff curve,
    /// `ss2_game::projectile::area_damage_at`).
    pub distance: f32,
    /// Whether a ray from the centre to this collider's position meets nothing else first (module
    /// docs: not used by the original's own area-damage formula, which is distance only; offered
    /// for callers that want it, e.g. to gate a cosmetic effect).
    pub line_of_sight: bool,
}

/// Every moving collider within `radius` of `centre`, each with its distance and a line-of-sight
/// flag (module docs). The static world is never returned (it has no [`ColliderId`] to report);
/// `filter.statics` only affects whether the line-of-sight ray considers the static world a
/// blocker. Results are sorted by [`ColliderId`] (deterministic for a given [`QueryWorld`]
/// regardless of the order [`QueryWorld::set_dynamic`] was given).
pub fn splash_query(
    world: &QueryWorld,
    centre: Vec3,
    radius: f32,
    filter: &QueryFilter,
) -> Vec<SplashHit> {
    let probe_filter = QueryFilter {
        statics: false,
        dynamics: true,
        ..*filter
    };
    let mut overlaps = Vec::new();
    if world
        .overlap(
            &Shape::Sphere { radius },
            centre,
            &probe_filter,
            &mut overlaps,
        )
        .is_err()
    {
        return Vec::new();
    }
    let mut out: Vec<SplashHit> = overlaps
        .into_iter()
        .filter_map(|ov| ov.collider)
        .filter_map(|id| {
            let position = world.dynamic_position(id)?;
            let distance = (position - centre).length();
            let line_of_sight = if distance < 1e-6 {
                true
            } else {
                let los_filter = QueryFilter {
                    exclude: Some(id),
                    statics: filter.statics,
                    dynamics: true,
                    mask: filter.mask,
                    front_only: filter.front_only,
                    middle: None,
                    leaves: false,
                };
                Ray::new(centre, position - centre)
                    .is_none_or(|ray| world.raycast(&ray, distance - 1e-3, &los_filter).is_none())
            };
            Some(SplashHit {
                collider: id,
                distance,
                line_of_sight,
            })
        })
        .collect();
    out.sort_by_key(|h| h.collider);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::DynamicCollider;
    use crate::spatial::{Layers, TriMesh};

    fn sphere_collider(id: u64, position: Vec3) -> DynamicCollider {
        DynamicCollider {
            id: ColliderId(id),
            layers: Layers::ALL,
            shape: Shape::Sphere { radius: 1.0 },
            position,
            material: Default::default(),
        }
    }

    #[test]
    fn ray_hit_takes_the_nearest_collider_and_ignores_the_shooter() {
        let mut world = QueryWorld::new();
        world.set_dynamic(vec![
            sphere_collider(1, Vec3::new(0.0, 0.0, -5.0)), // the shooter
            sphere_collider(2, Vec3::new(0.0, 0.0, -10.0)),
            sphere_collider(3, Vec3::new(0.0, 0.0, -20.0)),
        ]);
        let filter = ignore_collider(Some(ColliderId(1)));
        let hit = ray_hit(&world, Vec3::ZERO, Vec3::NEG_Z, 100.0, &filter).unwrap();
        assert_eq!(hit.collider, Some(ColliderId(2)), "the next one along");
        assert!((hit.distance - 9.0).abs() < 1e-4, "{hit:?}");

        // With nothing excluded the shooter itself is hit first.
        let hit = ray_hit(
            &world,
            Vec3::ZERO,
            Vec3::NEG_Z,
            100.0,
            &QueryFilter::default(),
        )
        .unwrap();
        assert_eq!(hit.collider, Some(ColliderId(1)));

        // No hit beyond the range, and a zero direction is refused outright.
        assert!(
            ray_hit(
                &world,
                Vec3::ZERO,
                Vec3::NEG_Z,
                2.0,
                &QueryFilter::default()
            )
            .is_none()
        );
        assert!(
            ray_hit(
                &world,
                Vec3::ZERO,
                Vec3::ZERO,
                100.0,
                &QueryFilter::default()
            )
            .is_none()
        );
    }

    #[test]
    fn sweep_hit_against_a_thin_wall_does_not_tunnel() {
        let v = [
            Vec3::new(-5.0, -5.0, 0.0),
            Vec3::new(5.0, -5.0, 0.0),
            Vec3::new(5.0, 5.0, 0.0),
            Vec3::new(-5.0, 5.0, 0.0),
        ];
        let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
        let mut world = QueryWorld::new();
        world
            .set_static(mesh, vec![Default::default(), Default::default()])
            .unwrap();
        // A fast step (one tick's worth of a grenade-launcher-speed projectile) that would pass
        // straight through a wall if it were only tested at its end point.
        let hit = sweep_hit(
            &world,
            0.1,
            Vec3::new(0.0, 0.0, -50.0),
            Vec3::new(0.0, 0.0, 50.0),
            &QueryFilter::default(),
        )
        .unwrap()
        .expect("the sweep must catch the wall, not pass through it");
        assert!((hit.distance - 49.9).abs() < 1e-3, "{hit:?}");
        assert_eq!(hit.collider, None, "the static wall");
    }

    #[test]
    fn splash_query_lists_colliders_in_radius_with_distance_and_line_of_sight() {
        let mut world = QueryWorld::new();
        world.set_dynamic(vec![
            sphere_collider(10, Vec3::new(3.0, 0.0, 0.0)), // in radius, clear sight
            sphere_collider(11, Vec3::new(20.0, 0.0, 0.0)), // out of radius
        ]);
        let hits = splash_query(&world, Vec3::ZERO, 5.0, &QueryFilter::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].collider, ColliderId(10));
        assert!((hits[0].distance - 3.0).abs() < 1e-4);
        assert!(hits[0].line_of_sight);

        // A thin wall between the centre and the target blocks line of sight but not the radius
        // query itself (the wall has no collider id to report).
        let v = [
            Vec3::new(1.5, -5.0, -5.0),
            Vec3::new(1.5, -5.0, 5.0),
            Vec3::new(1.5, 5.0, 5.0),
            Vec3::new(1.5, 5.0, -5.0),
        ];
        world
            .set_static(
                TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap(),
                vec![Default::default(), Default::default()],
            )
            .unwrap();
        let hits = splash_query(&world, Vec3::ZERO, 5.0, &QueryFilter::default());
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].line_of_sight, "the wall blocks it");
    }

    #[test]
    fn splash_query_is_deterministic() {
        let mut world = QueryWorld::new();
        world.set_dynamic(vec![
            sphere_collider(3, Vec3::new(1.0, 0.0, 0.0)),
            sphere_collider(1, Vec3::new(-1.0, 0.0, 0.0)),
            sphere_collider(2, Vec3::new(0.0, 1.0, 0.0)),
        ]);
        let a = splash_query(&world, Vec3::ZERO, 10.0, &QueryFilter::default());
        let b = splash_query(&world, Vec3::ZERO, 10.0, &QueryFilter::default());
        assert_eq!(a, b);
        assert_eq!(
            a.iter().map(|h| h.collider).collect::<Vec<_>>(),
            vec![ColliderId(1), ColliderId(2), ColliderId(3)],
            "sorted by collider id"
        );
    }
}
