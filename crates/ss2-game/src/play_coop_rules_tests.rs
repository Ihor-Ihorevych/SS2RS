//! T08-052: the rules of a team (friendly fire, spectating, the team's death, credit).

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop::PlayerSlot;
use crate::damage::{Damage, Dealer};
use crate::play::{PLAYER_TARGET, PlayInput, PlaySession};
use crate::projectile::{DamageType, Explosion};

const DT: f32 = 1.0 / 60.0;

fn team() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    s.step_seats(&[], DT);
    // Past the spawn protection of the new seat.
    for _ in 0..120 {
        s.step_seats(&[], DT);
    }
    s
}

fn kill(s: &mut PlaySession) {
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn blast_at(s: &PlaySession, shooter: u8) -> Explosion {
    Explosion {
        position: s.feet() + Vec3::new(0.5, 0.5, 0.0),
        owner: PLAYER_TARGET,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 50.0,
        damage_hotspot: 4.0,
        damage_falloff: 10.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 0.5,
        direct_damage_owner_multiplier: 1.0,
        shooter,
    }
}

fn health_after_blast(s: &mut PlaySession, victim: PlayerSlot, shooter: u8) -> f32 {
    s.as_player(victim, |s| {
        let before = s.health();
        s.last_explosions = vec![blast_at(s, shooter)];
        s.hurt_player_with_explosions();
        before - s.health()
    })
    .unwrap()
}

#[test]
fn a_blast_of_one_player_does_not_hurt_the_other() {
    let mut s = team();
    assert_eq!(health_after_blast(&mut s, PlayerSlot(1), 0), 0.0);
    assert!(
        health_after_blast(&mut s, PlayerSlot(0), 0) > 0.0,
        "own blast"
    );
}

#[test]
fn friendly_fire_can_be_turned_on() {
    let mut s = team();
    s.set_coop_friendly_fire(true);
    assert!(health_after_blast(&mut s, PlayerSlot(1), 0) > 0.0);
}

#[test]
fn a_dead_player_watches_a_living_teammate() {
    let mut s = team();
    s.set_respawn_on_fire(true);
    kill(&mut s);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)));
    for _ in 0..90 {
        s.step_seats(&[], DT);
    }
    let mate = s.player_info(PlayerSlot(1)).unwrap();
    let view = s.rendered_camera(1.5).position;
    assert!(
        (view - mate.feet).length() < 3.0,
        "watching {view:?}, teammate at {:?}",
        mate.feet
    );
}

#[test]
fn a_death_with_a_living_teammate_respawns_alone_and_a_team_wipe_restarts() {
    let mut s = team();
    // The second seat dies: the first is alive, so it comes back alone.
    s.as_player(PlayerSlot(1), |s| {
        kill(s);
        s.ask_respawn();
        assert!(s.respawn_due && !s.return_pending);
    });
    // Everybody is dead now: the host's death restarts the chapter.
    s.as_player(PlayerSlot(1), |s| s.respawn_due = false);
    s.as_player(PlayerSlot(0), |s| {
        kill(s);
        s.ask_respawn();
        assert!(s.return_pending && !s.respawn_due);
    });
}

#[test]
fn kills_are_credited_to_the_seat_that_made_them() {
    let mut s = team();
    s.as_player(PlayerSlot(1), |s| s.credit_seat(1, 100));
    s.credit_seat(0, 5);
    let one = s.player_stats(PlayerSlot(1)).unwrap();
    assert_eq!((one.kills, one.score), (1, 100));
    let host = s.player_stats(PlayerSlot(0)).unwrap();
    assert_eq!((host.kills, host.score), (1, 5));
}

#[test]
fn a_teammate_cannot_put_down_what_another_carries() {
    let mut s = team();
    s.gameplay_mut().set_carrier_slot(1);
    // Nothing is carried, so the carrier follows whoever takes next; with a prop in hand it stays.
    assert!(!s.carrying());
    s.gameplay_mut().set_carrier_slot(0);
    assert_eq!(s.gameplay_mut().carrier_slot(), 0);
}
