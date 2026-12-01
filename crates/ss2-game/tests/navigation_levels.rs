//! Data-gated (skips without `SS2_DATA_DIR`): the navigation mover on the retail levels' own nav
//! meshes (roadmap T09-045).
//!
//! For each campaign level with a mesh, a few placed puppets are paired with a goal on the mesh
//! that the puppet's straight line does not reach (`NavGraph::can_move` is false: the line leaves
//! the connected mesh or climbs a step the puppet cannot) but a route does (the A* path is at least
//! 1.3 times the straight distance). A stand-in puppet is put at the enemy's placement with the
//! goal as its foe and `GameplayWorld::think_ai` runs: the test reports whether a path was found,
//! its length, whether the puppet arrives in the sim and how much of its walk stays on the mesh,
//! next to a control puppet with navigation disabled that walks the straight line.
//!
//! The puppets walk on the level's own collision (T09-125: they follow its floor, step up and down
//! and stop at its walls), so the walk is at floor height end to end; "stays on the mesh" is still
//! reported as the share of the walk off the authored mesh. Run with `--nocapture` for the table.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_sim::model::Transform;
use ss2_sim::record::{MemberKey, Record, RecordValue};
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

const DT: f32 = 1.0 / 60.0;
/// Kleer's own step limits (`ma_fStepUpHeight2`, `ma_fStepDownHeight`).
const UP: f32 = 2.0;
const DOWN: f32 = 8.0;

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

