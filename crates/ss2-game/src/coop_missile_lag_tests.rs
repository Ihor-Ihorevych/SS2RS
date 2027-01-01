//! A remote player's shot meets the projectiles where he saw them (T09-786), without game data.

use std::sync::Arc;

use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::play::tests::test_projectile;
use crate::play::{PLAYER_TARGET, PlayInput};
use crate::projectile::{DamageTarget as _, ProjectileClass, ProjectileSpawn, TargetId};
use crate::shot_down::{Missile, ShotDown};

const DT: f32 = 1.0 / 60.0;
const SPEED: f32 = 30.0;

fn team() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    s.step_seats(&[], DT);
    s
}

/// An enemy's rocket that flies straight away from the player at `SPEED`.
fn rocket(s: &mut PlaySession) -> ProjectileId {
    let camera = s.aim_camera();
    let class = ProjectileClass {
        shot_down: ShotDown {
            health: 20.0,
            radius: 0.3,
            ..ShotDown::default()
        },
        life_time: 1000.0,
        ..test_projectile(0.0, SPEED)
    };
    s.projectiles.spawn(ProjectileSpawn {
        class,
        position: camera.position + camera.forward() * 3.0,
        direction: camera.forward(),
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(777),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    })
}

fn live(s: &PlaySession, id: ProjectileId) -> Vec3 {
    s.projectiles.position(id).unwrap()
}

fn as_seen(s: &mut PlaySession, view_tick: u32) -> Vec<Missile> {
    s.with_rewound_world(view_tick, |world| {
        let mut missiles = world.projectiles.shootable(PLAYER_TARGET);
        world.lag_history.missiles_as_seen(&mut missiles);
        missiles
    })
}

#[test]
fn a_remote_shot_meets_a_projectile_where_its_shooter_saw_it() {
    let mut s = team();
    let id = rocket(&mut s);
    // Ticks go by with the rocket flying.
    let mut seen = Vec::new();
    for _ in 0..8 {
        s.step_seats(&[], DT);
        seen.push((s.net_tick(), live(&s, id)));
    }
    let now = live(&s, id);
    let (view_tick, then) = seen[2];
    assert!(
        (now - then).length() > 2.0,
        "it flew on: {then:?} -> {now:?}"
    );
    // Judged now: the live one.
    let live_one = s.projectiles.shootable(PLAYER_TARGET);
    assert_eq!(live_one.len(), 1);
    assert!((live_one[0].at - now).length() < 1.0e-4);
    // Judged as the shooter saw it, five ticks ago: where it was then.
    let old = as_seen(&mut s, view_tick);
    assert_eq!(old.len(), 1);
    assert!(
        (old[0].at - then).length() < 1.0e-4,
        "{:?} vs {then:?}",
        old[0].at
    );
    // Outside the rewound world nothing is changed.
    let mut again = s.projectiles.shootable(PLAYER_TARGET);
    s.lag_history.missiles_as_seen(&mut again);
    assert!((again[0].at - now).length() < 1.0e-4);
    // A shot of this tick or of no stamp (0) is judged now.
    for tick in [0, s.net_tick()] {
        assert!((as_seen(&mut s, tick)[0].at - now).length() < 1.0e-4);
    }
}

#[test]
fn a_projectile_made_after_the_shooter_looked_is_not_there_for_his_shot() {
    let mut s = team();
    for _ in 0..4 {
        s.step_seats(&[], DT);
    }
    let view_tick = s.net_tick();
    for _ in 0..4 {
        s.step_seats(&[], DT);
    }
    let late = rocket(&mut s);
    s.step_seats(&[], DT);
    assert!(s.projectiles.is_alive(late));
    assert_eq!(s.projectiles.shootable(PLAYER_TARGET).len(), 1);
    assert!(as_seen(&mut s, view_tick).is_empty());
}

/// A rocket of the other player's, launched ahead from `from` metres before the eye at what he saw at `view_tick`.
fn his_rocket(s: &mut PlaySession, view_tick: u32, from: f32) -> ProjectileId {
    let camera = s.aim_camera();
    s.with_rewound_world(view_tick, |world| {
        world.projectiles.spawn(ProjectileSpawn {
            class: test_projectile(50.0, SPEED),
            position: camera.position + camera.forward() * from,
            direction: camera.forward(),
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: PLAYER_TARGET,
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        })
    })
}

/// T08-195: for its first second it met nothing that moves but what can be hurt, and flew through a shut door.
#[test]
fn a_remote_rocket_stops_at_a_shut_door() {
    for ticks_ago in [0, 5, 20] {
        let mut s = team();
        let camera = s.aim_camera();
        let start = camera.position + camera.forward();
        let door = camera.position + camera.forward() * 5.0 - Vec3::Y * 2.0;
        let half = Vec3::new(2.0, 2.0, 2.0);
        s.gameplay
            .test_add_sliding_door(EntityId::from_u64(9_000), door, half, 4.0);
        for _ in 0..25 {
            s.step_seats(&[], DT);
        }
        let seen = s.net_tick() - ticks_ago;
        let id = his_rocket(&mut s, seen, 1.0);
        let mut way = 0.0;
        for _ in 0..30 {
            s.step_seats(&[], DT);
            if !s.projectiles.is_alive(id) {
                break;
            }
            way = (live(&s, id) - start).length();
        }
        assert!(
            (0.5..3.0).contains(&way),
            "{ticks_ago} ticks: it got {way} m far, the door is at 2 m"
        );
    }
}

/// T08-195: after its first tick of flight a missile meets what its shooter's screen showed a tick after the shot.
#[test]
fn a_remote_rocket_ages_with_the_picture_of_its_shooter() {
    let mut s = team();
    for _ in 0..10 {
        s.step_seats(&[], DT);
    }
    let camera = s.aim_camera();
    let ahead = |m: f32| camera.position + camera.forward() * m;
    // The foe stands far off, and was on the way of the rocket at the tick after the shot alone.
    let record = ss2_sim::Record {
        placement: Some(ss2_sim::Transform::from_translation(
            (ahead(8.0) + camera.rotation * Vec3::X * 6.0).to_array(),
        )),
        ..ss2_sim::Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", ss2_sim::RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_slHealth",
        ss2_sim::RecordValue::Int(1000),
    )
    .member(
        "SPuppetEntity",
        "en_slHealthMax",
        ss2_sim::RecordValue::Int(1000),
    );
    let foe = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    let body = s.gameplay.puppet(foe).unwrap().collider_id();
    let now = s.net_tick();
    let seen = now - 5;
    for (tick, past) in &mut s.lag_history.ring {
        let mut there = s.gameplay.loose_colliders();
        for c in there.iter_mut().filter(|c| c.id == body) {
            c.position = ahead(if *tick == seen + 1 { 2.7 } else { -50.0 });
        }
        *past = Past::new(there, s.physics.moving());
    }
    let id = his_rocket(&mut s, seen, 2.0);
    s.step_seats(&[], DT);
    assert!(!s.projectiles.is_alive(id), "it met the tick before");
}
