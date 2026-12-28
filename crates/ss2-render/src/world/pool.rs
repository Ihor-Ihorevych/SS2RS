//! The little pieces of memory a frame writes many of, kept together in a few big buffers (T03-104): the pose, the light
//! and the place of every part of every character, and the numbers of every material.
//!
//! Each of them in a buffer of its own is a `Queue::write_buffer` of its own, and that makes a staging buffer, copies it
//! between two barriers and gives it back: in a fight with twenty enemies that was a fifth of what the processor paid
//! for a frame. Here each is a [`Region`] of a big buffer. A write goes into a copy in memory, and [`Pool::flush`] sends
//! what has changed since the last one, in as few pieces as it lies in.

use crate::made::NotedDevice;
use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use ss2_core::math::Mat4;

/// The size of a buffer, if nothing bigger is asked for.
const CHUNK: usize = 1 << 20;

/// Regions start at multiples of this: no device asks for more between the starts of two uniforms (Vulkan, "Required
/// Limits").
pub(super) const STEP: usize = 256;

/// Changes with less than this between them are sent as one: so much is copied faster than a write is made.
const GAP: usize = 16 << 10;

/// A piece of one of the pool's buffers, the holder's own until it is dropped.
pub(crate) struct Region {
    place: Arc<Place>,
    buffer: wgpu::Buffer,
}

#[derive(PartialEq, Debug)]
struct Place {
    chunk: usize,
    /// Its first byte in the buffer, and how many are its own.
    start: usize,
    len: usize,
}

impl Region {
    /// `size` bytes of it from `offset` as a binding.
    pub(super) fn binding(&self, offset: usize, size: u64) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffer,
            offset: (self.place.start + offset) as u64,
            size: wgpu::BufferSize::new(size),
        })
    }

    /// The whole buffer it is a piece of, as vertex data.
    pub(super) fn whole(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(..)
    }

    /// Which entry of [`Region::whole`], read `size` bytes at a time (a divisor of [`STEP`]), lies at `offset`.
    pub(super) fn nth(&self, offset: usize, size: usize) -> Range<u32> {
        debug_assert!(offset.is_multiple_of(size) && STEP.is_multiple_of(size));
        let n = ((self.place.start + offset) / size) as u32;
        n..n + 1
    }

    /// `size` bytes of it from `offset` as vertex data.
    pub(super) fn slice(&self, offset: usize, size: u64) -> wgpu::BufferSlice<'_> {
        let start = (self.place.start + offset) as u64;
        self.buffer.slice(start..start + size)
    }
}

/// A material's numbers for its shader.
pub(super) enum Uniform {
    /// Written again every frame.
    Pooled(Region, u64),
    /// Written once.
    Own(wgpu::Buffer),
}

impl Uniform {
    pub(super) fn new(
        pool: &RefCell<Pool>,
        device: &wgpu::Device,
        data: &[f32],
        again: bool,
    ) -> Self {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if again {
            let mut pool = pool.borrow_mut();
            let region = pool.region(device, bytes.len(), 0);
            pool.write(&region, 0, data);
            Self::Pooled(region, bytes.len() as u64)
        } else {
            Self::Own(device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("material"),
                contents: bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            }))
        }
    }

    pub(super) fn binding(&self) -> wgpu::BindingResource<'_> {
        match self {
            Self::Pooled(region, size) => region.binding(0, *size),
            Self::Own(buffer) => buffer.as_entire_binding(),
        }
    }

    /// The region, to be written again.
    pub(super) fn pooled(self) -> Option<Region> {
        match self {
            Self::Pooled(region, _) => Some(region),
            Self::Own(_) => None,
        }
    }
}

/// See the module docs.
#[derive(Default)]
pub(crate) struct Pool {
    chunks: Vec<Chunk>,
    /// The places somebody had when they were last looked over.
    taken: Vec<Arc<Place>>,
    /// Places given back.
    free: Vec<Place>,
}

