//! The 3D world pass (RFC 0013, slice of T04-005/T04-009): textured static meshes drawn with one matrix per
//! instance, reverse-Z depth and alpha cutoff. Models without a lightmap are lit from the level's own lights
//! ([`lighting`], RFC 0013 amendment 19) or, without them, by a flat light from the camera. The 2D pass draws on top.
//!
//! Skinned meshes (RFC 0013 amendment 7, T04-006) go through a second pipeline of the same shader: each skinned
//! instance has a palette of up to [`MAX_BONES`] skin matrices (palette times inverse bind, multiplied on the CPU
//! when it is seen first; [`pool`]) and is drawn with the world's lighting and fog, or full bright with its own lightmap
//! like a lightmapped static batch (RFC 0013 amendment 10, T04-047).
//!
//! The renderer keeps no CPU copy of world data but the vertices of skinned meshes with [`shapes`]. When the GPU
//! device is rebuilt (or [`crate::Renderer::clear_world`] is called) every mesh, texture and batch is dropped and
//! [`crate::Renderer::world_generation`] changes; the owner of the level uploads it again. Handles from an older
//! generation are refused.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::flares::Flare;
use ss2_render_api::material_animation::{ShadeAnimation, ShadeFrame};
use ss2_render_api::model_cull::shortening_share;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{
    BlendLayers, CubeFace, Fog, MeshData, MeshVertex, SceneLight, TexelFormat, TextureData,
};
use ss2_render_api::skinning::{MAX_BONES, SkinnedMeshData, SkinnedVertex};
use ss2_render_api::{Aabb, Camera, DebugLine, Frustum, Visibility};
use wgpu::util::DeviceExt;

use crate::blend_order::{PlacedBox, blend_order};
use crate::context::RenderError;
use crate::debug_lines::DebugLinesGpu;
use crate::drawing::Drawing;
use crate::flares::FlaresGpu;
use crate::made::NotedDevice;
use crate::particles::{ParticlesGpu, blend_state};
use crate::viewmodel::ViewModel;
use crate::world::bits::BitsMap;
use crate::world::layered::LayerTexture;
use crate::world::passes::PassLook;
use crate::world::pipelines::{Plain, Program, Side};
use crate::world::pool::{Pool, Region, Uniform};
use crate::world::shapes::{MeshShapes, Shaped};
use crate::world::shelf::{Extra, Shelved, Shelves};

mod bits;
pub(crate) mod crumbs;
mod kept;
mod kept_list;
pub(crate) mod layered;
pub(crate) mod lighting;
mod model_lod;
pub(crate) mod outlines;
pub(crate) mod passes;
mod pipelines;
pub(crate) mod pool;
pub(crate) mod refraction;
mod shapes;
mod shelf;
mod texture_key;
pub(crate) mod water;

/// The depth buffer's format.
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The multisample state of a pipeline drawing into the world's targets at `samples` samples. With
/// `alpha_to_coverage` (and more than one sample) the alpha the fragment writes becomes the share of the pixel's
/// samples it covers.
pub(crate) fn multisample(samples: u32, alpha_to_coverage: bool) -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count: samples.max(1),
        mask: !0,
        alpha_to_coverage_enabled: alpha_to_coverage && samples > 1,
    }
}

/// The shader constants of a fragment stage that writes alpha-tested edges as coverage: `A2C` is on when the target
/// is multisampled.
pub(crate) fn coverage_options(samples: u32) -> wgpu::PipelineCompilationOptions<'static> {
    wgpu::PipelineCompilationOptions {
        constants: if samples > 1 { &[("A2C", 1.0)] } else { &[] },
        ..Default::default()
    }
}

/// The colour channels a coverage pipeline writes: not the alpha, which holds the coverage there and would leave the
/// frame translucent.
pub(crate) fn coverage_write_mask(samples: u32) -> wgpu::ColorWrites {
    if samples > 1 {
        wgpu::ColorWrites::COLOR
    } else {
        wgpu::ColorWrites::ALL
    }
}

/// The multisampled colour target the world's passes draw into before it is resolved into the frame's own texture.
struct MsaaColor {
    view: wgpu::TextureView,
    size: (u32, u32),
    format: wgpu::TextureFormat,
}

/// A mesh uploaded with [`crate::Renderer::create_mesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshHandle {
    index: u32,
    generation: u64,
}

/// A texture uploaded with [`crate::Renderer::create_texture`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureHandle {
    index: u32,
    generation: u64,
}

/// A skinned mesh uploaded with [`crate::Renderer::create_skinned_mesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkinnedMeshHandle {
    index: u32,
    generation: u64,
}

/// One skinned mesh drawn once, posed by its own bone palette (RFC 0013 amendment 7).
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedDraw {
    /// What to draw.
    pub mesh: SkinnedMeshHandle,
    /// The base-colour texture; `None` draws `tint` alone.
    pub texture: Option<TextureHandle>,
    /// Multiplies the texture (linear RGBA).
    pub tint: [f32; 4],
    /// Texels whose alpha (after the tint) is below this are not drawn; `None` draws all.
    pub alpha_cutoff: Option<f32>,
    /// Model-to-world matrix.
    pub transform: Mat4,
    /// One bone-to-model matrix per bone of the mesh (its `inverse_bind` list, in order); see
    /// [`ss2_render_api::skinning`]. The parts of one model share it.
    pub palette: Arc<[Mat4]>,
    /// A box, in the mesh's own (model) space, this draw never draws outside of whichever animation plays (RFC
    /// 0013 amendment 9, T04-048): `transform.transformed(bounds)` is what the renderer culls the draw by, not
    /// resampling the animation itself every frame. The world loader's `SkinnedModelData::culling_bounds` is
    /// built to hold this.
    pub bounds: Aabb,
    /// A lightmap: drawn full bright with the mesh's lightmap UVs, like [`WorldBatch::lightmap`] (RFC 0013
    /// amendment 10, T04-047); `None`: lit by the flat light as before.
    pub lightmap: Option<TextureHandle>,
    /// The game's shade material's own look (RFC 0013 amendment 17, T04-067); `None` draws the texture and `tint`
    /// as before.
    pub shade: Option<ShadeLook>,
    /// The material's later configs, drawn over it in order (RFC 0013 amendment 26, T04-071).
    pub passes: Vec<PassLook>,
    /// The part refracts (RFC 0013 amendment 25, T04-080): the refraction pass bends the picture behind it at the
    /// draw's live transform and pose, and nothing else of the draw is drawn. A mask is read at the mesh's second
    /// coordinates. The view model is drawn without it.
    pub refraction: Option<refraction::RefractionLook>,
}

/// How a surface of the game's shade material is drawn (RFC 0013 amendment 17, T04-067; the numbers of
/// [`ss2_render_api::scene_data::ShadeMaterial`] with the textures as handles).
///
/// Worked in the stored (sRGB-encoded) values, as the game does: the base texel (times the draw's tint) times twice
/// `colour`, times twice each shade texel, plus the add texel times its colour; times the light unless `full_bright`;
/// capped at 1. The alpha is the texel's alpha times `colour`'s. A blended look is drawn after everything opaque,
/// depth-tested but not depth-written, and fades towards what leaves the frame unchanged in fog.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadeLook {
    /// The constant colour as stored (RGBA, 0 to 1); its RGB is doubled.
    pub colour: [f32; 4],
    /// Not lit.
    pub full_bright: bool,
    /// Only the front of its faces is drawn (RFC 0013 amendment 47).
    pub one_sided: bool,
    /// How it is laid over what is behind it; [`ParticleBlend::Opaque`] keeps the draw's own `alpha_cutoff`.
    pub blend: ParticleBlend,
    /// The base texture's mapping, as [`ss2_render_api::scene_data::ShadeMaterial::base_uv`].
    pub base_uv: [f32; 6],
    /// Up to three shade textures, on the mesh's coordinates with their own tiling (colour not used).
    pub shades: [Option<LayerTexture>; 3],
    /// The texture added on top, its colour the RGB added for a white texel.
    pub add: Option<LayerTexture>,
    /// Which of the shade textures and the add texture (in that order) are laid on the mesh's second coordinates, those
    /// of a mesh made with [`crate::Renderer::create_shade_mesh`] or
    /// [`crate::Renderer::create_skinned_mesh_with_second_uvs`] (RFC 0013 amendment 29, T04-072); a draw that flags
    /// one on a mesh without them is an error.
    pub second_uv: [bool; 4],
    /// Which of them are laid on the mesh's third coordinates instead, those of a mesh made with
    /// [`crate::Renderer::create_shade_mesh`] given third ones (RFC 0013 amendment 35, T04-086); a draw that flags one
    /// on a mesh without them is an error. A layer is flagged in one of the two at most.
    pub third_uv: [bool; 4],
    /// The blend-layers combine of the base and shade textures (RFC 0013 amendment 42, T04-133) in place of
    /// multiplying them all, on the coordinates it names for the base texture; `None` for a shade look.
    pub layers: Option<BlendLayers>,
    /// What the material's modifiers change every frame, at the clock of [`crate::Renderer::set_animation_time`]
    /// (RFC 0013 amendment 22); `None` for a still look.
    pub animation: Option<Arc<ShadeAnimation>>,
}

impl ShadeLook {
    fn reads_second_uvs(&self) -> bool {
        self.second_uv.contains(&true) || self.layers.is_some_and(|l| l.base_second_uv)
    }

    fn reads_third_uvs(&self) -> bool {
        self.third_uv.contains(&true) || self.layers.is_some_and(|l| l.base_third_uv)
    }

    /// The numbers its modifiers change, as given.
    fn frame(&self) -> ShadeFrame {
        let mut layer_uv = [[1.0, 1.0, 0.0, 0.0]; 4];
        for (uv, layer) in layer_uv
            .iter_mut()
            .zip(self.shades.iter().chain(std::iter::once(&self.add)))
        {
            if let Some(l) = layer {
                *uv = l.uv;
            }
        }
        ShadeFrame {
            colour: self.colour,
            base_uv: self.base_uv,
            layer_uv,
            add_colour: self
                .add
                .map_or([0.0; 3], |a| [a.colour[0], a.colour[1], a.colour[2]]),
        }
    }
}

/// A material uniform its look's modifiers rewrite every frame (RFC 0013 amendment 22).
pub(crate) struct AnimatedMaterial {
    region: Region,
    /// The uniform as built.
    uniform: AnimatedUniform,
    /// The look's numbers before the modifiers.
    frame: ShadeFrame,
    animation: Arc<ShadeAnimation>,
}

/// The uniform an [`AnimatedMaterial`] rewrites.
enum AnimatedUniform {
    /// The world shader's.
    World {
        floats: [f32; 44],
        /// How many shade textures the look draws, and whether it draws its add texture.
        shades: usize,
        add: bool,
    },
    /// A specular, reflection or normal-mapped pass's (`passes.wgsl`).
    Program([f32; passes::PASS_FLOATS]),
}

impl AnimatedMaterial {
    /// Write the look as its modifiers make it at `time`.
    fn update(&self, pool: &mut Pool, time: f64) {
        let mut frame = self.frame;
        self.animation.apply(time, &mut frame);
        match &self.uniform {
            AnimatedUniform::World {
                floats,
                shades,
                add,
            } => {
                let mut u = *floats;
                write_frame(&mut u, &frame, *shades, *add);
                pool.write(&self.region, 0, &u);
            }
            AnimatedUniform::Program(floats) => {
                let mut u = *floats;
                passes::write_program_frame(&mut u, &frame);
                pool.write(&self.region, 0, &u);
            }
        }
    }
}

/// Write a shade look's numbers into the material uniform: its colour, base mapping, the tiling of its first `shades`
/// shade textures and, when `add`, its add texture's colour and tiling.
fn write_frame(u: &mut [f32; 44], frame: &ShadeFrame, shades: usize, add: bool) {
    u[8..12].copy_from_slice(&frame.colour);
    u[16..19].copy_from_slice(&frame.base_uv[..3]);
    u[20..23].copy_from_slice(&frame.base_uv[3..]);
    for (i, uv) in frame.layer_uv.iter().take(shades.min(3)).enumerate() {
        u[24 + 4 * i..28 + 4 * i].copy_from_slice(uv);
    }
    if add {
        u[36..39].copy_from_slice(&frame.add_colour);
        u[39] = 1.0;
        u[40..44].copy_from_slice(&frame.layer_uv[3]);
    }
}

/// One mesh drawn with one look at many places.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldBatch {
    /// What to draw.
    pub mesh: MeshHandle,
    /// The base-colour texture; `None` draws `tint` alone.
    pub texture: Option<TextureHandle>,
    /// Multiplies the texture (linear RGBA).
    pub tint: [f32; 4],
    /// Texels whose alpha (after the tint) is below this are not drawn; `None` draws all. A negative value draws a
    /// share of the pixels equal to the alpha (screen-door transparency).
    pub alpha_cutoff: Option<f32>,
    /// Model-to-world matrices, one per place.
    pub instances: Vec<Mat4>,
    /// A lightmap: the batch is drawn full bright (base colour times the lightmap sampled with the mesh's lightmap
    /// UVs, no light term; RFC 0013 amendment 2). Each lightmap belongs to one placement, so a lightmapped batch
    /// normally has one instance. `None`: lit by the flat light as before.
    pub lightmap: Option<TextureHandle>,
    /// The game's shade material's own look (RFC 0013 amendment 17, T04-067); `None` draws the texture and `tint`
    /// as before.
    pub shade: Option<ShadeLook>,
    /// The material's later configs, drawn over it in order at every place (RFC 0013 amendment 26, T04-071).
    pub passes: Vec<PassLook>,
}

/// The level's sky (RFC 0013 amendment 1): one texture per [`CubeFace`] in its order, each image in the face's
/// orientation convention ([`CubeFace::basis`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyBatch {
    /// The face textures in [`CubeFace::ALL`] order; `None` draws the face in `tint` alone.
    pub faces: [Option<TextureHandle>; 6],
    /// Linear RGBA multiplier on every face.
    pub tint: [f32; 4],
    /// How the cube is turned in the world; it keeps this orientation whichever way the camera looks.
    pub rotation: Quat,
    /// The level's cube half-extent, centre to face (only the ratio to `viewer_height` matters: the drawn cube has its own size).
    pub size: f32,
    /// The viewer's height inside the cube relative to its centre, in the units of `size` (RFC 0013 amendment 3).
    pub viewer_height: f32,
    /// How far below the cube's centre the four ring walls reach, as a share of the half-extent: 1 for a plain cube, 0
    /// when they stop at the centre's height (T04-074); the floor, if there is one, is at their foot.
    pub wall_depth: f32,
    /// The walls' images are shown from `v` 0 to this (1: whole).
    pub wall_v: f32,
}

/// Half the size of the sky cube drawn around the camera (it is drawn at the far plane, so its size changes
/// nothing).
const SKY_HALF_SIZE: f32 = 10.0;

struct GpuSky {
    /// One material per face, in [`CubeFace::ALL`] order; `None` is a face that is not drawn.
    faces: Vec<Option<wgpu::BindGroup>>,
    rotation: Quat,
    /// The viewer's height inside the drawn cube (the level's offset scaled to [`SKY_HALF_SIZE`]).
    viewer_offset: f32,
}

struct GpuMesh {
    /// The fade distance of the model the mesh is of ([`Renderer::set_mesh_fade_distance`]); 0 by default.
    fade_distance: f32,
    /// Its vertices, indices and lightmap UVs, and its tangents when it was made with them (RFC 0013 amendment 44).
    place: Shelved,
    /// Whether it has the blend mask's texture coordinates of a layered mesh (RFC 0013 amendment 15).
    masked: bool,
    /// The second and third texture coordinates of a mesh made for shade textures on other UV maps (RFC 0013 amendments 29
    /// and 35); `None` for the others.
    wide_uvs: Option<WideUvs>,
    /// The box around the vertices, in the mesh's own space (what a model is lit for, RFC 0013 amendment 19).
    bounds: Aabb,
}

/// That a mesh has second and third coordinates, in the one buffer the world pipelines read them from ([`Extra::Wide`]).
struct WideUvs {
    /// Whether the third coordinates were given (else the lightmap's are in their place, or zeros).
    third: bool,
}

struct GpuSkinnedMesh {
    /// [`GpuMesh::fade_distance`] of a skinned mesh.
    fade_distance: f32,
    /// Its vertices, indices and lightmap UVs (T04-047), and its second texture coordinates when it was made with them (RFC
    /// 0013 amendment 29).
    place: Shelved,
    /// The second and third ones together, as the world pipelines read them (amendments 29 and 35).
    wide_uvs: Option<WideUvs>,
    inverse_bind: Vec<Mat4>,
    /// The box around the bind pose, in the mesh's own space (what a model is lit for, RFC 0013 amendment 19).
    bounds: Aabb,
    /// The shapes it can take (RFC 0013 amendment 70); `None` for most.
    shapes: Option<MeshShapes>,
}

struct GpuSkinnedDraw {
    mesh: u32,
    /// Its materials, shared with the draws that look alike. A later [`WorldGpu::set_skinned`] with a draw of the same
    /// mesh and look takes over the objects of this one ([`held_for`]).
    look: Arc<kept::SharedLook>,
    /// Its own numbers: its lighting (the level lights' coefficients for this draw, then its average light and the turn
    /// from its space to the world; group 2, binding 1; RFC 0013 amendments 19 and 26), at [`MATRIX_AT`] its
    /// model-to-world matrix (one instance), at [`PALETTE_AT`] a skin matrix for every bone of its mesh.
    region: Region,
    /// How opaque the draw is this frame (T04-024c): 0 when its level of detail is not the one chosen or it is past
    /// its cull distance, 1 whole, between while it fades out; judged once a frame by [`WorldGpu::update_levels`].
    opacity: f32,
    /// What its lighting holds as the faded share (`model_lod::fade_byte`: 0 whole).
    faded: u8,
    /// Whether the draw had the finer levels of a bias below 0 in the last frame (`model_lod::FINE_MARGIN`).
    fine: bool,
    /// `region` as the shader is given it.
    palette_group: wgpu::BindGroup,
    /// A palette given with [`WorldGpu::set_bone_palette`] that is not in `region` yet: it is written the
    /// first frame the draw is drawn (T09-281). `None`: what is there is what the draw shows.
    pending: Option<Arc<[Mat4]>>,
    /// Whether `region` holds an older matrix than `transform`: [`WorldGpu::set_skinned_transform`] only keeps the
    /// new one, and it is written in the first frame the draw is drawn, with its palette (T03-100).
    instance_stale: bool,
    /// Its model-to-world matrix; culling (T04-048) needs it every frame.
    transform: Mat4,
    /// The matrix it was given with: the draws given with the same one are the parts of one model.
    given: Mat4,
    /// The draw's [`SkinnedDraw::bounds`], in the mesh's own space; culled against the camera's frustum in
    /// `transform`'s world space (T04-048).
    bounds: Aabb,
    /// The box the draw is lit for: around the bind poses of every draw given with the same transform (the parts of
    /// one model).
    lit_box: Aabb,
    /// The placement (in the world) and lights generation its lighting was last computed for; `None`: never.
    lit_for: Option<(Mat4, u64)>,
    /// What draws it in the refraction pass instead of the plain draws.
    refraction: Option<Box<refraction::GpuSkinnedRefraction>>,
    /// Its own vertices, if its pose has shown a shape of its mesh.
    shaped: Option<Shaped>,
}

