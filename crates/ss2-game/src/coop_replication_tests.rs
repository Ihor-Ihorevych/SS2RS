//! Tests of the replica mode and the snapshots (T08-036), on the procedural test room.

use std::sync::Arc;

use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::coop::{CoopReplica, PlayerSlot};
use crate::play::PlayInput;

const DT: f32 = 1.0 / 60.0;

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("SHealthItemMEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A host and a replica of the same small world: three puppets and two pickups.
fn pair() -> (PlaySession, PlaySession) {
    let records = [
        puppet(1, [3.0, 0.0, -4.0]),
        puppet(2, [-2.5, 0.0, -6.25]),
        puppet(3, [1.0, 0.0, -9.0]),
        item(4, [2.0, 0.5, -2.0]),
        item(5, [-2.0, 0.5, -2.0]),
    ];
    let mut host = session();
    let mut replica = session();
    let report = host.gameplay_mut().spawn_records(&records);
    assert_eq!(report.unknown.len(), 0, "the classes are registered");
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    (host, replica)
}

fn run(host: &mut PlaySession, ticks: usize) {
    for _ in 0..ticks {
        host.update(&PlayInput::default(), DT);
    }
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() <= POSITION_UNIT * 2.0
}

#[test]
fn a_replica_takes_the_hosts_puppets_and_items() {
    let (mut host, mut replica) = pair();
    run(&mut host, 30);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 30, 0, &bytes);

    let host_puppets: Vec<_> = host.gameplay().alive_puppets().collect();
    assert_eq!(host_puppets.len(), 3);
    for p in host_puppets {
        let r = replica
            .gameplay()
            .puppet(p.entity)
            .expect("the puppet exists on the replica");
        assert!(
            near(p.position, r.position),
            "{:?} {:?}",
            p.position,
            r.position
        );
        assert!((p.health - r.health).abs() < 1.0e-3);
        assert_eq!(p.alive, r.alive);
    }
    assert_eq!(replica.replica_progress().1, 1, "one snapshot applied");
    assert_eq!(replica.replica_players().len(), 1);
}

#[test]
fn a_puppet_that_died_on_the_host_disappears_from_the_replica() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 5, 0, &bytes);
    assert_eq!(replica.gameplay().puppet_count(), 3);

    let victim = host.gameplay().alive_puppets().next().unwrap().entity;
    host.gameplay_mut().puppet_mut(victim).unwrap().alive = false;
    host.gameplay_mut().sync_deaths();
    run(&mut host, 2);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 7, 0, &bytes);
    assert_eq!(replica.gameplay().puppet_count(), 2);
    assert!(replica.gameplay().puppet(victim).is_none());
}

#[test]
fn an_item_the_host_no_longer_has_goes_from_the_replica() {
    let (host, mut replica) = pair();
    // The replica still has a pickup that the host's player has taken.
    replica
        .gameplay_mut()
        .spawn_records(&[item(6, [0.0, 0.5, -3.0])]);
    assert_eq!(replica.gameplay().item_count(), 3);
    assert_eq!(host.gameplay().item_count(), 2);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert_eq!(replica.gameplay().item_count(), 2);
}

#[test]
fn garbage_is_ignored_and_never_panics() {
    let (host, mut replica) = pair();
    let good = encode_snapshot(&host, PlayerSlot(1));
    let before = replica.gameplay().puppet_count();
    apply_snapshot(&mut replica, 1, 0, &[]);
    apply_snapshot(&mut replica, 2, 0, &[9, 9, 9]);
    apply_snapshot(&mut replica, 3, 0, &good[..good.len() / 2]);
    let mut bent = good.clone();
    for b in bent.iter_mut().skip(20).step_by(7) {
        *b = b.wrapping_add(113);
    }
    apply_snapshot(&mut replica, 4, 0, &bent);
    apply_event(&mut replica, &[250, 1, 2]);
    assert_eq!(replica.gameplay().puppet_count(), before.min(3));
    assert!(replica.replica_progress().2 >= 3, "refusals are counted");
    // And a good one still goes through afterwards.
    apply_snapshot(&mut replica, 10, 0, &good);
    assert!(replica.replica_progress().1 >= 1);
}

