//! Tests of the brain's navigation mover (roadmap T09-045) on hand-built nav meshes.

use ss2_core::math::Vec3;
use ss2_world::nav::{NavDirection, NavGraph, NavLink, NavMesh, NavNode};

use super::*;

/// A flat mesh of the rectangles `(x, z, width, depth)`, with a link both ways across every shared
/// side (centre of the overlap, as the original's data has them).
pub(crate) fn mesh_of(rects: &[(i32, i32, u16, u16)]) -> NavMesh {
    let mut nodes: Vec<NavNode> = rects
        .iter()
        .map(|&(x, z, width, depth)| NavNode {
            x,
            z,
            width,
            depth,
            plane: [0.0; 3],
            links: Vec::new(),
        })
        .collect();
    for (a, &(ax, az, aw, ad)) in rects.iter().enumerate() {
        for (b, &(bx, bz, bw, bd)) in rects.iter().enumerate() {
            if a == b {
                continue;
            }
            let (aw, ad, bw, bd) = (i32::from(aw), i32::from(ad), i32::from(bw), i32::from(bd));
            let overlap = |a0: i32, a1: i32, b0: i32, b1: i32| {
                let (lo, hi) = (a0.max(b0), a1.min(b1));
                (hi > lo).then(|| (lo + hi) as f32 / 2.0)
            };
            let link = |direction, point: Vec3| NavLink {
                target: b as u32,
                direction,
                height: 0.0,
                point,
            };
            if ax + aw == bx {
                if let Some(z) = overlap(az, az + ad, bz, bz + bd) {
                    nodes[a]
                        .links
                        .push(link(NavDirection::PlusX, Vec3::new(bx as f32, 0.0, z)));
                }
            } else if bx + bw == ax {
                if let Some(z) = overlap(az, az + ad, bz, bz + bd) {
                    nodes[a]
                        .links
                        .push(link(NavDirection::MinusX, Vec3::new(ax as f32, 0.0, z)));
                }
            } else if az + ad == bz {
                if let Some(x) = overlap(ax, ax + aw, bx, bx + bw) {
                    nodes[a]
                        .links
                        .push(link(NavDirection::PlusZ, Vec3::new(x, 0.0, bz as f32)));
                }
            } else if bz + bd == az
                && let Some(x) = overlap(ax, ax + aw, bx, bx + bw)
            {
                nodes[a]
                    .links
                    .push(link(NavDirection::MinusZ, Vec3::new(x, 0.0, az as f32)));
            }
        }
    }
    NavMesh { nodes }
}

/// A 60 x 60 floor with a 20 x 20 hole in the middle (a pillar, a pit): four rectangles around it.
pub(crate) fn ring() -> NavGraph {
    NavGraph::new(mesh_of(&[
        (0, 0, 60, 20),   // 0: south
        (0, 20, 20, 20),  // 1: west
        (40, 20, 20, 20), // 2: east
        (0, 40, 60, 20),  // 3: north
    ]))
}

fn input<'a>(graph: &'a NavGraph, position: Vec3, destination: Vec3, now: f32) -> NavInput<'a> {
    NavInput {
        graph,
        position,
        destination,
        last_seen: destination,
        now,
        limits: StepLimits::default(),
        eligible: true,
        plan_granted: true,
        key: 7,
        held_for: 0.0,
    }
}

/// One tick of a puppet walking at 8 m/s the way the engine's step does: straight at the goal the
/// mover gives, landing on it when a step away.
fn walk_one(position: Vec3, destination: Vec3, command: NavCommand, dt: f32) -> Vec3 {
    let goal = match command {
        NavCommand::Goto(goal) => goal,
        // The band's own mover: straight at the foe.
        NavCommand::Mover => destination,
        NavCommand::Stand => return position,
    };
    let to = Vec3::new(goal.x - position.x, 0.0, goal.z - position.z);
    if to.length() <= 1e-4 {
        return position;
    }
    position + to * ((8.0 * dt).min(to.length()) / to.length())
}

