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
        fall: 0.0,
        key: 7,
        period: None,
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

/// T09-509: a puppet whose path was lost walks the next one from link centre to link centre (the
/// look-ahead takes the next waypoint only), then goes back to the original's six.
#[test]
fn a_puppet_that_lost_its_path_takes_the_next_one_waypoint_by_waypoint() {
    // The row of six rooms and the corridor of the test above, and a room of its own far away.
    let mut rects: Vec<(i32, i32, u16, u16)> = (0..6).map(|i| (i * 10, 0, 10, 10)).collect();
    rects.extend((0..4).map(|i| (50, 10 + i * 10, 10, 10)));
    rects.push((100, 0, 10, 10));
    let graph = NavGraph::new(mesh_of(&rects));
    let (from, foe) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(55.0, 0.0, 45.0));
    let apart = Vec3::new(105.0, 0.0, 5.0);
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let _ = nav.drive(&input(&graph, from, foe, 0.02));
    assert_eq!(
        nav.path().expect("a path").1,
        6,
        "the six of the look-ahead"
    );
    // The puppet is put where none of the path is in reach: between two move periods it goes on
    // to its goal, and the brain's next call loses the path.
    let out = nav.drive(&input(&graph, apart, foe, 0.04));
    assert!(matches!(out.command, NavCommand::Goto(_)), "{out:?}");
    let out = nav.drive(&input(&graph, apart, foe, 2.5));
    assert_eq!(out.mode, NavMode::Failed);
    assert_eq!(nav.last_failure(), Some(FailureCause::LostThePath));
    // Back on the route, after the stand: the new path is walked one waypoint at a time.
    let mut now = 6.0;
    let _ = nav.drive(&input(&graph, from, foe, now));
    now += 0.02;
    let _ = nav.drive(&input(&graph, from, foe, now));
    let (waypoints, index) = nav.path().expect("a new path");
    assert!(index <= 1, "careful: index {index} of {}", waypoints.len());
    // Walked to the end (`walk` starts the clock anew), it gets there and the look-ahead has its
    // six again.
    nav.next_move = 0.0;
    let (end, modes, _) = walk(&mut nav, &graph, from, foe, 20.0);
    assert!(modes.contains(&NavMode::Released), "{modes:?}");
    assert!((end - foe).length() < 0.5, "{end:?}");
    assert_eq!(nav.careful, 0);
}

#[test]
fn the_move_period_grows_with_the_distance_to_the_foe() {
    for (metres, seconds) in [
        (0.0, 0.1),
        (10.0, 0.175),
        (20.0, 0.25),
        (60.0, 1.125),
        (100.0, 2.0),
        (500.0, 2.0),
        (f32::NAN, 0.1),
    ] {
        let got = move_period(metres);
        assert!((got - seconds).abs() < 1e-5, "{metres} m: {got} s");
    }
}

/// A behaviour's own periods replace the global ones.
#[test]
fn a_behaviour_s_own_move_period_replaces_the_global_one() {
    let graph = ring();
    let own = ss2_format_cb::Graph::Constant(0.5);
    let (from, to) = (Vec3::new(10.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 10.5));
    let mut nav = Navigator::default();
    let asks = |nav: &mut Navigator, now: f32| {
        nav.due(&NavInput {
            period: Some(&own),
            ..input(&graph, from, to, now)
        })
    };
    assert!(asks(&mut nav, 1.0));
    assert!(!asks(&mut nav, 1.4));
    assert!(asks(&mut nav, 1.5));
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
fn a_puppet_that_stands_held_keeps_its_path_and_plans_no_new_one() {
    // T09-141: the original's navigation mover knows nothing of a wall that holds its puppet (it
    // plans again only when the destination moves): the steering's feelers and de-blocking are
    // what act. A puppet that stays where it is for seconds keeps its path, its goal and its
    // single plan.
    let graph = ring();
    let (from, foe) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 55.0));
    let mut nav = Navigator::default();
    let _ = nav.drive(&input(&graph, from, foe, 0.0));
    let _ = nav.drive(&input(&graph, from, foe, 0.02));
    let (waypoints, index) = nav.path().map(|(w, i)| (w.to_vec(), i)).expect("a path");
    for k in 2..300 {
        let out = nav.drive(&input(&graph, from, foe, k as f32 * 0.02));
        assert!(!out.wants_plan, "tick {k}: {out:?}");
    }
    assert_eq!(nav.plans(), 1);
    assert_eq!(
        nav.path().map(|(w, i)| (w.to_vec(), i)),
        Some((waypoints, index))
    );
}

