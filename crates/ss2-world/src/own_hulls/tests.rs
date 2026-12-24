use ss2_core::math::{Quat, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_render_api::Transform;

use super::*;
use crate::collision::{build_static, entity_triangles};
use crate::scene::{LevelScene, OwnHulls};

fn hull(shape: HullShape, size: Vec3, at: Vec3) -> PrimitiveHull {
    PrimitiveHull {
        shape,
        size,
        rotation: Quat::IDENTITY,
        translation: at,
    }
}

/// The test room with its first placement scaled, mirrored and given `hulls` of its own.
fn room(hulls: &[PrimitiveHull]) -> LevelScene {
    let mut room = LevelScene::test_room();
    room.instances.truncate(1);
    room.skinned_instances.clear();
    room.breakables.clear();
    let inst = &mut room.instances[0];
    inst.entity = Some(7);
    inst.collidable = true;
    inst.transform = Transform {
        translation: Vec3::new(3.0, 0.0, 0.0),
        rotation: Quat::from_rotation_y(0.7),
        scale: Vec3::new(-5.0, 2.0, 3.0),
    };
    let mesh = room.models[inst.model as usize].collision.as_ref();
    let own = OwnHulls {
        animated: false,
        model: inst.model,
        collision: collision(hulls, inst.transform.matrix(), mesh).unwrap(),
    };
    room.own_hulls.insert(7, own);
    room
}

/// How far off the first face a shot down the `x` axis at `z` from 40 m meets it.
fn shot(room: &LevelScene, y: f32, z: f32) -> Option<Vec3> {
    let world = build_static(room).unwrap();
    let ray = Ray::new(Vec3::new(40.0, y, z), Vec3::NEG_X).unwrap();
    let filter = QueryFilter {
        front_only: true,
        ..QueryFilter::default()
    };
    world.raycast(&ray, 80.0, &filter).map(|hit| hit.point)
}

#[test]
fn a_placement_collides_with_its_own_hulls_at_their_own_size() {
    // Two of them, in metres: the placement's scale and mirror are already in them.
    let room = room(&[
        hull(
            HullShape::Box,
            Vec3::new(2.0, 4.0, 6.0),
            Vec3::new(10.0, 2.0, 0.0),
        ),
        hull(
            HullShape::Sphere,
            Vec3::splat(4.0),
            Vec3::new(-10.0, 2.0, 0.0),
        ),
    ]);
    let met = shot(&room, 2.0, 2.9).unwrap();
    assert!((met.x - 11.0).abs() < 1e-3, "{met}");
    assert!(
        shot(&room, 2.0, 3.1).is_none(),
        "nothing of the model's mesh"
    );
    // Past the box, the ball behind it: its surface is 2 m off its middle.
    let past = Ray::new(Vec3::new(0.0, 2.0, 0.0), Vec3::NEG_X).unwrap();
    let world = build_static(&room).unwrap();
    let ball = world.raycast(&past, 40.0, &QueryFilter::default()).unwrap();
    assert!((ball.point.x + 8.0).abs() < 0.05, "{}", ball.point);
    // The entity owns every triangle, so it goes when the entity does.
    let ranges = entity_triangles(&room).unwrap();
    let count: u32 = ranges.iter().map(|(_, r)| r.end - r.start).sum();
    assert!(
        ranges.iter().all(|(s, _)| *s == 7) && count > 12,
        "{ranges:?}"
    );
}

#[test]
fn capsules_and_cylinders_reach_their_full_length() {
    for (shape, radius_at_end) in [(HullShape::Capsule, 0.0), (HullShape::Cylinder, 1.0)] {
        let room = room(&[hull(
            shape,
            Vec3::new(2.0, 8.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
        )]);
        let top = shot(&room, 7.99, 0.0).map_or(0.0, |p| p.x);
        assert!((top - radius_at_end).abs() < 0.2, "{shape:?} {top}");
        assert!(shot(&room, 8.01, 0.0).is_none(), "{shape:?}");
        let side = shot(&room, 4.0, 0.0).unwrap();
        assert!((side.x - 1.0).abs() < 1e-3, "{shape:?} {side}");
    }
}

#[test]
fn no_hulls_and_a_flat_placement_leave_the_mesh() {
    let flat = Mat4::from_scale(Vec3::new(0.0, 1.0, 1.0));
    let one = [hull(HullShape::Box, Vec3::ONE, Vec3::ZERO)];
    assert!(collision(&[], Mat4::IDENTITY, None).is_none());
    assert!(collision(&one, flat, None).is_none());
}
