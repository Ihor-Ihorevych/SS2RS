use super::*;

/// A slab 4 long hinged at its end at (0, 10, 0), level towards -X.
fn slab() -> PlacedHull {
    PlacedHull {
        kind: HullKind::Box {
            half: Vec3::new(2.0, 0.15, 2.5),
        },
        position: Vec3::new(-2.0, 10.0, 0.0),
        rotation: Quat::IDENTITY,
        body: true,
        hinged: true,
    }
}

fn swing() -> Swing {
    Swing::new(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::Z,
        std::f32::consts::FRAC_PI_2,
        &slab(),
    )
    .unwrap()
}

#[test]
fn a_held_slab_stays_level_and_a_released_one_swings_down_to_the_limit() {
    let mut s = swing();
    assert!(!s.tick(1.0, 30.0));
    assert_eq!(s.angle(), 0.0);
    assert!(s.release());
    assert!(!s.release(), "only once");
    assert!(s.tick(0.1, 30.0));
    let early = s.angle();
    assert!(early > 0.01 && early < 0.2, "it starts gently: {early}");
    for _ in 0..120 {
        s.tick(1.0 / 60.0, 30.0);
    }
    assert!((s.angle() - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert!(!s.tick(0.1, 30.0), "it stops at the limit");
    // The slab hangs straight under the hinge.
    let hanging = s.carry(&slab());
    assert!(
        (hanging.position - Vec3::new(0.0, 8.0, 0.0)).length() < 1e-4,
        "{hanging:?}"
    );
    assert!(hanging.bounds().half_extents().y > 1.9);
    let end = s.motion().transform_point3(Vec3::new(-4.0, 10.0, 0.0));
    assert!((end - Vec3::new(0.0, 6.0, 0.0)).length() < 1e-4, "{end}");
}

/// The time to the limit is that of a physical pendulum: found here by integrating the energy
/// balance, which shares nothing with the stepper.
#[test]
fn the_swing_takes_a_pendulum_s_time() {
    let gravity = 30.0_f32;
    // k² about the hinge: the arm squared and the slab's own (4² + 0.3²) / 12.
    let k2 = 4.0 + (16.0 + 0.09) / 12.0;
    let mut expected = 0.0_f32;
    let steps = 200_000;
    for i in 0..steps {
        // Midpoint rule over the angle; the speed from the fall of the centre of mass.
        let a = (i as f32 + 0.5) / steps as f32 * std::f32::consts::FRAC_PI_2;
        let speed = (2.0 * gravity * 2.0 * a.sin() / k2).sqrt();
        expected += std::f32::consts::FRAC_PI_2 / steps as f32 / speed;
    }
    let mut s = swing();
    s.release();
    let mut time = 0.0;
    while s.angle() < s.limit {
        s.tick(1.0 / 60.0, gravity);
        time += 1.0 / 60.0;
        assert!(time < 5.0);
    }
    // The pendulum starts from rest, where the integral has its singularity: a few steps' room.
    assert!((time - expected).abs() < 0.08, "{time} against {expected}");
}

#[test]
fn two_swings_with_the_same_ticks_are_identical() {
    let run = || {
        let mut s = swing();
        s.release();
        (0..50)
            .map(|i| {
                s.tick(if i % 3 == 0 { 0.033 } else { 0.016 }, 30.0);
                s.angle().to_bits()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn a_hinge_gravity_does_not_turn_is_no_swing() {
    // The axis turned the other way: gravity holds the slab against its lower limit.
    assert!(Swing::new(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Z, 1.5, &slab()).is_none());
    // A turntable.
    assert!(Swing::new(Vec3::new(0.0, 10.0, 0.0), Vec3::Y, 1.5, &slab()).is_none());
}

#[test]
fn the_stick_stays_tied_to_the_slab_s_end_and_comes_to_hang_from_it() {
    // Tied at the slab's far end, leaning back to a foot below the hinge.
    let anchor = Vec3::new(-4.0, 10.0, 0.0);
    let middle = Vec3::new(-2.0, 8.0, 0.0);
    let brace = Brace::new(anchor, middle).unwrap();
    let mut s = swing();
    assert!(brace.motion(&s).abs_diff_eq(Mat4::IDENTITY, 1e-5));
    s.release();
    for _ in 0..200 {
        s.tick(1.0 / 60.0, 30.0);
    }
    let now_anchor = brace.motion(&s).transform_point3(anchor);
    assert!((now_anchor - s.motion().transform_point3(anchor)).length() < 1e-4);
    let now_middle = brace.motion(&s).transform_point3(middle);
    let down = (now_middle - now_anchor).normalize();
    assert!((down - Vec3::NEG_Y).length() < 1e-3, "{down}");
    assert!(((now_middle - now_anchor).length() - (middle - anchor).length()).abs() < 1e-4);
}

/// T09-267: a weight 10 m under its joint, shoved aside, swings back through the bottom and
/// comes to rest there; it stays on its sphere and never swings past its limit.
#[test]
fn a_shoved_pendulum_swings_back_and_comes_to_rest_under_its_joint() {
    let anchor = Vec3::new(0.0, 30.0, 0.0);
    let mut p = Pendulum::new(anchor, Vec3::new(0.0, 20.0, 0.0)).unwrap();
    assert!(!p.tick(1.0, 30.0), "nobody touched it: it hangs still");
    p.shove(Vec3::new(2.0, 0.0, 0.0), 1.0 / 60.0);
    assert!(p.awake());
    assert!(
        p.centre().x > 1.9 && p.centre().y > 20.0,
        "{:?}",
        p.centre()
    );
    let mut crossed = false;
    for _ in 0..(60 * 60) {
        p.tick(1.0 / 60.0, 30.0);
        crossed |= p.centre().x < 0.0;
        assert!(((p.centre() - anchor).length() - 10.0).abs() < 1e-3);
    }
    assert!(crossed, "it swings through the bottom");
    assert!(!p.awake(), "it comes to rest");
    assert!(p.centre().distance(Vec3::new(0.0, 20.0, 0.0)) < 0.05);

    // A shove far past its limit leaves it at the limit.
    p.shove(Vec3::new(100.0, 0.0, 0.0), 1.0 / 60.0);
    let down = (p.centre() - anchor).normalize().dot(Vec3::NEG_Y);
    assert!((down - PENDULUM_MAX_SWING.cos()).abs() < 1e-3, "{down}");
    // The hull and the model turn with it about the joint.
    assert!(
        p.motion()
            .transform_point3(Vec3::new(0.0, 20.0, 0.0))
            .distance(p.centre())
            < 1e-3
    );
}

#[test]
fn only_a_prop_below_its_joint_hangs() {
    assert!(Pendulum::new(Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0)).is_none());
    assert!(Pendulum::new(Vec3::ZERO, Vec3::new(0.0, -1.0, 0.0)).is_some());
    // A door hinged at its side, a little above its middle.
    assert!(Pendulum::new(Vec3::ZERO, Vec3::new(2.0, -0.5, 0.0)).is_none());
}

/// T09-146: hits that drive the slab into its stop leave no speed behind there: the next hit the
/// other way lifts it.
#[test]
fn hits_into_the_stop_are_not_stored_up() {
    let mut s = swing();
    s.release();
    for _ in 0..240 {
        s.tick(1.0 / 60.0, 30.0);
    }
    assert_eq!(s.angle(), s.limit);
    // Hanging, the end is under the hinge: a push along -X drives it on past the limit.
    let hanging = Vec3::new(0.0, 6.0, 0.0);
    for _ in 0..5 {
        s.kick(hanging, Vec3::X * 1500.0, 100.0);
        s.tick(1.0 / 60.0, 30.0);
    }
    assert_eq!(s.angle(), s.limit);
    s.kick(hanging, Vec3::X * -300.0, 100.0);
    assert!(s.tick(0.05, 30.0), "one hit lifts it");
    assert!(s.angle() < s.limit);
}

/// T09-146: a hit's impulse turns the slab about its hinge, up or down, between the two stops.
#[test]
fn a_hit_s_impulse_turns_the_slab_about_its_hinge() {
    let end = Vec3::new(-4.0, 10.0, 0.0);
    let gravity = 30.0;
    let after = |impulse: Vec3, from: f32| {
        let mut s = swing();
        s.release();
        while s.angle() < from {
            s.tick(1.0 / 60.0, gravity);
        }
        s.kick(end, impulse, 100.0);
        s.tick(0.1, gravity);
        s.angle()
    };
    let calm = after(Vec3::ZERO, 0.0);
    assert!(after(Vec3::NEG_Y * 500.0, 0.0) > calm + 0.05);
    let up = after(Vec3::Y * 500.0, 0.0);
    assert!((0.0..=calm).contains(&up), "level is a stop: {up}");
    assert!(after(Vec3::Y * 1500.0, 1.0) < 1.0, "knocked back up");
    // Along the hinge, or through it, a hit turns nothing.
    assert_eq!(after(Vec3::Z * 500.0, 0.0), calm);
    let mut s = swing();
    s.release();
    s.kick(s.pivot, Vec3::NEG_Y * 500.0, 100.0);
    s.tick(0.1, gravity);
    assert_eq!(s.angle(), calm);
    // At the lower limit an upward hit takes it off the stop again.
    for _ in 0..180 {
        s.tick(1.0 / 60.0, gravity);
    }
    s.kick(Vec3::new(0.0, 6.0, 0.0), Vec3::X * -1500.0, 100.0);
    assert!(s.tick(0.05, gravity));
    assert!(s.angle() < s.limit);
}

// ---- the body that hangs from a hinge (T09-915) ---------------------------------------------------

const G: f32 = 30.0;
const DT: f32 = 1.0 / 60.0;

fn bar(position: Vec3, half: Vec3) -> PlacedHull {
    PlacedHull {
        kind: HullKind::Box { half },
        position,
        rotation: Quat::IDENTITY,
        body: true,
        hinged: false,
    }
}

/// A box of 1 m on a side 5 m under a hinge along X at (0, 10, 0), 100 kilograms, 30 degrees to each side.
fn box_on_a_hinge() -> Swing {
    Swing::hung(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::X,
        -30f32.to_radians(),
        30f32.to_radians(),
        &[bar(Vec3::new(0.0, 5.0, 0.0), Vec3::splat(0.5))],
        100.0,
    )
    .unwrap()
}

/// The swing of `1_6_inside_temple` as its data has it, at (0, 20, 0): a plank 14 m under the hinge and
/// the two ropes and four rails of its mechanism; 625 kilograms.
fn rope_swing() -> (Swing, Vec<PlacedHull>) {
    let rope = |x: f32| PlacedHull {
        kind: HullKind::Capsule {
            half_length: 4.08,
            radius: 0.155,
        },
        position: Vec3::new(x, 15.7, 0.0),
        rotation: Quat::IDENTITY,
        body: true,
        hinged: false,
    };
    let rail = |x: f32, z: f32| PlacedHull {
        kind: HullKind::Capsule {
            half_length: 2.58,
            radius: 0.104,
        },
        position: Vec3::new(x, 8.4, z),
        rotation: Quat::from_rotation_x(0.2f32.copysign(-z)),
        body: true,
        hinged: false,
    };
    let hulls = vec![
        bar(Vec3::new(0.0, 5.7, 0.0), Vec3::new(2.29, 0.154, 2.58)),
        rope(-1.87),
        rope(1.87),
        rail(-1.87, 1.1),
        rail(1.87, 1.1),
        rail(-1.87, -1.1),
        rail(1.87, -1.1),
    ];
    let swing = Swing::hung(
        Vec3::new(0.0, 20.0, 0.0),
        Vec3::X,
        -30f32.to_radians(),
        30f32.to_radians(),
        &hulls,
        625.0,
    )
    .unwrap();
    (swing, hulls)
}

/// The first time after `from` seconds that the angle crosses zero upwards, stepping `s` on.
fn next_upward_crossing(s: &mut Swing, t: &mut f32) -> f32 {
    let mut before = s.angle();
    loop {
        s.tick(DT, G);
        *t += DT;
        if before < 0.0 && s.angle() >= 0.0 {
            return *t;
        }
        before = s.angle();
        assert!(*t < 120.0, "it never swings back");
    }
}

#[test]
fn a_body_on_a_hinge_hangs_still_and_swings_with_a_physical_pendulum_s_period() {
    let mut s = box_on_a_hinge();
    assert!(s.released(), "nothing holds it");
    assert!(
        !s.tick(10.0, G),
        "straight down is where gravity leaves no moment"
    );
    assert!(s.at_rest());
    // A small push: the period is 2 pi sqrt(k2 / (g d)) with the box's own moment (0.5² + 0.5²) / 3
    // and its distance 5 m, which this test does not share with the code.
    let k2 = 25.0 + 0.5 / 3.0;
    let period = 2.0 * std::f32::consts::PI * (k2 / (G * 5.0)).sqrt();
    s.kick(Vec3::new(0.0, 5.0, 0.0), Vec3::Z * -80.0, 100.0);
    assert!(s.rate().abs() > 0.0 && s.rate().abs() < 0.2, "{}", s.rate());
    let mut t = 0.0;
    // Start counting at the first upward crossing, end two crossings later.
    if s.rate() > 0.0 {
        // It goes up through zero first: let it come round.
        s.tick(period * 0.6, G);
        t += period * 0.6;
    }
    let first = next_upward_crossing(&mut s, &mut t);
    let second = next_upward_crossing(&mut s, &mut t);
    let measured = second - first;
    assert!(
        (measured - period).abs() < period * 0.03,
        "{measured} against {period}"
    );
}

#[test]
fn a_landing_off_the_axis_sets_it_swinging_the_way_the_weight_pushes() {
    let (mut s, hulls) = rope_swing();
    // A player of 100 kilograms comes down at 12 m/s on the plank 2 m to the +Z side of the line under the hinge.
    let feet = Vec3::new(0.0, 5.85, 2.0);
    s.land(feet, 100.0, 12.0);
    let rate = s.rate();
    assert!(rate > 0.0, "{rate}");
    // The moment is 2 m times 1200 kg m/s; the inertia is the body's and his: well under a hundredth of a
    // radian a second per hundred kilograms metre.
    assert!(
        rate < 0.1,
        "a 625 kilogram body 14 m under its hinge hardly stirs: {rate}"
    );
    s.set_load(Some((feet, 100.0)));
    s.tick(0.25, G);
    let moved = s.carried(feet, 0.0);
    assert!(moved.y < feet.y, "the side he stands on goes down: {moved}");
    let other = s.carried(Vec3::new(0.0, 5.85, -2.0), 0.0);
    assert!(other.y > 5.85, "the other side comes up: {other}");
    // The same from the other side goes the other way.
    let (mut t, _) = rope_swing();
    t.land(Vec3::new(0.0, 5.85, -2.0), 100.0, 12.0);
    assert!(
        (t.rate() + rate).abs() < 1e-6,
        "{} against {rate}",
        t.rate()
    );
    // Over the axis, or with no speed, no weight or from a body that is not hung, it turns nothing.
    for (point, mass, speed) in [
        (Vec3::new(0.0, 5.85, 0.0), 100.0, 12.0),
        (feet, 100.0, 0.0),
        (feet, 0.0, 12.0),
    ] {
        let (mut quiet, _) = rope_swing();
        quiet.land(point, mass, speed);
        assert_eq!(quiet.rate(), 0.0, "{point} {mass} {speed}");
    }
    assert!(hulls.len() == 7);
}

#[test]
fn a_body_on_a_hinge_never_passes_its_limits_and_stops_there_without_a_bounce() {
    let mut s = box_on_a_hinge();
    let (low, high) = (s.low(), s.limit);
    let mut most = (0.0f32, 0.0f32);
    for push in [1.0f32, -1.0] {
        for _ in 0..10 {
            // A hard push every time it comes round.
            s.kick(Vec3::new(0.0, 5.0, 0.0), Vec3::Z * (2500.0 * push), 100.0);
            for _ in 0..90 {
                s.tick(DT, G);
                assert!(
                    (low..=high).contains(&s.angle()),
                    "{} is outside {low}..{high}",
                    s.angle()
                );
                most = (most.0.min(s.angle()), most.1.max(s.angle()));
            }
        }
    }
    assert!(
        most.0 <= low + 1e-6 && most.1 >= high - 1e-6,
        "it was driven into both stops: {most:?}"
    );
    // At a stop the speed into it is gone.
    let mut s = box_on_a_hinge();
    for _ in 0..4 {
        s.kick(Vec3::new(0.0, 5.0, 0.0), Vec3::Z * -2000.0, 100.0);
    }
    for _ in 0..20 {
        s.tick(DT, G);
        if s.angle() >= high {
            assert!(s.rate() <= 0.0, "no speed into the stop: {}", s.rate());
        }
    }
}

#[test]
fn a_swing_a_landing_set_off_comes_to_rest_by_the_stand_in_damping() {
    let (mut s, _) = rope_swing();
    s.land(Vec3::new(0.0, 5.85, 2.3), 100.0, 17.0);
    let mut peak_early = 0.0f32;
    let mut peak_late = 0.0f32;
    let mut rested_at = None;
    for tick in 0..60 * 120 {
        s.tick(DT, G);
        s.settle();
        let t = tick as f32 * DT;
        if t < 5.0 {
            peak_early = peak_early.max(s.angle().abs());
        } else if (15.0..20.0).contains(&t) {
            peak_late = peak_late.max(s.angle().abs());
        }
        if s.at_rest() {
            rested_at = Some(t);
            break;
        }
    }
    assert!(peak_early > 0.01, "it did swing: {peak_early}");
    assert!(
        peak_late < peak_early * 0.5,
        "{peak_late} against {peak_early}"
    );
    let at = rested_at.expect("it comes to rest");
    assert!(at < 90.0, "after {at} s");
    // And stays there.
    assert!(!s.tick(5.0, G));
}

#[test]
fn what_stands_off_the_axis_holds_it_turned_and_it_swings_back_when_he_leaves() {
    let (mut s, _) = rope_swing();
    let feet = Vec3::new(0.0, 5.85, 2.0);
    s.set_load(Some((feet, 100.0)));
    assert!(s.loaded());
    for _ in 0..60 * 60 {
        s.tick(DT, G);
        s.settle();
        s.set_load(Some((s.carried(feet, 0.0), 100.0)));
    }
    // Moment 100 * 30 * 2 against 625 * 30 * (the body's centre 13.4 m under the hinge): about 0.025 radians.
    let held = s.angle();
    assert!(held > 0.01 && held < 0.06, "{held}");
    assert!(s.rate().abs() < 0.01, "it hangs there: {}", s.rate());
    assert!(!s.at_rest());
    s.set_load(None);
    for _ in 0..60 * 120 {
        s.tick(DT, G);
        s.settle();
    }
    assert!(s.at_rest(), "{} {}", s.angle(), s.rate());
    // A body at rest that is told to rest again has not moved.
    assert!(!s.rest());
}

#[test]
fn a_body_that_does_not_hang_is_refused() {
    let hull = |at: Vec3| [bar(at, Vec3::splat(0.5))];
    let on = |axis: Vec3, low: f32, high: f32, at: Vec3, mass: f32| {
        Swing::hung(Vec3::new(0.0, 10.0, 0.0), axis, low, high, &hull(at), mass)
    };
    let below = Vec3::new(0.0, 5.0, 0.0);
    assert!(on(Vec3::X, -0.5, 0.5, below, 100.0).is_some());
    assert!(
        on(Vec3::Y, -0.5, 0.5, below, 100.0).is_none(),
        "a hinge that stands up"
    );
    assert!(
        on(Vec3::X, 0.1, 0.5, below, 100.0).is_none(),
        "no room below level"
    );
    assert!(
        on(Vec3::X, -0.5, 0.0, below, 100.0).is_none(),
        "no room above it"
    );
    assert!(on(Vec3::X, -0.5, f32::NAN, below, 100.0).is_none());
    assert!(on(Vec3::X, -0.5, 0.5, below, 0.0).is_none(), "no mass");
    assert!(
        on(Vec3::X, -0.5, 0.5, Vec3::new(0.0, 5.0, 3.0), 100.0).is_none(),
        "hung aside, a door and not a swing"
    );
    assert!(
        on(Vec3::X, -0.5, 0.5, Vec3::new(0.0, 12.0, 0.0), 100.0).is_none(),
        "over the hinge"
    );
    assert!(Swing::hung(Vec3::ZERO, Vec3::X, -0.5, 0.5, &[], 100.0).is_none());
}

#[test]
fn a_body_that_stands_on_it_goes_with_it_about_the_hinge() {
    let (mut s, hulls) = rope_swing();
    s.land(Vec3::new(0.0, 5.85, 2.3), 100.0, 17.0);
    let feet = Vec3::new(0.3, 5.85, 1.0);
    let mut at = feet;
    let mut then = 0.0;
    for _ in 0..180 {
        s.tick(DT, G);
        at = s.carried(at, then);
        then = s.angle();
    }
    // Where the plank's own point went.
    let plank = PlacedHull {
        position: feet,
        ..hulls[0]
    };
    let moved = s.carry(&plank).position;
    assert!((moved - at).length() < 1e-3, "{moved} against {at}");
    assert!(then.abs() > 0.001, "it did turn");
}
