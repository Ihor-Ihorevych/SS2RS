//! A save made while playing `1_1_jungle` (also on a dinosaur), `1_2_ApproachingVillage`, `1_3_Village`,
//! `1_4_ApproachingCity` (in a turret, the rolling ball and the hover fighter), `1_5_City_Suburbs` (in the air
//! after a launch pad), `2_1_swamp`, `2_3_branchester` (the ledge trap in mid swing), `2_5_land_of_giants` (a match
//! still tied), `5_6_skyislands` (prisoners and balloons tied to a mover, the can game), the boss arena `2_6` or in
//! a first fight of `3_1`, `4_1`, `4_3`, `6_1`, `7_3` or `7_5` comes
//! back (T10-045): the whole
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
pub(super) fn state(app: &mut App) -> (Vec<u8>, String) {
    let playing = playing(app);
    let _ = playing.session.gameplay_mut().take_static_sound_commands();
    (
        playing.session.save_state().expect("the state encodes"),
        format!("{:?}", playing.weapons),
    )
}

/// Where two byte strings first part, for a failure that says something.
pub(super) fn first_difference(a: &[u8], b: &[u8]) -> String {
    let at = a.iter().zip(b).position(|(x, y)| x != y);
    let at = at.unwrap_or_else(|| a.len().min(b.len()));
    let around = |bytes: &[u8]| {
        let from = at.saturating_sub(150);
        let to = (at + 260).min(bytes.len());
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

/// A MessagePack value read back from a saved state, to say where two states first part.
#[derive(PartialEq, Debug)]
pub(super) enum Node {
    Leaf(String),
    List(Vec<Node>),
    Map(Vec<(Node, Node)>),
}

/// Read one value of `b` from `i` on.
pub(super) fn mp(b: &[u8], i: &mut usize) -> Node {
    let t = b[*i];
    *i += 1;
    let take = |n: usize, i: &mut usize| -> u64 {
        let mut v = 0u64;
        for _ in 0..n {
            v = (v << 8) | b[*i] as u64;
            *i += 1;
        }
        v
    };
    let leaf = |s: String| Node::Leaf(s);
    match t {
        0x00..=0x7f => leaf(format!("{t}")),
        0xe0..=0xff => leaf(format!("{}", t as i8)),
        0xc0 => leaf("nil".into()),
        0xc2 => leaf("false".into()),
        0xc3 => leaf("true".into()),
        0xcc => {
            let v = take(1, i);
            leaf(format!("{v}"))
        }
        0xcd => {
            let v = take(2, i);
            leaf(format!("{v}"))
        }
        0xce => {
            let v = take(4, i);
            leaf(format!("{v}"))
        }
        0xcf => {
            let v = take(8, i);
            leaf(format!("{v}"))
        }
        0xd0 => {
            let v = take(1, i);
            leaf(format!("{}", v as i8))
        }
        0xd1 => {
            let v = take(2, i);
            leaf(format!("{}", v as i16))
        }
        0xd2 => {
            let v = take(4, i);
            leaf(format!("{}", v as i32))
        }
        0xd3 => {
            let v = take(8, i);
            leaf(format!("{}", v as i64))
        }
        0xca => {
            let v = take(4, i);
            leaf(format!("f{}", f32::from_bits(v as u32)))
        }
        0xcb => {
            let v = take(8, i);
            leaf(format!("d{}", f64::from_bits(v)))
        }
        0xa0..=0xbf | 0xd9 | 0xda | 0xdb | 0xc4 | 0xc5 | 0xc6 => {
            let n = match t {
                0xa0..=0xbf => (t & 0x1f) as usize,
                0xd9 | 0xc4 => take(1, i) as usize,
                0xda | 0xc5 => take(2, i) as usize,
                _ => take(4, i) as usize,
            };
            let s = String::from_utf8_lossy(&b[*i..*i + n]).into_owned();
            *i += n;
            leaf(format!("{s:?}"))
        }
        0x90..=0x9f | 0xdc | 0xdd => {
            let n = match t {
                0x90..=0x9f => (t & 0xf) as usize,
                0xdc => take(2, i) as usize,
                _ => take(4, i) as usize,
            };
            Node::List((0..n).map(|_| mp(b, i)).collect())
        }
        0x80..=0x8f | 0xde | 0xdf => {
            let n = match t {
                0x80..=0x8f => (t & 0xf) as usize,
                0xde => take(2, i) as usize,
                _ => take(4, i) as usize,
            };
            Node::Map(
                (0..n)
                    .map(|_| {
                        let k = mp(b, i);
                        let v = mp(b, i);
                        (k, v)
                    })
                    .collect(),
            )
        }
        other => panic!("msgpack type {other:#x}"),
    }
}

/// The paths and values where `a` and `b` differ (the first dozen).
pub(super) fn node_diff(path: &str, a: &Node, b: &Node, out: &mut Vec<String>) {
    if out.len() > 12 {
        return;
    }
    match (a, b) {
        (Node::Map(x), Node::Map(y)) if x.len() == y.len() => {
            for ((k, v), (_, w)) in x.iter().zip(y) {
                let key = match k {
                    Node::Leaf(s) => s.clone(),
                    other => format!("{other:?}"),
                };
                node_diff(&format!("{path}.{key}"), v, w, out);
            }
        }
        (Node::List(x), Node::List(y)) if x.len() == y.len() => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                node_diff(&format!("{path}[{i}]"), v, w, out);
            }
        }
        _ => {
            if a != b {
                let t = |n: &Node| {
                    let s = format!("{n:?}");
                    s.chars().take(80).collect::<String>()
                };
                out.push(format!("{path}: {} vs {}", t(a), t(b)));
            }
        }
    }
}

