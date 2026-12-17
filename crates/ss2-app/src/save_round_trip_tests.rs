//! A save made while playing `1_1_jungle`, `1_2_ApproachingVillage`, `1_3_Village`, `1_4_ApproachingCity`
//! (in a ride) or `2_1_swamp` comes back (T10-045): the whole
//! state is the same after the load, what a player would notice (where they stand, their health, ammo and
//! weapon, the enemies and their health, the music, what was picked up, the doors and movers, what the
//! scripts say) is the same, and all of it stays the same when both games are played on. Needs the game data.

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

/// Hold the forward key and walk towards `to` (turning to it every frame) for at most `seconds`, or
/// until within `reach` of it.
fn walk_toward(app: &mut App, to: Vec3, reach: f32, seconds: f32) {
    let key = |app: &mut App, pressed| {
        run_script(
            app,
            [ScriptStep::Event(PlatformEvent::Input(InputEvent::Key {
                key: KeyCode::W,
                pressed,
                repeat: false,
            }))],
        );
    };
    key(app, true);
    for index in 0..(seconds * 60.0) as u64 {
        let feet = playing(app).session.feet();
        if Vec3::new(to.x - feet.x, 0.0, to.z - feet.z).length() <= reach {
            break;
        }
        let eye = playing(app).session.camera().position;
        playing(app).session.look_at(Vec3::new(to.x, eye.y, to.z));
        let _ = app.frame(&FrameInfo { index, delta: DT });
    }
    key(app, false);
}

/// Hold the left mouse button for `count` frames.
fn fire(app: &mut App, count: u64) {
    app.controls.on_event(&InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true,
    });
    frames(app, count);
    app.controls.release_all();
}

/// What a player would notice of the game `app` is playing, one named line each.
fn seen(app: &mut App) -> Vec<(&'static str, String)> {
    let playing = playing(app);
    let session = &playing.session;
    let gameplay = session.gameplay();
    let weapons = playing.weapons.as_ref();
    let stats = session.stats();
    vec![
        ("feet", format!("{:?}", session.feet())),
        (
            "health and armor",
            format!("{} {}", session.health(), session.armor()),
        ),
        ("deaths", session.deaths().to_string()),
        ("riding", format!("{:?}", session.riding())),
        (
            "weapon held",
            format!("{:?}", weapons.and_then(|w| w.current())),
        ),
        ("weapons owned", format!("{:?}", weapons.map(|w| w.owned()))),
        (
            "ammo",
            format!("{:?}", weapons.map(|w| format!("{:?}", w.ammo()))),
        ),
        ("pickups", format!("{:?}", session.pickups())),
        (
            "kills and time",
            format!("{} {:.3}", stats.kills, stats.time),
        ),
        (
            "enemies alive and their health",
            gameplay
                .alive_puppets()
                .map(|p| format!("{:?} {:?} {}", p.entity, p.position, p.health))
                .collect::<Vec<_>>()
                .join("; "),
        ),
        (
            "items still lying about",
            format!("{:?}", gameplay.item_positions().collect::<Vec<_>>()),
        ),
        ("music", format!("{:?}", gameplay.music_view())),
        (
            "chapters",
            format!(
                "{:?} shut down {}",
                gameplay.chapter_chain(),
                gameplay.chapter_shut_down_count()
            ),
        ),
        (
            "doors",
            gameplay
                .doors()
                .map(|(id, door)| format!("{id:?} {door:?}"))
                .collect::<Vec<_>>()
                .join("; "),
        ),
        (
            "movers",
            gameplay
                .movers()
                .map(|(id, mover)| format!("{id:?} {mover:?}"))
                .collect::<Vec<_>>()
                .join("; "),
        ),
    ]
}

/// The script events since the last call, as `name@object`.
fn script_events(app: &mut App) -> Vec<String> {
    let gameplay = playing(app).session.gameplay_mut();
    gameplay
        .take_event_log()
        .into_iter()
        .map(|(name, object)| {
            let object = object.and_then(|o| gameplay.entity_name(o)).unwrap_or("?");
            format!("{name}@{object}")
        })
        .collect()
}

