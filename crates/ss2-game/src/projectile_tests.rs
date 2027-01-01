//! Unit tests for [`crate::projectile`] (roadmap T09-013): a rocket's flight time to a wall, a
//! grenade bouncing instead of exploding on first touch, the area-damage fall-off numbers of
//! `docs/re/weapon-runtime-behaviour.md`'s own rocket test vector, and a determinism replay. No
//! game data needed here — `projectile_data_tests.rs` covers the data-gated loader.

use super::*;
use ss2_core::math::Mat4;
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
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: crate::free_body::Surface::DEFAULT,
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed: speed,
        life_time: 10.0,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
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
        seek: crate::projectile::SeekParams::default(),
    }
}

/// A grenade-like class: falls under gravity, does **not** explode on first touch (it bounces
/// instead, `docs/re/projectile-classes.md` section 5.1's `CollisionCheck`: `bp_bExplodesOnFirstTouch`
/// 0).
fn grenade_class(life_time: f32) -> ProjectileClass {
    ProjectileClass {
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: crate::free_body::Surface::DEFAULT,
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: true,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed: 0.0,
        life_time,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: false,
        explodes_on_puppets: true,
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
        seek: crate::projectile::SeekParams::default(),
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
        max_bounces: 0,
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Rocket flight time to a wall.
// ---------------------------------------------------------------------------------------------

/// T09-954: a shot out of a player's reach costs one look, and every other meets him where the whole search says.
#[test]
fn a_shot_out_of_reach_is_not_searched_for_a_touch() {
    let hull = crate::player_hull::PlayerHull::posed(Vec3::ZERO, false);
    let looks = std::cell::Cell::new(0);
    let (mut met, mut far) = (0, 0);
    for n in 0..4000 {
        // Ways of up to 6 m in all directions from places up to 9 m away.
        let part = |k: f32| (n as f32 * k).fract() * 2.0 - 1.0;
        let from = Vec3::new(part(0.618_034), part(0.414_214), part(0.732_051)) * 5.0;
        let way = Vec3::new(part(0.236_068), part(0.645_751), part(0.316_625)) * 3.5;
        let off = |t: f32| {
            looks.set(looks.get() + 1);
            hull.axis_distance(from + way * t) - 0.9
        };
        looks.set(0);
        let touch = first_touch(off, way.length());
        let needed = looks.get();
        let nearest = (0..=2000).map(|k| off(k as f32 / 2000.0));
        let nearest = nearest.fold(f32::MAX, f32::min);
        match touch {
            Some(t) => {
                assert!(off(t) <= 0.0);
                let before = (0..2000).map(|k| k as f32 / 2000.0).filter(|k| *k < t);
                assert!(before.into_iter().all(|k| off(k) > -1e-3), "{n}: {t}");
                met += 1;
            }
            None => assert!(nearest > -1e-3, "{n}: {nearest}"),
        }
        far += usize::from(needed == 1 && touch.is_none());
    }
    assert!(met > 50 && far > 1500, "{met} met, {far} out of reach");
}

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
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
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

/// A grenade told it hit something at its launch (muzzle behind a wall) ends where it was made on its first step,
/// inside its fuse period and without bouncing.
#[test]
fn a_projectile_told_it_hit_at_once_ends_where_it_stands() {
    let mut class = grenade_class(3.0);
    class.dont_explode_period = 1.5;
    let mut world = ProjectileWorld::new();
    let start = Vec3::new(0.0, 5.0, 0.0);
    let id = world.spawn(basic_spawn(class, start, Vec3::new(0.0, 0.0, -1.0)));
    let other = world.spawn(basic_spawn(
        class,
        start + Vec3::X,
        Vec3::new(0.0, 0.0, -1.0),
    ));
    world.hit_at_once(id);
    let e = world.step(DT, &floor_world(), GRAVITY, &[]);
    assert_eq!(e.len(), 1, "only the told one ends");
    assert!(
        (e[0].position - start).length() < 1.0e-4,
        "{:?}",
        e[0].position
    );
    assert!(!world.is_alive(id));
    assert!(world.is_alive(other));
}

#[test]
fn a_grenade_bounces_on_the_floor_and_eventually_explodes_at_its_life_time() {
    let life_time = 3.0;
    let class = grenade_class(life_time);
    let mut world = ProjectileWorld::new();
    let spawn = ProjectileSpawn {
        launch_velocity: Some(0.0), // dropped, not thrown: gravity alone builds up speed.
        max_bounces: u32::MAX, // this test is about bouncing, not about running out of bounces.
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
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        ..grenade_class(5.0)
    };
    let mut world = ProjectileWorld::new();
    let spawn = ProjectileSpawn {
        launch_velocity: Some(0.0),
        max_bounces: u32::MAX,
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
    enemy: bool,
    ally: bool,
    puppet: bool,
    forces_piercing: bool,
    resilience: Option<f32>,
}

impl TestTarget {
    fn new(id: u64, pos: Vec3) -> Self {
        Self {
            id: TargetId(id),
            collider: ColliderId(id),
            pos,
            received: None,
            enemy: true,
            ally: false,
            puppet: false,
            forces_piercing: false,
            resilience: None,
        }
    }

    fn with_resilience(mut self, resilience: f32) -> Self {
        self.resilience = Some(resilience);
        self
    }

    fn puppet(mut self) -> Self {
        self.puppet = true;
        self
    }

    fn forcing_piercing_to_explode(mut self) -> Self {
        self.forces_piercing = true;
        self
    }

    fn friendly(mut self) -> Self {
        self.enemy = false;
        self
    }

    /// A character of the player's side.
    fn ally(mut self) -> Self {
        self.enemy = false;
        self.ally = true;
        self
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
    fn is_enemy_of_player(&self) -> bool {
        self.enemy
    }
    fn is_enemy_of_evil(&self) -> bool {
        self.ally
    }
    fn is_puppet(&self) -> bool {
        self.puppet
    }
    fn forces_piercing_to_explode(&self) -> bool {
        self.forces_piercing
    }
    fn piercing_resilience(&self, _dealer: TargetId) -> Option<f32> {
        self.resilience
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        let before = self.received.map_or(0.0, |(amount, _)| amount);
        self.received = Some((before + hit.amount, hit.damage_type));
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
    assert!((area_damage_at(7.0, 4.0, 10.0, 80.0) - 40.0).abs() < 1e-4);
    assert!((area_damage_at(8.5, 4.0, 10.0, 80.0) - 20.0).abs() < 1e-4);
    assert_eq!(area_damage_at(10.0, 4.0, 10.0, 80.0), 0.0, "outer radius");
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
        push: None,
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
        shooter: 0,
    };
    let mut at_centre = TestTarget::new(2, Vec3::ZERO); // the direct hit, also inside the hot spot.
    let mut at_hotspot_edge = TestTarget::new(3, Vec3::new(4.0, 0.0, 0.0));
    let mut mid_falloff = TestTarget::new(4, Vec3::new(7.0, 0.0, 0.0));
    let mut further_out = TestTarget::new(5, Vec3::new(8.5, 0.0, 0.0));
    let mut at_falloff_edge = TestTarget::new(6, Vec3::new(10.0, 0.0, 0.0));
    let mut well_beyond = TestTarget::new(7, Vec3::new(20.0, 0.0, 0.0));
    let mut targets: Vec<&mut dyn DamageTarget> = vec![
        &mut at_centre,
        &mut at_hotspot_edge,
        &mut mid_falloff,
        &mut further_out,
        &mut at_falloff_edge,
        &mut well_beyond,
    ];
    apply_explosion(&explosion, &QueryWorld::new(), &mut targets);

    assert_eq!(
        at_centre.received,
        Some((130.0, DamageType::Explosion)),
        "what was touched takes the direct damage and the whole range damage (T09-306)"
    );
    assert_eq!(
        at_hotspot_edge.received,
        Some((80.0, DamageType::Explosion))
    );
    let (mid_amount, _) = mid_falloff.received.expect("in the fall-off band");
    assert!((mid_amount - 40.0).abs() < 1e-4, "{mid_amount}");
    let (further_amount, _) = further_out.received.expect("still in the fall-off band");
    assert!((further_amount - 20.0).abs() < 1e-4, "{further_amount}");
    assert_eq!(
        at_falloff_edge.received, None,
        "exactly at the edge: none left"
    );
    assert_eq!(well_beyond.received, None);
}

#[test]
fn splash_does_not_go_through_a_floor() {
    let explosion = Explosion {
        push: None,
        position: Vec3::new(0.0, 0.1, 0.0),
        owner: TargetId(1),
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 80.0,
        damage_hotspot: 4.0,
        damage_falloff: 10.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        shooter: 0,
    };
    let mut above = TestTarget::new(2, Vec3::new(1.0, 1.0, 0.0));
    let mut below = TestTarget::new(3, Vec3::new(1.0, -1.0, 0.0));
    let mut targets: Vec<&mut dyn DamageTarget> = vec![&mut above, &mut below];
    apply_explosion(&explosion, &floor_world(), &mut targets);
    assert_eq!(above.received, Some((80.0, DamageType::Explosion)));
    assert_eq!(below.received, None, "behind the floor");
}

#[test]
fn the_owner_s_own_multipliers_apply_only_to_the_owner() {
    let explosion = Explosion {
        push: None,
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
        shooter: 0,
    };
    let mut owner = TestTarget::new(1, Vec3::ZERO);
    let mut bystander = TestTarget::new(2, Vec3::ZERO);
    let mut targets: Vec<&mut dyn DamageTarget> = vec![&mut owner, &mut bystander];
    apply_explosion(&explosion, &QueryWorld::new(), &mut targets);
    // Owner, touched: direct (100 * 0.1) = 10 and the whole range damage (100 * 0.2) = 20.
    assert_eq!(owner.received, Some((30.0, DamageType::Explosion)));
    // Bystander, same position, no owner scaling and no direct hit: area damage alone, 100.
    assert_eq!(bystander.received, Some((100.0, DamageType::Explosion)));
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
                    shot_down: Default::default(),
                    piercing: Default::default(),
                    source: crate::combat_fx::ProjectileSource::NONE,
                    homing: true,
                    seeking_angular_velocity_deg: 90.0,
                    min_power_seeking_ratio: 1.0,
                    seek: crate::projectile::SeekParams::default(),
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
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        homing: true,
        seeking_angular_velocity_deg: 90.0,
        min_power_seeking_ratio: 1.0,
        seek: crate::projectile::SeekParams::default(),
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

// ---------------------------------------------------------------------------------------------
// Target acquisition and steering (T09-015: `AcquireSeekTarget`/`OnStep`).
// ---------------------------------------------------------------------------------------------

/// The seeker of the Klodovik gun's file (`Klodovik.ep`: cone 45 degrees, 60 metres, 75 degrees a
/// second, a search every 0.1 s, nothing but the angle weighed), flying at 25 m/s along -Z.
fn seeker_class() -> ProjectileClass {
    ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        homing: true,
        seeking_angular_velocity_deg: 75.0,
        min_power_seeking_ratio: 1.0,
        seek: SeekParams {
            frequency: 0.1,
            prediction_ratio: 0.0,
            cone_deg: 45.0,
            ang_vs_dist_ratio: 0.0,
            max_distance: 60.0,
            more_times: false,
            moved_period: 0.2,
            moved_ratio: 0.2,
        },
        ..rocket_class(25.0)
    }
}

/// The player, who owns every projectile `basic_spawn` makes.
const SHOOTER: TargetId = TargetId(0);

fn player_at(position: Vec3) -> Option<SeekPoint> {
    Some(SeekPoint {
        id: SHOOTER,
        position,
        velocity: Vec3::ZERO,
    })
}

/// Fly one seeker (owner [`SHOOTER`], the player, at the origin) along -Z for `seconds` against
/// `targets`, returning the world and the projectile's id.
fn fly_seeker(
    class: ProjectileClass,
    targets: &[&TestTarget],
    seconds: f32,
) -> (ProjectileWorld, ProjectileId) {
    let mut world = ProjectileWorld::new();
    world.set_player(player_at(Vec3::ZERO));
    let id = world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0)));
    let refs: Vec<&dyn DamageTarget> = targets.iter().map(|t| *t as &dyn DamageTarget).collect();
    let empty = QueryWorld::new();
    let steps = (seconds / DT).round() as u32;
    for _ in 0..steps {
        world.step(DT, &empty, Vec3::ZERO, &refs);
    }
    (world, id)
}

#[test]
fn a_seeker_picks_the_target_nearest_its_flight_line() {
    let ahead = TestTarget::new(1, Vec3::new(0.0, 0.0, -40.0));
    // 14 degrees off to the side, and nearer: the angle-only score prefers the one dead ahead.
    let side = TestTarget::new(2, Vec3::new(5.0, 0.0, -20.0));
    let (world, id) = fly_seeker(seeker_class(), &[&ahead, &side], 0.15);
    assert_eq!(world.homing_target(id), Some(TargetId(1)));
}

#[test]
fn with_the_distance_weighted_fully_the_nearer_target_wins() {
    let mut class = seeker_class();
    class.seek.ang_vs_dist_ratio = 1.0;
    let ahead = TestTarget::new(1, Vec3::new(0.0, 0.0, -40.0));
    let side = TestTarget::new(2, Vec3::new(5.0, 0.0, -20.0));
    let (world, id) = fly_seeker(class, &[&ahead, &side], 0.15);
    assert_eq!(world.homing_target(id), Some(TargetId(2)));
}

#[test]
fn a_target_outside_the_cone_or_the_range_is_never_picked() {
    // 60 degrees off a 45 degree cone; and straight ahead but past the 60 metres.
    let wide = TestTarget::new(1, Vec3::new(20.0, 0.0, -11.5));
    let far = TestTarget::new(2, Vec3::new(0.0, 0.0, -70.0));
    let (world, id) = fly_seeker(seeker_class(), &[&wide, &far], 0.15);
    assert_eq!(world.homing_target(id), None);
    let v = world.velocity(id).unwrap();
    assert!(
        (v - Vec3::new(0.0, 0.0, -25.0)).length() < 1e-3,
        "flew straight: {v:?}"
    );
}

#[test]
fn a_seeker_never_picks_its_owner_or_a_friendly_puppet() {
    let me = TestTarget::new(0, Vec3::new(0.0, 0.0, -20.0));
    let friend = TestTarget::new(3, Vec3::new(0.0, 0.0, -25.0)).friendly();
    let (world, id) = fly_seeker(seeker_class(), &[&me, &friend], 0.5);
    assert_eq!(world.homing_target(id), None);
}

/// The turn is limited to the class's own rate: 75 degrees a second, so about 0.1 s after the
/// first search a target 40 degrees off the flight line has pulled the heading round by roughly
/// 7.5 degrees, and the speed never changes.
#[test]
fn steering_turns_at_the_class_s_rate_and_keeps_the_speed() {
    // 40 degrees to the right of -Z, 30 metres away.
    let angle = 40.0f32.to_radians();
    let target = TestTarget::new(1, Vec3::new(30.0 * angle.sin(), 0.0, -30.0 * angle.cos()));
    let (world, id) = fly_seeker(seeker_class(), &[&target], 0.2);
    let v = world.velocity(id).unwrap();
    assert!(
        (v.length() - 25.0).abs() < 1e-3,
        "speed kept: {}",
        v.length()
    );
    let turned = v.normalize().dot(Vec3::NEG_Z).acos().to_degrees();
    assert!(
        (4.0..=11.0).contains(&turned),
        "turned {turned} degrees, expected about 7.5"
    );
}

/// Given time, the seeker lines up with the target and ends on it: the explosion is within a few
/// metres of the target, not at the end of a straight 25 m/s flight.
#[test]
fn a_seeker_closes_in_on_its_target() {
    let angle = 30.0f32.to_radians();
    let target = TestTarget::new(1, Vec3::new(30.0 * angle.sin(), 0.0, -30.0 * angle.cos()));
    let refs: [&dyn DamageTarget; 1] = [&target];
    let mut world = ProjectileWorld::new();
    world.set_player(player_at(Vec3::ZERO));
    let mut class = seeker_class();
    class.life_time = 3.0;
    world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0)));
    let empty = QueryWorld::new();
    let mut closest = f32::MAX;
    for _ in 0..200 {
        for p in world.positions() {
            closest = closest.min((p - target.pos).length());
        }
        world.step(DT, &empty, Vec3::ZERO, &refs);
    }
    assert!(closest < 3.0, "closest approach {closest}");
}

