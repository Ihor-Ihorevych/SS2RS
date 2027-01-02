//! Water (RFC 0013 amendments 16 and 23, T04-066, T04-076): see-through surfaces drawn after the opaque world, as the
//! game's water material does them. Up to four waves lift the surface along its normal and tilt the normal; the tilt
//! moves the tiled bump map and the reflection image laid on the screen, which the bump map ripples; the result is
//! tinted by the surface's colour and shade mask, its translucency rising at grazing angles. The material's modifiers
//! (travelling waves, a scrolling bump map) run every frame at the animation clock. The colour is lit by the level's
//! lights around the surface, as a model without a lightmap is (T04-134).

use std::sync::Arc;

use ss2_core::math::{Mat4, Quat};
use ss2_render_api::material_animation::{WaterAnimation, WaterFrame};
use ss2_render_api::scene_data::ShadeMaterial;

use super::lighting::{SH_FLOATS, Sh};
use super::model_lod::{BatchLod, LodState, Runs};
use super::{DEPTH_FORMAT, GpuMesh, MeshHandle, TextureHandle, WorldGpu, multisample};
use crate::context::RenderError;
use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// A water surface drawn at many places ([`crate::Renderer::set_water`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WaterBatch {
    /// What to draw: a mesh made with [`crate::Renderer::create_layered_mesh`] (its second coordinates are the
    /// mask's).
    pub mesh: MeshHandle,
    /// The reflection image, laid on the screen.
    pub reflection: TextureHandle,
    /// The bump map that ripples it and its `[stretch u, stretch v, offset u, offset v]`; `None`: no ripple.
    pub bump: Option<(TextureHandle, [f32; 4])>,
    /// The bump map's turn in degrees about the texture's centre.
    pub bump_rotation: f32,
    /// How much of the bump map is read a second time, swapped and stretched, and mixed in (0 to 1).
    pub scattering: f32,
    /// The shade mask and its tiling over the mask coordinates; `None`: white.
    pub mask: Option<(TextureHandle, [f32; 4])>,
    /// The colour as the game stores it (sRGB-encoded RGBA, 0 to 1); its alpha is the translucency.
    pub colour: [f32; 4],
    /// How much less opaque the surface is when seen straight on: the opacity is `colour.a * (1 - fresnel * |n . v|)`.
    pub fresnel: f32,
    /// The material's ripple bias (0 to 2): the bump map moves the reflection by a tenth of it, in screen widths.
    pub ripple: f32,
    /// The four waves' height, length, direction (degrees about the vertical) and offset in the mesh's own space.
    pub waves: [[f32; 4]; 4],
    /// What the waves' heights are multiplied by (0: no waves).
    pub wave_strength: f32,
    /// The distance from the eye at which the waves have faded out.
    pub flatness: f32,
    /// Not lit: a constant half light instead of the level's lights around it.
    pub full_bright: bool,
    /// Drawn over what is behind it, whatever its translucency, and hiding what is drawn after it (RFC 0013 amendment
    /// 45): the cloth of flags, flesh, painted windows.
    pub opaque: bool,
    /// Only its front is drawn (RFC 0013 amendment 47).
    pub one_sided: bool,
    /// What the material's modifiers change every frame, at the clock of [`crate::Renderer::set_animation_time`];
    /// `None` for a still surface.
    pub animation: Option<Arc<WaterAnimation>>,
    /// Model-to-world matrices.
    pub instances: Vec<Mat4>,
}

impl WaterBatch {
    /// The numbers its modifiers change, as given.
    fn frame(&self) -> WaterFrame {
        WaterFrame {
            colour: self.colour,
            waves: self.waves,
            bump: self.bump.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t),
            bump_rotation: self.bump_rotation,
        }
    }
}

/// A water batch whose modifiers rewrite its uniform every frame.
struct AnimatedWater {
    /// The batch as given, without its instances.
    look: WaterBatch,
    animation: Arc<WaterAnimation>,
}

struct GpuWater {
    /// Which of the batches given to `set_water` it is (batches without instances are not built).
    source: usize,
    full_bright: bool,
    opaque: bool,
    mesh: u32,
    material: wgpu::BindGroup,
    params: wgpu::Buffer,
    animated: Option<AnimatedWater>,
    instances: wgpu::Buffer,
    count: u32,
    /// What chooses the instances in range of the eye; `None`: all of them, always.
    lod: Option<BatchLod>,
}

/// The water pipeline and its batches.
pub(super) struct WaterGpu {
    /// For the see-through surfaces and for the opaque ones.
    pipelines: [wgpu::RenderPipeline; 2],
    layout: wgpu::BindGroupLayout,
    batches: Vec<GpuWater>,
}