fn polyline_length(path: &[Vec3]) -> f32 {
    path.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

fn puppet_record(id: u32, at: Vec3, navigation: bool) -> Record {
    let mut record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    // The goal is a point the puppet is told about, not an enemy it must see: with the level's
    // walls in the way (T09-125: the puppets collide with the level now), it senses through them
    // (`TS_SEETHROUGHWALLS`, `crate::senses`).
    .member("SPuppetEntity", "1300", RecordValue::Int(8));
    if !navigation {
        record = record.member(
            "SPuppetEntity",
            "en_bDisableNavigation",
            RecordValue::Int(1),
        );
    }
    record
}

struct Walk {
    end: String,
    heights: Heights,
    arrived_at: Option<f32>,
    walked: f32,
    ticks: u32,
    off_mesh_ticks: u32,
    plans: u32,
    failures: u32,
}

/// The surface of the level a puppet at `at` stands on: the one of the collision's column nearest
/// to its feet within 3 m (decorations and overhangs are in the column too, the feet are on one of
/// the surfaces), else the mesh's plane.
fn floor_under(physics: &QueryWorld, graph: &NavGraph, at: Vec3) -> Option<f32> {
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let mut hits = Vec::new();
    if let Some(ray) = Ray::new(Vec3::new(at.x, at.y + 3.0, at.z), Vec3::NEG_Y) {
        physics.raycast_all(&ray, 6.0, &filter, &mut hits);
    }
    hits.iter()
        .map(|h| h.point.y)
        .min_by(|a, b| (a - at.y).abs().total_cmp(&(b - at.y).abs()))
        .or_else(|| graph.floor_within(at.x, at.z, at.y - 3.0, at.y + 3.0))
}

/// How far the puppets were from the floor under them, tick by tick.
#[derive(Default, Clone, Copy)]
struct Heights {
    sum: f32,
    worst: f32,
    ticks: u32,
    /// Ticks more than 5 cm off the floor, not counting the ones in a fall.
    off: u32,
    falling: u32,
}

impl Heights {
    fn note(&mut self, error: f32, falling: bool) {
        self.ticks += 1;
        self.sum += error;
        self.worst = self.worst.max(error);
        if falling {
            self.falling += 1;
        } else if error > 0.05 {
            self.off += 1;
        }
    }
}

fn walk(
    graph: &NavGraph,
    physics: &QueryWorld,
    start: Vec3,
    goal: Vec3,
    navigation: bool,
    seconds: f32,
) -> Walk {
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    world.set_nav_graph(Some(graph.clone()));
    let report = world.spawn_records(&[puppet_record(1, start, navigation)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = start;
    let foe = [goal];
    let mut walk = Walk {
        end: String::new(),
        heights: Heights::default(),
        arrived_at: None,
        walked: 0.0,
        ticks: 0,
        off_mesh_ticks: 0,
        plans: 0,
        failures: 0,
    };
    let mut last = start;
    let ticks = (seconds / DT) as u32;
    for tick in 0..ticks {
        world.think_ai(physics, &foe, &profile, DT);
        let puppet = world.puppet(id).unwrap();
        let position = puppet.position;
        if let Some(floor) = floor_under(physics, graph, position) {
            walk.heights
                .note((position.y - floor).abs(), puppet.ground.is_falling());
        }
        walk.walked += horizontal(position, last);
        last = position;
        walk.ticks += 1;
        if graph.node_at(position).is_none() {
            walk.off_mesh_ticks += 1;
        }
        if walk.arrived_at.is_none() && horizontal(position, goal) <= profile.attack_range + 0.5 {
            walk.arrived_at = Some(tick as f32 * DT);
            break;
        }
    }
    let puppet = world.puppet(id).unwrap();
    walk.plans = puppet.nav.plans();
    walk.failures = puppet.nav.failures();
    walk.end = format!(
        "ended at {:?} {:?}, {} moves refused (last: {:?}), nav failure {:?}",
        puppet.position,
        puppet.ground.footing(),
        puppet.ground.refused(),
        puppet.ground.last_refusal(),
        puppet.nav.last_failure()
    );
    walk
}

/// Puppet placements of a level that have no parent and stand on the mesh.
fn puppet_spots(records: &[Record], graph: &NavGraph) -> Vec<Vec3> {
    records
        .iter()
        .filter(|r| r.parent.is_none() && r.members.iter().any(|m| m.owner == "SPuppetEntity"))
        .filter(|r| {
            // Not the dormant templates' neighbours only: any placed puppet counts.
            r.find(&MemberKey::named("SPuppetEntity", "en_slHealth"))
                .is_some()
        })
        .filter_map(|r| r.placement.map(|t| Vec3::from_array(t.translation)))
        // On the mesh's floor: within a step of the plane of the node under it (a puppet on a
        // roof 36 m above the mesh's ground has no route, and the old test let such a puppet
        // stand on the mesh by moving it there).
        .filter(|p| {
            graph
                .node_at(*p)
                .is_some_and(|n| (graph.mesh().nodes[n].height_at(p.x, p.z) - p.y).abs() <= UP)
        })
        .collect()
}

/// The goal for a puppet at `from`: the nearest node centre (25 to 90 m away) the straight line
/// does not reach but a route does, whose route is at least 1.3 times the straight distance.
fn detour_goal(graph: &NavGraph, from: Vec3) -> Option<(Vec3, Vec<Vec3>)> {
    let mut best: Option<(f32, Vec3, Vec<Vec3>)> = None;
    for node in &graph.mesh().nodes {
        let goal = node.center();
        let straight = horizontal(from, goal);
        if !(25.0..=90.0).contains(&straight) {
            continue;
        }
        if best.as_ref().is_some_and(|(d, ..)| straight >= *d) {
            continue;
        }
        if graph.can_move(from, goal, DOWN, UP) {
            continue;
        }
        let Some(path) = graph.find_waypoints(from, goal, DOWN, UP) else {
            continue;
        };
        if path.len() > 2 && polyline_length(&path) >= 1.3 * straight {
            best = Some((straight, goal, path));
        }
    }
    best.map(|(_, goal, path)| (goal, path))
}

#[test]
fn puppets_walk_round_the_geometry_on_the_retail_nav_meshes() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut with_mesh, mut pairs, mut arrived_pairs, mut levels_proven) = (0, 0, 0, 0);
    let (mut protocol_pairs, mut protocol_arrived) = (0, 0);
    let (mut off_sum, mut control_sum) = (0.0_f32, 0.0_f32);
    let mut heights = Heights::default();
    let mut not_arrived = Vec::new();
    eprintln!(
        "{:<26} {:>5} {:>8} {:>8} {:>6} {:>8} {:>8} {:>9} {:>9} {:>8} {:>7}",
        "level",
        "nodes",
        "straight",
        "path",
        "wpts",
        "arrive s",
        "walked",
        "off-mesh%",
        "control%",
        "worst dy",
        "off 5cm%"
    );
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(Some(graph)) = NavGraph::from_wld_bytes(&bytes) else {
            continue;
        };
        with_mesh += 1;
        // The level's own collision under the puppets' feet.
        let options = LoadOptions {
            max_texture_size: 4,
        };
        let Ok(scene) = load_level(&vfs, &level.wld, &options, &mut |_| {}) else {
            continue;
        };
        let Ok(physics) = build_static(&scene) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let spots = puppet_spots(&records, &graph);
        // A few puppets spread over the level's list.
        let picks: Vec<Vec3> = if spots.len() <= 6 {
            spots.clone()
        } else {
            (0..6).map(|i| spots[i * (spots.len() - 1) / 5]).collect()
        };
        let mut level_arrived = 0;
        for from in picks {
            // T09-045's protocol: pairs are taken until a level has two arrivals; the rest are
            // walked too and counted apart.
            let in_protocol = level_arrived < 2;
            let Some((goal, path)) = detour_goal(&graph, from) else {
                continue;
            };
            pairs += 1;
            protocol_pairs += usize::from(in_protocol);
            let straight = horizontal(from, goal);
            let length = polyline_length(&path);
            let seconds = length / 8.5 * 1.5 + 12.0;
            let nav = walk(&graph, &physics, from, goal, true, seconds);
            let control = walk(&graph, &physics, from, goal, false, seconds);
            let off = 100.0 * nav.off_mesh_ticks as f32 / nav.ticks as f32;
            let control_off = 100.0 * control.off_mesh_ticks as f32 / control.ticks as f32;
            eprintln!(
                "{:<26} {:>5} {:>8.1} {:>8.1} {:>6} {:>8} {:>8.1} {:>9.1} {:>9.1} {:>8.2} {:>7.2}",
                level.id,
                graph.node_count(),
                straight,
                length,
                path.len(),
                nav.arrived_at
                    .map_or("-".to_string(), |s| format!("{s:.1}")),
                nav.walked,
                off,
                control_off,
                nav.heights.worst,
                100.0 * nav.heights.off as f32 / nav.heights.ticks.max(1) as f32,
            );
            heights.sum += nav.heights.sum;
            heights.worst = heights.worst.max(nav.heights.worst);
            heights.ticks += nav.heights.ticks;
            heights.off += nav.heights.off;
            heights.falling += nav.heights.falling;
            if nav.arrived_at.is_none() {
                eprintln!(
                    "  not arrived: {} from {from:?} to {goal:?}: {} plans, {} failures, {}",
                    level.id, nav.plans, nav.failures, nav.end
                );
                not_arrived.push(format!("{} {from:?} -> {goal:?}", level.id));
            }
            assert!(path.len() > 2, "{}: a path round the geometry", level.id);
            if nav.arrived_at.is_some() {
                arrived_pairs += 1;
                protocol_arrived += usize::from(in_protocol);
                level_arrived += 1;
                // The walk is a route over the mesh (its look-ahead cuts corners the mesh
                // allows), not the straight line over the gap.
                off_sum += off;
                control_sum += control_off;
            }
        }
        if level_arrived > 0 {
            levels_proven += 1;
        }
    }
    eprintln!(
        "{with_mesh} levels with a mesh, {pairs} puppet/goal pairs, {arrived_pairs} arrived, \
         {levels_proven} levels with an arrival; by T09-045's protocol (two arrivals a level, then          stop) {protocol_arrived} of {protocol_pairs}"
    );
    eprintln!(
        "height over {} ticks of the navigating puppets: mean error to the floor {:.4} m, worst {:.2} m, {:.2}% of the ticks more than 5 cm off the floor, {:.2}% in a fall",
        heights.ticks,
        heights.sum / heights.ticks.max(1) as f32,
        heights.worst,
        100.0 * heights.off as f32 / heights.ticks.max(1) as f32,
        100.0 * heights.falling as f32 / heights.ticks.max(1) as f32,
    );
    for pair in &not_arrived {
        eprintln!("  never arrived: {pair}");
    }
    // The mesh is the authored approximation of the floor, not the floor itself: a puppet may cut
    // a corner the mesh does not cover (the original's own look-ahead does too), but on the whole
    // it walks over the mesh and the straight-line control does not.
    let (off_mean, control_mean) = (
        off_sum / arrived_pairs.max(1) as f32,
        control_sum / arrived_pairs.max(1) as f32,
    );
    eprintln!("mean share of the walk off the mesh: {off_mean:.2}% (control {control_mean:.2}%)");
    assert!(
        off_mean < 2.0 && control_mean > 15.0,
        "{off_mean} vs {control_mean}"
    );
    assert!(with_mesh >= 40, "{with_mesh} levels with a mesh");
    assert!(
        levels_proven >= 3,
        "arrivals in only {levels_proven} levels"
    );
}

