//! Tests of the replica mode and the snapshots (T08-036), on the procedural test room.

use std::sync::Arc;

use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::coop::{CoopReplica, NetInput, PlayerSlot};
use crate::play::{DeathCause, PlayInput};

const DT: f32 = 1.0 / 60.0;

pub(super) fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

pub(super) fn puppet(id: u32, at: [f32; 3]) -> Record {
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

pub(super) fn item_record(id: u32, at: [f32; 3]) -> Record {
    item(id, at)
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
pub(super) fn pair() -> (PlaySession, PlaySession) {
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

pub(super) fn run(host: &mut PlaySession, ticks: usize) {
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

/// T08-089: how far a turret's gun is tilted, for one that has it tilted and one that has not.
#[test]
fn a_replica_knows_how_a_gun_is_tilted() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    host.gameplay_mut().puppet_mut(ids[1]).unwrap().gun.pitch = -0.35;
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    let pitch = |id| replica.gameplay().puppet(id).unwrap().gun.pitch;
    assert_eq!(pitch(ids[0]), 0.0);
    assert!((pitch(ids[1]) + 0.35).abs() < 1.0e-3);
}

/// The clip the puppet `id` is at, how it is played and for how long already.
fn told(s: &PlaySession, id: EntityId) -> Option<(String, ClipPlay, f32)> {
    let p = s.gameplay().puppet(id)?;
    let (clip, play) = p.deed()?;
    Some((
        clip.to_string(),
        play,
        p.action_clock.seconds_of(clip, play.serial),
    ))
}

/// T08-151: a guest knows which blow or action a character is at, how it is played and since when; the clip goes on
/// between two snapshots, and it is over when the host no longer names it.
#[test]
fn a_replica_knows_what_a_puppet_does() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    let play = ClipPlay {
        serial: 0x1_02,
        speed: -1.5,
        looping: true,
        snap: true,
    };
    let at_work = |s: &mut PlaySession, seconds: Option<f32>| {
        let p = s.gameplay_mut().puppet_mut(ids[1]).unwrap();
        p.told_deed = seconds.map(|seconds| {
            p.action_clock.put("Attack_Bite", play.serial, seconds);
            Deed {
                at: p.position,
                clip: "Attack_Bite".into(),
                play,
                seconds,
            }
        });
    };
    at_work(&mut host, Some(0.5));
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert_eq!(told(&replica, ids[0]), None);
    let (clip, how, seconds) = told(&replica, ids[1]).expect("the clip is told");
    assert_eq!(clip, "Attack_Bite");
    assert_eq!(how, ClipPlay { serial: 2, ..play });
    assert!((seconds - 0.5).abs() < 1.0e-3, "{seconds}");
    replica.gameplay_mut().replica_advance(DT);
    let (_, _, seconds) = told(&replica, ids[1]).unwrap();
    assert!((seconds - 0.5 - DT).abs() < 1.0e-3, "{seconds}");

    // An older host does not say: nothing changes. This one says that it is over.
    let rules = 1 + 4 + 1 + 4;
    let tail = bytes.len() - rules - 1 - 4 - 4 - (8 + 4 + 1 + 1 + 4 + 1 + "Attack_Bite".len());
    apply_snapshot(&mut replica, 3, 0, &bytes[..tail]);
    assert_eq!(
        replica.replica_progress().2,
        0,
        "a snapshot of an older host"
    );
    at_work(&mut host, None);
    let mut bytes = encode_snapshot(&host, PlayerSlot(1));
    // What a later version adds is passed over.
    bytes.extend_from_slice(&[77, 3, 0, 0, 0, 1, 2, 3]);
    apply_snapshot(&mut replica, 4, 0, &bytes);
    assert_eq!(replica.replica_progress().2, 0, "an addition of tomorrow");
    assert_eq!(told(&replica, ids[1]), None);
    // A broken one refuses the snapshot.
    bytes.pop();
    apply_snapshot(&mut replica, 5, 0, &bytes);
    assert_eq!(replica.replica_progress().2, 1);
}

/// T09-103: a client's puppets have no brain, so the host says whom each looks at, by the player's slot and not by
/// its number in the brain's list.
#[test]
fn a_replica_knows_which_player_a_puppet_looks_at() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    let world = host.gameplay_mut();
    let ids: Vec<_> = world.alive_puppets().map(|p| p.entity).collect();
    for id in &ids {
        world.puppet_mut(*id).unwrap().blackboard.foe = None;
    }
    // Only the player in slot 1 is left for the brain to see.
    world.set_ai_player_slots(vec![1]);
    world.puppet_mut(ids[0]).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(0));
    let far = Vec3::new(40.0, 0.0, 0.0);
    replica.gameplay_mut().sync_player(1, far, true, 100.0);

    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    let looks = |s: &PlaySession, id| s.gameplay().look_direction(id);
    assert!(looks(&replica, ids[0]).is_some());
    assert_eq!(looks(&replica, ids[1]), None);

    // It lets go of the player.
    host.gameplay_mut()
        .puppet_mut(ids[0])
        .unwrap()
        .blackboard
        .foe = None;
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &bytes);
    assert_eq!(looks(&replica, ids[0]), None);
}