#[test]
fn a_seeker_gives_up_a_dead_target_and_without_seek_more_times_flies_straight() {
    let target = TestTarget::new(1, Vec3::new(5.0, 0.0, -30.0));
    let (mut world, id) = fly_seeker(seeker_class(), &[&target], 0.3);
    assert_eq!(world.homing_target(id), Some(TargetId(1)));
    // The target leaves the roster (died); the seeker keeps its heading from then on.
    let empty = QueryWorld::new();
    let v0 = world.velocity(id).unwrap();
    for _ in 0..30 {
        world.step(DT, &empty, Vec3::ZERO, &[]);
    }
    assert_eq!(world.velocity(id).unwrap(), v0);
}

#[test]
fn a_seeker_with_seek_more_times_picks_a_new_target_after_losing_one() {
    let mut class = seeker_class();
    class.seek.more_times = true;
    let first = TestTarget::new(1, Vec3::new(0.0, 0.0, -30.0));
    let (mut world, id) = fly_seeker(class, &[&first], 0.2);
    assert_eq!(world.homing_target(id), Some(TargetId(1)));
    let second = TestTarget::new(2, Vec3::new(0.0, 0.0, -45.0));
    let refs: [&dyn DamageTarget; 1] = [&second];
    let empty = QueryWorld::new();
    for _ in 0..30 {
        world.step(DT, &empty, Vec3::ZERO, &refs);
    }
    assert_eq!(world.homing_target(id), Some(TargetId(2)));
}

/// A puppet's seeker looks for the player, not for other puppets.
#[test]
fn a_puppet_s_seeker_homes_on_the_player() {
    let other = TestTarget::new(5, Vec3::new(0.0, 0.0, -20.0));
    let mut world = ProjectileWorld::new();
    world.set_player(player_at(Vec3::new(0.0, 0.0, -40.0)));
    let id = world.spawn(ProjectileSpawn {
        owner: TargetId(5),
        ..basic_spawn(seeker_class(), Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0))
    });
    let refs: [&dyn DamageTarget; 1] = [&other];
    let empty = QueryWorld::new();
    for _ in 0..12 {
        world.step(DT, &empty, Vec3::ZERO, &refs);
    }
    assert_eq!(world.homing_target(id), Some(SHOOTER));
}

/// The shot of the evil puppet 5 at the origin along -Z, with `players` alive (the first is the
/// active one), flown for `seconds`.
fn fly_enemy_seeker(
    class: ProjectileClass,
    players: &[Vec3],
    targets: &[&TestTarget],
    seconds: f32,
) -> (ProjectileWorld, ProjectileId) {
    let mut world = ProjectileWorld::new();
    let mut points = players
        .iter()
        .zip(0u64..)
        .map(|(&position, seat)| SeekPoint {
            id: TargetId(if seat == 0 {
                SHOOTER.0
            } else {
                u64::MAX - seat
            }),
            position,
            velocity: Vec3::ZERO,
        });
    world.set_player(points.next());
    world.set_other_players(points.collect());
    let id = world.spawn(ProjectileSpawn {
        owner: TargetId(5),
        ..basic_spawn(class, Vec3::ZERO, Vec3::NEG_Z)
    });
    let refs: Vec<&dyn DamageTarget> = targets.iter().map(|t| *t as &dyn DamageTarget).collect();
    let empty = QueryWorld::new();
    for _ in 0..(seconds / DT).round() as u32 {
        world.step(DT, &empty, Vec3::ZERO, &refs);
    }
    (world, id)
}

/// T09-880: two players in the cone's reach: the search takes the best placed one, not the nearest
/// (which stands outside the cone and used to hide the other from the search).
#[test]
fn an_enemy_s_seeker_looks_at_every_player_not_at_the_nearest_alone() {
    let beside = Vec3::new(8.0, 0.0, 2.0);
    let ahead = Vec3::new(0.0, 0.0, -40.0);
    for (players, wanted) in [
        ([beside, ahead], TargetId(u64::MAX - 1)),
        ([ahead, beside], SHOOTER),
    ] {
        let (world, id) = fly_enemy_seeker(seeker_class(), &players, &[], 0.2);
        assert_eq!(world.homing_target(id), Some(wanted));
    }
}