#[test]
fn two_snapshots_of_a_quiet_world_differ_in_few_bytes() {
    let (mut host, _) = pair();
    run(&mut host, 60);
    let a = encode_snapshot(&host, PlayerSlot(1));
    run(&mut host, 2);
    let b = encode_snapshot(&host, PlayerSlot(1));
    assert_eq!(a.len(), b.len(), "the layout is steady");
    let differing = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    println!(
        "snapshot of the test world: {} bytes, {} differ",
        a.len(),
        differing
    );
    assert!(
        differing * 10 < a.len(),
        "{differing} of {} bytes differ",
        a.len()
    );
}

#[test]
fn events_make_the_round_trip() {
    let (mut host, mut replica) = pair();
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &bytes);
    queue_event(&mut host, &NetEvent::Message("hello".into()));
    queue_event(
        &mut host,
        &NetEvent::Sound {
            name: "x.wav".into(),
            at: Vec3::new(1.0, 2.0, 3.0),
        },
    );
    let events = take_events(&mut host);
    assert_eq!(events.len(), 2);
    assert!(take_events(&mut host).is_empty(), "drained once");
    for e in &events {
        replica.apply_event(e);
    }
    let got = replica.take_replica_events();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], NetEvent::Message("hello".into()));
    assert!(replica.take_replica_events().is_empty());
}

fn every_kind() -> Vec<NetEvent> {
    let at = Vec3::new(1.0, 2.0, -3.0);
    let up = Vec3::Y;
    vec![
        NetEvent::Message("m".into()),
        NetEvent::Sound {
            name: "s.wav".into(),
            at,
        },
        NetEvent::Broke {
            model: "a.mdl".into(),
            at,
        },
        NetEvent::Spawned {
            sound: "s.wav".into(),
            at,
        },
        NetEvent::Voice {
            sound: "v.wav".into(),
            at,
            volume: 0.5,
            pitch: 1.0,
            variation: 0.25,
        },
        NetEvent::Delivered {
            projectile: "p.ep".into(),
            at,
        },
        NetEvent::Click {
            sound: "c.wav".into(),
            at,
        },
        NetEvent::PuppetSound {
            entity: 7,
            params_path: Some("x.ep".into()),
            scheme: "War".into(),
            at,
        },
        NetEvent::Burst {
            source: 9,
            fire_power: 0.5,
            at,
            direction: up,
            contact: Some((at, up, 3)),
        },
        NetEvent::Impact {
            surface: NetSurface::Model("b.mdl".into()),
            point: at,
            normal: up,
            direction: -up,
        },
        NetEvent::Death {
            entity: 4,
            params_path: "d.ep".into(),
            transform: Mat4::from_translation(at),
            stretch: 1.0,
            impulse: 2.0,
            up_ratio: 0.5,
            hotspot: 1.0,
            falloff: 3.0,
        },
        NetEvent::ModelBroke {
            model: "m.mdl".into(),
            position: at,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
        },
        NetEvent::CorpseSink {
            position: at,
            size: 2.0,
        },
        NetEvent::ModelFlame { point: at },
        NetEvent::PuppetDied { id: 5 },
        NetEvent::PuppetHit { id: 5, heavy: true },
        NetEvent::PickedUp {
            slot: PlayerSlot(1),
            model: "i.mdl".into(),
        },
        NetEvent::ItemTaken {
            slot: PlayerSlot(1),
            effect: crate::items::ItemEffect::Ammo {
                kind: crate::weapon_data::AmmoKind::Shells,
                amount: 8,
            },
            full: true,
        },
        NetEvent::PlayerDied {
            slot: PlayerSlot(1),
        },
        NetEvent::PlayerRespawned {
            slot: PlayerSlot(1),
        },
        NetEvent::PlayerHurt {
            slot: PlayerSlot(1),
            amount: 20,
        },
        NetEvent::WeaponFired {
            slot: PlayerSlot(0),
            weapon: 3,
        },
        NetEvent::BombExploded {
            slot: PlayerSlot(1),
        },
        NetEvent::Checkpoint,
        NetEvent::LevelExit("next.wld".into()),
        NetEvent::Say(crate::entities::ScriptMessage {
            player: EntityId::from_u64(3),
            speaker: crate::entities::Speaker::Player,
            sound: Some("v.wav".into()),
            text: "hi".into(),
            stay: 2.0,
            jingle: None,
            clear: false,
        }),
    ]
}

