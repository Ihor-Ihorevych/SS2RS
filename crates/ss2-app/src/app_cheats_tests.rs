//! The console's cheat commands through the app (T10-134), on the test room.

use ss2_core::math::Vec3;
use ss2_game::play::Mode;
use ss2_platform_api::{AppHandler, InputEvent, KeyCode, PlatformEvent, ScriptStep, run_script};

use super::super::tests::{app, until_playing};
use super::super::*;
use crate::play::TEST_ROOM_ID;

fn key(a: &mut App, key: KeyCode) {
    a.event(PlatformEvent::Input(InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    }));
}

fn type_line(a: &mut App, line: &str) {
    a.dev.event(&InputEvent::Text(line.into()), false);
    key(a, KeyCode::Enter);
    frame(a);
}

/// One whole frame of the app.
fn frame(a: &mut App) {
    run_script(a, [ScriptStep::Frame]);
}

fn in_the_room() -> App {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    key(&mut a, KeyCode::Backquote);
    a.dev.event(&InputEvent::Text("`".into()), false);
    a
}

fn session(a: &App) -> &ss2_game::play::PlaySession {
    match &a.phase {
        Some(Phase::Playing(p)) => &p.session,
        _ => panic!("no level"),
    }
}

fn shown(a: &App) -> String {
    let list = a.dev.overlay().expect("the console is open");
    list.texts
        .iter()
        .map(|t| &*t.text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_cheat_needs_sv_cheats_and_then_marks_the_level() {
    let mut a = in_the_room();
    type_line(&mut a, "god");
    assert!(!session(&a).level_statistics(0).cheated);
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "god");
    assert!(session(&a).level_statistics(0).cheated);
}

#[test]
fn god_holds_in_the_next_level_and_ends_with_sv_cheats() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "god");
    a.start_loading(TEST_ROOM_ID);
    until_playing(&mut a);
    frame(&mut a);
    assert!(session(&a).level_statistics(0).cheated, "the new session");
    type_line(&mut a, "sv_cheats 0");
    a.start_loading(TEST_ROOM_ID);
    until_playing(&mut a);
    frame(&mut a);
    assert!(!session(&a).level_statistics(0).cheated);
}

/// T09-817: the time commands set how fast the world runs, only with cheats on.
#[test]
fn the_time_commands_set_the_speed_of_the_world_while_cheats_are_on() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "slowmotion");
    assert_eq!(a.time_factor(), 0.125);
    frame(&mut a);
    assert!(session(&a).level_statistics(0).cheated);
    type_line(&mut a, "sv_cheats 0");
    assert_eq!(a.time_factor(), 1.0);
}

#[test]
fn a_co_op_session_refuses_the_cheats() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    a.coop_wait = true;
    a.cheats_tick();
    a.dev.event(&InputEvent::Text("god".into()), false);
    key(&mut a, KeyCode::Enter);
    a.cheats_tick();
    assert!(shown(&a).contains("single-player"), "{}", shown(&a));
    assert!(!a.dev.cheats().flags().god);
    assert!(!session(&a).level_statistics(0).cheated);
}

#[test]
fn noclip_flies_and_toggles_back() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "noclip");
    assert_eq!(session(&a).mode(), Mode::Fly);
    type_line(&mut a, "noclip");
    assert_eq!(session(&a).mode(), Mode::Walk);
}

#[test]
fn what_cannot_be_done_is_said() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "spawn walker");
    assert!(shown(&a).contains("there is no walker"), "{}", shown(&a));
    type_line(&mut a, "give uzi");
    assert!(shown(&a).contains("no weapons here"), "{}", shown(&a));
    type_line(&mut a, "skip");
    assert!(shown(&a).contains("no next level"), "{}", shown(&a));
    type_line(&mut a, "killall");
    assert!(shown(&a).contains("0 enemies killed"), "{}", shown(&a));
}

#[test]
fn a_cheat_typed_with_no_level_does_not_wait_for_one() {
    let mut a = app();
    key(&mut a, KeyCode::Backquote);
    a.dev.event(&InputEvent::Text("`".into()), false);
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "killall");
    assert!(shown(&a).contains("no level is running"), "{}", shown(&a));
    assert!(a.dev.cheats().take_requests().is_empty());
}

#[test]
fn f12_asks_for_a_screenshot_with_the_console_open() {
    let mut a = in_the_room();
    a.screenshot_dir = Some(std::env::temp_dir());
    key(&mut a, KeyCode::F12);
    assert!(a.capture_pending);
    assert!(a.dev.is_open());
}

