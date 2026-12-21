//! Prediction near enemies at 120 ms ping (T08-071), without game data.
//!
//! A host and a replica of the test room with heavy characters (they block) and light ones (they are
//! shoved) around the walking seat. The link is a fixed delay each way (4 ticks up, 3 down: 117 ms round
//! trip), the replica draws the puppets at the render time (100 ms behind the newest snapshot), the host
//! steps its own live puppets. The test counts the corrections the client had to make.

use std::collections::VecDeque;
use std::sync::Arc;

use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::coop::{CoopHost, CoopReplica, held};
use crate::hull::Primitive;
use crate::play::coop_replication::{apply_snapshot, encode_snapshot};

const DT: f32 = 1.0 / 60.0;
const UP: u32 = 4;
const DOWN: u32 = 3;
const INTERPOLATION_TICKS: u32 = 6;

fn session() -> PlaySession {
    let room = Arc::new(ss2_world::scene::LevelScene::test_room());
    let physics = ss2_world::collision::build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn record(id: u32, at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    )
}

/// A body with one upright capsule 1 m across and 2 m tall, of mass `mass`.
fn make_solid(s: &mut PlaySession, id: EntityId, mass: f32) {
    let puppet = s.gameplay_mut().puppet_mut(id).unwrap();
    puppet.solids = Arc::from(vec![Primitive {
        kind: 2,
        centre: Vec3::Y,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [1.0, 2.0, 0.0],
        part: 0,
    }]);
    puppet.mass = Some(mass);
}

/// How a character moves on the host.
#[derive(Clone, Copy)]
enum Walk {
    /// It stands where it was put (the host's own physics may still shove it).
    Stand,
    /// It paces to and fro along X around its start, `amplitude` metres at `speed` m/s.
    Pace { amplitude: f32, speed: f32 },
}

struct Scene {
    host: PlaySession,
    replica: PlaySession,
    bodies: Vec<(EntityId, Vec3, Walk)>,
}

fn scene(bodies: &[(Vec3, f32, Walk)]) -> Scene {
    let mut host = session();
    host.seat_player(PlayerSlot(1), "Client");
    let mut replica = session();
    let records: Vec<Record> = bodies
        .iter()
        .enumerate()
        .map(|(i, (at, _, _))| record(i as u32 + 1, *at))
        .collect();
    let ids: Vec<EntityId> = host
        .gameplay_mut()
        .spawn_records(&records)
        .entities
        .iter()
        .map(|e| e.1.unwrap())
        .collect();
    replica.gameplay_mut().spawn_records(&records);
    replica.become_replica(PlayerSlot(1));
    let mut list = Vec::new();
    for (id, (at, mass, walk)) in ids.iter().zip(bodies) {
        make_solid(&mut host, *id, *mass);
        make_solid(&mut replica, *id, *mass);
        list.push((*id, *at, *walk));
    }
    Scene {
        host,
        replica,
        bodies: list,
    }
}

/// The client walks forward into the characters and sways to and fro against them.
fn client_input(tick: u32) -> NetInput {
    let strafe = match (tick / 150) % 4 {
        0 => 0,
        1 => 70,
        2 => 0,
        _ => -70,
    };
    NetInput {
        movement: [strafe, 0, 127],
        buttons: if tick.is_multiple_of(240) {
            held::JUMP
        } else {
            0
        },
        ..NetInput::default()
    }
}

/// Runs `ticks` client ticks and returns what the prediction counted.
fn run(scene: &mut Scene, ticks: u32) -> PredictionStats {
    run_hit(scene, ticks, None)
}

