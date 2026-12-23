//! Data-gated (skips without `SS2_DATA_DIR`): the water of the retail worlds is read (roadmap
//! T07-018), and in the first two campaign levels a swimmer dropped anywhere in it gets out.
//!
//! The second test loads two levels' collision: slow in a debug build. `cargo test --release -p
//! ss2-game --test fluid_levels -- --nocapture` prints what it found.

use ss2_core::math::{Vec2, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_physics::controller::{WalkConfig, WalkInput, Walker, WaterPose};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const DT: f32 = 1.0 / 60.0;

#[test]
fn the_water_of_the_retail_worlds_is_read() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut records, mut read) = (0, 0);
    let mut first_levels = Vec::new();
    for info in discover_levels(&vfs).unwrap() {
        let bytes = vfs.read(&info.wld).unwrap();
        records += ss2_sim::wld_records::world_records(&bytes)
            .unwrap()
            .iter()
            .filter(|r| r.class == "CFluidEntity")
            .count();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let fluids: Vec<_> = world.fluids().collect();
        read += fluids.len();
        for (_, fluid, placement) in &fluids {
            assert!(
                fluid.density > 0.0 && fluid.max.cmpgt(fluid.min).all(),
                "{fluid:?}"
            );
            // T07-067: `CFluidHull.2`.
            assert!([0.85, 1.25].contains(&fluid.damping), "{fluid:?}");
            // Over the middle of the box, the column is the box.
            let middle = placement.transform_point3((fluid.min + fluid.max) / 2.0);
            let column = fluid.column_at(*placement, middle).unwrap();
            assert!(column.surface > middle.y && column.bottom < middle.y);
        }
        let id = info.id.to_ascii_lowercase();
        if id == "1_1_jungle" || id == "1_2_approachingvillage" {
            first_levels.push((id, fluids.len()));
        }
    }
    println!("{read} of {records} fluids read; first levels: {first_levels:?}");
    assert_eq!(read, records);
    first_levels.sort();
    assert_eq!(
        first_levels,
        [
            ("1_1_jungle".to_owned(), 3),
            ("1_2_approachingvillage".to_owned(), 1)
        ]
    );
}

/// The ground under `at` from `from` metres above it down, if any.
fn ground(physics: &QueryWorld, at: Vec3, from: f32) -> Option<f32> {
    let ray = Ray::new(at + Vec3::Y * from, Vec3::NEG_Y)?;
    physics
        .raycast(&ray, from + 200.0, &QueryFilter::default())
        .map(|h| h.point.y)
}

/// How a swim towards the shore ended.
enum Swim {
    /// Standing on dry ground, there.
    Out(Vec3),
    /// Fallen far below the water (over a waterfall into an abyss, or off the world).
    Fell,
    /// Still in the water; the nearest it came to the goal, metres across.
    Stayed(f32),
}

/// Swim from `start` with the move and jump keys held for 40 s, heading along `yaw` or, with a
/// `goal`, steering at it.
fn swim(
    world: &GameplayWorld,
    physics: &QueryWorld,
    gravity: Vec3,
    start: Vec3,
    yaw: f32,
    goal: Option<Vec3>,
) -> Swim {
    let cfg = WalkConfig::PROVISIONAL;
    let mut walker = Walker::new(start);
    let mut closest = f32::MAX;
    for _ in 0..(40.0 / DT) as usize {
        if let Some(g) = goal {
            closest =
                closest.min(Vec2::new(g.x - walker.position.x, g.z - walker.position.z).length());
        }
        let yaw = goal.map_or(yaw, |g| {
            let to = g - walker.position;
            (-to.x).atan2(-to.z)
        });
        let input = WalkInput {
            wish: Vec2::new(0.0, 1.0),
            yaw,
            jump: true,
            rise: 1.0,
            fluid: world.fluid_at(walker.position, cfg.fluid_height),
            ..WalkInput::default()
        };
        walker.step(physics, &cfg, gravity, &input, DT);
        if walker.grounded && walker.pose() == WaterPose::Land && walker.fluid_ratio() < 0.3 {
            return Swim::Out(walker.position);
        }
        if walker.position.y < start.y - 30.0 {
            return Swim::Fell;
        }
    }
    Swim::Stayed(closest)
}

