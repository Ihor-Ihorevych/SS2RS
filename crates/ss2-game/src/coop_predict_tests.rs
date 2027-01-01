//! Tests of the prediction, the interpolation and the rewound shots (T08-042), in memory.

use std::sync::Arc;

use ss2_physics::query::{ColliderId, PhysMaterialId};
use ss2_physics::spatial::Layers;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::coop::{CoopHost, CoopReplica, held};
use crate::play::coop_replication::{apply_snapshot, encode_snapshot};

const DT: f32 = 1.0 / 60.0;

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

/// A host with the client's seat (slot 1) and a replica of the client.
fn pair() -> (PlaySession, PlaySession) {
    let mut host = session();
    host.seat_player(PlayerSlot(1), "Client");
    let mut replica = session();
    replica.become_replica(PlayerSlot(1));
    (host, replica)
}

fn walk_forward(tick: u32) -> NetInput {
    NetInput {
        movement: [0, 0, 127],
        buttons: if tick.is_multiple_of(97) {
            held::JUMP
        } else {
            0
        },
        ..NetInput::default()
    }
}

/// The host runs `input` for the client; the replica predicts it. Both start in step.
fn tick_both(host: &mut PlaySession, replica: &mut PlaySession, tick: u32, input: NetInput) {
    host.step(&[(PlayerSlot(1), input)], DT);
    replica.predict(tick, &input, DT);
}

/// T09-951: what the host says of a guest's hits and death under water is heard as the underwater
/// cries on that guest's machine, as on the host's.
#[test]
fn a_guest_under_water_cries_as_one_does_there() {
    use crate::play::DeathCause;
    use crate::play::coop_replication::NetEvent;
    use crate::world_sounds::WorldSound;
    let (mut host, mut replica) = pair();
    for s in [&mut host, &mut replica] {
        s.gameplay.insert_fluid(
            ss2_sim::EntityId::new(9_000, 0),
            crate::fluids::Fluid {
                min: Vec3::new(-100.0, -5.0, -100.0),
                max: Vec3::new(100.0, 4.0, 100.0),
                density: 1000.0,
                damping: 0.85,
            },
        );
    }
    for tick in 1..=60 {
        tick_both(&mut host, &mut replica, tick, NetInput::default());
        let bytes = encode_snapshot(&host, PlayerSlot(1));
        apply_snapshot(&mut replica, tick, tick, &bytes);
    }
    assert!(replica.breath.is_under());
    let mut heard = |event: NetEvent| {
        replica.gameplay_mut().take_world_sounds();
        replica.apply_event(&event.encode());
        replica.gameplay_mut().take_world_sounds()
    };
    let slot = PlayerSlot(1);
    let hurt = NetEvent::PlayerHurt {
        slot,
        amount: 10,
        from: None,
    };
    let event = "WoundWater";
    assert_eq!(heard(hurt), [WorldSound::Player { event }]);
    let cause = DeathCause::Other;
    let event = "DeathWater";
    assert_eq!(
        heard(NetEvent::PlayerDied { slot, cause }),
        [WorldSound::Player { event }]
    );
}

#[test]
fn a_prediction_the_host_agrees_with_needs_no_correction() {
    let (mut host, mut replica) = pair();
    // The client runs 6 ticks (100 ms) ahead of what the host has told it.
    let mut snapshots = std::collections::VecDeque::new();
    for tick in 1..=120u32 {
        let input = walk_forward(tick);
        tick_both(&mut host, &mut replica, tick, input);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 6 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
    }
    let stats = replica.prediction_stats();
    assert!(stats.checks > 100, "{stats:?}");
    assert_eq!(stats.corrections, 0, "{stats:?}");
    assert_eq!(replica.visual_feet() - replica.feet(), Vec3::ZERO);
}

#[test]
fn a_host_that_disagrees_rewinds_and_replays_with_a_smooth_correction() {
    let (mut host, mut replica) = pair();
    let mut snapshots = std::collections::VecDeque::new();
    let mut before = Vec3::ZERO;
    for tick in 1..=90u32 {
        let input = walk_forward(tick);
        if tick == 30 {
            // The host holds the client back (a wall the client did not know of): put the body
            // 0.5 m behind.
            let at = host.player_info(PlayerSlot(1)).unwrap().feet;
            host.as_player(PlayerSlot(1), |s| s.teleport(at + Vec3::Z * 0.5));
        }
        tick_both(&mut host, &mut replica, tick, input);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 6 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            let predicted = replica.feet();
            let drawn_before = replica.visual_feet();
            apply_snapshot(&mut replica, acked, acked, &bytes);
            if replica.prediction_stats().corrections == 1 && before == Vec3::ZERO {
                before = drawn_before;
                // The true position moved by the host's disagreement ...
                assert!((replica.feet() - predicted).length() > 0.3);
                // ... but what is drawn is still where it was (the offset takes the jump).
                assert!(
                    (replica.visual_feet() - drawn_before).length() < 0.05,
                    "no visible snap"
                );
            }
        }
    }
    let stats = replica.prediction_stats();
    assert_eq!(stats.corrections, 1, "{stats:?}");
    // T08-150: an empty level: the log of the corrections says that nothing was touched.
    assert_eq!(
        stats.touched,
        TouchCounts {
            nothing: 1,
            ..TouchCounts::default()
        },
        "{stats:?}"
    );
    assert_eq!(stats.snaps, 0);
    assert!(stats.max_error > 0.3 && stats.max_error < 0.7, "{stats:?}");
    // The smoothing is long over and the client stands where the host's world puts it.
    assert!((replica.visual_feet() - replica.feet()).length() < 0.01);
    let host_now = host.player_info(PlayerSlot(1)).unwrap().feet;
    let gap = (replica.feet() - host_now).length();
    // The client is ahead by what it predicts beyond the acknowledged ticks (6 ticks of walking).
    assert!(gap < 6.0 * 0.12 * 1.5, "{gap}");
}