fn assert_same_seen(a: &mut App, b: &mut App, when: &str) {
    let differing: Vec<String> = seen(a)
        .into_iter()
        .zip(seen(b))
        .filter(|((_, from_a), (_, from_b))| from_a != from_b)
        .map(|((what, from_a), (_, from_b))| {
            format!("{what}:\n  original {from_a}\n  loaded   {from_b}")
        })
        .collect();
    assert!(
        differing.is_empty(),
        "{when}, differing:\n{}",
        differing.join("\n")
    );
}

/// The first chapter of `1_1_jungle`: the two detectors bring the first enemies, an item is picked
/// up, shots are fired, and the player stands among them, hurt.
fn jungle(a: &mut App) {
    frames(a, 120);
    // On foot towards the first detector, then on to the second.
    let first = detector(a, "DetectorArea_SimbaPanic");
    playing(a)
        .session
        .teleport(first + Vec3::new(-12.0, 0.0, 0.0));
    walk_toward(a, first, 1.0, 8.0);
    for name in ["DetectorArea_SimbaPanic", "DetectorArea002"] {
        let at = detector(a, name);
        playing(a).session.teleport(at);
        frames(a, 30);
    }
    let item = playing(a)
        .session
        .gameplay()
        .item_positions()
        .next()
        .expect("1_1 has items");
    let among = playing(a).session.feet();
    playing(a).session.teleport(item);
    frames(a, 30);
    playing(a).session.teleport(among);
    playing(a).session.set_vitals(150.0, 40.0);
    fire(a, 150);
    playing(a).session.set_vitals(63.0, 17.0);
}

/// The first chapters of `1_2_ApproachingVillage`: on foot to the detector that starts the second
/// chapter, then into the fight in front of the river, shooting.
fn village(a: &mut App) {
    frames(a, 120);
    let detector = Vec3::new(-70.0, 9.0, 252.0);
    playing(a)
        .session
        .teleport(detector + Vec3::new(0.0, 0.0, 10.0));
    walk_toward(a, detector, 1.0, 6.0);
    frames(a, 60);
    playing(a).session.teleport(Vec3::new(-59.0, 5.0, 207.0));
    frames(a, 240);
    playing(a).session.set_vitals(150.0, 40.0);
    fire(a, 180);
    playing(a).session.set_vitals(63.0, 17.0);
}

/// Play on from the start until an enemy is about (at most 25 s), then turn to the nearest and shoot.
fn first_fight(a: &mut App) {
    for _ in 0..25 {
        frames(a, 60);
        if alive_enemies(a) > 0 {
            break;
        }
    }
    frames(a, 90);
    let feet = playing(a).session.feet();
    let nearest = playing(a)
        .session
        .gameplay()
        .alive_puppets()
        .map(|p| p.position)
        .min_by(|x, y| x.distance(feet).total_cmp(&y.distance(feet)));
    if let Some(at) = nearest {
        playing(a).session.look_at(at);
    }
    playing(a).session.set_vitals(150.0, 40.0);
    fire(a, 150);
    playing(a).session.set_vitals(63.0, 17.0);
}

/// The start of `2_1_swamp`: the detectors near the start are walked into (they bring the first
/// enemies), then the fight.
fn swamp(a: &mut App) {
    frames(a, 120);
    let start = playing(a).session.feet();
    let gameplay = playing(a).session.gameplay();
    let mut near: Vec<Vec3> = gameplay
        .trigger_areas()
        .map(|(_, area)| area.position)
        .filter(|at| at.distance(start) < 70.0)
        .collect();
    near.sort_by(|x, y| x.distance(start).total_cmp(&y.distance(start)));
    for at in near {
        playing(a).session.teleport(at + Vec3::new(0.0, 1.0, 0.0));
        frames(a, 30);
    }
    playing(a).session.teleport(start);
    first_fight(a);
}

