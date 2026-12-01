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
//! The sim has no collision for puppets, so "stays on the mesh" is the stand-in for "does not walk
//! through the level's walls". Run with `--nocapture` for the table.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_physics::query::QueryWorld;
use ss2_sim::model::Transform;
use ss2_sim::record::{MemberKey, Record, RecordValue};
use ss2_vfs::Vfs;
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
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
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
    arrived_at: Option<f32>,
    walked: f32,
    ticks: u32,
    off_mesh_ticks: u32,
    plans: u32,
    failures: u32,
}

/// A puppet keeps its placement height in this sim (nothing makes it follow the ground:
/// follow-up of T09-045); the tests let it stand on the mesh's own floor instead, so the storeys of
/// a level are told apart as the original's physics would tell them: the highest floor within a
/// step of the puppet (stub nodes overlap the floor's own).
fn settle(graph: &NavGraph, world: &mut GameplayWorld, id: ss2_sim::EntityId) -> Vec3 {
    let mut position = world.puppet(id).unwrap().position;
    let floor = graph
        .mesh()
        .nodes
        .iter()
        .filter(|n| n.contains_xz(position.x, position.z))
        .map(|n| n.height_at(position.x, position.z))
        .filter(|h| (h - position.y).abs() <= UP)
        .fold(f32::MIN, f32::max);
    if floor > f32::MIN {
        position.y = floor;
    } else if let Some(node) = graph.node_at(position) {
        // Placed in the air above the mesh (the original lets it fall): onto the nearest floor.
        position.y = graph.mesh().nodes[node].height_at(position.x, position.z);
    }
    world.puppet_mut(id).unwrap().position = position;
    position
}

fn walk(graph: &NavGraph, start: Vec3, goal: Vec3, navigation: bool, seconds: f32) -> Walk {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    world.set_nav_graph(Some(graph.clone()));
    let report = world.spawn_records(&[puppet_record(1, start, navigation)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = start;
    let foe = [goal];
    let mut walk = Walk {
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
        world.think_ai(&physics, &foe, &profile, DT);
        let position = settle(graph, &mut world, id);
        walk.walked += horizontal(position, last);
        last = position;
        walk.ticks += 1;
        // The puppet keeps its placement height in this sim: look the node up at the goal's own
        // storey when the puppet is on the mesh at all.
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
        .filter(|p| graph.node_at(*p).is_some())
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
    let (mut off_sum, mut control_sum) = (0.0_f32, 0.0_f32);
    eprintln!(
        "{:<26} {:>5} {:>8} {:>8} {:>6} {:>8} {:>8} {:>9} {:>9}",
        "level", "nodes", "straight", "path", "wpts", "arrive s", "walked", "off-mesh%", "control%"
    );
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(Some(graph)) = NavGraph::from_wld_bytes(&bytes) else {
            continue;
        };
        with_mesh += 1;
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
            if level_arrived >= 2 {
                break;
            }
            let Some((goal, path)) = detour_goal(&graph, from) else {
                continue;
            };
            pairs += 1;
            let straight = horizontal(from, goal);
            let length = polyline_length(&path);
            let seconds = length / 8.5 * 1.5 + 12.0;
            let nav = walk(&graph, from, goal, true, seconds);
            let control = walk(&graph, from, goal, false, seconds);
            let off = 100.0 * nav.off_mesh_ticks as f32 / nav.ticks as f32;
            let control_off = 100.0 * control.off_mesh_ticks as f32 / control.ticks as f32;
            eprintln!(
                "{:<26} {:>5} {:>8.1} {:>8.1} {:>6} {:>8} {:>8.1} {:>9.1} {:>9.1}",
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
            );
            if nav.arrived_at.is_none() {
                eprintln!(
                    "  not arrived: {} from {from:?} to {goal:?}: {} plans, {} failures",
                    level.id, nav.plans, nav.failures
                );
            }
            assert!(path.len() > 2, "{}: a path round the geometry", level.id);
            if nav.arrived_at.is_some() {
                arrived_pairs += 1;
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
         {levels_proven} levels with an arrival"
    );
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
    let (base, goal) = puppet_spots(&records, &graph)
        .into_iter()
        .find_map(|spot| detour_goal(&graph, spot).map(|(goal, _)| (spot, goal)))
        .expect("a puppet with a detour on 5_1_village");
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    world.set_nav_graph(Some(graph.clone()));
    let spots: Vec<Vec3> = (0..400)
        .map(|i| {
            base + Vec3::new(
                (i % 20) as f32 * 0.7 - 7.0,
                0.0,
                (i / 20) as f32 * 0.7 - 7.0,
            )
        })
        .filter(|p| graph.node_at(*p).is_some())
        .take(200)
        .collect();
    let records: Vec<Record> = spots
        .iter()
        .enumerate()
        .map(|(i, p)| puppet_record(100 + i as u32, *p, true))
        .collect();
    let report = world.spawn_records(&records);
    let ids: Vec<_> = report.entities.iter().map(|e| e.1.unwrap()).collect();
    for (id, p) in ids.iter().zip(&spots) {
        world.puppet_mut(*id).unwrap().position = *p;
        settle(&graph, &mut world, *id);
    }
    let allowance = ss2_game::ai_budget::PathConfig::default().max_per_tick as u32;
    let foe = [goal];
    let (mut before, mut most, mut last_plan_tick) = (0_u32, 0_u32, 0);
    let mut times = Vec::new();
    for tick in 0..900 {
        let started = std::time::Instant::now();
        world.think_ai(&physics, &foe, &profile, DT);
        times.push(started.elapsed());
        for id in &ids {
            settle(&graph, &mut world, *id);
        }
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
    eprintln!("last failure causes: {causes:?}");
    eprintln!(
        "after 15 s: {near} of {} at the foe, {failed} standing after a failed plan",
        ids.len()
    );
    times.sort();
    let mean = times.iter().sum::<std::time::Duration>() / times.len() as u32;
    eprintln!(
        "{} puppets on {} ({} nodes): think_ai per tick mean {mean:?}, median {:?}, p99 {:?}, max {:?}; {before} plans in all, at most {most} in one tick (allowance {allowance}), the last in tick {last_plan_tick}",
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