#[test]
fn a_teleport_snaps() {
    let (mut host, mut replica) = pair();
    let mut snapshots = std::collections::VecDeque::new();
    for tick in 1..=40u32 {
        let input = NetInput::default();
        if tick == 20 {
            host.as_player(PlayerSlot(1), |s| s.teleport(Vec3::new(8.0, 0.0, 8.0)));
        }
        tick_both(&mut host, &mut replica, tick, input);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 3 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
    }
    let stats = replica.prediction_stats();
    assert_eq!(stats.snaps, 1, "{stats:?}");
    assert_eq!(stats.touched.nothing, stats.corrections, "{stats:?}");
    assert_eq!(replica.visual_feet() - replica.feet(), Vec3::ZERO);
    let host_now = host.player_info(PlayerSlot(1)).unwrap().feet;
    assert!((replica.feet() - host_now).length() < 1.0);
}

#[test]
fn the_view_is_never_corrected() {
    let (mut host, mut replica) = pair();
    for tick in 1..=20u32 {
        let input = NetInput {
            yaw: 0.3,
            pitch: 0.1,
            ..NetInput::default()
        };
        tick_both(&mut host, &mut replica, tick, input);
    }
    host.as_player(PlayerSlot(1), |s| s.teleport(Vec3::new(1.0, 0.0, 1.0)));
    let bytes = encode_snapshot(&host, PlayerSlot(1));
    let (yaw, pitch) = (replica.camera.yaw(), replica.camera.pitch());
    apply_snapshot(&mut replica, 21, 20, &bytes);
    assert_eq!((replica.camera.yaw(), replica.camera.pitch()), (yaw, pitch));
}

#[test]
fn the_local_slot_is_known_for_weapon_events() {
    let (host, replica) = pair();
    assert!(replica.is_local(PlayerSlot(1)));
    assert!(!replica.is_local(PlayerSlot(0)));
    assert!(replica.suppress_host_weapon_event(PlayerSlot(1)));
    assert!(!replica.suppress_host_weapon_event(PlayerSlot(0)));
    assert!(
        !host.suppress_host_weapon_event(PlayerSlot(0)),
        "not a replica"
    );
}

// ---- interpolation -----------------------------------------------------------------------------

fn pose(x: f32) -> PlayerPose {
    PlayerPose {
        feet: Vec3::new(x, 0.0, 0.0),
        yaw: 0.0,
        pitch: 0.0,
        velocity: Vec3::ZERO,
        grounded: true,
        crouched: false,
    }
}

#[test]
fn the_interpolator_gives_the_midpoint_at_the_render_time() {
    let mut i = RemoteInterpolator::<u8, PlayerPose>::default();
    i.push_all(6, &[(1, pose(0.0))]);
    i.push_all(12, &[(1, pose(2.0))]);
    let mid = tick_time_us(9);
    let p = i.placement(1, mid).unwrap();
    assert!((p.feet.x - 1.0).abs() < 1.0e-3, "{p:?}");
    assert!(matches!(i.sample(1, mid), Sample::Interpolated(_)));
    // An unknown entity is gone.
    assert!(i.placement(2, mid).is_none());
}

#[test]
fn late_snapshots_extrapolate_for_150_ms_and_then_hold() {
    let mut i = RemoteInterpolator::<u8, PlayerPose>::default();
    i.push_all(6, &[(1, pose(0.0))]);
    i.push_all(12, &[(1, pose(2.0))]);
    // 100 ms (6 ticks) past the newest: 2 m further.
    let t = tick_time_us(12) + 100_000;
    let p = i.placement(1, t).unwrap();
    assert!(matches!(i.sample(1, t), Sample::Extrapolated(_)));
    assert!((p.feet.x - 4.0).abs() < 0.05, "{p:?}");
    // 300 ms past: held where the guess ended (150 ms on: 3 m further), not run away and not snapped back (T08-123).
    let t = tick_time_us(12) + 300_000;
    assert!(matches!(i.sample(1, t), Sample::Stale(_)));
    assert!((i.placement(1, t).unwrap().feet.x - 5.0).abs() < 0.05);
    let before = i.placement(1, tick_time_us(12) + 150_000).unwrap();
    assert!(
        (i.placement(1, t).unwrap().feet - before.feet).length() < 0.05,
        "no step at the end of the guess"
    );
}