/// T09-880: an evil puppet's shot also finds a character of the player's side; never one of its own,
/// a neutral one, or a thing that is no character.
#[test]
fn an_enemy_s_seeker_finds_the_player_s_allies_too() {
    let far = Vec3::new(0.0, 0.0, 90.0);
    let ally = TestTarget::new(6, Vec3::new(0.0, 0.0, -30.0)).ally();
    let evil = TestTarget::new(7, Vec3::new(0.0, 0.0, -15.0));
    let neutral = TestTarget::new(8, Vec3::new(0.0, 0.0, -20.0)).friendly();
    let me = TestTarget::new(5, Vec3::ZERO);
    let (world, id) = fly_enemy_seeker(seeker_class(), &[far], &[&me, &evil, &neutral, &ally], 0.2);
    assert_eq!(world.homing_target(id), Some(TargetId(6)));
    let (world, id) = fly_enemy_seeker(seeker_class(), &[far], &[&me, &evil, &neutral], 0.2);
    assert_eq!(world.homing_target(id), None);
}

/// T09-880: a shot of a character on the player's side looks for evil ones and never for a player.
#[test]
fn an_ally_s_seeker_never_finds_a_player() {
    let ally = TestTarget::new(5, Vec3::ZERO).ally();
    let evil = TestTarget::new(7, Vec3::new(0.0, 0.0, -40.0));
    let player = Vec3::new(0.0, 0.0, -20.0);
    let (world, id) = fly_enemy_seeker(seeker_class(), &[player], &[&ally, &evil], 0.2);
    assert_eq!(world.homing_target(id), Some(TargetId(7)));
    let (world, id) = fly_enemy_seeker(seeker_class(), &[player], &[&ally], 0.2);
    assert_eq!(world.homing_target(id), None);
}

/// T09-880: a dead player is no target: a shot does not take him, and one that followed him flies on
/// straight.
#[test]
fn a_seeker_leaves_a_dead_player_alone() {
    let ahead = Vec3::new(10.0, 0.0, -40.0);
    let (mut world, id) = fly_enemy_seeker(seeker_class(), &[ahead], &[], 0.2);
    assert_eq!(world.homing_target(id), Some(SHOOTER));
    world.set_player_alive(false);
    let empty = QueryWorld::new();
    world.step(DT, &empty, Vec3::ZERO, &[]);
    let course = world.velocity(id).unwrap();
    for _ in 0..20 {
        world.step(DT, &empty, Vec3::ZERO, &[]);
    }
    assert_eq!(world.velocity(id), Some(course));

    let mut world = ProjectileWorld::new();
    world.set_player(player_at(ahead));
    world.set_player_alive(false);
    let id = world.spawn(ProjectileSpawn {
        owner: TargetId(5),
        ..basic_spawn(seeker_class(), Vec3::ZERO, Vec3::NEG_Z)
    });
    for _ in 0..12 {
        world.step(DT, &empty, Vec3::ZERO, &[]);
    }
    assert_eq!(world.homing_target(id), None);
}

/// `bp_fDontExplodePeriod` holds the explosion back, not the collision: a class that hits a wall
/// inside its first second and a half bounces off it instead of flying through.
#[test]
fn a_young_projectile_bounces_off_a_wall_instead_of_passing_through() {
    let mut class = grenade_class(5.0);
    class.dont_explode_period = 1.5;
    class.falls_under_gravity = false;
    let mut world = ProjectileWorld::new();
    let id = world.spawn(ProjectileSpawn {
        launch_velocity: Some(30.0),
        max_bounces: 8,
        ..basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0))
    });
    let wall = wall_at_z(-10.0);
    for _ in 0..40 {
        let ended = world.step(DT, &wall, Vec3::ZERO, &[]);
        assert!(ended.is_empty(), "too young to explode");
    }
    let p = world.position(id).unwrap();
    assert!(p.z > -10.0, "never went through the wall: {p:?}");
}

/// A class that does not explode on first touch bounces off a bare wall and keeps flying until its
/// life time (the half of `bp_bExplodesOnPuppets` that needs no puppet).
#[test]
fn a_bouncing_projectile_bounces_off_a_bare_wall_until_its_life_time() {
    let class = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        mass: 0.0,
        ..grenade_class(5.0)
    };
    let mut world = ProjectileWorld::new();
    world.spawn(ProjectileSpawn {
        launch_velocity: Some(30.0),
        max_bounces: 8,
        ..basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0))
    });
    let wall = wall_at_z(-10.0);
    let mut ended = Vec::new();
    for _ in 0..60 {
        ended.extend(world.step(DT, &wall, Vec3::ZERO, &[]));
    }
    assert!(ended.is_empty(), "bounced, did not burst");
}

#[test]
fn a_thrown_grenade_bounces_rolls_on_and_bursts_only_at_its_fuse() {
    let life_time = 3.0;
    let mut world = ProjectileWorld::new();
    let id = world.spawn(ProjectileSpawn {
        max_bounces: u32::MAX,
        launch_velocity: Some(15.0),
        ..basic_spawn(
            grenade_class(life_time),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        )
    });
    let floor = floor_world();
    let mut last = (Vec3::ZERO, 0.0);
    let mut seconds = 0.0;
    while world.step(DT, &floor, GRAVITY, &[]).is_empty() {
        seconds += DT;
        let at = world.position(id).unwrap();
        last = (at, at.x - last.0.x);
        assert!(at.y > 0.0, "through the floor: {at}");
        assert!(seconds < life_time + 1.0, "never burst");
    }
    assert!(seconds > life_time - 2.0 * DT, "burst early, at {seconds}");
    assert!(last.0.y < 0.2, "on the ground, at {}", last.0);
    assert!(last.1 > 0.0, "still rolling");
}

/// T09-310: a thrown grenade is turned by its touches (a ball that rolls), and its own spin in the
/// air stops at the first one.
#[test]
fn a_bouncing_grenade_is_turned_by_its_touches() {
    let mut world = ProjectileWorld::new();
    let id = world.spawn(ProjectileSpawn {
        max_bounces: u32::MAX,
        launch_velocity: Some(8.0),
        ..basic_spawn(
            grenade_class(3.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        )
    });
    let floor = floor_world();
    let view = |world: &ProjectileWorld| world.views().find(|v| v.id == id).unwrap();
    assert_eq!(view(&world).turned, Quat::IDENTITY);
    assert_eq!(view(&world).touched_at, None);
    for _ in 0..90 {
        world.step(DT, &floor, GRAVITY, &[]);
    }
    let v = view(&world);
    assert!(v.touched_at.is_some(), "it landed");
    // A ball rolling a metre or two along a floor has turned several radians (radius 0.1 m).
    let (_, angle) = v.turned.to_axis_angle();
    assert!(angle.abs() > 1.0, "turned {angle}");
}

/// A ball that slides without spin on a floor is set rolling by friction, and a ball that grips
/// goes on at the speed its turn gives (the turn about the horizontal axis across its way).
#[test]
fn a_ball_that_grips_the_floor_rolls() {
    let (velocity, spin, bounced) = contact(
        (Vec3::new(4.0, -2.0, 0.0), Vec3::ZERO),
        PROBE_RADIUS,
        Vec3::Y,
        0.7,
        0.5,
        5.0,
    );
    assert!(!bounced);
    // The velocity along X, the spin about -Z, and the touching point at rest.
    let touching = velocity + spin.cross(-Vec3::Y * PROBE_RADIUS);
    assert!(touching.length() < 0.1 * velocity.length(), "{touching}");
    assert!(spin.z < 0.0 && velocity.x > 2.0 && velocity.x < 4.0);
}

/// T09-310: with `en_fProjectileLifeAfterTouch` set, the first touch starts the countdown and the
/// projectile explodes that long after, bouncing meanwhile, though its class bursts on a touch.
#[test]
fn a_projectile_with_a_life_after_touch_explodes_that_long_after_its_touch() {
    let mut world = ProjectileWorld::new();
    let id = world.spawn(ProjectileSpawn {
        launch_velocity: Some(30.0),
        max_bounces: 0,
        ..basic_spawn(rocket_class(30.0), Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0))
    });
    world.set_life_after_touch(id, 0.5);
    let wall = wall_at_z(-10.0);
    let mut touched = None;
    let mut ended_at = None;
    for i in 0..120 {
        let ended = world.step(DT, &wall, Vec3::ZERO, &[]);
        let t = (i + 1) as f32 * DT;
        if touched.is_none()
            && let Some(v) = world.views().find(|v| v.id == id)
        {
            touched = v.touched_at.map(|_| t);
        }
        if !ended.is_empty() {
            ended_at = Some(t);
            break;
        }
    }
    let (touched, ended_at) = (touched.expect("touched"), ended_at.expect("exploded"));
    assert!(
        (ended_at - touched - 0.5).abs() < 3.0 * DT,
        "touched at {touched}, exploded at {ended_at}"
    );
}

/// T09-797: a body is lifted off the floor its marker lies on, and a marker in the air is where it starts.
#[test]
fn a_body_starts_clear_of_the_floor_under_its_marker() {
    let floor = floor_world();
    let start = |y: f32| clear_of_floor(&floor, Vec3::new(1.0, y, 2.0), 0.5).y;
    for (marker, expected) in [(0.0, 0.5), (-1e-4, 0.5), (0.2, 0.5), (0.6, 0.6), (9.0, 9.0)] {
        assert!(
            (start(marker) - expected).abs() < 1e-3,
            "from {marker}: {}",
            start(marker)
        );
    }
}

/// T09-797: a projectile told the size of its body comes to lie on a floor by that size.
#[test]
fn a_projectile_with_a_ball_of_its_own_lies_that_high() {
    let floor = floor_world();
    for radius in [None, Some(0.5)] {
        let mut world = ProjectileWorld::new();
        let id = world.spawn(ProjectileSpawn {
            max_bounces: u32::MAX,
            launch_velocity: Some(1.0),
            ..basic_spawn(grenade_class(60.0), Vec3::new(0.0, 2.0, 0.0), Vec3::X)
        });
        if let Some(radius) = radius {
            world.set_ball(id, radius);
        }
        for _ in 0..300 {
            world.step(DT, &floor, GRAVITY, &[]);
        }
        let above = world.position(id).unwrap().y;
        let expected = radius.unwrap_or(PROBE_RADIUS);
        assert!((above - expected).abs() < 0.02, "{radius:?}: {above}");
    }
}

