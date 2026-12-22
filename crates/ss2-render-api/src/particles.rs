//! What the particle renderer draws (roadmap T04-013): the vertices and blend modes the device-free particle simulation
//! (`ss2-particles`) produces and the wgpu particle pass (`ss2-render`) consumes. Nothing here simulates or draws.
//!
//! **Blend modes.** A particle effect names its blending with the engine's own blend type (`GfuBlendType`, `docs/re/pfx.md`,
//! `docs/re/mtr.md`), the number every material and particle effect passes through one engine function: 500 turns blending
//! off, 501 to 507 look up a `(source, destination)` pair of blend factors. [`ParticleBlend`] is that table, read from the
//! retail binaries all the way down to the Direct3D factors: the engine's eight factor codes 20 to 27 go through one more
//! table of the graphics module to `ZERO`, `ONE`, `SRCCOLOR`, `INVSRCCOLOR`, `DESTCOLOR`, `INVDESTCOLOR`, `SRCALPHA` and
//! `INVSRCALPHA` (in that order). That second table is what `docs/re/mtr.md` left open; with it the seven modes are plain
//! alpha blending, a 2x modulate, two additive modes (with and without the source alpha), a multiply, a darkening mode and
//! premultiplied alpha.
//!
//! **Vertices.** A particle is drawn as a quad expanded on the CPU (a camera-facing square, a line stretched along its
//! velocity, a quad in its own frame or a segment of a trail): two triangles, six [`ParticleVertex`]es, each with its
//! position in the world, the texture coordinate of its corner in the effect's texture atlas and the particle's colour
//! (straight, not premultiplied, alpha; the colour the blend factors above see as the source).

use bytemuck::{Pod, Zeroable};

use crate::transparency::BlendMode;

/// A blend factor of the particle blend table (the Direct3D names the engine's factor codes map to).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParticleFactor {
    /// 0.
    Zero,
    /// 1.
    One,
    /// The source (particle) colour.
    SrcColor,
    /// 1 minus the source colour.
    OneMinusSrcColor,
    /// The destination (framebuffer) colour.
    DstColor,
    /// 1 minus the destination colour.
    OneMinusDstColor,
    /// The source alpha.
    SrcAlpha,
    /// 1 minus the source alpha.
    OneMinusSrcAlpha,
}

/// How a particle effect blends into the framebuffer: the engine's `GfuBlendType` (module documentation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParticleBlend {
    /// 500: no blending (4 retail particle effects).
    Opaque,
    /// 501: `src x srcAlpha + dst x (1 - srcAlpha)`, plain alpha blending (983 retail particle effects).
    #[default]
    Alpha,
    /// 502: `src x dst + dst x src`, a 2x modulate (no retail particle effect; some materials).
    Modulate2x,
    /// 503: `src + dst`, additive (495).
    Additive,
    /// 504: `src x srcAlpha + dst`, additive weighted by the texture's alpha (366).
    AdditiveAlpha,
    /// 505: `src x dst`, a multiply (no retail particle effect).
    Multiply,
    /// 506: `dst x (1 - src)`, darkens by the source colour (19).
    Darken,
    /// 507 and above: `src + dst x (1 - srcAlpha)`, premultiplied alpha (no retail particle effect).
    Premultiplied,
}

impl ParticleBlend {
    /// Every mode, in the order of the engine's table.
    pub const ALL: [ParticleBlend; 8] = [
        Self::Opaque,
        Self::Alpha,
        Self::Modulate2x,
        Self::Additive,
        Self::AdditiveAlpha,
        Self::Multiply,
        Self::Darken,
        Self::Premultiplied,
    ];

    /// The mode of a `GfuBlendType` number: 500 and below turn blending off, 501 to 506 are their own entry, 507 and
    /// above share the last entry (the engine clamps the table index the same way).
    pub fn from_gfu(value: u32) -> Self {
        match value {
            0..=500 => Self::Opaque,
            501 => Self::Alpha,
            502 => Self::Modulate2x,
            503 => Self::Additive,
            504 => Self::AdditiveAlpha,
            505 => Self::Multiply,
            506 => Self::Darken,
            _ => Self::Premultiplied,
        }
    }

