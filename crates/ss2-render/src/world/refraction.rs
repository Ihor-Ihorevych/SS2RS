//! Refraction (RFC 0013 amendment 25, T04-078, T04-081): glass and other refracting surfaces, drawn after the opaque
//! world and before water. Each surface copies its screen rectangle and reads it where its normal (as the eye sees
//! it) and a tiled bump map bend it, times its colour and shade mask
//! (`docs/re/mtr.md`, "Refraction"). Like the original, a placement that covers little of the screen refracts less, and
//! one covering less than 1024 pixels is not drawn. The material's modifiers (a scrolling bump map, a pulsing colour)
//! run every frame at the animation clock.
//!
//! A surface is either a [`RefractionBatch`] (a mesh that stays where it is placed) or a skinned draw with a
//! [`crate::SkinnedDraw::refraction`] (what a mover carries, what is animated; T04-080), which is bent at the draw's
//! live transform and pose.

use std::{collections::BTreeMap, ops::Range, sync::Arc};

use ss2_core::math::{Mat4, Vec3, Vec4};
use ss2_render_api::material_animation::{WaterAnimation, WaterFrame};
use ss2_render_api::scene_data::ShadeMaterial;
use ss2_render_api::{Aabb, Camera};

use super::model_lod::{BatchLod, LodState};
use super::{
    DEPTH_FORMAT, GpuMesh, GpuSkinnedDraw, GpuSkinnedMesh, MeshHandle, SkinnedVertex,
    TextureHandle, WorldGpu, multisample,
};
use crate::context::RenderError;
use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// A refracting surface drawn at many places ([`crate::Renderer::set_refraction`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RefractionBatch {
    /// What to draw: a mesh made with [`crate::Renderer::create_layered_mesh`] (its second coordinates are the
    /// mask's).
    pub mesh: MeshHandle,
    /// The box around the mesh in its own space: how much of the screen a placement covers.
    pub bounds: Aabb,
    /// How it looks.
    pub look: RefractionLook,
    /// Model-to-world matrices.
    pub instances: Vec<Mat4>,
}

/// How a refracting surface looks, whatever mesh it is drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct RefractionLook {
    /// The bump map that ripples the picture and its `[stretch u, stretch v, offset u, offset v]`; `None`: no ripple.
    pub bump: Option<(TextureHandle, [f32; 4])>,
    /// The shade mask and its tiling over the mask coordinates; `None`: mid grey.
    pub mask: Option<(TextureHandle, [f32; 4])>,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); its alpha is the opacity.
    pub colour: [f32; 4],
    /// How far the surface's normal moves the picture (the material's distortion, -2 to 2).
    pub distortion: f32,
    /// How far the bump map moves it (the material's ripple, -2 to 2; a tenth of it is used).
    pub ripple: f32,
    /// Bent alike from both sides.
    pub two_sided: bool,
    /// What the material's modifiers change every frame (the colour, the bump map's stretch and offset), at the
    /// clock of [`crate::Renderer::set_animation_time`]; `None` for a still surface.
    pub animation: Option<Arc<WaterAnimation>>,
}

impl RefractionLook {
    /// The numbers its modifiers change, as given (only the colour and the bump map's tiling are used).
    fn frame(&self) -> WaterFrame {
        WaterFrame {
            colour: self.colour,
            waves: [[0.0; 4]; 4],
            bump: self.bump.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t),
            bump_rotation: 0.0,
        }
    }

    /// Whether every number of it can be drawn with.
    fn is_valid(&self) -> bool {
        self.colour
            .iter()
            .chain(self.bump.iter().flat_map(|(_, t)| t))
            .chain(self.mask.iter().flat_map(|(_, t)| t))
            .chain([&self.distortion, &self.ripple])
            .all(|c| c.is_finite())
            && self.animation.as_ref().is_none_or(|a| a.is_valid())
    }
}

/// The GPU objects of one look.
struct GpuLook {
    material: wgpu::BindGroup,
    params: wgpu::Buffer,
    /// The look as given, when its modifiers rewrite the uniform every frame.
    animated: Option<(RefractionLook, Arc<WaterAnimation>)>,
}

impl GpuLook {
    fn animate(&self, queue: &wgpu::Queue, time: f64, srgb: bool) {
        if let Some((look, animation)) = &self.animated {
            let mut frame = look.frame();
            animation.apply(time, &mut frame);
            queue.write_buffer(
                &self.params,
                0,
                bytemuck::cast_slice(&uniform_of(look, &frame, srgb)),
            );
        }
    }
}

/// What a refracting skinned draw keeps.
pub(super) struct GpuSkinnedRefraction {
    /// What it was made from.
    pub(super) source: RefractionLook,
    look: GpuLook,
    /// Its matrix and its screen numbers, rewritten every frame.
    instance: wgpu::Buffer,
}

