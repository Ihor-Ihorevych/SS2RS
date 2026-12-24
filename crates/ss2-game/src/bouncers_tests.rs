use ss2_core::math::{Mat4, Vec3};
use ss2_sim::EntityId;

use super::*;
use ss2_physics::controller::AirControl;

fn pad(direction: Vec3, speed: f32) -> Bouncer {
    Bouncer::new(1, [2.0, 0.5, 2.0], Mat4::IDENTITY, direction, speed)
}

#[test]
fn a_plain_pad_sets_the_velocity_whatever_came_in() {
    // The spec's test vector: speed 30 up, the toucher falling and drifting.
    let b = pad(Vec3::Y, 30.0);
    assert_eq!(
        b.exit_velocity(Vec3::Y, Vec3::new(5.0, -12.0, 3.0)),
        Vec3::new(0.0, 30.0, 0.0)
    );
}

#[test]
fn the_cap_scales_the_exit_velocity_down() {
    let mut b = pad(Vec3::Y, 30.0);
    b.max_exit = 20.0;
    assert_eq!(
        b.exit_velocity(Vec3::Y, Vec3::new(5.0, -12.0, 3.0)),
        Vec3::new(0.0, 20.0, 0.0)
    );
}

#[test]
fn a_normal_multiplier_gives_back_what_came_in_along_the_direction() {
    // The spec's test vector of the one pad with 0.6.
    let mut b = pad(Vec3::Y, 30.0);
    b.normal = 0.6;
    b.max_exit = 200.0;
    let out = b.exit_velocity(Vec3::Y, Vec3::new(0.0, -10.0, 0.0));
    assert!((out - Vec3::new(0.0, 36.0, 0.0)).length() < 1e-4, "{out}");
}

#[test]
fn a_parallel_multiplier_keeps_the_sideways_part() {
    let mut b = pad(Vec3::Y, 10.0);
    b.parallel = 0.5;
    let out = b.exit_velocity(Vec3::Y, Vec3::new(4.0, -3.0, 2.0));
    assert!((out - Vec3::new(2.0, 10.0, 1.0)).length() < 1e-4, "{out}");
}

#[test]
fn a_direction_of_no_length_throws_nowhere() {
    let b = pad(Vec3::ZERO, 30.0);
    assert_eq!(
        b.exit_velocity(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)),
        Vec3::ZERO
    );
}

#[test]
fn the_same_entity_is_let_be_for_a_tenth_of_a_second() {
    let mut b = pad(Vec3::Y, 30.0);
    let (a, other) = (EntityId::new(1, 0), EntityId::new(2, 0));
    assert!(b.throw(a, 1.0));
    assert!(!b.throw(a, 1.05), "the same one again");
    assert!(b.throw(other, 1.05), "another one");
    assert!(b.throw(a, 1.2), "after the period");
}

#[test]
fn a_pad_without_a_hull_touches_nothing() {
    let mut b = pad(Vec3::Y, 30.0);
    let toucher = Toucher::point(EntityId::new(1, 0), Vec3::new(0.0, 0.1, 0.0), true);
    assert!(b.touches(Mat4::IDENTITY, &toucher));
    b.active = false;
    assert!(!b.touches(Mat4::IDENTITY, &toucher));
}

#[test]
fn a_pad_with_nothing_said_hands_over_the_ordinary_window() {
    let air = pad(Vec3::Y, 30.0).thrown_air_control();
    assert_eq!(
        air,
        AirControl {
            period: 0.5,
            factor: 0.5,
            velocity_multiplier: 1.0
        }
    );
}

#[test]
fn a_stray_velocity_multiplier_of_a_pad_counts_as_one() {
    for stray in [f32::INFINITY, 1.28e32, -3.0] {
        let mut b = pad(Vec3::Y, 30.0);
        b.air_control = AirControl {
            period: 10_000.0,
            factor: 1.0,
            velocity_multiplier: stray,
        };
        let air = b.thrown_air_control();
        assert_eq!(air.velocity_multiplier, 1.0, "{stray}");
        assert_eq!((air.period, air.factor), (10_000.0, 1.0));
    }
    // A real one is kept, a tiny one too (the data's denormal means "nothing").
    let mut b = pad(Vec3::Y, 30.0);
    b.air_control.velocity_multiplier = 1.5;
    assert_eq!(b.thrown_air_control().velocity_multiplier, 1.5);
    b.air_control.velocity_multiplier = 0.0;
    assert_eq!(b.thrown_air_control().velocity_multiplier, 0.0);
}

/// T09-817: the NaN pad of `2_1_swamp` hands over a wished speed of 0.
#[test]
fn a_nan_velocity_multiplier_of_a_pad_counts_as_none() {
    let mut b = pad(Vec3::Y, 30.0);
    b.air_control.velocity_multiplier = f32::NAN;
    assert_eq!(b.thrown_air_control().velocity_multiplier, 0.0);
}

/// T09-566: a quick save from before a pad carried an air-control window has none of its numbers:
/// it loads, and the pad hands over the ordinary window (0.5 s, 0.5, speed times 1).
#[test]
fn a_saved_pad_without_its_air_window_loads_with_the_ordinary_one() {
    let bytes = rmp_serde::to_vec_named(&pad(Vec3::Y, 10.0)).expect("encodes");
    let mut whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).expect("reads back");
    let rmpv::Value::Map(pairs) = &mut whole else {
        panic!("a pad is a map");
    };
    let before = pairs.len();
    pairs.retain(|(key, _)| key.as_str() != Some("air_control"));
    assert_eq!(pairs.len(), before - 1, "the field was there");
    let mut older = Vec::new();
    rmpv::encode::write_value(&mut older, &whole).expect("encodes");
    let loaded: Bouncer = rmp_serde::from_slice(&older).expect("an older save loads");
    assert_eq!(loaded, pad(Vec3::Y, 10.0));
    assert_eq!(loaded.air_control, AirControl::default());
}

#[test]
fn a_turned_pad_meets_a_box_only_within_its_own_edges() {
    // T09-253: a square 2 m pad turned by 45 degrees: its corner points along x, its side does
    // not reach the diagonal that the box of the world's axes round it would.
    let pad = Bouncer::new(1, [2.0, 0.5, 2.0], Mat4::IDENTITY, Vec3::Y, 10.0);
    let turned = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
    let touches = |at: Vec3| pad.touches_box(turned, at - Vec3::splat(0.1), at + Vec3::splat(0.1));
    assert!(touches(Vec3::new(1.3, 0.0, 0.0)));
    assert!(!touches(Vec3::new(1.0, 0.0, 1.0)));
}
