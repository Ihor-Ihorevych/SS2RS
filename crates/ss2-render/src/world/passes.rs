//! A material's later configs drawn as their own passes (RFC 0013 amendment 26, T04-071).
//!
//! The original draws every config of a material's preset in turn, each with its own program and blend type, depth
//! tested "less or equal" so that a later config lands on the pixels the first one drew. Here each later config of a
//! static batch or skinned draw is drawn right after the draw itself, with the same vertices and placement, depth
//! tested "greater or equal" (reverse-Z): a shade config with the world shader, a specular or reflection config with
//! `passes.wgsl`. An unblended pass writes depth; a blended one does not. The pipelines are built the first time a
//! pass needs one, so a level without passes builds none.
//!
//! A material whose first config is itself a specular or reflection one (RFC 0013 amendment 27, T04-082) has that
//! config as its first pass, [`PassLook::replaces_base`]: the draw itself is not drawn and the pass takes its place,
//! among the opaque surfaces (depth tested and written as the draw would be) or, blended, among the blended ones.

use std::sync::{Arc, OnceLock};

use ss2_render_api::material_animation::{ShadeAnimation, ShadeFrame};
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{
    NormalMappedMaterial, ReflectionMaterial, ShadeMaterial, SpecularMaterial, TiledTexture,
};
use ss2_render_api::skinning::SkinnedVertex;
use wgpu::util::DeviceExt;

use super::pipelines::{OneSidePipelines, Side};
use super::pool::Uniform;
use super::{
    AnimatedMaterial, AnimatedUniform, DEPTH_FORMAT, GpuTexture, INSTANCE_FLOATS, ShadeLook,
    TextureHandle, WorldGpu, fog_neutral,
};
use crate::context::RenderError;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;
use crate::particles::blend_state;
use ss2_render_api::scene_data::MeshVertex;

/// One later config of a draw's material (RFC 0013 amendment 26): drawn after the draw, over what it drew.
#[derive(Clone, Debug, PartialEq)]
pub struct PassLook {
    /// The pass's base texture: a shade pass's base texture, a specular pass's diffuse map (`None`: mid grey); not
    /// used by a reflection pass.
    pub texture: Option<TextureHandle>,
    /// Texels whose alpha is below this are not drawn; `None` draws all.
    pub alpha_cutoff: Option<f32>,
    /// The program it is drawn with.
    pub program: PassLookProgram,
    /// The draw's own first config (RFC 0013 amendment 27, T04-082): drawn **in place of** the draw (its texture,
    /// tint and shade look are not drawn), in the draw's place among the opaque or blended surfaces by this pass's
    /// blend, depth written when unblended. Only a draw's first pass can be one.
    pub replaces_base: bool,
    /// Only the front of its faces is drawn (RFC 0013 amendment 47; for a shade pass its look says so too).
    pub one_sided: bool,
    /// The draw's lightmap is one of its shade maps (RFC 0013 amendment 48): a shade pass is multiplied by it, a specular
    /// or reflection one reads it in place of its shade map. Nothing changes for a draw without a lightmap.
    pub lightmapped: bool,
}

/// The program of a [`PassLook`].
#[derive(Clone, Debug, PartialEq)]
pub enum PassLookProgram {
    /// The shade program, as [`super::WorldBatch::shade`] (its blend type is the pass's, drawn as it is).
    Shade(ShadeLook),
    /// The game's specular program.
    Specular(SpecularMaterial<TextureHandle>),
    /// The game's cube-map reflection program.
    Reflection(ReflectionMaterial<TextureHandle>),
    /// The game's normal-mapped lighting program (RFC 0013 amendment 40).
    NormalMapped(NormalMappedMaterial<TextureHandle>),
}

impl PassLookProgram {
    /// How the pass is laid over what is behind it.
    pub fn blend(&self) -> ParticleBlend {
        match self {
            Self::Shade(s) => s.blend,
            Self::Specular(s) => s.blend,
            Self::Reflection(r) => r.blend,
            Self::NormalMapped(n) => n.blend,
        }
    }

    /// Whether a map of the specular, reflection or normal-mapped program is on the mesh's second coordinates (RFC 0013
    /// amendment 62); a shade look says so itself ([`ShadeLook::second_uv`]).
    pub fn reads_second_uvs(&self) -> bool {
        self.second_maps() != [false; 2]
    }

