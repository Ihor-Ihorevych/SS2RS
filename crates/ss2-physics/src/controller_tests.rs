//! Tests of the provisional walking controller on small hand-built worlds.

use super::*;
use crate::query::QueryWorld;
use crate::spatial::TriMesh;
use ss2_core::math::Quat;

const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);
const DT: f32 = 1.0 / 60.0;

/// Axis-aligned boxes as one static world.
fn world(boxes: &[(Vec3, Vec3)]) -> QueryWorld {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (min, max) in boxes {
        let base = u32::try_from(vertices.len()).unwrap();
        for i in 0..8u32 {
            vertices.push(Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            ));
        }
        let faces: [[u32; 4]; 6] = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        for [a, b, c, d] in faces {
            indices.extend([a, b, c, a, c, d].map(|i| base + i));
        }
    }
    let mesh = TriMesh::new(&vertices, &indices).unwrap();
    let mut w = QueryWorld::new();
    let n = mesh.triangle_count();
    w.set_static(mesh, vec![crate::query::PhysMaterialId(0); n])
        .unwrap();
    w
}

/// A 100 m floor with its top at y = 0.
fn floor() -> (Vec3, Vec3) {
    (Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))
}

fn run(w: &QueryWorld, walker: &mut Walker, input: &WalkInput, seconds: f32) -> Vec<Vec3> {
    let cfg = WalkConfig::PROVISIONAL;
    let mut trace = Vec::new();
    for _ in 0..(seconds / DT).round() as usize {
        walker.step(w, &cfg, GRAVITY, input, DT);
        trace.push(walker.position);
    }
    trace
}

fn forward() -> WalkInput {
    WalkInput {
        wish: Vec2::new(0.0, 1.0),
        yaw: 0.0,
        jump: false,
        crouch: false,
        sprint: false,
        speed_multiplier: 1.0,
        jump_multiplier: 1.0,
        ..WalkInput::default()
    }
}

fn idle() -> WalkInput {
    WalkInput {
        wish: Vec2::ZERO,
        yaw: 0.0,
        jump: false,
        crouch: false,
        sprint: false,
        speed_multiplier: 1.0,
        jump_multiplier: 1.0,
        ..WalkInput::default()
    }
}

#[test]
fn a_walker_on_the_floor_stands_still() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 2.0);
    assert!(p.grounded);
    assert!(p.position.y.abs() < 0.02, "{}", p.position);
    assert!(p.position.x.abs() < 1e-4 && p.position.z.abs() < 1e-4);
}

#[test]
fn a_walker_falls_and_lands() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::new(0.0, 5.0, 0.0));
    run(&w, &mut p, &idle(), 0.2);
    assert!(!p.grounded && p.position.y < 5.0 && p.position.y > 0.5);
    run(&w, &mut p, &idle(), 1.5);
    assert!(p.grounded);
    assert!(p.position.y.abs() < 0.02, "{}", p.position);
    assert_eq!(p.velocity.y, 0.0);
}

#[test]
fn walking_forward_goes_down_minus_z_at_about_the_set_speed_and_yaw_turns_it() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &forward(), 1.0);
    let moved = -p.position.z;
    assert!(
        moved > cfg.speed * 0.85 && moved < cfg.speed * 1.01,
        "{moved}"
    );
    assert!(p.position.x.abs() < 1e-3);
    // Yaw +90 degrees (counter-clockwise seen from above) turns "forward" to -X.
    let mut p = Walker::new(Vec3::ZERO);
    let turned = WalkInput {
        yaw: std::f32::consts::FRAC_PI_2,
        ..forward()
    };
    run(&w, &mut p, &turned, 1.0);
    assert!(p.position.x < -cfg.speed * 0.85, "{}", p.position);
    // Letting go stops the walker within a short distance.
    let before = p.position;
    run(&w, &mut p, &idle(), 1.0);
    assert!(p.velocity.length() < 1e-3);
    assert!((p.position - before).length() < 2.0);
}

#[test]
fn a_wall_stops_the_walker() {
    let wall = (Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0));
    let w = world(&[floor(), wall]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    let trace = run(&w, &mut p, &forward(), 3.0);
    for pos in trace {
        assert!(pos.z > -3.0 + cfg.radius - 0.02, "{pos}");
    }
    assert!(p.grounded);
}

#[test]
fn a_walker_slides_along_a_wall_it_meets_at_an_angle() {
    let wall = (Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0));
    let w = world(&[floor(), wall]);
    let mut p = Walker::new(Vec3::ZERO);
    let diagonal = WalkInput {
        wish: Vec2::new(1.0, 1.0).normalize(),
        ..forward()
    };
    run(&w, &mut p, &diagonal, 2.0);
    // Half the speed along the wall for two seconds, less the start-up: well over 0.3 x speed.
    let speed = WalkConfig::PROVISIONAL.speed;
    assert!(p.position.x > 0.3 * speed, "slid along +X: {}", p.position);
}

/// A ledge `height` high from z = -3 on, and how a walker going at it for `seconds` did: the
/// auto-jumps it made and the eye's largest rise in one tick while on the ground.
fn at_a_ledge(height: f32, input: &WalkInput, seconds: f32) -> (Walker, Vec<f32>, f32) {
    let ledge = (Vec3::new(-3.0, 0.0, -30.0), Vec3::new(3.0, height, -3.0));
    let w = world(&[floor(), ledge]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    let (mut jumps, mut most) = (Vec::new(), 0.0_f32);
    for _ in 0..(seconds / DT).round() as usize {
        let (eye, stood) = (p.eye(&cfg).y, p.grounded);
        p.step(&w, &cfg, GRAVITY, input, DT);
        jumps.extend(p.auto_jumped());
        if stood && p.grounded {
            most = most.max(p.eye(&cfg).y - eye);
        }
    }
    (p, jumps, most)
}

#[test]
fn a_low_riser_is_walked_up_and_the_eye_follows() {
    let (p, jumps, eye_rise) = at_a_ledge(0.4, &forward(), 2.0);
    assert!(jumps.is_empty(), "{jumps:?}");
    assert!(
        p.grounded && (p.position.y - 0.4).abs() < 0.03,
        "{}",
        p.position
    );
    assert!(
        eye_rise > 0.0 && eye_rise < 0.2,
        "the eye jumped by {eye_rise}"
    );
    let cfg = WalkConfig::PROVISIONAL;
    assert!((p.eye(&cfg).y - p.position.y - cfg.eye_height).abs() < 0.01);
}

#[test]
fn a_ledge_within_the_jumps_height_is_jumped_onto_with_the_strength_it_needs() {
    let mut shares = Vec::new();
    for height in [0.9, 1.5] {
        let (p, jumps, _) = at_a_ledge(height, &forward(), 2.0);
        assert_eq!(jumps.len(), 1, "{height}: {jumps:?}");
        assert!(
            p.grounded && (p.position.y - height).abs() < 0.03 && p.position.z < -3.5,
            "{height}: {}",
            p.position
        );
        // The speed that reaches the top, times 1.1.
        let expected = (2.0 * 30.0 * height).sqrt() / WalkConfig::PROVISIONAL.jump_speed * 1.1;
        assert!((jumps[0] - expected.min(1.0)).abs() < 0.03, "{jumps:?}");
        shares.push(jumps[0]);
    }
    assert!(shares[0] < shares[1]);
}

#[test]
fn a_ledge_taller_than_the_jump_holds_the_walker() {
    let (p, jumps, _) = at_a_ledge(2.0, &forward(), 2.0);
    assert!(jumps.is_empty(), "{jumps:?}");
    assert!(
        p.grounded && p.position.y < 0.05 && p.position.z > -3.0,
        "{}",
        p.position
    );
}

#[test]
fn a_crouched_walker_does_not_jump_by_itself() {
    let input = WalkInput {
        crouch: true,
        ..forward()
    };
    let (p, jumps, _) = at_a_ledge(1.0, &input, 2.0);
    assert!(
        jumps.is_empty() && p.position.y < 0.05,
        "{jumps:?} {}",
        p.position
    );
}

#[test]
fn a_deep_drop_is_a_fall_and_a_shallow_one_is_walked_down() {
    for (height, falls) in [(0.3, false), (1.5, true)] {
        let ledge = (Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, height, 3.0));
        let w = world(&[floor(), ledge]);
        let cfg = WalkConfig::PROVISIONAL;
        let mut p = Walker::new(Vec3::new(0.0, height + 0.01, 0.0));
        run(&w, &mut p, &idle(), 0.3);
        let mut airborne = 0;
        let mut fell = None;
        for _ in 0..60 {
            let y = p.position.y;
            p.step(&w, &cfg, GRAVITY, &forward(), DT);
            assert!(y - p.position.y < 0.5, "snapped from {y} to {}", p.position);
            airborne += usize::from(!p.grounded);
            fell = fell.or(p.landed_fall_height());
        }
        assert!(p.grounded && p.position.y < 0.03, "{}", p.position);
        assert_eq!(fell.is_some(), falls, "{height}: {fell:?}");
        assert!(!falls || airborne > 10, "{height}: {airborne}");
    }
}

#[test]
fn a_jump_reaches_the_height_the_numbers_give() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    let jump = WalkInput {
        jump: true,
        ..idle()
    };
    p.step(&w, &cfg, GRAVITY, &jump, DT);
    let trace = run(&w, &mut p, &idle(), 1.5);
    let apex = trace.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let expected = cfg.jump_speed * cfg.jump_speed / (2.0 * 30.0);
    assert!(
        apex > expected * 0.9 && apex < expected * 1.05,
        "{apex} vs {expected}"
    );
    assert!(p.grounded && p.position.y.abs() < 0.02);
}

#[test]
fn holding_jump_in_the_air_does_not_jump_again() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::new(0.0, 3.0, 0.0));
    let jump = WalkInput {
        jump: true,
        ..idle()
    };
    p.step(&w, &WalkConfig::PROVISIONAL, GRAVITY, &jump, DT);
    assert!(p.velocity.y <= 0.0, "jumped in the air");
}

/// Frames of `input` on `walker`; counts the jumps (the frames in which the upward speed leaps by
/// most of a jump to near a jump's speed; gravity alone adds a few percent in one frame and a
/// landing only takes the speed to zero).
fn count_jumps(w: &QueryWorld, walker: &mut Walker, input: &WalkInput, seconds: f32) -> usize {
    let cfg = WalkConfig::PROVISIONAL;
    let mut jumps = 0;
    for _ in 0..(seconds / DT).round() as usize {
        let before = walker.velocity.y;
        walker.step(w, &cfg, GRAVITY, input, DT);
        if walker.velocity.y > cfg.jump_speed * 0.8
            && walker.velocity.y - before > cfg.jump_speed * 0.8
        {
            jumps += 1;
        }
    }
    jumps
}

#[test]
fn holding_the_jump_key_gives_one_jump_not_a_hop_on_every_landing() {
    // T07-088.
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    let held = WalkInput {
        jump: true,
        ..idle()
    };
    // A jump is about two thirds of a second of air: five seconds of the key held cover several
    // landings.
    assert_eq!(count_jumps(&w, &mut p, &held, 5.0), 1);
    assert!(p.grounded, "landed and stayed down");
}

#[test]
fn letting_the_key_go_and_pressing_again_jumps_again() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    let held = WalkInput {
        jump: true,
        ..idle()
    };
    assert_eq!(count_jumps(&w, &mut p, &held, 3.0), 1);
    // Let go in the air or on the ground, press again.
    run(&w, &mut p, &idle(), 0.1);
    assert_eq!(count_jumps(&w, &mut p, &held, 0.2), 1);
    // The same with the key let go only for one frame, in the air.
    let mut q = Walker::new(Vec3::ZERO);
    run(&w, &mut q, &idle(), 0.2);
    assert_eq!(count_jumps(&w, &mut q, &held, 0.1), 1);
    assert!(!q.grounded);
    run(&w, &mut q, &idle(), DT);
    assert_eq!(
        count_jumps(&w, &mut q, &held, 3.0),
        1,
        "the next landing jumps"
    );
}

#[test]
fn a_walker_that_never_saw_the_key_let_go_does_not_jump() {
    // A walker loaded from an older save is unarmed until the key is let go (T07-088).
    let w = world(&[floor()]);
    let mut p = Walker {
        position: Vec3::new(0.0, 0.05, 0.0),
        ..Walker::default()
    };
    let held = WalkInput {
        jump: true,
        ..idle()
    };
    // Settle on the floor with the key held: no jump.
    assert_eq!(count_jumps(&w, &mut p, &held, 1.0), 0);
    run(&w, &mut p, &idle(), 0.1);
    assert_eq!(count_jumps(&w, &mut p, &held, 0.2), 1);
}

#[test]
fn the_auto_jump_at_a_ledge_still_works_with_the_jump_key_let_go() {
    // T09-289 keeps working: the auto-jump is for a body whose jump key is not held, and the
    // jump latch is not in its way.
    let (p, jumps, _) = at_a_ledge(1.5, &forward(), 2.0);
    assert!(!jumps.is_empty(), "no auto-jump");
    assert!(p.position.y > 1.4, "up on the ledge: {}", p.position.y);
}

