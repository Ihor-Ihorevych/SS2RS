use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::super::{PlayInput, PlaySession};

const DT: f32 = 1.0 / 60.0;

/// The test room (20 m square, walls at +-10), the player standing at `feet` and looking down -Z
/// at the height of his eyes.
fn session_at(feet: Vec3) -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.teleport(feet);
    let eye = s.camera().position;
    s.look_at(Vec3::new(eye.x, eye.y, eye.z - 10.0));
    s.update(&PlayInput::default(), DT);
    s
}

fn toggle(s: &mut PlaySession) {
    s.update(
        &PlayInput {
            toggle_view: true,
            ..PlayInput::default()
        },
        DT,
    );
}

#[test]
fn the_view_key_puts_the_camera_four_metres_behind_and_back() {
    let mut s = session_at(Vec3::ZERO);
    assert!(!s.renders_in_third_person());
    let eye = s.rendered_camera(4.0 / 3.0).position;
    toggle(&mut s);
    assert!(s.renders_in_third_person());
    let feet = s.feet();
    let camera = s.rendered_camera(4.0 / 3.0).position;
    assert!((camera.z - (feet.z + 4.0)).abs() < 0.05, "{feet} {camera}");
    // T09-230: 1.424 m over his eyes (`GetViewOrigin`), not his feet.
    assert!((camera.y - (eye.y + 1.424)).abs() < 0.05, "{eye} {camera}");
    toggle(&mut s);
    assert!(!s.renders_in_third_person());
    assert!((s.rendered_camera(4.0 / 3.0).position - eye).length() < 0.05);
}

#[test]
fn a_wall_behind_pulls_the_camera_in_and_it_eases_back_out() {
    let mut s = session_at(Vec3::new(0.0, 0.0, 8.0));
    // Looking 20 degrees up brings the camera down behind the room's 3 m walls.
    let up = 20f32.to_radians();
    let eye = s.camera().position;
    s.look_at(eye + Vec3::new(0.0, up.tan() * 10.0, -10.0));
    toggle(&mut s);
    let feet = s.feet();
    let camera = s.rendered_camera(4.0 / 3.0).position;
    // The wall's face is at z = 9.9: the camera stays short of it by the probe and the gap.
    assert!(camera.z < 9.9 - 0.3 && camera.z > feet.z + 1.0, "{camera}");
    // Back in the open the camera goes out by a third of its distance a second.
    s.teleport(Vec3::ZERO);
    s.update(&PlayInput::default(), DT);
    let near = s.rendered_camera(4.0 / 3.0).position.z - s.feet().z;
    assert!(near < 2.0, "{near}");
    for _ in 0..240 {
        s.update(&PlayInput::default(), DT);
    }
    let far = s.rendered_camera(4.0 / 3.0).position.z - s.feet().z;
    assert!((far - 4.0 * up.cos()).abs() < 0.05, "{far}");
}

#[test]
fn the_shots_go_from_the_eye_to_what_the_crosshair_is_on() {
    let mut s = session_at(Vec3::ZERO);
    // Looking 10 degrees down, so that the crosshair's ray meets the room's 3 m wall ahead.
    let eye = s.camera().position;
    s.look_at(eye + Vec3::new(0.0, -10f32.to_radians().tan() * 10.0, -10.0));
    toggle(&mut s);
    s.update(&PlayInput::default(), DT);
    let camera = s.rendered_camera(4.0 / 3.0);
    let aim = s.aim_camera();
    assert!(
        (aim.position - s.camera().position).length() < 1e-4,
        "from the eye"
    );
    // The wall ahead is at z = -9.9: the crosshair's ray meets it, and so does the shot.
    let at_wall = |from: Vec3, forward: Vec3| from + forward * ((-9.9 - from.z) / forward.z);
    let seen = at_wall(camera.position, camera.forward());
    let shot = at_wall(aim.position, aim.forward());
    assert!((seen - shot).length() < 0.05, "{seen} {shot}");
    // In the first person the shot is the plain look.
    toggle(&mut s);
    assert_eq!(s.aim_camera().rotation, s.camera().rotation);
}

#[test]
fn the_use_reach_is_longer_by_a_quarter_of_the_camera_distance_behind_the_player() {
    let mut s = session_at(Vec3::ZERO);
    assert_eq!(s.usage_reach(), crate::entities::USAGE_DISTANCE);
    toggle(&mut s);
    let behind = (s.third_person_camera().position - s.camera().position).length();
    assert!(behind > 3.0, "{behind}");
    let reach = s.usage_reach();
    assert!(
        (reach - (crate::entities::USAGE_DISTANCE + 0.25 * behind)).abs() < 1e-4,
        "{reach}"
    );
    toggle(&mut s);
    assert_eq!(s.usage_reach(), crate::entities::USAGE_DISTANCE);
}

#[test]
fn the_profile_preference_sets_the_view_without_the_key_and_the_key_still_turns_it() {
    let mut s = session_at(Vec3::ZERO);
    s.set_third_person(true);
    s.update(&PlayInput::default(), DT);
    assert!(s.renders_in_third_person());
    s.set_third_person(true);
    assert!(s.third_person(), "setting it again does not turn it over");
    toggle(&mut s);
    assert!(!s.third_person());
    s.set_third_person(false);
    assert!(!s.third_person());
}
