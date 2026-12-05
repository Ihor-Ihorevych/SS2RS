use super::*;
use crate::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryError, QueryFilter, QueryWorld, Shape,
    SpatialQuery,
};
use crate::spatial::Layers;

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
    fn turn(&mut self) -> Quat {
        let axis = self.vec(1.0).try_normalize().unwrap_or(Vec3::Y);
        Quat::from_axis_angle(axis, self.range(-3.1, 3.1))
    }
}

fn random_shape(rng: &mut Lcg) -> Shape {
    let rotation = rng.turn();
    match (rng.next() * 3.0) as u32 {
        0 => Shape::TurnedBox {
            half_extents: Vec3::new(
                rng.range(0.1, 2.0),
                rng.range(0.05, 1.0),
                rng.range(0.1, 2.0),
            ),
            rotation,
        },
        1 => Shape::Cylinder {
            half_height: rng.range(0.1, 2.0),
            radius: rng.range(0.1, 1.5),
            rotation,
        },
        _ => Shape::TurnedCapsule {
            half_height: rng.range(0.1, 2.0),
            radius: rng.range(0.1, 1.0),
            rotation,
        },
    }
}

fn solid(shape: Shape, at: Vec3) -> Solid {
    match shape {
        Shape::TurnedBox {
            half_extents,
            rotation,
        } => Solid::Box(Obb::new(at, half_extents, rotation)),
        Shape::Cylinder {
            half_height,
            radius,
            rotation,
        } => Solid::Cylinder {
            center: at,
            rotation,
            half_height,
            radius,
        },
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => {
            let (a, b) = capsule_axis(at, rotation, half_height);
            Solid::Capsule(Capsule::new(a, b, radius))
        }
        _ => unreachable!("a turned shape"),
    }
}

fn world(colliders: Vec<(u64, Shape, Vec3)>) -> QueryWorld {
    let mut w = QueryWorld::new();
    w.set_dynamic(
        colliders
            .into_iter()
            .map(|(id, shape, position)| DynamicCollider {
                id: ColliderId(id),
                layers: Layers::ALL,
                shape,
                position,
                material: PhysMaterialId::default(),
            })
            .collect(),
    );
    w
}

/// The distance from `p` to a cylinder along Y found without the code under test: the nearest of
/// many points of its surface.
fn sampled_cylinder_gap(half: f32, radius: f32, p: Vec3) -> f32 {
    let mut best = f32::MAX;
    for i in 0..360 {
        let a = i as f32 * std::f32::consts::TAU / 360.0;
        let (s, c) = a.sin_cos();
        for k in 0..=100 {
            let u = k as f32 / 100.0;
            let side = Vec3::new(c * radius, (u * 2.0 - 1.0) * half, s * radius);
            best = best.min((p - side).length());
            for y in [-half, half] {
                best = best.min((p - Vec3::new(c * radius * u, y, s * radius * u)).length());
            }
        }
    }
    best
}

#[test]
fn the_cylinder_distance_matches_its_sampled_surface() {
    let mut rng = Lcg(7);
    for _ in 0..60 {
        let (half, radius) = (rng.range(0.2, 1.5), rng.range(0.2, 1.2));
        let p = rng.vec(2.5);
        let (d, normal) = cylinder_probe(half, radius, p);
        let sampled = sampled_cylinder_gap(half, radius, p);
        assert!((d.abs() - sampled).abs() < 0.03, "{half} {radius} {p}: {d}");
        let inside = p.y.abs() < half && p.x.hypot(p.z) < radius;
        assert_eq!(d < 0.0, inside);
        // The normal points the way the distance grows.
        assert!(cylinder_probe(half, radius, p + normal * 0.01).0 > d);
    }
}

#[test]
fn a_ray_meets_the_side_and_the_end_of_a_cylinder_and_the_face_of_a_turned_box() {
    let cylinder = Shape::Cylinder {
        half_height: 1.0,
        radius: 0.5,
        rotation: Quat::IDENTITY,
    };
    let w = world(vec![(1, cylinder, Vec3::ZERO)]);
    let cast = |from: Vec3, dir: Vec3| {
        w.raycast(&Ray::new(from, dir).unwrap(), 20.0, &QueryFilter::default())
    };
    let side = cast(Vec3::new(5.0, 0.3, 0.0), Vec3::NEG_X).unwrap();
    assert!((side.distance - 4.5).abs() < 1e-4 && side.normal.x > 0.99);
    let top = cast(Vec3::new(0.2, 5.0, 0.1), Vec3::NEG_Y).unwrap();
    assert!((top.distance - 4.0).abs() < 1e-4 && top.normal.y > 0.99);
    // Past the round side but inside the box around it: nothing.
    assert!(cast(Vec3::new(0.45, 0.0, 5.0), Vec3::NEG_Z).is_some());
    assert!(cast(Vec3::new(0.45, 5.0, 0.45), Vec3::NEG_Y).is_none());

    // A thin plank turned 45 degrees about Y: the box around it is 2.1 wide, the plank is not.
    let plank = Shape::TurnedBox {
        half_extents: Vec3::new(1.5, 0.1, 0.1),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
    };
    let w = world(vec![(2, plank, Vec3::ZERO)]);
    let down = |x: f32, z: f32| {
        w.raycast(
            &Ray::new(Vec3::new(x, 3.0, z), Vec3::NEG_Y).unwrap(),
            10.0,
            &QueryFilter::default(),
        )
    };
    assert!(down(0.9, -0.9).is_some(), "along the plank");
    assert!(down(0.9, 0.9).is_none(), "beside it, inside its bounds");
}

