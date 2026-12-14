use ss2_core::math::{Vec2, Vec3};

use super::*;

const H: f32 = 2.2;
const DT: f32 = 1.0 / 60.0;
const SPEED: f32 = 7.5;

/// An upright capsule of radius `radius` and `height` tall standing at `at`.
fn body(id: u64, at: Vec3, radius: f32, height: f32) -> Solid {
    let half_height = (height * 0.5 - radius).max(0.0);
    Solid {
        id,
        parts: vec![Part {
            centre: at + Vec3::Y * (radius + half_height),
            half: Vec2::ZERO,
            radius,
            half_height,
        }],
        share: 0.0,
        heavy: false,
    }
}

fn flat(v: Vec3) -> f32 {
    v.x.hypot(v.z)
}

/// Walk `velocity` for `seconds` among `solids`, in an empty level.
fn walk(mut at: Vec3, velocity: Vec3, solids: &[Solid], seconds: f32) -> Vec3 {
    for _ in 0..(seconds / DT) as usize {
        at += limit(velocity, at, H, solids, DT) * DT;
    }
    at
}

fn nothing_in_the_way(_: Vec3, _: Vec3) -> bool {
    true
}

#[test]
fn he_stops_at_a_body_and_does_not_walk_through_it() {
    let solids = [body(1, Vec3::new(5.0, 0.0, 0.0), 0.5, 2.1)];
    let at = walk(Vec3::ZERO, Vec3::X * SPEED, &solids, 2.0);
    let apart = 5.0 - at.x;
    let radii = 0.5 + crate::player_hull::PLAYER_HULL_RADIUS;
    assert!((apart - player_spacing(radii)).abs() < 0.02, "{at}");
}

#[test]
fn a_boss_does_not_let_his_eyes_in() {
    // A trunk 10 m across that reaches below its feet, so it is that wide where the player is.
    let solids = [body(1, Vec3::new(12.0, -5.0, 0.0), 5.0, 20.0)];
    let at = walk(Vec3::ZERO, Vec3::X * SPEED, &solids, 3.0);
    assert!(12.0 - at.x > 5.0, "inside the boss: {at}");
}

#[test]
fn he_slides_round_a_body_he_meets_off_its_middle() {
    let solids = [body(1, Vec3::new(3.0, 0.0, 0.3), 0.5, 2.1)];
    let at = walk(Vec3::ZERO, Vec3::X * SPEED, &solids, 2.0);
    assert!(at.x > 6.0, "{at}");
}

#[test]
fn a_body_over_his_head_or_under_his_feet_is_not_in_the_way() {
    let flier = body(1, Vec3::new(2.0, 3.0, 0.0), 0.5, 1.0);
    let at = walk(Vec3::ZERO, Vec3::X * SPEED, &[flier], 1.0);
    assert!(at.x > 6.0, "{at}");
}

#[test]
fn from_inside_a_body_every_way_out_is_open_and_no_way_further_in() {
    let solids = [body(1, Vec3::ZERO, 1.0, 3.0)];
    let at = Vec3::new(0.4, 0.0, 0.0);
    let out = limit(Vec3::X * SPEED, at, H, &solids, DT);
    assert!((out.x - SPEED).abs() < 1e-3, "{out}");
    let along = limit(Vec3::Z * SPEED, at, H, &solids, DT);
    assert!((along.z - SPEED).abs() < 1e-3, "{along}");
    let deeper = limit(Vec3::NEG_X * SPEED, at, H, &solids, DT);
    assert!(deeper.length() < 1e-3, "{deeper}");
    // And it pushes him out when he asks for nothing.
    let push = push_out(at, H, &solids, false);
    assert!(push.velocity.x > 1.0, "{push:?}");
    // One that appears right on him too.
    assert!(push_out(Vec3::ZERO, H, &solids, false).velocity.length() > 1.0);
}

#[test]
fn he_is_held_up_and_slides_off_a_head() {
    let solids = [body(1, Vec3::ZERO, 0.5, 2.1)];
    let on_top = Vec3::new(0.1, 1.8, 0.0);
    let push = push_out(on_top, H, &solids, true);
    assert!(push.held_up && push.velocity.x > 0.0, "{push:?}");
    assert!(!push_out(Vec3::new(3.0, 0.0, 0.0), H, &solids, false).held_up);
}

