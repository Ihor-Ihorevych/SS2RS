//! Data-gated (skips without `SS2_DATA_DIR`): a puppet walks the retail levels' own navigation
//! routes (roadmap T09-670, found while checking T09-622's floor probe on every level).
//!
//! For each level a few hundred pairs of nearby mesh nodes are taken (the second within 40 m of the
//! first, deterministic), the route between them is asked of the mesh with the limits of a puppet,
//! and a puppet of those limits ([`Ground`], the level's real collision) walks the route's
//! waypoints at a walking pace, straight to the next one, the way the navigation mover steers it.
//! A walk that does not arrive (within 1.5 m of the end, no more than 1.5 m above or below it) in
//! three times the route's time is a stuck one (a share of them are the walker's own: it does not
//! steer round what the mesh's links lead through). The routes that climb or descend at least half
//! a metre are counted apart: stairs, ramps, curbs and ledges.
//!
//! What it guards: a standing puppet looks for its next floor only as high as a walk climbs
//! (T09-622: `hull::RIDE` plus the slope of the move). Before that it looked from its whole
//! step-up height (2 m for most puppets, 10 m for the neanderthals), found the top of a lintel, a
//! door frame or a roof over its head first, and stood there: a step up of 0.7 m or more in one
//! tick without a jump. The test counts the walks with such a step (4 of the 15 000 of the retail
//! levels now, 264 before) and the walks that arrive (80.7 % of them with the default step-up,
//! 73 % with the neanderthals' 10 m; before T09-622: 81.1 % and 59 %).
//!
//! Run it by hand (two minutes in a release build): `cargo test --release -p ss2-game --test
//! ground_paths -- --ignored --nocapture`. `SS2_LEVEL` limits it to the levels whose id contains
//! it; `SS2_STEP_UP` replaces the puppet's step-up limit (the record's `ma_fStepUpHeight2`, 2 m by
//! default); `SS2_LIST` prints one line for each route (to compare two builds);
//! `SS2_TRACE_ROUTE=level:first:second` prints the steps of one route (the nodes' indices of the
//! `SS2_LIST` line); `SS2_COLUMNS=level:x0:z0:x1:z1:top` prints the surfaces of the level's
//! collision along a line.

use ss2_core::math::Vec3;
use ss2_game::ground::{DEFAULT_GRAVITY, Ground, GroundEnv, Limits};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

const DT: f32 = 1.0 / 30.0;
/// A walking pace, metres per second.
const SPEED: f32 = 4.0;
/// The pairs of nodes taken from a level.
const PAIRS: usize = 400;
/// The second node of a pair is within this many metres of the first.
const NEAR: f32 = 40.0;
/// A route climbs or descends when its height changes at least this much, metres.
const SLOPED: f32 = 0.5;
/// A rise of one tick, metres, that a walk cannot make: its allowance of a stair or a ramp is the
/// step's own length and 0.35 m, and what the legs ride over 0.2 m.
const STEP_UP: f32 = 0.7;

/// A small deterministic generator (the sim-safe crates have none to borrow).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % below.max(1)
    }
}

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// What came of walking a route.
struct Walked {
    arrived: bool,
    /// Where the puppet stood in the end.
    end: Vec3,
    /// The biggest rise of one tick that was neither a jump nor a fall: a step up.
    lift: f32,
}

/// Walks `route`, printing every sixth tick when `trace`.
fn walk(env: &GroundEnv<'_, QueryWorld>, limits: &Limits, route: &[Vec3], trace: bool) -> Walked {
    if trace {
        eprintln!("route {route:?}");
    }
    let length: f32 = route.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let ticks = ((length / SPEED) * 3.0 / DT) as usize + 90;
    let mut ground = Ground::default();
    let end = *route.last().unwrap();
    let mut at = route[0];
    // Settle on the floor under the start first.
    for _ in 0..30 {
        at = ground.resolve(env, limits, at, at, DT);
    }
    let mut next = 1;
    let mut lift = 0.0f32;
    for tick in 0..ticks {
        while next + 1 < route.len() && horizontal(at, route[next]) < 0.5 {
            next += 1;
        }
        let to = route[next];
        let d = Vec3::new(to.x - at.x, 0.0, to.z - at.z);
        let distance = d.length();
        let target = if distance > 1e-4 {
            at + d / distance * (SPEED * DT).min(distance)
        } else {
            at
        };
        let (before, jumps) = (at, ground.jumps());
        at = ground.resolve(env, limits, at, target, DT);
        if ground.jumps() == jumps && !ground.is_falling() {
            lift = lift.max(at.y - before.y);
        }
        if trace && tick % 6 == 0 {
            eprintln!(
                "t{tick} {at:?} to {to:?} {:?} refusal {:?} climb {:?} refused {} jumps {}",
                ground.footing(),
                ground.last_refusal(),
                ground.last_no_climb(),
                ground.refused(),
                ground.jumps()
            );
        }
        if horizontal(at, end) < 1.5 && (at.y - end.y).abs() < 1.5 {
            return Walked {
                arrived: true,
                end: at,
                lift,
            };
        }
    }
    Walked {
        arrived: false,
        end: at,
        lift,
    }
}

/// Prints the surfaces of the level's static collision along the line `spec` names.
fn columns(physics: &QueryWorld, spec: &str) {
    let v: Vec<f32> = spec
        .split(':')
        .skip(1)
        .filter_map(|p| p.parse().ok())
        .collect();
    if v.len() < 5 {
        return;
    }
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    for i in 0..=12 {
        let t = i as f32 / 12.0;
        let (x, z) = (v[0] + (v[2] - v[0]) * t, v[1] + (v[3] - v[1]) * t);
        let mut y = v[4];
        let mut hits = Vec::new();
        while hits.len() < 9
            && let Some(ray) = Ray::new(Vec3::new(x, y, z), Vec3::NEG_Y)
            && let Some(hit) = physics.raycast(&ray, 60.0, &filter)
        {
            hits.push(format!("{:.2} (normal y {:.2})", hit.point.y, hit.normal.y));
            y = hit.point.y - 0.02;
        }
        eprintln!("column ({x:.2}, {z:.2}): {}", hits.join(", "));
    }
}

