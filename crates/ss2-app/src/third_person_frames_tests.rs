//! T09-222, T09-223, data and GPU gated: the view behind Sam on `1_1_jungle` as the app draws it, his body and the
//! Colts in his hands, held up while he runs and flashing when they fire. `SS2_FRAMES_OUT` keeps the pictures.

use ss2_core::math::Vec3;
use ss2_game::play::PlayInput;

use super::fight_frames::{Stage, looking};
use crate::test_frames::differing_pixels;

#[test]
fn sam_is_seen_from_behind_on_a_real_level() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    stage.hands = (Some(12), Some(12));
    let eye = stage.session.camera().position;
    stage.run(0.5, eye);
    stage.tick(
        &PlayInput {
            toggle_view: true,
            ..PlayInput::default()
        },
        eye,
    );
    stage.run(0.5, eye);
    assert!(stage.session.renders_in_third_person());
    let camera = stage.session.rendered_camera(16.0 / 9.0);
    assert!(
        (camera.position - eye).length() > 1.0,
        "the camera is behind the eye"
    );
    let with = stage.picture(&camera, "third_person_1_1", false);
    // The same camera in the first person: no body.
    stage.tick(
        &PlayInput {
            toggle_view: true,
            ..PlayInput::default()
        },
        eye,
    );
    let without = stage.picture(&camera, "third_person_1_1_no_body", false);
    let changed = differing_pixels(&with, &without);
    assert!(changed > 2_000, "Sam covers {changed} pixels");
}

/// T04-164: each power-up changes how Sam and the guns in his hands look.
#[test]
fn a_power_up_is_seen_on_sam() {
    use ss2_game::items::PowerUpIndex::{Damage, Invisibility, Invulnerability, Speed};
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    stage.hands = (Some(12), Some(12));
    let eye = stage.session.camera().position;
    stage.run(0.5, eye);
    stage.tick(
        &PlayInput {
            toggle_view: true,
            ..PlayInput::default()
        },
        eye,
    );
    stage.run(0.5, eye);
    let camera = stage.session.rendered_camera(16.0 / 9.0);
    let plain = stage.picture(&camera, "power_up_none", true);
    for (name, active) in [
        ("invulnerability", vec![Invulnerability]),
        ("invisibility", vec![Invisibility]),
        ("damage", vec![Damage]),
        ("damage_invulnerability", vec![Invulnerability, Damage]),
        ("speed", vec![Speed]),
    ] {
        stage.power_ups = active;
        // The body is built with it, then its effect has a second to rise.
        let _ = stage.picture(&camera, &format!("power_up_{name}_start"), true);
        stage.run(1.0, eye);
        let picture = stage.picture(&camera, &format!("power_up_{name}"), true);
        let changed = differing_pixels(&picture, &plain);
        assert!(changed > 300, "{name} changes {changed} pixels");
    }
}

#[test]
fn sam_runs_with_the_colts_up_and_they_flash() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    stage.hands = (Some(12), Some(12));
    let eye = stage.session.camera().position;
    stage.run(0.5, eye);
    stage.tick(
        &PlayInput {
            toggle_view: true,
            ..PlayInput::default()
        },
        eye,
    );
    let step = |stage: &mut Stage, movement: Vec3, seconds: f32| {
        for _ in 0..(seconds / 0.02).round() as u32 {
            let eye = stage.session.camera().position;
            stage.tick(
                &PlayInput {
                    movement,
                    ..PlayInput::default()
                },
                eye,
            );
        }
    };
    // Strafing: the legs strafe and the arms hold the two Colts up over them.
    step(&mut stage, Vec3::new(-1.0, 0.0, 0.0), 0.6);
    let camera = stage.session.rendered_camera(16.0 / 9.0);
    let _ = stage.picture(&camera, "third_person_strafe_colts", false);
    let body = stage.body.animation().expect("Sam's scheme");
    assert_eq!(body.clip().map(|c| c.0), Some("StrafeRunLeft"));
    assert_eq!(
        body.body_clip().map(|c| c.0),
        Some("Body_2Hands_IdleFight"),
        "the arms are up"
    );
    // Running ahead, both Colts fire: their muzzles flash.
    step(&mut stage, Vec3::new(0.0, 0.0, 1.0), 0.6);
    let camera = stage.session.rendered_camera(16.0 / 9.0);
    let _ = stage.picture(&camera, "third_person_run_colts", false);
    let body = stage.body.animation().expect("Sam's scheme");
    assert_eq!(body.clip().map(|c| c.0), Some("Run_2Hands_IdleFight"));
    // The guns are in front of him: seen from his side.
    let (feet, _) = stage.session.body_placement();
    let ahead = stage.session.camera().forward() * Vec3::new(1.0, 0.0, 1.0);
    let ahead = ahead.normalize();
    let side = ahead.cross(Vec3::Y);
    let at = feet + Vec3::Y * 1.3 + ahead * 0.5;
    let camera = looking(at + side * 2.0 + ahead * 0.8, at);
    let plain = stage.picture(&camera, "third_person_run_colts_side", true);
    for left in [false, true] {
        stage
            .body
            .fired(left, vec![(0.0, "Muzzle".to_string())], stage.time);
    }
    let flashed = stage.picture(&camera, "third_person_run_colts_fire_side", true);
    let changed = differing_pixels(&flashed, &plain);
    assert!(changed > 50, "the muzzles flash over {changed} pixels");
}
