//! T08-052: the rules of a team (friendly fire, spectating, the team's death, credit).

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop::{CoopReplica as _, NetInput, PlayerSlot};
use crate::damage::{Damage, Dealer};
use crate::play::{DeathCause, PLAYER_TARGET, PlayInput, PlaySession};
use crate::projectile::{DamageType, Explosion};
use crate::rules::GameMode as _;

const DT: f32 = 1.0 / 60.0;

fn team() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    // Past the spawn protection of the new seat: it runs from his first action.
    s.step_seats(&[(PlayerSlot(1), NetInput::default())], DT);
    for _ in 0..200 {
        s.step_seats(&[], DT);
    }
    s
}

fn kill(s: &mut PlaySession) {
    // A player just booted is protected (T09-816): these tests are about what follows a death.
    s.spawn_protection = 0.0;
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn blast_at(s: &PlaySession, shooter: u8) -> Explosion {
    Explosion {
        push: None,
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

/// T08-160: on Tourist and Easy a player waves off his own explosion, and only his own.
#[test]
fn an_easy_game_waves_off_a_players_own_blast_and_not_a_teammates() {
    let mut s = team();
    s.set_coop_friendly_fire(true);
    s.set_difficulty(crate::difficulty::Difficulty::Easy);
    let mut hurt_by = |shooter: u8| {
        s.as_player(PlayerSlot(1), |s| {
            let before = s.health();
            // A rocket's own damage is an impact; its blast is an explosion (T09-943).
            s.last_explosions = vec![Explosion {
                damage_type: DamageType::Impact,
                ..blast_at(s, shooter)
            }];
            s.hurt_player_with_explosions();
            before - s.health()
        })
        .unwrap()
    };
    assert_eq!(hurt_by(1), 0.0, "his own");
    assert!(hurt_by(0) > 0.0, "a teammate's");
}

#[test]
fn a_dead_player_watches_a_living_teammate() {
    let mut s = team();
    s.set_respawn_on_fire(true);
    s.as_player(PlayerSlot(1), |s| {
        s.walker.position += Vec3::X * 3.0;
        s.step_seats(&[], 0.0);
    });
    assert_eq!(s.ears().position, s.camera().position, "alive");
    kill(&mut s);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)));
    assert_eq!(s.ears().position, s.camera().position, "not watching yet");
    for _ in 0..90 {
        s.step_seats(&[], DT);
    }
    let mate = s.player_info(PlayerSlot(1)).unwrap();
    // T06-092: and hears what that one hears.
    let eyes = s.as_player(PlayerSlot(1), |s| s.camera()).unwrap();
    assert_eq!(s.ears().position, eyes.position);
    assert!((s.ears().position - s.camera().position).length() > 1.0);
    let view = s.rendered_camera(1.5).position;
    assert!(
        (view - mate.feet).length() < 6.0,
        "watching {view:?}, teammate at {:?}",
        mate.feet
    );
}

/// T08-186: a co-op host draws a walking teammate on between the ticks; the camera of a dead host who watches him goes along.
#[test]
fn the_camera_behind_a_watched_teammate_is_drawn_on_with_his_body() {
    let mut s = team();
    s.set_respawn_on_fire(true);
    kill(&mut s);
    let mate = PlayerSlot(1);
    let walk = NetInput {
        movement: [0, 0, 127],
        ..NetInput::default()
    };
    for _ in 0..90 {
        s.step_seats(&[], DT);
    }
    for _ in 0..20 {
        s.step_seats(&[(mate, walk)], DT);
    }
    assert_eq!(s.spectated_slot(), Some(mate));
    let mut seen = |ahead| {
        s.set_view_ahead(ahead);
        let body = s.as_player(mate, |s| s.body_placement().0).unwrap();
        (body, s.rendered_camera(1.5).position)
    };
    let (body, view) = seen(0.0);
    let (body_on, view_on) = seen(0.01);
    assert!((body_on - body).length() > 0.02, "he walks");
    assert!(
        ((view_on - view) - (body_on - body)).length() < 1e-3,
        "{view} to {view_on}, {body} to {body_on}"
    );
}