#[test]
fn a_gentle_ramp_is_walked_up_and_a_steep_one_is_slid_down() {
    let ramp = |angle: f32| -> QueryWorld {
        // A plane rising towards -Z from z = -1, as two triangles.
        let (s, c) = (angle.to_radians().sin(), angle.to_radians().cos());
        let len = 10.0;
        let v = [
            Vec3::new(-3.0, 0.0, -1.0),
            Vec3::new(3.0, 0.0, -1.0),
            Vec3::new(3.0, s * len, -1.0 - c * len),
            Vec3::new(-3.0, s * len, -1.0 - c * len),
        ];
        let (fmin, fmax) = floor();
        let mut verts = v.to_vec();
        verts.extend([
            Vec3::new(fmin.x, 0.0, fmin.z),
            Vec3::new(fmax.x, 0.0, fmin.z),
            Vec3::new(fmax.x, 0.0, fmax.z),
            Vec3::new(fmin.x, 0.0, fmax.z),
        ]);
        let idx = [0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6];
        let mesh = TriMesh::new(&verts, &idx).unwrap();
        let mut w = QueryWorld::new();
        let n = mesh.triangle_count();
        w.set_static(mesh, vec![crate::query::PhysMaterialId(0); n])
            .unwrap();
        w
    };
    let w = ramp(20.0);
    let mut p = Walker::new(Vec3::ZERO);
    // 1.5 s: the measured acceleration (T01-432) reaches full speed more gently than the stored constant did.
    run(&w, &mut p, &forward(), 1.5);
    assert!(p.position.y > 1.0, "climbed: {}", p.position);
    assert!(p.grounded);

    // Past the jump's 60 degrees a face is a wall (T07-085): the walker put on it slides off.
    let w = ramp(65.0);
    let mut p = Walker::new(Vec3::new(
        0.0,
        5.2,
        -1.0 - 5.2 / 65.0_f32.to_radians().tan(),
    ));
    run(&w, &mut p, &idle(), 1.0);
    assert!(p.position.y < 4.0, "slid down: {}", p.position);
    p.position = Vec3::new(0.0, 0.0, 0.0);
    p.velocity = Vec3::ZERO;
    run(&w, &mut p, &forward(), 1.5);
    assert!(
        p.position.y < 1.0,
        "a 65 degree face is a wall: {}",
        p.position
    );
}

/// A plane rising towards -Z at `angle` degrees from z = -1 on a floor, the same as the ramps above.
fn slope(angle: f32) -> QueryWorld {
    let (s, c) = (angle.to_radians().sin(), angle.to_radians().cos());
    let len = 30.0;
    let verts = [
        Vec3::new(-30.0, 0.0, -1.0),
        Vec3::new(30.0, 0.0, -1.0),
        Vec3::new(30.0, s * len, -1.0 - c * len),
        Vec3::new(-30.0, s * len, -1.0 - c * len),
        Vec3::new(-30.0, 0.0, 30.0),
        Vec3::new(30.0, 0.0, 30.0),
    ];
    let idx = [0, 1, 2, 0, 2, 3, 4, 5, 1, 4, 1, 0];
    let mesh = TriMesh::new(&verts, &idx).unwrap();
    let mut w = QueryWorld::new();
    let n = mesh.triangle_count();
    w.set_static(mesh, vec![crate::query::PhysMaterialId(0); n])
        .unwrap();
    w
}

#[test]
fn a_slope_is_climbed_and_descended_at_the_ground_speed() {
    // T07-085: the move was clipped against the slope every substep and the walker regained only a
    // substep's acceleration, so it crept up anything past 15 degrees (1 m/s on 30).
    let cfg = WalkConfig::PROVISIONAL;
    for angle in [20.0_f32, 30.0, 40.0] {
        let w = slope(angle);
        let mut p = Walker::new(Vec3::new(0.0, 0.0, 3.0));
        run(&w, &mut p, &forward(), 1.5);
        let from = p.position;
        run(&w, &mut p, &forward(), 1.0);
        let along = Vec3::new(p.position.x - from.x, 0.0, p.position.z - from.z).length();
        assert!(
            p.grounded && along > cfg.speed * 0.9,
            "{angle} degrees: {along} m in 1 s of a ground speed of {}",
            cfg.speed
        );
        assert!(p.position.y > from.y + 1.0, "{angle}: it climbs");
        // And down again with the keys the other way round: on the ground at every frame.
        let back = WalkInput {
            yaw: std::f32::consts::PI,
            ..forward()
        };
        run(&w, &mut p, &back, 0.5); // the turn round
        let from = p.position;
        for frame in 0..60 {
            p.step(&w, &cfg, GRAVITY, &back, DT);
            assert!(
                p.grounded,
                "{angle} degrees, frame {frame}: in the air at {}",
                p.position
            );
        }
        let down = Vec3::new(p.position.x - from.x, 0.0, p.position.z - from.z).length();
        assert!(down > cfg.speed * 0.7, "{angle} degrees down: {down} m");
    }
}

#[test]
fn a_hillside_of_50_to_58_degrees_is_walked_up_not_stopped_at() {
    // T07-085: 45 to 60 degrees was a dead band: too steep to stand on, too shallow for the
    // auto-jump, so a grassy hillside stopped the player like an invisible wall.
    for angle in [46.0_f32, 50.0, 55.0, 58.0] {
        let w = slope(angle);
        let mut p = Walker::new(Vec3::new(0.0, 0.0, 3.0));
        run(&w, &mut p, &forward(), 3.0);
        let climbed = p.position.y;
        assert!(
            climbed > 3.0 && p.grounded,
            "{angle} degrees: stopped at {} (grounded {})",
            p.position,
            p.grounded
        );
        // And it stands on it afterwards, without sliding back (it brakes first).
        run(&w, &mut p, &idle(), 0.6);
        let at = p.position;
        run(&w, &mut p, &idle(), 2.0);
        assert!(
            (p.position - at).length() < 0.2 && p.grounded,
            "{angle} degrees: slid from {at} to {}",
            p.position
        );
    }
}

#[test]
fn a_fast_walker_does_not_pass_through_a_thin_wall() {
    let thin = (Vec3::new(-5.0, -2.0, -3.05), Vec3::new(5.0, 5.0, -2.95));
    let w = world(&[thin]);
    let mut p = Walker::new(Vec3::new(0.0, 0.0, 0.0));
    p.velocity = Vec3::new(0.0, 0.0, -60.0);
    let trace = run(&w, &mut p, &idle(), 0.5);
    for pos in trace {
        assert!(pos.z > -3.05, "tunnelled: {pos}");
    }
}

#[test]
fn the_same_inputs_give_the_same_trace_and_frame_splits_do_not_matter() {
    let wall = (Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0));
    let w = world(&[floor(), wall]);
    let cfg = WalkConfig::PROVISIONAL;
    let diagonal = WalkInput {
        wish: Vec2::new(0.6, 0.8),
        yaw: 0.3,
        jump: true,
        crouch: false,
        sprint: false,
        speed_multiplier: 1.0,
        jump_multiplier: 1.0,
        ..WalkInput::default()
    };
    let mut a = Walker::new(Vec3::new(0.0, 1.0, 0.0));
    let mut b = Walker::new(Vec3::new(0.0, 1.0, 0.0));
    let ta = run(&w, &mut a, &diagonal, 2.0);
    let tb = run(&w, &mut b, &diagonal, 2.0);
    assert_eq!(
        ta.iter()
            .map(|v| v.to_array().map(f32::to_bits))
            .collect::<Vec<_>>(),
        tb.iter()
            .map(|v| v.to_array().map(f32::to_bits))
            .collect::<Vec<_>>()
    );
    // 120 frames of 1/60 s and 60 frames of 1/30 s run the same fixed substeps.
    let mut c = Walker::new(Vec3::new(0.0, 1.0, 0.0));
    for _ in 0..60 {
        c.step(&w, &cfg, GRAVITY, &diagonal, 1.0 / 30.0);
    }
    assert_eq!(
        c.position.to_array().map(f32::to_bits),
        a.position.to_array().map(f32::to_bits)
    );
}

/// The feet drawn where [`Walker::lead`] says, frame after frame at `fps`: how far each frame moved them along -z.
fn drawn_steps(w: &QueryWorld, input: &WalkInput, fps: f32, seconds: f32, lead: bool) -> Vec<f32> {
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    // Up to speed first.
    for _ in 0..120 {
        p.step(w, &cfg, GRAVITY, input, DT);
    }
    let drawn = |p: &Walker| {
        let at = if lead {
            p.position + p.lead()
        } else {
            p.position
        };
        -at.z
    };
    let mut last = drawn(&p);
    let mut steps = Vec::new();
    for _ in 0..(seconds * fps) as usize {
        p.step(w, &cfg, GRAVITY, input, 1.0 / fps);
        steps.push(drawn(&p) - last);
        last = drawn(&p);
    }
    steps
}

/// T03-107: a jump wish of one frame is a jump at any frame rate. Above 120 frames a second a frame can hold no substep (the body
/// moves in steps of 1/120 s), and the press of that frame was gone with it: a tap of 8 ms at 500 frames a second jumped one time
/// in four.
#[test]
fn a_tap_of_the_jump_key_in_a_frame_without_a_substep_still_jumps() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    for fps in [60.0f32, 144.0, 240.0, 500.0, 1000.0] {
        // Every phase of the frames against the substeps.
        for offset in 0..12 {
            let mut p = Walker::new(Vec3::ZERO);
            for _ in 0..24 {
                p.step(&w, &cfg, GRAVITY, &idle(), DT);
            }
            // Frames of a rate that does not divide a substep, to come to a phase.
            for _ in 0..offset {
                p.step(&w, &cfg, GRAVITY, &idle(), 1.0 / fps);
            }
            let jump = WalkInput {
                jump: true,
                ..idle()
            };
            p.step(&w, &cfg, GRAVITY, &jump, 1.0 / fps);
            // The key is up again.
            for _ in 0..(fps * 0.25) as usize {
                p.step(&w, &cfg, GRAVITY, &idle(), 1.0 / fps);
            }
            // A quarter second: the jump (apex 1.2 m or so at 0.4 s) is on its way up or at its top, not on the floor.
            assert!(
                p.position.y > 0.2,
                "{fps} fps, phase {offset}: the tap made no jump (feet at {})",
                p.position.y
            );
        }
    }
    // A key held after the jump does not hop once more when it is let go, in any frame rate.
    for fps in [144.0f32, 500.0] {
        let mut p = Walker::new(Vec3::ZERO);
        run(&w, &mut p, &idle(), 0.2);
        let jump = WalkInput {
            jump: true,
            ..idle()
        };
        for _ in 0..(fps * 3.0) as usize {
            p.step(&w, &cfg, GRAVITY, &jump, 1.0 / fps);
        }
        assert!(p.grounded, "{fps} fps: down again");
        for _ in 0..4 {
            p.step(&w, &cfg, GRAVITY, &idle(), 1.0 / fps);
        }
        assert!(
            p.grounded && p.position.y.abs() < 0.02,
            "{fps} fps: no second jump"
        );
    }
}

/// T03-107: the substeps are 1/120 s, so at 144 frames a second one frame in six runs none and stands still, and at 75 the frames
/// alternate between one and two. The drawn feet (`position` plus [`Walker::lead`]) move evenly instead; a frame of 1/60 s, which
/// is two whole substeps, is not changed at all.
#[test]
fn the_feet_drawn_between_two_substeps_move_evenly_at_any_frame_rate() {
    let w = world(&[floor()]);
    let input = forward();
    let spread = |steps: &[f32]| {
        let mean = steps.iter().sum::<f32>() / steps.len() as f32;
        steps.iter().map(|s| (s - mean).abs()).fold(0.0, f32::max) / mean
    };
    for fps in [75.0, 144.0, 90.0, 100.0, 240.0, 500.0, 37.0] {
        let plain = drawn_steps(&w, &input, fps, 2.0, false);
        let led = drawn_steps(&w, &input, fps, 2.0, true);
        assert!(
            spread(&led) < 0.02,
            "{fps} fps: the frames move by {:.3} of the mean at most",
            spread(&led)
        );
        if fps == 144.0 || fps == 75.0 || fps == 240.0 {
            assert!(
                spread(&plain) > 0.25,
                "{fps} fps: without it a frame stands still or doubles ({:.3})",
                spread(&plain)
            );
        }
    }
    // At 60 the frame ends on a substep: nothing is added.
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    for _ in 0..100 {
        p.step(&w, &cfg, GRAVITY, &input, DT);
        assert_eq!(p.lead(), Vec3::ZERO);
    }
}