/// Walk until `seconds` have passed; the end position, every distinct mode seen and how far
/// inside the hole of [`ring`] the puppet ever was.
fn walk(
    nav: &mut Navigator,
    graph: &NavGraph,
    mut position: Vec3,
    destination: Vec3,
    seconds: f32,
) -> (Vec3, Vec<NavMode>, f32) {
    let dt = 1.0 / 60.0;
    let mut modes = Vec::new();
    let mut deepest = 0.0_f32;
    let mut now = 0.0;
    while now < seconds {
        let out = nav.drive(&input(graph, position, destination, now));
        if modes.last() != Some(&out.mode) {
            modes.push(out.mode);
        }
        position = walk_one(position, destination, out.command, dt);
        let inside = (position.x - 20.0)
            .min(40.0 - position.x)
            .min((position.z - 20.0).min(40.0 - position.z));
        deepest = deepest.max(inside);
        now += dt;
    }
    (position, modes, deepest)
}

#[test]
fn a_free_line_leaves_the_band_s_own_mover_alone() {
    let graph = ring();
    let mut nav = Navigator::default();
    let out = nav.drive(&input(
        &graph,
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(50.0, 0.0, 10.0),
        0.0,
    ));
    assert_eq!(out.command, NavCommand::Mover);
    assert_eq!(out.mode, NavMode::Off);
    assert!(!nav.is_navigating());
}

#[test]
fn a_blocked_line_installs_the_navigation_mover_which_plans_and_walks_round_the_hole() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    // Across the hole: the line leaves the mesh.
    assert!(!graph.can_move(from, foe, 8.0, 2.0));
    let mut nav = Navigator::default();
    let first = nav.drive(&input(&graph, from, foe, 0.0));
    assert_eq!(first.mode, NavMode::Navigating, "installed at once");
    assert_eq!(first.command, NavCommand::Stand, "but no goal in that call");
    assert!(first.wants_plan, "and it asks for its path");

    let mut nav = Navigator::default();
    let (end, modes, deepest) = walk(&mut nav, &graph, from, foe, 20.0);
    let horizontal = Vec3::new(end.x - foe.x, 0.0, end.z - foe.z).length();
    assert!(horizontal < 0.5, "arrived: {end:?}");
    // Navigating, then released to the band's mover for the last stretch.
    assert_eq!(modes[0], NavMode::Navigating);
    assert!(modes.contains(&NavMode::Released), "{modes:?}");
    assert_eq!(nav.failures(), 0);
    assert_eq!(nav.plans(), 1, "one plan was enough");
    assert!(deepest < 0.3, "walked {deepest} m into the hole");
}

