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
        joint: None,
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
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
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
    // Aside, the deceleration is only for no key: turning round takes the acceleration (T09-895).
    let v = jets(
        &hover,
        Vec3::new(10.0, 0.0, 0.0),
        0.0,
        (0.0, -1.0),
        (20.0, 12.0, 12.0),
        (30.0, 15.0),
        0.1,
    );
    assert!((v.x - 9.0).abs() < 1e-4, "{v}");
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

/// T09-895: a craft that nobody rides and that stops itself is given its own deceleration, and stops with it.
#[test]
fn an_unmanned_craft_still_stops_with_the_deceleration() {
    let mut v = Vec3::new(0.0, 0.0, -20.0);
    let (mut way, mut time) = (0.0, 0.0);
    while v.length() > 0.0 && time < 5.0 {
        v = jets(
            &fighter(),
            v,
            0.0,
            (0.0, 0.0),
            (20.0, 12.0, 12.0),
            (30.0, 15.0),
            DT,
        );
        way -= v.z * DT;
        time += DT;
    }
    // From 20 m/s with 15 m/s2: 1.33 s and 13.3 m, twice a ridden craft's.
    assert!((time - 4.0 / 3.0).abs() < 0.03, "{time}");
    assert!((way - 13.33).abs() < 0.4, "{way}");
}

/// T09-895: the keys are turned by the look and shared out on the craft's axes.
#[test]
fn the_keys_go_where_the_player_looks() {
    let near =
        |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-5 && (b - d).abs() < 1e-5;
    let quarter = std::f32::consts::FRAC_PI_2;
    // Looking where the craft points, a key is its own axis.
    assert!(near(asked(0.0, Vec3::Z), (1.0, 0.0)));
    assert!(near(asked(0.0, Vec3::X), (0.0, 1.0)));
    // Looking a quarter turn to its left, forward is to its left and right is ahead.
    assert!(near(asked(quarter, Vec3::Z), (0.0, -1.0)));
    assert!(near(asked(quarter, Vec3::X), (1.0, 0.0)));
    // Both keys are no longer than one, and a stick half pushed stays half.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert!(near(asked(0.0, Vec3::new(1.0, 0.0, 1.0)), (half, half)));
    assert!(near(asked(0.0, Vec3::new(0.0, 0.0, 0.5)), (0.5, 0.0)));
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
    // T09-435: an older save has no range and no joint: the old bump stops and the old tilt.
    assert_eq!(s.range, Range::default());
    #[derive(serde::Serialize)]
    struct OlderHover {
        spring: f32,
    }
    let bytes = rmp_serde::to_vec_named(&OlderHover { spring: 50.0 }).expect("encodes");
    let h: Hover = rmp_serde::from_slice(&bytes).expect("an older profile loads");
    assert!(h.spring == 50.0 && h.joint.is_none());
}

/// The hover fighter's joint: 0.39 m up the model, two rays of 1 m 1.25 m ahead and behind it.
fn fighter_joint() -> Joint {
    Joint {
        at: Vec3::new(0.0, 0.39, -0.77),
        rays: [
            crate::hover_joint::Ray {
                offset: -1.25,
                length: 1.0,
            },
            crate::hover_joint::Ray {
                offset: 1.25,
                length: 1.0,
            },
        ],
        max_tilt: 60f32.to_radians(),
        front: Vec3::Z,
        inertia: None,
        centre: None,
    }
}

#[test]
fn the_spring_rests_where_the_rays_carry_the_craft_against_gravity() {
    let hover = Hover {
        joint: Some(fighter_joint()),
        ..fighter()
    };
    // Two rays of 1 m, the joint 0.39 m up: the sag is g / (2 k) = 0.098 m below the unsqueezed
    // height of 0.61 m.
    let range = hover.range(0.0, -9.8);
    assert!((range.rest - (0.61 - 0.098)).abs() < 1e-3, "{range:?}");
    assert!((range.low + 0.39).abs() < 1e-5 && (range.high - 0.61).abs() < 1e-5);
    // A weaker spring sags more.
    let soft = Hover {
        spring: 30.0,
        ..hover
    };
    assert!(soft.range(0.0, -9.8).rest < range.rest - 0.05);
    // A model origin above its body counts from the body.
    assert!((hover.range(0.2, -9.8).rest - (range.rest - 0.2)).abs() < 1e-5);
    // No joint: the old bump stops about the body.
    assert_eq!(fighter().range(0.0, -9.8), Range::default());
}

#[test]
fn a_mounted_craft_rises_to_its_rest_height_and_stays_there() {
    let hover = Hover {
        joint: Some(fighter_joint()),
        ..fighter()
    };
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    assert_eq!(s.offset, 0.0);
    for _ in 0..600 {
        s.settle(&hover, &standing(), -9.8, DT);
    }
    assert!(
        (s.offset - s.range.rest).abs() < 0.01 && s.range.rest > 0.4,
        "{s:?}"
    );
    assert!(s.speed.abs() < 0.05);
}

