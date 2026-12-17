use super::*;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const DT: f32 = 1.0 / 60.0;

fn floor() -> QueryWorld {
    let mesh = TriMesh::new(
        &[
            Vec3::new(-100.0, 0.0, -100.0),
            Vec3::new(-100.0, 0.0, 100.0),
            Vec3::new(100.0, 0.0, 100.0),
            Vec3::new(100.0, 0.0, -100.0),
        ],
        &[0, 1, 2, 0, 2, 3],
    )
    .unwrap();
    let count = mesh.triangle_count();
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, vec![PhysMaterialId(0); count])
        .unwrap();
    world
}

fn run(fall: &mut CorpseFall, mut at: Vec3, seconds: f32) -> (Vec3, bool) {
    let world = floor();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: 30.0,
        platforms: false,
    };
    let mut rests = false;
    for _ in 0..(seconds / DT) as u32 {
        (at, rests) = fall.step(&env, at, DT);
        if rests {
            break;
        }
    }
    (at, rests)
}

#[test]
fn a_body_killed_in_the_air_comes_down_to_the_floor() {
    let mut fall = CorpseFall::new(Vec3::ZERO, Hull::STAND_IN);
    let (at, rests) = run(&mut fall, Vec3::new(0.0, 4.0, 0.0), 4.0);
    assert!(rests, "it came to rest");
    assert!(at.y.abs() < 0.05, "on the floor, at {at}");
}

#[test]
fn it_keeps_the_momentum_of_its_leap() {
    let mut fall = CorpseFall::new(Vec3::new(8.0, 4.0, 0.0), Hull::STAND_IN);
    let (at, _) = run(&mut fall, Vec3::new(0.0, 2.0, 0.0), 4.0);
    assert!(at.x > 2.0, "carried on, at {at}");
    assert!(at.y.abs() < 0.05, "on the floor, at {at}");
}

#[test]
fn a_thrown_body_slides_and_stops() {
    let mut fall = CorpseFall::new(Vec3::new(12.0, 0.0, 0.0), Hull::STAND_IN);
    let (at, rests) = run(&mut fall, Vec3::ZERO, 4.0);
    assert!(rests);
    assert!(at.x > 1.5 && at.x < 5.0, "slid a few metres, to {at}");
}

#[test]
fn a_body_with_no_speed_stays_where_it_died() {
    let mut fall = CorpseFall::new(Vec3::ZERO, Hull::STAND_IN);
    let (at, rests) = run(&mut fall, Vec3::new(3.0, 0.0, 3.0), 1.0);
    assert!(rests);
    assert!((at - Vec3::new(3.0, 0.0, 3.0)).length() < 0.05);
}

#[test]
fn the_running_speed_is_kept_and_a_shove_is_not_speed() {
    let mut motion = DeathMotion::default();
    motion.tick(Vec3::ZERO, DT);
    motion.tick(Vec3::X * 9.0 * DT, DT);
    assert!((motion.launch().x - 9.0).abs() < 0.01);
    motion.shoved(Vec3::Z * 0.3);
    motion.tick(Vec3::X * 18.0 * DT + Vec3::Z * 0.3, DT);
    assert!(motion.launch().z.abs() < 0.01);
}
