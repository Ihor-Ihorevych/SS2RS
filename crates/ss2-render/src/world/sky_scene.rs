//! The models of the sky's own little scene (RFC 0013 amendment 75, T04-187): a far skyline, a whirl of clouds, light
//! cones. A level places them by its sky entity, out of the way; they are drawn right after the sky, seen from the sky's
//! viewer and turned with the camera, behind everything of the world.
//!
//! They hide each other by their depth as anything does, in a thin slice at the far end of the depth buffer
//! ([`SKY_DEPTH`]) that nothing of the world reaches.

use std::collections::HashSet;

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;

use super::{WorldGpu, matrix_key};
use crate::drawing::Drawing;
use crate::made::NotedDevice;

/// The nearest depth of the sky's scene (depth is reverse-Z, far is 0): the world's at 50 km with a near plane of 5 cm.
pub(crate) const SKY_DEPTH: f32 = 1e-6;

/// What puts the sky's scene, seen by `camera` from its viewer, behind the world.
pub(super) fn view_projection(camera: &Camera, aspect: f32) -> Mat4 {
    Mat4::from_scale(Vec3::new(1.0, 1.0, SKY_DEPTH)) * camera.view_projection(aspect)
}

/// Which placements are part of the sky, and the camera they are seen with.
pub(super) struct SkyScene {
    placements: HashSet<[u32; 16]>,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
}

impl SkyScene {
    pub(super) fn new(device: &wgpu::Device, camera_layout: &wgpu::BindGroupLayout) -> Self {
        let camera = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("sky scene camera"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky scene camera"),
            layout: camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        Self {
            placements: HashSet::new(),
            camera,
            camera_group,
        }
    }

    pub(super) fn clear(&mut self) {
        self.placements.clear();
    }

    /// Which of a batch's `instances`, the first of them `first` in the instance buffer, are part of the sky.
    pub(super) fn among(&self, first: u32, instances: &[Mat4]) -> Vec<u32> {
        if self.placements.is_empty() {
            return Vec::new();
        }
        (first..)
            .zip(instances)
            .filter(|(_, m)| self.placements.contains(&matrix_key(m)))
            .map(|(i, _)| i)
            .collect()
    }

    /// The world's camera uniform for `camera` at the sky's viewer: no fog. `lit`: whether the world has lights.
    pub(super) fn update_camera(
        &self,
        queue: &wgpu::Queue,
        camera: &Camera,
        view_projection: Mat4,
        lit: f32,
    ) {
        if self.placements.is_empty() {
            return;
        }
        let mut uniform = [0f32; 32];
        uniform[..16].copy_from_slice(&view_projection.to_cols_array());
        uniform[16..19].copy_from_slice(&camera.forward().to_array());
        uniform[20..23].copy_from_slice(&camera.position.to_array());
        uniform[31] = lit;
        queue.write_buffer(&self.camera, 0, bytemuck::cast_slice(&uniform));
    }
}

impl WorldGpu {
    /// Make the placements with exactly these matrices part of the sky, seen from `viewer`. Replaces the earlier ones;
    /// call it before the batches are set.
    pub(crate) fn set_sky_placements(&mut self, viewer: Vec3, placements: &[Mat4]) {
        self.sky_viewer = viewer;
        self.sky_scene.placements = placements
            .iter()
            .filter(|m| m.is_finite())
            .map(matrix_key)
            .collect();
        self.kept_list.make_again();
    }

    /// Draw the sky's models: the solid ones, then the blended ones, the farthest first.
    pub(super) fn encode_sky_models(&self, pass: &mut Drawing<'_>) {
        let Some(instances) = &self.instances else {
            return;
        };
        if self.sky_scene.placements.is_empty() || !self.draw_static {
            return;
        }
        pass.set_bind_group(0, &self.sky_scene.camera_group, &[]);
        let mut blended = Vec::new();
        for b in &self.batches {
            // Seen from as near as the sky is, a model shows its finest level.
            if b.in_sky.is_empty() || !b.lod.as_ref().is_none_or(|l| l.is_finest()) {
                continue;
            }
            if b.look.blend.is_some() {
                blended.extend(b.in_sky.iter().map(|&i| {
                    let placed = b.placed[(i - b.instances.start) as usize];
                    let centre = (placed.min + placed.max) * 0.5;
                    (centre.distance_squared(self.sky_viewer), b, i)
                }));
                continue;
            }
            let mesh = &self.meshes[b.mesh as usize];
            for &i in &b.in_sky {
                let run = i..i + 1;
                pass.set_vertex_buffer(1, instances.slice(..));
                self.bind_mesh(pass, mesh);
                if !b.look.replaced {
                    pass.set_pipeline(self.pipeline_of(b, &run));
                    pass.set_bind_group(1, &b.look.material, &[]);
                    pass.draw_indexed(mesh.place.range(), run.clone());
                }
                if !b.look.passes.is_empty() {
                    self.draw_batch_passes(pass, b, run, None);
                }
            }
        }
        // Stable: the parts of one model keep their order.
        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, b, i) in blended {
            self.draw_blended_batch(pass, instances, b, i..i + 1);
        }
    }
}