impl GpuSkinnedDraw {
    /// The vertices it is drawn with, `mesh` being its mesh: that one's, or its own while a shape shows.
    fn vertices<'a>(&'a self, mesh: &'a GpuSkinnedMesh) -> wgpu::BufferSlice<'a> {
        let own = || self.shaped.as_ref()?.slice(mesh.shapes.as_ref()?);
        own().unwrap_or_else(|| mesh.place.vertices().slice(..))
    }

    /// The buffer its matrix is in, for every draw with a region in the same one (T04-179).
    fn matrices(&self) -> wgpu::BufferSlice<'_> {
        self.region.whole()
    }

    /// Which of [`GpuSkinnedDraw::matrices`] is its own.
    fn instance(&self) -> Range<u32> {
        self.region.nth(MATRIX_AT, 64)
    }
}

/// The boxes the first draws of the skinned pool are lit for among themselves, kept while only the draws after them
/// are replaced ([`WorldGpu::set_skinned_after`]).
struct KnownBoxes {
    /// How many draws they are of.
    known: usize,
    /// By the matrix the draws were given with.
    by_place: BitsMap<[u32; 16], Aabb>,
    /// Whether a draw after them was given with the matrix of one of them, and is lit together with it.
    joined: bool,
}

/// A [`ShadeLook`] with its textures' views (shades 1 to 3, then the add texture).
struct GpuShadeLook<'a> {
    look: &'a ShadeLook,
    views: [Option<&'a GpuTexture>; 4],
}

/// The world shader's material uniform (`Material` in `world.wgsl`): the tint, the cutoff and lighting switches, and a
/// shade look's numbers (RFC 0013 amendment 17).
fn material_uniform(
    tint: [f32; 4],
    cutoff: f32,
    unlit: bool,
    lightmapped: bool,
    srgb: bool,
    shade: Option<&GpuShadeLook<'_>>,
) -> [f32; 44] {
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    let mut u = [0f32; 44];
    u[..4].copy_from_slice(&tint);
    u[4] = cutoff;
    u[5] = flag(unlit);
    u[6] = flag(lightmapped);
    u[14] = flag(srgb);
    let Some(GpuShadeLook { look, views }) = shade else {
        return u;
    };
    // A blend-layers look says how its textures combine in the same number, from 2 up.
    u[7] = look.layers.map_or(1.0, |l| 2.0 + l.bits() as f32);
    u[12] = flag(look.full_bright);
    // The shade textures in use; the shader multiplies by the first `count` of them.
    let count = shade_count(views);
    u[13] = count as f32;
    u[15] = fog_neutral(look.blend);
    u[19] = flag(look.blend != ParticleBlend::Opaque);
    // Which of the layers drawn are read with the second coordinates, one bit each (shades 1 to 3, then the add one),
    // and with the third ones (the same bits, four higher).
    u[23] = (0..4)
        .filter(|&i| views[i].is_some())
        .map(|i| {
            let second = if look.second_uv[i] { 1 << i } else { 0 };
            let third = if look.third_uv[i] { 1 << (i + 4) } else { 0 };
            (second | third) as f32
        })
        .sum::<f32>()
        + if look.one_sided { 256.0 } else { 0.0 };
    write_frame(
        &mut u,
        &look.frame(),
        count,
        look.add.is_some() && views[3].is_some(),
    );
    u
}

/// What fog fades a surface blended with `blend` towards: the value that leaves the frame as it is (-1: the fog colour).
pub(crate) fn fog_neutral(blend: ParticleBlend) -> f32 {
    match blend {
        ParticleBlend::Additive | ParticleBlend::AdditiveAlpha | ParticleBlend::Darken => 0.0,
        ParticleBlend::Multiply => 1.0,
        ParticleBlend::Modulate2x => 0.5,
        ParticleBlend::Opaque | ParticleBlend::Alpha | ParticleBlend::Premultiplied => -1.0,
    }
}

/// How many shade textures a look with texture `views` draws: the first ones up to a missing one.
fn shade_count(views: &[Option<&GpuTexture>; 4]) -> usize {
    views[..3].iter().take_while(|v| v.is_some()).count()
}

/// The size of the skinned shaders' palette.
const PALETTE_BYTES: u64 = (MAX_BONES * 64) as u64;

/// The floats of a skinned draw's lighting: its level-light coefficients (RFC 0013 amendment 19), its average light's
/// direction and colour (two `vec4`s) and the turn from its space to the world (three `vec4` rows; amendment 26).
const LIGHTING_FLOATS: usize = lighting::SH_FLOATS + 8 + 12;

/// The size of a skinned draw's lighting.
const LIGHTING_BYTES: u64 = (LIGHTING_FLOATS * 4) as u64;

/// Where a skinned draw's matrix is in its region, and its palette ([`GpuSkinnedDraw::region`]).
const MATRIX_AT: usize = LIGHTING_FLOATS * 4;
const _: () = assert!(
    MATRIX_AT.is_multiple_of(64),
    "the matrices of a pool are read by their number"
);
const PALETTE_AT: usize = (MATRIX_AT + 64).next_multiple_of(pool::STEP);

/// The environment variable that keeps the top mip levels the texture detail leaves out (a diagnostic, T04-157): the card holds them
/// and the sampler skips them, as before they were left out.
pub const KEEP_TOP_LEVELS_ENV: &str = "SS2_KEEP_TOP_LEVELS";

/// The floats of one static instance: its matrix, then its level-light coefficients, then its average light's
/// direction and colour (RFC 0013 amendment 26).
const INSTANCE_FLOATS: usize = 16 + lighting::SH_FLOATS + 8;

/// Where a static instance holds how much of it is faded away (RFC 0013 amendment 53, T04-024c): the coefficients'
/// unused last float, `sh_6.w` in the vertex shader; 0 (the default) is whole. A skinned draw's lighting holds it at
/// the same place after its matrix is left out (`FADE_SLOT - 16`).
const FADE_SLOT: usize = 16 + lighting::SH_FLOATS - 1;

struct GpuTexture {
    /// The texture (a cube map's first face).
    view: wgpu::TextureView,
    /// A cube map's view as a cube (RFC 0013 amendment 26).
    cube: Option<wgpu::TextureView>,
    repeat_u: bool,
    repeat_v: bool,
    border: bool,
}

struct GpuBatch {
    mesh: u32,
    /// What it is drawn with, shared with the batches that look alike and kept by a later list ([`kept`]).
    look: Arc<kept::SharedLook>,
    instances: Range<u32>,
    /// For a batch blended in an order-dependent mode (alpha, premultiplied): each instance's placement box in the
    /// world, what it is sorted back to front by its distance to (RFC 0013 amendment 29; [`crate::blend_order`]);
    /// empty for the others.
    boxes: Vec<PlacedBox>,
    /// Each instance's box in the world: one outside the view is not drawn.
    placed: Vec<Aabb>,
    /// Which side of its faces is the front in every instance; `None` when that differs.
    side: Option<Side>,
    /// For a batch whose mesh is a level of a model: which instances are drawn at this level, by distance.
    lod: Option<model_lod::BatchLod>,
}

/// A surface blended in an order-dependent mode, as it is sorted back to front: one instance of a static batch, or a
/// skinned draw (indices into [`WorldGpu::batches`] and [`WorldGpu::skinned`]).
#[derive(Clone, Copy)]
enum Sorted {
    Static { batch: usize, instance: u32 },
    Skinned(usize),
}

/// Whether the blended pipeline pair `blend` (an index into [`ParticleBlend::ALL`]) blends in an order-dependent mode.
fn order_dependent(blend: Option<usize>) -> bool {
    blend.is_some_and(|i| ParticleBlend::ALL[i].order_dependent())
}

impl WorldGpu {
    /// `which` of the vertices of a mesh at `place`; zeros for a mesh without them.
    fn extra_of<'a>(&'a self, place: &'a Shelved, which: Extra) -> wgpu::BufferSlice<'a> {
        place.extra(which).unwrap_or(&self.blank_uvs).slice(..)
    }

    /// Put a mesh and its lightmap UVs in the graphics card's memory; `alone` as for [`Shelves::hold`]. There are as many
    /// blank coordinates as its buffer has vertices from now on.
    fn place_mesh<V: bytemuck::NoUninit>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (vertices, indices): (&[V], &[u32]),
        lightmap_uvs: Option<&[[f32; 2]]>,
        alone: bool,
    ) -> Result<Shelved, RenderError> {
        let place = self.shelves.hold(device, queue, vertices, indices, alone)?;
        if place.room() > self.blank_uv_vertices {
            self.blank_uv_vertices = place.room().next_power_of_two();
            self.blank_uvs = blank_uv_buffer(device, self.blank_uv_vertices);
        }
        if let Some(uvs) = lightmap_uvs {
            place.put(device, queue, Extra::Lightmap, uvs)?;
        }
        Ok(place)
    }
}

/// A buffer holding `contents`, or [`RenderError::OutOfMemory`] when the card has no room for it (T04-157).
fn with_room(
    device: &wgpu::Device,
    label: &'static str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> Result<wgpu::Buffer, RenderError> {
    crate::guarded::buffer_init(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        },
    )
    .ok_or_else(|| {
        RenderError::OutOfMemory(format!(
            "{label}, {:.1} MiB",
            contents.len() as f64 / 1_048_576.0
        ))
    })
}

impl GpuMesh {
    /// The blend mask's texture coordinates, if it has them.
    fn mask_uvs(&self) -> Option<wgpu::BufferSlice<'_>> {
        let own = self.masked.then(|| self.place.extra(Extra::Mask)).flatten();
        own.map(|b| b.slice(..))
    }
}

impl GpuSkinnedMesh {
    /// What the refraction pipeline's mask coordinates are read from: the mesh's own second ones, else whatever is as long
    /// (never read then).
    fn second_uvs(&self) -> wgpu::BufferSlice<'_> {
        let own = self.place.extra(Extra::Mask);
        own.unwrap_or(self.place.vertices()).slice(..)
    }
}

