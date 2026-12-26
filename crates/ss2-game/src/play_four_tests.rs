//! T08-119: a team of four (the host and three guests), which nothing but the tool of `campaign_guest_tests` had met: where
//! the seats stand, what a death of one, two, three or all of them does, and how hard the enemies are for four.

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop::{NetInput, PlayerSlot};
use crate::damage::{Damage, Dealer};
use crate::play::{PlayInput, PlaySession};
use crate::projectile::DamageType;
use crate::rules::GameMode as _;

const DT: f32 = 1.0 / 60.0;

/// A host and `guests` more seats in the test room, past the protection of a booted seat.
fn team_of(guests: u8) -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    for slot in 1..=guests {
        assert!(s.seat_player(PlayerSlot(slot), &format!("Guest{slot}")));
    }
    let idle: Vec<_> = (1..=guests)
        .map(|n| (PlayerSlot(n), NetInput::default()))
        .collect();
    for _ in 0..200 {
        s.step_seats(&idle, DT);
    }
    s
}

fn kill(s: &mut PlaySession) {
    s.spawn_protection = 0.0;
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn alive(s: &PlaySession, slot: u8) -> bool {
    s.player_info(PlayerSlot(slot)).is_some_and(|p| p.alive)
}

/// Each seat dies and is brought back once, the way his own press of the fire key does it.
fn die_and_come_back(s: &mut PlaySession, slot: u8) {
    s.as_player(PlayerSlot(slot), |s| {
        kill(s);
        s.respawn_in_team();
    });
}

/// Four players that come into a level stand a body's width apart: nobody is in another, so that the first step is not a
/// shove and nobody is hidden behind a friend.
#[test]
fn four_players_start_apart() {
    let s = team_of(3);
    let feet: Vec<Vec3> = (0..4)
        .map(|n| s.player_info(PlayerSlot(n)).expect("seated").feet)
        .collect();
    for (i, a) in feet.iter().enumerate() {
        for (j, b) in feet.iter().enumerate().skip(i + 1) {
            let flat = Vec3::new(a.x - b.x, 0.0, a.z - b.z).length();
            assert!(flat > 0.9, "seats {i} and {j} stand {flat:.2} m apart");
        }
    }
}

/// The team is over when each of the four has used his lives, not before; one with lives left plays on while the
/// others lie dead, and the chapter is not started again by any of the deaths.
#[test]
fn a_team_of_four_is_over_when_all_four_are_out_of_lives() {
    let mut s = team_of(3);
    let max = s.game_mode_mut().rules().max_lives();
    for slot in 0..3u8 {
        for _ in 0..max {
            die_and_come_back(&mut s, slot);
        }
        s.as_player(PlayerSlot(slot), kill);
        assert!(
            s.as_player(PlayerSlot(slot), |s| s.seat_out()) == Some(true),
            "seat {slot} has no life left"
        );
        assert!(!s.game_over(), "seat 3 still has all of his");
    }
    s.as_player(PlayerSlot(3), |s| {
        for _ in 0..max {
            kill(s);
            s.respawn_in_team();
        }
        kill(s);
    });
    assert!(s.game_over());
}

/// The host dies while two guests lie dead: the one guest who lives goes on, nobody is brought back by a world that
/// starts again, and each of the three comes back alone with his own press, where he fell.
#[test]
fn the_host_dies_while_two_guests_are_down() {
    let mut s = team_of(3);
    for slot in [1u8, 2] {
        s.as_player(PlayerSlot(slot), |s| {
            kill(s);
            s.ask_respawn();
        });
    }
    s.as_player(PlayerSlot(0), |s| {
        kill(s);
        s.ask_respawn();
    });
    assert!(!alive(&s, 0) && !alive(&s, 1) && !alive(&s, 2));
    assert!(alive(&s, 3), "the fourth plays on");
    assert!(!s.game_over(), "lives are left");
    let died_at: Vec<Vec3> = (0..3)
        .map(|n| s.player_info(PlayerSlot(n)).unwrap().feet)
        .collect();
    for slot in 0..3u8 {
        s.as_player(PlayerSlot(slot), |s| {
            assert!(
                s.respawn_due && !s.return_pending,
                "seat {slot} comes back alone"
            );
            s.respawn_in_team();
        });
    }
    for slot in 0..3u8 {
        let p = s.player_info(PlayerSlot(slot)).unwrap();
        assert!(p.alive, "seat {slot} is back");
        assert!(
            (p.feet - died_at[usize::from(slot)]).length() < 1.0,
            "seat {slot} is back where he fell"
        );
    }
}

/// All four fall in the same tick: nothing starts the chapter again and nobody is out of lives; each comes back with his
/// own press.
#[test]
fn all_four_dying_at_once_is_not_the_end() {
    let mut s = team_of(3);
    for slot in 0..4u8 {
        s.as_player(PlayerSlot(slot), |s| {
            kill(s);
            s.ask_respawn();
        });
    }
    assert!((0..4).all(|n| !alive(&s, n)));
    assert!(!s.game_over());
    for slot in 0..4u8 {
        s.as_player(PlayerSlot(slot), |s| {
            assert!(s.respawn_due && !s.return_pending && !s.seat_out());
            s.respawn_in_team();
        });
    }
    assert!((0..4).all(|n| alive(&s, n)));
}

/// The enemies take less of each hit with more players, as the original's formula has it (half a step more for each player
/// past the first, `docs/COOP_RULES.md`), up to the eight a host may set.
#[test]
fn enemies_are_tougher_for_four_by_the_original_s_rule() {
    let rules = crate::coop_rules::CoopRules::ORIGINAL;
    let t = |n: u8| rules.enemy_toughness(n);
    assert!((t(1) - 1.0).abs() < 1e-6);
    assert!((t(2) - 1.5).abs() < 1e-6);
    assert!(
        (t(4) - 2.5).abs() < 1e-6,
        "each hit of four takes 40 per cent of what it takes alone"
    );
    assert!((t(8) - 4.5).abs() < 1e-6);
}
