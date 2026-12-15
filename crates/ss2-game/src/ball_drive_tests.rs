use ss2_core::math::Vec3;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

use super::*;

#[test]
fn it_picks_up_speed_and_cannot_turn_at_once() {
    let mut velocity = Vec3::ZERO;
    for _ in 0..60 {
        velocity = steer(velocity, Vec3::X, 15.0, 7.0, 1.0 / 60.0);
    }
    assert!((velocity.x - 7.0).abs() < 1e-3, "{velocity}");
    for _ in 0..300 {
        velocity = steer(velocity, Vec3::X, 15.0, 7.0, 1.0 / 60.0);
    }
    assert!((velocity.x - 15.0).abs() < 1e-3, "{velocity}");
    let turned = steer(velocity, -Vec3::X, 15.0, 7.0, 0.5);
    assert!((turned.x - 11.5).abs() < 1e-3, "{turned}");
}

#[test]
fn it_bounces_off_what_it_runs_into_and_not_off_what_it_leaves() {
    let into = bounce(Vec3::new(10.0, 0.0, 2.0), -Vec3::X, 0.5);
    assert!((into - Vec3::new(-5.0, 0.0, 2.0)).length() < 1e-4, "{into}");
    let leaving = bounce(Vec3::new(-5.0, 0.0, 0.0), -Vec3::X, 0.5);
    assert_eq!(leaving, Vec3::new(-5.0, 0.0, 0.0));
}

#[test]
fn a_wall_turns_it_back() {
    let vertices = [
        Vec3::new(3.0, -5.0, -5.0),
        Vec3::new(3.0, 5.0, -5.0),
        Vec3::new(3.0, 5.0, 5.0),
        Vec3::new(3.0, -5.0, 5.0),
    ];
    let mesh = TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = QueryWorld::new();
    world.set_static(mesh, vec![PhysMaterialId(0); 2]).unwrap();
    let (at, velocity) = roll(&world, Vec3::ZERO, Vec3::X * 15.0, 1.5, 0.2);
    assert!((at.x - 1.5).abs() < 1e-3, "{at}");
    assert!((velocity.x + 4.5).abs() < 1e-3, "{velocity}");
}
