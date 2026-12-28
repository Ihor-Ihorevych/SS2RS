//! Outline shadows (roadmap T04-011): the outlines of skinned draws, each seen from the light, as small white pictures
//! on black in one shared texture. The producer lays them on the ground as blended triangles of the particle pass.
//!
//! [`WorldGpu::draw_outlines`] writes their pass down, and the next picture's commands start with it (T03-104: a
//! submission of its own cost as much as the pass did); they are posed as that picture shows them. A tile's rim is left black, so a triangle that ends at the rim shows no edge. Blended and refracting
//! parts (glows, glass) are left out.

use std::ops::Range;

use ss2_core::math::Mat4;
use ss2_render_api::skinning::SkinnedVertex;

use super::{GpuTexture, TextureHandle, WorldGpu};
use crate::context::RenderError;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// One outline to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// The skinned instances (as given to [`crate::Renderer::set_skinned`]) that make it.
    pub instances: Range<usize>,
    /// From the world to the tile's clip space: x and y from -1 to 1 over the tile, z from 0 to 1.
    pub view_projection: Mat4,
}

/// Where the outlines of [`crate::Renderer::draw_outlines`] are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlineAtlas {
    /// The picture of all of them.
    pub texture: TextureHandle,
    /// Tiles in a row (and rows): outline `i` is in column `i % tiles`, row `i / tiles`, the first at the top left.
    pub tiles: u32,
}

/// The most outlines of one frame, whatever fits in the texture.
const MAX_OUTLINES: u32 = 64;
/// The distance between two matrices in the uniform buffer (the largest alignment a device may ask for).
const STRIDE: u32 = 256;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Tiles in a row of the small picture (T04-159).
const SMALL: u32 = 2;

pub(super) struct OutlinesGpu {
    pipeline: wgpu::RenderPipeline,
    matrices: wgpu::Buffer,
    matrices_group: wgpu::BindGroup,
    /// The pictures made so far, by their side in pixels: each with its place in the world's textures (T04-159: a small one
    /// for a few outlines, a full one for more, as the shadows in view change).
    atlases: Vec<(u32, wgpu::TextureView, TextureHandle)>,
    /// The commands that draw the outlines last asked for, until a picture takes them.
    waiting: Option<wgpu::CommandEncoder>,
    /// The pipeline was made (T04-153): otherwise there are no outlines, as for a texture that cannot be made.
    ok: bool,
}

impl OutlinesGpu {
    pub(super) fn new(device: &wgpu::Device, palette_layout: &wgpu::BindGroupLayout) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("outlines"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/outlines.wgsl",
                include_str!("outlines.wgsl"),
            )),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("outline matrix layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(64),
                },
                count: None,
            }],
        });
        let matrices = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("outline matrices"),
            size: u64::from(MAX_OUTLINES * STRIDE),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let matrices_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("outline matrix"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &matrices,
                    offset: 0,
                    size: wgpu::BufferSize::new(64),
                }),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("outlines"),
            bind_group_layouts: &[Some(&layout), Some(palette_layout)],
            immediate_size: 0,
        });
        let vertex_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 8 => Uint16x4, 9 => Float32x4
        ];
        let instance_attributes = wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4];
        let (pipeline, ok) = device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
            label: Some("outlines"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_outline"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<SkinnedVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vertex_attributes,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance_attributes,
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_outline"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            matrices,
            matrices_group,
            atlases: Vec::new(),
            waiting: None,
            ok,
        }
    }

    /// The world's textures are gone.
    pub(super) fn clear(&mut self) {
        self.atlases.clear();
        self.waiting = None;
    }
}

impl WorldGpu {
    /// The commands of the outlines nothing has drawn yet: what comes after them goes into the same encoder.
    pub(crate) fn take_outlines(&mut self) -> Option<wgpu::CommandEncoder> {
        self.outlines.waiting.take()
    }

