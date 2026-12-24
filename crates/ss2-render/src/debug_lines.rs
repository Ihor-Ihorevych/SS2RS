//! The GPU line-list pass for `ss2_render_api::DebugDraw` (roadmap T04-018b, `docs/DEBUG_DRAW.md`).
//!
//! [`DebugDraw::lines()`](ss2_render_api::DebugDraw::lines) is drawn as a plain line list, one draw call
//! per [`DebugLine::depth_test`](ss2_render_api::DebugLine::depth_test) value: the depth-tested lines use
//! the world's own depth buffer from this frame (so a line behind nearer world or skinned geometry is
//! hidden, [`crate::world::WorldGpu::encode`] draws this after both), the always-on-top ones never are.
//! Both pipelines share one shader (`debug_lines.wgsl`) and one camera uniform (the view-projection matrix
//! only; debug lines are flat-coloured, no lighting or fog).
//!
//! Labels ([`DebugDraw::project_labels`](ss2_render_api::DebugDraw::project_labels)) are not drawn here:
//! [`crate::debug_lines::push_debug_labels`] turns them into [`crate::UiFrame`] text runs for the existing
//! 2D text path instead of a third pipeline.

use ss2_core::math::Mat4;
use ss2_render_api::{DebugLine, ScreenLabel};
use wgpu::util::DeviceExt;

use crate::UiFrame;
use crate::world::{DEPTH_FORMAT, multisample};

/// One debug-line vertex: a world-space position and a straight (non-premultiplied) linear colour.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DebugVertex {
    position: [f32; 3],
    color: [f32; 4],
}

/// The GPU side of the debug-line pass: owned by [`crate::world::WorldGpu`] so it can share the world's
/// depth buffer within the same render pass.
pub(crate) struct DebugLinesGpu {
    camera_buffer: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    /// Depth-tested against the world's depth buffer (`DebugLine::depth_test` is `true`).
    tested_pipeline: wgpu::RenderPipeline,
    /// Always drawn on top (`DebugLine::depth_test` is `false`).
    always_pipeline: wgpu::RenderPipeline,
    tested_vertices: Option<(wgpu::Buffer, u32)>,
    always_vertices: Option<(wgpu::Buffer, u32)>,
}

