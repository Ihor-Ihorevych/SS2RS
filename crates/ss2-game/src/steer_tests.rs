//! Tests of `crate::steer`: the feelers and the de-blocking (T09-130).

use super::*;

const DT: f32 = 1.0 / 60.0;
const STEP: Vec3 = Vec3::new(0.0, 0.0, -0.14);

fn open(_: Vec3, _: f32) -> bool {
    true
}

#[test]
fn a_puppet_that_moves_freely_is_not_steered() {
    let mut steer = Steering::for_key(1);
    let mut at = Vec3::ZERO;
    for _ in 0..300 {
        let out = steer.adjust(Switches::default(), at, STEP, DT, None, &mut open);
        assert_eq!(out, STEP);
        at += out;
        steer.note_move(false);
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
        steer.note_move(true);
        let out = steer.adjust(Switches::default(), at, STEP, DT, None, &mut open);
        if steer.mode() == Mode::Deblocking {
            engaged = Some((tick, out));
            break;
        }
    }
    let (tick, out) = engaged.expect("it was held and never de-blocked");
    // The timer starts at up to half a second and passes a second: within 0.5 and 1.1 s.
    assert!((30..=70).contains(&tick), "de-blocked at tick {tick}");
    // The speed is unchanged, the direction is within a quarter turn of the wanted one.
    assert!((out.length() - STEP.length()).abs() < 1e-5, "{out:?}");
    assert!(out.normalize().dot(STEP.normalize()) >= -1e-3, "{out:?}");
    // It keeps that heading for one to two seconds, then goes back to the mover's own step.
    let mut walked = 0;
    while steer.mode() == Mode::Deblocking && walked < 400 {
        let next = steer.adjust(Switches::default(), at, STEP, DT, None, &mut open);
        if steer.mode() == Mode::Deblocking {
            assert!(
                (next - out).length() < 1e-4,
                "heading kept: {next:?} {out:?}"
            );
        }
        walked += 1;
    }
    assert!(
        (55..=125).contains(&walked),
        "de-blocked for {walked} ticks"
    );
    assert_eq!(steer.deblock_count(), 1);
}

#[test]
fn a_puppet_that_is_not_held_does_not_de_block_however_slowly_it_goes() {
    let mut steer = Steering::for_key(3);
    let at = Vec3::ZERO;
    for _ in 0..600 {
        // It turns on the spot: the mover wants to move but nothing holds the body.
        steer.note_move(false);
        let _ = steer.adjust(Switches::default(), at, STEP, DT, None, &mut open);
    }
    assert_eq!(steer.deblock_count(), 0);
}

#[test]
fn the_record_switches_turn_the_two_behaviours_off() {
    let off = Switches {
        feelers: false,
        deblocking: false,
    };
    let mut steer = Steering::for_key(7);
    for _ in 0..600 {
        steer.note_move(true);
        let out = steer.adjust(off, Vec3::ZERO, STEP, DT, Some(Vec3::Z), &mut open);
        assert_eq!(out, STEP);
    }
    assert_eq!(steer.mode(), Mode::Straight);
    let de_blocking_only = Switches {
        feelers: false,
        deblocking: true,
    };
    let mut steer = Steering::for_key(7);
    for _ in 0..200 {
        steer.note_move(true);
        let _ = steer.adjust(
            de_blocking_only,
            Vec3::ZERO,
            STEP,
            DT,
            Some(Vec3::Z),
            &mut open,
        );
    }
    assert_eq!(steer.feeler_count(), 0);
    assert!(steer.deblock_count() >= 1);
}

#[test]
fn the_feelers_turn_a_puppet_that_met_a_wall_towards_the_clear_side_and_back_again() {
    let mut steer = Steering::for_key(5);
    let wall = Some(Vec3::Z);
    // The wall is ahead (the puppet goes -z, the wall's normal is +z). The +x side is blocked and
    // the -x one clear.
    let mut clear = |direction: Vec3, _reach: f32| direction.x < 0.1;
    let first = steer.adjust(Switches::default(), Vec3::ZERO, STEP, DT, wall, &mut clear);
    assert!(
        matches!(steer.mode(), Mode::Feeling(_)),
        "{:?}",
        steer.mode()
    );
    assert_eq!(steer.feeler_count(), 1);
    // It turns away while the straight way is blocked, to the clear side.
    let mut out = first;
    for _ in 0..20 {
        out = steer.adjust(
            Switches::default(),
            Vec3::ZERO,
            STEP,
            DT,
            None,
            &mut |direction, _| direction.x < -0.3,
        );
    }
    assert!(out.x < 0.0, "turned to the clear side (-x): {out:?}");
    assert!((out.length() - STEP.length()).abs() < 1e-4);
    // The straight way is clear again: it turns back and the steering ends.
    let mut ticks = 0;
    while steer.mode() != Mode::Straight && ticks < 200 {
        out = steer.adjust(Switches::default(), Vec3::ZERO, STEP, DT, None, &mut open);
        ticks += 1;
    }
    assert_eq!(steer.mode(), Mode::Straight);
    assert!(ticks < 200 && out.x.abs() < 1e-3, "{out:?}");
}

#[test]
fn a_puppet_that_wants_nothing_resets_its_steering() {
    let mut steer = Steering::for_key(9);
    for _ in 0..90 {
        steer.note_move(true);
        let _ = steer.adjust(Switches::default(), Vec3::ZERO, STEP, DT, None, &mut open);
    }
    assert_eq!(steer.mode(), Mode::Deblocking);
    let out = steer.adjust(
        Switches::default(),
        Vec3::ZERO,
        Vec3::ZERO,
        DT,
        None,
        &mut open,
    );
    assert_eq!(out, Vec3::ZERO);
    assert_eq!(steer.mode(), Mode::Straight);
}

#[test]
fn the_draws_are_deterministic_and_differ_by_puppet() {
    let heading = |key: u64| {
        let mut steer = Steering::for_key(key);
        loop {
            steer.note_move(true);
            let out = steer.adjust(Switches::default(), Vec3::ZERO, STEP, DT, None, &mut open);
            if steer.mode() == Mode::Deblocking {
                return out;
            }
        }
    };
    assert_eq!(heading(11), heading(11));
    assert_ne!(heading(11), heading(12));
}
