//! Data-gated measurement (roadmap T07-024b): what the enemies' sight costs on the retail level with
//! the most of them. One look of the foe manager at a player is one clear-line ray through the level's
//! real collision (`ss2_game::senses`; range and cone are a few multiplications before it), so the ray
//! is what is timed.
//!
//! Run it by hand, on a release build:
//! `cargo test --release -p ss2-game --test sight_cost -- --ignored --nocapture`.
//! The numbers it gave are in `docs/VISIBILITY.md`.

use std::hint::black_box;
use std::time::Instant;

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_physics::visibility::{Sight, line_of_sight};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

/// Eyes above the feet, metres, of the looker and of the player it looks at.
const EYE: f32 = 1.7;
/// A player is looked for within this distance, metres.
const NEAR: f32 = 100.0;
/// The player positions tried for each enemy.
const TARGETS: usize = 40;
/// A spawner asked for this many or more is one that runs until a script stops it.
const ENDLESS: usize = 1000;

#[test]
#[ignore = "a timing, for docs/VISIBILITY.md"]
fn what_the_sight_of_a_full_level_costs() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    // The level with the most enemies: the ones placed and all its spawners are to bring out. A look
    // starts where one stands, or where its spawner does.
    let (count, info, eyes) = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .filter(|l| l.has_map_type("SINGLE"))
        .filter_map(|info| {
            let mut world = GameplayWorld::new();
            world.spawn_level(&vfs.read(&info.wld).ok()?).ok()?;
            let mut count = world.puppet_count();
            let mut places: Vec<Vec3> = world.puppet_positions().collect();
            for spawner in world.spawner_infos() {
                if spawner.template_params.is_some() {
                    // A total in the thousands means "until told to stop", not a number of enemies.
                    count += usize::try_from(spawner.total)
                        .ok()
                        .filter(|&total| total < ENDLESS)
                        .unwrap_or(0);
                    places.push(spawner.position);
                }
            }
            let eyes: Vec<Vec3> = places.iter().map(|&p| p + Vec3::Y * EYE).collect();
            Some((count, info, eyes))
        })
        .max_by_key(|(count, ..)| *count)
        .expect("a level");
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(&vfs, &info.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let nav = NavGraph::from_wld_bytes(&vfs.read(&info.wld).unwrap())
        .unwrap()
        .expect("a navigation mesh");
    let stands: Vec<Vec3> = nav
        .mesh()
        .nodes
        .iter()
        .map(|n| n.center() + Vec3::new(0.0, EYE, 0.0))
        .collect();
    // The lines: each enemy to places a player can stand near it, spread evenly over them.
    let mut lines = Vec::new();
    for &eye in &eyes {
        let near: Vec<Vec3> = stands
            .iter()
            .copied()
            .filter(|s| s.distance(eye) < NEAR)
            .collect();
        let step = (near.len() / TARGETS).max(1);
        lines.extend(near.iter().step_by(step).take(TARGETS).map(|&t| (eye, t)));
    }
    assert!(!lines.is_empty(), "no line to time");
    let mut params = AiProfile::default().perception().sight;
    params.max_distance = f32::MAX;
    // One warm pass, then the timed ones, each line timed by itself.
    let mut clear = 0usize;
    for &(eye, target) in &lines {
        clear += usize::from(line_of_sight(&physics, eye, target, None, &params) == Sight::Clear);
    }
    let mut nanos = Vec::with_capacity(lines.len() * 5);
    for _ in 0..5 {
        for &(eye, target) in &lines {
            let start = Instant::now();
            black_box(line_of_sight(
                &physics,
                black_box(eye),
                target,
                None,
                &params,
            ));
            nanos.push(start.elapsed().as_nanos() as u64);
        }
    }
    nanos.sort_unstable();
    let mean = nanos.iter().sum::<u64>() as f64 / nanos.len() as f64 / 1000.0;
    let at = |q: f64| nanos[((nanos.len() - 1) as f64 * q) as usize] as f64 / 1000.0;
    println!(
        "{}: {count} enemies, {} lines ({} % clear)",
        info.id,
        lines.len(),
        clear * 100 / lines.len()
    );
    println!(
        "a look: mean {mean:.2} us, median {:.2} us, 99th percentile {:.2} us",
        at(0.5),
        at(0.99)
    );
    // What a horde alive at once would cost, when all of it looks on one tick (the worst) and when
    // each of it looks every 0.1 s (the foe manager's shortest sleep) at 60 ticks a second.
    for horde in [100.0, 500.0] {
        println!(
            "{horde} alive: {:.3} ms on one tick, {:.3} ms a tick spread",
            mean * horde / 1000.0,
            mean * horde / 6.0 / 1000.0
        );
    }
}