    /// `(source factor, destination factor)`, or `None` when the mode does not blend.
    pub fn factors(self) -> Option<(ParticleFactor, ParticleFactor)> {
        use ParticleFactor::*;
        Some(match self {
            Self::Opaque => return None,
            Self::Alpha => (SrcAlpha, OneMinusSrcAlpha),
            Self::Modulate2x => (DstColor, SrcColor),
            Self::Additive => (One, One),
            Self::AdditiveAlpha => (SrcAlpha, One),
            Self::Multiply => (DstColor, Zero),
            Self::Darken => (Zero, OneMinusSrcColor),
            Self::Premultiplied => (One, OneMinusSrcAlpha),
        })
    }

    /// Whether the result depends on the order particles are drawn in: the sums (additive), the products (modulate,
    /// multiply, darken) and the unblended mode do not; alpha and premultiplied blending do.
    pub fn order_dependent(self) -> bool {
        matches!(self, Self::Alpha | Self::Premultiplied)
    }

    /// The [`BlendMode`] the draw sort ([`crate::transparency::sort_draws`]) files this mode under: the order-dependent
    /// modes as [`BlendMode::Alpha`]/[`BlendMode::Premultiplied`], the order-free blended ones as
    /// [`BlendMode::Additive`], the unblended one as [`BlendMode::Opaque`].
    pub fn sort_mode(self) -> BlendMode {
        match self {
            Self::Opaque => BlendMode::Opaque,
            Self::Alpha => BlendMode::Alpha,
            Self::Premultiplied => BlendMode::Premultiplied,
            _ => BlendMode::Additive,
        }
    }
}

/// One corner of a particle quad.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ParticleVertex {
    /// World-space position.
    pub position: [f32; 3],
    /// Texture coordinate (0 to 1 across the whole texture, the atlas frame already applied).
    pub uv: [f32; 2],
    /// The particle's colour, RGBA 0 to 255, straight alpha, in the colour space of the data (sRGB-encoded bytes).
    pub color: [u8; 4],
}

/// Vertices per particle quad (two triangles, not indexed).
pub const VERTICES_PER_QUAD: usize = 6;

/// A run of quads drawn with one texture and one blend mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticleBatch<T> {
    /// The texture (the producer's key: a texture id, a handle, ...); `None` draws the colour alone.
    pub texture: Option<T>,
    /// How the run blends.
    pub blend: ParticleBlend,
    /// The run's vertices in [`ParticleFrame::vertices`] (a multiple of [`VERTICES_PER_QUAD`]).
    pub vertices: std::ops::Range<u32>,
    /// The texture repeats outside 0 to 1 (a beam's, tiled along its length); otherwise its edge is held.
    pub tiled: bool,
}

/// A frame's particles, in drawing order: the vertices, and the batches that cut them into runs.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleFrame<T> {
    /// Every quad of the frame, batch after batch.
    pub vertices: Vec<ParticleVertex>,
    /// The runs, in the order they are drawn.
    pub batches: Vec<ParticleBatch<T>>,
}

impl<T> Default for ParticleFrame<T> {
    fn default() -> Self {
        Self {
            vertices: Vec::new(),
            batches: Vec::new(),
        }
    }
}

