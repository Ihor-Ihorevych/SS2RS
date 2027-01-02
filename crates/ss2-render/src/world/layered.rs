//! Layered ground (RFC 0013 amendment 15, T04-065): meshes painted from up to five tiled layers through a blend mask,
//! as the game's terrain material does, drawn after the static batches with their own pipeline.
//!
//! A layered mesh has a second set of texture coordinates for its mask ([`crate::Renderer::create_layered_mesh`]).
//! The colour is the first layer; each next layer is laid over it by its own alpha times one channel of the mask
//! (alpha, blue, green, red for the second to the fifth); the shades then darken it, the lightmap standing in for the
//! second shade (the slot the game bakes it into): one shade doubles, two are multiplied, doubled, capped at 1 and
//! doubled again. The layers' colours are doubled too and everything is worked in the stored (sRGB-encoded) values,
//! as the game's programs do; there is no other light. The material's modifiers move the layers' and shades' tilings
//! every frame at the animation clock (RFC 0013 amendment 23, T04-076).

use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_render_api::material_animation::LayeredAnimation;

use super::model_lod::{BatchLod, LodState, Runs};
use super::{DEPTH_FORMAT, Extra, GpuMesh, MeshHandle, TextureHandle, WorldGpu, multisample};
use crate::context::RenderError;
use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// One texture of a [`LayeredBatch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerTexture {
    /// The texture.
    pub texture: TextureHandle,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); its RGB is doubled, so 0.5 leaves the texture
    /// as it is. Shades ignore it.
    pub colour: [f32; 4],
    /// The tiling: the texture coordinate is `uv * [0, 1] + [2, 3]`.
    pub uv: [f32; 4],
}

/// A layered mesh drawn at many places ([`crate::Renderer::set_layered`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LayeredBatch {
    /// What to draw: a mesh made with [`crate::Renderer::create_layered_mesh`].
    pub mesh: MeshHandle,
    /// The blend mask (its colour channels are weights) and its tiling over the mask coordinates.
    pub mask: LayerTexture,
    /// The layers, bottom first; a missing one is skipped. The first must be there.
    pub layers: [Option<LayerTexture>; 5],
    /// How far the second and the third layer are turned about (0.5, 0.5) before their tiling, in degrees (T04-148).
    pub turns: [f32; 2],
    /// The shade textures, over the layers' coordinates.
    pub shades: [Option<LayerTexture>; 2],
    /// Model-to-world matrices.
    pub instances: Vec<Mat4>,
    /// A lightmap (with the mesh's lightmap coordinates), used as the second shade; `None`: none.
    pub lightmap: Option<TextureHandle>,
    /// What the material's modifiers change every frame (the layers' and shades' tilings), at the clock of
    /// [`crate::Renderer::set_animation_time`]; `None` for a still ground.
    pub animation: Option<Arc<LayeredAnimation>>,
}

impl LayeredBatch {
    /// The five layers' then the two shades' tilings, as given (`[1, 1, 0, 0]` for a missing one).
    fn tilings(&self) -> [[f32; 4]; 7] {
        let mut out = [[1.0, 1.0, 0.0, 0.0]; 7];
        for (t, l) in out.iter_mut().zip(self.layers.iter().chain(&self.shades)) {
            if let Some(l) = l {
                *t = l.uv;
            }
        }
        out
    }
}

/// A layered batch whose modifiers rewrite its tilings every frame.
struct AnimatedLayered {
    /// The uniform as built.
    uniform: [f32; UNIFORM_FLOATS],
    /// The tilings before the modifiers ([`LayeredBatch::tilings`]).
    tilings: [[f32; 4]; 7],
    /// A lone second shade drawn in the first shade's slot.
    shade_moved: bool,
    animation: Arc<LayeredAnimation>,
}

