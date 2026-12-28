//! CPU-side drawable data: meshes, textures and materials as plain values (RFC 0013).
//!
//! These types carry what a level loader produced to whatever draws it, without naming a file
//! format or a GPU API. `ss2-world` builds them from the game's files; `ss2-render` uploads them.
//!
//! ```
//! use ss2_render_api::scene_data::{MeshData, MeshVertex};
//!
//! let v = |x: f32, z: f32| MeshVertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], uv: [x, z] };
//! let quad = MeshData { vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)],
//!                       indices: vec![0, 1, 2, 0, 2, 3], lightmap_uvs: None,
//!                       tangents: None };
//! quad.validate().unwrap();
//! assert_eq!(quad.bounds().unwrap().max.x, 1.0);
//! ```

use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_core::{Error, Result};

use crate::Aabb;
use crate::material_animation::{LayeredAnimation, ShadeAnimation, WaterAnimation};
use crate::particles::ParticleBlend;

/// One vertex of a static mesh: 32 bytes, laid out for direct upload.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MeshVertex {
    /// Position in the mesh's own space.
    pub position: [f32; 3],
    /// Unit normal in the mesh's own space.
    pub normal: [f32; 3],
    /// Texture coordinate, as authored (no flip applied).
    pub uv: [f32; 2],
}

/// An indexed triangle list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    /// The vertices.
    pub vertices: Vec<MeshVertex>,
    /// Three indices per triangle, into `vertices`.
    pub indices: Vec<u32>,
    /// The lightmap UV of each vertex (as many as `vertices`), for meshes that are lightmapped (RFC 0013
    /// amendment 2); `None` for the others.
    pub lightmap_uvs: Option<Vec<[f32; 2]>>,
    /// The tangent of each vertex (xyz, unit, along the texture's `u`; `w` the sign of the bitangent, 1 or -1, and 0
    /// for a vertex without one), for meshes a bump-mapped pass draws (RFC 0013 amendment 44); `None` for the others.
    pub tangents: Option<Vec<[f32; 4]>>,
}

impl MeshData {
    /// Check that the mesh can be drawn: whole triangles, indices in range, finite values.
    ///
    /// # Errors
    /// [`Error::Invalid`] describing the first problem found.
    pub fn validate(&self) -> Result<()> {
        let bad = |detail: String| Err(Error::invalid("mesh", detail));
        if !self.indices.len().is_multiple_of(3) {
            return bad(format!(
                "{} indices is not whole triangles",
                self.indices.len()
            ));
        }
        if let Some(i) = self
            .indices
            .iter()
            .find(|i| **i as usize >= self.vertices.len())
        {
            return bad(format!("index {i} but {} vertices", self.vertices.len()));
        }
        if let Some(i) = self
            .vertices
            .iter()
            .position(|v| !(v.position.iter().chain(&v.normal).chain(&v.uv)).all(|c| c.is_finite()))
        {
            return bad(format!("vertex {i} is not finite"));
        }
        if let Some(uvs) = &self.lightmap_uvs {
            if uvs.len() != self.vertices.len() {
                return bad(format!(
                    "{} lightmap UVs for {} vertices",
                    uvs.len(),
                    self.vertices.len()
                ));
            }
            if let Some(i) = uvs.iter().position(|uv| !uv.iter().all(|c| c.is_finite())) {
                return bad(format!("lightmap UV {i} is not finite"));
            }
        }
        if let Some(tangents) = &self.tangents {
            if tangents.len() != self.vertices.len() {
                return bad(format!(
                    "{} tangents for {} vertices",
                    tangents.len(),
                    self.vertices.len()
                ));
            }
            if let Some(i) = tangents
                .iter()
                .position(|t| !t.iter().all(|c| c.is_finite()))
            {
                return bad(format!("tangent {i} is not finite"));
            }
        }
        Ok(())
    }

    /// The box around all vertices, or `None` for a mesh without vertices.
    pub fn bounds(&self) -> Option<Aabb> {
        Aabb::from_points(self.vertices.iter().map(|v| Vec3::from(v.position)))
    }
}

/// How the bytes of a [`TextureData`] level are encoded. All are colour data in sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexelFormat {
    /// 4 bytes per texel: red, green, blue, alpha.
    Rgba8,
    /// BC1 (DXT1): 8 bytes per 4x4 block.
    Bc1,
    /// BC2 (DXT3): 16 bytes per 4x4 block.
    Bc2,
    /// BC3 (DXT5): 16 bytes per 4x4 block.
    Bc3,
}

impl TexelFormat {
    /// The number of bytes of one mip level of `width` x `height` texels.
    pub fn level_size(self, width: u32, height: u32) -> u64 {
        let (w, h) = (u64::from(width), u64::from(height));
        let blocks = w.div_ceil(4) * h.div_ceil(4);
        match self {
            Self::Rgba8 => w * h * 4,
            Self::Bc1 => blocks * 8,
            Self::Bc2 | Self::Bc3 => blocks * 16,
        }
    }
}

/// A texture with its mip chain.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureData {
    /// Width of level 0 in texels.
    pub width: u32,
    /// Height of level 0 in texels.
    pub height: u32,
    /// Encoding of every level.
    pub format: TexelFormat,
    /// Level 0 first; each next level halves both sides (never below 1). At least one level. A cube map's level holds
    /// its six faces back to back.
    pub mips: Vec<Vec<u8>>,
    /// A cube map (RFC 0013 amendment 26, T04-071): six square faces in the order +X, -X, +Y, -Y, +Z, -Z (the
    /// game's and Direct3D's), each level holding all six; `false` for a flat texture.
    pub cube: bool,
    /// Repeat (`true`) or clamp (`false`) along U.
    pub repeat_u: bool,
    /// Repeat (`true`) or clamp (`false`) along V.
    pub repeat_v: bool,
    /// Along an axis that does not repeat, the texture is transparent black past its edge (`true`) rather than its edge's
    /// colour (RFC 0013 amendment 46, T04-139). A device without borders holds the edge.
    pub border: bool,
}

impl TextureData {
    /// A single texel of one colour (RGBA8), repeating: the stand-in for a missing texture.
    pub fn solid(rgba: [u8; 4]) -> Self {
        Self {
            width: 1,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![rgba.to_vec()],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        }
    }

    /// Check sizes: non-zero, at most a full mip chain, each level exactly as long as its format
    /// needs (six times that for a cube map, whose faces are square).
    ///
    /// # Errors
    /// [`Error::Invalid`] describing the first problem found.
    pub fn validate(&self) -> Result<()> {
        let bad = |detail: String| Err(Error::invalid("texture", detail));
        if self.width == 0 || self.height == 0 {
            return bad(format!("size {}x{}", self.width, self.height));
        }
        if self.cube && self.width != self.height {
            return bad(format!(
                "a {}x{} cube map is not square",
                self.width, self.height
            ));
        }
        let faces = if self.cube { 6 } else { 1 };
        let full_chain = 32 - self.width.max(self.height).leading_zeros();
        if self.mips.is_empty() || self.mips.len() > full_chain as usize {
            return bad(format!(
                "{} mip levels, a {}x{} texture has 1 to {full_chain}",
                self.mips.len(),
                self.width,
                self.height
            ));
        }
        for (i, level) in self.mips.iter().enumerate() {
            let (w, h) = ((self.width >> i).max(1), (self.height >> i).max(1));
            let want = self.format.level_size(w, h) * faces;
            if level.len() as u64 != want {
                return bad(format!(
                    "level {i} ({w}x{h} {:?}) has {} bytes, needs {want}",
                    self.format,
                    level.len()
                ));
            }
        }
        Ok(())
    }
}

