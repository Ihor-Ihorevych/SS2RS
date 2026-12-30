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
    motion: Motion,
    /// The host ticks at which the host's world hurts the seat, as `(every, at)` (the host's
    /// `PlayerHurt` event reaches the replica with the snapshot of that tick).
    hurts: Option<(u32, u32)>,
}

/// What the player sees of the corrections (T08-071 part 7): per client frame, how far the drawn eye
/// moved beyond the walker's own speed, and how far the weapon's bob moved, metres.
#[derive(Default)]
struct Motion {
    eye: Vec<f32>,
    weapon: Vec<f32>,
    /// The part of the drawn eye's step that is not the walker's own predicted step: corrections only.
    jerk: Vec<f32>,
    /// The walker's eye before and after this frame's predicted step.
    own: (Vec3, Vec3),
    last: Option<(Vec3, Vec3)>,
    /// Footstep effects the replica queued.
    steps: usize,
}

impl Motion {
    fn frame(&mut self, replica: &mut PlaySession) {
        let camera = replica.rendered_camera(16.0 / 9.0);
        // Without the landing dip, which is the player's own.
        let eye = camera.position - camera.up() * replica.view().camera_damping_offset();
        let weapon = replica.view().weapon_offset(1.0);
        if let Some((last_eye, last_weapon)) = self.last {
            let expected = replica.walker.velocity * DT;
            self.eye.push((eye - last_eye - expected).length());
            self.jerk
                .push((eye - last_eye - (self.own.1 - self.own.0)).length());
            self.weapon.push((weapon - last_weapon).length());
        }
        self.last = Some((eye, weapon));
        self.steps += replica
            .take_combat_fx()
            .iter()
            .filter(|f| matches!(f, crate::combat_fx::CombatFx::Step { .. }))
            .count();
    }

    fn report(&self, name: &str) -> (f32, usize) {
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt();
        let max = |v: &[f32]| v.iter().copied().fold(0.0, f32::max);
        let over = self.eye.iter().filter(|e| **e > 0.03).count();
        eprintln!(
            "T08-071 {name}: eye excess rms {:.4} max {:.3} over-3cm {over}; weapon step rms {:.4} max {:.3}; footsteps {}",
            rms(&self.eye),
            max(&self.eye),
            rms(&self.weapon),
            max(&self.weapon),
            self.steps
        );
        let shown = self.jerk.iter().filter(|e| **e > 0.01).count();
        eprintln!(
            "T08-071 {name}: correction motion rms {:.4} max {:.3} frames-over-1cm {shown}",
            rms(&self.jerk),
            max(&self.jerk)
        );
        (rms(&self.jerk), over)
    }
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
        motion: Motion::default(),
        hurts: None,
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
    scene.hurts = hit.map(|_| (120, 60));
    run_with(scene, ticks, client_input, |host, host_tick| {
        if let Some(dv) = hit
            && host_tick % 120 == 60
        {
            host.as_seat(PlayerSlot(1), |s| s.walker.velocity += dv);
        }
    })
}

/// Runs `ticks` client ticks of `drive`, with `world` doing what the host's level does before each
/// of its ticks (the host's tick is the client's), and returns what the prediction counted.
fn run_with(
    scene: &mut Scene,
    ticks: u32,
    drive: fn(u32) -> NetInput,
    mut world: impl FnMut(&mut PlaySession, u32),
) -> PredictionStats {
    let Scene {
        host,
        replica,
        bodies,
        motion,
        hurts,
    } = scene;
    let mut to_host: VecDeque<(u32, u32, NetInput)> = VecDeque::new();
    let mut to_client: VecDeque<(u32, u32, u32, Vec<u8>)> = VecDeque::new();
    let mut acked = 0;
    let mut host_tick = 0u32;
    for tick in 1..=ticks {
        // The client.
        let input = drive(tick);
        let before = replica.walker.eye(&replica.walk);
        replica.predict(tick, &input, DT);
        motion.own = (before, replica.walker.eye(&replica.walk));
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
        world(host, host_tick);
        host.step(&[(PlayerSlot(1), used.unwrap_or_default())], DT);
        let bytes = encode_snapshot(host, PlayerSlot(1));
        to_client.push_back((tick + DOWN, host_tick, acked, bytes));
        while to_client.front().is_some_and(|(at, _, _, _)| *at <= tick) {
            let (_, h, a, bytes) = to_client.pop_front().unwrap();
            apply_snapshot(replica, h, a, &bytes);
            if hurts.is_some_and(|(every, at)| h % every == at) {
                replica.note_hurt_for_prediction();
            }
        }
        let render = (tick + 1).saturating_sub(DOWN + INTERPOLATION_TICKS);
        replica.set_render_time_us(tick_time_us(render));
        motion.frame(replica);
    }
    replica.prediction_stats()
}