#[test]
fn the_look_ahead_takes_the_farthest_of_six_and_runs_twice_when_the_path_is_made() {
    // A row of six rooms, then a corridor turning north: 11 waypoints.
    let mut rects: Vec<(i32, i32, u16, u16)> = (0..6).map(|i| (i * 10, 0, 10, 10)).collect();
    rects.extend((0..4).map(|i| (50, 10 + i * 10, 10, 10)));
    let graph = NavGraph::new(mesh_of(&rects));
    let (from, foe) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(55.0, 0.0, 45.0));
    assert!(!graph.can_move(from, foe, 8.0, 2.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let out = nav.drive(&input(&graph, from, foe, 0.02));
    let (waypoints, index) = nav.path().expect("a path was made");
    assert_eq!(waypoints.len(), 11);
    // First pass: waypoints 0 to 5 accepted (index 5); second pass from 5: 6 is accepted (the
    // corner), 7 is not. The third pass of the same call (the mover's own step 3) finds the same.
    assert_eq!(index, 6);
    assert_eq!(out.command, NavCommand::Goto(waypoints[6]));
}

#[test]
fn a_path_that_reaches_the_last_waypoint_ends_the_mover() {
    // Three rooms in an L: from the first the line to the foe in the third is blocked, but once on
    // the way the foe is seen.
    let graph = NavGraph::new(mesh_of(&[
        (0, 0, 20, 20),
        (0, 20, 20, 20),
        (20, 20, 20, 20),
    ]));
    let (from, foe) = (Vec3::new(15.0, 0.0, 5.0), Vec3::new(35.0, 0.0, 25.0));
    assert!(!graph.can_move(from, foe, 8.0, 2.0));
    let mut nav = Navigator::default();
    let (end, modes, _) = walk(&mut nav, &graph, from, foe, 10.0);
    assert!(modes.contains(&NavMode::Released), "{modes:?}");
    assert!(!nav.is_navigating());
    assert!((end - foe).length() < 0.5, "{end:?}");
}

/// Two islands: the foe is on the one the puppet cannot reach.
fn islands() -> (NavGraph, Vec3, Vec3) {
    (
        NavGraph::new(mesh_of(&[(0, 0, 20, 20), (100, 0, 20, 20)])),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(110.0, 0.0, 10.0),
    )
}

#[test]
fn no_route_is_a_failure_that_stands_for_one_to_three_seconds_and_tries_again() {
    let (graph, from, foe) = islands();
    let mut nav = Navigator::default();
    let mut now = 0.0;
    let dt = 1.0 / 60.0;
    let mut failed_at = Vec::new();
    let mut retried_at = Vec::new();
    let mut last = NavMode::Off;
    while now < 12.0 {
        let out = nav.drive(&input(&graph, from, foe, now));
        // It never moves: standing is the failure's "don't move" mover.
        assert!(
            !matches!(out.command, NavCommand::Goto(_) | NavCommand::Mover),
            "moved at {now}"
        );
        if out.mode == NavMode::Failed && last != NavMode::Failed {
            failed_at.push(now);
        }
        if out.mode == NavMode::Navigating && last == NavMode::Failed {
            retried_at.push(now);
        }
        last = out.mode;
        now += dt;
    }
    assert!(failed_at.len() >= 3, "{failed_at:?}");
    assert!(retried_at.len() >= 2, "{retried_at:?}");
    let waits: Vec<f32> = failed_at
        .iter()
        .zip(&retried_at)
        .map(|(fail, retry)| retry - fail)
        .collect();
    for waited in &waits {
        assert!(
            (RETRY_MIN - 0.03..RETRY_MIN + RETRY_SPAN + 0.03).contains(waited),
            "stood {waited} s"
        );
    }
    // The random time differs between failures.
    assert!(
        waits.windows(2).any(|w| (w[0] - w[1]).abs() > 0.05),
        "{waits:?}"
    );
    // Every attempt planned once and failed.
    assert_eq!(nav.plans(), nav.failures());
}

#[test]
fn the_failure_s_time_is_the_same_for_the_same_puppet_and_differs_between_puppets() {
    let (graph, from, foe) = islands();
    let retry_of = |key: u64| {
        let mut nav = Navigator::default();
        let mut now = 0.0;
        loop {
            let mut i = input(&graph, from, foe, now);
            i.key = key;
            if nav.drive(&i).mode == NavMode::Failed {
                break;
            }
            now += 1.0 / 60.0;
        }
        let failed = now;
        loop {
            let mut i = input(&graph, from, foe, now);
            i.key = key;
            if nav.drive(&i).mode == NavMode::Navigating {
                return now - failed;
            }
            now += 1.0 / 60.0;
        }
    };
    assert_eq!(retry_of(1), retry_of(1));
    assert_ne!(retry_of(1), retry_of(2));
}

#[test]
fn a_step_beyond_the_puppets_limit_fails_the_plan_and_a_taller_puppet_needs_no_plan() {
    let mut mesh = mesh_of(&[(0, 0, 10, 10), (10, 0, 10, 10)]);
    // The second room is a 3 m ledge.
    mesh.nodes[1].plane = [3.0, 0.0, 0.0];
    mesh.nodes[1].links[0].height = 3.0;
    mesh.nodes[1].links[0].point.y = 3.0;
    let graph = NavGraph::new(mesh);
    let (from, foe) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(15.0, 3.0, 5.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let out = nav.drive(&input(&graph, from, foe, 0.02));
    assert_eq!(out.mode, NavMode::Failed, "a step up of 2 cannot climb 3");
    // A puppet that climbs 4 finds the line free: no navigation at all.
    let mut tall = input(&graph, from, foe, 0.0);
    tall.limits = StepLimits { up: 4.0, down: 8.0 };
    assert_eq!(Navigator::default().drive(&tall).mode, NavMode::Off);
}

#[test]
fn a_puppet_that_is_not_eligible_never_navigates() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let mut i = input(&graph, from, foe, 0.0);
    i.eligible = false;
    let out = nav.drive(&i);
    assert_eq!((out.command, out.mode), (NavCommand::Mover, NavMode::Off));
}

#[test]
fn waiting_for_a_grant_stands_and_asks_again_until_it_is_given() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    for tick in 1..5 {
        let mut i = input(&graph, from, foe, tick as f32 / 60.0);
        i.plan_granted = false;
        let out = nav.drive(&i);
        assert_eq!(out.command, NavCommand::Stand);
        assert!(out.wants_plan);
        assert_eq!(nav.plans(), 0);
    }
    let out = nav.drive(&input(&graph, from, foe, 0.1));
    assert!(matches!(out.command, NavCommand::Goto(_)));
    assert_eq!(nav.plans(), 1);
}