/// Everything the world pass owns on one device.
pub(crate) struct WorldGpu {
    /// The pipelines of the plain opaque materials, once prepared (T04-155).
    pipelines: pipelines::WorldPipelines,
    /// The world shader for any opaque material.
    pipeline: wgpu::RenderPipeline,
    /// The world shader without depth: the sky.
    sky_pipeline: wgpu::RenderPipeline,
    /// The world shader with the skinning vertex stage.
    skinned_pipeline: wgpu::RenderPipeline,
    /// Per [`ParticleBlend::ALL`] entry, the blended (static, skinned) pipelines (RFC 0013 amendment 17); `None` for
    /// the unblended mode.
    blend_pipelines: Vec<Option<(wgpu::RenderPipeline, wgpu::RenderPipeline)>>,
    palette_layout: wgpu::BindGroupLayout,
    /// Where the next mesh's vertices and indices go.
    shelves: Shelves,
    skinned_meshes: Vec<GpuSkinnedMesh>,
    skinned: Vec<GpuSkinnedDraw>,
    /// The viewmodel pass's field of view (at 4:3) and near plane (T04-030, `ss2_render::viewmodel`); `None`
    /// draws nothing. The camera itself is built fresh every frame by [`WorldGpu::encode_viewmodel`], since
    /// the widening depends on that frame's aspect ratio ([`ViewModel::camera`]).
    viewmodel_fov_near: Option<(f32, f32)>,
    /// The viewmodel's draws, built the same way as `skinned` ([`WorldGpu::build_skinned_draw`]).
    viewmodel_draws: Vec<GpuSkinnedDraw>,
    /// The viewmodel pass's own camera uniform buffer and bind group (group 0 of `skinned_pipeline`), separate
    /// from `camera`/`camera_group` so writing it cannot race the world pass recorded into the same encoder.
    viewmodel_camera_buffer: wgpu::Buffer,
    viewmodel_camera_group: wgpu::BindGroup,
    /// The viewmodel pass's own depth attachment, cleared fresh every frame; never the world's `depth` (module
    /// docs of `ss2_render::viewmodel`: the two passes share no depth buffer, so neither can occlude the other).
    viewmodel_depth: Option<(wgpu::TextureView, (u32, u32))>,
    /// The size and sample count a target was refused at (T04-157): not asked for again until the world is dropped or the
    /// size or the count changes, so that a card without room is not asked every frame.
    no_room: Vec<(&'static str, (u32, u32), u32)>,
    /// Samples per pixel of every target of the world's passes (1: no multisampling).
    samples: u32,
    /// The multisampled colour the passes draw into when `samples > 1`; resolved into the frame's texture.
    msaa_colour: Option<MsaaColor>,
    /// The sky cube: six quads, one per face in [`CubeFace::ALL`] order (6 indices each).
    sky_mesh: GpuMesh,
    /// The sky cube's matrix, written every frame (it follows the camera).
    sky_instance: wgpu::Buffer,
    /// Zeros for the second and third coordinates of a mesh that has none, as many as the largest mesh has vertices
    /// ([`WorldGpu::wide_uvs_of`]), and for the lightmap's; never read then.
    blank_uvs: wgpu::Buffer,
    blank_uv_vertices: usize,
    sky: Option<GpuSky>,
    /// The fog of the next frames ([`WorldGpu::set_fog`]).
    fog: Option<Fog>,
    /// Whether the sky takes the flat fog colour while there is fog ([`WorldGpu::set_sky_fog`]).
    sky_fog: bool,
    /// Whether the level's static geometry is drawn (a developer's switch).
    draw_static: bool,
    /// What the skinned draws and the materials write every frame.
    pool: RefCell<Pool>,
    /// The opaque skinned draws of this frame in drawing order (cut-out last, nearest first): kept to spare an allocation.
    skinned_order: RefCell<Vec<(bool, f32, u32)>>,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    /// Indexed by `repeat_u as usize + 2 * repeat_v as usize + 4 * border as usize` ([`WorldGpu::wrap`]).
    samplers: [wgpu::Sampler; 8],
    /// What a lightmap is read with: clamped, linear, **no anisotropy** (T05-010: the original sets a lightmap's
    /// anisotropy to 1 whatever the quality setting says, `lmp_bAllowAnisotropy` being 0 at every level).
    lightmap_sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    meshes: Vec<GpuMesh>,
    textures: Vec<GpuTexture>,
    batches: Vec<GpuBatch>,
    instances: Option<wgpu::Buffer>,
    depth: Option<(wgpu::TextureView, (u32, u32))>,
    generation: u64,
    srgb: bool,
    /// The view-distance option, a scale (1.0 = today's picture): see [`within_view_distance`].
    view_distance: f32,
    /// The models' levels of detail by distance (RFC 0013 amendment 51, T04-024b).
    lod: model_lod::LodState,
    /// The device samples block-compressed textures itself (and `SS2_NO_BC` does not forbid it); when not, they are
    /// decoded to RGBA8 on upload (T04-130).
    bc: bool,
    /// The device samples ASTC (and `SS2_NO_ASTC` does not forbid it): where it has no block compression of the game's kind,
    /// the opaque textures are repacked instead of decoded (T04-176).
    astc: bool,
    /// The largest side kept of a texture decoded to RGBA8 (`SS2_TEXTURE_MAX_SIDE`).
    decoded_max_side: u32,
    /// Bytes of decoded textures after which their side cap falls (`SS2_TEXTURE_BUDGET_MIB`).
    decoded_budget: u64,
    /// What the uploaded textures take on the GPU (an estimate from their sizes).
    texture_memory: crate::bc::TextureMemory,
    /// The top mip levels of every texture that are left out (the texture detail option, T04-157).
    skipped_mips: u32,
    /// The diagnostic `SS2_KEEP_TOP_LEVELS` is set: what T04-157 saves is not saved, to put two pictures side by side.
    keep_levels: bool,
    /// The bytes the level's textures may take together (T04-157): a texture that would take the total past it is sent
    /// with fewer levels. `None`: no limit.
    texture_room: Option<u64>,
    /// The textures uploaded so far by what they hold: the same one asked for again is not decoded and stored twice
    /// (T03-095; the weapons, the enemies, the shots and their pieces share many).
    known_textures: HashMap<(texture_key::TextureKey, bool), u32>,
    /// What a texture the driver refused is drawn with (T04-153): one mid-grey texel, made on the first need.
    placeholder: Option<wgpu::TextureView>,
    /// The debug-line pass (T04-018b): drawn in this same render pass, after the world's own geometry, so
    /// depth-tested lines are hidden behind whatever this frame drew.
    debug_lines: DebugLinesGpu,
    /// The particle pass (T04-013): drawn in this same render pass after the opaque geometry, depth-tested, no depth
    /// write.
    particles: ParticlesGpu,
    /// The level's lens flares and lamp glows (T04-089), drawn over the finished world.
    flares: FlaresGpu,
    /// The ground crumbs (RFC 0013 amendment 14, T04-064), drawn after the static batches.
    crumbs: crumbs::CrumbsGpu,
    /// The layered ground (RFC 0013 amendment 15, T04-065), drawn after the static batches.
    layered: layered::LayeredGpu,
    /// The water surfaces (RFC 0013 amendment 16, T04-066), drawn after the opaque world.
    water: water::WaterGpu,
    /// The refracting surfaces (RFC 0013 amendment 25, T04-078), drawn over fresh crops of the picture before water.
    refraction: refraction::RefractionGpu,
    /// The outlines the shadows are made of (T04-011).
    outlines: outlines::OutlinesGpu,
    /// The particles of the viewmodel pass, in its own camera space ([`WorldGpu::set_viewmodel_particles`], T04-050).
    viewmodel_particles: ParticlesGpu,
    /// The level's own lights ([`WorldGpu::set_lights`], RFC 0013 amendment 19); `None`: the flat camera light.
    lights: Option<lighting::LevelLights>,
    /// Bumped by every [`WorldGpu::set_lights`], so skinned draws relight.
    lights_generation: u64,
    /// See [`KnownBoxes`]; `None` until [`WorldGpu::set_skinned_after`] needs them.
    known_boxes: Option<KnownBoxes>,
    /// The palette [`WorldGpu::set_bone_palette`] was given last and found good.
    looked_through: Option<Arc<[Mat4]>>,
    /// The looks of the skinned draws and the view model's, and of those that were drawn since the level began.
    skinned_looks: kept::KeptLooks,
    /// How many skinned draws [`WorldGpu::set_skinned`] has made GPU objects for.
    #[cfg(test)]
    pub(crate) skinned_built: u64,
    /// How many static batch looks [`WorldGpu::set_world`] has made GPU objects for.
    #[cfg(test)]
    pub(crate) batch_looks_built: u64,
    /// The static instances' coefficients and average light of the last [`WorldGpu::set_world`], by placement and model
    /// box: a level redrawn with a moved attachment does not relight the rest.
    sh_cache: BitsMap<([u32; 16], [u32; 6]), [f32; INSTANCE_FLOATS - 16]>,
    /// The same for what the last [`WorldGpu::set_world`] made after the start it kept.
    moving_sh_cache: BitsMap<([u32; 16], [u32; 6]), [f32; INSTANCE_FLOATS - 16]>,
    /// The list `batches` was made from; empty when nothing of it may be kept.
    kept_list: kept_list::KeptList,
    /// How many instances [`WorldGpu::set_world`] has made.
    #[cfg(test)]
    pub(crate) instances_made: u64,
    /// The clock materials' modifiers run at, in seconds ([`WorldGpu::set_animation_time`], RFC 0013 amendment 22).
    animation_time: f64,
    /// The world camera of the last frame: the viewmodel is lit where it is in the world.
    last_camera: Option<Camera>,
    /// The pipelines of the materials' later configs (RFC 0013 amendment 26).
    passes: passes::PassesGpu,
}

impl WorldGpu {
    /// Build the pipeline for a `format` target. `generation` starts the handle generation.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        generation: u64,
        sampling: ss2_render_api::texture_sampling::WorldSampling,
    ) -> Self {
        let samples = samples.max(1);
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("world"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world.wgsl",
                include_str!("world.wgsl"),
            )),
        });
        let camera = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("world camera"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world camera"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        let viewmodel_camera_buffer = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("viewmodel camera"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let viewmodel_camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewmodel camera"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: viewmodel_camera_buffer.as_entire_binding(),
            }],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world material layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // A shade material's three shade textures and its add texture, tiled (RFC 0013 amendment 17).
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned palette layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(PALETTE_BYTES),
                    },
                    count: None,
                },
                // The draw's level-light coefficients (RFC 0013 amendment 19).
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(LIGHTING_BYTES),
                    },
                    count: None,
                },
            ],
        });
        let outlines = outlines::OutlinesGpu::new(device, &palette_layout);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let skinned_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinned layout"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&material_layout),
                Some(&palette_layout),
            ],
            immediate_size: 0,
        });
        let pipelines =
            pipelines::WorldPipelines::new(shader, layout, skinned_layout, format, samples);
        let pipeline = pipelines.make(device, "world", Program::Opaque { skinned: false });
        let sky_pipeline = pipelines.make(device, "sky", Program::Sky);
        let skinned_pipeline = pipelines.make(device, "skinned", Program::Opaque { skinned: true });
        let blend_pipelines = ParticleBlend::ALL
            .iter()
            .map(|&mode| {
                let blend = blend_state(mode)?;
                Some((
                    pipelines.make(
                        device,
                        "world blended",
                        Program::Blended {
                            skinned: false,
                            blend,
                            cull: None,
                        },
                    ),
                    pipelines.make(
                        device,
                        "skinned blended",
                        Program::Blended {
                            skinned: true,
                            blend,
                            cull: None,
                        },
                    ),
                ))
            })
            .collect();
        let blank_uvs = blank_uv_buffer(device, BLANK_UV_VERTICES);
        let sky_mesh = sky_cube(device, 1.0, 1.0);
        let sky_instance = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("sky instance"),
            size: (INSTANCE_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let borders = device
            .features()
            .contains(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER);
        // Diagnostic (T04-157): the levels the texture detail leaves out are kept and the sampler skips them, as it did before they were
        // left out, to put two pictures side by side.
        let keep_levels =
            std::env::var(KEEP_TOP_LEVELS_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
        let clamp = if keep_levels {
            f32::from(sampling.skipped_mips)
        } else {
            0.0
        };
        let sampler = |repeat_u: bool, repeat_v: bool, border: bool| {
            let border = border && borders;
            let mode = |repeat| {
                if repeat {
                    wgpu::AddressMode::Repeat
                } else if border {
                    wgpu::AddressMode::ClampToBorder
                } else {
                    wgpu::AddressMode::ClampToEdge
                }
            };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("world sampler"),
                address_mode_u: mode(repeat_u),
                address_mode_v: mode(repeat_v),
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: u16::from(sampling.anisotropy.clamp(1, 16)),
                // The top levels the texture detail leaves out are not on the card (or not in the view): `crate::trim`.
                lod_min_clamp: clamp,
                border_color: border.then_some(wgpu::SamplerBorderColor::TransparentBlack),
                ..Default::default()
            })
        };
        let samplers = [
            sampler(false, false, false),
            sampler(true, false, false),
            sampler(false, true, false),
            sampler(true, true, false),
            sampler(false, false, true),
            sampler(true, false, true),
            sampler(false, true, true),
            sampler(true, true, true),
        ];
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lightmap sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 1,
            lod_min_clamp: clamp,
            ..Default::default()
        });
        let white = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("world white texel"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255, 255, 255, 255],
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        let crumbs =
            crumbs::CrumbsGpu::new(device, format, samples, &camera_layout, &material_layout);
        let layered = layered::LayeredGpu::new(device, format, samples, &camera_layout);
        let water = water::WaterGpu::new(device, format, samples, &camera_layout);
        let refraction = refraction::RefractionGpu::new(
            device,
            format,
            samples,
            &camera_layout,
            &palette_layout,
        );
        let passes = passes::PassesGpu::new(
            device,
            queue,
            format,
            samples,
            &camera_layout,
            &material_layout,
            &palette_layout,
        );
        Self {
            pipelines,
            pipeline,
            sky_pipeline,
            skinned_pipeline,
            blend_pipelines,
            palette_layout,
            shelves: Shelves::default(),
            skinned_meshes: Vec::new(),
            skinned: Vec::new(),
            viewmodel_fov_near: None,
            viewmodel_draws: Vec::new(),
            viewmodel_camera_buffer,
            viewmodel_camera_group,
            viewmodel_depth: None,
            no_room: Vec::new(),
            samples,
            msaa_colour: None,
            sky_mesh,
            sky_instance,
            blank_uvs,
            blank_uv_vertices: BLANK_UV_VERTICES,
            sky: None,
            fog: None,
            sky_fog: false,
            draw_static: true,
            camera,
            camera_group,
            material_layout,
            samplers,
            lightmap_sampler,
            white,
            meshes: Vec::new(),
            textures: Vec::new(),
            batches: Vec::new(),
            instances: None,
            depth: None,
            generation,
            srgb: format.is_srgb(),
            view_distance: 1.0,
            lod: model_lod::LodState::default(),
            bc: crate::bc::use_native_bc(
                device
                    .features()
                    .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
                std::env::var(crate::bc::NO_BC_ENV).ok().as_deref(),
            ),
            astc: crate::bc::use_native_bc(
                device
                    .features()
                    .contains(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
                std::env::var(crate::astc::NO_ASTC_ENV).ok().as_deref(),
            ),
            decoded_max_side: crate::bc::max_side_from(
                std::env::var(crate::bc::MAX_SIDE_ENV).ok().as_deref(),
                crate::bc::DECODED_MAX_SIDE,
            )
            .min(device.limits().max_texture_dimension_2d),
            decoded_budget: crate::bc::budget_from(
                std::env::var(crate::bc::BUDGET_ENV).ok().as_deref(),
            ),
            texture_memory: crate::bc::TextureMemory::default(),
            skipped_mips: if keep_levels {
                0
            } else {
                u32::from(sampling.skipped_mips)
            },
            keep_levels,
            texture_room: None,
            known_textures: HashMap::new(),
            placeholder: None,
            debug_lines: DebugLinesGpu::new(device, format, samples),
            particles: ParticlesGpu::new(device, format, samples),
            flares: FlaresGpu::new(device, format, samples),
            crumbs,
            layered,
            water,
            refraction,
            outlines,
            viewmodel_particles: ParticlesGpu::new(device, format, samples),
            lights: None,
            lights_generation: 0,
            pool: RefCell::default(),
            skinned_order: RefCell::default(),
            skinned_looks: kept::KeptLooks::default(),
            #[cfg(test)]
            skinned_built: 0,
            #[cfg(test)]
            batch_looks_built: 0,
            sh_cache: BitsMap::default(),
            moving_sh_cache: BitsMap::default(),
            known_boxes: None,
            looked_through: None,
            kept_list: kept_list::KeptList::default(),
            #[cfg(test)]
            instances_made: 0,
            animation_time: 0.0,
            last_camera: None,
            passes,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether a texture in `format` can be uploaded: every format can, a block-compressed one is decoded to RGBA8 on a
    /// GPU without block-compression support (T04-130).
    pub(crate) fn supports(&self, _format: TexelFormat) -> bool {
        true
    }

    /// Whether block-compressed textures are sampled as they are (`false`: decoded to RGBA8 on upload).
    pub(crate) fn native_bc(&self) -> bool {
        self.bc
    }

    /// Act as a GPU without any block compression (a test cannot set the environment safely).
    #[cfg(test)]
    pub(crate) fn force_decoded_textures(&mut self) {
        self.bc = false;
        self.astc = false;
    }

    /// What the textures uploaded since the last [`Self::clear`] take.
    pub(crate) fn texture_memory(&self) -> crate::bc::TextureMemory {
        self.texture_memory
    }

    /// [`crate::Renderer::set_texture_room`].
    pub(crate) fn set_texture_room(&mut self, room: Option<u64>) {
        self.texture_room = room;
    }

    pub(crate) fn texture_room(&self) -> Option<u64> {
        self.texture_room
    }

    /// Drop every mesh, texture and batch; older handles stop working.
    pub(crate) fn clear(&mut self) {
        self.meshes.clear();
        self.shelves.clear();
        self.textures.clear();
        self.texture_memory = crate::bc::TextureMemory::default();
        self.known_textures.clear();
        self.batches.clear();
        self.instances = None;
        self.sky = None;
        self.skinned_meshes.clear();
        self.lod.clear();
        self.skinned.clear();
        self.skinned_looks.clear();
        self.known_boxes = None;
        self.looked_through = None;
        self.viewmodel_fov_near = None;
        self.viewmodel_draws.clear();
        self.particles.clear();
        self.flares.clear();
        self.viewmodel_particles.clear();
        self.crumbs.clear();
        self.layered.clear();
        self.water.clear();
        self.refraction.clear();
        self.outlines.clear();
        self.lights = None;
        self.lights_generation += 1;
        self.sh_cache.clear();
        self.moving_sh_cache.clear();
        self.kept_list.clear();
        self.no_room.clear();
        // The targets of the picture (T04-157): without a level there is no world to draw, and the menu need not hold them (at
        // 1920 x 1080 with four samples 100 MiB, at 3840 x 2160 500). The next level makes them at its first frame.
        self.depth = None;
        self.viewmodel_depth = None;
        self.msaa_colour = None;
        self.generation += 1;
    }

    /// [`crate::Renderer::prepare_pipelines`].
    pub(crate) fn prepare_pipelines(&self, device: &wgpu::Device) -> bool {
        self.pipelines.build_next(device) || self.passes.build_next(device)
    }

    pub(crate) fn create_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &MeshData,
    ) -> Result<MeshHandle, RenderError> {
        mesh.validate()
            .map_err(|e| RenderError::World(e.to_string()))?;
        if mesh.indices.is_empty() {
            return Err(RenderError::World(
                "a mesh needs at least one triangle".into(),
            ));
        }
        // T04-157: a card without room for the level's geometry says so (the level is not played with holes in it).
        let place = self.place_mesh(
            device,
            queue,
            (&mesh.vertices, &mesh.indices),
            mesh.lightmap_uvs.as_deref(),
            false,
        )?;
        if let Some(tangents) = &mesh.tangents {
            place.put(device, queue, Extra::Tangents, tangents)?;
        }
        let index = u32::try_from(self.meshes.len())
            .map_err(|_| RenderError::World("too many meshes".into()))?;
        crate::made::mesh();
        self.meshes.push(GpuMesh {
            fade_distance: 0.0,
            place,
            masked: false,
            wide_uvs: None,
            bounds: mesh
                .bounds()
                .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO)),
        });
        Ok(MeshHandle {
            index,
            generation: self.generation,
        })
    }

    pub(crate) fn create_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &TextureData,
        whole: bool,
    ) -> Result<TextureHandle, RenderError> {
        texture
            .validate()
            .map_err(|e| RenderError::World(e.to_string()))?;
        let key = (texture_key::of(texture), whole);
        if let Some(&index) = self.known_textures.get(&key) {
            return Ok(TextureHandle {
                index,
                generation: self.generation,
            });
        }
        let limit = device.limits().max_texture_dimension_2d;
        // A GPU without block compression (a phone's Mali) gets the opaque textures as ASTC (T04-176), and the decoded levels
        // of the others (T04-130).
        let repacked = (!self.bc && self.astc && texture.width.max(texture.height) <= limit)
            .then(|| crate::astc::from_bc1(texture))
            .flatten();
        let decoded;
        let mut dropped_levels = 0;
        let was_decoded = texture.format != TexelFormat::Rgba8 && !self.bc && repacked.is_none();
        let texture = if was_decoded {
            let side = crate::bc::side_for_budget(
                self.decoded_max_side,
                self.texture_memory.bytes,
                self.decoded_budget,
            );
            let made = crate::bc::to_rgba8(texture, side);
            dropped_levels = made.dropped_levels;
            decoded = made.texture;
            &decoded
        } else {
            texture
        };
        let (w, h) = (texture.width, texture.height);
        if w > limit || h > limit {
            return Err(RenderError::World(format!(
                "a {w}x{h} texture exceeds the limit of {limit}"
            )));
        }
        let block = texture.format != TexelFormat::Rgba8;
        if block && (!w.is_multiple_of(4) || !h.is_multiple_of(4)) {
            return Err(RenderError::World(format!(
                "a block-compressed texture must be a multiple of 4 in size, not {w}x{h}"
            )));
        }
        let format = match (texture.format, self.srgb) {
            (TexelFormat::Bc1, srgb) if repacked.is_some() => wgpu::TextureFormat::Astc {
                block: wgpu::AstcBlock::B4x4,
                channel: if srgb {
                    wgpu::AstcChannel::UnormSrgb
                } else {
                    wgpu::AstcChannel::Unorm
                },
            },
            (TexelFormat::Rgba8, false) => wgpu::TextureFormat::Rgba8Unorm,
            (TexelFormat::Rgba8, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
            (TexelFormat::Bc1, false) => wgpu::TextureFormat::Bc1RgbaUnorm,
            (TexelFormat::Bc1, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
            (TexelFormat::Bc2, false) => wgpu::TextureFormat::Bc2RgbaUnorm,
            (TexelFormat::Bc2, true) => wgpu::TextureFormat::Bc2RgbaUnormSrgb,
            (TexelFormat::Bc3, false) => wgpu::TextureFormat::Bc3RgbaUnorm,
            (TexelFormat::Bc3, true) => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
        };
        // A flat RGBA8 texture stored without a chain gets one, as the original's GPU path does.
        let generated: Option<Vec<Vec<u8>>> = (texture.format == TexelFormat::Rgba8
            && !texture.cube
            && texture.mips.len() == 1
            && (w > 1 || h > 1))
            .then(|| crate::mips::rgba8_chain(w, h, &texture.mips[0]));
        let mip_data: &[Vec<u8>] = generated
            .as_deref()
            .or(repacked.as_deref())
            .unwrap_or(&texture.mips);
        u32::try_from(mip_data.len())
            .map_err(|_| RenderError::World("too many mip levels".into()))?;
        let layers = if texture.cube { 6 } else { 1 };
        // T04-157: the top levels the texture detail leaves out are not sent; a level that would take the textures past
        // their room goes the same way, and so does one the card refuses (a smaller one is tried before a grey one).
        // A texture read through a sampler that never skipped levels keeps them: the glows, flares and particles (`whole`) and every
        // cube map (a reflection's, read only through the cube sampler).
        let asked = if whole || texture.cube {
            0
        } else {
            self.skipped_mips
                .min(mip_data.len().saturating_sub(1) as u32)
        };
        let room = self
            .texture_room
            .map(|room| room.saturating_sub(self.texture_memory.bytes));
        let mut skip = crate::trim::skip_for_room(w, h, block, mip_data, asked, room);
        let (gpu, trim) = loop {
            let trim = crate::trim::plan(w, h, mip_data.len(), block, skip);
            let kept = &mip_data[trim.dropped as usize..];
            let (kw, kh) = crate::trim::level_size(w, h, trim.dropped);
            // Each level holds a cube map's six faces; the upload wants each face's levels together.
            let data: Vec<u8> = if texture.cube {
                (0..6)
                    .flat_map(|f| {
                        kept.iter().flat_map(move |level| {
                            let face = level.len() / 6;
                            level[f * face..(f + 1) * face].iter().copied()
                        })
                    })
                    .collect()
            } else {
                kept.concat()
            };
            // A texture the driver refuses (too large, a format it does not take, no memory) is drawn as a mid-grey one,
            // for what is drawn with an invalid texture would take the whole picture with it (T04-153).
            let gpu = crate::guarded::texture_with_data(
                device,
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("world texture"),
                    size: wgpu::Extent3d {
                        width: kw,
                        height: kh,
                        depth_or_array_layers: layers,
                    },
                    mip_level_count: kept.len() as u32,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                &data,
            );
            if gpu.is_some() || skip + 1 >= mip_data.len() as u32 {
                break (gpu, trim);
            }
            skip += 1;
        };
        let sent = if gpu.is_some() {
            crate::trim::bytes_from(mip_data, trim.dropped)
        } else {
            0
        };
        self.texture_memory.add(sent, was_decoded, dropped_levels);
        self.texture_memory.repacked += u32::from(repacked.is_some());
        self.texture_memory
            .left_out(trim.dropped, skip > asked && gpu.is_some());
        let index = u32::try_from(self.textures.len())
            .map_err(|_| RenderError::World("too many textures".into()))?;
        let (view, cube) = match &gpu {
            Some(gpu) => (
                gpu.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    array_layer_count: Some(1),
                    base_mip_level: trim.hidden,
                    ..Default::default()
                }),
                texture.cube.then(|| {
                    gpu.create_view(&wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::Cube),
                        base_mip_level: trim.hidden,
                        ..Default::default()
                    })
                }),
            ),
            // No cube map either: a reflection without one reads the white one.
            None => (self.placeholder_view(device, queue), None),
        };
        self.textures.push(GpuTexture {
            view,
            cube,
            repeat_u: texture.repeat_u,
            repeat_v: texture.repeat_v,
            border: texture.border,
        });
        self.known_textures.insert(key, index);
        Ok(TextureHandle {
            index,
            generation: self.generation,
        })
    }

    /// The mid-grey texel a refused texture is drawn with.
    fn placeholder_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> wgpu::TextureView {
        use wgpu::util::DeviceExt;
        self.placeholder
            .get_or_insert_with(|| {
                device
                    .create_texture_with_data(
                        queue,
                        &wgpu::TextureDescriptor {
                            label: Some("placeholder texture"),
                            size: wgpu::Extent3d {
                                width: 1,
                                height: 1,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        },
                        wgpu::util::TextureDataOrder::LayerMajor,
                        &[128, 128, 128, 255],
                    )
                    .create_view(&wgpu::TextureViewDescriptor::default())
            })
            .clone()
    }

    fn mesh_index(&self, h: MeshHandle) -> Result<u32, RenderError> {
        if h.generation != self.generation || h.index as usize >= self.meshes.len() {
            return Err(RenderError::World(format!(
                "mesh {h:?} is stale or unknown (world generation {})",
                self.generation
            )));
        }
        Ok(h.index)
    }

    fn texture(&self, h: TextureHandle) -> Result<&GpuTexture, RenderError> {
        if h.generation != self.generation {
            return Err(RenderError::World(format!(
                "texture {h:?} is stale (world generation {})",
                self.generation
            )));
        }
        self.textures
            .get(h.index as usize)
            .ok_or_else(|| RenderError::World(format!("texture {h:?} is unknown")))
    }

    /// Replace what is drawn. Nothing changes if it returns an error. What was made for the start of the last list is
    /// kept when `batches` starts the same ([`kept_list`]).
    pub(crate) fn set_world(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut batches: Vec<WorldBatch>,
    ) -> Result<(), RenderError> {
        let start = if self.instances_fit(0, &batches) {
            self.kept_list.start_of(&batches)
        } else {
            kept_list::Start::default()
        };
        let rest = batches.split_off(start.batches);
        self.set_batches(device, queue, start, rest, true)
    }

    /// [`WorldGpu::set_world`] of the first `known` batches drawn now and `rest` after them (T03-104).
    pub(crate) fn set_world_after(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        known: usize,
        mut rest: Vec<WorldBatch>,
    ) -> Result<(), RenderError> {
        let Some(first) = self.kept_list.batches().get(..known) else {
            return Err(RenderError::World(format!(
                "{known} batches are to stay, and there are {}",
                self.kept_list.batches().len()
            )));
        };
        let start = if self.instances_fit(self.kept_list.up_to(known).instances, &rest) {
            self.kept_list.start_after(known, &rest)
        } else {
            kept_list::Start::default()
        };
        let rest = if start.batches < known {
            // Some of those that stay are to be made again too.
            let again = first[start.batches..].iter().cloned();
            again.chain(rest).collect()
        } else {
            rest.split_off(start.batches - known)
        };
        self.set_batches(device, queue, start, rest, false)
    }

    /// [`crate::Renderer::world_serial`].
    pub(crate) fn world_serial(&self) -> u64 {
        self.kept_list.serial()
    }

    /// Whether `more` placements and those of `batches` have room in the instance buffer: what is kept of a list stays
    /// where it is in it.
    fn instances_fit(&self, more: usize, batches: &[WorldBatch]) -> bool {
        let count = more + batches.iter().map(|b| b.instances.len()).sum::<usize>();
        self.instances
            .as_ref()
            .is_some_and(|b| instance_bytes(count) <= b.size())
    }

    /// Draw the `start` of the list held and `batches` after it. `whole`: [`kept_list::KeptList::replace`].
    fn set_batches(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        start: kept_list::Start,
        batches: Vec<WorldBatch>,
        whole: bool,
    ) -> Result<(), RenderError> {
        let rest = &batches[..];
        let instance_count: usize =
            start.instances + rest.iter().map(|b| b.instances.len()).sum::<usize>();
        let fits = self.instances_fit(start.instances, rest);
        let mut matrices: Vec<f32> =
            Vec::with_capacity((instance_count - start.instances) * INSTANCE_FLOATS);
        let mut planned = Vec::with_capacity(rest.len());
        let boxes = self.model_boxes(rest);
        // Every placement's box, made when a batch is sorted (RFC 0013 amendment 29).
        let mut placements: Option<BitsMap<[u32; 16], Aabb>> = None;
        let mut cache = BitsMap::default();
        // The looks of the batches held: a list that repeats them builds nothing for them (T09-280).
        let mut looks = kept::KeptLooks::default();
        for b in &self.batches[start.drawn..] {
            looks.hold(&b.look);
        }
        // Those of the start are looked through only for one that is not among the others.
        let mut all_held = start.drawn == 0;
        #[cfg(test)]
        let mut built = 0;
        for (i, b) in (start.batches..).zip(rest) {
            let mesh = self.mesh_index(b.mesh)?;
            for t in b.texture.iter().chain(&b.lightmap) {
                self.texture(*t)?;
            }
            let cutoff = b.alpha_cutoff.unwrap_or(0.0);
            if !b.tint.iter().all(|c| c.is_finite()) || !cutoff.is_finite() {
                return Err(RenderError::World(format!(
                    "batch {i} has a non-finite tint or cutoff"
                )));
            }
            if !b.instances.iter().all(Mat4::is_finite) {
                return Err(RenderError::World(format!(
                    "batch {i} has a non-finite matrix"
                )));
            }
            let first = u32::try_from(start.instances + matrices.len() / INSTANCE_FLOATS)
                .map_err(|_| RenderError::World("too many instances".into()))?;
            for m in &b.instances {
                matrices.extend_from_slice(&m.to_cols_array());
                // A lightmapped surface ignores the coefficients; its later configs do not (RFC 0013 amendment 26).
                let lit = match &self.lights {
                    Some(lights) if b.lightmap.is_none() || !b.passes.is_empty() => {
                        let bounds = boxes
                            .get(&matrix_key(m))
                            .copied()
                            .unwrap_or(self.meshes[mesh as usize].bounds);
                        let key = (matrix_key(m), aabb_key(bounds));
                        *cache.entry(key).or_insert_with(|| {
                            let held = self
                                .moving_sh_cache
                                .get(&key)
                                .or_else(|| self.sh_cache.get(&key));
                            held.copied().unwrap_or_else(|| {
                                lit_floats(lights.light(*m, bounds, Quat::IDENTITY))
                            })
                        })
                    }
                    _ => [0.0; INSTANCE_FLOATS - 16],
                };
                matrices.extend_from_slice(&lit);
            }
            let last = u32::try_from(start.instances + matrices.len() / INSTANCE_FLOATS)
                .map_err(|_| RenderError::World("too many instances".into()))?;
            if first == last {
                continue;
            }
            let wide = self.meshes[mesh as usize].wide_uvs.as_ref();
            if let Some(shade) = &b.shade {
                if shade.reads_second_uvs() && wide.is_none() {
                    return Err(RenderError::World(format!(
                        "batch {i} reads second coordinates its mesh does not have"
                    )));
                }
                if shade.reads_third_uvs() && !wide.is_some_and(|w| w.third) {
                    return Err(RenderError::World(format!(
                        "batch {i} reads third coordinates its mesh does not have"
                    )));
                }
            }
            passes::check_second_uvs(
                &b.passes,
                b.lightmap.is_some(),
                wide.is_some(),
                wide.is_some_and(|w| w.third),
            )
            .map_err(|e| RenderError::World(format!("batch {i}: {e}")))?;
            let mut found = looks.find(b.into());
            if found.is_none() && !all_held {
                all_held = true;
                for b in &self.batches[..start.drawn] {
                    looks.hold(&b.look);
                }
                found = looks.find(b.into());
            }
            let look = match found {
                Some(look) => look,
                None => {
                    let look = self
                        .build_look(device, b.into())
                        .map_err(|e| RenderError::World(format!("batch {i}: {e}")))?;
                    looks.hold(&look);
                    #[cfg(test)]
                    {
                        built += 1;
                    }
                    look
                }
            };
            let own = self.meshes[mesh as usize].bounds;
            let boxes = if order_dependent(look.blend) {
                let placements =
                    placements.get_or_insert_with(|| self.placement_boxes(rest.iter()));
                b.instances
                    .iter()
                    .map(|m| {
                        let bounds = placements.get(&matrix_key(m)).copied().unwrap_or(own);
                        PlacedBox::new(*m, bounds)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            planned.push(GpuBatch {
                mesh,
                look,
                instances: first..last,
                boxes,
                placed: b.instances.iter().map(|m| own.transformed(*m)).collect(),
                side: Side::of_all(&b.instances),
                lod: self.lod.batch_of(mesh, &b.instances),
            });
        }
        #[cfg(test)]
        {
            self.instances_made += (matrices.len() / INSTANCE_FLOATS) as u64;
        }
        if instance_count == 0 {
            self.instances = None;
        } else if !fits {
            // Some room for what comes and goes with the frames, so that the start can stay.
            let room = instance_count + (instance_count / 4).max(64);
            self.instances = crate::guarded::buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("world instances"),
                    size: instance_bytes(room),
                    // COPY_DST: a list that starts the same writes its rest here, and a placement that fades out is written
                    // its faded share every frame it changes (T04-024c).
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
            if self.instances.is_none() {
                // T04-157: nothing is drawn from a list that is not there, and the owner is told.
                return Err(RenderError::OutOfMemory(format!(
                    "the placements of the level's models, {:.1} MiB",
                    instance_bytes(room) as f64 / 1_048_576.0
                )));
            }
        }
        if let Some(buffer) = &self.instances
            && !matrices.is_empty()
        {
            queue.write_buffer(
                buffer,
                instance_bytes(start.instances),
                bytemuck::cast_slice(&matrices),
            );
        }
        self.batches.truncate(start.drawn);
        self.batches.append(&mut planned);
        if start.batches == 0 {
            self.sh_cache = cache;
            self.moving_sh_cache.clear();
        } else {
            self.moving_sh_cache = cache;
        }
        self.kept_list.replace(start.batches, batches, whole);
        #[cfg(test)]
        {
            self.batch_looks_built += built;
        }
        Ok(())
    }

    /// Per placement (matrix), the box around every unlit mesh drawn with it: the parts of one model share their
    /// placement, and the original lights the model for its whole box.
    fn model_boxes(&self, batches: &[WorldBatch]) -> BitsMap<[u32; 16], Aabb> {
        if self.lights.is_none() {
            return BitsMap::default();
        }
        self.placement_boxes(batches.iter().filter(|b| b.lightmap.is_none()))
    }

    /// Per placement (matrix), the box around every mesh of `batches` drawn with it.
    fn placement_boxes<'a>(
        &self,
        batches: impl Iterator<Item = &'a WorldBatch>,
    ) -> BitsMap<[u32; 16], Aabb> {
        let mut boxes: BitsMap<[u32; 16], Aabb> = BitsMap::default();
        for b in batches {
            let Ok(mesh) = self.mesh_index(b.mesh) else {
                continue;
            };
            // A coarser level of a model is lit by the box of the first (the level the placement is lit for).
            if self.lod.is_coarser(mesh) {
                continue;
            }
            let bounds = self.meshes[mesh as usize].bounds;
            for m in &b.instances {
                boxes
                    .entry(matrix_key(m))
                    .and_modify(|a| *a = Aabb::new(a.min.min(bounds.min), a.max.max(bounds.max)))
                    .or_insert(bounds);
            }
        }
        boxes
    }

    /// Light models without a lightmap from the level's own lights (RFC 0013 amendment 19) from the next
    /// [`WorldGpu::set_world`] on, for skinned draws and the view model from the next frame; `None` goes back to the
    /// flat camera light. Nothing changes if it returns an error (a light that does not pass
    /// [`SceneLight::validate`]).
    /// Run materials' modifiers at `seconds` of the animation clock from the next frame on (RFC 0013 amendment 22).
    pub(crate) fn set_animation_time(&mut self, seconds: f64) {
        self.animation_time = seconds;
    }

    pub(crate) fn set_lights(
        &mut self,
        lights: Option<Vec<SceneLight>>,
    ) -> Result<(), RenderError> {
        if let Some(lights) = &lights
            && let Some((i, e)) = lights
                .iter()
                .enumerate()
                .find_map(|(i, l)| l.validate().err().map(|e| (i, e)))
        {
            return Err(RenderError::World(format!("light {i}: {e}")));
        }
        self.lights = lights.map(lighting::LevelLights::new);
        self.lights_generation += 1;
        self.sh_cache.clear();
        self.moving_sh_cache.clear();
        self.kept_list.make_again();
        Ok(())
    }

    /// The one light the level's lights make around a model drawn with `transform` whose own box is `bounds`
    /// (T05-100): the unit direction towards it and its colour in stored values 0 to 1. `None` when the level
    /// has no lights set ([`WorldGpu::set_lights`]).
    pub(crate) fn average_light(
        &self,
        transform: Mat4,
        bounds: Aabb,
    ) -> Option<([f32; 3], [f32; 3])> {
        let average = self
            .lights
            .as_ref()?
            .average(transform, bounds, Quat::IDENTITY);
        Some((average.direction, average.colour))
    }

    /// Relight skinned `draws` if they moved or the lights changed: each is in the world at `place` of its own
    /// transform, its directions turned by `frame`. A draw that `wanted` says is not drawn this frame (another level
    /// of detail of the model is, T04-010) keeps its old light and is relit when it is wanted again.
    fn relight(
        wanted: impl Fn(&GpuSkinnedDraw) -> bool,
        lights: Option<&lighting::LevelLights>,
        generation: u64,
        pool: &mut Pool,
        draws: &mut [GpuSkinnedDraw],
        place: impl Fn(Mat4) -> Mat4,
        frame: Quat,
    ) {
        let Some(lights) = lights else {
            return;
        };
        // The parts of a model are lit alike, and are given one after another.
        let mut last: Option<(Mat4, Aabb, [f32; INSTANCE_FLOATS - 16])> = None;
        for d in draws {
            if !wanted(d) {
                continue;
            }
            let world = place(d.transform);
            if d.lit_for == Some((world, generation)) {
                continue;
            }
            let mut lit = [0f32; LIGHTING_FLOATS];
            let light = match last {
                Some((at, around, light)) if at == world && around == d.lit_box => light,
                _ => lit_floats(lights.light(world, d.lit_box, frame)),
            };
            last = Some((world, d.lit_box, light));
            lit[..INSTANCE_FLOATS - 16].copy_from_slice(&light);
            lit[FADE_SLOT - 16] = model_lod::byte_to_fade(d.faded);
            // The turn from the draw's space to the world, by rows: the inverse of `frame`.
            let to_world = Mat4::from_quat(frame.inverse()).transpose();
            for (row, axis) in lit[INSTANCE_FLOATS - 16..]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip([to_world.x_axis, to_world.y_axis, to_world.z_axis])
            {
                row.copy_from_slice(&axis.to_array());
            }
            pool.write(&d.region, 0, &lit);
            d.lit_for = Some((world, generation));
        }
    }

    /// A material bind group: `view` sampled with `sampler`, times `tint`, texels below `cutoff` discarded; unlit,
    /// lightmapped (full bright with `lightmap`) or lit by the flat light.
    #[allow(clippy::too_many_arguments)]
    fn material(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        tint: [f32; 4],
        cutoff: f32,
        unlit: bool,
        lightmap: Option<&wgpu::TextureView>,
    ) -> wgpu::BindGroup {
        self.material_with(device, view, sampler, tint, cutoff, unlit, lightmap, None)
            .0
    }

    /// [`WorldGpu::material`] with a shade material's look (RFC 0013 amendment 17), and what its modifiers rewrite every
    /// frame when it has them (amendment 22).
    #[allow(clippy::too_many_arguments)]
    fn material_with(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        tint: [f32; 4],
        cutoff: f32,
        unlit: bool,
        lightmap: Option<&wgpu::TextureView>,
        shade: Option<&GpuShadeLook<'_>>,
    ) -> (wgpu::BindGroup, Option<AnimatedMaterial>) {
        let uniform = material_uniform(tint, cutoff, unlit, lightmap.is_some(), self.srgb, shade);
        let lightmap = lightmap.unwrap_or(&self.white);
        let texture = |i: usize| shade.and_then(|s| s.views[i]);
        let layer = |i: usize| texture(i).map_or(&self.white, |t| &t.view);
        let wrap = |i: usize| texture(i).map_or(&self.samplers[3], |t| self.wrap(t));
        let animation = shade.and_then(|s| s.look.animation.clone().map(|a| (s, a)));
        let params = Uniform::new(&self.pool, device, &uniform, animation.is_some());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world material"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(lightmap),
                },
                // A lightmap belongs to one placement and never repeats.
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(layer(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(layer(1)),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(layer(2)),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(layer(3)),
                },
                // Each shade and add texture wraps as its own file says (T04-139).
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(wrap(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Sampler(wrap(1)),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::Sampler(wrap(2)),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::Sampler(wrap(3)),
                },
            ],
        });
        let animated = animation
            .zip(params.pooled())
            .map(|((s, animation), region)| AnimatedMaterial {
                region,
                uniform: AnimatedUniform::World {
                    floats: uniform,
                    shades: shade_count(&s.views),
                    add: s.look.add.is_some() && s.views[3].is_some(),
                },
                frame: s.look.frame(),
                animation,
            });
        (group, animated)
    }

    /// The GPU objects of `of`.
    fn build_look(
        &self,
        device: &wgpu::Device,
        of: kept::Look<'_>,
    ) -> Result<Arc<kept::SharedLook>, RenderError> {
        let texture = of.texture.map(|t| self.texture(t)).transpose()?;
        let lightmap = of.lightmap.map(|t| self.texture(t)).transpose()?;
        let lightmap = lightmap.map(|l| &l.view);
        let cutoff = of.alpha_cutoff.unwrap_or(0.0);
        let (view, sampler) = match texture {
            Some(t) => (&t.view, self.wrap(t)),
            None => (&self.white, &self.samplers[3]),
        };
        let shade = of.shade.map(|s| self.shade_look(s)).transpose()?;
        let material = self.material_with(
            device,
            view,
            sampler,
            of.tint,
            cutoff,
            false,
            lightmap,
            shade.as_ref().map(|(s, _)| s),
        );
        let passes = self.build_passes(device, of.passes, lightmap)?;
        Ok(Arc::new(kept::SharedLook::new(
            of,
            Plain::of(of.shade, cutoff),
            material,
            passes,
            shade.and_then(|(_, b)| b),
        )))
    }

    /// The sampler `t`'s wrapping needs.
    fn wrap(&self, t: &GpuTexture) -> &wgpu::Sampler {
        &self.samplers
            [usize::from(t.repeat_u) + 2 * usize::from(t.repeat_v) + 4 * usize::from(t.border)]
    }

    /// `shade` with its textures looked up (shades 1 to 3, then the add texture), and the index of its blended
    /// pipeline pair; an error for a stale or unknown texture or a non-finite number.
    fn shade_look<'a>(
        &'a self,
        shade: &'a ShadeLook,
    ) -> Result<(GpuShadeLook<'a>, Option<usize>), RenderError> {
        let finite = shade
            .colour
            .iter()
            .chain(&shade.base_uv)
            .all(|c| c.is_finite())
            && shade
                .shades
                .iter()
                .chain(std::iter::once(&shade.add))
                .flatten()
                .all(|l| l.colour.iter().chain(&l.uv).all(|c| c.is_finite()));
        if !finite {
            return Err(RenderError::World(format!(
                "a shade look with a non-finite number: {shade:?}"
            )));
        }
        let mut views = [None; 4];
        for (view, layer) in views
            .iter_mut()
            .zip(shade.shades.iter().chain(std::iter::once(&shade.add)))
        {
            *view = layer.map(|l| self.texture(l.texture)).transpose()?;
        }
        let blend = ParticleBlend::ALL
            .iter()
            .position(|m| *m == shade.blend)
            .filter(|i| self.blend_pipelines[*i].is_some());
        Ok((GpuShadeLook { look: shade, views }, blend))
    }

    pub(crate) fn create_skinned_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &SkinnedMeshData,
    ) -> Result<SkinnedMeshHandle, RenderError> {
        mesh.validate()
            .map_err(|e| RenderError::World(e.to_string()))?;
        if mesh.indices.is_empty() {
            return Err(RenderError::World(
                "a skinned mesh needs at least one triangle".into(),
            ));
        }
        let index = u32::try_from(self.skinned_meshes.len())
            .map_err(|_| RenderError::World("too many skinned meshes".into()))?;
        let shapes = MeshShapes::of(mesh);
        let place = self.place_mesh(
            device,
            queue,
            (&mesh.vertices, &mesh.indices),
            mesh.lightmap_uvs.as_deref(),
            // While a shape shows, vertices of the draw's own are in their place.
            shapes.is_some(),
        )?;
        crate::made::mesh();
        self.skinned_meshes.push(GpuSkinnedMesh {
            fade_distance: 0.0,
            place,
            wide_uvs: None,
            inverse_bind: mesh.inverse_bind.clone(),
            bounds: Aabb::from_points(mesh.vertices.iter().map(|v| Vec3::from(v.position)))
                .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO)),
            shapes,
        });
        Ok(SkinnedMeshHandle {
            index,
            generation: self.generation,
        })
    }

    /// [`WorldGpu::create_skinned_mesh`] with a second set of texture coordinates, one per vertex (RFC 0013
    /// amendment 29), and a third when `third` is given (amendment 35).
    pub(crate) fn create_skinned_mesh_with_second_uvs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &SkinnedMeshData,
        second_uvs: &[[f32; 2]],
        third_uvs: Option<&[[f32; 2]]>,
    ) -> Result<SkinnedMeshHandle, RenderError> {
        for (name, uvs) in [("second", Some(second_uvs)), ("third", third_uvs)] {
            let Some(uvs) = uvs else { continue };
            if uvs.len() != mesh.vertices.len() {
                return Err(RenderError::World(format!(
                    "{} {name} coordinates for {} vertices",
                    uvs.len(),
                    mesh.vertices.len()
                )));
            }
            if !uvs.iter().flatten().all(|c| c.is_finite()) {
                return Err(RenderError::World(format!(
                    "a {name} coordinate is not finite"
                )));
            }
        }
        let handle = self.create_skinned_mesh(device, queue, mesh)?;
        let mesh = &mut self.skinned_meshes[handle.index as usize];
        mesh.place.put(device, queue, Extra::Mask, second_uvs)?;
        let wide = wide_uvs(second_uvs, third_uvs, None);
        mesh.place.put(device, queue, Extra::Wide, &wide)?;
        mesh.wide_uvs = Some(WideUvs {
            third: third_uvs.is_some(),
        });
        Ok(handle)
    }

    fn skinned_mesh_index(&self, h: SkinnedMeshHandle) -> Result<u32, RenderError> {
        if h.generation != self.generation || h.index as usize >= self.skinned_meshes.len() {
            return Err(RenderError::World(format!(
                "skinned mesh {h:?} is stale or unknown (world generation {})",
                self.generation
            )));
        }
        Ok(h.index)
    }

    /// An error for a palette of the wrong length or with a non-finite matrix.
    fn check_palette(mesh: &GpuSkinnedMesh, palette: &[Mat4]) -> Result<(), RenderError> {
        if palette.len() != mesh.inverse_bind.len() {
            return Err(RenderError::World(format!(
                "a palette of {} matrices for a mesh of {} bones",
                palette.len(),
                mesh.inverse_bind.len()
            )));
        }
        if !palette.iter().all(Mat4::is_finite) {
            return Err(RenderError::World(
                "the palette has a non-finite matrix".into(),
            ));
        }
        Ok(())
    }

    /// Write the skin matrices (`palette[j]` times the mesh's inverse bind `j`) of a draw of `mesh`.
    fn write_palette(pool: &mut Pool, region: &Region, mesh: &GpuSkinnedMesh, palette: &[Mat4]) {
        let skin = palette.iter().zip(&mesh.inverse_bind).map(|(p, i)| *p * *i);
        pool.write_matrices(region, PALETTE_AT, skin);
    }

    /// Build one skinned draw's GPU objects from `d`: the shared machinery behind [`WorldGpu::set_skinned`] and
    /// [`WorldGpu::set_viewmodel`] (T04-030 reuses the world's skinned-draw path for the viewmodel pass rather
    /// than a new mesh path).
    fn build_skinned_draw(
        &self,
        device: &wgpu::Device,
        mesh: u32,
        d: &SkinnedDraw,
        look: Arc<kept::SharedLook>,
    ) -> Result<GpuSkinnedDraw, RenderError> {
        let region = {
            let mut pool = self.pool.borrow_mut();
            pool.region(
                device,
                PALETTE_AT + d.palette.len() * 64,
                PALETTE_AT + PALETTE_BYTES as usize,
            )
        };
        let palette_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skinned palette"),
            layout: &self.palette_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: region.binding(PALETTE_AT, PALETTE_BYTES),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: region.binding(0, LIGHTING_BYTES),
                },
            ],
        });
        let wide = self.skinned_meshes[mesh as usize].wide_uvs.as_ref();
        if d.shade.as_ref().is_some_and(ShadeLook::reads_second_uvs) && wide.is_none() {
            return Err(RenderError::World(
                "a skinned draw reads second coordinates its mesh does not have".into(),
            ));
        }
        if d.shade.as_ref().is_some_and(ShadeLook::reads_third_uvs)
            && !wide.is_some_and(|w| w.third)
        {
            return Err(RenderError::World(
                "a skinned draw reads third coordinates its mesh does not have".into(),
            ));
        }
        // A skinned pass has inputs left for every set.
        passes::check_second_uvs(&d.passes, false, wide.is_some(), false)?;
        let refraction = d
            .refraction
            .as_ref()
            .map(|r| self.skinned_refraction(device, r).map(Box::new))
            .transpose()?;
        Ok(GpuSkinnedDraw {
            refraction,
            shaped: None,
            mesh,
            look,
            region,
            opacity: 1.0,
            faded: 0,
            fine: false,
            palette_group,
            pending: Some(Arc::clone(&d.palette)),
            instance_stale: true,
            transform: d.transform,
            given: d.transform,
            bounds: d.bounds,
            lit_box: self.skinned_meshes[mesh as usize].bounds,
            lit_for: None,
        })
    }

    /// Replace the skinned draws; draw `i` of `draws` becomes skinned instance `i`. Nothing changes if it returns an
    /// error.
    ///
    /// The app gives the whole list again whenever one model in it comes or goes, so a draw that is already held
    /// ([`held_for`]) keeps its buffers and bind groups and only takes the new pose and place: making them all again
    /// cost more than a frame on a level with a few hundred animated placements (T09-279).
    pub(crate) fn set_skinned(
        &mut self,
        device: &wgpu::Device,
        draws: Vec<SkinnedDraw>,
    ) -> Result<(), RenderError> {
        self.replace_draws(device, 0, &draws, false)?;
        self.known_boxes = None;
        // Another level's.
        self.skinned_looks.drop_unused();
        Ok(())
    }

    /// Replace the skinned draws after the first `known` ones, which stay as they are: where they were moved to, in
    /// the pose they were given last. The picture is the one [`Self::set_skinned`] gives with the whole list once
    /// the known ones are moved and posed as they stand here; but the roster of a level's characters changes with
    /// every death, and its few hundred animated placements do not (T03-104).
    pub(crate) fn set_skinned_after(
        &mut self,
        device: &wgpu::Device,
        known: usize,
        draws: &[SkinnedDraw],
    ) -> Result<(), RenderError> {
        if known > self.skinned.len() {
            return Err(RenderError::World(format!(
                "{known} skinned draws are not known ({} are drawn)",
                self.skinned.len()
            )));
        }
        self.replace_draws(device, known, draws, false)
    }

    /// [`Self::set_skinned_after`], or the same for the draws of the view model (all of them).
    fn replace_draws(
        &mut self,
        device: &wgpu::Device,
        known: usize,
        draws: &[SkinnedDraw],
        viewmodel: bool,
    ) -> Result<(), RenderError> {
        // Everything that can fail comes before anything changes; a look made in vain harms nobody.
        let mut looks = std::mem::take(&mut self.skinned_looks);
        let planned = self.plan_draws(device, &mut looks, known, draws, viewmodel);
        self.skinned_looks = looks;
        let planned = planned?;
        let list = if viewmodel {
            &mut self.viewmodel_draws
        } else {
            &mut self.skinned
        };
        let mut old: Vec<Option<GpuSkinnedDraw>> =
            list.split_off(known).into_iter().map(Some).collect();
        let mut new = Vec::with_capacity(planned.len());
        // The box each held draw was lit for.
        let mut lit_for_box = Vec::with_capacity(planned.len());
        for (plan, d) in planned.into_iter().zip(draws) {
            match plan {
                Planned::Held(j) => {
                    let Some(mut g) = old[j].take() else {
                        unreachable!("held_for gives each held draw once");
                    };
                    // Written, as the pose given to a held draw is, when it is drawn.
                    g.pending = Some(Arc::clone(&d.palette));
                    if g.transform != d.transform {
                        g.transform = d.transform;
                        g.instance_stale = true;
                    }
                    g.given = d.transform;
                    g.bounds = d.bounds;
                    lit_for_box.push(Some(g.lit_box));
                    g.lit_box = self.skinned_meshes[g.mesh as usize].bounds;
                    new.push(g);
                }
                Planned::New(g) => {
                    #[cfg(test)]
                    {
                        self.skinned_built += 1;
                    }
                    lit_for_box.push(None);
                    new.push(*g);
                }
            }
        }
        if viewmodel {
            // The view model's pass draws what is there.
            let pool = self.pool.get_mut();
            for g in &mut new {
                Self::write_pending(device, pool, &self.skinned_meshes, g);
            }
        }
        let mut boxes = lit_boxes(new.iter().map(|g| (&g.given, g.lit_box)));
        if known > 0 {
            self.join_known_boxes(known, &mut boxes);
        }
        for g in &mut new {
            if let Some(b) = boxes.get(&matrix_key(&g.given)) {
                g.lit_box = *b;
            }
        }
        for (g, before) in new.iter_mut().zip(lit_for_box) {
            // The parts it is lit together with have changed: light it again. The light on the view model is also
            // turned with the camera, which `lit_for` does not tell.
            if viewmodel || before.is_some_and(|b| b != g.lit_box) {
                g.lit_for = None;
            }
        }
        if viewmodel {
            self.viewmodel_draws = new;
        } else {
            self.skinned.append(&mut new);
        }
        Ok(())
    }

    /// What becomes of each of `draws` when they replace the ones after the first `known`, its look taken from `looks`
    /// or added there.
    fn plan_draws(
        &self,
        device: &wgpu::Device,
        looks: &mut kept::KeptLooks,
        known: usize,
        draws: &[SkinnedDraw],
        viewmodel: bool,
    ) -> Result<Vec<Planned>, RenderError> {
        let (list, what) = if viewmodel {
            (&self.viewmodel_draws, "viewmodel draw")
        } else {
            (&self.skinned, "skinned draw")
        };
        let in_draw = |i: usize, e| RenderError::World(format!("{what} {}: {e}", known + i));
        let mut kind = |d: &SkinnedDraw| -> Result<(u32, Arc<kept::SharedLook>), RenderError> {
            finite_draw(d)?;
            let mesh = self.skinned_mesh_index(d.mesh)?;
            Self::check_palette(&self.skinned_meshes[mesh as usize], &d.palette)?;
            if let Some(look) = looks.find(d.into()) {
                return Ok((mesh, look));
            }
            let look = self.build_look(device, d.into())?;
            looks.hold(&look);
            Ok((mesh, look))
        };
        let mut kinds = Vec::with_capacity(draws.len());
        for (i, d) in draws.iter().enumerate() {
            kinds.push(kind(d).map_err(|e| in_draw(i, e))?);
        }
        let held: Vec<Kind<'_>> = (list[known..].iter())
            .map(|g| Kind {
                mesh: g.mesh,
                look: &g.look,
                refraction: g.refraction.as_ref().map(|r| &r.source),
                at: matrix_key(&g.transform),
            })
            .collect();
        let next: Vec<Kind<'_>> = (draws.iter().zip(&kinds))
            .map(|(d, (mesh, look))| Kind {
                mesh: *mesh,
                look,
                refraction: d.refraction.as_ref(),
                at: matrix_key(&d.transform),
            })
            .collect();
        let kept = held_for(&held, &next);
        let mut planned = Vec::with_capacity(draws.len());
        for (i, ((d, (mesh, look)), kept)) in draws.iter().zip(kinds).zip(kept).enumerate() {
            planned.push(match kept {
                Some(j) => Planned::Held(j),
                None => {
                    let made = self.build_skinned_draw(device, mesh, d, look);
                    Planned::New(Box::new(made.map_err(|e| in_draw(i, e))?))
                }
            });
        }
        Ok(planned)
    }

    /// Light the draws of `boxes`, which follow the first `known`, together with the known ones given with the same
    /// matrix, as one list would be ([`lit_boxes`]).
    fn join_known_boxes(&mut self, known: usize, boxes: &mut BitsMap<[u32; 16], Aabb>) {
        let first = &mut self.skinned[..known];
        let kept = match &mut self.known_boxes {
            Some(kept) if kept.known == known => kept,
            other => other.insert(KnownBoxes {
                known,
                by_place: lit_boxes(
                    first
                        .iter()
                        .map(|g| (&g.given, self.skinned_meshes[g.mesh as usize].bounds)),
                ),
                joined: true,
            }),
        };
        let mut joined = false;
        for (place, b) in boxes.iter_mut() {
            if let Some(k) = kept.by_place.get(place) {
                *b = around_both(b, k);
                joined = true;
            }
        }
        if joined || kept.joined {
            for g in first {
                let place = matrix_key(&g.given);
                let Some(b) = boxes.get(&place).or_else(|| kept.by_place.get(&place)) else {
                    continue;
                };
                if g.lit_box != *b {
                    g.lit_box = *b;
                    g.lit_for = None;
                }
            }
        }
        kept.joined = joined;
    }

    /// Replace what the viewmodel pass draws (T04-030, `ss2_render::viewmodel`): `None` draws nothing from the
    /// next frame on. Nothing changes if it returns an error (an out-of-range field of view or near plane, or
    /// a draw with a stale or unknown mesh, a wrong-length palette or a non-finite value — the same checks
    /// [`WorldGpu::set_skinned`] makes).
    pub(crate) fn set_viewmodel(
        &mut self,
        device: &wgpu::Device,
        viewmodel: Option<ViewModel>,
    ) -> Result<(), RenderError> {
        let Some(viewmodel) = viewmodel else {
            self.viewmodel_fov_near = None;
            self.viewmodel_draws.clear();
            return Ok(());
        };
        // A representative aspect ratio is enough to catch a field of view or near plane that is out of range
        // at every aspect ratio (the widening is the identity at 4:3, `ViewModel` module docs).
        if viewmodel.camera(4.0 / 3.0).is_none() {
            return Err(RenderError::World(format!(
                "viewmodel: field of view {} (at 4:3) or near plane {} is out of range",
                viewmodel.fov_x_at_4_3, viewmodel.near
            )));
        }
        self.replace_draws(device, 0, &viewmodel.draws, true)?;
        self.viewmodel_fov_near = Some((viewmodel.fov_x_at_4_3, viewmodel.near));
        Ok(())
    }

    fn skinned_draw(&self, instance: usize) -> Result<&GpuSkinnedDraw, RenderError> {
        self.skinned.get(instance).ok_or_else(|| {
            RenderError::World(format!(
                "skinned instance {instance} is unknown ({} are drawn)",
                self.skinned.len()
            ))
        })
    }

    fn skinned_draw_mut(&mut self, instance: usize) -> Result<&mut GpuSkinnedDraw, RenderError> {
        let len = self.skinned.len();
        self.skinned.get_mut(instance).ok_or_else(|| {
            RenderError::World(format!(
                "skinned instance {instance} is unknown ({len} are drawn)"
            ))
        })
    }

    /// Pose skinned instance `instance` with `palette` from the next frame on. Nothing changes if it returns an error.
    /// `palette` is checked and kept, and written to the GPU in the first frame the draw is drawn (a draw outside the
    /// view, or one of a model too far, costs nothing until it is seen), when the palette it holds then is the last one
    /// given (T09-281).
    pub(crate) fn set_bone_palette(
        &mut self,
        instance: usize,
        palette: &Arc<[Mat4]>,
    ) -> Result<(), RenderError> {
        let mesh = &self.skinned_meshes[self.skinned_draw(instance)?.mesh as usize];
        // The parts of a model are given one palette one after another: its numbers are looked through once.
        let known = |p: &Arc<[Mat4]>| Arc::ptr_eq(p, palette);
        if palette.len() != mesh.inverse_bind.len()
            || !self.looked_through.as_ref().is_some_and(known)
        {
            Self::check_palette(mesh, palette)?;
            self.looked_through = Some(Arc::clone(palette));
        }
        self.skinned_draw_mut(instance)?.pending = Some(Arc::clone(palette));
        Ok(())
    }

    /// Write the palettes given with [`Self::set_bone_palette_shared`] of the draws that are drawn in a view from
    /// `frustum` (every draw that [`WorldGpu::encode`] draws in it, and the ones the refraction pass draws).
    fn write_pending_palettes(
        &mut self,
        device: &wgpu::Device,
        frustum: &Frustum,
        view_limit: (Vec3, f32),
    ) {
        let pool = self.pool.get_mut();
        for d in &mut self.skinned {
            if d.pending.is_none() && !d.instance_stale {
                continue;
            }
            if d.refraction.is_none()
                && !(skinned_draw_drawn(frustum, view_limit, d.bounds, d.transform)
                    && d.opacity > 0.0)
            {
                continue;
            }
            Self::write_pending(device, pool, &self.skinned_meshes, d);
        }
    }

    /// Write the place and the pose of `d` that were kept back.
    fn write_pending(
        device: &wgpu::Device,
        pool: &mut Pool,
        meshes: &[GpuSkinnedMesh],
        d: &mut GpuSkinnedDraw,
    ) {
        if std::mem::take(&mut d.instance_stale) {
            pool.write_matrices(&d.region, MATRIX_AT, std::iter::once(d.transform));
        }
        if let Some(palette) = d.pending.take() {
            let mesh = &meshes[d.mesh as usize];
            Self::write_palette(pool, &d.region, mesh, &palette);
            if let Some(shapes) = &mesh.shapes {
                shapes.show(device, pool, &mut d.shaped, &palette);
            }
        }
    }

    /// How many looks were made for skinned draws.
    #[cfg(test)]
    pub(crate) fn skinned_looks_built(&self) -> u64 {
        self.skinned_looks.held
    }

    /// How many draws are drawn with vertices of their own, because a shape of their mesh shows.
    #[cfg(test)]
    pub(crate) fn shaped_draws(&self) -> usize {
        let own = |d: &&GpuSkinnedDraw| {
            let mesh = &self.skinned_meshes[d.mesh as usize];
            d.vertices(mesh).buffer() != mesh.place.vertices()
        };
        let all = self.skinned.iter().chain(&self.viewmodel_draws);
        all.filter(own).count()
    }

    /// Send what the pool holds back, before what was encoded with it is submitted.
    pub(crate) fn flush(&mut self, queue: &wgpu::Queue) {
        self.pool.get_mut().flush(queue);
    }

    /// Move skinned instance `instance` to `transform` from the next frame on.
    pub(crate) fn set_skinned_transform(
        &mut self,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        if !transform.is_finite() {
            return Err(RenderError::World(format!(
                "skinned instance {instance}: a non-finite transform"
            )));
        }
        let draw = self.skinned_draw_mut(instance)?;
        draw.transform = transform;
        // Written in the first frame the draw is drawn (`write_pending_palettes`): a draw out of the view costs
        // nothing until it is seen (T03-100).
        draw.instance_stale = true;
        Ok(())
    }

    /// The number of skinned instances drawn.
    pub(crate) fn skinned_count(&self) -> usize {
        self.skinned.len()
    }

    /// Replace the sky (`None`: no sky, the clear colour shows). Nothing changes if it returns an error.
    /// Fog the world from the next frame on (`None`: no fog); refused unless [`Fog::validate`] passes.
    pub(crate) fn set_fog(&mut self, fog: Option<Fog>) -> Result<(), RenderError> {
        if let Some(f) = &fog {
            f.validate()
                .map_err(|e| RenderError::World(e.to_string()))?;
        }
        self.fog = fog;
        Ok(())
    }

    /// What [`WorldGpu::set_sky_fog`] was last given.
    pub(crate) fn sky_fog(&self) -> bool {
        self.sky_fog
    }

    /// Draw the sky as the flat fog colour while there is fog (the original's behaviour, T01-429), or keep it clear.
    pub(crate) fn set_sky_fog(&mut self, on: bool) {
        self.sky_fog = on;
    }

    /// See [`crate::Renderer::set_draw_static`].
    pub(crate) fn set_draw_static(&mut self, on: bool) {
        self.draw_static = on;
    }

    /// Replace the particles drawn from the next [`WorldGpu::encode`] on (T04-013). Nothing changes if a texture
    /// handle is stale or unknown.
    pub(crate) fn set_particles(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
    ) -> Result<(), RenderError> {
        self.set_particle_frame(device, queue, frame, false)
    }

    /// Replace the particles of the viewmodel pass (T04-050): positions in that pass's camera space. Nothing changes
    /// if a texture handle is stale or unknown.
    pub(crate) fn set_viewmodel_particles(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
    ) -> Result<(), RenderError> {
        self.set_particle_frame(device, queue, frame, true)
    }

    fn set_particle_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
        viewmodel: bool,
    ) -> Result<(), RenderError> {
        for h in frame.batches.iter().filter_map(|b| b.texture) {
            self.texture(h)?;
        }
        let batches: Vec<_> = frame
            .batches
            .iter()
            .map(|b| match b.texture {
                Some(h) => (
                    Some(h.index),
                    &self.textures[h.index as usize].view,
                    b.blend,
                    b.tiled,
                    b.vertices.clone(),
                ),
                None => (None, &self.white, b.blend, b.tiled, b.vertices.clone()),
            })
            .collect();
        let pass = if viewmodel {
            &mut self.viewmodel_particles
        } else {
            &mut self.particles
        };
        pass.set(device, queue, &frame.vertices, &batches);
        Ok(())
    }

    /// Replace the lines the debug-line pass (T04-018b) draws from the next [`WorldGpu::encode`] on.
    pub(crate) fn set_debug_lines(&mut self, device: &wgpu::Device, lines: &[DebugLine]) {
        self.debug_lines.set_lines(device, lines);
    }

    pub(crate) fn set_sky(
        &mut self,
        device: &wgpu::Device,
        sky: Option<SkyBatch>,
    ) -> Result<(), RenderError> {
        let Some(sky) = sky else {
            self.sky = None;
            return Ok(());
        };
        if !sky.tint.iter().all(|c| c.is_finite()) {
            return Err(RenderError::World(format!("sky tint {:?}", sky.tint)));
        }
        if !sky.rotation.is_finite()
            || (sky.rotation.length_squared() - 1.0).abs() > 1e-3
            || !(sky.size.is_finite() && sky.size > 0.0)
            || !sky.viewer_height.is_finite()
            || !(sky.wall_depth.is_finite() && (0.0..=1.0).contains(&sky.wall_depth))
            || !(sky.wall_v.is_finite() && sky.wall_v > 0.0 && sky.wall_v <= 1.0)
        {
            return Err(RenderError::World(format!(
                "sky placement: rotation {:?}, size {}, viewer height {}, walls {} down to v {}",
                sky.rotation, sky.size, sky.viewer_height, sky.wall_depth, sky.wall_v
            )));
        }
        // A face without a texture is drawn in the tint alone, except the floor, which is left open while the
        // ceiling has a texture (`docs/re/environment.md`, "Faces with no texture", T01-413).
        let open_floor = sky.faces[CubeFace::NegY.index()].is_none()
            && sky.faces[CubeFace::PosY.index()].is_some();
        let mut faces = Vec::with_capacity(6);
        for (face, texture) in CubeFace::ALL.into_iter().zip(sky.faces) {
            if face == CubeFace::NegY && open_floor {
                faces.push(None);
                continue;
            }
            // Clamped, so a face's edge does not pick up the opposite edge.
            let view = match texture {
                Some(t) => &self.texture(t)?.view,
                None => &self.white,
            };
            faces.push(Some(self.material(
                device,
                view,
                &self.samplers[0],
                sky.tint,
                0.0,
                true,
                None,
            )));
        }
        self.sky_mesh = sky_cube(device, sky.wall_depth, sky.wall_v);
        self.sky = Some(GpuSky {
            faces,
            rotation: sky.rotation.normalize(),
            viewer_offset: sky.viewer_height / sky.size * SKY_HALF_SIZE,
        });
        Ok(())
    }

    /// Clear `view` (a `size`-pixel target) to `clear` and draw the world as `camera` sees it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        clear: wgpu::Color,
    ) {
        if !self.ensure_depth(device, size) {
            return;
        }
        let batches = self.batches.iter().map(|b| &b.look);
        let skinned = self.skinned.iter().map(|d| &d.look);
        let pool = self.pool.get_mut();
        for look in batches.chain(skinned) {
            look.animate(pool, self.animation_time);
        }
        // T04-076: the water's waves and bump maps, the layered grounds' tilings.
        self.water.update(queue, self.animation_time, self.srgb);
        self.layered.update(queue, self.animation_time);
        self.refraction.update(
            queue,
            camera,
            size,
            self.animation_time,
            self.srgb,
            &self.skinned,
        );
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        // The haze's far clip plane (RFC 0013 amendment 73): the projection is cut there, so every pass of the world that
        // reads the camera uniform stops at it, and so does the cull below. The sky is drawn around the eye (it is a
        // small cube) and is not cut; the weapon pass has a camera of its own.
        let clipped = camera.view_projection_clipped(aspect, self.fog.and_then(|f| f.clip));
        // Culls the static instances (T03-046) and the skinned draws below (T04-048).
        let frustum = Frustum::from_camera_clipped(camera, aspect, self.fog.and_then(|f| f.clip));
        let view_limit = (camera.position, self.view_distance);
        self.lod.begin_frame(camera, aspect, self.view_distance);
        self.update_levels(queue);
        self.write_pending_palettes(device, &frustum, view_limit);
        let mut uniform = [0f32; 32];
        uniform[..16].copy_from_slice(&clipped.to_cols_array());
        uniform[16..19].copy_from_slice(&camera.forward().to_array());
        uniform[20..23].copy_from_slice(&camera.position.to_array());
        if let Some(fog) = self.fog {
            // On a target that is not sRGB the pass works in sRGB values (textures are sampled raw), so the fog colour
            // is encoded the same way to show the same colour on both.
            let colour = if self.srgb {
                fog.colour
            } else {
                fog.colour.map(linear_to_srgb)
            };
            uniform[24..27].copy_from_slice(&colour);
            uniform[27] = fog.strength;
            uniform[28] = fog.near;
            uniform[29] = fog.far;
            uniform[30] = if self.sky_fog { 1.0 } else { 0.0 };
        }
        uniform[31] = if self.lights.is_some() { 1.0 } else { 0.0 };
        queue.write_buffer(&self.camera, 0, bytemuck::cast_slice(&uniform));
        self.last_camera = Some(*camera);
        Self::relight(
            |d| d.opacity > 0.0,
            self.lights.as_ref(),
            self.lights_generation,
            self.pool.get_mut(),
            &mut self.skinned,
            |m| m,
            Quat::IDENTITY,
        );
        self.debug_lines.update_camera(queue, clipped);
        let mut particle_fog = [0f32; 16];
        particle_fog.copy_from_slice(&uniform[16..32]);
        self.particles.update_camera(queue, clipped, &particle_fog);
        if let Some(sky) = &self.sky {
            // Centred on the camera, except that the viewer sits `viewer_offset` above the cube's centre; turned by the
            // level's rotation; never closer whatever the camera does.
            let around_camera = Mat4::from_scale_rotation_translation(
                Vec3::splat(2.0 * SKY_HALF_SIZE),
                sky.rotation,
                camera.position - Vec3::Y * sky.viewer_offset,
            );
            queue.write_buffer(
                &self.sky_instance,
                0,
                bytemuck::cast_slice(&around_camera.to_cols_array()),
            );
        }
        let lod = &self.lod;
        self.flares
            .prepare(device, queue, camera, size, |p| lod.flare_drawn(p));
        if !self.ensure_msaa_colour(device, view, size) {
            return;
        }
        let Some((depth, _)) = &self.depth else {
            return;
        };
        let stamp = crate::gpu_timer::stamp("world");
        let mut pass = Drawing::new(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world"),
            color_attachments: &[Some(Self::colour_attachment(
                &self.msaa_colour,
                view,
                wgpu::LoadOp::Clear(clear),
            ))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    // Reverse-Z: far is 0.
                    load: wgpu::LoadOp::Clear(0.0),
                    // Kept for the second part of the pass when something refracts, and for the flares' glare. The weapon pass
                    // draws into this depth when there are no flares, but it clears it first and keeps none of it, so a
                    // discard of the world's depth after the world stays allowed (T04-157).
                    store: if self.refraction.is_empty() && self.flares.is_empty() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        self.encode_opaque_static(&mut pass, &frustum, false);
        pass.set_bind_group(0, &self.camera_group, &[]);
        if self.draw_static {
            self.crumbs.encode(
                &mut pass,
                &self.meshes,
                camera.position,
                &frustum,
                crumbs::view_scale(&camera.projection, aspect) * self.view_distance,
                |group| self.lod.group_drawn(group),
            );
            // The ground after what stands on it: its pixels cost the most, and the grass alone covers much of it (T04-155).
            self.layered
                .encode(&mut pass, &self.meshes, &self.blank_uvs);
        }
        self.encode_opaque_skinned(&mut pass, &frustum, view_limit, false);
        self.encode_sky(&mut pass);
        // Where their own depth is cut out, their later configs lie on the sky (T03-046).
        self.encode_opaque_static(&mut pass, &frustum, true);
        self.encode_opaque_skinned(&mut pass, &frustum, view_limit, true);
        // Water after the opaque geometry, which shows through it (T04-066); after the refraction when something
        // refracts (a river's refraction is drawn under its surface, T04-078).
        pass.set_bind_group(0, &self.camera_group, &[]);
        if self.refraction.is_empty() && self.draw_static {
            self.water.encode(&mut pass, &self.meshes);
        }
        // T04-081: each refracting draw reads its own crop of the picture at that point in the pass.
        let mut pass = if self.refraction.is_empty() {
            pass
        } else {
            drop(pass);
            let target = view.texture();
            self.refraction
                .prepare(device, queue, camera, &self.white, target);
            let colors = [Some(Self::colour_attachment(
                &self.msaa_colour,
                view,
                wgpu::LoadOp::Load,
            ))];
            let refraction_pass = wgpu::RenderPassDescriptor {
                label: Some("world refraction"),
                color_attachments: &colors,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            };
            let geometry = refraction::Geometry {
                meshes: &self.meshes,
                skinned_meshes: &self.skinned_meshes,
                skinned: &self.skinned,
            };
            let last = self.refraction.encode(
                device,
                encoder,
                target,
                &refraction_pass,
                &self.camera_group,
                geometry,
            );
            let stamp = crate::gpu_timer::stamp("world");
            let mut pass = Drawing::new(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world after refraction"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        // The weapon pass clears this depth before it draws, so discarding it here stays allowed (T04-157).
                        store: if self.flares.is_empty() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
                ..refraction_pass
            }));
            pass.set_bind_group(0, &self.camera_group, &[]);
            self.refraction
                .encode_last(&mut pass, target, last, geometry);
            if self.draw_static {
                self.water.encode(&mut pass, &self.meshes);
            }
            pass
        };
        // Blended surfaces of the world and its models after everything opaque (RFC 0013 amendment 17).
        self.encode_blended(&mut pass, &frustum, view_limit);
        // The blended particles after the opaque geometry, depth-tested against it (T04-013).
        self.particles.encode(&mut pass);
        // After the world's own geometry (static and skinned), so depth-tested debug lines are hidden
        // behind whatever this frame drew (T04-018b).
        self.debug_lines.encode(&mut pass);
        drop(pass);
        let (target, resolve) = Self::colour_target(&self.msaa_colour, view);
        self.flares.encode(device, encoder, target, resolve, depth);
    }

    /// The opaque surfaces of the static world that have (`over`) or have not a later config that blends over what is
    /// behind them.
    fn encode_opaque_static(&self, pass: &mut Drawing<'_>, frustum: &Frustum, over: bool) {
        if let Some(instances) = &self.instances
            && self.draw_static
        {
            pass.set_bind_group(0, &self.camera_group, &[]);
            pass.set_vertex_buffer(1, instances.slice(..));
            // The pipeline that is set, so that it is not set again.
            let mut set: Option<&wgpu::RenderPipeline> = None;
            let chosen = |b: &&GpuBatch| {
                b.look.blend.is_none() && passes::over_what_is_behind(&b.look.passes) == over
            };
            for b in self.batches.iter().filter(chosen) {
                let mesh = &self.meshes[b.mesh as usize];
                self.bind_mesh(pass, mesh);
                for run in self.drawn_runs(b, frustum) {
                    if !b.look.replaced {
                        let pipeline = self.pipeline_of(b, &run);
                        if set != Some(pipeline) {
                            pass.set_pipeline(pipeline);
                            set = Some(pipeline);
                        }
                        // Every run's own: the later configs of the run before left theirs bound.
                        pass.set_bind_group(1, &b.look.material, &[]);
                        pass.draw_indexed(mesh.place.range(), run.clone());
                    }
                    if !b.look.passes.is_empty() {
                        self.draw_batch_passes(pass, b, run, None);
                        set = None;
                    }
                }
            }
        }
    }

    /// The pipeline the instances `run` of the opaque batch `b` are drawn with: the one made for its material when it is a
    /// plain one and none of them is fading out, else the one for any.
    fn pipeline_of(&self, b: &GpuBatch, run: &Range<u32>) -> &wgpu::RenderPipeline {
        b.look
            .plain
            .filter(|_| b.is_whole(run))
            .and_then(|p| self.pipelines.plain(p, b.side, false))
            .unwrap_or(&self.pipeline)
    }

    /// [`WorldGpu::pipeline_of`] for a skinned draw.
    fn skinned_pipeline_of(&self, d: &GpuSkinnedDraw) -> &wgpu::RenderPipeline {
        d.look
            .plain
            .filter(|_| d.faded == 0)
            .and_then(|p| self.pipelines.plain(p, Side::of(&d.transform), true))
            .unwrap_or(&self.skinned_pipeline)
    }

    /// [`WorldGpu::encode_opaque_static`] for the skinned draws. What is drawn over what is behind it keeps its order; the rest
    /// goes nearest first, the cut-out ones after the solid ones, so that the depth the near ones wrote spares the far
    /// ones their pixels (T04-156).
    fn encode_opaque_skinned(
        &self,
        pass: &mut Drawing<'_>,
        frustum: &Frustum,
        view_limit: (Vec3, f32),
        over: bool,
    ) {
        if !self.skinned.is_empty() {
            pass.set_bind_group(0, &self.camera_group, &[]);
            let mut set: Option<&wgpu::RenderPipeline> = None;
            let opaque = |d: &&GpuSkinnedDraw| {
                d.look.blend.is_none()
                    && d.refraction.is_none()
                    && passes::over_what_is_behind(&d.look.passes) == over
            };
            let mut order = self.skinned_order.borrow_mut();
            order.clear();
            for (i, d) in (0u32..).zip(&self.skinned) {
                if opaque(&d)
                    && skinned_draw_drawn(frustum, view_limit, d.bounds, d.transform)
                    && d.opacity > 0.0
                {
                    let cut_out = !over && d.look.plain.is_some_and(|p| p.is_cut_out());
                    let far = if over {
                        0.0
                    } else {
                        (d.transform.w_axis.truncate() - view_limit.0).length_squared()
                    };
                    order.push((cut_out, far, i));
                }
            }
            if !over {
                // Stable: draws as far as each other keep the order they were given in.
                order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            }
            for &(_, _, i) in order.iter() {
                let d = &self.skinned[i as usize];
                let mesh = &self.skinned_meshes[d.mesh as usize];
                self.bind_skinned(pass, d);
                if !d.look.replaced {
                    let pipeline = self.skinned_pipeline_of(d);
                    if set != Some(pipeline) {
                        pass.set_pipeline(pipeline);
                        set = Some(pipeline);
                    }
                    pass.draw_indexed(mesh.place.range(), d.instance());
                }
                if !d.look.passes.is_empty() {
                    self.draw_skinned_passes(pass, d, None);
                    set = None;
                }
            }
        }
    }

    /// The sky, where nothing has written depth: its vertices lie at the far plane, so what the world covers is never
    /// shaded twice. Draw it after what is opaque in every config and before what blends over it: a cut-out surface's
    /// blended later config also colours the texels the first one cut out, which have no depth (the tips of icicles).
    fn encode_sky(&self, pass: &mut Drawing<'_>) {
        let Some(sky) = &self.sky else {
            return;
        };
        pass.set_pipeline(&self.sky_pipeline);
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.set_vertex_buffer(1, self.sky_instance.slice(..));
        self.bind_mesh(pass, &self.sky_mesh);
        for (i, material) in (0u32..).zip(&sky.faces) {
            let Some(material) = material else {
                continue;
            };
            pass.set_bind_group(1, material, &[]);
            pass.draw_indexed(i * 6..i * 6 + 6, 0..1);
        }
    }

    /// A depth target of `size` with the world's sample count, or `None` when the card has no room for it (T04-157): it
    /// is logged once, and not asked for again at this size and count.
    fn depth_target(
        &mut self,
        device: &wgpu::Device,
        label: &'static str,
        size: (u32, u32),
        usage: wgpu::TextureUsages,
    ) -> Option<wgpu::TextureView> {
        if self.no_room.contains(&(label, size, self.samples)) {
            return None;
        }
        let made = crate::guarded::texture(
            device,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: self.samples,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage,
                view_formats: &[],
            },
        );
        if made.is_none() {
            self.no_room.push((label, size, self.samples));
        }
        made.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()))
    }

    /// Which of the targets the world is drawn into the renderer holds now: its depth, its multisampled colour and the weapon's own
    /// depth. The tests ask this instead of the allocator's report, which some backends (Metal) leave empty (T04-157).
    #[cfg(test)]
    pub(crate) fn held_targets(&self) -> (bool, bool, bool) {
        (
            self.depth.is_some(),
            self.msaa_colour.is_some(),
            self.viewmodel_depth.is_some(),
        )
    }

    /// The world's depth for `size`, made or remade; `false` when the card has no room for it.
    fn ensure_depth(&mut self, device: &wgpu::Device, size: (u32, u32)) -> bool {
        if self.depth.as_ref().is_none_or(|(_, s)| *s != size) {
            self.depth = self
                .depth_target(
                    device,
                    "world depth",
                    size,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                )
                .map(|view| (view, size));
        }
        self.depth.is_some()
    }

    /// Whether the targets the world is drawn into (its depth and, with multisampling, its colour) are there for a `view`
    /// of `size`, made now if they are not. `false`: the card has no room (T04-157), and the owner makes the world cost less.
    pub(crate) fn targets_fit(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) -> bool {
        self.ensure_depth(device, size) && self.ensure_msaa_colour(device, view, size)
    }

    /// Make (or remake) the multisampled colour target for a `view` of `size`; nothing without multisampling. `false`
    /// when the card has no room for it (T04-157).
    fn ensure_msaa_colour(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) -> bool {
        if self.samples <= 1 {
            return true;
        }
        let format = view.texture().format();
        if self
            .msaa_colour
            .as_ref()
            .is_some_and(|m| m.size == size && m.format == format)
        {
            return true;
        }
        let label = "world multisampled colour";
        self.msaa_colour = None;
        if self.no_room.contains(&(label, size, self.samples)) {
            return false;
        }
        let Some(texture) = crate::guarded::texture(
            device,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: self.samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            },
        ) else {
            self.no_room.push((label, size, self.samples));
            return false;
        };
        self.msaa_colour = Some(MsaaColor {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
            format,
        });
        true
    }

    /// What a pass draws into and what it resolves into: `view` itself without multisampling, else the multisampled
    /// colour (made by the world pass) resolved into `view`.
    fn colour_target<'a>(
        msaa: &'a Option<MsaaColor>,
        view: &'a wgpu::TextureView,
    ) -> (&'a wgpu::TextureView, Option<&'a wgpu::TextureView>) {
        match msaa {
            Some(m) => (&m.view, Some(view)),
            None => (view, None),
        }
    }

    /// A colour attachment of the world's passes over `view`, loading with `load`. With multisampling the samples are
    /// kept for the next pass and resolved into `view` at the end of every pass, so `view` always shows the frame so
    /// far (the refraction copies from it, the bloom reads it).
    fn colour_attachment<'a>(
        msaa: &'a Option<MsaaColor>,
        view: &'a wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) -> wgpu::RenderPassColorAttachment<'a> {
        let (target, resolve) = Self::colour_target(msaa, view);
        wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: resolve,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        }
    }

    /// The screen glare of the flares last encoded (T04-089), over the frame the world, the view model and the bloom
    /// have finished.
    pub(crate) fn encode_glare(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
    ) {
        if let Some((depth, _)) = &self.depth {
            self.flares.encode_glare(device, encoder, view, depth);
        }
    }

    /// Replace the level's flares (T04-089). Nothing changes if a texture handle is stale or unknown.
    pub(crate) fn set_flares(
        &mut self,
        device: &wgpu::Device,
        flares: &[Flare<TextureHandle>],
    ) -> Result<(), RenderError> {
        for part in flares.iter().flat_map(|f| &f.parts) {
            self.texture(part.texture)?;
        }
        let flares = flares.iter().map(|f| f.map(|h| h.index)).collect();
        let textures = &self.textures;
        self.flares
            .set(device, flares, |i| &textures[i as usize].view);
        Ok(())
    }

    /// Draw the viewmodel pass (T04-030, `ss2_render::viewmodel`) into `view`, which already holds whatever the
    /// world pass drew (the bloom runs after it, RFC 0013 amendment 20): its own camera, its own depth attachment (cleared fresh here, never the
    /// world's `depth`), landing on top of everything so far. Does nothing with no viewmodel set, or an empty
    /// one.
    pub(crate) fn encode_viewmodel(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        let Some((fov_x_at_4_3, near)) = self.viewmodel_fov_near else {
            return;
        };
        if self.viewmodel_draws.is_empty() {
            return;
        }
        for d in &self.viewmodel_draws {
            d.look.animate(self.pool.get_mut(), self.animation_time);
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        // Built fresh every frame: the widening (`ViewModel` module docs) depends on this frame's aspect
        // ratio, so the camera is not a fixed vertical field of view reused across resizes.
        let Some(camera) = ViewModel::camera_for(fov_x_at_4_3, near, aspect) else {
            return;
        };
        // The weapon clears its depth and keeps none of it, so it draws into the world's depth when nothing reads that after the
        // pass (the flares' glare does): the same picture without a second depth target (T04-157, 32 MiB at 1920 x 1080 with four
        // samples). Without room for a depth of its own the weapon is not drawn; the world is.
        let shared = !self.keep_levels
            && self.flares.is_empty()
            && self.depth.as_ref().is_some_and(|(_, s)| *s == size);
        if shared {
            self.viewmodel_depth = None;
        } else if self
            .viewmodel_depth
            .as_ref()
            .is_none_or(|(_, s)| *s != size)
        {
            self.viewmodel_depth = self
                .depth_target(
                    device,
                    "viewmodel depth",
                    size,
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                )
                .map(|view| (view, size));
            if self.viewmodel_depth.is_none() {
                return;
            }
        }
        let mut uniform = [0f32; 32];
        uniform[..16].copy_from_slice(&camera.view_projection(aspect).to_cols_array());
        uniform[16..19].copy_from_slice(&camera.forward().to_array());
        uniform[20..23].copy_from_slice(&camera.position.to_array());
        // Fields 24..31 (fog) are left zero: the weapon is never fogged.
        uniform[31] = if self.lights.is_some() { 1.0 } else { 0.0 };
        // The weapon is lit where it is in the world: its draws are placed relative to the world camera, and its
        // normals are in that camera's space.
        let world_camera = self.last_camera.map_or(Mat4::IDENTITY, |c| {
            Mat4::from_rotation_translation(c.rotation, c.position)
        });
        let frame = self
            .last_camera
            .map_or(Quat::IDENTITY, |c| c.rotation.inverse());
        Self::relight(
            |_| true,
            self.lights.as_ref(),
            self.lights_generation,
            self.pool.get_mut(),
            &mut self.viewmodel_draws,
            |m| world_camera * m,
            frame,
        );
        queue.write_buffer(
            &self.viewmodel_camera_buffer,
            0,
            bytemuck::cast_slice(&uniform),
        );
        // The pass's particles see through the same camera (its view matrix is the identity).
        self.viewmodel_particles
            .update_camera(queue, camera.view_projection(aspect), &[0.0; 16]);
        if !self.ensure_msaa_colour(device, view, size) {
            return;
        }
        let Some((depth, _)) = (if shared {
            &self.depth
        } else {
            &self.viewmodel_depth
        }) else {
            return;
        };
        let stamp = crate::gpu_timer::stamp("view model");
        let mut pass = Drawing::new(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewmodel"),
            color_attachments: &[Some(Self::colour_attachment(
                &self.msaa_colour,
                view,
                wgpu::LoadOp::Load,
            ))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    // Reverse-Z, like the world pass: far is 0.
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        pass.set_bind_group(0, &self.viewmodel_camera_group, &[]);
        // The opaque surfaces first, then the order-free blended ones over them (RFC 0013 amendment 17), then the
        // alpha-blended ones back to front (amendment 29).
        let draws = &self.viewmodel_draws;
        let opaque = draws.iter().filter(|d| d.look.blend.is_none());
        let blended = draws
            .iter()
            .filter(|d| d.look.blend.is_some() && !order_dependent(d.look.blend));
        let sorted = blend_order(
            &draws
                .iter()
                .filter(|d| order_dependent(d.look.blend))
                .map(|d| {
                    let (distance, fade) = self.skinned_blend_key(d, camera.position);
                    (distance, fade, d)
                })
                .collect::<Vec<_>>(),
        );
        for d in opaque {
            pass.set_pipeline(self.skinned_pipeline_of(d));
            self.draw_skinned(&mut pass, d);
            self.draw_skinned_passes(&mut pass, d, None);
        }
        for d in blended.chain(sorted) {
            self.draw_blended_skinned(&mut pass, d);
        }
        // After the weapon, depth-tested against it without writing depth (T04-050).
        self.viewmodel_particles.encode(&mut pass);
    }
}

impl WorldGpu {
    /// One skinned draw with the pipeline and camera already set; only bound when its first pass replaces it (RFC 0013
    /// amendment 27).
    fn draw_skinned(&self, pass: &mut Drawing<'_>, d: &GpuSkinnedDraw) {
        self.bind_skinned(pass, d);
        if !d.look.replaced {
            let mesh = &self.skinned_meshes[d.mesh as usize];
            pass.draw_indexed(mesh.place.range(), d.instance());
        }
    }

    /// Bind what a mesh's instances are drawn from, but for the instances.
    fn bind_mesh(&self, pass: &mut Drawing<'_>, mesh: &GpuMesh) {
        pass.set_vertex_buffer(0, mesh.place.vertices().slice(..));
        pass.set_vertex_buffer(2, self.extra_of(&mesh.place, Extra::Lightmap));
        pass.set_vertex_buffer(3, self.extra_of(&mesh.place, Extra::Wide));
        pass.set_index_buffer(mesh.place.indices().slice(..));
    }

    /// Bind what a skinned draw is drawn from.
    fn bind_skinned(&self, pass: &mut Drawing<'_>, d: &GpuSkinnedDraw) {
        let mesh = &self.skinned_meshes[d.mesh as usize];
        pass.set_bind_group(1, &d.look.material, &[]);
        pass.set_bind_group(2, &d.palette_group, &[]);
        pass.set_vertex_buffer(0, d.vertices(mesh));
        pass.set_vertex_buffer(1, d.matrices());
        pass.set_vertex_buffer(2, self.extra_of(&mesh.place, Extra::Lightmap));
        pass.set_vertex_buffer(3, self.extra_of(&mesh.place, Extra::Wide));
        pass.set_index_buffer(mesh.place.indices().slice(..));
    }

    /// A blended skinned draw's squared distance from `eye` and its fade distance in the world
    /// ([`crate::blend_order`]).
    fn skinned_blend_key(&self, d: &GpuSkinnedDraw, eye: Vec3) -> (f32, f32) {
        let placed = PlacedBox::new(d.transform, d.lit_box);
        let fade = self.skinned_meshes[d.mesh as usize].fade_distance;
        (placed.distance_sq(eye), fade * placed.stretch())
    }

    /// Set [`GpuMesh::fade_distance`]; a value that is not a positive number counts as 0.
    pub(crate) fn set_mesh_fade_distance(
        &mut self,
        mesh: MeshHandle,
        distance: f32,
    ) -> Result<(), RenderError> {
        let index = self.mesh_index(mesh)?;
        self.meshes[index as usize].fade_distance = distance.max(0.0);
        Ok(())
    }

    /// [`WorldGpu::set_mesh_fade_distance`] for a skinned mesh.
    pub(crate) fn set_skinned_mesh_fade_distance(
        &mut self,
        mesh: SkinnedMeshHandle,
        distance: f32,
    ) -> Result<(), RenderError> {
        let index = self.skinned_mesh_index(mesh)?;
        self.skinned_meshes[index as usize].fade_distance = distance.max(0.0);
        Ok(())
    }

    /// The blended static batches and skinned draws, each with its blend mode's pipeline: first those of the order-free
    /// modes in the order they were given (static, then skinned), then those blended with alpha or premultiplied alpha
    /// each static instance and skinned draw by the distance from `eye` to its placement's box: nearest first below
    /// its model's fade distance, else back to front after those (RFC 0013 amendment 29 and T04-085; the original
    /// sorts its objects so, [`crate::blend_order`]).
    fn encode_blended(&self, pass: &mut Drawing<'_>, frustum: &Frustum, view_limit: (Vec3, f32)) {
        let eye = view_limit.0;
        pass.set_bind_group(0, &self.camera_group, &[]);
        let visible = |d: &GpuSkinnedDraw| {
            d.refraction.is_none()
                && skinned_draw_drawn(frustum, view_limit, d.bounds, d.transform)
                && d.opacity > 0.0
        };
        if let Some(instances) = &self.instances
            && self.draw_static
        {
            for b in self
                .batches
                .iter()
                .filter(|b| !order_dependent(b.look.blend))
            {
                for run in self.drawn_runs(b, frustum) {
                    self.draw_blended_batch(pass, instances, b, run);
                }
            }
        }
        for d in (self.skinned.iter()).filter(|d| !order_dependent(d.look.blend)) {
            if visible(d) {
                self.draw_blended_skinned(pass, d);
            }
        }
        let mut sorted: Vec<(f32, f32, Sorted)> = Vec::new();
        if self.instances.is_some() && self.draw_static {
            for (batch, b) in self.batches.iter().enumerate() {
                for (instance, placed) in (b.instances.start..).zip(&b.boxes) {
                    if !b.seen(instance, frustum) {
                        continue;
                    }
                    if b.lod
                        .as_ref()
                        .is_some_and(|l| !self.lod.shows(l, b.instances.start, instance))
                    {
                        continue;
                    }
                    let fade = self.meshes[b.mesh as usize].fade_distance * placed.stretch();
                    let item = Sorted::Static { batch, instance };
                    sorted.push((placed.distance_sq(eye), fade, item));
                }
            }
        }
        for (i, d) in self.skinned.iter().enumerate() {
            if order_dependent(d.look.blend) && visible(d) {
                let (distance, fade) = self.skinned_blend_key(d, eye);
                sorted.push((distance, fade, Sorted::Skinned(i)));
            }
        }
        for item in blend_order(&sorted) {
            match item {
                Sorted::Static { batch, instance } => {
                    if let Some(instances) = &self.instances {
                        let b = &self.batches[batch];
                        self.draw_blended_batch(pass, instances, b, instance..instance + 1);
                    }
                }
                Sorted::Skinned(i) => self.draw_blended_skinned(pass, &self.skinned[i]),
            }
        }
    }

    /// The `instances` of a blended static batch and its later configs, with its blend mode's pipeline; nothing for an
    /// unblended one.
    fn draw_blended_batch(
        &self,
        pass: &mut Drawing<'_>,
        instance_buffer: &wgpu::Buffer,
        b: &GpuBatch,
        instances: Range<u32>,
    ) {
        let Some((pipeline, _)) = b.look.blend.and_then(|i| self.blend_pipelines[i].as_ref())
        else {
            return;
        };
        let mesh = &self.meshes[b.mesh as usize];
        pass.set_vertex_buffer(1, instance_buffer.slice(..));
        pass.set_bind_group(1, &b.look.material, &[]);
        self.bind_mesh(pass, mesh);
        if !b.look.replaced {
            let sides = self.surface_sides(b.look.blend, b.look.shade(), b.side, false);
            pipelines::draw_sides(pass, pipeline, sides, |pass| {
                pass.draw_indexed(mesh.place.range(), instances.clone());
            });
        }
        self.draw_batch_passes(pass, b, instances, b.side);
    }

    /// What the two sides of a draw's own surface are drawn with, the far one first; `None` when it has one side, or its
    /// blend mode (`blend`, an index into [`ParticleBlend::ALL`]) needs no order.
    fn surface_sides(
        &self,
        blend: Option<usize>,
        shade: Option<&ShadeLook>,
        side: Option<Side>,
        skinned: bool,
    ) -> Option<[&wgpu::RenderPipeline; 2]> {
        let alpha = blend.is_some_and(|i| ParticleBlend::ALL[i] == ParticleBlend::Alpha);
        let two_sided = !shade.is_some_and(|s| s.one_sided);
        (alpha && two_sided)
            .then(|| self.pipelines.one_side.far_side_first(side, skinned))
            .flatten()
    }

    /// A blended skinned draw and its later configs, with its blend mode's pipeline; nothing for an unblended one.
    fn draw_blended_skinned(&self, pass: &mut Drawing<'_>, d: &GpuSkinnedDraw) {
        let Some((_, pipeline)) = (d.look.blend).and_then(|i| self.blend_pipelines[i].as_ref())
        else {
            return;
        };
        self.bind_skinned(pass, d);
        let side = Side::of(&d.transform);
        if !d.look.replaced {
            let sides = self.surface_sides(d.look.blend, d.look.shade(), side, true);
            let mesh = &self.skinned_meshes[d.mesh as usize];
            pipelines::draw_sides(pass, pipeline, sides, |pass| {
                pass.draw_indexed(mesh.place.range(), d.instance());
            });
        }
        self.draw_skinned_passes(pass, d, side);
    }

    /// A static batch's later configs (RFC 0013 amendment 26), with its mesh and instances already bound; leaves the
    /// last pass's pipeline set. `side`: the front of a blended batch's placements, whose far side is drawn first; a
    /// batch that wrote its depth gives `None`, for its near side hides the far one.
    fn draw_batch_passes(
        &self,
        pass: &mut Drawing<'_>,
        b: &GpuBatch,
        instances: Range<u32>,
        side: Option<Side>,
    ) {
        let mesh = &self.meshes[b.mesh as usize];
        let mut second = None;
        for p in &b.look.passes {
            let Some((pipeline, _)) = self.passes.built(p) else {
                continue;
            };
            if second != Some(p.second_uvs) {
                second = Some(p.second_uvs);
                let which = if p.second_uvs {
                    Extra::Wide
                } else {
                    Extra::Tangents
                };
                pass.set_vertex_buffer(passes::TANGENT_SLOT, self.extra_of(&mesh.place, which));
            }
            pass.set_bind_group(1, &p.material, &[]);
            let sides = self.passes.far_side_first(p, side, false);
            pipelines::draw_sides(pass, pipeline, sides, |pass| {
                pass.draw_indexed(mesh.place.range(), instances.clone());
            });
        }
    }

    /// A skinned draw's later configs (RFC 0013 amendment 26), with the draw already bound; leaves the last pass's
    /// pipeline set. `side` as for [`WorldGpu::draw_batch_passes`].
    fn draw_skinned_passes(&self, pass: &mut Drawing<'_>, d: &GpuSkinnedDraw, side: Option<Side>) {
        let mesh = &self.skinned_meshes[d.mesh as usize];
        for p in &d.look.passes {
            let Some((_, pipeline)) = self.passes.built(p) else {
                continue;
            };
            pass.set_bind_group(1, &p.material, &[]);
            let sides = self.passes.far_side_first(p, side, true);
            pipelines::draw_sides(pass, pipeline, sides, |pass| {
                pass.draw_indexed(mesh.place.range(), d.instance());
            });
        }
    }
}

/// Whether a skinned draw whose own-space box is `bounds` and whose model-to-world matrix is `transform` should be
/// drawn against `frustum` (T04-048): `false` only when [`Frustum::test_aabb`] of the box in world space says
/// [`Visibility::Outside`], so a box the frustum test cannot rule out is still drawn (the frustum's own contract:
/// never `Outside` for something a pixel could show).
fn skinned_draw_visible(frustum: &Frustum, bounds: Aabb, transform: Mat4) -> bool {
    frustum.test_aabb(bounds.transformed(transform)) != Visibility::Outside
}

/// How far, in metres, a skinned draw (a monster, a pickup, a prop with a skeleton) is drawn at the default view distance. The original has no
/// such global number (it gives each model its own cull distance, "none" for most), so this is a stand-in that is only used when the player lowers
/// the view-distance option: at 1.0 or more nothing is culled by distance, which is today's picture.
const SKINNED_DRAW_DISTANCE: f32 = 200.0;

/// Whether something whose world-space box is `bounds` is drawn at the option `view_distance` from `eye`: always at 1.0 or more, else only when
/// the nearest point of the box is within [`SKINNED_DRAW_DISTANCE`] times the option, a limit that grows with the size of the box until a
/// big thing (a boss, a machine: [`shortening_share`] of its diagonal is 0) is never cut by the option (T04-183).
fn within_view_distance(eye: Vec3, bounds: Aabb, view_distance: f32) -> bool {
    if view_distance.is_nan() || view_distance >= 1.0 {
        return true;
    }
    // A big one (a boss, a machine) is not cut by a lowered option: the default culls nothing, and the lowered option
    // takes only its `share` of that (T04-183). The limit runs from `200 m * option` for a small thing up to no limit
    // for a big one, with the size in between.
    let share = shortening_share((bounds.max - bounds.min).length());
    if share <= 0.0 {
        return true;
    }
    let limit = SKINNED_DRAW_DISTANCE * view_distance.max(0.0) / share;
    eye.clamp(bounds.min, bounds.max).distance_squared(eye) <= limit * limit
}

/// [`skinned_draw_visible`] and the view-distance rule (`view_limit` is the eye and the option).
fn skinned_draw_drawn(
    frustum: &Frustum,
    view_limit: (Vec3, f32),
    bounds: Aabb,
    transform: Mat4,
) -> bool {
    within_view_distance(view_limit.0, bounds.transformed(transform), view_limit.1)
        && skinned_draw_visible(frustum, bounds, transform)
}

/// An error unless every number of `d` but its palette can be drawn with.
fn finite_draw(d: &SkinnedDraw) -> Result<(), RenderError> {
    if d.tint.iter().all(|c| c.is_finite())
        && d.alpha_cutoff.unwrap_or(0.0).is_finite()
        && d.transform.is_finite()
        && d.bounds.min.is_finite()
        && d.bounds.max.is_finite()
    {
        Ok(())
    } else {
        Err(RenderError::World(
            "a non-finite tint, cutoff, transform or bounds".into(),
        ))
    }
}

/// What becomes of one draw of a new list ([`WorldGpu::replace_draws`]).
enum Planned {
    /// The held draw at this index, with the pose, place and box of the new one.
    Held(usize),
    New(Box<GpuSkinnedDraw>),
}

/// What a skinned draw's GPU objects depend on, and where it stands.
struct Kind<'a> {
    mesh: u32,
    look: &'a Arc<kept::SharedLook>,
    refraction: Option<&'a refraction::RefractionLook>,
    at: [u32; 16],
}

impl Kind<'_> {
    /// Draws whose keys differ do not share objects. Looks are held once ([`kept::KeptLooks`]), so their address will do.
    fn key(&self) -> (u32, usize) {
        (self.mesh, Arc::as_ptr(self.look) as usize)
    }
}