/// How a material's alpha is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlphaMode {
    /// Alpha is ignored.
    Opaque,
    /// Texels with alpha below `cutoff` are not drawn.
    Mask {
        /// Threshold in `[0, 1]`.
        cutoff: f32,
    },
    /// Alpha blends with what is behind.
    Blend,
}

/// What a surface looks like, as far as the playable-MVP renderer needs.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialData {
    /// Linear RGBA multiplier on the texture.
    pub base_color: [f32; 4],
    /// Index into the owner's texture list; `None` draws `base_color` alone.
    pub base_texture: Option<u32>,
    /// Alpha handling.
    pub alpha: AlphaMode,
    /// Draw both faces; otherwise only the front, the counter-clockwise side, is drawn (RFC 0013 amendment 47). It speaks
    /// for the surface and its shade look; [`MaterialPass::double_sided`], [`WaterMaterial::one_sided`] and
    /// [`RefractionMaterial::two_sided`] for theirs.
    pub double_sided: bool,
    /// A ground painted from layers through a blend mask (RFC 0013 amendment 15, T04-065); `None` for a plain
    /// material. `base_texture` is then its first layer, for whoever draws only one texture.
    pub layered: Option<LayeredMaterial>,
    /// A water surface (RFC 0013 amendment 16, T04-066); `None` for the others.
    pub water: Option<WaterMaterial>,
    /// The game's shade material's own settings (RFC 0013 amendment 17, T04-067); `None` for the others, which
    /// are drawn from the base texture, `base_color` and `alpha` alone.
    pub shade: Option<ShadeMaterial>,
    /// A refracting surface, glass and the like (RFC 0013 amendment 25, T04-078): what is behind it, bent by a bump
    /// map; `None` for the others. `base_color` and `alpha` are a faint pane for whoever does not draw refraction.
    pub refraction: Option<RefractionMaterial>,
    /// The game's configs of this material after the one the fields above draw, each drawn over it in order with its
    /// own blend type, as the original draws every config of a preset (RFC 0013 amendment 26, T04-071); empty for a
    /// material of one config. A config of a class without a [`PassProgram`] is left out. When the first pass
    /// [`MaterialPass::replaces_base`], the material's first config is that pass, drawn in place of the fields above
    /// (RFC 0013 amendment 27, T04-082).
    pub passes: Vec<MaterialPass>,
    /// The material renames away the lightmap its placement hands down (RFC 0013 amendment 28, T04-079): a part drawn
    /// with it is drawn without the placement's lightmap, lit as a part of an unlit placement (or full bright when
    /// [`ShadeMaterial::full_bright`]). `false` for every material outside a lit placement's material list.
    pub drops_lightmap: bool,
}

/// One config of a material drawn as its own pass over the ones before it (RFC 0013 amendment 26, T04-071), on the
/// same mesh and its one set of texture coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialPass {
    /// The pass's base texture: a shade pass's base texture or a specular pass's diffuse map (`None`: mid grey for a
    /// specular pass); not used by a reflection pass.
    pub texture: Option<u32>,
    /// The config's alpha test ([`AlphaMode::Blend`] is not used: a blended pass says so in its program's blend).
    pub alpha: AlphaMode,
    /// How the pass is drawn.
    pub program: PassProgram,
    /// The material's first config, a specular or reflection one (RFC 0013 amendment 27, T04-082): drawn **in place
    /// of** the surface the fields of its [`MaterialData`] describe (they stay a stand-in for a renderer without
    /// passes), depth tested and, unblended, depth written as that surface would be. Only a material's first pass can
    /// be one.
    pub replaces_base: bool,
    /// Draw both faces, as [`MaterialData::double_sided`]: every config has its own (RFC 0013 amendment 47).
    pub double_sided: bool,
    /// The placement's lightmap is one of its shade maps (RFC 0013 amendment 48, T04-142): a shade pass is multiplied by
    /// it, a specular or reflection one reads it in place of its shade map. A placement without one draws it as it is.
    pub lightmapped: bool,
}

/// The program a [`MaterialPass`] is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub enum PassProgram {
    /// The shade program ([`ShadeMaterial`]).
    Shade(ShadeMaterial),
    /// The specular program ([`SpecularMaterial`]).
    Specular(SpecularMaterial),
    /// The cube-map reflection program ([`ReflectionMaterial`]).
    Reflection(ReflectionMaterial),
    /// The normal-mapped lighting program ([`NormalMappedMaterial`]).
    NormalMapped(NormalMappedMaterial),
}

/// A texture tiled over the mesh's coordinates: `uv * (uv[0], uv[1]) + (uv[2], uv[3])`. `T` names the texture: an
/// index into the scene's texture list in a scene, a renderer's handle in a draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TiledTexture<T = u32> {
    /// The texture.
    pub texture: T,
    /// Its tiling.
    pub uv: [f32; 4],
    /// It is laid on the mesh part's second coordinates (as [`ShadeMaterial::second_uv`]) instead of its own ones (RFC
    /// 0013 amendment 62, T04-154).
    pub second_uv: bool,
}

impl PassProgram {
    /// Whether a texture of it is read on the part's second coordinates.
    pub fn reads_second_uvs(&self) -> bool {
        let on_second =
            |l: [&Option<TiledTexture>; 2]| l.into_iter().flatten().any(|t| t.second_uv);
        match self {
            Self::Shade(s) => s.reads_second_uvs(),
            Self::Specular(s) => on_second([&s.detail, &s.shade]),
            Self::Reflection(r) => on_second([&r.bump, &r.shade]),
            Self::NormalMapped(n) => on_second([&n.normal, &None]),
        }
    }

    /// Whether a texture of it is read on the part's third coordinates.
    pub fn reads_third_uvs(&self) -> bool {
        matches!(self, Self::Shade(s) if s.reads_third_uvs())
    }

    /// How the pass is laid over what is behind it.
    pub fn blend(&self) -> ParticleBlend {
        match self {
            Self::Shade(s) => s.blend,
            Self::Specular(s) => s.blend,
            Self::Reflection(r) => r.blend,
            Self::NormalMapped(r) => r.blend,
        }
    }
}