/// The floats of an instance: its matrix, then the level's light around it.
const INSTANCE_FLOATS: usize = 16 + SH_FLOATS;

/// The light of a surface that is not lit: a constant half light from everywhere.
fn half_light() -> Sh {
    std::array::from_fn(|i| if i < 27 && i % 9 == 0 { 0.5 } else { 0.0 })
}

/// An instance at `matrix` lit by `light`.
fn instance_of(matrix: Mat4, light: &Sh) -> [f32; INSTANCE_FLOATS] {
    let mut out = [0f32; INSTANCE_FLOATS];
    out[..16].copy_from_slice(&matrix.to_cols_array());
    out[16..].copy_from_slice(light);
    out
}

/// Floats of the material uniform (13 vectors, `water.wgsl`'s `Water`).
const UNIFORM_FLOATS: usize = 52;

impl WaterGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        camera_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("water"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/water.wgsl",
                include_str!("water.wgsl"),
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
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            9 => Float32x4, 10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4,
            14 => Float32x4, 15 => Float32x4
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
        let pipelines = [false, true].map(|opaque| {
            device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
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
                        blend: (!opaque).then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                // Tested against the opaque world, and not written by a see-through surface: what is under it shows.
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(opaque),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: multisample(samples, false),
                multiview_mask: None,
                cache: None,
            })
        });
        Self {
            pipelines,
            layout,
            batches: Vec::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
    }

    /// Rewrite the uniform of every batch whose modifiers run, at `time` seconds of the animation clock.
    pub(super) fn update(&self, queue: &wgpu::Queue, time: f64, srgb: bool) {
        for b in &self.batches {
            if let Some(a) = &b.animated {
                let mut frame = a.look.frame();
                a.animation.apply(time, &mut frame);
                queue.write_buffer(
                    &b.params,
                    0,
                    bytemuck::cast_slice(&uniform_of(&a.look, &frame, srgb)),
                );
            }
        }
    }

    /// Choose what is in range of the frame's eye: a surface is gone with the rest of its model (T04-195).
    pub(super) fn choose(&mut self, lod: &LodState) {
        for b in &mut self.batches {
            lod.update_pass(b.lod.as_mut());
        }
    }

    /// Instance `instance` of batch `batch` was moved to `matrix`.
    fn moved(&mut self, lod: &LodState, batch: usize, instance: usize, matrix: &Mat4) {
        if let Some(b) = self.batches.iter_mut().find(|b| b.source == batch) {
            lod.moved(b.lod.as_mut(), instance, matrix);
        }
    }

    /// Move instance `instance` of the batch given as number `batch` to `matrix` from the next frame on
    /// (T04-088: water a mover carries).
    pub(super) fn set_instance(
        &self,
        queue: &wgpu::Queue,
        batch: usize,
        instance: usize,
        matrix: Mat4,
        light: impl Fn(u32) -> Sh,
    ) -> Result<(), RenderError> {
        if !matrix.is_finite() {
            return Err(RenderError::World(
                "a water instance has a non-finite transform".into(),
            ));
        }
        let b = self
            .batches
            .iter()
            .find(|b| b.source == batch)
            .filter(|b| instance < b.count as usize)
            .ok_or_else(|| {
                RenderError::World(format!("water batch {batch} has no instance {instance}"))
            })?;
        queue.write_buffer(
            &b.instances,
            (instance * INSTANCE_FLOATS * 4) as u64,
            bytemuck::cast_slice(&instance_of(
                matrix,
                &if b.full_bright {
                    half_light()
                } else {
                    light(b.mesh)
                },
            )),
        );
        Ok(())
    }

    /// Draw the batches. The camera bind group must be set on `pass` already.
    pub(super) fn encode(&self, pass: &mut Drawing<'_>, meshes: &[GpuMesh]) {
        if self.batches.is_empty() {
            return;
        }
        let (opaque, clear): (Vec<&GpuWater>, Vec<&GpuWater>) =
            self.batches.iter().partition(|b| b.opaque);
        let mut bound = None;
        for b in opaque.into_iter().chain(clear) {
            if bound != Some(b.opaque) {
                pass.set_pipeline(&self.pipelines[usize::from(b.opaque)]);
                bound = Some(b.opaque);
            }
            let mesh = &meshes[b.mesh as usize];
            let Some(mask_uvs) = mesh.mask_uvs() else {
                continue;
            };
            pass.set_bind_group(1, &b.material, &[]);
            pass.set_vertex_buffer(0, mesh.place.vertices().slice(..));
            pass.set_vertex_buffer(1, b.instances.slice(..));
            pass.set_vertex_buffer(2, mask_uvs);
            pass.set_index_buffer(mesh.place.indices().slice(..));
            for run in Runs::in_range(b.lod.as_ref(), b.count) {
                pass.draw_indexed(mesh.place.range(), run);
            }
        }
    }
}

