use ss2_core::math::Vec3;

use super::*;

fn fighter() -> Hover {
    Hover {
        spring: 50.0,
        damping: 0.1,
        min_jump_period: 0.5,
        jump_slope_cos: 70f32.to_radians().cos(),
        jump: (5.0, 10.0),
        side: (50.0, 50.0),
    }
}

const DT: f32 = 1.0 / 60.0;

/// A body that stands still on the ground.
fn standing() -> BodyStep {
    BodyStep {
        before: (0.0, 0.0),
        after: (0.0, 0.0),
        grounded: (true, true),
    }
}

#[test]
fn a_landing_squeezes_the_spring_and_it_bobs_and_settles() {
    let hover = fighter();
    let mut s = Suspension::default();
    // Falls at 8 m/s onto the floor: the body stops, the model goes on down.
    s.settle(
        &hover,
        &BodyStep {
            before: (0.1, -8.0),
            after: (0.0, 0.0),
            grounded: (false, true),
        },
        -9.8,
        DT,
    );
    assert!(s.offset < 0.0 || s.speed < -1.0, "{s:?}");
    let (mut low, mut high) = (0.0f32, 0.0f32);
    let mut crossed = 0;
    let mut last = s.offset;
    for _ in 0..600 {
        s.settle(&hover, &standing(), -9.8, DT);
        low = low.min(s.offset);
        high = high.max(s.offset);
        if (s.offset > 0.0) != (last > 0.0) {
            crossed += 1;
        }
        last = s.offset;
    }
    assert!(low >= -MAX_SQUEEZE - 1e-4, "{low}");
    assert!(high > 0.01, "it bobs back above its place: {high}");
    assert!(crossed >= 2, "it bobs more than once: {crossed}");
    assert!(
        s.offset.abs() < 0.02 && s.speed.abs() < 0.1,
        "settled: {s:?}"
    );
}

#[test]
fn the_body_in_the_air_or_on_flat_ground_does_not_move_the_model() {
    let hover = fighter();
    let mut s = Suspension::default();
    s.settle(&hover, &standing(), -9.8, DT);
    assert_eq!(s.offset, 0.0);
    s.settle(
        &hover,
        &BodyStep {
            before: (3.0, 2.0),
            after: (3.0 + 2.0 * DT, 2.0 - 9.8 * DT),
            grounded: (false, false),
        },
        -9.8,
        DT,
    );
    assert_eq!(s.offset, 0.0);
}

#[test]
fn a_step_up_is_followed_smoothly() {
    let hover = fighter();
    let mut s = Suspension::default();
    s.settle(
        &hover,
        &BodyStep {
            before: (0.0, 0.0),
            after: (0.15, 0.0),
            grounded: (true, true),
        },
        -9.8,
        DT,
    );
    assert!((s.offset + 0.15).abs() < 0.02, "{}", s.offset);
    for _ in 0..300 {
        s.settle(&hover, &standing(), -9.8, DT);
    }
    assert!(s.offset.abs() < 0.02);
}

#[test]
fn a_jump_needs_the_ground_the_period_and_a_gentle_slope() {
    let hover = fighter();
    let mut s = Suspension::fresh(&hover);
    // In the air: nothing.
    assert!(s.jump(&hover, true, false, Vec3::Y, 0.0, DT).is_none());
    // Key not held: nothing.
    assert!(s.jump(&hover, false, true, Vec3::Y, 0.0, DT).is_none());
    // Standing still: the least jump, straight up.
    let kick = s.jump(&hover, true, true, Vec3::Y, 0.0, DT).unwrap();
    assert!((kick - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-4, "{kick}");
    // Not again at once.
    assert!(s.jump(&hover, true, true, Vec3::Y, 1.0, DT).is_none());
    for _ in 0..28 {
        assert!(s.jump(&hover, true, true, Vec3::Y, 1.0, DT).is_none());
    }
    // After the period, at full speed the full jump, along the ground's normal.
    let normal = Vec3::new(0.5, 1.0, 0.0).normalize();
    for _ in 0..4 {
        let _ = s.jump(&hover, false, true, normal, 1.0, DT);
    }
    let kick = s.jump(&hover, true, true, normal, 1.0, DT).unwrap();
    assert!((kick - normal * 10.0).length() < 1e-3, "{kick}");
    // A wall of a slope is no ground to jump from.
    s.since_jump = 5.0;
    let steep = Vec3::new(1.0, 0.2, 0.0).normalize();
    assert!(s.jump(&hover, true, true, steep, 1.0, DT).is_none());
}

#[test]
fn the_jets_speed_the_front_and_the_side_by_their_own_numbers() {
    let hover = Hover {
        side: (10.0, 20.0),
        ..fighter()
    };
    // View along -z: forward is -z, right is +x.
    let v = jets(
        &hover,
        Vec3::ZERO,
        0.0,
        (1.0, 1.0),
        (20.0, 12.0, 12.0),
        (30.0, 15.0),
        0.1,
    );
    assert!((v.z + 3.0).abs() < 1e-4 && (v.x - 1.0).abs() < 1e-4, "{v}");
    // Braking from full speed uses the decelerations.
    let v = jets(
        &hover,
        Vec3::new(10.0, 0.0, -20.0),
        0.0,
        (0.0, 0.0),
        (20.0, 12.0, 12.0),
        (30.0, 15.0),
        0.1,
    );
    assert!((v.z + 18.5).abs() < 1e-4 && (v.x - 8.0).abs() < 1e-4, "{v}");
    // It does not overshoot, and keeps its vertical speed.
    let v = jets(
        &hover,
        Vec3::new(0.0, 4.0, 0.0),
        0.0,
        (1.0, 0.0),
        (20.0, 12.0, 12.0),
        (30.0, 15.0),
        10.0,
    );
    assert!((v.z + 20.0).abs() < 1e-4 && (v.y - 4.0).abs() < 1e-6);
}

#[test]
fn the_model_tilts_to_the_ground_and_levels_in_the_air() {
    let mut s = Suspension::default();
    assert_eq!(s.level(), Quat::IDENTITY);
    s.ground = Vec3::new(0.3, 1.0, 0.0).normalize();
    for _ in 0..120 {
        s.tilt(false, DT);
    }
    assert!((s.normal - s.ground).length() < 0.02, "{}", s.normal);
    assert!((s.level() * Vec3::Y - s.ground).length() < 0.03);
    for _ in 0..240 {
        s.tilt(true, DT);
    }
    assert!(s.is_idle() || (s.normal - Vec3::Y).length() < 0.01);
}

#[test]
fn a_save_without_the_suspension_still_loads() {
    #[derive(serde::Serialize)]
    struct Older {
        offset: f32,
    }
    let bytes = rmp_serde::to_vec_named(&Older { offset: 0.1 }).expect("encodes");
    let s: Suspension = rmp_serde::from_slice(&bytes).expect("an older save loads");
    assert_eq!(s.offset, 0.1);
    assert_eq!(s.since_jump, 0.0);
}
