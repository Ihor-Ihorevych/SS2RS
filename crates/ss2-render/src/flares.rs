//! The flare pass (roadmap T04-089): the level's lens flares and lamp glows ([`ss2_render_api::flares`]) as additive
//! screen-space quads after the world, faded by how much of their source the world's depth buffer hides, and the
//! screen glare of looking into one. The CPU places each flare for the frame's camera; the occlusion test is the
//! vertex shader's, so it costs no read-back and no frame of delay.

use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

use std::collections::BTreeMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::flares::{Flare, FlareView, part_color, rgb};

/// The shader's flag for the screen glare's instance.
const GLARE: u32 = 256;

/// One quad (`flares.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Instance {
    source: [f32; 4],
    shape: [f32; 3],
    flags: u32,
    turn: [f32; 3],
    colour: [f32; 3],
}

/// The level's flares and what the frame draws of them.
pub(crate) struct FlaresGpu {
    screen: wgpu::Buffer,
    screen_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Tells whether the world's depth buffer hides a point.
    depth_probe: wgpu::Sampler,
    flare_pipeline: wgpu::RenderPipeline,
    glare_pipeline: wgpu::RenderPipeline,
    /// The flares, their parts' textures as indices into the world's textures.
    flares: Vec<Flare<u32>>,
    groups: BTreeMap<u32, wgpu::BindGroup>,
    instances: Option<wgpu::Buffer>,
    /// This frame's runs of part instances with one texture.
    draws: Vec<(u32, Range<u32>)>,
    /// This frame's glare instances.
    glares: Range<u32>,
    srgb: bool,
}

/// The flares' shader as the device gets it: with the world's depth buffer read as a multisampled texture when the world's
/// targets are (the one shader the renderer edits before use; `shader_validation_tests` checks both forms). Such a texture
/// cannot be sampled, so its sample 0 is read; OpenGL can do neither, and never multisamples (`gpu::msaa_offered`).
pub(crate) fn wgsl(multisampled: bool) -> String {
    let source = crate::shader_source::get("flares.wgsl", include_str!("flares.wgsl"));
    if multisampled {
        source
            .replace("texture_depth_2d", "texture_depth_multisampled_2d")
            .replace(
                "textureSampleCompareLevel(world_depth, depth_probe, uv, z) > 0.5",
                "textureLoad(world_depth, vec2<i32>(p), 0) <= z",
            )
    } else {
        source.into_owned()
    }
}

impl FlaresGpu {
    /// `samples` is the sample count of the world's targets: the flares are drawn into them (so they resolve with
    /// the rest) and read the world's depth buffer sample 0, while the screen glare, drawn over the finished frame,
    /// always has one sample.
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let multisampled = samples > 1;
        let source = wgsl(multisampled);
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("flares"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let screen = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("flares screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flares screen layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flares texture layout"),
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
            label: Some("flares layout"),
            bind_group_layouts: &[Some(&screen_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let glare_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flare glare layout"),
            bind_group_layouts: &[Some(&screen_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x3, 2 => Uint32, 3 => Float32x3, 4 => Float32x3
        ];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes,
        })];
        let pipeline = |layout: &wgpu::PipelineLayout,
                        fragment: &str,
                        blend: wgpu::BlendState,
                        samples: u32| {
            device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
                label: Some("flares"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: crate::world::multisample(samples, false),
                multiview_mask: None,
                cache: None,
            })
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let flare_pipeline = pipeline(
            &layout,
            "fs_flare",
            wgpu::BlendState {
                color: add,
                alpha: add,
            },
            samples,
        );
        let glare_pipeline = pipeline(
            &glare_layout,
            "fs_glare",
            wgpu::BlendState::ALPHA_BLENDING,
            1,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("flares sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let depth_probe = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("flares depth probe"),
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..Default::default()
        });
        Self {
            screen,
            depth_probe,
            screen_layout,
            texture_layout,
            sampler,
            flare_pipeline,
            glare_pipeline,
            flares: Vec::new(),
            groups: BTreeMap::new(),
            instances: None,
            draws: Vec::new(),
            glares: 0..0,
            srgb: format.is_srgb(),
        }
    }

