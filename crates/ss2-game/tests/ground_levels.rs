//! Data-gated (skips without `SS2_DATA_DIR`): puppets stand on the retail levels' own floors
//! (roadmap T09-125).
//!
//! For every level of the install: the level's collision (`build_static`) and its gameplay
//! entities are loaded, and
//!
//! - every live placed ground puppet (not a fixed mount, not in the air medium) is measured
//!   against the floor under it at its placement, `think_ai` runs for a few seconds with nobody to
//!   fight, and it is measured again: the height error to the level's floor before and after
//!   settling;
//! - a sample of the spawners' positions (where their copies appear) is measured the same way: how
//!   high above its floor a spawnee appears, and whether it lands.
//!
//! Run with `--nocapture` for the table (`cargo test --release -p ss2-game --test ground_levels
//! -- --nocapture`).

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_game::ground::{DEFAULT_GRAVITY, Footing, Ground, GroundEnv, Limits};
use ss2_game::motion::{MA_FLY, Model, Motion};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

const DT: f32 = 1.0 / 60.0;
/// The seconds `think_ai` runs for before a puppet is measured again.
const SETTLE_SECONDS: f32 = 4.0;

fn statics() -> QueryFilter {
    QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    }
}

/// The floor under `at` within `up` above it and `down` below it: the first surface a ray from
/// `at.y + up` meets.
fn floor_under(physics: &QueryWorld, at: Vec3, up: f32, down: f32) -> Option<f32> {
    let ray = Ray::new(Vec3::new(at.x, at.y + up, at.z), Vec3::NEG_Y)?;
    physics
        .raycast(&ray, up + down, &statics())
        .map(|h| h.point.y)
}

#[derive(Default)]
struct Tally {
    puppets: usize,
    /// Within 2 cm of the floor under the placement.
    on_floor_before: usize,
    /// Above the floor by more than 2 cm and up to 100 m.
    in_air_before: usize,
    /// Under the floor (inside it).
    below_before: usize,
    no_floor: usize,
    on_floor_after: usize,
    still_off_after: Vec<String>,
    sum_before: f64,
    sum_after: f64,
    worst_before: f32,
    worst_after: f32,
    fell_total: f32,
    landed: usize,
}