/// T09-311: a projectile marked as carrying something reports its token and where it ended, once.
#[test]
fn a_carrying_projectile_reports_where_it_ended() {
    let mut world = ProjectileWorld::new();
    let id = world.spawn(basic_spawn(
        rocket_class(30.0),
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, -1.0),
    ));
    world.set_delivery(id, 7);
    let wall = wall_at_z(-10.0);
    for _ in 0..120 {
        if !world.step(DT, &wall, Vec3::ZERO, &[]).is_empty() {
            break;
        }
    }
    let ended = world.take_deliveries();
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].0, 7);
    assert!(
        (ended[0].1.z + 10.0).abs() < 0.5,
        "at the wall: {:?}",
        ended[0].1
    );
    assert!(world.take_deliveries().is_empty(), "taken once");
}

/// -1 (the value of every weapon's shot) reads nothing: a rocket bursts at once.
#[test]
fn a_projectile_without_a_life_after_touch_bursts_on_its_touch() {
    let mut world = ProjectileWorld::new();
    world.spawn(ProjectileSpawn {
        launch_velocity: Some(30.0),
        ..basic_spawn(rocket_class(30.0), Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0))
    });
    let wall = wall_at_z(-10.0);
    let mut seconds = 0.0;
    while world.step(DT, &wall, Vec3::ZERO, &[]).is_empty() {
        seconds += DT;
        assert!(seconds < 1.0, "never burst");
    }
    assert!(seconds < 0.5, "burst at {seconds}");
    // T09-829: the speed it had is kept for the pieces of its model.
    let id = world.take_bursts()[0].id;
    let flew = world.burst_velocity(id);
    assert!((flew - Vec3::new(0.0, 0.0, -30.0)).length() < 1.0, "{flew}");
}

// ---------------------------------------------------------------------------------------------
// T09-328: the flamer's flame flies on through puppets.
// ---------------------------------------------------------------------------------------------

/// The flamer's own numbers: 30 m/s, a life time of 1 second, 6 heat damage, bursting on a touch.
fn flame_class() -> ProjectileClass {
    ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        life_time: 1.0,
        damage_type: DamageType::Heat,
        direct_damage: Pair::flat(6.0),
        area_damage: Pair::flat(0.0),
        ..rocket_class(30.0)
    }
}

/// A sphere of 0.5 m for each target, so that a flame sent down -Z meets them.
fn world_of(targets: &[TestTarget], wall: Option<f32>) -> QueryWorld {
    let mut world = wall.map_or_else(QueryWorld::new, wall_at_z);
    world.set_dynamic(
        targets
            .iter()
            .map(|t| ss2_physics::query::DynamicCollider {
                id: t.collider,
                layers: ss2_physics::spatial::Layers::ALL,
                shape: ss2_physics::query::Shape::Sphere { radius: 0.5 },
                position: t.pos,
                material: PhysMaterialId(0),
            })
            .collect(),
    );
    world
}

/// Fly a flame from the origin down -Z until it bursts: what touched on the way and the burst.
fn fly_flame(targets: &[TestTarget], wall: Option<f32>) -> (Vec<Explosion>, Vec<Explosion>) {
    fly_through(flame_class(), targets, wall)
}

fn fly_through(
    class: ProjectileClass,
    targets: &[TestTarget],
    wall: Option<f32>,
) -> (Vec<Explosion>, Vec<Explosion>) {
    let world = world_of(targets, wall);
    let mut flames = ProjectileWorld::new();
    flames.spawn(basic_spawn(class, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0)));
    let refs: Vec<&dyn DamageTarget> = targets.iter().map(|t| t as &dyn DamageTarget).collect();
    let (mut touches, mut bursts) = (Vec::new(), Vec::new());
    for _ in 0..120 {
        bursts.extend(flames.step(DT, &world, GRAVITY, &refs));
        touches.extend(flames.take_touches());
    }
    (touches, bursts)
}

#[test]
fn a_flame_flies_on_through_each_puppet_and_hits_it_once() {
    let targets = [
        TestTarget::new(1, Vec3::new(0.0, 0.0, -3.0)).puppet(),
        TestTarget::new(2, Vec3::new(0.0, 0.0, -6.0)).puppet(),
    ];
    let (touches, bursts) = fly_flame(&targets, Some(-12.0));
    let hit: Vec<_> = touches
        .iter()
        .map(|t| t.direct_hit.unwrap().target)
        .collect();
    assert_eq!(hit, [TargetId(1), TargetId(2)], "each once, in order");
    assert!(
        touches
            .iter()
            .all(|t| t.direct_damage == 6.0 && t.area_damage == 0.0)
    );
    assert_eq!(bursts.len(), 1, "it ends at the wall");
    assert!(bursts[0].direct_hit.is_none());
    assert!(bursts[0].position.z < -11.0, "{:?}", bursts[0].position);
}

#[test]
fn a_flame_bursts_on_a_puppet_that_forces_piercing_shots_to_explode() {
    let targets = [
        TestTarget::new(1, Vec3::new(0.0, 0.0, -3.0))
            .puppet()
            .forcing_piercing_to_explode(),
        TestTarget::new(2, Vec3::new(0.0, 0.0, -6.0)).puppet(),
    ];
    let (touches, bursts) = fly_flame(&targets, Some(-12.0));
    assert!(touches.is_empty());
    assert_eq!(bursts.len(), 1);
    assert_eq!(bursts[0].direct_hit.unwrap().target, TargetId(1));
}

#[test]
fn a_flame_bursts_on_a_body_that_is_not_a_puppet() {
    let targets = [TestTarget::new(1, Vec3::new(0.0, 0.0, -3.0))];
    let (touches, bursts) = fly_flame(&targets, None);
    assert!(touches.is_empty());
    assert_eq!(bursts.len(), 1);
    assert_eq!(bursts[0].direct_hit.unwrap().target, TargetId(1));
}

#[test]
fn a_flame_that_ran_out_of_life_inside_puppets_bursts_once() {
    let targets = [TestTarget::new(1, Vec3::new(0.0, 0.0, -40.0)).puppet()];
    let (touches, bursts) = fly_flame(&targets, None);
    assert!(touches.is_empty(), "never reached it");
    assert_eq!(bursts.len(), 1, "its life time ends it");
}

/// T09-787: what the cannon's ball does to a row of enemies.
fn ball_class() -> ProjectileClass {
    ProjectileClass {
        piercing: Pair {
            at_zero: 350.0,
            at_one: 580.0,
        },
        ..rocket_class(60.0)
    }
}

#[test]
fn a_cannon_ball_goes_through_the_weak_and_bursts_on_the_strong() {
    let at = |id, z, left| {
        TestTarget::new(id, Vec3::new(0.0, 0.0, z))
            .puppet()
            .with_resilience(left)
    };
    let row = [at(1, -5.0, 100.0), at(2, -8.0, 349.0), at(3, -12.0, 350.0)];
    let (touches, bursts) = fly_through(ball_class(), &row, Some(-20.0));
    let hit: Vec<_> = touches
        .iter()
        .map(|t| (t.direct_hit.unwrap().target, t.direct_damage, t.area_damage))
        .collect();
    let dead = crate::entities::KILL_SENTINEL;
    assert_eq!(hit, [(TargetId(1), dead, 0.0), (TargetId(2), dead, 0.0)]);
    assert_eq!(bursts.len(), 1);
    assert_eq!(bursts[0].direct_hit.unwrap().target, TargetId(3));
    // One that makes it burst, and one it never goes through, stop it at once.
    for stops in [
        at(1, -5.0, 100.0).forcing_piercing_to_explode(),
        TestTarget::new(1, Vec3::new(0.0, 0.0, -5.0)).puppet(),
    ] {
        let (touches, bursts) = fly_through(ball_class(), &[stops], Some(-20.0));
        assert!(touches.is_empty());
        assert_eq!(bursts[0].direct_hit.unwrap().target, TargetId(1));
    }
}

#[test]
fn a_projectile_without_piercing_power_bursts_on_the_weakest() {
    let weak = [TestTarget::new(1, Vec3::new(0.0, 0.0, -5.0))
        .puppet()
        .with_resilience(0.0)];
    let (touches, bursts) = fly_through(rocket_class(60.0), &weak, Some(-20.0));
    assert!(touches.is_empty());
    assert_eq!(bursts[0].direct_hit.unwrap().target, TargetId(1));
}

#[test]
fn a_wall_right_behind_a_pierced_enemy_still_stops_the_ball() {
    // A step is a metre long: the enemy and the wall behind it lie within one.
    for offset in 0..10 {
        let z = -5.0 - offset as f32 * 0.1;
        let row = [TestTarget::new(1, Vec3::new(0.0, 0.0, z))
            .puppet()
            .with_resilience(50.0)];
        let wall = z - 0.55;
        let (touches, bursts) = fly_through(ball_class(), &row, Some(wall));
        assert_eq!(touches.len(), 1);
        assert_eq!(bursts.len(), 1);
        assert!(
            (bursts[0].position.z - wall).abs() < 0.2,
            "{} against {wall}",
            bursts[0].position.z
        );
    }
}

#[test]
fn a_pierced_prop_is_dealt_enough_to_break_and_no_more_than_that() {
    let prop = [TestTarget::new(1, Vec3::new(0.0, 0.0, -5.0)).with_resilience(40.0)];
    let (touches, bursts) = fly_through(ball_class(), &prop, Some(-20.0));
    assert_eq!(touches[0].direct_damage, 410.0);
    assert!(bursts[0].position.z < -19.0);
}

#[test]
fn a_push_stays_on_a_grenade_and_on_a_rocket() {
    let mut world = ProjectileWorld::new();
    let grenade = world.spawn(basic_spawn(grenade_class(5.0), Vec3::ZERO, Vec3::NEG_Z));
    let mut class = rocket_class(30.0);
    class.mass = 10.0;
    let rocket = world.spawn(basic_spawn(class, Vec3::X, Vec3::NEG_Z));
    let masses = std::cell::RefCell::new(Vec::new());
    world.push_free(|_, v, mass| {
        masses.borrow_mut().push(mass);
        Some(v + Vec3::new(7.0, 0.0, 0.0))
    });
    assert!((world.velocity(grenade).unwrap().x - 7.0).abs() < 1e-4);
    assert!((world.velocity(rocket).unwrap().x - 7.0).abs() < 1e-4);
    assert_eq!(masses.into_inner(), [0.0, 10.0]);
}