/// The game's specular material (`CSpecularShaderArgs`, `docs/re/mtr.md` "Specular"): a diffuse map lit by the light
/// around it, times a detail map and a shade map, plus a highlight of the strongest light around the model (RFC 0013
/// amendment 26). Worked in stored values like a shade material. A missing texture reads mid grey (alpha 1).
#[derive(Clone, Debug, PartialEq)]
pub struct SpecularMaterial<T = u32> {
    /// The diffuse colour as stored (sRGB-encoded RGBA, 0 to 1); its alpha is the opacity.
    pub colour: [f32; 4],
    /// The highlight's colour as stored (RGB, 0 to 1); the light's colour multiplies it.
    pub specular_colour: [f32; 3],
    /// The highlight's exponent (1 to 127).
    pub power: f32,
    /// How much the diffuse map darkens the highlight (0: not at all, 1: fully).
    pub gloss: f32,
    /// Not lit: a constant half light instead of the light around it (the highlight stays).
    pub full_bright: bool,
    /// How it is laid over what is behind it (the config's `GfuBlendType`).
    pub blend: ParticleBlend,
    /// The diffuse map's mapping, as [`ShadeMaterial::base_uv`].
    pub base_uv: [f32; 6],
    /// The detail map (its alpha is the gloss map); `None`: mid grey, alpha 1.
    pub detail: Option<TiledTexture<T>>,
    /// The shade map; `None`: mid grey.
    pub shade: Option<TiledTexture<T>>,
    /// What the material's modifiers change over time, the detail map's tiling as the first shade texture's and the
    /// shade map's as the second one's (RFC 0013 amendment 62); `None` for a still surface.
    pub animation: Option<Arc<ShadeAnimation>>,
}

/// The game's normal-mapped material (`CPixelightShaderArgs`, `docs/re/mtr.md` "Normal-mapped"): a diffuse map lit by
/// the light around the model, the average light's part of it on the normal map's bumps, plus a highlight (RFC 0013
/// amendment 40). Worked in stored values like a shade material. A missing diffuse map reads mid grey.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalMappedMaterial<T = u32> {
    /// The diffuse colour as stored (sRGB-encoded RGBA, 0 to 1); its alpha is the opacity.
    pub colour: [f32; 4],
    /// The diffuse map's mapping, as [`ShadeMaterial::base_uv`].
    pub base_uv: [f32; 6],
    /// The normal map (its alpha is the gloss of the highlight); `None`: the surface's own normal and full gloss.
    pub normal: Option<TiledTexture<T>>,
    /// How far the normal map tilts the normal (0 to 1).
    pub bump_strength: f32,
    /// The highlight's colour as stored (RGB, 0 to 1); the light's colour multiplies it.
    pub specular_colour: [f32; 3],
    /// The highlight's exponent (1 to 127).
    pub power: f32,
    /// The height map of the parallax variant, read at the normal map's coordinates; `None`: the plain variant.
    pub height: Option<HeightMap<T>>,
    /// What the material's modifiers change over time, the normal map's tiling as the first shade texture's; `None` for
    /// a still surface.
    pub animation: Option<Arc<ShadeAnimation>>,
    /// How it is laid over what is behind it (the config's `GfuBlendType`).
    pub blend: ParticleBlend,
}

/// The game's reflection material (`CReflectionShaderArgs`, `docs/re/mtr.md` "Reflection"): a cube map seen in the
/// surface, bent by a bump map, lit by the light around it, faded by the viewing angle (RFC 0013 amendment 26).
#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionMaterial<T = u32> {
    /// The colour as stored (sRGB-encoded RGBA, 0 to 1); its alpha is the opacity.
    pub colour: [f32; 4],
    /// The cube map (a [`TextureData::cube`] texture); `None`: a white cube.
    pub cube: Option<T>,
    /// The opacity's angle terms: `max(n · e, 0)² × fresnel[0] + fresnel[1]`, `e` the unit vector towards the eye.
    pub fresnel: [f32; 2],
    /// The bump map (normals in its colour, the gloss in its alpha); `None`: the surface's own normal and full gloss.
    pub bump: Option<TiledTexture<T>>,
    /// How far the bump map tilts the normal (0 to 2).
    pub bump_power: f32,
    /// The shade map; `None`: no shade.
    pub shade: Option<TiledTexture<T>>,
    /// How much of the shade map is used (0: none, 1: all of it).
    pub shade_strength: f32,
    /// The height map of the parallax variant (RFC 0013 amendment 36); `None`: the plain variant.
    pub height: Option<HeightMap<T>>,
    /// Not lit: a constant half light instead of the light around it.
    pub full_bright: bool,
    /// How it is laid over what is behind it (the config's `GfuBlendType`).
    pub blend: ParticleBlend,
    /// What the material's modifiers change over time, the bump map's tiling as the first shade texture's and the shade
    /// map's as the second one's (RFC 0013 amendment 62); `None` for a still surface.
    pub animation: Option<Arc<ShadeAnimation>>,
}

/// The height map of a reflection's parallax variant (`docs/re/mtr.md` "Reflection"): its two channels, as stored,
/// times `scale` plus `bias`, are how far the bump (and shade) map's coordinates move along the eye's direction in the
/// surface's frame (offset mapping).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightMap<T = u32> {
    /// The texture, read at the bump map's coordinates.
    pub texture: T,
    /// The factor on the stored channels.
    pub scale: f32,
    /// What is added after it.
    pub bias: f32,
}

/// How the game's shade material (`CShadeShaderArgs`, `mtr.md`) draws a surface beyond its base texture (RFC 0013
/// amendment 17).
///
/// The game works in the stored (sRGB-encoded) values: the base texel times twice the colour, times twice each
/// shade texel, plus the add texel times the add colour; lit by the light around it unless full bright. Its alpha
/// is the texel's alpha times the colour's.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadeMaterial {
    /// The constant colour as stored (sRGB-encoded RGBA, 0 to 1); the game doubles its RGB, so 0.5 leaves the texture
    /// as it is.
    pub colour: [f32; 4],
    /// Not lit: drawn in its own colours (glowing panels, flares, screens).
    pub full_bright: bool,
    /// How it is laid over what is behind it (the material's `GfuBlendType`); [`ParticleBlend::Opaque`] for a
    /// surface drawn opaque or alpha tested by [`MaterialData::alpha`].
    pub blend: ParticleBlend,
    /// The base texture's mapping: `[a, b, c, d, e, f]` maps the mesh's coordinate `(u, v)` to
    /// `(a u + b v + c, d u + e v + f)` (stretch, offset and turn about the texture's centre).
    pub base_uv: [f32; 6],
    /// Up to three shade textures (their colour is not used); the result is multiplied by twice each.
    pub shades: [Option<MaterialLayer>; 3],
    /// An illumination texture added on top, its colour already multiplied by the strength (the colour's alpha
    /// is not used).
    pub add: Option<MaterialLayer>,
    /// Which of the three shade textures and the add texture (in that order) are laid on the mesh part's second
    /// coordinates (the part's `mask_uvs` in `ss2-world`) instead of the base texture's (RFC 0013 amendment 29,
    /// T04-072): the game names a UV map per texture, and many shade textures (the palms' gradients, the branches'
    /// stains) are on another one than the base texture's.
    pub second_uv: [bool; 4],
    /// As [`ShadeMaterial::second_uv`], for the textures on a third UV map: the part's third coordinates (the part's
    /// `third_uvs` in `ss2-world`; RFC 0013 amendment 35, T04-086: `Stain06`). A texture is on one set at most.
    pub third_uv: [bool; 4],
    /// The game's blend-layers material (RFC 0013 amendment 42, T04-133): how the base texture and the shade textures
    /// are combined, in place of multiplying them all; `None` for a shade material.
    pub layers: Option<BlendLayers>,
    /// What the material's modifiers change over time (RFC 0013 amendment 22); `None` for a still material. The
    /// numbers above are its look before any modifier runs.
    pub animation: Option<Arc<ShadeAnimation>>,
}