/// T10-158: the original pauses while the console is open.
#[test]
fn the_world_stands_behind_the_open_console() {
    let mut a = in_the_room();
    frame(&mut a);
    let before = session(&a).stats().time;
    a.advance(0.5);
    assert_eq!(session(&a).stats().time, before, "the console is open");
    key(&mut a, KeyCode::Backquote);
    assert!(!a.dev.is_open());
    a.advance(0.5);
    assert!(session(&a).stats().time > before, "and closed");
}

#[test]
fn f1_opens_the_cheat_panel_over_the_pause_menu_only_with_cheats_on() {
    let mut a = in_the_room();
    key(&mut a, KeyCode::Backquote);
    key(&mut a, KeyCode::Escape);
    key(&mut a, KeyCode::F1);
    assert_ne!(
        a.menu.screen(),
        ss2_ui::ScreenId::Cheats,
        "sv_cheats is off"
    );
    a.dev.run("sv_cheats 1");
    key(&mut a, KeyCode::F1);
    assert_eq!(a.menu.screen(), ss2_ui::ScreenId::Cheats);
    let health = session(&a).health();
    a.cheat_button(ss2_ui::CheatButton::Health);
    frame(&mut a);
    assert!(session(&a).health() > health, "{}", session(&a).health());
    a.cheat_button(ss2_ui::CheatButton::Ghost);
    frame(&mut a);
    assert_eq!(session(&a).mode(), Mode::Fly);
    a.cheat_button(ss2_ui::CheatButton::God);
    assert!(a.dev.cheats().flags().god);
}

/// T10-134: the collision layer is drawn with cheats on, and not without.
#[test]
fn the_collision_layer_needs_cheats() {
    let mut a = in_the_room();
    let lines = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.debug_draw.lines().len(),
        _ => panic!("no level"),
    };
    frame(&mut a);
    let without = lines(&a);
    type_line(&mut a, "r_debug physics");
    assert_eq!(lines(&a), without, "no layer without sv_cheats");
    type_line(&mut a, "sv_cheats 1");
    assert!(lines(&a) > without, "{} lines", lines(&a));
}

/// T11-005: `inspect` answers only with cheats on.
#[test]
fn inspect_needs_cheats() {
    let mut a = in_the_room();
    type_line(&mut a, "inspect");
    assert!(shown(&a).contains("needs sv_cheats"), "{}", shown(&a));
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "inspect");
    assert!(shown(&a).contains("nothing is looked at"), "{}", shown(&a));
}

/// T11-005: the entity layer marks what stands in the level, with its class.
#[test]
fn the_entity_layer_labels_the_entities() {
    let mut a = in_the_room();
    type_line(&mut a, "sv_cheats 1");
    type_line(&mut a, "r_debug misc");
    // The test room has no entity of its own.
    match &mut a.phase {
        Some(Phase::Playing(p)) => {
            let at = p.session.camera().position + p.session.camera().rotation * Vec3::NEG_Z * 3.0;
            let record = ss2_sim::Record {
                placement: Some(ss2_sim::Transform::from_translation(at.to_array())),
                ..ss2_sim::Record::new(1, "SLeggedCharacterEntity")
            };
            p.session.gameplay_mut().spawn_records(&[record]);
        }
        _ => panic!("no level"),
    }
    frame(&mut a);
    let labels = match &a.phase {
        Some(Phase::Playing(p)) => p.debug_draw.label_count(),
        _ => panic!("no level"),
    };
    assert!(labels > 0);
}

/// T09-869: the box that stands for a mover is the developer's: in play a lift showed a wire frame of it, as did the
/// gates and rocks that move in the scenes.
#[test]
fn a_mover_has_no_wire_box_in_play() {
    let mut a = in_the_room();
    let lines = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.debug_draw.lines().len(),
        _ => panic!("no level"),
    };
    let Some(Phase::Playing(p)) = &mut a.phase else {
        panic!("no level");
    };
    let record = ss2_sim::Record::new(1, "SAnimatedMoverEntity");
    p.session.gameplay_mut().spawn_records(&[record]);
    assert_eq!(p.session.gameplay().movers().count(), 1);
    frame(&mut a);
    assert_eq!(lines(&a), 0);
    type_line(&mut a, "sv_cheats 1");
    assert_eq!(lines(&a), 0);
    type_line(&mut a, "r_debug misc");
    assert!(lines(&a) >= 12, "{}", lines(&a));
}
