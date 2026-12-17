use super::*;
use crate::play::PLAYER_TARGET;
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

fn hit(amount: f32, damage_type: DamageType, direction: Vec3) -> DamageHit {
    DamageHit {
        amount,
        damage_type,
        dealer: PLAYER_TARGET,
        direction,
        point: Vec3::ZERO,
    }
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
fn the_volley_that_kills_pushes_by_the_square_root_of_its_damage() {
    let mut motion = DeathMotion::default();
    for _ in 0..4 {
        motion.hit(&hit(25.0, DamageType::Bullet, Vec3::X));
    }
    let speed = motion.launch(Some(100.0));
    assert!((speed - Vec3::X * 20.0).length() < 0.01, "{speed}");
    let heavy = motion.launch(Some(850.0));
    assert!(heavy.x > 2.0 && heavy.x < 2.5, "{heavy}");
}

#[test]
fn an_explosion_pushes_harder_and_a_fall_not_at_all() {
    let speed_of = |kind| {
        let mut motion = DeathMotion::default();
        motion.hit(&hit(24.0, kind, Vec3::X));
        motion.launch(Some(400.0)).x
    };
    assert!((speed_of(DamageType::Explosion) - 3.0).abs() < 0.01);
    assert!(speed_of(DamageType::Bullet) < 2.5);
    assert!(speed_of(DamageType::Cutting) < 1.0);
    assert_eq!(speed_of(DamageType::Falling), 0.0);
}

#[test]
fn an_old_burst_is_forgotten() {
    let mut motion = DeathMotion::default();
    motion.hit(&hit(100.0, DamageType::Bullet, Vec3::X));
    motion.tick(Vec3::ZERO, 0.3);
    motion.hit(&hit(1.0, DamageType::Bullet, Vec3::Z));
    let speed = motion.launch(Some(100.0));
    assert!(
        speed.x.abs() < 0.01 && (speed.z - 2.0).abs() < 0.01,
        "{speed}"
    );
}

#[test]
fn the_running_speed_is_kept_and_a_shove_is_not_speed() {
    let mut motion = DeathMotion::default();
    motion.tick(Vec3::ZERO, DT);
    motion.tick(Vec3::X * 9.0 * DT, DT);
    assert!((motion.launch(None).x - 9.0).abs() < 0.01);
    motion.shoved(Vec3::Z * 0.3);
    motion.tick(Vec3::X * 18.0 * DT + Vec3::Z * 0.3, DT);
    assert!(motion.launch(None).z.abs() < 0.01);
}

#[test]
fn a_hit_living_puppet_is_shoved_by_speed_that_fades() {
    let mut motion = DeathMotion::default();
    motion.push(Vec3::new(300.0, 50.0, 0.0), Some(100.0));
    // Speed is impulse over mass, along the floor only: 3 m/s.
    let mut moved = 0.0;
    for _ in 0..200 {
        moved += motion.shove_step(0.01).x;
    }
    assert!(moved > 0.3 && moved < 1.2, "carried {moved}");
    assert_eq!(motion.shove_step(0.01), Vec3::ZERO);
}

#[test]
fn a_heavy_body_barely_moves_and_the_speed_is_capped() {
    let mut light = DeathMotion::default();
    light.push(Vec3::new(1e6, 0.0, 0.0), Some(100.0));
    let mut heavy = DeathMotion::default();
    heavy.push(Vec3::new(300.0, 0.0, 0.0), Some(5000.0));
    assert!(light.shove_step(0.01).length() <= 0.0401);
    assert!(heavy.shove_step(0.01).length() < 0.001);
}