impl<T: PartialEq + Clone> ParticleFrame<T> {
    /// Empty the frame and keep its memory.
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.batches.clear();
    }

    /// How many quads the frame holds.
    pub fn quads(&self) -> usize {
        self.vertices.len() / VERTICES_PER_QUAD
    }

    /// Append one quad (corners in order around it: `corners[0]` and `corners[2]` are opposite) with the texture
    /// rectangle `uv` (`[u0, v0, u1, v1]`, `corners[0]` gets `(u0, v0)`, `corners[1]` `(u0, v1)`, `corners[2]`
    /// `(u1, v1)`, `corners[3]` `(u1, v0)`), joining the last batch when it has the same texture and blend mode.
    pub fn push_quad(
        &mut self,
        texture: Option<&T>,
        blend: ParticleBlend,
        corners: [[f32; 3]; 4],
        uv: [f32; 4],
        color: [u8; 4],
    ) {
        let start = self.vertices.len() as u32;
        let uvs = [
            [uv[0], uv[1]],
            [uv[0], uv[3]],
            [uv[2], uv[3]],
            [uv[2], uv[1]],
        ];
        for i in [0usize, 1, 2, 0, 2, 3] {
            self.vertices.push(ParticleVertex {
                position: corners[i],
                uv: uvs[i],
                color,
            });
        }
        let end = start + VERTICES_PER_QUAD as u32;
        if let Some(last) = self.batches.last_mut()
            && last.blend == blend
            && !last.tiled
            && last.texture.as_ref() == texture
            && last.vertices.end == start
        {
            last.vertices.end = end;
            return;
        }
        self.batches.push(ParticleBatch {
            tiled: false,
            texture: texture.cloned(),
            blend,
            vertices: start..end,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blend_table_maps_every_engine_value() {
        assert_eq!(ParticleBlend::from_gfu(500), ParticleBlend::Opaque);
        assert_eq!(ParticleBlend::from_gfu(0), ParticleBlend::Opaque);
        assert_eq!(ParticleBlend::from_gfu(501), ParticleBlend::Alpha);
        assert_eq!(ParticleBlend::from_gfu(503), ParticleBlend::Additive);
        assert_eq!(ParticleBlend::from_gfu(504), ParticleBlend::AdditiveAlpha);
        assert_eq!(ParticleBlend::from_gfu(506), ParticleBlend::Darken);
        assert_eq!(ParticleBlend::from_gfu(507), ParticleBlend::Premultiplied);
        assert_eq!(ParticleBlend::from_gfu(9999), ParticleBlend::Premultiplied);
        for (i, mode) in ParticleBlend::ALL.into_iter().enumerate() {
            assert_eq!(ParticleBlend::from_gfu(500 + i as u32), mode);
        }
        use ParticleFactor::*;
        assert_eq!(ParticleBlend::Additive.factors(), Some((One, One)));
        assert_eq!(
            ParticleBlend::Alpha.factors(),
            Some((SrcAlpha, OneMinusSrcAlpha))
        );
        assert_eq!(ParticleBlend::Opaque.factors(), None);
    }

    #[test]
    fn only_alpha_modes_sort_as_order_dependent() {
        for mode in ParticleBlend::ALL {
            assert_eq!(mode.order_dependent(), mode.sort_mode().order_dependent());
        }
    }

    #[test]
    fn quads_join_the_last_batch_when_the_look_is_the_same() {
        let mut f = ParticleFrame::<u32>::default();
        let c = [[0.0; 3]; 4];
        f.push_quad(
            Some(&1),
            ParticleBlend::Additive,
            c,
            [0.0, 0.0, 1.0, 1.0],
            [255; 4],
        );
        f.push_quad(
            Some(&1),
            ParticleBlend::Additive,
            c,
            [0.0, 0.0, 1.0, 1.0],
            [255; 4],
        );
        f.push_quad(
            Some(&2),
            ParticleBlend::Additive,
            c,
            [0.0, 0.0, 1.0, 1.0],
            [255; 4],
        );
        f.push_quad(
            Some(&2),
            ParticleBlend::Alpha,
            c,
            [0.0, 0.0, 1.0, 1.0],
            [255; 4],
        );
        assert_eq!(f.quads(), 4);
        let runs: Vec<_> = f.batches.iter().map(|b| b.vertices.clone()).collect();
        assert_eq!(runs, [0..12, 12..18, 18..24]);
        assert_eq!(f.vertices[1].uv, [0.0, 1.0]);
        f.clear();
        assert_eq!(f.quads(), 0);
    }
}