/// The numbers of one run over the levels.
#[derive(Default)]
struct Tally {
    routes: usize,
    arrived: usize,
    sloped: usize,
    sloped_arrived: usize,
    /// Walks with a step up of [`STEP_UP`] or more in one tick.
    stepped: usize,
}

fn run(dir: &std::path::Path, step_up: Option<f32>) -> Tally {
    let vfs = ss2_vfs::mount_install(dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let only = std::env::var("SS2_LEVEL").ok();
    let trace = std::env::var("SS2_TRACE_ROUTE").ok();
    let list = std::env::var("SS2_LIST").is_ok();
    let spec = std::env::var("SS2_COLUMNS").ok();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let limits = Limits {
        step_up: step_up.unwrap_or(Limits::default().step_up),
        ..Limits::default()
    };
    eprintln!(
        "step up {:.1} m; {:<26} {:>6} {:>7} {:>8} {:>10} {:>9}",
        limits.step_up, "level", "routes", "arrived", "sloped", "sloped ok", "stuck"
    );
    let mut all = Tally::default();
    for info in levels.iter().filter(|l| l.group != "multiplayer") {
        if only.as_ref().is_some_and(|o| !info.id.contains(o.as_str())) {
            continue;
        }
        let Ok(scene) = load_level(&vfs, &info.wld, &options, &mut |_| {}) else {
            continue;
        };
        let Ok(physics) = build_static(&scene) else {
            continue;
        };
        let Ok(bytes) = vfs.read(&info.wld) else {
            continue;
        };
        let Some(nav) = NavGraph::from_wld_bytes(&bytes).ok().flatten() else {
            continue;
        };
        if let Some(spec) = spec
            .as_ref()
            .filter(|s| s.starts_with(&format!("{}:", info.id)))
        {
            columns(&physics, spec);
        }
        let env = GroundEnv {
            physics: &physics,
            nav: Some(&nav),
            gravity: DEFAULT_GRAVITY,
            platforms: false,
            doors: &[],
            owned: &[],
        };
        let centres: Vec<Vec3> = nav.mesh().nodes.iter().map(|n| n.center()).collect();
        let mut rng = Lcg(0x55AA_1234 ^ centres.len() as u64);
        let mut level = Tally::default();
        let mut stuck: Vec<String> = Vec::new();
        let mut tries = 0;
        while level.routes < PAIRS && tries < PAIRS * 20 && centres.len() > 1 {
            tries += 1;
            let a = rng.next(centres.len());
            let b = rng.next(centres.len());
            if a == b || horizontal(centres[a], centres[b]) > NEAR {
                continue;
            }
            let Some(route) =
                nav.find_waypoints(centres[a], centres[b], limits.step_down, limits.step_up)
            else {
                continue;
            };
            level.routes += 1;
            let change = route
                .windows(2)
                .map(|w| (w[1].y - w[0].y).abs())
                .fold(0.0f32, f32::max);
            let sloped = change >= SLOPED || (centres[a].y - centres[b].y).abs() >= SLOPED;
            let traced = trace.as_deref() == Some(&format!("{}:{a}:{b}", info.id));
            let walked = walk(&env, &limits, &route, traced);
            if list {
                eprintln!(
                    "route {} {a} {b} {} {:.2} {:?}",
                    info.id,
                    if walked.arrived { "ok" } else { "stuck" },
                    walked.lift,
                    walked.end
                );
            }
            level.sloped += usize::from(sloped);
            level.stepped += usize::from(walked.lift >= STEP_UP);
            if walked.arrived {
                level.arrived += 1;
                level.sloped_arrived += usize::from(sloped);
            } else if stuck.len() < 6 {
                stuck.push(format!(
                    "from {:?} to {:?}: stopped at {:?}",
                    centres[a], centres[b], walked.end
                ));
            }
        }
        eprintln!(
            "{:<26} {:>6} {:>7} {:>8} {:>10} {:>9}",
            info.id,
            level.routes,
            level.arrived,
            level.sloped,
            level.sloped_arrived,
            level.routes - level.arrived
        );
        for line in &stuck {
            eprintln!("    stuck in {}: {line}", info.id);
        }
        all.routes += level.routes;
        all.arrived += level.arrived;
        all.sloped += level.sloped;
        all.sloped_arrived += level.sloped_arrived;
        all.stepped += level.stepped;
    }
    eprintln!(
        "all levels: {} of {} routes walked, {} of {} of those that climb or descend; {} walks with a step up of {STEP_UP} m or more",
        all.arrived, all.routes, all.sloped_arrived, all.sloped, all.stepped
    );
    all
}

#[test]
#[ignore = "T09-670: data-gated, two minutes in a release build, run by hand"]
fn puppets_walk_the_routes_of_the_retail_meshes() {
    let dir = ss2_testkit::require_game_data!();
    let step_up: Option<f32> = std::env::var("SS2_STEP_UP")
        .ok()
        .and_then(|v| v.parse().ok());
    let all = run(&dir, step_up);
    assert!(
        all.stepped <= all.routes / 500,
        "{} of {} walks stepped up {STEP_UP} m or more in one tick without a jump: the floor probe \
         looks too high again",
        all.stepped,
        all.routes
    );
    assert!(
        all.arrived * 100 >= all.routes * 70,
        "only {} of {} routes were walked",
        all.arrived,
        all.routes
    );
}
