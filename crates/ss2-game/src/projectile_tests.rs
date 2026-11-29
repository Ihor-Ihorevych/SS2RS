//! Unit tests for [`crate::projectile`] (roadmap T09-013): a rocket's flight time to a wall, a
//! grenade bouncing instead of exploding on first touch, the area-damage fall-off numbers of
//! `docs/re/weapon-runtime-behaviour.md`'s own rocket test vector, and a determinism replay. No
//! game data needed here — `projectile_data_tests.rs` covers the data-gated loader.

use super::*;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

/// Gravity matching the engine's own default level gravity (`ss2_world::scene::LevelScene`'s
/// `(0, -30, 0)`).
const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);
const DT: f32 = 1.0 / 60.0;

/// A flat wall in the XY plane at `z`, spanning +-100 in both X and Y (big enough that a straight
/// shot never misses it sideways).
fn wall_at_z(z: f32) -> QueryWorld {
    let v = [
        Vec3::new(-100.0, -100.0, z),
        Vec3::new(100.0, -100.0, z),
        Vec3::new(100.0, 100.0, z),
        Vec3::new(-100.0, 100.0, z),
    ];
    let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
    let count = mesh.triangle_count();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
    w
}

/// A flat floor at y = 0, spanning +-100 in X and Z (the same shape `ss2_physics::query`'s own
/// tests use, with a normal of `Vec3::Y`).
fn floor_world() -> QueryWorld {
    let v = [
        Vec3::new(-100.0, 0.0, -100.0),
        Vec3::new(100.0, 0.0, -100.0),
        Vec3::new(100.0, 0.0, 100.0),
        Vec3::new(-100.0, 0.0, 100.0),
    ];
    let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
    let count = mesh.triangle_count();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
    w
}

/// A rocket-like class: straight flight (no gravity, no homing), explodes on first touch.
/// Numbers from `docs/re/weapon-runtime-behaviour.md` section 9 test vector 4 (the single-player
/// rocket launcher).
fn rocket_class(speed: f32) -> ProjectileClass {
    ProjectileClass {
        falls_under_gravity: false,
        homing: false,
        add_shooter_velocity: false,
        flying_speed: speed,
        life_time: 10.0,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        direct_damage: Pair::flat(50.0),
        area_damage: Pair::flat(80.0),
        damage_hotspot: Pair::flat(4.0),
        damage_falloff: Pair::flat(10.0),
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 1.0,
    }
}

/// A grenade-like class: falls under gravity, does **not** explode on first touch (it bounces
/// instead, `docs/re/projectile-classes.md` section 5.1's `CollisionCheck`: `bp_bExplodesOnFirstTouch`
/// 0).
fn grenade_class(life_time: f32) -> ProjectileClass {
    ProjectileClass {
        falls_under_gravity: true,
        homing: false,
        add_shooter_velocity: false,
        flying_speed: 0.0,
        life_time,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: false,
        direct_damage: Pair::flat(35.0),
        area_damage: Pair::flat(100.0),
        damage_hotspot: Pair::flat(4.0),
        damage_falloff: Pair::flat(8.0),
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 1.0,
    }
}