struct GpuRefraction {
    mesh: u32,
    bounds: Aabb,
    look: GpuLook,
    matrices: Vec<Mat4>,
    /// What chooses the placements in range of the eye; `None`: all of them, always.
    lod: Option<BatchLod>,
    /// Each placement's matrix and its screen numbers, rewritten every frame.
    instances: wgpu::Buffer,
}

/// Staging for the unscaled crop, in the world target's format.
struct Source {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

struct Scratch {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

#[derive(Clone, Copy)]
enum Surface {
    /// One placement of a batch.
    Batch { batch: usize, instance: u32 },
    /// The skinned draw at this index.
    Skinned(usize),
}

#[derive(Clone, Copy)]
struct Draw {
    surface: Surface,
    source: SourceRect,
    /// The part of the picture the surface may colour, as the first pixels and those after the last; everything when a part of
    /// it is before the near plane.
    reach: [u32; 4],
}

/// How many of `draws` from the first on can take their crops of the picture before any of them is drawn, and so share a pass
/// (T04-178): none reads what one before it in the row colours, and each has a scratch picture of its own.
fn apart(draws: &[Draw], mip: u32) -> usize {
    let mut row = 1;
    while let Some(next) = draws.get(row) {
        let r = next.source;
        let taken = draws[..row].iter().any(|d| {
            let [left, top, right, bottom] = d.reach;
            let read = r.x < right && left < r.x + r.width && r.y < bottom && top < r.y + r.height;
            read || d.source.scratch_size(mip) == r.scratch_size(mip)
        });
        if taken {
            break;
        }
        row += 1;
    }
    row.min(draws.len())
}

/// The meshes and draws the refraction pass reads.
#[derive(Clone, Copy)]
pub(super) struct Geometry<'a> {
    pub(super) meshes: &'a [GpuMesh],
    pub(super) skinned_meshes: &'a [GpuSkinnedMesh],
    pub(super) skinned: &'a [GpuSkinnedDraw],
}

/// The refraction pipeline, its batches and the copy of the picture behind them.
pub(super) struct RefractionGpu {
    pipeline: wgpu::RenderPipeline,
    skinned_pipeline: wgpu::RenderPipeline,
    stretch: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    behind_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    view: wgpu::Buffer,
    /// The level's batches ([`WorldGpu::set_refraction`]), then this frame's moving ones
    /// ([`WorldGpu::set_moving_refraction`]).
    batches: Vec<GpuRefraction>,
    /// How many of `batches` are the level's.
    placed: usize,
    draws: Vec<Draw>,
    source: Option<Source>,
    scratch: BTreeMap<(u32, u32), Scratch>,
    /// Read in place of the picture when the target cannot be copied.
    none: Option<wgpu::BindGroup>,
    /// Both stretch and refraction filter the stored colors through a non-sRGB scratch texture.
    scratch_format: wgpu::TextureFormat,
    mip: u32,
    /// The three pipelines were made (T04-153): otherwise nothing refracts and the surfaces that would are left out.
    ok: bool,
}

/// Floats of the material uniform (6 vectors, `refraction.wgsl`'s `Refraction`).
const UNIFORM_FLOATS: usize = 24;
/// Floats of one placement: its matrix and its screen numbers.
const INSTANCE_FLOATS: usize = 24;

/// The fewest pixels a placement's box must cover to be drawn, and how many more give the full strength (the
/// original's).
const LEAST_PIXELS: f32 = 1024.0;
const FULL_PIXELS: f32 = 4096.0;

impl RefractionGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        camera_layout: &wgpu::BindGroupLayout,
        palette_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("refraction"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/refraction.wgsl",
                include_str!("refraction.wgsl"),
            )),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("refraction material layout"),
            entries: &[sampler(0), texture(1), texture(2), uniform(3)],
        });
        let behind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("refraction picture layout"),
            entries: &[sampler(0), texture(1), uniform(2)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("refraction layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&layout), Some(&behind_layout)],
            immediate_size: 0,
        });
        let vertex_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attributes = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 9 => Float32x4
        ];
        let mask_attributes = wgpu::vertex_attr_array![8 => Float32x2];
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<ss2_render_api::scene_data::MeshVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vertex_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: (INSTANCE_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &mask_attributes,
            }),
        ];
        let skinned_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinned refraction layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(&layout),
                Some(&behind_layout),
                Some(palette_layout),
            ],
            immediate_size: 0,
        });
        let skinned_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Uint16x4, 11 => Float32x4
        ];
        let [_, placed, mask] = buffers.clone();
        let skinned_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SkinnedVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skinned_attributes,
            }),
            placed,
            mask,
        ];
        let draw_pipeline =
            |layout: &wgpu::PipelineLayout,
             entry: &str,
             buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
                device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
                    label: Some("refraction"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_refraction"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    // Tested against what is drawn, not written: what is behind another pane still shows through it.
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::Greater),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: multisample(samples, false),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let (pipeline, made) = draw_pipeline(&pipeline_layout, "vs_refraction", &buffers);
        let (skinned_pipeline, skinned_made) =
            draw_pipeline(&skinned_layout, "vs_skinned", &skinned_buffers);
        let view = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("refraction view"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("refraction picture"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let stretch_shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("stretch refraction crop"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/refraction_copy.wgsl",
                include_str!("refraction_copy.wgsl"),
            )),
        });
        let stretch_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("stretch refraction crop"),
            bind_group_layouts: &[Some(&behind_layout)],
            immediate_size: 0,
        });
        let scratch_format = format.remove_srgb_suffix();
        let (stretch, stretch_made) = device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
            label: Some("stretch refraction crop"),
            layout: Some(&stretch_layout),
            vertex: wgpu::VertexState {
                module: &stretch_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: (INSTANCE_FLOATS * 4) as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 20 * 4,
                        shader_location: 0,
                    }],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &stretch_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: scratch_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            skinned_pipeline,
            stretch,
            layout,
            behind_layout,
            sampler,
            view,
            batches: Vec::new(),
            placed: 0,
            draws: Vec::new(),
            source: None,
            scratch: BTreeMap::new(),
            none: None,
            scratch_format,
            mip: 0,
            ok: made && skinned_made && stretch_made,
        }
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
        self.placed = 0;
        self.draws.clear();
        // The pictures the refraction was copied from (T04-157): made again when a level refracts.
        self.source = None;
        self.scratch.clear();
    }

    /// Whether anything refracts this frame (as [`RefractionGpu::update`] found): only then is the picture copied.
    pub(super) fn is_empty(&self) -> bool {
        self.draws.is_empty() || !self.ok
    }

    /// Rewrite every batch's and refracting skinned draw's placements for `camera` on a `size` target (their screen
    /// numbers) and the uniforms whose modifiers run, at `time` seconds of the animation clock. What is out of range of the
    /// eye, as `lod` and the skinned draws' opacity say for the frame, is left out with the rest of its model (T04-195).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        size: (u32, u32),
        time: f64,
        srgb: bool,
        skinned: &[GpuSkinnedDraw],
        lod: &LodState,
    ) {
        self.draws.clear();
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_projection = camera.view_projection(aspect);
        for (batch, b) in self.batches.iter_mut().enumerate() {
            lod.update_pass(b.lod.as_mut());
            b.look.animate(queue, time, srgb);
            let data: Vec<f32> = b
                .matrices
                .iter()
                .enumerate()
                .flat_map(|(instance, m)| {
                    let (out, source) = placement(view_projection, *m, b.bounds, size);
                    let in_range = |l: &BatchLod| lod.shows(l, 0, instance as u32);
                    if let Some((source, reach)) = source
                        && b.lod.as_ref().is_none_or(in_range)
                    {
                        self.draws.push(Draw {
                            surface: Surface::Batch {
                                batch,
                                instance: instance as u32,
                            },
                            source,
                            reach,
                        });
                    }
                    out
                })
                .collect();
            queue.write_buffer(&b.instances, 0, bytemuck::cast_slice(&data));
        }
        for (index, d) in skinned.iter().enumerate() {
            let Some(r) = &d.refraction else {
                continue;
            };
            r.look.animate(queue, time, srgb);
            let (data, source) = placement(view_projection, d.transform, d.bounds, size);
            if let Some((source, reach)) = source
                && d.opacity > 0.0
            {
                self.draws.push(Draw {
                    surface: Surface::Skinned(index),
                    source,
                    reach,
                });
            }
            queue.write_buffer(&r.instance, 0, bytemuck::cast_slice(&data));
        }
    }

    /// Prepare the camera axes and staging for the copies, or a mid-grey fallback.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        white: &wgpu::TextureView,
        target: &wgpu::Texture,
    ) {
        let picture = target.usage().contains(wgpu::TextureUsages::COPY_SRC);
        let mut uniform = [0f32; 8];
        uniform[..3].copy_from_slice(&camera.right().to_array());
        uniform[3] = if picture { 1.0 } else { 0.0 };
        uniform[4..7].copy_from_slice(&camera.up().to_array());
        queue.write_buffer(&self.view, 0, bytemuck::cast_slice(&uniform));
        if !picture {
            if self.none.is_none() {
                self.none = Some(picture_group(
                    device,
                    &self.behind_layout,
                    &self.sampler,
                    &self.view,
                    white,
                ));
            }
            return;
        }
        let size = target.size();
        let format = target.format();
        if self
            .source
            .as_ref()
            .is_none_or(|s| s.texture.size() != size || s.texture.format() != format)
        {
            let stored = format.remove_srgb_suffix();
            let Some(texture) = crate::guarded::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("unscaled refraction crop"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[stored],
                },
            ) else {
                // Nothing to copy the picture to: the surfaces read the mid-grey one, as for a target that cannot be copied.
                self.source = None;
                if self.none.is_none() {
                    self.none = Some(picture_group(
                        device,
                        &self.behind_layout,
                        &self.sampler,
                        &self.view,
                        white,
                    ));
                }
                return;
            };
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(stored),
                ..Default::default()
            });
            self.source = Some(Source {
                group: picture_group(
                    device,
                    &self.behind_layout,
                    &self.sampler,
                    &self.view,
                    &view,
                ),
                texture,
            });
        }
    }

    /// Draw in batch and instance order, each surface over a copy of the picture as those before it left it. Surfaces that do
    /// not touch share a pass, and the last ones are left to the pass that goes on after them, with [`RefractionGpu::encode_last`]
    /// (T04-178): a pass over the whole picture costs a phone the way of all of it through the memory and back. Returns where
    /// these last ones begin.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        pass_desc: &wgpu::RenderPassDescriptor<'_>,
        camera: &wgpu::BindGroup,
        geometry: Geometry<'_>,
    ) -> usize {
        if !self.sees(target) {
            return 0;
        }
        let mut first = 0;
        loop {
            let row = first..first + apart(&self.draws[first..], self.mip);
            self.copy_behind(device, encoder, target, row.clone(), geometry);
            if row.end >= self.draws.len() {
                return row.start;
            }
            let stamp = crate::gpu_timer::stamp("refraction");
            let mut pass = Drawing::new(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
                ..pass_desc.clone()
            }));
            pass.set_bind_group(0, camera, &[]);
            first = row.end;
            self.encode_draws(&mut pass, target, row, geometry);
        }
    }

    /// The surfaces from `first` on, into a pass over the picture; the camera is bound.
    pub(super) fn encode_last(
        &self,
        pass: &mut Drawing<'_>,
        target: &wgpu::Texture,
        first: usize,
        geometry: Geometry<'_>,
    ) {
        self.encode_draws(pass, target, first..self.draws.len(), geometry);
    }

    /// Whether the surfaces can show `target`, or only the mid-grey picture.
    fn sees(&self, target: &wgpu::Texture) -> bool {
        self.source.is_some() && target.usage().contains(wgpu::TextureUsages::COPY_SRC)
    }

    fn encode_draws(
        &self,
        pass: &mut Drawing<'_>,
        target: &wgpu::Texture,
        row: Range<usize>,
        geometry: Geometry<'_>,
    ) {
        let sees = self.sees(target);
        for draw in &self.draws[row] {
            let picture = if sees {
                let size = draw.source.scratch_size(self.mip);
                self.scratch.get(&size).map(|s| &s.group)
            } else {
                self.none.as_ref()
            };
            // Without one the card has no room for it: the surface is left out.
            if let Some(picture) = picture {
                pass.set_bind_group(2, picture, &[]);
                self.encode_draw(pass, draw, geometry);
            }
        }
    }

    /// Copy the picture behind each surface of `row` into its scratch picture.
    fn copy_behind(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        row: Range<usize>,
        geometry: Geometry<'_>,
    ) {
        let Some(source) = &self.source else {
            return;
        };
        for draw in &self.draws[row] {
            let rect = draw.source;
            let size = rect.scratch_size(self.mip);
            if let std::collections::btree_map::Entry::Vacant(slot) = self.scratch.entry(size) {
                let Some(texture) = crate::guarded::texture(
                    device,
                    &wgpu::TextureDescriptor {
                        label: Some("scaled refraction crop"),
                        size: extent(size),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: self.scratch_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                ) else {
                    // This surface is left out; the next one may fit.
                    continue;
                };
                let view = texture.create_view(&Default::default());
                slot.insert(Scratch {
                    group: picture_group(
                        device,
                        &self.behind_layout,
                        &self.sampler,
                        &self.view,
                        &view,
                    ),
                    view,
                });
            }
            let scratch = &self.scratch[&size];
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: rect.x,
                        y: rect.y,
                        z: 0,
                    },
                    ..target.as_image_copy()
                },
                source.texture.as_image_copy(),
                extent((rect.width, rect.height)),
            );
            {
                let stamp = crate::gpu_timer::stamp("refraction");
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("stretch refraction crop"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scratch.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
                    ..Default::default()
                });
                pass.set_pipeline(&self.stretch);
                pass.set_bind_group(0, &source.group, &[]);
                let (instances, instance) = match draw.surface {
                    Surface::Batch { batch, instance } => {
                        (Some(&self.batches[batch].instances), instance)
                    }
                    Surface::Skinned(i) => {
                        let r = geometry.skinned[i].refraction.as_ref();
                        (r.map(|r| &r.instance), 0)
                    }
                };
                if let Some(instances) = instances {
                    pass.set_vertex_buffer(0, instances.slice(..));
                    pass.draw(0..3, instance..instance + 1);
                }
            }
        }
    }

    /// Draw one surface; the camera and the picture behind are bound.
    fn encode_draw(&self, pass: &mut Drawing<'_>, draw: &Draw, geometry: Geometry<'_>) {
        match draw.surface {
            Surface::Batch { batch, instance } => {
                let batch = &self.batches[batch];
                let mesh = &geometry.meshes[batch.mesh as usize];
                let Some(mask_uvs) = mesh.mask_uvs() else {
                    return;
                };
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(1, &batch.look.material, &[]);
                pass.set_vertex_buffer(0, mesh.place.vertices().slice(..));
                pass.set_vertex_buffer(1, batch.instances.slice(..));
                pass.set_vertex_buffer(2, mask_uvs);
                pass.set_index_buffer(mesh.place.indices().slice(..));
                pass.draw_indexed(mesh.place.range(), instance..instance + 1);
            }
            Surface::Skinned(i) => {
                let d = &geometry.skinned[i];
                let Some(r) = &d.refraction else {
                    return;
                };
                let mesh = &geometry.skinned_meshes[d.mesh as usize];
                pass.set_pipeline(&self.skinned_pipeline);
                pass.set_bind_group(1, &r.look.material, &[]);
                pass.set_bind_group(3, &d.palette_group, &[]);
                pass.set_vertex_buffer(0, d.vertices(mesh));
                pass.set_vertex_buffer(1, r.instance.slice(..));
                pass.set_vertex_buffer(2, mesh.second_uvs());
                pass.set_index_buffer(mesh.place.indices().slice(..));
                pass.draw_indexed(mesh.place.range(), 0..1);
            }
        }
    }
}

