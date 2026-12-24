//! Tests of the tactic movers (roadmap T09-046) against `behavior-marker-movers.md` and
//! `behavior-mover-steering.md`.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_sim::EntityId;
use ss2_sim::record::{Record, RecordValue};

use super::*;
use crate::markers::tests::{chain, e};
use crate::markers::{Markers, PathMarker};

fn clear(_: Vec3, _: Vec3) -> bool {
    true
}

struct World {
    markers: Markers,
    puppet: PuppetMarkers,
    rng: MoverRng,
    now: f32,
    position: Vec3,
    destination: Option<Vec3>,
}

impl World {
    fn new(markers: Markers, first: Option<EntityId>) -> Self {
        Self {
            markers,
            puppet: PuppetMarkers {
                current: first,
                last_reached: None,
            },
            rng: MoverRng::new(7),
            now: 0.0,
            position: Vec3::ZERO,
            destination: None,
        }
    }

    fn env<'a>(&'a self, line: &'a dyn Fn(Vec3, Vec3) -> bool) -> MoverEnv<'a> {
        MoverEnv {
            markers: &self.markers,
            now: self.now,
            position: self.position,
            destination: self.destination,
            has_foe: self.destination.is_some(),
            horizontal_distance: self
                .destination
                .map(|d| Vec3::new(d.x - self.position.x, 0.0, d.z - self.position.z).length()),
            speed: 10.0,
            period: 0.1,
            puppet_rnd: 0.5,
            line_clear: line,
        }
    }

    /// One tick of the way a puppet drives a mover: its report that it stands on the goal point,
    /// then `MoveCharacter`; the puppet then walks onto the goal it was given at once.
    fn tick(&mut self, run: &mut TacticRun) -> (MoverOut, Vec<&'static str>) {
        let mut events = Vec::new();
        let line: &dyn Fn(Vec3, Vec3) -> bool = &clear;
        if run.take_arrival(self.position, false, (0.0, 0.0)) {
            let env = self.env(line);
            let mut puppet = self.puppet;
            let mut rng = self.rng;
            let out = run.on_goal_point_reached(&env, &mut puppet, &mut rng);
            events.extend(out.events);
            self.puppet = puppet;
            self.rng = rng;
        }
        let env = self.env(line);
        let mut puppet = self.puppet;
        let mut rng = self.rng;
        let out = run.step(&env, &mut puppet, &mut rng);
        events.extend(out.events.iter().copied());
        self.puppet = puppet;
        self.rng = rng;
        if let Order::Goto { point, .. } = run.order() {
            self.position = point;
        }
        self.now += 0.1;
        (out, events)
    }
}

fn def(auto_off_time: f32, auto_off_distance: f32, stop_when_has_foe: bool) -> TacticDef {
    TacticDef {
        mover: None,
        auto_off_time,
        auto_off_distance,
        stop_when_has_foe,
        next: None,
        marker: None,
    }
}

fn ordered(
    on_last: OnLastMarker,
    initial: InitialDirection,
    wait: (f32, f32),
    change_period: f32,
) -> MoverSpec {
    MoverSpec {
        kind: TacticMoverKind::Ordered(OrderedParams {
            initial,
            change_period,
            wait_min: wait.0,
            wait_max: wait.1,
            on_last,
        }),
        speed_multiplier: 1.0,
        look_at_foe: false,
    }
}

fn run_of(spec: MoverSpec, world: &World) -> TacticRun {
    TacticRun::new(&def(-1.0, -1.0, false), spec, world.now, world.position)
}

/// The marker the puppet's goal is on, by position (the chain puts marker `k` at `10 k`).
fn at(point: Vec3) -> u32 {
    (point.x / 10.0).round() as u32
}

// ---- the patrol mover -------------------------------------------------------------------------