/// T03-107: what stopped the body makes no lead: against a wall the drawn feet do not go into it.
#[test]
fn the_lead_stops_where_the_body_is_stopped() {
    let wall = (Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0));
    let w = world(&[floor(), wall]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    let mut deepest = 0.0f32;
    for _ in 0..(4.0 * 144.0) as usize {
        p.step(&w, &cfg, GRAVITY, &forward(), 1.0 / 144.0);
        deepest = deepest.max(-(p.position + p.lead()).z);
    }
    assert!(
        deepest < 3.2 - cfg.radius + 0.02,
        "the drawn feet went {deepest} into the wall"
    );
    assert_eq!(p.lead().z, 0.0, "standing against the wall");
}

/// A floor, a 0.1 m slab at chest height whose edge faces the walker at z = -3, and a low
/// ceiling that leaves no room to step up onto the slab.
fn chest_ledge() -> QueryWorld {
    let ledge = (Vec3::new(-5.0, 1.33, -6.0), Vec3::new(5.0, 1.43, -3.0));
    let ceiling = (Vec3::new(-50.0, 2.5, -50.0), Vec3::new(50.0, 3.0, 50.0));
    world(&[floor(), ledge, ceiling])
}

#[test]
fn a_thin_ledge_at_chest_height_stops_the_walker() {
    // The ledge sits between where the old stacked spheres (at 0.4, 1.05 and 1.7 m) were widest,
    // so they reached under it by about 0.1 m; the capsule's straight side stops at its radius.
    let w = chest_ledge();
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    let trace = run(&w, &mut p, &forward(), 3.0);
    for pos in &trace {
        assert!(pos.z > -3.0 + cfg.radius - 0.02, "under the ledge: {pos}");
    }
    let last = trace.last().unwrap();
    assert!(last.z < -3.0 + cfg.radius + 0.05, "stopped short: {last}");
    assert!(p.grounded && p.position.y.abs() < 0.02, "{}", p.position);
}

#[test]
fn a_body_left_touching_a_wall_still_moves_away_from_it_along_it_and_up() {
    // Exactly one radius from the wall: not an overlap, but the cast reports the wall at distance 0
    // whichever way the body moves. Away, along and up must still be free.
    let wall = (Vec3::new(-1.0, 0.0, -5.0), Vec3::new(0.0, 3.0, 5.0));
    let w = world(&[floor(), wall]);
    let cfg = WalkConfig::PROVISIONAL;
    let start = Vec3::new(cfg.radius, SKIN, 0.0);
    let after = |input: &WalkInput| {
        let mut p = Walker::new(start);
        p.grounded = true;
        run(&w, &mut p, input, 0.25)
    };
    let away = after(&WalkInput {
        wish: Vec2::new(1.0, 0.0),
        ..forward()
    });
    assert!(away.last().unwrap().x > start.x + 0.5, "{away:?}");
    let along = after(&forward());
    assert!(along.last().unwrap().z < -0.5, "{along:?}");
    let up = after(&WalkInput {
        jump: true,
        ..idle()
    });
    assert!(up.last().unwrap().y > 1.0, "{up:?}");
}

#[test]
fn a_floor_the_walker_sinks_into_does_not_hide_a_wall() {
    // Standing 5 cm into the floor and walking along it: one capsule cast reports only the floor
    // (at 0, moved along, so ignored); the walker must step out of it and still see the wall.
    let wall = (Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0));
    let w = world(&[floor(), wall]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, -0.05, -2.55));
    p.grounded = true;
    p.velocity = Vec3::new(0.0, 0.0, -cfg.speed);
    let trace = run(&w, &mut p, &forward(), 1.0);
    for pos in trace {
        assert!(pos.z > -3.0 + cfg.radius - 0.02, "through the wall: {pos}");
    }
    assert!(p.grounded && p.position.y.abs() < 0.02, "{}", p.position);
}

#[test]
fn the_capsule_walker_is_deterministic_across_runs_and_frame_splits() {
    let w = chest_ledge();
    let cfg = WalkConfig::PROVISIONAL;
    let input = WalkInput {
        wish: Vec2::new(0.3, 1.0),
        yaw: 0.2,
        jump: true,
        crouch: false,
        sprint: false,
        speed_multiplier: 1.0,
        jump_multiplier: 1.0,
        ..WalkInput::default()
    };
    let bits = |v: Vec3| v.to_array().map(f32::to_bits);
    let a = run(&w, &mut Walker::new(Vec3::new(0.0, 0.5, 0.0)), &input, 3.0);
    let b = run(&w, &mut Walker::new(Vec3::new(0.0, 0.5, 0.0)), &input, 3.0);
    assert_eq!(
        a.iter().copied().map(bits).collect::<Vec<_>>(),
        b.iter().copied().map(bits).collect::<Vec<_>>()
    );
    // The same 3 s as 360 frames of 1/120 s and as 90 frames of 1/30 s.
    for (frames, dt) in [(360, 1.0 / 120.0), (90, 1.0 / 30.0)] {
        let mut c = Walker::new(Vec3::new(0.0, 0.5, 0.0));
        for _ in 0..frames {
            c.step(&w, &cfg, GRAVITY, &input, dt);
        }
        assert_eq!(bits(c.position), bits(*a.last().unwrap()), "dt {dt}");
    }
}

#[test]
fn bad_time_steps_do_nothing_and_a_long_frame_is_clamped() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 5.0, 0.0));
    for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        p.step(&w, &cfg, GRAVITY, &idle(), dt);
        assert_eq!(p.position, Vec3::new(0.0, 5.0, 0.0), "dt {dt}");
    }
    p.step(&w, &cfg, GRAVITY, &idle(), 10.0);
    assert!(
        p.position.y > 3.0,
        "a 10 s frame counts as {MAX_FRAME} s: {}",
        p.position
    );
}

#[test]
fn the_eye_is_above_the_feet() {
    let cfg = WalkConfig::PROVISIONAL;
    let p = Walker::new(Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(p.eye(&cfg), Vec3::new(1.0, 2.0 + cfg.eye_height, 3.0));
    assert!(cfg.eye_height < cfg.height && cfg.step_height < cfg.radius);
}

// --- T09-007: crouch, sprint, footsteps, fall height -----------------------------------------

#[test]
fn crouching_lowers_the_eye_and_the_body_and_sprint_does_not_change_the_pose() {
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 0.0, 0.0));
    assert!(!p.crouched());
    let standing_eye = p.eye(&cfg).y;
    p.step(
        &world(&[floor()]),
        &cfg,
        GRAVITY,
        &WalkInput {
            crouch: true,
            ..idle()
        },
        DT,
    );
    assert!(p.crouched());
    // T07-018: the eye blends down over a tenth of a second.
    let crouch = WalkInput {
        crouch: true,
        ..idle()
    };
    run(&world(&[floor()]), &mut p, &crouch, 0.2);
    assert!(p.eye(&cfg).y < standing_eye, "{}", p.eye(&cfg));
    assert!(
        (p.eye(&cfg).y - cfg.crouch_eye_height).abs() < 1e-4,
        "{}",
        p.eye(&cfg)
    );
}

/// T07-104: the eye went on from the height it was on its way to, so a crouch of a moment dropped the view all the way
/// in one frame.
#[test]
fn a_crouch_let_go_at_once_moves_the_eye_without_a_jump() {
    let cfg = WalkConfig::PROVISIONAL;
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.3);
    let whole = cfg.eye_height - cfg.crouch_eye_height;
    let mut last = p.eye(&cfg).y;
    let mut lowest = last;
    for frame in 0..40 {
        // Down and up again every two frames, then up for good.
        let crouch = frame < 12 && frame % 4 < 2;
        p.step(&w, &cfg, GRAVITY, &WalkInput { crouch, ..idle() }, DT);
        let eye = p.eye(&cfg).y;
        // A frame is a sixth of the blend.
        assert!((eye - last).abs() < whole * 0.25, "{last} to {eye}");
        lowest = lowest.min(eye);
        last = eye;
    }
    assert!(lowest < cfg.eye_height - 0.05, "it did go down: {lowest}");
    assert!((last - p.position.y - cfg.eye_height).abs() < 1e-3);
}

#[test]
fn crouching_under_a_low_ceiling_blocks_standing_back_up() {
    // A ceiling below the standing height but above the crouch height.
    let ceiling = (Vec3::new(-5.0, 1.4, -5.0), Vec3::new(5.0, 1.5, 5.0));
    let w = world(&[floor(), ceiling]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    assert!(p.grounded && !p.crouched());
    run(
        &w,
        &mut p,
        &WalkInput {
            crouch: true,
            ..idle()
        },
        0.2,
    );
    assert!(p.crouched(), "crouched on command");
    // Letting go while the low ceiling is overhead: stays crouched.
    run(&w, &mut p, &idle(), 0.3);
    assert!(
        p.crouched(),
        "the low ceiling blocks standing: {}",
        p.position
    );
}

#[test]
fn standing_back_up_works_once_the_ceiling_is_clear() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    run(
        &w,
        &mut p,
        &WalkInput {
            crouch: true,
            ..idle()
        },
        0.2,
    );
    assert!(p.crouched());
    run(&w, &mut p, &idle(), 0.2);
    assert!(!p.crouched(), "stands back up with room overhead");
}

#[test]
fn sprinting_increases_ground_speed_and_crouching_cancels_it() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut walking = Walker::new(Vec3::ZERO);
    run(&w, &mut walking, &forward(), 0.6);
    let normal = -walking.position.z;

    let mut sprinting = Walker::new(Vec3::ZERO);
    run(
        &w,
        &mut sprinting,
        &WalkInput {
            sprint: true,
            ..forward()
        },
        0.6,
    );
    let fast = -sprinting.position.z;
    assert!(
        fast > normal * 1.2,
        "{fast} vs {normal}, speed {}",
        cfg.speed
    );

    let mut crouch_sprinting = Walker::new(Vec3::ZERO);
    run(
        &w,
        &mut crouch_sprinting,
        &WalkInput {
            sprint: true,
            crouch: true,
            ..forward()
        },
        0.6,
    );
    let crouched = -crouch_sprinting.position.z;
    // Sprint is gated off while crouched; the crouch itself halves the speed (T07-087).
    assert!(
        crouched < normal * 0.7,
        "crouching cancels the sprint bonus: {crouched} vs {normal}"
    );
}

#[test]
fn a_crouched_walker_walks_at_half_the_speed() {
    // T07-087: the crouch pose halves the wished speed.
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let crouch = WalkInput {
        crouch: true,
        ..forward()
    };
    let mut walker = Walker::new(Vec3::ZERO);
    run(&w, &mut walker, &crouch, 1.0);
    assert!(walker.crouched() && walker.grounded);
    let before = walker.position.z;
    run(&w, &mut walker, &crouch, 1.0);
    let crouched_speed = before - walker.position.z;
    assert!(
        (crouched_speed - cfg.speed * 0.5).abs() < 0.05,
        "{crouched_speed} vs {}",
        cfg.speed * 0.5
    );
    // The speed multiplier of a power-up is halved too, and standing up gives the full speed back.
    let mut boosted = Walker::new(Vec3::ZERO);
    let both = WalkInput {
        speed_multiplier: 2.0,
        ..crouch
    };
    run(&w, &mut boosted, &both, 1.0);
    let before = boosted.position.z;
    run(&w, &mut boosted, &both, 1.0);
    assert!(((before - boosted.position.z) - cfg.speed).abs() < 0.05);
    run(&w, &mut walker, &forward(), 1.0);
    assert!(!walker.crouched());
    let before = walker.position.z;
    run(&w, &mut walker, &forward(), 1.0);
    assert!(((before - walker.position.z) - cfg.speed).abs() < 0.05);
}

#[test]
fn a_power_up_speed_multiplier_stacks_on_top_of_sprint() {
    // T09-049: `WalkInput::speed_multiplier` is `ss2_game::power_ups`'s own "serious speed"
    // effect, resolved by the caller; the walker itself just multiplies by whatever it is given.
    let w = world(&[floor()]);
    let mut walking = Walker::new(Vec3::ZERO);
    run(&w, &mut walking, &forward(), 0.6);
    let normal = -walking.position.z;

    let mut boosted = Walker::new(Vec3::ZERO);
    run(
        &w,
        &mut boosted,
        &WalkInput {
            speed_multiplier: 2.0,
            ..forward()
        },
        0.6,
    );
    let fast = -boosted.position.z;
    assert!(fast > normal * 1.6, "{fast} vs {normal}");

    // Stacks with sprint (not gated off while crouched, unlike sprint itself: module docs on
    // `WalkInput::speed_multiplier`).
    let mut sprint_and_boosted = Walker::new(Vec3::ZERO);
    run(
        &w,
        &mut sprint_and_boosted,
        &WalkInput {
            sprint: true,
            speed_multiplier: 2.0,
            ..forward()
        },
        0.6,
    );
    let sprint_boosted = -sprint_and_boosted.position.z;
    assert!(
        sprint_boosted > fast * 1.2,
        "{sprint_boosted} vs {fast} (sprint alone)"
    );

    // Non-finite/non-positive multipliers are a defensive no-op, not a divide-by-zero freeze.
    let mut bad = Walker::new(Vec3::ZERO);
    run(
        &w,
        &mut bad,
        &WalkInput {
            speed_multiplier: 0.0,
            ..forward()
        },
        0.6,
    );
    assert!((-bad.position.z - normal).abs() < 0.3, "{}", bad.position);
}

