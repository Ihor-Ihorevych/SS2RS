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
