use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::QueryWorld;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, SliderTemplate, TemplateHull};

const PLATE: &str = "Models/Plate.mdl";
const STONE: &str = "Models/Stone.mdl";

fn prop(id: u32, at: [f32; 3], model: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SPropEntity")
    }
    .member("SPropEntity", "200", RecordValue::File(model.into()))
    .member(
        "SPropEntity",
        "en_ulCurrentObjectManipulationFlags",
        RecordValue::Int(2),
    )
}

fn mechanism(half: Vec3, mass: f32, slider: Option<SliderTemplate>) -> PropMechanism {
    PropMechanism {
        hulls: vec![TemplateHull {
            kind: HullKind::Box { half },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            part: String::new(),
            body: true,
            hinged: false,
        }],
        hinge: None,
        slider,
        mass,
    }
}

/// A 100 kg plate at the origin, its top at 0.15, under a motor, and three 33 kg stones off to
/// one side.
fn world() -> (GameplayWorld, Vec<EntityId>) {
    let motor = Record::new(2, "CGenericMotorEntity").member(
        "CGenericMotorEntity",
        "3",
        RecordValue::Ref(Some(1)),
    );
    let records = [
        prop(1, [0.0, 0.0, 0.0], PLATE),
        motor,
        prop(3, [20.0, 0.0, 0.0], STONE),
        prop(4, [22.0, 0.0, 0.0], STONE),
        prop(5, [24.0, 0.0, 0.0], STONE),
    ];
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(&records);
    let ids: Vec<EntityId> = report.entities.iter().filter_map(|&(_, e)| e).collect();
    let slider = SliderTemplate {
        axis: Vec3::Y,
        min: -0.3,
        max: 0.0,
    };
    let plate = mechanism(Vec3::new(2.0, 0.15, 2.0), 100.0, Some(slider));
    let stone = mechanism(Vec3::new(0.5, 0.15, 0.3), 33.3, None);
    for (path, m) in [(PLATE, plate), (STONE, stone)] {
        world
            .prop_mechanisms
            .insert((path.into(), DEFAULT_MECHANISM.into()), Ok(m));
    }
    for id in world.props.keys().copied().collect::<Vec<_>>() {
        let mut p = world.props.remove(&id).unwrap();
        world.fit_prop(&mut p);
        world.props.insert(id, p);
    }
    for (name, value) in [
        ("SetForceY", MacroValue::Int(5500)),
        ("SetPositionY", MacroValue::Int(0)),
        ("SetVelocityY", MacroValue::Float(10.0)),
    ] {
        assert_eq!(
            world.motor_action(&[ids[1]], name, &[value]),
            Some(ActionOutcome::Done)
        );
    }
    (world, ids)
}

fn run(world: &mut GameplayWorld, physics: &mut QueryWorld, seconds: f32) {
    for _ in 0..(seconds * 60.0) as u32 {
        world.step_plates(1.0 / 60.0);
        physics.set_dynamic(world.colliders());
        world.step_props(physics, 1.0 / 60.0);
    }
}

fn offset(world: &GameplayWorld, plate: EntityId) -> f32 {
    world.prop(plate).unwrap().slider_offset().unwrap()
}

/// Stand at `x` on the plate for `frames`.
fn stand(world: &mut GameplayWorld, plate: EntityId, x: f32, frames: u32) {
    for _ in 0..frames {
        let feet = Vec3::new(x, 0.15 + offset(world, plate), 0.0);
        world.sync_player(0, feet, true, 100.0);
        world.step_plates(1.0 / 60.0);
    }
}

#[test]
fn the_player_s_weight_pushes_the_plate_down_and_it_comes_back_up() {
    let (mut world, ids) = world();
    let mut physics = QueryWorld::default();
    let far = Vec3::new(50.0, 0.15, 0.0);
    world.sync_player(0, far, true, 100.0);
    run(&mut world, &mut physics, 1.0);
    assert!(offset(&world, ids[0]) > -0.01);
    stand(&mut world, ids[0], 1.0, 90);
    assert!(offset(&world, ids[0]) < -0.29);
    world.sync_player(0, far, true, 100.0);
    run(&mut world, &mut physics, 1.0);
    assert!(offset(&world, ids[0]) > -0.01);
}