impl DebugLinesGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("debug lines"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "debug_lines.wgsl",
                include_str!("debug_lines.wgsl"),
            )),
        });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("debug lines camera"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("debug lines camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("debug lines camera"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("debug lines layout"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<DebugVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })];
        let make_pipeline = |label: &str, compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::LineList,
                    ..wgpu::PrimitiveState::default()
                },
                // Never writes depth: a debug line must not hide world geometry drawn after it, or another
                // debug line behind it.
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: multisample(samples, false),
                multiview_mask: None,
                cache,
            })
        };
        Self {
            // Reverse-Z (`crate::world`): a fragment at least as close as what is already there passes.
            tested_pipeline: make_pipeline(
                "debug lines (depth test)",
                wgpu::CompareFunction::GreaterEqual,
            ),
            always_pipeline: make_pipeline(
                "debug lines (always on top)",
                wgpu::CompareFunction::Always,
            ),
            camera_buffer,
            camera_group,
            tested_vertices: None,
            always_vertices: None,
        }
    }

    /// Write this frame's view-projection matrix (debug lines are flat-coloured: no lighting or fog term).
    pub(crate) fn update_camera(&self, queue: &wgpu::Queue, view_projection: Mat4) {
        queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::cast_slice(&view_projection.to_cols_array()),
        );
    }

    /// Replace the lines drawn from the next [`DebugLinesGpu::encode`] on, split by
    /// [`DebugLine::depth_test`]. Lines with a non-finite endpoint or colour are dropped (`DebugDraw`'s own
    /// contract already keeps these out, but a GPU buffer must never receive NaN/Inf regardless).
    pub(crate) fn set_lines(&mut self, device: &wgpu::Device, lines: &[DebugLine]) {
        let mut tested = Vec::with_capacity(lines.len() * 2);
        let mut always = Vec::with_capacity(lines.len() * 2);
        for line in lines {
            let color = [
                f32::from(line.color.0[0]) / 255.0,
                f32::from(line.color.0[1]) / 255.0,
                f32::from(line.color.0[2]) / 255.0,
                f32::from(line.color.0[3]) / 255.0,
            ];
            if !line.from.is_finite() || !line.to.is_finite() {
                continue;
            }
            let out = if line.depth_test {
                &mut tested
            } else {
                &mut always
            };
            out.push(DebugVertex {
                position: line.from.to_array(),
                color,
            });
            out.push(DebugVertex {
                position: line.to.to_array(),
                color,
            });
        }
        self.tested_vertices = vertex_buffer(device, &tested);
        self.always_vertices = vertex_buffer(device, &always);
    }

    /// Draw the lines set by [`DebugLinesGpu::set_lines`] into `pass`, depth-tested ones first (so a line
    /// hidden behind geometry never fights for the same pixel as an always-on-top one, though both draw in
    /// the colour of the last call to win in practice since depth write stays off for both).
    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.tested_vertices.is_none() && self.always_vertices.is_none() {
            return;
        }
        pass.set_bind_group(0, &self.camera_group, &[]);
        if let Some((buffer, count)) = &self.tested_vertices {
            pass.set_pipeline(&self.tested_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let Some((buffer, count)) = &self.always_vertices {
            pass.set_pipeline(&self.always_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }
}

fn vertex_buffer(device: &wgpu::Device, vertices: &[DebugVertex]) -> Option<(wgpu::Buffer, u32)> {
    if vertices.is_empty() {
        return None;
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("debug lines vertices"),
        contents: bytemuck::cast_slice(vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    Some((buffer, vertices.len() as u32))
}

/// Add `labels` (from [`ss2_render_api::DebugDraw::project_labels`], called with the real window size in
/// pixels) to `frame` as left-aligned text runs of `size` canvas units, through the existing 2D text path
/// rather than a GPU pass of their own. `canvas` must be [`ss2_ui::Canvas::fit`] of that same window size:
/// `project_labels` places labels in window pixels, and a [`UiFrame`] draws in the UI's virtual canvas, so
/// each position is converted back with [`ss2_ui::Canvas::to_canvas`] (the same conversion the renderer
/// itself undoes when it draws the frame) rather than assuming the two ever coincide.
pub fn push_debug_labels(
    frame: &mut UiFrame,
    labels: &[ScreenLabel],
    canvas: &ss2_ui::Canvas,
    size: f32,
) {
    for label in labels {
        let pixel = ss2_ui::Vec2 {
            x: label.position.x,
            y: label.position.y,
        };
        frame.text(
            canvas.to_canvas(pixel),
            label.text.clone(),
            size,
            ss2_ui::Color([
                f32::from(label.color.0[0]) / 255.0,
                f32::from(label.color.0[1]) / 255.0,
                f32::from(label.color.0[2]) / 255.0,
                f32::from(label.color.0[3]) / 255.0,
            ]),
            ss2_ui::TextAlign::Left,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UiCommand;
    use ss2_render_api::DebugColor;
    use ss2_ui::{Canvas, TextAlign};

    #[test]
    fn labels_become_left_aligned_text_converted_from_window_pixels_to_canvas_units() {
        let canvas = Canvas::fit(1920, 1080).unwrap();
        let labels = [ScreenLabel {
            position: ss2_core::math::Vec2::new(960.0, 540.0),
            text: "hp 100".to_owned(),
            color: DebugColor::WHITE,
        }];
        let mut frame = UiFrame::new();
        push_debug_labels(&mut frame, &labels, &canvas, 16.0);
        assert_eq!(frame.commands().len(), 1);
        let UiCommand::Text(run) = &frame.commands()[0] else {
            panic!("expected a text run");
        };
        assert_eq!(run.text, "hp 100");
        assert_eq!(run.align, TextAlign::Left);
        assert_eq!(run.size, 16.0);
        // A 1920x1080 window matches the virtual canvas one to one: no scale, no offset.
        assert!((run.pos.x - 960.0).abs() < 1e-3 && (run.pos.y - 540.0).abs() < 1e-3);
    }

    #[test]
    fn no_labels_push_no_commands() {
        let canvas = Canvas::fit(800, 600).unwrap();
        let mut frame = UiFrame::new();
        push_debug_labels(&mut frame, &[], &canvas, 16.0);
        assert!(frame.is_empty());
    }
}