#[test]
fn a_push_is_lost_on_a_homing_projectile_that_steers() {
    let mut world = ProjectileWorld::new();
    let mut class = rocket_class(30.0);
    class.homing = true;
    let mut aimed = basic_spawn(class, Vec3::ZERO, Vec3::NEG_Z);
    aimed.homing_target = Some(TargetId(7));
    let steering = world.spawn(aimed);
    let idle = world.spawn(basic_spawn(class, Vec3::X, Vec3::NEG_Z));
    let before = world.velocity(steering).unwrap();
    world.push_free(|_, v, _| Some(v + Vec3::new(7.0, 0.0, 0.0)));
    assert_eq!(world.velocity(steering).unwrap(), before);
    assert!((world.velocity(idle).unwrap().x - 7.0).abs() < 1e-4);
}

// ---------------------------------------------------------------------------------------------
// A horizontal launch (`bp_bHorizontalProjectile`, the fighters' and the helicopter's bombs).
// ---------------------------------------------------------------------------------------------

#[test]
fn a_horizontal_launch_drops_the_pitch_of_the_direction() {
    let class = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        horizontal_launch: true,
        ..rocket_class(10.0)
    };
    let mut world = ProjectileWorld::new();
    // Aimed steeply down and to the side (a bomber over its foe).
    let id = world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::new(3.0, -4.0, 0.0)));
    let v = world.velocity(id).unwrap();
    assert!(v.y.abs() < 1e-5, "level: {v}");
    assert!(
        (v.x - 10.0).abs() < 1e-4,
        "at the full speed along the heading: {v}"
    );

    // Straight down has no heading: it goes along the default one, still level.
    let id = world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::NEG_Y));
    let v = world.velocity(id).unwrap();
    assert!(v.y.abs() < 1e-5 && (v.length() - 10.0).abs() < 1e-4, "{v}");

    // A class that is not horizontal keeps its pitch.
    let id = world.spawn(basic_spawn(rocket_class(10.0), Vec3::ZERO, Vec3::NEG_Y));
    assert!(world.velocity(id).unwrap().y < -9.9);
}

// ---------------------------------------------------------------------------------------------
// T08-067: a co-op client's own predicted missile and the host's one that replaces it.
// ---------------------------------------------------------------------------------------------

/// The host's world with one rocket of seat `slot` stamped `shot`, flown for `ticks` ticks.
fn host_with_rocket(slot: u8, shot: u8, ticks: usize) -> ProjectileWorld {
    let mut host = ProjectileWorld::new();
    host.set_launch_slot(slot);
    host.set_launch_shot(shot);
    host.spawn(basic_spawn(rocket_class(40.0), Vec3::ZERO, Vec3::NEG_Z));
    let empty = QueryWorld::new();
    for _ in 0..ticks {
        host.step(DT, &empty, GRAVITY, &[]);
    }
    host
}

/// A client's world with a predicted rocket of `shot`, made at input tick `tick` and flown for `ticks` ticks.
fn client_with_predicted(shot: u8, tick: u32, ticks: usize) -> ProjectileWorld {
    let mut client = ProjectileWorld::new();
    client.set_launch_predicted(Some((shot, tick)));
    client.spawn(basic_spawn(rocket_class(40.0), Vec3::ZERO, Vec3::NEG_Z));
    client.set_launch_predicted(None);
    let empty = QueryWorld::new();
    for _ in 0..ticks {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    client
}

#[test]
fn a_predicted_missile_flies_at_once_and_is_replaced_by_the_hosts_never_drawn_twice() {
    let mut client = client_with_predicted(3, 10, 6);
    assert_eq!(client.predicted_len(), 1);
    assert_eq!(client.views().count(), 1);
    let ahead = client.views().next().unwrap().position;
    assert!((ahead.z + 4.0).abs() < 0.05, "40 m/s for 0.1 s: {ahead:?}");
    // The host's missile of the same shot arrives (3 ticks old: it left later than the client's).
    let mut host = host_with_rocket(1, 3, 3);
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 10));
    assert_eq!(client.predicted_len(), 0);
    assert_eq!(client.views().count(), 1, "one missile, not two");
    // It is drawn where the predicted one was (the blend), and the blend fades into the host's place.
    let first = client.views().next().unwrap().position;
    assert!((first - ahead).length() < 0.01, "{first:?} vs {ahead:?}");
    let empty = QueryWorld::new();
    // Both fly on (T08-015).
    for _ in 0..8 {
        client.step_predicted(DT, &empty, GRAVITY);
        host.step(DT, &empty, GRAVITY, &[]);
    }
    let settled = client.views().next().unwrap().position;
    let hosts = host.views().next().unwrap().position;
    assert!(
        (settled - hosts).length() < 0.05,
        "{settled:?} vs {hosts:?}"
    );
}

/// T08-015: the snapshots come 30 times a second; what is drawn moves on every tick.
#[test]
fn the_hosts_projectile_flies_evenly_between_snapshots_and_waits_at_a_wall() {
    let empty = QueryWorld::new();
    let mut host = host_with_rocket(0, 0, 3);
    let mut client = ProjectileWorld::new();
    let at = |w: &ProjectileWorld| w.views().next().unwrap().position.z;
    let mut last = None;
    for tick in 0..30 {
        if tick % 2 == 0 {
            assert!(client.apply_replicated_for(&host.replicate(), Some(1), 1));
        }
        client.step_predicted(DT, &empty, GRAVITY);
        host.step(DT, &empty, GRAVITY, &[]);
        let now = at(&client);
        assert!((now - at(&host)).abs() < 0.01, "tick {tick}");
        if let Some(last) = last {
            let step: f32 = now - last;
            assert!((step + 40.0 * DT).abs() < 0.01, "tick {tick}: {step}");
        }
        last = Some(now);
    }
    // No snapshot any more: it goes on for a moment and then waits.
    let from = at(&client);
    for _ in 0..60 {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    let gone = from - at(&client);
    assert!(gone > 1.0 && gone < 40.0 * (MAX_COAST + DT), "{gone}");
    // A wall: it stops there, still shown, until the host tells what became of it.
    let host = host_with_rocket(0, 0, 1);
    let mut client = ProjectileWorld::new();
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 1));
    let wall = wall_at_z(-3.0);
    for _ in 0..12 {
        client.step_predicted(DT, &wall, GRAVITY);
    }
    assert_eq!(client.len(), 1);
    assert!(at(&client) > -3.0, "{}", at(&client));
}

#[test]
fn a_predicted_missile_dies_of_old_age_and_at_a_wall_without_an_explosion() {
    let mut client = client_with_predicted(1, 1, 0);
    let empty = QueryWorld::new();
    for _ in 0..((PREDICTED_LIFE / DT) as usize - 2) {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    assert_eq!(client.len(), 1);
    for _ in 0..4 {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    assert!(client.is_empty());
    // A wall 3 m ahead: gone within the tenth of a second, no burst, no explosion.
    let wall = wall_at_z(-3.0);
    let mut client = client_with_predicted(2, 1, 0);
    for _ in 0..12 {
        client.step_predicted(DT, &wall, GRAVITY);
    }
    assert!(client.is_empty());
    assert!(client.take_bursts().is_empty());
}

#[test]
fn a_lost_snapshot_leaves_the_predicted_missile_for_the_next_one() {
    let mut client = client_with_predicted(5, 100, 3);
    // A snapshot that acknowledges the shot's tick but not yet brings the missile: it stays (grace).
    let nothing = ProjectileWorld::new();
    assert!(client.apply_replicated_for(&nothing.replicate(), Some(1), 100));
    assert_eq!(client.predicted_len(), 1);
    assert!(client.apply_replicated_for(
        &nothing.replicate(),
        Some(1),
        100 + PREDICTED_GRACE_TICKS - 1
    ));
    assert_eq!(client.predicted_len(), 1);
    // The next one has it.
    let host = host_with_rocket(1, 5, 10);
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 105));
    assert_eq!(client.predicted_len(), 0);
    assert_eq!(client.len(), 1);
}

#[test]
fn a_missile_the_host_never_made_goes_within_the_grace_after_the_acked_tick() {
    let mut client = client_with_predicted(5, 100, 3);
    let nothing = ProjectileWorld::new();
    assert!(client.apply_replicated_for(
        &nothing.replicate(),
        Some(1),
        100 + PREDICTED_GRACE_TICKS
    ));
    assert!(client.is_empty());
    // An acknowledgement that has not reached the shot yet keeps it, whatever the host's list says.
    let mut client = client_with_predicted(5, 100, 3);
    assert!(client.apply_replicated_for(&nothing.replicate(), Some(1), 90));
    assert_eq!(client.predicted_len(), 1);
}

#[test]
fn hostile_or_foreign_sequences_match_nothing() {
    for (slot, shot) in [(1u8, 0u8), (1, 200), (2, 3), (0, 3)] {
        let mut client = client_with_predicted(3, 10, 3);
        let host = host_with_rocket(slot, shot, 3);
        assert!(client.apply_replicated_for(&host.replicate(), Some(1), 11));
        // The host's missile is added, the predicted one is neither matched nor lost: 2 until it ages out.
        assert_eq!(client.predicted_len(), 1, "slot {slot} shot {shot}");
        assert_eq!(client.len(), 2);
    }
    // Garbage changes nothing.
    let mut client = client_with_predicted(3, 10, 3);
    assert!(!client.apply_replicated_for(&[1, 2, 3], Some(1), 11));
    assert_eq!(client.predicted_len(), 1);
}

#[test]
fn the_same_sequence_wraps_and_one_shot_of_many_missiles_matches_one_for_one() {
    // A shot of two missiles (two projectiles with the same sequence) is matched one for one.
    let mut client = ProjectileWorld::new();
    client.set_launch_predicted(Some((9, 10)));
    for dx in [-0.3, 0.3] {
        client.spawn(basic_spawn(
            rocket_class(40.0),
            Vec3::new(dx, 0.0, 0.0),
            Vec3::NEG_Z,
        ));
    }
    client.set_launch_predicted(None);
    let mut host = ProjectileWorld::new();
    host.set_launch_slot(1);
    host.set_launch_shot(9);
    host.spawn(basic_spawn(
        rocket_class(40.0),
        Vec3::new(-0.3, 0.0, 0.0),
        Vec3::NEG_Z,
    ));
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 10));
    assert_eq!((client.predicted_len(), client.len()), (1, 2));
    // The sequence after 255 is 1, and the one before 1 is 255 (0 is "none").
    assert_eq!(previous_shot(1), u8::MAX);
    assert_eq!(previous_shot(5), 4);
}

#[test]
fn a_host_that_fired_a_tick_late_still_replaces_the_one_before() {
    // The client's shot is 4; the host stamped its missile with the next sequence, 5.
    let mut client = client_with_predicted(4, 10, 3);
    let host = host_with_rocket(1, 5, 1);
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 11));
    assert_eq!((client.predicted_len(), client.len()), (0, 1));
}