#[test]
fn a_power_up_jump_multiplier_scales_the_jump_apex() {
    // T09-049: `WalkInput::jump_multiplier` is `ss2_game::power_ups::JUMP_SPEED_MULTIPLIER`'s own
    // effect — only the jump speed, not the (unmodelled) air-control substitution.
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;

    let mut normal = Walker::new(Vec3::ZERO);
    let jump = WalkInput {
        jump: true,
        ..idle()
    };
    normal.step(&w, &cfg, GRAVITY, &jump, DT);
    let normal_trace = run(&w, &mut normal, &idle(), 1.5);
    let normal_apex = normal_trace.iter().map(|p| p.y).fold(f32::MIN, f32::max);

    let mut boosted = Walker::new(Vec3::ZERO);
    let boosted_jump = WalkInput {
        jump: true,
        jump_multiplier: 2.0,
        ..idle()
    };
    boosted.step(&w, &cfg, GRAVITY, &boosted_jump, DT);
    let boosted_trace = run(&w, &mut boosted, &idle(), 1.5);
    let boosted_apex = boosted_trace.iter().map(|p| p.y).fold(f32::MIN, f32::max);

    // Apex height scales with the square of the jump speed (v^2 / 2g): about 4x higher.
    assert!(
        boosted_apex > normal_apex * 3.0,
        "{boosted_apex} vs {normal_apex}"
    );
}

#[test]
fn footsteps_fire_while_grounded_and_scale_with_speed_but_never_while_airborne() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;

    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    assert!(p.footsteps().is_empty(), "no footsteps standing still");

    let mut walking_count = 0usize;
    for _ in 0..180 {
        p.step(&w, &cfg, GRAVITY, &forward(), DT);
        for e in p.footsteps() {
            assert!(e.speed > 0.0, "{e:?}");
        }
        walking_count += p.footsteps().len();
    }
    assert!(walking_count > 0, "no footsteps while walking");

    let mut sprinting_count = 0usize;
    let mut s = Walker::new(Vec3::ZERO);
    run(&w, &mut s, &idle(), 0.2);
    let sprint_forward = WalkInput {
        sprint: true,
        ..forward()
    };
    for _ in 0..180 {
        s.step(&w, &cfg, GRAVITY, &sprint_forward, DT);
        sprinting_count += s.footsteps().len();
    }
    assert!(
        sprinting_count > walking_count,
        "sprinting steps more often: {sprinting_count} vs {walking_count}"
    );

    // A jump: no footsteps while airborne.
    let mut j = Walker::new(Vec3::ZERO);
    run(&w, &mut j, &idle(), 0.2);
    j.step(
        &w,
        &cfg,
        GRAVITY,
        &WalkInput {
            jump: true,
            ..forward()
        },
        DT,
    );
    let mut was_airborne = false;
    for _ in 0..40 {
        j.step(&w, &cfg, GRAVITY, &forward(), DT);
        if !j.grounded {
            was_airborne = true;
            assert!(j.footsteps().is_empty(), "footstep while airborne");
        }
    }
    assert!(was_airborne, "never left the ground");
}

#[test]
fn footsteps_report_the_ground_material() {
    let (min, max) = floor();
    let v = [
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(max.x, max.y, max.z),
        Vec3::new(min.x, max.y, max.z),
    ];
    let material = crate::query::PhysMaterialId(7);
    let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![material; 2]).unwrap();

    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    let mut saw_one = false;
    for _ in 0..180 {
        p.step(&w, &cfg, GRAVITY, &forward(), DT);
        for e in p.footsteps() {
            assert_eq!(e.material, material);
            saw_one = true;
        }
    }
    assert!(saw_one, "no footsteps happened");
}

#[test]
fn landing_from_a_fall_reports_the_fall_height_once() {
    let platform = (Vec3::new(-5.0, 3.0, -5.0), Vec3::new(5.0, 3.1, 5.0));
    let w = world(&[floor(), platform]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 3.1, 0.0));
    run(&w, &mut p, &idle(), 0.2);
    assert!(
        p.grounded && (p.position.y - 3.1).abs() < 0.05,
        "{}",
        p.position
    );
    assert_eq!(p.landed_fall_height(), None, "not falling yet");

    let mut reported = None;
    for _ in 0..600 {
        p.step(&w, &cfg, GRAVITY, &forward(), DT);
        if let Some(h) = p.landed_fall_height() {
            reported = Some(h);
            break;
        }
    }
    let h = reported.expect("never reported a landing");
    assert!(h > 2.0 && h < 3.5, "{h}");
    assert!(p.grounded);
}

#[test]
fn crouch_sprint_and_footsteps_are_deterministic_across_runs_and_frame_splits() {
    let w = world(&[floor()]);
    let cfg = WalkConfig::PROVISIONAL;
    let input = WalkInput {
        wish: Vec2::new(0.3, 1.0),
        yaw: 0.1,
        jump: false,
        crouch: true,
        sprint: true,
        speed_multiplier: 1.0,
        jump_multiplier: 1.0,
        ..WalkInput::default()
    };
    let run_it = |dt: f32, frames: usize| {
        let mut p = Walker::new(Vec3::ZERO);
        let mut steps = 0usize;
        for _ in 0..frames {
            p.step(&w, &cfg, GRAVITY, &input, dt);
            steps += p.footsteps().len();
        }
        (p.position.to_array().map(f32::to_bits), p.crouched(), steps)
    };
    let a = run_it(1.0 / 60.0, 180);
    let b = run_it(1.0 / 60.0, 180);
    assert_eq!(a, b);
    let c = run_it(1.0 / 30.0, 90);
    assert_eq!(a.0, c.0);
    assert_eq!(a.1, c.1);
    assert_eq!(a.2, c.2, "same total footsteps regardless of frame split");
}

// --- T07-018: water -----------------------------------------------------------------------------

/// A pool: its floor 3 m down, its surface at y = 0, a bank of ground all round it 0.8 m over the
/// surface (`bank` lifts it), and the water over the whole square.
fn pool(bank: f32) -> (QueryWorld, FluidColumn) {
    let w = world(&[
        (Vec3::new(-20.0, -4.0, -20.0), Vec3::new(20.0, -3.0, 20.0)),
        (Vec3::new(-20.0, -3.0, -20.0), Vec3::new(20.0, bank, -10.0)),
    ]);
    let water = FluidColumn {
        surface: 0.0,
        bottom: -3.0,
        density: 1000.0,
    };
    (w, water)
}

fn swim(input: WalkInput, water: FluidColumn) -> WalkInput {
    WalkInput {
        fluid: Some(water),
        ..input
    }
}

#[test]
fn a_body_dropped_in_deep_water_floats_with_half_of_it_under_and_its_eyes_over_the_surface() {
    let (w, water) = pool(0.8);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, -0.5, 0.0));
    run(&w, &mut p, &swim(idle(), water), 4.0);
    assert_eq!(p.pose(), WaterPose::Swim);
    assert!(!p.grounded);
    assert!(
        (p.fluid_ratio() - SWIM_RATIO).abs() < 0.05,
        "{}",
        p.fluid_ratio()
    );
    let eye = p.eye(&cfg).y;
    assert!(
        eye > 0.2 && eye < 0.6,
        "the eyes just over the water: {eye}"
    );
    // It stays there.
    let before = p.position.y;
    run(&w, &mut p, &swim(idle(), water), 2.0);
    assert!((p.position.y - before).abs() < 0.05);
}

#[test]
fn a_swimmer_swims_at_the_water_speed_and_a_wader_walks_at_the_land_speed() {
    let cfg = WalkConfig::PROVISIONAL;
    let (w, water) = pool(0.8);
    let mut p = Walker::new(Vec3::new(0.0, -0.5, 10.0));
    run(&w, &mut p, &swim(forward(), water), 2.0);
    assert_eq!(p.pose(), WaterPose::Swim);
    let speed = Vec2::new(p.velocity.x, p.velocity.z).length();
    assert!((speed - cfg.swim_speed).abs() < 0.1, "{speed}");

    // Knee-deep water over a floor: walking as on land.
    let shallow = FluidColumn {
        surface: 0.8,
        bottom: -1.0,
        density: 1000.0,
    };
    let mut q = Walker::new(Vec3::new(0.0, 0.0, 0.0));
    let trace = run(&world(&[floor()]), &mut q, &swim(forward(), shallow), 2.0);
    assert_eq!(q.pose(), WaterPose::Land);
    assert!(q.grounded && q.fluid_ratio() > 0.1 && q.fluid_ratio() < SWIM_RATIO);
    let speed = Vec2::new(q.velocity.x, q.velocity.z).length();
    assert!((speed - cfg.speed).abs() < 0.1, "{speed}");
    assert!(trace.last().unwrap().z < -10.0);
    assert!(!q.footsteps().is_empty() || q.fluid_ratio() > 0.0);
}

/// T09-896: a sprint counts in the water where the input says so, along the level axes only.
#[test]
fn a_sprint_makes_a_swimmer_and_a_diver_faster_but_not_up_and_down() {
    let cfg = WalkConfig::PROVISIONAL;
    let (w, water) = pool(0.8);
    let speeds = |input: WalkInput, start: Vec3, seconds: f32| {
        [(false, false), (true, false), (true, true)].map(|(sprint, sprint_in_water)| {
            let mut p = Walker::new(start);
            let input = WalkInput {
                sprint,
                sprint_in_water,
                ..input
            };
            run(&w, &mut p, &swim(input, water), seconds);
            assert_ne!(p.pose(), WaterPose::Land);
            (Vec2::new(p.velocity.x, p.velocity.z).length(), p.velocity.y)
        })
    };
    let fast = cfg.swim_speed * cfg.sprint_multiplier;
    let [plain, on_land, too] = speeds(forward(), Vec3::new(0.0, -0.5, 10.0), 1.5);
    assert!((plain.0 - cfg.swim_speed).abs() < 0.1, "{plain:?}");
    assert_eq!(on_land, plain, "as before without the word");
    assert!((too.0 - fast).abs() < 0.1, "{too:?}");
    // A diver who swims up the straight way is no faster.
    let rise = WalkInput {
        rise: 1.0,
        ..idle()
    };
    let [plain, _, too] = speeds(rise, Vec3::new(0.0, -2.9, 0.0), 0.2);
    assert!(plain.1 > 1.0, "{plain:?}");
    assert_eq!(too, plain);
}

#[test]
fn the_crouch_key_dives_a_diver_hovers_and_the_jump_key_brings_it_back_up() {
    let cfg = WalkConfig::PROVISIONAL;
    let (w, water) = pool(0.8);
    let mut p = Walker::new(Vec3::new(0.0, -0.5, 0.0));
    run(&w, &mut p, &swim(idle(), water), 3.0);
    let down = WalkInput {
        rise: -1.0,
        crouch: true,
        ..idle()
    };
    run(&w, &mut p, &swim(down, water), 0.6);
    assert_eq!(p.pose(), WaterPose::Dive);
    assert!(!p.crouched(), "the crouch key dives, it does not crouch");
    assert!(p.eye(&cfg).y < 0.0, "the eyes are under: {}", p.eye(&cfg));
    // Let go: the diver neither sinks nor rises much.
    run(&w, &mut p, &swim(idle(), water), 1.0);
    let held = p.position.y;
    run(&w, &mut p, &swim(idle(), water), 2.0);
    assert!(
        (p.position.y - held).abs() < 0.3,
        "{held} -> {}",
        p.position.y
    );
    assert_eq!(p.pose(), WaterPose::Dive);
    // Looking up and swimming forward: back to the surface, swimming (the swimmer's look is
    // level, so nothing jumps it out of the water).
    let up = WalkInput {
        pitch: 0.8,
        ..forward()
    };
    run(&w, &mut p, &swim(up, water), 1.5);
    run(&w, &mut p, &swim(idle(), water), 2.0);
    assert_eq!(p.pose(), WaterPose::Swim);
    // The jump key under water swims straight up.
    let mut q = Walker::new(Vec3::new(0.0, -2.9, 0.0));
    let rise = WalkInput {
        rise: 1.0,
        ..idle()
    };
    run(&w, &mut q, &swim(idle(), water), 0.1);
    assert_eq!(q.pose(), WaterPose::Dive);
    run(&w, &mut q, &swim(rise, water), 0.3);
    assert!(q.velocity.y > 1.0, "{}", q.velocity);
}

#[test]
fn looking_down_while_swimming_forward_dives_and_looking_level_does_not() {
    let (w, water) = pool(0.8);
    let mut level = Walker::new(Vec3::new(0.0, -1.1, 10.0));
    let ahead = WalkInput {
        pitch: -0.3,
        ..forward()
    };
    run(&w, &mut level, &swim(ahead, water), 1.0);
    assert_eq!(level.pose(), WaterPose::Swim);
    let mut steep = Walker::new(Vec3::new(0.0, -1.1, 10.0));
    let down = WalkInput {
        pitch: -0.8,
        ..forward()
    };
    run(&w, &mut steep, &swim(down, water), 1.0);
    assert_eq!(steep.pose(), WaterPose::Dive);
}

