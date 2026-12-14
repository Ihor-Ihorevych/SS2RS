//! A save made while playing `1_1_jungle` comes back (T10-045): the whole state is the same after
//! the load, and stays the same when both games are played on. Needs the game data.

use super::*;
use ss2_core::math::Vec3;
use ss2_platform_api::{ScriptStep, run_script};
use std::time::Instant;

const DT: Duration = Duration::from_nanos(16_666_667);

fn app(folder: &Path) -> Option<App> {
    let dir = ss2_testkit::game_data_dir().ok()?;
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut app = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    app.save_dir = Some(folder.to_path_buf());
    app.refresh_continue();
    Some(app)
}

fn until_playing(app: &mut App) {
    let until = Instant::now() + Duration::from_secs(120);
    while !app.is_playing() {
        assert!(Instant::now() < until, "the level never finished loading");
        run_script(app, [ScriptStep::Frame]);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn frames(app: &mut App, count: u64) {
    for index in 0..count {
        let _ = app.frame(&FrameInfo { index, delta: DT });
    }
}

fn playing(app: &mut App) -> &mut Playing {
    match &mut app.phase {
        Some(Phase::Playing(playing)) => playing,
        _ => panic!("not playing"),
    }
}

fn press(app: &mut App, key: KeyCode) {
    let event = |pressed| {
        ScriptStep::Event(PlatformEvent::Input(InputEvent::Key {
            key,
            pressed,
            repeat: false,
        }))
    };
    run_script(app, [event(true), event(false)]);
}

/// Where the trigger area called `name` is, on the ground of the valley.
fn detector(app: &mut App, name: &str) -> Vec3 {
    let gameplay = playing(app).session.gameplay();
    let at = gameplay
        .trigger_areas()
        .find(|(id, _)| gameplay.entity_name(*id) == Some(name))
        .map(|(_, area)| area.position)
        .expect("1_1 has the detector");
    Vec3::new(at.x, -1.0, at.z)
}

fn alive_enemies(app: &mut App) -> usize {
    playing(app).session.gameplay().alive_puppets().count()
}

/// The state and weapons of `app`, the sound commands nobody has played yet left out: a load
/// says again where the sounds stand.
fn state(app: &mut App) -> (Vec<u8>, String) {
    let playing = playing(app);
    let _ = playing.session.gameplay_mut().take_static_sound_commands();
    (
        playing.session.save_state().expect("the state encodes"),
        format!("{:?}", playing.weapons),
    )
}

/// Where two byte strings first part, for a failure that says something.
fn first_difference(a: &[u8], b: &[u8]) -> String {
    let at = a.iter().zip(b).position(|(x, y)| x != y);
    let at = at.unwrap_or_else(|| a.len().min(b.len()));
    let around = |bytes: &[u8]| {
        let from = at.saturating_sub(300);
        let to = (at + 60).min(bytes.len());
        String::from_utf8_lossy(&bytes[from..to]).replace(|c: char| !c.is_ascii_graphic(), ".")
    };
    format!(
        "lengths {} and {}, first difference at {at}:\n{}\n{}",
        a.len(),
        b.len(),
        around(a),
        around(b)
    )
}

fn assert_same(a: &mut App, b: &mut App, when: &str) {
    let (state_a, weapons_a) = state(a);
    let (state_b, weapons_b) = state(b);
    assert_eq!(weapons_a, weapons_b, "weapons {when}");
    assert!(
        state_a == state_b,
        "the states differ {when}: {}",
        first_difference(&state_a, &state_b)
    );
}

#[test]
fn a_quick_save_on_1_1_comes_back_and_plays_on_the_same() {
    let folder = tempfile::tempdir().expect("a folder");
    let Some(mut a) = app(folder.path()) else {
        eprintln!("skipped: no game data");
        return;
    };
    a.start_level = Some("1_1_jungle".to_string());
    until_playing(&mut a);
    assert!(
        folder.path().join(saves::AUTO_SAVE).is_file(),
        "a level start is saved"
    );

    // Something to remember: the two detectors of the first chapter bring the first enemies, an
    // item is picked up, shots are fired, and the player stands among them, hurt.
    playing(&mut a).session.set_respawn_on_fire(false);
    frames(&mut a, 120);
    for name in ["DetectorArea_SimbaPanic", "DetectorArea002"] {
        let at = detector(&mut a, name);
        playing(&mut a).session.teleport(at);
        frames(&mut a, 30);
    }
    let item = playing(&mut a)
        .session
        .gameplay()
        .item_positions()
        .next()
        .expect("1_1 has items");
    let among = playing(&mut a).session.feet();
    playing(&mut a).session.teleport(item);
    frames(&mut a, 30);
    playing(&mut a).session.teleport(among);
    playing(&mut a).session.set_vitals(150.0, 40.0);
    a.controls.on_event(&InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true,
    });
    frames(&mut a, 150);
    a.controls.release_all();
    playing(&mut a).session.set_vitals(63.0, 17.0);
    let enemies = alive_enemies(&mut a);
    eprintln!("{enemies} enemies alive at the save");
    assert!(enemies > 0, "the save is made with enemies about");

    let started = Instant::now();
    press(&mut a, KeyCode::F6);
    let quick = folder.path().join(saves::QUICK_SAVE);
    assert!(quick.is_file(), "F6 saves");
    eprintln!(
        "saved in {:?}, {} bytes on disk",
        started.elapsed(),
        std::fs::metadata(&quick).expect("the file").len()
    );

    let mut b = app(folder.path()).expect("the data is still there");
    assert_eq!(b.menu.screen(), ss2_ui::ScreenId::MainContinue);
    b.start_level = Some("1_1_jungle".to_string());
    until_playing(&mut b);
    // A fresh level, then the quick save over it.
    press(&mut b, KeyCode::F9);
    until_playing(&mut b);

    assert_same(&mut a, &mut b, "after the load");
    let feet = playing(&mut a).session.feet();
    assert_eq!(playing(&mut b).session.feet(), feet);
    assert_eq!(
        playing(&mut b).session.health(),
        playing(&mut a).session.health()
    );

    frames(&mut a, 300);
    frames(&mut b, 300);
    assert_same(&mut a, &mut b, "after five more seconds of play");

    // A death after a load goes back to the chapter's start, as it would have without it.
    for app in [&mut a, &mut b] {
        playing(app).session.set_respawn_on_fire(false);
        app.continue_after_game_over();
        app.capture_cursor(false);
    }
    frames(&mut a, 120);
    frames(&mut b, 120);
    assert_same(&mut a, &mut b, "after a return to the chapter's start");
}