#[test]
fn the_sequence_costs_one_byte_a_missile_in_a_snapshot_and_almost_nothing_in_a_delta() {
    let plain = host_with_rocket(1, 0, 6);
    let stamped = host_with_rocket(1, 77, 6);
    let (a, b) = (plain.replicate(), stamped.replicate());
    assert_eq!(
        b.len(),
        a.len(),
        "a small sequence is the same single byte as none"
    );
    let big = host_with_rocket(1, 200, 6).replicate();
    assert!(big.len() <= a.len() + 1, "{} vs {}", big.len(), a.len());
    // One more tick of flight, as consecutive snapshots: the stamp is the same in both and is not in the delta.
    let next = host_with_rocket(1, 200, 7).replicate();
    let without = ss2_transport::delta::encode_delta(
        &host_with_rocket(1, 0, 6).replicate(),
        &host_with_rocket(1, 0, 7).replicate(),
    )
    .len();
    let with = ss2_transport::delta::encode_delta(&big, &next).len();
    println!(
        "T08-067: the fire sequence adds {} byte(s) a missile (blob {} B -> {} B); a one-tick delta {without} B -> {with} B",
        big.len() - a.len(),
        a.len(),
        big.len()
    );
    assert!(with <= without + 1);
}

// ---------------------------------------------------------------------------------------------
// T08-070: the hand grenade of a co-op client, and the host's burst that ends a predicted missile.
// ---------------------------------------------------------------------------------------------

/// A grenade class (falls) with the parameter key `source`.
fn grenade_with_source(source: u64) -> ProjectileClass {
    let mut class = grenade_class(3.0);
    class.source = crate::combat_fx::ProjectileSource(source);
    class
}

/// A client's world with a predicted grenade of `shot` thrown at input tick `tick`.
fn client_with_predicted_grenade(shot: u8, tick: u32, source: u64) -> ProjectileWorld {
    let mut client = ProjectileWorld::new();
    client.set_launch_predicted(Some((shot, tick)));
    client.spawn(basic_spawn(
        grenade_with_source(source),
        Vec3::ZERO,
        Vec3::NEG_Z,
    ));
    client.set_launch_predicted(None);
    client
}

#[test]
fn a_predicted_grenade_appears_at_the_throw_and_the_hosts_takes_its_place() {
    let mut client = client_with_predicted_grenade(7, 20, 9);
    assert_eq!(client.predicted_len(), 1);
    assert_eq!(client.views().count(), 1, "on the throw tick already");
    let empty = QueryWorld::new();
    for _ in 0..6 {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    let ahead = client.views().next().unwrap().position;
    // The host's grenade of the same throw, stamped like its missiles are.
    let mut host = ProjectileWorld::new();
    host.set_launch_slot(1);
    host.set_launch_shot(7);
    host.spawn(basic_spawn(grenade_with_source(9), Vec3::ZERO, Vec3::NEG_Z));
    host.set_launch_shot(0);
    for _ in 0..4 {
        host.step(DT, &empty, GRAVITY, &[]);
    }
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 20));
    assert_eq!(client.predicted_len(), 0);
    assert_eq!(client.views().count(), 1, "one grenade, not two");
    let first = client.views().next().unwrap().position;
    assert!(
        (first - ahead).length() < 0.01,
        "no pop: {first:?} vs {ahead:?}"
    );
    // A predicted grenade makes no burst and no explosion of its own.
    assert!(client.take_bursts().is_empty());
}

#[test]
fn a_grenade_the_host_refused_disappears_quietly() {
    let mut client = client_with_predicted_grenade(2, 50, 9);
    let nothing = ProjectileWorld::new();
    assert!(client.apply_replicated_for(&nothing.replicate(), Some(1), 50 + PREDICTED_GRACE_TICKS));
    assert_eq!(
        client.predicted_len(),
        0,
        "the host's snapshot has no grenade of it"
    );
    assert!(client.take_bursts().is_empty());
    // Without any acknowledgement it is gone by its own age.
    let mut client = client_with_predicted_grenade(2, 50, 9);
    let empty = QueryWorld::new();
    for _ in 0..((PREDICTED_LIFE / DT) as usize + 2) {
        client.step_predicted(DT, &empty, GRAVITY);
    }
    assert!(client.is_empty());
}

#[test]
fn the_hosts_burst_ends_the_predicted_missile_at_once_and_only_the_one_that_burst() {
    let mut client = client_with_predicted_grenade(1, 5, 9);
    // A second one of another kind and one of the same kind far away stay.
    client.set_launch_predicted(Some((2, 6)));
    client.spawn(basic_spawn(grenade_with_source(4), Vec3::ZERO, Vec3::NEG_Z));
    client.spawn(basic_spawn(
        grenade_with_source(9),
        Vec3::new(0.0, 0.0, -50.0),
        Vec3::NEG_Z,
    ));
    client.set_launch_predicted(None);
    assert_eq!(client.predicted_len(), 3);
    let source = crate::combat_fx::ProjectileSource(9);
    // A burst of that kind far from every one of them ends none.
    assert!(!client.end_predicted_at(source, Vec3::new(100.0, 0.0, 0.0)));
    assert_eq!(client.predicted_len(), 3);
    // The one that burst at its place ends, once: a second event of it finds nothing near.
    assert!(client.end_predicted_at(source, Vec3::new(0.5, 0.0, 0.0)));
    assert_eq!(client.predicted_len(), 2);
    assert!(!client.end_predicted_at(source, Vec3::new(0.5, 0.0, 0.0)));
    assert_eq!(client.predicted_len(), 2);
    // No burst of its own was made.
    assert!(client.take_bursts().is_empty());
}

/// T08-194: a missile that burst on an enemy the client does not stop it at is well past him when the word of it comes.
#[test]
fn the_hosts_burst_ends_the_predicted_missile_that_flew_on_through_it() {
    // A quarter of a second at 40 m/s: 10 m ahead. Another was fired just now.
    let mut client = client_with_predicted(1, 5, 15);
    client.set_launch_predicted(Some((2, 20)));
    client.spawn(basic_spawn(rocket_class(40.0), Vec3::ZERO, Vec3::NEG_Z));
    client.set_launch_predicted(None);
    let source = crate::combat_fx::ProjectileSource::NONE;
    let beside = Vec3::new(5.0, 0.0, -3.0);
    assert!(!client.end_predicted_at(source, beside), "another's");
    assert!(client.end_predicted_at(source, Vec3::new(0.3, 0.0, -3.0)));
    assert_eq!(client.predicted_len(), 1);
    let left = client.views().next().unwrap().position;
    assert!(left.z > -1.0, "the new one flies on: {left}");
}

#[test]
fn the_hosts_burst_does_not_touch_replicated_missiles() {
    let host = host_with_rocket(1, 3, 1);
    let mut client = ProjectileWorld::new();
    assert!(client.apply_replicated_for(&host.replicate(), Some(1), 1));
    let at = client.views().next().unwrap().position;
    assert!(!client.end_predicted_at(crate::combat_fx::ProjectileSource::NONE, at));
    assert_eq!(client.len(), 1);
}

/// The rocket's own numbers: 200 for what it touches, 2,500 for what its blast reaches.
#[test]
fn a_push_is_tilted_up_and_has_its_own_size() {
    let push = tilted_impulse(Vec3::X, 0.5, 2500.0);
    assert!((push.length() - 2500.0).abs() < 0.1);
    assert!((push.y / push.x - 0.5).abs() < 1e-5);
    // -1 in a file: it does not push.
    assert_eq!(tilted_impulse(Vec3::X, 0.5, -1.0), Vec3::ZERO);
}

/// One second of a body thrown level, `deep` under water, its material of `density`: where it
/// ends and how fast it goes.
fn after_a_second(mut class: ProjectileClass, density: f32, deep: bool) -> (Vec3, Vec3) {
    class.body.density = density;
    class.flying_speed = 10.0;
    let water = crate::fluids::Fluid {
        min: Vec3::splat(-100.0),
        max: Vec3::splat(100.0),
        density: 1000.0,
        damping: 0.85,
    };
    let empty = QueryWorld::new();
    let gravity = Vec3::new(0.0, -10.0, 0.0);
    let mut world = ProjectileWorld::new();
    let id = world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::X));
    for _ in 0..100 {
        world.soak_falling(
            |at, radius| {
                deep.then(|| crate::fluids::ball_in([(&water, Mat4::IDENTITY)], at, radius))
                    .flatten()
            },
            gravity,
            0.01,
        );
        world.step(0.01, &empty, gravity, &[]);
    }
    (world.position(id).unwrap(), world.velocity(id).unwrap())
}

#[test]
fn water_slows_a_thrown_body_and_lifts_it_by_its_material() {
    let dry = after_a_second(grenade_class(10.0), 2000.0, false);
    assert!((dry.1.x - 10.0).abs() < 1e-4);
    let iron = after_a_second(grenade_class(10.0), 8000.0, true);
    assert!(
        (iron.1.x - 10.0 * (-0.85_f32).exp()).abs() < 1e-3,
        "{}",
        iron.1
    );
    assert!(iron.0.y < 0.0 && iron.0.y > dry.0.y, "{} {}", iron.0, dry.0);
    // Lighter than the water: it rises.
    let light = after_a_second(grenade_class(10.0), 500.0, true);
    assert!(light.0.y > 0.0, "{}", light.0);
}

#[test]
fn water_leaves_a_flying_body_alone() {
    let dry = after_a_second(rocket_class(10.0), 500.0, false);
    let wet = after_a_second(rocket_class(10.0), 500.0, true);
    assert_eq!(dry, wet);
}

#[test]
fn a_push_stays_on_a_homing_projectile_that_missed_its_target() {
    let mut world = ProjectileWorld::new();
    let mut class = rocket_class(30.0);
    class.homing = true;
    class.seek.more_times = false;
    let mut aimed = basic_spawn(class, Vec3::ZERO, Vec3::NEG_Z);
    aimed.homing_target = Some(TargetId(7));
    let missed = world.spawn(aimed);
    world.live[0].target_missed = true;
    world.push_free(|_, v, _| Some(v + Vec3::new(7.0, 0.0, 0.0)));
    assert!((world.velocity(missed).unwrap().x - 7.0).abs() < 1e-4);
}