#[test]
fn a_swimmer_climbs_out_onto_a_low_bank_and_jumps_out_of_the_water() {
    let (w, water) = pool(0.8);
    // Swim to the bank (it is at z < -10) and onto it.
    let mut p = Walker::new(Vec3::new(0.0, -1.1, 0.0));
    run(&w, &mut p, &swim(forward(), water), 2.5);
    assert_eq!(p.pose(), WaterPose::Land);
    assert!(p.grounded && p.position.y > 0.7, "{:?}", p.position);

    // The jump key out of the water: up at the jump speed, once a second.
    let mut q = Walker::new(Vec3::new(0.0, -1.1, 5.0));
    run(&w, &mut q, &swim(idle(), water), 2.0);
    let jump = WalkInput {
        rise: 1.0,
        jump: true,
        ..idle()
    };
    let trace = run(&w, &mut q, &swim(jump, water), 0.5);
    let top = trace.iter().map(|v| v.y).fold(f32::MIN, f32::max);
    assert!(top > 0.0, "the feet leave the water: {top}");
}

#[test]
fn a_swimmer_keeps_a_body_length_off_a_wall_it_cannot_climb_and_a_wader_does_not() {
    // T07-066: the swimmer's second capsule lies along its heading, half the body length long.
    let cfg = WalkConfig::PROVISIONAL;
    let (w, water) = pool(8.0);
    let mut p = Walker::new(Vec3::new(0.0, -1.1, 0.0));
    run(&w, &mut p, &swim(forward(), water), 4.0);
    assert_eq!(p.pose(), WaterPose::Swim);
    let off = p.position.z + 10.0;
    assert!(
        off > cfg.height * 0.5 - 0.05 && off < cfg.height * 0.5 + 0.2,
        "the lying capsule's end meets the wall: {off}"
    );
    // Walking in shallow water, only the upright capsule is there: it comes up to the wall.
    let shallow = FluidColumn {
        surface: 0.4,
        bottom: -1.0,
        density: 1000.0,
    };
    let mut q = Walker::new(Vec3::new(0.0, -2.9, 0.0));
    let wall = world(&[
        (Vec3::new(-20.0, -4.0, -20.0), Vec3::new(20.0, -3.0, 20.0)),
        (Vec3::new(-20.0, -3.0, -20.0), Vec3::new(20.0, 8.0, -10.0)),
    ]);
    run(&wall, &mut q, &swim(forward(), shallow), 4.0);
    assert_eq!(q.pose(), WaterPose::Land);
    assert!(q.position.z + 10.0 < cfg.radius + 0.1, "{}", q.position.z);
}

#[test]
fn a_swimmer_gets_out_onto_banks_of_every_height_it_can_reach_without_a_snag() {
    // T07-066: forward keys alone, no jump key, at a bank 0.1 to 1.0 m over the surface.
    for bank in [0.1, 0.3, 0.5, 0.8, 1.0] {
        let (w, water) = pool(bank);
        let mut p = Walker::new(Vec3::new(0.0, -1.1, 0.0));
        run(&w, &mut p, &swim(forward(), water), 3.0);
        assert_eq!(p.pose(), WaterPose::Land, "bank {bank}: {:?}", p.position);
        assert!(
            p.grounded && (p.position.y - bank).abs() < 0.05,
            "bank {bank}: {:?}",
            p.position
        );
        // And on along the bank, not stuck at its edge.
        run(&w, &mut p, &swim(forward(), water), 1.0);
        assert!(p.position.z < -11.0, "bank {bank}: {:?}", p.position);
    }
}

#[test]
fn water_too_thin_to_swim_in_is_walked_through() {
    let thin = FluidColumn {
        surface: 3.0,
        bottom: -1.0,
        density: 500.0,
    };
    let mut p = Walker::new(Vec3::new(0.0, 0.0, 0.0));
    run(&world(&[floor()]), &mut p, &swim(forward(), thin), 1.0);
    assert_eq!(p.pose(), WaterPose::Land);
    assert!(p.grounded && p.fluid_ratio() > 0.99);
}

#[test]
fn a_swimmer_is_deterministic_across_frame_splits() {
    let (w, water) = pool(0.8);
    let cfg = WalkConfig::PROVISIONAL;
    let input = swim(
        WalkInput {
            pitch: -0.7,
            rise: 0.5,
            ..forward()
        },
        water,
    );
    let mut a = Walker::new(Vec3::new(0.0, -0.5, 5.0));
    let mut b = a.clone();
    for _ in 0..120 {
        a.step(&w, &cfg, GRAVITY, &input, DT);
    }
    for _ in 0..240 {
        b.step(&w, &cfg, GRAVITY, &input, DT / 2.0);
    }
    assert_eq!(a.position, b.position);
}

#[test]
fn crouching_in_waist_deep_water_stays_a_steady_crouch() {
    let waist = FluidColumn {
        surface: 0.9,
        bottom: -1.0,
        density: 1000.0,
    };
    let crouch = WalkInput {
        crouch: true,
        ..idle()
    };
    let mut p = Walker::new(Vec3::ZERO);
    let w = world(&[floor()]);
    for _ in 0..120 {
        p.step(
            &w,
            &WalkConfig::PROVISIONAL,
            GRAVITY,
            &swim(crouch, waist),
            DT,
        );
        assert_eq!(p.pose(), WaterPose::Land);
        assert!(p.crouched() && p.grounded);
    }
}

/// The floor and, over it, the given quads.
fn floor_and(quads: &[[Vec3; 4]]) -> QueryWorld {
    let y = 0.0;
    let ground = [
        Vec3::new(-50.0, y, -50.0),
        Vec3::new(-50.0, y, 50.0),
        Vec3::new(50.0, y, 50.0),
        Vec3::new(50.0, y, -50.0),
    ];
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for quad in std::iter::once(&ground).chain(quads) {
        let base = u32::try_from(vertices.len()).unwrap();
        vertices.extend_from_slice(quad);
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    let mesh = TriMesh::new(&vertices, &indices).unwrap();
    let mut w = QueryWorld::new();
    let n = mesh.triangle_count();
    w.set_static(mesh, vec![crate::query::PhysMaterialId(0); n])
        .unwrap();
    w
}

#[test]
fn a_walker_pushing_into_a_steep_face_stays_on_its_feet() {
    // A face 70 degrees from the floor, rising from z = -3 (the walker goes towards -z).
    let top = Vec3::new(0.0, 4.0, -3.0 - 4.0 / 70.0_f32.to_radians().tan());
    let w = floor_and(&[[
        Vec3::new(-10.0, 0.0, -3.0),
        Vec3::new(10.0, 0.0, -3.0),
        Vec3::new(10.0, top.y, top.z),
        Vec3::new(-10.0, top.y, top.z),
    ]]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::ZERO);
    for tick in 0..120 {
        p.step(&w, &cfg, GRAVITY, &forward(), DT);
        assert!(p.grounded, "tick {tick}: in the air at {}", p.position);
        assert!(p.position.y < 0.05, "tick {tick}: {}", p.position);
    }
}

#[test]
fn a_walker_slides_on_over_the_joint_of_two_faces_of_a_wall() {
    // A wall along x at z = -2 that bends a few degrees towards the walker at x = 3.
    let h = Vec3::new(0.0, 4.0, 0.0);
    let a = Vec3::new(-10.0, 0.0, -2.0);
    let b = Vec3::new(3.0, 0.0, -2.0);
    let c = Vec3::new(13.0, 0.0, -1.0);
    let w = floor_and(&[[a, b, b + h, a + h], [b, c, c + h, b + h]]);
    let mut p = Walker::new(Vec3::ZERO);
    let input = WalkInput {
        yaw: -0.8,
        ..forward()
    };
    let cfg = WalkConfig::PROVISIONAL;
    run(&w, &mut p, &input, 0.5);
    for _ in 0..90 {
        p.step(&w, &cfg, GRAVITY, &input, DT);
        // Along the wall it keeps the wished speed's share of it, about 5 m/s.
        assert!(
            p.velocity.x > 3.0,
            "stopped at {}: {}",
            p.position,
            p.velocity
        );
    }
    assert!(p.position.x > 6.0, "{}", p.position);
}

/// A moving slab 4 m square and 0.4 m thick, its top at `top`, centred on x = z = 0.
fn slab(top: f32) -> crate::query::DynamicCollider {
    crate::query::DynamicCollider {
        id: crate::query::ColliderId(7),
        layers: Layers::PLATFORM,
        shape: Shape::Box {
            half_extents: Vec3::new(2.0, 0.2, 2.0),
        },
        position: Vec3::new(0.0, top - 0.2, 0.0),
        material: PhysMaterialId::default(),
    }
}

#[test]
fn a_walker_remembers_the_moving_collider_it_stands_on_and_is_carried_by_it() {
    let mut w = world(&[floor()]);
    w.set_dynamic(vec![slab(1.0)]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 1.5, 0.0));
    run(&w, &mut p, &WalkInput::default(), 1.0);
    assert!(
        p.grounded && (p.position.y - 1.0).abs() < 0.02,
        "{}",
        p.position
    );
    assert_eq!(p.ground_collider(), Some(crate::query::ColliderId(7)));
    // The slab rises 0.5 m and goes 0.4 m sideways; the walker goes with it.
    w.set_dynamic(vec![{
        let mut s = slab(1.5);
        s.position.x = 0.4;
        s
    }]);
    p.ride(&w, &cfg, Vec3::new(0.4, 0.5, 0.0));
    assert!((p.position.y - 1.5).abs() < 0.02, "{}", p.position);
    assert!((p.position.x - 0.4).abs() < 0.02, "{}", p.position);
    run(&w, &mut p, &WalkInput::default(), 0.2);
    assert!(p.grounded && p.ground_collider().is_some());
    // The floor is the static world: nothing to remember.
    let mut q = Walker::new(Vec3::new(10.0, 0.5, 10.0));
    run(&w, &mut q, &WalkInput::default(), 1.0);
    assert!(q.grounded);
    assert_eq!(q.ground_collider(), None);
}

#[test]
fn the_ground_does_not_carry_a_walker_through_a_wall_or_one_in_the_air() {
    // A wall at x = 1 (a metre thick) beside the slab, tall enough to stop a body.
    let mut w = world(&[
        floor(),
        (Vec3::new(1.0, 0.0, -5.0), Vec3::new(2.0, 6.0, 5.0)),
    ]);
    w.set_dynamic(vec![slab(1.0)]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 1.5, 0.0));
    run(&w, &mut p, &WalkInput::default(), 1.0);
    assert!(p.grounded);
    p.ride(&w, &cfg, Vec3::new(2.0, 0.0, 0.0));
    assert!(p.position.x < 1.0 - cfg.radius + 0.05, "{}", p.position);
    // In the air nothing carries it, and a platform that jumped across the level does not either.
    let mut a = Walker::new(Vec3::new(0.0, 20.0, 0.0));
    a.ride(&w, &cfg, Vec3::new(0.0, 0.5, 0.0));
    assert_eq!(a.position, Vec3::new(0.0, 20.0, 0.0));
    let at = p.position;
    p.ride(&w, &cfg, Vec3::new(0.0, MAX_CARRY + 1.0, 0.0));
    assert_eq!(p.position, at);
}

/// T07-104: a door that closes on a player who stands still went through him.
#[test]
fn a_moving_part_pushes_aside_a_walker_who_stands_still_but_not_into_a_wall() {
    let cfg = WalkConfig::PROVISIONAL;
    let leaf = |x: f32| crate::query::DynamicCollider {
        id: crate::query::ColliderId(9),
        layers: Layers::PLATFORM,
        shape: Shape::Box {
            half_extents: Vec3::new(1.0, 1.5, 0.1),
        },
        position: Vec3::new(x, 1.5, 0.0),
        material: PhysMaterialId::default(),
    };
    let sweep = |w: &mut QueryWorld, p: &mut Walker| {
        // Its edge comes from x = -2 to x = 0.5 at 2.5 m/s.
        for i in 0..=60 {
            w.set_dynamic(vec![leaf(-3.0 + 2.5 * i as f32 / 60.0)]);
            p.step(w, &cfg, GRAVITY, &idle(), DT);
        }
    };
    let mut w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    sweep(&mut w, &mut p);
    assert!(p.grounded && p.position.y.abs() < 0.03, "{}", p.position);
    let edge = 0.5;
    assert!(
        p.position.x >= edge + cfg.radius - 0.03 && p.position.x < edge + cfg.radius + 0.1,
        "{}",
        p.position
    );
    // It stands now, and so does he.
    let at = p.position;
    run(&w, &mut p, &idle(), 0.5);
    assert!((p.position - at).length() < 0.03, "{} to {at}", p.position);

    // With a wall behind him he stays on this side of it, and does not shake.
    let wall = (Vec3::new(0.6, 0.0, -5.0), Vec3::new(1.6, 6.0, 5.0));
    let mut w = world(&[floor(), wall]);
    let mut p = Walker::new(Vec3::ZERO);
    sweep(&mut w, &mut p);
    assert!(p.position.x < 0.6 - cfg.radius + 0.02, "{}", p.position);
    let at = p.position;
    run(&w, &mut p, &idle(), 0.5);
    assert!((p.position - at).length() < 0.03, "{} to {at}", p.position);
}

