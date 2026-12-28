//! What a ride, and a co-op guest's copy of a puppet, sound like as they move (T06-090).

use super::*;
use crate::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot};

/// How loud the moving sound of `ride` is, 0 to 1.
fn loudness(s: &PlaySession, ride: ss2_sim::EntityId) -> f32 {
    s.gameplay.puppet(ride).unwrap().moving_sound_ratio(5.0)
}

/// `ticks` whole ticks of the game with `keys` held.
fn drive(s: &mut PlaySession, keys: Vec3, ticks: usize) {
    let input = PlayInput {
        movement: keys,
        ..PlayInput::default()
    };
    for _ in 0..ticks {
        s.update(&input, DT);
    }
}

/// The engine of a hover craft is as loud as its rider asks for speed: at once with the key, against a wall too, and at
/// rest when he lets go, however fast it still goes.
#[test]
fn a_ridden_craft_sounds_as_its_rider_drives_it() {
    let (mut s, ride) = session_with(jet_craft());
    press_use(&mut s);
    s.physics = wide_floor();
    drive(&mut s, Vec3::ZERO, 30);
    assert_eq!(loudness(&s, ride), 0.0, "it stands");
    drive(&mut s, Vec3::Z, 2);
    assert_eq!(loudness(&s, ride), 1.0, "the key is down");
    drive(&mut s, Vec3::Z * 0.5, 60);
    assert!((loudness(&s, ride) - 0.5).abs() < 1e-3, "half a stick");
    drive(&mut s, Vec3::ZERO, 1);
    assert!(along(&s) > 5.0, "it still goes: {}", along(&s));
    assert_eq!(loudness(&s, ride), 0.0, "nothing is asked of it");
    // He gets off with the key down: the empty craft is quiet.
    drive(&mut s, Vec3::Z, 2);
    s.dismount();
    drive(&mut s, Vec3::ZERO, 1);
    assert_eq!(loudness(&s, ride), 0.0, "nobody drives it");
}

/// An aircraft's goes by the speed its rider asks for, in all three directions.
#[test]
fn a_flown_craft_sounds_as_its_rider_flies_it() {
    let (mut s, ride) = session_of(aircraft(None), "SAircraftCharacterEntity");
    press_use(&mut s);
    drive(&mut s, Vec3::ZERO, 2);
    assert_eq!(loudness(&s, ride), 0.0, "it hovers");
    drive(&mut s, Vec3::Y, 2);
    assert_eq!(loudness(&s, ride), 1.0, "it climbs");
    drive(&mut s, Vec3::ZERO, 1);
    assert_eq!(loudness(&s, ride), 0.0, "it hovers again");
}

/// A rolling ball's is its own rolling, all of it from half its top speed up, and fades out within 0.2 s in the air.
#[test]
fn a_ridden_ball_sounds_as_it_rolls_and_fades_in_the_air() {
    let mut profile = session_profile();
    let RideKind::Ground(mobility) = &mut profile.kind else {
        unreachable!()
    };
    mobility.jump = 20.0;
    mobility.ball_jump = Some(crate::hover::BallJump {
        jump: (10.0, 20.0),
        slope_cos: 60f32.to_radians().cos(),
    });
    let top = mobility.forward;
    let (mut s, ride) = session_with(profile);
    press_use(&mut s);
    s.physics = wide_floor();
    drive(&mut s, Vec3::ZERO, 60);
    assert!(loudness(&s, ride) < 0.01, "it lies still");
    drive(&mut s, Vec3::Z, 60);
    assert_eq!(loudness(&s, ride), 1.0, "it rolls");
    drive(&mut s, Vec3::ZERO, 1);
    let speed = s.drive.as_ref().unwrap().body.velocity.length();
    let rolls = (speed / (top * 0.5)).min(1.0);
    assert!((loudness(&s, ride) - rolls).abs() < 1e-3, "it rolls on");
    let jump = PlayInput {
        jump: true,
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    s.update(&jump, DT);
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    let half = loudness(&s, ride);
    assert!((0.3..0.7).contains(&half), "after 0.1 s: {half}");
    for _ in 0..10 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(loudness(&s, ride), 0.0, "off the ground");
}

/// A movement animation at `speed` metres a second, as a snapshot tells it.
fn running(speed: f32) -> crate::moving_anim::Locomotion {
    #[derive(serde::Serialize)]
    struct Told {
        class: Option<i32>,
        speed: f32,
    }
    let class = Some(crate::moving_anim::speed::FAST);
    let told = rmp_serde::to_vec_named(&Told { class, speed }).unwrap();
    rmp_serde::from_slice(&told).unwrap()
}

/// A co-op guest hears an enemy run (the scream of a Kamikaze, the hoofs of a Kleer) though its mover is the host's: by
/// the speed of the movement animation the host tells.
#[test]
fn a_guest_hears_the_host_s_enemies_run() {
    let (host, ride) = session();
    let (mut guest, own) = session();
    guest.become_replica(PlayerSlot(1));
    let tell = |guest: &mut PlaySession, speed| {
        let mut net = host.gameplay().replica_capture();
        let told = net.puppets.iter_mut().find(|p| p.id == ride).unwrap();
        told.locomotion = running(speed);
        guest.gameplay_mut().replica_apply(&net);
        guest.gameplay_mut().replica_advance(DT);
    };
    tell(&mut guest, 50.0);
    assert_eq!(loudness(&guest, own), 1.0, "it runs");
    tell(&mut guest, 0.0);
    assert_eq!(loudness(&guest, own), 0.0, "it stands");
}

/// What has no movement animation (the craft, most fliers) a guest hears by the way it is seen to go; one that its host
/// puts somewhere else has not gone there.
#[test]
fn a_guest_hears_a_craft_go_that_has_no_movement_animation() {
    let (_, ride) = session();
    let (mut guest, own) = session();
    guest.become_replica(PlayerSlot(1));
    let start = guest.gameplay.puppet(own).unwrap().position;
    let mut at = start;
    let mut go = |guest: &mut PlaySession, step: f32, ticks: usize| {
        for _ in 0..ticks {
            at.z -= step;
            let transform = ss2_core::math::Mat4::from_translation(at);
            assert!(
                guest
                    .gameplay_mut()
                    .replica_place_puppet(ride, at, transform)
            );
            guest.gameplay_mut().replica_advance(DT);
        }
    };
    go(&mut guest, 0.0, 30);
    assert_eq!(loudness(&guest, own), 0.0, "it stands");
    go(&mut guest, 40.0 * DT, 30);
    assert_eq!(loudness(&guest, own), 1.0, "it goes at 40 m/s");
    go(&mut guest, 0.0, 30);
    assert_eq!(loudness(&guest, own), 0.0, "it stands again");
    go(&mut guest, 300.0, 1);
    go(&mut guest, 0.0, 12);
    assert_eq!(loudness(&guest, own), 0.0, "it was put there");
}

/// The host's own guest in a ride: the host's world is told his keys.
#[test]
fn a_guest_s_ride_is_heard_on_the_host() {
    let seat = PlayerSlot(1);
    let (mut host, ride) = session_with(jet_craft());
    host.physics = wide_floor();
    host.seat_player(seat, "Second");
    host.as_seat(seat, |s| assert!(s.enter_ride(ride, 0)));
    let keys = NetInput {
        movement: [0, 0, 127],
        ..NetInput::default()
    };
    for _ in 0..30 {
        host.step(&[(seat, keys)], DT);
    }
    assert_eq!(loudness(&host, ride), 1.0);
}