impl AnimatedLayered {
    /// The uniform with the tilings the modifiers give at `time`.
    fn uniform_at(&self, time: f64) -> [f32; UNIFORM_FLOATS] {
        let mut tilings = self.tilings;
        self.animation.apply(time, &mut tilings);
        let mut u = self.uniform;
        for (i, t) in tilings[..5].iter().enumerate() {
            u[20 + 4 * i..24 + 4 * i].copy_from_slice(t);
        }
        let shades = if self.shade_moved {
            [tilings[6], tilings[5]]
        } else {
            [tilings[5], tilings[6]]
        };
        for (i, t) in shades.iter().enumerate() {
            u[40 + 4 * i..44 + 4 * i].copy_from_slice(t);
        }
        u
    }
}

struct GpuLayered {
    /// Its number in the list given to `set_layered` (a batch without instances is not kept).
    source: usize,
    mesh: u32,
    material: wgpu::BindGroup,
    params: wgpu::Buffer,
    animated: Option<AnimatedLayered>,
    instances: wgpu::Buffer,
    count: u32,
    /// What chooses the instances in range of the eye; `None`: all of them, always.
    lod: Option<BatchLod>,
}

/// The layered pipeline and its batches.
pub(super) struct LayeredGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    batches: Vec<GpuLayered>,
}

/// Floats of the material uniform: 5 colours, 5 tilings, 2 shade tilings, the mask tiling, presence, parameters, the turns
/// of the second and the third layer.
const UNIFORM_FLOATS: usize = 4 * (5 + 5 + 2 + 1 + 1 + 1 + 1);

impl LayeredGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        camera_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("layered"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/layered.wgsl",
                include_str!("layered.wgsl"),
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
        let mut entries = vec![sampler(0), sampler(1)];
        entries.extend((2..=10).map(texture));
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 11,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layered material layout"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layered layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&layout)],
            immediate_size: 0,
        });
        let vertex_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attributes = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
        ];
        let lightmap_attributes = wgpu::vertex_attr_array![7 => Float32x2];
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
                attributes: &lightmap_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &mask_attributes,
            }),
        ];
        let pipeline = device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
            label: Some("layered"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_layered"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_layered"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // Two-sided like the world pass.
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: multisample(samples, false),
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

    /// Rewrite the tilings of every batch whose modifiers run, at `time` seconds of the animation clock.
    pub(super) fn update(&self, queue: &wgpu::Queue, time: f64) {
        for b in &self.batches {
            if let Some(a) = &b.animated {
                queue.write_buffer(&b.params, 0, bytemuck::cast_slice(&a.uniform_at(time)));
            }
        }
    }

    /// Choose what is in range of the frame's eye: a ground is gone with the rest of its model (T04-195).
    pub(super) fn choose(&mut self, lod: &LodState) {
        for b in &mut self.batches {
            lod.update_pass(b.lod.as_mut());
        }
    }

    /// Draw the batches. The camera bind group must be set on `pass` already. `blank_uvs`: for meshes without lightmap UVs.
    pub(super) fn encode(
        &self,
        pass: &mut Drawing<'_>,
        meshes: &[GpuMesh],
        blank_uvs: &wgpu::Buffer,
    ) {
        if self.batches.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        for b in &self.batches {
            let mesh = &meshes[b.mesh as usize];
            let Some(mask_uvs) = mesh.mask_uvs() else {
                continue;
            };
            pass.set_bind_group(1, &b.material, &[]);
            pass.set_vertex_buffer(0, mesh.place.vertices().slice(..));
            pass.set_vertex_buffer(1, b.instances.slice(..));
            let lightmap = mesh.place.extra(Extra::Lightmap).unwrap_or(blank_uvs);
            pass.set_vertex_buffer(2, lightmap.slice(..));
            pass.set_vertex_buffer(3, mask_uvs);
            pass.set_index_buffer(mesh.place.indices().slice(..));
            for run in Runs::in_range(b.lod.as_ref(), b.count) {
                pass.draw_indexed(mesh.place.range(), run);
            }
        }
    }
}