#[test]
fn a_patrol_walks_the_markers_in_order_sends_its_events_and_ends_at_the_last() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StopUsingTactic,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    let mut visited = Vec::new();
    let mut events = Vec::new();
    let mut ended = false;
    for _ in 0..20 {
        let (out, sent) = world.tick(&mut run);
        events.extend(sent);
        if let Order::Goto {
            point,
            pass_through,
        } = run.order()
            && visited.last() != Some(&(at(point), pass_through))
        {
            visited.push((at(point), pass_through));
        }
        if out.result == MoverResult::ReplaceMe {
            ended = true;
            break;
        }
    }
    assert!(ended, "the last marker ends the tactic: {visited:?}");
    // No wait: every marker is a run-through point, the last one too.
    assert_eq!(visited, [(0, true), (1, true), (2, true)]);
    assert_eq!(
        events,
        [
            "TacticMarkerReached",
            "TacticMarkerReached",
            "LastTacticMarkerReached"
        ],
        "an event at every marker, the last one's is the last-marker event"
    );
    assert_eq!(world.puppet.last_reached, Some(e(3)));
}

/// T09-268: the original's movement step measures a walker's way to its goal without the height,
/// a flier's with it.
#[test]
fn a_flier_is_at_its_goal_only_at_the_goal_s_height() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    world.tick(&mut run);
    let Order::Goto { point, .. } = run.order() else {
        panic!("no goal: {:?}", run.order());
    };
    let below = point - Vec3::Y * 100.0;
    let still = (0.0, 0.0);
    assert!(!run.clone().take_arrival(below, true, still));
    assert!(run.clone().take_arrival(below, false, still));
    assert!(run.take_arrival(point, true, still));
}

/// T09-127: a goal the mover stops at counts as reached when something holds the puppet back
/// within its braking distance; one held back farther out, or a goal run through, does not.
#[test]
fn a_stop_goal_held_back_within_the_braking_distance_is_reached() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    // The markers are run through up to the last one, where this mover stops.
    let point = (0..100)
        .find_map(|_| {
            world.tick(&mut run);
            match run.order() {
                Order::Goto {
                    point,
                    pass_through: false,
                } => Some(point),
                _ => None,
            }
        })
        .expect("a goal to stop at");
    // 5 m/s braking by 2.5 m/s² takes 5 m.
    let held = |run: &mut TacticRun, short: f32| {
        let at = point - Vec3::X * short;
        assert!(!run.take_arrival(at, false, (5.0, 2.5)));
        run.take_arrival(at, false, (0.0, 2.5))
    };
    assert!(!held(&mut run.clone(), 9.0));
    assert!(held(&mut run, 3.0));
}

#[test]
fn staying_forever_stops_on_the_last_marker_and_never_ends() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    for _ in 0..30 {
        let (out, _) = world.tick(&mut run);
        assert_eq!(out.result, MoverResult::Ok);
    }
    assert_eq!(world.puppet.current, Some(e(3)));
    assert!(
        matches!(
            run.order(),
            Order::Goto {
                pass_through: false,
                ..
            }
        ),
        "the last goal is a goal point the puppet stops at"
    );
}

#[test]
fn a_wait_stops_the_puppet_and_the_patrol_goes_on_after_it() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (1.0, 1.0),
            -1.0,
        ),
        &world,
    );
    let mut at_marker_2 = 0;
    let mut stopped = false;
    for _ in 0..60 {
        world.tick(&mut run);
        if world.puppet.current == Some(e(2)) {
            at_marker_2 += 1;
            // While it waits the mover keeps issuing the goal point of the marker it stands on, a
            // goal point and not a run-through point (the wait is above 0).
            stopped |= matches!(
                run.order(),
                Order::Goto {
                    pass_through: false,
                    ..
                }
            );
        }
    }
    assert!(stopped, "the wait stops the puppet");
    assert!(
        (9..=12).contains(&at_marker_2),
        "about a second of 0.1 s ticks on marker 2: {at_marker_2}"
    );
    assert_eq!(world.puppet.current, Some(e(3)), "and then it goes on");
}

#[test]
fn going_back_turns_round_at_the_last_marker_and_walks_the_chain_the_other_way() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::GoBack,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    let mut order = Vec::new();
    for _ in 0..12 {
        world.tick(&mut run);
        if order.last() != world.puppet.current.as_ref() {
            order.push(world.puppet.current.unwrap());
        }
    }
    assert_eq!(&order[..5], [e(1), e(2), e(3), e(2), e(1)]);
}

