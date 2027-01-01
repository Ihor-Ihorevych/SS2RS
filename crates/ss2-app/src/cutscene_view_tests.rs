//! Tests of `crate::cutscene_view` (T09-107): the letterbox, the field of view, the fade and the
//! view state machine (player view, camera view, return).

use super::*;
use ss2_format_ans::{Animation, Key, TranslationTrack};
use ss2_game::entities::GameplayWorld;
use ss2_platform_api::KeyCode;
use ss2_sim::{Record, RecordValue, Transform};

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0e-3
}

#[test]
fn a_window_of_the_pictures_own_aspect_has_no_bars() {
    let (picture, bars) = fit_aspect(1920.0, 1080.0, 16.0 / 9.0);
    assert_eq!(picture.w, 1920.0);
    assert!(bars.is_empty());
}

#[test]
fn a_wider_window_gets_bars_at_the_sides_and_a_narrower_one_above_and_below() {
    let (picture, bars) = fit_aspect(2560.0, 1080.0, 16.0 / 9.0);
    assert!(near(picture.w, 1920.0) && near(picture.x, 320.0) && picture.h == 1080.0);
    assert_eq!(bars.len(), 2);
    assert!(near(bars[0].w, 320.0) && near(bars[1].x, 2240.0));

    let (picture, bars) = fit_aspect(1600.0, 1200.0, 16.0 / 9.0);
    assert!(near(picture.h, 900.0) && near(picture.y, 150.0) && picture.w == 1600.0);
    assert_eq!(bars.len(), 2);
    assert!(near(bars[0].h, 150.0) && near(bars[1].y, 1050.0));
    // The picture and the bars tile the window.
    let area: f32 = picture.w * picture.h + bars.iter().map(|b| b.w * b.h).sum::<f32>();
    assert!(near(area, 1600.0 * 1200.0));
}

#[test]
fn an_empty_window_or_a_bad_aspect_gives_the_whole_window() {
    assert!(fit_aspect(0.0, 100.0, 1.7).1.is_empty());
    assert!(fit_aspect(100.0, 100.0, f32::NAN).1.is_empty());
    assert!(fit_aspect(100.0, 100.0, 0.0).1.is_empty());
}

#[test]
fn the_vertical_field_of_view_follows_the_rectangle_the_picture_fills() {
    let at_16_9 = fov_y_for(90.0, 16.0 / 9.0, 16.0 / 9.0).to_degrees();
    assert!(near(at_16_9, 58.716), "{at_16_9}");
    // A wider window renders the picture's height: the same vertical field of view.
    assert!(near(
        fov_y_for(90.0, 16.0 / 9.0, 21.0 / 9.0),
        fov_y_for(90.0, 16.0 / 9.0, 16.0 / 9.0)
    ));
    // A narrower one renders the window's width: the horizontal field of view is kept.
    let fov_y = fov_y_for(90.0, 16.0 / 9.0, 4.0 / 3.0);
    assert!(near(
        2.0 * ((fov_y * 0.5).tan() * 4.0 / 3.0).atan().to_degrees(),
        2.0 * 45.0_f32.to_radians().tan().atan().to_degrees()
    ));
}

