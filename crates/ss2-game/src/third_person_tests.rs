use ss2_core::math::Vec3;
use ss2_format_mat::{
    MOVING_ANY, MovingAnimation, MovingAnimationScheme, PoseTransition, SchemeRef,
};

use super::*;
use crate::moving_anim::{direction, speed};

const ANY: i32 = MOVING_ANY;

#[test]
fn the_players_camera_is_four_metres_back_and_1_424_up() {
    let cameras = PlayerCameras::default();
    let forward = Vec3::NEG_Z;
    let (target, camera) = cameras.place(Vec3::new(1.0, 2.0, 3.0), forward, 0.0);
    assert!((target - Vec3::new(1.0, 3.424, 3.0)).length() < 1e-5);
    assert!((camera - Vec3::new(1.0, 3.424, 7.0)).length() < 1e-5);
    // Looking down, it is pulled back along the whole look, so it rises.
    let down = (-30.0_f32).to_radians();
    let look = Vec3::new(0.0, down.sin(), -down.cos());
    let (_, camera) = cameras.place(Vec3::ZERO, look, down);
    assert!((camera.y - (1.424 + 2.0)).abs() < 1e-4);
}

#[test]
fn the_wide_camera_follows_its_graphs() {
    let camera = RideCamera::named("3rdPersonCamera");
    assert!((camera.behind_at(0.0) - 1.0252).abs() < 1e-3);
    assert!((camera.behind_at(30.0_f32.to_radians()) - 0.4).abs() < 1e-4);
    assert!((camera.above_at(90.0_f32.to_radians()) - 1.5).abs() < 1e-4);
    assert_eq!(camera.max_pitch, 70.0_f32.to_radians());
}

#[test]
fn a_wall_pulls_the_camera_in_at_once_and_it_eases_back_out() {
    // Clear: a third of the way a second, up to all of it.
    assert!((pulled_in(0.5, None, 0.3) - 0.6).abs() < 1e-6);
    assert_eq!(pulled_in(0.95, None, 0.3), 1.0);
    // A wall nearer than the camera: at once.
    assert_eq!(pulled_in(1.0, Some(0.25), 0.05), 0.25);
    // A wall further than the camera: it eases out up to the wall, not past it.
    assert!((pulled_in(0.25, Some(0.8), 0.3) - 0.35).abs() < 1e-6);
    assert_eq!(pulled_in(0.75, Some(0.8), 0.3), 0.8);
}