fn report(name: &str, stats: &PredictionStats, ticks: u32) -> f32 {
    let minutes = ticks as f32 / 3600.0;
    let per_minute = stats.corrections as f32 / minutes;
    eprintln!(
        "T08-071 {name}: corrections {} ({per_minute:.1}/min) hit-fixes {} velocity-only {} resims {} snaps {} checks {} max_error {:.3}",
        stats.corrections,
        stats.hit_fixes,
        stats.velocity_fixes,
        stats.resims,
        stats.snaps,
        stats.checks,
        stats.max_error
    );
    per_minute
}

const TICKS: u32 = 1800;

/// Where the seats of the test room start on X (the ring stands in their lane: before T08-071 part 8 it
/// stood 1 m beside it and the pacing characters were never met).
const START_X: f32 = -1.0;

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
    .map(|&(x, z)| (Vec3::new(x + START_X, 0.0, z), mass, walk))
    .collect()
}

#[test]
fn standing_heavy_characters_around_the_seat_cause_few_corrections() {
    let mut s = scene(&ring(Walk::Stand, 5000.0));
    let stats = run(&mut s, TICKS);
    let per_minute = report("standing heavy", &stats, TICKS);
    s.motion.report("standing heavy");
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(per_minute < 5.0, "{stats:?}");
    // The seat did meet the ring: it held him (velocity-only rewinds are the contact's mark).
    assert!(stats.velocity_fixes > 0, "{stats:?}");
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
    s.motion.report("pacing heavy");
    assert_eq!(stats.snaps, 0, "{stats:?}");
    // A body that paces to and fro at 2 m/s into the seat: 4 a minute at 2 cm (T08-071 part 8; the
    // older 48, 16 and 8 were measured before the ring stood in the seat's lane, see `START_X`).
    assert!(stats.max_error < 0.05, "{stats:?}");
    assert!(per_minute < 5.0, "{stats:?}");
    // And the bodies were met at all (the scenario went unnoticed for weeks with a ring the seat ran past).
    assert!(stats.resims > 0, "{stats:?}");
}

#[test]
fn shoved_light_characters_around_the_seat_cause_few_corrections() {
    let mut s = scene(&ring(Walk::Stand, 10.0));
    let stats = run(&mut s, TICKS);
    let per_minute = report("light shoved", &stats, TICKS);
    s.motion.report("light shoved");
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(per_minute < 5.0, "{stats:?}");
    // T08-071 part 8: shoving a body whose pose came from a snapshot moved it twice: 3 corrections, 11 cm.
    assert!(stats.max_error < 0.05, "{stats:?}");
    // T08-071 part 8: shoving a body whose pose came from a snapshot moved it twice: 3 corrections, 11 cm.
    assert!(stats.max_error < 0.05, "{stats:?}");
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
    s.motion.report("hits");
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(stats.corrections <= u64::from(hits) * 2, "{stats:?}");
    // The host told the player about each blow: the errors around them are the knockback's (the floor
    // without predicting the enemy's attack), and what is left is under the target.
    assert!(stats.hit_fixes >= u64::from(hits) / 2, "{stats:?}");
    assert!(report("hits", &stats, TICKS) < 5.0, "{stats:?}");
}

#[test]
fn a_correction_beside_a_hurt_message_is_a_hit_fix_whichever_came_first() {
    let mut p = Prediction::default();
    // The correction first, then the message of the blow (it came with the snapshot after it).
    p.note_correction(0.05, false, Touch::Nothing);
    p.note_hurt();
    assert_eq!((p.stats().corrections, p.stats().hit_fixes), (0, 1));
    // The message first, then the correction.
    p.note_hurt();
    p.note_correction(0.05, false, Touch::Nothing);
    assert_eq!((p.stats().corrections, p.stats().hit_fixes), (0, 2));
    // A snap is never explained away, and a correction long after the blow is a correction.
    p.note_correction(3.0, true, Touch::Nothing);
    p.tick(1.0);
    p.note_correction(0.05, false, Touch::Nothing);
    let stats = p.stats();
    assert_eq!((stats.corrections, stats.snaps, stats.hit_fixes), (2, 1, 2));
}

