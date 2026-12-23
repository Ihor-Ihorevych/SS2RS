use super::*;
use crate::query::{
    ColliderId, DynamicCollider, Hit, PhysMaterialId, QueryFilter, QueryWorld, SpatialQuery,
};
use crate::spatial::{Layers, TriMesh};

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
    fn size(&mut self) -> Vec3 {
        Vec3::new(
            self.range(0.1, 1.5),
            self.range(0.1, 1.0),
            self.range(0.1, 1.5),
        )
    }
}

fn probe_shape(rng: &mut Lcg) -> Shape {
    let rotation = rng.turn();
    if rng.next() < 0.5 {
        Shape::TurnedBox {
            half_extents: rng.size(),
            rotation,
        }
    } else {
        Shape::TurnedCapsule {
            half_height: rng.range(0.1, 1.2),
            radius: rng.range(0.1, 0.7),
            rotation,
        }
    }
}

fn target_shape(rng: &mut Lcg, kind: u32) -> Shape {
    let rotation = rng.turn();
    match kind % 6 {
        0 => Shape::Sphere {
            radius: rng.range(0.2, 1.2),
        },
        1 => Shape::Capsule {
            half_height: rng.range(0.1, 1.0),
            radius: rng.range(0.1, 0.8),
        },
        2 => Shape::Box {
            half_extents: rng.size(),
        },
        3 => Shape::TurnedBox {
            half_extents: rng.size(),
            rotation,
        },
        4 => Shape::Cylinder {
            half_height: rng.range(0.1, 1.2),
            radius: rng.range(0.2, 1.0),
            rotation,
        },
        _ => Shape::TurnedCapsule {
            half_height: rng.range(0.1, 1.0),
            radius: rng.range(0.1, 0.8),
            rotation,
        },
    }
}

fn world(shape: Shape, at: Vec3) -> QueryWorld {
    let mut w = QueryWorld::new();
    w.set_dynamic(vec![DynamicCollider {
        id: ColliderId(1),
        layers: Layers::ALL,
        shape,
        position: at,
        material: PhysMaterialId(2),
    }]);
    w
}

fn cast(w: &QueryWorld, probe: &Shape, from: Vec3, delta: Vec3) -> Option<Hit> {
    w.shapecast(probe, from, delta, &QueryFilter::default())
        .expect("answered")
}

fn overlaps(w: &QueryWorld, probe: &Shape, at: Vec3) -> bool {
    let mut out = Vec::new();
    w.overlap(probe, at, &QueryFilter::default(), &mut out)
        .expect("answered");
    !out.is_empty()
}

/// Every turned or box probe against every kind of collider: the cast stops where the two start to
/// touch, and nothing is met earlier. The overlap test, which the cast does not use to advance, is
/// the witness.
#[test]
fn a_cast_stops_where_the_overlap_begins() {
    let mut rng = Lcg(5);
    let mut hits = [0_u32; 6];
    for round in 0..3000_u32 {
        let target = target_shape(&mut rng, round);
        let at = rng.vec(1.0);
        let w = world(target, at);
        // A plain box probes turned colliders too.
        let probe = if round % 6 >= 3 && round % 4 == 0 {
            Shape::Box {
                half_extents: rng.size(),
            }
        } else {
            probe_shape(&mut rng)
        };
        let from = rng.vec(6.0);
        let delta = (at + rng.vec(1.5) - from) * rng.range(0.6, 1.6);
        if overlaps(&w, &probe, from) {
            let hit = cast(&w, &probe, from, delta).expect("starts inside");
            assert!(
                hit.started_overlapping && hit.distance == 0.0,
                "{round}: {hit:?}"
            );
            assert!((hit.normal.length() - 1.0).abs() < 1e-3, "{round}: {hit:?}");
            continue;
        }
        let length = delta.length();
        let direction = delta / length;
        let hit = cast(&w, &probe, from, delta);
        let end = hit.map_or(length, |h| h.distance);
        let mut travel = 0.0;
        while travel < end - 0.01 {
            assert!(
                !overlaps(&w, &probe, from + direction * travel),
                "{round}: {probe:?} {target:?} overlaps at {travel}, hit {hit:?}"
            );
            travel += 0.02;
        }
        if let Some(h) = hit {
            hits[(round % 6) as usize] += 1;
            assert!(!h.started_overlapping, "{round}: {h:?}");
            assert!(h.normal.dot(direction) < 0.0, "{round}: {h:?}");
            // A little further in they touch, unless the cast only brushes past.
            let into = -h.normal.dot(direction);
            if into > 0.2 {
                assert!(
                    overlaps(&w, &probe, from + direction * (h.distance + 0.01 / into)),
                    "{round}: {probe:?} {target:?} does not touch after {h:?}"
                );
            }
        }
    }
    assert!(hits.iter().all(|&n| n > 100), "{hits:?}");
}

