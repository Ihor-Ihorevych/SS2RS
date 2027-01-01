//! Tests of what a co-op client shows between two snapshots (T08-015): lifts, the players on them, props.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::coop::{CoopHost, CoopReplica};
use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
use crate::projectile::DamageTarget as _;

const DT: f32 = 1.0 / 60.0;
/// The platform's serial in the level and the scene.
pub(super) const SERIAL: u32 = 700;
/// Ticks between the client's step and the snapshot that answers it.
const TRIP: usize = 6;
/// The host's tick runs this far ahead of the client's count.
const GAP: u32 = 200;

/// Where a character stands on the lift.
const PUPPET: Vec3 = Vec3::new(0.0, 0.4, 1.0);

/// Four seconds up at 1.5 m/s.
fn lift() -> Animation {
    lift_by(6.0)
}

/// Four seconds up by `metres`.
fn lift_by(metres: f32) -> Animation {
    let key = |frame, value| Key { frame, value };
    let still = [0.0, 0.0, 0.0, 1.0];
    Animation {
        name: "Up".into(),
        first_frame: 0,
        last_frame: 120,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: vec![TranslationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            inverse_bone_length: 0.0,
            keys: vec![key(0, [0.0; 3]), key(120, [0.0, metres, 0.0])],
        }],
        rotations: vec![RotationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            keys: vec![
                Key {
                    frame: 0,
                    value: still,
                },
                Key {
                    frame: 120,
                    value: still,
                },
            ],
        }],
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

/// The test room with a 4 x 0.4 x 4 platform on a mover, its top at 0.4.
pub(super) fn lift_session() -> (PlaySession, EntityId) {
    let at = Vec3::new(0.0, 0.2, 0.0);
    let records = [
        Record {
            placement: Some(Transform::from_translation([0.0; 3])),
            ..Record::new(1, "SAnimatedMoverEntity")
        }
        .member("CEntity", "1", RecordValue::Int(1)),
        Record {
            parent: Some(1),
            placement: Some(Transform::from_translation(at.to_array())),
            ..Record::new(2, "CStaticModelEntity")
        }
        .member("CEntity", "1", RecordValue::Int(SERIAL.into())),
        Record {
            placement: Some(Transform::from_translation(PUPPET.to_array())),
            ..Record::new(3, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(3))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
        .member(
            "SPuppetProperties",
            "ep_pcbCharacterBehavior",
            RecordValue::Ref(None),
        ),
    ];
    let mut scene = LevelScene::test_room();
    let mut platform = scene.instances[5];
    platform.transform = ss2_render_api::Transform {
        translation: at,
        rotation: Quat::IDENTITY,
        scale: Vec3::new(4.0, 0.4, 4.0),
    };
    platform.collidable = true;
    platform.lightmap = None;
    platform.entity = Some(SERIAL);
    scene.instances.push(platform);
    assert_eq!(scene.detach_entities(&BTreeSet::from([SERIAL])), 1);
    let physics = build_static(&scene).unwrap();
    let mut s = PlaySession::new(Arc::new(scene.clone()), physics);
    let world = s.gameplay_mut();
    let mover = world.spawn_records(&records).entities[0].1.unwrap();
    world.set_mover_envelope(mover, lift());
    world.register_mover_parts(&scene);
    let colliders = s.gameplay().colliders();
    s.physics.set_dynamic(colliders);
    (s, mover)
}

/// How high the platform's top is.
fn top(s: &PlaySession) -> f32 {
    let m = s.gameplay().mover_part_matrix(0);
    m.w_axis.y + 0.2
}

#[test]
fn a_client_rides_a_lift_without_corrections_and_who_else_is_on_it_stands_on_it() {
    let (mut host, mover) = lift_session();
    host.seat_player(PlayerSlot(1), "Client");
    host.seat_player(PlayerSlot(2), "Friend");
    let (mut replica, _) = lift_session();
    replica.become_replica(PlayerSlot(1));
    let mine = Vec3::new(1.0, 0.4, 0.0);
    host.as_player(PlayerSlot(1), |s| s.teleport(mine));
    host.as_player(PlayerSlot(2), |s| s.teleport(Vec3::new(-1.0, 0.4, 0.0)));
    replica.teleport(mine);

    let mut snapshots = VecDeque::new();
    let mut before = replica.prediction_stats();
    let mut last = 0.0;
    for tick in 1..=200u32 {
        if tick == 40 {
            host.gameplay_mut().mover_play(mover, 4.0);
        }
        let input = NetInput::default();
        host.step(&[(PlayerSlot(1), input), (PlayerSlot(2), input)], DT);
        if tick % 2 == 0 {
            snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        }
        if snapshots.len() > TRIP / 2 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, GAP + acked, acked, &bytes);
        }
        replica.predict(tick, &input, DT);
        replica.set_render_time_us(tick_time_us(GAP + tick - 12.min(tick)));
        // The order reached the client by now.
        if tick == 60 {
            before = replica.prediction_stats();
        }
        if tick > 60 {
            let height = top(&replica);
            assert!(
                (height - last - 1.5 * DT).abs() < 2.0e-3,
                "tick {tick}: the lift goes {} m",
                height - last
            );
            assert!((height - top(&host)).abs() < 2.0e-3, "where the host's is");
            let feet = replica.feet().y;
            assert!((feet - height).abs() < 0.03, "tick {tick}: {feet} {height}");
            let friend = replica.player_info(PlayerSlot(2)).unwrap().feet.y;
            assert!(
                (friend - height).abs() < 0.05,
                "tick {tick}: the friend at {friend}, the lift at {height}"
            );
            let puppet = replica.gameplay().alive_puppets().next().unwrap();
            assert!(
                (puppet.position.y - height).abs() < 0.05,
                "tick {tick}: the character at {}, the lift at {height}",
                puppet.position.y
            );
            let drawn = puppet.model_transform.w_axis.y;
            assert!((drawn - puppet.position.y).abs() < 1.0e-3, "and its model");
            // T08-197: and a shot the guest fires now is judged by that on the host, with the lift.
            let target = host.gameplay().alive_puppets().next().unwrap();
            let (collider, feet) = (target.collider_id(), target.position);
            let middle = |s: &PlaySession| s.physics.dynamic_position(collider).unwrap();
            let above = middle(&host) - feet;
            let drawn = puppet.position;
            let (judged, lift) =
                host.with_rewound_world(tick - 12, |s| (middle(s) - above, top(s)));
            assert!(
                (judged - drawn).length() < 0.05,
                "tick {tick}: shown at {drawn}, judged at {judged}"
            );
            assert!((lift - height).abs() < 2.0e-3);
        }
        last = top(&replica);
    }
    let stats = replica.prediction_stats();
    assert!(last > 3.0, "it went up: {last}");
    assert_eq!(stats.corrections, before.corrections, "{stats:?}");
    assert_eq!(stats.snaps, 0, "{stats:?}");
}

