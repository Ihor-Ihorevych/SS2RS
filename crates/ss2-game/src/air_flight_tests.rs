use ss2_format_cb::Graph;

use super::*;

fn flight(from: Vec3, step: Vec3, foe: Vec3, towards_foe: bool, altitude: Option<f32>) -> Flight {
    Flight {
        from,
        step,
        marker: None,
        foe: Some(foe),
        towards_foe,
        altitude,
        speed: 10.0,
        period: MOVE_PERIOD,
        dt: 0.1,
    }
}

/// T09-870: the goal is one of the brain's move periods ahead, so a flier far from its foe comes down on its
/// way to him, and not first straight down.
#[test]
fn a_flier_with_a_long_move_period_comes_down_on_its_way() {
    let (from, foe) = (Vec3::new(0.0, 20.0, 0.0), Vec3::new(100.0, 0.0, 0.0));
    let near = flight(from, Vec3::X, foe, true, Some(0.0));
    let far = Flight {
        period: 2.0,
        ..near
    };
    let slope = |f: &Flight| {
        let way = aim(f).point - from;
        way.x / -way.y
    };
    assert!(slope(&near) < 0.1, "{}", slope(&near));
    assert!(slope(&far) > 0.9, "{}", slope(&far));
}

#[test]
fn the_height_is_the_minimum_graph_or_half_way_to_the_maximum() {
    let min = Graph::Linear {
        x_scale: 1.0,
        y_scale: 1.0,
        points: vec![(0.0, 3.0), (20.0, 6.0)],
    };
    let max = Graph::Constant(10.0);
    assert_eq!(wanted_height(Some(&min), None, 10.0), Some(4.5));
    assert_eq!(wanted_height(Some(&min), Some(&max), 0.0), Some(6.5));
    assert_eq!(wanted_height(None, Some(&max), 0.0), None);
}

#[test]
fn a_step_graph_is_read_as_the_line_its_steps_follow() {
    let harpy = Graph::Other {
        class: "CStepUpGraph".into(),
        scale: 1.0,
        points: vec![(0.0, -1.0), (70.0, 20.0)],
    };
    assert_eq!(wanted_height(Some(&harpy), None, 35.0), Some(9.5));
    let unknown = Graph::Other {
        class: "CCombineGraph".into(),
        scale: 1.0,
        points: vec![],
    };
    assert_eq!(wanted_height(Some(&unknown), None, 35.0), None);
}

#[test]
fn a_flier_far_above_comes_down_to_its_height_over_the_foe() {
    // 15 m up, 30 m away: the goal is one move period along, 4 m over the foe.
    let from = Vec3::new(0.0, 15.0, 0.0);
    let foe = Vec3::new(30.0, 0.0, 0.0);
    let mut at = from;
    while foe.x - at.x > 5.0 {
        let towards = Vec3::new(foe.x - at.x, 0.0, foe.z - at.z);
        let next = step_of(at, towards.clamp_length_max(1.0), foe, Some(4.0));
        assert!(next.x > at.x, "it does not get nearer: {next}");
        at = next;
    }
    assert!((at.y - 4.0).abs() < 0.5, "{at}");
}

fn step_of(from: Vec3, step: Vec3, foe: Vec3, altitude: Option<f32>) -> Vec3 {
    super::step(&flight(from, step, foe, true, altitude))
}

#[test]
fn straight_over_its_foe_a_running_flier_dives_at_him() {
    // Before, it stayed at its own height over the player's head.
    let from = Vec3::new(0.0, 15.0, 0.0);
    let foe = Vec3::new(0.05, 1.7, 0.0);
    let to = step_of(from, Vec3::ZERO, foe, Some(10.0));
    assert!(to.y < from.y - 0.9, "{to}");
    assert!((to.x - from.x).abs() < 0.1);
}

#[test]
fn without_a_graph_a_running_flier_flies_at_the_foe_in_three_dimensions() {
    let from = Vec3::new(0.0, 10.0, 0.0);
    let foe = Vec3::new(10.0, 0.0, 0.0);
    let to = step_of(from, Vec3::new(1.0, 0.0, 0.0), foe, None);
    let expected = from + (foe - from).normalize();
    assert!((to - expected).length() < 1e-4, "{to}");
}

