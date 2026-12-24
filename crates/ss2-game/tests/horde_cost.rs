//! Data-gated measurements (roadmap T09-327): what a level's load, the game's simulation step and
//! a horde's think step cost, with the install's levels and records.
//!
//! Run them by hand on a release build:
//! `cargo test --release -p ss2-game --test horde_cost -- --ignored --nocapture --test-threads 1`.
//! Each result is one line `cost <scene> <metric> <value>`, so that runs can be compared by a script.
//! The numbers they gave are in `docs/PROFILING.md`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use ss2_core::math::Vec3;
use ss2_game::entities::GameplayWorld;
use ss2_game::play::{PlayInput, PlaySession, SpawnedLevel};
use ss2_sim::{MemberKey, Record, RecordMember, RecordValue, Transform};
use ss2_vfs::Vfs;
use ss2_vfs::levels::{LevelInfo, discover_levels};
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

const DT: f32 = 1.0 / 60.0;

fn level(vfs: &ss2_vfs::LayeredVfs, part: &str) -> LevelInfo {
    discover_levels(vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains(part))
        .expect("the level")
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn cost(scene: &str, metric: &str, value: f64) {
    println!("cost {scene} {metric} {value:.4}");
}

/// The level, entered as the app enters it (`build_session` of `ss2-app`), each stage timed.
fn enter(vfs: &ss2_vfs::LayeredVfs, part: &str, report: bool) -> (PlaySession, Vec<u8>) {
    let info = level(vfs, part);
    let bytes = vfs.read(&info.wld).unwrap();
    let stage = |name: &str, since: Instant| {
        if report {
            cost(&format!("load_{part}"), name, ms(since));
        }
    };
    let whole = Instant::now();
    let t = Instant::now();
    let scene = load_level(vfs, &info.wld, &LoadOptions::default(), &mut |_| {}).unwrap();
    stage("scene_ms", t);
    let t = Instant::now();
    let physics = build_static(&scene).unwrap();
    stage("collision_ms", t);
    let t = Instant::now();
    let spawned = SpawnedLevel::from_wld_bytes(&bytes).unwrap();
    stage("spawn_ms", t);
    let t = Instant::now();
    let mut session = PlaySession::new(Arc::new(scene), physics);
    session.adopt_spawned_level(spawned);
    session.load_difficulty_table(vfs);
    session.resolve_enemy_attacks(vfs);
    session.resolve_kill_scores(vfs);
    session.resolve_player_cameras(vfs);
    session.load_spawner_tweaks(vfs, &info.id);
    session.resolve_macro_files(vfs);
    stage("resolve_ms", t);
    stage("total_ms", whole);
    (session, bytes)
}

/// Step `session` for `ticks` ticks with the player standing and alive; the cost of each step.
fn run(session: &mut PlaySession, ticks: usize) -> Vec<f64> {
    let input = PlayInput::default();
    (0..ticks)
        .map(|_| {
            session.set_vitals(100_000.0, 100_000.0);
            let t = Instant::now();
            session.update(&input, DT);
            ms(t)
        })
        .collect()
}

fn report(scene: &str, mut ticks: Vec<f64>) {
    let mean = ticks.iter().sum::<f64>() / ticks.len() as f64;
    ticks.sort_by(f64::total_cmp);
    let at = |q: f64| ticks[((ticks.len() - 1) as f64 * q) as usize];
    cost(scene, "mean_ms", mean);
    cost(scene, "median_ms", at(0.5));
    cost(scene, "p99_ms", at(0.99));
}

/// What was alive and busy, so that a fast scene is not one in which nothing happened.
fn activity(scene: &str, world: &GameplayWorld) {
    let puppets = world.alive_puppets().count();
    let fighting = world
        .alive_puppets()
        .filter(|p| p.blackboard.foe.is_some())
        .count();
    cost(scene, "puppets", puppets as f64);
    cost(scene, "with_foe", fighting as f64);
    cost(scene, "props", world.alive_props().count() as f64);
}

/// The floor places around `from`, nearest first, within `range` metres.
fn floor_places(bytes: &[u8], from: Vec3, range: std::ops::Range<f32>) -> Vec<Vec3> {
    let nav = NavGraph::from_wld_bytes(bytes)
        .unwrap()
        .expect("a navigation mesh");
    let mut places: Vec<Vec3> = nav
        .mesh()
        .nodes
        .iter()
        .map(|n| n.center())
        .filter(|p| range.contains(&p.distance(from)))
        .collect();
    places.sort_by(|a, b| a.distance(from).total_cmp(&b.distance(from)));
    places
}

/// Up to `count` records of the level that have members of `owner` and name a file in one of
/// `files`, one for each file.
fn kinds(bytes: &[u8], owner: &str, files: &[&str], count: usize) -> Vec<Record> {
    let records = ss2_sim::wld_records::world_records(bytes).unwrap();
    let mut by_file = BTreeMap::new();
    for record in records {
        let file =
            files
                .iter()
                .find_map(|name| match record.find(&MemberKey::named(owner, name)) {
                    Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => {
                        Some(p.to_ascii_lowercase())
                    }
                    _ => None,
                });
        if let Some(file) = file.filter(|f| !f.contains("boss")) {
            by_file.entry(file).or_insert(record);
        }
    }
    by_file.into_values().take(count).collect()
}

/// `n` free copies of `kinds`, in turn, at `places`: no spawner holds them back.
fn copies(
    kinds: &[Record],
    owner: &str,
    links: [&str; 2],
    n: usize,
    places: &[Vec3],
) -> Vec<Record> {
    assert!(!kinds.is_empty() && !places.is_empty());
    (0..n)
        .map(|i| {
            let mut record = kinds[i % kinds.len()].clone();
            // More copies than places stand beside the earlier ones.
            let round = (i / places.len()) as f32;
            let at = places[i % places.len()] + Vec3::new(round * 1.1, 0.0, round * 0.7);
            let serial = 5_000_000 + i as u32;
            record.id = serial;
            record.name = String::new();
            record.parent = None;
            record.placement = Some(Transform::from_translation(at.to_array()));
            record.members.retain(|m| {
                !(m.owner == owner && links.contains(&m.name.as_str()))
                    && !(m.owner == "CEntity" && m.name == "1")
            });
            record.members.push(RecordMember::new(
                "CEntity",
                "1",
                RecordValue::Int(i64::from(serial)),
            ));
            record
        })
        .collect()
}

/// A session of `part` with `n` of the level's own enemies around the player.
fn horde(
    vfs: &ss2_vfs::LayeredVfs,
    part: &str,
    n: usize,
    range: std::ops::Range<f32>,
) -> (PlaySession, Vec<u8>) {
    let (mut session, bytes) = enter(vfs, part, false);
    run(&mut session, 30);
    let places = floor_places(&bytes, session.feet(), range);
    let kinds = kinds(&bytes, "SPuppetEntity", &["en_pppPuppetParams"], 8);
    let records = copies(&kinds, "SPuppetEntity", ["30", "40"], n, &places);
    session.gameplay_mut().spawn_records(&records);
    session.resolve_enemy_attacks(vfs);
    session.resolve_kill_scores(vfs);
    (session, bytes)
}

#[test]
#[ignore = "a timing, for docs/PROFILING.md"]
fn what_the_load_and_the_step_cost() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    // One unmeasured load warms the file cache.
    let _ = enter(&vfs, "1_1", false);
    for part in ["1_1", "7_7"] {
        let (mut session, _) = enter(&vfs, part, true);
        run(&mut session, 60);
        let scene = format!("start_{part}");
        report(&scene, run(&mut session, 600));
        activity(&scene, session.gameplay());
    }
    for n in [30, 200] {
        let (mut session, _) = horde(&vfs, "1_1", n, 6.0..80.0);
        let scene = format!("fight_{n}");
        report(&scene, run(&mut session, 300));
        activity(&scene, session.gameplay());
    }
    // A room of props: dropped from a little above the floor, then left alone.
    let (mut session, bytes) = enter(&vfs, "1_1", false);
    run(&mut session, 30);
    let places: Vec<Vec3> = floor_places(&bytes, session.feet(), 3.0..60.0)
        .into_iter()
        .map(|p| p + Vec3::Y * 1.5)
        .collect();
    let kinds = kinds(&bytes, "SPropEntity", &["200"], 8);
    let records = copies(&kinds, "SPropEntity", ["50", "52"], 200, &places);
    session.gameplay_mut().spawn_records(&records);
    session.resolve_enemy_attacks(&vfs);
    report("props_200_first", run(&mut session, 180));
    report("props_200_after", run(&mut session, 420));
    activity("props_200_after", session.gameplay());
    let hulled = session
        .gameplay()
        .alive_props()
        .filter(|p| !p.hulls().is_empty())
        .count();
    cost("props_200_after", "props_with_hulls", hulled as f64);
}

