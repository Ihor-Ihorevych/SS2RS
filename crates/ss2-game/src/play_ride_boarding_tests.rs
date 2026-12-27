//! T09-897: getting on and off a ride as the original shows it: the view glides, the climb turns the player and not his
//! mouse, and a rolling ball is climbed from the side he stands on.

use super::*;

/// How long the climb takes in these tests, seconds.
const CLIMB: f32 = 0.5;
/// The heading of the enter point of [`climbed_ride`]'s seat on the model: a quarter turn to the left.
const ENTER_YAW: f32 = std::f32::consts::FRAC_PI_2;

/// A ride whose seat is climbed from 2 m to its left, facing away from it.
fn climbed_ride() -> RideProfile {
    let step = |reversed| crate::rides::RideAnim {
        rider: "Ride".into(),
        ride: String::new(),
        lerp: true,
        reversed,
    };
    RideProfile {
        seats: vec![Seat {
            enter: Some(Vec3::new(-2.0, 0.0, 0.0)),
            enter_yaw: ENTER_YAW,
            entering: vec![step(false)],
            exiting: vec![step(true)],
            ..seat()
        }],
        ..session_profile()
    }
}

/// The test room with that ride, the player's model having the climb's clip.
fn climbing_session() -> (PlaySession, ss2_sim::EntityId) {
    let (mut s, ride) = session_with(climbed_ride());
    s.rider_clips = Some(clips());
    (s, ride)
}

fn clips() -> Arc<crate::model_clips::ModelClips> {
    Arc::new(crate::model_clips::ModelClips::with_clips([(
        "Ride".to_string(),
        CLIMB,
    )]))
}

fn still(s: &mut PlaySession, ticks: usize) {
    for _ in 0..ticks {
        s.update(&PlayInput::default(), DT);
    }
}

/// The heading of the drawn view.
fn view_yaw(s: &PlaySession) -> f32 {
    crate::turret::yaw_of(s.ride_view().rotation)
}

fn apart(a: f32, b: f32) -> f32 {
    crate::facing::wrap(a - b).abs()
}

#[test]
fn the_view_glides_onto_the_ride_and_off_it() {
    let (mut s, ride) = climbing_session();
    let eye = s
        .gameplay
        .exit_point(ride, 0)
        .map(|at| Vec3::new(at.x, s.camera().position.y, at.z))
        .unwrap();
    press_use(&mut s);
    // It starts at his eyes at the enter point, facing as that does.
    let start = s.ride_view().position;
    let there = s.ride_rig().unwrap().1;
    assert!(
        start.distance(eye) < 0.1 * eye.distance(there),
        "{start} {eye}"
    );
    assert!(apart(view_yaw(&s), ENTER_YAW) < 0.1, "{}", view_yaw(&s));
    // Half way after half the climb, and never in one jump.
    let mut last = start;
    let mut longest: f32 = 0.0;
    for tick in 1..=30 {
        still(&mut s, 1);
        let now = s.ride_view().position;
        longest = longest.max(now.distance(last));
        last = now;
        if tick == 14 {
            let middle = (eye + there) / 2.0;
            assert!(now.distance(middle) < 0.4, "{now} {middle}");
            assert!((view_yaw(&s) - ENTER_YAW / 2.0).abs() < 0.1);
        }
    }
    assert!(longest < eye.distance(there) / 20.0, "{longest}");
    // On the seat it is the ride's own camera, along the ride.
    assert_eq!(s.seated_ride(), Some(ride));
    assert!(last.distance(s.ride_rig().unwrap().1) < 0.05, "{last}");
    assert!(view_yaw(&s).abs() < 1e-3);

    // Off again: from there back to the enter point, and he goes on looking as that faces.
    press_use(&mut s);
    assert!(s.ride_view().position.distance(there) < 0.4);
    still(&mut s, 14);
    assert!(apart(view_yaw(&s), ENTER_YAW / 2.0) < 0.1);
    still(&mut s, 14);
    let before = s.ride_view().position;
    still(&mut s, 3);
    assert_eq!(s.riding(), None);
    assert!(
        apart(s.camera.yaw(), ENTER_YAW) < 1e-3,
        "{}",
        s.camera.yaw()
    );
    assert!(
        before.distance(s.camera().position) < 0.5,
        "{before} {}",
        s.camera().position
    );
}

#[test]
fn a_climbing_player_is_not_turned_by_his_mouse() {
    let (mut s, _) = climbing_session();
    press_use(&mut s);
    let mouse = PlayInput {
        look: Vec2::new(400.0, 150.0),
        ..PlayInput::default()
    };
    for _ in 0..10 {
        s.update(&mouse, DT);
    }
    assert!(s.camera.yaw().abs() < 1e-3 && s.camera.pitch().abs() < 1e-3);
    still(&mut s, 25);
    s.update(&mouse, DT);
    assert!(s.camera.yaw().abs() > 0.01, "seated, he looks round");
}