#[test]
fn a_death_respawns_that_player_alone_even_when_everybody_lies_dead() {
    let mut s = team();
    // The second seat dies: the first is alive, so it comes back alone.
    s.as_player(PlayerSlot(1), |s| {
        kill(s);
        s.ask_respawn();
        assert!(s.respawn_due && !s.return_pending);
    });
    // Everybody is dead now (T08-023b): as in the original's networked game, nothing resets the
    // world; each player comes back alone, where his own fire press asks.
    s.as_player(PlayerSlot(0), |s| {
        kill(s);
        s.ask_respawn();
        assert!(s.respawn_due && !s.return_pending);
    });
    assert!(!s.game_over(), "lives are left");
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

// ---- T08-055: lives, scripts and the replica ------------------------------------------------

#[test]
fn lives_are_the_seats_own_and_a_team_is_over_when_all_are_out() {
    let mut s = team();
    let max = s.game_mode_mut().rules().max_lives();
    // The host spends every life; the seat after the last one stays dead.
    for _ in 0..max {
        s.as_player(PlayerSlot(0), |s| {
            kill(s);
            assert!(s.respawn_due && !s.seat_out());
            s.respawn_in_team();
        });
    }
    s.as_player(PlayerSlot(0), |s| {
        kill(s);
        assert!(s.seat_out() && !s.respawn_due, "out of lives: no respawn");
    });
    // The other seat has all its lives, so it is not out; with the host's body lying dead its
    // fall does not restart the chapter either.
    s.as_player(PlayerSlot(1), |s| {
        assert!(!s.seat_out());
        kill(s);
        assert!(s.respawn_due && !s.return_pending && !s.seat_out());
        s.respawn_in_team();
    });
    assert!(!s.game_over());
    // Spent too: now the team is over.
    s.as_player(PlayerSlot(1), |s| {
        for _ in 1..max {
            kill(s);
            s.respawn_in_team();
        }
        kill(s);
        assert!(s.seat_out());
    });
    assert!(s.game_over());
}

#[test]
fn a_script_hit_lands_on_the_seat_it_names() {
    let mut s = team();
    let before = |s: &mut PlaySession, slot| s.as_player(PlayerSlot(slot), |s| s.health()).unwrap();
    let (a, b) = (before(&mut s, 0), before(&mut s, 1));
    s.gameplay_mut().boss_kicks_player(1, 30.0, Vec3::ZERO);
    s.step_seats(&[], DT);
    assert_eq!(before(&mut s, 0), a, "the host is not hurt");
    assert!(before(&mut s, 1) < b, "the named seat is");
}

#[test]
fn the_dead_flag_and_the_stats_of_a_seat_reach_the_replica() {
    use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
    let mut host = team();
    host.credit_seat(1, 40);
    host.as_player(PlayerSlot(1), kill);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut client = PlaySession::new(room, physics);
    client.become_replica(PlayerSlot(1));
    apply_snapshot(&mut client, 5, 0, &bytes);
    let stats = client.player_stats(PlayerSlot(1)).unwrap();
    assert_eq!((stats.kills, stats.score, stats.deaths), (1, 40, 1));
    assert!(!client.player_info(PlayerSlot(1)).unwrap().alive);
    // The client's own seat lies dead and the host's lives: its camera follows the host.
    assert_eq!(client.spectated_slot(), Some(PlayerSlot(0)));
}

// T08-061: choosing whom a dead player watches.

fn team_of_three() -> PlaySession {
    let mut s = team();
    assert!(s.seat_player(PlayerSlot(2), "Three"));
    s.step_seats(&[(PlayerSlot(2), NetInput::default())], DT);
    for _ in 0..200 {
        s.step_seats(&[], DT);
    }
    s
}

fn press(s: &mut PlaySession, alt_fire: bool, jump: bool) {
    let down = PlayInput {
        alt_fire,
        jump,
        ..PlayInput::default()
    };
    s.update(&down, DT);
    s.update(&PlayInput::default(), DT);
}

#[test]
fn secondary_fire_and_jump_cycle_the_living_teammates() {
    let mut s = team_of_three();
    s.set_respawn_on_fire(true);
    kill(&mut s);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)));
    press(&mut s, true, false);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(2)));
    press(&mut s, true, false);
    assert_eq!(
        s.spectated_slot(),
        Some(PlayerSlot(1)),
        "wraps, skipping me"
    );
    press(&mut s, false, true);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(2)), "previous wraps");
    // Held keys do not cycle again.
    let held = PlayInput {
        alt_fire: true,
        ..PlayInput::default()
    };
    s.update(&held, DT);
    s.update(&held, DT);
    s.update(&held, DT);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)));
}

#[test]
fn a_watched_teammate_who_dies_moves_the_view_to_the_next_living_one() {
    let mut s = team_of_three();
    s.set_respawn_on_fire(true);
    kill(&mut s);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)));
    s.update(&PlayInput::default(), DT);
    s.as_player(PlayerSlot(1), kill);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(2)));
    s.as_player(PlayerSlot(2), kill);
    assert_eq!(s.spectated_slot(), None, "nobody alive: the death view");
}

#[test]
fn the_choice_is_forgotten_when_the_player_is_alive_again() {
    let mut s = team_of_three();
    s.set_respawn_on_fire(true);
    kill(&mut s);
    press(&mut s, true, false);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(2)));
    s.respawn_in_team();
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.spectated_slot(), None);
    kill(&mut s);
    assert_eq!(s.spectated_slot(), Some(PlayerSlot(1)), "a fresh start");
}

#[test]
fn a_lone_player_has_nobody_to_watch_and_the_keys_do_nothing() {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.set_respawn_on_fire(true);
    kill(&mut s);
    press(&mut s, true, true);
    assert_eq!(s.spectated_slot(), None);
}

#[test]
fn a_second_seat_changes_the_strength_and_the_multiplier_the_world_is_given_and_one_does_not() {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    // One player: the health of a new enemy is the difficulty's alone and the strength is 1.
    let solo = s.effective_difficulty().enemy_health(1000);
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    assert_eq!(
        s.effective_difficulty().enemy_health(1000),
        solo,
        "the enemy's health is not scaled at spawn any more"
    );
    let rules = s.game_mode().rules();
    assert_eq!(rules.coop_enemy_strength(2).players, 2);
    assert!((rules.coop_enemy_strength(2).multiplier() - 1.0 / 1.5).abs() < 1e-6);
    assert!((rules.coop_enemy_strength(1).multiplier() - 1.0).abs() < f32::EPSILON);
    assert_eq!(rules.enemy_multiplier(2), 1, "the defaults add no enemies");
}

#[test]
fn a_dead_player_comes_back_where_he_died_with_a_teammate_alive() {
    let mut s = team();
    let slot = PlayerSlot(1);
    let fell_at = s.player_info(slot).unwrap().feet;
    s.as_player(slot, |s| {
        kill(s);
        s.ask_respawn();
        s.respawn_in_team();
    });
    let now = s.player_info(slot).unwrap();
    assert!(now.alive);
    assert!(
        (now.feet - fell_at).length() < 0.01,
        "{:?} vs {fell_at:?}",
        now.feet
    );
}

// ---- T08-023b: friendly fire for direct shots, extra lives, a team out of lives ---------------