/// T08-123: a runner at 20 m/s whose render time is found 50 ms ahead every tenth frame (a late snapshot, then the
/// next on time) was drawn a metre further in that frame; with the even clock the step is that of the time that passed.
#[test]
fn a_running_puppet_is_not_drawn_with_a_step_when_the_found_render_time_jitters() {
    use ss2_net::snapshots::RenderSlew;
    let mut i = RemoteInterpolator::<u8, PlayerPose>::default();
    for tick in 0..240u32 {
        i.push_all(tick, &[(1, pose(tick as f32 * 20.0 / 60.0))]);
    }
    let frame = 16_667u64;
    let mut clock = RenderSlew::default();
    let (mut raw_worst, mut even_worst) = (0.0f32, 0.0f32);
    let (mut raw_before, mut even_before) = (None::<f32>, None::<f32>);
    for f in 0..180u64 {
        let now = 2_000_000 + f * frame;
        // The found render time: the real run, 50 ms ahead for 3 frames out of every 10, then back.
        let found = now - 1_000_000 + if f % 10 < 3 && f > 20 { 50_000 } else { 0 };
        let even = clock.update(now, found);
        for (time, before, worst) in [
            (found, &mut raw_before, &mut raw_worst),
            (even, &mut even_before, &mut even_worst),
        ] {
            let x = i.placement(1, time).unwrap().feet.x;
            if let Some(was) = *before {
                *worst = worst.max((x - was).abs());
            }
            *before = Some(x);
        }
    }
    assert!(
        raw_worst > 1.0,
        "found afresh the runner steps over a metre: {raw_worst}"
    );
    assert!(
        even_worst < 0.5,
        "made even he steps no more than a frame and a quarter's run: {even_worst}"
    );
}

/// T08-123: a runner whose guessed place turns out to be 2 m wrong (it stopped; the guess ran on) was drawn back there in
/// one frame; now the difference slides away over a quarter of a second, at 60 and at 30 frames a second alike.
#[test]
fn a_wrong_guess_slides_to_the_right_place_instead_of_stepping() {
    for fps in [60.0f32, 30.0] {
        let dt = 1.0 / fps;
        let mut ease = Ease::new(Vec3::ZERO);
        let mut x = 0.0f32;
        // Half a second at 15 m/s: nothing to ease.
        for _ in 0..(fps / 2.0) as u32 {
            x += 15.0 * dt;
            assert_eq!(
                ease.next(Vec3::new(x, 0.0, 0.0), dt),
                Vec3::ZERO,
                "{fps} fps"
            );
        }
        // The right place is 2 m back (the runner stood still and the guess ran on), and stays.
        let right = x - 2.0;
        let mut drawn = x;
        let mut worst = 0.0f32;
        let quarter = (fps / 4.0) as u32;
        for frame in 1..=(fps as u32) {
            let shown = right + ease.next(Vec3::new(right, 0.0, 0.0), dt).x;
            worst = worst.max((drawn - shown).abs());
            drawn = shown;
            if frame == quarter {
                assert!(
                    (shown - right).abs() < 0.5,
                    "{fps} fps: a quarter of a second on, {shown} against {right}"
                );
            }
        }
        assert!(
            worst < 0.9,
            "{fps} fps: no step over what the slide makes in a frame: {worst}"
        );
        assert!(
            (drawn - right).abs() < 0.05,
            "{fps} fps: and it is there: {drawn} against {right}"
        );
    }
}

/// T08-123: a hitch of the guest's own machine (a frame of 100 ms between frames of 16) makes a runner at 15 m/s step 1.5 m
/// instead of 0.25 m, which is what he did in that time: nothing was wrong, and nothing is eased, at any frame.
#[test]
fn a_hitch_of_the_own_machine_is_not_a_surprise() {
    let mut ease = Ease::new(Vec3::ZERO);
    let mut x = 0.0f32;
    // The very first frames too: the 100 ms frame comes right after the first.
    for (i, ms) in [16u32, 100, 16, 16, 100, 16, 33, 16, 16, 250, 16, 33, 16]
        .into_iter()
        .enumerate()
    {
        let dt = ms as f32 / 1000.0;
        x += 15.0 * dt;
        let offset = ease.next(Vec3::new(x, 0.0, 0.0), dt);
        assert!(offset.length() < 1.0e-4, "frame {i} ({ms} ms): {offset:?}");
    }
    // The same frame again (no time passed) changes nothing.
    assert!(ease.next(Vec3::new(x, 0.0, 0.0), 0.0).length() < 1.0e-4);
    // And a real jump after a hitch is still eased.
    let right = x - 2.0;
    let offset = ease.next(Vec3::new(right, 0.0, 0.0), 0.016);
    assert!(offset.x > 1.5, "{offset:?}");
}

