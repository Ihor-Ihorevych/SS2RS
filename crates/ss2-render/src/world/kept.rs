//! The GPU objects of a static batch's look, kept from one world list to the next (T09-280).
//!
//! [`super::WorldGpu::set_world`] replaces the whole list, and the app gives it again in every frame in which something
//! is posed or moves with the world (a held weapon, a turning item, a projectile's body), nearly all of it the level's
//! own batches unchanged. A batch's material, its blend and its later configs' objects depend on its look alone, not
//! on its mesh or places, so a later list takes them from the batches held and batches that look alike share them.
//! Only a look that no held batch has is built. The places and their light are made anew with every list.

use std::sync::Arc;

use super::bits::BitsMap;
use super::passes::{GpuPass, PassLook};
use super::pipelines::Plain;
use super::{AnimatedMaterial, ShadeLook, TextureHandle, WorldBatch};

/// A [`WorldBatch`] without its mesh and places.
pub(super) struct BatchLook {
    texture: Option<TextureHandle>,
    tint: [f32; 4],
    alpha_cutoff: Option<f32>,
    lightmap: Option<TextureHandle>,
    shade: Option<ShadeLook>,
    passes: Vec<PassLook>,
}

impl BatchLook {
    pub(super) fn of(b: &WorldBatch) -> Self {
        // Every field is named, so that a new one is decided on here and in [`BatchLook::is_of`].
        let WorldBatch {
            mesh: _,
            texture,
            tint,
            alpha_cutoff,
            instances: _,
            lightmap,
            shade,
            passes,
        } = b;
        Self {
            texture: *texture,
            tint: *tint,
            alpha_cutoff: *alpha_cutoff,
            lightmap: *lightmap,
            shade: shade.clone(),
            passes: passes.clone(),
        }
    }

    /// Whether `b` is made into the same GPU objects as the batch this was taken from.
    fn is_of(&self, b: &WorldBatch) -> bool {
        self.texture == b.texture
            && self.tint == b.tint
            && self.alpha_cutoff == b.alpha_cutoff
            && self.lightmap == b.lightmap
            && self.shade == b.shade
            && self.passes == b.passes
    }
}

/// A [`BatchLook`] on the GPU.
pub(super) struct GpuBatchLook {
    pub(super) source: BatchLook,
    /// What a pipeline of its own needs to know of it, when it is a plain material (T04-155).
    pub(super) plain: Option<Plain>,
    pub(super) material: wgpu::BindGroup,
    /// Its material's animation, when its look has one.
    pub(super) animated: Option<AnimatedMaterial>,
    /// As [`super::GpuSkinnedDraw::blend`].
    pub(super) blend: Option<usize>,
    /// As [`super::GpuSkinnedDraw::replaced`].
    pub(super) replaced: bool,
    /// As [`super::GpuSkinnedDraw::passes`].
    pub(super) passes: Vec<GpuPass>,
}

impl GpuBatchLook {
    /// The shade look of its own surface.
    pub(super) fn shade(&self) -> Option<&ShadeLook> {
        self.source.shade.as_ref()
    }
}

/// What a look is searched by; the ones found are then compared in full.
type Key = (
    Option<TextureHandle>,
    Option<TextureHandle>,
    [u32; 4],
    Option<u32>,
);

fn key(
    texture: Option<TextureHandle>,
    lightmap: Option<TextureHandle>,
    tint: [f32; 4],
    alpha_cutoff: Option<f32>,
) -> Key {
    (
        texture,
        lightmap,
        tint.map(f32::to_bits),
        alpha_cutoff.map(f32::to_bits),
    )
}

/// The looks a new world list can take from.
#[derive(Default)]
pub(super) struct KeptLooks(BitsMap<Key, Vec<Arc<GpuBatchLook>>>);

impl KeptLooks {
    /// The look of `b`, when it is held.
    pub(super) fn find(&self, b: &WorldBatch) -> Option<Arc<GpuBatchLook>> {
        self.0
            .get(&key(b.texture, b.lightmap, b.tint, b.alpha_cutoff))?
            .iter()
            .find(|look| look.source.is_of(b))
            .cloned()
    }

    /// Hold `look`, once however many batches share it.
    pub(super) fn hold(&mut self, look: &Arc<GpuBatchLook>) {
        let s = &look.source;
        let held = self
            .0
            .entry(key(s.texture, s.lightmap, s.tint, s.alpha_cutoff))
            .or_default();
        if !held.iter().any(|h| Arc::ptr_eq(h, look)) {
            held.push(Arc::clone(look));
        }
    }
}
