use ss2_core::math::Vec3;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

use super::*;

const DT: f32 = 1.0 / 60.0;

/// `seconds` of the motor towards `way` at 15 m/s with 7 m/s2, on a level floor that can change the
/// velocity by `grip` metres a second squared.
fn drive(
    (mut velocity, mut spin): (Vec3, Vec3),
    way: Vec3,
    grip: f32,
    seconds: f32,
) -> (Vec3, Vec3) {
    for _ in 0..(seconds / DT).round() as usize {
        spin = turned(spin, way, 15.0, 7.0, DT);
        (velocity, spin) = gripped(velocity, spin, grip * DT);
    }
    (velocity, spin)
}

#[test]
fn it_picks_up_speed_and_cannot_turn_at_once() {
    let start = (Vec3::ZERO, Vec3::ZERO);
    let (velocity, spin) = drive(start, Vec3::X, 13.7, 1.0);
    assert!((velocity.x - 7.0).abs() < 1e-3, "{velocity}");
    assert!((spin - velocity).length() < 1e-3, "it does not slip");
    let full = drive(start, Vec3::X, 13.7, 6.0);
    assert!((full.0.x - 15.0).abs() < 1e-3, "{}", full.0);
    let (turned, _) = drive(full, -Vec3::X, 13.7, 0.5);
    assert!((turned.x - 11.5).abs() < 0.05, "{turned}");
    // The way it no longer wants to go is braked as well.
    let (aside, _) = drive(full, Vec3::Z, 13.7, 0.5);
    assert!(
        (aside - Vec3::new(11.5, 0.0, 3.5)).length() < 0.05,
        "{aside}"
    );
}

#[test]
fn on_ice_it_spins_and_in_the_air_it_is_not_steered() {
    let start = (Vec3::ZERO, Vec3::ZERO);
    let (velocity, spin) = drive(start, Vec3::X, 3.0, 1.0);
    assert!((velocity.x - 3.0).abs() < 1e-3, "{velocity}");
    assert!(spin.x > 10.0, "{spin}");
    let (velocity, spin) = drive(start, Vec3::X, 0.0, 1.0);
    assert_eq!(velocity, Vec3::ZERO);
    assert_eq!(spin.x, 15.0);
}

#[test]
fn a_push_leaves_five_sevenths_of_its_speed_once_it_rolls() {
    let (mut velocity, mut spin) = (Vec3::X * 7.0, Vec3::ZERO);
    for _ in 0..60 {
        (velocity, spin) = gripped(velocity, spin, 13.7 * DT);
    }
    assert!((velocity.x - 5.0).abs() < 1e-3, "{velocity}");
    assert!((spin - velocity).length() < 1e-3, "{spin}");
}

#[test]
fn a_blow_is_shared_by_the_masses_and_what_holds_takes_none() {
    let (own, their) = shared(10.0, Vec3::X, 100.0, 100.0, 0.3);
    assert!((own.x + 6.5).abs() < 1e-3, "{own}");
    assert!((their.x - 6.5).abs() < 1e-3, "{their}");
    let (own, their) = shared(10.0, Vec3::X, 100.0, f32::INFINITY, 0.3);
    assert!((own.x + 13.0).abs() < 1e-3, "{own}");
    assert_eq!(their, Vec3::ZERO);
    assert_eq!(shared(-1.0, Vec3::X, 100.0, 100.0, 0.3).0, -Vec3::ZERO);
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
    let (at, velocity, spin) = roll(
        &world,
        (Surface::DEFAULT, &table),
        30.0,
        Vec3::ZERO,
        (Vec3::X * 15.0, Vec3::X * 15.0),
        1.5,
        0.2,
    );
    assert!((at.x - 1.5).abs() < 1e-3, "{at}");
    assert!((velocity.x + 4.5).abs() < 1e-3, "{velocity}");
    assert_eq!(spin, Vec3::X * 15.0, "it still turns the way it came");
    // A springier material gives more back.
    let springy = SurfaceTable::new(vec![Surface {
        friction: 0.5,
        bounce: 1.0,
        density: 1000.0,
    }]);
    world
        .set_static(
            TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap(),
            vec![PhysMaterialId(1); 2],
        )
        .unwrap();
    let (_, bounced, _) = roll(
        &world,
        (Surface::DEFAULT, &springy),
        30.0,
        Vec3::ZERO,
        (Vec3::X * 15.0, Vec3::X * 15.0),
        1.5,
        0.2,
    );
    let back = -bounced.x / 15.0;
    assert!((back - Surface::DEFAULT.bounce).abs() < 1e-3, "{bounced}");
    // So does a springier ball (T09-428).
    let rubber = Surface {
        friction: 0.5,
        bounce: 0.75,
        density: 1000.0,
    };
    let (_, bounced, _) = roll(
        &world,
        (rubber, &springy),
        30.0,
        Vec3::ZERO,
        (Vec3::X * 15.0, Vec3::X * 15.0),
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
    let (_, velocity, spin) = roll(
        &world,
        (Surface::DEFAULT, &table),
        30.0,
        Vec3::new(0.0, 0.5, 0.0),
        (Vec3::ZERO, Vec3::ZERO),
        0.5,
        0.1,
    );
    // A rolling sphere takes 5/7 of the slope's pull; the floor (1 in 2) pulls 12 m/s2.
    assert!((velocity.x + 1.2 * 5.0 / 7.0).abs() < 1e-3, "{velocity}");
    assert!((spin - velocity).length() < 1e-3, "{spin}");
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
    // The one round hull of its body is what `INERTIA` speaks of.
    let hulls = crate::hull::primitives_from_model(&read(&model).unwrap(), &read);
    assert_eq!(hulls[0].kind, 0, "a sphere");
    // The original has a rule that a push first stops the ball; no file switches it on, so it is not here.
    let params = ss2_format_ep::EntityParams::from_bytes(&read(params).unwrap()).unwrap();
    let stops = params
        .root
        .members
        .iter()
        .find(|m| m.name == "rbpp_bDiscardVelocityUponImpulse");
    println!("{stops:?}");
    assert!(mass >= 1.0);
}
