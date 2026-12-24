//! The two special particle effects of the `.pfx` files: the **atomic** effect (3 files, the flies of
//! `Flies_Rabbit.pfx`) and the **clouds** effect (22 files). Neither keeps particles: each frame the effect's whole
//! set is worked out again from the effect's time and put into the emitter's list (roadmap T04-055).
//!
//! **Atomic** is the original's rule, read in the renderer of `ProcRender.dll`: `member_1` rings turned about the
//! effect's centre, `member_2` particles on each ring, each ring on its own plane (the rings are spread evenly about
//! the effect's X axis); a particle sits at `radius * (A cos a + B sin (a * member_10))` where `a` runs round at
//! `member_9` radians a second, each particle behind the one before it by `member_11 * member_9 / count` radians;
//! its colour comes from the head gradient and its opacity from the trail gradient at its place in the ring, its size
//! from the trail-width graph, and its turn is `(place + effect ratio) * member_8` turns. **Chosen here:** the atlas
//! frame is `(particle + ring) % frames` (the original adds a number read from a register the decompiler lost); the
//! effect's stretch scales the radius and the sizes.
//!
//! **Clouds** is a **stand-in** read from the same renderer, with the numbers whose meaning the decompiler lost
//! chosen: `member_1` puffs on a dome about the effect's centre, each a quad facing the
//! centre at a distance between `member_2` and `member_3` (plus `member_10`), at a heading that turns slowly (period
//! `member_8`) and a pitch between `member_4` and `member_5` degrees, as big as `member_6 x (0.5 + member_7 x r)` with
//! `r` its frame's number; a puff lives for `member_9` seconds and shows two cloud frames that cross-fade (the
//! first fades out in the second half of its life, the next fades in during the first), coloured between `member_11`
//! and `member_12`. Only effects with `member_13` set draw (the others are the sun glare stage, which is not
//! read: `member_26`, `member_16` to `member_22`). Quads are square, their numbers hashed from the puff's number.
//! `member_14` does not move the puffs: it is the point the shafts of light of the second stage come from (or the
//! effect's relevant entity in its place, T01-177), and that stage is not drawn (T09-817).

use std::f32::consts::TAU;

use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::pfx::{AtomicEffect, CloudsEffect, ParticleEffect};

use crate::curve::{argb_to_rgba, gradient_color, hashed_unit, sample};
use crate::sim::{Particle, Placement};

/// A particle with nothing but what a drawn quad needs.
fn quad(position: Vec3, size: f32, angle: f32, color: [f32; 4], frame: u32) -> Particle {
    Particle {
        position,
        speed: 0.0,
        direction: Vec3::NEG_Z,
        up: Vec3::Y,
        angle,
        spin: 0.0,
        size,
        birth_size: size,
        born: 0.0,
        life: f32::MAX,
        rand: 0.0,
        color,
        frame: Some(frame),
    }
}

/// The number of frames of an effect's atlas, at least one.
fn frames(pe: &ParticleEffect) -> u32 {
    (pe.texture.columns.max(1) * pe.texture.rows.max(1)).max(1)
}

/// The atomic effect `a` at `time` seconds (its ratio `ratio`), placed at `origin`, as particles in `out`.
pub(crate) fn atomic(
    a: &AtomicEffect,
    pe: &ParticleEffect,
    origin: &Placement,
    time: f32,
    ratio: f32,
    stretch: f32,
    out: &mut Vec<Particle>,
) {
    out.clear();
    let (rings, per_ring) = (
        a.member_1.clamp(0, 64) as u32,
        a.member_2.clamp(0, 512) as u32,
    );
    if rings == 0 || per_ring == 0 {
        return;
    }
    let [turns, speed, squeeze, lag] = a.floats_8_to_11;
    let (x, y, z) = (
        origin.rotation * Vec3::X,
        origin.rotation * Vec3::Y,
        origin.rotation * Vec3::Z,
    );
    let radius = a.member_3 * stretch;
    let atlas = frames(pe);
    let step = lag / per_ring as f32 * speed;
    for k in 0..rings {
        let (s, c) = ((k + 1) as f32 * TAU / rings as f32).sin_cos();
        let (u_axis, v_axis) = ((x * s + y * c) * radius, (x * s + z * c) * radius);
        let base = time * speed + k as f32 / rings as f32 * TAU;
        for j in 0..per_ring {
            let angle = base - j as f32 * step;
            let at = origin.position + u_axis * angle.cos() + v_axis * (angle * squeeze).sin();
            let place = j as f32 / per_ring as f32;
            let head = gradient_color(&a.head_gradient, place);
            let tail = gradient_color(&a.trail_gradient, place);
            out.push(quad(
                at,
                sample(&a.trail_width, place) * stretch,
                (place + ratio) * turns * TAU,
                [head[0], head[1], head[2], tail[3]],
                (j + k) % atlas,
            ));
        }
    }
}