/// The material uniform of `b` on a target that is sRGB or not.
fn uniform_of(b: &LayeredBatch, srgb: bool) -> [f32; UNIFORM_FLOATS] {
    let mut u = [0f32; UNIFORM_FLOATS];
    for (i, l) in b.layers.iter().enumerate() {
        let l = l.unwrap_or(LayerTexture {
            texture: b.mask.texture,
            colour: [0.5; 4],
            uv: [1.0, 1.0, 0.0, 0.0],
        });
        u[4 * i..4 * i + 4].copy_from_slice(&l.colour);
        u[20 + 4 * i..24 + 4 * i].copy_from_slice(&l.uv);
    }
    for (i, s) in b.shades.iter().enumerate() {
        let uv = s.map_or([1.0, 1.0, 0.0, 0.0], |s| s.uv);
        u[40 + 4 * i..44 + 4 * i].copy_from_slice(&uv);
    }
    u[48..52].copy_from_slice(&b.mask.uv);
    for i in 0..4 {
        u[52 + i] = if b.layers[i + 1].is_some() { 1.0 } else { 0.0 };
    }
    // The shades are used in order: a second without a first counts as the first.
    u[56] = b.shades.iter().flatten().count() as f32;
    u[57] = if b.lightmap.is_some() { 1.0 } else { 0.0 };
    u[58] = if srgb { 1.0 } else { 0.0 };
    for (i, turn) in b.turns.iter().enumerate() {
        let (sin, cos) = turn.to_radians().sin_cos();
        u[60 + 2 * i..62 + 2 * i].copy_from_slice(&[cos, sin]);
    }
    u
}

/// What is wrong with batch `i`, if anything.
fn batch_problem(i: usize, b: &LayeredBatch) -> Option<String> {
    if b.layers[0].is_none() {
        return Some(format!("layered batch {i} has no first layer"));
    }
    let numbers = std::iter::once(&b.mask)
        .chain(b.layers.iter().chain(&b.shades).flatten())
        .all(|l| l.colour.iter().chain(&l.uv).all(|c| c.is_finite()));
    if !numbers
        || !b.instances.iter().all(Mat4::is_finite)
        || b.animation.as_ref().is_some_and(|a| !a.is_valid())
    {
        return Some(format!("layered batch {i} has a non-finite number"));
    }
    None
}

