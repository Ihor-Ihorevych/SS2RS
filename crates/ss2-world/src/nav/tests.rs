//! Unit tests on hand-built nav meshes (roadmap T07-051).

use ss2_core::math::Vec3;
use ss2_format_wld::{NavDirection, NavLink, NavMesh, NavNode};

use super::*;

fn node(x: i32, z: i32, size: u16, links: Vec<NavLink>) -> NavNode {
    NavNode {
        x,
        z,
        width: size,
        depth: size,
        plane: [0.0, 0.0, 0.0],
        links,
    }
}

fn link(target: u32, direction: NavDirection, point: Vec3) -> NavLink {
    NavLink {
        target,
        direction,
        height: point.y,
        point,
    }
}

/// A "C"-shaped mesh of five 10x10 nodes around a gap at (10..20, 0..10) (no node there, as if a
/// wall stood on it): 0 (0..10, 0..10) -> 1 (0..10, 10..20) -> 2 (10..20, 10..20) ->
/// 3 (20..30, 10..20) -> 4 (20..30, 0..10). The only way from node 0 to node 4 goes up and over
/// through 1, 2 and 3.
fn c_shaped_mesh() -> NavMesh {
    NavMesh {
        nodes: vec![
            node(
                0,
                0,
                10,
                vec![link(1, NavDirection::PlusZ, Vec3::new(5.0, 0.0, 10.0))],
            ),
            node(
                0,
                10,
                10,
                vec![
                    link(0, NavDirection::MinusZ, Vec3::new(5.0, 0.0, 10.0)),
                    link(2, NavDirection::PlusX, Vec3::new(10.0, 0.0, 15.0)),
                ],
            ),
            node(
                10,
                10,
                10,
                vec![
                    link(1, NavDirection::MinusX, Vec3::new(10.0, 0.0, 15.0)),
                    link(3, NavDirection::PlusX, Vec3::new(20.0, 0.0, 15.0)),
                ],
            ),
            node(
                20,
                10,
                10,
                vec![
                    link(2, NavDirection::MinusX, Vec3::new(20.0, 0.0, 15.0)),
                    link(4, NavDirection::MinusZ, Vec3::new(25.0, 0.0, 10.0)),
                ],
            ),
            node(
                20,
                0,
                10,
                vec![link(3, NavDirection::PlusZ, Vec3::new(25.0, 0.0, 10.0))],
            ),
        ],
    }
}

#[test]
fn a_path_routes_around_a_gap_instead_of_through_it() {
    let graph = NavGraph::new(c_shaped_mesh());
    let from = Vec3::new(5.0, 0.0, 5.0);
    let to = Vec3::new(25.0, 0.0, 5.0);
    let path = graph.find_path(from, to).expect("a route exists");
    assert_eq!(path.first(), Some(&from));
    assert_eq!(path.last(), Some(&to));
    // Not the trivial two-point fallback: the route really goes through the mesh's own nodes.
    assert!(path.len() > 2, "{path:?}");
    // It detours (up to z=10..20) rather than cutting straight across the gap at z<10: the
    // travelled length must be noticeably longer than the straight-line distance (20 m).
    let travelled: f32 = path.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let straight = (to - from).length();
    assert!(
        travelled > straight * 1.2,
        "travelled {travelled}, straight {straight}"
    );
    // Every waypoint is at or above z = 0 and none sits inside the gap rectangle itself (10..20,
    // 0..10) — the route never claims a point that is not on any node.
    for p in &path {
        let in_gap = (10.0..20.0).contains(&p.x) && (0.0..10.0).contains(&p.z);
        assert!(!in_gap, "{p:?} sits inside the gap: {path:?}");
    }
}

#[test]
fn unreachable_gives_none() {
    // Two single-node meshes, both landed on by the points, with no link between them.
    let mesh = NavMesh {
        nodes: vec![node(0, 0, 10, vec![]), node(100, 0, 10, vec![])],
    };
    let graph = NavGraph::new(mesh);
    let path = graph.find_path(Vec3::new(5.0, 0.0, 5.0), Vec3::new(105.0, 0.0, 5.0));
    assert_eq!(path, None);
}

#[test]
fn points_off_the_mesh_fall_back_to_the_straight_line() {
    let graph = NavGraph::new(c_shaped_mesh());
    let from = Vec3::new(5.0, 0.0, 5.0);
    let off_mesh = Vec3::new(1000.0, 0.0, 1000.0);
    assert_eq!(graph.find_path(from, off_mesh), Some(vec![from, off_mesh]));
    // No mesh at all: every point is off it.
    let empty = NavGraph::new(NavMesh::default());
    assert_eq!(empty.find_path(from, off_mesh), Some(vec![from, off_mesh]));
}

#[test]
fn the_same_node_gives_the_straight_line_too() {
    let graph = NavGraph::new(c_shaped_mesh());
    let a = Vec3::new(2.0, 0.0, 2.0);
    let b = Vec3::new(8.0, 0.0, 8.0);
    assert_eq!(graph.find_path(a, b), Some(vec![a, b]));
}