#[test]
fn the_last_marker_depends_on_the_direction_walked() {
    // Backward from the last marker of a chain: the first marker is the last one in that direction.
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(3)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StopUsingTactic,
            InitialDirection::Backward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    let mut events = Vec::new();
    for _ in 0..20 {
        let (out, sent) = world.tick(&mut run);
        events.extend(sent);
        if out.result == MoverResult::ReplaceMe {
            break;
        }
    }
    assert_eq!(world.puppet.last_reached, Some(e(1)));
    assert_eq!(events.last(), Some(&"LastTacticMarkerReached"));
}

#[test]
fn dying_and_disappearing_at_the_last_marker_act_at_once_and_ignore_the_wait() {
    for (on_last, expected) in [
        (OnLastMarker::Die, PuppetCommand::Die),
        (OnLastMarker::Disappear, PuppetCommand::Disappear),
    ] {
        // On the last marker of a chain already: the first (and only) marker it reaches.
        let mut world = World::new(chain(&[1, 2]), Some(e(2)));
        let mut run = run_of(
            ordered(on_last, InitialDirection::Forward, (5.0, 5.0), -1.0),
            &world,
        );
        let mut command = None;
        for _ in 0..10 {
            let (out, _) = world.tick(&mut run);
            command = command.or(out.command);
        }
        assert_eq!(
            command,
            Some(expected),
            "within a second, though the wait drawn was 5 s"
        );
    }
}

#[test]
fn a_change_period_turns_the_puppet_round_that_often() {
    let mut world = World::new(chain(&[1, 2, 3, 4, 5, 6, 7, 8, 9]), Some(e(5)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (0.0, 0.0),
            0.35,
        ),
        &world,
    );
    let mut trace = Vec::new();
    for _ in 0..14 {
        world.tick(&mut run);
        trace.push(world.puppet.current.unwrap().index());
    }
    // A marker a tick forward until 0.35 s have passed; the turn at 0.4 s sends it back to the
    // marker it came from (`ChangeMovingDirection` goes to the neighbour of the marker it was
    // ordered to), where it stays until the next turn, 0.35 s later, sends it forward again.
    assert_eq!(&trace[..4], [5, 6, 7, 8]);
    assert!(
        trace[4..8].iter().all(|&m| m == 8),
        "turned round and held: {trace:?}"
    );
    assert!(trace[8..].contains(&9), "turned again: {trace:?}");
}

#[test]
fn a_patrol_without_a_marker_ends_at_once() {
    let mut world = World::new(chain(&[1, 2]), None);
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (0.0, 0.0),
            -1.0,
        ),
        &world,
    );
    let (out, _) = world.tick(&mut run);
    assert_eq!(out.result, MoverResult::ReplaceMe);
}

// ---- the random mover -------------------------------------------------------------------------

#[test]
fn the_random_mover_prefers_the_next_marker_twice_as_often_as_any_other() {
    // `n` = 4 markers on the path: the next marker has probability 2/4, the others 1/4, never the
    // marker it stands on (`behavior-marker-movers.md` section 3).
    let mut counts = [0_u32; 4];
    for key in 0..4_000_u64 {
        let mut world = World::new(chain(&[1, 2, 3, 4]), Some(e(1)));
        world.rng = MoverRng::new(key);
        let mut run = run_of(
            MoverSpec {
                kind: TacticMoverKind::Random(0.0, 0.0),
                speed_multiplier: 1.0,
                look_at_foe: false,
            },
            &world,
        );
        world.tick(&mut run); // the first goal: the current marker
        world.tick(&mut run); // arrival: no wait, so it picks the next marker at once
        counts[(world.puppet.current.unwrap().index() - 1) as usize] += 1;
    }
    assert_eq!(counts[0], 0, "never the marker it stands on: {counts:?}");
    let share = |i: usize| counts[i] as f32 / 4_000.0;
    assert!((share(1) - 0.5).abs() < 0.04, "{counts:?}");
    assert!((share(2) - 0.25).abs() < 0.04, "{counts:?}");
    assert!((share(3) - 0.25).abs() < 0.04, "{counts:?}");
}

#[test]
fn the_random_mover_waits_on_a_marker_before_it_picks_the_next() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        MoverSpec {
            kind: TacticMoverKind::Random(1.0, 1.0),
            speed_multiplier: 1.0,
            look_at_foe: false,
        },
        &world,
    );
    let mut stays = 0;
    for _ in 0..8 {
        world.tick(&mut run);
        stays += usize::from(world.puppet.current == Some(e(1)));
    }
    assert!(stays >= 8, "it waits a second on its first marker: {stays}");
    for _ in 0..8 {
        world.tick(&mut run);
    }
    assert_ne!(world.puppet.current, Some(e(1)), "and then moves on");
}

