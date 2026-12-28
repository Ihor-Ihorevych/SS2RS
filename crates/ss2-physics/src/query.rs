//! The physics query contract (roadmap T07-004, `docs/rfcs/0007-physics-query-api.md`): how
//! gameplay, the character controller, hit scanning and AI ask the world "what is there?".
//!
//! Four questions: [`SpatialQuery::raycast`] (a ray), [`SpatialQuery::raycast_all`] (everything
//! along a ray), [`SpatialQuery::shapecast`] (move a shape
//! along a line and find where it first touches something) and [`SpatialQuery::overlap`] (what does a
//! shape at a place touch). Every answer is a [`Hit`] or an [`Overlap`] that says **where**, with
//! what **normal**, on what **material** and which **collider** (an entity's body; `None` is the
//! static world). A [`QueryFilter`] chooses layers, one collider to ignore and whether to look at
//! the static world, the moving colliders, or both.
//!
//! [`QueryWorld`] is the reference implementation: a static triangle mesh plus the moving colliders
//! of this tick, rebuilt each tick ([`QueryWorld::set_dynamic`]). It answers every shape against
//! every other, the static world included (T07-004b); a combination an implementation cannot
//! answer correctly is **refused** with [`QueryError::Unsupported`] rather than answered wrongly
//! (the matrix is in `docs/PHYSICS_QUERIES.md`).

use std::collections::BTreeSet;
use std::fmt;

use crate::geometry::{
    Aabb, Capsule, Obb, Ray, Sphere, SweepHit, closest_on_segment, closest_points_segment_segment,
    is_left,
};
use crate::probe::{Probe, solid_of, swept_bounds};
use crate::spatial::{Bvh, Layers, TriMesh};
use crate::turned::{Contact, Solid, capsule_axis, cylinder_reach};
use ss2_core::math::{Quat, Vec3};

/// The identity of a moving collider (an entity's body); assigned by the simulation.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ColliderId(pub u64);

/// A physical material: what a surface is made of (grass, metal), for footstep sounds, impact
/// effects and friction. The table that says what each id means is T07-009.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct PhysMaterialId(pub u16);

/// What a query looks at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueryFilter {
    /// Only things on a layer of this mask are considered.
    pub mask: Layers,
    /// A collider to ignore (a shooter's own body).
    pub exclude: Option<ColliderId>,
    /// Look at the static world.
    pub statics: bool,
    /// Look at the moving colliders.
    pub dynamics: bool,
    /// The query is a shot's (or looks along one): a ray and a sphere cast pass through the static world's one-sided
    /// triangles from behind ([`TriMesh::set_one_sided`], T07-062). Other shapes do not look at it.
    pub front_only: bool,
    /// The capsule asked about is part of a body with its middle here: the static world's one-sided triangles this
    /// point is behind do not touch it, unless their surface is double-sided (T09-870). Other shapes and a ray do
    /// not look at it.
    pub middle: Option<Vec3>,
    /// The capsule cast is a body that may leave what it stands in: a thing it overlaps at the start and moves out
    /// of (or along) does not stop it, and does not hide what else is on its way (T09-876). Other shapes and an
    /// overlap do not look at it.
    pub leaves: bool,
}

impl Default for QueryFilter {
    /// Everything: all layers, nothing excluded, static and moving.
    fn default() -> Self {
        Self {
            mask: Layers::ALL,
            exclude: None,
            statics: true,
            dynamics: true,
            front_only: false,
            middle: None,
            leaves: false,
        }
    }
}

/// A shape to cast or to test for overlap.
///
/// Serialisable so that what a saved game keeps of a body (the hit volumes of a dying puppet)
/// can be written out.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    /// A sphere.
    Sphere {
        /// The radius.
        radius: f32,
    },
    /// A capsule standing along the Y axis: a cylinder of length `2 * half_height` with a
    /// hemisphere at each end (the character controller's shape).
    Capsule {
        /// Half the length of the straight part.
        half_height: f32,
        /// The radius.
        radius: f32,
    },
    /// An axis-aligned box.
    Box {
        /// Half the size along each axis.
        half_extents: Vec3,
    },
    /// A box turned about its centre (RFC 0007 amendments 2 and 4).
    TurnedBox {
        /// Half the size along each of the box's own axes.
        half_extents: Vec3,
        /// Its orientation.
        rotation: Quat,
    },
    /// A cylinder along its turned Y axis. **A moving collider only**: as the probe of a cast or an
    /// overlap it is refused.
    Cylinder {
        /// Half its length.
        half_height: f32,
        /// The radius.
        radius: f32,
        /// Its orientation.
        rotation: Quat,
    },
    /// A capsule along its turned Y axis (see [`Shape::Capsule`]).
    TurnedCapsule {
        /// Half the length of the straight part.
        half_height: f32,
        /// The radius.
        radius: f32,
        /// Its orientation.
        rotation: Quat,
    },
}

impl Shape {
    fn validate(&self) -> Result<(), QueryError> {
        let ok = match *self {
            Self::Sphere { radius } => radius.is_finite() && radius >= 0.0,
            Self::Capsule {
                half_height,
                radius,
            } => {
                half_height.is_finite() && half_height >= 0.0 && radius.is_finite() && radius >= 0.0
            }
            Self::Box { half_extents } => {
                half_extents.is_finite() && half_extents.cmpge(Vec3::ZERO).all()
            }
            Self::TurnedBox {
                half_extents,
                rotation,
            } => {
                half_extents.is_finite() && half_extents.cmpge(Vec3::ZERO).all() && turns(rotation)
            }
            Self::Cylinder {
                half_height,
                radius,
                rotation,
            }
            | Self::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => {
                half_height.is_finite()
                    && half_height >= 0.0
                    && radius.is_finite()
                    && radius >= 0.0
                    && turns(rotation)
            }
        };
        if ok {
            Ok(())
        } else {
            Err(QueryError::BadInput(
                "a shape has a negative or non-finite size",
            ))
        }
    }

    /// The box around the shape placed at `at`.
    #[must_use]
    pub fn bounds_at(&self, at: Vec3) -> Aabb {
        match *self {
            Self::Sphere { radius } => Aabb::from_center_half(at, Vec3::splat(radius)),
            Self::Capsule {
                half_height,
                radius,
            } => Aabb::from_center_half(at, Vec3::new(radius, half_height + radius, radius)),
            Self::Box { half_extents } => Aabb::from_center_half(at, half_extents),
            Self::TurnedBox {
                half_extents,
                rotation,
            } => Obb::new(at, half_extents, rotation).bounding_aabb(),
            Self::Cylinder {
                half_height,
                radius,
                rotation,
            } => Aabb::from_center_half(at, cylinder_reach(rotation, half_height, radius)),
            Self::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => {
                let (a, b) = capsule_axis(at, rotation, half_height);
                Aabb::new(
                    a.min(b) - Vec3::splat(radius),
                    a.max(b) + Vec3::splat(radius),
                )
            }
        }
    }

    /// The shape at `at` as a turned solid; `None` for the upright and axis-aligned shapes.
    fn solid_at(&self, at: Vec3) -> Option<Solid> {
        match *self {
            Self::Sphere { .. } | Self::Capsule { .. } | Self::Box { .. } => None,
            Self::TurnedBox {
                half_extents,
                rotation,
            } => Some(Solid::Box(Obb::new(at, half_extents, rotation))),
            Self::Cylinder {
                half_height,
                radius,
                rotation,
            } => Some(Solid::Cylinder {
                center: at,
                rotation,
                half_height,
                radius,
            }),
            Self::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => {
                let (a, b) = capsule_axis(at, rotation, half_height);
                Some(Solid::Capsule(Capsule::new(a, b, radius)))
            }
        }
    }

    /// Whether the shape may probe the world (a cylinder is a moving collider only).
    fn probes(&self) -> Result<(), QueryError> {
        match self {
            Self::Cylinder { .. } => Err(QueryError::Unsupported(
                "a cylinder is a moving collider only",
            )),
            _ => Ok(()),
        }
    }
}

/// A rotation that can turn a shape.
fn turns(rotation: Quat) -> bool {
    rotation.is_finite() && (rotation.length_squared() - 1.0).abs() < 1e-2
}

fn capsule_at(at: Vec3, half_height: f32, radius: f32) -> Capsule {
    Capsule::new(
        at - Vec3::new(0.0, half_height, 0.0),
        at + Vec3::new(0.0, half_height, 0.0),
        radius,
    )
}

/// What a ray or a cast met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// How far along the ray, or how far the shape travelled (not the fraction), to the hit.
    pub distance: f32,
    /// The contact point on the thing that was hit (for a box cast, the box's centre at the hit).
    pub point: Vec3,
    /// The surface normal, unit, pointing away from the thing that was hit.
    pub normal: Vec3,
    /// The material of the surface.
    pub material: PhysMaterialId,
    /// The collider that was hit; `None` is the static world.
    pub collider: Option<ColliderId>,
    /// The ray started inside, or the shape already overlapped the thing: `distance` is 0 and the
    /// normal is the way out.
    pub started_overlapping: bool,
    /// The triangle of the static world that was hit: its index in the [`TriMesh`] given to
    /// [`QueryWorld::set_static`] (for decals and per-triangle effects); `None` for a moving
    /// collider.
    pub triangle: Option<u32>,
}

/// One thing a shape overlaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlap {
    /// The collider; `None` is the static world (one entry per distinct material).
    pub collider: Option<ColliderId>,
    /// The material.
    pub material: PhysMaterialId,
}