fn pellet_at(s: &mut PlaySession, victim: PlayerSlot) -> crate::weapon_fire::FireOutcome {
    let feet = s.as_player(victim, |s| s.feet()).unwrap();
    let origin = feet + Vec3::new(-5.0, 1.0, 0.0);
    crate::weapon_fire::FireOutcome {
        hitscan: vec![crate::hitscan::HitscanHit {
            pellet: 0,
            origin,
            direction: Vec3::X,
            point: origin + Vec3::X * 100.0,
            distance: 100.0,
            target: None,
            killed: false,
            thick: None,
        }],
        pellet_damage: Some((10.0, DamageType::Bullet)),
        ..crate::weapon_fire::FireOutcome::default()
    }
}

fn health_of(s: &mut PlaySession, slot: PlayerSlot) -> f32 {
    s.as_player(slot, |s| s.health()).unwrap()
}

#[test]
fn a_pellet_of_one_player_hurts_the_other_only_with_friendly_fire() {
    let mut s = team();
    let outcome = pellet_at(&mut s, PlayerSlot(1));
    let before = health_of(&mut s, PlayerSlot(1));
    s.hurt_seats_with_pellets(&outcome);
    assert_eq!(health_of(&mut s, PlayerSlot(1)), before, "off by default");
    s.set_coop_friendly_fire(true);
    s.hurt_seats_with_pellets(&outcome);
    assert!(health_of(&mut s, PlayerSlot(1)) < before, "on: it hurts");
    assert_eq!(s.active, PlayerSlot(0), "the shooter is not hurt");
}

