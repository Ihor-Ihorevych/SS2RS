use super::*;
use crate::play::PLAYER_TARGET;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const DT: f32 = 1.0 / 60.0;

pub(in crate::entities) fn floor() -> QueryWorld {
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
        doors: &[],
        owned: &[],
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
        impulse: None,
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
fn every_pellet_of_the_volley_that_kills_pushes_the_body() {
    let mut motion = DeathMotion::default();
    for _ in 0..4 {
        motion.hit(&hit(12.0, DamageType::Slug, Vec3::X));
    }
    // 4 x 250 over 100 kg, tilted up by half.
    let speed = motion.launch(Some(100.0));
    assert!((speed.length() - 10.0).abs() < 0.01, "{speed}");
    assert!((speed.y / speed.x - 0.5).abs() < 0.01, "{speed}");
    let heavy = motion.launch(Some(1000.0));
    assert!((heavy.length() - 1.0).abs() < 0.01, "{heavy}");
}

#[test]
fn a_fall_and_a_flame_do_not_push() {
    for kind in [DamageType::Falling, DamageType::Heat, DamageType::Cutting] {
        let mut motion = DeathMotion::default();
        motion.hit(&hit(24.0, kind, Vec3::X));
        assert_eq!(motion.launch(Some(100.0)), Vec3::ZERO, "{kind:?}");
    }
    let mut motion = DeathMotion::default();
    motion.hit(&hit(24.0, DamageType::Kicking, Vec3::X));
    assert!(motion.launch(Some(100.0)).x > 1.0);
}

/// Eight pellets into a man of 100 kg: off his feet and a good way back.
#[test]
fn a_shotgun_throws_a_body_far() {
    let mut motion = DeathMotion::default();
    for _ in 0..8 {
        motion.hit(&hit(12.0, DamageType::Slug, Vec3::X));
    }
    let mut fall = CorpseFall::new(motion.launch(Some(100.0)), Hull::STAND_IN);
    let (at, rests) = run(&mut fall, Vec3::ZERO, 5.0);
    assert!(rests);
    assert!(at.x > 9.0 && at.x < 18.0, "thrown to {at}");
}

#[test]
fn an_old_burst_is_forgotten() {
    let mut motion = DeathMotion::default();
    motion.hit(&hit(100.0, DamageType::Bullet, Vec3::X));
    motion.tick(Vec3::ZERO, 0.3);
    motion.hit(&hit(1.0, DamageType::Bullet, Vec3::Z));
    let speed = motion.launch(Some(100.0));
    assert!(
        speed.x.abs() < 0.01 && (speed.length() - 2.5).abs() < 0.01,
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
        moved += motion.shove_step(0.01, None, false).x;
    }
    assert!(moved > 0.3 && moved < 1.2, "carried {moved}");
    assert_eq!(motion.shove_step(0.01, None, false), Vec3::ZERO);
}

#[test]
fn a_heavy_body_barely_moves_and_the_speed_is_capped() {
    let mut light = DeathMotion::default();
    light.push(Vec3::new(1e6, 0.0, 0.0), Some(100.0));
    let mut heavy = DeathMotion::default();
    heavy.push(Vec3::new(300.0, 0.0, 0.0), Some(5000.0));
    assert!(light.shove_step(0.01, None, false).length() <= 0.0401);
    assert!(heavy.shove_step(0.01, None, false).length() < 0.001);
}

#[test]
fn a_kick_is_braked_by_the_body_and_the_corpse_keeps_it() {
    let carried = |brake| {
        let mut motion = DeathMotion::default();
        motion.kick(Vec3::X * 10.0);
        (0..200)
            .map(|_| motion.shove_step(0.01, Some(brake), false).x)
            .sum::<f32>()
    };
    // v^2 / 2a.
    assert!((carried(50.0) - 1.0).abs() < 0.01, "{}", carried(50.0));
    assert!((carried(25.0) - 2.0).abs() < 0.01, "{}", carried(25.0));
    // A fatal hit: the body starts with the kick and the record's impulse over its mass.
    let mut motion = DeathMotion::default();
    motion.kick(Vec3::X * 10.0);
    motion.hit(&crate::projectile::DamageHit {
        impulse: Some(Vec3::X * 1000.0),
        amount: 20.0,
        damage_type: crate::projectile::DamageType::Punch,
        dealer: crate::projectile::TargetId(1),
        direction: Vec3::X,
        point: Vec3::ZERO,
    });
    assert!((motion.launch(Some(100.0)).x - 20.0).abs() < 0.01);
}

/// A body of 0.8 by 2 by 0.4 metres that goes limp half a second into its fall, already on its back.
fn limp_body(turn: Quat, height: f32) -> LimpBody {
    let half = Vec3::new(0.4, 1.0, 0.2);
    let centre = Vec3::Y;
    let shift = Vec3::Y * height - turn * centre;
    LimpBody::of_falls(vec![LimpFall::held(
        "Fall",
        0.5,
        (half, centre),
        (shift, turn),
    )])
}

/// Let `body` fall with `velocity` from the ground: where the box ends, how it is turned, how long it took and
/// the fastest it turned.
fn go_limp(body: &LimpBody, velocity: Vec3) -> (Vec3, Quat, f32, f32) {
    let world = floor();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: 30.0,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let way = body.fall("Fall").unwrap();
    let mut fall = CorpseFall::new(velocity, Hull::STAND_IN);
    let mut placed = Placed {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        stretch: 1.0,
    };
    let (mut seconds, mut spin) = (0.0, 0.0_f32);
    for _ in 0..600 {
        seconds += DT;
        let rests = match fall.step_limp(&env, body, way, &placed, DT) {
            Some((now, _, rests)) => {
                placed = now;
                spin = spin.max(fall.limp.as_ref().unwrap().spin.length());
                rests
            }
            None => {
                let (at, _) = fall.step(&env, placed.position, DT);
                placed.position = at;
                false
            }
        };
        if rests {
            break;
        }
    }
    let (middle, turn) = placed.body(way, way.moved_at(9.0));
    (middle, turn, seconds, spin)
}

#[test]
fn a_limp_body_comes_to_lie_on_the_floor() {
    let lying = Quat::from_rotation_x(-1.3);
    let (middle, turn, seconds, _) = go_limp(&limp_body(lying, 0.6), Vec3::ZERO);
    assert!(seconds < 3.0, "it lies still after {seconds} s");
    assert!(
        (middle.y - 0.2).abs() < 0.05,
        "flat on its back, at {middle}"
    );
    assert!((turn * Vec3::Y).y.abs() < 0.1, "not standing");
}

#[test]
fn a_thrown_limp_body_rolls_and_stops() {
    let lying = Quat::from_rotation_x(-1.3);
    let (middle, turn, seconds, spin) = go_limp(&limp_body(lying, 0.6), Vec3::new(6.0, 7.0, 6.0));
    assert!(middle.x > 2.0 && middle.z > 2.0, "thrown to {middle}");
    assert!(spin > 2.0, "it turns over, {spin}");
    assert!(seconds < LONGEST, "and lies still");
    let low = boxes::depth(&boxes::corners(Vec3::new(0.4, 1.0, 0.2)), turn);
    assert!(
        (middle.y - low).abs() < 0.05,
        "on the floor: {middle}, {low}"
    );
}

#[test]
fn a_body_that_goes_limp_in_the_floor_comes_out_of_it() {
    let lying = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let (middle, ..) = go_limp(&limp_body(lying, -0.3), Vec3::ZERO);
    assert!((middle.y - 0.2).abs() < 0.05, "at {middle}");
}

#[test]
fn a_model_stands_where_its_limp_body_puts_it() {
    let body = limp_body(Quat::from_rotation_z(0.7), 0.5);
    let way = body.fall("Fall").unwrap();
    let moved = way.moved_at(1.0);
    let placed = Placed {
        position: Vec3::new(3.0, 1.0, -2.0),
        rotation: Quat::from_rotation_y(0.4),
        stretch: 1.5,
    };
    let (middle, turn) = placed.body(way, moved);
    let back = Placed::holding(way, moved, middle, turn, 1.5);
    assert!(back.position.abs_diff_eq(placed.position, 1e-4));
    assert!(back.rotation.dot(placed.rotation).abs() > 0.9999);
}

// T07-095: a body in a fluid loses the fluid's share of its speed and its spin.
#[test]
fn a_fluid_takes_speed_from_a_falling_body_stiff_or_limp() {
    let mut stiff = CorpseFall::new(Vec3::new(8.0, 0.0, 0.0), Hull::STAND_IN);
    stiff.soak(0.5);
    assert_eq!(stiff.velocity, Vec3::new(4.0, 0.0, 0.0));

    let mut limp = CorpseFall::new(Vec3::ZERO, Hull::STAND_IN);
    limp.limp = Some(Tumbler {
        velocity: Vec3::new(0.0, -8.0, 0.0),
        spin: Vec3::X,
        ..Tumbler::default()
    });
    limp.soak(0.5);
    let body = limp.limp.as_ref().unwrap();
    assert_eq!(body.velocity, Vec3::new(0.0, -4.0, 0.0));
    assert_eq!(body.spin, Vec3::X * 0.5);
}

// T09-783: a dead player's body stands until the clip's event, then lies down as a limp one does.
#[test]
fn a_dead_player_s_body_goes_limp_at_the_clip_s_event() {
    let world = floor();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: 30.0,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let body = limp_body(Quat::from_rotation_x(-1.3), 0.6);
    let way = body.fall("Fall").map(|way| (&body, way));
    let mut corpse = PlayerCorpse::new(Mat4::IDENTITY, Vec3::ZERO);
    let early = corpse.step(&env, way, 1.0, DT);
    assert!(early.abs_diff_eq(Mat4::IDENTITY, 1e-3), "stands: {early}");
    let mut late = early;
    for _ in 0..600 {
        late = corpse.step(&env, way, 1.0, DT);
    }
    assert!(!late.abs_diff_eq(Mat4::IDENTITY, 0.05), "moved by the body");
}