/// What `think_ai` alone costs with `n` of the level's enemies (`side` is their `en_baAlignment`),
/// and how many of them were quiet at the end.
fn think(vfs: &ss2_vfs::LayeredVfs, scene: &str, n: usize, side: i64, far: bool) {
    let (mut session, bytes) = enter(vfs, "1_1", false);
    run(&mut session, 30);
    let at = session.feet();
    let floor = floor_places(&bytes, at, 3.0..35.0);
    // Spread over the floor; more of them than places stand a little aside of one another.
    let places: Vec<Vec3> = (0..n)
        .map(|i| {
            let round = (i / floor.len()) as f32;
            let spot = (i * floor.len() / n.min(floor.len())) % floor.len();
            floor[spot] + Vec3::new((round % 5.0) * 0.8, 0.0, (round % 7.0) * 0.6)
        })
        .collect();
    let mut kinds = kinds(&bytes, "SPuppetEntity", &["en_pppPuppetParams"], 8);
    for record in &mut kinds {
        record
            .members
            .retain(|m| !(m.owner == "SPuppetEntity" && m.name == "en_baAlignment"));
        record.members.push(RecordMember::new(
            "SPuppetEntity",
            "en_baAlignment",
            RecordValue::Int(side),
        ));
    }
    // A world of its own with the horde only: no scripts and no spawners beside it.
    let mut world = GameplayWorld::new();
    world.set_nav_graph(NavGraph::from_wld_bytes(&bytes).unwrap());
    world.spawn_records(&copies(&kinds, "SPuppetEntity", ["30", "40"], n, &places));
    world.resolve_enemy_attacks(vfs, session.ai_profile());
    let mut physics = build_static(session.scene()).unwrap();
    // Where the players stand. For a quiet horde near them, enough of them that each character is in
    // the first band (15 m) of one, where the gate holds nobody back; far, one player 10 km off.
    let mut players = vec![at];
    if far {
        players = vec![at + Vec3::X * 10_000.0];
    } else if side == 0 {
        for p in &places {
            if players.len() < 16 && players.iter().all(|q| q.distance(*p) > 12.0) {
                players.push(*p);
            }
        }
    }
    let profile = *session.ai_profile();
    let mut ticks = Vec::new();
    for tick in 0..360 {
        physics.set_dynamic(world.colliders());
        world.sync_player(0, players[0], true, 100.0);
        let t = Instant::now();
        let _ = world.think_ai(&physics, &players, &profile, DT);
        if tick >= 120 {
            ticks.push(ms(t));
        }
    }
    report(scene, ticks);
    activity(scene, &world);
    let quiet = world
        .alive_puppets()
        .filter(|p| ss2_game::think_rate::is_quiet(p))
        .count();
    cost(scene, "quiet", quiet as f64);
    let near = world
        .alive_puppets()
        .filter(|p| players.iter().any(|q| q.distance(p.position) < 15.0))
        .count();
    cost(scene, "within_15m_of_a_player", near as f64);
    cost(scene, "players", players.len() as f64);
}