struct Chunk {
    buffer: wgpu::Buffer,
    /// What the buffer holds after the next flush.
    held: Vec<u8>,
    /// Where the part starts that nobody had yet.
    fresh: usize,
    /// What of `held` the buffer does not hold yet.
    changed: Vec<Range<usize>>,
}

impl Pool {
    /// A region of `len` bytes, all zero. A binding of it may reach `reach` bytes from its start (a shader's array is
    /// bound whole, however much of it is used): what lies behind the region is not its own and must not be read.
    pub(super) fn region(&mut self, device: &wgpu::Device, len: usize, reach: usize) -> Region {
        let len = len.next_multiple_of(STEP);
        let reach = reach.max(len);
        let place = self.free_place(len, reach).unwrap_or_else(|| {
            let size = CHUNK.max(reach);
            self.chunks.push(Chunk {
                buffer: device.noted_buffer(&wgpu::BufferDescriptor {
                    label: Some("pooled"),
                    size: size as u64,
                    usage: wgpu::BufferUsages::UNIFORM
                        | wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                held: vec![0; size],
                fresh: len,
                changed: Vec::new(),
            });
            Place {
                chunk: self.chunks.len() - 1,
                start: 0,
                len,
            }
        });
        let chunk = &mut self.chunks[place.chunk];
        let own = place.start..place.start + len;
        chunk.held[own.clone()].fill(0);
        chunk.change(own);
        let place = Arc::new(place);
        self.taken.push(Arc::clone(&place));
        Region {
            buffer: self.chunks[place.chunk].buffer.clone(),
            place,
        }
    }

    /// A place of `len` bytes in the buffers there are.
    fn free_place(&mut self, len: usize, reach: usize) -> Option<Place> {
        let given_back = |free: &mut Vec<Place>, chunks: &[Chunk]| {
            let fits = |p: &Place| p.len == len && p.start + reach <= chunks[p.chunk].held.len();
            free.iter().position(fits).map(|i| free.swap_remove(i))
        };
        if let Some(place) = given_back(&mut self.free, &self.chunks) {
            return Some(place);
        }
        if let Some((i, chunk)) =
            (self.chunks.iter_mut().enumerate()).find(|(_, c)| c.fresh + reach <= c.held.len())
        {
            let start = chunk.fresh;
            chunk.fresh += len;
            return Some(Place {
                chunk: i,
                start,
                len,
            });
        }
        // Before another buffer is made: which of the regions are gone?
        for place in std::mem::take(&mut self.taken) {
            match Arc::try_unwrap(place) {
                Ok(place) => self.free.push(place),
                Err(place) => self.taken.push(place),
            }
        }
        given_back(&mut self.free, &self.chunks)
    }

    /// Put `data` at `offset` in the region.
    pub(super) fn write(&mut self, region: &Region, offset: usize, data: &[f32]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let Place { chunk, start, len } = *region.place;
        debug_assert!(offset + bytes.len() <= len, "outside of the region");
        let chunk = &mut self.chunks[chunk];
        let at = start + offset..start + offset + bytes.len();
        if chunk.held[at.clone()] != *bytes {
            chunk.held[at.clone()].copy_from_slice(bytes);
            chunk.change(at);
        }
    }

    /// Put `matrices` one after another at `offset` in the region.
    pub(super) fn write_matrices(
        &mut self,
        region: &Region,
        offset: usize,
        matrices: impl Iterator<Item = Mat4>,
    ) {
        let Place { chunk, start, len } = *region.place;
        let chunk = &mut self.chunks[chunk];
        let own = &mut chunk.held[start + offset..start + len];
        // From the first that is another to the last.
        let mut changed: Option<Range<usize>> = None;
        for (i, (held, m)) in own
            .as_chunks_mut::<64>()
            .0
            .iter_mut()
            .zip(matrices)
            .enumerate()
        {
            let new = m.to_cols_array();
            let new: &[u8] = bytemuck::cast_slice(&new);
            if *held != *new {
                held.copy_from_slice(new);
                changed = Some(changed.map_or(i, |c| c.start)..i + 1);
            }
        }
        if let Some(c) = changed {
            let first = start + offset;
            chunk.change(first + c.start * 64..first + c.end * 64);
        }
    }

    /// Send what has changed: before whatever draws with a region is submitted.
    pub(super) fn flush(&mut self, queue: &wgpu::Queue) {
        for chunk in &mut self.chunks {
            for piece in pieces(&mut chunk.changed) {
                queue.write_buffer(&chunk.buffer, piece.start as u64, &chunk.held[piece]);
            }
        }
    }
}

impl Chunk {
    fn change(&mut self, bytes: Range<usize>) {
        match self.changed.last_mut() {
            Some(last) if last.end == bytes.start => last.end = bytes.end,
            _ => self.changed.push(bytes),
        }
    }
}

/// Take what has `changed` as the pieces to send, in order.
fn pieces(changed: &mut Vec<Range<usize>>) -> Vec<Range<usize>> {
    changed.sort_unstable_by_key(|r| r.start);
    let mut pieces: Vec<Range<usize>> = Vec::new();
    for r in changed.drain(..) {
        match pieces.last_mut() {
            Some(last) if r.start <= last.end + GAP => last.end = last.end.max(r.end),
            _ => pieces.push(r),
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_near_each_other_are_sent_as_one() {
        let far = 5 * GAP;
        let mut changed = vec![
            far..far + 64,
            256..512,
            0..64,
            300..320,
            far + 128..far + 192,
        ];
        assert_eq!(pieces(&mut changed), [0..512, far..far + 192]);
        assert!(changed.is_empty() && pieces(&mut changed).is_empty());
    }

    #[test]
    fn a_region_is_zero_its_own_and_given_again() {
        let renderer = match crate::Renderer::new_offscreen((4, 4)) {
            Ok(r) => r,
            Err(crate::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let device = renderer.device_for_tests();
        let mut pool = Pool::default();
        let held = |pool: &Pool, r: &Region| {
            let p = &r.place;
            pool.chunks[p.chunk].held[p.start..p.start + p.len].to_vec()
        };
        // A quarter of a buffer each, but the last reaches beyond the end of it.
        let quarter = |pool: &mut Pool| pool.region(device, CHUNK / 4, CHUNK / 4 + STEP);
        let mut regions: Vec<Region> = (0..4).map(|_| quarter(&mut pool)).collect();
        assert_eq!(pool.chunks.len(), 2);
        for (i, r) in regions.iter().enumerate() {
            pool.write(r, 0, &vec![i as f32 + 1.0; CHUNK / 16]);
        }
        for (i, r) in regions.iter().enumerate() {
            assert_eq!(held(&pool, r)[..4], (i as f32 + 1.0).to_le_bytes());
        }
        // What is the same is not sent again, and of poses only what moved.
        pool.flush(renderer.queue_for_tests());
        let poses = [Mat4::IDENTITY; 4].into_iter();
        pool.write_matrices(&regions[2], 64, poses.clone());
        let first = regions[2].place.start;
        let [changed] = &pool.chunks[0].changed[..] else {
            panic!("{:?}", pool.chunks[0].changed);
        };
        assert_eq!(*changed, first + 64..first + 320);
        pool.flush(renderer.queue_for_tests());
        pool.write_matrices(&regions[2], 64, poses);
        pool.write(&regions[0], 0, &[1.0; 8]);
        assert!(pool.chunks.iter().all(|c| c.changed.is_empty()));
        // One that is given back is another's, as empty as a new one; no third buffer is made.
        let place = regions.remove(1).place.start;
        let more: Vec<Region> = (0..3).map(|_| quarter(&mut pool)).collect();
        assert_eq!(pool.chunks.len(), 2);
        assert!(more.iter().all(|r| held(&pool, r).iter().all(|&b| b == 0)));
        assert!(
            more.iter()
                .any(|r| r.place.chunk == 0 && r.place.start == place)
        );
    }
}
