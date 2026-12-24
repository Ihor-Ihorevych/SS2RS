use ss2_core::math::Vec3;
use ss2_format_mat::{
    BodyOverride, MOVING_ANY, MovingAnimation, MovingAnimationScheme, PoseTransition, SchemeRef,
};

use super::*;
use crate::model_clips::{BlastEvent, BlastKind, Clip};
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
        // As in `Player.mas`: a weapon's own run is for a ready player and takes no override.
        readiness: if tools.is_empty() { ANY } else { 1 },
        shield: -1,
        emotion: ANY,
        no_body: !tools.is_empty(),
    }
}

const COLT_R: &str = "PlayerWeapon_Colt_R";
const COLT_L: &str = "PlayerWeapon_Colt_L";

fn body_override(id: &str, tools: &[&str], pose: i32) -> BodyOverride {
    BodyOverride {
        animation: id.into(),
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
        pose,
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
            record(
                "Run_2Hands_IdleFight",
                pose::STAND,
                direction::FORWARD,
                speed::FAST,
                &[COLT_L, COLT_R],
            ),
            record("Idle", pose::STAND, direction::NOT_MOVING, speed::IDLE, &[]),
            record("Swim", pose::SWIM, ANY, ANY, &[]),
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
        bodies: vec![
            body_override("Body_2Hands_IdleFight", &[COLT_R, COLT_L], ANY),
            body_override("Body_Swim_2ColtsPose", &[COLT_R, COLT_L], pose::SWIM),
            body_override("Body_Idle", &[], ANY),
        ],
        transitions: vec![
            transition("JumpStart", pose::STAND, AIR_POSE),
            transition("JumpEnd", AIR_POSE, pose::STAND),
            PoseTransition {
                direction: direction::BACKWARD,
                ..transition("Knockdown_Back", ANY, pose::KNOCKED_OUT)
            },
            PoseTransition {
                direction: direction::FORWARD,
                ..transition("Knockdown_Front", ANY, pose::KNOCKED_OUT)
            },
        ],
        base: SchemeRef::None,
    };
    let mut clips: Vec<Clip> = [
        ("Run_Minigun", 0.7),
        ("Run_2Hands_IdleFight", 0.73),
        ("Idle", 3.2),
        ("Swim", 1.0),
        ("Run", 0.6),
        ("StrafeRunLeft", 0.7),
        ("BackPedalRun", 0.7),
        ("FlyPose", 0.1),
        ("JumpStart", 0.2),
        ("JumpEnd", 0.6),
        ("Knockdown_Back", 1.5),
        ("Knockdown_Front", 1.5),
        ("Body_2Hands_IdleFight", 0.0667),
        ("Body_Swim_2ColtsPose", 0.1),
        ("Body_Idle", 2.7),
    ]
    .into_iter()
    .map(|(n, s)| Clip::plain(n, s))
    .collect();
    // The Colt's draw, as the retail clip has it: the draw-tool event at 0.033 s, for 0.1 s,
    // and the store event of the clip played backwards.
    let event = |kind| BlastEvent {
        first_pass_only: false,
        kind,
        id: String::new(),
        seconds: 0.0333,
        period: 0.1,
        places: Vec::new(),
    };
    clips.push(Clip {
        blasts: vec![
            event(BlastKind::DrawTool),
            event(BlastKind::StoreToolBackwards),
        ],
        ..Clip::plain("Body_ColtActivate_R", 0.3667)
    });
    let clips = ModelClips::with_full_clips(clips).with_moving_schemes(vec![scheme]);
    BodyAnimation::with_clips(clips, 2.5)
}