/// One placement's instance numbers, and the rectangle it is drawn with and its [`Draw::reach`] when it covers enough of the
/// screen.
fn placement(
    view_projection: Mat4,
    model: Mat4,
    bounds: Aabb,
    size: (u32, u32),
) -> ([f32; INSTANCE_FLOATS], Option<(SourceRect, [u32; 4])>) {
    let mut out = [0f32; INSTANCE_FLOATS];
    out[..16].copy_from_slice(&model.to_cols_array());
    let source =
        source_rect(view_projection * model, bounds, size).filter(|(s, _)| s.strength() > 0.0);
    if let Some((source, _)) = source {
        out[16] = source.strength();
        out[20..24].copy_from_slice(&source.normalized(size));
    }
    (out, source)
}

fn picture_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    camera_axes: &wgpu::Buffer,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("refraction picture"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: camera_axes.as_entire_binding(),
            },
        ],
    })
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SourceRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl SourceRect {
    fn strength(self) -> f32 {
        ((self.width as f32 * self.height as f32 - LEAST_PIXELS) / FULL_PIXELS).clamp(0.0, 1.0)
    }

    fn normalized(self, (width, height): (u32, u32)) -> [f32; 4] {
        let (w, h) = (width as f32, height as f32);
        [
            self.x as f32 / w,
            self.y as f32 / h,
            self.width as f32 / w,
            self.height as f32 / h,
        ]
    }

    fn scratch_size(self, mip: u32) -> (u32, u32) {
        let axis = |span: u32| {
            let power = 1 << (span.saturating_sub(1) | 1).ilog2();
            (power >> mip.min(3)).clamp(32, 1024)
        };
        (axis(self.width), axis(self.height))
    }
}