#[test]
fn a_box_turned_by_nothing_answers_as_the_box() {
    let mut rng = Lcg(9);
    for round in 0..600_u32 {
        // Axis-aligned colliders: the plain box has its own closed forms for these.
        let target = target_shape(&mut rng, round % 3);
        let w = world(target, Vec3::ZERO);
        let half = rng.size();
        let (from, delta) = (rng.vec(5.0), rng.vec(8.0));
        let plain = cast(&w, &Shape::Box { half_extents: half }, from, delta);
        let turned = cast(
            &w,
            &Shape::TurnedBox {
                half_extents: half,
                rotation: Quat::IDENTITY,
            },
            from,
            delta,
        );
        // Against a capsule the box's old form rounds only the ends; against the others the two
        // are the same.
        if round % 3 != 1 {
            assert_eq!(plain.is_some(), turned.is_some(), "{round}: {target:?}");
            if let (Some(a), Some(b)) = (plain, turned) {
                assert!(
                    (a.distance - b.distance).abs() < 0.02,
                    "{round}: {a:?} {b:?}"
                );
                assert_eq!(a.started_overlapping, b.started_overlapping);
            }
        }
    }
}

/// A floor, a wall and a slope, turned by `turn` about the origin.
fn room(turn: Quat) -> QueryWorld {
    let corners = [
        [-9.0, 0.0, -9.0],
        [-9.0, 0.0, 9.0],
        [9.0, 0.0, 9.0],
        [9.0, 0.0, -9.0],
        [4.0, 0.0, -9.0],
        [4.0, 9.0, -9.0],
        [4.0, 9.0, 9.0],
        [4.0, 0.0, 9.0],
        [-9.0, 6.0, -9.0],
        [-9.0, 6.0, 9.0],
        [-3.0, 0.0, 9.0],
        [-3.0, 0.0, -9.0],
    ]
    .map(|c| turn * Vec3::from(c));
    let indices: Vec<u32> = (0..3)
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
        .collect();
    let mesh = TriMesh::new(&corners, &indices).expect("a mesh");
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(1); 6])
        .expect("one material each");
    w
}

#[test]
fn a_turned_box_lands_flat_on_a_corner_and_on_the_level() {
    let w = room(Quat::IDENTITY);
    let cube = Shape::TurnedBox {
        half_extents: Vec3::splat(0.5),
        rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
    };
    let hit = cast(&w, &cube, Vec3::new(0.0, 3.0, 0.0), Vec3::NEG_Y * 5.0).expect("the floor");
    // Its lowest edge is half a diagonal under its middle.
    assert!(
        (hit.distance - (3.0 - 0.5 * 2.0_f32.sqrt())).abs() < 1e-3,
        "{hit:?}"
    );
    assert!(hit.normal.y > 0.999 && hit.triangle.is_some(), "{hit:?}");
    assert!((hit.point - Vec3::new(0.0, 3.0 - hit.distance, 0.0)).length() < 1e-4);
    assert!(overlaps(&w, &cube, Vec3::new(0.0, 0.69, 0.0)));
    assert!(!overlaps(&w, &cube, Vec3::new(0.0, 0.72, 0.0)));
}

/// Turning the level and the probe together changes no distance and turns the normal.
#[test]
fn a_turned_probe_meets_the_static_world_the_same_from_any_side() {
    let mut rng = Lcg(13);
    let level = room(Quat::IDENTITY);
    let mut met = 0;
    for round in 0..500 {
        let turn = rng.turn();
        let turned_level = room(turn);
        let probe = probe_shape(&mut rng);
        let turned_probe = match probe {
            Shape::TurnedBox {
                half_extents,
                rotation,
            } => Shape::TurnedBox {
                half_extents,
                rotation: turn * rotation,
            },
            Shape::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => Shape::TurnedCapsule {
                half_height,
                radius,
                rotation: turn * rotation,
            },
            other => other,
        };
        let from = Vec3::new(
            rng.range(-6.0, 2.0),
            rng.range(2.5, 5.0),
            rng.range(-5.0, 5.0),
        );
        let delta = rng.vec(7.0);
        if overlaps(&level, &probe, from) {
            continue;
        }
        let a = cast(&level, &probe, from, delta);
        let b = cast(&turned_level, &turned_probe, turn * from, turn * delta);
        assert_eq!(a.is_some(), b.is_some(), "{round}: {a:?} {b:?}");
        if let (Some(a), Some(b)) = (a, b) {
            met += 1;
            assert!(
                (a.distance - b.distance).abs() < 0.01,
                "{round}: {a:?} {b:?}"
            );
            assert!(
                overlaps(
                    &level,
                    &probe,
                    from + delta.normalize() * (a.distance + 0.02)
                ) || -a.normal.dot(delta.normalize()) < 0.3,
                "{round}: {a:?}"
            );
        }
    }
    assert!(met > 100, "{met}");
}