#[test]
fn the_light_give_way_and_the_heavy_do_not() {
    // A chicken, a Kleer, a zombie soldier at their mechanisms' masses.
    assert!(push_share(10.0, 40.0) > 0.9);
    assert!(push_share(70.0, 40.0) > 0.5);
    assert!(push_share(130.0, 40.0) > 0.4);
    // An albino holds against the player's drive, and so does a boss.
    assert_eq!(push_share(850.0, 40.0), 0.0);
    assert_eq!(push_share(10_000.0, 40.0), 0.0);
}

#[test]
fn walking_into_a_light_one_shoves_it_ahead() {
    let mut solid = body(1, Vec3::new(0.9, 0.0, 0.0), 0.5, 2.1);
    solid.share = push_share(60.0, 40.0);
    let moved = shoves(Vec3::X * SPEED, Vec3::ZERO, H, &[solid.clone()], DT);
    assert!(moved.len() == 1 && moved[0].1.x > 0.0, "{moved:?}");
    assert!(shoves(Vec3::NEG_X * SPEED, Vec3::ZERO, H, &[solid], DT).is_empty());
}

/// `n` bodies touching a player at the origin, evenly round him.
fn ring(n: u16, heavy: bool) -> Vec<Solid> {
    (0..n)
        .map(|i| {
            let angle = f32::from(i) / f32::from(n) * std::f32::consts::TAU;
            let at = Vec3::new(angle.cos(), 0.0, angle.sin()) * player_spacing(1.0);
            let mut solid = body(u64::from(i) + 1, at, 0.5, 3.0);
            solid.heavy = heavy;
            solid
        })
        .collect()
}

/// Hold `wish` for `seconds` as the walker does, and where that leaves him.
fn push_at(wish: Vec3, solids: &[Solid], seconds: f32) -> Vec3 {
    let mut at = Vec3::ZERO;
    let mut grip = Grip::default();
    for _ in 0..(seconds / DT) as usize {
        grip.close(at, H, solids, true, DT);
        let active: Vec<Solid> = solids
            .iter()
            .filter(|s| !grip.passes(s.id))
            .cloned()
            .collect();
        let from = at;
        at += limit(wish, at, H, &active, DT) * DT;
        let stuck = (at - from).dot(wish.normalize()) < 0.25 * wish.length() * DT;
        let holders = if stuck {
            Grip::holders(at, H, wish, &active)
        } else {
            Vec::new()
        };
        let enclosed = || !way_out(at, H, &active, &nothing_in_the_way);
        grip.step(&holders, &active, enclosed, DT);
    }
    at
}

#[test]
fn surrounded_he_gets_out_whichever_way_he_pushes_even_by_bosses() {
    for heavy in [false, true] {
        let solids = ring(8, heavy);
        assert!(!way_out(Vec3::ZERO, H, &solids, &nothing_in_the_way));
        for i in 0..12u16 {
            let angle = f32::from(i) / 12.0 * std::f32::consts::TAU;
            let at = push_at(
                Vec3::new(angle.cos(), 0.0, angle.sin()) * SPEED,
                &solids,
                3.0,
            );
            assert!(flat(at) > 3.0, "held at {at}, heavy {heavy}, heading {i}");
        }
    }
}

#[test]
fn a_body_jammed_in_the_only_way_gives_after_a_while_unless_it_is_heavy() {
    // Head-on into one body, in a level with room behind: he has a way out, so a heavy one
    // holds and a small one lets him squeeze past in the end.
    let at = |heavy: bool, seconds: f32| {
        let mut solid = body(1, Vec3::new(1.0, 0.0, 0.0), 0.5, 2.1);
        solid.heavy = heavy;
        push_at(Vec3::X * SPEED, &[solid], seconds)
    };
    assert!(at(false, 1.0).x < 0.2);
    assert!(at(false, 3.0).x > 2.0);
    assert!(at(true, 6.0).x < 0.2);
}

#[test]
fn an_open_body_closes_once_he_is_clear_of_it() {
    let solids = ring(8, false);
    let mut grip = Grip::default();
    let holders: Vec<&Solid> = solids.iter().collect();
    grip.step(&holders, &solids, || true, 1.0);
    assert!(grip.passes(1));
    grip.close(Vec3::new(0.5, 0.0, 0.0), H, &solids, true, 1.0);
    assert!(grip.passes(1), "closed on him while he walks through it");
    grip.close(Vec3::new(20.0, 0.0, 0.0), H, &solids, true, 1.0);
    assert!(!grip.passes(1));
    grip.step(&holders, &solids, || true, 1.0);
    grip.close(Vec3::new(0.5, 0.0, 0.0), H, &solids, false, 1.0);
    assert!(!grip.passes(1), "open round a player who stopped");
}