    /// Which of the program's two tiled maps are: the detail, bump or normal map and the shade map.
    fn second_maps(&self) -> [bool; 2] {
        let on = |t: &Option<TiledTexture<TextureHandle>>| t.is_some_and(|t| t.second_uv);
        match self {
            Self::Shade(_) => [false; 2],
            Self::Specular(s) => [on(&s.detail), on(&s.shade)],
            Self::Reflection(r) => [on(&r.bump), on(&r.shade)],
            Self::NormalMapped(n) => [on(&n.normal), false],
        }
    }

    /// Lay the pass over what is behind it with `blend` instead.
    pub fn set_blend(&mut self, blend: ParticleBlend) {
        match self {
            Self::Shade(s) => s.blend = blend,
            Self::Specular(s) => s.blend = blend,
            Self::Reflection(r) => r.blend = blend,
            Self::NormalMapped(n) => n.blend = blend,
        }
    }
}

/// Which shader a pass is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PassShader {
    /// The world shader (a shade config).
    World,
    /// `passes.wgsl` (a specular, reflection or normal-mapped config).
    Program,
    /// The same with the draw's lightmap as the shade map (a specular or reflection config).
    LitProgram,
}

/// Every one of them.
const SHADERS: [PassShader; 3] = [
    PassShader::World,
    PassShader::Program,
    PassShader::LitProgram,
];

/// A [`PassLook`] on the GPU.
pub(crate) struct GpuPass {
    pub(crate) shader: PassShader,
    /// Its blend mode's place in [`ParticleBlend::ALL`].
    pub(crate) mode: usize,
    pub(crate) material: wgpu::BindGroup,
    /// Its material's animation, when a shade look has one.
    pub(crate) animated: Option<AnimatedMaterial>,
    /// Drawn in place of its draw ([`PassLook::replaces_base`]).
    pub(crate) replaces_base: bool,
    /// It has two sides and blends with alpha: the far one is drawn first ([`OneSidePipelines`]).
    pub(crate) far_side_first: bool,
    /// A map of its program is on the mesh's second coordinates (RFC 0013 amendment 62): a static draw binds them in
    /// the tangents' place.
    pub(crate) second_uvs: bool,
}

/// How a draw whose passes are `passes` is placed among the surfaces: `Some(None)` among the opaque ones and
/// `Some(Some(mode))` among the blended ones with blend mode `mode` (its place in [`ParticleBlend::ALL`]) when its first
/// pass replaces it (RFC 0013 amendment 27); `None` when the draw is drawn itself.
pub(crate) fn replaced_blend(passes: &[GpuPass]) -> Option<Option<usize>> {
    let first = passes.first().filter(|p| p.replaces_base)?;
    Some((ParticleBlend::ALL[first.mode] != ParticleBlend::Opaque).then_some(first.mode))
}

/// Whether one of the `passes` blends over what is behind its draw.
pub(crate) fn over_what_is_behind(passes: &[GpuPass]) -> bool {
    passes
        .iter()
        .any(|p| ParticleBlend::ALL[p.mode] != ParticleBlend::Opaque)
}

/// The floats of a program pass's uniform (`Pass` in `passes.wgsl`).
pub(super) const PASS_FLOATS: usize = 40;

/// Write what a program pass's modifiers change into its uniform: the colour, the diffuse map's mapping, the tiling of
/// the detail, bump or normal map (its look's first shade texture) and that of the shade map (the second).
pub(super) fn write_program_frame(u: &mut [f32; PASS_FLOATS], frame: &ShadeFrame) {
    u[4..8].copy_from_slice(&frame.colour);
    u[20..23].copy_from_slice(&frame.base_uv[..3]);
    u[24..27].copy_from_slice(&frame.base_uv[3..]);
    u[28..32].copy_from_slice(&frame.layer_uv[0]);
    u[32..36].copy_from_slice(&frame.layer_uv[1]);
}

