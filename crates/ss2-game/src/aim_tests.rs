//! Unit tests for [`super`]: the spec's solver vectors, the miss offset, the lead, the lob and
//! the clamp.

use super::*;
use ss2_format_ep::ParamMember;

fn member(owner: &str, name: &str, value: ParamValue) -> ParamMember {
    ParamMember {
        owner: owner.into(),
        name: name.into(),
        value,
    }
}

fn control_point(x: f32, y: f32) -> ParamValue {
    ParamValue::Object(Box::new(ParamObject {
        class: "CControlPoint".into(),
        members: vec![member(
            "CControlPoint",
            "3",
            ParamValue::Object(Box::new(ParamObject {
                class: "Vector2f".into(),
                members: vec![
                    member("Vector2f", "1", ParamValue::Float(f64::from(x))),
                    member("Vector2f", "2", ParamValue::Float(f64::from(y))),
                ],
            })),
        )],
    }))
}

fn linear_object(points: &[(f32, f32)], y_scale: f64) -> ParamObject {
    ParamObject {
        class: "CLinearGraph".into(),
        members: vec![
            member("CGraph", "7", ParamValue::Float(y_scale)),
            member("CLinearGraph", "1", ParamValue::Float(1.0)),
            member(
                "CLinearGraph",
                "2",
                ParamValue::List(points.iter().map(|p| control_point(p.0, p.1)).collect()),
            ),
        ],
    }
}

fn level_input(foe: Option<Foe>) -> AimInput {
    AimInput {
        origin: Vec3::ZERO,
        forward: Vec3::NEG_Z,
        foe,
    }
}

fn foe_at(target: Vec3, velocity: Vec3) -> Foe {
    Foe { target, velocity }
}

// ---- graphs ---------------------------------------------------------------------------------

#[test]
fn a_graph_is_held_outside_its_points_and_linear_between() {
    let g = AimGraph::linear(&[(0.0, 30.0), (30.0, 10.0)]);
    assert_eq!(g.value(-5.0), 30.0);
    assert_eq!(g.value(0.0), 30.0);
    assert!((g.value(15.0) - 20.0).abs() < 1e-5);
    assert_eq!(g.value(30.0), 10.0);
    assert_eq!(g.value(99.0), 10.0);
    assert_eq!(AimGraph::constant(7.0).value(123.0), 7.0);
}

#[test]
fn graphs_are_read_from_the_records_with_their_stretch() {
    let g = AimGraph::from_object(&linear_object(&[(0.0, 0.0), (1.0, 4.0)], 0.5)).unwrap();
    assert!((g.value(0.5) - 1.0).abs() < 1e-5, "{}", g.value(0.5));
    let value = ParamObject {
        class: "CValueGraph".into(),
        members: vec![
            member("CGraph", "7", ParamValue::Float(2.0)),
            member("CValueGraph", "1", control_point(0.0, 3.0)),
        ],
    };
    assert_eq!(AimGraph::from_object(&value).unwrap().value(9.0), 6.0);
    // A step graph is a ramp between its first two points, and no further.
    let step = ParamObject {
        class: "CStepDownGraph".into(),
        members: vec![
            member("CGraph", "7", ParamValue::Float(1.0)),
            member(
                "CStepDownGraph",
                "1",
                ParamValue::List(vec![control_point(2.0, 1.0), control_point(4.0, 0.0)]),
            ),
        ],
    };
    let s = AimGraph::from_object(&step).unwrap();
    assert_eq!(s.value(0.0), 1.0);
    assert!((s.value(3.0) - 0.5).abs() < 1e-5);
    assert_eq!(s.value(10.0), 0.0);
    let unknown = ParamObject {
        class: "CSineGraph".into(),
        members: Vec::new(),
    };
    assert!(AimGraph::from_object(&unknown).is_none());
}

// ---- the solvers ----------------------------------------------------------------------------

