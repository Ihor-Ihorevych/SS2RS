//! The GPU objects of a draw's look, shared by the draws that look alike and kept from one list to the next (T09-280,
//! T04-180).
//!
//! [`super::WorldGpu::set_world`] replaces the whole list, and the app gives it again in every frame in which something
//! is posed or moves with the world (a held weapon, a turning item, a projectile's body), nearly all of it the level's
//! own batches unchanged. A batch's material, its blend and its later configs' objects depend on its look alone, not
//! on its mesh or places, so a later list takes them from the batches held and batches that look alike share them.
//! Only a look that no held batch has is built. The places and their light are made anew with every list.
//!
//! The same goes for the skinned draws: twenty enemies of a kind are drawn with one enemy's materials, and the next
//! one that comes brings only its pose. Their looks stay when the last draw of them goes ([`KeptLooks`]), for the kind
//! comes back, and so does the weapon that was put away.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::bits::BitsMap;
use super::passes::{GpuPass, PassLook};
use super::pipelines::Plain;
use super::pool::Pool;
use super::{AnimatedMaterial, ShadeLook, SkinnedDraw, TextureHandle, WorldBatch};

/// What the GPU objects of a draw are made from: all of it but its mesh, its places, its pose and its refraction.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Look<'a> {
    pub(super) texture: Option<TextureHandle>,
    pub(super) tint: [f32; 4],
    pub(super) alpha_cutoff: Option<f32>,
    pub(super) lightmap: Option<TextureHandle>,
    pub(super) shade: Option<&'a ShadeLook>,
    pub(super) passes: &'a [PassLook],
}

impl<'a> From<&'a WorldBatch> for Look<'a> {
    fn from(b: &'a WorldBatch) -> Self {
        // Every field is named, so that a new one is decided on here.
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
            shade: shade.as_ref(),
            passes,
        }
    }
}

impl<'a> From<&'a SkinnedDraw> for Look<'a> {
    fn from(d: &'a SkinnedDraw) -> Self {
        // As above; the refraction is the draw's own ([`super::GpuSkinnedDraw::refraction`]).
        let SkinnedDraw {
            mesh: _,
            texture,
            tint,
            alpha_cutoff,
            transform: _,
            palette: _,
            bounds: _,
            lightmap,
            shade,
            passes,
            refraction: _,
        } = d;
        Self {
            texture: *texture,
            tint: *tint,
            alpha_cutoff: *alpha_cutoff,
            lightmap: *lightmap,
            shade: shade.as_ref(),
            passes,
        }
    }
}

/// A [`Look`] kept.
struct Source {
    texture: Option<TextureHandle>,
    tint: [f32; 4],
    alpha_cutoff: Option<f32>,
    lightmap: Option<TextureHandle>,
    shade: Option<ShadeLook>,
    passes: Vec<PassLook>,
}

impl Source {
    fn look(&self) -> Look<'_> {
        Look {
            texture: self.texture,
            tint: self.tint,
            alpha_cutoff: self.alpha_cutoff,
            lightmap: self.lightmap,
            shade: self.shade.as_ref(),
            passes: &self.passes,
        }
    }
}

/// A [`Look`] on the GPU.
pub(super) struct SharedLook {
    source: Source,
    /// What a pipeline of its own needs to know of it, when it is a plain material (T04-155).
    pub(super) plain: Option<Plain>,
    pub(super) material: wgpu::BindGroup,
    /// Its material's animation, when its look has one.
    animated: Option<AnimatedMaterial>,
    /// The blended pipeline pair it is drawn with (index into [`super::ParticleBlend::ALL`]); `None`: opaque.
    pub(super) blend: Option<usize>,
    /// Its first pass is drawn in its place (RFC 0013 amendment 27): the draw itself is not drawn, `blend` is the
    /// pass's.
    pub(super) replaced: bool,
    /// Its material's later configs (RFC 0013 amendment 26).
    pub(super) passes: Vec<GpuPass>,
    /// The time its animations were last written for, as bits.
    written: AtomicU64,
}

impl SharedLook {
    /// `of` with its `material` (and its animation), its later configs, and the blend of its own surface.
    pub(super) fn new(
        of: Look<'_>,
        plain: Option<Plain>,
        (material, animated): (wgpu::BindGroup, Option<AnimatedMaterial>),
        passes: Vec<GpuPass>,
        own_blend: Option<usize>,
    ) -> Self {
        let replaced = super::passes::replaced_blend(&passes);
        Self {
            source: Source {
                texture: of.texture,
                tint: of.tint,
                alpha_cutoff: of.alpha_cutoff,
                lightmap: of.lightmap,
                shade: of.shade.cloned(),
                passes: of.passes.to_vec(),
            },
            plain,
            material,
            animated,
            blend: replaced.unwrap_or(own_blend),
            replaced: replaced.is_some(),
            passes,
            written: AtomicU64::new(f64::NAN.to_bits()),
        }
    }

    /// The shade look of its own surface.
    pub(super) fn shade(&self) -> Option<&ShadeLook> {
        self.source.shade.as_ref()
    }

    /// Write its animated numbers as they are at `time`: once, however many draws share it.
    pub(super) fn animate(&self, pool: &mut Pool, time: f64) {
        if self.written.swap(time.to_bits(), Ordering::Relaxed) == time.to_bits() {
            return;
        }
        let passes = self.passes.iter().filter_map(|p| p.animated.as_ref());
        for animated in self.animated.iter().chain(passes) {
            animated.update(pool, time);
        }
    }
}

/// What a look is searched by; the ones found are then compared in full.
type Key = (
    Option<TextureHandle>,
    Option<TextureHandle>,
    [u32; 4],
    Option<u32>,
);

fn key(look: &Look<'_>) -> Key {
    (
        look.texture,
        look.lightmap,
        look.tint.map(f32::to_bits),
        look.alpha_cutoff.map(f32::to_bits),
    )
}

/// The looks a new list can take from.
#[derive(Default)]
pub(crate) struct KeptLooks {
    by_key: BitsMap<Key, Vec<Arc<SharedLook>>>,
    /// How many were ever held.
    #[cfg(test)]
    pub(crate) held: u64,
}

impl KeptLooks {
    /// `of`, when it is held.
    pub(super) fn find(&self, of: Look<'_>) -> Option<Arc<SharedLook>> {
        self.by_key
            .get(&key(&of))?
            .iter()
            .find(|look| look.source.look() == of)
            .cloned()
    }

    /// Hold `look`, once however many draws share it.
    pub(super) fn hold(&mut self, look: &Arc<SharedLook>) {
        let held = self.by_key.entry(key(&look.source.look())).or_default();
        if !held.iter().any(|h| Arc::ptr_eq(h, look)) {
            held.push(Arc::clone(look));
            #[cfg(test)]
            {
                self.held += 1;
            }
        }
    }

    /// Let go of those that nothing is drawn with.
    pub(super) fn drop_unused(&mut self) {
        self.by_key.retain(|_, held| {
            held.retain(|look| Arc::strong_count(look) > 1);
            !held.is_empty()
        });
    }

    pub(super) fn clear(&mut self) {
        self.by_key.clear();
    }
}
