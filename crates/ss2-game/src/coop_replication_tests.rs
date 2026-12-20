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
    assert!(take_events(&mut host).is_empty());
    for e in &events {
        replica.apply_event(e);
    }
    assert_eq!(replica.take_replica_messages(), vec!["hello".to_string()]);
    assert_eq!(replica.take_replica_sounds().len(), 1);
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
