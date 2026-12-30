//! T09-913: the flow around a level: how it ends under a host's menu, how a next level is left or fails, what a restart
//! stops, and what the statistics let go of.

use std::path::PathBuf;
use std::time::Instant;

use ss2_platform_api::{AppHandler, InputEvent, KeyCode, PlatformEvent};
use ss2_ui::hud::messages::Talker;
use ss2_ui::{ScreenId, UiInput};

use super::tests::{app, grace_over, until_playing};
use super::*;
use crate::play::TEST_ROOM_ID;

/// The path an exit names for the level `id`.
fn exit_to(id: &str) -> String {
    format!("Levels/{id}/{id}.wld")
}

/// A chapter record whose next level is `id`, in the level being played, and the exit taken as the cheat takes it.
fn the_exit_is_reached(a: &mut App, id: &str) {
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("not playing");
    };
    let record = ss2_sim::Record {
        placement: Some(ss2_sim::Transform::from_translation([0.0, 0.0, 0.0])),
        ..ss2_sim::Record::new(1, "CChapterInfoEntity")
    }
    .member("CEntity", "1", ss2_sim::RecordValue::Int(1))
    .member(
        "CChapterInfoEntity",
        "4",
        ss2_sim::RecordValue::Text(exit_to(id)),
    );
    playing.session.gameplay_mut().spawn_records(&[record]);
    assert!(playing.session.cheat_skip_level(), "the exit is named");
}

/// T08-159: a chat line that is open when the level ends does not take the keys of the next one; what was said stays to be read.
#[test]
fn an_open_chat_line_does_not_go_into_the_next_level() {
    let mut a = host_in_the_room();
    a.chat.heard("Bob", "well done");
    a.chat.open();
    a.start_loading(TEST_ROOM_ID);
    until_playing(&mut a);
    assert!(!a.chat.is_open());
    let mut list = ss2_ui::DrawList::default();
    a.chat.draw(&mut list);
    assert!(!list.texts.is_empty(), "the line of Bob");
}

/// The main menu is up, where "Continue" is offered when there is a save.
fn at_the_main_menu(a: &App) -> bool {
    matches!(a.menu.screen(), ScreenId::Title | ScreenId::MainContinue)
}

fn tick(a: &mut App) {
    a.advance(1.0 / 60.0);
}

/// A co-op host in the test room (as `the_other_seats_weapons_go_on_behind_the_hosts_pause_menu` makes one).
fn host_in_the_room() -> App {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.movies_on = false;
    let game = crate::level_session::GameData::from_vfs(Arc::new(ss2_vfs::MemoryVfs::new()));
    a.levels = Arc::new(Levels::new(Some(game.unwrap())));
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Host { port: 0 },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, TEST_ROOM_ID).unwrap());
    a
}

/// A single player in the test room with a folder of saves of his own.
fn alone_with_saves(name: &str) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ss2rs-flow-{name}-{}", std::process::id()));
    crate::save_writer::flush();
    let _ = std::fs::remove_dir_all(&dir);
    let mut a = app();
    a.save_dir = Some(dir.clone());
    a.start_level = Some(TEST_ROOM_ID.to_string());
    until_playing(&mut a);
    a.movies_on = false;
    (a, dir)
}

fn drop_saves(dir: &std::path::Path) {
    crate::save_writer::flush();
    let _ = std::fs::remove_dir_all(dir);
}

/// The team reaches the exit while the host reads a page or has a menu up: the level ends for everybody, as it does when
/// the host plays.
#[test]
fn a_host_with_a_menu_or_a_page_open_takes_the_level_exit() {
    for page in [false, true] {
        let mut a = host_in_the_room();
        if page {
            a.hud.open_netricsa(
                Vec::new(),
                super::netricsa::sample_level("x", String::new()),
            );
            assert!(a.netricsa_open());
        } else {
            a.pause();
            assert_eq!(a.state.scene, Scene::Menu);
        }
        tick(&mut a);
        assert!(a.level_end.is_none(), "nothing ended yet");
        the_exit_is_reached(&mut a, TEST_ROOM_ID);
        tick(&mut a);
        assert!(a.level_end.is_some(), "page {page}: the statistics are up");
        assert_eq!(a.state.scene, Scene::Playing, "the menu gave way");
        assert!(!a.netricsa_open(), "and so did the page");
        let Some(Phase::Playing(playing)) = &a.phase else {
            panic!("the host plays");
        };
        assert!(playing.exit_taken, "taken once");
        // Leaving the statistics goes on to the level the exit names.
        grace_over(&mut a);
        a.dispatch(UiInput::Nav(NavInput::Activate));
        assert!(matches!(a.phase, Some(Phase::Loading(_))), "page {page}");
    }
}