fn assert_same(a: &mut App, b: &mut App, when: &str) {
    let (state_a, weapons_a) = state(a);
    let (state_b, weapons_b) = state(b);
    assert_eq!(weapons_a, weapons_b, "weapons {when}");
    if state_a != state_b {
        let x = mp(&state_a, &mut 0);
        let y = mp(&state_b, &mut 0);
        let mut out = Vec::new();
        node_diff("", &x, &y, &mut out);
        eprintln!("the states differ {when}:\n{}", out.join("\n"));
    }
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
pub(super) fn seen(app: &mut App) -> Vec<(&'static str, String)> {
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
        (
            "props: where they stand, how a hinge platform has turned",
            gameplay
                .alive_props()
                .map(|p| {
                    format!(
                        "{:?} {:?} {:?} {:?}",
                        p.entity,
                        p.position,
                        p.model_transform,
                        p.swing().map(ss2_game::hanging::Swing::angle)
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
        ),
        ("what scripts tied", format!("{:?}", gameplay.script_ties())),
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

/// The start of `2_1_swamp`, `4_1_wasteland` and `4_3_bone_yard`: the detectors near the start are walked into (they bring the first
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
    round_trip_from(level, None, scenario, true);
}

/// [`round_trip`] with the level started at its chapter `chapter`, and whether the save has to be made
/// with enemies about.
fn round_trip_from(
    level: &str,
    chapter: Option<&str>,
    scenario: fn(&mut App),
    enemies_about: bool,
) {
    let folder = tempfile::tempdir().expect("a folder");
    let Some(mut a) = app(folder.path()) else {
        eprintln!("skipped: no game data");
        return;
    };
    a.start_level = Some(level.to_string());
    a.start_chapter = chapter.map(str::to_string);
    until_playing(&mut a);
    crate::save_writer::flush();
    assert!(
        folder.path().join(saves::AUTO_SAVE).is_file(),
        "a level start is saved"
    );

    playing(&mut a).session.set_respawn_on_fire(false);
    scenario(&mut a);
    let enemies = alive_enemies(&mut a);
    eprintln!("{level}: {enemies} enemies alive at the save");
    assert!(
        enemies > 0 || !enemies_about,
        "the save is made with enemies about"
    );

    let started = Instant::now();
    press(&mut a, KeyCode::F6);
    // T03-098: written by the save thread.
    crate::save_writer::flush();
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

/// Sit in the ground ride nearest `near` (a dinosaur, the rolling ball, a hover fighter), play on until it
/// has one (at most 25 s), and drive it towards `to` for a few seconds.
fn drive(a: &mut App, near: Vec3, to: Vec3) {
    let ground = |a: &mut App| {
        let gameplay = playing(a).session.gameplay();
        gameplay
            .rides()
            .filter(|&id| {
                gameplay
                    .ride_profile(id)
                    .is_some_and(|p| matches!(p.kind, ss2_game::rides::RideKind::Ground(_)))
            })
            .filter_map(|id| Some((id, gameplay.puppet(id)?.position)))
            .min_by(|x, y| x.1.distance(near).total_cmp(&y.1.distance(near)))
    };
    for _ in 0..25 {
        if ground(a).is_some() {
            break;
        }
        frames(a, 60);
    }
    frames(a, 60);
    let (ride, at) = ground(a).expect("a ground ride is about");
    playing(a).session.teleport(at + Vec3::new(0.0, 1.0, 0.0));
    assert!(playing(a).session.enter_ride(ride, 0), "seated");
    frames(a, 30);
    assert_eq!(playing(a).session.riding(), Some(ride));
    walk_toward(a, to, 1.0, 3.0);
}

/// The dinosaur of `1_1_jungle`'s second chapter, ridden.
fn dinosaur(a: &mut App) {
    drive(a, Vec3::new(34.0, 1.8, -76.7), Vec3::new(34.0, 1.8, -40.0));
}

/// The rolling ball of `1_4`'s fifth chapter, rolled.
fn ball(a: &mut App) {
    frames(a, 300);
    drive(
        a,
        Vec3::new(-129.0, 59.0, 238.0),
        Vec3::new(-123.0, 62.0, 271.0),
    );
}

/// The hover fighter of `1_4`'s eighth chapter, flown over the ground.
fn fighter(a: &mut App) {
    drive(
        a,
        Vec3::new(170.0, 47.0, -188.0),
        Vec3::new(201.0, 46.0, -223.0),
    );
}

/// The first launch pad of `1_5`: the player is thrown by it and is in the air at the save.
fn launch_pad(a: &mut App) {
    frames(a, 30);
    let pad = {
        let gameplay = playing(a).session.gameplay();
        let (id, _) = gameplay.bouncers().next().expect("1_5 has a launch pad");
        gameplay.bouncer_placement(id).expect("it stands somewhere")
    };
    let at = pad.w_axis.truncate();
    playing(a).session.teleport(at + Vec3::new(0.0, 0.3, 0.0));
    for _ in 0..60 {
        frames(a, 1);
        if !playing(a).session.grounded() {
            break;
        }
    }
    frames(a, 12);
    eprintln!(
        "1_5: grounded {} at {:?}",
        playing(a).session.grounded(),
        playing(a).session.feet()
    );
}

#[test]
fn a_quick_save_on_a_dinosaur_of_1_1_comes_back_and_plays_on_the_same() {
    round_trip_from("1_1_jungle", Some("Chapter002"), dinosaur, false);
}

#[test]
fn a_quick_save_in_the_rolling_ball_of_1_4_comes_back_and_plays_on_the_same() {
    round_trip_from("1_4_ApproachingCity", Some("Chapter005"), ball, false);
}

#[test]
fn a_quick_save_in_the_hover_fighter_of_1_4_comes_back_and_plays_on_the_same() {
    round_trip_from("1_4_ApproachingCity", Some("Chapter008"), fighter, false);
}

#[test]
fn a_quick_save_in_the_air_after_a_launch_pad_of_1_5_comes_back_and_plays_on_the_same() {
    round_trip_from("1_5_City_Suburbs", None, launch_pad, false);
}

/// The trigger area called `name`, where it is.
fn area(app: &mut App, name: &str) -> Vec3 {
    let gameplay = playing(app).session.gameplay();
    gameplay
        .trigger_areas()
        .find(|(id, _)| gameplay.entity_name(*id) == Some(name))
        .map(|(_, area)| area.position)
        .unwrap_or_else(|| panic!("the level has {name}"))
}

/// The ledge trap at the start of `2_3_branchester`: the player steps on the detector of the ledge,
/// the macro gives the three motors of the hinge platforms their numbers, and the slabs are swung
/// up one after the other; the save is made in the first frame a slab is on its way.
fn ledge_trap(a: &mut App) {
    frames(a, 60);
    let at = area(a, "DetectorArea039");
    playing(a).session.teleport(at + Vec3::new(0.0, 1.0, 0.0));
    let on_its_way = |a: &mut App| {
        playing(a)
            .session
            .gameplay()
            .alive_props()
            .filter_map(|p| p.swing())
            .any(|s| s.angle() > 0.2 && s.angle() < 1.3)
    };
    for _ in 0..25 * 60 {
        frames(a, 1);
        if on_its_way(a) {
            break;
        }
    }
    assert!(on_its_way(a), "a slab is swinging at the save");
    let ties = playing(a).session.gameplay().script_ties();
    assert!(ties.0 > 0, "the motors have been given numbers: {ties:?}");
}

/// Play on for `seconds`, and say what scripts have tied by then.
fn tied_after(a: &mut App, seconds: u64) -> (usize, usize, usize, usize) {
    let before = playing(a).session.gameplay().script_ties();
    frames(a, seconds * 60);
    let after = playing(a).session.gameplay().script_ties();
    eprintln!("scripts tied: {before:?} then {after:?}");
    after
}

/// The match puzzle of `2_5_land_of_giants` (chapter 5): a match is tied to the world by its joint.
fn matches_tied(a: &mut App) {
    let before = playing(a).session.gameplay().script_ties();
    let after = tied_after(a, 10);
    assert!(after.1 > before.1, "a match is tied");
}

/// The prisoners (chapter 3) or the balloons (chapter 6) of `5_6_skyislands`, tied to the platforms
/// that fly them.
fn tied_to_movers(a: &mut App) {
    let after = tied_after(a, 10);
    assert!(after.2 > 0, "something is carried by a mover");
}

/// The can game of `5_6_skyislands`: a teleporter takes the player there, the
/// cans stand stacked, and a burst at them knocks them over: some are still falling at the save.
fn can_game(a: &mut App) {
    frames(a, 60);
    let at = area(a, "DetectorArea012");
    playing(a).session.teleport(at + Vec3::new(0.0, 1.0, 0.0));
    frames(a, 60 * 8);
    let cans: Vec<Vec3> = playing(a)
        .session
        .gameplay()
        .alive_props()
        .filter(|p| {
            p.model_path
                .as_deref()
                .is_some_and(|m| m.ends_with("Can.mdl"))
        })
        .map(|p| p.position)
        .collect();
    assert!(!cans.is_empty(), "the cans are set up");
    let stack = cans.iter().fold(Vec3::ZERO, |sum, &c| sum + c) / cans.len() as f32;
    playing(a)
        .session
        .teleport(Vec3::new(stack.x, stack.y - 0.6, stack.z - 7.0));
    frames(a, 10);
    playing(a).session.look_at(stack);
    fire(a, 40);
    frames(a, 6);
    let moved = playing(a)
        .session
        .gameplay()
        .alive_props()
        .filter(|p| {
            p.model_path
                .as_deref()
                .is_some_and(|m| m.ends_with("Can.mdl"))
        })
        .any(|p| !cans.iter().any(|c| c.distance(p.position) < 0.05));
    eprintln!("5_6: a can has moved: {moved}");
}

#[test]
fn a_quick_save_in_the_ledge_trap_of_2_3_comes_back_and_plays_on_the_same() {
    round_trip_from("2_3_branchester", None, ledge_trap, false);
}

#[test]
fn a_quick_save_with_a_match_tied_in_2_5_comes_back_and_plays_on_the_same() {
    round_trip_from(
        "2_5_land_of_giants",
        Some("Chapter005"),
        matches_tied,
        false,
    );
}

#[test]
fn a_quick_save_with_prisoners_on_a_flying_platform_of_5_6_comes_back_and_plays_on_the_same() {
    round_trip_from("5_6_skyislands", Some("Chapter003"), tied_to_movers, false);
}

#[test]
fn a_quick_save_with_balloons_on_a_mover_of_5_6_comes_back_and_plays_on_the_same() {
    round_trip_from("5_6_skyislands", Some("Chapter006"), tied_to_movers, false);
}

#[test]
fn a_quick_save_in_the_can_game_of_5_6_comes_back_and_plays_on_the_same() {
    round_trip_from("5_6_skyislands", None, can_game, false);
}

#[test]
fn a_quick_save_in_the_boss_fight_of_2_6_comes_back_and_plays_on_the_same() {
    round_trip("2_6_bossarena", first_fight);
}

// Chapters 3, 4, 6 and 7: the first fight of an early level of each.

#[test]
fn a_quick_save_on_3_1_comes_back_and_plays_on_the_same() {
    round_trip("3_1_chifang_suburbs", first_fight);
}

#[test]
fn a_quick_save_on_4_1_comes_back_and_plays_on_the_same() {
    round_trip("4_1_wasteland", swamp);
}

#[test]
fn a_quick_save_on_4_3_comes_back_and_plays_on_the_same() {
    round_trip("4_3_bone_yard", swamp);
}

#[test]
fn a_quick_save_on_6_1_comes_back_and_plays_on_the_same() {
    round_trip("6_1_compound", first_fight);
}

#[test]
fn a_quick_save_on_7_3_comes_back_and_plays_on_the_same() {
    round_trip("7_3_arenas_desertstadium", first_fight);
}

#[test]
fn a_quick_save_on_7_5_comes_back_and_plays_on_the_same() {
    round_trip("7_5_arenas_lavastadium", first_fight);
}

/// T09-855: a loaded game keeps the view it was saved in; "Restart Chapter" boots the player into
/// the options' view, and the beam of the weapon he held goes with it.
#[test]
fn a_load_keeps_the_view_and_a_restart_ends_the_old_weapons_beam() {
    let _ = ss2_testkit::require_game_data!();
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(folder.path()).expect("the game data");
    app.game.gameplay.prefers_third_person = false;
    app.start_loading("1_1_jungle");
    until_playing(&mut app);
    frames(&mut app, 30);
    playing(&mut app).session.set_third_person(true);
    press(&mut app, KeyCode::F6);
    frames(&mut app, 5);
    press(&mut app, KeyCode::F9);
    frames(&mut app, 2);
    until_playing(&mut app);
    frames(&mut app, 30);
    assert!(
        playing(&mut app).session.renders_in_third_person(),
        "loaded"
    );
    playing(&mut app).muzzle.beam_started(0.0);
    app.restart_chapter();
    assert!(!playing(&mut app).muzzle.beam_on());
    assert!(!playing(&mut app).session.renders_in_third_person());
}

/// T08-165: the levels that put a ball or a hovercraft where they go on in one have one for each player, also for those who
/// come in later: how many there are for one, two and three. In the eighth chapter of `1_4` the script adds one of its own
/// for a team; the last fight of `7_7` makes its fighter some seconds after the chapter's start.
#[test]
fn who_comes_in_late_finds_a_craft_of_their_own() {
    let _ = ss2_testkit::require_game_data!();
    let folder = tempfile::tempdir().unwrap();
    for (level, chapter, wanted) in [
        ("1_4_ApproachingCity", "Chapter005", [1, 2, 3]),
        ("1_4_ApproachingCity", "Chapter008", [1, 3, 4]),
        ("1_4_ApproachingCity", "Chapter009", [1, 2, 3]),
        ("5_1_Village", "Chapter004", [1, 2, 3]),
        ("5_2_SeasideTownApproaching", "Chapter004", [1, 2, 3]),
        ("5_2_SeasideTownApproaching", "Chapter005", [1, 2, 3]),
        ("7_7_Mental", "Chapter016", [0, 1, 3]),
    ] {
        let mut app = app(folder.path()).expect("the game data");
        app.start_level = Some(level.to_string());
        app.start_chapter = Some(chapter.to_string());
        until_playing(&mut app);
        frames(&mut app, 240);
        let session = &mut playing(&mut app).session;
        for (slot, wanted) in (0..3).zip(wanted) {
            if slot > 0 {
                assert!(session.seat_player(ss2_game::coop::PlayerSlot(slot), "Ann"));
                for _ in 0..240 {
                    session.step_seats(&[], 1.0 / 60.0);
                }
            }
            let gameplay = session.gameplay();
            let craft: Vec<_> = gameplay
                .rides()
                .filter(|r| {
                    gameplay
                        .puppet(*r)
                        .and_then(|p| p.params_path.as_deref())
                        .is_some_and(|p| p.contains("/Vehicles/"))
                })
                .map(|r| gameplay.entity_position(r).unwrap())
                .collect();
            assert_eq!(craft.len(), wanted, "{level} {chapter}: {craft:?}");
            for (i, a) in craft.iter().enumerate() {
                assert!(craft[i + 1..].iter().all(|b| (*a - *b).length() > 2.0));
            }
        }
    }
}

/// T08-167: a guest who drives over the real ground, 100 ms each way from the host, is moved by his keys at once and is
/// where the host has him a trip later: the ball and the hovercraft of `1_4` and a hovercraft of `5_1`.
#[test]
fn a_guest_drives_the_level_s_craft_as_the_host_does() {
    use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot};
    const TRIP: usize = 6;
    const DT: f32 = 1.0 / 60.0;
    let _ = ss2_testkit::require_game_data!();
    let seat = PlayerSlot(1);
    for (level, chapter, craft) in [
        ("1_4_ApproachingCity", "Chapter005", "RollingBall"),
        ("1_4_ApproachingCity", "Chapter009", "HoverFighter"),
        ("5_1_Village", "Chapter004", "HoverFighter"),
    ] {
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let [mut host, mut guest] = folders.each_ref().map(|folder| {
            let mut app = app(folder.path()).expect("the game data");
            app.start_level = Some(level.to_string());
            app.start_chapter = Some(chapter.to_string());
            until_playing(&mut app);
            app
        });
        frames(&mut host, 240);
        let host = &mut playing(&mut host).session;
        let guest = &mut playing(&mut guest).session;
        guest.become_replica(seat);
        assert!(CoopHost::add_player(host, seat, "Ann"));
        let ride = host
            .gameplay()
            .rides()
            .find(|r| {
                let puppet = host.gameplay().puppet(*r);
                puppet
                    .and_then(|p| p.params_path.as_deref())
                    .is_some_and(|p| p.contains(craft))
            })
            .expect("the craft");
        assert_eq!(host.as_seat(seat, |s| s.enter_ride(ride, 0)), Some(true));
        let mut up = std::collections::VecDeque::new();
        let mut down = std::collections::VecDeque::new();
        let mut there = Vec::new();
        let mut here = Vec::new();
        for tick in 1..=420_u32 {
            if down.len() > TRIP {
                let (at, acked, bytes, events): (u32, u32, Vec<u8>, Vec<Vec<u8>>) =
                    down.pop_front().unwrap();
                guest.apply_snapshot(at, acked, &bytes);
                for event in events {
                    guest.apply_event(&event);
                }
            }
            let input = NetInput {
                movement: match tick {
                    0..=59 => [0; 3],
                    60..=239 => [0, 0, 127],
                    240..=329 => [90, 0, 90],
                    _ => [0; 3],
                },
                yaw: tick as f32 * 0.004,
                ..NetInput::default()
            };
            guest.predict(tick, &input, DT);
            up.push_back((tick, input));
            let mut acked = 0;
            if up.len() > TRIP {
                let (at, input) = up.pop_front().unwrap();
                CoopHost::step(host, &[(seat, input)], DT);
                acked = at;
            }
            down.push_back((
                1000 + tick,
                acked,
                CoopHost::snapshot(host, seat),
                host.take_events(),
            ));
            there.push(host.gameplay().entity_position(ride).unwrap());
            here.push(
                guest
                    .own_ride()
                    .and_then(|r| guest.gameplay().entity_position(r)),
            );
        }
        let mut off: Vec<f32> = (60..there.len())
            .map(|t| here[t - TRIP].expect("he drives it").distance(there[t]))
            .collect();
        off.sort_by(f32::total_cmp);
        let (middle, worst) = (off[off.len() / 2], off[off.len() - 1]);
        let stats = guest.prediction_stats();
        let said = format!("{level} {chapter}: {middle} m, at most {worst} m apart, {stats:?}");
        assert!(there[60].distance(there[330]) > 20.0, "{said}");
        // The ball hits something on its way: the one moment they differ.
        assert!(middle < 0.05 && worst < 1.5, "{said}");
        assert!(stats.checks > 350 && stats.corrections <= 3, "{said}");
    }
}
