//! Another game in the level being played (roadmap T02-049): that nothing of the game before is in it.
//!
//! The tests on the test room always run. `again_compare` is run by name on an install, a release build:
//! `SS2_DATA_DIR=... cargo test --release -p ss2-app --lib again_compare -- --ignored --nocapture`, for every level or
//! `SS2_MEASURE_LEVEL`'s (several with commas). It plays each level a little (all that breaks broken, the doors opened,
//! the spawners started, the enemies killed), begins it again from its start, from a saved game and from its start after
//! that, and holds the session, the effects, the static collision, what the renderer was told and the pictures against
//! those of a level loaded whole, as it begins and after two seconds. It prints what the loads took.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ss2_core::math::Vec3;
use ss2_core::settings::{PlatformClass, Settings};
use ss2_game::triggers::GameEvent;
use ss2_platform_api::{AppHandler as _, FrameInfo};
use ss2_world::scene::LevelScene;

use super::super::tests::{app, until_playing};
use super::super::{App, Phase, Playing};
use crate::level_session::GameData;
use crate::particles_view::EffectFiles;
use crate::play::{Levels, Loading, Played, TEST_ROOM_ID};

fn frames(app: &mut App, count: usize) {
    for index in 0..count {
        app.frame(&FrameInfo {
            index: index as u64 + 1,
            delta: Duration::from_nanos(16_666_667),
        });
    }
}

fn playing(app: &App) -> &Playing {
    match &app.phase {
        Some(Phase::Playing(playing)) => playing,
        _ => panic!("not playing"),
    }
}

fn playing_mut(app: &mut App) -> &mut Playing {
    match &mut app.phase {
        Some(Phase::Playing(playing)) => playing,
        _ => panic!("not playing"),
    }
}

/// Whether the load going on has the level of the game before.
fn goes_on(app: &App) -> bool {
    match &app.phase {
        Some(Phase::Loading(loading)) => loading.kept.is_some(),
        _ => panic!("not loading"),
    }
}

fn in_the_test_room() -> App {
    let mut app = app();
    app.start_level = Some(TEST_ROOM_ID.to_owned());
    until_playing(&mut app);
    app
}

fn state(app: &App) -> Vec<u8> {
    playing(app).session.save_state().unwrap()
}

#[test]
fn a_restarted_level_keeps_its_scene_and_nothing_of_the_game() {
    let mut a = in_the_test_room();
    let new = state(&a);
    let scene: Arc<LevelScene> = playing(&a).session.scene().clone();
    // Time passes, he is hurt and the clocks run.
    frames(&mut a, 60);
    assert!(playing(&a).animation_time > 0.5, "time passed");
    assert_ne!(state(&a), new, "it was played");
    a.restart_level();
    assert!(goes_on(&a));
    until_playing(&mut a);
    let p = playing(&a);
    assert!(Arc::ptr_eq(p.session.scene(), &scene), "the same scene");
    assert_eq!(p.animation_time, 0.0);
    assert_eq!(state(&a), new, "a new game");
    // And it plays on as a new one does.
    frames(&mut a, 60);
    let mut b = in_the_test_room();
    frames(&mut b, 60);
    assert_eq!(state(&a), state(&b));
}

#[test]
fn only_the_same_level_of_the_same_files_and_options_begins_again() {
    let mut a = in_the_test_room();
    assert!(a.begins_again(TEST_ROOM_ID));
    assert!(!a.begins_again("1_1_jungle"), "another level");
    // Another choice of the crumbs is in the scene. (Without an install nothing is loaded by it.)
    let edges = a.game.video.anti_aliasing;
    a.game.video.anti_aliasing = Some(4);
    assert!(a.begins_again(TEST_ROOM_ID), "nothing was uploaded");
    a.game.video.anti_aliasing = edges;
    // A device that came since: the level is not on it.
    playing_mut(&mut a).uploaded = Some(3);
    assert!(!a.begins_again(TEST_ROOM_ID), "a lost device");
    playing_mut(&mut a).uploaded = None;
    assert!(a.begins_again(TEST_ROOM_ID));
    a.levels = Arc::new(Levels::new(None));
    assert!(!a.begins_again(TEST_ROOM_ID), "other files or mods");
    a.start_loading(TEST_ROOM_ID);
    assert!(!goes_on(&a), "so it is loaded whole");
    assert!(!a.begins_again(TEST_ROOM_ID), "nothing is being played");
    until_playing(&mut a);
    assert_eq!(state(&a), state(&in_the_test_room()));
}