#[test]
fn the_vehicles_health_stands_in_only_while_he_sits() {
    let (mut s, ride) = climbing_session();
    assert_eq!(s.seated_ride(), None);
    press_use(&mut s);
    assert_eq!((s.riding(), s.seated_ride()), (Some(ride), None));
    still(&mut s, 32);
    assert_eq!(s.seated_ride(), Some(ride));
    press_use(&mut s);
    assert_eq!((s.riding(), s.seated_ride()), (Some(ride), None));
}

#[test]
fn a_rolling_ball_is_climbed_from_the_side_he_stands_on() {
    let mut profile = climbed_ride();
    if let RideKind::Ground(mobility) = &mut profile.kind {
        mobility.seat_follows_keys = true;
    }
    // The ball's enter point is behind its seat.
    profile.seats[0].enter = Some(Vec3::new(0.0, 0.0, 1.5));
    let (mut s, ride) = session_with(profile);
    s.rider_clips = Some(clips());
    let at = s.gameplay.puppet(ride).unwrap().position;
    s.gameplay.place_upright(ride, at, Some(2.0));
    let feet = s.feet();
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    // It lies ahead of him, along -z, and he climbs from his own side of it.
    assert!(body_yaw(&s, ride).abs() < 1e-3, "{}", body_yaw(&s, ride));
    let from = s.rider_pose().unwrap().off.0;
    let to_him = Vec3::new(feet.x - at.x, 0.0, feet.z - at.z).normalize();
    assert!((from - at).dot(to_him) > 1.4, "{from} {at}");
}

/// The same on a second player's own machine: his view glides, and he comes off facing as the enter point does.
#[test]
fn a_co_op_client_glides_too() {
    use crate::coop::{CoopReplica, NetInput, PlayerSlot};
    let seat = PlayerSlot(1);
    let (mut host, ride) = climbing_session();
    let (mut client, own) = climbing_session();
    client.become_replica(seat);
    host.seat_player(seat, "Second");
    host.as_seat(seat, |s| {
        s.rider_clips = Some(clips());
        assert!(s.enter_climbing(ride, 0));
        s.start_sequence(false);
    });
    tell(&mut host, &mut client, 1);
    assert_eq!((client.riding(), client.seated_ride()), (Some(own), None));
    let eye = client.gameplay.exit_point(own, 0).unwrap();
    let start = client.ride_view().position;
    assert!(
        Vec2::new(start.x - eye.x, start.z - eye.z).length() < 0.5,
        "{start} {eye}"
    );
    // As the app does it: his mouse turns his own view, which goes to the host with his keys.
    let mut tick = 1;
    let mut run = |host: &mut PlaySession, client: &mut PlaySession, ticks: u32, look: Vec2| {
        for _ in 0..ticks {
            tick += 1;
            let (yaw, pitch) = client.turn_view(look);
            let input = NetInput {
                yaw,
                pitch,
                ..NetInput::default()
            };
            client.predict(tick, &input, DT);
            host.as_seat(seat, |s| {
                s.camera.set_view(yaw, pitch);
                if s.riding().is_some() {
                    s.step_ride(&PlayInput::default(), DT);
                }
            });
            tell(host, client, tick);
        }
    };
    let mouse = Vec2::new(400.0, 0.0);
    run(&mut host, &mut client, 10, mouse);
    assert!(client.camera.yaw().abs() < 1e-3, "{}", client.camera.yaw());
    run(&mut host, &mut client, 25, Vec2::ZERO);
    assert_eq!(client.seated_ride(), Some(own));
    run(&mut host, &mut client, 1, mouse);
    assert!(client.camera.yaw().abs() > 0.01, "seated, he looks round");
    host.as_seat(seat, |s| s.start_sequence(true));
    run(&mut host, &mut client, 40, Vec2::ZERO);
    assert_eq!(client.riding(), None);
    // The ride went after his look a little while he sat.
    let turned = body_yaw(&host, ride);
    assert!(turned.abs() > 0.02 && apart(body_yaw(&client, own), turned) < 1e-3);
    assert!(
        apart(client.camera.yaw(), ENTER_YAW + turned) < 1e-3,
        "{} {turned}",
        client.camera.yaw()
    );
    let told = host.as_seat(seat, |s| s.camera.yaw()).unwrap();
    assert!(apart(told, client.camera.yaw()) < 1e-3, "{told}");
}