#[test]
fn a_flier_whose_mover_stands_does_not_move() {
    let from = Vec3::new(0.0, 10.0, 0.0);
    let foe = Vec3::new(30.0, 0.0, 0.0);
    let f = flight(from, Vec3::ZERO, foe, false, Some(4.0));
    assert_eq!(step(&f), from);
}

#[test]
fn a_marker_is_flown_at_straight() {
    let from = Vec3::new(0.0, 10.0, 0.0);
    let f = Flight {
        marker: Some(Vec3::new(0.0, 20.0, 0.0)),
        ..flight(from, Vec3::X, Vec3::ZERO, true, Some(4.0))
    };
    assert_eq!(step(&f), Vec3::new(0.0, 11.0, 0.0));
}

#[test]
fn without_a_foe_the_mover_s_step_is_kept_at_the_flier_s_height() {
    let from = Vec3::new(0.0, 10.0, 0.0);
    let f = Flight {
        foe: None,
        ..flight(from, Vec3::new(0.5, 0.0, 0.0), Vec3::ZERO, true, Some(4.0))
    };
    assert_eq!(step(&f), Vec3::new(0.5, 10.0, 0.0));
}

/// T09-208: the goal a flier that accelerates flies at: a marker it stops at, a point ahead of it
/// it flies through, the mover's own step at its own speed, or nothing.
#[test]
fn a_flier_that_accelerates_aims_at_the_goal_of_the_original() {
    let from = Vec3::new(0.0, 5.0, 0.0);
    let foe = Vec3::new(30.0, 0.0, 0.0);
    let marker = Flight {
        marker: Some(Vec3::new(0.0, 5.0, 50.0)),
        ..flight(from, Vec3::X, foe, false, Some(4.0))
    };
    let aim = aim_of(&marker);
    assert_eq!(aim.point, Vec3::new(0.0, 5.0, 50.0));
    assert!(!aim.pass, "stops at a marker");
    assert_eq!(aim.speed, 10.0);
    // Along its way to the foe, one move period ahead, at the height: flown through.
    let chase = flight(from, Vec3::X, foe, false, Some(4.0));
    let aim = aim_of(&chase);
    assert!(aim.pass && (aim.point.y - 4.0).abs() < 1e-4, "{aim:?}");
    assert!(
        (aim.point.x - 1.0).abs() < 1e-4,
        "10 m/s over 0.1 s: {aim:?}"
    );
    // No foe and no marker: the mover's step at the flier's height, at the speed it asked.
    let own = Flight {
        foe: None,
        ..flight(from, Vec3::new(0.5, 0.0, 0.0), foe, false, None)
    };
    let aim = aim_of(&own);
    assert!(aim.pass && (aim.speed - 5.0).abs() < 1e-4, "{aim:?}");
    assert_eq!(aim.point, Vec3::new(0.5, 5.0, 0.0));
    // A mover that stands: stop.
    let stand = Flight {
        step: Vec3::ZERO,
        ..own
    };
    let aim = aim_of(&stand);
    assert!(!aim.pass && aim.point == from, "{aim:?}");
}

fn aim_of(f: &Flight) -> Aim {
    aim(f)
}

// ---- T09-100: the motors of an aircraft ----------------------------------------------------------

const fn axis(top: f32, accel: f32) -> Axis {
    Axis {
        top,
        accel,
        decel: accel,
    }
}

/// `Fighter01_Mental.ep`: next to no speed to the side, and a side motor that kills any slip.
const FIGHTER: Motors = Motors {
    front: axis(50.0, 100.0),
    up: axis(30.0, 100.0),
    right: axis(1.0, 2000.0),
    turns_in_place: false,
};

/// `Witch_Flying.ep`: slower up and to the side than ahead.
const WITCH: Motors = Motors {
    front: axis(25.0, 30.0),
    up: axis(10.0, 30.0),
    right: axis(12.0, 30.0),
    turns_in_place: true,
};