#[test]
fn a_level_that_fails_to_begin_again_is_loaded_whole() {
    let mut a = in_the_test_room();
    let new = state(&a);
    let scene = playing(&a).session.scene().clone();
    frames(&mut a, 30);
    let (played, kept) = a.end_for_another().unwrap();
    // The level's file is gone, or anything else the loading thread has to say no to.
    let mut loading = Loading::start_again(
        a.levels.clone(),
        "no such level",
        a.game.gameplay.difficulty,
        played,
        kept,
    );
    loading.id = TEST_ROOM_ID.to_owned();
    a.phase = Some(Phase::Loading(loading));
    until_playing(&mut a);
    assert!(
        !Arc::ptr_eq(playing(&a).session.scene(), &scene),
        "read again"
    );
    assert_eq!(playing(&a).level_id, TEST_ROOM_ID);
    assert_eq!(state(&a), new);
}

/// How many meshes (of each kind) the renderer's world was given, by the numbers of two more. The renderer finds a
/// texture it has by what it holds, but takes every mesh for a new one.
fn meshes(app: &mut App) -> [usize; 2] {
    let renderer = app.renderer.as_mut().unwrap();
    let mesh = &LevelScene::test_room().models[0].parts[0].mesh;
    let bone = crate::mover_render::one_bone(mesh);
    [
        format!("{:?}", renderer.create_mesh(mesh).unwrap()),
        format!("{:?}", renderer.create_skinned_mesh(&bone).unwrap()),
    ]
    .map(|handle| {
        let number = handle.split("index: ").nth(1).unwrap();
        number.split(',').next().unwrap().parse().unwrap()
    })
}

/// The level's draws and the picture at its start.
fn drawn(app: &mut App) -> (String, Vec<u8>) {
    let camera = playing(app).session.camera();
    let renderer = app.renderer.as_mut().unwrap();
    let picture = renderer
        .render_world_to_image(&camera, None, crate::level_session::SKY)
        .unwrap()
        .pixels;
    let generation = renderer.world_generation();
    assert_eq!(playing(app).uploaded, Some(generation));
    let mut told = String::new();
    let world = playing(app).world.as_ref().unwrap();
    world.fingerprint(&mut told).unwrap();
    // The handles tell which upload of the app they are of; that is not compared.
    (
        told.replace(&format!("generation: {generation}"), ""),
        picture,
    )
}