#[test]
fn finding_the_same_path_twice_gives_bit_identical_results() {
    let graph = NavGraph::new(c_shaped_mesh());
    let from = Vec3::new(5.0, 0.0, 5.0);
    let to = Vec3::new(25.0, 0.0, 5.0);
    let first = graph.find_path(from, to);
    for _ in 0..20 {
        assert_eq!(graph.find_path(from, to), first);
    }
}

#[test]
fn a_straight_corridor_is_smoothed_to_its_two_ends() {
    // Three nodes in a row with nothing to detour around: the smoothed path should collapse to
    // exactly the start and end points (every intermediate link point sits on the mesh).
    let mesh = NavMesh {
        nodes: vec![
            node(
                0,
                0,
                10,
                vec![link(1, NavDirection::PlusX, Vec3::new(10.0, 0.0, 5.0))],
            ),
            node(
                10,
                0,
                10,
                vec![
                    link(0, NavDirection::MinusX, Vec3::new(10.0, 0.0, 5.0)),
                    link(2, NavDirection::PlusX, Vec3::new(20.0, 0.0, 5.0)),
                ],
            ),
            node(
                20,
                0,
                10,
                vec![link(1, NavDirection::MinusX, Vec3::new(20.0, 0.0, 5.0))],
            ),
        ],
    };
    let graph = NavGraph::new(mesh);
    let from = Vec3::new(2.0, 0.0, 5.0);
    let to = Vec3::new(28.0, 0.0, 5.0);
    assert_eq!(graph.find_path(from, to), Some(vec![from, to]));
}

// ---- T09-045: the straight-line test, the unsmoothed path, the lookup grid ----------------------

/// The path service's own default step limits for these tests (a puppet that steps 2 up and 8
/// down: Kleer's `ma_fStepUpHeight2` and `ma_fStepDownHeight`).
const UP: f32 = 2.0;
const DOWN: f32 = 8.0;

#[test]
fn the_lookup_grid_agrees_with_a_scan_of_the_mesh() {
    let mesh = c_shaped_mesh();
    let graph = NavGraph::new(mesh.clone());
    for xi in -4..34 {
        for zi in -4..24 {
            let (x, z) = (xi as f32 + 0.37, zi as f32 + 0.61);
            assert_eq!(
                graph.node_at(Vec3::new(x, 0.0, z)),
                mesh.node_at(x, 0.0, z).map(|n| n as usize),
                "({x}, {z})"
            );
        }
    }
    assert_eq!(graph.node_at(Vec3::new(f32::NAN, 0.0, 0.0)), None);
    assert_eq!(NavGraph::default().node_at(Vec3::ZERO), None);
}

#[test]
fn the_grid_picks_the_nearest_stacked_node_like_the_scan() {
    // Two nodes on the same footprint: a ground floor at height 0 and a gallery at height 6.
    let mut gallery = node(0, 0, 10, vec![]);
    gallery.plane = [6.0, 0.0, 0.0];
    let mesh = NavMesh {
        nodes: vec![node(0, 0, 10, vec![]), gallery],
    };
    let graph = NavGraph::new(mesh);
    assert_eq!(graph.node_at(Vec3::new(5.0, 0.2, 5.0)), Some(0));
    assert_eq!(graph.node_at(Vec3::new(5.0, 5.0, 5.0)), Some(1));
}

#[test]
fn a_line_across_the_gap_is_not_free_but_the_way_round_is() {
    let graph = NavGraph::new(c_shaped_mesh());
    // Straight from node 0 to node 4 crosses the gap (10..20, 0..10) where no node is.
    assert!(!graph.can_move(
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(25.0, 0.0, 5.0),
        DOWN,
        UP
    ));
    // Along the first two nodes (0 then 1, through the link at z = 10) it is free.
    assert!(graph.can_move(
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 15.0),
        DOWN,
        UP
    ));
    // Node 0 -> 1 -> 2: leaves node 1 through the x = 10 edge at z = 15, where its link is.
    assert!(graph.can_move(
        Vec3::new(5.0, 0.0, 8.0),
        Vec3::new(15.0, 0.0, 18.0),
        DOWN,
        UP
    ));
    // Cutting the corner of the gap: leaves node 0 through x = 10 at z = 8, where node 0 has no
    // link at all.
    assert!(!graph.can_move(
        Vec3::new(5.0, 0.0, 8.0),
        Vec3::new(15.0, 0.0, 18.0 - 6.0),
        DOWN,
        UP
    ));
}

#[test]
fn a_point_off_the_mesh_or_on_the_same_node_is_always_free() {
    let graph = NavGraph::new(c_shaped_mesh());
    let on = Vec3::new(5.0, 0.0, 5.0);
    assert!(graph.can_move(on, Vec3::new(500.0, 0.0, 500.0), DOWN, UP));
    assert!(graph.can_move(Vec3::new(-50.0, 0.0, 0.0), on, DOWN, UP));
    assert!(graph.can_move(on, Vec3::new(9.0, 0.0, 1.0), DOWN, UP));
    assert!(NavGraph::default().can_move(on, Vec3::new(25.0, 0.0, 5.0), DOWN, UP));
}