/// T07-100: a lift that goes further in a round trip than a client may be off, and the host puts its rider elsewhere on
/// it. The rider was put where the host had him a round trip ago, his steps since then were forgotten, and so he was as
/// far off at every snapshot after that until the lift stopped.
#[test]
fn a_client_put_elsewhere_on_a_fast_lift_is_put_there_once() {
    const LATE: usize = 24;
    let (mut host, mover) = lift_session();
    host.seat_player(PlayerSlot(1), "Client");
    let (mut replica, other) = lift_session();
    replica.become_replica(PlayerSlot(1));
    for (s, mover) in [(&mut host, mover), (&mut replica, other)] {
        s.gameplay_mut().set_mover_envelope(mover, lift_by(24.0));
    }
    let mine = Vec3::new(1.0, 0.4, 0.0);
    host.as_player(PlayerSlot(1), |s| s.teleport(mine));
    replica.teleport(mine);
    let mut snapshots = VecDeque::new();
    for tick in 1..=270u32 {
        if tick == 40 {
            host.gameplay_mut().mover_play(mover, 4.0);
        }
        if tick == 100 {
            let there = Vec3::new(-1.0, top(&host), -1.0);
            host.as_player(PlayerSlot(1), |s| s.teleport(there));
        }
        let input = NetInput::default();
        host.step(&[(PlayerSlot(1), input)], DT);
        if tick % 2 == 0 {
            snapshots.push_back((tick, encode_snapshot(&host, PlayerSlot(1))));
        }
        if snapshots.len() > LATE / 2 {
            let (acked, bytes) = snapshots.pop_front().unwrap();
            apply_snapshot(&mut replica, GAP + acked, acked, &bytes);
        }
        replica.predict(tick, &input, DT);
        if tick > 100 + LATE as u32 + 4 {
            let (feet, height) = (replica.feet(), top(&replica));
            assert!(
                (feet.y - height).abs() < 0.05 && (feet.x + 1.0).abs() < 0.05,
                "tick {tick}: he is at {feet}, the lift at {height}"
            );
        }
    }
    let stats = replica.prediction_stats();
    assert_eq!(stats.snaps, 1, "{stats:?}");
    assert!(top(&replica) > 20.0, "the lift went: {}", top(&replica));
}