/// A number in `[0, 1)` of puff `i`, number `n` of its numbers, for an effect seeded `seed`.
fn roll(seed: u32, i: u32, n: u32) -> f32 {
    hashed_unit(
        (seed
            .wrapping_mul(31)
            .wrapping_add(i)
            .wrapping_mul(17)
            .wrapping_add(n)) as i32,
    )
}

/// The colour `t` of the way from `from` to `to`.
fn mix(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|c| from[c] + (to[c] - from[c]) * t)
}

/// The clouds effect `c` at `time` seconds, placed at `origin`, as particles in `out` (module documentation: a
/// stand-in).
pub(crate) fn clouds(
    c: &CloudsEffect,
    pe: &ParticleEffect,
    origin: &Placement,
    time: f32,
    stretch: f32,
    seed: u32,
    out: &mut Vec<Particle>,
) {
    out.clear();
    if !c.member_13 {
        return;
    }
    let puffs = c.member_1.clamp(0, 256) as u32;
    let [
        near,
        far,
        pitch_low,
        pitch_high,
        scale,
        spread,
        turn_period,
        life,
        push,
    ] = c.floats_2_to_10;
    let atlas = frames(pe);
    let [from, to] = c.colors_11_12.map(argb_to_rgba);
    let centre = origin.position;
    let life = life.max(0.01);
    for i in 0..puffs {
        let cycle = time / life + roll(seed, i, 0);
        let (whole, phase) = (cycle.floor(), cycle - cycle.floor());
        let frame_a = (whole as i64).rem_euclid(i64::from(atlas)) as u32;
        let frame_b = (frame_a + 1) % atlas;
        let rate = if turn_period == 0.0 {
            0.0
        } else {
            roll(seed, i, 1) * 2.0 / -turn_period
        };
        let heading = (time - turn_period) * rate + roll(seed, i, 2) * TAU;
        let pitch = (pitch_low + (pitch_high - pitch_low) * roll(seed, i, 3)).to_radians();
        let turned =
            origin.rotation * Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch);
        let distance = (near + (far - near) * roll(seed, i, 4) + push) * stretch;
        let at = centre + turned * (Vec3::NEG_Z * distance) - Vec3::Y * (push * stretch);
        let size_of = |frame: u32| ((roll(seed, frame, 5) * spread + 0.5) * scale).max(0.001);
        let size = (size_of(frame_a) + (size_of(frame_b) - size_of(frame_a)) * phase) * stretch;
        let tint_of = |frame: u32| mix(from, to, roll(seed, frame, 6));
        let tint = mix(tint_of(frame_a), tint_of(frame_b), phase);
        let fade_out = if phase <= 0.5 {
            1.0
        } else {
            (1.0 - phase) * 2.0
        };
        let fade_in = if phase >= 0.5 { 1.0 } else { phase * 2.0 };
        for (frame, fade) in [(frame_a, fade_out), (frame_b, fade_in)] {
            if fade <= 0.0 {
                continue;
            }
            let mut particle = quad(at, size, 0.0, tint, frame);
            particle.color[3] *= fade;
            particle.direction = turned * Vec3::NEG_Z;
            particle.up = turned * Vec3::Y;
            out.push(particle);
        }
    }
}

#[cfg(test)]
#[path = "special_tests.rs"]
mod tests;