#[test]
fn free_fall_matches_the_specs_two_worked_vectors() {
    let v = solve_free_fall(
        Vec3::ZERO,
        45f32.to_radians(),
        Vec3::new(20.0, 0.0, 0.0),
        Vec3::ZERO,
        30.0,
    )
    .unwrap();
    assert!(
        (v - Vec3::new(17.321, 17.321, 0.0)).length() < 1e-2,
        "{v:?}"
    );
    let v = solve_free_fall(
        Vec3::ZERO,
        60f32.to_radians(),
        Vec3::new(30.0, 5.0, 0.0),
        Vec3::ZERO,
        30.0,
    )
    .unwrap();
    assert!(
        (v - Vec3::new(16.955, 29.367, 0.0)).length() < 1e-2,
        "{v:?}"
    );
}

#[test]
fn a_target_above_what_the_pitch_reaches_has_no_free_fall_solution() {
    // 45 degrees up from the origin at the same distance: elevation 45 degrees is not above a 45
    // degree pitch; 50 degrees is.
    let high = Vec3::new(10.0, 12.0, 0.0);
    assert!(solve_free_fall(Vec3::ZERO, 45f32.to_radians(), high, Vec3::ZERO, 30.0).is_none());
    assert!(solve_free_fall(Vec3::ZERO, 60f32.to_radians(), high, Vec3::ZERO, 30.0).is_some());
}

#[test]
fn a_thrown_object_arrives_where_the_target_is() {
    // Integrate the launch and see it land on the target.
    let (origin, target) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(-14.0, 0.5, -20.0));
    let v = solve_free_fall(origin, 40f32.to_radians(), target, Vec3::ZERO, 30.0).unwrap();
    let d = target - origin;
    let r = Vec3::new(d.x, 0.0, d.z).length();
    let vh = Vec3::new(v.x, 0.0, v.z).length();
    let t = r / vh;
    let at = origin + v * t + Vec3::new(0.0, -0.5 * 30.0 * t * t, 0.0);
    assert!((at - target).length() < 1e-2, "{at:?}");
}

#[test]
fn the_propelled_solution_leads_a_moving_target() {
    // A target 20 m away crossing at 5 m/s, a shot at 20 m/s.
    let target = Vec3::new(0.0, 0.0, -20.0);
    let lead = Vec3::new(5.0, 0.0, 0.0);
    let v = solve_propelled(Vec3::ZERO, target, lead, 20.0).unwrap();
    assert!((v.length() - 20.0).abs() < 1e-3, "the speed is the shot's");
    assert!(v.x > 0.0, "aimed ahead of the target: {v:?}");
    // Fly it: the closest approach to the moving target is small.
    let mut best = f32::MAX;
    for i in 0..400 {
        let t = i as f32 * 0.01;
        best = best.min((v * t - (target + lead * t)).length());
    }
    assert!(best < 0.2, "{best}");
    // A still target is aimed at head on.
    let still = solve_propelled(Vec3::ZERO, target, Vec3::ZERO, 20.0).unwrap();
    assert!((still / 20.0 - Vec3::NEG_Z).length() < 1e-5);
}

#[test]
fn a_target_the_shot_cannot_catch_has_no_propelled_solution() {
    let target = Vec3::new(0.0, 0.0, -20.0);
    // Running away faster than the shot flies.
    assert!(solve_propelled(Vec3::ZERO, target, Vec3::new(0.0, 0.0, -30.0), 20.0).is_none());
    assert!(solve_propelled(Vec3::ZERO, target, Vec3::ZERO, 0.0).is_none());
}

// ---- the aim point ---------------------------------------------------------------------------

fn spec() -> AimSpec {
    AimSpec::STAND_IN
}

#[test]
fn without_a_miss_graph_the_aim_point_is_the_target() {
    let target = Vec3::new(3.0, 2.0, -15.0);
    let input = level_input(Some(foe_at(target, Vec3::ZERO)));
    let p = aim_point(&spec(), 0.0, &input);
    assert!((p - target).length() < 1e-4, "{p:?}");
}