#[test]
fn the_tilt_follows_the_ground_under_the_two_rays() {
    let joint = fighter_joint();
    let origin = Vec3::new(0.0, 0.5, 0.0);
    // Facing -z (yaw 0): the front ray is at z = -0.77 - 1.25, the back one at +0.48.
    let starts = joint.starts(origin, 0.0);
    assert!(starts[0].z < starts[1].z && (starts[0].y - 0.89).abs() < 1e-5);
    // Flat ground under both: level.
    let flat = joint.incline(0.0, starts, [Some(0.0), Some(0.0)]);
    assert_eq!(flat, Vec3::ZERO);
    // Ground 0.5 m higher at the front than at the back, 2.5 m apart: a rise of about 11 degrees
    // ahead, so the nose goes up and the normal leans back (+z).
    let up = joint.incline(0.0, starts, [Some(0.5), Some(0.0)]);
    assert!(up.z > 0.15 && up.x.abs() < 1e-5, "{up}");
    assert!((up.y.acos() - (0.5f32 / 2.5).atan()).abs() < 1e-4, "{up}");
    // The other way round.
    let down = joint.incline(0.0, starts, [Some(0.0), Some(0.5)]);
    assert!(down.z < -0.15, "{down}");
    // Turned a quarter, the pitch is about the other axis (the front is -x at yaw 90 degrees).
    let quarter = std::f32::consts::FRAC_PI_2;
    let starts = joint.starts(origin, quarter);
    let turned = joint.incline(quarter, starts, [Some(0.5), Some(0.0)]);
    assert!(turned.x > 0.15 && turned.z.abs() < 1e-4, "{turned}");
    // A slope the side lies on does not roll it: both rays are on the same height.
    assert_eq!(
        joint.incline(0.0, joint.starts(origin, 0.0), [Some(0.3), Some(0.3)]),
        Vec3::ZERO
    );
    // A wall is held to the joint's steepest tilt.
    let wall = joint.incline(0.0, joint.starts(origin, 0.0), [Some(50.0), Some(0.0)]);
    assert!((wall.y.acos() - 60f32.to_radians()).abs() < 1e-3, "{wall}");
    // No ground under either ray: level.
    assert_eq!(
        joint.incline(0.0, joint.starts(origin, 0.0), [None, None]),
        Vec3::ZERO
    );
    // A ray that meets nothing counts as unsqueezed: the end dips.
    let edge = joint.incline(0.0, joint.starts(origin, 0.0), [None, Some(-0.4)]);
    assert!(edge.z.abs() > 0.05, "{edge}");
}

#[test]
fn the_jets_push_along_the_crafts_own_heading() {
    let hover = fighter();
    // The craft is turned a quarter to the left of the way it was going (yaw 90 degrees: it
    // faces -x): the forward key sends it -x, whatever the view.
    let quarter = std::f32::consts::FRAC_PI_2;
    let v = jets(
        &hover,
        Vec3::ZERO,
        quarter,
        (1.0, 0.0),
        (20.0, 12.0, 12.0),
        (200.0, 15.0),
        0.1,
    );
    assert!(v.x < -1.0 && v.z.abs() < 1e-3, "{v}");
}

/// Settle a craft on the rays for `seconds` over ground at the given heights under its rays.
fn float(s: &mut Suspension, hover: &Hover, ground: [Option<f32>; 2], seconds: f32) {
    let joint = hover.joint.expect("a joint");
    for _ in 0..(seconds / DT) as usize {
        s.float_on_rays(hover, &joint, ground, (0.0, 0.0), -9.8, DT);
    }
}

fn on_rays() -> Hover {
    Hover {
        joint: Some(fighter_joint()),
        ..fighter()
    }
}

#[test]
fn the_damper_is_the_damping_coefficient_times_the_spring() {
    assert!((fighter().damper() - 5.0).abs() < 1e-6);
}

#[test]
fn rays_on_flat_ground_hold_the_craft_at_its_rest_height_and_level() {
    let hover = on_rays();
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 6.0);
    assert!((s.offset - s.range.rest).abs() < 0.01, "{s:?}");
    assert!(s.pitch.abs() < 1e-3 && s.speed.abs() < 0.02, "{s:?}");
    assert!(s.floats_on_rays());
}