/// The modifiers of a program pass and its look before they run; `None` for a still one.
fn program_animation(program: &PassLookProgram) -> Option<(Arc<ShadeAnimation>, ShadeFrame)> {
    let tiling = |t: &Option<TiledTexture<TextureHandle>>| t.map_or([1.0, 1.0, 0.0, 0.0], |t| t.uv);
    let (animation, colour, base_uv, first, second) = match program {
        PassLookProgram::Shade(_) => return None,
        PassLookProgram::Specular(s) => (
            &s.animation,
            s.colour,
            s.base_uv,
            tiling(&s.detail),
            tiling(&s.shade),
        ),
        PassLookProgram::Reflection(r) => (
            &r.animation,
            r.colour,
            ShadeMaterial::IDENTITY_UV,
            tiling(&r.bump),
            tiling(&r.shade),
        ),
        PassLookProgram::NormalMapped(n) => (
            &n.animation,
            n.colour,
            n.base_uv,
            tiling(&n.normal),
            tiling(&None),
        ),
    };
    let frame = ShadeFrame {
        colour,
        base_uv,
        layer_uv: [first, second, second, second],
        add_colour: [0.0; 3],
    };
    animation.clone().map(|a| (a, frame))
}

/// The pipelines and layouts of the passes.
pub(crate) struct PassesGpu {
    format: wgpu::TextureFormat,
    samples: u32,
    world_shader: wgpu::ShaderModule,
    pass_shader: wgpu::ShaderModule,
    world_layout: wgpu::PipelineLayout,
    world_skinned_layout: wgpu::PipelineLayout,
    pass_layout: wgpu::PipelineLayout,
    pass_skinned_layout: wgpu::PipelineLayout,
    /// Group 1 of `passes.wgsl`.
    pub(crate) material_layout: wgpu::BindGroupLayout,
    /// Per [`ParticleBlend::ALL`] entry, the (static, skinned) pipelines of each shader, once built.
    world: [OnceLock<(wgpu::RenderPipeline, wgpu::RenderPipeline)>; 8],
    program: [OnceLock<(wgpu::RenderPipeline, wgpu::RenderPipeline)>; 8],
    lit_program: [OnceLock<(wgpu::RenderPipeline, wgpu::RenderPipeline)>; 8],
    /// Those of each shader that draw one side of a surface blended with alpha, in the order of [`SHADERS`].
    one_side: [OneSidePipelines; 3],
    /// A white cube, for a reflection without a cube map.
    white_cube: wgpu::TextureView,
    cube_sampler: wgpu::Sampler,
}

