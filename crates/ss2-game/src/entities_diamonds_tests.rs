use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;

fn hand(id: u32, x: f32, place: i64, next: Option<u32>, path: f64) -> Record {
    Record {
        placement: Some(Transform::from_translation([x, 0.0, 0.0])),
        ..Record::new(id, "CDiamondHandEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CDiamondHandEntity", "en_henNext", RecordValue::Ref(next))
    .member("CDiamondHandEntity", "en_cptType", RecordValue::Int(place))
    .member(
        "CDiamondHandEntity",
        "en_fPathLength",
        RecordValue::Float(path),
    )
    .member(
        "CDiamondHandEntity",
        "en_fDistanceToNext",
        RecordValue::Float(10.0),
    )
    .member(
        "CDiamondHandEntity",
        "en_fActivatedOscilatorPeriod",
        RecordValue::Float(15.0),
    )
}

/// A world with a first hand and the last one, 10 apart; their entities.
fn world() -> (GameplayWorld, EntityId, EntityId) {
    let records = vec![hand(1, 0.0, 1, Some(2), 0.0), hand(2, 10.0, 3, None, 10.0)];
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    world.collect_diamonds(None, &records, &report);
    let id = |n: usize| report.entities[n].1.expect("spawned");
    (world, id(0), id(1))
}

fn run(world: &mut GameplayWorld, seconds: f32) -> Vec<String> {
    world.set_event_log(true);
    for _ in 0..(seconds * 60.0) as usize {
        world.think_triggers(1.0 / 60.0, Vec3::splat(1.0e6));
    }
    world
        .take_event_log()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn the_hands_are_read_with_their_chain() {
    let (world, first, last) = world();
    let a = world.diamond_hand(first).expect("the first hand");
    assert_eq!(a.place, ChainPlace::First);
    assert_eq!(a.next, Some(last));
    assert_eq!(a.centre, Vec3::ZERO, "no parts: its placement");
    let b = world.diamond_hand(last).expect("the last hand");
    assert_eq!((b.place, b.path_length), (ChainPlace::Last, 10.0));
    assert_eq!(world.diamond_hand_parts(first), &[]);
}

#[test]
fn opened_hands_close_the_circle_and_the_scripts_hear_it() {
    let (mut world, first, last) = world();
    let both = [first, last];
    assert_eq!(
        world.diamond_action(&both, "SetHealthRatio", &[MacroValue::Int(0)]),
        Some(ActionOutcome::Done)
    );
    let ratio = world.diamond_call(&MacroValue::Entity(first), "GetHealthRatio", &[]);
    assert_eq!(ratio, Some(MacroValue::Float(0.0)));
    let events = run(&mut world, 3.0);
    assert_eq!(events.iter().filter(|e| *e == "Activated").count(), 2);
    assert_eq!(events.iter().filter(|e| *e == "CircleClosed").count(), 1);
    assert_eq!(world.diamond_beam_length(), 20.0);
    let pick = world.diamond_call(
        &MacroValue::Entity(first),
        "GetRandomBeamPassingDiamond",
        &[],
    );
    assert!(matches!(pick, Some(MacroValue::Entity(e)) if both.contains(&e)));
    let not_first = world.diamond_call(
        &MacroValue::Entity(last),
        "GetRandomBeamPassingDiamond",
        &[],
    );
    assert_eq!(not_first, Some(MacroValue::Null));
}

#[test]
fn disabled_hands_stay_shut() {
    let (mut world, first, last) = world();
    let both = [first, last];
    world.diamond_action(&both, "Disable", &[]);
    world.diamond_action(&both, "SetHealthRatio", &[MacroValue::Float(0.0)]);
    assert!(run(&mut world, 3.0).iter().all(|e| e != "Activated"));
    assert!(world.diamond_hand(first).expect("a hand").disabled());
    // Not every target a hand: not for this module.
    assert_eq!(
        world.diamond_action(&[first, EntityId::new(99, 0)], "Disable", &[]),
        None
    );
}

#[test]
fn a_co_op_player_sees_the_hands_and_beams_of_the_host() {
    let (mut host, first, last) = world();
    let mut client = host.clone();
    host.diamond_action(&[first], "SetHealthRatio", &[MacroValue::Int(0)]);
    host.diamond_action(&[last], "SetHealthRatio", &[MacroValue::Float(0.75)]);
    run(&mut host, 3.0);
    assert_eq!(client.diamond_opened(first), Some(0.0));
    let drawn = client.items_revision();
    client.replica_apply(&host.replica_capture());
    assert_eq!(client.diamond_opened(first), Some(1.0));
    assert_eq!(client.diamond_opened(last), Some(0.25));
    assert_eq!(client.diamond_hand(first).unwrap().beam(), Some(10.0));
    assert_ne!(client.items_revision(), drawn, "the beam is drawn anew");
}

#[test]
fn the_glow_shows_which_crystal_is_next() {
    let (mut world, first, last) = world();
    let waiting = |w: &GameplayWorld| w.diamonds.chain.waiting();
    run(&mut world, 0.1);
    assert_eq!(waiting(&world), [first]);
    world.diamond_action(&[first], "SetHealthRatio", &[MacroValue::Int(0)]);
    // Open after 2 s; the beam then takes a quarter of a second to the last one.
    run(&mut world, 2.1);
    assert_eq!(waiting(&world), [], "the beam is on its way");
    run(&mut world, 1.0);
    assert_eq!(waiting(&world), [last]);

    let mut client = world.clone();
    client.replica_apply(&world.replica_capture());
    assert_eq!(waiting(&client), [last]);
    world.diamond_action(&[first, last], "Disable", &[]);
    client.replica_apply(&world.replica_capture());
    assert_eq!(waiting(&client), []);
    let hand = client.diamond_hand(first).unwrap();
    assert!(hand.disabled() && hand.beam().is_none());
}