fn motion(velocity: Vec3, pose: i32, tools: &[&str]) -> BodyMotion {
    BodyMotion {
        fell: None,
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

#[test]
fn the_arms_hold_the_colts_over_any_walk_but_their_own_run() {
    let mut b = body();
    let colts = [COLT_R, COLT_L];
    b.update(&motion(Vec3::ZERO, pose::STAND, &colts), 0.05);
    assert_eq!(b.clip().map(|c| c.0), Some("Idle"));
    assert_eq!(b.body_clip().map(|c| c.0), Some("Body_2Hands_IdleFight"));
    // The two Colts' own run has its arms up already: no override.
    b.update(
        &motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &colts),
        0.05,
    );
    assert_eq!(b.clip().map(|c| c.0), Some("Run_2Hands_IdleFight"));
    assert_eq!(b.body_clip(), None);
    // Strafing: the legs strafe, the arms keep the guns up.
    b.update(
        &motion(Vec3::new(-8.0, 0.0, 0.0), pose::STAND, &colts),
        0.05,
    );
    assert_eq!(b.clip().map(|c| c.0), Some("StrafeRunLeft"));
    assert_eq!(b.body_clip().map(|c| c.0), Some("Body_2Hands_IdleFight"));
    // Swimming: the swimming pose of the arms beats the standing one.
    b.update(&motion(Vec3::ZERO, pose::SWIM, &colts), 0.05);
    assert_eq!(b.body_clip().map(|c| c.0), Some("Body_Swim_2ColtsPose"));
    // Empty hands: the relaxed arms.
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    assert_eq!(b.body_clip().map(|c| c.0), Some("Body_Idle"));
}

#[test]
fn the_override_loops_and_restarts_with_the_legs() {
    let mut b = body();
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 1.0);
    let (_, at) = b.body_clip().unwrap();
    assert!((at - 1.0).abs() < 1e-4, "{at}");
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 2.0);
    let (_, at) = b.body_clip().unwrap();
    assert!((at - 0.3).abs() < 1e-3, "wraps at the clip's length: {at}");
    // The legs start to run: the override starts again with them.
    b.update(&motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &[]), 0.05);
    assert_eq!(b.body_clip(), Some(("Body_Idle", 0.0)));
}

fn colt(blend: bool) -> DrawnTool {
    DrawnTool {
        path: "Content/SeriousSam2/Databases/Tools/PlayerWeapon_Colt_R.ctl".into(),
        draw: "Body_ColtActivate_R".into(),
        blend,
        store: String::new(),
        store_blend: blend,
        limb: "RightHand".into(),
    }
}

#[test]
fn a_drawn_colt_plays_its_draw_and_grows_from_its_event() {
    let mut b = body();
    let tool = colt(true);
    b.hold(std::slice::from_ref(&tool), false);
    assert_eq!(b.tool_size(&tool.path), 0.0);
    let actions = b.actions();
    assert_eq!(actions.len(), 1);
    assert_eq!((actions[0].0, actions[0].2), ("Body_ColtActivate_R", 0.0));
    let walk = motion(Vec3::ZERO, pose::STAND, &[COLT_R]);
    b.update(&walk, 0.0833);
    // 0.05 s past the event of 0.1 s: half grown; blended in over the 0.2 s lerp.
    assert!((b.tool_size(&tool.path) - 0.5).abs() < 1e-3);
    assert!((b.actions()[0].2 - 0.0833 / DEFAULT_LERP).abs() < 1e-4);
    b.update(&walk, 0.3);
    assert_eq!(b.tool_size(&tool.path), 1.0);
    // Played once: held at its end while it fades out over the lerp time, then gone.
    let (_, at, weight) = b.actions()[0];
    assert!((at - 0.3667).abs() < 1e-4);
    assert!(weight < 1.0 && weight > 0.0, "{weight}");
    b.update(&walk, 0.3);
    assert!(b.actions().is_empty());
    // The same tool again: nothing new.
    b.hold(std::slice::from_ref(&tool), false);
    assert!(b.actions().is_empty());
    // Gone from the hand at once.
    b.hold(&[], false);
    assert_eq!(
        b.tool_size(&tool.path),
        1.0,
        "a tool not held is not shrunk"
    );
}

#[test]
fn a_grab_term_plays_its_clip_once_and_a_missing_one_plays_nothing() {
    let mut b = body();
    b.play_term("Body_ColtActivate_R");
    let actions = b.actions();
    assert_eq!(actions.len(), 1);
    assert_eq!((actions[0].0, actions[0].1), ("Body_ColtActivate_R", 0.0));
    // The same clip again restarts it rather than stacking.
    b.play_term("Body_ColtActivate_R");
    assert_eq!(b.actions().len(), 1);
    // A term the model has no clip for plays nothing (the original checks the animation exists).
    let mut b = body();
    b.play_term("ObjectGrab");
    assert!(b.actions().is_empty());
}

