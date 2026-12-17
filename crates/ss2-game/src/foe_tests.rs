use super::*;

fn id(n: u64) -> EntityId {
    EntityId::from_u64(n)
}

fn character(n: u64, alignment: Alignment) -> Candidate {
    Candidate {
        foe: Foe::Puppet(id(n)),
        eye: Vec3::ZERO,
        position: Vec3::ZERO,
        alignment,
        kind: Kind::default(),
    }
}

fn request(foe: Foe, rank: Rank, now: f32) -> Request {
    Request {
        foe,
        rank,
        evil: true,
        allow_player: true,
        allow_non_player: true,
        now,
        delay: 0.5,
    }
}

#[test]
fn sides_decide_and_damage_may_set_the_same_side_against_itself() {
    let me = Foe::Puppet(id(1));
    let plain = Kind::default();
    let good = character(2, Alignment::Good);
    let evil = character(3, Alignment::Evil);
    let villager = character(4, Alignment::SemiNeutral);
    assert!(may_be_enemies(me, Alignment::Evil, &plain, &good, false));
    assert!(!may_be_enemies(
        me,
        Alignment::Evil,
        &plain,
        &villager,
        false
    ));
    assert!(may_be_enemies(
        me,
        Alignment::SemiNeutral,
        &plain,
        &evil,
        false
    ));
    assert!(!may_be_enemies(me, Alignment::Evil, &plain, &evil, true));

    let rogue = Kind {
        id: None,
        attacks_own: true,
    };
    assert!(may_be_enemies(me, Alignment::Evil, &rogue, &evil, true));
    assert!(!may_be_enemies(me, Alignment::Evil, &rogue, &evil, false));

    // Two of one character id never fight, whatever their sides.
    let kleer = Kind {
        id: Some("Kleer".into()),
        attacks_own: true,
    };
    let mut other = character(5, Alignment::Good);
    other.kind = kleer.clone();
    assert!(!may_be_enemies(me, Alignment::Evil, &kleer, &other, true));
}

#[test]
fn a_foe_is_replaced_only_by_a_higher_rank() {
    let mut memory = FoeMemory::default();
    let (player, simba, other) = (Foe::Player(0), Foe::Puppet(id(2)), Foe::Puppet(id(3)));
    memory.take(simba, Rank::Seen);
    assert!(!memory.assign(Some(simba), request(player, Rank::Light, 1.0)));
    assert!(memory.assign(Some(simba), request(player, Rank::Sensed, 1.0)));
    assert!(memory.assign(Some(player), request(simba, Rank::Near, 2.0)));
    // A second nearer foe waits out the interval.
    assert!(!memory.assign(Some(simba), request(other, Rank::Near, 3.5)));
    assert!(memory.assign(Some(simba), request(other, Rank::Near, 4.0)));
}

#[test]
fn an_evil_puppet_fighting_a_non_player_turns_on_its_damager() {
    let (simba, player) = (Foe::Puppet(id(2)), Foe::Player(0));
    let mut memory = FoeMemory::default();
    assert!(memory.assign(None, request(simba, Rank::Touched, 0.0)));
    assert!(memory.assign(Some(simba), request(player, Rank::Damaged, 0.0)));
    // Now it fights a player: damage by a lower rank no longer turns it.
    memory.rank = Rank::Touched;
    assert!(!memory.assign(Some(player), request(simba, Rank::Damaged, 0.0)));
    // Nor away from a hunted foe.
    let mut memory = FoeMemory::default();
    assert!(memory.assign(None, request(simba, Rank::Hunting, 0.0)));
    assert!(!memory.assign(Some(simba), request(player, Rank::Damaged, 0.0)));
}

#[test]
fn a_first_foe_of_low_rank_is_taken_after_the_reaction_delay() {
    let mut memory = FoeMemory::default();
    let (player, simba) = (Foe::Player(0), Foe::Puppet(id(2)));
    // Seen, heard or lit: it waits (the request carries a delay of 0.5 s).
    assert!(!memory.assign(None, request(player, Rank::Seen, 1.0)));
    assert_eq!(memory.pending(), Some(player));
    // The first one keeps the slot.
    assert!(!memory.assign(None, request(simba, Rank::Heard, 1.1)));
    assert_eq!(memory.pending(), Some(player));
    // Strictly after the delay.
    assert_eq!(memory.take_due(1.4), None);
    assert_eq!(memory.take_due(1.5), None);
    assert_eq!(memory.take_due(1.51), Some((player, Rank::Seen)));
    assert_eq!(memory.pending(), None);
    // A sense through walls, damage or an order does not wait.
    let mut memory = FoeMemory::default();
    assert!(memory.assign(None, request(player, Rank::Sensed, 0.0)));
    let mut memory = FoeMemory::default();
    assert!(memory.assign(None, request(player, Rank::Damaged, 0.0)));
    assert_eq!(memory.pending(), None);
}