#[test]
fn every_event_kind_round_trips_within_the_size_limit() {
    for e in every_kind() {
        let bytes = e.encode();
        assert!(bytes.len() <= MAX_EVENT_BYTES);
        let back = NetEvent::decode(&bytes).expect("decodes");
        assert_eq!(back.encode(), bytes, "{e:?}");
    }
    let long = NetEvent::Message("x".repeat(5000));
    assert!(long.encode().len() <= MAX_EVENT_BYTES);
    assert!(NetEvent::decode(&[250]).is_none());
}

#[test]
fn a_one_seat_session_makes_no_events() {
    let (mut host, _) = pair();
    host.gameplay_mut()
        .queue_world_sound(crate::world_sounds::WorldSound::Spawned {
            sound: "a.wav".into(),
            position: Vec3::ZERO,
        });
    run(&mut host, 3);
    assert!(!host.coop_events_on());
    assert!(take_events(&mut host).is_empty());
}

#[test]
fn a_host_with_a_remote_seat_tells_sounds_and_players() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    assert!(host.coop_events_on());
    let _ = take_events(&mut host);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &bytes);

    host.gameplay_mut()
        .queue_world_sound(crate::world_sounds::WorldSound::Spawned {
            sound: "a.wav".into(),
            position: Vec3::new(1.0, 0.0, 1.0),
        });
    // The same sound twice in one tick is one event.
    host.gameplay_mut()
        .queue_world_sound(crate::world_sounds::WorldSound::Spawned {
            sound: "a.wav".into(),
            position: Vec3::new(1.0, 0.0, 1.0),
        });
    host.step_seats(&[], DT);
    let events = take_events(&mut host);
    assert_eq!(events.len(), 1, "merged");
    assert!(take_events(&mut host).is_empty());
    replica.apply_event(&events[0]);
    let heard = replica.gameplay_mut().take_world_sounds();
    assert!(matches!(
        heard.as_slice(),
        [crate::world_sounds::WorldSound::Spawned { .. }]
    ));
    assert!(replica.take_replica_events().is_empty());
}

#[test]
fn a_player_hurt_and_killed_is_told() {
    let (mut host, _) = pair();
    host.seat_player(PlayerSlot(1), "Two");
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    host.as_player(PlayerSlot(1), |s| s.vitals.set_replicated(60.0, 0.0, true));
    host.step_seats(&[], DT);
    let got: Vec<_> = take_events(&mut host)
        .iter()
        .filter_map(|b| NetEvent::decode(b))
        .collect();
    assert!(
        got.contains(&NetEvent::PlayerHurt {
            slot: PlayerSlot(1),
            amount: 40
        }),
        "{got:?}"
    );
    host.as_player(PlayerSlot(1), |s| s.vitals.set_replicated(0.0, 0.0, false));
    host.step_seats(&[], DT);
    let got: Vec<_> = take_events(&mut host)
        .iter()
        .filter_map(|b| NetEvent::decode(b))
        .collect();
    assert!(
        got.contains(&NetEvent::PlayerDied {
            slot: PlayerSlot(1)
        }),
        "{got:?}"
    );
}

#[test]
fn a_burst_of_events_is_capped_and_key_events_survive() {
    let mut events: Vec<NetEvent> = (0..300)
        .map(|i| NetEvent::Sound {
            name: format!("{i}.wav"),
            at: Vec3::ZERO,
        })
        .collect();
    events.push(NetEvent::PlayerDied {
        slot: PlayerSlot(1),
    });
    let (out, dropped) = events::merge_and_cap(events);
    assert_eq!(out.len(), MAX_EVENTS_PER_TICK);
    assert_eq!(dropped, 301 - MAX_EVENTS_PER_TICK);
    assert!(
        out.iter()
            .any(|b| matches!(NetEvent::decode(b), Some(NetEvent::PlayerDied { .. })))
    );
}

#[test]
fn a_new_seat_has_a_moment_without_damage() {
    let (mut host, _) = pair();
    host.seat_player(PlayerSlot(1), "Two");
    let hurt = host
        .as_player(PlayerSlot(1), |s| {
            let before = s.vitals.health();
            s.apply_damage_to_player(crate::damage::Damage {
                amount: 10.0,
                damage_type: crate::projectile::DamageType::Piercing,
                dealer: crate::damage::Dealer::World,
                direction: Vec3::X,
                point: Vec3::ZERO,
            });
            before - s.vitals.health()
        })
        .unwrap();
    assert_eq!(hurt, 0.0);
    for _ in 0..120 {
        host.step_seats(&[], DT);
    }
    assert!(
        host.as_player(PlayerSlot(1), |s| s.spawn_protection)
            .unwrap()
            <= 0.0
    );
}