/// Why a query was not answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// This combination of shapes is not implemented yet; the answer would be wrong, so there is none.
    Unsupported(&'static str),
    /// A size or position is negative, NaN or infinite.
    BadInput(&'static str),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::BadInput(what) => write!(f, "bad input: {what}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// The questions the rest of the engine asks of the physical world.
pub trait SpatialQuery {
    /// The nearest thing the ray meets within `max_distance`.
    fn raycast(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter) -> Option<Hit>;

    /// **Append** everything the ray meets within `max_distance` to `out`, nearest first (a
    /// bullet that pierces): each triangle of the static world it crosses, and each moving
    /// collider once, where the ray enters it (at 0 with `started_overlapping` if it starts
    /// inside). Hits at the same distance are ordered the static world first, by triangle index,
    /// then the moving colliders by id. A bad length appends nothing.
    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>);

    /// Move `shape` from `from` by `delta` and find the first thing it touches.
    fn shapecast(
        &self,
        shape: &Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<Hit>, QueryError>;

    /// **Append** what `shape` placed at `at` touches to `out`: the static world's materials
    /// first (sorted), then the moving colliders by id.
    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError>;
}

/// A moving collider for one tick.
///
/// ```
/// use ss2_core::math::Vec3;
/// use ss2_physics::geometry::Ray;
/// use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery};
/// use ss2_physics::spatial::Layers;
///
/// let mut world = QueryWorld::new();
/// world.set_dynamic(vec![DynamicCollider {
///     id: ColliderId(7),
///     layers: Layers::ALL,
///     shape: Shape::Sphere { radius: 1.0 },
///     position: Vec3::new(0.0, 0.0, -10.0),
///     material: PhysMaterialId(3),
/// }]);
/// let ray = Ray::new(Vec3::ZERO, Vec3::NEG_Z).unwrap();
/// let hit = world.raycast(&ray, 100.0, &QueryFilter::default()).unwrap();
/// assert_eq!((hit.distance, hit.collider), (9.0, Some(ColliderId(7))));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicCollider {
    /// Its identity.
    pub id: ColliderId,
    /// The layers it is on.
    pub layers: Layers,
    /// Its shape.
    pub shape: Shape,
    /// Where it is (the centre of the shape).
    pub position: Vec3,
    /// What it is made of.
    pub material: PhysMaterialId,
}

/// The reference implementation of [`SpatialQuery`]: a static triangle mesh and the moving
/// colliders of this tick.
pub struct QueryWorld {
    statics: Option<TriMesh>,
    materials: Vec<PhysMaterialId>,
    dynamics: Vec<DynamicCollider>,
    tree: Bvh<u32>,
}

impl Default for QueryWorld {
    fn default() -> Self {
        Self::new()
    }
}

struct Candidate {
    distance: f32,
    point: Vec3,
    normal: Vec3,
    started_overlapping: bool,
}

impl QueryWorld {
    /// An empty world.
    pub fn new() -> Self {
        Self {
            statics: None,
            materials: Vec::new(),
            dynamics: Vec::new(),
            tree: Bvh::build(Vec::new()),
        }
    }

    /// Call `visit` with the corners of every triangle of the static world whose own box touches `region`, among those
    /// on a layer of `mask`, in no particular order.
    pub fn static_triangles(&self, region: &Aabb, mask: Layers, visit: &mut impl FnMut([Vec3; 3])) {
        if let Some(mesh) = &self.statics {
            mesh.query_bounds(region, mask, &mut |i| {
                let t = mesh.triangle(i);
                visit([t.a, t.b, t.c]);
            });
        }
    }

    /// Set the static world: a mesh and **one material per triangle**.
    pub fn set_static(
        &mut self,
        mesh: TriMesh,
        materials: Vec<PhysMaterialId>,
    ) -> Result<(), QueryError> {
        if materials.len() != mesh.triangle_count() {
            return Err(QueryError::BadInput("one material per triangle is needed"));
        }
        self.statics = Some(mesh);
        self.materials = materials;
        Ok(())
    }

    /// Take triangles of the static world out of every query, or put them back
    /// ([`TriMesh::set_solid`], RFC 0007 amendment 3). Nothing happens without a static world.
    pub fn set_static_solid(&mut self, changes: &[(std::ops::Range<u32>, bool)]) {
        if let Some(mesh) = &mut self.statics {
            mesh.set_solid(changes);
        }
    }

    /// Replace the moving colliders (call it each tick). They are kept sorted by id, so the
    /// order they are given in never changes an answer. While the same colliders are given again, moved or
    /// not, the tree over them is kept and only fitted to where they are now (T07-093); no answer depends on
    /// which of the two was done.
    pub fn set_dynamic(&mut self, mut colliders: Vec<DynamicCollider>) {
        colliders.sort_by_key(|c| c.id);
        let same = self.tree.len() == colliders.len()
            && self.dynamics.len() == colliders.len()
            && self
                .dynamics
                .iter()
                .zip(&colliders)
                .all(|(a, b)| a.id == b.id);
        if same
            && self.tree.refit(|&i| {
                let c = &colliders[i as usize];
                (c.shape.bounds_at(c.position), c.layers)
            })
        {
            self.dynamics = colliders;
            return;
        }
        let items = colliders
            .iter()
            .enumerate()
            .map(|(i, c)| (c.shape.bounds_at(c.position), c.layers, i as u32))
            .collect();
        self.tree = Bvh::build(items);
        self.dynamics = colliders;
    }

    /// `id`'s current position, if it is one of the colliders given to
    /// [`QueryWorld::set_dynamic`] this tick (`crate::ballistics::splash_query`'s own distance
    /// calculation; `None` is "not a moving collider", not an error).
    pub fn dynamic_position(&self, id: ColliderId) -> Option<Vec3> {
        self.dynamics
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.position)
    }

    /// The answer for moving collider `index`.
    fn dynamic_hit(&self, cand: Candidate, index: usize) -> Hit {
        let c = &self.dynamics[index];
        Hit {
            distance: cand.distance,
            point: cand.point,
            normal: cand.normal,
            material: c.material,
            collider: Some(c.id),
            started_overlapping: cand.started_overlapping,
            triangle: None,
        }
    }

    fn ray_candidate(c: &DynamicCollider, ray: &Ray, limit: f32) -> Option<Candidate> {
        let hit = match c.shape {
            Shape::Sphere { radius } => Sphere::new(c.position, radius).raycast(ray, limit),
            Shape::Capsule {
                half_height,
                radius,
            } => capsule_at(c.position, half_height, radius).raycast(ray, limit),
            Shape::Box { half_extents } => {
                Aabb::from_center_half(c.position, half_extents).raycast(ray, limit)
            }
            Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. } => {
                c.shape.solid_at(c.position)?.raycast(ray, limit)
            }
        }?;
        Some(Candidate {
            distance: hit.t,
            point: hit.point,
            normal: hit.normal,
            started_overlapping: hit.inside,
        })
    }

    /// A point moving from `from` by `delta` against a solid capsule `k`: where it stops (the
    /// travel, the point, the normal) or that it starts inside (with the way out).
    fn point_against_capsule(k: &Capsule, from: Vec3, delta: Vec3) -> Option<Candidate> {
        let near = closest_on_segment(k.a, k.b, from);
        if (from - near).length_squared() < k.radius * k.radius {
            return Some(Candidate {
                distance: 0.0,
                point: from,
                normal: (from - near).try_normalize().unwrap_or(Vec3::Y),
                started_overlapping: true,
            });
        }
        let len = delta.length();
        let ray = Ray::new(from, delta).filter(|_| len > 1e-12)?;
        let hit = k.raycast(&ray, len)?;
        Some(Candidate {
            distance: hit.t,
            point: hit.point,
            normal: hit.normal,
            started_overlapping: false,
        })
    }

    /// The segment `a..b` grown by `radius`, moved by `delta`, against a turned collider.
    fn turned_candidate(
        c: &DynamicCollider,
        a: Vec3,
        b: Vec3,
        radius: f32,
        delta: Vec3,
    ) -> Option<Candidate> {
        let Contact {
            distance,
            point,
            normal,
            overlapping,
        } = c.shape.solid_at(c.position)?.sweep(a, b, radius, delta)?;
        Some(Candidate {
            distance,
            point,
            normal,
            started_overlapping: overlapping,
        })
    }

    /// A moving sphere against one collider.
    fn sphere_cast_candidate(
        c: &DynamicCollider,
        from: Vec3,
        radius: f32,
        delta: Vec3,
    ) -> Option<Candidate> {
        let len = delta.length();
        let mine = Sphere::new(from, radius);
        let swept = match c.shape {
            Shape::Sphere { radius: other } => {
                mine.sweep_sphere(delta, &Sphere::new(c.position, other))
            }
            Shape::Box { half_extents } => {
                mine.sweep_aabb(delta, &Aabb::from_center_half(c.position, half_extents))
            }
            Shape::Capsule {
                half_height,
                radius: other,
            } => {
                // The sphere's centre against the capsule grown by the sphere's radius.
                let grown = capsule_at(c.position, half_height, other + radius);
                let hit = Self::point_against_capsule(&grown, from, delta)?;
                return Some(Candidate {
                    point: hit.point - hit.normal * radius,
                    ..hit
                });
            }
            Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. } => {
                return Self::turned_candidate(c, from, from, radius, delta);
            }
        }?;
        Some(Candidate {
            distance: swept.t * len,
            point: swept.position - swept.normal * radius,
            normal: swept.normal,
            started_overlapping: swept.overlapping_at_start,
        })
    }

    /// A moving upright capsule against one collider. Both shapes stand along Y, so each pair has
    /// a closed form: against a sphere or a capsule the capsule's centre is a point against one
    /// capsule grown by both (its straight part the sum of both), and against a box it is a
    /// sphere of the capsule's radius against the box made taller by the capsule's straight part.
    fn capsule_cast_candidate(
        c: &DynamicCollider,
        from: Vec3,
        half_height: f32,
        radius: f32,
        delta: Vec3,
    ) -> Option<Candidate> {
        match c.shape {
            Shape::Sphere { radius: other } => {
                let grown = capsule_at(c.position, half_height, radius + other);
                let hit = Self::point_against_capsule(&grown, from, delta)?;
                Some(Candidate {
                    point: c.position + hit.normal * other,
                    ..hit
                })
            }
            Shape::Capsule {
                half_height: other_half,
                radius: other,
            } => {
                let grown = capsule_at(c.position, half_height + other_half, radius + other);
                let hit = Self::point_against_capsule(&grown, from, delta)?;
                let mine = capsule_at(hit.point, half_height, radius);
                let theirs = capsule_at(c.position, other_half, other);
                let (_, on_theirs) =
                    closest_points_segment_segment(mine.a, mine.b, theirs.a, theirs.b);
                Some(Candidate {
                    point: on_theirs + hit.normal * other,
                    ..hit
                })
            }
            Shape::Box { half_extents } => {
                let target = Aabb::from_center_half(c.position, half_extents);
                let taller = Aabb::from_center_half(
                    c.position,
                    half_extents + Vec3::new(0.0, half_height, 0.0),
                );
                let swept = Sphere::new(from, radius).sweep_aabb(delta, &taller)?;
                Some(Candidate {
                    distance: swept.t * delta.length(),
                    point: target.closest_point(swept.position - swept.normal * radius),
                    normal: swept.normal,
                    started_overlapping: swept.overlapping_at_start,
                })
            }
            Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. } => {
                let up = Vec3::new(0.0, half_height, 0.0);
                Self::turned_candidate(c, from - up, from + up, radius, delta)
            }
        }
    }

    /// A box or a turned probe against a turned collider, or a turned probe against any
    /// ([`Probe`]).
    fn probe_candidate(
        probe: &Shape,
        from: Vec3,
        c: &DynamicCollider,
        delta: Vec3,
    ) -> Option<Candidate> {
        let Contact {
            distance,
            point,
            normal,
            overlapping,
        } = Probe::of(probe, from)?.sweep(&solid_of(&c.shape, c.position), delta)?;
        Some(Candidate {
            distance,
            point,
            normal,
            started_overlapping: overlapping,
        })
    }

    /// A moving box against one collider. Against a sphere or a capsule the roles turn round: the
    /// collider's sphere (or the sphere at the end of its straight part, against a box made taller
    /// by that part) moves the other way against the box, which meets at the same moment with the
    /// opposite normal. Turned colliders go to [`Self::probe_candidate`].
    fn box_cast_candidate(
        c: &DynamicCollider,
        from: Vec3,
        half: Vec3,
        delta: Vec3,
    ) -> Option<Candidate> {
        let mine = Aabb::from_center_half(from, half);
        let swept = match c.shape {
            Shape::Box { half_extents } => {
                mine.sweep_aabb(delta, &Aabb::from_center_half(c.position, half_extents))?
            }
            Shape::Sphere { radius } => {
                let back = Sphere::new(c.position, radius).sweep_aabb(-delta, &mine)?;
                SweepHit {
                    position: from + delta * back.t,
                    normal: -back.normal,
                    ..back
                }
            }
            Shape::Capsule {
                half_height,
                radius,
            } => {
                let taller = Aabb::from_center_half(from, half + Vec3::new(0.0, half_height, 0.0));
                let back = Sphere::new(c.position, radius).sweep_aabb(-delta, &taller)?;
                SweepHit {
                    position: from + delta * back.t,
                    normal: -back.normal,
                    ..back
                }
            }
            Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. } => {
                return Self::probe_candidate(&Shape::Box { half_extents: half }, from, c, delta);
            }
        };
        Some(Candidate {
            distance: swept.t * delta.length(),
            point: swept.position,
            normal: swept.normal,
            started_overlapping: swept.overlapping_at_start,
        })
    }

    fn overlaps_pair(probe: &Shape, at: Vec3, c: &DynamicCollider) -> bool {
        let turned = |s: &Shape| {
            matches!(
                s,
                Shape::TurnedBox { .. } | Shape::Cylinder { .. } | Shape::TurnedCapsule { .. }
            )
        };
        if turned(probe) || (matches!(probe, Shape::Box { .. }) && turned(&c.shape)) {
            return Probe::of(probe, at)
                .is_some_and(|p| p.overlaps(&solid_of(&c.shape, c.position)));
        }
        if let Some(solid) = c.shape.solid_at(c.position) {
            let (a, b, radius) = match *probe {
                Shape::Sphere { radius } => (at, at, radius),
                Shape::Capsule {
                    half_height,
                    radius,
                } => {
                    let up = Vec3::new(0.0, half_height, 0.0);
                    (at - up, at + up, radius)
                }
                // Box probes went above; the rest are refused by the caller.
                _ => return false,
            };
            return solid.probe_segment(a, b).0 <= radius;
        }
        match (*probe, c.shape) {
            (Shape::Sphere { radius }, Shape::Sphere { radius: r2 }) => {
                Sphere::new(at, radius).overlaps_sphere(&Sphere::new(c.position, r2))
            }
            (Shape::Sphere { radius }, Shape::Box { half_extents }) => Sphere::new(at, radius)
                .overlaps_aabb(&Aabb::from_center_half(c.position, half_extents)),
            (
                Shape::Sphere { radius },
                Shape::Capsule {
                    half_height,
                    radius: r2,
                },
            ) => capsule_at(c.position, half_height, r2).overlaps_sphere(&Sphere::new(at, radius)),
            (Shape::Box { half_extents }, Shape::Box { half_extents: h2 }) => {
                Aabb::from_center_half(at, half_extents)
                    .overlaps(&Aabb::from_center_half(c.position, h2))
            }
            (Shape::Box { half_extents }, Shape::Sphere { radius }) => {
                Sphere::new(c.position, radius)
                    .overlaps_aabb(&Aabb::from_center_half(at, half_extents))
            }
            (
                Shape::Box { half_extents },
                Shape::Capsule {
                    half_height,
                    radius,
                },
            ) => capsule_at(c.position, half_height, radius)
                .overlaps_aabb(&Aabb::from_center_half(at, half_extents)),
            (
                Shape::Capsule {
                    half_height,
                    radius,
                },
                Shape::Sphere { radius: r2 },
            ) => capsule_at(at, half_height, radius).overlaps_sphere(&Sphere::new(c.position, r2)),
            (
                Shape::Capsule {
                    half_height,
                    radius,
                },
                Shape::Capsule {
                    half_height: h2,
                    radius: r2,
                },
            ) => capsule_at(at, half_height, radius)
                .overlaps_capsule(&capsule_at(c.position, h2, r2)),
            (
                Shape::Capsule {
                    half_height,
                    radius,
                },
                Shape::Box { half_extents },
            ) => capsule_at(at, half_height, radius)
                .overlaps_aabb(&Aabb::from_center_half(c.position, half_extents)),
            // Turned shapes are answered above; a cylinder probe is refused by the caller.
            _ => false,
        }
    }
}