#[test]
fn a_rising_ground_does_not_lift_a_walker_through_a_ceiling() {
    // A ceiling slab whose underside is at 3.0 m, over a platform that rises from 0.5 to 1.5.
    let mut w = world(&[
        floor(),
        (Vec3::new(-6.0, 3.0, -6.0), Vec3::new(6.0, 4.0, 6.0)),
    ]);
    w.set_dynamic(vec![slab(0.5)]);
    let cfg = WalkConfig::PROVISIONAL;
    let mut p = Walker::new(Vec3::new(0.0, 0.6, 0.0));
    run(&w, &mut p, &WalkInput::default(), 1.0);
    assert!(p.grounded && p.ground_collider().is_some());
    let head = |p: &Walker| p.position.y + cfg.height;
    w.set_dynamic(vec![slab(1.5)]);
    p.ride(&w, &cfg, Vec3::new(0.0, 1.0, 0.0));
    // Lifted only as far as the head can go: the top of the body stays under the ceiling.
    assert!(head(&p) <= 3.0, "head at {}", head(&p));
    assert!(
        p.position.y > 0.5 + 0.3,
        "not lifted at all: {}",
        p.position
    );
    // With room it is carried the whole way, as before.
    let mut open = world(&[floor()]);
    open.set_dynamic(vec![slab(0.5)]);
    let mut q = Walker::new(Vec3::new(0.0, 0.6, 0.0));
    run(&open, &mut q, &WalkInput::default(), 1.0);
    q.ride(&open, &cfg, Vec3::new(0.0, 1.0, 0.0));
    assert!((q.position.y - 1.5).abs() < 0.02, "{}", q.position);
}

#[test]
fn the_water_motor_pushes_at_the_acceleration_and_sheds_at_the_deceleration() {
    // Along the wish: the acceleration, and no further than the speed.
    let v = motor_towards(Vec3::ZERO, Vec3::new(0.0, 0.0, 6.0), 1.0, 0.2);
    assert!((v - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-5, "{v:?}");
    let v = motor_towards(Vec3::new(0.0, 0.0, 5.5), Vec3::new(0.0, 0.0, 6.0), 1.0, 0.2);
    assert!((v.z - 6.0).abs() < 1e-5);
    // Over the speed: the deceleration brings it down.
    let v = motor_towards(Vec3::new(0.0, 0.0, 7.0), Vec3::new(0.0, 0.0, 6.0), 1.0, 0.2);
    assert!((v.z - 6.8).abs() < 1e-5, "{v:?}");
    // A drift across the wish is shed at the deceleration, not the acceleration.
    let v = motor_towards(Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 6.0), 1.0, 0.2);
    assert!((v - Vec3::new(2.8, 0.0, 1.0)).length() < 1e-5, "{v:?}");
    // No wish: all of it goes at the deceleration.
    let v = motor_towards(Vec3::new(3.0, 0.0, 4.0), Vec3::ZERO, 1.0, 0.5);
    assert!((v.length() - 4.5).abs() < 1e-5, "{v:?}");
}

#[test]
fn a_swimmer_that_turns_keeps_drifting_on_its_old_heading() {
    let (w, water) = pool(0.8);
    let mut p = Walker::new(Vec3::new(0.0, -0.5, 10.0));
    run(&w, &mut p, &swim(forward(), water), 2.0);
    let before = Vec2::new(p.velocity.x, p.velocity.z).length();
    assert!(before > 5.5, "{before}");
    // Wish straight to the right: half a second on, the old heading is still more than half there.
    let mut turn = swim(forward(), water);
    turn.wish = Vec2::new(1.0, 0.0);
    run(&w, &mut p, &turn, 0.2);
    let along_old = -p.velocity.z;
    assert!(along_old > 3.0, "{along_old} {:?}", p.velocity);
}

// ---- Air control (T07-086) ----

fn horizontal_speed(p: &Walker) -> f32 {
    Vec2::new(p.velocity.x, p.velocity.z).length()
}

/// A walker that stood for a moment and jumped with `input` held, one frame in.
fn jumped_with(w: &QueryWorld, input: &WalkInput) -> Walker {
    let mut p = Walker::new(Vec3::ZERO);
    run(w, &mut p, &idle(), 0.2);
    let jump = WalkInput {
        jump: true,
        ..*input
    };
    p.step(w, &WalkConfig::PROVISIONAL, GRAVITY, &jump, DT);
    assert!(!p.grounded && p.velocity.y > 0.0);
    p
}

fn backward() -> WalkInput {
    WalkInput {
        wish: Vec2::new(0.0, -1.0),
        ..forward()
    }
}

#[test]
fn a_jump_steers_only_from_a_fifth_of_a_second_and_not_after_the_window() {
    let w = world(&[floor()]);
    let mut p = jumped_with(&w, &forward());
    // The first 0.2 s after the take-off: the joint has no force, the ground's speed is all it has.
    run(&w, &mut p, &forward(), 0.15);
    assert!(horizontal_speed(&p) < 1.0, "{}", horizontal_speed(&p));
    // Then the window (to 0.5 s) at 37.5 per second: about 0.2 s later most of the way up.
    run(&w, &mut p, &forward(), 0.25);
    assert!(horizontal_speed(&p) > 3.0, "{}", horizontal_speed(&p));
    // After the window the keys do nothing, however hard they are held the other way.
    run(&w, &mut p, &forward(), 0.12);
    let before = p.velocity;
    run(&w, &mut p, &backward(), 0.06);
    assert!(!p.grounded);
    assert!(
        (p.velocity.x - before.x).abs() < 1e-4 && (p.velocity.z - before.z).abs() < 1e-4,
        "{before} -> {}",
        p.velocity
    );
}

#[test]
fn a_jump_without_a_push_does_not_brake_or_steer_before_the_fifth_of_a_second() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &forward(), 1.0);
    let speed = horizontal_speed(&p);
    assert!(speed > 7.0, "{speed}");
    // Jump while running, then let go of every key: nothing slows the body in the air.
    let jump = WalkInput {
        jump: true,
        ..forward()
    };
    p.step(&w, &WalkConfig::PROVISIONAL, GRAVITY, &jump, DT);
    run(&w, &mut p, &idle(), 0.5);
    assert!(
        (horizontal_speed(&p) - speed).abs() < 0.05,
        "{} vs {speed}",
        horizontal_speed(&p)
    );
}

#[test]
fn a_push_after_a_fifth_of_a_second_opens_the_window_and_the_body_then_brakes() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &forward(), 1.0);
    let jump = WalkInput {
        jump: true,
        ..forward()
    };
    p.step(&w, &WalkConfig::PROVISIONAL, GRAVITY, &jump, DT);
    // Pushing on for 0.3 s: no force yet, the speed is kept.
    run(&w, &mut p, &forward(), 0.3);
    assert!(horizontal_speed(&p) > 7.3, "{}", horizontal_speed(&p));
    // Let go: inside the window the joint brakes at 45 times the factor 0.5, for the 0.2 s left.
    run(&w, &mut p, &idle(), 0.2);
    let speed = horizontal_speed(&p);
    assert!(speed > 2.0 && speed < 4.0, "{speed}");
}

#[test]
fn a_body_that_never_touched_the_floor_cannot_steer() {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::new(0.0, 10.0, 0.0));
    run(&w, &mut p, &forward(), 0.6);
    assert!(!p.grounded);
    assert!(horizontal_speed(&p) < 1e-4, "{}", horizontal_speed(&p));
}

#[test]
fn a_walk_off_a_ledge_steers_only_inside_the_window() {
    // A platform whose edge is at z = -2, a floor far below.
    let w = world(&[
        (Vec3::new(-10.0, -1.0, -2.0), Vec3::new(10.0, 0.0, 10.0)),
        (Vec3::new(-50.0, -41.0, -50.0), Vec3::new(50.0, -40.0, 50.0)),
    ]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &forward(), 1.0);
    assert!(!p.grounded && p.position.z < -2.0);
    // Falling on, a push the other way does nothing once the window has passed.
    run(&w, &mut p, &forward(), 0.6);
    let before = p.velocity;
    run(&w, &mut p, &backward(), 0.2);
    assert!(
        (p.velocity.x - before.x).abs() < 1e-4 && (p.velocity.z - before.z).abs() < 1e-4,
        "{before} -> {}",
        p.velocity
    );
}

#[test]
fn a_config_without_the_window_steers_in_the_air_the_whole_time() {
    let w = world(&[floor()]);
    let cfg = WalkConfig {
        air_control_period: 0.0,
        air_accel: 40.0,
        ..WalkConfig::PROVISIONAL
    };
    let mut p = Walker::new(Vec3::new(0.0, 10.0, 0.0));
    for _ in 0..30 {
        p.step(&w, &cfg, GRAVITY, &forward(), DT);
    }
    assert!(!p.grounded);
    assert!(horizontal_speed(&p) > 7.0, "{}", horizontal_speed(&p));
}

// ---- The window's own numbers: the serious jump and the launch pads (T07-089) ----

/// The "serious jump" power-up's window: 5 s, factor 0.5, wished speed times 2.2.
const SERIOUS_JUMP: AirControl = AirControl {
    period: 5.0,
    factor: 0.5,
    velocity_multiplier: 2.2,
};

fn pad_throw(period: f32, factor: f32, velocity_multiplier: f32) -> AirControl {
    AirControl {
        period,
        factor,
        velocity_multiplier,
    }
}

/// A walker on the floor thrown straight up at `up` metres per second by a pad with `air`, then
/// `rest` seconds of `input` (the first, with the take-off, is not counted).
fn thrown_up(up: f32, air: AirControl, input: &WalkInput, rest: f32) -> (QueryWorld, Walker) {
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &idle(), 0.2);
    p.launch(Vec3::new(0.0, up, 0.0), air);
    run(&w, &mut p, input, rest);
    (w, p)
}

#[test]
fn the_serious_jump_keeps_the_window_open_for_five_seconds_and_speeds_the_steering_up() {
    let w = world(&[floor()]);
    let high = |air_power_up| WalkInput {
        jump_multiplier: 3.8,
        air_power_up,
        ..forward()
    };
    // The ordinary window ends at half a second: the speed it reaches there is the wished 7.5.
    let mut plain = jumped_with(&w, &high(None));
    run(&w, &mut plain, &high(None), 1.5);
    assert!(!plain.grounded);
    assert!(
        (horizontal_speed(&plain) - 7.5).abs() < 0.1,
        "{}",
        horizontal_speed(&plain)
    );
    // With the power-up the keys still steer in the flight after that, to 7.5 times 2.2.
    let on = high(Some(SERIOUS_JUMP));
    let mut p = jumped_with(&w, &on);
    run(&w, &mut p, &on, 1.5);
    assert!(!p.grounded);
    assert!(
        (horizontal_speed(&p) - 16.5).abs() < 0.1,
        "{}",
        horizontal_speed(&p)
    );
    // And it steers late in the flight: the other way round turns the body round.
    let back = WalkInput {
        wish: Vec2::new(0.0, -1.0),
        ..on
    };
    run(&w, &mut p, &back, 0.5);
    assert!(!p.grounded);
    assert!(p.velocity.z > 0.0, "{}", p.velocity);
}

#[test]
fn the_power_up_s_multiplier_counts_only_while_it_is_on() {
    let w = world(&[floor()]);
    let on = WalkInput {
        jump_multiplier: 3.8,
        air_power_up: Some(SERIOUS_JUMP),
        ..forward()
    };
    let mut p = jumped_with(&w, &on);
    run(&w, &mut p, &on, 1.2);
    assert!(horizontal_speed(&p) > 16.0, "{}", horizontal_speed(&p));
    // The power-up runs out in the flight: the window it opened stays, the multiplier is gone,
    // so the body is brought back to the plain wished speed.
    let off = WalkInput {
        air_power_up: None,
        ..on
    };
    run(&w, &mut p, &off, 0.5);
    assert!(!p.grounded);
    assert!(
        (horizontal_speed(&p) - 7.5).abs() < 0.1,
        "{}",
        horizontal_speed(&p)
    );
}

#[test]
fn a_jump_without_the_power_up_has_the_ordinary_window_and_landing_resets_the_numbers() {
    let w = world(&[floor()]);
    let on = WalkInput {
        air_power_up: Some(SERIOUS_JUMP),
        ..forward()
    };
    let mut p = jumped_with(&w, &on);
    assert_eq!(p.air_control.map(|a| a.period), Some(5.0));
    run(&w, &mut p, &idle(), 2.0);
    assert!(p.grounded);
    assert_eq!(p.air_control, None, "landing puts them back");
    // The next jump, power-up off, is the ordinary one: no steering after half a second.
    let high = WalkInput {
        jump_multiplier: 3.8,
        ..forward()
    };
    let mut q = jumped_with(&w, &high);
    assert_eq!(q.air_control, None);
    run(&w, &mut q, &high, 0.6);
    run(&w, &mut q, &backward(), 0.1);
    assert!(!q.grounded);
    assert!(q.velocity.z < -7.0, "{}", q.velocity);
}

