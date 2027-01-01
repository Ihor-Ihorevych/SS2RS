use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::QueryWorld;
use ss2_physics::spatial::TriMesh;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::free_body::Surface;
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

/// T09-867: who jumps on a plate brings his speed along; who steps on it only his weight.
#[test]
fn a_landing_drives_the_plate_down_faster_than_a_step() {
    let after_a_step = |above: f32| {
        let (mut world, ids) = world();
        for y in [0.15 + above, 0.15] {
            world.sync_player(0, Vec3::new(1.0, y, 0.0), true, 100.0);
            world.step_plates(1.0 / 60.0);
        }
        let first = offset(&world, ids[0]);
        stand(&mut world, ids[0], 1.0, 90);
        assert_eq!(offset(&world, ids[0]), -0.3, "he stands on it");
        first
    };
    // The second is put there from afar: no fall.
    let (jumped, put) = (after_a_step(0.31), after_a_step(10.0));
    assert!(jumped < -0.1 && put > -0.01, "{jumped} {put}");
}

/// T09-867: a prop's stretch does not change how far its slider lets it go.
#[test]
fn a_small_plate_goes_down_as_far_as_a_big_one() {
    let (mut world, ids) = world();
    let mut plate = world.props.remove(&ids[0]).unwrap();
    plate.stretch = 0.5;
    plate.slider = None;
    world.fit_prop(&mut plate);
    world.props.insert(ids[0], plate);
    // It weighs half as much: a weaker motor, or it would carry him.
    assert_eq!(
        world.motor_action(&[ids[1]], "SetForceY", &[MacroValue::Int(3000)]),
        Some(ActionOutcome::Done)
    );
    for _ in 0..90 {
        let feet = Vec3::new(0.5, 0.075 + offset(&world, ids[0]), 0.0);
        world.sync_player(0, feet, true, 100.0);
        world.step_plates(1.0 / 60.0);
    }
    assert!(offset(&world, ids[0]) < -0.29);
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
    // T09-932: nor, on a guest's screen, what a teammate holds.
    let over_stone = Vec3::new(20.0, 1.0, 0.0);
    assert!(
        world
            .takeable_prop(over_stone, Vec3::NEG_Y, 4.0)
            .is_some_and(|(_, id)| id == ids[2])
    );
    world.props.get_mut(&ids[2]).unwrap().held_elsewhere = true;
    assert!(world.takeable_prop(over_stone, Vec3::NEG_Y, 4.0).is_none());
    world.props.get_mut(&ids[2]).unwrap().held_elsewhere = false;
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
        "its source is no hinge platform"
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

    // The detector is 10 m off; the grip carries it there at its slowest, 10 m/s.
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

// --- T07-064: props in water ------------------------------------------------------------------------

/// The test world with a floor at y = -3 and a lake over it up to y = 1 (density 1000), and the
/// stone `ids[2]` (a box 0.3 m tall) of a material of `density` let go 3.5 m up.
fn lake(density: f32) -> (GameplayWorld, QueryWorld, EntityId) {
    let (mut world, ids) = world();
    let stone = ids[2];
    let floor = TriMesh::new(
        &[
            Vec3::new(-100.0, -3.0, -100.0),
            Vec3::new(100.0, -3.0, -100.0),
            Vec3::new(100.0, -3.0, 100.0),
            Vec3::new(-100.0, -3.0, 100.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(floor, vec![Default::default(); 2])
        .unwrap();
    world.insert_fluid(
        EntityId::new(9_000, 0),
        Fluid {
            min: Vec3::new(-100.0, -3.0, -100.0),
            max: Vec3::new(100.0, 1.0, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    let material = Surface {
        density,
        ..Surface::DEFAULT
    };
    world.model_surfaces.insert(STONE.into(), material);
    assert!(world.take_prop(stone));
    world.props.get_mut(&stone).unwrap().shift(Vec3::Y * 3.5);
    assert!(world.release_prop(Vec3::ZERO));
    (world, physics, stone)
}

/// Run `seconds` and collect the splashes.
fn splashes_in(
    world: &mut GameplayWorld,
    physics: &mut QueryWorld,
    seconds: f32,
) -> Vec<PropSplash> {
    let mut all = Vec::new();
    for _ in 0..(seconds * 60.0) as u32 {
        physics.set_dynamic(world.colliders());
        all.extend(world.step_props(physics, 1.0 / 60.0));
    }
    all
}

#[test]
fn a_light_prop_thrown_into_a_lake_splashes_and_floats() {
    let (mut world, mut physics, stone) = lake(500.0);
    let splashes = splashes_in(&mut world, &mut physics, 1.0);
    assert_eq!(splashes.len(), 1, "one entry, one splash: {splashes:?}");
    let splash = splashes[0];
    // At the surface, over the prop, a little bigger than the effect's own size.
    assert!((splash.point.y - 1.0).abs() < 0.3, "{}", splash.point);
    assert!((splash.point.x - 20.0).abs() < 0.1);
    assert!(splash.stretch > 1.0 && splash.stretch < 1.2);
    assert!(splash.ratio > 0.0 && splash.ratio < 1.0);
    // The water takes its speed slowly: it bobs for a while, then floats half under.
    splashes_in(&mut world, &mut physics, 15.0);
    let y = world.prop(stone).unwrap().position.y;
    assert!((y - 1.0).abs() < 0.05, "floats at {y}");
}

/// T09-798: what counts is the density of the material, not the prop's mass over its volume.
#[test]
fn a_prop_of_a_heavy_material_thrown_into_a_lake_sinks_to_the_bed() {
    let (mut world, mut physics, stone) = lake(2_500.0);
    let splashes = splashes_in(&mut world, &mut physics, 5.0);
    assert_eq!(splashes.len(), 1);
    let y = world.prop(stone).unwrap().position.y;
    assert!(y < -2.5, "on the bed at {y}");
}

#[test]
fn a_prop_dropped_over_dry_ground_makes_no_splash() {
    let (mut world, ids) = world();
    let mut physics = QueryWorld::new();
    assert!(world.take_prop(ids[2]));
    assert!(world.release_prop(Vec3::ZERO));
    assert!(splashes_in(&mut world, &mut physics, 1.0).is_empty());
}

/// T09-221: what the player's throw does to a light crate, a stone and the banana of `1_2`, with
/// the player's own limits (201 kg, 50 m/s): all three leave at 50 m/s with the throw wound up
/// (before: 30, 9 and 1.6 m/s) and no drag takes it off on the way.
#[test]
fn a_wound_up_throw_sends_a_crate_a_stone_and_the_banana_off_at_fifty_metres_a_second() {
    for mass in [4.0_f32, 33.3, 187.5] {
        let (mut world, ids) = world();
        let prop = ids[2];
        world.props.get_mut(&prop).unwrap().mass = mass;
        assert!(world.take_prop(prop));
        world
            .props
            .get_mut(&prop)
            .unwrap()
            .shift(Vec3::new(-20.0, 1.7, 0.0));
        let speed = crate::weights::throw_speed(mass, 1.0);
        assert!((speed - 50.0).abs() < 1e-3, "{mass} kg: {speed}");
        assert!(world.release_prop(Vec3::X * speed));
        let physics = QueryWorld::default();
        let start = world.prop(prop).unwrap().position;
        for _ in 0..30 {
            world.step_props(&physics, 1.0 / 60.0);
        }
        let flown = world.prop(prop).unwrap().position - start;
        assert!((flown.x - 25.0).abs() < 0.1, "{mass} kg flew {flown}");
    }
}

/// T09-817: on proteins the carrier's limits are 1000 kg, and a prop of 500 kg is turned with the
/// view as a light one is; after the power-up the normal set is back (the original's is not).
#[test]
fn the_proteins_power_up_lifts_the_carry_limits_while_it_runs() {
    let (mut world, ids) = world();
    let prop = ids[2];
    world.props.get_mut(&prop).unwrap().mass = 500.0;
    assert!(world.take_prop(prop));
    let turned = |world: &mut GameplayWorld| {
        world.props.get_mut(&prop).unwrap().grip = None;
        let before = world.props.get(&prop).unwrap().rotation;
        world.turn_carried(prop, Vec3::NEG_Z, 0.1);
        world.turn_carried(prop, Vec3::X, 0.1);
        world.props.get(&prop).unwrap().rotation != before
    };
    assert!(!turned(&mut world));
    world.set_carrier_proteins(true);
    assert_eq!(world.carry_limits().max_carrying_mass, 1000.0);
    assert!(turned(&mut world));
    let speed = world.carry_limits().throw_speed(500.0, 1.0);
    assert!((speed - 50.0).abs() < 1e-3);
    world.set_carrier_proteins(false);
    assert_eq!(
        world.carry_limits(),
        crate::weights::ObjectManipulation::PLAYER
    );
}

/// T09-020c: the gong of `3_5_bossarena`: a motor whose first body is the world and whose
/// second is the prop, turned so that its X axis is the world's -Z, slides the prop out along
/// that axis to the position a script gives, at the speed it gives, and back.
#[test]
fn a_motor_held_by_the_world_slides_its_prop_along_the_driven_axis() {
    const GONG: &str = "Models/Gong.mdl";
    // X onto -Z: a quarter turn about Y.
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let motor = Record {
        placement: Some(Transform::new(turn.to_array(), [0.0, 10.0, 0.0])),
        ..Record::new(2, "CGenericMotorEntity")
    }
    .member("CGenericMotorEntity", "3", RecordValue::Ref(None))
    .member("CGenericMotorEntity", "5", RecordValue::Ref(Some(1)));
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    // T09-259: its effect (a child of the gong) rides out with it.
    let effect = Record {
        parent: Some(1),
        placement: Some(Transform::from_translation([0.0, 2.0, 0.0])),
        ..Record::new(3, "CStaticModelEntity")
    };
    let report = world.spawn_records(&[prop(1, [0.0, 10.0, -60.0], GONG), motor, effect]);
    let ids: Vec<EntityId> = report.entities.iter().filter_map(|&(_, e)| e).collect();
    world.prop_mechanisms.insert(
        (GONG.into(), DEFAULT_MECHANISM.into()),
        Ok(mechanism(Vec3::new(1.0, 1.0, 0.2), 300.0, None)),
    );
    for id in world.props.keys().copied().collect::<Vec<_>>() {
        let mut p = world.props.remove(&id).unwrap();
        world.fit_prop(&mut p);
        world.props.insert(id, p);
    }
    for (name, value) in [
        ("SetForceX", 1_000_000),
        ("SetVelocityX", 15),
        ("SetPositionX", -60),
    ] {
        assert_eq!(
            world.motor_action(&[ids[1]], name, &[MacroValue::Int(value)]),
            Some(ActionOutcome::Done)
        );
    }
    let mut physics = QueryWorld::default();
    run(&mut world, &mut physics, 2.0);
    let halfway = world.prop(ids[0]).unwrap().position;
    assert!(
        (halfway.z + 30.0).abs() < 2.0,
        "15 m/s for 2 s: {halfway:?}"
    );
    let MacroValue::Position(v) = world
        .query_call(&MacroValue::Entity(ids[1]), "macGetLinearVelocity", &[])
        .unwrap()
    else {
        panic!("a vector");
    };
    assert!((Vec3::from_array(v).length() - 15.0).abs() < 0.5, "{v:?}");
    run(&mut world, &mut physics, 3.0);
    let out = world.prop(ids[0]).unwrap().position;
    assert!(
        (out - Vec3::new(0.0, 10.0, 0.0)).length() < 0.1,
        "out: {out:?}"
    );
    let child = world.model.world_transform(ids[2]).unwrap().translation;
    assert!(
        (Vec3::from(child) - Vec3::new(0.0, 12.0, 0.0)).length() < 0.1,
        "the effect went out with the gong: {child:?}"
    );
    world.motor_action(&[ids[1]], "SetPositionX", &[MacroValue::Int(0)]);
    run(&mut world, &mut physics, 5.0);
    let back = world.prop(ids[0]).unwrap().position;
    assert!((back.z + 60.0).abs() < 0.1, "back: {back:?}");
    let child = world.model.world_transform(ids[2]).unwrap().translation;
    assert!(
        (child[2] + 60.0).abs() < 0.1,
        "the effect came back: {child:?}"
    );
}

#[test]
fn a_carried_thing_turns_with_the_view_and_lies_flat_after_a_throw() {
    let (mut world, ids) = world();
    let mut physics = QueryWorld::default();
    let corners = [[-60.0, -60.0], [60.0, -60.0], [60.0, 60.0], [-60.0, 60.0]]
        .map(|[x, z]| Vec3::new(x, -0.15, z));
    let floor = TriMesh::new(&corners, &[0, 2, 1, 0, 3, 2]).unwrap();
    physics
        .set_static(floor, vec![ss2_physics::query::PhysMaterialId(0); 2])
        .unwrap();
    // A stone lying on the one that is taken falls.
    let at = world.prop(ids[2]).unwrap().position;
    let lift = at + Vec3::Y * 0.3 - world.prop(ids[3]).unwrap().position;
    world.props.get_mut(&ids[3]).unwrap().shift(lift);
    assert!(world.take_prop(ids[2]));
    assert!(world.prop(ids[3]).unwrap().loose.is_some());
    let eye = at + Vec3::Y * 2.0;
    world.carry_prop(&physics, eye, Vec3::NEG_Z, 2.0, 1.0 / 60.0);
    let before = world.prop(ids[2]).unwrap().rotation;
    for _ in 0..60 {
        world.carry_prop(&physics, eye, Vec3::X, 2.0, 1.0 / 60.0);
    }
    let turned = world.prop(ids[2]).unwrap().rotation;
    assert!((turned.angle_between(before) - std::f32::consts::FRAC_PI_2).abs() < 0.01);
    assert!(world.release_prop(Vec3::new(8.0, 3.0, 2.0)));
    let mut most = 0.0_f32;
    for _ in 0..600 {
        physics.set_dynamic(world.colliders());
        world.step_props(&physics, 1.0 / 60.0);
        most = most.max((world.prop(ids[2]).unwrap().rotation * Vec3::Y).angle_between(Vec3::Y));
    }
    let stone = world.prop(ids[2]).unwrap();
    assert!(most > 0.3, "it tumbled: {most}");
    assert!(!stone.tumbling);
    let level = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|a| (stone.rotation * a).y.abs())
        .into_iter()
        .fold(0.0, f32::max);
    assert!(level > 0.999, "lies flat: {level}");
    let low = crate::prop_hulls::bounds_of(stone.hulls()).unwrap().min.y;
    assert!((low + 0.15).abs() < 0.05, "on the floor: {low}");
    let above = world.prop(ids[3]).unwrap().position.y;
    assert!(above < 0.05, "what lay on it fell: {above}");
}

#[test]
fn a_thrown_stone_stops_at_a_puppet_shoves_it_and_raises_dust() {
    let (mut world, ids) = world();
    let foe = Record::new(9, "SPuppetEntity")
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let mut foe = foe;
    foe.placement = Some(Transform::from_translation([22.0, 0.0, -6.0]));
    let report = world.spawn_records(&[foe]);
    let foe = report.entities[0].1.unwrap();
    world.puppet_mut(foe).unwrap().legged = true;
    let stands = world.puppet_mut(foe).unwrap().position;
    let health = world.puppet_mut(foe).unwrap().health;
    let mut physics = QueryWorld::default();
    assert!(world.take_prop(ids[3]));
    let start = world.prop(ids[3]).unwrap().position;
    world
        .props
        .get_mut(&ids[3])
        .unwrap()
        .shift(Vec3::new(22.0, 1.0, -2.0) - start);
    assert!(world.release_prop(Vec3::new(0.0, 3.0, -20.0)));
    let mut landings = Vec::new();
    for _ in 0..30 {
        physics.set_dynamic(world.colliders());
        world.step_props(&physics, 1.0 / 60.0);
        world.step_flights(&physics, 1.0 / 60.0);
        landings.extend(world.take_prop_landings());
    }
    let stone = world.prop(ids[3]).unwrap().position;
    assert!(stone.z > -6.0, "it did not pass through: {stone}");
    let puppet = world.puppet_mut(foe).unwrap();
    assert!(
        puppet.position.z < stands.z - 0.1,
        "shoved: {}",
        puppet.position
    );
    assert_eq!(puppet.health, health, "no damage");
    assert!(landings.iter().all(|l| l.strength > 0.0));
}

// --- T09-298: heavy props and puppets on plates -----------------------------------------------------

/// A level floor at `y`.
fn floor_at(y: f32) -> QueryWorld {
    let floor = TriMesh::new(
        &[
            Vec3::new(-100.0, y, -100.0),
            Vec3::new(100.0, y, -100.0),
            Vec3::new(100.0, y, 100.0),
            Vec3::new(-100.0, y, 100.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(floor, vec![Default::default(); 2])
        .unwrap();
    physics
}

#[test]
fn a_puppet_s_weight_pushes_a_plate_down_a_corpse_s_does_not() {
    let (mut world, ids) = world();
    let foe = Record::new(9, "SPuppetEntity")
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let mut foe = foe;
    foe.placement = Some(Transform::from_translation([40.0, 0.0, 0.0]));
    let report = world.spawn_records(&[foe]);
    let foe = report.entities[0].1.unwrap();
    world.sync_player(0, Vec3::new(50.0, 0.15, 0.0), true, 100.0);
    world.puppets.get_mut(&foe).unwrap().mass = Some(400.0);
    for alive in [false, true] {
        world.puppets.get_mut(&foe).unwrap().alive = alive;
        for _ in 0..90 {
            let at = Vec3::new(1.0, 0.15 + offset(&world, ids[0]), 0.0);
            world.puppets.get_mut(&foe).unwrap().position = at;
            world.step_plates(1.0 / 60.0);
        }
        if alive {
            assert!(offset(&world, ids[0]) < -0.29, "{}", offset(&world, ids[0]));
        } else {
            assert!(offset(&world, ids[0]) > -0.01, "{}", offset(&world, ids[0]));
        }
    }
}

#[test]
fn a_prop_too_heavy_to_lift_is_dragged_along_the_floor_and_a_light_one_is_lifted() {
    let (mut world, ids) = world();
    let stone = ids[2];
    let physics = floor_at(-0.15);
    let eye = Vec3::new(20.0, 3.0, 0.0);
    let forward = Vec3::new(1.0, -0.4, 0.0).normalize();
    let mut ends = Vec::new();
    for mass in [33.3_f32, 2_000.0] {
        world.props.get_mut(&stone).unwrap().mass = mass;
        assert!(world.take_prop(stone));
        let start = world.prop(stone).unwrap().position;
        for _ in 0..120 {
            world.carry_prop(&physics, eye, forward, 2.0, 1.0 / 60.0);
        }
        let end = world.prop(stone).unwrap().position;
        ends.push((start, end));
        assert!(world.release_prop(Vec3::ZERO));
        world.props.get_mut(&stone).unwrap().shift(start - end);
        world.props.get_mut(&stone).unwrap().tumbling = false;
        world.props.get_mut(&stone).unwrap().loose = None;
    }
    let (light, heavy) = (ends[0], ends[1]);
    assert!(light.1.y - light.0.y > 1.0, "lifted: {light:?}");
    assert!(
        (heavy.1.y - heavy.0.y).abs() < 0.05,
        "stays on the floor: {heavy:?}"
    );
    assert!(heavy.1.x - heavy.0.x > 0.5, "dragged: {heavy:?}");
}

#[test]
fn a_heavy_prop_thrown_from_where_it_was_held_spins_a_light_one_does_not() {
    // T09-124: and a light one does whose flags have it held by the grip.
    for (mass, by_grip, spins) in [
        (33.3_f32, false, false),
        (300.0, false, true),
        (33.3, true, true),
    ] {
        let (mut world, ids) = world();
        let stone = ids[2];
        world.props.get_mut(&stone).unwrap().mass = mass;
        world.props.get_mut(&stone).unwrap().by_grip = by_grip;
        // Take hold near one end of it.
        let eye = Vec3::new(20.4, 2.0, 0.0);
        assert!(world.take_prop_from(stone, eye, Vec3::NEG_Y));
        assert!(world.release_prop(Vec3::new(0.0, 0.0, -20.0)));
        let spin = world.props.get(&stone).unwrap().spin;
        assert_eq!(spin.length() > 0.5, spins, "{mass} kg: {spin}");
    }
}

/// T09-807: a prop flagged for use and for taking is used, and taken only once a script switched
/// its usage off.
#[test]
fn a_prop_that_can_be_used_is_not_taken() {
    let mut record = prop(1, [0.0, 0.0, -1.0], STONE);
    for member in &mut record.members {
        if member.name == "en_ulCurrentObjectManipulationFlags" {
            member.value = RecordValue::Int(3);
        }
    }
    let mut spawned = GameplayWorld::new();
    let id = spawned.spawn_records(&[record]).entities[0].1.unwrap();
    assert!(spawned.usage_enabled(id));

    let (mut world, ids) = world();
    let stone = ids[2];
    let eye = world.prop(stone).unwrap().position + Vec3::Y;
    world.flow.usage.insert(stone);
    assert!(world.takeable_prop(eye, Vec3::NEG_Y, 4.0).is_none());
    world.flow.usage.remove(&stone);
    assert_eq!(world.takeable_prop(eye, Vec3::NEG_Y, 4.0).unwrap().1, stone);

    // A broken one is no use target.
    world.flow.usage.insert(stone);
    let used = |w: &GameplayWorld| w.usage_targets().iter().any(|t| t.entity == stone);
    assert!(used(&world));
    world.props.get_mut(&stone).unwrap().destroyed = true;
    assert!(!used(&world));
}

/// A wall across the way of a thing in the hands: it stands at x = 20 from z = -40 to `end`, over a floor.
fn wall_to(end: f32) -> QueryWorld {
    let corners = [
        Vec3::new(-100.0, -0.15, -100.0),
        Vec3::new(100.0, -0.15, -100.0),
        Vec3::new(100.0, -0.15, 100.0),
        Vec3::new(-100.0, -0.15, 100.0),
        Vec3::new(20.0, -5.0, -40.0),
        Vec3::new(20.0, 9.0, -40.0),
        Vec3::new(20.0, 9.0, end),
        Vec3::new(20.0, -5.0, end),
    ];
    // The wall has a face on each side, as one of a level has.
    let faces = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 6, 5, 4, 7, 6, 4];
    let mesh = TriMesh::new(&corners, &faces).unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(mesh, vec![Default::default(); 6])
        .unwrap();
    physics
}

/// T09-814: a thing in the hands goes round the end of a wall and not through it, however fast the player turns: one thrown on
/// the way would be behind the wall for good. One the player has walked away from comes to him all the same.
#[test]
fn a_carried_thing_is_not_drawn_through_a_wall() {
    let (mut world, ids) = world();
    let stone = ids[2];
    let physics = wall_to(-1.0);
    let middle = |w: &GameplayWorld| bounds_of(w.prop(stone).unwrap().hulls()).unwrap().center();
    // He stands past the end of the wall, with the thing on the left of it, and turns to the right of it.
    let eye = Vec3::new(20.0, 1.5, -0.5);
    let left = Vec3::new(-1.0, 0.0, -1.6).normalize();
    let right = Vec3::new(1.0, 0.0, -1.6).normalize();
    assert!(world.take_prop(stone));
    for _ in 0..120 {
        world.carry_prop(&physics, eye, left, 2.0, 1.0 / 60.0);
    }
    assert!((middle(&world) - (eye + left * 2.0)).length() < 0.1);
    let mut before = middle(&world);
    for tick in 0..240 {
        world.carry_prop(&physics, eye, right, 2.0, 1.0 / 60.0);
        let now = middle(&world);
        let through = Ray::new(before, now - before)
            .and_then(|ray| physics.raycast(&ray, now.distance(before), &solid_filter()));
        assert!(through.is_none(), "tick {tick}: {before} to {now}");
        before = now;
    }
    let there = eye + right * 2.0;
    assert!(before.distance(there) < 0.1, "{before} is not at {there}");
    // Far behind the wall now, where no way round leads along it.
    let far = Vec3::new(10.0, 1.5, -20.0);
    for _ in 0..240 {
        world.carry_prop(&physics, far, Vec3::NEG_X, 2.0, 1.0 / 60.0);
    }
    let left_behind = middle(&world).distance(far + Vec3::NEG_X * 2.0);
    assert!(left_behind < 0.1, "{left_behind} m away");
}

/// T09-828: the hands' own motion stays with a thing let go; a throw adds to it.
#[test]
fn a_prop_put_down_keeps_the_speed_the_hands_gave_it() {
    let (mut world, ids) = world();
    let physics = QueryWorld::default();
    let eye = world.prop(ids[2]).unwrap().position + Vec3::Y * 2.0;
    assert!(world.take_prop(ids[2]));
    world.carry_prop(&physics, eye, Vec3::X, 2.0, 1.0 / 60.0);
    assert!(world.release_prop(Vec3::ZERO));
    let velocity = world.prop(ids[2]).unwrap().loose.unwrap().velocity();
    assert!(velocity.x > 1.0, "{velocity}");
}

/// T09-828: a prop whose record has "collision effects" off makes none.
#[test]
fn a_prop_with_collision_effects_off_throws_up_no_splash() {
    let mut record = prop(1, [0.0, 0.0, 0.0], STONE);
    record = record.member("SPropEntity", "11", RecordValue::Int(0));
    let mut spawned = GameplayWorld::new();
    let id = spawned.spawn_records(&[record]).entities[0].1.unwrap();
    assert!(spawned.prop(id).unwrap().effects_off);

    let (mut world, mut physics, stone) = lake(500.0);
    world.props.get_mut(&stone).unwrap().effects_off = true;
    assert!(splashes_in(&mut world, &mut physics, 1.0).is_empty());
}

/// T09-828: nothing is taken from under one's own feet, and what one comes to stand on is let go.
#[test]
fn a_player_neither_takes_nor_keeps_the_prop_it_stands_on() {
    let (mut world, ids) = world();
    let stone = ids[2];
    let (low, high) = world.prop_box(stone).unwrap();
    let top = Vec3::new((low.x + high.x) * 0.5, high.y, (low.z + high.z) * 0.5);
    let eye = top + Vec3::Y * 1.7;
    world.sync_player(0, top, true, 100.0);
    assert!(!world.take_prop_from(stone, eye, Vec3::NEG_Y));

    world.sync_player(0, top + Vec3::X * 5.0, true, 100.0);
    assert!(world.take_prop_from(stone, eye, Vec3::NEG_Y));
    world.sync_player(0, top, true, 100.0);
    world.carry_prop(&QueryWorld::default(), eye, Vec3::NEG_Y, 2.0, 1.0 / 60.0);
    assert_eq!(world.carried_prop(), None);
}

/// T09-828: a thing that breaks in the hands is told as let go.
#[test]
fn a_prop_that_breaks_in_the_hands_is_told_as_thrown() {
    let (mut world, ids) = world();
    assert!(world.take_prop(ids[2]));
    world.props.get_mut(&ids[2]).unwrap().destroyed = true;
    world.carry_prop(&QueryWorld::default(), Vec3::ZERO, Vec3::X, 2.0, 1.0 / 60.0);
    assert_eq!(world.carried_prop(), None);
    assert_eq!(world.named_event_counts.get("ObjectThrown"), Some(&1));
}

/// T09-829: a heavy prop, or one with "disable centering", hangs from the point it was taken hold of; another is
/// brought by its middle.
#[test]
fn a_heavy_prop_hangs_from_where_it_was_taken_hold_of() {
    for (mass, by_grip, off) in [
        (33.3_f32, false, false),
        (33.3, true, true),
        (300.0, false, true),
    ] {
        let (mut world, ids) = world();
        let stone = ids[2];
        world.props.get_mut(&stone).unwrap().mass = mass;
        world.props.get_mut(&stone).unwrap().by_grip = by_grip;
        let eye = Vec3::new(20.4, 2.0, 0.0);
        assert!(world.take_prop_from(stone, eye, Vec3::NEG_Y));
        let grab = world.props.get(&stone).unwrap().grab;
        assert!(grab.x > 0.2, "{grab}");
        let physics = QueryWorld::default();
        for _ in 0..600 {
            world.carry_prop(&physics, eye, Vec3::NEG_Z, 2.0, 1.0 / 60.0);
        }
        let prop = world.props.get(&stone).unwrap();
        let middle = bounds_of(prop.hulls()).unwrap().center();
        let held = middle + if off { prop.grab } else { Vec3::ZERO };
        assert!(
            (held.x - eye.x).abs() < 0.05,
            "{mass} kg, {by_grip}: {middle}, grab {grab}"
        );
    }
}

/// T09-855: a player who leaves the game with a thing in his hands leaves the thing behind.
#[test]
fn a_player_who_leaves_drops_what_he_carried() {
    let (mut world, ids) = world();
    world.sync_player(1, Vec3::new(50.0, 0.15, 0.0), true, 100.0);
    world.set_carrier_slot(1);
    assert!(world.take_prop(ids[2]));
    world.remove_player(1);
    assert_eq!(world.carried_prop(), None);
    world.set_carrier_slot(0);
    assert!(world.take_prop(ids[2]), "another takes it");
}

/// T09-855: a carried prop weighs on the plate once, under the player who carries it, not once
/// for every player who stands there.
#[test]
fn a_carried_prop_weighs_under_its_carrier_only() {
    let settle = |carrier: u32| {
        let (mut world, ids) = world();
        world.set_carrier_slot(carrier);
        assert!(world.take_prop(ids[2]));
        world.sync_player(0, Vec3::new(1.0, 0.15, 0.0), true, 100.0);
        // The carrier stands far from the plate.
        world.sync_player(1, Vec3::new(50.0, 0.15, 0.0), true, 100.0);
        world.step_plates(0.1);
        offset(&world, ids[0])
    };
    let (mut world, ids) = world();
    world.sync_player(0, Vec3::new(1.0, 0.15, 0.0), true, 100.0);
    world.step_plates(0.1);
    let empty_handed = offset(&world, ids[0]);
    assert_eq!(settle(1), empty_handed, "another's box weighs nothing here");
    assert!(settle(0) < empty_handed, "his own does");
}

/// T09-855: three stones rest on the plate and hold it down; saved, the loaded world holds it as
/// the other does, and lets it up as the other does once a stone is taken off.
#[test]
fn a_plate_held_down_by_stones_stays_down_across_a_load() {
    let (mut world, ids) = world();
    let mut physics = QueryWorld::default();
    physics.set_dynamic(world.colliders());
    for (i, &stone) in ids[2..].iter().enumerate() {
        assert!(world.take_prop(stone));
        let over = Vec3::new(i as f32 * 1.2 - 1.2, 2.0, 0.0);
        for _ in 0..240 {
            world.carry_prop(&physics, over, Vec3::NEG_Y, 1.0, 1.0 / 60.0);
        }
        assert!(world.release_prop(Vec3::ZERO));
        run(&mut world, &mut physics, 2.0);
    }
    assert!(offset(&world, ids[0]) < -0.29);
    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(&self::world().0);
    let mut their = QueryWorld::default();
    their.set_dynamic(loaded.colliders());
    let same = |world: &GameplayWorld, loaded: &GameplayWorld, when: &str| {
        for &id in &[ids[0], ids[2], ids[3], ids[4]] {
            let (a, b) = (world.prop(id).unwrap(), loaded.prop(id).unwrap());
            assert!((a.position - b.position).length() < 1e-3, "{when}: {id:?}");
        }
    };
    for tick in 0..120 {
        run(&mut world, &mut physics, 1.0 / 60.0);
        run(&mut loaded, &mut their, 1.0 / 60.0);
        same(&world, &loaded, &format!("resting, tick {tick}"));
    }
    for (w, p) in [(&mut world, &mut physics), (&mut loaded, &mut their)] {
        assert!(w.take_prop(ids[4]));
        for _ in 0..240 {
            w.carry_prop(p, Vec3::new(20.0, 2.0, 0.0), Vec3::NEG_Y, 1.0, 1.0 / 60.0);
        }
        run(w, p, 2.0);
    }
    assert!(offset(&loaded, ids[0]) > -0.01, "it came up");
    same(&world, &loaded, "a stone taken off");
}