/// T08-174: what the host's think makes of a character besides: its upper body turned to the player it looks at, the
/// water over it, and how much health is all of it.
#[test]
fn a_replica_turns_a_puppet_to_whom_it_looks_at_and_knows_its_full_health() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    host.gameplay_mut().set_ai_player_slots(vec![1]);
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    let limits = crate::spine_look::LookLimits {
        max_heading: 1.0,
        max_pitch: 0.5,
        speed: std::f32::consts::FRAC_PI_2,
    };
    for s in [&mut host, &mut replica] {
        for id in &ids {
            let p = s.gameplay_mut().puppet_mut(*id).unwrap();
            p.blackboard.foe = None;
            p.alignment = crate::entities::Alignment::Evil;
            p.keep_breath = Some(5.0);
            p.body = Some(crate::puppet_body::PuppetBody {
                health_bar: Default::default(),
                stretch: 1.0,
                view_origin: Vec3::Y * 1.6,
                view_sitting: None,
                pose_heights: None,
                shoot_target: Vec3::Y,
                max_health: Some(200.0),
                healing: None,
                kick: None,
                forces_piercing_to_explode: false,
                piercing_resilience: 1.0,
                bones_move_hulls: false,
                look: Some(limits),
            });
        }
    }
    let p = host.gameplay_mut().puppet_mut(ids[0]).unwrap();
    p.blackboard.foe = Some(crate::foe::Foe::Player(0));
    // A script gave it more than its file does.
    (p.health, p.max_health, p.script.health_set) = (1000.0, 4000.0, true);
    let p = host.gameplay_mut().puppet_mut(ids[1]).unwrap();
    (p.health, p.max_health) = (50.0, 100.0);
    let at = p.position;
    replica.gameplay_mut().insert_fluid(
        EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: at - Vec3::splat(1.0),
            max: at + Vec3::new(1.0, 20.0, 1.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    // The difficulty of the host halves an enemy's health; the guest's level was made at its own.
    replica.set_difficulty(crate::difficulty::Difficulty::Tourist);
    let far = Vec3::new(40.0, 0.0, 0.0);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    let hull = crate::player_hull::PlayerHull::standing(far);
    replica.gameplay_mut().set_player_hull(1, hull);
    for _ in 0..120 {
        replica.gameplay_mut().replica_advance(DT);
    }
    let bend = |id| replica.gameplay().puppet(id).unwrap().aiming().bend.0.abs();
    assert!(bend(ids[0]) > 0.2, "{}", bend(ids[0]));
    assert!(bend(ids[1]) < 1.0e-4, "it looks ahead");
    let ratio = |id| {
        let p = replica.gameplay().puppet(id).unwrap();
        p.health / p.max_health
    };
    assert_eq!((ratio(ids[0]), ratio(ids[1])), (0.25, 0.5));
    let under = |id| replica.gameplay().puppet(id).unwrap().breath.is_under();
    assert_eq!((under(ids[0]), under(ids[1])), (false, true));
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

pub(super) fn every_kind() -> Vec<NetEvent> {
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
            entity: 9,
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
            velocity: Vec3::new(-12.5, 0.25, 511.0),
        },
        NetEvent::Impact {
            surface: NetSurface::Model("b.mdl".into()),
            point: at,
            normal: up,
            direction: -up,
            seat: Some(PlayerSlot(1)),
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
            velocity: Vec3::new(4.0, -9.5, 0.0),
        },
        NetEvent::ModelBroke {
            model: "m.mdl".into(),
            position: at,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
            velocity: Vec3::new(1.5, -2.0, 0.25),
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
            cause: DeathCause::Other,
        },
        NetEvent::PlayerRespawned {
            slot: PlayerSlot(1),
        },
        NetEvent::PlayerHurt {
            slot: PlayerSlot(1),
            amount: 20,
            from: Some(Vec3::Z),
        },
        NetEvent::PlayerHurt {
            slot: PlayerSlot(2),
            amount: 1,
            from: None,
        },
        NetEvent::WeaponFired {
            slot: PlayerSlot(0),
            weapon: 3,
        },
        NetEvent::BombExploded {
            slot: PlayerSlot(1),
        },
        NetEvent::Checkpoint,
        NetEvent::Music(crate::music::MusicSync {
            current: Some(5),
            slots: [
                (Some("Music/relax.ogg".into()), 1.0),
                (None, 0.5),
                (Some("Music/fight.ogg".into()), 1.0),
                (None, 1.0),
                (None, 1.0),
                (Some("Music/boss.ogg".into()), 0.75),
            ],
        }),
        NetEvent::Roster(vec![
            (PlayerSlot(0), "Host".into()),
            (PlayerSlot(1), "Ann".into()),
        ]),
        NetEvent::LevelExit("next.wld".into()),
        NetEvent::CampaignEnd("END.ogv".into()),
        NetEvent::CameraStarted {
            camera: 77,
            clip: "Intro".into(),
        },
        NetEvent::CameraEnded,
        NetEvent::StaticSound(crate::entities::StaticSoundCommand::PlayOnce(
            EntityId::from_u64(9),
        )),
        NetEvent::StaticSound(crate::entities::StaticSoundCommand::PlayOnceWait(
            EntityId::from_u64(9),
            0.5,
            1.0,
        )),
        NetEvent::StaticSound(crate::entities::StaticSoundCommand::PlayLooping(
            EntityId::from_u64(9),
        )),
        NetEvent::StaticSound(crate::entities::StaticSoundCommand::Stop(
            EntityId::from_u64(9),
        )),
        NetEvent::StaticSound(crate::entities::StaticSoundCommand::StopLooping(
            EntityId::from_u64(9),
        )),
        NetEvent::StaticLoops(vec![]),
        NetEvent::StaticLoops((1..=100).collect()),
        NetEvent::ScriptClips(vec![
            crate::entities::NetClips {
                entity: 7,
                clips: vec![crate::entities::NetClip {
                    clip: "Open".into(),
                    mode: crate::entities::MacroAnimMode::Stay,
                    start: 90,
                    age: 1.5,
                    offset: 0.25,
                    seconds: Some(2.0),
                    speed: 1.0,
                }],
            },
            crate::entities::NetClips {
                entity: 8,
                clips: Vec::new(),
            },
        ]),
        NetEvent::PropLand {
            surface: crate::play::coop_replication::NetSurface::World(2),
            point: Vec3::new(1.0, 2.0, 3.0),
            normal: Vec3::Y,
            stretch: 1.5,
            strength: 0.5,
        },
        NetEvent::Say(crate::entities::ScriptMessage {
            player: EntityId::from_u64(3),
            speaker: crate::entities::Speaker::Player,
            sound: Some("v.wav".into()),
            text: "hi".into(),
            stay: 2.0,
            jingle: None,
            clear: false,
            puppet: None,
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
fn a_client_takes_the_hosts_difficulty() {
    use crate::difficulty::Difficulty;
    use crate::rules::GameMode;
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.set_difficulty(Difficulty::Serious);
    assert_ne!(
        replica.game_mode().rules().difficulty(),
        Difficulty::Serious
    );
    host.step_seats(&[], DT);
    // It comes with the roster, which a host sends at once and then every couple of seconds.
    let events = take_events(&mut host);
    for e in &events {
        replica.apply_event(e);
    }
    assert_eq!(
        replica.game_mode().rules().difficulty(),
        Difficulty::Serious
    );
    // A host that is not in the list of levels (a newer one) leaves the client as it is.
    replica.apply_event(&NetEvent::Difficulty(200).encode());
    assert_eq!(
        replica.game_mode().rules().difficulty(),
        Difficulty::Serious
    );
    // And a host does not take the message of anybody.
    host.apply_event(&NetEvent::Difficulty(0).encode());
    assert_eq!(host.game_mode().rules().difficulty(), Difficulty::Serious);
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
fn a_hurt_seat_is_told_where_the_hardest_blow_came_from() {
    let (mut host, mut replica) = pair();
    host.seat_player(PlayerSlot(1), "Two");
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    let blow = |amount, direction| crate::damage::Damage {
        amount,
        damage_type: crate::projectile::DamageType::Bullet,
        dealer: crate::damage::Dealer::World,
        direction,
        point: Vec3::ZERO,
    };
    host.as_player(PlayerSlot(1), |s| {
        s.spawn_protection = 0.0;
        s.apply_damage_to_player(blow(5.0, Vec3::X));
        // It pushes towards -Z: it came from +Z.
        s.apply_damage_to_player(blow(30.0, Vec3::NEG_Z));
    });
    host.step_seats(&[], DT);
    let events = take_events(&mut host);
    let from = events.iter().find_map(|b| match NetEvent::decode(b) {
        Some(NetEvent::PlayerHurt { from, .. }) => Some(from),
        _ => None,
    });
    let from = from.expect("told").expect("a direction");
    assert!((from - Vec3::Z).length() < 1.0e-3, "{from}");

    // Over the loopback: the client keeps the direction for its HUD.
    apply_snapshot(&mut replica, 1, 0, &encode_snapshot(&host, PlayerSlot(1)));
    for event in &events {
        replica.apply_event(event);
    }
    assert!(replica.take_replica_events().iter().any(|e| matches!(
        e,
        NetEvent::PlayerHurt { from: Some(d), .. } if (*d - Vec3::Z).length() < 1.0e-3
    )));

    // The hits were used up: a later loss with no blow has no direction.
    host.as_player(PlayerSlot(1), |s| s.vitals.set_replicated(10.0, 0.0, true));
    host.step_seats(&[], DT);
    assert!(take_events(&mut host).iter().any(|b| matches!(
        NetEvent::decode(b),
        Some(NetEvent::PlayerHurt { from: None, .. })
    )));
}

/// The direction is a tail: without it the event is the five bytes an older build sends and reads.
#[test]
fn a_hurt_event_without_a_direction_keeps_the_old_layout() {
    let hurt = |from| NetEvent::PlayerHurt {
        slot: PlayerSlot(1),
        amount: 7,
        from,
    };
    let old = hurt(None).encode();
    assert_eq!(old, [20, 1, 7, 0]);
    let new = hurt(Some(Vec3::Y)).encode();
    assert_eq!(new.len(), old.len() + 6);
    assert_eq!(new[..old.len()], old[..]);
    assert_eq!(NetEvent::decode(&old), Some(hurt(None)));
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
            amount: 40,
            from: None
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
            slot: PlayerSlot(1),
            cause: DeathCause::Other,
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
        cause: DeathCause::Other,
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
    // T09-816: the time does not run before the client's first action, then 3 s from it.
    for _ in 0..600 {
        host.step_seats(&[], DT);
    }
    let waiting = host.as_player(PlayerSlot(1), |s| s.spawn_protection);
    assert!(waiting.unwrap() > 3.0);
    host.step_seats(&[(PlayerSlot(1), NetInput::default())], DT);
    for _ in 0..150 {
        host.step_seats(&[], DT);
    }
    let left = host.as_player(PlayerSlot(1), |s| s.spawn_protection);
    assert!(left.unwrap() > 0.0, "{left:?}");
    for _ in 0..60 {
        host.step_seats(&[], DT);
    }
    assert!(
        host.as_player(PlayerSlot(1), |s| s.spawn_protection)
            .unwrap()
            <= 0.0
    );
}

/// T09-269: the host's end of the campaign reaches the client once, with the ending movie.
#[test]
fn the_campaigns_end_is_told_to_the_client_once() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &bytes);

    host.gameplay_mut().queue_end_sequence("END.ogv");
    host.step_seats(&[], DT);
    host.step_seats(&[], DT);
    let events = take_events(&mut host);
    assert_eq!(events.len(), 1, "told once");
    replica.apply_event(&events[0]);
    assert_eq!(
        replica.take_replica_events(),
        [NetEvent::CampaignEnd("END.ogv".into())]
    );
    assert!(take_events(&mut host).is_empty());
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
fn a_replicas_music_fades_in_to_what_the_host_plays() {
    let (_, mut replica) = pair();
    let mut slots: [(Option<String>, f32); 6] = std::array::from_fn(|_| (None, 1.0));
    slots[0].0 = Some("Music/relax.ogg".into());
    replica
        .gameplay_mut()
        .apply_music_sync(&crate::music::MusicSync {
            current: Some(0),
            slots,
        });
    // A client's frames only predict; it never calls `update`.
    for tick in 1..=1200 {
        CoopReplica::predict(&mut replica, tick, &NetInput::default(), DT);
    }
    let view = replica.gameplay().music_view();
    assert!(view.slots[0].gain > 0.99, "gain {}", view.slots[0].gain);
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

// ---- relevancy and the byte budget (T08-051) -------------------------------------------------

const HORDE_STEP: f32 = 0.1;

/// What a horde run measured.
struct HordeRun {
    full: usize,
    first: usize,
    max: usize,
    mean: usize,
    worst_age: u32,
    worst_near_age: u32,
    dropped: usize,
    /// Mean size of the byte delta against the snapshot before it.
    delta_mean: usize,
}

/// `total` puppets round one player: 12 within 30 m, 28 within 80 m, the rest far. The near ones
/// and the first `far_moving` far ones move every tick; the others sleep.
fn run_horde(total: usize, far_moving: usize, cap: usize, ticks: u32) -> HordeRun {
    let mut host = session();
    let mut replica = session();
    let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let mut records = Vec::new();
    let mut at = Vec::new();
    for i in 0..total {
        let (r, a) = match i {
            0..12 => (18.0 + i as f32, i as f32 * 0.5),
            12..40 => (45.0 + (i - 12) as f32, i as f32 * 0.7),
            _ => (100.0 + (i % 60) as f32 * 6.0, i as f32 * 0.9),
        };
        let p = [feet.x + r * a.cos(), feet.y, feet.z + r * a.sin()];
        at.push(p);
        records.push(puppet(1000 + i as u32, p));
    }
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    host.set_coop_budget(relevancy::Budget {
        cap_bytes: cap,
        ..relevancy::Budget::default()
    });
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    assert_eq!(ids.len(), total);
    let full = encode_snapshot(&host, PlayerSlot(1)).len();
    let first = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &first);
    let (mut max, mut sum, mut dropped) = (0, 0, 0);
    let (mut delta_sum, mut prev) = (0usize, first.clone());
    let (mut worst_age, mut worst_near_age) = (0, 0);
    for t in 1..=ticks {
        for (k, id) in ids.iter().enumerate() {
            let moving = k < 40 || k < 40 + far_moving;
            if moving {
                let p = host.gameplay_mut().puppet_mut(*id).unwrap();
                p.position.x = at[k][0] + HORDE_STEP * t as f32;
            }
        }
        let bytes = encode_snapshot_budgeted(&host, PlayerSlot(1));
        let cost = host.coop_budget_stats(PlayerSlot(1)).unwrap().bytes;
        max = max.max(cost);
        sum += cost;
        delta_sum += ss2_transport::delta::encode_delta(&prev, &bytes).len();
        prev.clone_from(&bytes);
        dropped += host.coop_budget_stats(PlayerSlot(1)).unwrap().dropped;
        apply_snapshot(&mut replica, 1 + t, 0, &bytes);
        if t > 20 {
            for (k, id) in ids.iter().enumerate() {
                if k < 40 + far_moving {
                    let seen = replica
                        .gameplay()
                        .puppet(*id)
                        .expect("never lost")
                        .position
                        .x;
                    let sent_t = ((seen - at[k][0]) / HORDE_STEP).round() as i64;
                    let age = (i64::from(t) - sent_t).max(0) as u32;
                    worst_age = worst_age.max(age);
                    if k < 40 {
                        worst_near_age = worst_near_age.max(age);
                    }
                }
            }
        }
    }
    assert_eq!(replica.gameplay().puppet_count(), total, "none was lost");
    println!(
        "{total} puppets ({far_moving} far moving), cap {cap}: whole {full} B, first {} B, \
         steady max {max} B, mean {} B, worst age {worst_age}, near {worst_near_age}, \
         dropped/snapshot {}, delta mean {} B",
        first.len(),
        sum / ticks as usize,
        dropped / ticks as usize,
        delta_sum / ticks as usize
    );
    HordeRun {
        full,
        first: first.len(),
        max,
        mean: sum / ticks as usize,
        worst_age,
        worst_near_age,
        dropped,
        delta_mean: delta_sum / ticks as usize,
    }
}

#[test]
fn a_horde_of_300_stays_under_the_cap() {
    let r = run_horde(300, 100, 6000, 60);
    assert!(r.full > 6000, "whole is {} B", r.full);
    assert!(r.first >= r.full - 64, "the first one is whole");
    assert!(r.max <= 6000, "max {} B", r.max);
    // The layout is stable: a snapshot differs from the one before in a few hundred bytes (the
    // packed layout of T08-051 took 839 B for 300 and 750 B for 800 puppets).
    assert!(r.delta_mean < 400, "delta mean {} B", r.delta_mean);
    assert!(
        r.worst_near_age <= 1,
        "near puppets: age {}",
        r.worst_near_age
    );
    assert!(r.worst_age <= 8, "worst age {}", r.worst_age);
}

#[test]
fn a_horde_of_800_stays_under_the_cap() {
    let r = run_horde(800, 150, 6000, 60);
    assert!(r.full > 6000 * 4, "whole is {} B", r.full);
    assert!(r.max <= 6000, "max {} B", r.max);
    // The layout is stable: a snapshot differs from the one before in a few hundred bytes (the
    // packed layout of T08-051 took 839 B for 300 and 750 B for 800 puppets).
    assert!(r.delta_mean < 400, "delta mean {} B", r.delta_mean);
    assert!(
        r.worst_near_age <= 1,
        "near puppets: age {}",
        r.worst_near_age
    );
    assert!(r.worst_age <= 8, "worst age {}", r.worst_age);
    assert!(r.mean < r.max + 1);
}

#[test]
fn a_horde_that_all_moves_keeps_the_cap_and_the_near_ones() {
    // Worse than a real fight: 760 far puppets all move every tick. The guard cannot hold, the
    // cap and the near set must.
    let r = run_horde(800, 760, 6000, 60);
    assert!(r.max <= 6000, "max {} B", r.max);
    assert!(
        r.worst_near_age <= 1,
        "near puppets: age {}",
        r.worst_near_age
    );
    println!("far starvation without room: {} snapshots", r.worst_age);
    assert!(r.dropped > 0);
}

/// T08-118: a wave of attackers all over a level, far from the players, and one that fights near them.
/// Returns (how many snapshots the near one waited at most, how many entities went over the cap at most).
fn run_far_attackers(far: usize, ticks: u32) -> (u32, usize) {
    let mut host = session();
    let mut replica = session();
    let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let mut records = vec![puppet(900, [feet.x + 60.0, feet.y, feet.z])];
    for i in 0..far {
        let a = i as f32 * 0.7;
        records.push(puppet(
            1000 + i as u32,
            [feet.x + 300.0 * a.cos(), feet.y, feet.z + 300.0 * a.sin()],
        ));
    }
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    let near = host
        .gameplay()
        .alive_puppets()
        .find(|p| p.position.distance(feet) < 100.0)
        .map(|p| p.entity)
        .expect("the near one");
    let at: Vec<f32> = ids
        .iter()
        .map(|id| host.gameplay().puppet(*id).unwrap().position.x)
        .collect();
    for id in &ids {
        if *id != near {
            host.gameplay_mut().puppet_mut(*id).unwrap().ai.phase = crate::ai::AiPhase::Attack;
        }
    }
    let first = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &first);
    let (mut worst_wait, mut most_forced) = (0, 0);
    for t in 1..=ticks {
        for (k, id) in ids.iter().enumerate() {
            host.gameplay_mut().puppet_mut(*id).unwrap().position.x = at[k] + HORDE_STEP * t as f32;
        }
        let bytes = encode_snapshot_budgeted(&host, PlayerSlot(1));
        most_forced = most_forced.max(host.coop_budget_stats(PlayerSlot(1)).unwrap().forced);
        apply_snapshot(&mut replica, 1 + t, 0, &bytes);
        let k = ids.iter().position(|id| *id == near).unwrap();
        let seen = replica
            .gameplay()
            .puppet(near)
            .expect("never lost")
            .position
            .x;
        let sent_t = ((seen - at[k]) / HORDE_STEP).round() as i64;
        worst_wait = worst_wait.max((i64::from(t) - sent_t).max(0) as u32);
    }
    (worst_wait, most_forced)
}

#[test]
fn attackers_far_away_do_not_take_the_room_of_one_that_fights_near_a_player() {
    // 300 attackers 300 m away, all moving at every snapshot, used to be told at every one of them whatever the cap
    // (they count as urgent), and the one that fought 60 m from the player waited for the rest: half a minute in a wave.
    let (wait, forced) = run_far_attackers(300, 60);
    println!(
        "far attackers: the near one waited {wait} snapshots at most; {forced} went over the cap"
    );
    assert!(forced < 20, "{forced} over the cap");
    assert!(wait <= 3, "the near one waited {wait} snapshots");
}

/// T08-118: `crowd` puppets within 30 m of the player, all moving at every snapshot (they must all go), and one far puppet
/// that moves once, at the fifth snapshot. How many snapshots after that the replica had the move (`None`: never within
/// 60), with `may_floor` bytes left for what may wait.
fn run_crowd(may_floor: usize, crowd: u32) -> Option<u32> {
    let mut host = session();
    let mut replica = session();
    let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let mut records = vec![puppet(900, [feet.x + 200.0, feet.y, feet.z])];
    for i in 0..crowd {
        let a = i as f32 * 0.7;
        let r = 10.0 + (i % 20) as f32;
        records.push(puppet(
            1000 + i,
            [feet.x + r * a.cos(), feet.y, feet.z + r * a.sin()],
        ));
    }
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    host.set_coop_budget(relevancy::Budget {
        may_floor,
        ..relevancy::Budget::default()
    });
    let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    let far = host
        .gameplay()
        .alive_puppets()
        .find(|p| p.position.distance(feet) > 100.0)
        .map(|p| p.entity)
        .expect("the far one");
    let at: Vec<f32> = ids
        .iter()
        .map(|id| host.gameplay().puppet(*id).unwrap().position.x)
        .collect();
    let first = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &first);
    let mut told_at = None;
    for t in 1..=60u32 {
        for (k, id) in ids.iter().enumerate() {
            let moves = *id != far || t == 5;
            if moves {
                host.gameplay_mut().puppet_mut(*id).unwrap().position.x =
                    at[k] + HORDE_STEP * t as f32;
            }
        }
        let bytes = encode_snapshot_budgeted(&host, PlayerSlot(1));
        apply_snapshot(&mut replica, 1 + t, 0, &bytes);
        let seen = replica
            .gameplay()
            .puppet(far)
            .expect("never lost")
            .position
            .x;
        let k = ids.iter().position(|id| *id == far).unwrap();
        if told_at.is_none() && (seen - at[k]).abs() > 0.01 {
            told_at = Some(t);
        }
    }
    told_at.map(|t| t - 5)
}

#[test]
fn a_crowd_round_the_players_cannot_keep_a_far_puppet_from_arriving() {
    // With the cap spent on the crowd the far puppet was never told (35 s in a wave of 150); now it has a floor of its own.
    let without = run_crowd(0, 300);
    let with = run_crowd(relevancy::Budget::default().may_floor, 300);
    println!("the far puppet's move came {with:?} snapshots after it (with no floor: {without:?})");
    assert_eq!(without, None, "the cap alone starves it");
    assert!(
        with.is_some_and(|n| n <= 12),
        "told {with:?} snapshots late"
    );
}

#[test]
fn the_floor_for_what_may_wait_has_no_edge_just_under_the_pool() {
    // The room for the far puppet is the larger of what the pool has left and the floor, so a crowd that leaves a few
    // bytes (just under the pool) starves it no more than one that fills the pool: at no size of the crowd.
    let floor = relevancy::Budget::default().may_floor;
    let starved: Vec<u32> = (60..=300)
        .filter(|n| !run_crowd(floor, *n).is_some_and(|late| late <= 12))
        .collect();
    assert!(
        starved.is_empty(),
        "the far puppet was not told within 12 snapshots with a crowd of {starved:?}"
    );
}

#[test]
fn a_partial_snapshot_never_removes_a_far_puppet_but_a_death_does() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    let first = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &first);
    assert_eq!(replica.gameplay().puppet_count(), 3);
    // A quiet snapshot sends (almost) no puppet, and the replica keeps all three.
    run(&mut host, 2);
    let quiet = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &quiet);
    assert_eq!(replica.gameplay().puppet_count(), 3, "absent is not gone");
    assert!(
        ss2_transport::delta::encode_delta(&first, &quiet).len() < first.len() / 4,
        "a quiet snapshot is a small delta"
    );
    // A death is named.
    let victim = host.gameplay().alive_puppets().next().unwrap().entity;
    host.gameplay_mut().puppet_mut(victim).unwrap().alive = false;
    host.gameplay_mut().sync_deaths();
    run(&mut host, 2);
    let after = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &after);
    assert_eq!(replica.gameplay().puppet_count(), 2);
    assert!(replica.gameplay().puppet(victim).is_none());
}