#[test]
fn the_up_down_miss_moves_the_aim_point_by_an_angle_that_follows_the_series() {
    let target = Vec3::new(0.0, 0.0, -20.0);
    let input = level_input(Some(foe_at(target, Vec3::ZERO)));
    // 2 m up at the scatter distance of 10 m at the first shot, 0 at the last.
    let s = AimSpec {
        up_down_graph: Some(AimGraph::linear(&[(0.0, 2.0), (1.0, 0.0)])),
        ..spec()
    };
    let first = aim_point(&s, 0.0, &input);
    let last = aim_point(&s, 1.0, &input);
    let mid = aim_point(&s, 0.5, &input);
    assert!((last - target).length() < 1e-4, "no miss at the end");
    let angle = |p: Vec3| (p.y / p.length()).asin();
    assert!(
        (angle(first) - (2.0f32 / 10.0).atan()).abs() < 1e-4,
        "{first:?}"
    );
    assert!(angle(first) > angle(mid) && angle(mid) > angle(last));
    // The distance to the aim point is the target's own.
    assert!((first.length() - 20.0).abs() < 1e-3);
}

#[test]
fn a_puppet_with_no_foe_aims_a_scatter_distance_ahead() {
    let input = level_input(None);
    let p = aim_point(&spec(), 0.0, &input);
    assert!((p - Vec3::new(0.0, 0.0, -10.0)).length() < 1e-4, "{p:?}");
}

#[test]
fn the_lead_is_k_times_the_ground_velocity_and_the_graph_wins_over_the_ratio() {
    let foe = foe_at(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4.0, 9.0, -2.0));
    let half = AimSpec {
        prediction: 0.5,
        ..spec()
    };
    assert_eq!(
        lead_velocity(&half, 0.0, Some(&foe)),
        Vec3::new(2.0, 0.0, -1.0)
    );
    let graph = AimSpec {
        prediction: 0.5,
        prediction_graph: Some(AimGraph::linear(&[(0.0, 0.0), (1.0, 1.0)])),
        ..spec()
    };
    assert_eq!(lead_velocity(&graph, 0.0, Some(&foe)), Vec3::ZERO);
    assert_eq!(
        lead_velocity(&graph, 1.0, Some(&foe)),
        Vec3::new(4.0, 0.0, -2.0)
    );
    assert_eq!(lead_velocity(&half, 0.0, None), Vec3::ZERO);
}

#[test]
fn the_scatter_ring_follows_the_series() {
    let s = AimSpec {
        scatter: ScatterRing {
            distance: 10.0,
            min: 1.0,
            max: 2.0,
        },
        scatter_graph: Some(AimGraph::linear(&[(0.0, 1.0), (1.0, 3.0)])),
        ..spec()
    };
    let first = s.ring_at(0.0);
    let last = s.ring_at(1.0);
    assert_eq!((first.min, first.max), (1.0, 2.0));
    assert_eq!((last.min, last.max), (3.0, 6.0));
    assert_eq!(spec().ring_at(0.7).max, 0.0);
}

// ---- the whole aim ---------------------------------------------------------------------------

fn fired(s: Solution) -> (Vec3, Option<f32>) {
    match s {
        Solution::Fire { direction, speed } => (direction, speed),
        Solution::NoSolution => panic!("no solution"),
    }
}

#[test]
fn a_ray_points_at_the_target_and_is_never_led() {
    let target = Vec3::new(4.0, 0.0, -20.0);
    let input = level_input(Some(foe_at(target, Vec3::new(9.0, 0.0, 0.0))));
    let s = AimSpec {
        prediction: 1.0,
        ..spec()
    };
    let (dir, speed) = fired(solve(&s, 0.0, Payload::Ray, &input));
    assert!((dir - target.normalize()).length() < 1e-4, "{dir:?}");
    assert_eq!(speed, None);
}

#[test]
fn a_flat_projectile_leads_a_moving_foe_by_the_blasts_ratio_and_a_still_ratio_does_not() {
    let target = Vec3::new(0.0, 0.0, -20.0);
    let input = level_input(Some(foe_at(target, Vec3::new(6.0, 0.0, 0.0))));
    let led = AimSpec {
        prediction: 1.0,
        ..spec()
    };
    let (dir, speed) = fired(solve(&led, 0.0, Payload::Flat { speed: 25.0 }, &input));
    assert!(dir.x > 0.05, "led towards the way he runs: {dir:?}");
    assert!((speed.unwrap() - 25.0).abs() < 1e-3);
    let (dir0, _) = fired(solve(&spec(), 0.0, Payload::Flat { speed: 25.0 }, &input));
    assert!(dir0.x.abs() < 1e-5, "ratio 0 is not led: {dir0:?}");
}