// ---- the closest-to-foe mover -----------------------------------------------------------------

fn closest_run(world: &World, must_follow: bool, test_los: bool) -> TacticRun {
    run_of(
        MoverSpec {
            kind: TacticMoverKind::ClosestToFoe(ClosestParams {
                test_los,
                must_follow,
                check_period: 1.0,
            }),
            speed_multiplier: 1.0,
            look_at_foe: false,
        },
        world,
    )
}

#[test]
fn the_closest_to_foe_mover_goes_straight_to_the_marker_nearest_the_foe() {
    let mut world = World::new(chain(&[1, 2, 3, 4]), Some(e(1)));
    world.destination = Some(Vec3::new(31.0, 0.0, 5.0));
    let mut run = closest_run(&world, false, false);
    world.tick(&mut run);
    let Order::Goto {
        point,
        pass_through,
    } = run.order()
    else {
        panic!("it goes somewhere");
    };
    assert_eq!(at(point), 3, "marker 4 is 1 m from the foe");
    assert!(!pass_through, "the best marker is a goal point");
}

#[test]
fn must_follow_path_walks_the_chain_marker_by_marker_along_the_shorter_way() {
    let mut world = World::new(chain(&[1, 2, 3, 4, 5]), Some(e(1)));
    world.destination = Some(Vec3::new(40.0, 0.0, 0.0)); // at marker 5
    let mut run = closest_run(&world, true, false);
    let mut seen: Vec<(u32, bool)> = Vec::new();
    for _ in 0..40 {
        world.tick(&mut run);
        if let Order::Goto {
            point,
            pass_through,
        } = run.order()
            && seen.last().map(|s| s.0) != Some(at(point))
        {
            seen.push((at(point), pass_through));
        }
    }
    assert_eq!(
        seen,
        [(0, true), (1, true), (2, true), (3, true), (4, false)],
        "run-through points to the best marker, a goal point on it"
    );
    assert_eq!(world.puppet.current, Some(e(5)));
}

#[test]
fn the_line_of_sight_flag_skips_markers_that_do_not_see_the_foe() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    world.destination = Some(Vec3::new(20.0, 0.0, 3.0));
    let mut run = closest_run(&world, false, true);
    // Marker 3 (at x = 20) is blocked: only markers at x < 15 see the foe.
    let blocked = |from: Vec3, _: Vec3| from.x < 15.0;
    let env = world.env(&blocked);
    let mut puppet = world.puppet;
    let mut rng = world.rng;
    let _ = run.step(&env, &mut puppet, &mut rng);
    let Order::Goto { point, .. } = run.order() else {
        panic!("a marker sees the foe");
    };
    assert_eq!(at(point), 1, "the nearest marker in sight is marker 2");
}

// ---- the diamond and the mellon ----------------------------------------------------------------

fn diamond_run(world: &World, allowed: u32) -> TacticRun {
    run_of(
        MoverSpec {
            kind: TacticMoverKind::Diamond(DiamondParams {
                allowed,
                min_offset: 10.0,
                max_offset: 10.0,
                random_offset: 0.0,
                randomize_period: -1.0,
                dispersion: 20.0,
                focusing: 30.0,
            }),
            speed_multiplier: 1.25,
            look_at_foe: true,
        },
        world,
    )
}