/// T08-123: the replica draws what it eases, both the place and the matrix of the model, and forgets a puppet that is gone.
#[test]
fn the_replica_eases_the_places_and_the_matrices_of_its_puppets_together() {
    let mut world = RemoteWorld::default();
    let frame = 16_667u64;
    let mut drawn = Vec::new();
    for f in 0..70u64 {
        // A runner at 15 m/s that is truly 2 m back from frame 20 on, and a still one that goes at frame 30.
        let x = if f < 20 {
            f as f32 * 0.25
        } else {
            19.0 * 0.25 - 2.0
        };
        let mut bodies = vec![(
            1u64,
            BodyPose::of(
                Vec3::new(x, 0.0, 0.0),
                &Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            ),
        )];
        if f < 30 {
            bodies.push((
                2,
                BodyPose::of(
                    Vec3::new(5.0, 0.0, 0.0),
                    &Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)),
                ),
            ));
        }
        world.ease_puppets(&mut bodies, 1_000_000 + f * frame);
        let (_, runner) = bodies[0];
        assert!(
            (runner.position.x - runner.translation.x).abs() < 1.0e-5,
            "the place and the matrix stay together"
        );
        drawn.push(runner.position.x);
    }
    let last = drawn.len() - 1;
    let worst = drawn
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.6, "a step of {worst} m");
    assert!(
        (drawn[last] - (19.0 * 0.25 - 2.0)).abs() < 0.05,
        "it ends where it truly is: {}",
        drawn[last]
    );
    assert_eq!(world.ease.len(), 1, "the one that is gone has no ease left");
}

#[test]
fn a_fast_but_even_mover_and_a_teleport_are_not_eased() {
    let dt = 1.0 / 60.0;
    let mut ease = Ease::new(Vec3::ZERO);
    // 80 m/s is 1.3 m a frame: a surprise only if the step changes (the first step of a puppet has nothing to be compared with).
    let mut x = 80.0 * dt;
    let _ = ease.next(Vec3::new(x, 0.0, 0.0), dt);
    for frame in 0..200 {
        x += 80.0 * dt;
        let offset = ease.next(Vec3::new(x, 0.0, 0.0), dt);
        if frame >= 150 {
            // The slide of the first step is over, and the even run asks for none.
            assert!(offset.length() < 1.0e-3, "{offset:?}");
        }
    }
    // A teleport (over 5 m): the drawn place is the true one at once.
    assert_eq!(ease.next(Vec3::new(x + 40.0, 0.0, 0.0), dt), Vec3::ZERO);
    // And what follows a teleport is eased from nothing.
    assert_eq!(ease.next(Vec3::new(x + 40.0, 0.0, 0.0), dt), Vec3::ZERO);
}

#[test]
fn a_teleport_between_snapshots_is_not_blended() {
    let mut i = RemoteInterpolator::<u8, PlayerPose>::default();
    i.push_all(6, &[(1, pose(0.0))]);
    i.push_all(12, &[(1, pose(100.0))]);
    let p = i.placement(1, tick_time_us(9)).unwrap();
    assert!(p.feet.x < 1.0, "held at the old place, {p:?}");
}

#[test]
fn what_a_snapshot_no_longer_lists_is_forgotten() {
    let mut i = RemoteInterpolator::<u8, PlayerPose>::default();
    i.push_all(6, &[(1, pose(0.0)), (2, pose(1.0))]);
    i.push_all(12, &[(1, pose(2.0))]);
    assert!(i.placement(2, tick_time_us(12)).is_none());
}

#[test]
fn the_replica_places_remote_players_at_the_render_time() {
    let mut host = session();
    host.seat_player(PlayerSlot(1), "Client");
    host.seat_player(PlayerSlot(2), "Other");
    let mut replica = session();
    replica.become_replica(PlayerSlot(1));
    let at = |tick: u32, host: &mut PlaySession, replica: &mut PlaySession, z: f32| {
        host.as_player(PlayerSlot(2), |s| s.teleport(Vec3::new(0.0, 0.0, z)));
        let bytes = encode_snapshot(host, PlayerSlot(1));
        apply_snapshot(replica, tick, 0, &bytes);
    };
    at(6, &mut host, &mut replica, -2.0);
    at(12, &mut host, &mut replica, -4.0);
    // Without a render time: the newest snapshot.
    let newest = replica.player_info(PlayerSlot(2)).unwrap().feet;
    assert!((newest.z + 4.0).abs() < 0.05, "{newest:?}");
    replica.set_render_time_us(tick_time_us(9));
    let mid = replica.player_info(PlayerSlot(2)).unwrap().feet;
    assert!((mid.z + 3.0).abs() < 0.05, "{mid:?}");
    // The local player is never moved by it.
    assert!(replica.is_local(PlayerSlot(1)));
}