/// `run`, with a hit that shoves the seat by `hit` m/s (as `apply_damage_to_player` does) every 120 ticks.
fn run_hit(scene: &mut Scene, ticks: u32, hit: Option<Vec3>) -> PredictionStats {
    let Scene {
        host,
        replica,
        bodies,
    } = scene;
    let mut to_host: VecDeque<(u32, u32, NetInput)> = VecDeque::new();
    let mut to_client: VecDeque<(u32, u32, u32, Vec<u8>)> = VecDeque::new();
    let mut acked = 0;
    let mut host_tick = 0u32;
    for tick in 1..=ticks {
        // The client.
        let input = client_input(tick);
        replica.predict(tick, &input, DT);
        to_host.push_back((tick + UP, tick, input));
        // The host, one tick per client tick, with the newest input that has arrived.
        host_tick += 1;
        let mut latest = None;
        while to_host.front().is_some_and(|(at, _, _)| *at <= tick) {
            latest = to_host.pop_front();
        }
        let used = latest.map(|(_, t, i)| {
            acked = t;
            i
        });
        // The characters move first, then the seats step (the host's own order: the AI before the walker).
        for (id, start, walk) in bodies.iter() {
            if let Walk::Pace { amplitude, speed } = *walk {
                let phase =
                    f32::from(u16::try_from(host_tick % 6000).unwrap()) * DT * speed / amplitude;
                let x = start.x + amplitude * phase.sin();
                if let Some(p) = host.gameplay_mut().puppet_mut(*id) {
                    p.position = Vec3::new(x, start.y, start.z);
                }
            }
        }
        if let Some(dv) = hit
            && tick % 120 == 60
        {
            host.as_seat(PlayerSlot(1), |s| s.walker.velocity += dv);
        }
        host.step(&[(PlayerSlot(1), used.unwrap_or_default())], DT);
        let bytes = encode_snapshot(host, PlayerSlot(1));
        to_client.push_back((tick + DOWN, host_tick, acked, bytes));
        while to_client.front().is_some_and(|(at, _, _, _)| *at <= tick) {
            let (_, h, a, bytes) = to_client.pop_front().unwrap();
            apply_snapshot(replica, h, a, &bytes);
        }
        let render = (tick + 1).saturating_sub(DOWN + INTERPOLATION_TICKS);
        replica.set_render_time_us(tick_time_us(render));
    }
    replica.prediction_stats()
}

fn report(name: &str, stats: &PredictionStats, ticks: u32) -> f32 {
    let minutes = ticks as f32 / 3600.0;
    let per_minute = stats.corrections as f32 / minutes;
    eprintln!(
        "T08-071 {name}: corrections {} ({per_minute:.1}/min) velocity-only {} resims {} snaps {} checks {} max_error {:.3}",
        stats.corrections,
        stats.velocity_fixes,
        stats.resims,
        stats.snaps,
        stats.checks,
        stats.max_error
    );
    per_minute
}

const TICKS: u32 = 1800;

fn ring(walk: Walk, mass: f32) -> Vec<(Vec3, f32, Walk)> {
    // The seat stands at the room's start; the characters are in front of it and to its sides.
    [
        (-1.4, -3.0),
        (0.2, -3.3),
        (1.6, -3.0),
        (-0.6, -4.2),
        (1.0, -4.4),
    ]
    .iter()
    .map(|&(x, z)| (Vec3::new(x, 0.0, z), mass, walk))
    .collect()
}

#[test]
fn standing_heavy_characters_around_the_seat_cause_few_corrections() {
    let mut s = scene(&ring(Walk::Stand, 5000.0));
    let stats = run(&mut s, TICKS);
    let per_minute = report("standing heavy", &stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(per_minute < 5.0, "{stats:?}");
}

#[test]
fn pacing_heavy_characters_around_the_seat_cause_few_corrections() {
    let mut s = scene(&ring(
        Walk::Pace {
            amplitude: 1.5,
            speed: 2.0,
        },
        5000.0,
    ));
    let stats = run(&mut s, TICKS);
    let per_minute = report("pacing heavy", &stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    // Open (T08-071): a body that paces to and fro at 2 m/s into the seat still costs about 8 small
    // corrections a minute (5 to 9 cm, at the turns; was 48, then 16 before the acknowledged steps were judged again with the exact poses): the puppets' snapshot poses come in 1.6 cm
    // steps and a sinusoid is not a straight line.
    assert!(stats.max_error < 0.2, "{stats:?}");
    assert!(per_minute < 30.0, "{stats:?}");
}

#[test]
fn shoved_light_characters_around_the_seat_cause_few_corrections() {
    let mut s = scene(&ring(Walk::Stand, 10.0));
    let stats = run(&mut s, TICKS);
    let per_minute = report("light shoved", &stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(per_minute < 5.0, "{stats:?}");
}

#[test]
fn a_dead_client_does_not_predict_walking() {
    // T08-071: the host takes no walking from a dead player; the replica's step must not either (a walk of
    // 1.5 m/s into a wall cost one rewind per snapshot for as long as the player lay dead).
    let mut s = scene(&[]);
    s.replica.vitals.set_replicated(0.0, 0.0, false);
    let start = s.replica.walker.position;
    for tick in 1..=60 {
        s.replica.predict(tick, &client_input(tick), DT);
    }
    let d = s.replica.walker.position - start;
    let moved = Vec3::new(d.x, 0.0, d.z).length();
    assert!(moved < 0.05, "a dead player walked {moved} m");
}

#[test]
fn hits_on_the_seat_cause_at_most_two_corrections_each() {
    let mut s = scene(&ring(Walk::Stand, 5000.0));
    let stats = run_hit(&mut s, TICKS, Some(Vec3::new(3.0, 0.0, 4.0)));
    let hits = TICKS / 120;
    report("hits", &stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(stats.corrections <= u64::from(hits) * 2, "{stats:?}");
}