/// `behavior-mover-steering.md` section 6's test vector: start (0, 0, 0), foe (0, 0, -100), `Dd` 20,
/// `Fd` 30, offset 10.
#[test]
fn the_diamond_follows_the_specs_own_test_vector() {
    let mut world = World::new(Markers::new(), None);
    world.destination = Some(Vec3::new(0.0, 0.0, -100.0));
    let mut run = diamond_run(&world, 1); // right: the offset is not negated
    let line: &dyn Fn(Vec3, Vec3) -> bool = &clear;
    let step = |world: &World, run: &mut TacticRun| {
        let env = world.env(line);
        let mut puppet = world.puppet;
        let mut rng = world.rng;
        let _ = run.step(&env, &mut puppet, &mut rng);
        let Order::Goto {
            point,
            pass_through,
        } = run.order()
        else {
            panic!("a goal");
        };
        assert!(pass_through, "the diamond always runs through");
        point
    };
    // Phase A: fan out sideways while keeping the line direction: (0, 0, -20) + p x 10, p = (1, 0, 0).
    let goal = step(&world, &mut run);
    assert!(
        (goal - Vec3::new(10.0, 0.0, -20.0)).length() < 1e-4,
        "{goal:?}"
    );
    // Phase B at 40 m: t = 40/100 + 0.1 = 0.5 -> (0, 0, -50) + p x 10.
    world.position = Vec3::new(0.0, 0.0, -40.0);
    let goal = step(&world, &mut run);
    assert!(
        (goal - Vec3::new(10.0, 0.0, -50.0)).length() < 1e-4,
        "{goal:?}"
    );
    // Inside the focusing distance (progress 75 >= 100 - 30): the foe itself.
    world.position = Vec3::new(0.0, 0.0, -75.0);
    let goal = step(&world, &mut run);
    assert!(
        (goal - Vec3::new(0.0, 0.0, -100.0)).length() < 1e-4,
        "{goal:?}"
    );
}

#[test]
fn the_diamond_side_follows_the_allowed_directions() {
    let mut world = World::new(Markers::new(), None);
    world.destination = Some(Vec3::new(0.0, 0.0, -100.0));
    let side = |world: &World, allowed: u32| {
        let mut run = diamond_run(world, allowed);
        let line: &dyn Fn(Vec3, Vec3) -> bool = &clear;
        let env = world.env(line);
        let mut puppet = world.puppet;
        let mut rng = world.rng;
        let _ = run.step(&env, &mut puppet, &mut rng);
        match run.order() {
            Order::Goto { point, .. } => point.x.signum(),
            Order::Stop => 0.0,
        }
    };
    assert_eq!(side(&world, 1), 1.0, "right");
    assert_eq!(side(&world, 0), -1.0, "left: the offset is negated");
    // `both` picks by the mover's own coin: each side is used by some puppet.
    let both: Vec<f32> = (0..40)
        .map(|key| {
            world.rng = MoverRng::new(key);
            side(&world, 2)
        })
        .collect();
    assert!(both.contains(&1.0) && both.contains(&-1.0), "{both:?}");
}

#[test]
fn the_mellon_swings_away_from_the_foe_and_fades_with_time() {
    let mut world = World::new(Markers::new(), None);
    world.destination = Some(Vec3::new(0.0, 0.0, -100.0));
    let spec = MoverSpec {
        kind: TacticMoverKind::Mellon(MellonParams {
            allowed: 1,
            min_angle: 40.0,
            max_angle: 40.0,
            fade_on_timer: true,
            fade_on_distance: false,
        }),
        speed_multiplier: 1.0,
        look_at_foe: true,
    };
    // The tactic's auto-off time is the fade time: 10 s.
    let tactic = def(10.0, -1.0, false);
    let mut run = TacticRun::new(&tactic, spec, 0.0, Vec3::ZERO);
    let line: &dyn Fn(Vec3, Vec3) -> bool = &clear;
    let heading = |world: &World, run: &mut TacticRun| {
        let env = world.env(line);
        let mut puppet = world.puppet;
        let mut rng = world.rng;
        let _ = run.step(&env, &mut puppet, &mut rng);
        let Order::Goto { point, .. } = run.order() else {
            panic!("a goal");
        };
        let d = point - world.position;
        d.x.atan2(-d.z).to_degrees()
    };
    // Allowed direction 1 is right: east of a foe in the north (T01-281).
    let early = heading(&world, &mut run);
    world.now = 5.0;
    let middle = heading(&world, &mut run).abs();
    world.now = 9.9;
    let late = heading(&world, &mut run).abs();
    assert!((early - 40.0).abs() < 0.5, "{early}");
    assert!((middle - 20.0).abs() < 0.5, "half faded: {middle}");
    assert!(late < 1.0, "{late}");
}

// ---- the base mover's end conditions ------------------------------------------------------------