/// T08-173: another player crouches, swims, dives and falls on this screen as he does on the host's.
#[test]
fn the_others_crouch_swim_and_fall_as_on_the_host() {
    const POOL: Vec3 = Vec3::new(40.0, 0.0, 0.0);
    let (me, other) = (PlayerSlot(1), PlayerSlot(2));
    let mut host = session();
    host.seat_player(me, "Client");
    host.seat_player(other, "Other");
    let mut replica = session();
    replica.become_replica(me);
    for s in [&mut host, &mut replica] {
        let pool = crate::fluids::Fluid {
            min: POOL - Vec3::new(5.0, 10.0, 5.0),
            max: POOL + Vec3::new(5.0, 0.0, 5.0),
            density: 1000.0,
            damping: 0.85,
        };
        s.gameplay
            .insert_fluid(ss2_sim::EntityId::new(9_000, 0), pool);
    }
    let mut tick = 0;
    let mut pose = |feet: Vec3, grounded: bool, rise: f32, crouched: bool, ticks: u32| {
        let mut seen = 0;
        for _ in 0..ticks {
            tick += 1;
            host.as_player(other, |s| {
                s.teleport(feet);
                s.walker.grounded = grounded;
                s.walker.velocity.y = rise;
                s.walker.show_as(crouched, WaterPose::Land);
            });
            let bytes = encode_snapshot(&host, me);
            apply_snapshot(&mut replica, tick, 0, &bytes);
            replica.set_render_time_us(tick_time_us(tick));
            seen = replica
                .as_player(other, |s| s.body_motion(Vec::new()).pose)
                .unwrap();
        }
        let eyes = replica.as_player(other, |s| s.camera.position().y - feet.y);
        (seen, eyes.unwrap())
    };
    let floor = Vec3::ZERO;
    let (standing, eyes) = pose(floor, true, 0.0, false, 5);
    let (crouched, low) = pose(floor, true, 0.0, true, 1);
    assert_ne!(standing, crouched);
    // The eyes go down, not at once.
    assert!(low < eyes && low > eyes - 0.2, "{low} from {eyes}");
    assert!(pose(floor, true, 0.0, true, 20).1 < low - 0.2);
    let (jumping, _) = pose(floor + Vec3::Y, false, 5.0, false, 3);
    assert_ne!(jumping, standing);
    // A step down a stair is no fall, a long way down is.
    pose(floor, true, 0.0, false, 5);
    assert_eq!(pose(floor, false, -1.0, false, 3).0, standing);
    assert_eq!(pose(floor, false, -5.0, false, 90).0, jumping);
    let (swimming, _) = pose(POOL - Vec3::Y * 1.5, false, 0.0, false, 5);
    let (diving, _) = pose(POOL - Vec3::Y * 5.0, false, 0.0, false, 5);
    let poses = [standing, crouched, jumping, swimming, diving];
    let all: BTreeSet<_> = poses.into_iter().collect();
    assert_eq!(all.len(), poses.len(), "{poses:?}");
    // A wave that lets go of him for a moment does not stand him up.
    pose(POOL - Vec3::Y * 1.5, false, 0.0, false, 5);
    assert_eq!(pose(POOL - Vec3::Y * 0.2, false, 0.0, false, 5).0, swimming);
    assert_eq!(pose(floor, true, 0.0, false, 5).0, standing);
}

// ---- rewound shots -----------------------------------------------------------------------------

fn collider(x: f32) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(7),
        layers: Layers::ALL,
        shape: ss2_physics::query::Shape::Sphere { radius: 0.5 },
        position: Vec3::new(x, 0.0, -10.0),
        material: PhysMaterialId(0),
    }
}

#[test]
fn a_rewound_shot_hits_where_the_target_was_not_where_it_will_be() {
    use ss2_physics::geometry::Ray;
    use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};

    let mut lag = LagHistory::default();
    // 20 ticks, the target runs 0.1 m per tick along x.
    let past = |tick: u32| Past::new(vec![collider(tick as f32 * 0.1)], &Default::default());
    for tick in 1..=20u32 {
        lag.record(tick, past(tick));
    }
    let now = 20;
    let hits_at = |view: u32, x: f32| {
        let colliders = lag
            .at(now, view)
            .map_or_else(|| vec![collider(2.0)], |p| p.loose().to_vec());
        let mut w = QueryWorld::new();
        w.set_dynamic(colliders);
        let ray = Ray::new(Vec3::ZERO, Vec3::new(x, 0.0, -10.0)).unwrap();
        w.raycast(&ray, 100.0, &QueryFilter::default()).is_some()
    };
    // 100 ms (6 ticks) back the target stood at x = 1.4.
    assert!(hits_at(14, 1.4));
    assert!(!hits_at(14, 2.0), "not where it is now");
    // A view tick of now, `0`, or of the future is the live world.
    assert!(hits_at(0, 2.0));
    assert!(hits_at(20, 2.0));
    assert!(hits_at(500, 2.0));
    assert!(!hits_at(500, 1.4));
    // Far back is limited: tick 2 is asked for, the oldest allowed one is answered.
    let now = 2 * MAX_REWIND_TICKS;
    for tick in 21..=now {
        lag.record(tick, past(tick));
    }
    let colliders = lag.at(now, 2).unwrap().loose();
    let oldest = (now - MAX_REWIND_TICKS) as f32 * 0.1;
    assert!((colliders[0].position.x - oldest).abs() < 1.0e-4);
}