/// Two nodes side by side with a ledge of `rise` metres between them (the second node's plane is
/// `rise` higher, its reverse link too).
fn ledge_mesh(rise: f32) -> NavMesh {
    let mut high = node(
        10,
        0,
        10,
        vec![NavLink {
            target: 0,
            direction: NavDirection::MinusX,
            height: rise,
            point: Vec3::new(10.0, rise, 5.0),
        }],
    );
    high.plane = [rise, 0.0, 0.0];
    NavMesh {
        nodes: vec![
            node(
                0,
                0,
                10,
                vec![NavLink {
                    target: 1,
                    direction: NavDirection::PlusX,
                    height: 0.0,
                    point: Vec3::new(10.0, 0.0, 5.0),
                }],
            ),
            high,
        ],
    }
}

#[test]
fn a_step_beyond_the_puppets_limit_blocks_the_line_and_the_path() {
    let low = Vec3::new(5.0, 0.0, 5.0);
    let low_goal = |rise: f32| Vec3::new(15.0, rise, 5.0);
    // A 1.5 m ledge is within a step up of 2: walkable both ways.
    let near = NavGraph::new(ledge_mesh(1.5));
    assert!(near.can_move(low, low_goal(1.5), DOWN, UP));
    assert!(near.find_waypoints(low, low_goal(1.5), DOWN, UP).is_some());
    // A 3 m ledge is not: neither the straight line nor any path, but coming down it is (step
    // down 8).
    let far = NavGraph::new(ledge_mesh(3.0));
    assert!(!far.can_move(low, low_goal(3.0), DOWN, UP));
    assert_eq!(far.find_waypoints(low, low_goal(3.0), DOWN, UP), None);
    assert!(far.can_move(low_goal(3.0), low, DOWN, UP));
    // A taller puppet's limits open it.
    assert!(far.can_move(low, low_goal(3.0), DOWN, 4.0));
}

#[test]
fn the_unsmoothed_path_has_one_waypoint_per_boundary_crossed() {
    let graph = NavGraph::new(c_shaped_mesh());
    let from = Vec3::new(5.0, 0.0, 5.0);
    let to = Vec3::new(25.0, 0.0, 5.0);
    let waypoints = graph.find_waypoints(from, to, DOWN, UP).unwrap();
    // Route over nodes 0, 1, 2, 3, 4: four crossings plus the two ends.
    assert_eq!(waypoints.len(), 6, "{waypoints:?}");
    assert_eq!(waypoints[0], from);
    assert_eq!(waypoints[5], to);
    // Each crossing is the link centre pushed 0.01 m along the direction of travel.
    assert_eq!(waypoints[1], Vec3::new(5.0, 0.0, 10.01));
    assert_eq!(waypoints[2], Vec3::new(10.01, 0.0, 15.0));
    assert_eq!(waypoints[3], Vec3::new(20.01, 0.0, 15.0));
    assert_eq!(waypoints[4], Vec3::new(25.0, 0.0, 9.99));
    // The smoothed path is the same route with the waypoints a straight line can skip removed.
    let smoothed = graph.find_path(from, to).unwrap();
    assert!(smoothed.len() <= waypoints.len());
}

/// T09-125: the floors under a point are the planes of every node containing it, and the highest
/// one in the range is the one a body stands on.
#[test]
fn the_floor_under_a_point_is_the_highest_plane_in_reach() {
    // A 10x10 floor at 0 and, over the same square, a stub 1x1 node at 1.5 and a storey at 6.
    let mut floor = node(0, 0, 10, Vec::new());
    floor.plane = [0.0, 0.0, 0.0];
    let mut stub = node(4, 4, 1, Vec::new());
    stub.plane = [1.5, 0.0, 0.0];
    let mut upper = node(0, 0, 10, Vec::new());
    upper.plane = [6.0, 0.0, 0.0];
    let graph = NavGraph::new(NavMesh {
        nodes: vec![floor, stub, upper],
    });
    // Nothing is under a point off the mesh.
    assert_eq!(graph.floor_within(20.0, 20.0, -100.0, 100.0), None);
    // From a puppet at 0.5 with a step of 2 up and 8 down: the stub (1.5) is the highest within
    // reach, the storey at 6 is not.
    assert_eq!(
        graph.floor_within(4.5, 4.5, 0.5 - 8.0, 0.5 + 2.0),
        Some(1.5)
    );
    // Off the stub the floor at 0 is the only one in reach.
    assert_eq!(
        graph.floor_within(1.5, 1.5, 0.5 - 8.0, 0.5 + 2.0),
        Some(0.0)
    );
    // From the storey: its own plane, then the lower ones down to the reach.
    assert_eq!(
        graph.floor_within(1.5, 1.5, 6.0 - 8.0, 6.0 + 2.0),
        Some(6.0)
    );
    assert_eq!(graph.floor_within(1.5, 1.5, 100.0, 200.0), None);
}