// ---- snapshot acknowledgements, the screen cone (T08-056) -----------------------------------

/// Host tick a snapshot is sent under in these tests: its number.
fn snap_with_acks(host: &PlaySession, n: u32, acked: &[u32]) -> Vec<u8> {
    host.coop_set_client_ack(1, n, acked);
    encode_snapshot_budgeted(host, PlayerSlot(1))
}

fn sent_of(host: &PlaySession) -> usize {
    host.coop_budget_stats(PlayerSlot(1)).unwrap().sent
}

#[test]
fn confirmed_entities_are_not_sent_again_but_unconfirmed_ones_are() {
    // Every snapshot confirmed: a settled world costs no records at all.
    let (mut host, _) = pair();
    run(&mut host, 90);
    let mut acked = Vec::new();
    let mut later = 0;
    for n in 1..=100u32 {
        let _ = snap_with_acks(&host, n, &acked);
        acked.push(n);
        if n > 30 {
            later += sent_of(&host);
        }
    }
    assert_eq!(later, 0, "nothing is sent again while confirmed");
    // The same world for one who has confirmed nothing yet: everything goes each time (T08-125).
    let (mut host, _) = pair();
    run(&mut host, 90);
    for n in 1..=10u32 {
        let bytes = snap_with_acks(&host, n, &[]);
        assert_eq!(bytes[3], 0, "whole, snapshot {n}");
        assert!(sent_of(&host) >= 5, "{}", sent_of(&host));
    }
}

#[test]
fn a_lost_snapshot_is_resent_though_a_later_one_was_confirmed() {
    let (mut host, _) = pair();
    run(&mut host, 90);
    let mut acked = vec![];
    let _ = snap_with_acks(&host, 1, &acked);
    acked.push(1);
    // Move one puppet; snapshot 2 carries it and is lost (never confirmed).
    let id = host.gameplay().alive_puppets().next().unwrap().entity;
    host.gameplay_mut().puppet_mut(id).unwrap().position.x += 1.0;
    let _ = snap_with_acks(&host, 2, &acked);
    assert!(sent_of(&host) >= 1);
    let mut again = 0;
    for n in 3..=12u32 {
        let _ = snap_with_acks(&host, n, &acked);
        acked.push(n);
        again += sent_of(&host);
    }
    assert_eq!(again, 1, "exactly one resend of the lost record");
}

#[test]
fn a_client_that_stops_confirming_gets_a_whole_snapshot() {
    let (mut host, _) = pair();
    run(&mut host, 10);
    let _ = snap_with_acks(&host, 1, &[]);
    let mut whole_at = None;
    for n in 2..=80u32 {
        let acked = if n == 2 { vec![1] } else { vec![] };
        let bytes = snap_with_acks(&host, n, &acked);
        if bytes[3] == 0 {
            whole_at = Some(n);
            break;
        }
    }
    let n = whole_at.expect("a whole snapshot came");
    assert!(
        (46..=50).contains(&n),
        "after about 1.5 s of snapshots: {n}"
    );
}

#[test]
fn a_far_puppet_in_view_is_near_and_one_behind_is_not() {
    let cfg = relevancy::Budget::default();
    let (host, _) = pair();
    let mut p = session_players(&host)[0];
    p.feet = Vec3::ZERO;
    p.yaw = 0.0; // looks along -Z
    assert!(relevancy::in_cone(&p, Vec3::new(5.0, 0.0, -120.0), &cfg));
    assert!(!relevancy::in_cone(&p, Vec3::new(0.0, 0.0, 120.0), &cfg));
    assert!(
        !relevancy::in_cone(&p, Vec3::new(0.0, 0.0, -200.0), &cfg),
        "too far"
    );
}

/// What the host does at a team wipe, reduced to what the replica can see: its world is made
/// again from the level, the epoch grows, every client gets a whole snapshot.
fn wipe(host: &mut PlaySession) {
    let level = host.level_boot.as_deref().expect("the level copy").clone();
    host.gameplay = level;
    host.world_epoch = host.world_epoch.wrapping_add(1);
    host.coop_views_resync_all();
}

#[test]
fn a_replica_follows_a_world_the_host_made_again() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    apply_snapshot(&mut replica, 5, 0, &encode_snapshot(&host, PlayerSlot(1)));
    // A puppet dies; the replica removes it and cannot make a placed one again by itself.
    let victim = host.gameplay().alive_puppets().next().unwrap().entity;
    host.gameplay_mut().puppet_mut(victim).unwrap().alive = false;
    host.gameplay_mut().sync_deaths();
    run(&mut host, 2);
    apply_snapshot(&mut replica, 7, 0, &encode_snapshot(&host, PlayerSlot(1)));
    assert!(replica.gameplay().puppet(victim).is_none());

    // The old epoch's snapshot, built before the wipe, arrives after the new one: ignored.
    let old = encode_snapshot(&host, PlayerSlot(1));
    wipe(&mut host);
    let fresh = encode_snapshot_budgeted(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 9, 0, &fresh);
    assert_eq!(
        replica.gameplay().puppet_count(),
        3,
        "all placed puppets are back"
    );
    assert!(
        replica.gameplay().puppet(victim).is_some(),
        "with the same id"
    );
    let applied = replica.replica_progress().1;
    apply_snapshot(&mut replica, 10, 0, &old);
    assert_eq!(
        replica.replica_progress().1,
        applied,
        "an older epoch is dropped"
    );
    assert!(replica.take_replica_events().is_empty());
}

#[test]
fn a_partial_snapshot_of_a_new_epoch_waits_for_a_whole_one() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    apply_snapshot(
        &mut replica,
        5,
        0,
        &encode_snapshot_budgeted(&host, PlayerSlot(1)),
    );
    run(&mut host, 1);
    let partial = encode_snapshot_budgeted(&host, PlayerSlot(1));
    host.world_epoch = host.world_epoch.wrapping_add(1);
    // Forge a partial snapshot of the new epoch from the one just made.
    let mut forged = partial.clone();
    forged[1] = host.world_epoch;
    let applied = replica.replica_progress().1;
    apply_snapshot(&mut replica, 8, 0, &forged);
    assert_eq!(replica.replica_progress().1, applied, "waits");
}

#[test]
fn the_restore_event_round_trips_and_is_a_key_event() {
    let e = NetEvent::ChapterRestored { chapter: 77 };
    assert!(e.is_key());
    assert_eq!(NetEvent::decode(&e.encode()), Some(e));
}

// ---- T08-063: how the other players sound on a replica ---------------------------------------

/// A replica that has applied a snapshot with two seats (the replica is slot 1, the host seat is slot 0).
fn replica_with_two() -> (PlaySession, PlaySession) {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &bytes);
    (host, replica)
}

#[test]
fn a_pain_cry_of_another_player_is_placed_and_not_repeated_within_the_gap() {
    use crate::world_sounds::WorldSound;
    let (_host, mut replica) = replica_with_two();
    let hurt = |amount| {
        NetEvent::PlayerHurt {
            slot: PlayerSlot(0),
            amount,
            from: None,
        }
        .encode()
    };
    replica.apply_event(&hurt(30));
    let heard = replica.gameplay_mut().take_world_sounds();
    assert!(
        matches!(
            heard.as_slice(),
            [WorldSound::OtherPlayer {
                event: "WoundStrong",
                ..
            }]
        ),
        "{heard:?}"
    );
    // A burning player is hurt every tick: one cry.
    replica.apply_event(&hurt(2));
    assert!(replica.gameplay_mut().take_world_sounds().is_empty());
    // Later, another cry.
    replica.play_time += crate::world_sounds::WOUND_GAP + 0.1;
    replica.apply_event(&hurt(2));
    let heard = replica.gameplay_mut().take_world_sounds();
    assert!(matches!(
        heard.as_slice(),
        [WorldSound::OtherPlayer {
            event: "WoundWeak",
            ..
        }]
    ));
    // The events for the HUD are still kept.
    assert_eq!(replica.take_replica_events().len(), 3);
}

#[test]
fn the_own_cries_are_the_listeners_and_a_death_is_heard_once() {
    use crate::world_sounds::WorldSound;
    let (_host, mut replica) = replica_with_two();
    replica.apply_event(
        &NetEvent::PlayerHurt {
            slot: PlayerSlot(1),
            amount: 3,
            from: None,
        }
        .encode(),
    );
    assert_eq!(
        replica.gameplay_mut().take_world_sounds(),
        [WorldSound::Player { event: "WoundWeak" }]
    );
    replica.apply_event(
        &NetEvent::PlayerDied {
            slot: PlayerSlot(0),
            cause: DeathCause::Other,
        }
        .encode(),
    );
    let heard = replica.gameplay_mut().take_world_sounds();
    assert!(matches!(
        heard.as_slice(),
        [WorldSound::OtherPlayer { event: "Death", .. }]
    ));
}

#[test]
fn a_pickup_is_the_takers_own_sound_and_a_placed_one_for_the_others() {
    use crate::world_sounds::WorldSound;
    let (_host, mut replica) = replica_with_two();
    replica.apply_event(
        &NetEvent::PickedUp {
            slot: PlayerSlot(1),
            model: "i.mdl".into(),
        }
        .encode(),
    );
    replica.apply_event(
        &NetEvent::PickedUp {
            slot: PlayerSlot(0),
            model: "i.mdl".into(),
        }
        .encode(),
    );
    let heard = replica.gameplay_mut().take_world_sounds();
    assert!(
        matches!(
            heard.as_slice(),
            [WorldSound::PickedUp { .. }, WorldSound::OtherPickup { .. }]
        ),
        "{heard:?}"
    );
}

#[test]
fn a_host_seat_tells_nothing_of_its_voice_to_clients_and_hears_a_remote_seat_placed() {
    use crate::world_sounds::WorldSound;
    let (mut host, _) = pair();
    host.seat_player(PlayerSlot(1), "Two");
    host.step_seats(&[], DT);
    let _ = host.gameplay_mut().take_world_sounds();
    let _ = take_events(&mut host);
    host.as_player(PlayerSlot(1), |s| s.vitals.set_replicated(0.0, 0.0, false));
    host.as_player(PlayerSlot(1), |s| s.queue_voice("Death"));
    host.as_player(PlayerSlot(1), |s| s.queue_voice("Jump"));
    host.queue_voice("Death");
    let heard = host.gameplay_mut().take_world_sounds();
    assert!(
        matches!(
            heard.as_slice(),
            [
                WorldSound::OtherPlayer { event: "Death", .. },
                WorldSound::Player { event: "Death" }
            ]
        ),
        "{heard:?}"
    );
}

#[test]
fn the_left_hand_weapon_of_a_seat_goes_through_the_snapshot() {
    let (mut host, mut replica) = pair();
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    run(&mut host, 2);
    let left_of = |r: &PlaySession| {
        r.replica_players()
            .iter()
            .find(|p| p.slot == PlayerSlot(1))
            .map(|p| p.left_weapon)
            .expect("the seat is in the snapshot")
    };
    host.set_held_weapon(PlayerSlot(1), Some(2));
    host.set_held_left_weapon(PlayerSlot(1), Some(2));
    let with = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &with);
    assert_eq!(left_of(&replica), Some(2));
    assert_eq!(
        replica.player_info(PlayerSlot(1)).unwrap().held_left_weapon,
        Some(2)
    );
    // Put away: none again, and the record keeps its size (one byte, delta friendly).
    host.set_held_left_weapon(PlayerSlot(1), None);
    let without = encode_snapshot(&host, PlayerSlot(1));
    assert_eq!(with.len(), without.len());
    apply_snapshot(&mut replica, 4, 0, &without);
    assert_eq!(left_of(&replica), None);
    let delta = ss2_transport::delta::encode_delta(&with, &without).len();
    println!(
        "T08-065: the left weapon adds 1 byte a seat; a change of it costs a delta of {delta} bytes of {}",
        with.len()
    );
    assert!(delta < with.len() / 4);
}