/// The numbers of what is held, by a key, each key's in order.
struct ByKey<K> {
    first: BitsMap<K, usize>,
    /// The next one with the same key, by number.
    next: Vec<Option<usize>>,
}

impl<K: Eq + std::hash::Hash> ByKey<K> {
    fn new(keys: impl DoubleEndedIterator<Item = K> + ExactSizeIterator) -> Self {
        let mut first = BitsMap::with_capacity_and_hasher(keys.len(), Default::default());
        let mut next = vec![None; keys.len()];
        for (j, key) in keys.enumerate().rev() {
            next[j] = first.insert(key, j);
        }
        Self { first, next }
    }

    /// The first one of `key` that is not `taken` and `fits`, taken now.
    fn take(&mut self, key: &K, taken: &mut [bool], fits: impl Fn(usize) -> bool) -> Option<usize> {
        let first = self.first.get_mut(key)?;
        // Those at the start need not be looked at again.
        while taken[*first] {
            *first = self.next[*first]?;
        }
        let mut at = Some(*first);
        while let Some(j) = at {
            if !taken[j] && fits(j) {
                taken[j] = true;
                return Some(j);
            }
            at = self.next[j];
        }
        None
    }
}

/// For each of `next`, the index of the draw of `held` whose objects it takes; each is given once. A draw of the same
/// kind in the same place is preferred, so that it need not be lit again.
fn held_for(held: &[Kind<'_>], next: &[Kind<'_>]) -> Vec<Option<usize>> {
    let mut here = ByKey::new(held.iter().map(|h| (h.key(), h.at)));
    let mut anywhere = ByKey::new(held.iter().map(Kind::key));
    let mut taken = vec![false; held.len()];
    let fits = |n: &Kind<'_>, j: usize| held[j].refraction == n.refraction;
    let mut kept: Vec<Option<usize>> = next
        .iter()
        .map(|n| here.take(&(n.key(), n.at), &mut taken, |j| fits(n, j)))
        .collect();
    for (n, kept) in next.iter().zip(&mut kept) {
        if kept.is_none() {
            *kept = anywhere.take(&n.key(), &mut taken, |j| fits(n, j));
        }
    }
    kept
}