#[test]
fn a_foe_the_projectile_cannot_catch_gets_nothing_fired() {
    let input = level_input(Some(foe_at(
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::new(0.0, 0.0, -30.0),
    )));
    let s = AimSpec {
        prediction: 1.0,
        ..spec()
    };
    assert_eq!(
        solve(&s, 0.0, Payload::Flat { speed: 20.0 }, &input),
        Solution::NoSolution
    );
}

#[test]
fn a_lob_is_pitched_by_the_graph_and_the_speed_is_clamped_into_the_blasts_range() {
    let target = Vec3::new(0.0, 0.0, -30.0);
    let input = level_input(Some(foe_at(target, Vec3::ZERO)));
    let (dir, speed) = fired(solve(&spec(), 0.0, Payload::Lob { g: 30.0 }, &input));
    // The 45 degree default: the launch direction is 45 degrees up.
    assert!((dir.y - 45f32.to_radians().sin()).abs() < 1e-3, "{dir:?}");
    let unclamped = speed.unwrap();
    // A blast whose speed range is a constant 50 launches at 50 whatever the throw needs.
    let fixed = AimSpec {
        min_throw_velocity: 50.0,
        max_throw_velocity: 50.0,
        ..spec()
    };
    let (_, speed) = fired(solve(&fixed, 0.0, Payload::Lob { g: 30.0 }, &input));
    assert_eq!(speed, Some(50.0));
    assert!(unclamped < 50.0, "{unclamped}");
    // A pitch graph over the distance replaces the default: 30 degrees at 30 m.
    let graphed = AimSpec {
        pitch_graph: Some(AimGraph::constant(30.0)),
        ..spec()
    };
    let (dir, _) = fired(solve(&graphed, 0.0, Payload::Lob { g: 30.0 }, &input));
    assert!((dir.y - 30f32.to_radians().sin()).abs() < 1e-3, "{dir:?}");
}

#[test]
fn a_lob_never_pitches_beyond_81_degrees() {
    // A target 60 degrees up: 60 plus the 45 degree default would be 105; the pitch is 81.
    let target = Vec3::new(
        0.0,
        20.0 * 60f32.to_radians().sin(),
        -20.0 * 60f32.to_radians().cos(),
    );
    let input = level_input(Some(foe_at(target, Vec3::ZERO)));
    let s = AimSpec {
        decline_pitch: 90.0,
        decline_heading: 90.0,
        ..spec()
    };
    let (dir, _) = fired(solve(&s, 0.0, Payload::Lob { g: 30.0 }, &input));
    assert!(
        (dir.y.asin() - MAX_LOB_PITCH).abs() < 1e-3,
        "{}",
        dir.y.asin()
    );
}

#[test]
fn the_barrel_clamp_turns_a_shot_at_a_foe_behind_the_puppet_only_so_far() {
    let input = level_input(Some(foe_at(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO)));
    let (dir, _) = fired(solve(&spec(), 0.0, Payload::Ray, &input));
    let (heading, _) = heading_pitch(dir);
    assert!(
        (heading.abs() - 45f32.to_radians()).abs() < 1e-3,
        "{heading}"
    );
}

#[test]
fn a_shot_takes_the_shooters_speed_along_its_direction() {
    let ahead = Vec3::NEG_Z;
    for (shooter, speed) in [
        (Vec3::ZERO, 30.0),
        (Vec3::new(0.0, 0.0, -10.0), 40.0),
        (Vec3::new(0.0, 0.0, 10.0), 20.0),
        (Vec3::new(10.0, 0.0, 0.0), 30.0),
    ] {
        assert!((with_shooter_velocity(ahead, 30.0, shooter) - speed).abs() < 1e-5);
    }
}