/// Two projectiles 10 m apart that fly at each other, after half a second.
fn head_on(a: ProjectileClass, b: ProjectileClass) -> (usize, usize) {
    let mut world = ProjectileWorld::new();
    let open = QueryWorld::new();
    world.spawn(basic_spawn(a, Vec3::ZERO, Vec3::X));
    world.spawn(basic_spawn(b, Vec3::X * 10.0, Vec3::NEG_X));
    let mut burst = 0;
    for _ in 0..30 {
        burst += world.step(DT, &open, GRAVITY, &[]).len();
    }
    (burst, world.live.len())
}

#[test]
fn solid_projectiles_meet_and_magic_ones_pass() {
    let solid = || ProjectileClass {
        shot_down: crate::shot_down::ShotDown {
            health: 0.0,
            radius: 0.3,
            ..Default::default()
        },
        ..rocket_class(20.0)
    };
    assert_eq!(head_on(solid(), solid()), (2, 0));
    // Without a solid body (magic) it is met by nothing.
    assert_eq!(head_on(solid(), rocket_class(20.0)), (0, 2));
    // A piercing one destroys the other and flies on.
    let ball = ProjectileClass {
        piercing: Pair::flat(300.0),
        ..solid()
    };
    assert_eq!(head_on(ball, solid()), (1, 1));
    assert_eq!(head_on(ball, ball), (2, 0));
}

// ---------------------------------------------------------------------------------------------
// T09-814: the projectile's own hull in flight.
// ---------------------------------------------------------------------------------------------

fn with_hull(mut class: ProjectileClass, hull: crate::shot_down::FlightHull) -> ProjectileClass {
    class.shot_down.hull = hull;
    class
}

fn ball_hull(radius: f32) -> crate::shot_down::FlightHull {
    crate::shot_down::FlightHull {
        radius,
        ..Default::default()
    }
}

fn across(axis: Vec3, centre: Vec3) -> crate::shot_down::FlightHull {
    crate::shot_down::FlightHull {
        radius: 0.25,
        half_height: 0.5,
        axis,
        centre,
        stretch: (1.0, 1.0),
    }
}

/// Quads as a level: each four corners.
fn level(quads: &[[Vec3; 4]]) -> QueryWorld {
    let v: Vec<Vec3> = quads.iter().flatten().copied().collect();
    let indices: Vec<u32> = (0..quads.len() as u32)
        .flat_map(|q| [0, 2, 1, 0, 3, 2].map(|i| q * 4 + i))
        .collect();
    let mesh = TriMesh::new(&v, &indices).unwrap();
    let count = mesh.triangle_count();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
    w
}

fn quad(centre: Vec3, u: Vec3, v: Vec3) -> [Vec3; 4] {
    [
        centre - u - v,
        centre + u - v,
        centre + u + v,
        centre - u + v,
    ]
}

/// A passage along -Z, 1 m wide, with a wall at its end 10 m away, over a floor at y = -1.
fn passage() -> QueryWorld {
    let (x, y, z) = (Vec3::X * 5.0, Vec3::Y * 5.0, Vec3::Z * 20.0);
    level(&[
        quad(Vec3::new(-0.5, 0.0, 0.0), y, z),
        quad(Vec3::new(0.5, 0.0, 0.0), z, y),
        quad(Vec3::new(0.0, -1.0, 0.0), z, x),
        quad(Vec3::new(0.0, 0.0, -10.0), x, y),
    ])
}

/// Fly one projectile until it bursts: where, and after how many seconds.
fn burst_of(class: ProjectileClass, from: Vec3, to: Vec3, qw: &QueryWorld) -> (Vec3, f32) {
    let mut world = ProjectileWorld::new();
    world.spawn(basic_spawn(class, from, to));
    for step in 1..600 {
        if let Some(e) = world.step(DT, qw, GRAVITY, &[]).first() {
            return (e.position, step as f32 * DT);
        }
    }
    panic!("no burst");
}

#[test]
fn a_projectile_meets_a_wall_with_its_own_ball() {
    let qw = wall_at_z(-10.0);
    for radius in [0.45, 0.9] {
        let (at, _) = burst_of(
            with_hull(rocket_class(60.0), ball_hull(radius)),
            Vec3::ZERO,
            Vec3::NEG_Z,
            &qw,
        );
        assert!((at.z - (-10.0 + radius)).abs() < 1e-3, "{radius}: {at}");
    }
}

/// T09-855: Kwongo's rock is modelled above its origin and passes over what a ball round the
/// origin would meet.
#[test]
fn a_ball_is_swept_where_the_model_has_its_middle() {
    let above = crate::shot_down::FlightHull {
        centre: Vec3::Y * 2.0,
        ..ball_hull(2.0)
    };
    // A wall whose top is 0.5 m under the origin's line: the ball starts at that line.
    let qw = level(&[
        quad(Vec3::new(0.0, -5.5, -5.0), Vec3::X * 5.0, Vec3::Y * 5.0),
        quad(Vec3::new(0.0, 0.0, -10.0), Vec3::X * 5.0, Vec3::Y * 5.0),
    ]);
    let (at, _) = burst_of(
        with_hull(rocket_class(20.0), above),
        Vec3::ZERO,
        Vec3::NEG_Z,
        &qw,
    );
    assert!((at.z + 8.0).abs() < 1e-3, "{at}");
}

#[test]
fn the_hull_grows_with_the_model_s_stretch_and_the_fire_power() {
    let hull = crate::shot_down::FlightHull {
        radius: 0.5,
        stretch: (1.0, 2.0),
        ..Default::default()
    };
    assert!((hull.at(0.0).radius - 0.5).abs() < 1e-6);
    assert!((hull.at(0.5).radius - 0.75).abs() < 1e-6);
    let none = crate::shot_down::FlightHull {
        stretch: (0.0, 0.0),
        ..hull
    };
    assert!((none.at(1.0).radius - 0.5).abs() < 1e-6);
}

#[test]
fn a_capsule_across_the_flight_meets_by_its_length() {
    // Lying across: it stops its radius short of a wall ahead, its offset counted.
    let (at, _) = burst_of(
        with_hull(rocket_class(20.0), across(Vec3::X, Vec3::ZERO)),
        Vec3::ZERO,
        Vec3::NEG_Z,
        &wall_at_z(-10.0),
    );
    assert!((at.z + 9.75).abs() < 1e-3, "{at}");
    // Upright with its middle 1.1 m over its origin, as the egg: flown down a slope, its lower
    // end meets the floor, not a ball at its origin.
    let egg = with_hull(rocket_class(20.0), across(Vec3::Y, Vec3::Y * 1.1));
    let (at, _) = burst_of(
        egg,
        Vec3::Y * 3.0,
        Vec3::new(0.0, -0.1, -1.0),
        &floor_world(),
    );
    // Turned with the launch's pitch of about 0.1: its lower end is 0.75 along its axis.
    let pitch = (-0.1f32 / 1.01f32.sqrt()).asin();
    let lowest = (1.1 - 0.5) * pitch.cos() - 0.25;
    assert!((at.y + lowest).abs() < 0.02, "{at} against {lowest}");
}

#[test]
fn a_body_bigger_than_a_gap_goes_where_the_old_ball_went() {
    for hull in [ball_hull(0.9), across(Vec3::X, Vec3::ZERO)] {
        let (at, _) = burst_of(
            with_hull(rocket_class(30.0), hull),
            Vec3::ZERO,
            Vec3::NEG_Z,
            &passage(),
        );
        assert!((at.z + 9.9).abs() < 0.02, "{hull:?}: {at}");
    }
    // Fired just over a floor, well inside its own radius: it is not burst at the muzzle.
    let (at, _) = burst_of(
        with_hull(rocket_class(30.0), ball_hull(0.9)),
        Vec3::Y * 0.2,
        Vec3::NEG_Z,
        &level(&[
            quad(Vec3::ZERO, Vec3::Z * 20.0, Vec3::X * 20.0),
            quad(Vec3::new(0.0, 0.0, -10.0), Vec3::X * 5.0, Vec3::Y * 5.0),
        ]),
    );
    assert!((at.z + 9.9).abs() < 0.02, "{at}");
}

#[test]
fn a_big_ball_rests_at_its_radius_and_in_a_corner_stays_out_of_both_walls() {
    let corner = level(&[
        quad(Vec3::ZERO, Vec3::Z * 20.0, Vec3::X * 20.0),
        quad(Vec3::new(0.0, 0.0, -5.0), Vec3::X * 20.0, Vec3::Y * 20.0),
        quad(Vec3::new(-5.0, 0.0, 0.0), Vec3::Y * 20.0, Vec3::Z * 20.0),
    ]);
    let mut world = ProjectileWorld::new();
    let mut spawn = basic_spawn(
        with_hull(grenade_class(8.0), ball_hull(0.9)),
        Vec3::new(-2.0, 2.0, -2.0),
        Vec3::new(-1.0, 0.0, -1.0),
    );
    spawn.launch_velocity = Some(15.0);
    spawn.max_bounces = 10_000;
    let id = world.spawn(spawn);
    let mut at = Vec3::ZERO;
    for _ in 0..420 {
        let _ = world.step(DT, &corner, GRAVITY, &[]);
        at = world.position(id).unwrap_or(at);
        assert!(
            at.x > -4.15 - 0.05 && at.z > -4.15 - 0.05 && at.y > 0.85,
            "{at}"
        );
    }
    assert!((at.y - 0.9).abs() < 0.05, "rests on its radius: {at}");
}

#[test]
fn the_whole_body_still_meets_what_moves_when_the_level_holds_only_its_core() {
    let mut qw = passage();
    qw.set_dynamic(vec![ss2_physics::query::DynamicCollider {
        id: ColliderId(7),
        shape: ss2_physics::query::Shape::Sphere { radius: 0.1 },
        position: Vec3::new(0.7, 0.0, -4.0),
        material: PhysMaterialId(0),
        layers: ss2_physics::spatial::Layers::ALL,
    }]);
    let (at, _) = burst_of(
        with_hull(rocket_class(30.0), ball_hull(0.9)),
        Vec3::ZERO,
        Vec3::NEG_Z,
        &qw,
    );
    assert!(at.z > -4.0, "met it 0.7 m off the line: {at}");
}

#[test]
fn a_predicted_missile_bigger_than_its_room_over_the_floor_flies_on() {
    let mut world = ProjectileWorld::new();
    world.set_launch_predicted(Some((1, 1)));
    let id = world.spawn(basic_spawn(
        with_hull(rocket_class(30.0), ball_hull(0.9)),
        Vec3::Y * 0.2,
        Vec3::NEG_Z,
    ));
    world.step_predicted(DT, &floor_world(), GRAVITY);
    let at = world.position(id).expect("it is not dropped");
    assert!((at.z + 30.0 * DT).abs() < 1e-3, "{at}");
}