/// Truncate each projected corner to viewport pixels. If at least two fail the near clip test,
/// use the full viewport. A box entirely outside the near plane cannot reach the rasterizer. The second rectangle is the
/// [`Draw::reach`]: with one corner before the near plane the first one may leave a part of the box out.
fn source_rect(
    clip: Mat4,
    bounds: Aabb,
    (width, height): (u32, u32),
) -> Option<(SourceRect, [u32; 4])> {
    let (w, h) = (width as f32, height as f32);
    let mut discarded = 0;
    let (mut lo, mut hi) = ([width, height], [0, 0]);
    for i in 0..8 {
        let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
        let corner = Vec3::new(
            pick(1, bounds.min.x, bounds.max.x),
            pick(2, bounds.min.y, bounds.max.y),
            pick(4, bounds.min.z, bounds.max.z),
        );
        let p: Vec4 = clip * corner.extend(1.0);
        // The spec tests z >= -w in forward [-1, 1] clip depth. In the renderer's reverse [0, 1]
        // depth, the equivalent near plane is z <= w.
        if p.z > p.w || p.w <= 0.0 {
            discarded += 1;
            continue;
        }
        let x = (((p.x / p.w) * 0.5 + 0.5).clamp(0.0, 1.0) * w) as u32;
        let y = ((0.5 - (p.y / p.w) * 0.5).clamp(0.0, 1.0) * h) as u32;
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    if discarded == 8 {
        return None;
    }
    let all = [0, 0, width, height];
    if discarded >= 2 {
        let whole = SourceRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        return Some((whole, all));
    }
    let rect = SourceRect {
        x: lo[0],
        y: lo[1],
        width: hi[0] - lo[0],
        height: hi[1] - lo[1],
    };
    let reach = if discarded == 0 {
        [lo[0], lo[1], hi[0] + 1, hi[1] + 1]
    } else {
        all
    };
    Some((rect, reach))
}

/// The material uniform of `b` drawn with `frame`'s colour and bump tiling, on a target that is sRGB or not.
fn uniform_of(b: &RefractionLook, frame: &WaterFrame, srgb: bool) -> [f32; UNIFORM_FLOATS] {
    let mut u = [0f32; UNIFORM_FLOATS];
    u[0..4].copy_from_slice(&frame.colour);
    let [su, sv, ou, ov] = frame.bump;
    let bump = ShadeMaterial::mapping([su, sv], [ou, ov], 0.0);
    u[4..7].copy_from_slice(&bump[..3]);
    u[8..11].copy_from_slice(&bump[3..]);
    u[12..16].copy_from_slice(&b.mask.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t));
    u[16] = b.distortion.clamp(-2.0, 2.0);
    // A tenth of the ripple; the original draws without the bump map when that is below a thousandth.
    let ripple = 0.1 * b.ripple.clamp(-2.0, 2.0);
    u[17] = if b.bump.is_some() && ripple.abs() >= 0.001 {
        ripple
    } else {
        0.0
    };
    u[18] = if b.two_sided { -1.0 } else { 0.0 };
    u[19] = if srgb { 1.0 } else { 0.0 };
    u[20] = if b.mask.is_some() { 1.0 } else { 0.0 };
    u[21] = if b.two_sided { 0.0 } else { 1.0 };
    u
}

