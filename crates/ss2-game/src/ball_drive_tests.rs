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
    let table = SurfaceTable::default();
    let (at, velocity) = roll(
        &world,
        (Surface::DEFAULT, &table),
        30.0,
        Vec3::ZERO,
        Vec3::X * 15.0,
        1.5,
        0.2,
    );
    assert!((at.x - 1.5).abs() < 1e-3, "{at}");
    assert!((velocity.x + 4.5).abs() < 1e-3, "{velocity}");
    // A springier material gives more back.
    let springy = SurfaceTable::new(vec![Surface {
        friction: 0.5,
        bounce: 1.0,
    }]);
    world
        .set_static(
            TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap(),
            vec![PhysMaterialId(1); 2],
        )
        .unwrap();
    let (_, bounced) = roll(
        &world,
        (Surface::DEFAULT, &springy),
        30.0,
        Vec3::ZERO,
        Vec3::X * 15.0,
        1.5,
        0.2,
    );
    let back = -bounced.x / 15.0;
    assert!((back - Surface::DEFAULT.bounce).abs() < 1e-3, "{bounced}");
    // So does a springier ball (T09-428).
    let rubber = Surface {
        friction: 0.5,
        bounce: 0.75,
    };
    let (_, bounced) = roll(
        &world,
        (rubber, &springy),
        30.0,
        Vec3::ZERO,
        Vec3::X * 15.0,
        1.5,
        0.2,
    );
    assert!((-bounced.x / 15.0 - 0.75).abs() < 1e-3, "{bounced}");
}

#[test]
fn a_slope_pulls_it_down_hill_and_a_level_floor_does_not() {
    let slope = Vec3::new(0.5, 0.866_025, 0.0);
    let pulled_on = pulled(Vec3::ZERO, slope, 30.0, 0.1);
    assert!(pulled_on.x > 1.2 && pulled_on.x < 1.4, "{pulled_on}");
    assert_eq!(pulled_on.y, 0.0);
    assert_eq!(pulled(Vec3::ZERO, Vec3::Y, 30.0, 0.1), Vec3::ZERO);
    // A wall is not a floor.
    assert_eq!(pulled(Vec3::ZERO, Vec3::X, 30.0, 0.1), Vec3::ZERO);
}

#[test]
fn it_speeds_up_rolling_down_a_slope_found_under_it() {
    // A floor rising to +x: down hill is -x.
    let vertices = [
        Vec3::new(-20.0, -10.0, -20.0),
        Vec3::new(20.0, 10.0, -20.0),
        Vec3::new(20.0, 10.0, 20.0),
        Vec3::new(-20.0, -10.0, 20.0),
    ];
    let mesh = TriMesh::new(&vertices, &[0, 2, 1, 0, 3, 2]).unwrap();
    let mut world = QueryWorld::new();
    world.set_static(mesh, vec![PhysMaterialId(0); 2]).unwrap();
    let table = SurfaceTable::default();
    let (_, velocity) = roll(
        &world,
        (Surface::DEFAULT, &table),
        30.0,
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::ZERO,
        0.5,
        0.1,
    );
    assert!(velocity.x < -0.5, "{velocity}");
    assert_eq!(velocity.y, 0.0);
}

/// Data-gated (T09-428): the enemy ball's mass and surface, as its model stores them.
#[test]
fn the_balls_model_says_how_heavy_and_how_springy_it_is() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |file: &str| vfs.read(&ss2_vfs::VfsPath::new(file).ok()?).ok();
    let params = "Content/SeriousSam2/Databases/Puppets/Vehicles/RollingBall.ep";
    let model = crate::model_clips::puppet_model_path(&vfs, params).expect("its model");
    let mass = crate::hull::mass_from_model(&read(&model).unwrap(), &read).expect("its mass");
    let material = crate::combat_fx_data::model_surface(&vfs, &model);
    let surface = material.as_deref().and_then(|m| Surface::read(&vfs, m));
    println!("ball: {mass} kg, {material:?}, {surface:?}");
    assert!(mass >= 1.0);
}