/// How the game's blend-layers material (`CBlendShaderArgs`, `docs/re/mtr.md` "Blend layers") combines its up to four
/// textures, the base texture the first and the shade textures the others; lit and coloured as a shade material.
///
/// A **mask** is seen by its alpha alone: a mask in slot 2 or 3 lays the texture after it over the one before it, by the
/// two alphas' product. With a mask in slot 1 the second texture is the surface and that product is its opacity;
/// otherwise the first texture is the surface and its opacity its own. A mask that is also a **shade** multiplies the
/// result by twice its colour, and so does a texture that no mask lays over anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlendLayers {
    /// Which of the first three textures are masks.
    pub masks: [bool; 3],
    /// Which of those masks shade the result with their colour too.
    pub mask_shades: [bool; 3],
    /// The first texture is read on the part's second coordinates.
    pub base_second_uv: bool,
    /// The first texture is read on the part's third coordinates.
    pub base_third_uv: bool,
}

impl BlendLayers {
    /// The textures the masks need: a mask in the first or second place one more after the next, a mask in the third
    /// a fourth. `textures` counts them all, the first included.
    pub fn is_drawable(&self, textures: usize) -> bool {
        let [first, second, third] = self.masks;
        textures >= 2
            && !(first && second)
            && !(second && third)
            && (first || second)
            && (!second || textures >= 3)
            && (!third || textures >= 4)
    }

    /// The flags as the renderer's shader reads them: the masks in bits 0 to 2, those that shade in bits 3 to 5, the
    /// first texture's coordinates in bits 6 (second) and 7 (third).
    pub fn bits(&self) -> u32 {
        self.masks
            .iter()
            .chain(&self.mask_shades)
            .chain([&self.base_second_uv, &self.base_third_uv])
            .enumerate()
            .map(|(i, b)| u32::from(*b) << i)
            .sum()
    }
}

impl ShadeMaterial {
    /// Whether a texture of it is read on the part's second coordinates.
    pub fn reads_second_uvs(&self) -> bool {
        self.second_uv.contains(&true) || self.layers.is_some_and(|l| l.base_second_uv)
    }

    /// Whether a texture of it is read on the part's third coordinates.
    pub fn reads_third_uvs(&self) -> bool {
        self.third_uv.contains(&true) || self.layers.is_some_and(|l| l.base_third_uv)
    }

    /// The identity mapping of [`ShadeMaterial::base_uv`].
    pub const IDENTITY_UV: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    /// The mapping of the base texture from the game's numbers: stretch `scale`, then offset `offset`, the
    /// coordinates first turned by `degrees` about the texture's centre `(0.5, 0.5)`.
    pub fn mapping(scale: [f32; 2], offset: [f32; 2], degrees: f32) -> [f32; 6] {
        let (s, c) = degrees.to_radians().sin_cos();
        [
            c * scale[0],
            -s * scale[0],
            (0.5 * s - 0.5 * c + 0.5) * scale[0] + offset[0],
            s * scale[1],
            c * scale[1],
            (0.5 - 0.5 * c - 0.5 * s) * scale[1] + offset[1],
        ]
    }

    fn layers(&self) -> impl Iterator<Item = &MaterialLayer> {
        self.shades.iter().flatten().chain(&self.add)
    }
}

/// A water surface (the game's water material, RFC 0013 amendment 16): see-through, showing a reflection image laid
/// on the screen and rippled by a tiled bump map, tinted by its colour and a shade mask, more opaque at grazing angles.
/// The mask uses the mesh part's second coordinates, the bump map the mesh's own.
///
/// Up to four waves move the surface (RFC 0013 amendment 23): each lifts it along its normal by `height * sin(2 pi
/// (x cos d + z sin d - offset) / length)` in the mesh's own space, `d` its direction, and tilts its normal, which
/// moves the bump map and the reflection.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterMaterial {
    /// The reflection image.
    pub reflection: u32,
    /// The bump map and its tiling (its colour is not used).
    pub bump: Option<MaterialLayer>,
    /// The bump map's turn in degrees about the texture's centre.
    pub bump_rotation: f32,
    /// How much of the bump map is read a second time, swapped and stretched, and mixed in (0 to 1).
    pub scattering: f32,
    /// The shade mask and its tiling (its colour is not used).
    pub mask: Option<MaterialLayer>,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); its alpha is the translucency.
    pub colour: [f32; 4],
    /// How much less opaque the surface is seen straight on than at a grazing angle (0 to 1).
    pub fresnel: f32,
    /// How far the bump map moves the reflection, in tenths of the screen (0 to 2).
    pub ripple: f32,
    /// The waves' height, length, direction (degrees about the vertical) and offset, as the material gives them.
    pub waves: [[f32; 4]; 4],
    /// What the waves' heights are multiplied by (0 to 2; 0: no waves).
    pub wave_strength: f32,
    /// The distance from the eye at which the waves have faded out (at least 1).
    pub flatness: f32,
    /// Not lit: a constant half light instead of the light around it (RFC 0013 amendment 40).
    pub full_bright: bool,
    /// Drawn over what is behind it, whatever its translucency (RFC 0013 amendment 45): the material's blend type is
    /// "none". The game uses the class for the cloth of flags, flesh and painted windows too.
    pub opaque: bool,
    /// Only its front is drawn (RFC 0013 amendment 47): the material is not "double sided".
    pub one_sided: bool,
    /// What the material's modifiers change over time; `None` for a still surface. The numbers above are its look
    /// before any modifier runs.
    pub animation: Option<Arc<WaterAnimation>>,
}

/// A refracting surface (the game's refraction material, `CRefractionShaderArgs`, RFC 0013 amendment 25): the picture
/// already drawn behind it, read where the surface's normal and a tiled bump map bend it, times its colour and shade
/// mask (`docs/re/mtr.md`, "Refraction").
#[derive(Clone, Debug, PartialEq)]
pub struct RefractionMaterial {
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1). Seen straight on it tints what is behind; at a
    /// grazing angle it fades to mid grey, which leaves it as it is. Its alpha is the opacity.
    pub colour: [f32; 4],
    /// How far the surface's normal moves what is seen through it (`distortion bias`, -2 to 2).
    pub distortion: f32,
    /// How far the bump map moves it (the member after the distortion, -2 to 2; a tenth of it is used).
    pub ripple: f32,
    /// The bump map and its tiling (its colour is not used); `None`: no ripple. It uses the mesh's own coordinates.
    pub bump: Option<MaterialLayer>,
    /// The shade mask and its tiling over the mask coordinates (its colour is not used); `None`: mid grey.
    pub mask: Option<MaterialLayer>,
    /// Both faces bend the picture alike (the material's last switch): the angle term may go below 0.
    pub two_sided: bool,
    /// What the material's modifiers change over time: its colour and the bump map's stretch and offset, as a water
    /// surface's ([`WaterAnimation`]); `None` for a still surface.
    pub animation: Option<Arc<WaterAnimation>>,
}

/// One texture of a [`LayeredMaterial`]: what it is, its colour and how it is tiled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialLayer {
    /// Index into the owner's texture list.
    pub texture: u32,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); the game doubles its RGB, so 0.5 leaves the
    /// texture as it is. A shade layer ignores it.
    pub colour: [f32; 4],
    /// The tiling: the texture coordinate is `uv * [0, 1] + [2, 3]`.
    pub uv: [f32; 4],
}

