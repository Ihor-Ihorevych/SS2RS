//! A render pass that is told only what it does not know yet (T03-104).
//!
//! Everything a pass is told costs the processor twice: when it is recorded, and when the finished recording is checked
//! and handed to the driver. A world's draws have much in common with the ones before them (the coordinates a mesh
//! does not have, the material and the mesh of the next tile of grass), so what is bound already is not bound again, and
//! instances that go on where the last draw ended are drawn with it. The picture is the same: the draws keep their order.

use std::ops::Range;

/// See the module docs. The calls are those of [`wgpu::RenderPass`].
pub(crate) struct Drawing<'e> {
    pass: wgpu::RenderPass<'e>,
    pipeline: Option<wgpu::RenderPipeline>,
    groups: [Option<wgpu::BindGroup>; 4],
    vertices: [Option<Piece>; 8],
    indices: Option<Piece>,
    /// The last draw, held back until it is known whether the next one goes on from it: its indices and instances.
    held: Option<(Range<u32>, Range<u32>)>,
    /// How many calls the pass had.
    #[cfg(test)]
    told: u32,
}

/// A slice of a buffer.
#[derive(PartialEq)]
struct Piece {
    buffer: wgpu::Buffer,
    offset: u64,
    size: u64,
}

impl Piece {
    fn is(&self, slice: &wgpu::BufferSlice<'_>) -> bool {
        self.offset == slice.offset() && self.size == slice.size() && self.buffer == *slice.buffer()
    }

    fn of(slice: &wgpu::BufferSlice<'_>) -> Self {
        Self {
            buffer: slice.buffer().clone(),
            offset: slice.offset(),
            size: slice.size(),
        }
    }
}

impl<'e> Drawing<'e> {
    pub(crate) fn new(pass: wgpu::RenderPass<'e>) -> Self {
        Self {
            pass,
            pipeline: None,
            groups: [const { None }; 4],
            vertices: [const { None }; 8],
            indices: None,
            held: None,
            #[cfg(test)]
            told: 0,
        }
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: &wgpu::RenderPipeline) {
        if self.pipeline.as_ref() != Some(pipeline) {
            self.tell();
            self.pass.set_pipeline(pipeline);
            self.pipeline = Some(pipeline.clone());
        }
    }

    /// `_offsets`: a group with offsets is not for this pass.
    pub(crate) fn set_bind_group(
        &mut self,
        index: u32,
        group: &wgpu::BindGroup,
        _offsets: &[wgpu::DynamicOffset; 0],
    ) {
        if self.groups[index as usize].as_ref() != Some(group) {
            self.tell();
            self.pass.set_bind_group(index, group, &[]);
            self.groups[index as usize] = Some(group.clone());
        }
    }

    /// What is drawn from here on lies between the depths 0 and `nearest`; `size` is the target's.
    pub(crate) fn set_depth_range(&mut self, size: (u32, u32), nearest: f32) {
        self.tell();
        self.pass
            .set_viewport(0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, nearest);
    }

    pub(crate) fn set_vertex_buffer(&mut self, slot: u32, slice: wgpu::BufferSlice<'_>) {
        if !self.vertices[slot as usize]
            .as_ref()
            .is_some_and(|p| p.is(&slice))
        {
            self.tell();
            self.pass.set_vertex_buffer(slot, slice);
            self.vertices[slot as usize] = Some(Piece::of(&slice));
        }
    }

    /// `slice` holds indices of 32 bits.
    pub(crate) fn set_index_buffer(&mut self, slice: wgpu::BufferSlice<'_>) {
        if !self.indices.as_ref().is_some_and(|p| p.is(&slice)) {
            self.tell();
            self.pass.set_index_buffer(slice, wgpu::IndexFormat::Uint32);
            self.indices = Some(Piece::of(&slice));
        }
    }

    pub(crate) fn draw_indexed(&mut self, indices: Range<u32>, instances: Range<u32>) {
        match &mut self.held {
            Some((held, on)) if *held == indices && on.end == instances.start => {
                on.end = instances.end;
            }
            _ => {
                self.tell();
                self.held = Some((indices, instances));
            }
        }
    }

    pub(crate) fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.tell();
        self.pass.draw(vertices, instances);
    }

    /// Before a call to the pass.
    fn tell(&mut self) {
        self.draw_held();
        #[cfg(test)]
        {
            self.told += 1;
        }
    }

    fn draw_held(&mut self) {
        if let Some((indices, instances)) = self.held.take() {
            self.pass.draw_indexed(indices, 0, instances);
        }
    }
}

impl Drop for Drawing<'_> {
    fn drop(&mut self) {
        self.draw_held();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_is_told_what_is_new_and_draws_what_goes_on_as_one() {
        let renderer = match crate::Renderer::new_offscreen((4, 4)) {
            Ok(r) => r,
            Err(crate::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let device = renderer.device_for_tests();
        let buffer = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::INDEX,
                mapped_at_creation: false,
            })
        };
        let (mesh, other) = (buffer(), buffer());
        // The recording is thrown away: it has no pipeline to draw with.
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = Drawing::new(encoder.begin_render_pass(&Default::default()));
        let mut draw = |vertices: wgpu::BufferSlice<'_>, instances: Range<u32>| {
            let before = pass.told;
            pass.set_vertex_buffer(0, vertices);
            pass.set_index_buffer(mesh.slice(..));
            pass.draw_indexed(0..3, instances);
            (pass.told - before, pass.held.clone().unwrap().1)
        };
        assert_eq!(draw(mesh.slice(..), 0..2), (3, 0..2));
        assert_eq!(draw(mesh.slice(..), 2..5), (0, 0..5), "it goes on");
        assert_eq!(draw(mesh.slice(..), 7..8), (1, 7..8), "after a gap");
        assert_eq!(draw(mesh.slice(32..), 8..9), (2, 8..9), "another piece");
        assert_eq!(draw(other.slice(32..), 9..10), (2, 9..10));
        assert_eq!(draw(mesh.slice(32..), 9..10), (2, 9..10), "and back");
    }
}