#[test]
fn events_before_the_first_snapshot_are_not_replayed() {
    let (host, mut replica) = pair();
    let bytes = NetEvent::Message("old".into()).encode();
    replica.apply_event(&bytes);
    assert_eq!(replica.replica_events_before_join(), 1);
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &snap);
    assert!(replica.take_replica_events().is_empty());
}

#[test]
fn a_replica_does_not_run_the_hosts_part_of_the_game() {
    let (mut host, mut replica) = pair();
    let start: Vec<Vec3> = replica
        .gameplay()
        .alive_puppets()
        .map(|p| p.position)
        .collect();
    for _ in 0..120 {
        replica.update(&PlayInput::default(), DT);
    }
    let after: Vec<Vec3> = replica
        .gameplay()
        .alive_puppets()
        .map(|p| p.position)
        .collect();
    assert_eq!(start, after, "no AI on the replica");
    // The host's own puppets do act.
    run(&mut host, 120);
    assert!(replica.is_replica() && !host.is_replica());
}

#[test]
fn the_local_player_is_moved_by_a_snapshot_only_when_far_off() {
    let (host, mut replica) = pair();
    // Until T08-035 the one player of a session is slot 0.
    replica.become_replica(PlayerSlot::HOST);
    let local = replica.feet();
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    // The host's player is the same place: nothing moves.
    apply_snapshot(&mut replica, 1, 0, &bytes);
    assert!((replica.feet() - local).length() < 0.01);
    // The host's player is far off: the replica's moves.
    let mut far = host;
    far.teleport(local + Vec3::new(4.0, 0.0, 0.0));
    let bytes = encode_snapshot(&far, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert!(
        (replica.feet() - far.feet()).length() < 0.5,
        "{:?} {:?} {:?}",
        replica.feet(),
        far.feet(),
        local
    );
}

// ---- the inventory of a seat (T08-045) ----------------------------------------------------------

#[test]
fn a_seats_inventory_goes_through_the_snapshot_and_follows_a_pickup() {
    use crate::items::{ItemEffect, try_apply};
    use crate::weapon_data::{AmmoKind, WeaponDataCache};
    use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons, PlayerWeapons};

    let (mut host, mut replica) = pair();
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    run(&mut host, 2);
    let mut cache = WeaponDataCache::new(false);
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(3);
    let mut weapons = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    host.set_seat_inventory(PlayerSlot(1), weapons.inventory_net());
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &bytes);
    let seen = |r: &PlaySession| {
        r.replica_players()
            .iter()
            .find(|p| p.slot == PlayerSlot(1))
            .map(|p| p.inventory)
            .expect("the seat is in the snapshot")
    };
    let first = seen(&replica);
    assert_eq!(first.owned, (1 << 3) | (1 << 12));
    assert_eq!(first.ammo[AmmoKind::Shells.index()], 0);

    // The seat takes ammunition on the host: the next snapshot says so.
    let mut vitals = crate::player::PlayerVitals::spawn(100.0, 0.0);
    let mut pickups = crate::items::PlayerPickups::new();
    let effect = ItemEffect::Ammo {
        kind: AmmoKind::Shells,
        amount: 12,
    };
    assert!(try_apply(effect, &mut vitals, &mut pickups, Some(&mut weapons)).is_some());
    host.set_seat_inventory(PlayerSlot(1), weapons.inventory_net());
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 4, 0, &bytes);
    assert_eq!(seen(&replica).ammo[AmmoKind::Shells.index()], 12);
}

#[test]
fn the_power_up_timers_of_a_seat_go_through_the_snapshot() {
    let mut timers = crate::power_ups::PowerUpTimers::new();
    timers.receive(crate::items::PowerUpIndex::Speed, 5.0, false);
    let left = timers.centis_left(5.0);
    assert_eq!(left[crate::items::PowerUpIndex::Speed.slot()], 6000);
    let mut client = crate::power_ups::PowerUpTimers::new();
    client.set_centis_left(20.0, &left);
    let seconds = client
        .seconds_left(crate::items::PowerUpIndex::Speed, 20.0)
        .unwrap();
    assert!((seconds - 60.0).abs() < 0.01);
    assert!(!client.is_active(crate::items::PowerUpIndex::Jump, 20.0));
}
