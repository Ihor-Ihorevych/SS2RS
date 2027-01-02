//! Ground crumbs (RFC 0013 amendment 14, T04-064): fields of grass tufts and pebbles, many small copies of a few
//! meshes each with its own matrix and colour, drawn after the static world with their own instanced pipeline.
//!
//! A field is cut into tiles; every frame a tile is skipped when it lies outside the view or farther than the
//! field's draw distance, and the shader drops each crumb past that distance and thins the last
//! [`CrumbField::fade_length`] metres out by raising the alpha cutoff (the original passes the same fade start and
//! end to its crumb shader). As the original does, both lengths are multiplied by the view's
//! `1 / tan(horizontal fov / 2)`: a narrower view, such as a zoom, draws farther. The view-distance option multiplies
//! both too, in the shader as in the choice of the tiles (T04-190). The light is the
//! field's own directional light with its ambient term, not the world pass's headlight.
//!
//! The tiles are drawn nearest first (T04-156): a crumb is cut out by its alpha, so its pixels cannot be spared by the
//! depth the near ones wrote unless those come first, and the grass is most of what a weak chip does in a meadow.

use std::cell::RefCell;
use std::ops::Range;

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::{Aabb, Frustum, Projection, Visibility};

use super::{
    DEPTH_FORMAT, GpuMesh, MeshHandle, TextureHandle, WorldGpu, coverage_options,
    coverage_write_mask, multisample,
};
use crate::context::RenderError;
use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// One part of a crumb model: a mesh with its look (like a [`super::WorldBatch`] without instances).
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbPart {
    /// What to draw.
    pub mesh: MeshHandle,
    /// The base-colour texture; `None` draws the tint alone.
    pub texture: Option<TextureHandle>,
    /// Multiplies the texture (linear RGBA).
    pub tint: [f32; 4],
    /// Texels whose alpha is below this are not drawn; `None` draws all (until the fade).
    pub alpha_cutoff: Option<f32>,
    /// Not lit: the part shows `texture * colour * 2` whatever the field's light (the game's "full bright" shade
    /// material, which the grass tufts are; the pebbles are lit).
    pub full_bright: bool,
}

/// One crumb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrumbInstance {
    /// Model-to-world matrix; its translation is the point the draw distance is measured from.
    pub transform: Mat4,
    /// Linear RGB that multiplies the texture.
    pub colour: [f32; 3],
}

/// The crumbs of one model in one tile: a range of [`CrumbField::instances`].
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbRun {
    /// Index into [`CrumbField::models`].
    pub model: u32,
    /// The crumbs.
    pub instances: Range<u32>,
}

/// A box of crumbs that is drawn or skipped as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbTile {
    /// A world-space box that holds every crumb of the tile.
    pub bounds: Aabb,
    /// The crumbs, by model.
    pub runs: Vec<CrumbRun>,
}

/// The directional light of a field: a crumb shows `texture * colour * 4 * (ambient + light * sh(n . -direction))`,
/// `sh` the second-order spherical-harmonics response to one directional light (a softened cosine), the light term
/// worked in the stored values and made linear on an sRGB target (the game's lit shade programs multiply their
/// constant colour by the light and by 4). Without a light the term is 2 (they double it when full bright).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrumbLighting {
    /// The light's RGB as the game stores it (sRGB-encoded, 0 to 1).
    pub colour: [f32; 3],
    /// The ambient RGB as the game stores it.
    pub ambient: [f32; 3],
    /// The unit direction the light travels in.
    pub direction: Vec3,
}

/// One field of crumbs ([`crate::Renderer::set_crumbs`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CrumbField {
    /// The vis box whose group the field is in (`Renderer::set_vis_boxes`): past that box's distance none is drawn.
    pub vis_box: Option<usize>,
    /// The draw distance from the eye, metres, in a view 90 degrees wide (the renderer scales it by the view).
    pub max_distance: f32,
    /// How many metres before `max_distance` the crumbs start to thin out (0: they stop at once).
    pub fade_length: f32,
    /// The light; `None` shows the crumbs' colour alone.
    pub light: Option<CrumbLighting>,
    /// The models the runs name, each a list of parts.
    pub models: Vec<Vec<CrumbPart>>,
    /// The tiles.
    pub tiles: Vec<CrumbTile>,
    /// Every crumb of the field.
    pub instances: Vec<CrumbInstance>,
}