#[test]
fn the_host_session_keeps_the_last_ticks_of_its_targets() {
    let (mut host, _replica) = pair();
    assert_eq!(host.net_tick(), 0);
    for tick in 1..=30u32 {
        host.step(&[(PlayerSlot(1), NetInput::default())], DT);
        assert_eq!(host.net_tick(), tick);
    }
    assert!(host.lag_history.ring.len() <= LAG_HISTORY);
    assert!(host.rewound_puppet_positions(0).is_none());
    assert!(host.rewound_puppet_positions(999).is_none());
    // Inside the scope a shot sees the history, outside it the live world.
    let inside = host.with_rewound_world(25, |s| s.rewound.is_some());
    assert!(inside);
    assert!(host.rewound.is_none());
}

#[test]
fn the_snapshots_rounding_is_not_an_error() {
    let unit = POSITION_UNIT;
    let p = Vec3::new(1.0, 2.0, 3.0);
    // Half a unit on every axis is what rounding can do.
    let h = p + Vec3::splat(unit * 0.5);
    assert_eq!(position_error(p, h), 0.0);
    // A real difference is measured less the rounding.
    let h = p + Vec3::new(0.0, 0.0, unit * 0.5 + 0.1);
    assert!((position_error(p, h) - 0.1).abs() < 1e-5);
}

#[test]
fn a_correction_keeps_the_axes_that_are_within_the_rounding() {
    let unit = POSITION_UNIT;
    let p = Vec3::new(1.0, 2.0, 3.0);
    let h = p + Vec3::new(unit * 0.4, 1.0, 0.0);
    let r = rewind_position(p, h);
    assert_eq!(r.x, p.x, "inside the rounding: the prediction's own value");
    assert_eq!(r.y, h.y, "a real difference: the host's");
    assert_eq!(r.z, p.z);
}

#[test]
fn the_fire_sequence_counts_the_missile_shots_of_a_client_and_skips_zero() {
    let (host, mut replica) = pair();
    // A host (or single player) has none; a client starts at 1.
    assert_eq!(host.next_fire_seq(), 0);
    assert_eq!(replica.next_fire_seq(), 1);
    // A shot that made nothing does not use the number up.
    assert_eq!(replica.begin_predicted_shot(), Some(1));
    replica.end_predicted_shot(false);
    assert_eq!(replica.next_fire_seq(), 1);
    // After 255 missile shots it is 1 again, never 0.
    for expected in 1..=255u16 {
        assert_eq!(u16::from(replica.next_fire_seq()), expected);
        replica.begin_predicted_shot();
        replica.end_predicted_shot(true);
    }
    assert_eq!(replica.next_fire_seq(), 1);
}

/// T08-071 part 7: what is on the screen, not only `visual_feet`: the camera drawn from does not move
/// when the correction comes (the offset was added twice: by the prediction to the camera and again
/// by `rendered_camera`), and the replay leaves the view, the weapon's bob and the footsteps alone.
#[test]
fn a_correction_shows_neither_in_the_drawn_camera_nor_a_second_time() {
    let (mut host, mut replica) = pair();
    let mut snapshots = std::collections::VecDeque::new();
    for tick in 1..=40u32 {
        let input = walk_forward(tick);
        if tick == 30 {
            let at = host.player_info(PlayerSlot(1)).unwrap().feet;
            host.as_player(PlayerSlot(1), |s| s.teleport(at + Vec3::Z * 0.5));
        }
        tick_both(&mut host, &mut replica, tick, input);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() <= 6 {
            continue;
        }
        let (acked, bytes) = snapshots.pop_front().unwrap();
        // The mouse turns the view on a frame between two ticks.
        let turned = replica.turn_view(ss2_core::math::Vec2::new(0.1, 0.0));
        replica.take_combat_fx();
        let drawn = replica.rendered_camera(1.5).position;
        let bob = replica.view();
        apply_snapshot(&mut replica, acked, acked, &bytes);
        assert_eq!((replica.camera.yaw(), replica.camera.pitch()), turned);
        assert_eq!(replica.view(), bob);
        assert!(replica.take_combat_fx().is_empty());
        let moved = (replica.rendered_camera(1.5).position - drawn).length();
        assert!(
            moved < 0.01,
            "tick {tick}: the drawn camera jumped {moved} m"
        );
        if replica.prediction_stats().corrections == 1 {
            // Shots leave from the true eye, not the drawn one.
            let eye = replica.walker.eye(&replica.walk);
            assert_eq!(replica.camera().position, eye);
            return;
        }
    }
    panic!("no correction: {:?}", replica.prediction_stats());
}