fn towards(point: Vec3, pass: bool, speed: f32, yaw: f32, strafes: bool) -> Drive {
    Drive {
        to: Some(Aim { point, pass, speed }),
        yaw,
        strafes,
        thrust: (1.0, 1.0),
        slowing: false,
    }
}

#[test]
fn a_fighter_flies_along_its_nose_and_comes_round_by_turning() {
    let dt = 1.0 / 60.0;
    // It flies along -Z at full speed; its goal is far off, 45 degrees to its right.
    let mut velocity = Vec3::new(0.0, 0.0, -50.0);
    let goal = Vec3::new(1.0e4, 0.0, -1.0e4);
    let held = towards(goal, true, 50.0, 0.0, false);
    for _ in 0..60 {
        let _ = FIGHTER.fly(&mut velocity, Vec3::ZERO, &held, dt);
    }
    assert!(
        velocity.x < 1.0 && velocity.z < -30.0,
        "no slip: {velocity}"
    );
    // Its heading comes round: the velocity goes with it, within two steps at full speed.
    let turned = towards(goal, true, 50.0, -45f32.to_radians(), false);
    for _ in 0..2 {
        let _ = FIGHTER.fly(&mut velocity, Vec3::ZERO, &turned, dt);
    }
    let way = velocity.normalize();
    assert!((way - goal.normalize()).length() < 0.05, "{velocity}");
}

#[test]
fn an_aircraft_that_strafes_goes_straight_at_its_goal_as_fast_as_its_motors_let_it() {
    let dt = 1.0 / 60.0;
    let fly = |way: Vec3| {
        let mut velocity = Vec3::ZERO;
        let drive = towards(way * 1.0e4, true, 25.0, 0.0, true);
        for _ in 0..240 {
            let _ = WITCH.fly(&mut velocity, Vec3::ZERO, &drive, dt);
        }
        velocity
    };
    assert!((fly(Vec3::NEG_Z).length() - 25.0).abs() < 1e-2);
    let aslant = Vec3::new(0.48, 0.6, -0.64);
    let velocity = fly(aslant);
    assert!(
        velocity.normalize().distance(aslant) < 1e-3,
        "straight: {velocity}"
    );
    assert!(
        (10.0..18.0).contains(&velocity.length()),
        "its slower motors hold it: {velocity}"
    );
    // Behind it each motor takes its own part.
    let back = fly(Vec3::Z);
    assert!(back.distance(Vec3::Z * 25.0) < 1e-2, "{back}");
}

#[test]
fn an_aircraft_that_may_not_fly_on_brakes() {
    let mut velocity = Vec3::new(0.0, 0.0, -50.0);
    let stand = Drive {
        to: None,
        ..towards(Vec3::ZERO, false, 0.0, 0.0, false)
    };
    let mut at = Vec3::ZERO;
    for _ in 0..15 {
        at = FIGHTER.fly(&mut velocity, at, &stand, 1.0 / 60.0);
    }
    assert!((velocity.z + 25.0).abs() < 1e-2, "{velocity}");
    assert!(at.z < -8.0, "it goes on meanwhile: {at}");
    for _ in 0..20 {
        at = FIGHTER.fly(&mut velocity, at, &stand, 1.0 / 60.0);
    }
    assert_eq!(velocity, Vec3::ZERO);
}

#[test]
fn an_aircraft_stops_at_a_marker_and_flies_through_a_pass() {
    let marker = Vec3::new(0.0, 0.0, -60.0);
    let fly = |pass: bool| {
        let (mut velocity, mut at) = (Vec3::ZERO, Vec3::ZERO);
        for _ in 0..600 {
            at = FIGHTER.fly(
                &mut velocity,
                at,
                &towards(marker, pass, 50.0, 0.0, false),
                1.0 / 60.0,
            );
            if pass && at.z < -60.0 {
                return (at, velocity);
            }
        }
        (at, velocity)
    };
    assert_eq!(fly(false), (marker, Vec3::ZERO));
    let (_, through) = fly(true);
    assert!(through.z < -45.0, "at full speed: {through}");
}