/// A field on the GPU.
struct GpuField {
    vis_box: Option<usize>,
    max_distance: f32,
    uniform: wgpu::BindGroup,
    instances: wgpu::Buffer,
    /// Per model, its parts.
    models: Vec<Vec<GpuPart>>,
    tiles: Vec<CrumbTile>,
}

/// A [`CrumbPart`] on the GPU.
struct GpuPart {
    mesh: u32,
    material: wgpu::BindGroup,
    /// Whether the field's light falls on it.
    lit: bool,
}

/// The crumb pipelines and the fields they draw.
pub(super) struct CrumbsGpu {
    pipeline: wgpu::RenderPipeline,
    /// For the parts that are not lit, whose pixels need not work out a light (T04-155).
    unlit_pipeline: wgpu::RenderPipeline,
    field_layout: wgpu::BindGroupLayout,
    fields: Vec<GpuField>,
    /// The tiles drawn this frame (field, tile, squared distance of the box's nearest point), kept to spare an allocation.
    visible: RefCell<Vec<(u32, u32, f32)>>,
}

/// Bytes of one instance: a matrix and an RGBA colour.
const INSTANCE_BYTES: u64 = 80;

impl CrumbsGpu {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        camera_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("crumbs"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "world/crumbs.wgsl",
                include_str!("crumbs.wgsl"),
            )),
        });
        let field_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crumb field layout"),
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crumbs layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(material_layout),
                Some(&field_layout),
            ],
            immediate_size: 0,
        });
        let vertex_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attributes = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4
        ];
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<ss2_render_api::scene_data::MeshVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vertex_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: INSTANCE_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attributes,
            }),
        ];
        let mut constants = coverage_options(samples).constants.to_vec();
        let make = |constants: &[(&str, f64)]| {
            device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
                label: Some("crumbs"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_crumb"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_crumb"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: coverage_write_mask(samples),
                    })],
                }),
                // Two-sided like the world pass: a tuft's blades are single quads.
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: multisample(samples, true),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = make(&constants);
        constants.push(("UNLIT", 1.0));
        let unlit_pipeline = make(&constants);
        Self {
            pipeline,
            unlit_pipeline,
            field_layout,
            fields: Vec::new(),
            visible: RefCell::default(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.fields.clear();
    }

    /// Draw the fields' tiles that `frustum` and the draw distance from `eye` (times `scale`, [`view_scale`]) keep.
    /// The camera bind group must be set on `pass` already.
    pub(super) fn encode(
        &self,
        pass: &mut Drawing<'_>,
        meshes: &[GpuMesh],
        eye: Vec3,
        frustum: &Frustum,
        scale: f32,
        drawn: impl Fn(Option<usize>) -> bool,
    ) {
        if self.fields.is_empty() {
            return;
        }
        let mut visible = self.visible.borrow_mut();
        visible.clear();
        for (f, field) in (0u32..).zip(&self.fields) {
            if !drawn(field.vis_box) {
                continue;
            }
            for (t, tile) in (0u32..).zip(&field.tiles) {
                if tile_visible(tile.bounds, eye, field.max_distance * scale, frustum) {
                    visible.push((
                        f,
                        t,
                        eye.distance_squared(eye.clamp(tile.bounds.min, tile.bounds.max)),
                    ));
                }
            }
        }
        // Stable: tiles as far from the eye as each other keep their order, and so does the picture where they overlap.
        visible.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut set = None;
        let mut bound = u32::MAX;
        for &(f, t, _) in visible.iter() {
            let field = &self.fields[f as usize];
            if bound != f {
                bound = f;
                pass.set_bind_group(2, &field.uniform, &[]);
                pass.set_vertex_buffer(1, field.instances.slice(..));
            }
            let tile = &field.tiles[t as usize];
            for run in &tile.runs {
                for part in &field.models[run.model as usize] {
                    if set != Some(part.lit) {
                        set = Some(part.lit);
                        pass.set_pipeline(if part.lit {
                            &self.pipeline
                        } else {
                            &self.unlit_pipeline
                        });
                    }
                    let mesh = &meshes[part.mesh as usize];
                    pass.set_bind_group(1, &part.material, &[]);
                    pass.set_vertex_buffer(0, mesh.place.vertices().slice(..));
                    pass.set_index_buffer(mesh.place.indices().slice(..));
                    pass.draw_indexed(mesh.place.range(), run.instances.clone());
                }
            }
        }
    }
}