impl SpatialQuery for QueryWorld {
    fn raycast(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter) -> Option<Hit> {
        if !max_distance.is_finite() || max_distance < 0.0 {
            return None;
        }
        let mut best: Option<Hit> = None;
        if filter.statics
            && let Some(mesh) = &self.statics
            && let Some(h) = if filter.front_only {
                mesh.raycast_front(ray, max_distance, filter.mask)
            } else {
                mesh.raycast(ray, max_distance, filter.mask)
            }
        {
            best = Some(Hit {
                distance: h.t,
                point: h.point,
                normal: h.normal,
                material: self.materials[h.triangle as usize],
                collider: None,
                started_overlapping: false,
                triangle: Some(h.triangle),
            });
        }
        if filter.dynamics {
            let limit = best.map_or(max_distance, |h| h.distance);
            let mut found: Option<(Candidate, usize)> = None;
            self.tree
                .query_ray(ray, limit, filter.mask, 0.0, &mut |index, best_t| {
                    let c = &self.dynamics[*index as usize];
                    if filter.exclude == Some(c.id) {
                        return None;
                    }
                    let cand = Self::ray_candidate(c, ray, best_t)?;
                    let distance = cand.distance;
                    // Of two at the same distance the first by id is met, whichever the tree offers
                    // first (the tree's own rule keeps the distance, which is the same).
                    let index = *index as usize;
                    if found
                        .as_ref()
                        .is_none_or(|(_, met)| distance < best_t || index < *met)
                    {
                        found = Some((cand, index));
                    }
                    Some(distance)
                });
            if let Some((cand, index)) = found
                && best.is_none_or(|b| cand.distance < b.distance)
            {
                best = Some(self.dynamic_hit(cand, index));
            }
        }
        best
    }

    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
        if !max_distance.is_finite() || max_distance < 0.0 {
            return;
        }
        let start = out.len();
        if filter.statics
            && let Some(mesh) = &self.statics
        {
            let mut hits = Vec::new();
            if filter.front_only {
                mesh.raycast_all_front(ray, max_distance, filter.mask, &mut hits);
            } else {
                mesh.raycast_all(ray, max_distance, filter.mask, &mut hits);
            }
            out.extend(hits.into_iter().map(|h| Hit {
                distance: h.t,
                point: h.point,
                normal: h.normal,
                material: self.materials[h.triangle as usize],
                collider: None,
                started_overlapping: false,
                triangle: Some(h.triangle),
            }));
        }
        if filter.dynamics {
            self.tree
                .query_ray(ray, max_distance, filter.mask, 0.0, &mut |index, _| {
                    let c = &self.dynamics[*index as usize];
                    if filter.exclude != Some(c.id)
                        && let Some(cand) = Self::ray_candidate(c, ray, max_distance)
                    {
                        out.push(self.dynamic_hit(cand, *index as usize));
                    }
                    // Never claim a hit, so the tree keeps offering everything the ray reaches.
                    None
                });
        }
        out[start..].sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then_with(|| (a.collider, a.triangle).cmp(&(b.collider, b.triangle)))
        });
    }

    fn shapecast(
        &self,
        shape: &Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<Hit>, QueryError> {
        shape.validate()?;
        shape.probes()?;
        if !from.is_finite() || !delta.is_finite() {
            return Err(QueryError::BadInput(
                "a position or a movement is not finite",
            ));
        }
        let len = delta.length();
        let mut best: Option<Hit> = None;
        if filter.statics
            && let Some(mesh) = &self.statics
        {
            let mask = filter.mask;
            let of = (filter.middle, filter.leaves);
            // The sweep, the triangle and the contact point on it.
            let swept = match *shape {
                Shape::Sphere { radius } => if filter.front_only {
                    mesh.sweep_sphere_front(from, radius, delta, mask)
                } else {
                    mesh.sweep_sphere(from, radius, delta, mask)
                }
                .map(|(s, i)| (s, i, s.position - s.normal * radius)),
                Shape::Capsule {
                    half_height,
                    radius,
                } => {
                    let body = capsule_at(from, half_height, radius);
                    mesh.sweep_capsule_of(of, body.a, body.b, radius, delta, mask)
                        .map(|(s, i)| {
                            let shift = s.position - from;
                            let (_, contact) = mesh
                                .triangle(i)
                                .closest_points_segment(body.a + shift, body.b + shift);
                            (s, i, contact)
                        })
                }
                Shape::Box { half_extents } => mesh
                    .sweep_aabb(from, half_extents, delta, mask)
                    .map(|(s, i)| (s, i, s.position)),
                Shape::TurnedBox {
                    half_extents,
                    rotation,
                } => mesh
                    .sweep_obb(&Obb::new(from, half_extents, rotation), delta, mask)
                    .map(|(s, i)| (s, i, s.position)),
                Shape::TurnedCapsule {
                    half_height,
                    radius,
                    rotation,
                } => {
                    let (a, b) = capsule_axis(from, rotation, half_height);
                    mesh.sweep_capsule_of(of, a, b, radius, delta, mask)
                        .map(|(s, i)| {
                            let shift = s.position - (a + b) * 0.5;
                            let (_, contact) = mesh
                                .triangle(i)
                                .closest_points_segment(a + shift, b + shift);
                            (s, i, contact)
                        })
                }
                // Refused above (`probes`).
                Shape::Cylinder { .. } => None,
            };
            if let Some((s, triangle, point)) = swept {
                best = Some(Hit {
                    distance: s.t * len,
                    point,
                    normal: s.normal,
                    material: self.materials[triangle as usize],
                    collider: None,
                    started_overlapping: s.overlapping_at_start,
                    triangle: Some(triangle),
                });
            }
        }
        if filter.dynamics {
            let region = swept_bounds(&shape.bounds_at(from), delta);
            let mut nearest: Option<(Candidate, usize)> = None;
            self.tree.query_aabb(&region, filter.mask, &mut |index| {
                let c = &self.dynamics[*index as usize];
                if filter.exclude == Some(c.id) {
                    return;
                }
                let cand = match *shape {
                    Shape::Sphere { radius } => Self::sphere_cast_candidate(c, from, radius, delta),
                    Shape::Capsule {
                        half_height,
                        radius,
                    } => Self::capsule_cast_candidate(c, from, half_height, radius, delta).filter(
                        |h| !(filter.leaves && is_left(h.started_overlapping, h.normal, delta)),
                    ),
                    Shape::Box { half_extents } => {
                        Self::box_cast_candidate(c, from, half_extents, delta)
                    }
                    Shape::TurnedBox { .. } | Shape::TurnedCapsule { .. } => {
                        Self::probe_candidate(shape, from, c, delta)
                    }
                    Shape::Cylinder { .. } => None,
                };
                if let Some(cand) = cand
                    && nearest.as_ref().is_none_or(|(n, i)| {
                        cand.distance < n.distance
                            || (cand.distance == n.distance && c.id < self.dynamics[*i].id)
                    })
                {
                    nearest = Some((cand, *index as usize));
                }
            });
            if let Some((cand, index)) = nearest
                && best.is_none_or(|b| cand.distance < b.distance)
            {
                best = Some(self.dynamic_hit(cand, index));
            }
        }
        Ok(best)
    }

    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError> {
        shape.validate()?;
        shape.probes()?;
        if !at.is_finite() {
            return Err(QueryError::BadInput("a position is not finite"));
        }
        if filter.statics
            && let Some(mesh) = &self.statics
        {
            let mut materials = BTreeSet::new();
            let mut add = |triangle: u32| {
                materials.insert(self.materials[triangle as usize]);
            };
            match *shape {
                Shape::Sphere { radius } => mesh.query_sphere(at, radius, filter.mask, &mut add),
                Shape::Capsule {
                    half_height,
                    radius,
                } => {
                    let body = capsule_at(at, half_height, radius);
                    mesh.query_capsule_of(
                        filter.middle,
                        body.a,
                        body.b,
                        radius,
                        filter.mask,
                        &mut add,
                    );
                }
                Shape::Box { half_extents } => mesh.query_box(
                    &Aabb::from_center_half(at, half_extents),
                    filter.mask,
                    &mut add,
                ),
                Shape::TurnedBox {
                    half_extents,
                    rotation,
                } => mesh.query_obb(&Obb::new(at, half_extents, rotation), filter.mask, &mut add),
                Shape::TurnedCapsule {
                    half_height,
                    radius,
                    rotation,
                } => {
                    let (a, b) = capsule_axis(at, rotation, half_height);
                    mesh.query_capsule_of(filter.middle, a, b, radius, filter.mask, &mut add);
                }
                // Refused above (`probes`).
                Shape::Cylinder { .. } => {}
            }
            out.extend(materials.into_iter().map(|material| Overlap {
                collider: None,
                material,
            }));
        }
        if filter.dynamics {
            let mut touching: Vec<(ColliderId, PhysMaterialId)> = Vec::new();
            self.tree
                .query_aabb(&shape.bounds_at(at), filter.mask, &mut |index| {
                    let c = &self.dynamics[*index as usize];
                    if filter.exclude != Some(c.id) && Self::overlaps_pair(shape, at, c) {
                        touching.push((c.id, c.material));
                    }
                });
            // One id may name several colliders (a body of several hulls): it is listed once.
            touching.sort_by_key(|(id, material)| (*id, *material));
            touching.dedup_by_key(|(id, _)| *id);
            out.extend(touching.into_iter().map(|(id, material)| Overlap {
                collider: Some(id),
                material,
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Aabb, Capsule, Ray, Sphere};
    use crate::spatial::{Layers, TriMesh};
    use ss2_core::math::Vec3;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) as f32) / (1_u64 << 31) as f32
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
        fn vec(&mut self, extent: f32) -> Vec3 {
            Vec3::new(
                self.range(-extent, extent),
                self.range(-extent, extent),
                self.range(-extent, extent),
            )
        }
    }

    const GRASS: PhysMaterialId = PhysMaterialId(1);
    const METAL: PhysMaterialId = PhysMaterialId(2);

    /// A 10 by 10 floor at y = 0 made of two triangles: the left half grass, the right half metal.
    fn floor_world() -> QueryWorld {
        let v = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(-5.0, 0.0, 5.0),
        ];
        let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
        let mut w = QueryWorld::new();
        w.set_static(mesh, vec![GRASS, METAL]).unwrap();
        w
    }

    /// T07-062: a flying sphere meets a double-sided surface from behind, where a ray still passes.
    #[test]
    fn a_flying_sphere_meets_the_back_of_a_double_sided_face_and_a_ray_does_not() {
        let v = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(-5.0, 0.0, 5.0),
        ];
        let mut mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
        mesh.set_one_sided(vec![true, true]);
        mesh.set_double_sided(vec![false, true]);
        let mut w = QueryWorld::new();
        w.set_static(mesh, vec![GRASS, METAL]).unwrap();
        let shot = QueryFilter {
            front_only: true,
            ..QueryFilter::default()
        };
        for (at, stops) in [
            (Vec3::new(2.0, 0.0, -2.0), false),
            (Vec3::new(-2.0, 0.0, 2.0), true),
        ] {
            let (from, way) = (at - Vec3::Y * 2.0, Vec3::Y * 4.0);
            let ball = Shape::Sphere { radius: 0.1 };
            let cast = w.shapecast(&ball, from, way, &shot).unwrap();
            assert_eq!(cast.is_some(), stops, "{at}");
            assert!(
                w.raycast(&Ray::new(from, way).unwrap(), 4.0, &shot)
                    .is_none()
            );
        }
    }

    /// T09-870: a body goes out through a wall that has its front on the other side, and not back in; a
    /// double-sided one holds it on both sides, and so does every wall whose sides are not told.
    #[test]
    fn a_body_passes_the_back_of_a_one_sided_wall_and_meets_its_front() {
        let v = [
            Vec3::new(0.0, 0.0, -5.0),
            Vec3::new(0.0, 5.0, -5.0),
            Vec3::new(0.0, 5.0, 5.0),
            Vec3::new(0.0, 0.0, 5.0),
        ];
        // The front looks towards +X.
        for (one_sided, double_sided, out_stops) in [
            (true, false, false),
            (true, true, true),
            (false, false, true),
        ] {
            let mut mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap();
            mesh.set_one_sided(vec![one_sided; 2]);
            mesh.set_double_sided(vec![double_sided; 2]);
            let mut w = QueryWorld::new();
            w.set_static(mesh, vec![GRASS, GRASS]).unwrap();
            let shape = Shape::Capsule {
                half_height: 0.5,
                radius: 0.5,
            };
            for (from, stops) in [(-2.0, out_stops), (2.0, true)] {
                let from = Vec3::new(from, 1.0, 0.0);
                let way = Vec3::X * from.x * -2.0;
                let body = QueryFilter {
                    middle: Some(from),
                    ..QueryFilter::default()
                };
                let hit = w.shapecast(&shape, from, way, &body).unwrap();
                assert_eq!(hit.is_some(), stops, "{one_sided} {double_sided} {from}");
                // It leans into the wall: its middle is still on its own side.
                let at = Vec3::new(from.x * 0.1, 1.0, 0.0);
                let body = QueryFilter {
                    middle: Some(at),
                    ..body
                };
                let mut touched = Vec::new();
                w.overlap(&shape, at, &body, &mut touched).unwrap();
                assert_eq!(!touched.is_empty(), stops, "leans: {one_sided} {from}");
            }
        }
    }

    /// T07-062: a shot passes a one-sided wall from behind, and only a shot does.
    #[test]
    fn a_shot_passes_the_back_of_a_one_sided_face_and_nothing_else_does() {
        let v = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(-5.0, 0.0, 5.0),
        ];
        // The half towards -X and +Z has its front above; the other has two sides.
        let mut mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
        mesh.set_one_sided(vec![false, true]);
        let mut w = QueryWorld::new();
        w.set_static(mesh, vec![GRASS, METAL]).unwrap();
        let shot = QueryFilter {
            front_only: true,
            ..QueryFilter::default()
        };
        let any = QueryFilter::default();
        let (one, two) = (Vec3::new(-2.0, 0.0, 2.0), Vec3::new(2.0, 0.0, -2.0));
        for (at, filter, up_stops) in [(one, shot, false), (one, any, true), (two, shot, true)] {
            for (side, stops) in [(Vec3::Y, true), (Vec3::NEG_Y, up_stops)] {
                let (from, way) = (at + side * 2.0, side * -4.0);
                let ray = Ray::new(from, way).unwrap();
                assert_eq!(
                    w.raycast(&ray, 4.0, &filter).is_some(),
                    stops,
                    "{at} {side}"
                );
                let mut all = Vec::new();
                w.raycast_all(&ray, 4.0, &filter, &mut all);
                assert_eq!(!all.is_empty(), stops, "all: {at} {side}");
                let ball = Shape::Sphere { radius: 0.1 };
                let cast = w.shapecast(&ball, from, way, &filter).unwrap();
                assert_eq!(cast.is_some(), stops, "ball: {at} {side}");
            }
        }
        // What lies on the face still lies on it.
        let ball = Shape::Sphere { radius: 0.1 };
        let resting = one + Vec3::Y * -0.0005;
        assert!(
            w.shapecast(&ball, resting, Vec3::NEG_Y, &shot)
                .unwrap()
                .is_some()
        );
    }

    fn collider(id: u64, shape: Shape, position: Vec3, layers: Layers) -> DynamicCollider {
        DynamicCollider {
            id: ColliderId(id),
            layers,
            shape,
            position,
            material: METAL,
        }
    }

    fn down(from: Vec3) -> Ray {
        Ray::new(from, Vec3::NEG_Y).unwrap()
    }

    #[test]
    fn the_static_triangles_near_a_box_are_given_with_their_corners() {
        let world = floor_world();
        let mut near = Vec::new();
        let around = |at: Vec3| Aabb::from_center_half(at, Vec3::splat(0.5));
        world.static_triangles(&around(Vec3::ZERO), Layers::ALL, &mut |t| near.push(t));
        assert!(!near.is_empty());
        assert!(near.iter().flatten().all(|p| p.is_finite()));
        let mut far = 0;
        world.static_triangles(&around(Vec3::Y * 500.0), Layers::ALL, &mut |_| far += 1);
        assert_eq!(far, 0);
        QueryWorld::new().static_triangles(&around(Vec3::ZERO), Layers::ALL, &mut |_| far += 1);
        assert_eq!(far, 0, "a world with no level");
    }

    #[test]
    fn a_ray_hits_the_floor_with_its_material_and_no_collider() {
        let w = floor_world();
        let hit = w
            .raycast(
                &down(Vec3::new(1.0, 3.0, 1.0)),
                100.0,
                &QueryFilter::default(),
            )
            .unwrap();
        assert!((hit.distance - 3.0).abs() < 1e-5 && hit.normal == Vec3::Y);
        assert_eq!(hit.collider, None, "the static world");
        assert!(hit.material == GRASS || hit.material == METAL);
        assert!(
            w.raycast(
                &down(Vec3::new(1.0, 3.0, 1.0)),
                2.0,
                &QueryFilter::default()
            )
            .is_none(),
            "too short"
        );
        assert!(
            w.raycast(
                &down(Vec3::new(50.0, 3.0, 1.0)),
                100.0,
                &QueryFilter::default()
            )
            .is_none(),
            "off the floor"
        );
        // The triangle that is hit decides the material.
        let a = w
            .raycast(
                &down(Vec3::new(-3.0, 1.0, 3.0)),
                10.0,
                &QueryFilter::default(),
            )
            .unwrap()
            .material;
        let b = w
            .raycast(
                &down(Vec3::new(3.0, 1.0, -3.0)),
                10.0,
                &QueryFilter::default(),
            )
            .unwrap()
            .material;
        assert_ne!(a, b, "the two halves have different materials");
    }

    #[test]
    fn moving_colliders_are_hit_with_their_id_and_the_nearest_thing_wins() {
        let mut w = floor_world();
        w.set_dynamic(vec![
            collider(
                7,
                Shape::Sphere { radius: 1.0 },
                Vec3::new(0.0, 2.0, 0.0),
                Layers::bit(1),
            ),
            collider(
                9,
                Shape::Box {
                    half_extents: Vec3::splat(0.5),
                },
                Vec3::new(0.0, 6.0, 0.0),
                Layers::bit(1),
            ),
            collider(
                4,
                Shape::Capsule {
                    half_height: 1.0,
                    radius: 0.5,
                },
                Vec3::new(3.0, 1.5, 0.0),
                Layers::bit(1),
            ),
        ]);
        let f = QueryFilter::default();
        let from_above = w
            .raycast(&down(Vec3::new(0.0, 10.0, 0.0)), 100.0, &f)
            .unwrap();
        assert_eq!(
            from_above.collider,
            Some(ColliderId(9)),
            "the box is nearer than the sphere and the floor"
        );
        assert!((from_above.distance - 3.5).abs() < 1e-4 && from_above.normal == Vec3::Y);
        let capsule = w
            .raycast(
                &Ray::new(Vec3::new(8.0, 1.5, 0.0), Vec3::NEG_X).unwrap(),
                100.0,
                &f,
            )
            .unwrap();
        assert_eq!(capsule.collider, Some(ColliderId(4)));
        assert!((capsule.distance - 4.5).abs() < 1e-4, "{capsule:?}");
        let sphere = w
            .raycast(
                &Ray::new(Vec3::new(-5.0, 2.0, 0.0), Vec3::X).unwrap(),
                100.0,
                &f,
            )
            .unwrap();
        assert_eq!(sphere.collider, Some(ColliderId(7)));
        assert!((sphere.distance - 4.0).abs() < 1e-4);
    }

    #[test]
    fn filters_choose_layers_one_excluded_collider_and_static_or_dynamic() {
        let mut w = floor_world();
        w.set_dynamic(vec![collider(
            7,
            Shape::Sphere { radius: 1.0 },
            Vec3::new(0.0, 2.0, 0.0),
            Layers::bit(1),
        )]);
        let ray = down(Vec3::new(0.0, 10.0, 0.0));
        let all = QueryFilter::default();
        assert_eq!(
            w.raycast(&ray, 100.0, &all).unwrap().collider,
            Some(ColliderId(7))
        );
        let other_layer = QueryFilter {
            mask: Layers::bit(2),
            ..all
        };
        assert_eq!(
            w.raycast(&ray, 100.0, &other_layer).unwrap().collider,
            None,
            "the sphere is on another layer; the floor is on all"
        );
        let skip_it = QueryFilter {
            exclude: Some(ColliderId(7)),
            ..all
        };
        assert_eq!(
            w.raycast(&ray, 100.0, &skip_it).unwrap().collider,
            None,
            "ignore the shooter's own body"
        );
        let only_dynamic = QueryFilter {
            statics: false,
            ..all
        };
        assert_eq!(
            w.raycast(&ray, 100.0, &only_dynamic).unwrap().collider,
            Some(ColliderId(7))
        );
        let only_static = QueryFilter {
            dynamics: false,
            ..all
        };
        assert_eq!(w.raycast(&ray, 100.0, &only_static).unwrap().collider, None);
        let nothing = QueryFilter {
            statics: false,
            dynamics: false,
            ..all
        };
        assert!(w.raycast(&ray, 100.0, &nothing).is_none());
    }

    #[test]
    fn a_sphere_cast_stops_on_the_floor_a_radius_above_it() {
        let w = floor_world();
        let hit = w
            .shapecast(
                &Shape::Sphere { radius: 0.5 },
                Vec3::new(1.0, 4.0, 1.0),
                Vec3::new(0.0, -10.0, 0.0),
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!((hit.distance - 3.5).abs() < 1e-4, "{hit:?}");
        assert_eq!(hit.normal, Vec3::Y);
        assert!(
            (hit.point - Vec3::new(1.0, 0.0, 1.0)).length() < 1e-4,
            "the contact point is on the floor"
        );
        assert!(!hit.started_overlapping);
        let miss = w
            .shapecast(
                &Shape::Sphere { radius: 0.5 },
                Vec3::new(1.0, 4.0, 1.0),
                Vec3::new(0.0, 1.0, 0.0),
                &QueryFilter::default(),
            )
            .unwrap();
        assert!(miss.is_none(), "moving away");
        let inside = w
            .shapecast(
                &Shape::Sphere { radius: 0.5 },
                Vec3::new(1.0, 0.2, 1.0),
                Vec3::new(0.0, 1.0, 0.0),
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!(
            inside.started_overlapping && inside.distance == 0.0,
            "already in the floor: {inside:?}"
        );
    }

    #[test]
    fn a_cast_distance_is_the_travel_not_the_fraction() {
        let mut w = QueryWorld::new();
        w.set_dynamic(vec![collider(
            1,
            Shape::Box {
                half_extents: Vec3::splat(1.0),
            },
            Vec3::new(10.0, 0.0, 0.0),
            Layers::ALL,
        )]);
        let hit = w
            .shapecast(
                &Shape::Sphere { radius: 1.0 },
                Vec3::ZERO,
                Vec3::new(40.0, 0.0, 0.0),
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!((hit.distance - 8.0).abs() < 1e-4, "{hit:?}");
        assert_eq!(hit.normal, Vec3::NEG_X);
        let boxed = w
            .shapecast(
                &Shape::Box {
                    half_extents: Vec3::splat(1.0),
                },
                Vec3::ZERO,
                Vec3::new(40.0, 0.0, 0.0),
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!(
            (boxed.distance - 8.0).abs() < 1e-4 && boxed.collider == Some(ColliderId(1)),
            "{boxed:?}"
        );
    }

    /// The signed distance to a moving collider (the reference for the sampled checks).
    fn sdf(c: &DynamicCollider, p: Vec3) -> f32 {
        match c.shape {
            Shape::Sphere { radius } => Sphere::new(c.position, radius).signed_distance(p),
            Shape::Box { half_extents } => {
                Aabb::from_center_half(c.position, half_extents).signed_distance(p)
            }
            Shape::Capsule {
                half_height,
                radius,
            } => Capsule::new(
                c.position - Vec3::new(0.0, half_height, 0.0),
                c.position + Vec3::new(0.0, half_height, 0.0),
                radius,
            )
            .signed_distance(p),
            _ => unreachable!("the upright and axis-aligned shapes only"),
        }
    }

    fn random_world(rng: &mut Lcg, count: u64) -> (QueryWorld, Vec<DynamicCollider>) {
        let colliders: Vec<DynamicCollider> = (0..count)
            .map(|i| {
                let shape = match i % 3 {
                    0 => Shape::Sphere {
                        radius: rng.range(0.3, 1.2),
                    },
                    1 => Shape::Box {
                        half_extents: Vec3::new(
                            rng.range(0.3, 1.2),
                            rng.range(0.3, 1.2),
                            rng.range(0.3, 1.2),
                        ),
                    },
                    _ => Shape::Capsule {
                        half_height: rng.range(0.2, 1.0),
                        radius: rng.range(0.3, 0.8),
                    },
                };
                collider(i, shape, rng.vec(12.0), Layers::ALL)
            })
            .collect();
        let mut w = QueryWorld::new();
        w.set_dynamic(colliders.clone());
        (w, colliders)
    }

    #[test]
    fn sphere_casts_against_moving_colliders_match_sampled_distance() {
        let mut rng = Lcg(3);
        let (w, colliders) = random_world(&mut rng, 60);
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..800 {
            let radius = rng.range(0.1, 0.8);
            let from = rng.vec(14.0);
            let delta = rng.vec(12.0);
            let len = delta.length();
            let nearest = |p: Vec3| colliders.iter().map(|c| sdf(c, p)).fold(f32::MAX, f32::min);
            match w
                .shapecast(
                    &Shape::Sphere { radius },
                    from,
                    delta,
                    &QueryFilter::default(),
                )
                .unwrap()
            {
                Some(h) if !h.started_overlapping => {
                    hits += 1;
                    let at = from + delta * (h.distance / len);
                    assert!(
                        (nearest(at) - radius).abs() < 4e-3,
                        "touching at the hit: {}",
                        nearest(at) - radius
                    );
                    for i in 0..48 {
                        assert!(
                            nearest(from + delta * (h.distance / len * i as f32 / 48.0))
                                > radius - 4e-3,
                            "overlapping before the hit"
                        );
                    }
                    assert!(h.normal.dot(delta) <= 1e-3 && (h.normal.length() - 1.0).abs() < 1e-3);
                }
                Some(h) => {
                    hits += 1;
                    assert!(h.distance == 0.0 && nearest(from) < radius + 1e-3);
                }
                None => {
                    misses += 1;
                    for i in 0..=200 {
                        assert!(
                            nearest(from + delta * (i as f32 / 200.0)) > radius - 4e-3,
                            "a miss, yet overlapping"
                        );
                    }
                }
            }
        }
        assert!(hits > 100 && misses > 100, "hits {hits}, misses {misses}");
    }

    #[test]
    fn overlap_lists_the_touching_colliders_by_id_and_the_materials_of_the_static_world() {
        let mut rng = Lcg(5);
        let (mut w, colliders) = random_world(&mut rng, 80);
        let v = [
            Vec3::new(-15.0, -1.0, -15.0),
            Vec3::new(15.0, -1.0, -15.0),
            Vec3::new(15.0, -1.0, 15.0),
            Vec3::new(-15.0, -1.0, 15.0),
        ];
        w.set_static(
            TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap(),
            vec![GRASS, METAL],
        )
        .unwrap();
        for _ in 0..400 {
            let at = rng.vec(13.0);
            let radius = rng.range(0.4, 2.5);
            let probe = Shape::Sphere { radius };
            let mut out = Vec::new();
            w.overlap(
                &probe,
                at,
                &QueryFilter {
                    statics: false,
                    ..QueryFilter::default()
                },
                &mut out,
            )
            .unwrap();
            let got: Vec<u64> = out
                .iter()
                .map(|o| o.collider.expect("only moving colliders").0)
                .collect();
            let want: Vec<u64> = colliders
                .iter()
                .filter(|c| sdf(c, at) <= radius)
                .map(|c| c.id.0)
                .collect();
            let mut sorted = got.clone();
            sorted.sort_unstable();
            assert_eq!(got, sorted, "ordered by id");
            // Compare away from the boundary, where sampling the signed distance and the exact test could differ by rounding.
            let near_edge = colliders.iter().any(|c| (sdf(c, at) - radius).abs() < 1e-3);
            if !near_edge {
                assert_eq!(got, want);
            }
        }
        // The static world: one entry per distinct material, sorted, with no collider.
        let mut out = Vec::new();
        w.overlap(
            &Shape::Sphere { radius: 3.0 },
            Vec3::new(0.0, -0.5, 0.0),
            &QueryFilter {
                dynamics: false,
                ..QueryFilter::default()
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            vec![
                Overlap {
                    collider: None,
                    material: GRASS
                },
                Overlap {
                    collider: None,
                    material: METAL
                }
            ]
        );
    }

    #[test]
    fn boxes_and_capsules_overlap_moving_colliders() {
        let mut w = QueryWorld::new();
        w.set_dynamic(vec![
            collider(
                1,
                Shape::Sphere { radius: 1.0 },
                Vec3::new(0.0, 0.0, 0.0),
                Layers::ALL,
            ),
            collider(
                2,
                Shape::Box {
                    half_extents: Vec3::splat(1.0),
                },
                Vec3::new(5.0, 0.0, 0.0),
                Layers::ALL,
            ),
            collider(
                3,
                Shape::Capsule {
                    half_height: 1.0,
                    radius: 0.5,
                },
                Vec3::new(10.0, 0.0, 0.0),
                Layers::ALL,
            ),
        ]);
        let f = QueryFilter {
            statics: false,
            ..QueryFilter::default()
        };
        let ids = |shape: Shape, at: Vec3| {
            let mut out = Vec::new();
            w.overlap(&shape, at, &f, &mut out).unwrap();
            out.iter()
                .map(|o| o.collider.unwrap().0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(
                Shape::Box {
                    half_extents: Vec3::splat(0.5)
                },
                Vec3::new(1.4, 0.0, 0.0)
            ),
            [1]
        );
        assert_eq!(
            ids(
                Shape::Box {
                    half_extents: Vec3::splat(2.5)
                },
                Vec3::new(2.5, 0.0, 0.0)
            ),
            [1, 2]
        );
        assert_eq!(
            ids(
                Shape::Capsule {
                    half_height: 1.0,
                    radius: 0.5
                },
                Vec3::new(10.0, 1.8, 0.0)
            ),
            [3]
        );
        assert_eq!(
            ids(
                Shape::Capsule {
                    half_height: 1.0,
                    radius: 0.5
                },
                Vec3::new(7.5, 0.0, 0.0)
            ),
            Vec::<u64>::new()
        );
        assert_eq!(ids(Shape::Sphere { radius: 100.0 }, Vec3::ZERO), [1, 2, 3]);
    }

    #[test]
    fn bad_input_is_named() {
        let w = floor_world();
        let f = QueryFilter::default();
        assert!(matches!(
            w.shapecast(
                &Shape::Sphere { radius: 0.5 },
                Vec3::new(f32::NAN, 0.0, 0.0),
                Vec3::X,
                &f
            ),
            Err(QueryError::BadInput(_))
        ));
        assert!(matches!(
            w.shapecast(&Shape::Sphere { radius: -1.0 }, Vec3::ZERO, Vec3::X, &f),
            Err(QueryError::BadInput(_))
        ));
        assert!(matches!(
            w.shapecast(
                &Shape::Capsule {
                    half_height: f32::INFINITY,
                    radius: 0.5
                },
                Vec3::ZERO,
                Vec3::X,
                &f
            ),
            Err(QueryError::BadInput(_))
        ));
        let mut out = Vec::new();
        assert!(matches!(
            w.overlap(
                &Shape::Box {
                    half_extents: Vec3::new(1.0, -1.0, 1.0)
                },
                Vec3::ZERO,
                &f,
                &mut out
            ),
            Err(QueryError::BadInput(_))
        ));
        assert!(
            w.raycast(&down(Vec3::new(0.0, 5.0, 0.0)), f32::NAN, &f)
                .is_none(),
            "a bad length is no hit"
        );
        let mut all = Vec::new();
        w.raycast_all(&down(Vec3::new(0.0, 5.0, 0.0)), -1.0, &f, &mut all);
        assert!(all.is_empty(), "nor is it for raycast_all");
    }

    #[test]
    fn casts_honour_the_excluded_collider_and_boxes_meet_round_colliders() {
        let mut w = QueryWorld::new();
        w.set_dynamic(vec![
            collider(
                1,
                Shape::Box {
                    half_extents: Vec3::splat(1.0),
                },
                Vec3::new(10.0, 0.0, 0.0),
                Layers::bit(1),
            ),
            collider(
                2,
                Shape::Sphere { radius: 1.0 },
                Vec3::new(20.0, 0.0, 0.0),
                Layers::bit(2),
            ),
        ]);
        let sphere = Shape::Sphere { radius: 0.5 };
        let go = Vec3::new(40.0, 0.0, 0.0);
        let f = QueryFilter::default();
        assert_eq!(
            w.shapecast(&sphere, Vec3::ZERO, go, &f)
                .unwrap()
                .unwrap()
                .collider,
            Some(ColliderId(1))
        );
        let skip = QueryFilter {
            exclude: Some(ColliderId(1)),
            ..f
        };
        assert_eq!(
            w.shapecast(&sphere, Vec3::ZERO, go, &skip)
                .unwrap()
                .unwrap()
                .collider,
            Some(ColliderId(2)),
            "the next one along"
        );
        // A box cast meets the box first, then (with the box excluded) the sphere.
        let boxed = Shape::Box {
            half_extents: Vec3::splat(0.5),
        };
        let first = w.shapecast(&boxed, Vec3::ZERO, go, &f).unwrap().unwrap();
        assert_eq!(first.collider, Some(ColliderId(1)));
        assert!((first.distance - 8.5).abs() < 1e-4, "{first:?}");
        let past = w.shapecast(&boxed, Vec3::ZERO, go, &skip).unwrap().unwrap();
        assert_eq!(past.collider, Some(ColliderId(2)));
        assert!((past.distance - 18.5).abs() < 1e-4, "{past:?}");
        assert_eq!(past.normal, Vec3::NEG_X);
        assert_eq!(past.triangle, None, "a moving collider has no triangle");
    }

    #[test]
    fn two_colliders_at_the_same_distance_give_the_lower_id_whatever_the_input_order() {
        let ray = Ray::new(Vec3::new(-10.0, 0.0, 0.0), Vec3::X).unwrap();
        let same = |id| collider(id, Shape::Sphere { radius: 1.0 }, Vec3::ZERO, Layers::ALL);
        for order in [[5, 2], [2, 5]] {
            let mut w = QueryWorld::new();
            w.set_dynamic(order.iter().map(|id| same(*id)).collect());
            assert_eq!(
                w.raycast(&ray, 100.0, &QueryFilter::default())
                    .unwrap()
                    .collider,
                Some(ColliderId(2)),
                "input order {order:?}"
            );
        }
    }

    #[test]
    fn the_static_materials_must_match_the_triangles() {
        let v = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let mut w = QueryWorld::new();
        let err = w.set_static(TriMesh::new(&v, &[0, 1, 2]).unwrap(), vec![GRASS, METAL]);
        assert_eq!(
            err,
            Err(QueryError::BadInput("one material per triangle is needed"))
        );
    }

    /// T07-093: a world whose colliders moved bit by bit, its tree fitted again and again, answers as a
    /// world that was just given them, and a collider that jumps across the level is found where it went.
    #[test]
    fn a_world_that_followed_its_colliders_answers_as_a_new_one() {
        let mut rng = Lcg(93);
        let mut colliders: Vec<DynamicCollider> = (0..300)
            .map(|i| DynamicCollider {
                id: ColliderId(i / 2),
                layers: Layers::bit((i % 3) as u32),
                shape: if i % 2 == 0 {
                    Shape::Sphere {
                        radius: rng.range(0.2, 1.5),
                    }
                } else {
                    Shape::Box {
                        half_extents: Vec3::splat(rng.range(0.2, 1.5)),
                    }
                },
                position: rng.vec(25.0),
                material: METAL,
            })
            .collect();
        let mut followed = QueryWorld::new();
        for round in 0..40 {
            for (i, c) in colliders.iter_mut().enumerate() {
                if i % 5 == 0 {
                    c.position += rng.vec(0.6);
                }
            }
            if round % 13 == 7 {
                colliders[round].position = rng.vec(200.0);
            }
            followed.set_dynamic(colliders.clone());
            assert_eq!(followed.tree.check(), Ok(()));
            let mut fresh = QueryWorld::new();
            fresh.set_dynamic(colliders.clone());
            let filter = QueryFilter::default();
            for _ in 0..60 {
                let (from, to) = (rng.vec(30.0), rng.vec(30.0));
                let ray = Ray::new(from, to - from).unwrap();
                assert_eq!(
                    followed.raycast(&ray, 80.0, &filter),
                    fresh.raycast(&ray, 80.0, &filter)
                );
                let (mut a, mut b) = (Vec::new(), Vec::new());
                followed.raycast_all(&ray, 80.0, &filter, &mut a);
                fresh.raycast_all(&ray, 80.0, &filter, &mut b);
                assert_eq!(a, b);
                let ball = Shape::Sphere { radius: 0.4 };
                assert_eq!(
                    followed.shapecast(&ball, from, to - from, &filter),
                    fresh.shapecast(&ball, from, to - from, &filter)
                );
                let (mut a, mut b) = (Vec::new(), Vec::new());
                followed.overlap(&ball, from, &filter, &mut a).unwrap();
                fresh.overlap(&ball, from, &filter, &mut b).unwrap();
                assert_eq!(a, b);
            }
        }
    }

    /// T07-093: the ray meets the lower id of two colliders at one place, also when they came there
    /// from different ends of the level.
    #[test]
    fn colliders_that_met_at_one_place_give_the_lower_id() {
        let ball = |id: u64, position: Vec3| DynamicCollider {
            id: ColliderId(id),
            layers: Layers::bit(0),
            shape: Shape::Sphere { radius: 0.5 },
            position,
            material: METAL,
        };
        let far = |id: u64| Vec3::new(20.0 - id as f32 * 4.0, 0.0, 3.0);
        let mut world = QueryWorld::new();
        world.set_dynamic((0..10).map(|i| ball(i, far(i))).collect());
        world.set_dynamic(
            (0..10)
                .map(|i| ball(i, if i == 2 || i == 8 { Vec3::ZERO } else { far(i) }))
                .collect(),
        );
        let ray = Ray::new(Vec3::new(0.0, 0.0, -5.0), Vec3::Z).unwrap();
        let hit = world.raycast(&ray, 20.0, &QueryFilter::default()).unwrap();
        assert_eq!(hit.collider, Some(ColliderId(2)));
    }

    #[test]
    fn the_order_the_colliders_are_given_in_does_not_change_the_answers() {
        let mut rng = Lcg(8);
        let (mut forward, colliders) = random_world(&mut rng, 50);
        let mut backward = QueryWorld::new();
        let mut reversed = colliders.clone();
        reversed.reverse();
        backward.set_dynamic(reversed);
        forward.set_dynamic(colliders);
        for _ in 0..200 {
            let at = rng.vec(13.0);
            let probe = Shape::Sphere {
                radius: rng.range(0.5, 3.0),
            };
            let f = QueryFilter::default();
            let (mut a, mut b) = (Vec::new(), Vec::new());
            forward.overlap(&probe, at, &f, &mut a).unwrap();
            backward.overlap(&probe, at, &f, &mut b).unwrap();
            assert_eq!(a, b);
        }
    }

    #[test]
    fn the_contract_can_be_used_through_a_trait_object() {
        fn can_stand_on(world: &dyn SpatialQuery, at: Vec3) -> bool {
            world
                .raycast(
                    &Ray::new(at, Vec3::NEG_Y).unwrap(),
                    2.0,
                    &QueryFilter::default(),
                )
                .is_some_and(|h| h.normal.y > 0.7)
        }
        let w = floor_world();
        assert!(can_stand_on(&w, Vec3::new(0.0, 1.0, 0.0)));
        assert!(!can_stand_on(&w, Vec3::new(0.0, 5.0, 0.0)));
    }

    // ---- T07-004b: capsules, boxes against the static world, raycast_all, triangles ----------

    const CAPSULE: Shape = Shape::Capsule {
        half_height: 0.5,
        radius: 0.3,
    };

    #[test]
    fn a_capsule_cast_lands_on_the_floor_with_the_triangle_and_its_material() {
        let w = floor_world();
        for (x, z) in [(-3.0, 3.0), (3.0, -3.0)] {
            let hit = w
                .shapecast(
                    &CAPSULE,
                    Vec3::new(x, 4.0, z),
                    Vec3::new(0.0, -10.0, 0.0),
                    &QueryFilter::default(),
                )
                .unwrap()
                .unwrap();
            assert!((hit.distance - 3.2).abs() < 1e-4, "{hit:?}");
            assert!((hit.normal - Vec3::Y).length() < 1e-5);
            assert!(
                (hit.point - Vec3::new(x, 0.0, z)).length() < 1e-4,
                "the contact is on the floor under the capsule: {hit:?}"
            );
            assert_eq!(hit.collider, None);
            let triangle = hit.triangle.expect("the static world names its triangle");
            assert_eq!(hit.material, [GRASS, METAL][triangle as usize]);
            assert!(!hit.started_overlapping);
        }
        // Sunk into the floor: at once, with the way out.
        let sunk = w
            .shapecast(
                &CAPSULE,
                Vec3::new(1.0, 0.7, -1.0),
                Vec3::X,
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!(sunk.started_overlapping && sunk.distance == 0.0);
        assert!((sunk.normal - Vec3::Y).length() < 1e-5);
        // Standing on the floor and walking is not a hit (the controller relies on this for spheres).
        assert!(
            w.shapecast(
                &CAPSULE,
                Vec3::new(1.0, 0.8, -1.0),
                Vec3::new(2.0, 0.0, 0.0),
                &QueryFilter::default()
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn rays_and_casts_on_the_static_world_carry_the_triangle_and_moving_colliders_none() {
        let mut w = floor_world();
        w.set_dynamic(vec![collider(
            1,
            Shape::Sphere { radius: 0.5 },
            Vec3::new(3.0, 1.0, 0.0),
            Layers::ALL,
        )]);
        let f = QueryFilter::default();
        let floor = w
            .raycast(&down(Vec3::new(-3.0, 2.0, 3.0)), 10.0, &f)
            .unwrap();
        assert_eq!(
            floor.material,
            [GRASS, METAL][floor.triangle.unwrap() as usize]
        );
        let ball = w
            .raycast(&down(Vec3::new(3.0, 5.0, 0.0)), 10.0, &f)
            .unwrap();
        assert_eq!((ball.collider, ball.triangle), (Some(ColliderId(1)), None));
        let sphere_cast = w
            .shapecast(
                &Shape::Sphere { radius: 0.2 },
                Vec3::new(-3.0, 2.0, 3.0),
                Vec3::NEG_Y * 5.0,
                &f,
            )
            .unwrap()
            .unwrap();
        assert_eq!(sphere_cast.triangle, floor.triangle);
        let box_cast = w
            .shapecast(
                &Shape::Box {
                    half_extents: Vec3::splat(0.2),
                },
                Vec3::new(-3.0, 2.0, 3.0),
                Vec3::NEG_Y * 5.0,
                &f,
            )
            .unwrap()
            .unwrap();
        assert_eq!(box_cast.triangle, floor.triangle);
        assert!((box_cast.distance - 1.8).abs() < 1e-4, "{box_cast:?}");
        assert!(
            (box_cast.point - Vec3::new(-3.0, 0.2, 3.0)).length() < 1e-5,
            "a box cast gives its centre"
        );
    }

    #[test]
    fn a_capsule_cast_meets_each_kind_of_moving_collider_where_it_should() {
        let mut w = QueryWorld::new();
        w.set_dynamic(vec![
            collider(
                1,
                Shape::Sphere { radius: 1.0 },
                Vec3::new(10.0, 0.0, 0.0),
                Layers::ALL,
            ),
            collider(
                2,
                Shape::Capsule {
                    half_height: 1.0,
                    radius: 0.5,
                },
                Vec3::new(20.0, 0.0, 0.0),
                Layers::ALL,
            ),
            collider(
                3,
                Shape::Box {
                    half_extents: Vec3::splat(1.0),
                },
                Vec3::new(30.0, 0.0, 0.0),
                Layers::ALL,
            ),
        ]);
        let mine = Shape::Capsule {
            half_height: 0.5,
            radius: 0.5,
        };
        let go = Vec3::new(40.0, 0.0, 0.0);
        // Cast past the colliders already checked by excluding them from the world.
        let cast = |exclude: &[u64]| {
            let mut world = QueryWorld::new();
            world.set_dynamic(
                w.dynamics
                    .iter()
                    .filter(|c| !exclude.contains(&c.id.0))
                    .copied()
                    .collect(),
            );
            world
                .shapecast(&mine, Vec3::ZERO, go, &QueryFilter::default())
                .unwrap()
                .unwrap()
        };
        let sphere = cast(&[]);
        assert_eq!(sphere.collider, Some(ColliderId(1)));
        assert!((sphere.distance - 8.5).abs() < 1e-4, "{sphere:?}");
        assert!((sphere.point - Vec3::new(9.0, 0.0, 0.0)).length() < 1e-4);
        assert!((sphere.normal - Vec3::NEG_X).length() < 1e-5);
        let capsule = cast(&[1]);
        assert_eq!(capsule.collider, Some(ColliderId(2)));
        assert!((capsule.distance - 19.0).abs() < 1e-4, "{capsule:?}");
        assert!((capsule.point.x - 19.5).abs() < 1e-4, "{capsule:?}");
        let boxed = cast(&[1, 2]);
        assert_eq!(boxed.collider, Some(ColliderId(3)));
        assert!((boxed.distance - 28.5).abs() < 1e-4, "{boxed:?}");
        assert!((boxed.point.x - 29.0).abs() < 1e-4, "{boxed:?}");
        assert_eq!(boxed.normal, Vec3::NEG_X);
        // Falling end first onto an upright capsule: the straight parts add up.
        let mut below = QueryWorld::new();
        below.set_dynamic(vec![collider(
            9,
            Shape::Capsule {
                half_height: 1.0,
                radius: 0.5,
            },
            Vec3::ZERO,
            Layers::ALL,
        )]);
        let hit = below
            .shapecast(
                &mine,
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::NEG_Y * 20.0,
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!((hit.distance - 7.5).abs() < 1e-4, "{hit:?}");
        assert!(
            (hit.point - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-4,
            "{hit:?}"
        );
    }

    /// The reference distance from the upright capsule at `at` to a collider: the collider's
    /// signed distance is convex along the capsule's axis, so a ternary search finds its least.
    fn capsule_gap(c: &DynamicCollider, at: Vec3, half_height: f32, radius: f32) -> f32 {
        let point = |s: f32| at + Vec3::new(0.0, half_height * (2.0 * s - 1.0), 0.0);
        let f = |s: f32| sdf(c, point(s));
        let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
        for _ in 0..50 {
            let third = (hi - lo) / 3.0;
            if f(lo + third) < f(hi - third) {
                hi -= third;
            } else {
                lo += third;
            }
        }
        f((lo + hi) * 0.5).min(f(0.0)).min(f(1.0)) - radius
    }

    #[test]
    fn capsule_casts_against_moving_colliders_match_sampled_distance() {
        let mut rng = Lcg(13);
        let (w, colliders) = random_world(&mut rng, 60);
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..600 {
            let (half_height, radius) = (rng.range(0.0, 1.0), rng.range(0.1, 0.6));
            let shape = Shape::Capsule {
                half_height,
                radius,
            };
            let from = rng.vec(14.0);
            let delta = rng.vec(12.0);
            let len = delta.length();
            // Only the colliders near the path can matter (every shape here is under 3 across).
            let path = Aabb::from_center_half(from, Vec3::ZERO)
                .union(&Aabb::from_center_half(from + delta, Vec3::ZERO))
                .expanded(6.0);
            let near: Vec<&DynamicCollider> = colliders
                .iter()
                .filter(|c| path.contains_point(c.position))
                .collect();
            let gap = |p: Vec3| {
                near.iter()
                    .map(|c| capsule_gap(c, p, half_height, radius))
                    .fold(f32::MAX, f32::min)
            };
            match w
                .shapecast(&shape, from, delta, &QueryFilter::default())
                .unwrap()
            {
                Some(h) if !h.started_overlapping => {
                    hits += 1;
                    let at = from + delta * (h.distance / len);
                    assert!(gap(at).abs() < 4e-3, "touching at the hit: {}", gap(at));
                    for i in 0..32 {
                        assert!(
                            gap(from + delta * (h.distance / len * i as f32 / 32.0)) > -4e-3,
                            "overlapping before the hit"
                        );
                    }
                    assert!(h.normal.dot(delta) <= 1e-3 && (h.normal.length() - 1.0).abs() < 1e-3);
                    let c = colliders.iter().find(|c| Some(c.id) == h.collider).unwrap();
                    assert!(
                        sdf(c, h.point).abs() < 4e-3,
                        "the contact is on the collider"
                    );
                }
                Some(h) => {
                    hits += 1;
                    assert!(h.distance == 0.0 && gap(from) < 1e-3);
                }
                None => {
                    misses += 1;
                    for i in 0..=128 {
                        assert!(
                            gap(from + delta * (i as f32 / 128.0)) > -4e-3,
                            "a miss, yet overlapping"
                        );
                    }
                }
            }
        }
        assert!(hits > 100 && misses > 100, "hits {hits}, misses {misses}");
    }

    /// The reference distance from the box at `at` to a collider.
    fn box_gap(c: &DynamicCollider, at: Vec3, half: Vec3) -> f32 {
        let mine = Aabb::from_center_half(at, half);
        match c.shape {
            Shape::Sphere { radius } => mine.signed_distance(c.position) - radius,
            Shape::Capsule {
                half_height,
                radius,
            } => {
                let point =
                    |s: f32| c.position + Vec3::new(0.0, half_height * (2.0 * s - 1.0), 0.0);
                let f = |s: f32| mine.signed_distance(point(s));
                let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
                for _ in 0..50 {
                    let third = (hi - lo) / 3.0;
                    if f(lo + third) < f(hi - third) {
                        hi -= third;
                    } else {
                        lo += third;
                    }
                }
                f((lo + hi) * 0.5).min(f(0.0)).min(f(1.0)) - radius
            }
            Shape::Box { half_extents } => {
                // Two boxes: the gap along the axis that separates them most.
                let d = (at - c.position).abs() - half - half_extents;
                if d.cmpgt(Vec3::ZERO).any() {
                    d.max(Vec3::ZERO).length()
                } else {
                    d.max_element()
                }
            }
            _ => unreachable!("the upright and axis-aligned shapes only"),
        }
    }

    #[test]
    fn box_casts_against_moving_colliders_match_sampled_distance() {
        let mut rng = Lcg(17);
        let (w, colliders) = random_world(&mut rng, 60);
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..600 {
            let half = Vec3::new(
                rng.range(0.1, 0.8),
                rng.range(0.1, 0.8),
                rng.range(0.1, 0.8),
            );
            let shape = Shape::Box { half_extents: half };
            let from = rng.vec(14.0);
            let delta = rng.vec(12.0);
            let len = delta.length();
            // Only the colliders near the path can matter (every shape here is under 3 across).
            let path = Aabb::from_center_half(from, Vec3::ZERO)
                .union(&Aabb::from_center_half(from + delta, Vec3::ZERO))
                .expanded(6.0);
            let near: Vec<&DynamicCollider> = colliders
                .iter()
                .filter(|c| path.contains_point(c.position))
                .collect();
            let gap = |p: Vec3| {
                near.iter()
                    .map(|c| box_gap(c, p, half))
                    .fold(f32::MAX, f32::min)
            };
            match w
                .shapecast(&shape, from, delta, &QueryFilter::default())
                .unwrap()
            {
                Some(h) if !h.started_overlapping => {
                    hits += 1;
                    let at = from + delta * (h.distance / len);
                    assert!(gap(at).abs() < 4e-3, "touching at the hit: {}", gap(at));
                    for i in 0..32 {
                        assert!(
                            gap(from + delta * (h.distance / len * i as f32 / 32.0)) > -4e-3,
                            "overlapping before the hit"
                        );
                    }
                    assert!(h.normal.dot(delta) <= 1e-3 && (h.normal.length() - 1.0).abs() < 1e-3);
                }
                Some(h) => {
                    hits += 1;
                    assert!(h.distance == 0.0 && gap(from) < 1e-3);
                }
                None => {
                    misses += 1;
                    for i in 0..=128 {
                        assert!(
                            gap(from + delta * (i as f32 / 128.0)) > -4e-3,
                            "a miss, yet overlapping"
                        );
                    }
                }
            }
        }
        assert!(hits > 100 && misses > 100, "hits {hits}, misses {misses}");
    }

    #[test]
    fn boxes_and_capsules_overlap_the_static_world_by_material() {
        let w = floor_world();
        let f = QueryFilter::default();
        let materials = |shape: Shape, at: Vec3| {
            let mut out = Vec::new();
            w.overlap(&shape, at, &f, &mut out).unwrap();
            out.iter()
                .map(|o| {
                    assert_eq!(o.collider, None);
                    o.material
                })
                .collect::<Vec<_>>()
        };
        let cube = Shape::Box {
            half_extents: Vec3::splat(0.5),
        };
        assert_eq!(
            materials(cube, Vec3::new(0.0, 0.4, 0.0)),
            [GRASS, METAL],
            "on the seam"
        );
        assert_eq!(
            materials(cube, Vec3::new(-3.0, 0.4, 3.0)).len(),
            1,
            "one half"
        );
        assert_eq!(
            materials(cube, Vec3::new(-3.0, 0.5, 3.0)).len(),
            1,
            "touching counts"
        );
        assert!(
            materials(cube, Vec3::new(-3.0, 0.6, 3.0)).is_empty(),
            "above"
        );
        assert!(
            materials(cube, Vec3::new(9.0, 0.0, 0.0)).is_empty(),
            "off the floor"
        );
        assert_eq!(materials(CAPSULE, Vec3::new(0.0, 0.7, 0.0)), [GRASS, METAL]);
        assert_eq!(materials(CAPSULE, Vec3::new(3.0, 0.7, -3.0)).len(), 1);
        assert!(materials(CAPSULE, Vec3::new(3.0, 0.9, -3.0)).is_empty());
        // Lying on its side is not something a `Shape` capsule can do (it stands along Y), but a
        // tall one through the floor still counts.
        assert_eq!(
            materials(
                Shape::Capsule {
                    half_height: 5.0,
                    radius: 0.1
                },
                Vec3::new(-3.0, 0.0, 3.0)
            )
            .len(),
            1
        );
    }

    #[test]
    fn raycast_all_pierces_everything_in_order() {
        let mut w = floor_world();
        w.set_dynamic(vec![
            collider(
                7,
                Shape::Sphere { radius: 1.0 },
                Vec3::new(1.0, 2.0, -1.0),
                Layers::ALL,
            ),
            collider(
                9,
                Shape::Box {
                    half_extents: Vec3::splat(0.5),
                },
                Vec3::new(1.0, 6.0, -1.0),
                Layers::ALL,
            ),
            // Its top is level with the floor: a tie, and the static world goes first.
            collider(
                3,
                Shape::Box {
                    half_extents: Vec3::splat(0.5),
                },
                Vec3::new(1.0, -0.5, -1.0),
                Layers::ALL,
            ),
        ]);
        let ray = down(Vec3::new(1.0, 10.0, -1.0));
        let mut all = Vec::new();
        w.raycast_all(&ray, 100.0, &QueryFilter::default(), &mut all);
        let order: Vec<(Option<u64>, f32)> = all
            .iter()
            .map(|h| (h.collider.map(|c| c.0), h.distance))
            .collect();
        assert_eq!(order.len(), 4, "{all:?}");
        assert_eq!(
            order.iter().map(|o| o.0).collect::<Vec<_>>(),
            [Some(9), Some(7), None, Some(3)]
        );
        for (got, want) in order.iter().map(|o| o.1).zip([3.5, 7.0, 10.0, 10.0]) {
            assert!((got - want).abs() < 1e-4, "{all:?}");
        }
        assert!(all[2].triangle.is_some());
        assert_eq!(
            w.raycast(&ray, 100.0, &QueryFilter::default()),
            all.first().copied(),
            "the first is what raycast gives"
        );
        // Filters apply, and a short ray stops early.
        let mut some = Vec::new();
        let skip = QueryFilter {
            exclude: Some(ColliderId(9)),
            statics: false,
            ..QueryFilter::default()
        };
        w.raycast_all(&ray, 8.0, &skip, &mut some);
        assert_eq!(
            some.iter().map(|h| h.collider).collect::<Vec<_>>(),
            [Some(ColliderId(7))]
        );
        // A ray starting inside a collider meets it at 0.
        let mut inside = Vec::new();
        w.raycast_all(
            &down(Vec3::new(1.0, 2.0, -1.0)),
            100.0,
            &QueryFilter::default(),
            &mut inside,
        );
        assert!(inside[0].started_overlapping && inside[0].distance == 0.0);
        assert_eq!(inside[0].collider, Some(ColliderId(7)));
    }

    #[test]
    fn capsule_and_box_casts_give_the_lower_id_on_a_tie_whatever_the_input_order() {
        let same = |id| collider(id, Shape::Sphere { radius: 1.0 }, Vec3::ZERO, Layers::ALL);
        for order in [[5, 2], [2, 5]] {
            let mut w = QueryWorld::new();
            w.set_dynamic(order.iter().map(|id| same(*id)).collect());
            for shape in [
                CAPSULE,
                Shape::Box {
                    half_extents: Vec3::splat(0.5),
                },
            ] {
                let hit = w
                    .shapecast(
                        &shape,
                        Vec3::new(-10.0, 0.0, 0.0),
                        Vec3::new(20.0, 0.0, 0.0),
                        &QueryFilter::default(),
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(hit.collider, Some(ColliderId(2)), "{shape:?} {order:?}");
            }
        }
    }
}