#[test]
fn the_replan_trigger_follows_the_specs_own_test_vectors() {
    // `behavior-navigation-mover.md` section 2.1 step 5: the puppet 50 m from the foe, the path
    // made at t = 0. 0.02 x 50 = 1: a foe that moved 0.5 m does not re-plan, 2 m does, and not
    // before the path is a second old.
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let replanned = |moved: f32, age: f32| {
        let mut nav = Navigator::default();
        let _ = nav.drive(&input(&graph, from, foe, 0.0));
        let _ = nav.drive(&input(&graph, from, foe, 0.02));
        assert_eq!(nav.plans(), 1);
        let later = Vec3::new(30.0 + moved, 0.0, 55.0);
        let out = nav.drive(&input(&graph, from, later, age));
        // The old goal keeps being walked while the path is replaced.
        (nav.path().is_none(), out)
    };
    let (dropped, _) = replanned(0.5, 1.5);
    assert!(!dropped, "0.02 x 50 = 1.0 is more than 0.5");
    let (dropped, out) = replanned(2.0, 1.5);
    assert!(dropped, "2.0 is at least 1.0, and the path is 1.5 s old");
    assert!(matches!(out.command, NavCommand::Goto(_)));
    let (dropped, _) = replanned(2.0, 0.9);
    assert!(!dropped, "a path under a second old is kept");
}

#[test]
fn the_same_inputs_give_the_same_walk() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let once = walk(&mut Navigator::default(), &graph, from, foe, 8.0);
    let twice = walk(&mut Navigator::default(), &graph, from, foe, 8.0);
    assert_eq!(once.0, twice.0);
    assert_eq!(once.1, twice.1);
}

#[test]
fn the_settings_read_the_record_and_pick_the_instance_step_before_the_file_s() {
    use ss2_sim::record::{Record, RecordValue};
    let record = Record::new(1, "SLeggedCharacterEntity")
        .member(
            "SPuppetEntity",
            "en_bDisableNavigation",
            RecordValue::Int(1),
        )
        .member(
            "SPuppetEntity",
            "en_fInstanceStepUp",
            RecordValue::Float(6.0),
        );
    let settings = NavSettings::from_record(&record);
    assert!(settings.disabled);
    let motion = crate::motion::tests::walker();
    let limits = settings.limits(Some(&motion));
    assert_eq!(limits.up, 6.0, "the instance's own step up");
    assert_eq!(
        limits.down, motion.step_down,
        "no instance drop: the file's"
    );
    assert_eq!(NavSettings::default().limits(None), StepLimits::default());
}

#[test]
fn a_path_that_keeps_being_dropped_fails_instead_of_planning_again_and_again() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let mut modes = Vec::new();
    for tick in 0..6 {
        // Whatever dropped the path (a goal reached whose next waypoint is refused) did it again.
        nav.phase = Phase::Navigating {
            path: None,
            held_goal: None,
        };
        let out = nav.drive(&input(&graph, from, foe, tick as f32 * 0.1));
        modes.push(out.mode);
        if out.mode == NavMode::Failed {
            break;
        }
    }
    assert_eq!(
        modes,
        [
            NavMode::Navigating,
            NavMode::Navigating,
            NavMode::Navigating,
            NavMode::Failed
        ],
        "the {} plans of one second are the last it makes",
        PLAN_STORM_LIMIT
    );
    assert!(nav.is_failed());
}