/// What is wrong with batch `i`, if anything.
fn batch_problem(i: usize, b: &RefractionBatch) -> Option<String> {
    let bounds = b.bounds.min.is_finite() && b.bounds.max.is_finite();
    if !b.look.is_valid() || !bounds || !b.instances.iter().all(Mat4::is_finite) {
        return Some(format!("refraction batch {i} has a non-finite number"));
    }
    None
}

impl WorldGpu {
    pub(crate) fn refraction_mip(&self) -> u32 {
        self.refraction.mip
    }

    pub(crate) fn view_distance(&self) -> f32 {
        self.view_distance
    }

    /// The view-distance option (a scale, 1.0 = today's picture): it scales the crumbs' draw distance and culls far skinned draws when below 1.
    pub(crate) fn set_view_distance(&mut self, scale: f32) {
        if scale.is_finite() {
            self.view_distance = scale.clamp(0.5, 2.0);
        }
    }

    pub(crate) fn set_refraction_mip(&mut self, mip: u32) {
        self.refraction.mip = mip.min(3);
    }

    /// Replace the level's refraction batches. Nothing changes if it returns an error.
    pub(crate) fn set_refraction(
        &mut self,
        device: &wgpu::Device,
        batches: Vec<RefractionBatch>,
    ) -> Result<(), RenderError> {
        let built = self.build_refraction(device, &batches)?;
        let refraction = &mut self.refraction;
        let count = built.len();
        refraction.batches.splice(..refraction.placed, built);
        refraction.placed = count;
        Ok(())
    }

