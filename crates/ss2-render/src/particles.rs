//! The particle pass (roadmap T04-013; the blended half of T04-016b): the quads of a
//! [`ParticleFrame`](ss2_render_api::particles::ParticleFrame), drawn inside the world's render pass after the opaque
//! world (static and skinned), **depth-tested against it and never writing depth**, each batch with the blend state of
//! its [`ParticleBlend`] (the engine's blend table, one pipeline per mode) and its texture. The frame arrives already in
//! drawing order (the producer sorts its emitters back to front with [`ss2_render_api::transparency::sort_draws`]);
//! this pass keeps that order.
//!
//! Owned by the world pass (`WorldGpu`) so it shares the world's depth buffer and textures; the vertices are written
//! into one buffer that grows by doubling and is reused frame after frame.

use std::collections::BTreeMap;
use std::ops::Range;

use ss2_core::math::Mat4;
use ss2_render_api::particles::{ParticleBlend, ParticleFactor, ParticleVertex};

use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;
use crate::world::{DEPTH_FORMAT, fog_neutral, multisample};

/// The wgpu blend factor of a particle blend factor.
pub(crate) fn wgpu_factor(f: ParticleFactor) -> wgpu::BlendFactor {
    match f {
        ParticleFactor::Zero => wgpu::BlendFactor::Zero,
        ParticleFactor::One => wgpu::BlendFactor::One,
        ParticleFactor::SrcColor => wgpu::BlendFactor::Src,
        ParticleFactor::OneMinusSrcColor => wgpu::BlendFactor::OneMinusSrc,
        ParticleFactor::DstColor => wgpu::BlendFactor::Dst,
        ParticleFactor::OneMinusDstColor => wgpu::BlendFactor::OneMinusDst,
        ParticleFactor::SrcAlpha => wgpu::BlendFactor::SrcAlpha,
        ParticleFactor::OneMinusSrcAlpha => wgpu::BlendFactor::OneMinusSrcAlpha,
    }
}

/// The pipeline blend state of `mode` (`None`: no blending). Colour and alpha use the same factors, as the engine's
/// single blend function does.
pub(crate) fn blend_state(mode: ParticleBlend) -> Option<wgpu::BlendState> {
    let (src, dst) = mode.factors()?;
    let component = wgpu::BlendComponent {
        src_factor: wgpu_factor(src),
        dst_factor: wgpu_factor(dst),
        operation: wgpu::BlendOperation::Add,
    };
    Some(wgpu::BlendState {
        color: component,
        alpha: component,
    })
}

/// The wgpu blend state of a [`ss2_render_api::transparency::BlendMode`] (T04-016b: the draw sort's modes mapped to
/// pipeline state one to one; `None` for the modes that do not blend).
pub fn transparency_blend_state(
    mode: ss2_render_api::transparency::BlendMode,
) -> Option<wgpu::BlendState> {
    use ss2_render_api::transparency::Factor;
    let f = |f: Factor| match f {
        Factor::Zero => wgpu::BlendFactor::Zero,
        Factor::One => wgpu::BlendFactor::One,
        Factor::SrcAlpha => wgpu::BlendFactor::SrcAlpha,
        Factor::OneMinusSrcAlpha => wgpu::BlendFactor::OneMinusSrcAlpha,
    };
    let factors = mode.factors()?;
    let component = wgpu::BlendComponent {
        src_factor: f(factors.src),
        dst_factor: f(factors.dst),
        operation: wgpu::BlendOperation::Add,
    };
    Some(wgpu::BlendState {
        color: component,
        alpha: component,
    })
}

/// The floats of the pass's camera uniform (`Camera` in `particles.wgsl`).
const CAMERA_FLOATS: usize = 36;

struct GpuParticleDraw {
    pipeline: usize,
    group: (u32, bool),
    vertices: Range<u32>,
}

/// One run of [`ParticlesGpu::set`]: the texture's index and view, the blend, whether the texture repeats, the vertices.
pub(crate) type Run<'a> = (
    Option<u32>,
    &'a wgpu::TextureView,
    ParticleBlend,
    bool,
    Range<u32>,
);