fn mover(id: u64, at: Vec3) -> ss2_physics::query::DynamicCollider {
    ss2_physics::query::DynamicCollider {
        id: ColliderId(id),
        shape: ss2_physics::query::Shape::Sphere { radius: 0.3 },
        position: at,
        material: PhysMaterialId(0),
        layers: ss2_physics::spatial::Layers::ALL,
    }
}

#[test]
fn a_body_inside_two_it_passes_still_meets_the_wall_and_never_its_launcher() {
    let mut qw = wall_at_z(-1.0);
    qw.set_dynamic(vec![mover(1, Vec3::X * 0.3), mover(2, Vec3::X * -0.3)]);
    let a = TestTarget::new(1, Vec3::X * 0.3).puppet();
    let b = TestTarget::new(2, Vec3::X * -0.3).puppet();
    let targets: [&dyn DamageTarget; 2] = [&a, &b];
    let mut world = ProjectileWorld::new();
    world.spawn(basic_spawn(
        with_hull(rocket_class(60.0), ball_hull(0.5)),
        Vec3::ZERO,
        Vec3::NEG_Z,
    ));
    let p = &mut world.live[0];
    let way = Vec3::NEG_Z * 2.0;
    for (pierced, launcher) in [
        (vec![TargetId(1), TargetId(2)], None),
        (vec![TargetId(2)], Some(ColliderId(1))),
    ] {
        p.pierced = pierced;
        let hit =
            ProjectileWorld::sweep_past_pierced(p, &qw, way, launcher, &targets).expect("the wall");
        assert_eq!(hit.collider, None, "{launcher:?}");
        assert!((hit.distance - 0.5).abs() < 1e-3, "{}", hit.distance);
    }
}

/// T09-828: `bp_fDontExplodePeriod` does not hold back the burst on a puppet.
#[test]
fn a_young_projectile_still_bursts_on_a_puppet() {
    let mut class = grenade_class(5.0);
    class.dont_explode_period = 1.5;
    class.falls_under_gravity = false;
    class.flying_speed = 30.0;
    let target = TestTarget::new(7, Vec3::new(0.0, 0.0, -5.0)).puppet();
    let (_, bursts) = fly_through(class, &[target], None);
    assert_eq!(bursts.len(), 1);
    assert!(bursts[0].position.z > -6.0, "{:?}", bursts[0].position);
}

#[test]
fn a_projectile_told_what_it_hit_at_once_gives_it_the_direct_hit() {
    let mut world = ProjectileWorld::new();
    let start = Vec3::new(0.0, 5.0, 0.0);
    let id = world.spawn(basic_spawn(
        grenade_class(3.0),
        start,
        Vec3::new(0.0, 0.0, -1.0),
    ));
    world.hit_at_once_on(id, TargetId(7));
    let e = world.step(DT, &floor_world(), GRAVITY, &[]);
    assert_eq!(
        e[0].direct_hit,
        Some(DirectHit {
            target: TargetId(7)
        })
    );
}

#[test]
fn only_a_projectile_with_piercing_power_pierces_at_all() {
    let mut world = ProjectileWorld::new();
    let at = Vec3::new(0.0, 5.0, 0.0);
    let plain = world.spawn(basic_spawn(grenade_class(3.0), at, Vec3::NEG_Z));
    let mut class = grenade_class(3.0);
    class.piercing.at_zero = 300.0;
    let ball = world.spawn(basic_spawn(class, at, Vec3::NEG_Z));
    assert!(!world.pierces_at_all(plain));
    assert!(world.pierces_at_all(ball));
}

/// What a shot, a blow through and a push read: the members a snapshot leaves out.
fn solid_class() -> ProjectileClass {
    let mut class = rocket_class(30.0);
    class.shot_down.health = 40.0;
    class.shot_down.radius = 0.4;
    class.piercing = Pair::flat(50.0);
    class.push = Some(Push {
        impact: 10.0,
        ..Push::default()
    });
    class
}

#[test]
fn a_saved_missile_can_still_be_shot_down_and_keeps_its_class() {
    let mut world = ProjectileWorld::new();
    world.spawn(basic_spawn(solid_class(), Vec3::ZERO, Vec3::Z));
    // A save writes the members by name, as `PlaySession::save_state` does.
    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let loaded: ProjectileWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    assert_eq!(loaded.live[0].class, solid_class());
    assert_eq!(loaded.shootable(TargetId(99)).len(), 1);
}

#[test]
fn a_snapshot_leaves_out_what_only_a_save_keeps() {
    let spawned = |class| {
        let mut world = ProjectileWorld::new();
        world.spawn(basic_spawn(class, Vec3::ZERO, Vec3::Z));
        world
    };
    let (full, plain) = (spawned(solid_class()), spawned(rocket_class(30.0)));
    assert_eq!(full.replicate(), plain.replicate());
    let mut client = ProjectileWorld::new();
    assert!(client.apply_replicated_for(&full.replicate(), None, 0));
    assert_eq!(client.live.len(), 1);
}

/// A puppet's attack holds the class too: an enemy's shots after a load are of the saved one.
#[test]
fn a_saved_enemy_blast_keeps_its_projectile_class() {
    let blast = crate::enemy_attacks::ShootBlast::new("01", Some(solid_class()), None);
    let bytes = rmp_serde::to_vec_named(&blast).expect("encodes");
    let loaded: crate::enemy_attacks::ShootBlast = rmp_serde::from_slice(&bytes).expect("decodes");
    assert_eq!(loaded.projectile, Some(solid_class()));
}

/// Flies one shot of `class` from the origin at a wall 2 m ahead for `seconds`; whether it has burst.
fn bursts_against_a_wall(class: ProjectileClass, launch: Option<f32>, seconds: f32) -> bool {
    let world = wall_at_z(-2.0);
    let mut projectiles = ProjectileWorld::default();
    let mut spawn = basic_spawn(class, Vec3::ZERO, Vec3::NEG_Z);
    spawn.launch_velocity = launch;
    spawn.max_bounces = u32::MAX;
    projectiles.spawn(spawn);
    (0..(seconds * 60.0) as u32).any(|_| {
        !projectiles
            .step(1.0 / 60.0, &world, Vec3::ZERO, &[])
            .is_empty()
    })
}

/// A shot that lies against what it flew into: it neither bursts on the touch nor bounces off.
fn lying_class(homing: bool) -> ProjectileClass {
    ProjectileClass {
        homing,
        explodes_on_first_touch: false,
        life_time: 6.0,
        body: crate::free_body::Surface::LEGGED_BODY,
        ..seeker_class()
    }
}

/// T09-846: the original bursts a homing shot that has stopped getting anywhere.
#[test]
fn a_stuck_homing_shot_bursts_long_before_its_life_time() {
    assert!(bursts_against_a_wall(lying_class(true), Some(25.0), 1.0));
    assert!(!bursts_against_a_wall(lying_class(false), Some(25.0), 1.0));
}

/// The distance it must cover goes by the speed it was launched with.
#[test]
fn a_homing_shot_that_keeps_moving_flies_on() {
    let world = QueryWorld::default();
    let mut projectiles = ProjectileWorld::default();
    let mut spawn = basic_spawn(lying_class(true), Vec3::ZERO, Vec3::NEG_Z);
    spawn.launch_velocity = Some(2.0);
    projectiles.spawn(spawn);
    for _ in 0..120 {
        assert!(
            projectiles
                .step(1.0 / 60.0, &world, Vec3::ZERO, &[])
                .is_empty()
        );
    }
}

/// T09-871: a rider's shot starts inside the mount it sits on; for `bp_fIgnoreLauncherPeriod` it passes the mount as
/// it passes the rider, after the period it bursts on it.
#[test]
fn a_riders_shot_passes_its_mount_for_the_launcher_period_and_not_after() {
    let mut class = rocket_class(30.0);
    class.ignore_launcher_period = 0.2;
    let first_burst = |mount_at: f32, told: bool| {
        let mount = TestTarget::new(7, Vec3::new(0.0, 0.0, mount_at)).puppet();
        let world = world_of(std::slice::from_ref(&mount), Some(-30.0));
        let mut shots = ProjectileWorld::new();
        let id = shots.spawn(basic_spawn(class, Vec3::ZERO, Vec3::NEG_Z));
        if told {
            shots.set_launcher_mount(id, TargetId(7));
        }
        let refs: [&dyn DamageTarget; 1] = [&mount];
        for _ in 0..120 {
            if let Some(burst) = shots.step(DT, &world, GRAVITY, &refs).first() {
                return burst.position.z;
            }
        }
        panic!("it never burst");
    };
    // The mount holds the muzzle; the shot is out of it and past in 0.2 s (6 m).
    assert!(
        first_burst(-0.2, true) < -5.0,
        "{}",
        first_burst(-0.2, true)
    );
    // Not told it sits on it, it bursts on it as it leaves the hand.
    assert!(
        first_burst(-0.2, false) > -1.0,
        "{}",
        first_burst(-0.2, false)
    );
    // A mount it meets after the period is hit.
    let late = first_burst(-12.0, true);
    assert!((-13.0..-11.0).contains(&late), "{late}");
}

/// T09-940: a big body does not touch the player through a wall, nor does one that no body ends.
#[test]
fn a_big_shot_touches_the_player_only_in_the_open() {
    let hull = crate::player_hull::PlayerHull::standing(Vec3::ZERO);
    let wall = level(&[quad(Vec3::new(0.6, 1.0, 0.0), Vec3::Z * 5.0, Vec3::Y * 5.0)]);
    let open = QueryWorld::new();
    let touched = |world: &QueryWorld, ends: bool| {
        let mut class = with_hull(rocket_class(20.0), ball_hull(0.9));
        class.explodes_on_first_touch = ends;
        class.explodes_on_puppets = ends;
        let mut shots = ProjectileWorld::new();
        shots.spawn(ProjectileSpawn {
            class,
            position: Vec3::new(1.2, 1.0, 0.0),
            direction: Vec3::NEG_Z,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(7),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        shots.detonate_on(&hull, None, world).is_some()
    };
    assert!(touched(&open, true));
    assert!(!touched(&wall, true), "a wall stands between");
    assert!(!touched(&open, false), "a spawner's egg rolls on");
}
