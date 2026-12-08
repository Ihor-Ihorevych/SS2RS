//! Refraction (RFC 0013 amendment 25, T04-078): glass and other refracting surfaces, drawn after the opaque world and
//! the water, as the game's refraction material does them. The picture drawn so far is copied, and each surface reads
//! it where its normal (as the eye sees it) and a tiled bump map bend it, times its colour and shade mask
//! (`docs/re/mtr.md`, "Refraction"). Like the original, a placement that covers little of the screen refracts less, and
//! one covering less than 1024 pixels is not drawn. The material's modifiers (a scrolling bump map, a pulsing colour)
//! run every frame at the animation clock.

use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3, Vec4};
use ss2_render_api::material_animation::{WaterAnimation, WaterFrame};
use ss2_render_api::scene_data::ShadeMaterial;
use ss2_render_api::{Aabb, Camera};
use wgpu::util::DeviceExt;

use super::{DEPTH_FORMAT, GpuMesh, MeshHandle, TextureHandle, WorldGpu};
use crate::context::RenderError;

/// A refracting surface drawn at many places ([`crate::Renderer::set_refraction`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RefractionBatch {
    /// What to draw: a mesh made with [`crate::Renderer::create_layered_mesh`] (its second coordinates are the
    /// mask's).
    pub mesh: MeshHandle,
    /// The box around the mesh in its own space: how much of the screen a placement covers.
    pub bounds: Aabb,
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
    /// Model-to-world matrices.
    pub instances: Vec<Mat4>,
}

impl RefractionBatch {
    /// The numbers its modifiers change, as given (only the colour and the bump map's tiling are used).
    fn frame(&self) -> WaterFrame {
        WaterFrame {
            colour: self.colour,
            waves: [[0.0; 4]; 4],
            bump: self.bump.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t),
            bump_rotation: 0.0,
        }
    }
}

struct GpuRefraction {
    mesh: u32,
    bounds: Aabb,
    material: wgpu::BindGroup,
    params: wgpu::Buffer,
    /// The batch as given, without its instances, when its modifiers rewrite the uniform every frame.
    animated: Option<(RefractionBatch, Arc<WaterAnimation>)>,
    matrices: Vec<Mat4>,
    /// Each placement's matrix and its screen numbers, rewritten every frame.
    instances: wgpu::Buffer,
}

/// The copy of the picture drawn so far, and what reads it.
struct Behind {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
    size: (u32, u32),
    format: wgpu::TextureFormat,
}

/// The refraction pipeline, its batches and the copy of the picture behind them.
pub(super) struct RefractionGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    behind_layout: wgpu::BindGroupLayout,
    view: wgpu::Buffer,
    batches: Vec<GpuRefraction>,
    behind: Option<Behind>,
    /// Read in place of the picture when the target cannot be copied.
    none: Option<wgpu::BindGroup>,
    /// The format the world is drawn in: the copy is read as it (a target may be stored in another, sRGB or not).
    format: wgpu::TextureFormat,
    /// Whether a placement is big enough on the screen this frame to be drawn; without one the picture is not copied.
    shown: bool,
}

/// Floats of the material uniform (6 vectors, `refraction.wgsl`'s `Refraction`).
const UNIFORM_FLOATS: usize = 24;
/// Floats of one placement: its matrix and its screen numbers.
const INSTANCE_FLOATS: usize = 20;

/// The fewest pixels a placement's box must cover to be drawn, and how many more give the full strength (the
/// original's).
const LEAST_PIXELS: f32 = 1024.0;
const FULL_PIXELS: f32 = 4096.0;