fn basic_spawn(class: ProjectileClass, position: Vec3, direction: Vec3) -> ProjectileSpawn {
    ProjectileSpawn {
        class,
        position,
        direction,
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(0),
        damage_multiplier: 1.0,
        homing_target: None,
        bounce_factor: 0.0,
        max_bounces: 0,
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Rocket flight time to a wall.
// ---------------------------------------------------------------------------------------------

#[test]
fn a_rocket_flies_straight_and_explodes_at_the_wall_at_the_right_time() {
    let speed = 60.0; // docs/re/projectile-launch.md section 5: the single-player rocket's speed.
    let wall_distance = 50.0;
    let mut world = ProjectileWorld::new();
    world.spawn(basic_spawn(
        rocket_class(speed),
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, -1.0),
    ));
    let qw = wall_at_z(-wall_distance);

    let mut age = 0.0f32;
    let mut explosions = Vec::new();
    for _ in 0..600 {
        age += DT;
        let e = world.step(DT, &qw, Vec3::ZERO, &[]);
        if !e.is_empty() {
            explosions = e;
            break;
        }
    }
    assert_eq!(explosions.len(), 1, "exactly one explosion");
    let expected = (wall_distance - PROBE_RADIUS) / speed;
    assert!(
        (age - expected).abs() < 2.0 * DT,
        "age {age}, expected {expected}"
    );
    let hit = &explosions[0];
    assert_eq!(hit.direct_hit, None, "the wall is not a known target");
    assert!((hit.direct_damage - 50.0).abs() < 1e-4);
    assert!((hit.area_damage - 80.0).abs() < 1e-4);
    assert_eq!(hit.damage_type, DamageType::Impact);
    assert!(world.is_empty(), "the exploded projectile is gone");
}

#[test]
fn with_no_wall_the_rocket_flies_until_its_life_time() {
    let class = ProjectileClass {
        life_time: 1.0,
        ..rocket_class(60.0)
    };
    let mut world = ProjectileWorld::new();
    let id = world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0)));
    let empty = QueryWorld::new();
    let mut explosions = Vec::new();
    for _ in 0..90 {
        let e = world.step(DT, &empty, Vec3::ZERO, &[]);
        if !e.is_empty() {
            explosions = e;
            break;
        }
    }
    assert_eq!(explosions.len(), 1);
    assert_eq!(explosions[0].direct_hit, None, "expiry, not a touch");
    assert!(!world.is_alive(id));
}

// ---------------------------------------------------------------------------------------------
// 2. Grenade bounces instead of exploding on first touch.
// ---------------------------------------------------------------------------------------------

#[test]
fn a_grenade_bounces_on_the_floor_and_eventually_explodes_at_its_life_time() {
    let life_time = 3.0;
    let class = grenade_class(life_time);
    let mut world = ProjectileWorld::new();
    let spawn = ProjectileSpawn {
        launch_velocity: Some(0.0), // dropped, not thrown: gravity alone builds up speed.
        max_bounces: u32::MAX, // this test is about bouncing, not about running out of bounces.
        bounce_factor: 0.5,
        ..basic_spawn(class, Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0))
    };
    let id = world.spawn(spawn);
    let qw = floor_world();

    let mut prev_vy = 0.0f32;
    let mut upward_flips = 0;
    let mut min_y = f32::MAX;
    let mut explosions = Vec::new();
    for _ in 0..(((life_time + 1.0) / DT) as u32) {
        let e = world.step(DT, &qw, GRAVITY, &[]);
        if let Some(y) = world.position(id).map(|p| p.y) {
            min_y = min_y.min(y);
        }
        if let Some(vy) = world.velocity(id).map(|v| v.y) {
            if prev_vy < 0.0 && vy > 0.0 {
                upward_flips += 1;
            }
            prev_vy = vy;
        }
        if !e.is_empty() {
            explosions = e;
            break;
        }
    }
    assert!(
        upward_flips >= 2,
        "expected at least two bounces, saw {upward_flips}"
    );
    assert!(
        min_y > -1.0,
        "the floor stopped it rather than letting it tunnel through: min y {min_y}"
    );
    assert_eq!(explosions.len(), 1, "it still explodes eventually");
    assert_eq!(
        explosions[0].direct_hit, None,
        "this run never exhausts its bounces, so the explosion is the life-time expiry"
    );
    assert!(!world.is_alive(id));
}

