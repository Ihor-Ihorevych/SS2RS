//! The force fields of a level (T09-346): switch them, run them against the player.

use ss2_core::math::Quat;
use ss2_physics::query::QueryWorld;
use ss2_physics::spatial::TriMesh;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::macros::{ActionOutcome, MacroValue};
use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, TemplateHull};

fn field_entity(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "CForceFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CForceFieldEntity", "en_bEnabled", RecordValue::Int(1))
}

fn world_with_field() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[field_entity(1, [0.0, 0.0, 0.0])]);
    let id = report.entities[0].1.expect("spawned");
    world.barriers.volumes.insert(
        id,
        ForceField {
            lo: Vec3::new(-5.0, 0.0, -5.0),
            hi: Vec3::new(5.0, 20.0, 5.0),
            force: 10_000.0,
            speed: 40.0,
            direction: Vec3::Y,
            drag: 0.0,
        },
    );
    (world, id)
}

#[test]
fn a_player_in_the_field_is_pushed_along_it() {
    let (world, _) = world_with_field();
    let v = world
        .step_force_fields(
            Some((PlayerHull::standing(Vec3::new(0.0, 1.0, 0.0)), Vec3::ZERO)),
            0.05,
        )
        .expect("touching");
    // 10,000 N on 100 kg for 0.05 s.
    assert!((v - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-3, "{v:?}");
}

#[test]
fn a_player_outside_the_field_is_left_be() {
    let (world, _) = world_with_field();
    let outside = PlayerHull::standing(Vec3::new(30.0, 0.0, 0.0));
    assert!(
        world
            .step_force_fields(Some((outside, Vec3::ZERO)), 0.05)
            .is_none()
    );
    assert!(
        world.step_force_fields(None, 0.05).is_none(),
        "nobody on foot"
    );
}

#[test]
fn a_disabled_field_pushes_nothing_until_it_is_enabled_again() {
    let (mut world, id) = world_with_field();
    let inside = Some((PlayerHull::standing(Vec3::new(0.0, 1.0, 0.0)), Vec3::ZERO));
    let outcome = world.action_for_test(MacroValue::Entity(id), "Disable", &[]);
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    assert!(world.step_force_fields(inside, 0.05).is_none());
    world.action_for_test(MacroValue::Entity(id), "Enable", &[]);
    assert!(world.step_force_fields(inside, 0.05).is_some());
}

/// Data-gated: the two force fields of `1_2_ApproachingVillage` are read with their numbers,
/// and `1_1_jungle` has none.
#[test]
fn the_retail_force_fields_are_read() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for level in &levels {
        let name = level.wld.to_string().to_lowercase();
        let wanted = name.contains("1_1_jungle") || name.contains("1_2_approachingvillage");
        if !wanted {
            continue;
        }
        let bytes = vfs.read(&level.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let read: Vec<_> = world.force_fields().collect();
        eprintln!(
            "{name}: {} placed, {} with a volume",
            world.force_field_count(),
            read.len()
        );
        for (id, field, on, placement) in &read {
            eprintln!(
                "  {id:?} on={on} box={:?}..{:?} force={} speed={} dir={:?} drag={} at={:?}",
                field.lo,
                field.hi,
                field.force,
                field.speed,
                field.direction,
                field.drag,
                placement.w_axis
            );
        }
        assert_eq!(
            read.len(),
            world.force_field_count(),
            "every field has its volume"
        );
    }
}

const DT: f32 = 1.0 / 60.0;

fn crate_record(id: u32, at: [f32; 3], model: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SPropEntity")
    }
    .member("SPropEntity", "200", RecordValue::File(model.into()))
}