#[test]
fn a_pad_s_window_of_ten_thousand_seconds_lasts_the_whole_flight() {
    let (w, mut p) = thrown_up(40.0, pad_throw(10_000.0, 0.5, 1.0), &forward(), 2.0);
    assert!(!p.grounded);
    // Two seconds into the flight the body is at its wished speed and a turn still works.
    assert!(
        (horizontal_speed(&p) - 7.5).abs() < 0.1,
        "{}",
        horizontal_speed(&p)
    );
    run(&w, &mut p, &backward(), 0.5);
    assert!(!p.grounded);
    assert!(p.velocity.z > 0.0, "{}", p.velocity);
    // Another body thrown with the ordinary window has no force that late.
    let (w, mut q) = thrown_up(40.0, pad_throw(0.5, 0.5, 1.0), &forward(), 2.0);
    let before = q.velocity;
    run(&w, &mut q, &backward(), 0.5);
    assert!(!q.grounded);
    assert!(
        (q.velocity.z - before.z).abs() < 1e-4,
        "{before} -> {}",
        q.velocity
    );
}

#[test]
fn a_pad_with_a_factor_of_nothing_gives_no_steering_and_no_braking() {
    let (w, mut p) = thrown_up(40.0, pad_throw(10_000.0, 0.0, 1.0), &forward(), 1.5);
    assert!(horizontal_speed(&p) < 1e-4, "{}", horizontal_speed(&p));
    // A body thrown sideways keeps its speed whatever it is told.
    p.launch(Vec3::new(20.0, 40.0, 0.0), pad_throw(10_000.0, 0.0, 1.0));
    run(&w, &mut p, &backward(), 1.0);
    assert!(
        (p.velocity.x - 20.0).abs() < 1e-4 && p.velocity.z.abs() < 1e-4,
        "{}",
        p.velocity
    );
}

#[test]
fn a_pad_with_no_time_gives_no_window_at_all() {
    let (_, p) = thrown_up(40.0, pad_throw(0.0, 1.0, 1.0), &forward(), 1.0);
    assert!(horizontal_speed(&p) < 1e-4, "{}", horizontal_speed(&p));
}

#[test]
fn a_pad_s_factor_scales_the_force_and_its_multiplier_the_wished_speed() {
    // 0.2 s of nothing, then 0.1 s of the window: the force is the factor times the land's 75.
    let speed_with = |factor| {
        let (_, p) = thrown_up(40.0, pad_throw(10_000.0, factor, 1.0), &forward(), 0.3);
        horizontal_speed(&p)
    };
    let (half, full) = (speed_with(0.5), speed_with(1.0));
    assert!(half > 2.0 && half < 5.0, "{half}");
    assert!((full / half - 2.0).abs() < 0.2, "{half} {full}");
    // The multiplier: the wished speed is 7.5 times it once there is time.
    let (_, p) = thrown_up(60.0, pad_throw(10_000.0, 1.0, 1.6), &forward(), 1.5);
    assert!(
        (horizontal_speed(&p) - 12.0).abs() < 0.1,
        "{}",
        horizontal_speed(&p)
    );
    // Half of it with no key held down: the multiplier has nothing to scale.
    let (_, p) = thrown_up(60.0, pad_throw(10_000.0, 1.0, 1.6), &idle(), 1.0);
    assert!(horizontal_speed(&p) < 1e-4);
}

#[test]
fn a_body_thrown_late_in_a_fall_steers_at_once() {
    // Never on the floor, so its push counts from far after the floor: the throw opens the window
    // for control without the fifth of a second.
    let w = world(&[floor()]);
    let mut p = Walker::new(Vec3::new(0.0, 30.0, 0.0));
    run(&w, &mut p, &forward(), 0.3);
    assert!(horizontal_speed(&p) < 1e-4);
    p.launch(Vec3::new(0.0, 5.0, 0.0), pad_throw(10_000.0, 0.5, 1.0));
    run(&w, &mut p, &forward(), 0.1);
    assert!(horizontal_speed(&p) > 2.0, "{}", horizontal_speed(&p));
}

#[test]
fn stray_pad_numbers_are_made_harmless_and_an_old_save_has_no_window() {
    let s = pad_throw(f32::NAN, -1.0, f32::NAN).sanitised();
    assert_eq!((s.period, s.factor, s.velocity_multiplier), (0.0, 0.0, 1.0));
    let ok = pad_throw(10_000.0, 10.0, 0.0).sanitised();
    assert_eq!(ok, pad_throw(10_000.0, 10.0, 0.0));
    assert_eq!(Walker::default().air_control, None);
}

// ---- The level's own override of the ordinary window (T07-090) ----

fn level(period: Option<f32>, factor: Option<f32>) -> AirControlOverride {
    AirControlOverride { period, factor }
}

/// A high jump of `input` (3.8 times the jump, so the flight outlasts the windows tried here).
fn high_jump(input: WalkInput) -> WalkInput {
    WalkInput {
        jump_multiplier: 3.8,
        ..input
    }
}

#[test]
fn a_record_s_negative_numbers_are_no_override() {
    assert_eq!(
        AirControlOverride::from_record(-1.0, -1.0),
        level(None, None)
    );
    assert_eq!(
        AirControlOverride::from_record(1000.0, 2.0),
        level(Some(1000.0), Some(2.0))
    );
    assert_eq!(
        AirControlOverride::from_record(0.0, f32::NAN),
        level(Some(0.0), None)
    );
    assert_eq!(AirControlOverride::default(), level(None, None));
    assert_eq!(WalkInput::default().air_level, level(None, None));
}

#[test]
fn a_level_period_keeps_the_ordinary_jump_steering_after_half_a_second() {
    let w = world(&[floor()]);
    let long = WalkInput {
        air_level: level(Some(5.0), None),
        ..high_jump(forward())
    };
    let mut p = jumped_with(&w, &long);
    run(&w, &mut p, &long, 0.6);
    // Half a second on, the other way round still turns the body round.
    let back = WalkInput {
        wish: Vec2::new(0.0, -1.0),
        ..long
    };
    run(&w, &mut p, &back, 0.5);
    assert!(!p.grounded);
    assert!(p.velocity.z > 0.0, "{}", p.velocity);
    // The same jump with no override has no force by then (the ordinary window).
    let plain = high_jump(forward());
    let mut q = jumped_with(&w, &plain);
    run(&w, &mut q, &plain, 0.6);
    run(&w, &mut q, &backward(), 0.1);
    assert!(!q.grounded);
    assert!(q.velocity.z < -7.0, "{}", q.velocity);
}

#[test]
fn a_short_level_period_shuts_the_window_before_the_keys_have_pushed_long_enough() {
    let w = world(&[floor()]);
    let short = WalkInput {
        air_level: level(Some(0.1), None),
        ..high_jump(forward())
    };
    let mut p = jumped_with(&w, &short);
    run(&w, &mut p, &short, 0.8);
    assert!(!p.grounded);
    // Only what the take-off's own ground step gave (47 / 120 of a second's worth), nothing more.
    assert!(horizontal_speed(&p) < 0.5, "{}", horizontal_speed(&p));
}

#[test]
fn a_level_period_holds_for_a_walk_off_a_ledge_too() {
    let w = world(&[
        (Vec3::new(-10.0, -1.0, -2.0), Vec3::new(10.0, 0.0, 10.0)),
        (
            Vec3::new(-100.0, -201.0, -100.0),
            Vec3::new(100.0, -200.0, 100.0),
        ),
    ]);
    let long = WalkInput {
        air_level: level(Some(1000.0), None),
        ..forward()
    };
    let mut p = Walker::new(Vec3::ZERO);
    run(&w, &mut p, &long, 1.0);
    assert!(!p.grounded && p.position.z < -2.0);
    // Well past the ordinary half second of the fall, the other way round still turns the body.
    run(&w, &mut p, &long, 0.6);
    let back = WalkInput {
        wish: Vec2::new(0.0, -1.0),
        ..long
    };
    run(&w, &mut p, &back, 0.4);
    assert!(!p.grounded);
    assert!(p.velocity.z > 0.0, "{}", p.velocity);
}

#[test]
fn a_level_factor_scales_the_steering_force() {
    let w = world(&[floor()]);
    // A third of a second after the take-off the keys have pushed for 0.15 s past the 0.2 s mark.
    let after = |factor: Option<f32>| {
        let input = WalkInput {
            air_level: level(None, factor),
            ..high_jump(forward())
        };
        let mut p = jumped_with(&w, &input);
        run(&w, &mut p, &input, 0.33);
        assert!(!p.grounded);
        horizontal_speed(&p)
    };
    let ordinary = after(None);
    assert!(ordinary > 3.0 && ordinary < 7.0, "{ordinary}");
    assert!((after(Some(0.5)) - ordinary).abs() < 1e-3);
    assert!(after(Some(2.0)) > ordinary + 1.0);
    assert!(after(Some(0.0)) < 0.5);
}

#[test]
fn the_level_does_not_change_a_pad_s_or_the_power_up_s_window() {
    let w = world(&[floor()]);
    // A pad's own half second stays half a second under a level period of five.
    let level_five = WalkInput {
        air_level: level(Some(5.0), None),
        ..forward()
    };
    let (_, mut q) = thrown_up(40.0, pad_throw(0.5, 0.5, 1.0), &level_five, 2.0);
    let before = q.velocity;
    run(&w, &mut q, &backward(), 0.1);
    assert!(
        (q.velocity.z - before.z).abs() < 1e-3,
        "{before} -> {}",
        q.velocity
    );
    // The power-up's five seconds stay five under a level period of 0.1.
    let on = WalkInput {
        air_level: level(Some(0.1), None),
        air_power_up: Some(SERIOUS_JUMP),
        ..high_jump(forward())
    };
    let mut p = jumped_with(&w, &on);
    run(&w, &mut p, &on, 1.5);
    assert!(
        (horizontal_speed(&p) - 16.5).abs() < 0.1,
        "{}",
        horizontal_speed(&p)
    );
}

#[test]
fn a_ride_without_a_window_ignores_the_level() {
    let w = world(&[floor()]);
    let cfg = WalkConfig {
        air_control_period: 0.0,
        air_accel: 40.0,
        ..WalkConfig::PROVISIONAL
    };
    let input = WalkInput {
        air_level: level(Some(0.0), Some(0.0)),
        ..forward()
    };
    let mut p = Walker::new(Vec3::new(0.0, 10.0, 0.0));
    for _ in 0..30 {
        p.step(&w, &cfg, GRAVITY, &input, DT);
    }
    assert!(horizontal_speed(&p) > 7.0, "{}", horizontal_speed(&p));
}

/// T09-566: the default of the config is the player's own, so that a saved config that lacks a
/// field a later build added keeps the player's value (a zero air-control period is "no window").
#[test]
fn the_default_walk_config_is_the_players() {
    assert_eq!(WalkConfig::default(), WalkConfig::PROVISIONAL);
    assert!(WalkConfig::default().air_control_period > 0.0);
    assert_eq!(AirControl::default().period, 0.5);
    assert_eq!(AirControl::default().factor, AIR_CONTROL_FACTOR);
}

#[test]
fn a_wall_leaned_on_does_not_hide_the_ceiling_from_standing_up() {
    let cfg = WalkConfig::PROVISIONAL;
    for into in [-0.002_f32, 0.0, 0.00005, 0.001, 0.02] {
        let wall_x = cfg.radius - into;
        let wall = (
            Vec3::new(wall_x, 0.0, -5.0),
            Vec3::new(wall_x + 1.0, 5.0, 5.0),
        );
        let ceiling = (Vec3::new(-5.0, 1.5, -5.0), Vec3::new(5.0, 2.0, 5.0));
        for (w, stands) in [
            (world(&[floor(), ceiling, wall]), false),
            (world(&[floor(), wall]), true),
        ] {
            let mut walker = Walker::new(Vec3::new(0.0, 0.01, 0.0));
            walker.crouched = true;
            walker.grounded = true;
            run(&w, &mut walker, &idle(), 0.3);
            assert_eq!(
                !walker.crouched(),
                stands,
                "{into} m into the wall, stands {stands}"
            );
        }
    }
}

