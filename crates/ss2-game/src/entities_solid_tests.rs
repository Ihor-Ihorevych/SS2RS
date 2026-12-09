use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::hull::Primitive;
use crate::play::{PlayInput, PlaySession};
use crate::player_hull::PLAYER_HULL_RADIUS;

const DT: f32 = 1.0 / 60.0;

/// The test room.
fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    run(&mut s, &PlayInput::default(), 0.5);
    s
}

fn run(s: &mut PlaySession, input: &PlayInput, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        s.update(input, DT);
    }
}

fn forward() -> PlayInput {
    PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    }
}

/// A character at `at` whose model gives one upright capsule 1 m across and 2 m tall, of mass
/// `mass`. It has no behaviour, so it stands.
fn stand(s: &mut PlaySession, id: u32, at: Vec3, mass: f32) -> EntityId {
    let record = Record {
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
    );
    let world = s.gameplay_mut();
    let entity = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppet_mut(entity).unwrap();
    puppet.solids = Arc::from(vec![Primitive {
        kind: 2,
        centre: Vec3::Y,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [1.0, 2.0, 0.0],
        part: 0,
    }]);
    puppet.mass = Some(mass);
    entity
}

fn position(s: &PlaySession, entity: EntityId) -> Vec3 {
    s.gameplay().puppet(entity).unwrap().position
}

fn flat(v: Vec3) -> f32 {
    v.x.hypot(v.z)
}

#[test]
fn the_walking_player_is_stopped_by_a_heavy_character_and_not_by_a_corpse() {
    let mut s = session();
    let start = s.feet();
    let heavy = stand(&mut s, 1, start + Vec3::new(0.0, 0.0, -3.0), 5000.0);
    run(&mut s, &forward(), 0.8);
    let apart = flat(s.feet() - position(&s, heavy));
    assert!(
        apart > 0.5 + PLAYER_HULL_RADIUS - 0.25,
        "inside it: {apart}"
    );
    assert!(s.feet().z > start.z - 2.4, "past it: {}", s.feet());

    s.gameplay_mut().puppet_mut(heavy).unwrap().alive = false;
    run(&mut s, &forward(), 0.8);
    assert!(s.feet().z < start.z - 4.0, "held by a corpse: {}", s.feet());
}

#[test]
fn a_light_character_is_shoved_ahead() {
    let mut s = session();
    let from = s.feet() + Vec3::new(0.0, 0.0, -2.0);
    let light = stand(&mut s, 1, from, 10.0);
    run(&mut s, &forward(), 0.8);
    let moved = from.z - position(&s, light).z;
    assert!(moved > 1.0, "shoved {moved} m");
    assert!(flat(s.feet() - position(&s, light)) > 0.75);
}

#[test]
fn one_that_spawns_on_him_does_not_keep_him() {
    for movement in [1.0, -1.0] {
        let mut s = session();
        let start = s.feet();
        let on_him = stand(&mut s, 1, start, 5000.0);
        let input = PlayInput {
            movement: Vec3::new(0.0, 0.0, movement),
            ..PlayInput::default()
        };
        run(&mut s, &input, 0.7);
        let apart = flat(s.feet() - position(&s, on_him));
        assert!(apart > 0.75, "still in it: {apart}");
    }
}

#[test]
fn surrounded_by_heavy_ones_he_still_walks_out() {
    let mut s = session();
    let start = s.feet();
    for i in 0..8u16 {
        let angle = f32::from(i) / 8.0 * std::f32::consts::TAU;
        let at = start + Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.85;
        stand(&mut s, u32::from(i) + 1, at, 5000.0);
    }
    run(&mut s, &forward(), 2.5);
    assert!(
        flat(s.feet() - start) > 2.5,
        "held at {} from {start}",
        s.feet()
    );
}

#[test]
fn jumping_onto_one_he_comes_down_beside_it() {
    let mut s = session();
    let start = s.feet();
    let under = stand(&mut s, 1, start + Vec3::new(0.0, 0.0, -2.0), 5000.0);
    // High over it, then fall.
    let head = position(&s, under) + Vec3::new(0.05, 3.0, 0.0);
    s.teleport(head);
    run(&mut s, &PlayInput::default(), 2.0);
    let feet = s.feet();
    assert!(feet.y < start.y + 0.2, "stayed up: {feet}");
    assert!(flat(feet - position(&s, under)) > 0.75, "inside it: {feet}");
}

#[test]
fn one_that_comes_into_him_pushes_him_out_but_never_through_a_wall() {
    // In the open he is pushed out standing still.
    let mut s = session();
    let at = s.feet() + Vec3::new(0.3, 0.0, 0.0);
    let boss = stand(&mut s, 1, at, 5000.0);
    run(&mut s, &PlayInput::default(), 1.0);
    let apart = flat(s.feet() - position(&s, boss));
    assert!(apart > 0.65, "still in it: {apart}");

    // With his back to the north wall (z = -10) he stays on this side of it, and gets away
    // along it.
    let mut s = session();
    let corner = Vec3::new(0.0, s.feet().y, -9.35);
    s.teleport(corner);
    run(&mut s, &PlayInput::default(), 0.2);
    stand(&mut s, 1, corner + Vec3::new(0.0, 0.0, 0.4), 5000.0);
    run(&mut s, &PlayInput::default(), 1.0);
    assert!(s.feet().z > -9.45, "into the wall: {}", s.feet());
    let right = PlayInput {
        movement: Vec3::new(1.0, 0.0, 0.0),
        ..PlayInput::default()
    };
    run(&mut s, &right, 1.0);
    assert!(s.feet().x > 3.0, "held: {}", s.feet());
}