#[test]
fn a_body_in_the_test_room_is_out_of_water() {
    let (host, _) = pair();
    assert!(host.wading_at(Vec3::new(0.0, 0.0, 0.0)).is_none());
}

/// T10-041: every machine knows who plays, and hears at once of one who left.
#[test]
fn a_replica_hears_of_who_joins_and_who_leaves() {
    let (mut host, mut replica) = pair();
    host.set_player_name(PlayerSlot::HOST, "Host");
    host.seat_player(PlayerSlot(1), "Ann");
    host.seat_player(PlayerSlot(2), "Bob");
    host.step_seats(&[], DT);
    for e in &take_events(&mut host) {
        replica.apply_event(e);
    }
    let names = |s: &PlaySession| s.team().unwrap().into_values().collect::<Vec<_>>();
    assert_eq!(names(&replica), ["Host", "Ann", "Bob"]);
    assert_eq!(names(&host), names(&replica));
    host.unseat_player(PlayerSlot(2));
    for e in &take_events(&mut host) {
        replica.apply_event(e);
    }
    assert_eq!(names(&replica), ["Host", "Ann"]);
}

/// T08-127: a guest on a server nobody plays on is alone there: the seat every game begins with, "Player", is not a second one.
#[test]
fn a_guest_alone_on_a_dedicated_server_is_the_only_player() {
    let (mut host, mut replica) = pair();
    let bodies = |s: &PlaySession| -> Vec<_> { s.gameplay().players().map(|(id, _)| id).collect() };
    let me = crate::entities::player_entity_id(1);
    host.host_only();
    assert!(host.seat_player(PlayerSlot(1), "Ann"));
    host.step_seats(&[], DT);
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &snap);
    assert_eq!(replica.seated(), [PlayerSlot(1)]);
    assert_eq!(bodies(&replica), [me]);
    // Nor after the world was made again.
    replica.replica_rebuild();
    assert!(bodies(&replica).iter().all(|id| *id == me));
    // The next one who comes is seen, and gone as he leaves.
    assert!(host.seat_player(PlayerSlot(2), "Bob"));
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &snap);
    assert_eq!(replica.seated(), [PlayerSlot(1), PlayerSlot(2)]);
    host.unseat_player(PlayerSlot(2));
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 3, 0, &snap);
    assert_eq!(replica.seated(), [PlayerSlot(1)]);
    assert_eq!(bodies(&replica), [me]);
}

/// T08-069: the host's name, the clients' names and the own name reach every machine, a late joiner too.
#[test]
fn the_roster_of_names_reaches_a_replica_before_and_after_its_first_snapshot() {
    let (mut host, mut replica) = pair();
    assert!(host.set_player_name(PlayerSlot::HOST, "Host"));
    assert!(host.seat_player(PlayerSlot(1), "Ann"));
    host.step_seats(&[], DT);
    let events = take_events(&mut host);
    let roster = events
        .iter()
        .filter(|b| matches!(NetEvent::decode(b), Some(NetEvent::Roster(_))))
        .count();
    assert_eq!(roster, 1, "told on the first tick of the seat");
    assert_eq!(replica.team(), None, "not told yet");
    // Applied before the first snapshot: the names do not wait for the world.
    for e in &events {
        replica.apply_event(e);
    }
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &snap);
    assert_eq!(replica.player_name(PlayerSlot::HOST), Some("Host"));
    assert_eq!(replica.player_name(PlayerSlot(1)), Some("Ann"));
    // A rename is told at once, the rest only now and then.
    assert!(take_events(&mut host).is_empty());
    host.set_player_name(PlayerSlot::HOST, "Boss");
    let again = take_events(&mut host);
    // The roster, and the looks, the difficulty, the music and the camera with it (state events repeated with the names).
    assert!(again.len() <= 5);
    for e in &again {
        replica.apply_event(e);
    }
    assert_eq!(replica.player_name(PlayerSlot::HOST), Some("Boss"));
}

/// T09-009: a client asks for its look, everybody is told, and the seat's next player starts as Sam.
#[test]
fn the_looks_of_the_players_reach_a_replica() {
    let (mut host, mut replica) = pair();
    let ann = PlayerSlot(1);
    assert!(host.seat_player(ann, "Ann"));
    host.set_player_look(PlayerSlot::HOST, "Bob");
    host.chat(ann, &format!("{}Yollanda", crate::player_look::LOOK_MARK));
    assert!(host.take_chat().is_empty(), "not something said");
    host.step_seats(&[], DT);
    for e in take_events(&mut host) {
        replica.apply_event(&e);
    }
    assert_eq!(replica.player_look(PlayerSlot::HOST), "bob");
    assert_eq!(replica.player_look(ann), "yollanda");
    crate::coop::CoopHost::remove_player(&mut host, ann);
    for e in take_events(&mut host) {
        replica.apply_event(&e);
    }
    assert_eq!(replica.player_look(ann), "");
    // Not a path, whoever asks.
    host.set_player_look(PlayerSlot::HOST, "../../x");
    assert_eq!(host.player_look(PlayerSlot::HOST), "");
}

#[test]
fn a_name_is_cut_and_a_roster_is_told_again_every_couple_of_seconds() {
    let (mut host, _replica) = pair();
    assert!(host.seat_player(PlayerSlot(1), "Ann"));
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    let long = "x".repeat(60);
    assert!(host.set_player_name(PlayerSlot(1), &long));
    assert_eq!(host.player_name(PlayerSlot(1)).unwrap().chars().count(), 24);
    assert!(!host.set_player_name(PlayerSlot(5), "Nobody"));
    let mut told = 0;
    for _ in 0..200 {
        told += take_events(&mut host)
            .iter()
            .filter(|b| matches!(NetEvent::decode(b), Some(NetEvent::Roster(_))))
            .count();
    }
    assert!((3..=4).contains(&told), "{told}");
}

// ---- T08-075: camera sequences ------------------------------------------------------------------

fn camera_record(id: u32) -> Record {
    Record::new(id, "SCameraEntity")
        .member(
            "CEntityProperties",
            "4",
            RecordValue::Text(format!("Cam{id}")),
        )
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member(
            "SCameraProperties",
            "1",
            RecordValue::Text("Default".into()),
        )
}

fn camera_clip(name: &str) -> ss2_format_ans::Animation {
    ss2_format_ans::Animation {
        name: name.into(),
        first_frame: 0,
        last_frame: 300,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

/// A host and a replica with one camera (id 10) that knows the clip `Default` (`known_on_replica`: the replica too).
fn camera_pair(known_on_replica: bool) -> (PlaySession, PlaySession, EntityId) {
    let (mut host, mut replica) = pair();
    let mut id = None;
    for (session, known) in [(&mut host, true), (&mut replica, known_on_replica)] {
        let report = session.gameplay_mut().spawn_records(&[camera_record(10)]);
        let cam = report.entities[0].1.unwrap();
        if known {
            session
                .gameplay_mut()
                .set_camera_animations(cam, vec![camera_clip("Default")]);
        }
        id = Some(cam);
    }
    (host, replica, id.unwrap())
}

fn joined(host: &mut PlaySession, replica: &mut PlaySession) {
    run(host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    let _ = take_events(host);
    let bytes = encode_snapshot(host, PlayerSlot(1));
    apply_snapshot(replica, 3, 0, &bytes);
}

fn skip_input() -> NetInput {
    NetInput {
        pressed: crate::coop::pressed::SKIP_CAMERA,
        ..NetInput::default()
    }
}

fn deliver(host: &mut PlaySession, replica: &mut PlaySession) -> usize {
    let events = take_events(host);
    for e in &events {
        replica.apply_event(e);
    }
    events.len()
}

/// The host's camera reaches the client once, plays there from its own clip, and its end reaches it once.
#[test]
fn the_hosts_camera_is_shown_to_the_client_and_ended_once() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    assert!(host.gameplay_mut().play_camera(cam, "Default"));
    for _ in 0..3 {
        host.step_seats(&[], DT);
    }
    assert_eq!(deliver(&mut host, &mut replica), 1, "told once");
    let shown = replica.gameplay().current_camera().expect("shown");
    assert_eq!(shown.entity, cam);
    assert!(shown.clip_known);
    host.step_seats(&[], DT);
    assert_eq!(deliver(&mut host, &mut replica), 0, "not told again");

    host.gameplay_mut().camera_user_break(cam);
    host.step_seats(&[], DT);
    assert_eq!(deliver(&mut host, &mut replica), 1);
    assert!(replica.gameplay().current_camera().is_none());
    host.step_seats(&[], DT);
    assert_eq!(deliver(&mut host, &mut replica), 0);
}

/// T08-114: the first guest of a host who watches a camera sees it too, though he missed the word of its beginning.
#[test]
fn who_joins_during_a_camera_is_shown_it_soon() {
    let (mut host, mut replica, cam) = camera_pair(true);
    run(&mut host, 2);
    assert!(host.gameplay_mut().play_camera(cam, "Default"));
    host.step_seats(&[], DT);
    joined(&mut host, &mut replica);
    assert!(replica.gameplay().current_camera().is_none());
    for _ in 0..=ROSTER_EVERY {
        host.step_seats(&[], DT);
        deliver(&mut host, &mut replica);
    }
    let shown = replica.gameplay().current_camera().expect("shown");
    assert_eq!(shown.entity, cam);
}

/// The host's player agrees to whatever scene plays (T08-171).
fn host_agrees(host: &mut PlaySession) {
    assert!(!host.vote_to_skip(PlayerSlot::HOST), "one of two");
    assert_eq!(host.skip_votes(), Some((1, 2)));
}

/// T08-171: one player's press ends no scene for the others: more than half of the team must want it, and who has left does
/// not count.
#[test]
fn a_scene_is_skipped_when_most_of_the_players_want_it() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    let play = |host: &mut PlaySession| {
        host.gameplay_mut().play_camera(cam, "Default");
        for _ in 0..3 {
            host.step_seats(&[], DT);
        }
    };
    let shown = |host: &PlaySession| host.gameplay().current_camera().is_some();
    play(&mut host);
    for _ in 0..3 {
        // His key goes down again and again: it is one vote.
        host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
        host.step_seats(&[(PlayerSlot(1), NetInput::default())], DT);
    }
    assert!(shown(&host));
    assert_eq!(host.skip_votes(), Some((1, 2)));
    host.gameplay_mut().take_script_messages();
    deliver(&mut host, &mut replica);
    replica.gameplay_mut().take_script_messages();
    assert!(host.vote_to_skip(PlayerSlot::HOST));
    assert!(!shown(&host));
    assert_eq!(host.skip_votes(), None);
    // T10-211: what was being said stops on every machine.
    host.step_seats(&[], DT);
    deliver(&mut host, &mut replica);
    for session in [&mut host, &mut replica] {
        let said = session.gameplay_mut().take_script_messages();
        assert!(matches!(&said[..], [line] if line.clear), "{said:?}");
    }
    // The next scene is another vote.
    play(&mut host);
    assert_eq!(host.skip_votes(), None);
    assert!(!host.vote_to_skip(PlayerSlot::HOST));
    assert!(shown(&host));
    // The other one leaves: the host's own is enough.
    host.unseat_player(PlayerSlot(1));
    host.step_seats(&[], DT);
    assert!(!shown(&host));
}

/// T08-180: who loads or has lost the line cannot vote, and the others do not wait for him; back again, he counts.
#[test]
fn a_scene_is_skipped_without_the_vote_of_one_who_is_away() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    let shown = |host: &PlaySession| host.gameplay().current_camera().is_some();
    host.gameplay_mut().play_camera(cam, "Default");
    host.step_seats(&[], DT);
    host_agrees(&mut host);
    host.step_seats(&[], DT);
    assert!(shown(&host), "the other one is here");
    crate::coop::CoopHost::set_away(&mut host, PlayerSlot(1), true);
    assert_eq!(host.skip_votes(), Some((1, 1)));
    host.step_seats(&[], DT);
    assert!(!shown(&host));
    // The vote of one who is away does not count either.
    crate::coop::CoopHost::set_away(&mut host, PlayerSlot(1), false);
    host.gameplay_mut().play_camera(cam, "Default");
    host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    assert_eq!(host.skip_votes(), Some((1, 2)));
    crate::coop::CoopHost::set_away(&mut host, PlayerSlot(1), true);
    host.step_seats(&[], DT);
    assert!(shown(&host));
    assert_eq!(host.skip_votes(), None);
    // His seat given to somebody else: that one is here.
    host.unseat_player(PlayerSlot(1));
    assert!(host.away.is_empty());
}

/// A client's skip reaches the host and breaks the camera for the script, once per press.
#[test]
fn a_clients_skip_breaks_the_hosts_camera() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    host.gameplay_mut().play_camera(cam, "Default");
    for _ in 0..3 {
        host.step_seats(&[], DT);
    }
    deliver(&mut host, &mut replica);
    assert!(host.gameplay().current_camera().is_some());
    host_agrees(&mut host);
    host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    assert!(host.gameplay().current_camera().is_none(), "broken");
    assert!(host.gameplay().camera_was_interrupted(cam));
    // The end, and that nobody talks on.
    assert_eq!(deliver(&mut host, &mut replica), 2);
    assert!(replica.gameplay().current_camera().is_none());

    // The press held on into the next camera does not break it: only a new press does.
    host.gameplay_mut().play_camera(cam, "Default");
    host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    host_agrees(&mut host);
    for _ in 0..3 {
        host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    }
    assert!(host.gameplay().current_camera().is_some());
    host.step_seats(&[(PlayerSlot(1), NetInput::default())], DT);
    host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    assert!(host.gameplay().current_camera().is_none());
}

/// A skip with no camera playing does nothing; a client that leaves mid-sequence ends nothing on the host.
#[test]
fn a_skip_without_a_camera_and_a_client_that_leaves_change_nothing() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    host.step_seats(&[(PlayerSlot(1), skip_input())], DT);
    assert!(host.gameplay().current_camera().is_none());
    host.gameplay_mut().play_camera(cam, "Default");
    for _ in 0..3 {
        host.step_seats(&[], DT);
    }
    host.unseat_player(PlayerSlot(1));
    host.step_seats(&[], DT);
    assert!(host.gameplay().current_camera().is_some());
}

