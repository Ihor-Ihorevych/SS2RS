//! The glow of the crystals of the Kleerofski arena (T09-264): each is a flare as the level's lamps have, whose
//! colour fades to what `ss2_game::entities::GameplayWorld::diamond_flares` says, so that the crystal the beam waits
//! at, the next one to open, stands out. The renderer holds one list of flares, so these are sent together with the
//! level's own whenever a colour changed.

use std::collections::BTreeMap;

use ss2_core::math::Mat4;
use ss2_format_fx::lfx::FlareConfiguration;
use ss2_game::entities::DiamondFlare;
use ss2_render::{Renderer, TextureHandle};
use ss2_render_api::flares::{Flare, FlarePart};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::particles_view::read_texture;

/// The share of the way to its colour a flare keeps each step of the original's simulation, and how many there are in
/// a second.
const KEPT: f32 = 0.9;
const STEPS_PER_SECOND: f32 = 60.0;

/// What is sent of the crystals' flares.
#[derive(Default)]
pub(crate) struct DiamondGlow {
    /// The parts of each flare file.
    files: BTreeMap<String, Vec<FlarePart<TextureHandle>>>,
    /// The colour each shows, ARGB.
    shown: BTreeMap<EntityId, [f32; 4]>,
    /// The colours last sent.
    sent: Vec<u32>,
    /// The renderer's world generation the textures belong to.
    generation: Option<u64>,
    time: f32,
}

fn channels(color: u32) -> [f32; 4] {
    color.to_be_bytes().map(f32::from)
}

fn packed(color: [f32; 4]) -> u32 {
    u32::from_be_bytes(color.map(|c| c.round() as u8))
}

/// `from` after `dt` seconds of fading to `to`.
fn faded(from: [f32; 4], to: [f32; 4], dt: f32) -> [f32; 4] {
    let kept = KEPT.powf(dt.max(0.0) * STEPS_PER_SECOND);
    std::array::from_fn(|i| to[i] + (from[i] - to[i]) * kept)
}

fn parts(renderer: &mut Renderer, vfs: &dyn Vfs, file: &str) -> Vec<FlarePart<TextureHandle>> {
    let read = VfsPath::new(file)
        .map_err(|e| e.to_string())
        .and_then(|p| vfs.read(&p).map_err(|e| e.to_string()))
        .and_then(|b| FlareConfiguration::from_bytes(&b).map_err(|e| e.to_string()));
    let parts = match read {
        Ok(c) => c.parts,
        Err(error) => {
            tracing::warn!(file, error, "the crystals' flare not read");
            return Vec::new();
        }
    };
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        let texture = read_texture(vfs, &p.texture).and_then(|data| {
            renderer
                .create_texture_whole(&data)
                .map_err(|e| e.to_string())
        });
        match texture {
            Ok(texture) => out.push(FlarePart {
                texture,
                color: p.color,
                offset: p.offset,
                size: p.size,
                aspect: p.aspect,
                amplification: p.amplification,
                desaturation: p.desaturation,
                falloff: p.falloff,
                rotation: p.rotation,
                flags: p.flags,
            }),
            Err(error) => {
                tracing::warn!(texture = p.texture, error, "flare texture not loaded");
            }
        }
    }
    out
}

/// T06-068: the level's flares as they stand now: `parents` names those that hang on a model, by their index in
/// `level`, and `hung_on` says what became of it (`GameplayWorld::hung_on_static`). One of a model that is gone is
/// left out; the sky's own stay where they are.
pub(crate) fn standing<T: Clone>(
    level: &[Flare<T>],
    parents: &[(usize, u32)],
    hung_on: impl Fn(u32) -> Option<Mat4>,
) -> Vec<Flare<T>> {
    let mut parents = parents.iter().peekable();
    let mut out = Vec::with_capacity(level.len());
    for (index, flare) in level.iter().enumerate() {
        let Some(&(_, parent)) = parents.next_if(|(i, _)| *i == index) else {
            out.push(flare.clone());
            continue;
        };
        let Some(motion) = hung_on(parent) else {
            continue;
        };
        let mut flare = flare.clone();
        if !flare.background && motion != Mat4::IDENTITY {
            flare.position = motion.transform_point3(flare.position);
        }
        out.push(flare);
    }
    out
}