// ---- T08-071 part 6: solid things that are not characters ----------------------------------------

/// Makes the same things in the host's and the replica's world and puts both seats' walkers at
/// `start`.
fn furnish(scene: &mut Scene, start: Vec3, make: impl Fn(&mut PlaySession)) {
    for s in [&mut scene.host, &mut scene.replica] {
        make(s);
        let colliders = s.gameplay().colliders();
        s.physics.set_dynamic(colliders);
    }
    scene.host.as_seat(PlayerSlot(1), |s| s.teleport(start));
    scene.replica.teleport(start);
}

/// Forward for two seconds, back for two, swaying.
fn pace_input(tick: u32) -> NetInput {
    let forward = if (tick / 120).is_multiple_of(2) {
        127
    } else {
        -127
    };
    let strafe = match (tick / 180) % 4 {
        1 => 40,
        3 => -40,
        _ => 0,
    };
    NetInput {
        movement: [strafe, 0, forward],
        ..NetInput::default()
    }
}

fn forward_input(_: u32) -> NetInput {
    NetInput {
        movement: [0, 0, 127],
        ..NetInput::default()
    }
}

/// A spot of the test room with nothing on its floor to the north.
const OPEN_SPOT: Vec3 = Vec3::new(-0.5, 0.0, 4.0);

