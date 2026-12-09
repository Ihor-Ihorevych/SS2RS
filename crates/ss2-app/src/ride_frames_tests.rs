//! T09-162, data-gated: the player gets into the level's rides with the use key, drives them,
//! shoots from them and gets out, on `1_4_approachingcity` as the app plays it. `SS2_FRAMES_OUT`
//! keeps the pictures.

use ss2_core::math::Vec3;
use ss2_game::play::PlayInput;
use ss2_game::rides::RideKind;
use ss2_sim::EntityId;

use super::fight_frames::Stage;

const KLEER: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep";

fn position(stage: &Stage, id: EntityId) -> Vec3 {
    stage
        .session
        .gameplay()
        .puppet(id)
        .expect("a puppet")
        .position
}

/// A Kleer that outlives the guns. A puppet gets its health from its parameter file, whatever
/// its record says, so it is set afterwards.
fn tough_kleer(stage: &mut Stage, id: u32, at: Vec3) -> EntityId {
    let kleer = stage.puppet(id, KLEER, at, 100_000);
    let world = stage.session.gameplay_mut();
    world.puppet_mut(kleer).expect("a puppet").health = 100_000.0;
    kleer
}

/// Stand at the ride's enter side, look at its seat and press use.
fn get_in(stage: &mut Stage, ride: EntityId) {
    let world = stage.session.gameplay();
    let profile = world.ride_profile(ride).expect("a ride");
    let seat = world.ride_point(ride, profile.seats[0].at).unwrap();
    let beside = world.exit_point(ride, 0).unwrap();
    let out = Vec3::new(beside.x - seat.x, 0.0, beside.z - seat.z).normalize_or(Vec3::X);
    // From further out when the enter point is inside the ride's own body.
    for step in [0.5_f32, 1.0, 2.0, 3.0] {
        stage.session.teleport(beside + out * step + Vec3::Y * 0.2);
        stage.run(0.3, beside);
        let eye = stage.session.camera().position;
        stage.aim(seat - eye);
        stage.tick(
            &PlayInput {
                use_object: true,
                ..PlayInput::default()
            },
            eye,
        );
        if stage.session.riding() == Some(ride) {
            return;
        }
    }
    panic!("the use key did not get into {ride:?}");
}

/// Turn until the ride camera's middle is on `target`.
fn aim_from_ride(stage: &mut Stage, target: Vec3) {
    for _ in 0..6 {
        let from = stage.session.rendered_camera(16.0 / 9.0).position;
        stage.aim(target - from);
    }
}

fn shot(stage: &mut Stage, name: &str) {
    let camera = stage.session.rendered_camera(16.0 / 9.0);
    stage.picture(&camera, name, true);
}

fn hold(stage: &mut Stage, input: &PlayInput, seconds: f32) {
    for _ in 0..(seconds * 60.0) as u32 {
        let eye = stage.session.camera().position;
        stage.tick(input, eye);
    }
}