impl RefractionGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("refraction"),
            source: wgpu::ShaderSource::Wgsl(include_str!("refraction.wgsl").into()),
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
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4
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
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("refraction"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_refraction"),
                compilation_options: Default::default(),
                buffers: &buffers,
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
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("refraction view"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            behind_layout,
            view,
            batches: Vec::new(),
            behind: None,
            none: None,
            format,
            shown: false,
        }
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
        self.shown = false;
    }

    /// Whether anything refracts this frame (as [`RefractionGpu::update`] found): only then is the picture copied.
    pub(super) fn is_empty(&self) -> bool {
        !self.shown
    }

    /// Rewrite every batch's placements for `camera` on a `size` target (their screen numbers) and the uniforms whose
    /// modifiers run, at `time` seconds of the animation clock.
    pub(super) fn update(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        size: (u32, u32),
        time: f64,
        srgb: bool,
    ) {
        self.shown = false;
        if self.batches.is_empty() {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_projection = camera.view_projection(aspect);
        let mut shown = false;
        for b in &self.batches {
            if let Some((look, animation)) = &b.animated {
                let mut frame = look.frame();
                animation.apply(time, &mut frame);
                queue.write_buffer(
                    &b.params,
                    0,
                    bytemuck::cast_slice(&uniform_of(look, &frame, srgb)),
                );
            }
            let data: Vec<f32> = b
                .matrices
                .iter()
                .flat_map(|m| {
                    let [s, w, h] = screen_numbers(view_projection * *m, b.bounds, size);
                    shown |= s > 0.0;
                    let mut out = [0f32; INSTANCE_FLOATS];
                    out[..16].copy_from_slice(&m.to_cols_array());
                    out[16..19].copy_from_slice(&[s, w, h]);
                    out
                })
                .collect();
            queue.write_buffer(&b.instances, 0, bytemuck::cast_slice(&data));
        }
        self.shown = shown;
    }

    /// Make sure there is a copy of a `size` picture of `format` to read, and point the pipeline's last bind group at
    /// it; with `copyable` false (the target cannot be copied), at nothing: mid grey stands in. Returns the texture to
    /// copy the picture into, if any.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        sampler: &wgpu::Sampler,
        white: &wgpu::TextureView,
        target: Option<(&wgpu::Texture, (u32, u32))>,
    ) -> Option<&wgpu::Texture> {
        let picture = target.is_some();
        let mut uniform = [0f32; 8];
        uniform[..3].copy_from_slice(&camera.right().to_array());
        uniform[3] = if picture { 1.0 } else { 0.0 };
        uniform[4..7].copy_from_slice(&camera.up().to_array());
        queue.write_buffer(&self.view, 0, bytemuck::cast_slice(&uniform));
        let group = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("refraction picture"),
                layout: &self.behind_layout,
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
                        resource: self.view.as_entire_binding(),
                    },
                ],
            })
        };
        let Some((source, size)) = target else {
            if self.none.is_none() {
                self.none = Some(group(white));
            }
            return None;
        };
        let format = source.format();
        if self
            .behind
            .as_ref()
            .is_none_or(|b| b.size != size || b.format != format)
        {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("refraction picture"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[self.format],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.format),
                ..Default::default()
            });
            self.behind = Some(Behind {
                group: group(&view),
                texture,
                size,
                format,
            });
        }
        self.behind.as_ref().map(|b| &b.texture)
    }

    /// Draw the batches, reading the copy made since [`RefractionGpu::prepare`] (or mid grey). The camera bind group
    /// must be set on `pass` already.
    pub(super) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, meshes: &[GpuMesh], copied: bool) {
        let picture = if copied {
            self.behind.as_ref().map(|b| &b.group)
        } else {
            self.none.as_ref()
        };
        let Some(picture) = picture else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(2, picture, &[]);
        for b in &self.batches {
            let mesh = &meshes[b.mesh as usize];
            let Some(mask_uvs) = &mesh.mask_uvs else {
                continue;
            };
            pass.set_bind_group(1, &b.material, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, b.instances.slice(..));
            pass.set_vertex_buffer(2, mask_uvs.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..b.matrices.len() as u32);
        }
    }
}

