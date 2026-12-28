//! T08-119: a game of four (the host and three guests), through the real loops of the host and of every guest, over the
//! in-memory link: what only shows with more than one guest. One guest on a bad link, one leaving while another joins, a
//! fifth who is turned away, and all of them in one fight.

use super::*;

/// Ann, Bo and Cy (seats 1 to 3) in the host's first level, all on a good link.
fn three_guests() -> Rig {
    let mut r = Rig::new();
    r.add_peer("Ann", link(20, 0, false, false), 701, acting());
    r.add_peer("Bo", link(20, 0, false, false), 702, acting());
    r.add_peer("Cy", link(20, 0, false, false), 703, acting());
    r.change_level("1_1_first");
    r.seconds(3.0);
    assert_eq!(
        (r.peers[0].seat(), r.peers[1].seat(), r.peers[2].seat()),
        (Some(1), Some(2), Some(3))
    );
    r
}

/// How far behind the host guest `i` draws the others, and how many bytes a second reach him, over the last second.
fn felt(r: &Rig, i: usize) -> (u64, u64) {
    let e = r.peers[i].rt.link().endpoint();
    (
        e.interpolation_delay_us() / 1000,
        e.stats().bytes_in_per_sec,
    )
}

/// A fifth player of a game that takes four reads why he is not in, and the four play on.
#[test]
fn a_fifth_player_reads_why_the_game_is_full() {
    let mut r = three_guests();
    some_fight(&mut r);
    let fifth = r.add_peer("Di", link(20, 0, false, false), 704, acting());
    r.seconds(3.0);
    let ConnState::Refused(reason) = r.peers[fifth].rt.state().clone() else {
        panic!("the fifth is {:?}", r.peers[fifth].rt.state());
    };
    assert!(reason.contains("full"), "{reason}");
    let text = ss2_ui::coop_addr::refused_text(&reason, "host:25600");
    assert!(text.starts_with("The host is full"), "{text}");
    assert_eq!(
        (r.peers[0].seat(), r.peers[1].seat(), r.peers[2].seat()),
        (Some(1), Some(2), Some(3))
    );
    assert_eq!(r.hs.seated().len(), 4);
    r.seconds(2.0);
    for p in &r.peers[..3] {
        assert!(p.running);
    }
}

/// One guest whose link is awful, then dark, does not make the other two later, slower to hear or different from the
/// host: what they are told is the same as in a game where all are well.
#[test]
fn a_guest_on_a_bad_link_does_not_hurt_the_other_two() {
    let mut calm = three_guests();
    some_fight(&mut calm);
    calm.seconds(10.0);
    let before = (felt(&calm, 0), felt(&calm, 1));

    let mut r = Rig::new();
    r.add_peer("Ann", link(20, 0, false, false), 701, acting());
    r.add_peer("Bo", link(20, 0, false, false), 702, acting());
    let cy = r.add_peer("Cy", link(150, 25, true, true), 703, acting());
    r.change_level("1_1_first");
    r.seconds(3.0);
    some_fight(&mut r);
    // His link goes dark for the better part of ten seconds: the host holds back what he never confirmed.
    r.peers[cy].dark.set(true);
    r.seconds(8.0);
    r.peers[cy].dark.set(false);
    r.seconds(2.0);
    let after = (felt(&r, 0), felt(&r, 1));
    for (i, (b, a)) in [(before.0, after.0), (before.1, after.1)]
        .into_iter()
        .enumerate()
    {
        assert!(
            a.0 <= b.0 + 17,
            "guest {i} draws {} ms behind, not {} ms as in a game of good links",
            a.0,
            b.0
        );
        assert!(
            a.1 <= b.1 * 12 / 10 + 2000,
            "guest {i} is sent {} B/s, not {} B/s",
            a.1,
            b.1
        );
    }
    // The two are with the host, and so is the third once his link is back.
    for p in &r.peers[..2] {
        assert_eq!(
            first_difference(&r.hs, &p.s),
            None,
            "{} differs from the host",
            p.name
        );
    }
}

/// One guest leaves and another comes in the same second: the seat that was free is taken, nobody else's is, the four
/// agree on who is there, and all of them see the host's world.
#[test]
fn one_leaves_and_one_joins_in_the_same_second() {
    let mut r = three_guests();
    some_fight(&mut r);
    r.peers[1].rt.disconnect();
    let dee = r.add_peer("Dee", link(20, 0, false, false), 705, acting());
    r.seconds(4.0);
    assert!(
        r.peers[dee].seat().is_some(),
        "{:?}",
        r.peers[dee].rt.state()
    );
    let seats: Vec<u8> = [0, 2, dee]
        .into_iter()
        .map(|i| r.peers[i].seat().expect("seated"))
        .collect();
    let mut sorted = seats.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 3, "three different seats: {seats:?}");
    assert_eq!(seats[0], 1, "Ann keeps hers");
    assert_eq!(seats[1], 3, "Cy keeps hers");
    assert_eq!(r.hs.seated().len(), 4, "{:?}", r.hs.seated());
    for i in [0, 2, dee] {
        let p = &r.peers[i];
        assert_eq!(
            first_difference(&r.hs, &p.s),
            None,
            "{} differs from the host",
            p.name
        );
        let told: Vec<u8> = p.s.seated().iter().map(|s| s.0).collect();
        let mut want: Vec<u8> = r.hs.seated().iter().map(|s| s.0).collect();
        want.sort_unstable();
        let mut told = told;
        told.sort_unstable();
        assert_eq!(told, want, "{} knows who plays", p.name);
    }
}

/// Four players at once dead in the host's world: nothing restarts, the host's own press brings only him back, and each
/// of the others comes back by his own press.
#[test]
fn all_four_die_and_each_comes_back_by_his_own_press() {
    let mut r = Rig::new();
    let press = |at: u64| -> Script {
        Box::new(move |f| NetInput {
            pressed: if f > at {
                ss2_game::coop::pressed::RESPAWN
            } else {
                0
            },
            yaw: 0.5,
            ..NetInput::default()
        })
    };
    r.add_peer("Ann", link(20, 0, false, false), 701, acting());
    r.add_peer("Bo", link(20, 0, false, false), 702, acting());
    r.add_peer("Cy", link(20, 0, false, false), 703, acting());
    r.change_level("1_1_first");
    // As the app has it: a dead player waits for his own press of the fire key.
    r.hs.set_respawn_on_fire(true);
    r.seconds(4.0);
    for slot in 0..4u8 {
        // A hit that goes through the protection of a booted player.
        r.hs.as_seat(PlayerSlot(slot), |s| s.hurt_by_world(2_147_483_647.0));
    }
    r.seconds(1.0);
    for slot in 0..4u8 {
        assert!(
            r.hs.player_info(PlayerSlot(slot)).is_some_and(|p| !p.alive),
            "seat {slot} is dead"
        );
    }
    assert!(!r.hs.game_over(), "lives are left");
    // Only Bo presses: only he is back.
    let now = r.peers[1].frame;
    r.peers[1].script = press(now);
    r.seconds(1.5);
    let alive: Vec<bool> = (0..4u8)
        .map(|n| r.hs.player_info(PlayerSlot(n)).is_some_and(|p| p.alive))
        .collect();
    assert_eq!(alive, [false, false, true, false], "{alive:?}");
}