#[test]
fn placed_puppets_and_spawnees_stand_on_the_retail_floors() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let mut total = Tally::default();
    let (mut spawner_points, mut spawner_in_air, mut spawner_landed) = (0usize, 0usize, 0usize);
    let mut spawner_heights: Vec<f32> = Vec::new();
    eprintln!(
        "{:<26} {:>7} {:>9} {:>7} {:>7} {:>8} {:>8} {:>9} {:>9}",
        "level",
        "puppets",
        "on floor",
        "in air",
        "below",
        "no floor",
        "settled",
        "worst bef",
        "worst aft"
    );
    for info in levels.iter().filter(|l| l.group != "multiplayer") {
        let Ok(scene) = load_level(&vfs, &info.wld, &options, &mut |_| {}) else {
            continue;
        };
        let Ok(physics) = build_static(&scene) else {
            continue;
        };
        let Ok(bytes) = vfs.read(&info.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        world.set_gravity(scene.gravity);
        let nav = NavGraph::from_wld_bytes(&bytes).ok().flatten();
        world.set_nav_graph(nav.clone());
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        let profile = AiProfile::default();
        world.resolve_enemy_attacks(&vfs, &profile);
        let placed: Vec<(ss2_sim::EntityId, Vec3, String)> = world
            .alive_puppets()
            .filter(|p| p.walks_on_ground())
            .map(|p| {
                (
                    p.entity,
                    p.position,
                    p.params_path.clone().unwrap_or_default(),
                )
            })
            .collect();
        let mut level = Tally::default();
        let mut before = Vec::new();
        for (_, at, _) in &placed {
            // The floor the puppet could stand on: within a step above its feet and any way down.
            let floor = floor_under(&physics, *at, 2.0, 100.0);
            before.push(floor);
            level.puppets += 1;
            match floor {
                None => level.no_floor += 1,
                Some(y) => {
                    let error = at.y - y;
                    level.sum_before += f64::from(error.abs());
                    level.worst_before = level.worst_before.max(error.abs());
                    if error.abs() <= 0.02 {
                        level.on_floor_before += 1;
                    } else if error > 0.0 {
                        level.in_air_before += 1;
                    } else {
                        level.below_before += 1;
                    }
                }
            }
        }
        for _ in 0..(SETTLE_SECONDS / DT) as usize {
            world.think_ai(&physics, &[], &profile, DT);
        }
        for ((id, start, params), floor_before) in placed.iter().zip(&before) {
            let Some(puppet) = world.puppet(*id) else {
                continue;
            };
            if floor_before.is_none() {
                continue;
            }
            // The floor under where the puppet is now: the first surface within a step above it.
            let here = puppet.position;
            let floor = floor_under(&physics, here, 2.0, 100.0);
            match floor {
                Some(y) if (here.y - y).abs() <= 0.02 => level.on_floor_after += 1,
                other => level.still_off_after.push(format!(
                    "{}: {} from {start:?} to {here:?}, floor {other:?}, {:?}",
                    info.id,
                    params.rsplit('/').next().unwrap_or(params),
                    puppet.ground.footing()
                )),
            }
            if let Some(y) = floor {
                level.sum_after += f64::from((here.y - y).abs());
                level.worst_after = level.worst_after.max((here.y - y).abs());
            }
            if let Some(fell) = puppet.ground.last_fall() {
                level.fell_total += fell;
                level.landed += 1;
            }
        }
        eprintln!(
            "{:<26} {:>7} {:>9} {:>7} {:>7} {:>8} {:>8} {:>9.2} {:>9.2}",
            info.id,
            level.puppets,
            level.on_floor_before,
            level.in_air_before,
            level.below_before,
            level.no_floor,
            level.on_floor_after,
            level.worst_before,
            level.worst_after,
        );
        // The spawners: where a copy appears, and whether it lands.
        let env = GroundEnv {
            physics: &physics,
            nav: nav.as_ref(),
            gravity: DEFAULT_GRAVITY,
            platforms: false,
            doors: &[],
            owned: &[],
        };
        // The spawners whose copies walk (a flier's spawner is high up on purpose).
        let infos: Vec<_> = world
            .spawner_infos()
            .into_iter()
            .filter(|s| {
                s.template_params
                    .as_deref()
                    .and_then(|path| Motion::read(&vfs, path))
                    .is_some_and(|m| m.model == Model::Legged && m.abilities & MA_FLY == 0)
            })
            .collect();
        let step = (infos.len() / 12).max(1);
        for spawner in infos.iter().step_by(step) {
            spawner_points += 1;
            let Some(floor) = floor_under(&physics, spawner.position, 2.0, 1_000.0) else {
                continue;
            };
            let height = spawner.position.y - floor;
            spawner_heights.push(height);
            if height > 0.35 {
                spawner_in_air += 1;
            }
            let mut ground = Ground::default();
            let mut at = spawner.position;
            for _ in 0..(10.0 / DT) as usize {
                at = ground.resolve(&env, &Limits::default(), at, at, DT);
            }
            if matches!(ground.footing(), Footing::Standing(_)) && (at.y - floor).abs() <= 0.02 {
                spawner_landed += 1;
            } else {
                eprintln!(
                    "  spawner at {:?} did not land on {floor}: {:?} at {at:?}",
                    spawner.position,
                    ground.footing()
                );
            }
        }
        total.puppets += level.puppets;
        total.on_floor_before += level.on_floor_before;
        total.in_air_before += level.in_air_before;
        total.below_before += level.below_before;
        total.no_floor += level.no_floor;
        total.on_floor_after += level.on_floor_after;
        total.sum_before += level.sum_before;
        total.sum_after += level.sum_after;
        total.worst_before = total.worst_before.max(level.worst_before);
        total.worst_after = total.worst_after.max(level.worst_after);
        total.fell_total += level.fell_total;
        total.landed += level.landed;
        total.still_off_after.extend(level.still_off_after);
    }
    let with_floor = total.puppets - total.no_floor;
    eprintln!(
        "{} live placed ground puppets: {} on their floor at placement, {} above it, {} inside it, {} with no floor under them;",
        total.puppets,
        total.on_floor_before,
        total.in_air_before,
        total.below_before,
        total.no_floor
    );
    eprintln!(
        "  mean |height error| {:.3} m before (worst {:.2}), {:.4} m after (worst {:.2}); {} of {with_floor} on their floor after {SETTLE_SECONDS} s; {} fell and landed ({:.1} m in all)",
        total.sum_before / with_floor.max(1) as f64,
        total.worst_before,
        total.sum_after / with_floor.max(1) as f64,
        total.worst_after,
        total.on_floor_after,
        total.landed,
        total.fell_total,
    );
    spawner_heights.sort_by(f32::total_cmp);
    if let Some(&last) = spawner_heights.last() {
        eprintln!(
            "{spawner_points} sampled spawner positions: {spawner_in_air} appear more than 0.35 m above their floor (median {:.2} m, highest {last:.2} m); {spawner_landed} of {} with a floor stand on it after 10 s",
            spawner_heights[spawner_heights.len() / 2],
            spawner_heights.len(),
        );
    }
    for line in total.still_off_after.iter().take(40) {
        eprintln!("  off the floor: {line}");
    }
    assert!(total.puppets >= 10, "{} puppets", total.puppets);
    assert!(spawner_points >= 200, "{spawner_points} spawners");
    assert!(
        total.on_floor_after * 100 >= with_floor * 95,
        "{} of {with_floor} on the floor",
        total.on_floor_after
    );
    assert!(spawner_landed * 100 >= spawner_heights.len() * 95);
}