#[test]
fn rides_are_boarded_driven_and_fired_on_a_real_level() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_4_approachingcity") else {
        return;
    };
    stage.run(1.0, Vec3::ZERO);
    let start = stage.session.feet();
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    let use_key = PlayInput {
        use_object: true,
        ..PlayInput::default()
    };

    // The level's own machine gun turret.
    let world = stage.session.gameplay();
    let turret = world
        .rides()
        .find(|&id| {
            matches!(
                world.ride_profile(id).map(|p| p.kind),
                Some(RideKind::Turret { .. })
            )
        })
        .expect("a turret in the level");
    get_in(&mut stage, turret);
    let at = position(&stage, turret);
    let forward = stage.session.camera().forward();
    let ahead = at + Vec3::new(forward.x, 0.0, forward.z).normalize() * 10.0;
    let kleer = tough_kleer(&mut stage, 900_001, ahead);
    let chest = position(&stage, kleer) + Vec3::Y;
    aim_from_ride(&mut stage, chest);
    hold(&mut stage, &fire, 0.5);
    let chest = position(&stage, kleer) + Vec3::Y;
    aim_from_ride(&mut stage, chest);
    hold(&mut stage, &fire, 0.5);
    let health = stage.session.gameplay().puppet(kleer).unwrap().health;
    println!("turret at {at}: the Kleer's health is {health}");
    shot(&mut stage, "turret");
    assert!(health < 100_000.0, "the turret's bullets hit");
    assert_eq!(position(&stage, turret), at, "a turret does not move");
    hold(&mut stage, &use_key, 1.0 / 60.0);
    assert_eq!(stage.session.riding(), None);

    // A hover fighter and a rolling ball set down at the level's start.
    for (id, name, params) in [
        (900_002, "hoverfighter", "HoverFighter"),
        (900_003, "rollingball", "RollingBall_Player"),
    ] {
        let path = format!("Content/SeriousSam2/Databases/Puppets/Vehicles/{params}.ep");
        let (way, _) = stage
            .open_heading(0.0, 20.0, 80.0)
            .expect("an open way from the start");
        let ride = stage.puppet(id, &path, start + way * 5.0, 500);
        stage.run(0.5, start);
        get_in(&mut stage, ride);
        let from = position(&stage, ride);
        stage.aim(Vec3::new(way.x, -0.1, way.z));
        hold(
            &mut stage,
            &PlayInput {
                movement: Vec3::Z,
                ..PlayInput::default()
            },
            1.5,
        );
        let to = position(&stage, ride);
        println!("{name}: drove {:.1} m", (to - from).length());
        assert!((to - from).length() > 4.0, "{name} drives");
        assert!(
            (to.y - from.y).abs() < 3.0,
            "{name} stays on the ground: {from} {to}"
        );
        if name == "hoverfighter" {
            let ahead = to + Vec3::new(way.x, 0.0, way.z).normalize() * 8.0;
            let kleer = tough_kleer(&mut stage, 900_004, ahead);
            let chest = position(&stage, kleer) + Vec3::Y;
            aim_from_ride(&mut stage, chest);
            hold(&mut stage, &fire, 0.5);
            shot(&mut stage, name);
            hold(&mut stage, &fire, 0.5);
            let health = stage.session.gameplay().puppet(kleer).unwrap().health;
            println!("{name}: the Kleer's health is {health}");
            assert!(health < 100_000.0, "the hover fighter's plasma hits");
        } else {
            shot(&mut stage, name);
        }
        hold(&mut stage, &use_key, 1.0 / 60.0);
        assert_eq!(stage.session.riding(), None, "{name} is left");
        assert!((stage.session.feet() - position(&stage, ride)).length() < 6.0);
        stage.session.teleport(start);
        stage.run(0.3, start);
    }
}

/// T09-169, one frame: Sam gets onto a dinosaur on `1_1_jungle` and sits on it, seen from the
/// ride camera. `SS2_FRAMES_OUT` keeps the picture.
#[test]
fn sam_sits_on_a_dinosaur_of_the_jungle() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    stage.session.resolve_player_cameras(stage.game.vfs());
    stage.run(0.5, Vec3::ZERO);
    // The jungle's dinosaurs come later in the level: one is set down at the start.
    let start = stage.session.feet();
    let (way, _) = stage
        .open_heading(0.0, 20.0, 80.0)
        .expect("an open way from the start");
    let dino = stage.puppet(
        900_010,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/Dino_S.ep",
        start + way * 6.0,
        500,
    );
    stage.run(0.5, start);
    get_in(&mut stage, dino);
    let getting_on = stage.session.rider_pose().expect("on the way up");
    assert!(!getting_on.looping && getting_on.on < 1.0);
    hold(&mut stage, &PlayInput::default(), 2.0);
    let pose = stage.session.rider_pose().expect("sitting");
    println!("{pose:?}");
    assert!(pose.looping && pose.on == 1.0);
    assert!(pose.clip.is_some_and(|c| c.starts_with("Dino_Ride")));
    shot(&mut stage, "sam_on_dino_1_1");
    // And from its side, close.
    let mut side = stage.session.rendered_camera(16.0 / 9.0);
    let seat = position(&stage, dino) + Vec3::Y * 1.5;
    let right = side.right();
    side.position = seat + right * 4.0;
    side.rotation *= ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    stage.picture(&side, "sam_on_dino_1_1_side", false);
}