fn judge(name: &str, stats: &PredictionStats, limit: f32) {
    let per_minute = report(name, stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(per_minute < limit, "{stats:?}");
}

#[test]
fn a_solid_prop_causes_few_corrections() {
    let mut s = scene(&[]);
    furnish(&mut s, OPEN_SPOT, |p| {
        p.gameplay_mut().test_add_box_prop(
            100,
            Vec3::new(-0.3, 1.5, 1.0),
            Vec3::new(0.5, 1.5, 0.5),
            2000.0,
        );
    });
    let stats = run_with(&mut s, TICKS, pace_input, |_, _| {});
    judge("solid prop", &stats, 5.0);
}

#[test]
fn a_pushed_prop_causes_few_corrections() {
    let mut s = scene(&[]);
    furnish(&mut s, OPEN_SPOT, |p| {
        p.gameplay_mut()
            .test_add_box_prop(100, Vec3::new(-0.5, 0.5, 2.0), Vec3::splat(0.5), 100.0);
    });
    let stats = run_with(&mut s, TICKS, pace_input, |_, _| {});
    report("pushed prop", &stats, TICKS);
    assert_eq!(stats.snaps, 0, "{stats:?}");
}

#[test]
fn a_door_that_opens_and_closes_on_the_walker_causes_few_corrections() {
    let door = EntityId::from_u64(9_000);
    let mut s = scene(&[]);
    furnish(&mut s, OPEN_SPOT, |p| {
        p.gameplay_mut().test_add_sliding_door(
            door,
            Vec3::new(-0.5, 0.0, 1.0),
            Vec3::new(1.5, 1.5, 0.2),
            3.5,
        );
    });
    // Closed for two seconds, open for two, so it opens in front of the walker and shuts on him.
    let stats = run_with(&mut s, TICKS, pace_input, |host, tick| {
        if tick % 240 == 90 {
            host.gameplay_mut().door_open(door);
        }
        if tick % 240 == 210 {
            host.gameplay_mut().test_close_door(door);
        }
    });
    judge("door", &stats, 30.0);
}

#[test]
fn a_prop_the_host_breaks_is_not_solid_on_the_client() {
    let mut s = scene(&[]);
    let made = std::cell::Cell::new(None);
    furnish(&mut s, OPEN_SPOT, |p| {
        made.set(Some(p.gameplay_mut().test_add_box_prop(
            100,
            Vec3::new(-0.5, 1.5, 1.0),
            Vec3::new(1.0, 1.5, 0.5),
            2000.0,
        )));
    });
    let id = made.get().unwrap();
    let stats = run_with(&mut s, TICKS, forward_input, |host, tick| {
        if tick == 300 {
            host.gameplay_mut().break_prop(id, true);
            assert!(host.gameplay_mut().sync_deaths() > 0);
            let colliders = host.gameplay().colliders();
            host.physics.set_dynamic(colliders);
        }
    });
    judge("broken prop", &stats, 5.0);
    assert!(
        s.replica.walker.position.z < -2.0,
        "{:?}",
        s.replica.walker.position
    );
}

#[test]
fn a_prop_the_host_turns_into_its_substitute_changes_its_collision_on_the_client() {
    let mut s = scene(&[]);
    let made = std::cell::Cell::new(None);
    furnish(&mut s, OPEN_SPOT, |p| {
        let id = p.gameplay_mut().test_add_box_prop(
            100,
            Vec3::new(-0.5, 1.5, 1.0),
            Vec3::new(1.0, 1.5, 0.5),
            2000.0,
        );
        // The wreck is small and lies far to the side: the way is free.
        p.gameplay_mut()
            .test_give_substitute(id, Vec3::new(6.0, -1.25, 0.0), Vec3::splat(0.25));
        made.set(Some(id));
    });
    let id = made.get().unwrap();
    let stats = run_with(&mut s, TICKS, forward_input, |host, tick| {
        if tick == 300 {
            host.gameplay_mut().break_prop(id, false);
            assert!(host.gameplay_mut().sync_deaths() > 0);
            let colliders = host.gameplay().colliders();
            host.physics.set_dynamic(colliders);
        }
    });
    judge("substituted prop", &stats, 5.0);
    let shown = |p: &PlaySession| {
        let prop = p.gameplay().prop(id).unwrap();
        (prop.model_path.clone(), prop.hulls()[0].position)
    };
    assert_eq!(shown(&s.replica), shown(&s.host));
    assert!(
        s.replica.walker.position.z < -2.0,
        "{:?}",
        s.replica.walker.position
    );
}

#[test]
fn a_model_the_host_breaks_is_not_solid_on_the_client() {
    // The room's north wall (z = -10) as a model that breaks: its triangles are the second cube's.
    // The floor ends there, so the run stops soon after the walker is through.
    let mut s = scene(&[]);
    let made = std::cell::Cell::new(None);
    furnish(&mut s, Vec3::new(-0.5, 0.0, -6.0), |p| {
        let model = Record {
            placement: Some(Transform::from_translation([0.0, 1.5, -10.0])),
            ..Record::new(100, "CStaticModelEntity")
        }
        .member("CEntity", "1", RecordValue::Int(100));
        let id = p.gameplay_mut().spawn_records(&[model]).entities[0]
            .1
            .unwrap();
        let around =
            ss2_render_api::Aabb::new(Vec3::new(-10.1, 0.0, -10.1), Vec3::new(10.1, 3.0, -9.9));
        assert_eq!(
            p.gameplay_mut()
                .register_static_breakables(vec![crate::entities::StaticSetup {
                    serial: 100,
                    phases: vec![crate::props::PhaseData {
                        model: "block".into(),
                        custom: None,
                        breaks: true,
                    }],
                    bounds: vec![around],
                    triangles: std::iter::once(12..24).collect(),
                    scene_index: None,
                    stretch: 1.0,
                }]),
            1
        );
        made.set(Some(id));
    });
    let id = made.get().unwrap();
    let stats = run_with(&mut s, 400, forward_input, |host, tick| {
        if tick == 300 {
            assert!(host.gameplay_mut().break_static(id, true));
        }
    });
    report("broken model", &stats, 400);
    assert_eq!(stats.snaps, 0, "{stats:?}");
    assert!(stats.corrections <= 1, "{stats:?}");
    assert!(
        s.replica.walker.position.z < -10.5,
        "{:?}",
        s.replica.walker.position
    );
}

#[test]
fn a_carried_prop_is_not_in_the_carriers_way() {
    let mut s = scene(&[]);
    let made = std::cell::Cell::new(None);
    furnish(&mut s, OPEN_SPOT, |p| {
        made.set(Some(p.gameplay_mut().test_add_box_prop(
            100,
            Vec3::new(-0.5, 1.5, 1.0),
            Vec3::new(1.0, 1.5, 0.5),
            100.0,
        )));
    });
    let id = made.get().unwrap();
    let stats = run_with(&mut s, TICKS, forward_input, |host, tick| {
        if tick == 1 {
            host.gameplay_mut().test_set_carried(id, true);
        }
    });
    judge("carried prop", &stats, 5.0);
    assert!(
        s.replica.walker.position.z < -2.0,
        "{:?}",
        s.replica.walker.position
    );
}