/// A ground painted from up to five layers through a blend mask, then darkened by up to two shade textures (the
/// game's terrain material, RFC 0013 amendment 15).
///
/// The colour is the first layer; each next layer is laid over it by its own alpha times one channel of the mask
/// (the second layer by the mask's alpha, the third by its blue, the fourth by its green, the fifth by its red). The
/// layers use the mesh's texture coordinates; the mask uses its own (the mesh part's second set).
#[derive(Clone, Debug, PartialEq)]
pub struct LayeredMaterial {
    /// The blend mask; its colour channels are weights, not colours.
    pub mask: u32,
    /// The mask's tiling, as [`MaterialLayer::uv`].
    pub mask_uv: [f32; 4],
    /// The layers in order; the first is the bottom one, a missing one is skipped.
    pub layers: [Option<MaterialLayer>; 5],
    /// How far the second and the third layer are turned, in degrees: their coordinates turn about (0.5, 0.5) before
    /// the tiling (RFC 0013 amendment 61). The other layers cannot be turned.
    pub turns: [f32; 2],
    /// The shade textures: the result is multiplied by twice each of them.
    pub shades: [Option<MaterialLayer>; 2],
    /// What the material's modifiers change over time (the layers' and shades' tilings, RFC 0013 amendment 23); `None`
    /// for a still ground.
    pub animation: Option<Arc<LayeredAnimation>>,
}

impl MaterialData {
    /// The stand-in for a missing material: opaque mid grey, no texture, double-sided.
    pub const FALLBACK: Self = Self {
        base_color: [0.5, 0.5, 0.5, 1.0],
        base_texture: None,
        alpha: AlphaMode::Opaque,
        double_sided: true,
        layered: None,
        water: None,
        shade: None,
        refraction: None,
        passes: Vec::new(),
        drops_lightmap: false,
    };

    /// Check that colours and the cutoff are finite and in range.
    ///
    /// # Errors
    /// [`Error::Invalid`] describing the first problem found.
    pub fn validate(&self) -> Result<()> {
        let bad = |detail: String| Err(Error::invalid("material", detail));
        if !self.base_color.iter().all(|c| c.is_finite()) {
            return bad(format!("base colour {:?}", self.base_color));
        }
        if let AlphaMode::Mask { cutoff } = self.alpha
            && !(0.0..=1.0).contains(&cutoff)
        {
            return bad(format!("alpha cutoff {cutoff}"));
        }
        if let Some(l) = &self.layered {
            let finite = l.mask_uv.iter().all(|c| c.is_finite())
                && l.layers
                    .iter()
                    .chain(&l.shades)
                    .flatten()
                    .all(|x| x.colour.iter().chain(&x.uv).all(|c| c.is_finite()));
            if !finite || l.animation.as_ref().is_some_and(|a| !a.is_valid()) {
                return bad(format!("layers {l:?}"));
            }
        }
        if let Some(w) = &self.water {
            let finite = w
                .colour
                .iter()
                .chain(w.waves.iter().flatten())
                .chain([
                    &w.fresnel,
                    &w.bump_rotation,
                    &w.scattering,
                    &w.ripple,
                    &w.wave_strength,
                    &w.flatness,
                ])
                .all(|c| c.is_finite())
                && w.bump
                    .iter()
                    .chain(&w.mask)
                    .all(|x| x.uv.iter().all(|c| c.is_finite()));
            if !finite || w.animation.as_ref().is_some_and(|a| !a.is_valid()) {
                return bad(format!("water {w:?}"));
            }
        }
        if let Some(r) = &self.refraction {
            let finite = r
                .colour
                .iter()
                .chain([&r.distortion, &r.ripple])
                .all(|c| c.is_finite())
                && r.bump
                    .iter()
                    .chain(&r.mask)
                    .all(|x| x.uv.iter().all(|c| c.is_finite()));
            if !finite || r.animation.as_ref().is_some_and(|a| !a.is_valid()) {
                return bad(format!("refraction {r:?}"));
            }
        }
        if let Some(s) = &self.shade {
            let finite = s.colour.iter().chain(&s.base_uv).all(|c| c.is_finite())
                && s.layers()
                    .all(|x| x.colour.iter().chain(&x.uv).all(|c| c.is_finite()));
            if !finite || s.animation.as_ref().is_some_and(|a| !a.is_valid()) {
                return bad(format!("shade {s:?}"));
            }
        }
        for (i, p) in self.passes.iter().enumerate() {
            if !p.is_valid() {
                return bad(format!("pass {p:?}"));
            }
            if p.replaces_base && i > 0 {
                return bad(format!(
                    "pass {i} replaces the base draw, only the first can"
                ));
            }
        }
        Ok(())
    }

    /// Every texture the material names: the base texture, a layered material's mask, layers and shades, a
    /// water surface's reflection, bump map and mask, a shade material's shade and add textures, then a refracting
    /// surface's bump map and mask.
    pub fn textures(&self) -> impl Iterator<Item = u32> + '_ {
        let shade = self
            .shade
            .iter()
            .flat_map(|s| s.layers().map(|x| x.texture));
        let layered = self.layered.iter().flat_map(|l| {
            std::iter::once(l.mask).chain(
                l.layers
                    .iter()
                    .chain(&l.shades)
                    .flatten()
                    .map(|x| x.texture),
            )
        });
        let water = self.water.iter().flat_map(|w| {
            std::iter::once(w.reflection).chain(w.bump.iter().chain(&w.mask).map(|x| x.texture))
        });
        let refraction = self
            .refraction
            .iter()
            .flat_map(|r| r.bump.iter().chain(&r.mask).map(|x| x.texture));
        let passes = self.passes.iter().flat_map(MaterialPass::textures);
        self.base_texture
            .into_iter()
            .chain(layered)
            .chain(water)
            .chain(shade)
            .chain(refraction)
            .chain(passes)
    }
}

impl MaterialPass {
    /// Whether every number is finite and in range.
    pub fn is_valid(&self) -> bool {
        let layers_ok = |l: &[&Option<TiledTexture>]| {
            l.iter()
                .copied()
                .flatten()
                .all(|x| x.uv.iter().all(|c| c.is_finite()))
        };
        let alpha_ok = match self.alpha {
            AlphaMode::Mask { cutoff } => (0.0..=1.0).contains(&cutoff),
            _ => true,
        };
        alpha_ok
            && match &self.program {
                PassProgram::Shade(s) => {
                    s.colour.iter().chain(&s.base_uv).all(|c| c.is_finite())
                        && s.layers()
                            .all(|x| x.colour.iter().chain(&x.uv).all(|c| c.is_finite()))
                        && s.animation.as_ref().is_none_or(|a| a.is_valid())
                }
                PassProgram::Specular(s) => {
                    s.colour
                        .iter()
                        .chain(&s.specular_colour)
                        .chain(&s.base_uv)
                        .chain([&s.power, &s.gloss])
                        .all(|c| c.is_finite())
                        && layers_ok(&[&s.detail, &s.shade])
                        && s.animation.as_ref().is_none_or(|a| a.is_valid())
                }
                PassProgram::Reflection(r) => {
                    r.colour
                        .iter()
                        .chain(&r.fresnel)
                        .chain([&r.bump_power, &r.shade_strength])
                        .chain(r.height.iter().flat_map(|h| [&h.scale, &h.bias]))
                        .all(|c| c.is_finite())
                        && layers_ok(&[&r.bump, &r.shade])
                        && r.animation.as_ref().is_none_or(|a| a.is_valid())
                }
                PassProgram::NormalMapped(n) => {
                    n.colour
                        .iter()
                        .chain(&n.base_uv)
                        .chain(&n.specular_colour)
                        .chain([&n.bump_strength, &n.power])
                        .chain(n.height.iter().flat_map(|h| [&h.scale, &h.bias]))
                        .all(|c| c.is_finite())
                        && layers_ok(&[&n.normal])
                        && n.animation.as_ref().is_none_or(|a| a.is_valid())
                }
            }
    }