/// The boxes skinned draws are to be lit for, by the matrix they were given with: around the own box of every one
/// (`draws`: its matrix, and that box) given with the same, the parts of one model, which the original lights
/// together for the model's whole box (RFC 0013 amendment 19).
fn lit_boxes<'a>(draws: impl Iterator<Item = (&'a Mat4, Aabb)>) -> BitsMap<[u32; 16], Aabb> {
    let mut boxes: BitsMap<[u32; 16], Aabb> = BitsMap::default();
    for (given, own) in draws {
        boxes
            .entry(matrix_key(given))
            .and_modify(|a| *a = around_both(a, &own))
            .or_insert(own);
    }
    boxes
}

fn around_both(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb::new(a.min.min(b.min), a.max.max(b.max))
}

/// A static instance's lighting after its matrix: the coefficients, then the average light's direction and colour
/// (each padded to a `vec4`).
fn lit_floats(
    (sh, average): (lighting::Sh, lighting::AverageLight),
) -> [f32; INSTANCE_FLOATS - 16] {
    let mut out = [0f32; INSTANCE_FLOATS - 16];
    out[..lighting::SH_FLOATS].copy_from_slice(&sh);
    out[lighting::SH_FLOATS..lighting::SH_FLOATS + 3].copy_from_slice(&average.direction);
    out[lighting::SH_FLOATS + 4..lighting::SH_FLOATS + 7].copy_from_slice(&average.colour);
    out
}