    /// Whether there is anything to draw, so the world's depth must be kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.flares.is_empty()
    }

    /// Forget every flare (the world's textures went).
    pub(crate) fn clear(&mut self) {
        self.flares.clear();
        self.groups.clear();
        self.draws.clear();
        self.glares = 0..0;
    }

    /// Replace the flares. `view` gives a world texture's view; the caller has checked the indices.
    pub(crate) fn set<'a>(
        &mut self,
        device: &wgpu::Device,
        flares: Vec<Flare<u32>>,
        view: impl Fn(u32) -> &'a wgpu::TextureView,
    ) {
        self.clear();
        for part in flares.iter().flat_map(|f| &f.parts) {
            self.groups.entry(part.texture).or_insert_with(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("flare texture"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view(part.texture)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            });
        }
        self.flares = flares;
    }

    /// Place the frame's quads as `camera` sees them on a `size`-pixel target.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        world: Mat4,
        size: (u32, u32),
        drawn: impl Fn(Vec3) -> bool,
    ) {
        self.draws.clear();
        self.glares = 0..0;
        if self.flares.is_empty() {
            return;
        }
        let (width, height) = (size.0 as f32, size.1 as f32);
        let screen = [width, height, if self.srgb { 1.0 } else { 0.0 }, 0.0];
        queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&screen));
        let mut instances = Vec::new();
        let mut glares = Vec::new();
        for flare in &self.flares {
            // A background flare is part of the sky and in no vis group.
            if !flare.background && !drawn(flare.position) {
                continue;
            }
            let Some(v) = FlareView::new(flare, camera, width, height) else {
                continue;
            };
            // A sun stands before the sky's own models and behind everything of the world.
            let depth = if flare.background {
                crate::world::sky_scene::SKY_DEPTH
            } else {
                // As the world's depth is written, which a haze's far plane changes (T04-192). Past that plane is as far as its end.
                let at = world * flare.position.extend(1.0);
                (at.z / at.w).max(0.0)
            };
            let source = [v.ndc.x, v.ndc.y, depth, v.probe];
            for part in &flare.parts {
                let strength = v.fade(flare, part);
                // Gone with distance: nothing that fades would show.
                if strength <= 0.0 && part.flags & 3 != 0 {
                    continue;
                }
                let (sin, cos) = v.angle(part).sin_cos();
                let at = instances.len() as u32;
                instances.push(Instance {
                    source,
                    shape: [part.offset, part.size * width, part.aspect.max(0.01)],
                    flags: part.flags & !GLARE,
                    turn: [cos, sin, strength],
                    colour: part_color(flare.color, part),
                });
                match self.draws.last_mut() {
                    Some((texture, range)) if *texture == part.texture => range.end = at + 1,
                    _ => self.draws.push((part.texture, at..at + 1)),
                }
            }
            let glare = v.glare(flare);
            if glare > 0.0 {
                glares.push(Instance {
                    source,
                    shape: [0.0, 0.0, 1.0],
                    flags: GLARE,
                    turn: [1.0, 0.0, glare],
                    colour: rgb(flare.color),
                });
            }
        }
        let start = instances.len() as u32;
        self.glares = start..start + glares.len() as u32;
        instances.append(&mut glares);
        if instances.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&instances);
        let length = bytes.len() as u64;
        if self.instances.as_ref().is_none_or(|b| b.size() < length) {
            self.instances = Some(device.noted_buffer(&wgpu::BufferDescriptor {
                label: Some("flare instances"),
                size: length.next_power_of_two().max(4096),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.instances {
            queue.write_buffer(buffer, 0, bytes);
        }
    }

    /// Draw the frame's flares over `target`, hidden by what `depth` holds.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        resolve: Option<&wgpu::TextureView>,
        depth: &wgpu::TextureView,
    ) {
        let Some(buffer) = &self.instances else {
            return;
        };
        if self.draws.is_empty() {
            return;
        }
        let screen = self.screen_group(device, depth);
        let mut pass = Self::pass(encoder, target, resolve, "flares");
        pass.set_pipeline(&self.flare_pipeline);
        pass.set_bind_group(0, &screen, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (texture, instances) in &self.draws {
            pass.set_bind_group(1, &self.groups[texture], &[]);
            pass.draw(0..6, instances.clone());
        }
    }

    /// Draw the screen glare over `target`: the frame's last world effect.
    pub(crate) fn encode_glare(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) {
        let Some(buffer) = &self.instances else {
            return;
        };
        if self.glares.is_empty() {
            return;
        }
        let screen = self.screen_group(device, depth);
        let mut pass = Self::pass(encoder, target, None, "flare glare");
        pass.set_pipeline(&self.glare_pipeline);
        pass.set_bind_group(0, &screen, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..6, self.glares.clone());
    }

    fn screen_group(&self, device: &wgpu::Device, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flares screen"),
            layout: &self.screen_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.screen.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.depth_probe),
                },
            ],
        })
    }

    fn pass<'e>(
        encoder: &'e mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        resolve: Option<&wgpu::TextureView>,
        label: &str,
    ) -> wgpu::RenderPass<'e> {
        let stamp = crate::gpu_timer::stamp("flares");
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }
}