#[test]
fn the_fade_overlay_is_black_below_one_white_above_and_absent_at_one() {
    assert_eq!(fade_overlay(1.0), None);
    assert_eq!(fade_overlay(f32::NAN), None);
    assert_eq!(fade_overlay(0.75), Some([0.0, 0.0, 0.0, 0.25]));
    assert_eq!(fade_overlay(0.0), Some([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(fade_overlay(1.5), Some([1.0, 1.0, 1.0, 0.5]));
    assert_eq!(fade_overlay(7.0), Some([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(fade_overlay(-3.0), Some([0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn a_frame_draws_its_bars_and_fade_in_canvas_units_and_nothing_else() {
    let (picture, bars) = fit_aspect(2560.0, 1080.0, 16.0 / 9.0);
    let frame = CutsceneFrame {
        camera: Camera::default(),
        picture,
        bars,
        fade: Some([0.0, 0.0, 0.0, 0.5]),
        entity: ss2_sim::EntityId::default(),
    };
    let canvas = ss2_ui::Canvas::fit(2560, 1080).unwrap();
    let mut list = DrawList::default();
    list.texts.push(ss2_ui::TextRun {
        pos: ss2_ui::Vec2 { x: 0.0, y: 0.0 },
        text: "HEALTH".into(),
        size: 10.0,
        color: Color([1.0; 4]),
        align: ss2_ui::TextAlign::Left,
        wrap: None,
        spans: Vec::new(),
    });
    frame.draw_into(&canvas, &mut list);
    assert!(list.texts.is_empty(), "no HUD during a cutscene");
    // The fade first, then the two bars.
    assert_eq!(list.quads.len(), 3);
    assert_eq!(list.quads[0].color, Color([0.0, 0.0, 0.0, 0.5]));
    // The left bar starts left of the canvas (the canvas is centred in the wider window).
    assert!(list.quads[1].rect.x < 0.0 && near(list.quads[1].rect.w, 320.0));
}

// ---- the state machine against a world ----------------------------------------------------------

/// A world with one camera that moves 10 m along +X in a second, turning nothing.
fn world_with_camera() -> (GameplayWorld, ss2_sim::EntityId) {
    let mut world = GameplayWorld::new();
    let id = add_camera(&mut world);
    (world, id)
}

/// A scene begins in `world`: a camera of its own plays for a second.
pub(crate) fn camera_that_plays(world: &mut GameplayWorld) -> ss2_sim::EntityId {
    let id = add_camera(world);
    assert!(world.play_camera(id, "Default"));
    id
}

fn add_camera(world: &mut GameplayWorld) -> ss2_sim::EntityId {
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(9001, "SCameraEntity")
    }
    .member(
        "SCameraProperties",
        "1",
        RecordValue::Text("Default".into()),
    );
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let key = |frame, value| Key { frame, value };
    let anim = Animation {
        name: "Default".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: vec![TranslationTrack {
            target: "Camera".into(),
            target_id: 0,
            inverse_bone_length: 0.0,
            keys: vec![key(0, [0.0, 1.0, 0.0]), key(30, [10.0, 1.0, 0.0])],
        }],
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: Vec::new(),
    };
    world.set_camera_animations(id, vec![anim]);
    id
}

fn run(world: &mut GameplayWorld, seconds: f32) {
    let far = ss2_core::math::Vec3::splat(1.0e6);
    world.sync_player(0, far, true, 100.0);
    for _ in 0..(seconds * 60.0).round() as u32 {
        world.think_triggers(1.0 / 60.0, far);
    }
}

#[test]
fn the_view_goes_to_a_playing_camera_follows_its_path_and_returns_when_it_ends() {
    let (mut world, id) = world_with_camera();
    let mut view = CutsceneView::default();
    let window = (1920.0, 1080.0);
    // Before: the player's own view.
    run(&mut world, 0.1);
    assert!(view.frame(&world, 0.1, window, 0.1).is_none());

    // The script starts the camera.
    assert!(world.play_camera(id, "Default"));
    run(&mut world, 0.1);
    let t0 = 0.2;
    let frame = view
        .frame(&world, t0, window, 0.1)
        .expect("the camera is current");
    assert_eq!(frame.entity, id);
    assert!(frame.bars.is_empty() && frame.fade.is_none());
    let x0 = frame.camera.position.x;
    assert!(x0 > 0.0 && x0 < 10.0, "{x0}");

    // Half a second later the camera has moved on along its path.
    run(&mut world, 0.5);
    let frame = view.frame(&world, t0 + 0.5, window, 0.1).unwrap();
    assert!(frame.camera.position.x > x0 + 3.0);
    assert!(near(frame.camera.position.y, 1.0));

    // Past the clip's end the camera is idle again and the player's view returns.
    run(&mut world, 1.5);
    assert!(view.frame(&world, t0 + 2.0, window, 0.1).is_none());
}

#[test]
fn a_user_break_ends_the_cutscene_when_it_is_enabled_and_not_when_disabled() {
    let (mut world, id) = world_with_camera();
    let mut view = CutsceneView::default();
    assert!(world.play_camera(id, "Default"));
    run(&mut world, 0.1);
    assert!(view.frame(&world, 0.1, (1280.0, 720.0), 0.1).is_some());
    // Disabled: the break is raised (the last play was interrupted) but the camera plays on.
    world.set_camera_user_break(id, false);
    assert!(!world.camera_user_break(id));
    assert!(world.camera_was_interrupted(id));
    assert!(view.frame(&world, 0.2, (1280.0, 720.0), 0.1).is_some());
    // Enabled: the break stops the camera and the player's view returns at once.
    world.set_camera_user_break(id, true);
    assert!(world.camera_user_break(id));
    assert!(view.frame(&world, 0.3, (1280.0, 720.0), 0.1).is_none());
    // Nothing happens to an idle camera.
    assert!(!world.camera_user_break(id));
}

#[test]
fn the_picture_is_letterboxed_in_a_window_of_another_shape() {
    let (mut world, id) = world_with_camera();
    let mut view = CutsceneView::default();
    assert!(world.play_camera(id, "Default"));
    run(&mut world, 0.1);
    let frame = view.frame(&world, 0.1, (1280.0, 960.0), 0.1).unwrap();
    assert_eq!(
        frame.bars.len(),
        2,
        "a 4:3 window shows top and bottom bars"
    );
    assert!(near(frame.picture.w, 1280.0) && near(frame.picture.h, 720.0));
}

#[test]
fn the_current_camera_is_set_while_it_plays_and_cleared_at_its_end() {
    let (mut world, id) = world_with_camera();
    assert!(world.current_camera().is_none());
    assert!(world.play_camera(id, "Default"));
    run(&mut world, 0.1);
    assert_eq!(world.current_camera().map(|c| c.entity), Some(id));
    run(&mut world, 2.0);
    assert!(world.current_camera().is_none());
}

#[test]
fn only_the_fire_commands_skip_a_cutscene() {
    use ss2_platform_api::{Binding, GamepadAxis, GamepadButton, GamepadId, KeyCode, MouseButton};
    let keys = crate::controls::KeyMap::standard();
    let key = |key, pressed| InputEvent::Key {
        key,
        pressed,
        repeat: false,
    };
    let mouse = |button, pressed| InputEvent::MouseButton { button, pressed };
    assert!(is_skip_input(&mouse(MouseButton::Left, true), &keys));
    assert!(is_skip_input(&mouse(MouseButton::Right, true), &keys));
    assert!(
        !is_skip_input(&mouse(MouseButton::Left, false), &keys),
        "a release"
    );
    assert!(!is_skip_input(&mouse(MouseButton::Middle, true), &keys));
    for other in [KeyCode::Space, KeyCode::Enter, KeyCode::W, KeyCode::E] {
        assert!(!is_skip_input(&key(other, true), &keys), "{other:?}");
    }
    // The pad's south button is jump, not fire (T10-121): the triggers skip, no pad button does.
    for button in [
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::Start,
    ] {
        assert!(
            !is_skip_input(
                &InputEvent::GamepadButton {
                    pad: GamepadId(0),
                    button,
                    pressed: true,
                },
                &keys
            ),
            "{button:?}"
        );
    }
    let trigger = |axis| Binding::GamepadAxis {
        axis,
        positive: true,
    };
    assert!(is_skip_binding(trigger(GamepadAxis::RightTrigger), &keys));
    assert!(is_skip_binding(trigger(GamepadAxis::LeftTrigger), &keys));
    // It is the command that skips, wherever the player has put it.
    let rebound = keys.with_profile(
        &[(
            crate::controls::FIRE.to_string(),
            vec![ss2_platform_api::Binding::Key(KeyCode::G)],
        )]
        .into_iter()
        .collect(),
    );
    assert!(is_skip_input(&key(KeyCode::G, true), &rebound));
    assert!(!is_skip_input(&mouse(MouseButton::Left, true), &rebound));
}

#[test]
fn nothing_of_the_players_input_reaches_him_while_a_camera_is_the_view() {
    let held = PlayInput {
        movement: ss2_core::math::Vec3::new(1.0, 1.0, 1.0),
        look: ss2_core::math::Vec2::new(30.0, -10.0),
        jump: true,
        fire: true,
        alt_fire: true,
        use_object: true,
        ..PlayInput::default()
    };
    let mut lock = CutsceneLock::default();
    lock.step(true, true);
    assert!(!lock.fire_allowed());
    let got = lock.filter(held);
    assert_eq!(got.movement, ss2_core::math::Vec3::ZERO);
    assert_eq!(got.look, ss2_core::math::Vec2::ZERO);
    assert!(!got.jump && !got.fire && !got.alt_fire && !got.use_object);
    // The clip runs out on its own: everything is back. The trigger held since the start stays
    // let go (T09-129), and fires again after a new press.
    lock.step(false, true);
    assert!(!lock.filter(held).fire);
    lock.step(false, false);
    lock.step(false, true);
    assert!(lock.fire_allowed());
    assert!(lock.filter(held).fire);
}

#[test]
fn a_fire_key_held_at_the_start_of_a_camera_does_not_shoot_at_its_end() {
    let held = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    // Held while the camera starts and for its whole length.
    let mut lock = CutsceneLock::default();
    lock.step(false, true);
    assert!(
        lock.filter(held).fire,
        "before the camera it fires as usual"
    );
    for _ in 0..3 {
        lock.step(true, true);
    }
    lock.step(false, true);
    assert!(!lock.filter(held).fire);
    // Let go during the shot: the end is clear at once.
    let mut lock = CutsceneLock::default();
    lock.step(true, true);
    lock.step(true, false);
    lock.step(false, false);
    assert!(lock.filter(held).fire);
}

#[test]
fn the_press_that_skips_does_not_fire_until_it_is_let_go() {
    let held = PlayInput {
        jump: true,
        fire: true,
        ..PlayInput::default()
    };
    let mut lock = CutsceneLock::default();
    lock.step(true, false);
    lock.skipped();
    lock.step(false, true);
    assert!(!lock.fire_allowed());
    let got = lock.filter(held);
    assert!(!got.fire && got.jump, "only the triggers wait");
    lock.step(false, false);
    lock.step(false, true);
    assert!(lock.fire_allowed());
    assert!(lock.filter(held).fire);
}

// ---- a real level's cutscene (data and GPU gated) ------------------------------------------------

/// The shot of `3_2_chifang_city` after `script` seconds of its scripts, in a 4:3 window (the
/// 16:9 picture then has bars above and below).
fn city_shot(name: &str, script: f32) -> Option<Vec<u8>> {
    crate::test_frames::shot_view(
        "3_2_chifang_city",
        name,
        (640, 480),
        crate::cli::LevelView {
            script,
            ..crate::cli::LevelView::default()
        },
    )
}

/// `3_2_chifang_city` plays a camera from 3.5 s to 6.0 s of script time: before it the player's own
/// view shows (with the weapon), during it the camera's picture with bars above and below, after it
/// the player's view again.
#[test]
fn a_levels_early_cutscene_takes_the_view_shows_the_letterbox_and_returns_it() {
    let _gpu = crate::test_frames::gpu_guard();
    use crate::test_frames::{differing_pixels, pixel};
    let _dir = ss2_testkit::require_game_data!();
    let Some(before) = city_shot("cutscene_before_1s", 1.0) else {
        return;
    };
    let during = city_shot("cutscene_during_4p5s", 4.5).unwrap();
    let later = city_shot("cutscene_during_5p5s", 5.5).unwrap();
    let after = city_shot("cutscene_after_8s", 8.0).unwrap();
    let w = 640;
    // The bars: 640 x 360 picture in a 640 x 480 window, 60 pixel bars.
    for y in [0, 30, 59, 420, 450, 479] {
        assert_eq!(pixel(&during, w, 320, y), [0, 0, 0], "bar row {y}");
    }
    assert_ne!(pixel(&during, w, 320, 200), [0, 0, 0]);
    // The player's own view has no bars.
    assert_ne!(pixel(&before, w, 320, 10), [0, 0, 0]);
    assert_ne!(pixel(&after, w, 320, 10), [0, 0, 0]);
    // The picture is another one, and it moves along the camera's path.
    let (a, b, c, d) = (
        differing_pixels(&before, &during),
        differing_pixels(&during, &later),
        differing_pixels(&before, &after),
        differing_pixels(&after, &during),
    );
    eprintln!("cutscene: before/during {a}, during/later {b}, before/after {c}, after/during {d}");
    assert!(a > 50_000 && b > 20_000 && d > 50_000, "{a} {b} {d}");
    // The view comes back: the same one as before the cutscene, up to what moved meanwhile.
    assert!(c * 4 < a, "before/after {c} against before/during {a}");
}

/// A user break at 4.5 s of `3_2_chifang_city`'s cutscene ends it at once; the script's wait ends
/// with it, the camera records that it was interrupted, and with user break disabled the camera
/// plays on.
#[test]
fn a_user_break_skips_a_real_cutscene_only_when_enabled() {
    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).unwrap();
    let info = game.find("3_2_chifang_city").unwrap();
    let bytes = game.vfs().read(&info.wld).unwrap();
    let far = ss2_core::math::Vec3::splat(1.0e6);
    let boot = || {
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        world.resolve_macro_files(game.vfs());
        world.sync_player(0, far, true, 100.0);
        world
    };
    let run = |world: &mut GameplayWorld, seconds: f32| {
        for _ in 0..(seconds * 60.0).round() as u32 {
            world.think_triggers(1.0 / 60.0, far);
        }
    };
    // Enabled (the default): the break stops it, 1.5 s before its end.
    let mut world = boot();
    run(&mut world, 4.5);
    let camera = world
        .current_camera()
        .expect("the cutscene plays at 4.5 s")
        .entity;
    assert!(world.camera_user_break(camera));
    assert!(world.current_camera().is_none());
    assert!(world.camera_was_interrupted(camera));
    run(&mut world, 0.5);
    assert!(world.current_camera().is_none());
    // Disabled: the break is noted but the camera plays to its end (6.0 s).
    let mut world = boot();
    run(&mut world, 4.0);
    let camera = world.current_camera().unwrap().entity;
    world.set_camera_user_break(camera, false);
    assert!(!world.camera_user_break(camera));
    run(&mut world, 1.0);
    assert!(world.current_camera().is_some(), "still playing at 5 s");
    run(&mut world, 1.5);
    assert!(world.current_camera().is_none(), "over at 6.5 s");
}

/// Frame cost: one `CutsceneView::frame` of a real camera (path of 67 and 49 keys, three scalar
/// channels), in microseconds.
#[test]
fn a_cutscene_frame_is_cheap() {
    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).unwrap();
    let info = game.find("3_2_chifang_city").unwrap();
    let bytes = game.vfs().read(&info.wld).unwrap();
    let far = ss2_core::math::Vec3::splat(1.0e6);
    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).unwrap();
    world.resolve_macro_files(game.vfs());
    world.sync_player(0, far, true, 100.0);
    for _ in 0..(4.5 * 60.0) as u32 {
        world.think_triggers(1.0 / 60.0, far);
    }
    let mut view = CutsceneView::default();
    let runs = 5000;
    let started = std::time::Instant::now();
    for i in 0..runs {
        let now = 4.5 + (i % 60) as f32 / 60.0;
        assert!(view.frame(&world, now, (1920.0, 1080.0), 0.1).is_some());
    }
    let each = started.elapsed().as_secs_f64() * 1.0e6 / f64::from(runs);
    eprintln!("cutscene frame: {each:.1} us each (unoptimised build)");
    assert!(each < 2000.0, "{each} us per frame");
}

/// T08-075: on a client the camera starts and ends by the host's messages, a few frames after the press that skips it:
/// that press is still held when the end arrives, and it does not shoot.
#[test]
fn a_clients_skip_press_held_until_the_hosts_end_does_not_shoot() {
    let held = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    let mut lock = CutsceneLock::default();
    lock.step(false, false);
    // The host's camera arrives; the player presses fire to skip and keeps it down while the host answers.
    lock.step(true, false);
    for _ in 0..5 {
        lock.step(true, true);
    }
    // The end arrives with the key still down.
    lock.step(false, true);
    assert!(!lock.filter(held).fire);
    lock.step(false, false);
    assert!(lock.filter(held).fire, "a new press fires");
}

/// T10-021: the prompt shows after a press that does not skip, goes by itself, and never outlives the scene.
#[test]
fn the_skip_prompt_comes_with_a_press_and_goes() {
    let jump = Binding::Key(ss2_platform_api::KeyCode::Space);
    let south = Binding::GamepadButton(ss2_platform_api::GamepadButton::South);
    let mut hint = SkipHint::default();
    assert_eq!(hint.step(0.1, true), None, "a scene watched in peace");
    hint.ask(jump);
    assert_eq!(hint.step(0.1, true), Some(InHand::Keys));
    hint.ask(south);
    assert_eq!(hint.step(SKIP_HINT_SECONDS, true), Some(InHand::Pad));
    assert_eq!(hint.step(0.1, true), None);
    hint.ask(jump);
    assert_eq!(
        hint.step(0.1, false),
        None,
        "the scene is over, or may not be skipped"
    );
    assert_eq!(hint.step(0.1, true), None);
}

/// T03-112: on a phone the first tap says how a scene is skipped and the next one skips it; the thumbs of a player who has
/// not noticed yet that the scene began do not.
#[test]
fn a_scene_is_skipped_by_two_taps_and_not_by_the_thumbs_that_play() {
    use ss2_platform_api::TouchPhase::{Cancelled, Ended, Moved, Started};
    let at = |x, y| Point::new(x, y);
    let mut hint = SkipHint::default();
    let tap = |hint: &mut SkipHint, now: f32| {
        assert!(!hint.finger(1, Started, at(300.0, 400.0), now, 40.0));
        hint.finger(1, Ended, at(310.0, 405.0), now + 0.1, 40.0)
    };
    assert!(!tap(&mut hint, 1.0), "the first one asks");
    assert_eq!(hint.step(0.1, true), Some(InHand::Finger));
    assert!(tap(&mut hint, 2.0), "the second one skips");
    assert_eq!(hint.step(0.1, true), None);
    // Too late: the prompt is gone, and the tap asks again.
    assert!(!tap(&mut hint, 5.0));
    let _ = hint.step(SKIP_HINT_SECONDS, true);
    assert!(!tap(&mut hint, 9.0));

    // A thumb on the stick, one that turns the view, one the system took away: no taps.
    assert_eq!(
        hint.step(0.1, true),
        Some(InHand::Finger),
        "it would skip now"
    );
    assert!(!hint.finger(2, Started, at(100.0, 600.0), 10.0, 40.0));
    assert!(!hint.finger(2, Ended, at(100.0, 600.0), 11.0, 40.0), "held");
    assert!(!hint.finger(3, Started, at(900.0, 600.0), 11.0, 40.0));
    assert!(!hint.finger(3, Moved, at(990.0, 600.0), 11.1, 40.0));
    assert!(!hint.finger(3, Ended, at(990.0, 600.0), 11.2, 40.0), "slid");
    assert!(!hint.finger(4, Started, at(900.0, 600.0), 11.3, 40.0));
    assert!(!hint.finger(4, Cancelled, at(900.0, 600.0), 11.4, 40.0));
    assert!(!hint.finger(4, Ended, at(900.0, 600.0), 11.5, 40.0));
    // A key was pressed on the way: a tap asks in its own words first.
    hint.ask(Binding::Key(KeyCode::W));
    assert!(!tap(&mut hint, 12.0));
}