    /// Every texture the pass names: its own base texture, then its program's.
    pub fn textures(&self) -> impl Iterator<Item = u32> + '_ {
        let program: Vec<u32> = match &self.program {
            PassProgram::Shade(s) => s.layers().map(|x| x.texture).collect(),
            PassProgram::Specular(s) => {
                s.detail.iter().chain(&s.shade).map(|x| x.texture).collect()
            }
            PassProgram::Reflection(r) => r
                .cube
                .into_iter()
                .chain(r.bump.iter().chain(&r.shade).map(|x| x.texture))
                .chain(r.height.iter().map(|h| h.texture))
                .collect(),
            PassProgram::NormalMapped(n) => n
                .normal
                .iter()
                .map(|x| x.texture)
                .chain(n.height.iter().map(|h| h.texture))
                .collect(),
        };
        self.texture.into_iter().chain(program)
    }
}

/// A face of a sky cube (RFC 0013 amendment 1), in the order sky data lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CubeFace {
    /// Towards +X.
    PosX,
    /// Towards -X.
    NegX,
    /// Towards +Y, the sky above.
    PosY,
    /// Towards -Y, below.
    NegY,
    /// Towards +Z.
    PosZ,
    /// Towards -Z.
    NegZ,
}

impl CubeFace {
    /// Every face, in index order.
    pub const ALL: [Self; 6] = [
        Self::PosX,
        Self::NegX,
        Self::PosY,
        Self::NegY,
        Self::PosZ,
        Self::NegZ,
    ];

    /// The face's position in [`CubeFace::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The orientation convention, seen from inside the cube: the direction the face looks towards, and the world
    /// directions of its image's right and down (texel (0, 0) is the image's top-left corner).
    pub fn basis(self) -> FaceBasis {
        let (forward, right, down) = match self {
            Self::PosX => (Vec3::X, Vec3::Z, Vec3::NEG_Y),
            Self::NegX => (Vec3::NEG_X, Vec3::NEG_Z, Vec3::NEG_Y),
            Self::PosY => (Vec3::Y, Vec3::X, Vec3::NEG_Z),
            Self::NegY => (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            Self::PosZ => (Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y),
            Self::NegZ => (Vec3::NEG_Z, Vec3::X, Vec3::NEG_Y),
        };
        FaceBasis {
            forward,
            right,
            down,
        }
    }
}

/// See [`CubeFace::basis`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceBasis {
    /// Where the face is, seen from the cube's centre.
    pub forward: Vec3,
    /// The world direction of the image's +u (right).
    pub right: Vec3,
    /// The world direction of the image's +v (down).
    pub down: Vec3,
}

/// One linear distance fog for a frame (RFC 0013 amendment 4): a fragment at view distance `d` is mixed towards
/// `colour` by [`Fog::factor`]. The original's screen fog is plain linear fog between `near` and `far`
/// (`docs/re/environment.md`); `strength` is the haze volume's edge fade for the camera's position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// Linear RGB the far distance fades to.
    pub colour: [f32; 3],
    /// Distance where the fog starts (may be negative: fogged from the eye).
    pub near: f32,
    /// Distance where the fog is full; at least `near`.
    pub far: f32,
    /// Overall weight in 0..=1 (0: no fog).
    pub strength: f32,
    /// The far clip plane the haze pulls in (RFC 0013 amendment 73): nothing past this view depth is drawn, by the
    /// frame's projection and by the cull; the sky, which has its own view in the original, stays. `None`: the plane
    /// stays where it was (infinite).
    pub clip: Option<f32>,
}

impl Fog {
    /// How much of the fog colour a fragment `distance` away takes, in 0..=1.
    pub fn factor(&self, distance: f32) -> f32 {
        let span = (self.far - self.near).max(1e-4);
        self.strength * ((distance - self.near) / span).clamp(0.0, 1.0)
    }

    /// Every number finite, `far >= near`, `strength` in 0..=1.
    pub fn validate(&self) -> Result<()> {
        let finite = self.colour.iter().all(|c| c.is_finite())
            && self.near.is_finite()
            && self.far.is_finite()
            && self.strength.is_finite()
            && self.clip.is_none_or(|c| c.is_finite() && c > 0.0);
        if !finite || self.far < self.near || !(0.0..=1.0).contains(&self.strength) {
            return Err(Error::invalid("fog", format!("{self:?}")));
        }
        Ok(())
    }
}

/// One active bloom for a frame (RFC 0013 amendment 6, `docs/re/environment.md` "Bloom"): the renderer runs the
/// original's bloom chain once for it, after the world and before the 2D overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bloom {
    /// RGBA as stored (sRGB-encoded, 0 to 1) that the blurred image is multiplied by when it is added
    /// (RFC 0013 amendment 18).
    pub colour: [f32; 4],
    /// The camera's edge fade into the bloom's box, in 0..=1.
    pub fade: f32,
    /// The strength multiplier (renderable `.4`).
    pub strength: f32,
    /// The blur spread (renderable `.6`).
    pub blur: f32,
    /// How the two blur taps share the spread (renderable `.12`).
    pub balance: f32,
    /// The high-pass amount (renderable `.13`).
    pub high_pass: f32,
    /// How wide the blur is: where on the fixed table of blur weights it samples, 0 to 2 (renderable `.18`).
    pub ramp: f32,
}

impl Bloom {
    /// Every number finite, `fade` in 0..=1, `strength`, `blur`, `balance`, `high_pass` and `ramp` not negative.
    pub fn validate(&self) -> Result<()> {
        let numbers = [
            self.fade,
            self.strength,
            self.blur,
            self.balance,
            self.high_pass,
            self.ramp,
        ];
        let finite =
            self.colour.iter().all(|c| c.is_finite()) && numbers.iter().all(|n| n.is_finite());
        if !finite || !(0.0..=1.0).contains(&self.fade) || numbers.iter().any(|n| *n < 0.0) {
            return Err(Error::invalid("bloom", format!("{self:?}")));
        }
        Ok(())
    }
}

/// One of the level's own lights (RFC 0013 amendment 19, `docs/re/lighting.md`): what the original lights a model
/// without a lightmap with. Colours are as stored, `0x00RRGGBB` (the alpha byte is ignored).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneLight {
    /// The diffuse colour (`CLightSource.1`).
    pub colour: u32,
    /// The ambient colour (`CLightSource.2`).
    pub ambient: u32,
    /// A dark light: it multiplies instead of adding (`CLightSource.3`).
    pub dark: bool,
    /// The dynamic lighting intensity (`CLightSource.6`): scales both colours; 0 leaves models alone.
    pub intensity: f32,
    /// World rotation (unit); the light travels along its -Z axis.
    pub rotation: Quat,
    /// World position.
    pub position: Vec3,
    /// What kind of light it is.
    pub kind: SceneLightKind,
}