/// The material uniform of `b` drawn with `frame`'s numbers, on a target that is sRGB or not.
///
/// The original's water program: the waves' heights times the strength (heights below 0 count as 0), their frequency
/// one over the length (at least 0.01), each wave's direction `(cos d, 0, sin d)` with minus its offset, and the four
/// directions' sum, which the summed slope tilts the normal along; the bump map's mapping as a shade texture's.
fn uniform_of(b: &WaterBatch, frame: &WaterFrame, srgb: bool) -> [f32; UNIFORM_FLOATS] {
    let mut u = [0f32; UNIFORM_FLOATS];
    u[0..4].copy_from_slice(&frame.colour);
    let [su, sv, ou, ov] = frame.bump;
    let bump = ShadeMaterial::mapping([su, sv], [ou, ov], frame.bump_rotation);
    u[4..7].copy_from_slice(&bump[..3]);
    u[8..11].copy_from_slice(&bump[3..]);
    u[12..16].copy_from_slice(&b.mask.map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| t));
    u[16] = -b.fresnel;
    u[17] = 1.0;
    u[18] = if b.bump.is_some() {
        0.1 * b.ripple
    } else {
        0.0
    };
    u[19] = if srgb { 1.0 } else { 0.0 };
    u[20] = if b.mask.is_some() { 1.0 } else { 0.0 };
    // The weight of the plain bump sample against the scattered one.
    u[21] = 1.0 - 0.75 * b.scattering.clamp(0.0, 1.0);
    u[22] = b.flatness.max(1.0);
    u[23] = f32::from(u8::from(b.opaque));
    let strength = b.wave_strength.clamp(0.0, 2.0);
    let mut sum = [0.0f32; 2];
    for (i, [height, length, degrees, offset]) in frame.waves.into_iter().enumerate() {
        u[24 + i] = height.max(0.0) * strength;
        u[28 + i] = 1.0 / length.max(0.01);
        let (s, c) = degrees.to_radians().sin_cos();
        u[32 + 4 * i..36 + 4 * i].copy_from_slice(&[c, 0.0, s, -offset]);
        sum[0] += c;
        sum[1] += s;
    }
    u[48] = sum[0];
    u[50] = sum[1];
    u[51] = f32::from(u8::from(b.one_sided));
    u
}

/// What is wrong with batch `i`, if anything.
fn batch_problem(i: usize, b: &WaterBatch) -> Option<String> {
    let numbers = b
        .colour
        .iter()
        .chain(b.bump.iter().flat_map(|(_, t)| t))
        .chain(b.mask.iter().flat_map(|(_, t)| t))
        .chain(b.waves.iter().flatten())
        .chain([
            &b.fresnel,
            &b.ripple,
            &b.bump_rotation,
            &b.scattering,
            &b.wave_strength,
            &b.flatness,
        ])
        .all(|c| c.is_finite());
    if !numbers
        || !b.instances.iter().all(Mat4::is_finite)
        || b.animation.as_ref().is_some_and(|a| !a.is_valid())
    {
        return Some(format!("water batch {i} has a non-finite number"));
    }
    None
}

impl WorldGpu {
    /// Move instance `instance` of water batch `batch` to `transform`.
    pub(crate) fn set_water_transform(
        &mut self,
        queue: &wgpu::Queue,
        batch: usize,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        self.water
            .set_instance(queue, batch, instance, transform, |mesh| {
                self.water_light(mesh, transform)
            })?;
        self.water.moved(&self.lod, batch, instance, &transform);
        Ok(())
    }