#[test]
fn casts_against_turned_colliders_stop_at_the_contact() {
    let mut rng = Lcg(11);
    let (mut hits, mut misses) = (0, 0);
    for round in 0..1500 {
        let shape = random_shape(&mut rng);
        let at = rng.vec(1.0);
        let target = solid(shape, at);
        let from = rng.vec(6.0);
        let aim = at + rng.vec(2.0) - from;
        let delta = aim * rng.range(0.5, 1.8);
        let radius = rng.range(0.0, 0.8);
        let half = if round % 2 == 0 {
            0.0
        } else {
            rng.range(0.1, 1.0)
        };
        let up = Vec3::new(0.0, half, 0.0);
        let gap_at = |travel: f32| {
            let shift = delta.normalize() * travel;
            // Dense sampling along the probe's own axis.
            (0..=60)
                .map(|i| {
                    let u = i as f32 / 60.0;
                    target.probe(from - up + up * 2.0 * u + shift).0 - radius
                })
                .fold(f32::MAX, f32::min)
        };
        if gap_at(0.0) < 0.01 {
            continue;
        }
        let probe = if half == 0.0 {
            Shape::Sphere { radius }
        } else {
            Shape::Capsule {
                half_height: half,
                radius,
            }
        };
        let w = world(vec![(1, shape, at)]);
        let hit = w
            .shapecast(&probe, from, delta, &QueryFilter::default())
            .unwrap();
        let length = delta.length();
        let end = hit.map_or(length, |h| h.distance);
        // Nothing is met before the answer.
        for i in 0..200 {
            let travel = end * i as f32 / 200.0;
            assert!(gap_at(travel) > -2e-2, "round {round} {shape:?} {travel}");
        }
        match hit {
            Some(h) => {
                hits += 1;
                assert!(!h.started_overlapping);
                assert!(gap_at(h.distance) < 3e-2, "round {round}: {h:?}");
                assert!(h.normal.dot(delta) < 0.0);
            }
            None => {
                misses += 1;
                assert!(gap_at(length) > -2e-2, "round {round}");
            }
        }
    }
    assert!(hits > 300 && misses > 100, "{hits} {misses}");
}

#[test]
fn a_ray_against_a_turned_collider_agrees_with_a_thin_sphere_cast() {
    let mut rng = Lcg(13);
    let mut hits = 0;
    for _ in 0..1000 {
        let shape = random_shape(&mut rng);
        let at = rng.vec(1.0);
        let from = rng.vec(6.0);
        let delta = (at + rng.vec(1.5) - from) * 1.5;
        let target = solid(shape, at);
        if target.probe(from).0 < 0.05 {
            continue;
        }
        let ray = Ray::new(from, delta).unwrap();
        let by_ray = target.raycast(&ray, delta.length());
        let by_sweep = target.sweep(from, from, 0.0, delta);
        match (by_ray, by_sweep) {
            (Some(r), Some(s)) => {
                hits += 1;
                assert!((r.t - s.distance).abs() < 0.05, "{shape:?} {r:?} {s:?}");
            }
            // A graze may be called either way.
            (Some(r), None) => assert!(r.normal.dot(ray.dir) > -0.05, "{shape:?} {r:?}"),
            (None, Some(s)) => assert!(s.normal.dot(ray.dir) > -0.05, "{shape:?} {s:?}"),
            (None, None) => {}
        }
    }
    assert!(hits > 300);
}

#[test]
fn overlaps_starts_inside_and_one_id_for_several_hulls() {
    let slab = Shape::TurnedBox {
        half_extents: Vec3::new(2.0, 0.2, 1.0),
        rotation: Quat::from_rotation_z(0.5),
    };
    let post = Shape::Cylinder {
        half_height: 1.0,
        radius: 0.3,
        rotation: Quat::IDENTITY,
    };
    let w = world(vec![(4, slab, Vec3::ZERO), (4, post, Vec3::ZERO)]);
    let mut out = Vec::new();
    w.overlap(
        &Shape::Sphere { radius: 0.5 },
        Vec3::ZERO,
        &QueryFilter::default(),
        &mut out,
    )
    .unwrap();
    assert_eq!(out.len(), 1, "one body of two hulls is listed once");
    let inside = w
        .shapecast(
            &Shape::Sphere { radius: 0.1 },
            Vec3::ZERO,
            Vec3::X,
            &QueryFilter::default(),
        )
        .unwrap()
        .unwrap();
    assert!(inside.started_overlapping && inside.distance == 0.0);
}

#[test]
fn turned_shapes_do_not_probe_and_box_probes_do_not_meet_them() {
    let slab = Shape::TurnedBox {
        half_extents: Vec3::ONE,
        rotation: Quat::from_rotation_x(0.3),
    };
    let w = world(vec![(1, slab, Vec3::ZERO)]);
    let all = QueryFilter::default();
    let mut out = Vec::new();
    for refused in [
        w.shapecast(&slab, Vec3::X * 5.0, Vec3::NEG_X, &all).err(),
        w.overlap(&slab, Vec3::ZERO, &all, &mut out).err(),
        w.shapecast(
            &Shape::Box {
                half_extents: Vec3::ONE,
            },
            Vec3::X * 3.0,
            Vec3::NEG_X * 3.0,
            &all,
        )
        .err(),
        w.overlap(
            &Shape::Box {
                half_extents: Vec3::ONE,
            },
            Vec3::ZERO,
            &all,
            &mut out,
        )
        .err(),
    ] {
        assert!(matches!(refused, Some(QueryError::Unsupported(_))));
    }
    let bad = Shape::TurnedBox {
        half_extents: Vec3::ONE,
        rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
    };
    assert!(matches!(
        w.shapecast(&bad, Vec3::ZERO, Vec3::X, &all),
        Err(QueryError::BadInput(_))
    ));
}