#[test]
fn tools_there_at_the_start_or_without_a_clip_show_at_once() {
    let mut b = body();
    b.hold(&[colt(false)], true);
    assert!(b.actions().is_empty());
    assert_eq!(b.tool_size(&colt(false).path), 1.0);
    let mut b = body();
    let flamer = DrawnTool {
        path: "PlayerWeapon_Flamer_R.ctl".into(),
        draw: String::new(),
        ..colt(true)
    };
    b.hold(std::slice::from_ref(&flamer), false);
    assert!(b.actions().is_empty());
    assert_eq!(b.tool_size(&flamer.path), 1.0);
    // Without blending the draw is in at once.
    let mut b = body();
    b.hold(&[colt(false)], false);
    assert_eq!(b.actions()[0].2, 1.0);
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
    let right_path = right.unwrap();
    let ids = [tool_id(&right_path), tool_id(&left.unwrap())];
    let tools: Vec<&str> = ids.iter().map(String::as_str).collect();
    b.update(
        &motion(Vec3::new(0.0, 0.0, -8.0), pose::STAND, &tools),
        0.05,
    );
    assert_eq!(b.clip().map(|c| c.0), Some("Run_2Hands_IdleFight"));
    assert_eq!(b.body_clip(), None);
    // Standing, the arms hold the two Colts up over the biped idle.
    b.update(&motion(Vec3::ZERO, pose::STAND, &tools), 0.05);
    assert_eq!(b.body_clip().map(|c| c.0), Some("Body_2Hands_IdleFight"));
    // The Colt's draw plays and the Colt grows from its event.
    let path = right_path.clone();
    b.hold(
        &[DrawnTool {
            path: path.clone(),
            ..colt(true)
        }],
        false,
    );
    assert_eq!(
        b.actions().first().map(|a| a.0),
        Some("Body_ColtActivate_R")
    );
    assert_eq!(b.tool_size(&path), 0.0);
    // Put away once it shows: his draw clip has the store event of the backwards play.
    b.update(&motion(Vec3::ZERO, pose::STAND, &tools), 1.0);
    b.hold(&[], false);
    assert_eq!(b.tool_size(&path), 1.0);
    let actions = b.actions();
    assert_eq!(actions.first().map(|a| a.0), Some("Body_ColtActivate_R"));
    assert!(actions[0].1 > 0.3, "from the clip's end");
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 2.0);
    assert_eq!(b.shown_tools().count(), 0);
}

#[test]
fn a_dead_player_falls_the_way_the_blow_threw_him_and_stays_down_until_he_is_back() {
    let mut b = body();
    b.update(&motion(Vec3::ZERO, pose::STAND, &[COLT_R, COLT_L]), 0.05);
    let dead = |fell| BodyMotion {
        fell: Some(fell),
        ..motion(Vec3::ZERO, pose::STAND, &[])
    };
    b.update(&dead(direction::BACKWARD), 0.05);
    assert!(b.falls());
    assert_eq!(b.clip(), Some(("Knockdown_Back", 0.0)));
    assert_eq!(b.body_clip(), None, "the arms fall with him");
    for _ in 0..100 {
        b.update(&dead(direction::BACKWARD), 0.05);
    }
    assert_eq!(b.clip(), Some(("Knockdown_Back", 1.5)));
    b.update(&motion(Vec3::ZERO, pose::STAND, &[]), 0.05);
    assert!(!b.falls());
    assert_eq!(b.clip().map(|c| c.0), Some("Idle"));
    b.update(&dead(direction::FORWARD), 0.05);
    assert_eq!(b.clip(), Some(("Knockdown_Front", 0.0)));
}

/// Another tool for the Colt's hand, drawn by the same clip.
fn uzi() -> DrawnTool {
    DrawnTool {
        path: "Content/SeriousSam2/Databases/Tools/PlayerWeapon_Uzi_R.ctl".into(),
        ..colt(false)
    }
}

