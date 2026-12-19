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

/// T09-126: two big nodes side by side, `A` (0..10) and `B` (10..30), linked both ways at x = 10,
/// and a 1x1 stub `S` at (10, 10) inside `B`'s first column with a link back to `A` and nothing
/// else (the retail meshes' "doorway" nodes), its plane a hair under `B`'s.
fn stub_mesh(stub_plane: f32) -> NavGraph {
    let mut a = node(0, 0, 10, Vec::new());
    a.depth = 20;
    a.links = vec![link(1, NavDirection::PlusX, Vec3::new(10.0, 0.0, 10.0))];
    let mut b = node(10, 0, 20, Vec::new());
    b.links = vec![link(0, NavDirection::MinusX, Vec3::new(10.0, 0.0, 10.0))];
    let mut stub = node(10, 10, 1, Vec::new());
    stub.plane = [stub_plane, 0.0, 0.0];
    stub.links = vec![link(
        0,
        NavDirection::MinusX,
        Vec3::new(10.0, stub_plane, 10.5),
    )];
    NavGraph::new(NavMesh {
        nodes: vec![a, b, stub],
    })
}

#[test]
fn a_point_on_a_stub_doorway_is_on_the_large_node_around_it_too() {
    let graph = stub_mesh(-0.1);
    // The puppet stands on the stub's plane: the original's lookup says the stub.
    let on_stub = Vec3::new(10.5, -0.1, 10.5);
    assert_eq!(graph.node_at(on_stub), Some(2));
    let goal = Vec3::new(25.0, 0.0, 10.0);
    // The stub's only link leads back to A, so a search from it alone goes back and round; with the
    // node it overlaps as a start too, the goal in B needs no route at all.
    assert_eq!(
        graph.find_waypoints(on_stub, goal, 8.0, 2.0),
        Some(vec![on_stub, goal])
    );
    assert!(graph.can_move(on_stub, goal, 8.0, 2.0));
    // The original's single lookups (what `find_path` keeps) take the detour through A.
    let detour = graph
        .waypoints(on_stub, goal, 8.0, 2.0, Plan::Original, &[])
        .unwrap();
    assert_eq!(
        detour.len(),
        4,
        "from, the stub's link, A's link, to: {detour:?}"
    );
    // A goal in A: from the stub the way is the link back (the stub is a valid start), the search
    // does not need the large node.
    let west = Vec3::new(2.0, 0.0, 10.0);
    let path = graph.find_waypoints(on_stub, west, 8.0, 2.0).unwrap();
    assert_eq!(path.first(), Some(&on_stub));
    assert_eq!(path.last(), Some(&west));
}

#[test]
fn a_node_outside_the_step_limits_is_not_a_candidate() {
    // A stub whose plane is 5 m under the floor: B's plane is 5 m above a puppet on the stub.
    let graph = stub_mesh(-5.0);
    let on_stub = Vec3::new(10.5, -5.0, 10.5);
    assert_eq!(graph.node_at(on_stub), Some(2));
    let goal = Vec3::new(25.0, 0.0, 10.0);
    // The step up of 2 does not reach B's plane (5 m above the puppet): the puppet is on the stub
    // alone, and there is no way for it (the link back climbs 5 m).
    assert_eq!(graph.find_waypoints(on_stub, goal, 8.0, 2.0), None);
    // With a step up of 6 the climb back is allowed, and B (5 m over the stub: another floor, not
    // the stub's own) is still not where the puppet is: it takes the way round through A.
    assert_eq!(
        graph
            .find_waypoints(on_stub, goal, 8.0, 6.0)
            .map(|p| p.len()),
        Some(4)
    );
}

#[test]
fn the_candidates_are_the_nearest_node_in_reach_and_the_others_of_its_floor() {
    // Six stacked 10x10 nodes at 0, 0.2, 0.5, 1.5, 3.0 and 9.0: the lookup of a point at 0.1 is the
    // node at 0 (nearest, 0.1 against 0.1 for 0.2: the lower index wins), and the nodes within
    // 1.5 m of its plane follow by distance (four at most); the node at 3.0 is another floor and
    // out of the step up of 2, 9.0 is another floor too.
    let mut nodes = Vec::new();
    for plane in [0.0, 0.2, 0.5, 1.5, 3.0, 9.0] {
        let mut n = node(0, 0, 10, Vec::new());
        n.plane = [plane, 0.0, 0.0];
        nodes.push(n);
    }
    let graph = NavGraph::new(NavMesh { nodes });
    let p = Vec3::new(5.0, 0.1, 5.0);
    assert_eq!(graph.node_at(p), Some(0));
    let found = graph.candidates(p, 8.0, 2.0);
    assert_eq!(
        found.as_slice(),
        &[0, 1, 2, 3],
        "its own floor: within 1.5 of the plane at 0"
    );
    let found = graph.candidates(p, 0.15, 0.15);
    assert_eq!(
        found.as_slice(),
        &[0, 1],
        "only 0 and 0.2 are within 15 cm of the point"
    );
    // With no limit at all the first is the original's lookup.
    assert_eq!(
        graph.candidates(p, f32::INFINITY, f32::INFINITY).as_slice()[0],
        0
    );
    assert_eq!(
        graph.candidates(Vec3::new(50.0, 0.0, 50.0), 8.0, 2.0).len,
        0
    );
    // A puppet standing on the storey at 9.0 has that floor, not the ones 9 m under it.
    let up = Vec3::new(5.0, 9.0, 5.0);
    assert_eq!(graph.candidates(up, 8.0, 2.0).as_slice(), &[5]);
}