/// The camera uniform of a list of particles, and its bind group.
fn camera_of(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.noted_buffer(&wgpu::BufferDescriptor {
        label: Some("particles camera"),
        size: (CAMERA_FLOATS * 4) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("particles camera"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (buffer, group)
}

/// The GPU side of the particle pass.
pub(crate) struct ParticlesGpu {
    camera_buffer: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    camera_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    /// Holds the edge outside 0 to 1, and repeats.
    samplers: [wgpu::Sampler; 2],
    /// One per [`ParticleBlend::ALL`] entry, in that order.
    pipelines: Vec<wgpu::RenderPipeline>,
    vertices: Option<wgpu::Buffer>,
    /// Bind groups by texture index (`u32::MAX`: the white texture) and whether it repeats, kept while the world's textures live.
    groups: BTreeMap<(u32, bool), wgpu::BindGroup>,
    draws: Vec<GpuParticleDraw>,
    srgb: bool,
}

impl ParticlesGpu {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "particles.wgsl",
                include_str!("particles.wgsl"),
            )),
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles camera layout"),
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
        let (camera_buffer, camera_group) = camera_of(device, &camera_layout);
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles texture layout"),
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
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<ParticleVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })];
        let pipelines = ParticleBlend::ALL
            .iter()
            .map(|&mode| {
                let blend = blend_state(mode);
                let towards = [("FOG_TOWARDS", f64::from(fog_neutral(mode)))];
                device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
                    label: Some("particles"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(if blend.is_some() {
                            "fs_main"
                        } else {
                            "fs_cutout"
                        }),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &towards,
                            ..Default::default()
                        },
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
                            // The target's alpha stays the world's (opaque): a captured frame is not made
                            // see-through where smoke is.
                            write_mask: wgpu::ColorWrites::COLOR,
                        })],
                    }),
                    // Quads are seen from both sides (a trail or an oriented square can face away).
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(false),
                        // Reverse-Z: a fragment at least as close as the world there passes.
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: multisample(samples, false),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .collect();
        let samplers = [wgpu::AddressMode::ClampToEdge, wgpu::AddressMode::Repeat].map(|address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("particles sampler"),
                address_mode_u: address,
                address_mode_v: address,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        });
        Self {
            camera_buffer,
            camera_group,
            camera_layout,
            texture_layout,
            samplers,
            pipelines,
            vertices: None,
            groups: BTreeMap::new(),
            draws: Vec::new(),
            srgb: format.is_srgb(),
        }
    }

    /// Another list of particles seen by a camera of its own, drawn with the same pipelines.
    pub(crate) fn another(&self, device: &wgpu::Device) -> Self {
        let (camera_buffer, camera_group) = camera_of(device, &self.camera_layout);
        Self {
            camera_buffer,
            camera_group,
            camera_layout: self.camera_layout.clone(),
            texture_layout: self.texture_layout.clone(),
            samplers: self.samplers.clone(),
            pipelines: self.pipelines.clone(),
            vertices: None,
            groups: BTreeMap::new(),
            draws: Vec::new(),
            srgb: self.srgb,
        }
    }

    /// Forget every bind group and draw (the world's textures went).
    pub(crate) fn clear(&mut self) {
        self.groups.clear();
        self.draws.clear();
    }

    /// Write this frame's view-projection matrix and `fog`: the world camera's view direction, eye, fog colour and
    /// strength, and fog range (four numbers each, as `world.wgsl` has them); all zero is no fog.
    pub(crate) fn update_camera(
        &self,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        fog: &[f32; 16],
    ) {
        let mut u = [0f32; CAMERA_FLOATS];
        u[..16].copy_from_slice(&view_projection.to_cols_array());
        u[16] = if self.srgb { 1.0 } else { 0.0 };
        u[20..].copy_from_slice(fog);
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::cast_slice(&u));
    }

    /// Replace what is drawn: `vertices`, cut into `batches` (texture index into the world's textures or `None` for
    /// white, the texture's view, the blend mode, whether the texture repeats, the vertex range). The caller has checked the handles.
    pub(crate) fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[ParticleVertex],
        batches: &[Run<'_>],
    ) {
        self.draws.clear();
        if vertices.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(vertices);
        let size = bytes.len() as u64;
        if self.vertices.as_ref().is_none_or(|b| b.size() < size) {
            let capacity = size.next_power_of_two().max(64 * 1024);
            // T04-157: a card without room for more particles draws none this frame (and is asked again the next).
            self.vertices = crate::guarded::buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("particle vertices"),
                    size: capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        }
        let Some(buffer) = self.vertices.as_ref() else {
            return;
        };
        queue.write_buffer(buffer, 0, bytes);
        let count = vertices.len() as u32;
        for (texture, view, blend, tiled, range) in batches {
            let range = range.start.min(count)..range.end.min(count);
            if range.is_empty() {
                continue;
            }
            let key = (texture.unwrap_or(u32::MAX), *tiled);
            if !self.groups.contains_key(&key) {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("particle texture"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(
                                &self.samplers[usize::from(*tiled)],
                            ),
                        },
                    ],
                });
                self.groups.insert(key, group);
            }
            let pipeline = ParticleBlend::ALL
                .iter()
                .position(|m| m == blend)
                .unwrap_or(1);
            self.draws.push(GpuParticleDraw {
                pipeline,
                group: key,
                vertices: range,
            });
        }
    }

    /// Draw the quads set by [`ParticlesGpu::set`] into `pass`, in order.
    pub(crate) fn encode(&self, pass: &mut Drawing<'_>) {
        let Some(buffer) = &self.vertices else {
            return;
        };
        if self.draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        let mut current = usize::MAX;
        for d in &self.draws {
            if d.pipeline != current {
                pass.set_pipeline(&self.pipelines[d.pipeline]);
                current = d.pipeline;
            }
            pass.set_bind_group(1, &self.groups[&d.group], &[]);
            pass.draw(d.vertices.clone(), 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::transparency::BlendMode;

    #[test]
    fn the_engine_blend_table_becomes_wgpu_state() {
        let add = blend_state(ParticleBlend::Additive).unwrap();
        assert_eq!(add.color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(add.color.dst_factor, wgpu::BlendFactor::One);
        let alpha = blend_state(ParticleBlend::Alpha).unwrap();
        assert_eq!(alpha.color, wgpu::BlendState::ALPHA_BLENDING.color);
        let darken = blend_state(ParticleBlend::Darken).unwrap();
        assert_eq!(darken.color.dst_factor, wgpu::BlendFactor::OneMinusSrc);
        assert!(blend_state(ParticleBlend::Opaque).is_none());
        assert_eq!(
            transparency_blend_state(BlendMode::Alpha).unwrap().color,
            wgpu::BlendState::ALPHA_BLENDING.color
        );
        assert_eq!(
            transparency_blend_state(BlendMode::Premultiplied)
                .unwrap()
                .color,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING.color
        );
        assert!(transparency_blend_state(BlendMode::Opaque).is_none());
        let add = transparency_blend_state(BlendMode::Additive).unwrap();
        assert_eq!(
            (add.color.src_factor, add.color.dst_factor),
            (wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::One)
        );
    }
}