#[test]
fn a_tactic_ends_by_its_time_its_foe_distance_or_a_foe() {
    let spec = ordered(
        OnLastMarker::StayForever,
        InitialDirection::Forward,
        (0.0, 0.0),
        -1.0,
    );
    let mut by_time = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = TacticRun::new(&def(1.0, -1.0, false), spec, 0.0, Vec3::ZERO);
    let mut result = MoverResult::Ok;
    for _ in 0..15 {
        result = by_time.tick(&mut run).0.result;
        if result == MoverResult::ReplaceMe {
            break;
        }
    }
    assert_eq!(result, MoverResult::ReplaceMe, "after its second");
    assert!((by_time.now - 1.1).abs() < 0.15, "{}", by_time.now);

    // The foe nearer than the auto-off distance.
    let mut near = World::new(chain(&[1, 2, 3]), Some(e(1)));
    near.destination = Some(Vec3::new(50.0, 0.0, 0.0));
    let mut run = TacticRun::new(&def(-1.0, 8.0, false), spec, 0.0, Vec3::ZERO);
    assert_eq!(near.tick(&mut run).0.result, MoverResult::Ok, "50 m away");
    near.destination = Some(Vec3::new(30.0, 0.0, 0.0));
    near.position = Vec3::new(25.0, 0.0, 0.0);
    assert_eq!(
        near.tick(&mut run).0.result,
        MoverResult::ReplaceMe,
        "5 m is below 8"
    );

    // Stop when the brain has a foe.
    let mut foe = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = TacticRun::new(&def(-1.0, -1.0, true), spec, 0.0, Vec3::ZERO);
    assert_eq!(foe.tick(&mut run).0.result, MoverResult::Ok);
    foe.destination = Some(Vec3::new(500.0, 0.0, 0.0));
    assert_eq!(foe.tick(&mut run).0.result, MoverResult::ReplaceMe);
}

// ---- reading the world -------------------------------------------------------------------------

fn mover_record(class: &str, members: &[(&str, &str, RecordValue)]) -> Record {
    let mut record = Record::new(1, class)
        .member(
            "SMoveCharacter",
            "mc_fSpeedMultiplier",
            RecordValue::Float(1.25),
        )
        .member("SMoveCharacter", "mc_bLookAtFoe", RecordValue::Int(1));
    for (owner, name, value) in members {
        record = record.member(owner, name, value.clone());
    }
    record
}

#[test]
fn a_mover_object_is_read_with_its_own_members_and_the_base_members() {
    let none = BTreeMap::new();
    let ordered = MoverSpec::from_record(
        &mover_record(
            "CMCMarkersMovingOrdered",
            &[
                (
                    "CMCMarkersMovingOrdered",
                    "mm_imdInitMarkersDir",
                    RecordValue::Int(2),
                ),
                (
                    "CMCMarkersMovingOrdered",
                    "mm_fWaitOnMarkerMin",
                    RecordValue::Float(1.0),
                ),
                (
                    "CMCMarkersMovingOrdered",
                    "mm_fWaitOnMarkerMax",
                    RecordValue::Float(2.0),
                ),
                (
                    "CMCMarkersMovingOrdered",
                    "mm_bolmBehaviorOnLastMarker",
                    RecordValue::Int(4),
                ),
            ],
        ),
        &none,
    )
    .unwrap();
    assert_eq!(ordered.speed_multiplier, 1.25);
    assert!(ordered.look_at_foe);
    let TacticMoverKind::Ordered(p) = ordered.kind else {
        panic!("an ordered mover");
    };
    assert_eq!(p.initial, InitialDirection::Random);
    assert_eq!((p.wait_min, p.wait_max), (1.0, 2.0));
    assert_eq!(p.on_last, OnLastMarker::Die);
    assert_eq!(
        p.change_period, -1.0,
        "the default when the member is missing"
    );
    assert!(ordered.can_operate_without_foe() && !ordered.uses_navigation());

    let diamond = MoverSpec::from_record(
        &mover_record(
            "CMCDiamond",
            &[(
                "CMCDiamond",
                "mc_fDispersionDistance",
                RecordValue::Float(5.0),
            )],
        ),
        &none,
    )
    .unwrap();
    assert!(matches!(diamond.kind, TacticMoverKind::Diamond(d) if d.dispersion == 5.0));
    assert!(!diamond.can_operate_without_foe() && diamond.uses_navigation());

    // The circle's own ranges replace the band's, and a fixed direction is read.
    let circle = MoverSpec::from_record(
        &mover_record(
            "CMCCircleAroundFoe",
            &[
                (
                    "CMCCircleAroundFoe",
                    "mc_fInnerRange",
                    RecordValue::Float(4.0),
                ),
                (
                    "CMCCircleAroundFoe",
                    "mc_fOuterRange",
                    RecordValue::Float(10.0),
                ),
                (
                    "CMCCircleAroundFoe",
                    "en_icdInitialDirection",
                    RecordValue::Int(2),
                ),
            ],
        ),
        &none,
    )
    .unwrap();
    let TacticMoverKind::Steer(steer) = circle.kind else {
        panic!("a band-list mover");
    };
    assert_eq!(steer.ranges, Some((4.0, 10.0)));
    assert_eq!(
        steer.mover,
        MoverKind::CircleAroundFoe { circle_right: true }
    );

    assert!(MoverSpec::from_record(&Record::new(1, "CSomethingElse"), &none).is_none());
}

