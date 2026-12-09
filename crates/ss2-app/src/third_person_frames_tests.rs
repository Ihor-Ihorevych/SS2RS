//! T09-222, data and GPU gated: the view behind Sam on `1_1_jungle` as the app draws it, his body and the Colts in
//! his hands. `SS2_FRAMES_OUT` keeps the pictures.

use ss2_game::play::PlayInput;

use super::fight_frames::Stage;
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