/// On a graphics card: the level is on it once however often it begins, and when it cannot stay there (the renderer will
/// not have it, the device was lost meanwhile) the player still gets all of it.
#[test]
fn the_level_stays_on_the_graphics_card_or_is_uploaded_whole() {
    use ss2_render::{RenderError, Renderer};
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    a.renderer = match Renderer::new_offscreen((160, 90)) {
        Ok(renderer) => Some(renderer),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    // A mesh of a world that is gone, for later.
    let stale = {
        let renderer = a.renderer.as_mut().unwrap();
        let room = LevelScene::test_room();
        let upload = crate::level_session::upload(renderer, &room).unwrap();
        upload.static_batches[0].clone()
    };
    a.start_level = Some(TEST_ROOM_ID.to_owned());
    until_playing(&mut a);
    frames(&mut a, 3);
    let new = drawn(&mut a);
    let uploaded = playing(&a).uploaded;
    let textures = |a: &App| a.renderer.as_ref().unwrap().texture_memory();
    let there = textures(&a);
    let made = meshes(&mut a);
    for round in 1..=3 {
        frames(&mut a, 30);
        let asked = Instant::now();
        a.restart_level();
        assert!(goes_on(&a));
        until_playing(&mut a);
        // The test room is there at once; the loading screen is no flash.
        assert!(asked.elapsed() >= super::SHOWN_AT_LEAST);
        frames(&mut a, 3);
        assert_eq!(playing(&a).uploaded, uploaded, "not uploaded again");
        assert!(drawn(&mut a) == new, "as it began");
        assert_eq!(textures(&a), there, "nothing more on the card");
        // One of each is the count's own.
        assert_eq!(meshes(&mut a), made.map(|n| n + round));
    }
    // The renderer will not have the draws.
    let world = playing_mut(&mut a).world.as_mut().unwrap();
    world.static_batches.push(stale);
    a.restart_level();
    assert!(goes_on(&a));
    until_playing(&mut a);
    frames(&mut a, 3);
    assert_ne!(playing(&a).uploaded, uploaded, "uploaded whole");
    assert!(drawn(&mut a) == new);
    // The device goes while the level loads.
    let uploaded = playing(&a).uploaded;
    a.restart_level();
    assert!(goes_on(&a));
    a.renderer.as_mut().unwrap().clear_world();
    until_playing(&mut a);
    frames(&mut a, 3);
    assert_ne!(playing(&a).uploaded, uploaded);
    assert!(drawn(&mut a) == new);
}

#[test]
fn what_play_put_into_the_caches_does_not_reach_the_next_game() {
    let mut a = in_the_test_room();
    frames(&mut a, 30);
    let (Played { session, particles }, kept) = a.end_for_another().unwrap();
    assert!(a.phase.is_none());
    assert!(particles.is_none(), "the test room has no files");
    let ground = session.into_ground().unwrap();
    assert!(ground.nav.is_none());
    assert_eq!(kept.debris.pieces().len(), 0);
    assert!(kept.world.is_none() && kept.uploaded.is_none());
    assert!(kept.sounds.is_some());
}

/// Co-op: the host starts the level he is in again, and the guest who follows him to it has it there too.
#[test]
fn a_host_and_his_guest_both_go_on_from_the_level_they_are_in() {
    use crate::coop_runtime::{CoopArgs, CoopRole};
    use ss2_game::coop::PlayerSlot;
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let args = |role, name: &str| CoopArgs {
        role,
        name: name.into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    let mut host = app();
    host.coop_from_menu = true;
    host.coop_menu_args = Some(args(CoopRole::Host { port }, "Ann"));
    host.start_level = Some(TEST_ROOM_ID.to_owned());
    until_playing(&mut host);
    let mut guest = app();
    guest.coop_from_menu = true;
    guest.begin_coop_wait(&args(
        CoopRole::Client {
            addr: format!("127.0.0.1:{port}"),
        },
        "Bob",
    ));
    let until = Instant::now() + Duration::from_secs(30);
    // Both run until `done` says so of the two.
    let run = |host: &mut App, guest: &mut App, done: &mut dyn FnMut(&App, &App) -> bool| {
        while !done(host, guest) {
            assert!(Instant::now() < until, "never got there");
            frames(host, 1);
            frames(guest, 1);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let seated = |app: &App| app.is_playing() && playing(app).session.seated().len() == 2;
    run(&mut host, &mut guest, &mut |h, g| seated(h) && seated(g));
    let scene = |app: &App| Arc::as_ptr(playing(app).session.scene());
    let (hosts, guests) = (scene(&host), scene(&guest));
    let mut frame = 0;
    run(&mut host, &mut guest, &mut |_, _| {
        frame += 1;
        frame > 60
    });
    let time = playing(&host).session.stats().time;
    assert!(time > 0.5, "they played");
    host.restart_level();
    assert!(goes_on(&host));
    let mut followed = false;
    // Looked at as soon as the host plays again: on a slow machine the guest needs longer to come back than they had played.
    let mut anew = false;
    run(&mut host, &mut guest, &mut |h, g| {
        anew |= h.is_playing() && playing(h).session.stats().time < time;
        if matches!(&g.phase, Some(Phase::Loading(_))) {
            assert!(goes_on(g), "the guest has the level");
            followed = true;
        }
        followed && seated(h) && seated(g)
    });
    assert_eq!((scene(&host), scene(&guest)), (hosts, guests));
    assert!(anew, "a new game");
    assert!(playing(&host).session.seated().contains(&PlayerSlot(1)));
}

/// Rays down over the scene: what stands of its collision world.
fn heights(playing: &Playing) -> String {
    use ss2_physics::geometry::Ray;
    use ss2_physics::query::{QueryFilter, SpatialQuery as _};
    let world = playing.session.collision_world();
    let bounds = playing.session.scene().bounds().unwrap();
    let size = bounds.max - bounds.min;
    let mut out = String::new();
    for x in 0..64 {
        for z in 0..64 {
            let share = Vec3::new((x as f32 + 0.5) / 64.0, 1.0, (z as f32 + 0.5) / 64.0);
            let from = bounds.min + size * share + Vec3::Y;
            let ray = Ray::new(from, Vec3::NEG_Y).unwrap();
            let hit = world.raycast(&ray, size.y + 2.0, &QueryFilter::default());
            write!(out, "{:?}", hit.map(|h| (h.point, h.material))).unwrap();
        }
    }
    out
}

/// Everything of the game now, by name, in words, and the picture he sees.
struct Look {
    parts: Vec<(&'static str, String)>,
    picture: Vec<u8>,
    /// The effect files that are read. The level begun again may have more, those the game before came to need: they
    /// are the install's, and nothing asks for them but by name.
    effects: EffectFiles,
}

fn look(app: &mut App) -> Look {
    let (told, picture) = drawn(app);
    let playing = playing(app);
    let particles = playing.particles.as_ref().unwrap();
    let mut effects = String::new();
    particles.fingerprint(false, &mut effects).unwrap();
    let skinned = app.renderer.as_ref().unwrap().skinned_count();
    Look {
        parts: vec![
            ("session", format!("{:?}", state(app))),
            ("told", told),
            ("ground", heights(playing)),
            ("effects", effects),
            (
                "drawn",
                format!("{skinned} {}", playing.debris.pieces().len()),
            ),
        ],
        picture,
        effects: particles.files().clone(),
    }
}

/// What differs between two looks: the name and where the words part, the picture with how many of its pixels.
fn differs(new: &Look, other: &Look) -> Vec<String> {
    let mut out = Vec::new();
    for ((name, a), (_, b)) in new.parts.iter().zip(&other.parts) {
        if a != b {
            let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
            let near = |s: &str| {
                let part = &s.as_bytes()[same.saturating_sub(60).min(s.len())..];
                String::from_utf8_lossy(&part[..part.len().min(160)]).into_owned()
            };
            out.push(format!("{name}: {} | {}", near(a), near(b)));
        }
    }
    for (path, effect) in &new.effects {
        let there = other.effects.get(path);
        if there.map(|e| format!("{e:?}")) != Some(format!("{effect:?}")) {
            out.push(format!("effect file {path}"));
        }
    }
    let pixels = crate::test_frames::differing_pixels(&new.picture, &other.picture);
    if pixels > 0 {
        out.push(format!("{pixels} pixels"));
    }
    out
}

/// As it begins and after two seconds.
fn looks(app: &mut App) -> [Look; 2] {
    frames(app, 6);
    let first = look(app);
    frames(app, 120);
    [first, look(app)]
}

/// Load until the player has the level: how long that took, and the longest frame of it.
fn load(app: &mut App, begin: impl FnOnce(&mut App)) -> (Duration, Duration) {
    let started = Instant::now();
    begin(app);
    let mut longest = started.elapsed();
    while !app.is_playing() || app.entering() || app.covered > 0 {
        assert!(started.elapsed() < Duration::from_secs(120), "never loaded");
        let frame = Instant::now();
        frames(app, 1);
        longest = longest.max(frame.elapsed());
        std::thread::sleep(Duration::from_millis(1));
    }
    (started.elapsed(), longest)
}

fn open(dir: &Path) -> Option<App> {
    let game = GameData::from_vfs(Arc::new(ss2_vfs::mount_install(dir).unwrap())).unwrap();
    let mut app = App::new(
        Settings::for_platform(PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    let Ok(renderer) = ss2_render::Renderer::new_offscreen((320, 180)) else {
        eprintln!("SKIPPED (no GPU adapter)");
        return None;
    };
    app.renderer = Some(renderer);
    // He lives through it, and the state says so: in every app that is compared.
    app.dev.run("sv_cheats 1");
    app.dev.run("god");
    Some(app)
}

/// A game in the level: it breaks, opens, spawns and kills. Returns how much of each there was.
fn play(app: &mut App) -> [usize; 4] {
    frames(app, 30);
    let world = playing_mut(app).session.gameplay_mut();
    let breakables: Vec<_> = world.static_breakables().map(|s| s.entity).collect();
    for (i, &id) in breakables.iter().enumerate() {
        world.break_static(id, i % 2 == 0);
    }
    let doors: Vec<_> = world.doors().map(|(id, _)| id).collect();
    for &id in &doors {
        world.door_unlock(id);
        world.door_open(id);
    }
    let spawners: Vec<_> = world.spawner_ids().collect();
    for &target in &spawners {
        let event = GameEvent::Trigger {
            target,
            source: None,
        };
        world.send_event_after(event, 0.0);
    }
    let names = playing(app).session.gameplay().cheat_spawn_names();
    for name in names.iter().take(3) {
        let _ = playing_mut(app).session.cheat_spawn(name, 2);
    }
    frames(app, 120);
    let killed = playing_mut(app).session.cheat_kill_all();
    frames(app, 60);
    [breakables.len(), doors.len(), spawners.len(), killed]
}

fn ms(times: (Duration, Duration)) -> String {
    format!("{} ({})", times.0.as_millis(), times.1.as_millis())
}

#[test]
#[ignore = "a comparison over the install, run by name"]
fn again_compare() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("SKIPPED (no SS2_DATA_DIR)");
        return;
    };
    ss2_core::logging::init_for_tests();
    let _gpu = crate::test_frames::gpu_guard();
    let saves = tempfile::tempdir().unwrap();
    let Some(mut whole) = open(&dir) else {
        return;
    };
    let mut again = open(&dir).unwrap();
    let ids: Vec<String> = match std::env::var("SS2_MEASURE_LEVEL") {
        Ok(ids) => ids.split(',').map(str::to_owned).collect(),
        Err(_) => whole.levels.entries().into_iter().map(|e| e.id).collect(),
    };
    let save: PathBuf = saves.path().join("again.ss2save");
    let mut different = Vec::new();
    for id in ids {
        let at = Instant::now();
        let enter = |app: &mut App| {
            app.leave_game();
            load(app, |app| app.start_loading(&id))
        };
        enter(&mut whole);
        let new = looks(&mut whole);
        // How equal two whole loads are.
        enter(&mut again);
        let same = looks(&mut again);
        let of = play(&mut again);
        // Only now: an offscreen renderer has no window to draw to, which each frame takes for a lost device and saves the
        // game for.
        again.save_dir = Some(saves.path().to_path_buf());
        again.write_save("again.ss2save", "").unwrap();
        crate::save_writer::flush();
        again.save_dir = None;
        let memory = |app: &App| app.renderer.as_ref().unwrap().texture_memory();
        let played = memory(&again);
        // From its start.
        let took = load(&mut again, |app| {
            app.restart_level();
            assert!(goes_on(app), "{id} is loaded whole");
        });
        let restarted = looks(&mut again);
        let after = memory(&again);
        let made = meshes(&mut again);
        // From the saved game, over what is played now.
        play(&mut again);
        let took_save = load(&mut again, |app| {
            app.load_save(Some(save.clone())).unwrap();
            assert!(goes_on(app), "{id} is loaded whole");
        });
        let loaded = looks(&mut again);
        // And from its start once more, after the saved game: nothing of that is left either.
        play(&mut again);
        load(&mut again, |app| {
            app.restart_level();
            assert!(goes_on(app), "{id} is loaded whole");
        });
        let last = looks(&mut again);
        let more = meshes(&mut again);
        let more = [more[0] - made[0] - 1, more[1] - made[1] - 1];
        let took_whole = load(&mut whole, |app| {
            app.leave_game();
            app.load_save(Some(save.clone())).unwrap();
            assert!(!goes_on(app));
        });
        let loaded_whole = looks(&mut whole);
        println!(
            "{id} {of:?} ms (longest frame): whole {}, again {}, a save again {}; {} textures of {} KiB, then {} of {}, \
             at last {}; {more:?} meshes more; {} s in all",
            ms(took_whole),
            ms(took),
            ms(took_save),
            played.textures,
            played.bytes / 1024,
            after.textures,
            after.bytes / 1024,
            memory(&again).textures,
            at.elapsed().as_secs()
        );
        for (what, a, b) in [
            ("two whole loads", &new, &same),
            ("restarted", &new, &restarted),
            ("a saved game", &loaded_whole, &loaded),
            ("restarted after it", &new, &last),
        ] {
            for (when, a, b) in [("as it begins", &a[0], &b[0]), ("later", &a[1], &b[1])] {
                let differs = differs(a, b);
                if !differs.is_empty() {
                    println!("    {what}, {when}: {}", differs.join(", "));
                    if what != "two whole loads" {
                        different.push(format!("{id} {what} {when}"));
                    }
                }
            }
        }
    }
    assert!(different.is_empty(), "{different:?}");
}