#[test]
fn one_that_cannot_strafe_cannot_turn_to_a_goal_beside_it() {
    // Heading -Z, radius 10: the circles lie 12.5 m to its sides while it moves forward.
    let beside = Vec3::new(8.0, 0.0, -1.0);
    assert!(in_steering_circle(Vec3::ZERO, 0.0, beside, 10.0, true));
    assert!(in_steering_circle(
        Vec3::ZERO,
        0.0,
        beside * -1.0,
        10.0,
        true
    ));
    let ahead = Vec3::new(0.0, 0.0, -8.0);
    assert!(!in_steering_circle(Vec3::ZERO, 0.0, ahead, 10.0, true));
    assert!(!in_steering_circle(Vec3::ZERO, 0.0, beside, 0.0, true));
    // Far under it, still beside it.
    let below = beside - Vec3::Y * 30.0;
    assert!(in_steering_circle(Vec3::ZERO, 0.0, below, 10.0, true));
    let ahead_of_it = Vec3::new(0.0, 0.0, -10.0);
    let drive = towards(beside, true, 25.0, 0.0, false);
    assert!(WITCH.cannot_turn_to(ahead_of_it, Vec3::ZERO, &drive, 10.0));
    let strafer = towards(beside, true, 25.0, 0.0, true);
    assert!(!WITCH.cannot_turn_to(ahead_of_it, Vec3::ZERO, &strafer, 10.0));
    // It slows on the level and still climbs.
    let mut velocity = Vec3::new(0.0, 0.0, -25.0);
    let slow = Drive {
        slowing: true,
        ..towards(Vec3::new(8.0, 20.0, -1.0), true, 25.0, 0.0, false)
    };
    for _ in 0..30 {
        let _ = WITCH.fly(&mut velocity, Vec3::ZERO, &slow, 1.0 / 60.0);
    }
    assert!(velocity.x.abs() < 1e-3 && velocity.z > -11.0, "{velocity}");
    assert!(velocity.y > 1.0, "{velocity}");
}

#[test]
fn a_turn_held_at_the_limit_grows_the_steering_radius_a_hundredth_at_a_time() {
    let mut radius = SteerRadius::default();
    // 15 m/s at 0.5 rad/s: 30 m, from the file's 10. Nothing for the first 0.2 s.
    assert_eq!(radius.step(10.0, Some((15.0, 0.5)), 0.15), 10.0);
    let first = radius.step(10.0, Some((15.0, 0.5)), 0.15);
    assert!((first - 10.2).abs() < 1e-4, "{first}");
    // At most every 0.1 s.
    assert_eq!(radius.step(10.0, Some((15.0, 0.5)), 0.05), first);
    // A break starts the 0.2 s again and keeps what was measured.
    assert_eq!(radius.step(10.0, None, 0.15), first);
    assert_eq!(radius.step(10.0, Some((15.0, 0.5)), 0.15), first);
}

#[test]
fn a_craft_that_cannot_strafe_does_not_back_up_and_a_mental_fighter_never_slows() {
    let axis = Axis {
        top: 20.0,
        accel: 1000.0,
        decel: 1000.0,
    };
    let behind = Drive {
        to: Some(Aim {
            point: Vec3::new(0.0, 0.0, 500.0),
            pass: true,
            speed: 5.0,
        }),
        yaw: 0.0,
        strafes: false,
        thrust: (1.0, 1.0),
        slowing: false,
    };
    let flown = |turns_in_place| {
        let mut motors = Motors::of_axes(axis, axis, axis);
        motors.turns_in_place = turns_in_place;
        let mut velocity = Vec3::ZERO;
        let _ = motors.fly(&mut velocity, Vec3::ZERO, &behind, 0.1);
        velocity
    };
    // Its nose is towards -Z.
    assert!((flown(true).z + 5.0).abs() < 1e-3, "{}", flown(true));
    assert!((flown(false).z + 20.0).abs() < 1e-3, "{}", flown(false));
}