#[test]
fn a_tool_is_put_away_backwards_before_the_next_one_of_its_hand_is_drawn() {
    let mut b = body();
    let (colt, uzi) = (colt(false), uzi());
    let walk = motion(Vec3::ZERO, pose::STAND, &[COLT_R]);
    b.hold(std::slice::from_ref(&colt), true);
    b.hold(std::slice::from_ref(&uzi), false);
    // The Colt's draw clip from its end; the Uzi waits for the hand.
    assert_eq!(b.actions(), vec![("Body_ColtActivate_R", 0.3667, 1.0)]);
    assert_eq!(
        (b.tool_size(&colt.path), b.tool_size(&uzi.path)),
        (1.0, 0.0)
    );
    assert_eq!(b.shown_tools().collect::<Vec<_>>(), [colt.path.as_str()]);
    // Backwards, the store event comes 0.3334 s in: half shrunk 0.05 s after it.
    b.update(&walk, 0.3834);
    assert!((b.tool_size(&colt.path) - 0.5).abs() < 1e-3);
    assert_eq!(b.tool_size(&uzi.path), 0.0);
    b.update(&walk, 0.06);
    assert_eq!(b.shown_tools().collect::<Vec<_>>(), [uzi.path.as_str()]);
    let drawn: Vec<_> = b.actions().iter().map(|a| a.1).collect();
    assert_eq!(drawn, [0.0], "the Uzi's draw, forwards from its start");
    b.update(&walk, 0.2);
    assert_eq!(b.tool_size(&uzi.path), 1.0);
}

#[test]
fn a_tool_without_a_store_event_goes_at_once_and_a_dead_man_stores_nothing() {
    let mut b = body();
    let mut bare = colt(false);
    bare.draw = String::new();
    b.hold(std::slice::from_ref(&bare), true);
    let uzi = uzi();
    b.hold(std::slice::from_ref(&uzi), false);
    assert_eq!(b.shown_tools().collect::<Vec<_>>(), [uzi.path.as_str()]);
    b.hold(&[], false);
    let mut dead = motion(Vec3::ZERO, pose::STAND, &[]);
    dead.fell = Some(0);
    b.update(&dead, 0.05);
    assert_eq!(b.shown_tools().count(), 0);
}

#[test]
fn a_change_of_mind_stores_the_first_tool_to_the_end_and_draws_it_again() {
    let mut b = body();
    let (colt, uzi) = (colt(false), uzi());
    let walk = motion(Vec3::ZERO, pose::STAND, &[COLT_R]);
    b.hold(std::slice::from_ref(&colt), true);
    b.hold(std::slice::from_ref(&uzi), false);
    b.update(&walk, 0.1);
    b.hold(std::slice::from_ref(&colt), false);
    assert_eq!(b.tool_size(&colt.path), 1.0, "still on its way out");
    b.update(&walk, 0.4);
    assert_eq!(b.shown_tools().collect::<Vec<_>>(), [colt.path.as_str()]);
    assert_eq!(b.tool_size(&colt.path), 0.0, "and drawn anew");
    assert_eq!(
        b.tool_size(&uzi.path),
        1.0,
        "the Uzi was never wanted any more"
    );
}

#[test]
fn a_tool_switched_away_while_it_is_drawn_is_drawn_to_the_end_first() {
    let mut b = body();
    let (colt, uzi) = (colt(false), uzi());
    let walk = motion(Vec3::ZERO, pose::STAND, &[COLT_R]);
    b.hold(std::slice::from_ref(&colt), false);
    b.hold(std::slice::from_ref(&uzi), false);
    assert_eq!(b.actions()[0].1, 0.0, "still the draw, forwards");
    b.update(&walk, 0.0833);
    assert!((b.tool_size(&colt.path) - 0.5).abs() < 1e-3);
    assert_eq!(b.tool_size(&uzi.path), 0.0);
    b.update(&walk, 0.1);
    assert_eq!(b.actions()[0].1, 0.3667, "now it goes back");
}

#[test]
fn a_weapon_taken_from_a_body_already_down_is_gone() {
    let mut b = body();
    b.hold(&[colt(false)], true);
    let mut dead = motion(Vec3::ZERO, pose::STAND, &[]);
    dead.fell = Some(0);
    b.update(&dead, 0.05);
    b.hold(&[], false);
    assert_eq!(b.shown_tools().count(), 0);
    assert!(b.actions().is_empty());
}