/// What `count` instances take in the instance buffer.
fn instance_bytes(count: usize) -> u64 {
    (count * INSTANCE_FLOATS * 4) as u64
}

/// A placement as a map key (its exact bits).
fn matrix_key(m: &Mat4) -> [u32; 16] {
    m.to_cols_array().map(f32::to_bits)
}

/// A box as a map key (its exact bits).
fn aabb_key(b: Aabb) -> [u32; 6] {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f32::to_bits)
}

/// A unit cube (from -0.5 to 0.5) seen from inside: one quad per [`CubeFace`] in [`CubeFace::ALL`] order, its UVs
/// following the face's orientation convention (texel (0, 0) top-left, u along `right`, v along `down`). The four ring
/// walls reach down to `wall_depth` times half the edge below the centre, showing their images down to `wall_v`; the
/// floor stands at their foot (T04-074).
fn sky_cube(device: &wgpu::Device, wall_depth: f32, wall_v: f32) -> GpuMesh {
    let mut vertices = Vec::with_capacity(24);
    let mut indices: Vec<u32> = Vec::with_capacity(36);
    for face in CubeFace::ALL {
        let b = face.basis();
        let base = u32::try_from(vertices.len()).unwrap_or(0);
        for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let mut p = b.forward * 0.5 + b.right * (u - 0.5) + b.down * (v - 0.5);
            let mut uv = [u, v];
            if b.down.y.abs() > 0.5 {
                // A ring wall: from the top down to the foot, the image cut where the wall ends.
                p.y = 0.5 - v * (0.5 + 0.5 * wall_depth);
                uv[1] = v * wall_v;
            } else if face == CubeFace::NegY {
                p.y = -0.5 * wall_depth;
            }
            vertices.push(MeshVertex {
                position: p.to_array(),
                normal: (-b.forward).to_array(),
                uv,
            });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    GpuMesh {
        fade_distance: 0.0,
        bounds: Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5)),
        place: Shelved::alone(
            device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sky cube vertices"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            vertices.len(),
            device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sky cube indices"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            36,
        ),
        masked: false,
        wide_uvs: None,
    }
}