/// T10-077: the seat remembers what it died of, for the list of the team's deaths.
#[test]
fn a_death_knows_what_it_was_of() {
    let hit = |damage_type, dealer| Damage {
        amount: 1.0e6,
        damage_type,
        dealer,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    let own = Dealer::Puppet(crate::play::PLAYER_TARGET);
    let enemy = Dealer::Puppet(crate::projectile::TargetId(77));
    for (damage, from, cause) in [
        (
            hit(DamageType::Falling, Dealer::World),
            None,
            DeathCause::Fall,
        ),
        (
            hit(DamageType::Abyss, Dealer::World),
            None,
            DeathCause::Abyss,
        ),
        (hit(DamageType::Cold, Dealer::World), None, DeathCause::Cold),
        (hit(DamageType::Bullet, enemy), None, DeathCause::Other),
        (
            hit(DamageType::Unset, Dealer::World),
            None,
            DeathCause::Other,
        ),
        (hit(DamageType::Explosion, own), None, DeathCause::Own),
        (
            hit(DamageType::Explosion, own),
            Some(PlayerSlot(0)),
            DeathCause::Player(PlayerSlot(0)),
        ),
    ] {
        let mut s = team();
        s.as_player(PlayerSlot(1), |s| {
            s.spawn_protection = 0.0;
            s.apply_damage_from_seat(damage, from);
            assert!(!s.vitals.is_alive(), "{cause:?}");
        });
        assert_eq!(s.death_cause(PlayerSlot(1)), cause);
        assert_eq!(s.death_cause(PlayerSlot(0)), DeathCause::Other);
    }
}

#[test]
fn the_rule_toggle_turns_friendly_fire_on_too() {
    let mut s = team();
    assert!(!s.friendly_fire_on());
    s.game_mode_mut().rules_mut().set_friendly_fire(true);
    assert!(s.friendly_fire_on());
}

#[test]
fn a_shot_that_stopped_before_the_player_misses_him() {
    let mut s = team();
    s.set_coop_friendly_fire(true);
    let mut outcome = pellet_at(&mut s, PlayerSlot(1));
    outcome.hitscan[0].distance = 2.0;
    let before = health_of(&mut s, PlayerSlot(1));
    s.hurt_seats_with_pellets(&outcome);
    assert_eq!(health_of(&mut s, PlayerSlot(1)), before);
}

#[test]
fn an_extra_life_goes_to_every_seat() {
    let mut s = team();
    let max = s.game_mode_mut().rules().max_lives();
    s.game_mode_mut().grant_life(1);
    // Taking the other seat's turn hands the life on.
    let other = s
        .as_player(PlayerSlot(1), |s| s.game_mode().lives_state())
        .unwrap();
    assert_eq!(other, (max + 1, false));
    assert_eq!(
        s.game_mode().lives_state(),
        (max + 1, false),
        "the taker keeps his"
    );
}

#[test]
fn the_extra_life_threshold_counts_one_score_for_the_whole_team() {
    let mut s = team();
    let max = s.game_mode_mut().rules().max_lives();
    // Seat 1 earns most of the points, seat 0 the last few: together they pass 10 000 and everybody gets the life.
    s.as_player(PlayerSlot(1), |s| s.game_mode_mut().add_score(9_900));
    assert_eq!(s.game_mode().lives_state(), (max, false), "not yet");
    s.game_mode_mut().add_score(200);
    assert_eq!(s.game_mode().lives_state(), (max + 1, false));
    let other = s
        .as_player(PlayerSlot(1), |s| s.game_mode().lives_state())
        .unwrap();
    assert_eq!(other, (max + 1, false), "the other seat has it too");
    assert_eq!(s.game_mode().score(), 10_100, "one score for the session");
}

#[test]
fn an_extra_life_lets_a_seat_that_was_out_come_back() {
    let mut s = team();
    let max = s.game_mode_mut().rules().max_lives();
    s.as_player(PlayerSlot(1), |s| {
        for _ in 0..=max {
            kill(s);
            if !s.seat_out() {
                s.respawn_in_team();
            }
        }
        assert!(s.seat_out());
    });
    s.game_mode_mut().grant_life(1);
    s.as_player(PlayerSlot(1), |s| {
        assert!(!s.seat_out(), "it may respawn again");
    });
}

#[test]
fn a_team_out_of_lives_is_a_game_over_and_the_host_continue_refills_everybody() {
    let mut s = team();
    let max = s.game_mode_mut().rules().max_lives();
    for slot in [PlayerSlot(0), PlayerSlot(1)] {
        s.as_player(slot, |s| {
            for _ in 0..=max {
                kill(s);
                if !s.seat_out() {
                    s.respawn_in_team();
                }
            }
        });
    }
    assert!(s.game_over());
    s.continue_after_game_over();
    assert!(!s.game_over());
    assert_eq!(s.game_mode().lives_left(), Some(max));
}

#[test]
fn a_player_of_a_team_who_touches_an_active_portal_is_moved_to_its_chapter() {
    use ss2_sim::{Record, RecordValue, Transform};
    let mut s = team();
    let from = s.as_player(PlayerSlot(1), |s| s.feet()).unwrap();
    let record = |id: u32, class: &str, at: Vec3| {
        Record {
            placement: Some(Transform::from_translation(at.to_array())),
            ..Record::new(id, class)
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
    };
    let goal = from + Vec3::new(6.0, 0.0, 0.0);
    let report = s.gameplay_mut().spawn_records(&[
        record(9001, "CChapterInfoEntity", goal),
        record(9002, "CPortalEntity", from).member(
            "SBaseProperties",
            "1",
            RecordValue::Ref(Some(9001)),
        ),
    ]);
    let portal = report.entities[1].1.unwrap();
    let host = s.feet();
    s.step_portals(0.25);
    assert_eq!(s.as_player(PlayerSlot(1), |s| s.feet()), Some(from), "off");
    s.gameplay_mut()
        .action_for_test(crate::macros::MacroValue::Entity(portal), "Activate", &[]);
    let near = (host - from).length() < 1.5;
    s.step_portals(0.25);
    // Seat 1 arrives 1 m left of and 1 m behind the chapter's marker.
    let arrived = s.as_player(PlayerSlot(1), |s| s.feet()).unwrap();
    assert!((arrived.x - (goal.x - 1.0)).abs() < 0.01, "{arrived}");
    assert!((arrived.z - (goal.z + 1.0)).abs() < 0.01, "{arrived}");
    assert_eq!(s.feet() == host, !near, "only who touches it");
}

/// T08-125: a lone player sees no portal, whatever the scripts do; a team sees one that is switched on, from the moment
/// there is a team.
#[test]
fn a_portal_is_in_the_ground_until_a_team_needs_it() {
    use ss2_sim::{Record, Transform};
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let far = s.feet() + Vec3::new(40.0, 0.0, 0.0);
    let portals = [9001, 9002].map(|id| Record {
        placement: Some(Transform::from_translation(far.to_array())),
        ..Record::new(id, "CPortalEntity")
    });
    let report = s.gameplay_mut().spawn_records(&portals);
    let [on, off] = [0, 1].map(|i| report.entities[i].1.unwrap());
    for id in [on, off] {
        s.gameplay_mut().set_portal_anim_len(id, 1.0);
    }
    let look = |s: &PlaySession| [on, off].map(|id| s.gameplay().portal_open(id).unwrap());
    s.step_portals(0.25);
    assert_eq!(look(&s), [0.0, 0.0], "the level starts");
    s.gameplay_mut()
        .action_for_test(crate::macros::MacroValue::Entity(on), "Activate", &[]);
    for _ in 0..8 {
        s.step_portals(0.25);
    }
    assert_eq!(look(&s), [0.0, 0.0], "alone");
    assert!(s.seat_player(PlayerSlot(1), "Ann"));
    s.step_portals(0.25);
    assert_eq!(look(&s), [0.25, 0.0], "it comes up for the two");
    for _ in 0..8 {
        s.step_portals(0.25);
    }
    assert_eq!(look(&s), [1.0, 0.0], "and the other one stays down");
}

// T09-322: whom the puppets hunt in a team.

/// An evil puppet with a behaviour, near the local player.
fn hunter(s: &mut PlaySession) -> ss2_sim::EntityId {
    use ss2_sim::{Record, RecordValue, Transform};
    let at = s.feet() + Vec3::new(0.0, 0.0, -8.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let id = s.gameplay_mut().spawn_records(&[record]).entities[0]
        .1
        .unwrap();
    let cb = crate::behavior::tests::sample_behavior();
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    puppet.position = at;
    puppet.brain = Some(crate::brain::PuppetBrain {
        def: Arc::new(crate::behavior::CompiledBehavior::compile(&cb).unwrap()),
        attacks: crate::enemy_attacks::AttackTables::default(),
    });
    id
}

/// Hold the puppet's foe on the second player's place in the list and put its foe manager to sleep.
fn hold_second_player_asleep(s: &mut PlaySession, id: ss2_sim::EntityId) {
    for _ in 0..3 {
        s.step_seats(&[], DT);
    }
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(1));
    puppet.foes.look_at = Some(1.0e6);
}

fn foe_of(s: &mut PlaySession, id: ss2_sim::EntityId) -> Option<crate::foe::Foe> {
    s.gameplay_mut().puppet(id).unwrap().blackboard.foe
}

fn all_foes_died_pending(s: &mut PlaySession, id: ss2_sim::EntityId) -> bool {
    s.gameplay_mut()
        .puppet(id)
        .unwrap()
        .moments
        .foes_died_pending()
}

#[test]
fn a_puppet_whose_player_died_takes_the_other_player_and_no_all_foes_died() {
    let mut s = team();
    let id = hunter(&mut s);
    hold_second_player_asleep(&mut s, id);
    s.as_player(PlayerSlot(1), kill);
    assert!(!all_foes_died_pending(&mut s, id), "a player is left");
    s.step_seats(&[], DT);
    assert_eq!(foe_of(&mut s, id), Some(crate::foe::Foe::Player(0)));
    assert!(!all_foes_died_pending(&mut s, id));
}

#[test]
fn a_puppet_whose_player_left_takes_the_other_player_at_once() {
    let mut s = team();
    let id = hunter(&mut s);
    hold_second_player_asleep(&mut s, id);
    s.unseat_player(PlayerSlot(1));
    s.step_seats(&[], DT);
    assert_eq!(foe_of(&mut s, id), Some(crate::foe::Foe::Player(0)));
    assert!(!all_foes_died_pending(&mut s, id));
}

#[test]
fn all_foes_died_comes_when_the_last_player_dies() {
    let mut s = team();
    let id = hunter(&mut s);
    hold_second_player_asleep(&mut s, id);
    s.as_player(PlayerSlot(1), kill);
    assert!(!all_foes_died_pending(&mut s, id));
    s.as_player(PlayerSlot(0), kill);
    assert!(all_foes_died_pending(&mut s, id), "nobody is left");
}

/// T08-004: a server's session: nobody of this machine, one player who joined.
fn served() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.host_only();
    s
}

#[test]
fn a_server_without_players_stands_and_the_first_one_plays_by_the_rules_of_a_team() {
    let mut s = served();
    let before = s.stats().time;
    for _ in 0..30 {
        s.step_seats(&[], DT);
    }
    assert_eq!((s.seat_count(), s.stats().time), (0, before));
    assert!(!s.game_over(), "nobody is out of lives");
    assert!(s.huntable_players().is_empty());

    assert!(s.seat_player(PlayerSlot(1), "Ann"));
    assert!(s.is_coop() && s.has_remote_seats());
    let forward = crate::coop::NetInput {
        movement: [0, 0, -127],
        ..Default::default()
    };
    let from = s.player_info(PlayerSlot(1)).unwrap().feet;
    for _ in 0..60 {
        s.step_seats(&[(PlayerSlot(1), forward)], DT);
    }
    let now = s.player_info(PlayerSlot(1)).unwrap();
    assert!(now.feet.distance(from) > 1.0, "he walks: {:?}", now.feet);
    assert!(s.stats().time > before + 0.5);
    assert_eq!(s.huntable_players().len(), 1, "only he is hunted");

    s.unseat_player(PlayerSlot(1));
    let left = s.stats().time;
    s.step_seats(&[], DT);
    assert_eq!((s.seat_count(), s.stats().time), (0, left));
}

#[test]
fn the_server_sends_its_only_player_the_events_of_the_world() {
    let mut s = served();
    assert!(s.seat_player(PlayerSlot(1), "Ann"));
    s.step_seats(&[], DT);
    assert!(s.coop_events_on(), "one client is enough");
}

#[test]
fn a_player_who_comes_back_is_protected_from_his_next_action() {
    let mut s = team();
    for slot in [PlayerSlot(0), PlayerSlot(1)] {
        s.as_player(slot, |s| s.respawn_in_team()).unwrap();
        let shielded = |s: &mut PlaySession| s.as_player(slot, |s| s.spawn_protected()).unwrap();
        for _ in 0..600 {
            s.step_seats(&[], DT);
        }
        assert!(shielded(&mut s), "no action yet: {slot:?}");
        s.step_seats(&[(slot, NetInput::default())], DT);
        for _ in 0..150 {
            s.step_seats(&[], DT);
        }
        assert!(shielded(&mut s), "2.5 s after it: {slot:?}");
        for _ in 0..40 {
            s.step_seats(&[], DT);
        }
        assert!(!shielded(&mut s), "3 s are over: {slot:?}");
    }
}

// ---- T09-855: a second seat ----------------------------------------------------------------

/// A prop in the hands of the player in `slot`.
fn give_a_prop(s: &mut PlaySession, slot: u32) {
    let id = a_prop(s, 7);
    s.gameplay_mut().set_carrier_slot(slot);
    assert!(s.gameplay_mut().take_prop(id));
}

/// A prop, by its record, two metres ahead of the active player.
fn a_prop(s: &mut PlaySession, record: u32) -> ss2_sim::EntityId {
    use ss2_sim::{Record, Transform};
    let at = s.feet() + Vec3::new(0.0, 1.0, -2.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(record, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        ss2_sim::RecordValue::File("Models/Box.mdl".into()),
    );
    s.gameplay_mut().spawn_records(&[record]).entities[0]
        .1
        .unwrap()
}

/// T08-164: what one player carries leaves the hands of the others free; each puts down his own.
#[test]
fn two_players_carry_a_thing_each() {
    let mut s = team();
    let (one, two) = (a_prop(&mut s, 7), a_prop(&mut s, 8));
    let world = s.gameplay_mut();
    world.set_carrier_slot(0);
    assert!(world.take_prop(one));
    world.set_carrier_slot(1);
    assert!(!world.take_prop(one), "it is in the other's hands");
    assert!(world.take_prop(two), "his own hands are free");
    for slot in [PlayerSlot(0), PlayerSlot(1)] {
        assert!(s.seat_hands_busy(slot), "{slot:?}");
    }
    // The first puts his down: the second still holds his.
    assert_eq!(
        s.as_player(PlayerSlot(0), |s| s.use_object()),
        Some(Some(one))
    );
    assert!(!s.seat_hands_busy(PlayerSlot(0)));
    assert!(s.seat_hands_busy(PlayerSlot(1)));
    // He takes it again, and the second leaves the game.
    s.gameplay_mut().set_carrier_slot(0);
    assert!(s.gameplay_mut().take_prop(one));
    s.unseat_player(PlayerSlot(1));
    assert!(s.seat_hands_busy(PlayerSlot(0)));
    s.gameplay_mut().set_carrier_slot(2);
    assert!(s.gameplay_mut().take_prop(two), "it was left behind");
}

#[test]
fn a_teammate_who_leaves_lets_go_of_what_he_carried() {
    let mut s = team();
    give_a_prop(&mut s, 1);
    s.unseat_player(PlayerSlot(1));
    assert_eq!(s.gameplay_mut().carried_prop(), None);
}

/// T08-114: so does one whose line is dead, before his seat is given up; not for another's silence.
#[test]
fn a_silent_teammate_lets_go_of_what_he_carried() {
    let mut s = team();
    give_a_prop(&mut s, 1);
    crate::coop::CoopHost::let_go(&mut s, PlayerSlot(0));
    assert!(s.gameplay_mut().carried_prop().is_some());
    crate::coop::CoopHost::let_go(&mut s, PlayerSlot(1));
    assert_eq!(s.gameplay_mut().carried_prop(), None);
}

#[test]
fn an_extra_life_brings_back_the_player_at_play_who_was_out() {
    let mut s = team();
    s.as_player(PlayerSlot(0), kill);
    s.game_mode.set_lives_state(0, true);
    s.game_mode.add_score(crate::rules::EXTRA_LIFE_SCORE);
    s.as_player(PlayerSlot(1), |_| {});
    assert_eq!(s.seat_lives(PlayerSlot(0)), (0, false));
}

#[test]
fn a_shot_that_ends_on_one_player_blasts_the_other_too() {
    use crate::projectile::{ProjectileSpawn, TargetId};
    // Whichever of the two it meets.
    for (met, beside) in [(0, 1), (1, 0)] {
        let mut s = team();
        let health = |s: &PlaySession, slot| s.player_info(PlayerSlot(slot)).unwrap().health;
        let feet = |s: &PlaySession, slot| s.player_info(PlayerSlot(slot)).unwrap().feet;
        let mut class = crate::play::tests::test_projectile(5.0, 0.01);
        class.area_damage = crate::projectile::Pair::flat(20.0);
        class.damage_hotspot = crate::projectile::Pair::flat(4.0);
        class.damage_falloff = crate::projectile::Pair::flat(10.0);
        // On the far side of the one it meets from the other.
        let away = (feet(&s, met) - feet(&s, beside)).normalize() * 0.4;
        s.projectiles.spawn(ProjectileSpawn {
            class,
            position: feet(&s, met) + away + Vec3::Y,
            direction: Vec3::Y,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(99),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        s.spawn_protection = 0.0;
        s.as_player(PlayerSlot(1), |s| s.spawn_protection = 0.0);
        let before = [health(&s, 0), health(&s, 1)];
        s.step_seats(&[], DT);
        let after = [health(&s, 0), health(&s, 1)];
        assert!(after[met as usize] < before[met as usize], "the one it met");
        assert!(after[beside as usize] < before[beside as usize], "beside");
        // Once: the shot is gone.
        s.step_seats(&[], DT);
        assert_eq!(after, [health(&s, 0), health(&s, 1)]);
    }
}

#[test]
fn a_shot_through_two_players_in_line_meets_the_first_of_them() {
    use crate::projectile::{ProjectileSpawn, TargetId};
    for (first, behind) in [(0, 1), (1, 0)] {
        let mut s = team();
        let health = |s: &PlaySession, slot| s.player_info(PlayerSlot(slot)).unwrap().health;
        let feet = |s: &PlaySession, slot| s.player_info(PlayerSlot(slot)).unwrap().feet;
        let way = (feet(&s, behind) - feet(&s, first)).normalize();
        s.projectiles.spawn(ProjectileSpawn {
            class: crate::play::tests::test_projectile(20.0, 3600.0),
            position: feet(&s, first) - way * 3.0 + Vec3::Y,
            direction: way,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(99),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        s.spawn_protection = 0.0;
        s.as_player(PlayerSlot(1), |s| s.spawn_protection = 0.0);
        let before = [health(&s, 0), health(&s, 1)];
        s.step_seats(&[], DT);
        assert!(
            health(&s, first) < before[first as usize],
            "the first {first}"
        );
        assert_eq!(health(&s, behind), before[behind as usize], "behind");
    }
}

#[test]
fn serious_score_is_the_shooters_own() {
    use crate::items::PowerUpIndex;
    use crate::projectile::DamageTarget as _;
    use crate::projectile::ProjectileSpawn;
    let mut s = team();
    let victim = hunter(&mut s);
    let puppet = s.gameplay_mut().puppet_mut(victim).unwrap();
    puppet.kill_score = 100;
    puppet.health = 1.0;
    puppet.alignment = crate::entities::Alignment::Evil;
    let (target, at) = (puppet.target_id(), puppet.position);
    s.as_player(PlayerSlot(1), |s| {
        s.power_ups.receive(PowerUpIndex::Score, s.play_time, false);
    });
    s.projectiles.set_launch_slot(1);
    let id = s.projectiles.spawn(ProjectileSpawn {
        class: crate::play::tests::test_projectile(50.0, 1.0),
        position: at + Vec3::Y,
        direction: Vec3::NEG_Z,
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: PLAYER_TARGET,
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
    s.projectiles.hit_at_once_on(id, target);
    s.projectiles.set_launch_slot(0);
    s.step_seats(&[], DT);
    let theirs = s.player_stats(PlayerSlot(1)).unwrap();
    assert_eq!((theirs.kills, theirs.score), (1, 500));
}

#[test]
fn a_blast_of_the_second_player_turns_a_puppet_on_him() {
    let mut s = team();
    let id = hunter(&mut s);
    let at = s.gameplay_mut().puppet(id).unwrap().position;
    let blast = Explosion {
        position: at + Vec3::Y,
        ..blast_at(&s, 1)
    };
    let mut targets = s.gameplay_mut().damage_targets_mut();
    crate::play::apply_seat_explosion(&blast, &ss2_physics::query::QueryWorld::new(), &mut targets);
    drop(targets);
    assert_eq!(s.gameplay_mut().puppet(id).unwrap().damaged_by_seat, 1);
}

#[test]
fn a_hunt_ordered_while_nobody_is_seen_goes_for_that_seat() {
    let mut s = team();
    let id = hunter(&mut s);
    s.update(&PlayInput::default(), DT);
    s.cheat_notarget = true;
    s.update(&PlayInput::default(), DT);
    // With nobody in the list a hunt names the seat.
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(1));
    puppet.foes.rank = crate::foe::Rank::Hunting;
    // The first one seen again is seat 1: seat 0 lies dead.
    kill(&mut s);
    s.cheat_notarget = false;
    s.update(&PlayInput::default(), DT);
    assert_eq!(foe_of(&mut s, id), Some(crate::foe::Foe::Player(0)));
}

/// T09-855: a burn goes on in the name of who lit it, not of whoever's turn steps the world.
#[test]
fn a_fire_of_the_second_player_turns_and_scores_for_him() {
    let mut s = team();
    let id = hunter(&mut s);
    let target = crate::projectile::DamageTarget::target_id(s.gameplay_mut().puppet(id).unwrap());
    let before = crate::entities::GameplayWorld::blame_seat(1);
    s.flames.ignite(target, Vec3::Y);
    crate::entities::GameplayWorld::blame_seat(before);
    for _ in 0..70 {
        s.step_seats(&[], DT);
    }
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    assert_eq!(puppet.damaged_by_seat, 1);
    puppet.health = 1.0;
    for _ in 0..70 {
        s.step_seats(&[], DT);
    }
    assert_eq!(s.player_stats(PlayerSlot(1)).unwrap().kills, 1);
    assert_eq!(s.player_stats(PlayerSlot(0)).unwrap().kills, 0);
}

/// T08-198: a game played alone after one joined as the second player: who hurts an enemy is the first player again.
#[test]
fn a_game_after_a_joined_one_blames_its_own_player() {
    let mut joined = team();
    joined.set_local_player(PlayerSlot(1));
    joined.update(&PlayInput::default(), DT);
    drop(joined);

    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let id = hunter(&mut s);
    s.update(&PlayInput::default(), DT);
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    crate::projectile::DamageTarget::receive_damage(
        puppet,
        crate::projectile::DamageHit {
            amount: 1.0,
            damage_type: DamageType::Bullet,
            dealer: PLAYER_TARGET,
            impulse: None,
            direction: Vec3::Z,
            point: Vec3::ZERO,
        },
    );
    assert_eq!(puppet.damaged_by_seat, 0);
}

/// T09-855: a burn's kill is multiplied by the Serious Score of who lit it.
#[test]
fn a_burn_takes_the_serious_score_of_who_lit_it() {
    let burn = |holder: u8| {
        let mut s = team();
        let id = hunter(&mut s);
        let target =
            crate::projectile::DamageTarget::target_id(s.gameplay_mut().puppet(id).unwrap());
        let now = s.play_time;
        s.as_seat(PlayerSlot(holder), |s| {
            s.power_ups
                .receive(crate::items::PowerUpIndex::Score, now, false);
        });
        let before = crate::entities::GameplayWorld::blame_seat(1);
        s.flames.ignite(target, Vec3::Y);
        crate::entities::GameplayWorld::blame_seat(before);
        let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
        puppet.health = 1.0;
        puppet.kill_score = 100;
        let worth = s.gameplay.kill_score_of(target);
        assert!(worth > 0);
        for _ in 0..70 {
            s.step_seats(&[], DT);
        }
        (s.player_stats(PlayerSlot(1)).unwrap(), worth)
    };
    let (mine, worth) = burn(1);
    assert_eq!(mine.kills, 1);
    assert_eq!(mine.score, worth * crate::power_ups::SCORE_MULTIPLIER);
    let (other, worth) = burn(0);
    assert_eq!(other.score, worth, "the first player's power-up is his own");
}

/// T09-855: a player whom a killer's volume or something without a damage type killed starts at the chapter, not
/// where he died and would die again (the original's rule).
#[test]
fn a_death_by_a_killer_does_not_respawn_in_place() {
    for (damage_type, stays) in [
        (crate::projectile::DamageType::Killer, false),
        (crate::projectile::DamageType::Unset, false),
        (crate::projectile::DamageType::Piercing, true),
    ] {
        let mut s = team();
        s.teleport(s.feet() + Vec3::new(3.0, 0.0, -3.0));
        let died_at = s.feet();
        s.spawn_protection = 0.0;
        s.apply_damage_to_player(Damage {
            amount: 1.0e6,
            damage_type,
            dealer: Dealer::World,
            direction: Vec3::ZERO,
            point: died_at,
        });
        s.update(&PlayInput::default(), DT);
        assert!(s.vitals.is_alive());
        assert_eq!(
            (s.feet() - died_at).length() < 0.5,
            stays,
            "{damage_type:?}"
        );
    }
}

/// T09-855: when the last living player leaves the others' hunters are told that all are dead.
#[test]
fn all_foes_died_comes_when_the_last_living_player_leaves() {
    let mut s = team();
    let id = hunter(&mut s);
    hold_second_player_asleep(&mut s, id);
    s.spawn_protection = 0.0;
    s.set_respawn_on_fire(true);
    kill(&mut s);
    assert!(!all_foes_died_pending(&mut s, id), "the second one lives");
    s.unseat_player(PlayerSlot(1));
    assert!(all_foes_died_pending(&mut s, id));
}

/// T09-855: a dead player with lives who leaves a team otherwise out of them ends the game, and
/// the clients are told.
#[test]
fn a_team_is_told_it_is_out_when_the_last_with_a_life_leaves() {
    let mut s = team();
    assert!(s.seat_player(PlayerSlot(2), "Three"));
    s.set_respawn_on_fire(true);
    s.coop_tap_refresh();
    s.game_mode.set_lives_state(0, false);
    kill(&mut s);
    s.as_seat(PlayerSlot(1), |s| {
        s.game_mode.set_lives_state(0, false);
        kill(s);
    });
    s.as_seat(PlayerSlot(2), kill);
    assert!(!s.game_over());
    crate::play::coop_replication::take_events(&mut s);
    s.unseat_player(PlayerSlot(2));
    assert!(s.game_over());
    let told = crate::play::coop_replication::take_events(&mut s);
    assert!(
        told.iter()
            .any(|b| crate::play::coop_replication::NetEvent::decode(b)
                == Some(crate::play::coop_replication::NetEvent::TeamOutOfLives))
    );
}

/// The wreck a barrel turns into does not stand in the way of the barrel's own blast.
#[test]
fn a_barrel_s_blast_is_not_stopped_by_the_wreck_it_leaves() {
    let mut s = team();
    let id = hunter(&mut s);
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    // Clear of the floor, which would hide the lowest point of the puppet.
    puppet.position.y += 0.5;
    puppet.health = 1000.0;
    let at = puppet.position;
    let world = s.gameplay_mut();
    let half = Vec3::new(0.4, 0.6, 0.4);
    let barrel = world.test_add_box_prop(900, at + Vec3::new(3.0, 0.0, 0.0), half, 10.0);
    // The wreck stands where the barrel stood, about its placement.
    world.test_give_substitute(barrel, Vec3::ZERO, half);
    world.test_give_range_damage(
        barrel,
        crate::props::RangeDamage {
            damage: 60.0,
            hot_spot: 8.0,
            falloff: 12.0,
            impulse: 0.0,
            up_ratio: 0.0,
        },
    );
    assert!(world.break_prop(barrel, false));
    world.sync_deaths();
    s.physics.set_dynamic(s.gameplay.colliders());
    s.apply_death_explosions();
    let lost = 1000.0 - s.gameplay_mut().puppet_mut(id).unwrap().health;
    // T09-946: a barrel is no enemy, whose hits another enemy takes six times over.
    assert!(lost > 0.0 && lost <= 60.0, "{lost}");
}

/// T09-855: a death explosion is range damage as a rocket's is, so a model that takes none (it is
/// on the roster only because a script asked for its direct hits) does not tell of one.
#[test]
fn a_death_explosion_is_no_hit_on_a_model_that_takes_no_range_damage() {
    use crate::macros::MacroValue;
    use ss2_sim::{Record, RecordValue, Transform};
    let mut s = team();
    let id = hunter(&mut s);
    let at = s.gameplay_mut().puppet_mut(id).unwrap().position + Vec3::new(3.0, 1.0, 0.0);
    let world = s.gameplay_mut();
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(7, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(7));
    let doll = world.spawn_records(&[record]).entities[0].1.unwrap();
    world.set_event_log(true);
    world.action_for_test(MacroValue::Entity(doll), "ReportDamage", &[]);
    let around = ss2_render_api::Aabb::new(at - Vec3::splat(0.5), at + Vec3::splat(0.5));
    let setup = crate::entities::StaticSetup::telling(7, "doll.mdl", around, 0..0);
    assert_eq!(world.register_static_breakables(vec![setup]), 1);
    let puppet = world.puppet_mut(id).unwrap();
    puppet.death = Some(crate::enemy_attacks::DeathExplosion {
        threshold: 0,
        ignore_bullets: false,
        damage: 60.0,
        falloff: 12.0,
        hotspot: 8.0,
        impulse: 0.0,
        up_ratio: 0.0,
    });
    puppet.accumulated_damage = 1000;
    puppet.alive = false;
    world.sync_deaths();
    s.apply_death_explosions();
    for _ in 0..3 {
        s.gameplay_mut().think_triggers(0.05, Vec3::splat(100.0));
    }
    let log = s.gameplay_mut().take_event_log();
    let damaged = log.iter().filter(|(name, _)| name == "Damaged").count();
    assert_eq!(damaged, 0, "{log:?}");
}

// ---- T08-114: leaving and coming back --------------------------------------------------------

/// Who leaves and comes back while the same level is played has his board again, and never fewer
/// lives than one who joins for the first time.
#[test]
fn a_player_who_comes_back_to_the_level_has_his_kills_and_a_full_set_of_lives() {
    let mut s = team();
    let max = s.game_mode.rules().max_lives();
    for (left_with, back_with) in [(0, max), (max + 2, max + 2)] {
        s.as_seat(PlayerSlot(1), |s| {
            s.deaths = 4;
            s.game_mode.set_lives_state(left_with, left_with == 0);
        });
        let info = s.seat_info[1].as_mut().unwrap();
        (info.kills, info.score) = (7, 900);
        let name = info.name.clone();
        s.unseat_player(PlayerSlot(1));
        // Another takes the seat meanwhile.
        assert!(s.seat_player(PlayerSlot(1), "Other"));
        assert_eq!(s.player_stats(PlayerSlot(1)).unwrap().kills, 0);
        assert!(s.seat_player(PlayerSlot(2), &name.to_uppercase()));
        let board = s.player_stats(PlayerSlot(2)).unwrap();
        assert_eq!((board.kills, board.score, board.deaths), (7, 900, 4));
        assert_eq!(s.seat_lives(PlayerSlot(2)), (back_with, false));
        assert!(s.player_info(PlayerSlot(2)).unwrap().alive);
        s.unseat_player(PlayerSlot(2));
        s.unseat_player(PlayerSlot(1));
        assert!(s.seat_player(PlayerSlot(1), &name));
        assert_eq!(s.player_stats(PlayerSlot(1)).unwrap().kills, 7, "again");
    }
}

/// The scripts, the hunters and the triggers know of nobody who left.
#[test]
fn nothing_of_the_world_waits_for_a_player_who_left() {
    let mut s = team();
    let him = crate::entities::player_entity_id(1);
    s.step_seats(&[], DT);
    assert!(s.gameplay_mut().is_player(him));
    s.unseat_player(PlayerSlot(1));
    for _ in 0..3 {
        s.step_seats(&[], DT);
    }
    let g = s.gameplay_mut();
    assert!(!g.is_player(him));
    assert_ne!(g.first_player(), Some(him));
    assert_eq!(g.players_in_range(Vec3::ZERO, -1.0).len(), 1);
    assert_eq!(g.entity_position(him), None);
}