/// A camera or clip the client does not have shows nothing there, and a late end is harmless.
#[test]
fn a_camera_the_client_cannot_show_shows_nothing() {
    let (mut host, mut replica, cam) = camera_pair(false);
    joined(&mut host, &mut replica);
    host.gameplay_mut().play_camera(cam, "Default");
    for _ in 0..3 {
        host.step_seats(&[], DT);
    }
    assert_eq!(deliver(&mut host, &mut replica), 1);
    assert!(replica.gameplay().current_camera().is_none());
    replica.apply_event(
        &NetEvent::CameraStarted {
            camera: 9999,
            clip: "x".into(),
        }
        .encode(),
    );
    assert!(replica.gameplay().current_camera().is_none());
    replica.apply_event(&NetEvent::CameraEnded.encode());
}

/// T08-013b: a joiner whose client is still loading is protected every tick, and the host starts its stream over
/// with a whole snapshot when it is ready.
#[test]
fn a_loading_joiner_is_protected_and_ready_means_a_whole_snapshot() {
    use crate::coop::CoopHost;
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    // A first snapshot is whole, the next ones are not.
    let first = encode_snapshot_budgeted(&host, PlayerSlot(1));
    assert_eq!(first[3], 0, "the first one is whole");
    host.step_seats(&[], DT);
    let steady = encode_snapshot_budgeted(&host, PlayerSlot(1));
    assert_eq!(steady[3], 1, "then partial");
    // The client loads for a long while: its body is kept safe every tick.
    for _ in 0..600 {
        host.protect_joiner(1);
        host.step_seats(&[], DT);
    }
    let left = host
        .as_player(PlayerSlot(1), |s| s.spawn_protection)
        .unwrap();
    assert!(left > 1.0, "still protected after 10 s of loading: {left}");
    // It is ready: whole again, and the replica takes the world from it.
    host.resync_client(1);
    let whole = encode_snapshot_budgeted(&host, PlayerSlot(1));
    assert_eq!(whole[3], 0);
    apply_snapshot(&mut replica, 3, 0, &whole);
    assert_eq!(replica.replica_players().len(), 2);
    // Once nobody asks, the protection runs out in its own time from the client's first action.
    host.step_seats(&[(PlayerSlot(1), NetInput::default())], DT);
    for _ in 0..200 {
        host.step_seats(&[], DT);
    }
    let left = host
        .as_player(PlayerSlot(1), |s| s.spawn_protection)
        .unwrap();
    assert!(left <= 0.0, "{left}");
}

/// T08-076: the secrets found so far reach a replica in every snapshot: a joiner's whole one, a later
/// find while it plays, and never more than the level has.
#[test]
fn the_secrets_found_reach_a_joiner_and_follow_later_finds() {
    let secret = |id: u32| Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, "CSecretEntity")
    };
    let records = [secret(11), secret(12), secret(13)];
    let (mut host, mut replica) = (session(), session());
    let report = host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    let find = |host: &mut PlaySession, index: usize| {
        let id = report.entities[index].1.unwrap();
        let outcome = host.gameplay_mut().action_for_test(
            crate::macros::MacroValue::Entity(id),
            "MarkFulfilled",
            &[],
        );
        assert!(!matches!(
            outcome,
            crate::macros::ActionOutcome::Unsupported
        ));
    };
    find(&mut host, 0);
    find(&mut host, 1);
    assert_eq!(host.gameplay().secrets_found(), 2);
    assert_eq!(replica.gameplay().secrets_found(), 0);
    // The joiner's whole snapshot carries them.
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    let whole = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &whole);
    assert_eq!(replica.gameplay().secrets_found(), 2);
    assert_eq!(replica.gameplay().secrets_total(), 3);
    // One more while the client plays.
    find(&mut host, 2);
    let next = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &next);
    assert_eq!(replica.gameplay().secrets_found(), 3);
    assert_eq!(
        replica.level_statistics(0).secrets,
        host.level_statistics(0).secrets
    );
}

/// T08-076: the music a script started on the host is started at the same track on a client that came
/// later, and a change is followed.
#[test]
fn the_hosts_scripted_music_reaches_a_joiner_and_follows_changes() {
    use crate::music::{ForceSound, MusicType};
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    host.gameplay_mut().music_mut().force_music(
        "Continuous",
        &ForceSound::Given(Some("Sounds/Music/boss.ogg".into())),
    );
    host.gameplay_mut().step_music(0.1);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    host.step_seats(&[], DT);
    let first = take_events(&mut host);
    // The joiner has no snapshot yet: the first telling is lost to it.
    for e in &first {
        replica.apply_event(e);
    }
    assert_eq!(replica.gameplay().music().current(), None);
    let whole = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &whole);
    // The roster's turn comes again within a couple of seconds.
    let mut told = false;
    for _ in 0..=ROSTER_EVERY {
        for e in take_events(&mut host) {
            told |= matches!(NetEvent::decode(&e), Some(NetEvent::Music(_)));
            replica.apply_event(&e);
        }
    }
    assert!(told);
    assert_eq!(
        host.gameplay().music().current(),
        Some(MusicType::Continuous)
    );
    let music = replica.gameplay().music();
    assert_eq!(music.current(), Some(MusicType::Continuous));
    assert_eq!(
        music.slot_sound(MusicType::Continuous),
        Some("Sounds/Music/boss.ogg")
    );
    let view = replica.gameplay().music_view();
    assert_eq!(
        view.slots[MusicType::Continuous.index()].sound.as_deref(),
        Some("Sounds/Music/boss.ogg")
    );
    // A change on the host is told at once, and the client's own fight watch does not undo it.
    host.gameplay_mut()
        .music_mut()
        .force_music("Relaxing", &ForceSound::Absent);
    for e in take_events(&mut host) {
        replica.apply_event(&e);
    }
    replica.gameplay_mut().step_music(10.0);
    assert_eq!(
        replica.gameplay().music().current(),
        Some(MusicType::Relaxing)
    );
}

/// T08-076: a joiner stands on the original's table spot (1 m left, 1 m back for slot 1), not a step to the side.
#[test]
fn a_joiner_stands_on_the_chapters_table_spot() {
    assert_eq!(crate::play::seats::chapter_spot(1), (-1.0, 1.0));
    assert_eq!(crate::play::seats::chapter_spot(15), (2.0, 2.0));
    let (mut host, _) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    let a = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let b = host.player_info(PlayerSlot(1)).unwrap().feet;
    let d = Vec3::new(b.x - a.x, 0.0, b.z - a.z).length();
    assert!((d - 2.0_f32.sqrt()).abs() < 0.05, "distance {d}");
}

/// T07-097: a joiner is not put over a drop: a start at the corner of a pillar has a table spot in the air beside it, and
/// he stands where the chapter puts the body then (before, he appeared in the air and fell off the pillar).
#[test]
fn a_joiner_is_not_put_over_a_drop() {
    let mut room = LevelScene::test_room();
    // A pillar 4 m high and 2 m across, with the start near its corner: slot 1's spot is 1 m aside and 1 m back.
    let mut pillar = room.instances[5];
    pillar.transform.translation = Vec3::new(6.0, 2.0, -6.0);
    pillar.transform.scale = Vec3::new(2.0, 4.0, 2.0);
    room.instances.push(pillar);
    let start = Vec3::new(5.3, 4.0, -5.3);
    room.spawns = vec![ss2_world::scene::SpawnPoint {
        position: start,
        yaw: 0.0,
    }];
    let physics = build_static(&room).unwrap();
    let mut host = PlaySession::new(Arc::new(room), physics);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    let guest = host.player_info(PlayerSlot(1)).unwrap().feet;
    assert!(
        guest.x >= 5.0 && guest.z <= -5.0,
        "the joiner stands on the pillar, not beside it: {guest:?}"
    );
}

/// T08-077: many entities' clips are split so that each event fits.
#[test]
fn script_clips_are_packed_into_events_that_fit() {
    let entity = |entity| crate::entities::NetClips {
        entity,
        clips: vec![
            crate::entities::NetClip {
                clip: "x".repeat(150),
                mode: crate::entities::MacroAnimMode::Once,
                start: 1,
                age: 0.0,
                offset: 0.0,
                seconds: None,
                speed: 1.0,
            };
            6
        ],
    };
    let lists: Vec<_> = events::pack_clips((0..20).map(entity)).collect();
    assert_eq!(lists.iter().map(Vec::len).sum::<usize>(), 20);
    for list in lists {
        let bytes = NetEvent::ScriptClips(list).encode();
        assert!(bytes.len() <= MAX_EVENT_BYTES, "{}", bytes.len());
        assert!(NetEvent::decode(&bytes).is_some());
    }
}

// ---- T08-081: fixes of a code review ------------------------------------------------------------

/// The camera is told again with the names: the client's play goes on, a client that was away ends its own, and one
/// that was still loading shows it with its first snapshot.
#[test]
fn the_camera_is_retold_without_starting_over() {
    let (mut host, mut replica, cam) = camera_pair(true);
    joined(&mut host, &mut replica);
    assert!(host.gameplay_mut().play_camera(cam, "Default"));
    for _ in 0..3 {
        host.step_seats(&[], DT);
    }
    deliver(&mut host, &mut replica);
    let began = replica.gameplay().current_camera().unwrap().started_tick;
    replica.gameplay_mut().replica_advance(1.0);
    let mut told = Vec::new();
    for _ in 0..70 {
        told.extend(take_events(&mut host));
    }
    let started =
        |b: &&Vec<u8>| matches!(NetEvent::decode(b), Some(NetEvent::CameraStarted { .. }));
    let retold = told.iter().find(started).expect("retold").clone();
    replica.apply_event(&retold);
    assert_eq!(
        replica.gameplay().current_camera().unwrap().started_tick,
        began
    );

    // Still loading: the message comes before the first snapshot.
    let (_, mut late, _) = camera_pair(true);
    late.apply_event(&retold);
    assert!(late.gameplay().current_camera().is_none());
    apply_snapshot(&mut late, 9, 0, &encode_snapshot(&host, PlayerSlot(1)));
    assert_eq!(late.gameplay().current_camera().expect("shown").entity, cam);

    // The end was lost: the next telling ends it.
    host.gameplay_mut().camera_user_break(cam);
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    for _ in 0..70 {
        for e in take_events(&mut host) {
            replica.apply_event(&e);
        }
    }
    assert!(replica.gameplay().current_camera().is_none());
}

/// After the world was made again each snapshot is whole until one is confirmed: a lost first one would otherwise
/// leave the client with partial ones only, which it drops.
#[test]
fn a_remade_world_is_sent_whole_until_a_snapshot_is_confirmed() {
    let (mut host, _) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(PlayerSlot(1), "Two"));
    let partial = |host: &PlaySession, tick: u32, acked: &[u32]| {
        host.coop_set_client_ack(1, tick, acked);
        encode_snapshot_budgeted(host, PlayerSlot(1))[3] != 0
    };
    assert!(!partial(&host, 10, &[]));
    assert!(partial(&host, 12, &[10]));
    // The world is made again.
    host.coop_views_resync_all();
    assert!(
        !partial(&host, 14, &[12]),
        "an old confirmation does not count"
    );
    assert!(!partial(&host, 16, &[]), "the first one may be lost");
    assert!(partial(&host, 18, &[14]));
}

/// T08-083: one broken epoch byte that moved the replica ahead does not make it ignore the host for good.
#[test]
fn a_replica_with_a_broken_epoch_takes_the_hosts_after_a_few_newer_snapshots() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    apply_snapshot(&mut replica, 5, 0, &encode_snapshot(&host, PlayerSlot(1)));
    // A whole snapshot with a broken epoch byte, high: the replica follows it.
    let mut broken = encode_snapshot(&host, PlayerSlot(1));
    broken[1] = broken[1].wrapping_add(64);
    apply_snapshot(&mut replica, 6, 0, &broken);
    let applied = replica.replica_progress().1;
    let good = encode_snapshot_budgeted(&host, PlayerSlot(1));
    for tick in 7..10 {
        apply_snapshot(&mut replica, tick, 0, &good);
    }
    assert_eq!(
        replica.replica_progress().1,
        applied + 1,
        "the third is taken"
    );
    apply_snapshot(&mut replica, 10, 0, &good);
    assert_eq!(replica.replica_progress().1, applied + 2);
}

/// T08-083: the same when the broken byte left the replica behind and only partial snapshots follow.
#[test]
fn a_replica_behind_by_a_broken_epoch_takes_partial_snapshots_after_a_few() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    let mut broken = encode_snapshot_budgeted(&host, PlayerSlot(1));
    broken[1] = broken[1].wrapping_sub(3);
    apply_snapshot(&mut replica, 5, 0, &broken);
    run(&mut host, 1);
    let good = encode_snapshot_budgeted(&host, PlayerSlot(1));
    let applied = replica.replica_progress().1;
    for tick in 6..8 {
        apply_snapshot(&mut replica, tick, 0, &good);
    }
    assert_eq!(replica.replica_progress().1, applied, "waits");
    apply_snapshot(&mut replica, 8, 0, &good);
    assert_eq!(replica.replica_progress().1, applied + 1);
}

/// T08-083: a script's one-shot sound that came with a rebuild of the world is still heard.
#[test]
fn a_one_shot_static_sound_survives_the_replicas_rebuild() {
    use crate::entities::StaticSoundCommand as C;
    let (_, mut replica) = pair();
    let once = C::PlayOnce(EntityId::from_u64(77));
    replica.gameplay_mut().inject_static_sound(once);
    replica
        .gameplay_mut()
        .inject_static_sound(C::PlayLooping(EntityId::from_u64(78)));
    replica.replica_rebuild();
    assert_eq!(replica.gameplay_mut().take_static_sound_commands(), [once]);
}

