use ss2_sim::{Record, RecordValue, Transform};

use super::*;

fn param(name: &str, value: f64) -> ss2_sim::RecordMember {
    ss2_sim::RecordMember {
        owner: "CShakingParams".into(),
        name: name.into(),
        value: RecordValue::Float(value),
    }
}

/// A thunder shaker (`1_7`) at `at`, waiting for a script.
fn thunder(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SShakerEffectEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        OWNER,
        "ep_spShakingParams",
        RecordValue::Struct(vec![
            param("sp_fHotSpot", 5.0),
            param("sp_fFallOff", 30.0),
            param("sp_fDamping", 1.0),
            param("sp_fYIntensity", 0.01),
            param("sp_fZIntensity", 0.01),
            param("sp_fBIntensity", 1.0),
            param("sp_fYFreq", 9.0),
            param("sp_fZFreq", 8.0),
            param("sp_fBFreq", 10.0),
            param("sp_fConstIntensityPeriod", 0.0),
        ]),
    )
    .member(OWNER, "10", RecordValue::Int(1))
}

fn world_with_thunder() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let records = [thunder(1, [10.0, 0.0, 0.0])];
    let report = world.spawn_records(&records);
    world.collect_shakers(&records, &report);
    let id = report.entities[0].1.expect("spawned");
    (world, id)
}

#[test]
fn a_level_shaker_waits_for_its_script() {
    let (mut world, id) = world_with_thunder();
    assert_eq!(world.shaker_count(), 1);
    assert_eq!(
        world.shaker(id).unwrap().params.fall_off,
        30.0,
        "the numbers of the record"
    );
    world.think_triggers(0.5, Vec3::ZERO);
    assert!(world.view_shake(Vec3::ZERO).is_still());
}

#[test]
fn start_shaking_shakes_the_view_near_it_and_it_dies_down() {
    let (mut world, id) = world_with_thunder();
    world.think_triggers(0.5, Vec3::ZERO);
    assert!(matches!(
        world.shaker_action(&[id], "StartShaking"),
        Some(ActionOutcome::Done)
    ));
    // A short while later the view in the hot spot moves.
    let mut peak = 0.0f32;
    for _ in 0..10 {
        world.think_triggers(0.02, Vec3::ZERO);
        let shake = world.view_shake(Vec3::new(10.0, 0.0, 0.0));
        peak = peak.max(shake.up.abs()).max(shake.forward.abs());
    }
    assert!(peak > 0.002, "{peak}");
    // Far away it does not.
    assert!(world.view_shake(Vec3::new(500.0, 0.0, 0.0)).is_still());
    // After ten seconds of damping 1 the shake is a few parts in a hundred thousand.
    for _ in 0..500 {
        world.think_triggers(0.02, Vec3::ZERO);
    }
    let late = world.view_shake(Vec3::new(10.0, 0.0, 0.0));
    assert!(
        late.up.abs() < 1.0e-6 && late.roll.abs() < 1.0e-5,
        "{late:?}"
    );
}

#[test]
fn stop_shaking_ends_it_and_other_actions_are_not_taken() {
    let (mut world, id) = world_with_thunder();
    world.shaker_action(&[id], "StartShaking");
    world.think_triggers(0.1, Vec3::ZERO);
    assert!(!world.view_shake(Vec3::new(10.0, 0.0, 0.0)).is_still());
    world.shaker_action(&[id], "StopShaking");
    assert!(world.view_shake(Vec3::new(10.0, 0.0, 0.0)).is_still());
    assert!(world.shaker_action(&[id], "Open").is_none());
    assert!(world.shaker_action(&[], "StartShaking").is_none());
}

#[test]
fn a_shaker_marked_to_start_with_the_level_does() {
    let mut world = GameplayWorld::new();
    let mut record = thunder(1, [0.0, 0.0, 0.0]);
    record.members.retain(|m| m.name != "10");
    let record = record.member(OWNER, "10", RecordValue::Int(0));
    let records = [record];
    let report = world.spawn_records(&records);
    world.collect_shakers(&records, &report);
    world.think_triggers(0.1, Vec3::ZERO);
    assert!(!world.view_shake(Vec3::ZERO).is_still());
}

#[test]
fn a_breaking_model_shakes_the_view_near_it_and_the_shake_dies_down() {
    let mut world = GameplayWorld::new();
    let params = ShakingParams {
        hot_spot: 5.0,
        fall_off: 30.0,
        damping: 5.0,
        y_intensity: 0.1,
        y_freq: 7.0,
        ..ShakingParams::default()
    };
    world.shake_from(Vec3::new(10.0, 0.0, 0.0), params);
    world.think_triggers(0.04, Vec3::ZERO);
    assert!(!world.view_shake(Vec3::ZERO).is_still());
    assert!(
        world.view_shake(Vec3::new(500.0, 0.0, 0.0)).is_still(),
        "too far"
    );
    assert_eq!(world.burst_shake_count(), 1);
    world.think_triggers(3.0, Vec3::ZERO);
    assert_eq!(
        world.burst_shake_count(),
        0,
        "dropped once it has died down"
    );
    assert!(world.view_shake(Vec3::ZERO).is_still());
}