/// How many vertices [`WorldGpu::blank_uvs`] holds to begin with (the sky cube's 24 and the smaller meshes).
const BLANK_UV_VERTICES: usize = 4096;

/// The bytes of one vertex's second and third coordinates ([`Extra::Wide`]).
const WIDE_UV_STRIDE: u64 = 16;

/// The second and third coordinates of a mesh as the world pipelines read them: four floats per vertex. In the place of
/// a third set not given are the `lightmap`'s coordinates, for a lightmapped pass that reads the second ones (RFC 0013
/// amendment 62), else zeros.
fn wide_uvs(
    second: &[[f32; 2]],
    third: Option<&[[f32; 2]]>,
    lightmap: Option<&[[f32; 2]]>,
) -> Vec<[f32; 4]> {
    second
        .iter()
        .zip(
            third
                .or(lightmap)
                .unwrap_or(&[])
                .iter()
                .chain(std::iter::repeat(&[0.0; 2])),
        )
        .map(|(a, b)| [a[0], a[1], b[0], b[1]])
        .collect()
}

/// A zeroed buffer of `vertices` entries of second and third coordinates.
fn blank_uv_buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
    device.noted_buffer(&wgpu::BufferDescriptor {
        label: Some("world blank second UVs"),
        size: vertices as u64 * WIDE_UV_STRIDE,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: false,
    })
}

