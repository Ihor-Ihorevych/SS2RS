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
    assert!(memory.assign(None, request(simba, Rank::Seen, 0.0)));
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