/// T04-146: the floor's grip multiplies both ground rates; a number that is no grip is 1, and on
/// ice a walker still starts up a slope.
#[test]
fn the_floor_s_grip_scales_starting_and_stopping() {
    let w = world(&[floor()]);
    // How fast it goes after a tenth of a second of walking, and how much is left of a full walk
    // a tenth of a second after the key is let go.
    let ramps = |floor_grip: f32| {
        let mut walker = Walker::new(Vec3::ZERO);
        run(&w, &mut walker, &WalkInput::default(), 0.2);
        let walk = WalkInput {
            wish: Vec2::Y,
            floor_grip,
            ..WalkInput::default()
        };
        run(&w, &mut walker, &walk, 0.1);
        let started = -walker.velocity.z;
        run(&w, &mut walker, &walk, 3.0);
        let stop = WalkInput {
            floor_grip,
            ..WalkInput::default()
        };
        run(&w, &mut walker, &stop, 0.1);
        (started, -walker.velocity.z)
    };
    let (started, left) = ramps(1.0);
    assert!((started - 4.7).abs() < 0.1, "{started}");
    assert!((left - 1.8).abs() < 0.1, "{left}");
    let (started, left) = ramps(0.387);
    assert!((started - 1.82).abs() < 0.1, "{started}");
    assert!((left - 5.29).abs() < 0.1, "{left}");
    assert_eq!(ramps(f32::NAN), ramps(1.0));
    assert_eq!(ramps(-1.0), ramps(1.0));
}

fn rotated_boxes(boxes: &[(Vec3, Vec3, Quat)]) -> QueryWorld {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (center, half, rot) in boxes {
        let base = u32::try_from(vertices.len()).unwrap();
        for i in 0..8u32 {
            let local = Vec3::new(
                if i & 1 == 0 { -half.x } else { half.x },
                if i & 2 == 0 { -half.y } else { half.y },
                if i & 4 == 0 { -half.z } else { half.z },
            );
            vertices.push(*center + *rot * local);
        }
        let faces: [[u32; 4]; 6] = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        for [a, b, c, d] in faces {
            indices.extend([a, b, c, a, c, d].map(|i| base + i));
        }
    }
    let mesh = TriMesh::new(&vertices, &indices).unwrap();
    let mut w = QueryWorld::new();
    let n = mesh.triangle_count();
    w.set_static(mesh, vec![crate::query::PhysMaterialId(0); n])
        .unwrap();
    w
}

/// T07-098: a body that falls while it presses into an inside corner of two walls falls as fast as one beside it. A trace of
/// two live hangs blamed the crease logic of the slide; on plain geometry it holds, so this keeps it so: every heading of the
/// wish, the corner turned to four headings, four frame rates. (The two live hangs are bodies pressed between a one-sided
/// field hull and a wall closer than their own width: no crease, and `docs/SCENARIOS.md` says what they are.)
#[test]
fn a_body_that_presses_into_a_corner_falls_as_fast_as_one_beside_it() {
    let cfg = WalkConfig::PROVISIONAL;
    let fall = |corner: Option<f32>, heading: f32, rate: f32| {
        // Two walls whose faces stand at x = 0 and z = 0 (solid over x > 0 and z > 0 apart), turned about the upright axis by
        // `corner`: an inside corner whose crease is the vertical line through the origin. None: no wall at all.
        let w = if let Some(corner) = corner {
            let turn = Quat::from_rotation_y(corner);
            rotated_boxes(&[
                (
                    turn * Vec3::new(5.0, 0.0, -5.0),
                    Vec3::new(5.0, 200.0, 10.0),
                    turn,
                ),
                (
                    turn * Vec3::new(-5.0, 0.0, 5.0),
                    Vec3::new(10.0, 200.0, 5.0),
                    turn,
                ),
            ])
        } else {
            rotated_boxes(&[(Vec3::new(1000.0, 0.0, 0.0), Vec3::ONE, Quat::IDENTITY)])
        };
        let start = Vec3::new(-0.6, 50.0, -0.6);
        let mut walker = Walker::new(corner.map_or(start, |c| Quat::from_rotation_y(c) * start));
        let input = WalkInput {
            wish: Vec2::Y,
            yaw: heading,
            ..WalkInput::default()
        };
        let dt = 1.0 / rate;
        for _ in 0..(1.0 * rate) as usize {
            walker.step(&w, &cfg, GRAVITY, &input, dt);
        }
        walker.position.y
    };
    for rate in [30.0f32, 60.0, 144.0, 240.0] {
        for k in 0..16 {
            let heading = k as f32 * std::f32::consts::TAU / 16.0;
            let free = fall(None, heading, rate);
            for c in 0..4 {
                let corner = c as f32 * std::f32::consts::FRAC_PI_2;
                let pressed = fall(Some(corner), heading, rate);
                assert!(
                    (pressed - free).abs() < 0.3,
                    "corner {corner} heading {heading} at {rate} Hz: {pressed} against {free}"
                );
            }
        }
    }
}

/// T07-100: a slab that goes at `velocity`, stepped as a game steps a lift: the slab moves, then the walker is carried
/// and told how fast the ground goes, then he walks.
struct Ride {
    world: QueryWorld,
    slab: crate::query::DynamicCollider,
    velocity: Vec3,
    /// How far the slab has gone.
    gone: Vec3,
}

impl Ride {
    fn new(top: f32, velocity: Vec3) -> Self {
        let mut world = world(&[floor()]);
        let slab = slab(top);
        world.set_dynamic(vec![slab]);
        Self {
            world,
            slab,
            velocity,
            gone: Vec3::ZERO,
        }
    }

    fn step(&mut self, walker: &mut Walker, input: &WalkInput) {
        let cfg = WalkConfig::PROVISIONAL;
        let moved = self.velocity * DT;
        self.gone += moved;
        self.slab.position += moved;
        self.world.set_dynamic(vec![self.slab]);
        let on_it = |c| c == self.slab.id;
        let mut ground = Vec3::ZERO;
        if walker.grounded && walker.ground_collider().is_some_and(on_it) {
            walker.ride(&self.world, &cfg, moved);
            ground = self.velocity;
        } else if walker.picked_up(&self.world, &cfg, moved.y, on_it) {
            ground = self.velocity;
        }
        walker.set_ground_velocity(ground);
        walker.step(&self.world, &cfg, GRAVITY, input, DT);
    }

    /// Where on the slab he is, against where he stood on it at the start.
    fn off(&self, walker: &Walker, from: Vec3) -> Vec3 {
        walker.position - self.gone - from
    }
}

fn stands_on_a_slab(top: f32, velocity: Vec3) -> (Ride, Walker) {
    let ride = Ride::new(top, velocity);
    let mut p = Walker::new(Vec3::new(0.0, top + 0.1, 0.0));
    run(&ride.world, &mut p, &WalkInput::default(), 0.5);
    assert!(p.grounded && p.ground_collider().is_some());
    (ride, p)
}

fn jumps() -> WalkInput {
    WalkInput {
        jump: true,
        ..WalkInput::default()
    }
}

#[test]
fn a_jump_on_moving_ground_lands_where_it_began_on_it() {
    let (mut ride, mut p) = stands_on_a_slab(1.0, Vec3::new(6.0, 0.0, -3.0));
    let from = p.position;
    for hop in 0..4 {
        let mut air = 0;
        for i in 0..60 {
            ride.step(
                &mut p,
                &if i == 0 {
                    jumps()
                } else {
                    WalkInput::default()
                },
            );
            air += u32::from(!p.grounded);
        }
        assert!(air > 30, "he did jump: {air} frames");
        assert!(p.grounded && p.ground_collider().is_some(), "hop {hop}");
        let off = ride.off(&p, from);
        // The slab would have gone 4.5 m from under him in each.
        assert!(off.length() < 0.1, "hop {hop}: {off}");
        assert!(
            p.velocity.length() < 0.01,
            "he slides on it: {}",
            p.velocity
        );
    }
}

#[test]
fn a_body_that_leaves_moving_ground_takes_its_speed_along_and_loses_it_where_it_lands() {
    let (mut ride, mut p) = stands_on_a_slab(1.0, Vec3::new(5.0, 0.0, 0.0));
    // He walks off its side, away from the way it goes.
    for _ in 0..60 {
        ride.step(&mut p, &forward());
        if !p.grounded {
            break;
        }
    }
    assert!(!p.grounded);
    assert!((p.velocity.x - 5.0).abs() < 0.01, "{}", p.velocity);
    // On the floor its friction stops him.
    for _ in 0..90 {
        ride.step(&mut p, &WalkInput::default());
    }
    assert!(p.grounded && p.ground_collider().is_none());
    assert!(p.velocity.length() < 0.01, "{}", p.velocity);
}

#[test]
fn a_jump_onto_moving_ground_is_not_carried_twice() {
    // He comes down on the slab at rest in the world: it goes away under him, and he goes with it once its friction
    // has brought him to its speed.
    let mut ride = Ride::new(1.0, Vec3::new(3.0, 0.0, 0.0));
    let mut p = Walker::new(Vec3::new(1.0, 1.6, 0.0));
    for _ in 0..40 {
        ride.step(&mut p, &WalkInput::default());
    }
    assert!(p.grounded && p.ground_collider().is_some());
    let at = ride.off(&p, Vec3::ZERO).x;
    for _ in 0..40 {
        ride.step(&mut p, &WalkInput::default());
    }
    assert!((ride.off(&p, Vec3::ZERO).x - at).abs() < 0.01);
    assert!(at < 0.7, "the slab slid on under him as he landed: {at}");
}

#[test]
fn ground_that_rises_as_fast_as_he_jumps_does_not_go_through_him() {
    for speed in [4.0, 6.0, 9.0, 16.0, 19.0] {
        let (mut ride, mut p) = stands_on_a_slab(1.0, Vec3::new(0.0, speed, 0.0));
        // The floor of a lift is a plate he is through in a frame.
        ride.slab.shape = Shape::Box {
            half_extents: Vec3::new(2.0, 0.02, 2.0),
        };
        ride.slab.position.y = 1.0 - 0.02;
        let from = p.position;
        for i in 0..120 {
            ride.step(
                &mut p,
                &if i % 30 == 5 {
                    jumps()
                } else {
                    WalkInput::default()
                },
            );
            let off = ride.off(&p, from).y;
            assert!(off > -0.02, "{speed} m/s: {off} m in it after {i} frames");
        }
        for _ in 0..60 {
            ride.step(&mut p, &WalkInput::default());
        }
        assert!(p.grounded && p.ground_collider().is_some(), "{speed} m/s");
        assert!(ride.off(&p, from).length() < 0.02, "{speed} m/s");
    }
}

#[test]
fn rising_planks_with_a_gap_under_him_pick_him_up() {
    let mut w = world(&[]);
    let plank = |id, x| crate::query::DynamicCollider {
        id: crate::query::ColliderId(id),
        shape: Shape::Box {
            half_extents: Vec3::new(1.0, 0.02, 2.0),
        },
        position: Vec3::new(x, 0.98, 0.0),
        ..slab(1.0)
    };
    w.set_dynamic(vec![plank(7, -1.05), plank(8, 1.05)]);
    // The planks have come up by 0.3 m, past his feet.
    let mut p = Walker::new(Vec3::new(0.0, 0.8, 0.0));
    p.launch(Vec3::new(0.0, -5.0, 0.0), AirControl::default());
    assert!(p.picked_up(&w, &WalkConfig::PROVISIONAL, 0.3, |_| true));
    assert!(
        p.grounded && (p.position.y - 1.0).abs() < 0.02,
        "{}",
        p.position
    );
}

#[test]
fn a_body_that_was_put_on_a_floor_finds_it() {
    let (ride, stood) = stands_on_a_slab(1.0, Vec3::ZERO);
    let cfg = WalkConfig::PROVISIONAL;
    // As far off as the rounding of a snapshot puts him, over the floor and in it.
    for off in [-1.0 / 128.0, 1.0 / 128.0] {
        let mut p = Walker::new(stood.position + Vec3::Y * off);
        assert!(
            !p.find_floor(&ride.world, &cfg, 1.0 / 64.0),
            "he does not stand"
        );
        p.grounded = true;
        assert!(p.find_floor(&ride.world, &cfg, 1.0 / 64.0));
        assert_eq!(p.ground_collider(), stood.ground_collider());
        assert!((p.position - stood.position).length() < 2.0e-3, "{off}");
    }
    let mut p = Walker::new(stood.position + Vec3::Y);
    p.grounded = true;
    assert!(
        !p.find_floor(&ride.world, &cfg, 1.0 / 64.0),
        "too far under him"
    );
}

#[test]
fn ground_that_was_put_elsewhere_or_a_pad_throws_nobody() {
    let (_, mut p) = stands_on_a_slab(1.0, Vec3::ZERO);
    p.set_ground_velocity(Vec3::new(FASTEST_GROUND * 1.1, 0.0, 0.0));
    let w = world(&[]);
    p.step(&w, &WalkConfig::PROVISIONAL, GRAVITY, &jumps(), DT);
    assert!(!p.grounded && p.velocity.x == 0.0, "{}", p.velocity);
    // A pad's throw is its own speed, whatever the ground did.
    let (_, mut p) = stands_on_a_slab(1.0, Vec3::ZERO);
    p.set_ground_velocity(Vec3::new(5.0, 0.0, 0.0));
    let up = Vec3::new(0.0, 12.0, 0.0);
    p.launch(up, AirControl::default());
    p.set_ground_velocity(Vec3::ZERO);
    assert_eq!(p.velocity, up);
}