    /// Replace the refraction batches of what flies about, drawn after the level's. Nothing changes if it returns an
    /// error.
    pub(crate) fn set_moving_refraction(
        &mut self,
        device: &wgpu::Device,
        batches: &[RefractionBatch],
    ) -> Result<(), RenderError> {
        let built = self.build_refraction(device, batches)?;
        let refraction = &mut self.refraction;
        refraction.batches.truncate(refraction.placed);
        refraction.batches.extend(built);
        Ok(())
    }

    /// The GPU objects of `batches` (none for one without a placement), or why one cannot be drawn.
    fn build_refraction(
        &self,
        device: &wgpu::Device,
        batches: &[RefractionBatch],
    ) -> Result<Vec<GpuRefraction>, RenderError> {
        let mut built = Vec::with_capacity(batches.len());
        for (i, b) in batches.iter().enumerate() {
            if let Some(problem) = batch_problem(i, b) {
                return Err(RenderError::World(problem));
            }
            let mesh = self.mesh_index(b.mesh)?;
            if !self.meshes[mesh as usize].masked {
                return Err(RenderError::World(format!(
                    "refraction batch {i}: the mesh has no mask coordinates"
                )));
            }
            let look = self.refraction_look(device, &b.look)?;
            if b.instances.is_empty() {
                continue;
            }
            let instances = device.noted_buffer(&wgpu::BufferDescriptor {
                label: Some("refraction instances"),
                size: (b.instances.len() * INSTANCE_FLOATS * 4) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            u32::try_from(b.instances.len())
                .map_err(|_| RenderError::World("too many instances".into()))?;
            built.push(GpuRefraction {
                lod: self.lod.batch_of(mesh, &b.instances),
                mesh,
                bounds: b.bounds,
                look,
                matrices: b.instances.clone(),
                instances,
            });
        }
        Ok(built)
    }

    /// The GPU objects of one look, or why it cannot be drawn.
    fn refraction_look(
        &self,
        device: &wgpu::Device,
        look: &RefractionLook,
    ) -> Result<GpuLook, RenderError> {
        let view = |t: Option<TextureHandle>| -> Result<&wgpu::TextureView, RenderError> {
            Ok(match t {
                Some(t) => &self.texture(t)?.view,
                None => &self.white,
            })
        };
        let bump = view(look.bump.map(|(t, _)| t))?;
        let mask = view(look.mask.map(|(t, _)| t))?;
        let params = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("refraction material"),
            contents: bytemuck::cast_slice(&uniform_of(look, &look.frame(), self.srgb)),
            usage: if look.animation.is_some() {
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST
            } else {
                wgpu::BufferUsages::UNIFORM
            },
        });
        let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("refraction material"),
            layout: &self.refraction.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&self.samplers[3]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(bump),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(mask),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        Ok(GpuLook {
            material,
            params,
            animated: look.animation.clone().map(|animation| {
                (
                    RefractionLook {
                        animation: None,
                        ..look.clone()
                    },
                    animation,
                )
            }),
        })
    }

