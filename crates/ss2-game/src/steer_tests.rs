//! Tests of `crate::steer`: the feelers and the de-blocking (T09-130, T09-136).

use super::*;

const DT: f32 = 1.0 / 60.0;
const STEP: Vec3 = Vec3::new(0.0, 0.0, -0.14);

/// The step -z of a puppet at `at`.
fn walk(at: Vec3, touch: Option<Vec3>) -> Walk {
    Walk {
        at,
        wanted: STEP,
        dt: DT,
        acceleration: 0.0,
        touch,
        turns_aside: true,
    }
}

/// One step with nothing in the feelers' way.
fn step(steer: &mut Steering, at: Vec3, touch: Option<Vec3>) -> Vec3 {
    steer.adjust(Switches::default(), &walk(at, touch), &mut |_| None)
}

/// The turn from -z of `v`, degrees, positive to the left (-x).
fn turn_of(v: Vec3) -> f32 {
    heading(v).to_degrees()
}

#[test]
fn a_puppet_that_moves_freely_is_not_steered() {
    let mut steer = Steering::for_key(1);
    let mut at = Vec3::ZERO;
    for _ in 0..300 {
        let out = step(&mut steer, at, None);
        assert_eq!(out, STEP);
        at += out;
    }
    assert_eq!(steer.mode(), Mode::Straight);
    assert_eq!(steer.deblock_count(), 0);
}

#[test]
fn a_puppet_held_for_a_second_walks_off_in_another_direction_for_a_while() {
    let mut steer = Steering::for_key(7);
    let at = Vec3::ZERO;
    let mut engaged = None;
    for tick in 0..400 {
        let out = step(&mut steer, at, None);
        if steer.mode() == Mode::Deblocking {
            engaged = Some((tick, out));
            break;
        }
    }
    let (tick, out) = engaged.expect("it was held and never de-blocked");
    // The timer starts at up to 0.2 s and passes a second.
    assert!((47..=61).contains(&tick), "de-blocked at tick {tick}");
    // The speed is unchanged, the direction is in the original's lopsided range.
    assert!((out.length() - STEP.length()).abs() < 1e-5, "{out:?}");
    let turn = turn_of(out).to_radians();
    assert!((-DEBLOCK_RIGHT..=DEBLOCK_LEFT).contains(&turn), "{turn}");
    // It keeps that heading for one to two seconds, then goes back to the mover's own step.
    let mut walked = 0;
    while steer.mode() == Mode::Deblocking && walked < 400 {
        let next = step(&mut steer, at, None);
        if steer.mode() == Mode::Deblocking {
            assert!((next - out).length() < 1e-4, "{next:?} {out:?}");
        }
        walked += 1;
    }
    assert!((59..=122).contains(&walked), "{walked} ticks");
    assert_eq!(steer.deblock_count(), 1);
}

/// What counts is a quarter of the way from a standing start in a second: 8.4 m/s wanted.
#[test]
fn a_puppet_that_gets_a_quarter_of_its_way_is_not_blocked() {
    let creeps = |share: f32, acceleration: f32| {
        let mut steer = Steering::for_key(3);
        let mut at = Vec3::ZERO;
        for _ in 0..600 {
            let what = Walk {
                acceleration,
                ..walk(at, None)
            };
            let _ = steer.adjust(Switches::default(), &what, &mut |_| None);
            at += STEP * share;
        }
        steer.deblock_count()
    };
    assert_eq!(creeps(0.35, 0.0), 0);
    assert!(creeps(0.2, 0.0) > 0);
    // 4 m/s2: 2 m in the first second, so a share of 0.2 (1.7 m) is progress enough.
    assert_eq!(creeps(0.2, 4.0), 0);
}

#[test]
fn the_record_switches_turn_the_two_behaviours_off() {
    let off = Switches {
        feelers: false,
        deblocking: false,
    };
    let touch = Some(Vec3::new(0.0, 1.0, -0.5));
    let mut steer = Steering::for_key(7);
    for _ in 0..600 {
        let out = steer.adjust(off, &walk(Vec3::ZERO, touch), &mut |_| Some(0.5));
        assert_eq!(out, STEP);
    }
    assert_eq!(steer.mode(), Mode::Straight);
    let de_blocking_only = Switches {
        feelers: false,
        deblocking: true,
    };
    let mut steer = Steering::for_key(7);
    for _ in 0..200 {
        let _ = steer.adjust(de_blocking_only, &walk(Vec3::ZERO, touch), &mut |_| {
            Some(0.5)
        });
    }
    assert_eq!(steer.feeler_count(), 0);
    assert!(steer.deblock_count() >= 1);
}

