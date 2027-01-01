//! The world a missile of a remote seat flies in during its first second (T08-066): the live
//! static geometry, the targets as they were when the shooter's view was drawn, and every other
//! moving collider (the doors, the lifts) where it is now, which is where the shooter's own machine
//! puts them: with its predicted player, not with the bodies it draws (T08-195).

use std::collections::BTreeSet;

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::moving::Moving;
use ss2_physics::query::{
    ColliderId, Hit, Overlap, QueryError, QueryFilter, QueryWorld, Shape, SpatialQuery,
};

/// `live` for the static world, a world of the past for the targets, `rest` for what else moves; no other part of the
/// live moving world is ever consulted.
pub(crate) struct LagView<'a> {
    live: &'a dyn SpatialQuery,
    past: QueryWorld,
    rest: &'a QueryWorld,
}

/// Those of `moving` that are none of `targets`, in a world of their own.
pub(crate) fn all_but(moving: &Moving, targets: &BTreeSet<ColliderId>) -> QueryWorld {
    let mut others = moving.assemblies();
    others.retain_assemblies(|part| part.id.is_none_or(|id| !targets.contains(&id)));
    let loose = moving.loose().iter();
    others.set_loose(
        loose
            .filter(|c| !targets.contains(&c.id))
            .copied()
            .collect(),
    );
    let mut world = QueryWorld::new();
    *world.moving_mut() = others;
    world
}

impl<'a> LagView<'a> {
    /// `past`: a world of the targets alone; `rest`: [`all_but`] them.
    pub(crate) const fn new(
        live: &'a dyn SpatialQuery,
        past: QueryWorld,
        rest: &'a QueryWorld,
    ) -> Self {
        Self { live, past, rest }
    }
}

fn statics(f: &QueryFilter) -> QueryFilter {
    QueryFilter {
        dynamics: false,
        ..*f
    }
}

fn movers(f: &QueryFilter) -> QueryFilter {
    QueryFilter {
        statics: false,
        ..*f
    }
}

fn nearer(a: Option<Hit>, b: Option<Hit>) -> Option<Hit> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.distance < a.distance { b } else { a }),
        (a, b) => a.or(b),
    }
}

impl SpatialQuery for LagView<'_> {
    fn raycast(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter) -> Option<Hit> {
        let moving = movers(filter);
        nearer(
            self.live.raycast(ray, max_distance, &statics(filter)),
            nearer(
                self.past.raycast(ray, max_distance, &moving),
                self.rest.raycast(ray, max_distance, &moving),
            ),
        )
    }

    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
        let from = out.len();
        self.live
            .raycast_all(ray, max_distance, &statics(filter), out);
        for world in [&self.past, self.rest] {
            world.raycast_all(ray, max_distance, &movers(filter), out);
        }
        out[from..].sort_by(|a, b| a.distance.total_cmp(&b.distance));
    }

    fn shapecast(
        &self,
        shape: &Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<Hit>, QueryError> {
        let wall = self.live.shapecast(shape, from, delta, &statics(filter))?;
        let body = self.past.shapecast(shape, from, delta, &movers(filter))?;
        let other = self.rest.shapecast(shape, from, delta, &movers(filter))?;
        Ok(nearer(wall, nearer(body, other)))
    }

    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError> {
        self.live.overlap(shape, at, &statics(filter), out)?;
        self.past.overlap(shape, at, &movers(filter), out)?;
        self.rest.overlap(shape, at, &movers(filter), out)
    }
}