fn circler(direction: i32, times: (f32, f32)) -> MoverSpec {
    let circle = "CMCCircleAroundFoe";
    MoverSpec::from_record(
        &mover_record(
            circle,
            &[
                (
                    circle,
                    "en_icdInitialDirection",
                    RecordValue::Int(direction.into()),
                ),
                (
                    circle,
                    "en_fChangeDirectionTimeMin",
                    RecordValue::Float(times.0.into()),
                ),
                (
                    circle,
                    "en_fChangeDirectionTimeMax",
                    RecordValue::Float(times.1.into()),
                ),
            ],
        ),
        &BTreeMap::new(),
    )
    .unwrap()
}

/// The way round a circling tactic mover gives the puppet this tick.
fn way(run: &mut TacticRun, world: &mut World) -> bool {
    match world.tick(run).0.steer {
        Steer::Mover(SteerSpec {
            mover: MoverKind::CircleAroundFoe { circle_right },
            ..
        }) => circle_right,
        other => panic!("not circling: {other:?}"),
    }
}

fn circling_world(key: u64) -> World {
    let mut world = World::new(chain(&[]), None);
    world.rng = MoverRng::new(key);
    world.destination = Some(Vec3::new(30.0, 0.0, 0.0));
    world
}

#[test]
fn a_tactic_s_circle_draws_its_first_way_only_when_the_direction_is_random() {
    let first = |direction: i32, key: u64| {
        let mut world = circling_world(key);
        let mut run = run_of(circler(direction, (0.0, 0.0)), &world);
        way(&mut run, &mut world)
    };
    let drawn: Vec<bool> = (0..32).map(|key| first(0, key)).collect();
    assert!(drawn.contains(&true) && drawn.contains(&false), "{drawn:?}");
    assert_eq!(drawn, (0..32).map(|key| first(0, key)).collect::<Vec<_>>());
    for key in 0..8 {
        assert!(!first(1, key), "left");
        assert!(first(2, key), "right");
        assert!(first(3, key), "not altered: the constructor's right");
    }
}

#[test]
fn a_tactic_s_circle_turns_round_on_its_own_times() {
    let mut world = circling_world(11);
    let mut run = run_of(circler(2, (4.0, 9.0)), &world);
    let mut turns = Vec::new();
    let mut last = true;
    while world.now < 40.0 {
        let at = world.now;
        let right = way(&mut run, &mut world);
        if right != last {
            turns.push(at);
            last = right;
        }
    }
    assert!(turns.len() >= 3, "{turns:?}");
    let mut before = 0.0;
    for &turn in &turns {
        assert!((4.0..=9.2).contains(&(turn - before)), "{turns:?}");
        before = turn;
    }

    // A time of 0 never turns it, and a save without the clock does not turn at once.
    let mut world = circling_world(11);
    let mut run = run_of(circler(2, (0.0, 9.0)), &world);
    while world.now < 40.0 {
        assert!(way(&mut run, &mut world));
    }
    let mut run = run_of(circler(2, (4.0, 4.0)), &world);
    way(&mut run, &mut world);
    run.circle = CircleClock::default();
    world.now += 100.0;
    assert!(way(&mut run, &mut world), "the clock starts, no turn");
}