#[test]
fn a_ray_that_meets_nothing_lets_its_end_fall() {
    let hover = on_rays();
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 4.0);
    // The ray at the negative offset loses the ground (a ledge): that end drops, the other holds.
    float(&mut s, &hover, [None, Some(0.0)], 0.3);
    assert!(s.pitch > 0.05, "the other end rises, this one falls: {s:?}");
    // With no ground under either ray the craft falls and nothing holds it up.
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 4.0);
    let before = s.origin_y.unwrap();
    float(&mut s, &hover, [None, None], 0.1);
    assert!(s.speed < -0.5 && s.origin_y.unwrap() < before, "{s:?}");
}

#[test]
fn the_spring_does_not_push_a_craft_that_is_in_the_air() {
    let hover = on_rays();
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 4.0);
    // Thrown up 5 m/s with its body (10 m up), no ray reaching ground: gravity alone acts.
    s.origin_y = Some(10.2);
    s.speed = 5.0;
    let joint = hover.joint.unwrap();
    for _ in 0..6 {
        s.float_on_rays(&hover, &joint, [None, None], (10.0, 0.2), -9.8, DT);
    }
    assert!((s.speed - (5.0 - 9.8 * 0.1)).abs() < 0.05, "{s:?}");
    // It comes down onto the spring, bobs and settles at the rest height again.
    s.origin_y = Some(1.5);
    s.speed = 0.0;
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 8.0);
    assert!((s.offset - s.range.rest).abs() < 0.02, "{s:?}");
}

#[test]
fn a_slope_pitches_the_craft_and_the_pitch_is_held_to_the_joints_limit() {
    let hover = on_rays();
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    // Ground 0.3 m higher under the ray at the negative offset.
    float(&mut s, &hover, [Some(0.3), Some(0.0)], 6.0);
    assert!(s.pitch < -0.05 && s.pitch > -0.3, "{s:?}");
    s.follow_pitch(&hover.joint.unwrap(), 0.0);
    assert!(s.normal.z > 0.05, "leans like the ground: {}", s.normal);
    // A craft shoved over is held at the steepest tilt.
    s.pitch = 5.0;
    s.pitch_speed = 3.0;
    float(&mut s, &hover, [Some(0.0), Some(0.0)], 0.05);
    assert!(s.pitch <= 60f32.to_radians() + 1e-4, "{s:?}");
}

/// T09-796: the point the body turns about stays still while the model pitches and banks.
#[test]
fn the_mass_centre_stays_still_as_the_model_pitches_and_banks() {
    let joint = Joint {
        centre: Some(Vec3::new(0.0, 0.92, -0.75)),
        ..fighter_joint()
    };
    let yaw = 0.7;
    let origin = Vec3::new(3.0, 1.0, -2.0);
    let turned = Quat::from_rotation_y(yaw);
    let held = origin + turned * joint.pivot();
    let tilted = Quat::from_rotation_x(0.4) * turned * Quat::from_rotation_z(0.25);
    let drawn = origin + joint.shift(yaw, tilted);
    assert!((drawn + tilted * joint.pivot() - held).length() < 1e-5);
    assert!(joint.shift(yaw, tilted).length() > 0.1);
    assert!(joint.shift(yaw, turned).length() < 1e-6);
    // Without shapes it turns about the joint's place.
    assert_eq!(fighter_joint().pivot(), fighter_joint().at);
}

/// T09-796: the bank is steered only while a ray touches ground.
#[test]
fn a_craft_with_no_ray_on_the_ground_is_loose_and_keeps_its_bank_s_speed() {
    let hover = on_rays();
    let mut s = Suspension::fresh(&hover, 0.0, -9.8);
    float(&mut s, &hover, [Some(0.0); 2], DT);
    assert!(!s.loose);
    float(&mut s, &hover, [None, Some(0.0)], DT);
    assert!(!s.loose, "one ray still holds it");
    float(&mut s, &hover, [None, None], DT);
    assert!(s.loose);
    let lean = crate::rides::Lean {
        max: 0.26,
        speed: 1.0,
        accel: 17.0,
    };
    let (bank, speed) = lean.step((0.1, 0.5), None, 1.0, 0.1);
    assert!((bank - 0.15).abs() < 1e-6 && speed == 0.5);
    assert_eq!(lean.step((0.99, 0.5), None, 1.0, 0.1), (1.0, 0.0));
    // On the ground again the motor takes it back towards level.
    assert!(lean.step((0.1, 0.0), Some(0.0), 1.0, 0.1).0 < 0.1);
}

#[test]
fn an_older_save_floats_from_where_it_was() {
    let hover = on_rays();
    let mut s = Suspension {
        offset: 0.3,
        ..Suspension::fresh(&hover, 0.0, -9.8)
    };
    assert!(!s.floats_on_rays() && (s.origin_height(1.0, 0.2) - 1.5).abs() < 1e-6);
    s.float_on_rays(
        &hover,
        &hover.joint.unwrap(),
        [Some(0.0); 2],
        (1.0, 0.2),
        -9.8,
        DT,
    );
    assert!(s.floats_on_rays());
}