#[test]
fn a_foe_taken_at_once_ends_the_wait() {
    let mut memory = FoeMemory::default();
    let (player, simba) = (Foe::Player(0), Foe::Puppet(id(2)));
    assert!(!memory.assign(None, request(player, Rank::Seen, 0.0)));
    assert!(memory.assign(None, request(simba, Rank::Damaged, 0.1)));
    assert_eq!(memory.pending(), None);
    assert_eq!(memory.take_due(5.0), None);
    assert_eq!(memory.last_was_player, Some(false));
}

#[test]
fn the_reaction_delay_is_the_period_times_the_difficulty() {
    use crate::foe::reaction_delay;
    assert_eq!(reaction_delay(None, 1.0), 0.5);
    assert_eq!(reaction_delay(Some(-1.0), 1.0), 0.5);
    assert_eq!(reaction_delay(Some(2.0), 1.5), 3.0);
    assert_eq!(reaction_delay(Some(0.0), 1.5), 0.0, "zero is a period");
    assert_eq!(reaction_delay(None, 0.25), 0.125);
}

#[test]
fn refused_players_are_never_assigned() {
    let mut memory = FoeMemory::default();
    let no_players = Request {
        allow_player: false,
        ..request(Foe::Player(0), Rank::Always, 0.0)
    };
    assert!(!memory.assign(None, no_players));
    assert_eq!(memory.last_was_player, None);
}

#[test]
fn the_search_goes_round_the_list() {
    let roster = Roster::new(vec![
        character(2, Alignment::Good),
        character(3, Alignment::Evil),
        character(4, Alignment::Good),
    ]);
    let me = Foe::Puppet(id(3));
    let plain = Kind::default();
    let pick =
        |last| next_candidate(&roster, me, Alignment::Evil, &plain, last, 0.0).map(|c| c.foe);
    assert_eq!(pick(None), Some(Foe::Puppet(id(2))));
    assert_eq!(pick(Some(Foe::Puppet(id(2)))), Some(Foe::Puppet(id(4))));
    assert_eq!(pick(Some(Foe::Puppet(id(4)))), Some(Foe::Puppet(id(2))));
}

#[test]
fn the_foe_manager_sleeps_by_how_near_the_nearest_foe_is() {
    use crate::foe::sleep_time;
    // The common behaviour: active range 250, threat range 10.
    assert_eq!(sleep_time(None, 250.0, 10.0), 1.0);
    assert_eq!(sleep_time(Some(300.0), 250.0, 10.0), 5.0);
    assert_eq!(sleep_time(Some(5.0), 250.0, 10.0), 0.1);
    assert!((sleep_time(Some(130.0), 250.0, 10.0) - 0.3).abs() < 1e-6);
    assert!((sleep_time(Some(250.0), 250.0, 10.0) - 0.5).abs() < 1e-6);
    // No behaviour: both ranges are 0.
    assert_eq!(sleep_time(Some(3.0), 0.0, 0.0), 5.0);
    // A threat range past the active one: 0.1 up to the active range, 5 beyond.
    assert_eq!(sleep_time(Some(100.0), 50.0, 100.0), 5.0);
    assert_eq!(sleep_time(Some(40.0), 50.0, 100.0), 0.1);
}

/// A save keeps when the foe manager looks next, and what the last look found: a loaded game
/// looks when the original would have, not at once. A save made without them loads.
#[test]
fn the_foe_managers_next_look_is_saved() {
    let memory = FoeMemory {
        look_at: Some(12.5),
        last_look: Some(true),
        ..FoeMemory::default()
    };
    let bytes = rmp_serde::to_vec_named(&memory).expect("encodes");
    let loaded: FoeMemory = rmp_serde::from_slice(&bytes).expect("decodes");
    assert_eq!(loaded, memory);

    #[derive(serde::Serialize)]
    struct Older {
        rank: Rank,
        last_tested: Option<Foe>,
    }
    let older = rmp_serde::to_vec_named(&Older {
        rank: Rank::default(),
        last_tested: None,
    })
    .expect("encodes");
    let loaded: FoeMemory = rmp_serde::from_slice(&older).expect("an older save loads");
    assert_eq!(loaded.look_at, None);
}