/// A placement's strength for its size on the screen and the share of the screen's width and height its box covers,
/// from the box's corners through `clip` (its model-view-projection) on a `size` target. As the original: the box's
/// corners in front of the eye span a rectangle on the screen; with two or more behind the eye the whole screen is
/// taken; the strength is the rectangle's pixels less 1024 over 4096, at most 1 (0: not drawn).
fn screen_numbers(clip: Mat4, bounds: Aabb, size: (u32, u32)) -> [f32; 3] {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let mut behind = 0;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for i in 0..8 {
        let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
        let corner = Vec3::new(
            pick(1, bounds.min.x, bounds.max.x),
            pick(2, bounds.min.y, bounds.max.y),
            pick(4, bounds.min.z, bounds.max.z),
        );
        let p: Vec4 = clip * corner.extend(1.0);
        if p.w <= 1e-6 {
            behind += 1;
            continue;
        }
        let x = ((p.x / p.w) * 0.5 + 0.5).clamp(0.0, 1.0) * w;
        let y = (0.5 - (p.y / p.w) * 0.5).clamp(0.0, 1.0) * h;
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    if behind == 8 {
        return [0.0, 0.0, 0.0];
    }
    let (rw, rh) = if behind >= 2 || lo[0] > hi[0] {
        (w, h)
    } else {
        ((hi[0] - lo[0]).floor(), (hi[1] - lo[1]).floor())
    };
    let strength = ((rw * rh - LEAST_PIXELS).min(FULL_PIXELS) / FULL_PIXELS).max(0.0);
    [strength, rw / w, rh / h]
}

/// The material uniform of `b` drawn with `frame`'s colour and bump tiling, on a target that is sRGB or not.
fn uniform_of(b: &RefractionBatch, frame: &WaterFrame, srgb: bool) -> [f32; UNIFORM_FLOATS] {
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
    u
}

/// What is wrong with batch `i`, if anything.
fn batch_problem(i: usize, b: &RefractionBatch) -> Option<String> {
    let numbers = b
        .colour
        .iter()
        .chain(b.bump.iter().flat_map(|(_, t)| t))
        .chain(b.mask.iter().flat_map(|(_, t)| t))
        .chain([&b.distortion, &b.ripple])
        .all(|c| c.is_finite());
    let bounds = b.bounds.min.is_finite() && b.bounds.max.is_finite();
    if !numbers
        || !bounds
        || !b.instances.iter().all(Mat4::is_finite)
        || b.animation.as_ref().is_some_and(|a| !a.is_valid())
    {
        return Some(format!("refraction batch {i} has a non-finite number"));
    }
    None
}

impl WorldGpu {
    /// Replace the refraction batches drawn. Nothing changes if it returns an error.
    pub(crate) fn set_refraction(
        &mut self,
        device: &wgpu::Device,
        batches: Vec<RefractionBatch>,
    ) -> Result<(), RenderError> {
        let mut built = Vec::with_capacity(batches.len());
        for (i, b) in batches.iter().enumerate() {
            if let Some(problem) = batch_problem(i, b) {
                return Err(RenderError::World(problem));
            }
            let mesh = self.mesh_index(b.mesh)?;
            if self.meshes[mesh as usize].mask_uvs.is_none() {
                return Err(RenderError::World(format!(
                    "refraction batch {i}: the mesh has no mask coordinates"
                )));
            }
            let view = |t: Option<TextureHandle>| -> Result<&wgpu::TextureView, RenderError> {
                Ok(match t {
                    Some(t) => &self.texture(t)?.view,
                    None => &self.white,
                })
            };
            let bump = view(b.bump.map(|(t, _)| t))?;
            let mask = view(b.mask.map(|(t, _)| t))?;
            if b.instances.is_empty() {
                continue;
            }
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("refraction material"),
                contents: bytemuck::cast_slice(&uniform_of(b, &b.frame(), self.srgb)),
                usage: if b.animation.is_some() {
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
            let instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("refraction instances"),
                size: (b.instances.len() * INSTANCE_FLOATS * 4) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let animated = b.animation.clone().map(|animation| {
                (
                    RefractionBatch {
                        instances: Vec::new(),
                        animation: None,
                        ..b.clone()
                    },
                    animation,
                )
            });
            u32::try_from(b.instances.len())
                .map_err(|_| RenderError::World("too many instances".into()))?;
            built.push(GpuRefraction {
                mesh,
                bounds: b.bounds,
                material,
                params,
                animated,
                matrices: b.instances.clone(),
                instances,
            });
        }
        self.refraction.batches = built;
        Ok(())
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
            instances: vec![Mat4::IDENTITY],
        }
    }

    #[test]
    fn the_uniform_holds_the_look() {
        let b = batch();
        let u = uniform_of(&b, &b.frame(), true);
        assert_eq!(&u[0..4], &b.colour);
        assert_eq!(&u[4..12], &[2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        assert_eq!(&u[16..21], &[-1.0, 0.1, 0.0, 1.0, 0.0]);
        let mut flat = batch();
        flat.bump = None;
        flat.two_sided = true;
        let u = uniform_of(&flat, &flat.frame(), false);
        assert_eq!(&u[17..20], &[0.0, -1.0, 0.0], "no bump map, no ripple");
    }

    #[test]
    fn a_modifier_scrolls_the_bump_map() {
        let mut b = batch();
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
        assert_eq!(batch_problem(0, &b), None);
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
        let near = screen_numbers(vp, bounds, size);
        assert_eq!(near[0], 1.0, "a box filling much of the screen: {near:?}");
        assert!(near[1] > 0.05 && near[1] < 1.0, "{near:?}");
        let far = screen_numbers(
            vp * Mat4::from_translation(Vec3::new(0.0, 0.0, -400.0)),
            bounds,
            size,
        );
        assert_eq!(far[0], 0.0, "a few pixels: {far:?}");
        let behind = screen_numbers(vp * Mat4::from_scale(Vec3::splat(100.0)), bounds, size);
        assert_eq!(
            behind,
            [1.0, 1.0, 1.0],
            "the eye inside the box: the whole screen"
        );
        let back = screen_numbers(
            vp * Mat4::from_translation(Vec3::new(0.0, 0.0, 20.0)),
            bounds,
            size,
        );
        assert_eq!(back[0], 0.0, "wholly behind the eye: not drawn");
    }

    #[test]
    fn a_batch_needs_finite_numbers() {
        assert_eq!(batch_problem(0, &batch()), None);
        let mut b = batch();
        b.distortion = f32::NAN;
        assert!(batch_problem(0, &b).is_some());
    }
}