/// The approach to the city: the nearest ride (the level has turrets) is boarded, then the fight.
fn city(a: &mut App) {
    frames(a, 60);
    let feet = playing(a).session.feet();
    let gameplay = playing(a).session.gameplay();
    let ride = gameplay
        .rides()
        .filter(|&id| gameplay.ride_profile(id).is_some())
        .filter_map(|id| Some((id, gameplay.puppet(id)?.position)))
        .min_by(|x, y| x.1.distance(feet).total_cmp(&y.1.distance(feet)));
    match ride {
        Some((id, at)) => {
            eprintln!("1_4: boarding a ride {at:?} from {feet:?}");
            playing(a).session.teleport(at + Vec3::new(0.0, 1.0, 0.0));
            let boarded = playing(a).session.enter_ride(id, 0);
            eprintln!("1_4: boarded {boarded}");
        }
        None => eprintln!("1_4: no ride in the level"),
    }
    frames(a, 30);
    first_fight(a);
}

/// Play `level` through `scenario`, quick save, load into a fresh app, and play both on.
fn round_trip(level: &str, scenario: fn(&mut App)) {
    let folder = tempfile::tempdir().expect("a folder");
    let Some(mut a) = app(folder.path()) else {
        eprintln!("skipped: no game data");
        return;
    };
    a.start_level = Some(level.to_string());
    until_playing(&mut a);
    assert!(
        folder.path().join(saves::AUTO_SAVE).is_file(),
        "a level start is saved"
    );

    playing(&mut a).session.set_respawn_on_fire(false);
    scenario(&mut a);
    let enemies = alive_enemies(&mut a);
    eprintln!("{level}: {enemies} enemies alive at the save");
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
    b.start_level = Some(level.to_string());
    until_playing(&mut b);
    // A fresh level, then the quick save over it.
    press(&mut b, KeyCode::F9);
    until_playing(&mut b);

    assert_same_seen(&mut a, &mut b, "after the load");
    assert_same(&mut a, &mut b, "after the load");

    // The scripts' events from here on are the same too.
    for app in [&mut a, &mut b] {
        playing(app).session.gameplay_mut().set_event_log(true);
        let _ = script_events(app);
    }
    for part in 1..=4 {
        frames(&mut a, 150);
        frames(&mut b, 150);
        let when = format!("after {} s more of play", part * 5 / 2);
        assert_same_seen(&mut a, &mut b, &when);
        assert_same(&mut a, &mut b, &when);
    }
    assert_eq!(
        script_events(&mut a),
        script_events(&mut b),
        "the scripts' events after ten seconds more of play"
    );
    assert_same(&mut a, &mut b, "after ten more seconds of play");

    // A death after a load goes back to the chapter's start, as it would have without it.
    for app in [&mut a, &mut b] {
        playing(app).session.set_respawn_on_fire(false);
        app.continue_after_game_over();
        app.capture_cursor(false);
    }
    frames(&mut a, 120);
    frames(&mut b, 120);
    assert_same_seen(&mut a, &mut b, "after a return to the chapter's start");
    assert_same(&mut a, &mut b, "after a return to the chapter's start");
}

#[test]
fn a_quick_save_on_1_1_comes_back_and_plays_on_the_same() {
    round_trip("1_1_jungle", jungle);
}

#[test]
fn a_quick_save_on_1_2_comes_back_and_plays_on_the_same() {
    round_trip("1_2_ApproachingVillage", village);
}

#[test]
fn a_quick_save_on_1_3_comes_back_and_plays_on_the_same() {
    round_trip("1_3_Village", first_fight);
}

#[test]
fn a_quick_save_on_1_4_in_a_ride_comes_back_and_plays_on_the_same() {
    round_trip("1_4_ApproachingCity", city);
}

#[test]
fn a_quick_save_on_2_1_comes_back_and_plays_on_the_same() {
    round_trip("2_1_swamp", swamp);
}
