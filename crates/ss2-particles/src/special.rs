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
//! and `member_12`. Only effects with `member_13` set draw them. Quads are square, their numbers hashed from the
//! puff's number.
//!
//! **Shafts of light** (T04-186) fall through the puffs of a clouds effect with `member_26` set (one campaign level's,
//! `1_8_BossArena`), from the point `member_14` in the effect's own axes, which does not move the puffs (T09-817). A
//! puff whose inner face looks within `member_16` hundredths of a right angle of the light's way has `member_20` of them,
//! the brighter the straighter the light falls on it. Each is a strip across the light's way, through a place within
//! `member_19` of the puff's size about its middle, `member_17 x (0.5 + member_18 x r)` wide there and wider the further
//! from the source, down to the height of the effect plus `member_30`. Its colour lies between `member_28` and
//! `member_29` and swells and fades by up to `member_21` in `member_22` seconds. They have the effect's second texture
//! and blending. **Stand-ins:** the hashed numbers, as for the puffs, and the effect's relevant entity, which would take
//! the place of `member_14`, is not read (T01-177).

use std::f32::consts::TAU;

use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::pfx::{AtomicEffect, CloudsEffect, ParticleEffect};

use crate::curve::{argb_to_rgba, gradient_color, hashed_unit, sample};
use crate::sim::{Particle, Placement, Shaft};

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

/// The clouds effect `c` at `time` seconds, placed at `origin`, as particles in `out` and its shafts of
/// light in `shafts` (module documentation: a stand-in).
#[allow(clippy::too_many_arguments)]
pub(crate) fn clouds(
    c: &CloudsEffect,
    pe: &ParticleEffect,
    origin: &Placement,
    time: f32,
    stretch: f32,
    seed: u32,
    out: &mut Vec<Particle>,
    shafts: &mut Vec<Shaft>,
) {
    out.clear();
    shafts.clear();
    if !c.member_13 && !c.member_26 {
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
            ((roll(seed, i, 1) - 0.5) * 1.75 + 1.0) / -turn_period
        };
        let heading = (time - turn_period) * rate + roll(seed, i, 2) * TAU;
        let pitch = (pitch_low + (pitch_high - pitch_low) * roll(seed, i, 3)).to_radians();
        let turned =
            origin.rotation * Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch);
        let distance = (near + (far - near) * roll(seed, i, 4) + push) * stretch;
        let at = centre + turned * (Vec3::NEG_Z * distance) - Vec3::Y * (push * stretch);
        let size_of = |frame: u32| ((roll(seed, frame, 5) * spread + 0.5) * scale).max(0.001);
        let size = (size_of(frame_a) + (size_of(frame_b) - size_of(frame_a)) * phase) * stretch;
        if c.member_26 {
            let puff = Puff {
                number: i,
                at,
                turned,
                size,
                frames: (frame_a, frame_b),
                phase,
            };
            shafts_through(c, origin, &puff, time, stretch, seed, shafts);
        }
        if !c.member_13 {
            continue;
        }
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

/// A puff of cloud as the light falls through it.
struct Puff {
    /// Which one.
    number: u32,
    /// Its middle.
    at: Vec3,
    /// How it is turned: it looks at the effect's centre along its own +Z.
    turned: Quat,
    /// How big it is.
    size: f32,
    /// The two frames it shows, and how far it is from the first to the second.
    frames: (u32, u32),
    /// 0 at the first frame, 1 at the second.
    phase: f32,
}

/// The shafts of light through `puff` of the clouds effect `c` (module documentation), added to `out`.
fn shafts_through(
    c: &CloudsEffect,
    origin: &Placement,
    puff: &Puff,
    time: f32,
    stretch: f32,
    seed: u32,
    out: &mut Vec<Shaft>,
) {
    let [widest_angle, width, width_spread, scatter] = c.floats_16_to_19;
    let [flicker, flicker_period] = c.floats_21_22;
    let source = origin.position + origin.rotation * (Vec3::from_array(c.member_14) * stretch);
    let light = (puff.at - source).normalize_or_zero();
    let least = (widest_angle * std::f32::consts::PI / 200.0).cos();
    let straight = light.dot(puff.turned * Vec3::Z);
    if light == Vec3::ZERO || straight <= least || least >= 1.0 {
        return;
    }
    let brightness = (straight - least) / (1.0 - least);
    let across = light
        .cross(puff.at - origin.position)
        .normalize_or(puff.turned * Vec3::X);
    let floor = origin.position.y + c.member_30 * stretch;
    let [from, to] = c.colors_28_29.map(argb_to_rgba);
    let between = |a: f32, b: f32| a + (b - a) * puff.phase;
    for k in 0..c.member_20.clamp(0, 32) as u32 {
        // Its own numbers, apart from the puffs'; those of its place and width go with the puff's two frames.
        let own = 0x1_0000 + puff.number * 32 + k;
        let of_frame = |frame: u32, n: u32| {
            roll(
                seed,
                own.wrapping_add((frame + 1).wrapping_mul(0x1_0000)),
                n,
            )
        };
        let blended = |n: u32| between(of_frame(puff.frames.0, n), of_frame(puff.frames.1, n));
        let wide = ((blended(0) * width_spread + 0.5) * width).max(0.001) * stretch;
        let aside = Vec3::new(blended(1) - 0.5, blended(2) - 0.5, 0.0) * (puff.size * scatter);
        let middle = puff.at + puff.turned * aside;
        let swell = if flicker_period == 0.0 {
            0.0
        } else {
            ((roll(seed, own, 0) - 0.5 + time) / flicker_period * TAU).sin()
        };
        let lit = brightness * (1.0 - (swell + 1.0) * 0.5 * flicker.clamp(0.0, 1.0));
        let top = [
            middle - across * (wide * 0.5),
            middle + across * (wide * 0.5),
        ];
        let foot = top.map(|p| {
            let fall = (source.y - p.y).abs().max(0.001);
            source + (p - source) * ((source.y - floor) / fall)
        });
        out.push(Shaft {
            corners: [top[0], foot[0], foot[1], top[1]],
            color: mix(from, to, roll(seed, own, 1)).map(|v| v * lit),
        });
    }
}

#[cfg(test)]
#[path = "special_tests.rs"]
mod tests;
