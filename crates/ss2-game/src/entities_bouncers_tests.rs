use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::macros::ActionOutcome;
use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, TemplateHull};

fn carrier(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "CBouncerEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Bouncer".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn puppet(id: u32, at: [f32; 3]) -> Record {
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

/// A pad 4 m wide and 1 m high on the ground that throws straight up at 37.
fn pad() -> Bouncer {
    let mut b = Bouncer::new(1, [2.0, 0.5, 2.0], Mat4::IDENTITY, Vec3::Y, 37.0);
    b.max_exit = 40.0;
    b
}

#[test]
fn every_player_of_a_team_on_a_pad_is_thrown_and_only_those() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0])]);
    world.insert_bouncer(report.entities[0].1.unwrap(), pad());
    let on = PlayerHull::standing(Vec3::ZERO);
    let away = PlayerHull::standing(Vec3::new(30.0, 0.0, 0.0));
    let thrown = world.step_bouncers_team(
        &[
            (0, away, Vec3::ZERO),
            (1, on, Vec3::ZERO),
            (2, on, Vec3::ZERO),
        ],
        0.05,
    );
    let slots: Vec<u32> = thrown.iter().map(|t| t.0).collect();
    assert_eq!(slots, vec![1, 2]);
}

#[test]
fn the_player_who_steps_on_a_pad_leaves_it_at_the_pad_s_speed() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0])]);
    world.insert_bouncer(report.entities[0].1.unwrap(), pad());
    let on = PlayerHull::standing(Vec3::ZERO);
    let v = world.step_bouncers(Some((on, Vec3::new(3.0, -9.0, 0.0))), 0.05);
    assert_eq!(v.map(|(v, _)| v), Some(Vec3::new(0.0, 37.0, 0.0)));
    // Still on it a moment later: the same entity is let be for a tenth of a second.
    assert_eq!(world.step_bouncers(Some((on, Vec3::ZERO)), 0.05), None);
    assert_eq!(
        world
            .step_bouncers(Some((on, Vec3::ZERO)), 0.05)
            .map(|(v, _)| v),
        Some(Vec3::new(0.0, 37.0, 0.0))
    );
    // Far from it, nothing happens.
    let away = PlayerHull::standing(Vec3::new(30.0, 0.0, 0.0));
    assert_eq!(world.step_bouncers(Some((away, Vec3::ZERO)), 0.05), None);
}

#[test]
fn a_pad_turns_with_what_carries_it() {
    // The direction is kept in the pad's own frame: a pad standing on its side throws sideways.
    let mut world = GameplayWorld::new();
    let mut record = carrier(1, [0.0, 0.0, 0.0]);
    // A quarter turn about z: the pad's own up is the world's -x.
    let quarter = std::f32::consts::FRAC_PI_4.sin_cos();
    record.placement = Some(Transform::new(
        [0.0, 0.0, quarter.0, quarter.1],
        [0.0, 0.0, 0.0],
    ));
    let report = world.spawn_records(&[record]);
    world.insert_bouncer(report.entities[0].1.unwrap(), pad());
    let v = world
        .step_bouncers(Some((PlayerHull::standing(Vec3::ZERO), Vec3::ZERO)), 0.05)
        .expect("thrown")
        .0;
    assert!((v - Vec3::new(-37.0, 0.0, 0.0)).length() < 1e-3, "{v}");
}

#[test]
fn a_puppet_that_walks_onto_a_pad_is_thrown_up_its_arc() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0]), puppet(2, [0.0, 0.0, 0.0])]);
    let (pad_id, puppet_id) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.insert_bouncer(pad_id, pad());
    world.puppet_mut(puppet_id).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    assert!(!world.is_in_flight(puppet_id));
    world.step_bouncers(None, 0.05);
    assert!(world.is_in_flight(puppet_id), "it left the ground");
}

#[test]
fn deactivate_takes_the_hull_away_and_activate_gives_it_back() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0])]);
    let id = report.entities[0].1.unwrap();
    world.insert_bouncer(id, pad());
    let on = Some((PlayerHull::standing(Vec3::ZERO), Vec3::ZERO));
    assert!(matches!(
        world.bouncer_action(&[id], "Deactivate"),
        Some(ActionOutcome::Done)
    ));
    assert_eq!(world.step_bouncers(on, 0.2), None);
    assert!(matches!(
        world.bouncer_action(&[id], "Activate"),
        Some(ActionOutcome::Done)
    ));
    assert!(world.step_bouncers(on, 0.2).is_some());
    assert!(world.bouncer_action(&[id], "Open").is_none());
}

#[test]
fn the_pad_hands_its_air_control_window_to_the_player_it_throws() {
    // T07-089: a pad of the whole flight, no steering, wished speed doubled.
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0])]);
    let mut b = pad();
    b.air_control = AirControl {
        period: 10_000.0,
        factor: 0.0,
        velocity_multiplier: 2.0,
    };
    world.insert_bouncer(report.entities[0].1.unwrap(), b);
    let on = PlayerHull::standing(Vec3::ZERO);
    let (_, air) = world
        .step_bouncers(Some((on, Vec3::ZERO)), 0.05)
        .expect("thrown");
    assert_eq!(
        air,
        AirControl {
            period: 10_000.0,
            factor: 0.0,
            velocity_multiplier: 2.0
        }
    );
}