/// A roof 6 m over a street, with a 4 m gap between them and no link (T09-304): the foe is on the
/// street, the puppet on the roof.
fn roof_and_street() -> (NavGraph, Vec3, Vec3) {
    let mut mesh = mesh_of(&[(0, 0, 20, 20), (24, 0, 40, 20)]);
    mesh.nodes[0].plane[0] = 6.0;
    (
        NavGraph::new(mesh),
        Vec3::new(10.0, 6.0, 10.0),
        Vec3::new(50.0, 0.0, 10.0),
    )
}

/// Run the navigator at 60 Hz with `fall`, the puppet walking as in [`walk_one`] and falling to
/// the mesh's floor when it is off the roof; the end position and the modes seen.
fn drive_with_fall(fall: f32, seconds: f32) -> (Vec3, Vec<NavMode>) {
    let (graph, mut position, foe) = roof_and_street();
    let mut nav = Navigator::default();
    let mut modes = Vec::new();
    let dt = 1.0 / 60.0;
    let mut now = 0.0;
    while now < seconds {
        let out = nav.drive(&NavInput {
            fall,
            ..input(&graph, position, foe, now)
        });
        if modes.last() != Some(&out.mode) {
            modes.push(out.mode);
        }
        position = walk_one(position, foe, out.command, dt);
        if position.x >= 24.0 {
            position.y = 0.0;
        }
        now += dt;
    }
    (position, modes)
}

/// T09-304, the departure: a puppet that may fall, on a roof with no route to its foe, walks off
/// the edge instead of standing, and goes on to the foe.
#[test]
fn a_puppet_that_may_fall_comes_down_from_an_island_and_goes_on_to_its_foe() {
    let (end, modes) = drive_with_fall(8.0, 12.0);
    assert!(modes.contains(&NavMode::Failed), "{modes:?}");
    assert!(end.x > 40.0, "still on the roof at {end:?}");
}

/// The drop is checked against the allowed fall: 6 m of drop with a fall of 4 m keeps the
/// original's stand (and the first move of the failure is a stand, not a walk).
#[test]
fn a_puppet_whose_fall_is_too_short_or_zero_keeps_standing_on_its_island() {
    for fall in [0.0, 4.0] {
        let (end, modes) = drive_with_fall(fall, 12.0);
        assert!(modes.contains(&NavMode::Failed), "{modes:?}");
        assert!(
            (end.x - 10.0).abs() < 1e-3,
            "fall {fall}: walked to {end:?}"
        );
    }
}

/// A failure that is not "no route" never drops (the look-ahead lost a path that exists), and a
/// part of the mesh bigger than [`ISLAND_MAX_NODES`] is the level, not an island.
#[test]
fn only_a_small_island_with_no_route_looks_for_a_drop() {
    let (graph, position, foe) = roof_and_street();
    let i = NavInput {
        fall: 8.0,
        ..input(&graph, position, foe, 0.0)
    };
    assert!(find_drop(&i).is_some());
    // Enough roofs in a row to be more than an island.
    let rects: Vec<(i32, i32, u16, u16)> = (0..=ISLAND_MAX_NODES as i32)
        .map(|n| (n * 20, 0, 20, 20))
        .chain(std::iter::once((
            ISLAND_MAX_NODES as i32 * 20 + 24,
            0,
            40,
            20,
        )))
        .collect();
    let big = NavGraph::new(mesh_of(&rects));
    let i = NavInput {
        fall: 8.0,
        ..input(
            &big,
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::new(5400.0, 0.0, 10.0),
            0.0,
        )
    };
    assert!(find_drop(&i).is_none());
}