impl PassesGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        camera_layout: &wgpu::BindGroupLayout,
        world_material_layout: &wgpu::BindGroupLayout,
        palette_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let world_shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("world passes"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world.wgsl",
                include_str!("../world.wgsl"),
            )),
        });
        let pass_shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("material passes"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/passes.wgsl",
                include_str!("passes.wgsl"),
            )),
        });
        let texture =
            |binding: u32, dimension: wgpu::TextureViewDimension| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: dimension,
                    multisampled: false,
                },
                count: None,
            };
        let sampler = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material pass layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new((PASS_FLOATS * 4) as u64),
                    },
                    count: None,
                },
                texture(1, wgpu::TextureViewDimension::D2),
                sampler(2),
                texture(3, wgpu::TextureViewDimension::D2),
                texture(4, wgpu::TextureViewDimension::D2),
                sampler(5),
                texture(6, wgpu::TextureViewDimension::Cube),
                sampler(7),
                sampler(8),
            ],
        });
        let layout = |label: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let world_layout = layout(
            "world pass layout",
            &[Some(camera_layout), Some(world_material_layout)],
        );
        let world_skinned_layout = layout(
            "skinned world pass layout",
            &[
                Some(camera_layout),
                Some(world_material_layout),
                Some(palette_layout),
            ],
        );
        let pass_layout = layout(
            "material pass pipeline layout",
            &[Some(camera_layout), Some(&material_layout)],
        );
        let pass_skinned_layout = layout(
            "skinned material pass pipeline layout",
            &[
                Some(camera_layout),
                Some(&material_layout),
                Some(palette_layout),
            ],
        );
        let white_cube = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("white cube"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 6,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255; 24],
            )
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            });
        let cube_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cube map sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self {
            format,
            samples,
            world_shader,
            pass_shader,
            world_layout,
            world_skinned_layout,
            pass_layout,
            pass_skinned_layout,
            material_layout,
            world: Default::default(),
            program: Default::default(),
            lit_program: Default::default(),
            one_side: Default::default(),
            white_cube,
            cube_sampler,
        }
    }

    /// The (static, skinned) pipelines a pass of `shader` with blend mode `mode` is drawn with, built on first use.
    pub(crate) fn pipelines(
        &self,
        device: &wgpu::Device,
        shader: PassShader,
        mode: usize,
    ) -> &(wgpu::RenderPipeline, wgpu::RenderPipeline) {
        let slot = match shader {
            PassShader::World => &self.world[mode],
            PassShader::Program => &self.program[mode],
            PassShader::LitProgram => &self.lit_program[mode],
        };
        slot.get_or_init(|| {
            (
                self.build(device, shader, mode, false, None),
                self.build(device, shader, mode, true, None),
            )
        })
    }

    /// Build the pipelines of one more kind of pass before anything shows it; `false` when all are built.
    pub(crate) fn build_next(&self, device: &wgpu::Device) -> bool {
        let kinds = [
            (PassShader::World, &self.world),
            (PassShader::Program, &self.program),
            (PassShader::LitProgram, &self.lit_program),
        ];
        for (shader, slots) in kinds {
            if let Some(mode) = slots.iter().position(|s| s.get().is_none()) {
                self.pipelines(device, shader, mode);
                return true;
            }
        }
        let alpha = ParticleBlend::ALL
            .iter()
            .position(|m| *m == ParticleBlend::Alpha);
        alpha.is_some_and(|alpha| {
            SHADERS.iter().zip(&self.one_side).any(|(shader, sides)| {
                sides.build_next(|skinned, left_out| {
                    self.build(device, *shader, alpha, skinned, Some(left_out))
                })
            })
        })
    }

    /// What the two sides of the pass `p` are drawn with on a placement whose front is `side`, the far one first; `None`
    /// when it is drawn once ([`OneSidePipelines::far_side_first`]).
    pub(super) fn far_side_first(
        &self,
        p: &GpuPass,
        side: Option<Side>,
        skinned: bool,
    ) -> Option<[&wgpu::RenderPipeline; 2]> {
        let shader = SHADERS.iter().position(|s| *s == p.shader)?;
        p.far_side_first
            .then(|| self.one_side[shader].far_side_first(side, skinned))
            .flatten()
    }

    /// The pipelines of a pass already built by [`PassesGpu::pipelines`].
    pub(crate) fn built(
        &self,
        p: &GpuPass,
    ) -> Option<&(wgpu::RenderPipeline, wgpu::RenderPipeline)> {
        match p.shader {
            PassShader::World => self.world[p.mode].get(),
            PassShader::Program => self.program[p.mode].get(),
            PassShader::LitProgram => self.lit_program[p.mode].get(),
        }
    }

    fn build(
        &self,
        device: &wgpu::Device,
        shader: PassShader,
        mode: usize,
        skinned: bool,
        cull_mode: Option<wgpu::Face>,
    ) -> wgpu::RenderPipeline {
        let blend_mode = ParticleBlend::ALL[mode];
        let vertex = std::mem::size_of::<MeshVertex>() as u64;
        let skinned_vertex = std::mem::size_of::<SkinnedVertex>() as u64;
        let instance_stride = (INSTANCE_FLOATS * 4) as u64;
        let mesh_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        // The same 32 bytes as two inputs, which leaves the program's one for the tangent: a device need not have more
        // than 16 (`passes.wgsl`, `VertexIn`).
        let packed_mesh_attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let tangent = wgpu::vertex_attr_array![2 => Float32x4];
        let skinned_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 8 => Uint16x4, 9 => Float32x4
        ];
        // `passes.wgsl`'s skinned vertex also reads the tangent, after the weights.
        let program_skinned_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 8 => Uint16x4, 9 => Float32x4, 10 => Float32x4
        ];
        let model_attributes = wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4];
        // The world shader's static instance: the matrix, then the coefficients (its locations 8 to 14).
        let world_instance = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
            12 => Float32x4, 13 => Float32x4, 14 => Float32x4
        ];
        // `passes.wgsl`'s: the matrix, the coefficients, then the average light.
        let pass_instance = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4,
            11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4, 15 => Float32x4
        ];
        let lightmap = wgpu::vertex_attr_array![7 => Float32x2];
        // A lightmapped program pass reads the lightmap's coordinates: a static one where the tangent would be (all
        // sixteen inputs are taken; its bump map then turns by the screen's derivatives), a skinned one beside it.
        let program_lightmap = wgpu::vertex_attr_array![2 => Float32x2];
        let program_skinned_lightmap = wgpu::vertex_attr_array![11 => Float32x2];
        let program_skinned_second_uv = wgpu::vertex_attr_array![12 => Float32x4];
        // The world shader's second coordinates (RFC 0013 amendment 29): bound with the draw, never read by a pass.
        let second_uv = wgpu::vertex_attr_array![15 => Float32x4];
        let skinned_lightmap = wgpu::vertex_attr_array![10 => Float32x2];
        let skinned_second_uv = wgpu::vertex_attr_array![11 => Float32x4];
        let buffer = |stride: u64, step: wgpu::VertexStepMode, attributes| {
            Some(wgpu::VertexBufferLayout {
                array_stride: stride,
                step_mode: step,
                attributes,
            })
        };
        use wgpu::VertexStepMode::{Instance, Vertex};
        let buffers: Vec<Option<wgpu::VertexBufferLayout<'_>>> = match (shader, skinned) {
            (PassShader::World, false) => vec![
                buffer(vertex, Vertex, &mesh_attributes),
                buffer(instance_stride, Instance, &world_instance),
                buffer(8, Vertex, &lightmap),
                buffer(super::WIDE_UV_STRIDE, Vertex, &second_uv),
            ],
            (PassShader::World, true) => vec![
                buffer(skinned_vertex, Vertex, &skinned_attributes),
                buffer(64, Instance, &model_attributes),
                buffer(8, Vertex, &skinned_lightmap),
                buffer(super::WIDE_UV_STRIDE, Vertex, &skinned_second_uv),
            ],
            (PassShader::Program, false) => vec![
                buffer(vertex, Vertex, &packed_mesh_attributes),
                buffer(instance_stride, Instance, &pass_instance),
                None,
                None,
                buffer(16, Vertex, &tangent),
            ],
            (PassShader::LitProgram, false) => vec![
                buffer(vertex, Vertex, &packed_mesh_attributes),
                buffer(instance_stride, Instance, &pass_instance),
                buffer(8, Vertex, &program_lightmap),
            ],
            (PassShader::Program | PassShader::LitProgram, true) => vec![
                buffer(skinned_vertex, Vertex, &program_skinned_attributes),
                buffer(64, Instance, &model_attributes),
                buffer(8, Vertex, &program_skinned_lightmap),
                buffer(super::WIDE_UV_STRIDE, Vertex, &program_skinned_second_uv),
            ],
        };
        let (module, layout) = match (shader, skinned) {
            (PassShader::World, false) => (&self.world_shader, &self.world_layout),
            (PassShader::World, true) => (&self.world_shader, &self.world_skinned_layout),
            (_, false) => (&self.pass_shader, &self.pass_layout),
            (_, true) => (&self.pass_shader, &self.pass_skinned_layout),
        };
        device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
            label: Some("material pass"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(match (shader, skinned) {
                    (_, true) => "vs_skinned",
                    (PassShader::LitProgram, false) => "vs_lightmapped",
                    _ => "vs_main",
                }),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend: blend_state(blend_mode),
                    // The frame's alpha stays the cleared one, as under the first config (`world.rs`).
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                // The original's "less or equal" in reverse-Z: the pass lands where its first config drew.
                depth_write_enabled: Some(blend_mode == ParticleBlend::Opaque),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: super::multisample(self.samples, false),
            multiview_mask: None,
            cache: None,
        })
    }
}

