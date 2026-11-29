use super::*;

#[test]
fn single_player_durations_are_all_sixty_seconds() {
    for index in PowerUpIndex::ALL {
        assert_eq!(duration_seconds(index, false), 60.0, "{index:?}");
    }
}

#[test]
fn multiplayer_durations_match_the_spec_table() {
    // `docs/re/player-rules.md`'s own table, in `PowerUpIndex` order.
    let expected = [40.0, 20.0, 40.0, 30.0, 40.0, 30.0, 30.0];
    for (index, want) in PowerUpIndex::ALL.into_iter().zip(expected) {
        assert_eq!(duration_seconds(index, true), want, "{index:?}");
    }
}

#[test]
fn damage_multiplier_differs_by_mode() {
    assert_eq!(damage_multiplier(false), 4.0);
    assert_eq!(damage_multiplier(true), 2.5);
}

#[test]
fn a_fresh_set_of_timers_has_nothing_active() {
    let timers = PowerUpTimers::new();
    for index in PowerUpIndex::ALL {
        assert!(!timers.is_active(index, 0.0));
        assert_eq!(timers.seconds_left(index, 0.0), None);
    }
    assert!(timers.active(0.0).is_empty());
}

#[test]
fn a_pickup_activates_its_own_timer_for_its_own_duration_only() {
    let mut timers = PowerUpTimers::new();
    timers.receive(PowerUpIndex::Speed, 10.0, false);
    assert!(timers.is_active(PowerUpIndex::Speed, 10.0));
    assert!(timers.is_active(PowerUpIndex::Speed, 69.9));
    assert_eq!(timers.seconds_left(PowerUpIndex::Speed, 10.0), Some(60.0));
    // Every other index is untouched.
    for index in PowerUpIndex::ALL {
        if index != PowerUpIndex::Speed {
            assert!(!timers.is_active(index, 10.0), "{index:?}");
        }
    }
}

#[test]
fn a_timer_expires_exactly_at_its_own_end_time() {
    let mut timers = PowerUpTimers::new();
    timers.receive(PowerUpIndex::Invulnerability, 0.0, false);
    assert!(timers.is_active(PowerUpIndex::Invulnerability, 59.999));
    assert!(!timers.is_active(PowerUpIndex::Invulnerability, 60.0));
    assert_eq!(
        timers.seconds_left(PowerUpIndex::Invulnerability, 60.0),
        None
    );
}

#[test]
fn a_second_pickup_while_active_extends_never_shortens() {
    let mut timers = PowerUpTimers::new();
    timers.receive(PowerUpIndex::Damage, 0.0, false); // ends at 60
    // Picking it up again at 50 extends the end to 110, not 60 + wasted-time nonsense.
    timers.receive(PowerUpIndex::Damage, 50.0, false);
    assert_eq!(timers.seconds_left(PowerUpIndex::Damage, 50.0), Some(60.0));
    assert!(timers.is_active(PowerUpIndex::Damage, 109.9));
    assert!(!timers.is_active(PowerUpIndex::Damage, 110.0));
}

#[test]
fn a_later_pickup_whose_own_end_would_be_earlier_never_shortens_the_timer() {
    let mut timers = PowerUpTimers::new();
    // Deathmatch score (duration 40) picked up first at t=0: ends at 40.
    timers.receive(PowerUpIndex::Score, 0.0, true);
    assert_eq!(timers.seconds_left(PowerUpIndex::Score, 0.0), Some(40.0));
    // A single-player pickup of the same index at t=35 would end at 95 (later) — kept.
    timers.receive(PowerUpIndex::Score, 35.0, false);
    assert_eq!(timers.seconds_left(PowerUpIndex::Score, 35.0), Some(60.0));
    // A deathmatch pickup at t=90, ending at 130, is later still than the stored 95 — kept, the
    // rule only ever moves the end time forward, both bigger and smaller `duration` steps.
    timers.receive(PowerUpIndex::Score, 90.0, true);
    assert_eq!(timers.seconds_left(PowerUpIndex::Score, 90.0), Some(40.0));
    assert!(timers.is_active(PowerUpIndex::Score, 129.9));
    assert!(!timers.is_active(PowerUpIndex::Score, 130.0));
}

#[test]
fn active_lists_only_the_running_timers_with_their_own_remaining_time() {
    let mut timers = PowerUpTimers::new();
    timers.receive(PowerUpIndex::Strength, 0.0, false);
    timers.receive(PowerUpIndex::Invisibility, 0.0, false);
    let active = timers.active(10.0);
    assert_eq!(active.len(), 2);
    assert!(active.contains(&(PowerUpIndex::Strength, 50.0)));
    assert!(active.contains(&(PowerUpIndex::Invisibility, 50.0)));
}

#[test]
fn a_non_finite_now_is_never_active_and_never_poisons_the_timer() {
    let mut timers = PowerUpTimers::new();
    timers.receive(PowerUpIndex::Jump, f32::NAN, false);
    assert!(
        !timers.is_active(PowerUpIndex::Jump, 0.0),
        "NaN pickup ignored"
    );
    timers.receive(PowerUpIndex::Jump, 0.0, false);
    assert!(!timers.is_active(PowerUpIndex::Jump, f32::NAN));
    assert_eq!(timers.seconds_left(PowerUpIndex::Jump, f32::NAN), None);
}

#[test]
fn the_whole_sequence_is_deterministic() {
    let run = || {
        let mut timers = PowerUpTimers::new();
        let mut trace = Vec::new();
        for (t, index) in [
            (0.0, PowerUpIndex::Speed),
            (5.0, PowerUpIndex::Damage),
            (40.0, PowerUpIndex::Speed),
            (70.0, PowerUpIndex::Jump),
        ] {
            timers.receive(index, t, false);
            trace.push(timers);
        }
        trace
    };
    assert_eq!(run(), run());
}