#[test]
fn the_eye_turns_to_the_point_aimed_at() {
    let eye = Vec3::new(0.0, 1.7, 0.0);
    let up = aim_pitch(eye, Vec3::new(0.0, 11.7, -10.0)).unwrap();
    assert!((up - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    assert_eq!(aim_pitch(eye, eye), None);
}

#[test]
fn a_tool_is_known_by_its_file_stem() {
    assert_eq!(
        tool_id("Content/SeriousSam2/Databases/Tools/PlayerWeapon_Colt_R.ctl"),
        "PlayerWeapon_Colt_R"
    );
    assert_eq!(tool_id("x\\PlayerWeapon_Uzi_L.ctl"), "PlayerWeapon_Uzi_L");
}

#[test]
fn the_body_pose_follows_the_walker() {
    assert_eq!(body_pose(false, false, false, false), pose::STAND);
    assert_eq!(body_pose(true, false, false, false), 1);
    assert_eq!(body_pose(false, false, false, true), AIR_POSE);
    assert_eq!(body_pose(false, true, false, true), pose::SWIM);
    assert_eq!(body_pose(false, false, true, false), 2);
}

fn record(id: &str, pose: i32, direction: i32, speed: i32, tools: &[&str]) -> MovingAnimation {
    MovingAnimation {
        animation: id.into(),
        term: false,
        nominal: if speed == speed::IDLE { -1.0 } else { 4.0 },
        reverse: false,
        pose,
        direction,
        speed,
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
        readiness: ANY,
        shield: -1,
        emotion: ANY,
    }
}

fn transition(id: &str, from: i32, to: i32) -> PoseTransition {
    PoseTransition {
        animation: id.into(),
        reverse: false,
        from,
        to,
        direction: ANY,
        speed: ANY,
        tools: Vec::new(),
        readiness: ANY,
        shield: -1,
        emotion: ANY,
    }
}

/// A small part of the player's scheme (its records as the retail model has them).
fn body() -> BodyAnimation {
    let scheme = MovingAnimationScheme {
        animations: vec![
            record(
                "Run_Minigun",
                pose::STAND,
                direction::FORWARD,
                speed::FAST,
                &["PlayerWeapon_MiniGun_R"],
            ),
            record("Idle", pose::STAND, direction::NOT_MOVING, speed::IDLE, &[]),
            record("Run", pose::STAND, ANY, speed::FAST, &[]),
            record(
                "StrafeRunLeft",
                pose::STAND,
                direction::LEFT,
                speed::FAST,
                &[],
            ),
            record(
                "BackPedalRun",
                pose::STAND,
                direction::BACKWARD,
                speed::FAST,
                &[],
            ),
            record("FlyPose", AIR_POSE, ANY, ANY, &[]),
        ],
        transitions: vec![
            transition("JumpStart", pose::STAND, AIR_POSE),
            transition("JumpEnd", AIR_POSE, pose::STAND),
        ],
        base: SchemeRef::None,
    };
    let clips = ModelClips::with_clips(
        [
            ("Run_Minigun", 0.7),
            ("Idle", 3.2),
            ("Run", 0.6),
            ("StrafeRunLeft", 0.7),
            ("BackPedalRun", 0.7),
            ("FlyPose", 0.1),
            ("JumpStart", 0.2),
            ("JumpEnd", 0.6),
        ]
        .map(|(n, s)| (n.to_string(), s)),
    )
    .with_moving_schemes(vec![scheme]);
    BodyAnimation::with_clips(clips, 2.5)
}

fn motion(velocity: Vec3, pose: i32, tools: &[&str]) -> BodyMotion {
    BodyMotion {
        velocity,
        yaw: 0.0,
        pose,
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
    }
}

#[test]
fn sam_runs_strafes_and_backpedals_by_the_scheme() {
    let mut b = body();
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("Idle"));
    b.update(&motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("Run"));
    // Yaw 0 faces -Z: moving towards -X is a walk to the left.
    b.update(&motion(Vec3::new(-8.0, 0.0, 0.0), pose::STAND, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("StrafeRunLeft"));
    b.update(&motion(Vec3::new(0.0, 0.0, 8.0), pose::STAND, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("BackPedalRun"));
}

#[test]
fn the_weapon_in_hand_chooses_the_run() {
    let mut b = body();
    let minigun = ["PlayerWeapon_MiniGun_R"];
    b.update(
        &motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &minigun),
        0.05,
    );
    assert_eq!(b.clip().map(|c| c.0), Some("Run_Minigun"));
}

#[test]
fn a_jump_plays_its_start_then_the_air_pose_then_its_end() {
    let mut b = body();
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    b.update(&motion(Vec3::Y * 5.0, AIR_POSE, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("JumpStart"));
    b.update(&motion(Vec3::Y * 4.0, AIR_POSE, &[]), 0.1);
    assert_eq!(b.clip().map(|c| c.0), Some("JumpStart"));
    b.update(&motion(Vec3::Y * 3.0, AIR_POSE, &[]), 0.2);
    assert_eq!(b.clip().map(|c| c.0), Some("FlyPose"));
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("JumpEnd"));
    for _ in 0..20 {
        b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    }
    assert_eq!(b.clip().map(|c| c.0), Some("Idle"));
}

/// The retail player's file: its camera, its weapons' tools and its body (data-gated).
#[test]
fn the_retail_players_camera_tools_and_body() {
    let dir = ss2_testkit::require_game_data!();
    let Ok(vfs) = ss2_vfs::mount_install(&dir) else {
        return;
    };
    let cameras = PlayerCameras::read(&vfs, PLAYER_PARAMS);
    assert_eq!(cameras, PlayerCameras::default());
    let (right, left) = weapon_tools(&vfs, 12);
    assert_eq!(
        right.as_deref().map(tool_id).as_deref(),
        Some("PlayerWeapon_Colt_R")
    );
    assert_eq!(
        left.as_deref().map(tool_id).as_deref(),
        Some("PlayerWeapon_Colt_L")
    );
    let mut b = BodyAnimation::load(&vfs, PLAYER_MODEL, PLAYER_PARAMS).expect("Sam's body");
    let colt = [tool_id(&right.unwrap()), tool_id(&left.unwrap())];
    let tools: Vec<&str> = colt.iter().map(String::as_str).collect();
    b.update(
        &motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &tools),
        0.05,
    );
    assert_eq!(b.clip().map(|c| c.0), Some("Run_2Hands_IdleFight"));
}