/// The vertex buffer slot of a static mesh's tangents, or of its second coordinates for a pass that reads them (as many
/// bytes a vertex); those before it are the world pipeline's.
pub(super) const TANGENT_SLOT: u32 = 4;

/// A program pass's uniform (`Pass` in `passes.wgsl`).
fn pass_uniform(
    program: &PassLookProgram,
    one_sided: bool,
    cutoff: f32,
    srgb: bool,
    lightmapped: bool,
    present: [bool; 5],
) -> [f32; PASS_FLOATS] {
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    let [base, detail, shade, cube, height] = present;
    let mut u = [0f32; PASS_FLOATS];
    let blend = program.blend();
    u[1] = flag(srgb);
    u[2] = fog_neutral(blend);
    u[3] = cutoff;
    u[17] = flag(blend != ParticleBlend::Opaque);
    u[18] = flag(one_sided);
    u[19] = flag(lightmapped);
    u[20..24].copy_from_slice(&[1.0, 0.0, 0.0, 0.0]);
    u[24..28].copy_from_slice(&[0.0, 1.0, 0.0, 0.0]);
    u[28..32].copy_from_slice(&[1.0, 1.0, 0.0, 0.0]);
    u[32..36].copy_from_slice(&[1.0, 1.0, 0.0, 0.0]);
    match program {
        PassLookProgram::Shade(_) => {}
        PassLookProgram::Specular(s) => {
            u[4..8].copy_from_slice(&s.colour);
            u[8..11].copy_from_slice(&s.specular_colour);
            u[11] = s.power;
            u[12..16].copy_from_slice(&[s.gloss, flag(s.full_bright), flag(base), flag(detail)]);
            u[16] = flag(shade);
            u[20..23].copy_from_slice(&s.base_uv[..3]);
            u[24..27].copy_from_slice(&s.base_uv[3..]);
            if let Some(d) = &s.detail {
                u[28..32].copy_from_slice(&d.uv);
            }
            if let Some(d) = &s.shade {
                u[32..36].copy_from_slice(&d.uv);
            }
        }
        PassLookProgram::Reflection(r) => {
            u[0] = 1.0;
            u[4..8].copy_from_slice(&r.colour);
            u[8..12].copy_from_slice(&[r.fresnel[0], r.fresnel[1], r.bump_power, r.shade_strength]);
            u[12..16].copy_from_slice(&[flag(base), flag(shade), flag(r.full_bright), flag(cube)]);
            if let Some(b) = &r.bump {
                u[28..32].copy_from_slice(&b.uv);
            }
            if let Some(d) = &r.shade {
                u[32..36].copy_from_slice(&d.uv);
            }
            if let Some(h) = &r.height {
                u[36..40].copy_from_slice(&[h.scale, h.bias, flag(height), 0.0]);
            }
        }
        PassLookProgram::NormalMapped(n) => {
            u[0] = 2.0;
            u[4..8].copy_from_slice(&n.colour);
            u[8..11].copy_from_slice(&n.specular_colour);
            u[11] = n.power;
            u[12..16].copy_from_slice(&[n.bump_strength, 0.0, flag(base), flag(shade)]);
            u[20..23].copy_from_slice(&n.base_uv[..3]);
            u[24..27].copy_from_slice(&n.base_uv[3..]);
            if let Some(t) = &n.normal {
                u[28..32].copy_from_slice(&t.uv);
            }
            if let Some(h) = &n.height {
                u[36..40].copy_from_slice(&[h.scale, h.bias, flag(height), 0.0]);
            }
        }
    }
    let [detail, shade] = program.second_maps();
    u[39] = flag(detail) + 2.0 * flag(shade);
    u
}