/// 200 puppets in a crowd on the largest retail mesh (`5_1_village`, 4,629 nodes) all want the
/// same foe across geometry: the path budget spreads their searches over several ticks and a tick
/// stays cheap. Prints the per-tick cost (release build: `cargo test --release ... --nocapture`).
#[test]
fn a_crowd_on_the_largest_mesh_plans_within_the_budget_and_a_tick_stays_cheap() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let level = levels.iter().find(|l| l.id == "5_1_village").unwrap();
    let bytes = vfs.read(&level.wld).unwrap();
    let graph = NavGraph::from_wld_bytes(&bytes).unwrap().unwrap();
    let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let real = build_static(&scene).unwrap();
    // The base: the puppet spot with a detour whose 14 m square has the most floor under it (the
    // grid of the crowd must stand on the floor, not over the edge of the storey it is on).
    let crowd_spots = |base: Vec3| -> Vec<Vec3> {
        (0..400)
            .map(|i| {
                base + Vec3::new(
                    (i % 20) as f32 * 0.7 - 7.0,
                    0.0,
                    (i / 20) as f32 * 0.7 - 7.0,
                )
            })
            .filter(|p| {
                graph.node_at(*p).is_some()
                    && floor_under(&real, &graph, *p).is_some_and(|y| (y - base.y).abs() <= 1.0)
            })
            .collect()
    };
    let (base, goal) = puppet_spots(&records, &graph)
        .into_iter()
        .filter_map(|spot| detour_goal(&graph, spot).map(|(goal, _)| (spot, goal)))
        .max_by_key(|(spot, _)| crowd_spots(*spot).len())
        .expect("a puppet with a detour on 5_1_village");
    // The mesh's planes alone (no collision: the fallback floor), then the level's collision.
    let empty = QueryWorld::new();
    for (label, physics) in [("mesh planes", &empty), ("level collision", &real)] {
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        world.set_nav_graph(Some(graph.clone()));
        let spots: Vec<Vec3> = crowd_spots(base).into_iter().take(200).collect();
        let records: Vec<Record> = spots
            .iter()
            .enumerate()
            .map(|(i, p)| puppet_record(100 + i as u32, *p, true))
            .collect();
        let report = world.spawn_records(&records);
        let ids: Vec<_> = report.entities.iter().map(|e| e.1.unwrap()).collect();
        for (id, p) in ids.iter().zip(&spots) {
            world.puppet_mut(*id).unwrap().position = *p;
        }
        let allowance = ss2_game::ai_budget::PathConfig::default().max_per_tick as u32;
        let foe = [goal];
        let (mut before, mut most, mut last_plan_tick) = (0_u32, 0_u32, 0);
        let mut times = Vec::new();
        for tick in 0..900 {
            let started = std::time::Instant::now();
            world.think_ai(physics, &foe, &profile, DT);
            times.push(started.elapsed());
            let total: u32 = ids
                .iter()
                .map(|id| world.puppet(*id).unwrap().nav.plans())
                .sum();
            most = most.max(total - before);
            if total != before {
                last_plan_tick = tick;
            }
            before = total;
        }
        let near = ids
            .iter()
            .filter(|id| {
                horizontal(world.puppet(**id).unwrap().position, goal) <= profile.attack_range + 1.0
            })
            .count();
        let failed = ids
            .iter()
            .filter(|id| world.puppet(**id).unwrap().nav.is_failed())
            .count();
        let mut causes = std::collections::BTreeMap::new();
        for id in &ids {
            if let Some(cause) = world.puppet(*id).unwrap().nav.last_failure() {
                *causes.entry(format!("{cause:?}")).or_insert(0) += 1;
            }
        }
        eprintln!("[{label}] last failure causes: {causes:?}");
        eprintln!(
            "[{label}] after 15 s: {near} of {} at the foe, {failed} standing after a failed plan",
            ids.len()
        );
        times.sort();
        let mean = times.iter().sum::<std::time::Duration>() / times.len() as u32;
        eprintln!(
            "[{label}] {} puppets on {} ({} nodes): think_ai per tick mean {mean:?}, median {:?}, p99 {:?}, max {:?}; {before} plans in all, at most {most} in one tick (allowance {allowance}), the last in tick {last_plan_tick}",
            spots.len(),
            level.id,
            graph.node_count(),
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            times[times.len() - 1],
        );
        assert!(most <= allowance, "{most} plans in one tick");
        assert!(before >= spots.len() as u32 / 2, "only {before} plans");
        assert!(
            near * 10 >= ids.len() * 9,
            "only {near} of {} reached the foe",
            ids.len()
        );
    }
}
