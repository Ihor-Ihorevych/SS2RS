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