/// T08-158: a guest whose machine stood for a moment reads that the level is over and which level is next in one frame. The way on was
/// handed out in that frame and not again, so the guest sat at the statistics for good while the others played on.
#[test]
fn a_guest_who_hears_of_the_end_and_of_the_next_level_at_once_goes_on() {
    let args = |role| crate::coop_runtime::CoopArgs {
        role,
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut host = host_in_the_room();
    let role = crate::coop_runtime::CoopRole::Host { port };
    host.coop = Some(crate::coop_app::CoopApp::start(&args(role), TEST_ROOM_ID).unwrap());
    host.start_loading(TEST_ROOM_ID);
    until_playing(&mut host);
    let mut guest = host_in_the_room();
    let role = crate::coop_runtime::CoopRole::Client {
        addr: format!("127.0.0.1:{port}"),
    };
    guest.coop = Some(crate::coop_app::CoopApp::start(&args(role), TEST_ROOM_ID).unwrap());
    guest.start_loading(TEST_ROOM_ID);
    until_playing(&mut guest);
    let seated = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.session.seated().len() == 2,
        _ => false,
    };
    let both = |host: &mut App, guest: &mut App, what: &str, done: &dyn Fn(&App, &App) -> bool| {
        let until = Instant::now() + std::time::Duration::from_secs(20);
        while !done(host, guest) {
            assert!(Instant::now() < until, "{what}");
            tick(host);
            tick(guest);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    both(&mut host, &mut guest, "never seated", &|h, g| {
        seated(h) && seated(g)
    });
    for _ in 0..30 {
        tick(&mut host);
        tick(&mut guest);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // The guest's machine stands from here on. The host ends the level, reads and goes on.
    the_exit_is_reached(&mut host, TEST_ROOM_ID);
    tick(&mut host);
    assert!(host.level_end.is_some());
    grace_over(&mut host);
    host.dispatch(UiInput::Nav(NavInput::Activate));
    until_playing(&mut host);
    for _ in 0..10 {
        tick(&mut host);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(host.level_end.is_none());
    // A mark on the level the guest still has.
    let old = 1.0e6;
    let clock = |a: &App| match &a.phase {
        Some(Phase::Playing(playing)) => playing.animation_time,
        _ => old,
    };
    if let Some(Phase::Playing(playing)) = &mut guest.phase {
        playing.animation_time = old;
    }

    // The guest runs again, and is with the host in the new level soon after.
    both(&mut host, &mut guest, "the guest never went on", &|h, g| {
        clock(g) < old && seated(h) && seated(g)
    });
    assert!(guest.level_end.is_none());
}

/// A campaign's next level is not given up for the level list: with Escape the player is where "Continue" is.
#[test]
fn leaving_the_loading_screen_of_the_next_level_goes_to_the_main_menu() {
    let (mut a, dir) = alone_with_saves("esc-next");
    let next = a.levels.entries().into_iter().next().unwrap().id;
    a.finish_level(LevelOver {
        next: Some(next),
        missing: None,
        end_movie: None,
    });
    assert!(a.level_end.is_some());
    grace_over(&mut a);
    a.dispatch(UiInput::Nav(NavInput::Activate));
    assert!(matches!(a.phase, Some(Phase::Loading(_))), "the next level");
    assert!(a.pending_carry.is_some(), "with what the player carries");
    crate::save_writer::flush();
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(a.phase.is_none(), "the level is left");
    assert_eq!(a.state.scene, Scene::Menu);
    assert!(at_the_main_menu(&a), "at the main menu");
    assert!(a.slots.is_none() && a.continue_saves().next().is_some());
    drop_saves(&dir);
}

/// A level picked on its own has no automatic save to come back to: the list it came from stays.
#[test]
fn leaving_the_loading_screen_of_a_custom_level_goes_to_the_level_list() {
    let (mut a, dir) = alone_with_saves("esc-custom");
    a.custom_run = true;
    a.pending_carry = Some(carry_from_playing(match &a.phase {
        Some(Phase::Playing(p)) => p,
        _ => panic!("playing"),
    }));
    a.start_loading(TEST_ROOM_ID);
    a.dispatch(UiInput::Nav(NavInput::Back));
    assert!(matches!(a.phase, Some(Phase::Picking(_))));
    assert!(a.pending_carry.is_none());
    drop_saves(&dir);
}

/// The next level of the campaign that cannot be read: the main menu with the reason, not the list of levels.
#[test]
fn a_next_level_that_does_not_load_goes_to_the_main_menu_with_its_reason() {
    let (mut a, dir) = alone_with_saves("fails-next");
    a.pending_carry = Some(carry_from_playing(match &a.phase {
        Some(Phase::Playing(p)) => p,
        _ => panic!("playing"),
    }));
    a.start_loading("no_such_level");
    let until = Instant::now() + std::time::Duration::from_secs(20);
    while a.phase.is_some() {
        assert!(Instant::now() < until, "the load never failed");
        tick(&mut a);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(a.state.scene, Scene::Menu);
    assert!(at_the_main_menu(&a));
    let said = a.slots.as_ref().expect("the reason").view().message;
    assert!(
        said.is_some_and(|m| m.contains("could not be loaded")),
        "{said:?}"
    );
    drop_saves(&dir);
}

/// An exit that names a level this game does not have leaves the frozen room for the main menu, with a note.
#[test]
fn an_exit_to_a_level_that_is_not_installed_says_so_at_the_main_menu() {
    let (mut a, dir) = alone_with_saves("missing-next");
    the_exit_is_reached(&mut a, "7_9_not_here");
    tick(&mut a);
    assert!(a.level_end.is_some(), "the statistics come first");
    grace_over(&mut a);
    a.dispatch(UiInput::Nav(NavInput::Activate));
    assert!(a.phase.is_none(), "the player is not left in the room");
    assert_eq!(a.state.scene, Scene::Menu);
    assert!(at_the_main_menu(&a));
    let said = a.slots.as_ref().expect("the note").view().message;
    assert_eq!(
        said,
        Some("The next level (7_9_not_here) is not installed.")
    );
    drop_saves(&dir);
}

/// "Restart Chapter" stops the conversation that was going on: the lines, the HUD's queue (and the voice).
#[test]
fn a_restarted_chapter_stops_the_conversation() {
    let (mut a, dir) = alone_with_saves("restart-talk");
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    // A chapter to go back to, as the checkpoint tests make one.
    let start = playing.session.scene().start().position;
    let at = |x: f32| ss2_sim::Transform::from_translation([start.x + x, start.y, start.z]);
    let chapter = |id: u32, x: f32| {
        ss2_sim::Record {
            placement: Some(at(x)),
            ..ss2_sim::Record::new(id, "CChapterInfoEntity")
        }
        .member("CEntity", "1", ss2_sim::RecordValue::Int(id.into()))
        .member(
            "CChapterInfoEntity",
            "en_slHealth",
            ss2_sim::RecordValue::Int(100),
        )
        .member(
            "CChapterInfoEntity",
            "en_slArmor",
            ss2_sim::RecordValue::Int(0),
        )
    };
    playing.session.gameplay_mut().spawn_records(&[
        ss2_sim::Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            ss2_sim::RecordValue::Ref(Some(10)),
        ),
        chapter(10, 0.0),
    ]);
    tick(&mut a);
    let line = ss2_game::entities::ScriptMessage {
        player: ss2_sim::EntityId::from_u64(0),
        speaker: ss2_game::entities::Speaker::Netricsa,
        sound: None,
        text: "Old briefing".into(),
        stay: 30.0,
        jingle: None,
        clear: false,
        puppet: None,
    };
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    playing.said.say(&line);
    a.hud.say(Talker::Netricsa, "Old briefing", 30.0);
    assert!(!said_lines(&a).is_empty());
    assert!(a.hud.has_a_line());
    a.restart_chapter();
    assert!(
        said_lines(&a).is_empty(),
        "the lines a save would say again"
    );
    assert!(!a.hud.has_a_line(), "the HUD's queue");
    drop_saves(&dir);
}

fn said_lines(a: &App) -> Vec<ss2_game::entities::ScriptMessage> {
    match &a.phase {
        Some(Phase::Playing(p)) => p.said.open(),
        _ => panic!("playing"),
    }
}

/// A joined player's "Restart Chapter" and one in a level without a chapter say why nothing happened.
#[test]
fn a_restart_that_cannot_be_made_says_why() {
    let (mut a, dir) = alone_with_saves("restart-notes");
    let shown = |a: &App| a.hud.has_a_line();
    assert!(!shown(&a));
    // The test room has no chapter.
    a.restart_chapter();
    assert!(shown(&a), "no chapter: a note");
    a.hud.reset();
    assert!(!shown(&a));
    // A client.
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
    a.restart_chapter();
    assert!(shown(&a), "a client: a note");
    drop_saves(&dir);
}

/// A player who dies in a co-op game while Netricsa's page is open gets the page closed, so that the respawn is theirs.
#[test]
fn a_dead_co_op_player_has_netricsa_closed() {
    let mut a = host_in_the_room();
    a.hud.open_netricsa(
        Vec::new(),
        super::netricsa::sample_level("x", String::new()),
    );
    tick(&mut a);
    assert!(a.netricsa_open(), "alive: the page stays");
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    playing.session.hurt_by_world(1.0e6);
    tick(&mut a);
    tick(&mut a);
    let alive = match &a.phase {
        Some(Phase::Playing(p)) => p.session.vitals().is_alive(),
        _ => panic!("playing"),
    };
    assert!(!alive, "the player is dead");
    assert!(!a.netricsa_open(), "the page is closed");
}

/// T10-196: a player who is dead cannot open Netricsa's page: "Press fire to respawn" would be drawn over it, and the fire key
/// would do something else there. A living one can.
#[test]
fn a_dead_player_does_not_open_netricsa() {
    let (mut a, dir) = alone_with_saves("dead-netricsa");
    a.toggle_netricsa();
    assert!(a.netricsa_open(), "alive: it opens");
    a.toggle_netricsa();
    assert!(!a.netricsa_open());
    let Some(Phase::Playing(playing)) = &mut a.phase else {
        panic!("playing");
    };
    playing.session.hurt_by_world(1.0e6);
    tick(&mut a);
    tick(&mut a);
    let alive = match &a.phase {
        Some(Phase::Playing(p)) => p.session.vitals().is_alive(),
        _ => panic!("playing"),
    };
    assert!(!alive, "the player is dead");
    a.toggle_netricsa();
    assert!(!a.netricsa_open(), "no page over the prompts");
    drop_saves(&dir);
}

/// A key that is held down as the statistics come up (its repeats) does not leave them, and neither does one mashed in the
/// first moments; a fresh press after that does.
#[test]
fn a_held_or_mashed_key_does_not_leave_the_statistics() {
    let (mut a, dir) = alone_with_saves("held-key");
    let press = |a: &mut App, key, repeat| {
        let _ = a.event(PlatformEvent::Input(InputEvent::Key {
            key,
            pressed: true,
            repeat,
        }));
    };
    // Held in play: pressed there, and still down when the level ends.
    press(&mut a, KeyCode::NumpadEnter, false);
    a.show_statistics(None);
    // Mashed in the first moments: nothing.
    press(&mut a, KeyCode::Space, false);
    assert!(a.level_end.is_some());
    grace_over(&mut a);
    press(&mut a, KeyCode::NumpadEnter, true);
    press(&mut a, KeyCode::Space, true);
    assert!(a.level_end.is_some(), "a repeat is not a press");
    press(&mut a, KeyCode::Space, false);
    assert!(a.level_end.is_none(), "a fresh press leaves");
    drop_saves(&dir);
}