    /// Draw `outlines`, each into a tile of `side` pixels (as many as fit; the rest are left out), and say where they
    /// are. `None` when there are none or the texture cannot be made.
    pub(crate) fn draw_outlines(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        side: u32,
        outlines: &[Outline],
        stamp: Option<&crate::gpu_timer::PassStamp>,
    ) -> Result<Option<OutlineAtlas>, RenderError> {
        for o in outlines {
            if !o.view_projection.is_finite() || o.instances.end > self.skinned.len() {
                return Err(RenderError::World("an outline of nothing drawn".into()));
            }
        }
        let limit = device.limits().max_texture_dimension_2d;
        let most = (limit / side.max(1)).min(MAX_OUTLINES.isqrt());
        if outlines.is_empty() || side < 4 || most == 0 || !self.outlines.ok {
            return Ok(None);
        }
        // Tiles in a row: two sizes, a small picture for a few shadows (one picture of 4,096 pixels a side was cleared and
        // stored for a single shadow) and the full one for more. Both are kept, so that the memory is at most a sixteenth
        // more than the full one alone.
        let held = outlines.len().min((most * most) as usize);
        let tiles = if held <= (SMALL * SMALL) as usize {
            SMALL.min(most)
        } else {
            most
        };
        let wanted = side * tiles;
        let at = self.outlines.atlases.iter().position(|a| a.0 == wanted);
        if at.is_none() {
            let Some(texture) = crate::guarded::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("outlines"),
                    size: wgpu::Extent3d {
                        width: wanted,
                        height: wanted,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            ) else {
                return Ok(None);
            };
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let index = u32::try_from(self.textures.len())
                .map_err(|_| RenderError::World("too many textures".into()))?;
            self.textures.push(GpuTexture {
                view: view.clone(),
                cube: None,
                repeat_u: false,
                repeat_v: false,
                border: false,
            });
            let handle = TextureHandle {
                index,
                generation: self.generation,
            };
            self.outlines.atlases.push((wanted, view, handle));
        }
        let at = self
            .outlines
            .atlases
            .iter()
            .position(|a| a.0 == wanted)
            .unwrap_or(0);
        // Asked for twice with no picture in between: the earlier ones are drawn before their matrices are written over.
        if let Some(earlier) = self.outlines.waiting.take() {
            queue.submit([earlier.finish()]);
        }
        let outlines = &outlines[..outlines.len().min((tiles * tiles) as usize)];
        // A pose and a place kept back until their draw is seen are needed now.
        let pool = self.pool.get_mut();
        for i in outlines.iter().flat_map(|o| o.instances.clone()) {
            Self::write_pending(device, pool, &self.skinned_meshes, &mut self.skinned[i]);
        }
        pool.flush(queue);
        let mut matrices = vec![0f32; outlines.len() * (STRIDE / 4) as usize];
        for (slot, o) in matrices
            .as_chunks_mut::<{ (STRIDE / 4) as usize }>()
            .0
            .iter_mut()
            .zip(outlines)
        {
            slot[..16].copy_from_slice(&o.view_projection.to_cols_array());
        }
        queue.write_buffer(&self.outlines.matrices, 0, bytemuck::cast_slice(&matrices));
        let Some((_, view, texture)) = self.outlines.atlases.get(at) else {
            return Ok(None);
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("outlines"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("outlines"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: stamp.map(crate::gpu_timer::PassStamp::writes),
                ..Default::default()
            });
            pass.set_pipeline(&self.outlines.pipeline);
            for (i, o) in (0u32..).zip(outlines) {
                let (x, y) = (i % tiles * side, i / tiles * side);
                pass.set_viewport(x as f32, y as f32, side as f32, side as f32, 0.0, 1.0);
                pass.set_scissor_rect(x + 1, y + 1, side - 2, side - 2);
                pass.set_bind_group(0, &self.outlines.matrices_group, &[i * STRIDE]);
                for d in &self.skinned[o.instances.clone()] {
                    // A level of detail the camera does not see casts no shadow either.
                    if d.look.blend.is_some() || d.refraction.is_some() || d.opacity <= 0.0 {
                        continue;
                    }
                    let mesh = &self.skinned_meshes[d.mesh as usize];
                    pass.set_bind_group(1, &d.palette_group, &[]);
                    pass.set_vertex_buffer(0, d.vertices(mesh));
                    pass.set_vertex_buffer(1, d.matrices());
                    let indices = mesh.place.indices().slice(..);
                    pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(mesh.place.range(), 0, d.instance());
                }
            }
        }
        let texture = *texture;
        self.outlines.waiting = Some(encoder);
        Ok(Some(OutlineAtlas { texture, tiles }))
    }
}