/// The kinds of [`SceneLight`].
#[derive(Clone, Debug, PartialEq)]
pub enum SceneLightKind {
    /// Parallel rays inside a box (`CDirectionalLightSource`).
    Directional {
        /// The box the light acts in, in the light's own frame (`CDirectionalLightSource.1`).
        min: Vec3,
        /// See `min`.
        max: Vec3,
        /// The baked depth map of the static scene seen from the light (`CDirectionalLightSource.15`).
        shadow: Option<std::sync::Arc<ShadowMap>>,
    },
    /// A point or spot light (`CPointLightSource`).
    Point {
        /// Metres from the centre at full strength (`.1`).
        hot_spot: f32,
        /// Metres from the centre where the light has faded to nothing (`.2`).
        fall_off: f32,
        /// The full cone angle at full strength, radians (`.6`); 2 pi or more: not a spot.
        cone: f32,
        /// The full angle where the light has faded to nothing, radians (`.7`).
        soft: f32,
    },
}

/// A directional light's baked depth map (`CShadowBuffer`, `docs/re/lighting.md`): what the light sees of the static
/// scene, for whether a model stands in its shade.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowMap {
    /// Cells across.
    pub width: u32,
    /// Cells down.
    pub height: u32,
    /// World to the map's clip space, row by row (`.3`): `x' = m[0] x + m[1] y + m[2] z + m[3]` and so on.
    pub matrix: [f32; 16],
    /// `width * height` depths, row by row; 65535 is nothing there (`.4`).
    pub depths: Vec<u16>,
}