fn cube(mass: f32) -> PropMechanism {
    PropMechanism {
        hulls: vec![TemplateHull {
            kind: HullKind::Box {
                half: Vec3::splat(0.5),
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            part: String::new(),
            body: true,
            hinged: false,
        }],
        hinge: None,
        slider: None,
        mass,
    }
}

fn floor() -> QueryWorld {
    let mesh = TriMesh::new(
        &[
            Vec3::new(-200.0, 0.0, -200.0),
            Vec3::new(200.0, 0.0, -200.0),
            Vec3::new(200.0, 0.0, 200.0),
            Vec3::new(-200.0, 0.0, 200.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(mesh, vec![Default::default(); 2])
        .unwrap();
    physics
}

/// A world with a field along +x over the box from x = -20 to 20, and one prop of `mass` kilograms
/// at `at` over a floor at y = 0.
fn river_with_prop(mass: f32, at: [f32; 3]) -> (GameplayWorld, QueryWorld, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(&[
        field_entity(1, [0.0, 0.0, 0.0]),
        crate_record(2, at, "Models/Box.mdl"),
    ]);
    let (field, prop) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.barriers.volumes.insert(
        field,
        ForceField {
            lo: Vec3::new(-20.0, 0.0, -20.0),
            hi: Vec3::new(20.0, 5.0, 20.0),
            force: 4_000.0,
            speed: 20.0,
            direction: Vec3::X,
            drag: 0.5,
        },
    );
    world.prop_mechanisms.insert(
        ("Models/Box.mdl".into(), DEFAULT_MECHANISM.into()),
        Ok(cube(mass)),
    );
    let mut p = world.props.remove(&prop).unwrap();
    world.fit_prop(&mut p);
    world.props.insert(prop, p);
    (world, floor(), prop)
}

fn run_props(world: &mut GameplayWorld, physics: &mut QueryWorld, seconds: f32) {
    for _ in 0..(seconds / DT) as u32 {
        physics.set_dynamic(world.colliders());
        world.step_props(physics, DT);
    }
}

#[test]
fn a_free_prop_in_a_field_is_carried_along_it() {
    let (mut world, mut physics, id) = river_with_prop(100.0, [0.0, 0.5, 0.0]);
    run_props(&mut world, &mut physics, 1.0);
    let x = world.props[&id].position.x;
    assert!(x > 1.0, "the current moved the crate: x = {x}");
    assert!(
        world.props[&id].position.z.abs() < 0.5,
        "along the field only"
    );
}

#[test]
fn a_prop_outside_the_field_stays_put() {
    let (mut world, mut physics, id) = river_with_prop(100.0, [60.0, 0.5, 0.0]);
    run_props(&mut world, &mut physics, 1.0);
    assert!((world.props[&id].position.x - 60.0).abs() < 0.05);
}

#[test]
fn a_prop_its_friction_holds_is_not_pushed() {
    // 4,000 N against 3,000 kg on a floor: the weight's friction is far more.
    let (mut world, mut physics, id) = river_with_prop(3_000.0, [0.0, 0.5, 0.0]);
    run_props(&mut world, &mut physics, 1.0);
    assert!(world.props[&id].position.x.abs() < 0.05);
}

#[test]
fn a_disabled_field_does_not_move_a_prop() {
    let (mut world, mut physics, id) = river_with_prop(100.0, [0.0, 0.5, 0.0]);
    let field = world.force_fields().next().unwrap().0;
    world.action_for_test(MacroValue::Entity(field), "Disable", &[]);
    run_props(&mut world, &mut physics, 1.0);
    assert!(world.props[&id].position.x.abs() < 0.05);
}

fn grunt(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Grunt".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

#[test]
fn a_puppet_thrown_through_a_field_is_pushed_along_it() {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report =
        world.spawn_records(&[field_entity(1, [0.0, 0.0, 0.0]), grunt(2, [0.0, 3.0, 0.0])]);
    let (field, puppet) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.barriers.volumes.insert(
        field,
        ForceField {
            lo: Vec3::new(-20.0, 0.0, -20.0),
            hi: Vec3::new(20.0, 40.0, 20.0),
            force: 10_000.0,
            speed: 20.0,
            direction: Vec3::X,
            drag: 0.0,
        },
    );
    world.puppet_mut(puppet).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    world.launch_puppet(puppet, Vec3::new(0.0, 12.0, 0.0), false);
    let physics = floor();
    for _ in 0..30 {
        world.step_flights(&physics, DT);
    }
    let at = world.puppet(puppet).unwrap().position;
    assert!(at.x > 0.5, "the field carried the flying puppet: {at:?}");
}

#[test]
fn the_river_pushes_less_than_the_walker_s_ground_friction_holds() {
    // The river of 1_2_ApproachingVillage: 2,000 N on the player's mass, at rest.
    let river = ForceField {
        force: 2_000.0,
        speed: 20.0,
        drag: 0.5,
        ..ForceField::default()
    };
    let push = river.push(Vec3::Z, Vec3::ZERO).length() / PLAYER_MASS;
    let cfg = ss2_physics::controller::WalkConfig::PROVISIONAL;
    assert!(push < cfg.friction, "{push} against {}", cfg.friction);
    assert!(push < cfg.accel);
}

/// A world with a field along +x over the box from x = -20 to 20 (4,000 N, up to 20 m/s) and a
/// floor at y = 0, gravity 30.
fn river_world() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(&[field_entity(1, [0.0, 0.0, 0.0])]);
    let field = report.entities[0].1.unwrap();
    world.barriers.volumes.insert(
        field,
        ForceField {
            lo: Vec3::new(-20.0, 0.0, -20.0),
            hi: Vec3::new(20.0, 5.0, 20.0),
            force: 4_000.0,
            speed: 20.0,
            direction: Vec3::X,
            drag: 0.5,
        },
    );
    (world, field)
}

fn health_item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Health".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn item_x(world: &GameplayWorld) -> f32 {
    world.alive_items().next().unwrap().position.x
}

#[test]
fn an_item_lying_in_a_field_is_carried_along_it() {
    let (mut world, _) = river_world();
    world.spawn_records(&[health_item(2, [0.0, 0.2, 0.0])]);
    let physics = floor();
    for _ in 0..60 {
        world.step_items(&physics, DT);
    }
    assert!(item_x(&world) > 1.0, "x = {}", item_x(&world));
}

#[test]
fn an_item_outside_the_field_or_floating_stays_put() {
    let (mut world, _) = river_world();
    world.spawn_records(&[health_item(2, [60.0, 0.2, 0.0])]);
    let physics = floor();
    for _ in 0..60 {
        world.step_items(&physics, DT);
    }
    assert!((item_x(&world) - 60.0).abs() < 0.05);

    let (mut world, _) = river_world();
    world.spawn_records(&[health_item(2, [0.0, 2.0, 0.0])]);
    for item in world.items.values_mut() {
        item.no_gravity = true;
        item.body = crate::free_body::FreeBody::new(item.position, true);
    }
    for _ in 0..60 {
        world.step_items(&physics, DT);
    }
    assert!(
        item_x(&world).abs() < 0.05,
        "a floating pickup is not met by a field"
    );
}

#[test]
fn a_grenade_in_a_field_is_carried_and_one_out_of_it_is_not() {
    let (world, _) = river_world();
    let mut projectiles = crate::projectile::ProjectileWorld::new();
    use crate::projectile::{DamageType, Pair, ProjectileClass, SeekParams};
    let class = ProjectileClass {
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
        life_time: 5.0,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: false,
        explodes_on_puppets: true,
        direct_damage: Pair::flat(0.0),
        area_damage: Pair::flat(0.0),
        damage_hotspot: Pair::flat(0.0),
        damage_falloff: Pair::flat(0.0),
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 1.0,
        seek: SeekParams::default(),
    };
    let spawn = |at: Vec3| crate::projectile::ProjectileSpawn {
        class,
        position: at,
        direction: Vec3::NEG_Z,
        launch_velocity: Some(0.0),
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: crate::projectile::TargetId(0),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    };
    let inside = projectiles.spawn(spawn(Vec3::new(0.0, 2.0, 0.0)));
    let outside = projectiles.spawn(spawn(Vec3::new(60.0, 2.0, 0.0)));
    world.push_projectiles(&mut projectiles, DT);
    assert!(projectiles.velocity(inside).unwrap().x > 0.1);
    assert!(projectiles.velocity(outside).unwrap().x.abs() < 1e-6);
}

#[test]
fn a_walker_an_updraught_beats_gravity_on_is_lifted_into_a_flight() {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report =
        world.spawn_records(&[field_entity(1, [0.0, 0.0, 0.0]), grunt(2, [0.0, 0.0, 0.0])]);
    let (field, puppet) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.barriers.volumes.insert(
        field,
        ForceField {
            lo: Vec3::new(-5.0, -1.0, -5.0),
            hi: Vec3::new(5.0, 20.0, 5.0),
            force: 3_000.0,
            speed: 30.0,
            direction: Vec3::Y,
            drag: 0.85,
        },
    );
    world.puppet_mut(puppet).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    // 3,000 N on 100 kg is exactly the pull: not enough to lift.
    world.puppet_mut(puppet).unwrap().mass = Some(100.0);
    let physics = floor();
    world.step_flights(&physics, DT);
    assert!(!world.is_in_flight(puppet));
    // On 60 kg it is.
    world.puppet_mut(puppet).unwrap().mass = Some(60.0);
    world.step_flights(&physics, DT);
    assert!(world.is_in_flight(puppet));
    for _ in 0..30 {
        world.step_flights(&physics, DT);
    }
    assert!(world.puppet(puppet).unwrap().position.y > 0.5);
}

#[test]
fn a_corpse_the_push_beats_is_carried_and_one_it_does_not_is_held() {
    let (mut world, _) = river_world();
    world.spawn_records(&[grunt(2, [0.0, 0.0, 0.0])]);
    let puppet = world.puppets.keys().next().copied().unwrap();
    world.puppet_mut(puppet).unwrap().alive = false;
    world.sync_deaths();
    assert_eq!(world.corpses().count(), 1);
    // Dry: 2,000 N is under the friction of 100 kg's weight (3,000 N).
    for field in world.barriers.volumes.values_mut() {
        field.force = 2_000.0;
    }
    let before = world.corpses().next().unwrap().position;
    for _ in 0..30 {
        world.tick_corpses(DT);
    }
    assert_eq!(
        world.corpses().next().unwrap().position,
        before,
        "held by its weight"
    );
    // 4,000 N beats it: the body drifts.
    for field in world.barriers.volumes.values_mut() {
        field.force = 4_000.0;
    }
    for _ in 0..30 {
        world.tick_corpses(DT);
    }
    assert!(world.corpses().next().unwrap().position.x > before.x + 0.5);
}

/// One piece thrown still at `at` that weighs 10 kg and collides as `collision` says.
fn piece_at(at: Vec3, collision: u32) -> crate::debris::Debris {
    use ss2_format_mdl::{DestructionDebris, Spread, WeightedDebris};
    let effect = DestructionDebris {
        alternatives: vec![WeightedDebris {
            weight: 1,
            model: "stone.mdl".into(),
            stretch: [1.0, 1.0],
            speed: [0.0, 0.0],
            direction: Vec3::Y,
            fixed_direction: true,
            disturbance: [[0.0; 2]; 3],
            spin: [0.0, 0.0],
            life: [5.0, 5.0],
            trail: None,
            toughness: 4,
            explode_on_timer: false,
            collision,
        }],
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        bone: String::new(),
        spread: Spread::Point,
        transfer_velocity: true,
    };
    let mut debris = crate::debris::Debris::default();
    let broke = crate::debris::ModelBreak::new("rock.mdl".into(), at, Quat::IDENTITY, 1.0);
    debris.spawn_weighing(&effect, &broke, &|_| crate::debris::PieceBody {
        mass: 10.0,
        ..Default::default()
    });
    debris
}

#[test]
fn only_a_piece_that_collides_with_everything_is_pushed_by_a_field() {
    let (world, _) = river_world();
    let speed = |at: Vec3, collision: u32| {
        let mut debris = piece_at(at, collision);
        world.push_debris(&mut debris, DT);
        debris.pieces()[0].flying().unwrap().x
    };
    let inside = Vec3::new(0.0, 2.0, 0.0);
    assert!(speed(inside, crate::debris::COLLIDES_WITH_ALL) > 0.1);
    assert!(speed(inside, 1).abs() < 1e-6, "solids only");
    assert!(speed(inside, 0).abs() < 1e-6);
    assert!(
        speed(Vec3::new(60.0, 2.0, 0.0), 3).abs() < 1e-6,
        "out of the field"
    );
}