    /// The level's light around the water surface `mesh` drawn at `transform`; a half light without lights.
    fn water_light(&self, mesh: u32, transform: Mat4) -> Sh {
        let bounds = self.meshes[mesh as usize].bounds;
        self.lights
            .as_ref()
            .map_or_else(half_light, |l| l.light(transform, bounds, Quat::IDENTITY).0)
    }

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
            if !self.meshes[mesh as usize].masked {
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
            let params = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("water material"),
                contents: bytemuck::cast_slice(&uniform_of(b, &b.frame(), self.srgb)),
                usage: if b.animation.is_some() {
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST
                } else {
                    wgpu::BufferUsages::UNIFORM
                },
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
            let matrices: Vec<f32> = b
                .instances
                .iter()
                .flat_map(|m| {
                    let light = if b.full_bright {
                        half_light()
                    } else {
                        self.water_light(mesh, *m)
                    };
                    instance_of(*m, &light)
                })
                .collect();
            let instances = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("water instances"),
                contents: bytemuck::cast_slice(&matrices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
            let animated = b.animation.clone().map(|animation| AnimatedWater {
                look: WaterBatch {
                    instances: Vec::new(),
                    animation: None,
                    ..b.clone()
                },
                animation,
            });
            built.push(GpuWater {
                lod: self.lod.batch_of(mesh, &b.instances),
                source: i,
                full_bright: b.full_bright,
                opaque: b.opaque,
                mesh,
                material,
                params,
                animated,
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
    use ss2_render_api::material_animation::{
        GraphCurve, GraphKind, MaterialCurve, MaterialTrack, WaterTarget,
    };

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
            bump_rotation: 0.0,
            scattering: 0.8,
            mask: None,
            colour: [0.6, 0.75, 0.6, 0.6],
            fresnel: 0.2,
            ripple: 0.95,
            // `1_2_ApproachingVillage`'s river.
            waves: [
                [0.15, 1.0, 0.0, 0.0],
                [0.025, 0.5, 30.0, 0.0],
                [0.01, 0.25, 60.0, 0.0],
                [0.0, 0.5, 90.0, 0.0],
            ],
            wave_strength: 1.0,
            flatness: 1000.0,
            full_bright: false,
            opaque: false,
            one_sided: false,
            animation: None,
            instances: vec![Mat4::IDENTITY],
        }
    }

    #[test]
    fn the_uniform_holds_the_look_and_the_waves() {
        let b = batch();
        let u = uniform_of(&b, &b.frame(), true);
        assert_eq!(&u[0..4], &[0.6, 0.75, 0.6, 0.6]);
        assert_eq!(&u[4..12], &[2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        assert_eq!(&u[16..20], &[-0.2, 1.0, 0.095, 1.0]);
        assert!((u[21] - 0.4).abs() < 1e-6, "{}", u[21]);
        assert_eq!(&u[24..28], &[0.15, 0.025, 0.01, 0.0]);
        assert_eq!(&u[28..32], &[1.0, 2.0, 4.0, 2.0]);
        assert_eq!(&u[32..36], &[1.0, 0.0, 0.0, -0.0]);
        assert!((u[37] - 0.0).abs() < 1e-6 && (u[38] - 0.5).abs() < 1e-6);
        // The directions' sum: 0, 30, 60 and 90 degrees.
        assert!((u[48] - (1.0 + 0.866_025_4 + 0.5)).abs() < 1e-5);
        assert!((u[50] - (0.5 + 0.866_025_4 + 1.0)).abs() < 1e-5);
        let mut flat = batch();
        flat.bump = None;
        flat.wave_strength = 0.0;
        let u = uniform_of(&flat, &flat.frame(), false);
        assert_eq!(u[18..20], [0.0, 0.0]);
        assert_eq!(&u[24..28], &[0.0; 4]);
    }

    #[test]
    fn the_modifiers_move_the_waves_and_the_bump_map() {
        let mut b = batch();
        let ramp = |to: f32| {
            MaterialCurve::Graph(GraphCurve {
                kind: GraphKind::Ramp,
                stretch: [1.0, 1.0],
                points: vec![[0.0, 0.0], [1.0, to]],
            })
        };
        b.animation = Some(Arc::new(WaterAnimation {
            tracks: vec![
                MaterialTrack {
                    target: WaterTarget::Wave { wave: 0, value: 3 },
                    period: 5.0,
                    curve: ramp(1.0),
                },
                MaterialTrack {
                    target: WaterTarget::BumpOffset { axis: 1 },
                    period: 30.0,
                    curve: ramp(-1.0),
                },
            ],
        }));
        let mut frame = b.frame();
        b.animation.as_ref().unwrap().apply(7.5, &mut frame);
        let u = uniform_of(&b, &frame, true);
        assert_eq!(u[35], -0.5, "the first wave has moved half a length on");
        assert_eq!(u[10], -0.25, "the bump map has scrolled a quarter");
        assert_eq!(batch_problem(0, &b), None);
    }

    #[test]
    fn a_batch_needs_finite_numbers() {
        assert_eq!(batch_problem(0, &batch()), None);
        let mut b = batch();
        b.ripple = f32::NAN;
        assert!(batch_problem(0, &b).is_some());
        let mut b = batch();
        b.waves[2][1] = f32::INFINITY;
        assert!(batch_problem(0, &b).is_some());
    }
}
