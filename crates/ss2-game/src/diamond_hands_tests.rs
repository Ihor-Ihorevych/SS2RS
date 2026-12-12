use super::*;

fn id(n: u32) -> EntityId {
    EntityId::new(n, 0)
}

/// A first hand, two links and the last, each beam 10 long.
fn chain() -> DiamondChain {
    let mut c = DiamondChain::default();
    let places = [
        ChainPlace::First,
        ChainPlace::Link,
        ChainPlace::Link,
        ChainPlace::Last,
    ];
    for (i, place) in places.into_iter().enumerate() {
        let n = i as u32 + 1;
        let next = (n < 4).then(|| id(n + 1));
        c.hands.insert(
            id(n),
            DiamondHand::new(id(n), place, next, 10.0 * i as f32, 10.0),
        );
    }
    c
}

fn run(c: &mut DiamondChain, seconds: f32) -> Vec<(EntityId, &'static str)> {
    let mut events = Vec::new();
    for _ in 0..(seconds * 60.0).round() as usize {
        events.extend(c.step(1.0 / 60.0));
    }
    events
}

#[test]
fn a_hand_opens_as_far_as_its_health_is_gone_at_half_a_unit_a_second() {
    let mut hand = DiamondHand::new(id(1), ChainPlace::Link, None, 0.0, 10.0);
    assert!(hand.receive_damage(250.0, false, false));
    let mut c = DiamondChain::default();
    c.hands.insert(id(1), hand);
    let events = run(&mut c, 0.5);
    assert!((c.hands[&id(1)].opened() - 0.25).abs() < 1e-3);
    assert!(events.is_empty());
    let events = run(&mut c, 1.0);
    assert_eq!(c.hands[&id(1)].opened(), 0.5);
    assert_eq!(events, vec![(id(1), "HalfOpened")], "at half open, at once");
    let events = run(&mut c, 15.0);
    assert_eq!(events, vec![(id(1), "HalfOpened")], "then every 15 s");
}

#[test]
fn kicks_and_evil_hits_do_nothing_and_health_stays_in_0_to_500() {
    let mut hand = DiamondHand::new(id(1), ChainPlace::Link, None, 0.0, 10.0);
    assert!(!hand.receive_damage(100.0, true, false));
    assert!(!hand.receive_damage(100.0, false, true));
    assert_eq!(hand.health(), 500);
    assert!(hand.receive_damage(600.0, false, false));
    assert_eq!(hand.health(), 0);
    assert!(!hand.receive_damage(10.0, false, false), "none below 0");
    assert!(
        !hand.receive_damage(-50.0, false, false),
        "nor healed once at 0"
    );
    let mut hand = DiamondHand::new(id(1), ChainPlace::Link, None, 0.0, 10.0);
    hand.receive_damage(100.0, false, false);
    hand.receive_damage(-300.0, false, false);
    assert_eq!(hand.health(), 500, "healing stops at 500");
    assert!((hand.health_ratio() - 1.0).abs() < 1e-6);
}

#[test]
fn set_health_ratio_is_not_clamped_and_closes_a_hand() {
    let mut c = chain();
    let hand = c.hands.get_mut(&id(2)).unwrap();
    hand.receive_damage(500.0, false, false);
    run(&mut c, 2.1);
    assert_eq!(c.hands[&id(2)].opened(), 1.0);
    c.hands.get_mut(&id(2)).unwrap().set_health_ratio(100.0);
    assert_eq!(c.hands[&id(2)].health(), 50_000);
    assert_eq!(c.hands[&id(2)].health_ratio(), 100.0);
    let events = run(&mut c, 2.1);
    assert!(events.contains(&(id(2), "Deactivated")));
    assert_eq!(c.hands[&id(2)].opened(), 0.0);
    // A hit brings the health back into range.
    c.hands
        .get_mut(&id(2))
        .unwrap()
        .receive_damage(10.0, false, false);
    assert_eq!(c.hands[&id(2)].health(), 500);
}

#[test]
fn the_beam_grows_along_the_open_hands_and_closes_the_circle_once() {
    let mut c = chain();
    for n in 1..=4 {
        c.hands
            .get_mut(&id(n))
            .unwrap()
            .receive_damage(500.0, false, false);
    }
    // Two seconds to open (each sends `Activated`), then the beam grows 40 a second.
    let events = run(&mut c, 2.1);
    let activated = events.iter().filter(|(_, e)| *e == "Activated").count();
    assert_eq!(activated, 4);
    let at = c.beam_length();
    run(&mut c, 0.25);
    assert!((c.beam_length() - at - 10.0).abs() < 0.01);
    let events = run(&mut c, 1.5);
    assert_eq!(c.beam_length(), 40.0);
    assert_eq!(
        events
            .iter()
            .filter(|e| **e == (id(4), "CircleClosed"))
            .count(),
        1
    );
    for n in 1..=4 {
        let beam = c.hands[&id(n)].beam().expect("shown");
        assert!((beam - 10.0).abs() < BEAM_TOLERANCE, "{beam}");
    }
    assert!(run(&mut c, 1.0).is_empty(), "only once");
}

#[test]
fn a_closed_hand_stops_the_beam_and_the_beams_behind_it_go() {
    let mut c = chain();
    for n in [1, 2, 4] {
        c.hands
            .get_mut(&id(n))
            .unwrap()
            .receive_damage(500.0, false, false);
    }
    let events = run(&mut c, 5.0);
    assert!(!events.iter().any(|(_, e)| *e == "CircleClosed"));
    assert_eq!(c.beam_length(), 20.0, "the first two hands only");
    assert_eq!(c.hands[&id(3)].beam(), None);
    assert_eq!(c.hands[&id(4)].beam(), None);
    // Only the hands the beam reached are passed.
    for fraction in [0.0, 0.49, 0.5, 0.99] {
        let pick = c.random_beam_passing(id(1), fraction).unwrap();
        assert!(pick == id(1) || pick == id(2));
    }
    assert_eq!(c.random_beam_passing(id(2), 0.0), None, "the first only");
    // Closing the second takes the beam back.
    c.hands.get_mut(&id(2)).unwrap().set_health_ratio(100.0);
    run(&mut c, 3.0);
    assert_eq!(c.beam_length(), 10.0);
    // Gone, or as good as: a beam is only reset when it changes by more than the tolerance.
    assert!(c.hands[&id(2)].beam().is_none_or(|b| b < BEAM_TOLERANCE));
}

#[test]
fn a_disabled_hand_neither_opens_nor_shows_a_beam() {
    let mut c = chain();
    for n in 1..=4 {
        let hand = c.hands.get_mut(&id(n)).unwrap();
        hand.receive_damage(500.0, false, false);
        hand.disable();
    }
    assert!(run(&mut c, 5.0).is_empty());
    assert_eq!(c.hands[&id(1)].opened(), 0.0);
    assert_eq!(c.beam_length(), 0.0);
}