/// T08-022c: a co-op save loaded by one player alone has no ghost of the other.
#[test]
fn a_co_op_save_loaded_alone_has_one_player() {
    let (mut host, _) = pair();
    host.seat_player(PlayerSlot(1), "A");
    host.step_seats(&[], DT);
    assert_eq!(host.player_count(), 2);
    assert_eq!(host.gameplay().players().count(), 2);
    let bytes = host.save_state().expect("encodes");
    let mut alone = session();
    alone.load_state(&bytes).expect("loads");
    assert_eq!(alone.player_count(), 1);
    assert_eq!(alone.gameplay().players().count(), 1);
    // With the player there again it is two.
    assert!(alone.seat_player(PlayerSlot(1), "A"));
    alone.step_seats(&[], DT);
    assert_eq!(alone.player_count(), 2);
    assert_eq!(alone.gameplay().players().count(), 2);
}

/// T08-083: the co-op copy of the sound commands is not saved, a save that has it loads, and a host goes on copying.
#[test]
fn the_static_sound_tap_is_not_saved() {
    let (mut host, _) = pair();
    host.gameplay_mut().net_tap(true);
    host.seat_player(PlayerSlot(1), "A");
    host.coop_tap_refresh();
    let bytes = host.save_state().expect("encodes");
    let mut whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).expect("reads back");
    let rmpv::Value::Map(pairs) = &mut whole else {
        panic!("a state is a map");
    };
    let rmpv::Value::Map(fields) = pairs
        .iter_mut()
        .find(|(key, _)| key.as_str() == Some("gameplay"))
        .map(|(_, value)| value)
        .expect("the world is saved")
    else {
        panic!("a world is a map");
    };
    assert!(
        fields
            .iter()
            .all(|(k, _)| k.as_str() != Some("tap_statics"))
    );
    // An older save carries it.
    fields.push(("tap_statics".into(), rmpv::Value::Array(Vec::new())));
    let mut older = Vec::new();
    rmpv::encode::write_value(&mut older, &whole).expect("encodes");
    host.load_state(&older).expect("an older save loads");
    host.gameplay_mut()
        .inject_static_sound(crate::entities::StaticSoundCommand::PlayOnce(
            EntityId::from_u64(77),
        ));
    let _ = host.gameplay_mut().take_static_sound_commands();
    assert_eq!(host.gameplay_mut().net_tap_take().statics.len(), 1);
}

/// T09-775: a client's Netricsa page and way markers are the host's mission, and only changes are told.
#[test]
fn the_hosts_mission_reaches_the_client() {
    use crate::entities::{MissionSync, ObjectiveState};
    let records = [
        Record::new(21, "SMissionObjectiveEntity"),
        Record::new(22, "SNavigationalBeaconEntity"),
    ];
    let mut host = session();
    let mut replica = session();
    let report = host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    let id = |i| crate::entities::player_entity_id(i).to_u64();
    assert_eq!(host.gameplay().mission_sync(), MissionSync::default());
    let objective = report.entities[0].1.expect("the objective");
    let beacon = report.entities[1].1.expect("the beacon");
    let told = MissionSync {
        objectives: vec![(objective.to_u64(), 1, 4)],
        beacons: vec![beacon.to_u64(), 999],
        icons: vec![id(1)],
    };
    apply_snapshot(&mut replica, 1, 0, &encode_snapshot(&host, PlayerSlot(1)));
    replica.apply_event(&NetEvent::Mission(told).encode());
    let world = replica.gameplay();
    assert_eq!(
        world.objective(objective).unwrap().state,
        ObjectiveState::Activated
    );
    assert_eq!(world.objective(objective).unwrap().slot, 4);
    assert!(world.beacon_active(beacon));
    assert!(world.netricsa_icon_shown(crate::entities::player_entity_id(1)));
    // An empty one takes it all back.
    replica.apply_event(&NetEvent::Mission(MissionSync::default()).encode());
    assert!(!replica.gameplay().beacon_active(beacon));
    assert_eq!(replica.gameplay().mission_sync(), MissionSync::default());
}

/// T09-775: a client that died reads the prompt, and one with no life left does not; its lives are the host's.
#[test]
fn a_clients_respawn_prompt_and_lives_follow_the_host() {
    let (mut host, mut replica) = replica_with_two();
    assert!(!replica.waiting_to_respawn());
    host.as_player(PlayerSlot(1), |s| {
        s.vitals.set_replicated(0.0, 0.0, false);
        s.game_mode.set_lives_state(2, false);
    });
    apply_snapshot(&mut replica, 4, 0, &encode_snapshot(&host, PlayerSlot(1)));
    assert_eq!(replica.game_mode().lives_state(), (2, false));
    assert!(replica.waiting_to_respawn());
    assert!(!replica.out_of_lives_in_team());
    host.as_player(PlayerSlot(1), |s| s.game_mode.set_lives_state(0, true));
    apply_snapshot(&mut replica, 5, 0, &encode_snapshot(&host, PlayerSlot(1)));
    assert!(!replica.waiting_to_respawn());
    assert!(replica.out_of_lives_in_team());
}

/// T08-176: a guest shows and counts by the host's rules: no lives, endless ammunition, more enemies; and by the usual ones
/// when the host sets them back, or is too old to say.
#[test]
fn a_guest_goes_by_the_hosts_rules() {
    use crate::rules::{GameMode as _, GameRuleToggles};
    let (mut host, mut replica) = replica_with_two();
    let mut tick = 10;
    let mut show = |host: &PlaySession, replica: &mut PlaySession| {
        tick += 1;
        apply_snapshot(replica, tick, 0, &encode_snapshot(host, PlayerSlot(1)));
        let endless = replica.game_mode().rules().infinite_ammo();
        let lives = replica.game_mode().lives_left().is_some();
        (endless, lives, replica.enemy_multiplier())
    };
    let plain = encode_snapshot(&host, PlayerSlot(1)).len();
    assert_eq!(show(&host, &mut replica), (false, true, 1));
    let usual = *host.game_mode().rules().toggles();
    host.game_mode_mut()
        .rules_mut()
        .set_toggles(GameRuleToggles {
            infinite_ammo: true,
            use_lives: false,
            enemy_multiplier: 2,
            // Two players: one more.
            enemy_multiplier_per_player: 100,
            ..usual
        });
    assert_eq!(host.enemy_multiplier(), 3);
    assert_eq!(show(&host, &mut replica), (true, false, 3));
    host.game_mode_mut().rules_mut().set_toggles(usual);
    assert_eq!(show(&host, &mut replica), (false, true, 1));
    assert_eq!(encode_snapshot(&host, PlayerSlot(1)).len(), plain);
}

/// T10-151: a guest knows whether the players of the server may vote for a level; a host without that says nothing of it.
#[test]
fn a_guest_knows_whether_the_level_may_be_voted_on() {
    let (mut host, mut replica) = pair();
    let mut tick = 0;
    let mut told = |host: &PlaySession| {
        tick += 1;
        let bytes = encode_snapshot(host, PlayerSlot(1));
        apply_snapshot(&mut replica, tick, 0, &bytes);
        (replica.level_votes(), bytes.len())
    };
    let (before, length) = told(&host);
    assert!(!before);
    host.set_level_votes(true);
    assert_eq!(told(&host), (true, length), "not a byte more");
    host.set_level_votes(false);
    assert!(!told(&host).0);
}

/// T09-896: a guest sprints in the water only under a host that said that it knows of it, and his input tells the host.
#[test]
fn a_guest_sprints_in_the_water_with_a_host_that_knows_it() {
    use crate::coop::held;
    use crate::play::seats::play_input_of;
    let (host, mut replica) = pair();
    assert!(host.sprints_in_water());
    assert!(!replica.sprints_in_water(), "nothing said yet");
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    // A host of 0.1.5 ends with what is before the additions: without the rules' five bytes, their count and their kind.
    let old = &bytes[..bytes.len() - 10];
    apply_snapshot(&mut replica, 1, 0, old);
    assert!(!replica.sprints_in_water());
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert!(replica.sprints_in_water());
    for (buttons, on_land_only) in [
        (held::SPRINT, true),
        (held::SPRINT | held::SPRINTS_IN_WATER, false),
    ] {
        let input = play_input_of(&NetInput {
            buttons,
            ..NetInput::default()
        });
        assert!(input.sprint);
        assert_eq!(input.sprint_on_land_only, on_land_only);
    }
    // T09-894: and with it whether he has the auto jump off; nothing of either to an older host.
    replica.set_auto_jump(false);
    let both = held::SPRINTS_IN_WATER | held::NO_AUTO_JUMP;
    assert_eq!(replica.own_choices(), both);
    assert!(
        play_input_of(&NetInput {
            buttons: both,
            ..NetInput::default()
        })
        .no_auto_jump
    );
    apply_snapshot(&mut replica, 3, 0, old);
    assert_eq!(replica.own_choices(), 0);
}

/// T09-012: a press of the mark key marks what the player looks at, once, for everybody.
#[test]
fn a_mark_is_where_the_player_looks_and_is_told_once() {
    let (mut host, _) = pair();
    host.seat_player(PlayerSlot(1), "A");
    let looking_down = |pressed| NetInput {
        pitch: -1.2,
        pressed,
        ..NetInput::default()
    };
    let one = PlayerSlot(1);
    host.step_seats(&[(one, looking_down(0))], DT);
    let _ = take_events(&mut host);
    for _ in 0..40 {
        host.step_seats(&[(one, looking_down(crate::coop::pressed::PING))], DT);
    }
    let pings = host.take_pings();
    assert_eq!(pings.len(), 1, "a held key is one mark");
    assert!(pings[0].slot == one && !pings[0].enemy);
    let feet = host.player_info(one).unwrap().feet;
    assert!(
        (pings[0].at.y - feet.y).abs() < 0.2,
        "on the floor: {pings:?}"
    );
    assert!(pings[0].at.distance(feet) < 2.0);
    let told = take_events(&mut host)
        .iter()
        .filter(|b| matches!(NetEvent::decode(b), Some(NetEvent::Ping { .. })))
        .count();
    assert_eq!(told, 1);
    // Hammered, it is not a flood.
    for i in 0..20u16 {
        let bit = if i % 2 == 0 {
            0
        } else {
            crate::coop::pressed::PING
        };
        host.step_seats(&[(one, looking_down(bit))], DT);
    }
    assert!(host.take_pings().len() <= 1);
}

/// T10-014b: what a player says is cleaned and told to everybody, the host's own screen included.
#[test]
fn what_is_said_is_cleaned_and_told_to_everybody() {
    let (mut host, mut replica) = pair();
    host.seat_player(PlayerSlot(1), "A");
    host.step_seats(&[], DT);
    replica.become_replica(PlayerSlot(1));
    let blob = crate::coop::CoopHost::snapshot(&host, PlayerSlot(1));
    replica.apply_snapshot(1, 0, &blob);
    let _ = take_events(&mut host);
    host.chat(PlayerSlot(1), "  over\n here\u{7} ");
    host.chat(PlayerSlot(0), " \u{1} ");
    host.chat(PlayerSlot(0), &"\u{1F600}".repeat(300));
    let heard = host.take_chat();
    assert_eq!(heard.len(), 2, "no words, no line");
    assert_eq!(heard[0], (PlayerSlot(1), "over here".to_owned()));
    assert_eq!(heard[1].1.chars().count(), events::MAX_CHAT_CHARS);
    let told: Vec<_> = take_events(&mut host)
        .iter()
        .filter_map(|b| match NetEvent::decode(b) {
            Some(NetEvent::Chat { slot, text }) => Some((slot, text)),
            _ => None,
        })
        .collect();
    assert_eq!(told, heard);
    // A client hands both kinds on to its app.
    let (slot, at) = (PlayerSlot(1), Vec3::X);
    let enemy = false;
    for event in [
        NetEvent::Chat {
            slot,
            text: "hi".into(),
        },
        NetEvent::Ping { slot, at, enemy },
    ] {
        replica.apply_event(&event.encode());
        assert_eq!(replica.take_replica_events(), [event]);
    }
}

/// T09-783: a player killed by a blow falls the way it threw him, on the other machines too.
#[test]
fn the_others_see_which_way_a_player_fell() {
    let (mut host, mut replica) = replica_with_two();
    let yaw = host.player_info(PlayerSlot(1)).unwrap().yaw;
    // From his right: it throws him to his left.
    let left = left_of(yaw);
    host.as_player(PlayerSlot(1), |s| {
        s.spawn_protection = 0.0;
        s.apply_damage_to_player(crate::damage::Damage {
            amount: 1.0e6,
            damage_type: crate::projectile::DamageType::Explosion,
            dealer: crate::damage::Dealer::World,
            direction: left,
            point: Vec3::ZERO,
        });
    });
    apply_snapshot(&mut replica, 4, 0, &encode_snapshot(&host, PlayerSlot(1)));
    replica.as_player(PlayerSlot(1), |s| {
        let fell = s.body_motion(Vec::new()).fell;
        assert_eq!(fell, Some(crate::moving_anim::direction::RIGHT));
    });
}

/// To the left of a player turned by `yaw`.
fn left_of(yaw: f32) -> Vec3 {
    Vec3::new(-yaw.cos(), 0.0, yaw.sin())
}