/// The paths of a horde: from the floor around the start to the start, as a chase asks for them.
fn paths(vfs: &ss2_vfs::LayeredVfs, part: &str) {
    let (session, bytes) = enter(vfs, part, false);
    let at = session.feet();
    let nav = NavGraph::from_wld_bytes(&bytes).unwrap().unwrap();
    let mut found = 0u32;
    let ticks: Vec<f64> = floor_places(&bytes, at, 5.0..80.0)
        .into_iter()
        .take(500)
        .map(|from| {
            let t = Instant::now();
            let path = std::hint::black_box(nav.find_waypoints(from, at, 1.0, 1.0));
            let cost = ms(t);
            found += u32::from(path.is_some());
            cost
        })
        .collect();
    cost(&format!("path_{part}"), "searches", ticks.len() as f64);
    cost(&format!("path_{part}"), "found", f64::from(found));
    report(&format!("path_{part}"), ticks);
}

#[test]
#[ignore = "a timing, for docs/PROFILING.md"]
fn what_a_think_step_costs() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    // Friendly ones have no foe: each is stepped every tick near the player, few far from him.
    for n in [150, 600] {
        think(&vfs, &format!("quiet_near_{n}"), n, 0, false);
        think(&vfs, &format!("quiet_far_{n}"), n, 0, true);
    }
    // Enemies near the player are busy.
    for n in [50, 150, 300, 600] {
        think(&vfs, &format!("busy_{n}"), n, 1, false);
    }
    for part in ["1_1", "7_7"] {
        paths(&vfs, part);
    }
}