/// T09-318: the host takes a client's health in the cold; the client sees it coming, as far as the host has it, and
/// corrections of its walk (which run ticks again) do not freeze it faster.
#[test]
fn a_client_freezes_on_its_own_screen_as_fast_as_on_the_host() {
    let (mut host, mut replica) = pair();
    for s in [&mut host, &mut replica] {
        s.gameplay_mut().insert_zone(crate::hazards::Zone {
            min: Vec3::splat(-500.0),
            max: Vec3::splat(500.0),
            to_local: ss2_core::math::Mat4::IDENTITY,
            healing: false,
        });
    }
    let mut snapshots = std::collections::VecDeque::new();
    for tick in 1..=360u32 {
        let input = walk_forward(tick);
        if tick % 60 == 30 {
            let at = host.player_info(PlayerSlot(1)).unwrap().feet;
            host.as_player(PlayerSlot(1), |s| s.teleport(at + Vec3::Z * 0.5));
        }
        tick_both(&mut host, &mut replica, tick, input);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 6 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
    }
    assert!(replica.prediction_stats().corrections > 0);
    let there = host
        .as_player(PlayerSlot(1), |s| s.freezing_ratio())
        .unwrap();
    assert!((there - 0.1).abs() < 0.01, "{there}");
    assert!((replica.freezing_ratio() - there).abs() < 0.005);
}

/// T08-097: a launch pad throws the client on its own screen in the tick the host throws it, so nothing is corrected.
#[test]
fn a_launch_pad_throws_the_client_without_a_correction() {
    let (mut host, mut replica) = pair();
    let ahead = replica.feet() - Vec3::Z * 6.0;
    for s in [&mut host, &mut replica] {
        let record = ss2_sim::Record {
            placement: Some(ss2_sim::Transform::from_translation(ahead.to_array())),
            ..ss2_sim::Record::new(90, "CLocatorEntity")
        }
        .member("CEntity", "1", ss2_sim::RecordValue::Int(90));
        let id = s.gameplay_mut().spawn_records(&[record]).entities[0]
            .1
            .unwrap();
        let mut pad = crate::bouncers::Bouncer::new(
            1,
            [1.5, 0.5, 1.5],
            ss2_core::math::Mat4::IDENTITY,
            Vec3::Y,
            12.0,
        );
        pad.parallel = 1.0;
        s.gameplay_mut().insert_bouncer(id, pad);
    }
    let mut snapshots = std::collections::VecDeque::new();
    let mut highest = f32::MIN;
    for tick in 1..=150u32 {
        let input = NetInput {
            movement: [0, 0, 127],
            ..NetInput::default()
        };
        tick_both(&mut host, &mut replica, tick, input);
        highest = highest.max(replica.feet().y - ahead.y);
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 6 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
    }
    let stats = replica.prediction_stats();
    assert!(highest > 1.5, "thrown: {highest}");
    assert_eq!((stats.corrections, stats.snaps), (0, 0), "{stats:?}");
}

/// T08-187: a power-up ends on the client's own screen in the step in which it ends on the host, not when a snapshot says so: until
/// then he ran on at double speed and was pulled back.
#[test]
fn serious_speed_ends_for_the_client_as_it_does_on_the_host() {
    let (mut host, mut replica) = pair();
    let speed = crate::items::PowerUpIndex::Speed;
    let mut left = [0; crate::items::POWERUP_COUNT];
    left[speed.slot()] = 52;
    host.as_player(PlayerSlot(1), |s| {
        let now = s.play_time;
        s.power_ups.set_centis_left(now, &left);
    });
    let now = replica.play_time;
    replica.power_ups.set_centis_left(now, &left);
    let mut snapshots = std::collections::VecDeque::new();
    let (mut apart, mut fastest) = (0.0_f32, 0.0_f32);
    for tick in 1..=60u32 {
        let input = NetInput {
            movement: [0, 0, 127],
            ..NetInput::default()
        };
        tick_both(&mut host, &mut replica, tick, input);
        let there = host.player_info(PlayerSlot(1)).unwrap();
        apart = apart.max((there.feet - replica.feet()).length());
        fastest = fastest.max(there.velocity.length());
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        // A connection of 150 ms there and back.
        if snapshots.len() > 9 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
    }
    assert!(!replica.is_power_up_active(speed));
    let slow = host.player_info(PlayerSlot(1)).unwrap().velocity.length();
    assert!(fastest > slow * 1.5, "{fastest} {slow}");
    // The time left is told in hundredths: a step of it may be taken for the other one.
    assert!(apart < 0.3, "{apart} m apart");
}