#[test]
fn a_wall_turns_a_tactic_s_circle_round() {
    let mut world = circling_world(3);
    let mut run = run_of(circler(2, (0.0, 0.0)), &world);
    assert!(way(&mut run, &mut world));
    run.on_wall_hit(world.now);
    assert!(!way(&mut run, &mut world), "the first hit turns it");
    run.on_wall_hit(world.now + 0.5);
    assert!(!way(&mut run, &mut world), "the same contact");
}

#[test]
fn a_tactic_record_reads_its_mover_marker_next_tactic_and_end_conditions() {
    let mut movers = BTreeMap::new();
    movers.insert(500, mover_record("CMCDontMove", &[]));
    let record = Record::new(9, "STacticEntity")
        .member(
            "STacticEntity",
            "en_hmcCharacterMover",
            RecordValue::Ref(Some(500)),
        )
        .member("STacticEntity", "en_fAutoOffTime", RecordValue::Float(20.0))
        .member(
            "STacticEntity",
            "en_fAutoOffDistance",
            RecordValue::Float(10.0),
        )
        .member(
            "STacticEntity",
            "en_bStopTacticWhenHasFoe",
            RecordValue::Int(1),
        )
        .member(
            "STacticEntity",
            "en_henNextTactic",
            RecordValue::Ref(Some(10)),
        )
        .member(
            "STacticEntity",
            "en_henTacticMarker",
            RecordValue::Ref(Some(11)),
        );
    let entity_of = |id: u32| Some(e(id + 100));
    let tactic = TacticDef::from_record(&record, &entity_of, &movers);
    assert!(tactic.mover.is_some());
    assert_eq!(
        (tactic.auto_off_time, tactic.auto_off_distance),
        (20.0, 10.0)
    );
    assert!(tactic.stop_when_has_foe);
    assert_eq!((tactic.next, tactic.marker), (Some(e(110)), Some(e(111))));
    // A tactic with no mover (3 of 993 in the data).
    let bare = Record::new(9, "STacticEntity");
    assert!(
        TacticDef::from_record(&bare, &entity_of, &movers)
            .mover
            .is_none()
    );
}

#[test]
fn the_same_stream_gives_the_same_numbers_and_they_stay_in_range() {
    let mut a = MoverRng::new(3);
    let mut b = MoverRng::new(3);
    let mut c = MoverRng::new(4);
    let mut differ = false;
    for _ in 0..100 {
        let x = a.next_unit();
        assert_eq!(x, b.next_unit());
        assert!((0.0..1.0).contains(&x));
        differ |= x != c.next_unit();
    }
    assert!(differ);
}

#[test]
fn a_hand_made_marker_keeps_its_fields() {
    let marker = PathMarker {
        position: Vec3::new(1.0, 2.0, 3.0),
        rotation: ss2_core::math::Quat::IDENTITY,
        next: None,
        back: None,
        number: 5,
    };
    let mut markers = Markers::new();
    markers.insert(e(1), marker);
    assert_eq!(markers.position(e(1)), Some(Vec3::new(1.0, 2.0, 3.0)));
}

/// T09-831: a goal at the marker just reached, a little short of it, is "already there".
#[test]
fn a_marker_just_reached_is_not_walked_back_to() {
    let mut world = World::new(chain(&[1, 2, 3]), Some(e(1)));
    let mut run = run_of(
        ordered(
            OnLastMarker::StayForever,
            InitialDirection::Forward,
            (1.0, 1.0),
            -1.0,
        ),
        &world,
    );
    let Order::Goto { point, .. } = ({
        world.tick(&mut run);
        run.order()
    }) else {
        panic!("a goal");
    };
    let short = point + Vec3::new(0.0, 0.0, 0.3);
    assert!(!run.already_there(short, 10.0), "not reported reached yet");
    world.tick(&mut run);
    let Order::Goto { point, .. } = run.order() else {
        panic!("it waits on the marker with the goal issued again");
    };
    let short = point + Vec3::new(0.0, 0.0, 0.3);
    assert!(run.already_there(short, 10.0));
    assert!(
        !run.already_there(short, 0.1),
        "farther than half a second's way"
    );
}