#[test]
fn a_projectile_that_explodes_on_first_touch_never_bounces() {
    let class = ProjectileClass {
        explodes_on_first_touch: true,
        ..grenade_class(5.0)
    };
    let mut world = ProjectileWorld::new();
    let spawn = ProjectileSpawn {
        launch_velocity: Some(0.0),
        max_bounces: u32::MAX,
        bounce_factor: 0.5,
        ..basic_spawn(class, Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0))
    };
    world.spawn(spawn);
    let qw = floor_world();
    let mut explosions = Vec::new();
    for _ in 0..120 {
        let e = world.step(DT, &qw, GRAVITY, &[]);
        if !e.is_empty() {
            explosions = e;
            break;
        }
    }
    assert_eq!(explosions.len(), 1, "explodes at the very first touch");
    assert!(world.is_empty());
}

// ---------------------------------------------------------------------------------------------
// 3. Area-damage fall-off, the rocket's own numbers.
// ---------------------------------------------------------------------------------------------

/// A toy [`DamageTarget`] for the explosion tests: a fixed position and identity, recording the
/// last hit it received.
struct TestTarget {
    id: TargetId,
    collider: ColliderId,
    pos: Vec3,
    received: Option<(f32, DamageType)>,
}

impl TestTarget {
    fn new(id: u64, pos: Vec3) -> Self {
        Self {
            id: TargetId(id),
            collider: ColliderId(id),
            pos,
            received: None,
        }
    }
}

impl DamageTarget for TestTarget {
    fn target_id(&self) -> TargetId {
        self.id
    }
    fn collider_id(&self) -> ColliderId {
        self.collider
    }
    fn position(&self) -> Vec3 {
        self.pos
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        self.received = Some((hit.amount, hit.damage_type));
        false
    }
}

#[test]
fn area_damage_at_matches_the_hand_computed_linear_falloff() {
    // docs/re/weapon-runtime-behaviour.md section 9 test vector 4: rocket hot spot 4.0, fall-off
    // 10.0, area damage 80 at the blast centre (power 0). Hand-computed expectations, not derived
    // from `area_damage_at` itself.
    assert_eq!(area_damage_at(0.0, 4.0, 10.0, 80.0), 80.0);
    assert_eq!(area_damage_at(4.0, 4.0, 10.0, 80.0), 80.0, "hot-spot edge");
    assert!((area_damage_at(7.0, 4.0, 10.0, 80.0) - 56.0).abs() < 1e-4);
    assert!((area_damage_at(9.0, 4.0, 10.0, 80.0) - 40.0).abs() < 1e-4);
    assert_eq!(area_damage_at(14.0, 4.0, 10.0, 80.0), 0.0, "fall-off edge");
    assert_eq!(area_damage_at(20.0, 4.0, 10.0, 80.0), 0.0, "well beyond");
    assert_eq!(
        area_damage_at(-1.0, 4.0, 10.0, 80.0),
        0.0,
        "bad input, not a panic"
    );
}

#[test]
fn an_explosion_applies_direct_and_falling_off_area_damage_by_distance() {
    let explosion = Explosion {
        position: Vec3::ZERO,
        owner: TargetId(1), // the shooter: none of the targets below.
        direct_hit: Some(DirectHit {
            target: TargetId(2),
        }),
        direct_damage: 50.0,
        area_damage: 80.0,
        damage_hotspot: 4.0,
        damage_falloff: 10.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
    };
    let mut at_centre = TestTarget::new(2, Vec3::ZERO); // the direct hit, also inside the hot spot.
    let mut at_hotspot_edge = TestTarget::new(3, Vec3::new(4.0, 0.0, 0.0));
    let mut mid_falloff = TestTarget::new(4, Vec3::new(7.0, 0.0, 0.0));
    let mut further_out = TestTarget::new(5, Vec3::new(9.0, 0.0, 0.0));
    let mut at_falloff_edge = TestTarget::new(6, Vec3::new(14.0, 0.0, 0.0));
    let mut well_beyond = TestTarget::new(7, Vec3::new(20.0, 0.0, 0.0));
    let mut targets: Vec<&mut dyn DamageTarget> = vec![
        &mut at_centre,
        &mut at_hotspot_edge,
        &mut mid_falloff,
        &mut further_out,
        &mut at_falloff_edge,
        &mut well_beyond,
    ];
    apply_explosion(&explosion, &mut targets);

    assert_eq!(
        at_centre.received,
        Some((130.0, DamageType::Impact)),
        "direct + area"
    );
    assert_eq!(at_hotspot_edge.received, Some((80.0, DamageType::Impact)));
    let (mid_amount, _) = mid_falloff.received.expect("in the fall-off band");
    assert!((mid_amount - 56.0).abs() < 1e-4, "{mid_amount}");
    let (further_amount, _) = further_out.received.expect("still in the fall-off band");
    assert!((further_amount - 40.0).abs() < 1e-4, "{further_amount}");
    assert_eq!(
        at_falloff_edge.received, None,
        "exactly at the edge: none left"
    );
    assert_eq!(well_beyond.received, None);
}

