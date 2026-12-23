//! The glow of the crystals of the Kleerofski arena (T09-264): each is a flare as the level's lamps have, whose
//! colour fades to what `ss2_game::entities::GameplayWorld::diamond_flares` says, so that the crystal the beam waits
//! at, the next one to open, stands out. The renderer holds one list of flares, so these are sent together with the
//! level's own whenever a colour changed.

use std::collections::BTreeMap;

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
        let texture = read_texture(vfs, &p.texture)
            .and_then(|data| renderer.create_texture(&data).map_err(|e| e.to_string()));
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

impl DiamondGlow {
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

    #[test]
    fn a_colour_fades_to_the_next() {
        let (blue, red) = (0xff00_00ff, 0xffff_0000);
        assert_eq!(packed(channels(blue)), blue);
        let step = faded(channels(blue), channels(red), 1.0 / STEPS_PER_SECOND);
        assert!((step[1] - 25.5).abs() < 0.01 && (step[3] - 229.5).abs() < 0.01);
        assert_eq!(packed(faded(step, channels(red), 2.0)), red);
    }
}