/// T09-829: the pieces of what bursts or explodes fly on at its speed on a client too: each of two projectiles that
/// burst in one step keeps its own.
#[test]
fn a_client_knows_how_fast_what_burst_and_what_exploded_was_moving() {
    use crate::combat_fx::{CombatFx, DeathBurst, ProjectileBurst, ProjectileSource};
    let (mut host, mut replica) = pair();
    joined(&mut host, &mut replica);
    let _ = replica.take_combat_fx();
    let flew = [Vec3::new(30.0, 2.5, -7.0), Vec3::new(0.0, -60.0, 0.0)];
    for velocity in flew {
        let id = host.projectiles.note_replica_burst(velocity);
        host.add_combat_fx(CombatFx::Burst(ProjectileBurst {
            id,
            source: ProjectileSource(9),
            fire_power: 1.0,
            position: Vec3::ONE,
            direction: velocity.normalize(),
            contact: None,
        }));
    }
    let victim = host.gameplay().alive_puppets().next().unwrap().entity;
    let ran = Vec3::new(-3.0, 0.0, 6.0);
    host.gameplay_mut().note_death_velocity(victim, ran);
    host.add_combat_fx(CombatFx::Death(DeathBurst {
        entity: victim,
        params_path: "d.ep".into(),
        transform: Mat4::IDENTITY,
        stretch: 1.0,
        impulse: 1.0,
        up_ratio: 0.5,
        hotspot: 1.0,
        falloff: 3.0,
    }));
    let slid = Vec3::new(0.0, 1.0, -2.0);
    host.add_combat_fx(CombatFx::Broke(crate::debris::ModelBreak {
        velocity: slid,
        ..crate::debris::ModelBreak::new("m.mdl".into(), Vec3::ONE, Quat::IDENTITY, 1.0)
    }));
    host.coop_collect();
    deliver(&mut host, &mut replica);
    let mut bursts = Vec::new();
    let mut deaths = Vec::new();
    let mut broke = Vec::new();
    for fx in replica.take_combat_fx() {
        match fx {
            CombatFx::Burst(b) => bursts.push(replica.projectiles().burst_velocity(b.id)),
            CombatFx::Death(d) => deaths.push(replica.gameplay().death_velocity(d.entity)),
            CombatFx::Broke(b) => broke.push(b.velocity),
            _ => {}
        }
    }
    assert_eq!(bursts, flew);
    assert_eq!(deaths, [ran]);
    assert_eq!(broke, [slid]);
}

/// The fight's effects of a tick, one of each kind a client is told, made while `seat` shoots.
fn one_of_each(host: &mut PlaySession, seat: Option<u8>) {
    use crate::combat_fx::{BulletTrail, CombatFx, PuppetWater, Surface, SurfaceImpact};
    let impact = SurfaceImpact {
        surface: Surface::World(ss2_physics::query::PhysMaterialId(3)),
        point: Vec3::ONE,
        normal: Vec3::Y,
        direction: Vec3::NEG_Y,
    };
    let event = crate::weapon_contact::SAW_EVENT;
    host.fx.set_seat(seat);
    host.fx.push(CombatFx::Impact(impact.clone()));
    host.fx.push(CombatFx::Touch { event, impact });
    host.fx.push(CombatFx::Trail(BulletTrail {
        start: Vec3::ONE,
        direction: Vec3::X,
        length: 12.5,
        moving: true,
    }));
    host.fx.push(CombatFx::Bubbles {
        position: Vec3::ONE,
        rotation: Quat::IDENTITY,
    });
    host.fx.set_seat(None);
    host.fx.push(CombatFx::PuppetWater(PuppetWater {
        params_path: "d.ep".into(),
        drown: true,
        position: Vec3::ONE,
        rotation: Quat::IDENTITY,
    }));
    host.fx.push(CombatFx::PropSplash {
        point: Vec3::ONE,
        stretch: 2.0,
    });
    host.fx
        .push(CombatFx::ToolFlew(crate::puppet_tools::FlungTool {
            model: "club.mdl".into(),
            position: Vec3::ONE,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
            velocity: Vec3::X,
            spin: Vec3::Y,
            life: 3.0,
        }));
    host.gameplay_mut().queue_effect(
        crate::entities::EffectEvent {
            effect: "beam.pfx".into(),
            position: Vec3::ONE,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
        },
        seat,
    );
}

/// T08-093: what an enemy appears in, tracers, saw and beam sparks, bubbles, flung tools and splashes reach a client.
#[test]
fn a_client_sees_the_effects_of_the_others_fight() {
    let (mut host, mut replica) = pair();
    joined(&mut host, &mut replica);
    let _ = (host.take_combat_fx(), replica.take_combat_fx());
    one_of_each(&mut host, None);
    assert_eq!(deliver(&mut host, &mut replica), 8);
    let (made, seen) = (host.take_combat_fx(), replica.take_combat_fx());
    assert_eq!(made.len(), 7);
    assert_eq!(seen, made);
    let effects = replica.gameplay_mut().take_effect_events();
    assert_eq!(effects, host.gameplay_mut().take_effect_events());
    assert_eq!(effects.len(), 1);
}

/// T08-093: his own shots are shown by his own machine, once; they are only sent when a third player looks on.
#[test]
fn a_client_does_not_see_its_own_shots_twice() {
    let (mut host, mut replica) = pair();
    joined(&mut host, &mut replica);
    let _ = replica.take_combat_fx();
    one_of_each(&mut host, Some(1));
    assert_eq!(
        deliver(&mut host, &mut replica),
        3,
        "nobody else to show them"
    );
    assert_eq!(replica.take_combat_fx().len(), 3);
    assert!(host.seat_player(PlayerSlot(2), "Three"));
    host.step_seats(&[], DT);
    let _ = take_events(&mut host);
    one_of_each(&mut host, Some(1));
    assert_eq!(deliver(&mut host, &mut replica), 8, "the third sees them");
    assert_eq!(replica.take_combat_fx().len(), 3);
    assert!(replica.gameplay_mut().take_effect_events().is_empty());
}

/// T08-095: the switches cross in a snapshot, and a field's push is the client's own as well: an updraught lifts him
/// before the host says so, until a script on the host turns it off.
#[test]
fn an_updraught_lifts_a_client_until_the_host_switches_it_off() {
    let (mut host, mut replica) = pair();
    let mut id = None;
    for s in [&mut host, &mut replica] {
        let record = Record {
            placement: Some(ss2_sim::Transform::from_translation([0.0; 3])),
            ..Record::new(90, "CForceFieldEntity")
        }
        .member("CEntity", "1", RecordValue::Int(90))
        .member("CForceFieldEntity", "en_bEnabled", RecordValue::Int(1));
        let field = s.gameplay_mut().spawn_records(&[record]).entities[0]
            .1
            .unwrap();
        s.gameplay_mut().insert_force_field(
            field,
            crate::force_fields::ForceField {
                lo: Vec3::splat(-200.0),
                hi: Vec3::splat(200.0),
                force: 10_000.0,
                speed: 40.0,
                direction: Vec3::Y,
                drag: 0.0,
            },
        );
        id = Some(field);
    }
    let id = id.unwrap();
    joined(&mut host, &mut replica);
    let up = |s: &mut PlaySession, from: u32| {
        let before = s.feet().y;
        for tick in from..from + 10 {
            s.predict(tick, &NetInput::default(), DT);
        }
        s.feet().y - before
    };
    assert!(up(&mut replica, 1) > 0.2, "the client rises by itself");
    let outcome =
        host.gameplay_mut()
            .action_for_test(crate::macros::MacroValue::Entity(id), "Disable", &[]);
    assert!(matches!(outcome, crate::macros::ActionOutcome::Done));
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 4, 0, &bytes);
    assert_eq!(replica.gameplay().force_field_enabled(id), Some(false));
    replica.walker.velocity = Vec3::ZERO;
    assert!(up(&mut replica, 11) <= 0.0, "and not after it is off");
}

/// T08-096: a client looks where the host's respawn, script or ride turned him, and the host's own view stays its own.
#[test]
fn a_client_looks_where_the_host_turned_him() {
    let (mut host, mut replica) = pair();
    joined(&mut host, &mut replica);
    replica.camera.set_view(2.0, 0.3);
    host.as_player(PlayerSlot(1), |s| {
        s.teleport(Vec3::new(1.0, 0.0, 1.0));
        s.look_at(s.camera.position() + Vec3::new(1.0, 1.0, 0.0));
    });
    let turned = host.as_player(PlayerSlot(1), |s| (s.camera.yaw(), s.camera.pitch()));
    deliver(&mut host, &mut replica);
    let seen = (replica.camera.yaw(), replica.camera.pitch());
    assert_eq!(Some(seen), turned);
    assert!((seen.0 - 2.0).abs() > 0.1);
    // The host's own turn is nobody else's.
    host.look_at(Vec3::new(0.0, 0.0, 50.0));
    deliver(&mut host, &mut replica);
    assert_eq!((replica.camera.yaw(), replica.camera.pitch()), seen);
}

/// T08-098: who joins at a later chapter looks the way that chapter does, and only then: the view is his own after it.
#[test]
fn a_late_joiner_looks_as_the_current_chapter_does() {
    let (mut host, mut replica) = pair();
    let turned = ss2_core::math::Quat::from_rotation_y(2.0);
    let records = [(90, [0.0, 0.0, 0.0, 1.0]), (91, turned.to_array())].map(|(id, rotation)| {
        let mut at = Transform::from_translation([id as f32 - 90.0, 0.0, 0.0]);
        at.rotation = rotation;
        let next = (id == 90).then_some(91);
        Record {
            placement: Some(at),
            ..Record::new(id, "CChapterInfoEntity")
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member("CChapterInfoEntity", "2", RecordValue::Ref(next))
    });
    let mut second = None;
    for s in [&mut host, &mut replica] {
        second = s.gameplay_mut().spawn_records(&records).entities[1].1;
    }
    assert!(host.gameplay_mut().activate_chapter(second.unwrap()));
    host.seat_player(PlayerSlot(1), "Late");
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 1, 0, &bytes);
    assert_eq!(replica.gameplay().current_chapter(), second);
    assert!((replica.camera.yaw() - 2.0).abs() < 1.0e-3);
    replica.camera.set_view(0.5, 0.1);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert_eq!((replica.camera.yaw(), replica.camera.pitch()), (0.5, 0.1));
}

/// T12-027: a player whose connection came back after a few seconds stands where he stood, in the same game, and looks
/// where he looked; only one who lost his seat and is put at the chapter's place again is turned as the chapter is.
#[test]
fn a_connection_that_comes_back_does_not_turn_the_players_view() {
    let (mut host, mut replica) = pair();
    let turned = ss2_core::math::Quat::from_rotation_y(2.0);
    let mut at = Transform::from_translation([1.0, 0.0, 0.0]);
    at.rotation = turned.to_array();
    let chapter = Record {
        placement: Some(at),
        ..Record::new(90, "CChapterInfoEntity")
    }
    .member("CEntity", "1", RecordValue::Int(90));
    let mut id = None;
    for s in [&mut host, &mut replica] {
        id = s
            .gameplay_mut()
            .spawn_records(std::slice::from_ref(&chapter))
            .entities[0]
            .1;
    }
    assert!(host.gameplay_mut().activate_chapter(id.unwrap()));
    host.seat_player(PlayerSlot(1), "Two");
    let mut tick = 0;
    let mut show = |host: &PlaySession, replica: &mut PlaySession| {
        tick += 1;
        apply_snapshot(replica, tick, 0, &encode_snapshot(host, PlayerSlot(1)));
        (replica.camera.yaw(), replica.camera.pitch())
    };
    assert!((show(&host, &mut replica).0 - 2.0).abs() < 1.0e-3);

    // He walked on and looks elsewhere; the connection breaks and comes back.
    host.as_player(PlayerSlot(1), |s| s.teleport(Vec3::new(1.0, 0.0, 12.0)));
    let _ = show(&host, &mut replica);
    replica.camera.set_view(0.5, 0.1);
    replica.become_replica(PlayerSlot(1));
    assert_eq!(show(&host, &mut replica), (0.5, 0.1));
    // Twice in a row, before a snapshot came through.
    replica.become_replica(PlayerSlot(1));
    replica.become_replica(PlayerSlot(1));
    assert_eq!(show(&host, &mut replica), (0.5, 0.1));

    // His seat was given up, and he came in anew.
    host.as_player(PlayerSlot(1), |s| s.teleport(Vec3::new(1.0, 0.0, 1.0)));
    replica.become_replica(PlayerSlot(1));
    let seen = show(&host, &mut replica);
    assert!((seen.0 - 2.0).abs() < 1.0e-3 && seen.1 == 0.0, "{seen:?}");
}

/// T08-111: the others hear and see a seat fire his gun when he does, not when the fire key throws a prop he holds or
/// shoots a ride's guns (his own weapons are put down or his hands are full then).
#[test]
fn others_are_not_told_of_a_gun_that_is_not_fired() {
    use crate::coop::held;
    let (mut host, _) = pair();
    let slot = PlayerSlot(1);
    host.seat_player(slot, "Two");
    host.set_held_weapon(slot, Some(2));
    host.step_seats(&[], DT);
    let fired = |host: &mut PlaySession| {
        take_events(host)
            .iter()
            .filter_map(|b| NetEvent::decode(b))
            .any(|e| matches!(e, NetEvent::WeaponFired { .. }))
    };
    let _ = fired(&mut host);
    let fire = NetInput {
        buttons: held::FIRE,
        ..NetInput::default()
    };
    // The prop in his hands is thrown by the key.
    host.as_player(slot, |s| s.fire_taken = true);
    host.step_seats(&[(slot, fire)], DT);
    assert!(!fired(&mut host), "a throw is no shot");
    // Hands free again: the key fires the gun.
    host.step_seats(&[(slot, NetInput::default())], DT);
    host.as_player(slot, |s| s.fire_taken = false);
    host.step_seats(&[(slot, fire)], DT);
    assert!(fired(&mut host), "a shot is told");
}

