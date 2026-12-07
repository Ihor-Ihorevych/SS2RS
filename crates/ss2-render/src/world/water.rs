//! Water (RFC 0013 amendment 16, T04-066): see-through surfaces drawn after the opaque world, as the game's water
//! material does them: the reflection image laid on the screen and rippled by a tiled bump map, tinted by the
//! surface's colour and shade mask, its translucency rising at grazing angles. The waves that move the game's water,
//! the scrolling of its bump map and its light probe are not drawn (the colour is lit by a constant).

use ss2_core::math::Mat4;
use wgpu::util::DeviceExt;

use super::{DEPTH_FORMAT, GpuMesh, MeshHandle, TextureHandle, WorldGpu};
use crate::context::RenderError;

/// A water surface drawn at many places ([`crate::Renderer::set_water`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WaterBatch {
    /// What to draw: a mesh made with [`crate::Renderer::create_layered_mesh`] (its second coordinates are the
    /// mask's).
    pub mesh: MeshHandle,
    /// The reflection image, laid on the screen.
    pub reflection: TextureHandle,
    /// The bump map that ripples it and its tiling (`uv * [0, 1] + [2, 3]`); `None`: no ripple.
    pub bump: Option<(TextureHandle, [f32; 4])>,
    /// The shade mask and its tiling over the mask coordinates; `None`: white.
    pub mask: Option<(TextureHandle, [f32; 4])>,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); its alpha is the translucency.
    pub colour: [f32; 4],
    /// How much less opaque the surface is when seen straight on: the opacity is `colour.a * (1 - fresnel * |n . v|)`.
    pub fresnel: f32,
    /// How far, in screen widths, the bump map moves the reflection.
    pub ripple: f32,
    /// Model-to-world matrices.
    pub instances: Vec<Mat4>,
}

struct GpuWater {
    mesh: u32,
    material: wgpu::BindGroup,
    instances: wgpu::Buffer,
    count: u32,
}

/// The water pipeline and its batches.
pub(super) struct WaterGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    batches: Vec<GpuWater>,
}

/// The light the water's colour is multiplied by, in place of the game's light probe (not modelled): a quarter, chosen
/// by eye on `1_2_ApproachingVillage`'s river so that the program's factor of 8 leaves the surface a tinted
/// reflection rather than a white sheet.
const LIGHT: f32 = 0.25;

impl WaterGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water"),
            source: wgpu::ShaderSource::Wgsl(include_str!("water.wgsl").into()),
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water material layout"),
            entries: &[
                sampler(0),
                sampler(1),
                texture(2),
                texture(3),
                texture(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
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
            label: Some("water layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&layout)],
            immediate_size: 0,
        });
        let vertex_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attributes = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
        ];
        let mask_attributes = wgpu::vertex_attr_array![8 => Float32x2];
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<ss2_render_api::scene_data::MeshVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vertex_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 64,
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
            label: Some("water"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_water"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_water"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            // Tested against the opaque world, not written: what is under the surface shows through it.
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
        Self {
            pipeline,
            layout,
            batches: Vec::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
    }

    /// Draw the batches. The camera bind group must be set on `pass` already.
    pub(super) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, meshes: &[GpuMesh]) {
        if self.batches.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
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
            pass.draw_indexed(0..mesh.index_count, 0, 0..b.count);
        }
    }
}

/// The material uniform of `b` on a target that is sRGB or not.
fn uniform_of(b: &WaterBatch, srgb: bool) -> [f32; 20] {
    let mut u = [0f32; 20];
    u[0..4].copy_from_slice(&b.colour);
    u[4..8].copy_from_slice(&b.bump.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t));
    u[8..12].copy_from_slice(&b.mask.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t));
    u[12] = -b.fresnel;
    u[13] = 1.0;
    u[14] = if b.bump.is_some() { b.ripple } else { 0.0 };
    u[15] = if srgb { 1.0 } else { 0.0 };
    u[16] = LIGHT;
    u
}

/// What is wrong with batch `i`, if anything.
fn batch_problem(i: usize, b: &WaterBatch) -> Option<String> {
    let numbers = b
        .colour
        .iter()
        .chain(b.bump.iter().flat_map(|(_, t)| t))
        .chain(b.mask.iter().flat_map(|(_, t)| t))
        .chain([&b.fresnel, &b.ripple])
        .all(|c| c.is_finite());
    if !numbers || !b.instances.iter().all(Mat4::is_finite) {
        return Some(format!("water batch {i} has a non-finite number"));
    }
    None
}

impl WorldGpu {
    /// Replace the water batches drawn. Nothing changes if it returns an error.
    pub(crate) fn set_water(
        &mut self,
        device: &wgpu::Device,
        batches: Vec<WaterBatch>,
    ) -> Result<(), RenderError> {
        let mut built = Vec::with_capacity(batches.len());
        for (i, b) in batches.iter().enumerate() {
            if let Some(problem) = batch_problem(i, b) {
                return Err(RenderError::World(problem));
            }
            let mesh = self.mesh_index(b.mesh)?;
            if self.meshes[mesh as usize].mask_uvs.is_none() {
                return Err(RenderError::World(format!(
                    "water batch {i}: the mesh has no mask coordinates"
                )));
            }
            let view = |t: Option<TextureHandle>| -> Result<&wgpu::TextureView, RenderError> {
                Ok(match t {
                    Some(t) => &self.texture(t)?.view,
                    None => &self.white,
                })
            };
            let reflection = view(Some(b.reflection))?;
            let bump = view(b.bump.map(|(t, _)| t))?;
            let mask = view(b.mask.map(|(t, _)| t))?;
            if b.instances.is_empty() {
                continue;
            }
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("water material"),
                contents: bytemuck::cast_slice(&uniform_of(b, self.srgb)),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water material"),
                layout: &self.water.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Sampler(&self.samplers[3]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.samplers[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(reflection),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(bump),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(mask),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: params.as_entire_binding(),
                    },
                ],
            });
            let matrices: Vec<f32> = b.instances.iter().flat_map(Mat4::to_cols_array).collect();
            let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("water instances"),
                contents: bytemuck::cast_slice(&matrices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            built.push(GpuWater {
                mesh,
                material,
                instances,
                count: u32::try_from(b.instances.len())
                    .map_err(|_| RenderError::World("too many instances".into()))?,
            });
        }
        self.water.batches = built;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch() -> WaterBatch {
        let t = TextureHandle {
            index: 0,
            generation: 0,
        };
        WaterBatch {
            mesh: MeshHandle {
                index: 0,
                generation: 0,
            },
            reflection: t,
            bump: Some((t, [2.0, 2.0, 0.0, 0.0])),
            mask: None,
            colour: [0.6, 0.75, 0.6, 0.6],
            fresnel: 0.2,
            ripple: 0.02,
            instances: vec![Mat4::IDENTITY],
        }
    }

    #[test]
    fn the_uniform_holds_the_look() {
        let u = uniform_of(&batch(), true);
        assert_eq!(&u[0..4], &[0.6, 0.75, 0.6, 0.6]);
        assert_eq!(&u[4..12], &[2.0, 2.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        assert_eq!(&u[12..17], &[-0.2, 1.0, 0.02, 1.0, LIGHT]);
        let mut flat = batch();
        flat.bump = None;
        assert_eq!(uniform_of(&flat, false)[14..16], [0.0, 0.0]);
    }

    #[test]
    fn a_batch_needs_finite_numbers() {
        assert_eq!(batch_problem(0, &batch()), None);
        let mut b = batch();
        b.ripple = f32::NAN;
        assert!(batch_problem(0, &b).is_some());
    }
}