#[test]
fn a_lone_node_far_above_or_below_a_point_is_not_a_node_under_it() {
    // One 10x10 node at 20 m: the original's lookup returns it for a point at 0 (a lone node is
    // returned whatever its height); a body that cannot climb 20 m is not on it, so a walk from
    // there is off the mesh and free, and no route is searched.
    let mut roof = node(0, 0, 10, Vec::new());
    roof.plane = [20.0, 0.0, 0.0];
    let graph = NavGraph::new(NavMesh { nodes: vec![roof] });
    let under = Vec3::new(5.0, 0.0, 5.0);
    assert_eq!(graph.node_at(under), Some(0));
    assert_eq!(graph.candidates(under, 8.0, 2.0).len, 0);
    assert!(graph.can_move(under, Vec3::new(50.0, 0.0, 5.0), 8.0, 2.0));
    assert_eq!(
        graph.find_waypoints(under, Vec3::new(50.0, 0.0, 5.0), 8.0, 2.0),
        Some(vec![under, Vec3::new(50.0, 0.0, 5.0)])
    );
    // On the roof itself it is the node under the point.
    assert_eq!(
        graph
            .candidates(Vec3::new(5.0, 20.0, 5.0), 8.0, 2.0)
            .as_slice(),
        &[0]
    );
}

/// A 2 x 2 block of 10 m nodes: 0 (0..10, 0..10), 1 (10..20, 0..10), 2 (0..10, 10..20),
/// 3 (10..20, 10..20), each linked to its neighbours along the edges.
fn square_mesh() -> NavGraph {
    let l = |t, d, x, z| link(t, d, Vec3::new(x, 0.0, z));
    NavGraph::new(NavMesh {
        nodes: vec![
            node(
                0,
                0,
                10,
                vec![
                    l(1, NavDirection::PlusX, 10.0, 5.0),
                    l(2, NavDirection::PlusZ, 5.0, 10.0),
                ],
            ),
            node(
                10,
                0,
                10,
                vec![
                    l(0, NavDirection::MinusX, 10.0, 5.0),
                    l(3, NavDirection::PlusZ, 15.0, 10.0),
                ],
            ),
            node(
                0,
                10,
                10,
                vec![
                    l(0, NavDirection::MinusZ, 5.0, 10.0),
                    l(3, NavDirection::PlusX, 10.0, 15.0),
                ],
            ),
            node(
                10,
                10,
                10,
                vec![
                    l(1, NavDirection::MinusZ, 15.0, 10.0),
                    l(2, NavDirection::MinusX, 10.0, 15.0),
                ],
            ),
        ],
    })
}

#[test]
fn a_crossing_of_a_route_is_named_by_its_waypoint_and_can_be_closed() {
    let graph = square_mesh();
    let (from, to) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(15.0, 0.0, 15.0));
    let open = graph
        .find_waypoints(from, to, 8.0, 2.0)
        .expect("a route over the square");
    assert_eq!(open.len(), 4, "start, two crossings, end: {open:?}");
    // The tie between the two ways round goes to the lower node index: through node 1.
    let first = graph.crossing_at(open[1]).expect("a crossing");
    assert_eq!(first, (0, 1), "{open:?}");
    let second = graph.crossing_at(open[2]).expect("a crossing");
    assert_eq!(second, (1, 3), "{open:?}");
    // The ends are not crossings.
    assert_eq!(graph.crossing_at(open[0]), None);
    // With the first crossing closed (in either order) the route goes the other way round.
    for closed in [(0, 1), (1, 0)] {
        let round = graph
            .find_waypoints_avoiding(from, to, 8.0, 2.0, &[closed])
            .expect("the other way round");
        assert_eq!(graph.crossing_at(round[1]), Some((0, 2)), "{round:?}");
        assert_eq!(graph.crossing_at(round[2]), Some((2, 3)), "{round:?}");
    }
    // With both ways closed there is none.
    assert_eq!(
        graph.find_waypoints_avoiding(from, to, 8.0, 2.0, &[(0, 1), (2, 3)]),
        None
    );
    // Nothing to avoid is the plain search.
    assert_eq!(
        graph.find_waypoints_avoiding(from, to, 8.0, 2.0, &[]),
        Some(open)
    );
}