/// T08-175: with an app that tells the shots the guests hear of each, not of the key; of the guns that are one long sound
/// they hear by the key as before.
#[test]
fn others_are_told_of_each_shot_and_not_of_the_key() {
    use crate::coop::held;
    let (mut host, _) = pair();
    let slot = PlayerSlot(1);
    host.seat_player(slot, "Two");
    host.step_seats(&[], DT);
    let fire = NetInput {
        buttons: held::FIRE,
        ..NetInput::default()
    };
    let second = |host: &mut PlaySession, weapon: u16, every: Option<u32>| {
        host.set_held_weapon(slot, Some(weapon));
        host.step_seats(&[(slot, NetInput::default())], DT);
        let _ = take_events(host);
        let mut told = 0;
        for tick in 0..60 {
            host.step_seats(&[(slot, fire)], DT);
            if every.is_some_and(|n| tick % n == 0) {
                host.coop_note_shot(slot, weapon);
            }
            let events = take_events(host);
            told += (events.iter().filter_map(|b| NetEvent::decode(b)))
                .filter(|e| matches!(e, NetEvent::WeaponFired { .. }))
                .count();
        }
        told
    };
    const SHOTGUN: u16 = 3;
    const SAW: u16 = crate::circular_saw::CIRCULAR_SAW;
    // An app that does not say: by the key.
    let by_key = second(&mut host, SHOTGUN, None);
    assert!((4..=6).contains(&by_key), "{by_key}");
    host.coop_shots_are_told();
    assert_eq!(second(&mut host, SHOTGUN, None), 0, "an empty gun");
    assert_eq!(second(&mut host, SHOTGUN, Some(30)), 2);
    // A gun that fires in every tick is told of twelve times a second.
    assert_eq!(second(&mut host, SHOTGUN, Some(1)), 12);
    assert_eq!(second(&mut host, SAW, Some(1)), by_key);
    // T08-187: a fast gun in one hand does not swallow the shots of the one in the other.
    const UZI: u16 = 4;
    let _ = take_events(&mut host);
    let mut shotguns = 0;
    for tick in 0..60 {
        host.step_seats(&[(slot, fire)], DT);
        host.coop_note_shot(slot, UZI);
        if tick % 20 == 3 {
            host.coop_note_shot(slot, SHOTGUN);
        }
        shotguns += (take_events(&mut host).iter())
            .filter_map(|b| NetEvent::decode(b))
            .filter(|e| {
                matches!(
                    e,
                    NetEvent::WeaponFired {
                        weapon: SHOTGUN,
                        ..
                    }
                )
            })
            .count();
    }
    assert_eq!(shotguns, 3);
}

/// T08-113: what the host tells once is kept for a player whose connection came back, also before his first snapshot
/// (after the end of the campaign no other comes); a sound of ten seconds ago is not played late.
#[test]
fn who_comes_back_is_told_what_was_told_once() {
    let (host, mut replica) = pair();
    let slot = PlayerSlot(1);
    let once = [
        NetEvent::Chat {
            slot: PlayerSlot(0),
            text: "wait for me".into(),
        },
        NetEvent::LevelExit("next".into()),
        NetEvent::CampaignEnd("END.ogv".into()),
    ];
    let tell = |replica: &mut PlaySession| {
        for event in &once {
            apply_event(replica, &event.encode());
        }
        let turned = NetEvent::View {
            slot,
            yaw: 1.25,
            pitch: 0.0,
        };
        apply_event(replica, &turned.encode());
        apply_event(replica, &NetEvent::PlayerRespawned { slot }.encode());
        replica.take_replica_events()
    };
    // One who never saw this world: the ends only, he was not there for the rest.
    replica.camera.set_view(0.5, 0.0);
    assert_eq!(tell(&mut replica), once[1..]);
    assert_eq!(replica.camera.yaw(), 0.5);

    apply_snapshot(&mut replica, 1, 0, &encode_snapshot(&host, slot));
    replica.become_replica(slot);
    assert_eq!(tell(&mut replica), once);
    assert_eq!(replica.camera.yaw(), 1.25);
    // Nothing is told twice.
    apply_snapshot(&mut replica, 2, 0, &encode_snapshot(&host, slot));
    assert!(replica.take_replica_events().is_empty());
}

/// T08-113: the seat of a player who left dead is taken by another: he did not rise from the dead, and the health he
/// comes with, less than that of one who left unhurt, is no wound.
#[test]
fn the_next_player_in_a_seat_is_not_the_one_before() {
    let (mut host, _) = pair();
    let (ann, bo) = (PlayerSlot(1), PlayerSlot(2));
    host.seat_player(ann, "Ann");
    host.seat_player(bo, "Bo");
    host.set_respawn_on_fire(true);
    let told = |host: &mut PlaySession| -> Vec<NetEvent> {
        host.step_seats(&[], DT);
        take_events(host)
            .iter()
            .filter_map(|b| NetEvent::decode(b))
            .filter(|e| {
                matches!(
                    e,
                    NetEvent::PlayerRespawned { .. }
                        | NetEvent::PlayerHurt { .. }
                        | NetEvent::PlayerDied { .. }
                )
            })
            .collect()
    };
    told(&mut host);
    host.as_player(ann, |s| {
        s.spawn_protection = 0.0;
        s.hurt_by_world(1.0e6);
    });
    host.as_player(bo, |s| s.set_vitals(200.0, 0.0));
    assert!(matches!(told(&mut host)[..], [NetEvent::PlayerDied { .. }]));
    for (slot, next) in [(ann, "Cy"), (bo, "Di")] {
        host.unseat_player(slot);
        host.seat_player(slot, next);
    }
    assert_eq!(told(&mut host), []);
}

/// T08-113: a loop that ended and a mission that is over are taken back again and again: a guest who was cut off as it
/// happened heard the loop, and had the mission, to the end of the level.
#[test]
fn what_is_over_is_taken_back_again_for_who_was_cut_off() {
    use crate::entities::MissionSync;
    let (mut host, _) = pair();
    let sound = EntityId::from_u64(501);
    let beacon = host
        .gameplay_mut()
        .spawn_records(&[Record::new(22, "SNavigationalBeaconEntity")])
        .entities[0]
        .1
        .unwrap();
    host.seat_player(PlayerSlot(1), "Ann");
    host.step_seats(&[], DT);
    // How often a second of the host's play tells of loops and of a mission, and what it told last.
    let told = |host: &mut PlaySession| {
        let events: Vec<_> = (0..=ROSTER_EVERY)
            .flat_map(|_| take_events(host))
            .filter_map(|b| NetEvent::decode(&b))
            .collect();
        let loops = events.iter().rev().find_map(|e| match e {
            NetEvent::StaticLoops(ids) => Some(ids.clone()),
            _ => None,
        });
        let mission = events.iter().rev().find_map(|e| match e {
            NetEvent::Mission(m) => Some(m.clone()),
            _ => None,
        });
        (loops, mission)
    };
    assert_eq!(told(&mut host), (None, None), "there never was one");
    let world = host.gameplay_mut();
    world.inject_static_sound(StaticSoundCommand::PlayLooping(sound));
    world.apply_mission_sync(&MissionSync {
        beacons: vec![beacon.to_u64()],
        ..MissionSync::default()
    });
    let (loops, mission) = told(&mut host);
    assert_eq!(loops, Some(vec![sound.to_u64()]));
    assert_eq!(mission.unwrap().beacons, [beacon.to_u64()]);
    let world = host.gameplay_mut();
    world.inject_static_sound(StaticSoundCommand::Stop(sound));
    world.apply_mission_sync(&MissionSync::default());
    for _ in 0..15 {
        assert_eq!(
            told(&mut host),
            (Some(Vec::new()), Some(MissionSync::default()))
        );
    }
}

/// T08-113: a single player who went on without lives hosts that game (or was hosting it before anybody came): the
/// team's one score counts.
#[test]
fn frozen_statistics_count_again_for_a_team() {
    let mut lone = pair().0;
    lone.game_mode_mut().set_lives_state(0, true);
    lone.continue_after_game_over();
    assert!(lone.game_mode().frozen_at().is_some());
    lone.game_mode_mut().add_score(50);
    assert_eq!(lone.game_mode().score(), 0, "alone it stands still");
    let state = lone.save_state().unwrap();
    let mut host = pair().0;
    host.load_state(&state).unwrap();
    assert!(host.game_mode().frozen_at().is_some());
    for s in [&mut lone, &mut host] {
        s.seat_player(PlayerSlot(1), "Ann");
        s.game_mode_mut().add_score(50);
        assert_eq!(s.game_mode().score(), 50);
    }
}

// ---- T08-119: the snapshots of one tick for several viewers ------------------------------------

/// A host with three guests and sixty enemies round them, always the same.
fn host_of_four() -> (PlaySession, Vec<ss2_sim::EntityId>) {
    let mut host = session();
    for slot in 1..=3 {
        assert!(host.seat_player(PlayerSlot(slot), &format!("Guest{slot}")));
    }
    let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let records: Vec<Record> = (0..60u32)
        .map(|i| {
            let (r, a) = (6.0 + i as f32 * 3.0, i as f32 * 0.7);
            puppet(
                2000 + i,
                [feet.x + r * a.cos(), feet.y, feet.z + r * a.sin()],
            )
        })
        .collect();
    host.gameplay_mut().spawn_records(&records);
    let ids = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    (host, ids)
}

/// What the snapshots of one tick for three viewers have in common is made once, and every viewer is still sent what he
/// was sent when each was made alone: byte for byte, over ticks in which enemies walk, one dies and the clients
/// confirm what they had.
#[test]
fn snapshots_made_together_are_those_made_one_by_one() {
    let (mut together, _) = host_of_four();
    let (mut alone, _) = host_of_four();
    let viewers = [PlayerSlot(1), PlayerSlot(2), PlayerSlot(3)];
    for tick in 1..=12u32 {
        for host in [&mut together, &mut alone] {
            let mut ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
            ids.sort_by_key(|id| id.to_u64());
            for (k, id) in ids
                .iter()
                .enumerate()
                .filter(|(k, _)| k % 3 == (tick as usize) % 3)
            {
                let p = host.gameplay_mut().puppet_mut(*id).unwrap();
                p.position.x += 0.1 * (k as f32 + 1.0);
            }
            if tick == 7 {
                let p = host.gameplay_mut().puppet_mut(ids[5]).unwrap();
                p.health = 0.0;
                p.alive = false;
                host.gameplay_mut().sync_deaths();
            }
            for v in viewers {
                host.coop_set_client_ack(v.0, tick, &[tick.saturating_sub(1)]);
            }
        }
        let batch = encode_snapshots_budgeted(&together, &viewers);
        let single: Vec<Vec<u8>> = viewers
            .iter()
            .map(|v| encode_snapshot_budgeted(&alone, *v))
            .collect();
        assert_eq!(batch.len(), 3);
        for (i, (a, b)) in batch.iter().zip(&single).enumerate() {
            assert_eq!(a, b, "viewer {} at tick {tick}", i + 1);
        }
        for v in viewers {
            assert_eq!(
                together.coop_budget_stats(v).unwrap().bytes,
                alone.coop_budget_stats(v).unwrap().bytes
            );
        }
    }
}

/// The work every viewer shares (the capture, the bytes of each thing, the doors, movers, switches and tools) is done once for
/// a tick however many viewers there are, not once for each (T08-119).
#[test]
fn the_shared_work_of_a_tick_is_done_once_for_three_viewers() {
    let (host, _) = host_of_four();
    let viewers = [PlayerSlot(1), PlayerSlot(2), PlayerSlot(3)];
    let made = || MADE_SHARED.with(std::cell::Cell::get);
    let before = made();
    let all = encode_snapshots_budgeted(&host, &viewers);
    assert_eq!(all.len(), 3);
    assert_eq!(
        made() - before,
        1,
        "three viewers, one piece of shared work"
    );
    // Made one at a time, as the host did before, the same work is done once for each.
    let before = made();
    for v in viewers {
        let _ = encode_snapshot_budgeted(&host, v);
    }
    assert_eq!(made() - before, 3);
}

/// What the snapshots of a tick cost the host for three guests, made together and made one by one (T08-119), with a crowd of
/// `n` enemies that walk: wall time of the encoding alone, not of the transport. Run by hand:
/// `cargo test --release -p ss2-game --lib snapshot_cost_for_three_guests -- --ignored --nocapture`.
#[test]
#[ignore = "T08-119: a measurement, prints times"]
fn snapshot_cost_for_three_guests() {
    use std::time::Instant;
    for n in [20usize, 60, 140] {
        let build = || {
            let (mut host, _) = host_of_four();
            let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
            let records: Vec<Record> = (0..n as u32)
                .map(|i| {
                    let (r, a) = (4.0 + i as f32 * 1.5, i as f32 * 0.9);
                    puppet(
                        3000 + i,
                        [feet.x + r * a.cos(), feet.y, feet.z + r * a.sin()],
                    )
                })
                .collect();
            host.gameplay_mut().spawn_records(&records);
            host
        };
        let (mut together, mut alone) = (build(), build());
        let viewers = [PlayerSlot(1), PlayerSlot(2), PlayerSlot(3)];
        let (mut t_together, mut t_alone) = (0u128, 0u128);
        let mut bytes = 0usize;
        for tick in 1..=300u32 {
            for host in [&mut together, &mut alone] {
                let ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
                for (k, id) in ids.iter().enumerate() {
                    if (k + tick as usize).is_multiple_of(2) {
                        host.gameplay_mut().puppet_mut(*id).unwrap().position.x += 0.05;
                    }
                }
                for v in viewers {
                    host.coop_set_client_ack(v.0, tick, &[tick.saturating_sub(1)]);
                }
            }
            let began = Instant::now();
            let batch = encode_snapshots_budgeted(&together, &viewers);
            t_together += began.elapsed().as_nanos();
            let began = Instant::now();
            let single: Vec<Vec<u8>> = viewers
                .iter()
                .map(|v| encode_snapshot_budgeted(&alone, *v))
                .collect();
            t_alone += began.elapsed().as_nanos();
            assert_eq!(batch, single);
            bytes = batch.iter().map(Vec::len).sum();
        }
        eprintln!(
            "SNAPSHOT COST {n} enemies, three guests: together {} us, one by one {} us a tick; {} B for the three",
            t_together / 300 / 1000,
            t_alone / 300 / 1000,
            bytes
        );
    }
}

/// T08-154: the host's world stands from the moment the level is over, so the snapshot that carries the way on may never
/// come: the message alone ends the level for a guest who is in the game, and he reads its statistics.
#[test]
fn a_guest_knows_the_level_is_over_without_another_snapshot() {
    let (mut host, mut replica) = pair();
    run(&mut host, 2);
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut replica, 2, 0, &bytes);
    assert_eq!(replica.level_exit(), None);
    apply_event(
        &mut replica,
        &NetEvent::LevelExit("next.wld".into()).encode(),
    );
    assert_eq!(replica.level_exit(), Some("next.wld"));
}