/// Whether two lists of the level's flares would be drawn in the same places (their parts never change).
fn same_places<T>(a: &[Flare<T>], b: &[Flare<T>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.position == b.position)
}

impl DiamondGlow {
    /// Keep `shown`, the level's flares as the renderer has them, to what [`standing`] gives now.
    pub(crate) fn follow(
        &mut self,
        renderer: &mut Renderer,
        shown: &mut Vec<Flare<TextureHandle>>,
        now: Vec<Flare<TextureHandle>>,
    ) {
        if same_places(shown, &now) {
            return;
        }
        *shown = now;
        if let Err(error) = renderer.set_flares(shown) {
            tracing::warn!(%error, "the level's flares not set");
        }
        // The crystals' are sent with these, so again.
        self.sent.clear();
    }

    /// Show `flares` at `time`, with the `level`'s own. Nothing is done in a level without them.
    pub(crate) fn update(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        level: &[Flare<TextureHandle>],
        flares: &[DiamondFlare],
        time: f32,
    ) {
        if flares.is_empty() {
            return;
        }
        let generation = renderer.world_generation();
        if self.generation != Some(generation) {
            self.files.clear();
            self.sent.clear();
            self.generation = Some(generation);
        }
        let dt = time - self.time;
        self.time = time;
        let mut colors = Vec::with_capacity(flares.len());
        for flare in flares {
            let to = channels(flare.color);
            let shown = self.shown.entry(flare.entity).or_insert(to);
            *shown = faded(*shown, to, dt);
            colors.push(packed(*shown));
        }
        if colors == self.sent {
            return;
        }
        let mut all = level.to_vec();
        for (flare, &color) in flares.iter().zip(&colors) {
            let parts = self
                .files
                .entry(flare.file.clone())
                .or_insert_with(|| parts(renderer, vfs, &flare.file));
            all.push(Flare {
                position: flare.position,
                background: false,
                color,
                near: flare.near,
                far: flare.far,
                radius: flare.radius,
                glare: 0.0,
                parts: parts.clone(),
            });
        }
        if let Err(error) = renderer.set_flares(&all) {
            tracing::warn!(%error, "the crystals' flares not set");
        }
        self.sent = colors;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_core::math::Vec3;

    #[test]
    fn a_level_s_flare_goes_with_what_it_hangs_on() {
        let at = |x: f32| Flare::<u32> {
            position: Vec3::X * x,
            background: false,
            color: u32::MAX,
            near: 1.0,
            far: 2.0,
            radius: 1.0,
            glare: 0.0,
            parts: Vec::new(),
        };
        let level = [at(1.0), at(2.0), at(3.0)];
        // The second hangs on a model that moved, the third on one that is gone.
        let now = standing(&level, &[(1, 7), (2, 8)], |serial| {
            (serial == 7).then(|| Mat4::from_translation(Vec3::Y))
        });
        let places: Vec<Vec3> = now.iter().map(|f| f.position).collect();
        assert_eq!(places, [Vec3::X, Vec3::new(2.0, 1.0, 0.0)]);
        assert!(!same_places(&level, &now) && same_places(&now, &now));
    }

    #[test]
    fn a_colour_fades_to_the_next() {
        let (blue, red) = (0xff00_00ff, 0xffff_0000);
        assert_eq!(packed(channels(blue)), blue);
        let step = faded(channels(blue), channels(red), 1.0 / STEPS_PER_SECOND);
        assert!((step[1] - 25.5).abs() < 0.01 && (step[3] - 229.5).abs() < 0.01);
        assert_eq!(packed(faded(step, channels(red), 2.0)), red);
    }
}