/// T08-187: the swim wobble and the saw's shake run on between two snapshots, and when none comes.
#[test]
fn the_clock_of_a_clients_view_runs_with_his_steps() {
    let (_, mut replica) = pair();
    let before = replica.view_time();
    for tick in 1..=30 {
        replica.predict(tick, &NetInput::default(), DT);
    }
    assert!((replica.view_time() - before - 0.5).abs() < 1e-3);
}

/// T08-111: the Use key of a client brings up the markers of the beacon and the objectives on its own screen, as it does on
/// the host's. The use itself is the host's; the press is shown here at once, and the seconds since it run on.
#[test]
fn the_use_key_of_a_client_shows_the_way_markers_on_its_screen() {
    let (_host, mut replica) = pair();
    assert!(replica.since_use().is_infinite());
    replica.predict(1, &NetInput::default(), DT);
    assert!(replica.since_use().is_infinite(), "no key, no markers");
    let press = NetInput {
        pressed: crate::coop::pressed::USE,
        ..NetInput::default()
    };
    replica.predict(2, &press, DT);
    assert!(replica.since_use() < 0.1, "{}", replica.since_use());
    for tick in 3..=62u32 {
        replica.predict(tick, &NetInput::default(), DT);
    }
    let since = replica.since_use();
    assert!((0.9..1.2).contains(&since), "a second later: {since}");
    assert!(crate::way_markers::use_strength(since) > 0.99);
}

/// T08-111: a client that falls out of the level sees what the host's own player does, his view stays where he fell and
/// the body is drawn falling; before, the view went down with the body, as that of a death on any ground.
#[test]
fn a_client_that_falls_into_an_abyss_watches_from_where_he_fell() {
    use crate::play::coop_replication::take_events;
    let (mut host, mut replica) = pair();
    host.set_respawn_on_fire(true);
    // High over the floor, so that the body falls for the whole test.
    let high = host.player_info(PlayerSlot(1)).unwrap().feet + Vec3::new(0.0, 80.0, 0.0);
    host.as_player(PlayerSlot(1), |s| s.teleport(high));
    replica.teleport(high);
    let mut snapshots = std::collections::VecDeque::new();
    let mut fell_from = None;
    // Under a second: after that a dead player of a team watches the others.
    for tick in 1..=58u32 {
        if tick == 20 {
            host.as_player(PlayerSlot(1), |s| s.fall_out_of_the_level());
        }
        tick_both(&mut host, &mut replica, tick, NetInput::default());
        for e in take_events(&mut host) {
            replica.apply_event(&e);
        }
        snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        if snapshots.len() > 3 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, acked, acked, &bytes);
        }
        if fell_from.is_none() && replica.shows_dead_body() {
            fell_from = Some(replica.rendered_camera(1.5).position);
        }
    }
    assert_eq!(
        replica.death_cause(PlayerSlot(1)),
        crate::play::DeathCause::Abyss
    );
    let from = fell_from.expect("his body is drawn falling");
    let now = replica.rendered_camera(1.5).position;
    assert!(
        (now - from).length() < 0.05,
        "the view stayed: {from:?} {now:?}"
    );
    assert!(from.y - replica.feet().y > 0.5, "while the body fell on");
}

/// T10-202: a guest whose game lets him sprint, on a host that does not (nothing on the wire says so): after a few snapshots
/// he predicts a walk, and is not pulled back any more. On a host that does, he goes on sprinting.
#[test]
fn a_guest_learns_that_his_host_does_not_let_him_sprint() {
    for allowed in [false, true] {
        let (mut host, mut replica) = pair();
        host.game_mode.rules_mut().set_sprint_enabled(allowed);
        replica.game_mode.rules_mut().set_sprint_enabled(true);
        assert!(replica.sprint_button_counts());
        let mut snapshots = std::collections::VecDeque::new();
        let mut early = 0;
        for tick in 1..=150u32 {
            let input = NetInput {
                movement: [0, 0, 127],
                buttons: held::SPRINT,
                ..NetInput::default()
            };
            tick_both(&mut host, &mut replica, tick, input);
            snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
            if snapshots.len() > 6 {
                let (acked, bytes) = snapshots.pop_front().unwrap();
                apply_snapshot(&mut replica, acked, acked, &bytes);
            }
            if tick == 40 {
                early = replica.prediction_stats().corrections;
            }
        }
        assert_eq!(replica.sprint_button_counts(), allowed);
        let stats = replica.prediction_stats();
        assert_eq!(stats.corrections, early, "none later: {stats:?}");
        assert!(early <= if allowed { 0 } else { 12 }, "{stats:?}");
    }
}