#[test]
fn a_puppet_held_by_the_level_closes_the_crossing_nearest_it_and_plans_round_it() {
    // The ring of [`ring`]: from the south node to the north one there are two ways, by the west
    // node and by the east node.
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let _ = nav.drive(&input(&graph, from, foe, 0.02));
    let (waypoints, _) = nav.path().expect("a path");
    let first_way = waypoints.to_vec();
    let side = |w: &[Vec3]| w.iter().skip(1).map(|p| p.x < 30.0).next();
    // Walking the path, not held: nothing is closed.
    let _ = nav.drive(&input(&graph, from, foe, 0.04));
    assert_eq!(nav.closed_crossings(), 0);
    // Held for half a second: the crossing nearest the puppet is closed and a new path is asked
    // for; granted, it goes the other way round.
    let out = nav.drive(&NavInput {
        held_for: HOLD_SECONDS,
        plan_granted: false,
        ..input(&graph, from, foe, 0.06)
    });
    assert_eq!(nav.closed_crossings(), 1);
    assert!(out.wants_plan, "the path was dropped: {out:?}");
    let out = nav.drive(&input(&graph, from, foe, 0.08));
    assert!(!out.wants_plan);
    let (waypoints, _) = nav.path().expect("a path round it");
    assert_ne!(
        side(&first_way),
        side(waypoints),
        "{first_way:?} against {waypoints:?}"
    );
    // A closed crossing is forgotten after AVOID_SECONDS.
    let _ = nav.drive(&input(&graph, from, foe, AVOID_SECONDS + 1.0));
    assert!(nav.avoid.is_empty());
}

#[test]
fn a_puppet_whose_every_route_crosses_a_closed_crossing_fails_like_one_without_a_route() {
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let _ = nav.drive(&input(&graph, from, foe, 0.02));
    // Held on the first way, then held on the other one.
    for now in [0.04, 0.08] {
        let _ = nav.drive(&NavInput {
            held_for: 1.0,
            plan_granted: false,
            ..input(&graph, from, foe, now)
        });
        let _ = nav.drive(&input(&graph, from, foe, now + 0.02));
    }
    assert_eq!(nav.closed_crossings(), 2);
    assert!(nav.is_failed(), "no way round is left");
    assert_eq!(nav.last_failure(), Some(FailureCause::NoRoute));
}

#[test]
fn a_chaser_the_mesh_lets_walk_on_but_the_level_holds_asks_for_navigation_round_the_crossing() {
    // Two ways from the west room to the east one (a 2 x 2 block); the line is free on the mesh.
    let graph = NavGraph::new(mesh_of(&[
        (0, 0, 10, 10),
        (10, 0, 10, 10),
        (0, 10, 10, 10),
        (10, 10, 10, 10),
    ]));
    let (from, foe) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(15.0, 0.0, 5.5));
    assert!(graph.can_move(from, foe, 8.0, 2.0));
    let mut nav = Navigator::default();
    assert_eq!(nav.drive(&input(&graph, from, foe, 0.0)).mode, NavMode::Off);
    // Held at the fence between the two rooms for half a second.
    let held = NavInput {
        held_for: HOLD_SECONDS,
        ..input(&graph, Vec3::new(9.5, 0.0, 5.0), foe, 0.1)
    };
    let out = nav.drive(&held);
    assert_eq!(out.mode, NavMode::Navigating);
    assert!(out.wants_plan);
    assert_eq!(nav.closed_crossings(), 1);
    // The path goes by the other pair of rooms, not through the closed crossing.
    let out = nav.drive(&input(&graph, Vec3::new(9.5, 0.0, 5.0), foe, 0.12));
    let (waypoints, _) = nav.path().unwrap_or_else(|| {
        panic!(
            "a path round the closed crossing: {out:?} {:?}",
            nav.last_failure()
        )
    });
    assert!(
        waypoints.iter().any(|p| p.z > 10.0 - 0.5),
        "it goes round by the north rooms: {waypoints:?}"
    );
}