#[test]
fn three_carried_stones_hold_the_plate_down_where_two_do_not() {
    let (mut world, ids) = world();
    let mut physics = QueryWorld::default();
    physics.set_dynamic(world.colliders());
    for (i, &stone) in ids[2..].iter().enumerate() {
        let at = world.prop(stone).unwrap().position;
        let eye = at + Vec3::new(0.0, 1.0, 0.0);
        let (_, aimed) = world.takeable_prop(eye, Vec3::NEG_Y, 4.0).unwrap();
        assert_eq!(aimed, stone);
        assert!(world.take_prop(stone));
        assert!(!world.take_prop(ids[2]), "the hands are full");
        // Over the plate, side by side.
        let over = Vec3::new(i as f32 * 1.2 - 1.2, 2.0, 0.0);
        for _ in 0..240 {
            world.carry_prop(&physics, over, Vec3::NEG_Y, 1.0, 1.0 / 60.0);
        }
        assert!(world.release_prop(Vec3::ZERO));
        run(&mut world, &mut physics, 2.0);
        let down = offset(&world, ids[0]);
        if i < 2 {
            assert!(down > -0.01, "{} stones: {down}", i + 1);
        } else {
            assert!(down < -0.29, "three stones: {down}");
        }
        // The stone lies on the plate.
        let y = world.prop(stone).unwrap().position.y;
        assert!(
            (y - (0.3 + down)).abs() < 0.05,
            "stone at {y}, plate {down}"
        );
    }
    // The first two went down with it.
    let y = world.prop(ids[2]).unwrap().position.y;
    assert!(y.abs() < 0.05, "the first stone at {y}");
}

#[test]
fn a_plate_that_sinks_sets_off_the_detector_it_is_registered_with() {
    let (mut world, ids) = world();
    let mut area = crate::triggers::TriggerArea::new(Vec3::new(0.0, -0.5, 0.0), 0.1);
    area.custom = true;
    let detector = ids[1];
    world.triggers.add_area(detector, area);
    world.triggers.register_custom(detector, ids[0]);
    world.props_touch_detectors();
    assert!(!world.triggers.area(detector).unwrap().registered.is_empty());
    stand(&mut world, ids[0], 0.0, 90);
    world.props_touch_detectors();
    assert!(
        world.triggers.area(detector).unwrap().registered.is_empty(),
        "seen once, so no longer registered"
    );
}

#[test]
fn a_plate_cannot_be_taken_and_the_dead_drop_what_they_carry() {
    let (mut world, ids) = world();
    let above = Vec3::new(0.0, 1.0, 0.0);
    assert!(world.takeable_prop(above, Vec3::NEG_Y, 4.0).is_none());
    assert!(world.take_prop(ids[2]));
    world.sync_player(0, Vec3::ZERO, false, 0.0);
    world.drop_if_dead();
    assert_eq!(world.carried_prop(), None);
}

#[test]
fn a_motor_command_this_engine_cannot_carry_out_stays_unsupported() {
    let (mut world, ids) = world();
    assert_eq!(
        world.motor_action(&[ids[1]], "SetTorqueP", &[]),
        None,
        "no angular axes"
    );
    assert_eq!(world.motor_action(&[ids[0]], "SetForceY", &[]), None);
}

/// The big banana of `1_2` (T09-216): 187 kg, over the carry limit, is still taken; carried
/// into a custom detector it is seen there.
#[test]
fn a_prop_over_the_carry_limit_is_taken_and_a_detector_sees_it_in_the_hands() {
    const BANANA: &str = "Models/Banana.mdl";
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(&[prop(1, [0.0, 0.0, 0.0], BANANA)]);
    let banana = report.entities[0].1.unwrap();
    world.prop_mechanisms.insert(
        (BANANA.into(), DEFAULT_MECHANISM.into()),
        Ok(mechanism(Vec3::new(1.0, 0.3, 0.3), 187.5, None)),
    );
    let mut p = world.props.remove(&banana).unwrap();
    world.fit_prop(&mut p);
    world.props.insert(banana, p);
    assert!(world.prop(banana).unwrap().mass > 100.0);

    let eye = Vec3::new(0.0, 2.0, 0.0);
    let (_, aimed) = world.takeable_prop(eye, Vec3::NEG_Y, 4.0).unwrap();
    assert_eq!(aimed, banana);
    assert!(world.take_prop(banana));

    // The detector is 10 m off; the grip carries it there at its slowest, 5 m/s.
    let detector = EntityId::from_u64(900);
    let mut area = crate::triggers::TriggerArea::new(Vec3::new(10.0, 1.0, 0.0), 1.0);
    area.custom = true;
    world.triggers.add_area(detector, area);
    world.triggers.register_custom(detector, banana);
    world.props_touch_detectors();
    assert!(!world.triggers.area(detector).unwrap().registered.is_empty());
    let physics = QueryWorld::default();
    let there = Vec3::new(10.0, 1.0, 0.0);
    for _ in 0..(60 * 3) {
        world.carry_prop(&physics, there, Vec3::Y, 0.0, 1.0 / 60.0);
        world.props_touch_detectors();
    }
    assert!(
        world.triggers.area(detector).unwrap().registered.is_empty(),
        "seen in the hands, at {}",
        world.prop(banana).unwrap().position
    );
}