#[test]
fn a_puppet_that_touched_something_walks_along_it_to_the_side_its_way_leans_to() {
    // The thing is half a metre ahead, a little to the right (+x): it goes left of it.
    for (x, side) in [(0.1, 1.0), (-0.1, -1.0)] {
        let touch = Vec3::new(x, 1.0, -0.5);
        let reach = Vec3::new(x, 0.0, -0.5).length();
        let ahead = turn_of(touch);
        let walks = |distance: f32| {
            let mut steer = Steering::for_key(5);
            let mut asked = Vec::new();
            let out = steer.adjust(
                Switches::default(),
                &walk(Vec3::ZERO, Some(touch)),
                &mut |p| {
                    asked.push(p);
                    Some(distance)
                },
            );
            assert_eq!(asked.len(), 1, "the ray is enough");
            assert!((asked[0].height - 0.9).abs() < 1e-5);
            assert!((asked[0].reach - 2.0 * reach).abs() < 1e-5);
            assert!((out.length() - STEP.length()).abs() < 1e-5);
            turn_of(out) - ahead
        };
        // As far as it was touched: at right angles. Twice as far: 22.5 degrees back to it. Half
        // as far: 11.25 degrees away from it.
        assert!((walks(reach) - 90.0 * side).abs() < 0.01);
        assert!((walks(2.0 * reach) - 67.5 * side).abs() < 0.01);
        assert!((walks(0.5 * reach) - 101.25 * side).abs() < 0.01);
    }
}

#[test]
fn a_thick_feeler_follows_a_ray_that_met_nothing_when_the_floor_is_far_enough() {
    let radii = |height: f32| {
        let mut steer = Steering::for_key(5);
        let mut asked = Vec::new();
        let touch = Some(Vec3::new(0.1, height, -0.5));
        let _ = steer.adjust(Switches::default(), &walk(Vec3::ZERO, touch), &mut |p| {
            asked.push(p.radius);
            None
        });
        asked
    };
    let reach = Vec3::new(0.1, 0.0, -0.5).length();
    assert_eq!(radii(1.0), [0.0, 0.5 * reach]);
    assert_eq!(radii(0.3), [0.0]);
}

#[test]
fn the_steering_ends_past_the_thing_or_when_its_way_is_turned_back() {
    let touch = Some(Vec3::new(0.1, 1.0, -0.5));
    // Clear rays, and it has gained more than half the reach: straight on.
    let mut steer = Steering::for_key(5);
    let _ = steer.adjust(Switches::default(), &walk(Vec3::ZERO, touch), &mut |_| {
        Some(0.5)
    });
    assert_eq!(steer.mode(), Mode::Feeling(1));
    let out = step(&mut steer, Vec3::new(-0.3, 0.0, -0.2), None);
    assert_ne!(out, STEP, "not past it yet");
    assert_eq!(step(&mut steer, Vec3::new(-0.3, 0.0, -0.3), None), STEP);
    assert_eq!(steer.mode(), Mode::Straight);
    // It gains nothing and the rays are clear: the way turns to the thing's side at 180 degrees a
    // second, 30 degrees off it.
    let mut steer = Steering::for_key(5);
    let first = turn_of(step(&mut steer, Vec3::ZERO, touch));
    let mut last = first;
    for _ in 0..10 {
        last = turn_of(step(&mut steer, Vec3::ZERO, None));
    }
    assert!((first - last - 30.0).abs() < 0.1, "{first} {last}");
}

#[test]
fn a_mover_that_turns_round_at_a_wall_is_not_steered() {
    let mut steer = Steering::for_key(5);
    let what = Walk {
        turns_aside: false,
        ..walk(Vec3::ZERO, Some(Vec3::new(0.1, 1.0, -0.5)))
    };
    let out = steer.adjust(Switches::default(), &what, &mut |_| Some(0.5));
    assert_eq!((out, steer.mode()), (STEP, Mode::Straight));
}

#[test]
fn a_puppet_that_wants_nothing_resets_its_steering() {
    let mut steer = Steering::for_key(9);
    for _ in 0..90 {
        let _ = step(&mut steer, Vec3::ZERO, None);
    }
    assert_eq!(steer.mode(), Mode::Deblocking);
    let stands = Walk {
        wanted: Vec3::ZERO,
        ..walk(Vec3::ZERO, None)
    };
    let out = steer.adjust(Switches::default(), &stands, &mut |_| None);
    assert_eq!(out, Vec3::ZERO);
    assert_eq!(steer.mode(), Mode::Straight);
}

#[test]
fn the_draws_are_deterministic_and_differ_by_puppet() {
    let heading = |key: u64| {
        let mut steer = Steering::for_key(key);
        loop {
            let out = step(&mut steer, Vec3::ZERO, None);
            if steer.mode() == Mode::Deblocking {
                return out;
            }
        }
    };
    assert_eq!(heading(11), heading(11));
    assert_ne!(heading(11), heading(12));
}

/// T09-855: what is left of a de-blocking's time is no time held: stopped in the middle of one, it
/// is blocked again only after a second of being held.
#[test]
fn a_puppet_stopped_while_it_de_blocks_does_not_start_again_at_once() {
    let mut steer = Steering::for_key(9);
    for _ in 0..90 {
        let _ = step(&mut steer, Vec3::ZERO, None);
        if steer.mode() == Mode::Deblocking {
            break;
        }
    }
    assert_eq!(steer.mode(), Mode::Deblocking);
    let stands = Walk {
        wanted: Vec3::ZERO,
        ..walk(Vec3::ZERO, None)
    };
    let _ = steer.adjust(Switches::default(), &stands, &mut |_| None);
    for _ in 0..30 {
        assert_eq!(step(&mut steer, Vec3::ZERO, None), STEP);
    }
    assert_eq!(steer.deblock_count(), 1);
}