/// The factor on every field's draw distance and fade length in a view with this projection: the original's
/// `1 / tan(horizontal fov / 2)`; 1 for an orthographic view. The shader reads the same number from its matrix.
pub(super) fn view_scale(projection: &Projection, aspect: f32) -> f32 {
    match projection {
        Projection::Perspective { fov_y, .. } => 1.0 / ((fov_y * 0.5).tan() * aspect),
        Projection::Orthographic { .. } => 1.0,
    }
}

/// Whether a tile whose box is `bounds` is drawn: it is within `max_distance` of `eye` and not outside `frustum`.
fn tile_visible(bounds: Aabb, eye: Vec3, max_distance: f32, frustum: &Frustum) -> bool {
    let nearest = eye.clamp(bounds.min, bounds.max);
    nearest.distance_squared(eye) <= max_distance * max_distance
        && frustum.test_aabb(bounds) != Visibility::Outside
}

/// What is wrong with `field` (index `i`), if anything.
fn field_problem(i: usize, field: &CrumbField) -> Option<String> {
    if !(field.max_distance.is_finite() && field.max_distance >= 0.0)
        || !(field.fade_length.is_finite() && field.fade_length >= 0.0)
    {
        return Some(format!(
            "crumb field {i} has draw distance {} and fade {}",
            field.max_distance, field.fade_length
        ));
    }
    if let Some(l) = field.light
        && (!l.direction.is_finite() || l.colour.iter().chain(&l.ambient).any(|c| !c.is_finite()))
    {
        return Some(format!("crumb field {i} has a non-finite light"));
    }
    if field
        .instances
        .iter()
        .any(|c| !c.transform.is_finite() || !c.colour.iter().all(|x| x.is_finite()))
    {
        return Some(format!("crumb field {i} has a non-finite crumb"));
    }
    let count = field.instances.len();
    for (t, tile) in field.tiles.iter().enumerate() {
        if !(tile.bounds.min.is_finite() && tile.bounds.max.is_finite()) {
            return Some(format!("crumb field {i} tile {t} is not finite"));
        }
        for run in &tile.runs {
            if run.model as usize >= field.models.len()
                || run.instances.start > run.instances.end
                || run.instances.end as usize > count
            {
                return Some(format!(
                    "crumb field {i} tile {t} names model {} of {} or crumbs {:?} of {count}",
                    run.model,
                    field.models.len(),
                    run.instances
                ));
            }
        }
    }
    None
}

