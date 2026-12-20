//! The world a missile of a remote seat flies in during its first second (T08-066): the live
//! static geometry, and the moving colliders as they were when the shooter's view was drawn.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{
    DynamicCollider, Hit, Overlap, QueryError, QueryFilter, QueryWorld, Shape, SpatialQuery,
};

/// `live` for the static world, a world of the past for the moving colliders; no other part of the
/// live moving world is ever consulted.
pub(crate) struct LagView<'a> {
    live: &'a dyn SpatialQuery,
    past: QueryWorld,
}

impl<'a> LagView<'a> {
    pub(crate) fn new(live: &'a dyn SpatialQuery, colliders: Vec<DynamicCollider>) -> Self {
        let mut past = QueryWorld::new();
        past.set_dynamic(colliders);
        Self { live, past }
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
        nearer(
            self.live.raycast(ray, max_distance, &statics(filter)),
            self.past.raycast(ray, max_distance, &movers(filter)),
        )
    }

    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
        let from = out.len();
        self.live
            .raycast_all(ray, max_distance, &statics(filter), out);
        self.past
            .raycast_all(ray, max_distance, &movers(filter), out);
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
        Ok(nearer(wall, body))
    }

    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError> {
        self.live.overlap(shape, at, &statics(filter), out)?;
        self.past.overlap(shape, at, &movers(filter), out)
    }
}