    /// What a skinned draw with a refraction look keeps.
    pub(super) fn skinned_refraction(
        &self,
        device: &wgpu::Device,
        look: &RefractionLook,
    ) -> Result<GpuSkinnedRefraction, RenderError> {
        if !look.is_valid() {
            return Err(RenderError::World(
                "a refraction look with a non-finite number".into(),
            ));
        }
        Ok(GpuSkinnedRefraction {
            source: look.clone(),
            look: self.refraction_look(device, look)?,
            instance: device.noted_buffer(&wgpu::BufferDescriptor {
                label: Some("skinned refraction instance"),
                size: (INSTANCE_FLOATS * 4) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::material_animation::{
        GraphCurve, GraphKind, MaterialCurve, MaterialTrack, WaterTarget,
    };

    fn batch() -> RefractionBatch {
        let t = TextureHandle {
            index: 0,
            generation: 0,
        };
        RefractionBatch {
            mesh: MeshHandle {
                index: 0,
                generation: 0,
            },
            bounds: Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5)),
            look: RefractionLook {
                bump: Some((t, [2.0, 2.0, 0.0, 0.0])),
                mask: None,
                // `glass_01`'s.
                colour: [
                    0x4B as f32 / 255.0,
                    0x66 as f32 / 255.0,
                    0x90 as f32 / 255.0,
                    1.0,
                ],
                distortion: -1.0,
                ripple: 1.0,
                two_sided: false,
                animation: None,
            },
            instances: vec![Mat4::IDENTITY],
        }
    }

    #[test]
    fn the_uniform_holds_the_look() {
        let b = batch().look;
        let u = uniform_of(&b, &b.frame(), true);
        assert_eq!(&u[0..4], &b.colour);
        assert_eq!(&u[4..12], &[2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        assert_eq!(&u[16..21], &[-1.0, 0.1, 0.0, 1.0, 0.0]);
        let mut flat = batch().look;
        flat.bump = None;
        flat.two_sided = true;
        let u = uniform_of(&flat, &flat.frame(), false);
        assert_eq!(&u[17..20], &[0.0, -1.0, 0.0], "no bump map, no ripple");
    }

    #[test]
    fn a_modifier_scrolls_the_bump_map() {
        let mut b = batch().look;
        b.animation = Some(Arc::new(WaterAnimation {
            tracks: vec![MaterialTrack {
                target: WaterTarget::BumpOffset { axis: 1 },
                period: 4.0,
                curve: MaterialCurve::Graph(GraphCurve {
                    kind: GraphKind::Ramp,
                    stretch: [1.0, 1.0],
                    points: vec![[0.0, 0.0], [1.0, 1.0]],
                }),
            }],
        }));
        let mut frame = b.frame();
        b.animation.as_ref().unwrap().apply(1.0, &mut frame);
        let u = uniform_of(&b, &frame, true);
        assert_eq!(u[10], 0.25, "a quarter of the way on");
        assert!(b.is_valid());
    }

    #[test]
    fn a_small_placement_refracts_less_and_a_tiny_or_hidden_one_not_at_all() {
        let camera = Camera {
            position: Vec3::new(0.0, 0.0, 5.0),
            ..Camera::default()
        };
        let size = (1280, 720);
        let vp = camera.view_projection(1280.0 / 720.0);
        let bounds = Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5));
        let (near, _) = source_rect(vp, bounds, size).unwrap();
        assert_eq!(
            near.strength(),
            1.0,
            "a box filling much of the screen: {near:?}"
        );
        assert!(near.width > 64 && near.width < size.0, "{near:?}");
        let (far, _) = source_rect(
            vp * Mat4::from_translation(Vec3::new(0.0, 0.0, -400.0)),
            bounds,
            size,
        )
        .unwrap();
        assert_eq!(far.strength(), 0.0, "a few pixels: {far:?}");
        let behind_eye = vp * Mat4::from_translation(Vec3::new(0.0, 0.0, 20.0));
        assert_eq!(source_rect(behind_eye, bounds, size), None);
    }

    #[test]
    fn the_refraction_crop_stretches_each_axis_to_a_power_of_two() {
        let size = (1024, 512);
        let clip_corner = |x: f32, y: f32| Vec3::new(x / 512.0 - 1.0, 1.0 - y / 256.0, 0.5);
        let bounds = Aabb::new(clip_corner(100.75, 188.25), clip_corner(400.25, 60.75));
        let (crop, reach) = source_rect(Mat4::IDENTITY, bounds, size).unwrap();
        assert_eq!(reach, [100, 60, 401, 189], "with the pixels it ends in");
        assert_eq!(
            crop,
            SourceRect {
                x: 100,
                y: 60,
                width: 300,
                height: 128
            }
        );
        let [x, y, w, h] = crop.normalized(size);
        assert_eq!(
            [(250.0 / 1024.0 - x) / w, (124.0 / 512.0 - y) / h],
            [0.5, 0.5]
        );
        assert_eq!(crop.scratch_size(0), (256, 64));
        assert_eq!(crop.scratch_size(1), (128, 32));
        assert_eq!(crop.scratch_size(3), (32, 32));
        assert_eq!(
            SourceRect {
                width: 1,
                height: 1,
                ..crop
            }
            .scratch_size(0),
            (32, 32)
        );
    }

    /// T04-178: a row ends before the first surface that sees one of the row, or needs the scratch picture of one.
    #[test]
    fn surfaces_that_do_not_touch_share_a_pass() {
        let draw = |x: u32, y: u32, width: u32, height: u32| Draw {
            surface: Surface::Skinned(0),
            source: SourceRect {
                x,
                y,
                width,
                height,
            },
            reach: [x, y, x + width + 1, y + height + 1],
        };
        let (left, right) = (draw(10, 10, 100, 40), draw(200, 10, 300, 40));
        let over_both = draw(50, 0, 300, 300);
        assert_eq!(apart(&[left], 0), 1);
        assert_eq!(apart(&[left, right], 0), 2);
        assert_eq!(apart(&[left, right, over_both], 0), 2);
        assert_eq!(apart(&[over_both, left, right], 0), 1);
        assert_eq!(apart(&[left, draw(300, 10, 101, 41)], 0), 1, "one size");
        assert_eq!(apart(&[left, draw(110, 10, 300, 40)], 0), 1, "a pixel");
        assert_eq!(apart(&[left, draw(111, 10, 300, 40)], 0), 2);
        let before_the_eye = Draw {
            reach: [0, 0, 1280, 720],
            ..left
        };
        assert_eq!(apart(&[before_the_eye, right], 0), 1);
        assert_eq!(apart(&[], 0), 0);
    }

    #[test]
    fn two_corners_before_the_near_plane_use_the_whole_viewport() {
        let size = (1920, 1080);
        let view_projection = Camera::default().view_projection(1920.0 / 1080.0);
        // Rotate a cube to place the two corners along its nearest vertical edge before the near plane.
        let model = Mat4::from_translation(Vec3::new(0.0, 0.0, -0.2))
            * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let bounds = Aabb::new(Vec3::splat(-0.1), Vec3::splat(0.1));
        let (crop, reach) = source_rect(view_projection * model, bounds, size).unwrap();
        assert_eq!(reach, [0, 0, 1920, 1080]);
        assert_eq!(
            crop,
            SourceRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(crop.scratch_size(0), (1024, 1024));
    }

    #[test]
    fn a_batch_needs_finite_numbers() {
        assert_eq!(batch_problem(0, &batch()), None);
        let mut b = batch();
        b.look.distortion = f32::NAN;
        assert!(batch_problem(0, &b).is_some());
    }
}