impl WorldGpu {
    /// Replace the crumb fields drawn. Nothing changes if it returns an error.
    pub(crate) fn set_crumbs(
        &mut self,
        device: &wgpu::Device,
        fields: Vec<CrumbField>,
    ) -> Result<(), RenderError> {
        let mut built = Vec::with_capacity(fields.len());
        for (i, field) in fields.into_iter().enumerate() {
            if let Some(problem) = field_problem(i, &field) {
                return Err(RenderError::World(problem));
            }
            let mut models = Vec::with_capacity(field.models.len());
            for parts in &field.models {
                let mut gpu_parts = Vec::with_capacity(parts.len());
                for p in parts {
                    let mesh = self.mesh_index(p.mesh)?;
                    let texture = p.texture.map(|t| self.texture(t)).transpose()?;
                    let cutoff = p.alpha_cutoff.unwrap_or(0.0);
                    if !p.tint.iter().all(|c| c.is_finite()) || !cutoff.is_finite() {
                        return Err(RenderError::World(format!(
                            "crumb field {i} has a part with a non-finite tint or cutoff"
                        )));
                    }
                    let (view, sampler) = match texture {
                        Some(t) => (&t.view, self.wrap(t)),
                        None => (&self.white, &self.samplers[3]),
                    };
                    let material =
                        self.material(device, view, sampler, p.tint, cutoff, p.full_bright, None);
                    gpu_parts.push(GpuPart {
                        mesh,
                        material,
                        lit: field.light.is_some() && !p.full_bright,
                    });
                }
                models.push(gpu_parts);
            }
            if field.instances.is_empty() {
                continue;
            }
            // On a target that is not sRGB the pass works in sRGB values, so the colours are encoded the same way.
            let mut data: Vec<f32> = Vec::with_capacity(field.instances.len() * 20);
            for c in &field.instances {
                data.extend_from_slice(&c.transform.to_cols_array());
                let colour = if self.srgb {
                    c.colour
                } else {
                    c.colour.map(super::linear_to_srgb)
                };
                data.extend_from_slice(&colour);
                data.push(1.0);
            }
            let instances = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("crumb instances"),
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let mut uniform = [0f32; 16];
            uniform[7] = if self.srgb { 1.0 } else { 0.0 };
            if let Some(l) = field.light {
                uniform[..3].copy_from_slice(&l.colour);
                uniform[3] = 1.0;
                uniform[4..7].copy_from_slice(&l.ambient);
                uniform[8..11].copy_from_slice(&l.direction.normalize_or(Vec3::NEG_Y).to_array());
            }
            uniform[12] = field.max_distance;
            uniform[13] = field.fade_length.min(field.max_distance);
            let buffer = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("crumb field"),
                contents: bytemuck::cast_slice(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let uniform = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("crumb field"),
                layout: &self.crumbs.field_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            built.push(GpuField {
                vis_box: field.vis_box,
                max_distance: field.max_distance,
                uniform,
                instances,
                models,
                tiles: field.tiles,
            });
        }
        self.crumbs.fields = built;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::{Camera, Projection};

    fn field() -> CrumbField {
        CrumbField {
            vis_box: None,
            max_distance: 30.0,
            fade_length: 5.0,
            light: None,
            models: vec![Vec::new()],
            tiles: vec![CrumbTile {
                bounds: Aabb::new(Vec3::ZERO, Vec3::ONE),
                runs: vec![CrumbRun {
                    model: 0,
                    instances: 0..1,
                }],
            }],
            instances: vec![CrumbInstance {
                transform: Mat4::IDENTITY,
                colour: [1.0; 3],
            }],
        }
    }

    #[test]
    fn a_tile_is_kept_by_distance_and_view() {
        // Looking down -Z from 10 m in front of the unit box.
        let camera = Camera {
            position: Vec3::new(0.5, 0.5, 10.0),
            ..Camera::default()
        };
        let frustum = Frustum::from_camera(&camera, 1.0);
        let b = Aabb::new(Vec3::ZERO, Vec3::ONE);
        assert!(tile_visible(b, camera.position, 30.0, &frustum));
        assert!(!tile_visible(b, camera.position, 8.0, &frustum));
        let behind = Aabb::new(Vec3::new(0.0, 0.0, 20.0), Vec3::new(1.0, 1.0, 21.0));
        assert!(!tile_visible(behind, camera.position, 30.0, &frustum));
    }

    #[test]
    fn the_draw_distance_scales_with_the_field_of_view() {
        // 90 degrees across a 16:9 view: the original's factor 1 / tan(hfov / 2) is 1.
        let aspect = 16.0_f32 / 9.0;
        let camera = |fov_y: f32| Camera {
            projection: Projection::Perspective { fov_y, near: 0.1 },
            ..Camera::default()
        };
        let wide = camera(2.0 * (1.0 / aspect).atan());
        assert!((view_scale(&wide.projection, aspect) - 1.0).abs() < 1e-5);
        // A narrower view (a zoom) draws farther, and the shader's reading of the matrix agrees.
        let narrow = camera(0.3);
        let scale = view_scale(&narrow.projection, aspect);
        assert!(scale > 3.0);
        let m = narrow.view_projection(aspect);
        assert!((scale - m.row(0).truncate().length()).abs() < 1e-4);
    }

    #[test]
    fn broken_fields_are_named() {
        assert_eq!(field_problem(0, &field()), None);
        let mut f = field();
        f.tiles[0].runs[0].instances = 0..2;
        assert!(field_problem(0, &f).is_some());
        let mut f = field();
        f.tiles[0].runs[0].model = 1;
        assert!(field_problem(0, &f).is_some());
        let mut f = field();
        f.max_distance = f32::NAN;
        assert!(field_problem(0, &f).is_some());
        let mut f = field();
        f.instances[0].colour[1] = f32::INFINITY;
        assert!(field_problem(0, &f).is_some());
    }
}