fn flat_floor() -> ss2_physics::query::QueryWorld {
    let mesh = ss2_physics::spatial::TriMesh::new(
        &[
            Vec3::new(-200.0, 0.0, -200.0),
            Vec3::new(200.0, 0.0, -200.0),
            Vec3::new(200.0, 0.0, 200.0),
            Vec3::new(-200.0, 0.0, 200.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = ss2_physics::query::QueryWorld::new();
    physics
        .set_static(mesh, vec![Default::default(); 2])
        .unwrap();
    physics
}

/// A puppet thrown up by `pad_air` that wishes to walk along x for a second of its flight:
/// its horizontal speed at the end.
fn sideways_speed_after_a_throw(air: AirControl) -> f32 {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0]), puppet(2, [0.0, 0.0, 0.0])]);
    let (pad_id, puppet_id) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    let mut b = pad();
    b.air_control = air;
    world.insert_bouncer(pad_id, b);
    world.puppet_mut(puppet_id).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    world.step_bouncers(None, 0.05);
    assert!(world.is_in_flight(puppet_id));
    let physics = flat_floor();
    for _ in 0..30 {
        world.air_wishes.insert(puppet_id, Vec3::new(6.0, 0.0, 0.0));
        world.step_flights(&physics, 1.0 / 60.0);
    }
    world.flight_velocity(puppet_id).map_or(0.0, |v| v.x)
}

#[test]
fn a_thrown_puppet_steers_by_its_walk_while_the_pad_s_window_is_open() {
    let open = AirControl {
        period: 10_000.0,
        factor: 1.0,
        velocity_multiplier: 1.0,
    };
    assert!(sideways_speed_after_a_throw(open) > 1.0);
    // Factor 0: no steering at all; no window: the same.
    assert_eq!(
        sideways_speed_after_a_throw(AirControl {
            factor: 0.0,
            ..open
        }),
        0.0
    );
    assert_eq!(
        sideways_speed_after_a_throw(AirControl {
            period: 0.0,
            ..open
        }),
        0.0
    );
}

// T09-253: items and props.

fn health_item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Health".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A world with [`pad`] (throwing at 37) and one item on it.
fn pad_with_item() -> (GameplayWorld, EntityId, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0]), health_item(2, [0.0; 3])]);
    let (pad_id, item) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.insert_bouncer(pad_id, pad());
    (world, pad_id, item)
}

fn item_velocity(world: &GameplayWorld, item: EntityId) -> Vec3 {
    world.items[&item].body.velocity()
}

#[test]
fn an_item_on_a_pad_is_thrown_and_not_again_at_once() {
    let (mut world, _, item) = pad_with_item();
    world.step_bouncers(None, 0.05);
    assert_eq!(item_velocity(&world, item), Vec3::new(0.0, 37.0, 0.0));
    let body = &mut world.items.get_mut(&item).unwrap().body;
    body.set_velocity(Vec3::ZERO);
    world.step_bouncers(None, 0.05);
    assert_eq!(item_velocity(&world, item), Vec3::ZERO);
    world.step_bouncers(None, 0.06);
    assert_eq!(item_velocity(&world, item), Vec3::new(0.0, 37.0, 0.0));
}

#[test]
fn the_pad_s_multipliers_act_on_the_item_s_own_velocity() {
    let (mut world, pad_id, item) = pad_with_item();
    world.bouncers.get_mut(&pad_id).unwrap().normal = 0.6;
    let body = &mut world.items.get_mut(&item).unwrap().body;
    body.set_velocity(Vec3::new(4.0, -5.0, 0.0));
    world.step_bouncers(None, 0.05);
    let v = item_velocity(&world, item);
    assert!((v - Vec3::new(0.0, 40.0, 0.0)).length() < 1e-4, "{v}");
}

#[test]
fn a_floating_item_and_a_switched_off_pad_move_nothing() {
    let (mut world, _, item) = pad_with_item();
    world.items.get_mut(&item).unwrap().no_gravity = true;
    world.step_bouncers(None, 0.05);
    assert_eq!(item_velocity(&world, item), Vec3::ZERO);

    let (mut world, pad_id, item) = pad_with_item();
    world.bouncer_action(&[pad_id], "Deactivate");
    world.step_bouncers(None, 0.05);
    assert_eq!(item_velocity(&world, item), Vec3::ZERO);
}

/// A world with [`pad`] and a crate of `mass` kilograms on it.
fn pad_with_prop(mass: f32) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.5, 0.0])),
        ..Record::new(2, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        RecordValue::File("Models/Box.mdl".into()),
    );
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0]), record]);
    let (pad_id, prop) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.insert_bouncer(pad_id, pad());
    world.prop_mechanisms.insert(
        ("Models/Box.mdl".into(), DEFAULT_MECHANISM.into()),
        Ok(PropMechanism {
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
        }),
    );
    let mut p = world.props.remove(&prop).unwrap();
    world.fit_prop(&mut p);
    world.props.insert(prop, p);
    (world, prop)
}

#[test]
fn a_prop_on_a_pad_is_thrown_at_the_same_speed_whatever_it_weighs() {
    for mass in [10.0, 3_000.0] {
        let (mut world, prop) = pad_with_prop(mass);
        world.step_bouncers(None, 0.05);
        let body = world.props[&prop].loose.expect("woken");
        assert_eq!(body.velocity(), Vec3::new(0.0, 37.0, 0.0), "{mass}");
    }
}

#[test]
fn a_carried_prop_is_not_thrown() {
    let (mut world, prop) = pad_with_prop(10.0);
    world.props.get_mut(&prop).unwrap().carried = true;
    world.step_bouncers(None, 0.05);
    assert!(
        world.props[&prop]
            .loose
            .is_none_or(|b| b.velocity() == Vec3::ZERO)
    );
}

#[test]
fn an_item_in_a_hand_is_not_thrown() {
    let (mut world, _, item) = pad_with_item();
    world.picks.hold_for_test(item, EntityId::new(9, 0));
    world.step_bouncers(None, 0.05);
    assert_eq!(item_velocity(&world, item), Vec3::ZERO);
}