impl SceneLight {
    /// Every number finite, the rotation unit, the intensity not negative, a box with `min <= max`, a point light's
    /// distances and angles not negative, and a shadow map whose depths fill it.
    pub fn validate(&self) -> Result<()> {
        let bad = || Err(Error::invalid("scene light", format!("{self:?}")));
        if !(self.intensity.is_finite()
            && self.intensity >= 0.0
            && self.rotation.is_finite()
            && (self.rotation.length_squared() - 1.0).abs() < 1e-3
            && self.position.is_finite())
        {
            return bad();
        }
        match &self.kind {
            SceneLightKind::Directional { min, max, shadow } => {
                let map_ok = shadow.as_ref().is_none_or(|m| {
                    m.matrix.iter().all(|v| v.is_finite())
                        && m.depths.len() == m.width as usize * m.height as usize
                });
                if !(min.is_finite() && max.is_finite() && min.cmple(*max).all() && map_ok) {
                    return bad();
                }
            }
            SceneLightKind::Point {
                hot_spot,
                fall_off,
                cone,
                soft,
            } => {
                let n = [*hot_spot, *fall_off, *cone, *soft];
                if !n.iter().all(|v| v.is_finite() && *v >= 0.0) {
                    return bad();
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> MeshVertex {
        MeshVertex {
            position: [x, y, z],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
        }
    }

    fn triangle() -> MeshData {
        MeshData {
            vertices: vec![v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(0.0, -1.0, 3.0)],
            indices: vec![0, 1, 2],
            lightmap_uvs: None,
            tangents: None,
        }
    }

    #[test]
    fn every_cube_face_is_upright_and_seen_from_inside() {
        for (i, face) in CubeFace::ALL.into_iter().enumerate() {
            assert_eq!(face.index(), i);
            let b = face.basis();
            // Right, down and forward are unit and at right angles.
            for v in [b.forward, b.right, b.down] {
                assert!((v.length() - 1.0).abs() < 1e-6);
            }
            assert!(b.right.dot(b.down).abs() < 1e-6 && b.right.dot(b.forward).abs() < 1e-6);
            // Seen from inside, right = forward x up (up is -down), as for a camera looking at the face: not mirrored.
            assert!(
                (b.forward.cross(-b.down) - b.right).length() < 1e-6,
                "{face:?}"
            );
            // The side faces stand upright.
            if b.forward.y == 0.0 {
                assert_eq!(b.down, Vec3::NEG_Y, "{face:?}");
            }
        }
        // Looking up from facing -Z, the image's top is behind (+Z); looking down, it is ahead (-Z).
        assert_eq!(CubeFace::PosY.basis().down, Vec3::NEG_Z);
        assert_eq!(CubeFace::NegY.basis().down, Vec3::Z);
    }

    #[test]
    fn a_vertex_is_32_bytes() {
        assert_eq!(size_of::<MeshVertex>(), 32);
    }

    #[test]
    fn a_good_mesh_validates_and_has_bounds() {
        let m = triangle();
        m.validate().unwrap();
        let b = m.bounds().unwrap();
        assert_eq!(b.min, Vec3::new(0.0, -1.0, 0.0));
        assert_eq!(b.max, Vec3::new(2.0, 0.0, 3.0));
        assert_eq!(MeshData::default().bounds(), None);
        MeshData::default().validate().unwrap();
    }

    #[test]
    fn bad_meshes_are_rejected() {
        let mut m = triangle();
        m.indices.push(0);
        assert!(m.validate().is_err(), "partial triangle");
        let mut m = triangle();
        m.indices[2] = 3;
        assert!(m.validate().is_err(), "index out of range");
        let mut m = triangle();
        m.vertices[1].position[0] = f32::NAN;
        assert!(m.validate().is_err(), "NaN position");
        let mut m = triangle();
        m.vertices[1].uv[1] = f32::INFINITY;
        assert!(m.validate().is_err(), "infinite uv");
        let mut m = triangle();
        m.vertices[1].normal[2] = f32::NAN;
        assert!(m.validate().is_err(), "NaN normal");
        let mut m = triangle();
        m.lightmap_uvs = Some(vec![[0.0, 0.0]; 2]);
        assert!(m.validate().is_err(), "a lightmap UV missing");
        m.lightmap_uvs = Some(vec![[0.0, 0.0], [1.0, f32::NAN], [0.5, 0.5]]);
        assert!(m.validate().is_err(), "a NaN lightmap UV");
        m.lightmap_uvs = Some(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 0.5]]);
        m.validate().unwrap();
    }

    #[test]
    fn level_sizes_follow_the_format() {
        assert_eq!(TexelFormat::Rgba8.level_size(3, 5), 60);
        assert_eq!(TexelFormat::Bc1.level_size(4, 4), 8);
        assert_eq!(
            TexelFormat::Bc1.level_size(1, 1),
            8,
            "a partial block is a whole block"
        );
        assert_eq!(TexelFormat::Bc1.level_size(5, 8), 2 * 2 * 8);
        assert_eq!(TexelFormat::Bc2.level_size(8, 8), 4 * 16);
        assert_eq!(TexelFormat::Bc3.level_size(256, 128), 64 * 32 * 16);
        assert_eq!(
            TexelFormat::Rgba8.level_size(65_536, 65_536),
            1 << 34,
            "no overflow"
        );
    }

    fn chain(format: TexelFormat, w: u32, h: u32, levels: usize) -> TextureData {
        let mips = (0..levels)
            .map(|i| {
                let (lw, lh) = ((w >> i).max(1), (h >> i).max(1));
                vec![0u8; usize::try_from(format.level_size(lw, lh)).unwrap()]
            })
            .collect();
        TextureData {
            width: w,
            height: h,
            format,
            mips,
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        }
    }

    #[test]
    fn a_cube_map_holds_six_square_faces_per_level() {
        let mut cube = chain(TexelFormat::Bc1, 8, 8, 2);
        cube.cube = true;
        assert!(cube.validate().is_err(), "one face's bytes per level");
        for level in &mut cube.mips {
            let one = level.clone();
            for _ in 0..5 {
                level.extend_from_slice(&one);
            }
        }
        cube.validate().unwrap();
        let mut tall = chain(TexelFormat::Rgba8, 4, 8, 1);
        tall.cube = true;
        assert!(tall.validate().is_err(), "not square");
    }

    #[test]
    fn good_textures_validate() {
        chain(TexelFormat::Rgba8, 8, 2, 4).validate().unwrap();
        chain(TexelFormat::Bc1, 16, 16, 5).validate().unwrap();
        chain(TexelFormat::Bc3, 6, 6, 1).validate().unwrap();
        let s = TextureData::solid([1, 2, 3, 4]);
        s.validate().unwrap();
        assert_eq!(
            (s.width, s.height, s.mips[0].as_slice()),
            (1, 1, &[1u8, 2, 3, 4][..])
        );
        assert!(s.repeat_u && s.repeat_v);
    }

    #[test]
    fn bad_textures_are_rejected() {
        assert!(
            chain(TexelFormat::Rgba8, 0, 4, 1).validate().is_err(),
            "zero width"
        );
        assert!(
            chain(TexelFormat::Rgba8, 4, 4, 0).validate().is_err(),
            "no levels"
        );
        assert!(
            chain(TexelFormat::Rgba8, 4, 4, 4).validate().is_err(),
            "too many levels"
        );
        let mut t = chain(TexelFormat::Bc1, 8, 8, 2);
        t.mips[1].pop();
        assert!(t.validate().is_err(), "short level");
    }

    #[test]
    fn fog_is_linear_between_near_and_far_and_scaled_by_its_strength() {
        let fog = Fog {
            colour: [0.5; 3],
            near: 10.0,
            far: 30.0,
            strength: 0.5,
            clip: None,
        };
        fog.validate().unwrap();
        Fog {
            clip: Some(20.0),
            ..fog
        }
        .validate()
        .unwrap();
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(
                Fog {
                    clip: Some(bad),
                    ..fog
                }
                .validate()
                .is_err(),
                "{bad}"
            );
        }
        assert_eq!(fog.factor(5.0), 0.0);
        assert_eq!(fog.factor(20.0), 0.25);
        assert_eq!(fog.factor(100.0), 0.5);
        let flat = Fog {
            near: 3.0,
            far: 3.0,
            strength: 1.0,
            ..fog
        };
        flat.validate().unwrap();
        assert_eq!(flat.factor(2.9), 0.0);
        assert_eq!(flat.factor(3.1), 1.0);
        assert!(Fog { far: 9.0, ..fog }.validate().is_err());
        assert!(
            Fog {
                strength: 1.5,
                ..fog
            }
            .validate()
            .is_err()
        );
        assert!(
            Fog {
                near: f32::NAN,
                ..fog
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn bloom_numbers_are_checked() {
        let b = Bloom {
            colour: [0.1, 0.05, 0.0, 1.0],
            fade: 1.0,
            strength: 1.0,
            blur: 1.0,
            balance: 1.0,
            high_pass: 0.5,
            ramp: 1.5,
        };
        b.validate().unwrap();
        assert!(Bloom { fade: 1.5, ..b }.validate().is_err());
        assert!(
            Bloom {
                strength: -1.0,
                ..b
            }
            .validate()
            .is_err()
        );
        assert!(
            Bloom {
                ramp: f32::NAN,
                ..b
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn materials_validate_their_numbers() {
        MaterialData::FALLBACK.validate().unwrap();
        let mut m = MaterialData::FALLBACK;
        m.base_color[3] = f32::NAN;
        assert!(m.validate().is_err());
        let mut m = MaterialData::FALLBACK;
        m.alpha = AlphaMode::Mask { cutoff: 1.5 };
        assert!(m.validate().is_err());
        m.alpha = AlphaMode::Mask { cutoff: 0.5 };
        m.validate().unwrap();
    }

    /// T04-082: only a material's first pass can be drawn in place of it.
    #[test]
    fn only_the_first_pass_replaces_the_base() {
        let pass = |replaces_base| MaterialPass {
            texture: None,
            alpha: AlphaMode::Opaque,
            program: PassProgram::Reflection(ReflectionMaterial {
                colour: [0.5; 4],
                cube: None,
                fresnel: [0.0, 1.0],
                bump: None,
                bump_power: 1.0,
                shade: None,
                shade_strength: 0.5,
                height: None,
                full_bright: false,
                blend: ParticleBlend::Opaque,
                animation: None,
            }),
            replaces_base,
            double_sided: true,
            lightmapped: false,
        };
        let mut m = MaterialData::FALLBACK;
        m.passes = vec![pass(true), pass(false)];
        m.validate().unwrap();
        m.passes = vec![pass(false), pass(true)];
        assert!(m.validate().is_err());
    }

    /// T04-154: a specular or reflection pass's modifiers are checked as a shade look's are.
    #[test]
    fn a_pass_s_animation_is_validated() {
        use crate::material_animation::{MaterialCurve, ShadeAnimation, ShadeTarget, ShadeTrack};
        let turning = |period| {
            Some(Arc::new(ShadeAnimation {
                tracks: vec![ShadeTrack {
                    target: ShadeTarget::Colour,
                    period,
                    curve: MaterialCurve::Gradient(vec![(0.0, 0xFF00_0000), (1.0, 0xFFFF_FFFF)]),
                }],
                base: ([1.0, 1.0], [0.0, 0.0], 0.0),
            }))
        };
        let pass = |animation: Option<Arc<ShadeAnimation>>, specular: bool| {
            let program = if specular {
                PassProgram::Specular(SpecularMaterial {
                    colour: [0.5; 4],
                    specular_colour: [0.5; 3],
                    power: 8.0,
                    gloss: 1.0,
                    full_bright: false,
                    blend: ParticleBlend::Opaque,
                    base_uv: ShadeMaterial::IDENTITY_UV,
                    detail: None,
                    shade: None,
                    animation,
                })
            } else {
                PassProgram::Reflection(ReflectionMaterial {
                    colour: [0.5; 4],
                    cube: None,
                    fresnel: [0.0, 1.0],
                    bump: None,
                    bump_power: 1.0,
                    shade: None,
                    shade_strength: 0.5,
                    height: None,
                    full_bright: false,
                    blend: ParticleBlend::Opaque,
                    animation,
                })
            };
            MaterialPass {
                texture: None,
                alpha: AlphaMode::Opaque,
                program,
                replaces_base: false,
                double_sided: false,
                lightmapped: false,
            }
        };
        for specular in [true, false] {
            assert!(pass(turning(2.0), specular).is_valid());
            assert!(!pass(turning(f32::NAN), specular).is_valid());
        }
    }
}