impl WorldGpu {
    /// The GPU objects of `looks`, and their pipelines built; an error for a stale or unknown texture or a non-finite
    /// number.
    pub(crate) fn build_passes(
        &self,
        device: &wgpu::Device,
        looks: &[PassLook],
        lightmap: Option<&wgpu::TextureView>,
    ) -> Result<Vec<GpuPass>, RenderError> {
        if looks.iter().skip(1).any(|l| l.replaces_base) {
            return Err(RenderError::World(
                "only a draw's first pass can replace it".into(),
            ));
        }
        looks
            .iter()
            .map(|l| self.build_pass(device, l, lightmap.filter(|_| l.lightmapped)))
            .collect()
    }

    /// A texture's view and the sampler its wrapping needs; white without one.
    fn sampled<'a>(
        &'a self,
        t: Option<&'a GpuTexture>,
    ) -> (&'a wgpu::TextureView, &'a wgpu::Sampler) {
        match t {
            Some(t) => (&t.view, self.wrap(t)),
            None => (&self.white, &self.samplers[3]),
        }
    }

    fn build_pass<'a>(
        &'a self,
        device: &wgpu::Device,
        look: &PassLook,
        lightmap: Option<&'a wgpu::TextureView>,
    ) -> Result<GpuPass, RenderError> {
        let cutoff = look.alpha_cutoff.unwrap_or(0.0);
        if !cutoff.is_finite() {
            return Err(RenderError::World(format!("a pass's cutoff {cutoff}")));
        }
        let blend = look.program.blend();
        let mode = ParticleBlend::ALL
            .iter()
            .position(|m| *m == blend)
            .unwrap_or(0);
        let texture = look.texture.map(|t| self.texture(t)).transpose()?;
        let (shader, material, animated) = match &look.program {
            PassLookProgram::Shade(s) => {
                let (view, sampler) = self.sampled(texture);
                let (shade, _) = self.shade_look(s)?;
                let (material, animated) = self.material_with(
                    device,
                    view,
                    sampler,
                    [1.0; 4],
                    cutoff,
                    false,
                    lightmap,
                    Some(&shade),
                );
                (PassShader::World, material, animated)
            }
            program => {
                let (detail, shade, cube, height) = match program {
                    PassLookProgram::Specular(s) => {
                        let finite = s
                            .colour
                            .iter()
                            .chain(&s.specular_colour)
                            .chain(&s.base_uv)
                            .chain([&s.power, &s.gloss])
                            .chain(s.detail.iter().chain(&s.shade).flat_map(|t| &t.uv))
                            .all(|c| c.is_finite())
                            && s.animation.as_ref().is_none_or(|a| a.is_valid());
                        if !finite {
                            return Err(RenderError::World(format!(
                                "a specular pass with a non-finite number: {s:?}"
                            )));
                        }
                        (s.detail, s.shade, None, None)
                    }
                    PassLookProgram::Reflection(r) => {
                        let finite = r
                            .colour
                            .iter()
                            .chain(&r.fresnel)
                            .chain([&r.bump_power, &r.shade_strength])
                            .chain(r.height.iter().flat_map(|h| [&h.scale, &h.bias]))
                            .chain(r.bump.iter().chain(&r.shade).flat_map(|t| &t.uv))
                            .all(|c| c.is_finite())
                            && r.animation.as_ref().is_none_or(|a| a.is_valid());
                        if !finite {
                            return Err(RenderError::World(format!(
                                "a reflection pass with a non-finite number: {r:?}"
                            )));
                        }
                        // The height map takes the detail map's place (binding 3).
                        (None, r.shade, r.cube, r.height.map(|h| h.texture))
                    }
                    PassLookProgram::NormalMapped(n) => {
                        let finite = n
                            .colour
                            .iter()
                            .chain(&n.base_uv)
                            .chain(&n.specular_colour)
                            .chain([&n.bump_strength, &n.power])
                            .chain(n.height.iter().flat_map(|h| [&h.scale, &h.bias]))
                            .chain(n.normal.iter().flat_map(|t| &t.uv))
                            .all(|c| c.is_finite())
                            && n.animation.as_ref().is_none_or(|a| a.is_valid());
                        if !finite {
                            return Err(RenderError::World(format!(
                                "a normal-mapped pass with a non-finite number: {n:?}"
                            )));
                        }
                        // The normal map takes the shade map's place (binding 4), the height map the detail map's.
                        (None, n.normal, None, n.height.map(|h| h.texture))
                    }
                    PassLookProgram::Shade(_) => unreachable!("matched above"),
                };
                // A reflection's bump map takes the base texture's place.
                let base = match program {
                    PassLookProgram::Reflection(r) => {
                        r.bump.map(|b| self.texture(b.texture)).transpose()?
                    }
                    _ => texture,
                };
                let detail = detail.map(|t| self.texture(t.texture)).transpose()?;
                let height = height.map(|t| self.texture(t)).transpose()?;
                let shade = shade.map(|t| self.texture(t.texture)).transpose()?;
                let cube_view = cube
                    .map(|t| self.texture(t))
                    .transpose()?
                    .and_then(|t| t.cube.as_ref());
                // A normal-mapped config has no shade map to take the lightmap.
                let lightmap =
                    lightmap.filter(|_| !matches!(program, PassLookProgram::NormalMapped(_)));
                let uniform = pass_uniform(
                    program,
                    look.one_sided,
                    cutoff,
                    self.srgb,
                    lightmap.is_some(),
                    [
                        base.is_some(),
                        detail.is_some(),
                        shade.is_some() || lightmap.is_some(),
                        cube_view.is_some(),
                        height.is_some(),
                    ],
                );
                let animation = program_animation(program);
                let params = Uniform::new(&self.pool, device, &uniform, animation.is_some());
                let (base_view, base_sampler) = self.sampled(base);
                let view = |t: Option<&'a GpuTexture>| t.map_or(&self.white, |t| &t.view);
                let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("material pass"),
                    layout: &self.passes.material_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: params.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(base_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(base_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(view(height.or(detail))),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(
                                lightmap.unwrap_or(view(shade)),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::Sampler(
                                self.sampled(height.or(detail)).1,
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(
                                cube_view.unwrap_or(&self.passes.white_cube),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::Sampler(&self.passes.cube_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: wgpu::BindingResource::Sampler(match lightmap {
                                // It never repeats.
                                Some(_) => &self.lightmap_sampler,
                                None => self.sampled(shade).1,
                            }),
                        },
                    ],
                });
                let animated =
                    animation
                        .zip(params.pooled())
                        .map(|((animation, frame), region)| AnimatedMaterial {
                            region,
                            uniform: AnimatedUniform::Program(uniform),
                            frame,
                            animation,
                        });
                // The lightmap's coordinates come with the second ones.
                let shader = match lightmap {
                    Some(_) if !program.reads_second_uvs() => PassShader::LitProgram,
                    _ => PassShader::Program,
                };
                (shader, material, animated)
            }
        };
        self.passes.pipelines(device, shader, mode);
        Ok(GpuPass {
            shader,
            mode,
            material,
            animated,
            replaces_base: look.replaces_base,
            far_side_first: !look.one_sided && blend == ParticleBlend::Alpha,
            second_uvs: look.program.reads_second_uvs(),
        })
    }
}

/// An error when one of the `passes` reads coordinates that a mesh does not have as they need: the `second` ones, or
/// with a `lightmap` the lightmap's beside them, where a mesh with `third` ones has those.
pub(super) fn check_second_uvs(
    passes: &[PassLook],
    lightmap: bool,
    second: bool,
    third: bool,
) -> Result<(), RenderError> {
    for p in passes.iter().filter(|p| p.program.reads_second_uvs()) {
        if !second {
            return Err(RenderError::World(
                "a pass reads second coordinates its mesh does not have".into(),
            ));
        }
        if third && lightmap && p.lightmapped {
            return Err(RenderError::World(
                "a lightmapped pass reads the second coordinates of a mesh with third ones".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::scene_data::HeightMap;

    #[test]
    fn a_reflection_fills_the_pass_uniform() {
        let r = ReflectionMaterial {
            colour: [0.25, 0.25, 0.25, 1.0],
            cube: None,
            fresnel: [0.5, 0.75],
            bump: None::<TiledTexture<TextureHandle>>,
            bump_power: 1.5,
            shade: None,
            shade_strength: 0.5,
            height: None,
            full_bright: false,
            blend: ParticleBlend::AdditiveAlpha,
            animation: None,
        };
        let u = pass_uniform(
            &PassLookProgram::Reflection(r),
            false,
            0.0,
            true,
            false,
            [true, false, false, true, false],
        );
        assert_eq!(
            &u[..4],
            &[1.0, 1.0, 0.0, 0.0],
            "reflection, sRGB, fades to nothing in fog"
        );
        assert_eq!(&u[8..12], &[0.5, 0.75, 1.5, 0.5]);
        assert_eq!(
            &u[12..16],
            &[1.0, 0.0, 0.0, 1.0],
            "a bump map and a cube map"
        );
        assert_eq!(u[17], 1.0, "blended");
        assert_eq!(&u[36..40], &[0.0; 4], "no height map");
    }

    #[test]
    fn a_height_map_fills_the_pass_uniform() {
        let r = ReflectionMaterial {
            colour: [0.5; 4],
            cube: None,
            fresnel: [0.0, 1.0],
            bump: Some(TiledTexture {
                texture: TextureHandle {
                    index: 0,
                    generation: 0,
                },
                uv: [2.0, 2.0, 0.0, 0.0],
                second_uv: false,
            }),
            bump_power: 1.0,
            shade: None,
            shade_strength: 0.5,
            height: Some(HeightMap {
                texture: TextureHandle {
                    index: 0,
                    generation: 0,
                },
                scale: 0.04,
                bias: -0.02,
            }),
            full_bright: false,
            blend: ParticleBlend::Opaque,
            animation: None,
        };
        let u = pass_uniform(
            &PassLookProgram::Reflection(r),
            false,
            0.0,
            false,
            false,
            [true, false, false, false, true],
        );
        assert_eq!(&u[36..40], &[0.04, -0.02, 1.0, 0.0]);
        assert_eq!(&u[28..32], &[2.0, 2.0, 0.0, 0.0], "the bump map's tiling");
    }
}