#[test]
fn the_owner_s_own_multipliers_apply_only_to_the_owner() {
    let explosion = Explosion {
        position: Vec3::ZERO,
        owner: TargetId(1),
        direct_hit: Some(DirectHit {
            target: TargetId(1),
        }), // the owner hit itself (self-damage).
        direct_damage: 100.0,
        area_damage: 100.0,
        damage_hotspot: 10.0,
        damage_falloff: 0.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 0.2,
        direct_damage_owner_multiplier: 0.1,
    };
    let mut owner = TestTarget::new(1, Vec3::ZERO);
    let mut bystander = TestTarget::new(2, Vec3::ZERO);
    let mut targets: Vec<&mut dyn DamageTarget> = vec![&mut owner, &mut bystander];
    apply_explosion(&explosion, &mut targets);
    // Owner: direct (100 * 0.1) + area (100 * 0.2) = 10 + 20 = 30.
    assert_eq!(owner.received, Some((30.0, DamageType::Impact)));
    // Bystander, same position, no owner scaling and no direct hit: area damage alone, 100.
    assert_eq!(bystander.received, Some((100.0, DamageType::Impact)));
}

// ---------------------------------------------------------------------------------------------
// 4. Determinism: the same spawn events give identical flights.
// ---------------------------------------------------------------------------------------------

#[test]
fn the_same_spawn_events_against_the_same_world_give_identical_flights() {
    let qw = {
        // A floor and a wall in one world, so both the grenade and the rocket have something to
        // meet.
        let v = [
            Vec3::new(-100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, 100.0),
            Vec3::new(-100.0, 0.0, 100.0),
            Vec3::new(-100.0, -100.0, -30.0),
            Vec3::new(100.0, -100.0, -30.0),
            Vec3::new(100.0, 100.0, -30.0),
            Vec3::new(-100.0, 100.0, -30.0),
        ];
        let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2, 4, 6, 5, 4, 7, 6]).unwrap();
        let count = mesh.triangle_count();
        let mut w = QueryWorld::new();
        w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
        w
    };

    let homing_marker = TestTarget::new(100, Vec3::new(5.0, 10.0, -20.0));
    let targets: [&dyn DamageTarget; 1] = [&homing_marker];

    let spawns = [
        basic_spawn(
            rocket_class(60.0),
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
        ),
        ProjectileSpawn {
            launch_velocity: Some(0.0),
            max_bounces: 5,
            bounce_factor: 0.6,
            ..basic_spawn(
                grenade_class(4.0),
                Vec3::new(10.0, 5.0, 0.0),
                Vec3::new(0.0, -1.0, 0.0),
            )
        },
        ProjectileSpawn {
            homing_target: Some(TargetId(100)),
            ..basic_spawn(
                ProjectileClass {
                    homing: true,
                    seeking_angular_velocity_deg: 90.0,
                    min_power_seeking_ratio: 1.0,
                    stop_seeking_distance: 1.0,
                    ..rocket_class(40.0)
                },
                Vec3::new(-20.0, 10.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
            )
        },
    ];

    let run = || {
        let mut world = ProjectileWorld::new();
        let ids: Vec<ProjectileId> = spawns.iter().map(|s| world.spawn(*s)).collect();
        let mut trace: Vec<(Vec<Option<Vec3>>, Vec<Explosion>)> = Vec::new();
        for _ in 0..300 {
            let explosions = world.step(DT, &qw, GRAVITY, &targets);
            let positions = ids.iter().map(|id| world.position(*id)).collect();
            trace.push((positions, explosions));
        }
        trace
    };

    let a = run();
    let b = run();
    assert_eq!(a.len(), b.len());
    for (step, (ta, tb)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(ta.0, tb.0, "positions differ at step {step}");
        assert_eq!(ta.1, tb.1, "explosions differ at step {step}");
    }
    // Sanity: something actually happened (the scenario is not vacuous).
    assert!(
        a.iter().any(|(_, explosions)| !explosions.is_empty()),
        "at least one projectile should have exploded somewhere in 5 seconds"
    );
}