/// One linear channel in 0..=1 as sRGB.
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod skinned_culling_tests {
    use ss2_render_api::{Camera, Projection};

    use super::*;

    /// A camera at the origin looking down -Z, matching [`ss2_render_api::culling`]'s own test camera.
    fn frustum() -> Frustum {
        let camera = Camera {
            projection: Projection::Perspective {
                fov_y: std::f32::consts::FRAC_PI_2,
                near: 1.0,
            },
            ..Camera::default()
        };
        Frustum::from_camera(&camera, 1.0)
    }

    fn unit_box() -> Aabb {
        Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5))
    }

    #[test]
    fn a_draw_placed_ahead_is_visible_and_one_placed_far_to_the_side_is_not() {
        let f = frustum();
        let ahead = Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0));
        assert!(skinned_draw_visible(&f, unit_box(), ahead));
        let far_aside = Mat4::from_translation(Vec3::new(40.0, 0.0, -5.0));
        assert!(!skinned_draw_visible(&f, unit_box(), far_aside));
    }

    #[test]
    fn the_view_distance_culls_only_when_lowered() {
        let eye = Vec3::ZERO;
        let at = |z: f32| Aabb {
            min: Vec3::new(-1.0, -1.0, z),
            max: Vec3::new(1.0, 1.0, z + 2.0),
        };
        // The default and anything above it: never culled by distance, however far.
        assert!(within_view_distance(eye, at(-5000.0), 1.0));
        assert!(within_view_distance(eye, at(-5000.0), 2.0));
        // Half: the limit is half the base distance, measured to the nearest point of the box.
        let half = SKINNED_DRAW_DISTANCE * 0.5;
        assert!(within_view_distance(eye, at(-half + 1.0), 0.5));
        assert!(!within_view_distance(eye, at(-half - 3.0), 0.5));
        // A box that contains the eye is always drawn; a NaN option falls back to the default.
        assert!(within_view_distance(eye, at(-1.0), 0.5));
        assert!(within_view_distance(eye, at(-5000.0), f32::NAN));
        // Lower means sooner.
        let b = at(-150.0);
        assert!(within_view_distance(eye, b, 0.9));
        assert!(!within_view_distance(eye, b, 0.7));
    }

    #[test]
    fn a_big_thing_keeps_the_default_distance_at_a_lowered_view_distance() {
        let eye = Vec3::ZERO;
        let sized = |edge: f32, z: f32| Aabb {
            min: Vec3::new(-edge * 0.5, 0.0, z),
            max: Vec3::new(edge * 0.5, edge, z + edge),
        };
        // 160 m out (past 200 m * 0.6, inside 200 m * 0.8 and 200 m): a boss of 20 m is drawn at every setting, a
        // Kleer of 2 m only where the option allows; a thing of 6 m (diagonal 10 m) in between.
        let boss = sized(20.0, -160.0);
        let kleer = sized(2.0, -160.0);
        for view in [0.5, 0.6, 0.8, 1.0, 2.0] {
            assert!(within_view_distance(eye, boss, view), "{view}");
        }
        assert!(!within_view_distance(eye, kleer, 0.6));
        assert!(within_view_distance(eye, kleer, 0.85));
        // The default culls nothing, so a big thing is drawn at any distance at any option.
        assert!(within_view_distance(eye, sized(20.0, -5000.0), 0.6));
        // The distance a thing is cut at never shrinks as it grows.
        let mut last = false;
        for i in 0..200 {
            let edge = 0.1 + i as f32 * 0.1;
            let drawn = within_view_distance(eye, sized(edge, -170.0), 0.6);
            assert!(drawn || !last, "{edge}");
            last = drawn;
        }
        assert!(last);
        // A big one that is not a number or endless is safe.
        let odd = Aabb {
            min: Vec3::splat(f32::NAN),
            max: Vec3::splat(f32::NAN),
        };
        let _ = within_view_distance(eye, odd, 0.6);
    }

    #[test]
    fn a_box_straddling_the_frustums_edge_is_not_culled() {
        let f = frustum();
        // At z = -5 the view half-extent is 5 (a 90 degree vertical fov, aspect 1): a box centred just past it
        // still reaches inside, so it must be drawn (the frustum's contract: never `Outside` for the visible).
        let straddling = Mat4::from_translation(Vec3::new(5.2, 0.0, -5.0));
        assert!(skinned_draw_visible(&f, unit_box(), straddling));
    }

    #[test]
    fn scale_and_rotation_grow_the_tested_box_conservatively() {
        let f = frustum();
        // A small box far to the side, scaled up enough that its grown (axis-aligned, rotation-conservative) bound
        // reaches back into view.
        let big = Mat4::from_scale_rotation_translation(
            Vec3::splat(20.0),
            Quat::from_rotation_y(0.3),
            Vec3::new(30.0, 0.0, -5.0),
        );
        assert!(skinned_draw_visible(&f, unit_box(), big));
    }

    #[test]
    fn a_shade_look_fills_the_material_uniform() {
        let look = ShadeLook {
            colour: [0.5, 0.25, 0.125, 1.0],
            full_bright: true,
            blend: ParticleBlend::Additive,
            base_uv: [2.0, 0.0, 0.5, 0.0, 2.0, 0.25],
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            one_sided: false,
            layers: None,
            animation: None,
        };
        let plain = material_uniform([1.0; 4], 0.5, false, false, true, None);
        assert_eq!(plain[7], 0.0, "no shade look");
        assert_eq!(plain[14], 1.0, "an sRGB target");
        let gpu = GpuShadeLook {
            look: &look,
            views: [None; 4],
        };
        let u = material_uniform([1.0; 4], 0.0, false, false, false, Some(&gpu));
        assert_eq!(u[7], 1.0);
        assert_eq!(&u[8..12], &look.colour);
        assert_eq!((u[12], u[13]), (1.0, 0.0), "full bright, no shade textures");
        assert_eq!(u[15], 0.0, "an additive surface fades to nothing in fog");
        assert_eq!(&u[16..20], &[2.0, 0.0, 0.5, 1.0], "blended");
        assert_eq!(&u[20..23], &[0.0, 2.0, 0.25]);
        assert_eq!(u[39], 0.0, "no add texture");
    }

    #[test]
    fn order_dependent_surfaces_are_drawn_far_first() {
        let alpha = ParticleBlend::ALL
            .iter()
            .position(|m| *m == ParticleBlend::Alpha);
        let additive = ParticleBlend::ALL
            .iter()
            .position(|m| *m == ParticleBlend::Additive);
        assert!(order_dependent(alpha));
        assert!(!order_dependent(additive) && !order_dependent(None));
    }

    #[test]
    fn an_invalid_camera_sees_nothing_not_everything() {
        let f = Frustum::from_view_projection(Mat4::from_cols_array(&[f32::NAN; 16]));
        assert!(!skinned_draw_visible(
            &f,
            unit_box(),
            Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0))
        ));
    }
}
