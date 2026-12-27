use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
use ss2_physics::spatial::Layers;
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

/// T03-107: at 144 frames a second a frame in six runs no substep of the walker. The view behind him moves on evenly all the same,
/// and his body with it: neither shakes against the other.
#[test]
fn behind_the_player_the_view_and_his_body_move_evenly_at_any_frame_rate() {
    let mut s = session_at(Vec3::new(0.0, 0.0, 6.0));
    toggle(&mut s);
    let walk = PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&walk, DT);
    }
    let place = |s: &PlaySession| (s.rendered_camera(4.0 / 3.0).position, s.body_placement().0);
    let (mut view, mut body) = place(&s);
    let (mut steps, apart) = (Vec::new(), view - body);
    for _ in 0..48 {
        s.update(&walk, 1.0 / 144.0);
        let now = place(&s);
        steps.push((now.0 - view).length());
        assert!(
            ((now.0 - now.1) - apart).length() < 2.0e-3,
            "the body stays where it is in the picture"
        );
        (view, body) = now;
    }
    let (least, most) = steps
        .iter()
        .fold((f32::MAX, 0.0_f32), |(a, b), s| (a.min(*s), b.max(*s)));
    assert!(least > 0.0 && most < least * 1.02, "{steps:?}");
    assert!((body - s.feet()).length() < 0.08, "less than a substep on");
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

/// T13-003d: the camera behind the player limits their look (the game's own to 70 degrees up), the first person does not.
#[test]
fn behind_the_player_the_look_goes_no_higher_than_the_camera_allows() {
    let mut s = session_at(Vec3::ZERO);
    let degrees = |s: &PlaySession| s.camera.pitch().to_degrees();
    let straight = |up: f32| PlayInput {
        look: ss2_core::math::Vec2::new(0.0, -up * 1e5),
        ..PlayInput::default()
    };
    s.update(&straight(1.0), DT);
    assert!(degrees(&s) > 89.0, "{}", degrees(&s));
    toggle(&mut s);
    assert!((degrees(&s) - 70.0).abs() < 1e-3, "{}", degrees(&s));
    // Also the view a co-op frame sends.
    let (_, sent) = s.turn_view(straight(1.0).look);
    assert!((sent.to_degrees() - 70.0).abs() < 1e-3, "{sent}");
    s.update(&straight(-1.0), DT);
    assert!(degrees(&s) < -89.0, "{}", degrees(&s));
}

/// Make a box of half size `half` at `at`, on `layers`, the only moving collider, and take one step of the view.
fn step_with_box(s: &mut PlaySession, at: Vec3, half: Vec3, layers: Layers) {
    s.physics.set_dynamic(vec![DynamicCollider {
        id: ColliderId(900_001),
        layers,
        shape: Shape::Box { half_extents: half },
        position: at,
        material: PhysMaterialId(0),
    }]);
    s.step_third_person(DT);
}

/// T09-224: a body between the player and the wall is what the crosshair is on, and the shot meets it there.
#[test]
fn the_shots_go_to_the_enemy_under_the_crosshair_and_not_to_the_wall_behind() {
    let mut s = session_at(Vec3::new(0.0, 0.0, 5.0));
    let eye = s.camera().position;
    s.look_at(eye + Vec3::new(0.0, -10f32.to_radians().tan() * 10.0, -10.0));
    toggle(&mut s);
    let (at, half) = (Vec3::new(0.0, 1.5, -0.5), Vec3::new(1.0, 1.5, 0.5));
    step_with_box(&mut s, at, half, Layers::BODY);
    let camera = s.rendered_camera(4.0 / 3.0);
    let aim = s.aim_camera();
    let at_face = |from: Vec3, forward: Vec3| from + forward * (-from.z / forward.z);
    let seen = at_face(camera.position, camera.forward());
    let shot = at_face(aim.position, aim.forward());
    assert!((seen - shot).length() < 0.05, "{seen} {shot}");
}

/// T09-224: the camera stops at a closed door behind the player and not at an enemy there.
#[test]
fn a_door_behind_stops_the_camera_and_an_enemy_does_not() {
    let distance = |layers: Layers| {
        let mut s = session_at(Vec3::ZERO);
        toggle(&mut s);
        let (at, half) = (Vec3::new(0.0, 2.5, 2.5), Vec3::new(2.0, 2.5, 0.2));
        step_with_box(&mut s, at, half, layers);
        s.rendered_camera(4.0 / 3.0).position.z - s.feet().z
    };
    let door = distance(Layers(Layers::BODY.0 | Layers::PLATFORM.0));
    assert!(door < 2.0, "{door}");
    let enemy = distance(Layers::BODY);
    assert!((enemy - 4.0).abs() < 0.05, "{enemy}");
}

/// While a script's camera is the view the player's own body stands in the picture, as the original draws it: only the
/// body whose eyes a picture is seen with is left out of it.
#[test]
fn a_scene_shows_the_players_own_body() {
    let mut s = session_at(Vec3::ZERO);
    let record = ss2_sim::Record::new(1, "SCameraEntity");
    let camera = s.gameplay_mut().spawn_records(&[record]).entities[0]
        .1
        .expect("spawned");
    let clip = ss2_format_ans::Animation {
        name: "Default".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: Vec::new(),
    };
    s.gameplay_mut().set_camera_animations(camera, vec![clip]);
    assert!(!s.shows_own_body(), "he looks out of his own eyes");
    assert!(s.gameplay_mut().replica_camera_start(camera, "Default"));
    assert!(s.shows_own_body());
    assert!(!s.renders_in_third_person(), "the view key is not on");
    s.gameplay_mut().replica_camera_stop();
    assert!(!s.shows_own_body());
}