impl WorldGpu {
    /// Upload a mesh with a second set of texture coordinates, the blend mask's, one per vertex.
    pub(crate) fn create_layered_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &ss2_render_api::scene_data::MeshData,
        mask_uvs: &[[f32; 2]],
    ) -> Result<MeshHandle, RenderError> {
        if mask_uvs.len() != mesh.vertices.len() {
            return Err(RenderError::World(format!(
                "{} mask coordinates for {} vertices",
                mask_uvs.len(),
                mesh.vertices.len()
            )));
        }
        if !mask_uvs.iter().flatten().all(|c| c.is_finite()) {
            return Err(RenderError::World("a mask coordinate is not finite".into()));
        }
        let handle = self.create_mesh(device, queue, mesh)?;
        let mesh = &mut self.meshes[handle.index as usize];
        mesh.place.put(device, queue, Extra::Mask, mask_uvs)?;
        mesh.masked = true;
        Ok(handle)
    }

    /// Upload a mesh for shade textures on other UV maps than the base texture's (RFC 0013 amendments 29 and 35):
    /// `second` are the coordinates of the part's second UV map, `third` those of its third when a texture is on it, one
    /// per vertex each.
    pub(crate) fn create_shade_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &ss2_render_api::scene_data::MeshData,
        second: &[[f32; 2]],
        third: Option<&[[f32; 2]]>,
    ) -> Result<MeshHandle, RenderError> {
        for (name, uvs) in [("second", Some(second)), ("third", third)] {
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
        let handle = self.create_mesh(device, queue, mesh)?;
        let wide = super::wide_uvs(second, third, mesh.lightmap_uvs.as_deref());
        let mesh = &mut self.meshes[handle.index as usize];
        mesh.place.put(device, queue, Extra::Wide, &wide)?;
        mesh.wide_uvs = Some(super::WideUvs {
            third: third.is_some(),
        });
        Ok(handle)
    }

    /// Move instance `instance` of layered batch `batch` to `transform` (T04-154: a door or bridge a mover carries).
    pub(crate) fn set_layered_transform(
        &mut self,
        queue: &wgpu::Queue,
        batch: usize,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        if !transform.is_finite() {
            return Err(RenderError::World(
                "a layered instance has a non-finite transform".into(),
            ));
        }
        let b = self
            .layered
            .batches
            .iter_mut()
            .find(|b| b.source == batch)
            .filter(|b| instance < b.count as usize)
            .ok_or_else(|| {
                RenderError::World(format!("layered batch {batch} has no instance {instance}"))
            })?;
        let matrix = transform.to_cols_array();
        queue.write_buffer(
            &b.instances,
            (instance * size_of_val(&matrix)) as u64,
            bytemuck::cast_slice(&matrix),
        );
        self.lod.moved(b.lod.as_mut(), instance, &transform);
        Ok(())
    }

    /// Replace the layered batches drawn. Nothing changes if it returns an error.
    pub(crate) fn set_layered(
        &mut self,
        device: &wgpu::Device,
        batches: Vec<LayeredBatch>,
    ) -> Result<(), RenderError> {
        let mut built = Vec::with_capacity(batches.len());
        for (i, b) in batches.iter().enumerate() {
            if let Some(problem) = batch_problem(i, b) {
                return Err(RenderError::World(problem));
            }
            let mesh = self.mesh_index(b.mesh)?;
            if !self.meshes[mesh as usize].masked {
                return Err(RenderError::World(format!(
                    "layered batch {i}: the mesh has no mask coordinates"
                )));
            }
            let view = |t: Option<TextureHandle>| -> Result<&wgpu::TextureView, RenderError> {
                Ok(match t {
                    Some(t) => &self.texture(t)?.view,
                    None => &self.white,
                })
            };
            let mask = view(Some(b.mask.texture))?;
            let layers = b
                .layers
                .iter()
                .map(|l| view(l.map(|l| l.texture)))
                .collect::<Result<Vec<_>, _>>()?;
            let shades = b
                .shades
                .iter()
                .map(|s| view(s.map(|s| s.texture)))
                .collect::<Result<Vec<_>, _>>()?;
            // The shades in order: a lone second one moves to the first slot.
            let shades: Vec<&wgpu::TextureView> = match (b.shades[0], b.shades[1]) {
                (None, Some(_)) => vec![shades[1], shades[0]],
                _ => shades,
            };
            let lightmap = view(b.lightmap)?;
            let mut ordered = b.clone();
            if let (None, Some(s)) = (b.shades[0], b.shades[1]) {
                ordered.shades = [Some(s), None];
            }
            if b.instances.is_empty() {
                continue;
            }
            let uniform = uniform_of(&ordered, self.srgb);
            let params = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("layered material"),
                contents: bytemuck::cast_slice(&uniform),
                usage: if b.animation.is_some() {
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST
                } else {
                    wgpu::BufferUsages::UNIFORM
                },
            });
            let animated = b.animation.clone().map(|animation| AnimatedLayered {
                uniform,
                tilings: b.tilings(),
                shade_moved: b.shades[0].is_none() && b.shades[1].is_some(),
                animation,
            });
            let mut entries = vec![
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
                    resource: wgpu::BindingResource::TextureView(mask),
                },
            ];
            for (k, v) in layers.iter().chain(&shades).enumerate() {
                entries.push(wgpu::BindGroupEntry {
                    binding: 3 + k as u32,
                    resource: wgpu::BindingResource::TextureView(v),
                });
            }
            entries.push(wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(lightmap),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 11,
                resource: params.as_entire_binding(),
            });
            let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("layered material"),
                layout: &self.layered.layout,
                entries: &entries,
            });
            let matrices: Vec<f32> = b.instances.iter().flat_map(Mat4::to_cols_array).collect();
            let instances = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("layered instances"),
                contents: bytemuck::cast_slice(&matrices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
            built.push(GpuLayered {
                lod: self.lod.batch_of(mesh, &b.instances),
                source: i,
                mesh,
                material,
                params,
                animated,
                instances,
                count: u32::try_from(b.instances.len())
                    .map_err(|_| RenderError::World("too many instances".into()))?,
            });
        }
        self.layered.batches = built;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch() -> LayeredBatch {
        let t = TextureHandle {
            index: 0,
            generation: 0,
        };
        let layer = LayerTexture {
            texture: t,
            colour: [0.5, 0.5, 0.5, 1.0],
            uv: [30.0, 20.0, 0.0, 0.0],
        };
        LayeredBatch {
            mesh: MeshHandle {
                index: 0,
                generation: 0,
            },
            mask: layer,
            layers: [Some(layer), None, Some(layer), None, None],
            turns: [0.0, 90.0],
            shades: [None, Some(layer)],
            instances: vec![Mat4::IDENTITY],
            lightmap: None,
            animation: None,
        }
    }

    #[test]
    fn the_uniform_holds_the_layers_in_order() {
        let u = uniform_of(&batch(), true);
        assert_eq!(&u[0..4], &[0.5, 0.5, 0.5, 1.0]);
        assert_eq!(&u[20..24], &[30.0, 20.0, 0.0, 0.0]);
        // Layers 2 to 5: only the third is there.
        assert_eq!(&u[52..56], &[0.0, 1.0, 0.0, 0.0]);
        assert_eq!(&u[56..59], &[1.0, 0.0, 1.0]);
        // T04-148: the cosine and sine of the second layer's turn (none), then of the third's (a quarter).
        assert_eq!(&u[60..62], &[1.0, 0.0]);
        assert!(u[62].abs() < 1.0e-6 && (u[63] - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn a_batch_needs_a_first_layer_and_finite_numbers() {
        assert_eq!(batch_problem(0, &batch()), None);
        let mut b = batch();
        b.layers[0] = None;
        assert!(batch_problem(0, &b).is_some());
        let mut b = batch();
        b.mask.uv[1] = f32::NAN;
        assert!(batch_problem(0, &b).is_some());
    }

    #[test]
    fn the_modifiers_rewrite_the_tilings_with_a_lone_second_shade_moved_first() {
        use ss2_render_api::material_animation::{
            GraphCurve, GraphKind, LayeredTarget, MaterialCurve, MaterialTrack,
        };
        let b = batch();
        let line = |texture: u8, value: u8| MaterialTrack {
            target: LayeredTarget { texture, value },
            period: 2.0,
            curve: MaterialCurve::Graph(GraphCurve {
                kind: GraphKind::Linear { frequency: 1.0 },
                stretch: [1.0, 1.0],
                points: vec![[0.0, 0.0], [1.0, -1.0]],
            }),
        };
        let a = AnimatedLayered {
            uniform: uniform_of(&b, true),
            tilings: b.tilings(),
            shade_moved: true,
            animation: Arc::new(LayeredAnimation {
                tracks: vec![line(2, 3), line(6, 2)],
            }),
        };
        let u = a.uniform_at(1.0);
        assert_eq!(
            &u[28..32],
            &[30.0, 20.0, 0.0, -0.5],
            "the third layer's offset v"
        );
        assert_eq!(&u[20..24], &[30.0, 20.0, 0.0, 0.0], "the first layer stays");
        assert_eq!(
            &u[40..44],
            &[30.0, 20.0, -0.5, 0.0],
            "the second shade, drawn first"
        );
    }
}