#[test]
fn a_moving_prop_is_drawn_between_two_snapshots_and_collides_at_the_newest() {
    let room = Arc::new(LevelScene::test_room());
    let make = || {
        let physics = build_static(&room).unwrap();
        let mut s = PlaySession::new(room.clone(), physics);
        let id = s.gameplay_mut().test_add_box_prop(
            100,
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::splat(0.5),
            100.0,
        );
        (s, id)
    };
    let (mut host, id) = make();
    host.seat_player(PlayerSlot(1), "Client");
    let (mut replica, _) = make();
    replica.become_replica(PlayerSlot(1));
    for (tick, x) in [(6, 0.0), (12, 1.0)] {
        let mut net = host.gameplay().replica_capture();
        for p in &mut net.props {
            p.position.x = x;
            p.transform.w_axis.x = x;
        }
        host.gameplay_mut().replica_apply(&net);
        let bytes = encode_snapshot(&host, PlayerSlot(1));
        apply_snapshot(&mut replica, tick, 0, &bytes);
    }
    let x = |s: &PlaySession| {
        let p = s.gameplay().prop(id).unwrap();
        (p.drawn_transform().w_axis.x, p.hulls()[0].position.x)
    };
    let hull = x(&replica).1;
    replica.set_render_time_us(tick_time_us(9));
    let half = x(&replica);
    assert!((half.0 - 0.5).abs() < 0.02, "{half:?}");
    assert_eq!(half.1, hull, "the collision stays at the newest snapshot");
    // Long after the last word it lies where the host left it: it does not slide on.
    for later in [13, 16, 60] {
        replica.set_render_time_us(tick_time_us(later));
        assert!((x(&replica).0 - 1.0).abs() < 0.02, "{:?}", x(&replica));
    }
}

#[test]
fn a_thrown_item_flies_between_two_snapshots_and_lies_where_the_host_left_it() {
    let room = Arc::new(LevelScene::test_room());
    let make = || PlaySession::new(room.clone(), build_static(&room).unwrap());
    let mut host = make();
    host.seat_player(PlayerSlot(1), "Client");
    let mut replica = make();
    replica.become_replica(PlayerSlot(1));
    let from = Vec3::new(0.0, 5.0, 0.0);
    host.gameplay_mut()
        .throw_item("SHealthItemMEntity", None, from, Vec3::ZERO)
        .unwrap();
    let mut heights = Vec::new();
    for tick in 1..=12u32 {
        host.step(&[(PlayerSlot(1), NetInput::default())], DT);
        if tick % 6 == 0 {
            heights.push(host.gameplay().alive_items().next().unwrap().position.y);
            let bytes = encode_snapshot(&host, PlayerSlot(1));
            apply_snapshot(&mut replica, tick, 0, &bytes);
        }
    }
    let (first, newest) = (heights[0], heights[1]);
    assert!(first - newest > 0.1, "it falls: {heights:?}");
    let y = |s: &PlaySession| {
        let item = s.gameplay().alive_items().next().expect("the item");
        (
            item.drawn_transform().w_axis.y,
            item.model_transform.w_axis.y,
        )
    };
    let revision = replica.gameplay().items_revision();
    replica.set_render_time_us(tick_time_us(9));
    let half = y(&replica);
    assert!((half.0 - 0.5 * (first + newest)).abs() < 0.02, "{half:?}");
    assert!(
        (half.1 - newest).abs() < 0.02,
        "it is picked up at the newest"
    );
    assert_ne!(replica.gameplay().items_revision(), revision, "drawn again");
    replica.set_render_time_us(tick_time_us(40));
    let revision = replica.gameplay().items_revision();
    assert!((y(&replica).0 - newest).abs() < 0.02, "{:?}", y(&replica));
    // At rest nothing is drawn again.
    replica.set_render_time_us(tick_time_us(60));
    assert_eq!(replica.gameplay().items_revision(), revision);
}