/// A ramp under a slab (T09-673): `0` the foot of the ramp (floor 0), `1` and `2` the slab one
/// storey up (floor 1.9, linked to `0` across a flat edge: a rise inside the 2 m step-up with
/// nothing to climb), `5` the ramp's own floor under the slab, and the ramp's real way up, `3`
/// (floor 0.95) and `4` (floor 1.9) beside it.
fn ramp_under_a_slab() -> NavGraph {
    let rects = [
        (0, 0, 10, 10),   // 0: the foot of the ramp
        (10, 0, 10, 10),  // 1: the slab over the ramp
        (20, 0, 10, 10),  // 2: the slab, where the foe stands
        (0, 10, 10, 10),  // 3: the ramp, half way
        (10, 10, 10, 10), // 4: the ramp's top, level with the slab
        (10, 0, 10, 10),  // 5: the ramp's floor under the slab
    ];
    let floors = [0.0_f32, 1.9, 1.9, 0.95, 1.9, 0.0];
    let mut mesh = mesh_of(&rects);
    for (node, floor) in mesh.nodes.iter_mut().zip(floors) {
        node.plane = [floor, 0.0, 0.0];
        for link in &mut node.links {
            link.height = floor;
            link.point.y = floor;
        }
    }
    NavGraph::new(mesh)
}

/// A navigator that walks the route the mesh gives from `start` to `foe`, on its first crossing.
fn on_the_way(graph: &NavGraph, start: Vec3, foe: Vec3) -> (Navigator, Vec3) {
    let waypoints = graph.find_waypoints(start, foe, 8.0, 2.0).expect("a route");
    let goal = waypoints[1];
    let nav = Navigator {
        phase: Phase::Navigating {
            path: Some(Path {
                goal,
                waypoints,
                index: 1,
                destination: foe,
                made_at: 0.0,
            }),
            held_goal: None,
        },
        ..Navigator::default()
    };
    (nav, goal)
}

/// The nodes the route from `from` to `foe` crosses between, for the crossings `nav` remembers.
fn crossings_of(graph: &NavGraph, nav: &Navigator, from: Vec3, foe: Vec3) -> Vec<(u32, u32)> {
    let i = input(graph, from, foe, 0.0);
    let path = cache_path(&i, &avoid_pairs(&nav.false_links)).expect("a route");
    path.waypoints
        .iter()
        .skip(1)
        .filter_map(|&w| graph.crossing_floor(w).map(|(a, b, _)| (a, b)))
        .collect()
}

#[test]
fn a_crossing_that_leaves_the_puppet_under_the_floor_it_enters_is_not_taken_again() {
    let graph = ramp_under_a_slab();
    let foe = Vec3::new(25.0, 1.9, 5.0);
    let start = Vec3::new(5.0, 0.0, 5.0);
    let (mut nav, goal) = on_the_way(&graph, start, foe);
    // The mesh's shortest route is the flat link between the ramp's foot and the slab.
    assert_eq!(crossings_of(&graph, &nav, start, foe)[0], (0, 1));
    assert_eq!(graph.crossing_floor(goal), Some((0, 1, 1.9)));

    // The puppet reaches that crossing's waypoint, still on the ramp's floor.
    let under = Vec3::new(goal.x, 0.0, goal.z);
    let _ = nav.drive(&input(&graph, under, foe, 0.04));
    assert_eq!(nav.false_links.len(), 1);
    assert_eq!((nav.false_links[0].0, nav.false_links[0].1), (0, 1));
    assert!(nav.path().is_none(), "the path is dropped");

    // The next plan starts on the ramp's floor under the slab, not on the slab, and does not take
    // the crossing again.
    let crossings = crossings_of(&graph, &nav, under, foe);
    assert!(!crossings.contains(&(0, 1)), "{crossings:?}");
    assert_eq!(crossings[0].0, 5, "{crossings:?}");
}

#[test]
fn a_crossing_the_puppet_climbs_is_not_remembered_and_a_remembered_one_is_forgotten() {
    let graph = ramp_under_a_slab();
    let foe = Vec3::new(25.0, 1.9, 5.0);
    // Standing on the ramp's half-way floor and reaching the crossing to its top: 0.95 m to climb
    // is a ramp, not a slab over the head.
    let start = Vec3::new(5.0, 0.95, 15.0);
    let (mut nav, goal) = on_the_way(&graph, start, foe);
    assert_eq!(graph.crossing_floor(goal), Some((3, 4, 1.9)));
    let _ = nav.drive(&input(&graph, Vec3::new(goal.x, 0.95, goal.z), foe, 0.04));
    assert!(nav.false_links.is_empty());

    // A remembered crossing goes after its time.
    nav.false_links.push((0, 1, 5.0));
    let _ = nav.drive(&input(&graph, start, foe, 4.0));
    assert_eq!(nav.false_links.len(), 1);
    let _ = nav.drive(&input(&graph, start, foe, 6.0));
    assert!(nav.false_links.is_empty());
}