#[test]
fn homing_turns_the_velocity_towards_the_target_within_the_turn_rate() {
    let class = ProjectileClass {
        homing: true,
        seeking_angular_velocity_deg: 90.0,
        min_power_seeking_ratio: 1.0,
        stop_seeking_distance: 0.0,
        ..rocket_class(10.0)
    };
    let target = TestTarget::new(1, Vec3::new(0.0, 0.0, -10.0));
    let targets: [&dyn DamageTarget; 1] = [&target];
    let mut world = ProjectileWorld::new();
    let spawn = ProjectileSpawn {
        homing_target: Some(TargetId(1)),
        ..basic_spawn(
            class,
            Vec3::new(10.0, 0.0, -10.0),
            Vec3::new(0.0, 0.0, -1.0),
        )
    };
    let id = world.spawn(spawn);
    let empty = QueryWorld::new();
    let before = world.velocity(id).unwrap();
    world.step(DT, &empty, Vec3::ZERO, &targets);
    let after = world.velocity(id).unwrap();
    // Speed is preserved; direction turns towards the target (less aligned with the original
    // forward axis, more aligned with the direction to the target).
    assert!(
        (before.length() - after.length()).abs() < 1e-3,
        "speed kept"
    );
    let to_target = (Vec3::new(0.0, 0.0, -10.0) - Vec3::new(10.0, 0.0, -10.0)).normalize();
    assert!(
        after.normalize().dot(to_target) > before.normalize().dot(to_target),
        "turned towards the target"
    );
}

// ---------------------------------------------------------------------------------------------
// Small pure-function checks.
// ---------------------------------------------------------------------------------------------

#[test]
fn pair_lerp_interpolates_and_clamps_the_power() {
    let p = Pair {
        at_zero: 10.0,
        at_one: 20.0,
    };
    assert_eq!(p.lerp(0.0), 10.0);
    assert_eq!(p.lerp(1.0), 20.0);
    assert_eq!(p.lerp(0.5), 15.0);
    assert_eq!(p.lerp(-1.0), 10.0, "clamped");
    assert_eq!(p.lerp(2.0), 20.0, "clamped");
    assert_eq!(Pair::flat(7.0).lerp(0.3), 7.0);
}

#[test]
fn damage_type_from_raw_matches_the_binary_s_table() {
    assert_eq!(DamageType::from_raw(-1), DamageType::Unset);
    assert_eq!(DamageType::from_raw(8), DamageType::Impact);
    assert_eq!(DamageType::from_raw(14), DamageType::Heat);
    assert_eq!(DamageType::from_raw(18), DamageType::Plasma);
    assert_eq!(DamageType::from_raw(25), DamageType::Abyss);
    assert_eq!(
        DamageType::from_raw(0),
        DamageType::Other(0),
        "not in the table"
    );
    assert_eq!(
        DamageType::from_raw(10),
        DamageType::Other(10),
        "not in the table"
    );
}
