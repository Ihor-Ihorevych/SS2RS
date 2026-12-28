//! The bullet tracers of the player's hitscan weapons (roadmap T09-014; `docs/re/hitscan-shot.md` section 6,
//! `docs/re/projectile-classes.md` 6.5 and 6.6).
//!
//! **The original's rule** (the two records of the global bullet parameters; the drawing read in the decompiled game
//! module): every pellet leaves a ribbon from where its ray started along its way, textured, alpha blended, flat in
//! the shot's own horizontal plane (it does not turn to the eye).
//!
//! * A **static** trail (Colt, Uzi, sniper) is as long as the pellet's way and lives 0.25 s. It widens from 2 to
//!   4 cm, its near end fades from 0.1 of its life and its far end from 0.7, and its texture repeats every 10 m.
//! * A **moving** trail (minigun, shotguns) is a piece 10 m long and 10 cm wide flying at 30 m/s, for as long as it
//!   takes to fly the pellet's way.
//!
//! **Presentation only.** **Chosen here**: the ribbon is cut into the texture's repeats (the particle sampler does not
//! wrap); at most [`MAX_TRAILS`] at once (the oldest goes first).

use std::collections::{BTreeMap, VecDeque};

use ss2_core::math::Vec3;
use ss2_game::combat_fx::{BulletTrail, CombatFx};
use ss2_render::{Renderer, TextureHandle};
use ss2_render_api::particles::{ParticleBlend, ParticleVertex};
use ss2_vfs::Vfs;

use crate::particles_view::picture;
use crate::projectile_render::GlowRun;

/// `sbt_fLifeTime`, seconds.
const STATIC_LIFE: f32 = 0.25;
/// `sbt_fTailDelayRatio` and `sbt_fHeadDelayRatio`: when the near and the far end start to fade.
const TAIL_DELAY: f32 = 0.1;
const HEAD_DELAY: f32 = 0.7;
/// `sbt_fStartWidth` and `sbt_fEndWidth`, metres.
const START_WIDTH: f32 = 0.02;
const END_WIDTH: f32 = 0.04;
/// `sbt_fTextureLength`, metres.
const TEXTURE_LENGTH: f32 = 10.0;
/// `mbt_fTrailLength`, `mbt_fTrailVelocity` and `mbt_fTrailWidth`.
const MOVING_LENGTH: f32 = 10.0;
const MOVING_VELOCITY: f32 = 30.0;
const MOVING_WIDTH: f32 = 0.1;
/// The textures of the static and the moving trail.
const TEXTURES: [&str; 2] = [
    "Content/SeriousSam2/Textures/Effects/Bullets/BulletTrail_01.tex",
    "Content/SeriousSam2/Textures/Effects/Bullets/BulletTrail_02.tex",
];
/// The vertex colour that leaves the texel as it is (the particle shader doubles it).
const NEUTRAL: u8 = 128;
/// The most trails at once. **Chosen.**
const MAX_TRAILS: usize = 256;

/// How long `trail` lives, seconds.
fn life(trail: &BulletTrail) -> f32 {
    if trail.moving {
        trail.length / MOVING_VELOCITY
    } else {
        STATIC_LIFE
    }
}

/// How much of an end that starts fading at `delay` is left at `t` of the trail's life.
fn fade(t: f32, delay: f32) -> f32 {
    if t <= delay {
        1.0
    } else {
        ((1.0 - t) / (1.0 - delay)).max(0.0)
    }
}

/// The triangles of `trail`, `age` seconds old: empty once it is over.
fn ribbon(trail: &BulletTrail, age: f32) -> Vec<ParticleVertex> {
    let mut out = Vec::new();
    let Some(along) = trail.direction.try_normalize() else {
        return out;
    };
    if !(0.0..life(trail)).contains(&age) {
        return out;
    }
    let right = along.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
    let t = age / life(trail);
    let (from, length, width, near_alpha, far_alpha) = if trail.moving {
        (age * MOVING_VELOCITY, MOVING_LENGTH, MOVING_WIDTH, 1.0, 1.0)
    } else {
        (
            0.0,
            trail.length,
            START_WIDTH + (END_WIDTH - START_WIDTH) * t,
            fade(t, TAIL_DELAY),
            fade(t, HEAD_DELAY),
        )
    };
    let side = right * width * 0.5;
    let mut done = 0.0;
    while done < length {
        let next = (done + TEXTURE_LENGTH).min(length);
        let corner = |at: f32, across: f32, v: f32| {
            let alpha = near_alpha + (far_alpha - near_alpha) * at / length;
            ParticleVertex {
                position: (trail.start + along * (from + at) + side * (across * 2.0 - 1.0))
                    .to_array(),
                uv: [across, v],
                color: [NEUTRAL, NEUTRAL, NEUTRAL, (alpha * 255.0).round() as u8],
            }
        };
        let v = (next - done) / TEXTURE_LENGTH;
        let (a, b, c, d) = (
            corner(done, 0.0, 0.0),
            corner(next, 0.0, v),
            corner(next, 1.0, v),
            corner(done, 1.0, 0.0),
        );
        out.extend([a, b, c, a, c, d]);
        done = next;
    }
    out
}

/// The tracers in flight.
#[derive(Default)]
pub(crate) struct Tracers {
    /// Each with the time it was made, oldest first.
    live: VecDeque<(BulletTrail, f32)>,
    /// Their pictures by path (`None`: could not be loaded, drawn white).
    textures: BTreeMap<String, Option<TextureHandle>>,
    /// The renderer's world generation they belong to.
    textures_for: Option<u64>,
}

impl Tracers {
    /// Note the trails among `events`, made at `time`.
    pub(crate) fn take(&mut self, events: &[CombatFx], time: f32) {
        for event in events {
            if let CombatFx::Trail(trail) = event {
                if self.live.len() >= MAX_TRAILS {
                    self.live.pop_front();
                }
                self.live.push_back((*trail, time));
            }
        }
    }

    /// The level goes back to an earlier state: no trail is in flight. Their textures stay.
    pub(crate) fn forget(&mut self) {
        self.live.clear();
    }

    /// The triangles of the trails still alive at `time`, a run for each kind.
    fn triangles(&mut self, time: f32) -> [Vec<ParticleVertex>; 2] {
        self.live
            .retain(|(trail, born)| time - born < life(trail) && time >= *born);
        let mut out = [Vec::new(), Vec::new()];
        for (trail, born) in &self.live {
            out[usize::from(trail.moving)].extend(ribbon(trail, time - born));
        }
        out
    }

    /// The static and the moving trail's pictures, read the first time.
    fn pictures(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs) -> [Option<TextureHandle>; 2] {
        let generation = renderer.world_generation();
        if self.textures_for != Some(generation) {
            self.textures.clear();
            self.textures_for = Some(generation);
        }
        TEXTURES.map(|path| picture(&mut self.textures, renderer, Some(vfs), path))
    }

    /// This frame's tracers, for the particle pass.
    pub(crate) fn runs(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        time: f32,
    ) -> Vec<GlowRun> {
        // On the level's first frame, not with the first bullet that leaves one (T03-109).
        let textures = self.pictures(renderer, vfs);
        let mut runs = Vec::new();
        for (kind, vertices) in self.triangles(time).into_iter().enumerate() {
            if vertices.is_empty() {
                continue;
            }
            let texture = textures[kind];
            runs.push(GlowRun {
                tiled: false,
                texture,
                blend: ParticleBlend::Alpha,
                vertices,
            });
        }
        runs
    }
}

#[cfg(test)]
#[path = "tracers_tests.rs"]
mod tests;