#[test]
fn a_swimmer_dropped_anywhere_in_the_first_levels_water_gets_out() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let mut trapped = Vec::new();
    for info in discover_levels(&vfs).unwrap() {
        let id = info.id.to_ascii_lowercase();
        if id != "1_1_jungle" && id != "1_2_approachingvillage" {
            continue;
        }
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let scene = load_level(&vfs, &info.wld, &options, &mut |_| {}).unwrap();
        let gravity = scene.gravity;
        let physics = build_static(&scene).unwrap();
        let fluids: Vec<_> = world.fluids().map(|(_, f, p)| (f.clone(), p)).collect();
        for (n, (fluid, placement)) in fluids.iter().enumerate() {
            // Starts on a grid over the water, where it is too deep to wade.
            let mut starts = Vec::new();
            let mut surface = f32::MIN;
            const GRID: usize = 9;
            for i in 0..GRID {
                for k in 0..GRID {
                    let u = (i as f32 + 0.5) / GRID as f32;
                    let v = (k as f32 + 0.5) / GRID as f32;
                    let top = placement.transform_point3(Vec3::new(
                        fluid.min.x + (fluid.max.x - fluid.min.x) * u,
                        fluid.max.y,
                        fluid.min.z + (fluid.max.z - fluid.min.z) * v,
                    ));
                    let column = fluid.column_at(*placement, top).unwrap();
                    surface = column.surface;
                    // Ground under the water, and no rock over it.
                    let Some(floor) = ground(&physics, top, 0.0) else {
                        continue;
                    };
                    if ground(&physics, top, 30.0).is_some_and(|g| g > column.surface + 0.05)
                        || column.surface - floor < 1.2
                    {
                        continue;
                    }
                    starts.push(Vec3::new(top.x, floor.max(column.surface - 1.1), top.z));
                }
            }
            // Straight out in eight headings; where none gets out, steer at the shore the
            // others reached.
            let mut shores = Vec::new();
            let mut stuck = Vec::new();
            let mut fell = 0;
            for &start in &starts {
                let mut out = false;
                for d in 0..8 {
                    match swim(
                        &world,
                        &physics,
                        gravity,
                        start,
                        d as f32 * std::f32::consts::FRAC_PI_4,
                        None,
                    ) {
                        Swim::Out(at) => {
                            shores.push(at);
                            out = true;
                            break;
                        }
                        Swim::Fell => fell += 1,
                        Swim::Stayed(_) => {}
                    }
                }
                if !out {
                    stuck.push(start);
                }
            }
            let (mut steered, mut sealed) = (0, 0);
            for start in stuck {
                let mut near = shores.clone();
                near.sort_by(|a, b| a.distance(start).total_cmp(&b.distance(start)));
                let got_out = near.iter().take(8).any(|&shore| {
                    matches!(
                        swim(&world, &physics, gravity, start, 0.0, Some(shore)),
                        Swim::Out(_)
                    )
                });
                // Nowhere to get out: a trap if a swimmer can get in, else a pocket sealed off by
                // rock that only the grid reaches.
                let mut others = starts.clone();
                others.sort_by(|a, b| a.distance(start).total_cmp(&b.distance(start)));
                let reachable = || {
                    others.iter().skip(1).take(8).any(|&from| {
                        !matches!(
                            swim(&world, &physics, gravity, from, 0.0, Some(start)),
                            Swim::Stayed(closest) if closest > 2.0
                        )
                    })
                };
                if got_out {
                    steered += 1;
                } else if reachable() {
                    trapped.push(format!("{} fluid {n} at {start:.1?}", info.id));
                } else {
                    sealed += 1;
                }
            }
            println!(
                "{} fluid {n}: surface {surface:.2}; {} swimming starts, {steered} of them out only by steering, {sealed} in sealed pockets; {fell} straight swims fell off an edge",
                info.id,
                starts.len()
            );
        }
    }
    assert!(trapped.is_empty(), "trapped: {trapped:#?}");
}
