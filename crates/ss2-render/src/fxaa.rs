//! FXAA, the post-process anti-aliasing choice (T04-029b, RFC 0013 amendment 49).
//!
//! The options screen's "FXAA" word: the world (with the view model and the bloom) is drawn into an intermediate
//! texture at the window's size, and one full-screen pass reads it and writes the smoothed picture to the frame
//! before the interface is drawn on top. No multisampling is involved, so it costs one extra texture and one pass.
//! The shader is `fxaa.wgsl`; its tuning is [`FxaaSettings`], the usual values of the algorithm.

use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

use ss2_render_api::anti_aliasing::FxaaSettings;

struct Scene {
    framed: wgpu::TextureView,
    stored: wgpu::TextureView,
    size: (u32, u32),
}

/// The FXAA pipeline and the intermediate texture the world is drawn into while it is on.
pub(crate) struct FxaaGpu {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    format: wgpu::TextureFormat,
    settings: FxaaSettings,
    scene: Option<Scene>,
    /// The pipeline and the scene texture were made (T04-153): when the driver refused one, the picture goes on without
    /// FXAA.
    ok: bool,
}

impl FxaaGpu {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("fxaa"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "fxaa.wgsl",
                include_str!("fxaa.wgsl"),
            )),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fxaa layout"),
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
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fxaa pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let (pipeline, ok) = device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
            label: Some("fxaa"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_fxaa"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fxaa sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("fxaa params"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            sampler,
            uniform,
            format,
            settings: FxaaSettings::default(),
            scene: None,
            ok,
        }
    }

    /// The texture the world is drawn into this frame, made or remade for `size`: the view in the frame's format
    /// (what the drawing passes use). `fallback` (the frame) instead when FXAA cannot be had: the pipeline or the
    /// texture was refused, and [`FxaaGpu::encode`] then draws nothing.
    pub(crate) fn scene(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        fallback: &wgpu::TextureView,
    ) -> wgpu::TextureView {
        if !self.ok {
            return fallback.clone();
        }
        let size = (size.0.max(1), size.1.max(1));
        if self.scene.as_ref().is_none_or(|s| s.size != size) {
            let stored = self.format.remove_srgb_suffix();
            let Some(texture) = crate::guarded::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("fxaa scene"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: stored,
                    // COPY_SRC: the refraction reads a copy of the picture (T04-078).
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[self.format],
                },
            ) else {
                self.ok = false;
                self.scene = None;
                return fallback.clone();
            };
            let view = |format| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                })
            };
            self.scene = Some(Scene {
                framed: view(self.format),
                stored: view(stored),
                size,
            });
        }
        self.scene.as_ref().expect("made above").framed.clone()
    }

    /// Whether [`FxaaGpu::scene`] gives a texture of its own (and not the frame it was handed).
    pub(crate) fn has_scene(&self) -> bool {
        self.ok && self.scene.is_some()
    }

    /// The size of the texture the world was last drawn into (test only).
    #[cfg(test)]
    pub(crate) fn scene_size_for_tests(&self) -> Option<(u32, u32)> {
        self.scene.as_ref().map(|s| s.size)
    }

    /// Smooth the picture drawn into [`FxaaGpu::scene`] and write it to `frame`.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::TextureView,
    ) {
        let Some(scene) = self.scene.as_ref().filter(|_| self.ok) else {
            return;
        };
        let s = &self.settings;
        let params: [f32; 8] = [
            1.0 / scene.size.0 as f32,
            1.0 / scene.size.1 as f32,
            s.subpixel,
            s.edge_threshold,
            s.edge_threshold_min,
            if self.format.is_srgb() { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ];
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&params));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fxaa pass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene.stored),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        let stamp = crate::gpu_timer::stamp("fxaa");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fxaa"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
