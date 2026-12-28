//! Buffers that many meshes share (T04-179).
//!
//! With buffers of its own for each mesh, going on to the next one is four or five calls to the pass before its draw: the
//! vertices, the coordinates, the indices. Together that was two fifths of what the processor told the graphics card in a
//! fight. Here the vertices of a mesh lie behind those of the ones made before it, in a buffer they share, its indices count
//! from there, and whatever else its vertices have lies at the same place in buffers next to it. The next mesh is then
//! mostly bound already ([`crate::drawing::Drawing`] leaves out what is).
//!
//! A big mesh has a shelf of its own, and so has one whose vertices are replaced while a shape of it shows. Nothing is given
//! back singly: the meshes of a level go together ([`Shelves::clear`]).

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use super::with_room;
use crate::context::RenderError;

/// The vertices the first shared buffers have room for, and the most any have: each has twice the room of the one before, so
/// that what stays empty is never much beside what is held.
const VERTICES: [usize; 2] = [8 << 10, 64 << 10];
/// The same of the indices.
const INDICES: [usize; 2] = [32 << 10, 256 << 10];
/// A mesh with more than this share of the most room is on its own.
const BIG: usize = 4;

/// What a vertex can have beside the numbers every one has, in a buffer of its own.
#[derive(Clone, Copy, Debug)]
pub(super) enum Extra {
    /// The lightmap's coordinates.
    Lightmap,
    /// The second and third coordinates, as the world pipelines read them.
    Wide,
    Tangents,
    /// The coordinates of a blend mask, or the second ones alone.
    Mask,
}

impl Extra {
    const COUNT: usize = 4;

    /// The bytes of one vertex.
    const fn stride(self) -> usize {
        match self {
            Self::Lightmap | Self::Mask => 8,
            Self::Wide | Self::Tangents => 16,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Lightmap => "mesh lightmap UVs",
            Self::Wide => "mesh second and third UVs",
            Self::Tangents => "mesh tangents",
            Self::Mask => "mesh mask UVs",
        }
    }
}

/// The vertices of one or more meshes.
struct Shelf {
    vertices: wgpu::Buffer,
    /// By [`Extra`]: made once a mesh here has one, with zeros for those that do not.
    extras: [OnceLock<wgpu::Buffer>; Extra::COUNT],
    /// How many vertices it has room for.
    room: usize,
    /// Whether it holds one mesh alone, made with what it holds.
    alone: bool,
}

/// Where a mesh's vertices and indices are.
pub(super) struct Shelved {
    shelf: Arc<Shelf>,
    /// The place of its first vertex.
    first: usize,
    indices: wgpu::Buffer,
    /// Its own indices.
    range: Range<u32>,
}

impl Shelved {
    /// A mesh by itself, in buffers made for it: `room` vertices and `count` indices.
    pub(super) fn alone(
        vertices: wgpu::Buffer,
        room: usize,
        indices: wgpu::Buffer,
        count: u32,
    ) -> Self {
        Self {
            shelf: Arc::new(Shelf {
                vertices,
                extras: Default::default(),
                room,
                alone: true,
            }),
            first: 0,
            indices,
            range: 0..count,
        }
    }

    /// The buffer its indices count through.
    pub(super) fn vertices(&self) -> &wgpu::Buffer {
        &self.shelf.vertices
    }

    pub(super) fn indices(&self) -> &wgpu::Buffer {
        &self.indices
    }

    /// What of [`Shelved::indices`] is to be drawn.
    pub(super) fn range(&self) -> Range<u32> {
        self.range.clone()
    }

    /// The buffer with `which` of its vertices; `None` when no mesh here has any. A mesh without them finds zeros.
    pub(super) fn extra(&self, which: Extra) -> Option<&wgpu::Buffer> {
        self.shelf.extras[which as usize].get()
    }

    /// How many vertices the shelf has room for: a stand-in for an [`Extra`] has to have as many.
    pub(super) fn room(&self) -> usize {
        self.shelf.room
    }

    /// Give its vertices `which`, one each.
    pub(super) fn put<T: bytemuck::NoUninit>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        which: Extra,
        data: &[T],
    ) -> Result<(), RenderError> {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let slot = &self.shelf.extras[which as usize];
        if self.shelf.alone {
            let buffer = with_room(device, which.label(), bytes, wgpu::BufferUsages::VERTEX)?;
            // One mesh, given each of them once.
            let _ = slot.set(buffer);
            return Ok(());
        }
        let buffer = match slot.get() {
            Some(buffer) => buffer,
            None => {
                let size = self.shelf.room * which.stride();
                let made = empty(device, which.label(), size, wgpu::BufferUsages::VERTEX);
                let made = made.ok_or_else(|| {
                    let mib = size as f64 / 1_048_576.0;
                    RenderError::OutOfMemory(format!("{}, {mib:.1} MiB", which.label()))
                })?;
                slot.get_or_init(|| made)
            }
        };
        queue.write_buffer(buffer, (self.first * which.stride()) as u64, bytes);
        Ok(())
    }
}

/// A shared buffer of `bytes`, all zero; `None` when the card has no room for it.
fn empty(
    device: &wgpu::Device,
    label: &'static str,
    bytes: usize,
    usage: wgpu::BufferUsages,
) -> Option<wgpu::Buffer> {
    crate::guarded::buffer(
        device,
        &wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    )
}

/// How far a shared buffer is used, in vertices or indices.
struct Filling {
    used: usize,
    room: usize,
}

impl Filling {
    /// The place of `count` more, if there is room.
    fn take(&mut self, count: usize) -> Option<usize> {
        let first = self.used;
        (first + count <= self.room).then(|| {
            self.used += count;
            first
        })
    }
}

/// The room of the shared buffer after one of `last`, for `count` of which no more than the [`BIG`]th part of `most` are
/// asked.
fn next_room(last: Option<usize>, count: usize, [least, most]: [usize; 2]) -> usize {
    last.map_or(least, |room| room * 2)
        .max((count * BIG).next_power_of_two())
        .min(most)
}

/// The buffers the next meshes go to.
#[derive(Default)]
pub(super) struct Shelves {
    /// By the bytes of a vertex: of the meshes that stand still and of those with a skeleton.
    vertices: Vec<(usize, Arc<Shelf>, Filling)>,
    indices: Option<(wgpu::Buffer, Filling)>,
    /// The card had no room for a shared buffer. It may have for one mesh: from now on each is by itself.
    full: bool,
}

impl Shelves {
    /// No mesh made from now on is with one made before.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Put a mesh somewhere; `alone`: its vertices have to be the first of their buffer.
    pub(super) fn hold<V: bytemuck::NoUninit>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[V],
        indices: &[u32],
        alone: bool,
    ) -> Result<Shelved, RenderError> {
        let shared = if alone || vertices.len() * BIG > VERTICES[1] {
            None
        } else {
            self.vertices(device, queue, vertices)
        };
        let (shelf, first) = match shared {
            Some(place) => place,
            None => (Arc::new(Shelf::of_one(device, vertices)?), 0),
        };
        let base = u32::try_from(first)
            .map_err(|_| RenderError::World("too many vertices in a buffer".into()))?;
        // Checked by the caller: every index is one of a vertex of the mesh.
        let moved: Vec<u32> = indices.iter().map(|i| base + i).collect();
        let shared = if moved.len() * BIG > INDICES[1] {
            None
        } else {
            self.indices(device, queue, &moved)
        };
        let (indices, first_index) = match shared {
            Some(place) => place,
            None => {
                let bytes = bytemuck::cast_slice(&moved);
                let usage = wgpu::BufferUsages::INDEX;
                (with_room(device, "mesh indices", bytes, usage)?, 0)
            }
        };
        let end = u32::try_from(first_index + moved.len());
        let end = end.map_err(|_| RenderError::World("too many indices".into()))?;
        let range = first_index as u32..end;
        Ok(Shelved {
            shelf,
            first,
            indices,
            range,
        })
    }

    /// Room for `vertices` with others like them, filled; `None` when there is none.
    fn vertices<V: bytemuck::NoUninit>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[V],
    ) -> Option<(Arc<Shelf>, usize)> {
        let stride = size_of::<V>();
        let open = self.vertices.iter().position(|(s, ..)| *s == stride);
        let place = open.and_then(|i| {
            let (_, shelf, filling) = &mut self.vertices[i];
            Some((Arc::clone(shelf), filling.take(vertices.len())?))
        });
        let (shelf, first) = match place {
            Some(place) => place,
            None if self.full => return None,
            None => {
                let last = open.map(|i| self.vertices.swap_remove(i).2.room);
                let room = next_room(last, vertices.len(), VERTICES);
                let usage = wgpu::BufferUsages::VERTEX;
                let made = empty(device, "mesh vertices", room * stride, usage);
                self.full = made.is_none();
                let shelf = Arc::new(Shelf {
                    vertices: made?,
                    extras: Default::default(),
                    room,
                    alone: false,
                });
                let used = vertices.len();
                self.vertices
                    .push((stride, Arc::clone(&shelf), Filling { used, room }));
                (shelf, 0)
            }
        };
        let at = (first * stride) as u64;
        queue.write_buffer(&shelf.vertices, at, bytemuck::cast_slice(vertices));
        Some((shelf, first))
    }

    /// Room for `indices`, filled; `None` when there is none.
    fn indices(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        indices: &[u32],
    ) -> Option<(wgpu::Buffer, usize)> {
        let count = indices.len();
        let place = (self.indices.as_mut())
            .and_then(|(buffer, filling)| Some((buffer.clone(), filling.take(count)?)));
        let (buffer, first) = match place {
            Some(place) => place,
            None if self.full => return None,
            None => {
                let last = self.indices.take().map(|(_, filling)| filling.room);
                let room = next_room(last, count, INDICES);
                let (size, usage) = (room * size_of::<u32>(), wgpu::BufferUsages::INDEX);
                let made = empty(device, "mesh indices", size, usage);
                self.full = made.is_none();
                let buffer = made?;
                self.indices = Some((buffer.clone(), Filling { used: count, room }));
                (buffer, 0)
            }
        };
        let at = (first * size_of::<u32>()) as u64;
        queue.write_buffer(&buffer, at, bytemuck::cast_slice(indices));
        Some((buffer, first))
    }
}

impl Shelf {
    /// A shelf for one mesh.
    fn of_one<V: bytemuck::NoUninit>(
        device: &wgpu::Device,
        vertices: &[V],
    ) -> Result<Self, RenderError> {
        Ok(Self {
            vertices: with_room(
                device,
                "mesh vertices",
                bytemuck::cast_slice(vertices),
                wgpu::BufferUsages::VERTEX,
            )?,
            extras: Default::default(),
            room: vertices.len(),
            alone: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_buffer_has_twice_the_room_and_enough_for_the_mesh() {
        assert_eq!(next_room(None, 24, VERTICES), 8 << 10);
        assert_eq!(next_room(None, 3000, VERTICES), 16 << 10, "a fourth of it");
        assert_eq!(next_room(Some(8 << 10), 24, VERTICES), 16 << 10);
        assert_eq!(next_room(Some(64 << 10), 24, VERTICES), 64 << 10);
        assert_eq!(next_room(None, (64 << 10) / BIG, VERTICES), 64 << 10);
        let mut filling = Filling {
            used: 90,
            room: 100,
        };
        assert_eq!((filling.take(11), filling.take(10)), (None, Some(90)));
        assert_eq!(filling.take(1), None);
    }

    /// Two small meshes share buffers and each draws its own; a mesh that must be the first, or is big, is by itself.
    #[test]
    fn small_meshes_lie_behind_each_other() {
        let renderer = match crate::Renderer::new_offscreen((4, 4)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (device, queue) = (renderer.device_for_tests(), renderer.queue_for_tests());
        let mut shelves = Shelves::default();
        let mut hold = |vertices: usize, alone: bool| {
            let numbers = vec![[0.0f32; 8]; vertices];
            shelves
                .hold(device, queue, &numbers, &[0, 1, 2], alone)
                .unwrap()
        };
        let (a, b) = (hold(5, false), hold(7, false));
        assert!(a.vertices() == b.vertices() && a.indices() == b.indices());
        assert_eq!((a.first, a.range()), (0, 0..3));
        assert_eq!((b.first, b.range()), (5, 3..6));
        let (first, big) = (hold(5, true), hold(VERTICES[1] / BIG + 1, false));
        assert!(first.vertices() != a.vertices() && big.vertices() != a.vertices());
        assert_eq!((first.first, first.range()), (0, 6..9), "among the indices");
        assert_eq!(big.room(), VERTICES[1] / BIG + 1);
        // What one of them has the other finds zeros for, in the same buffer.
        assert!(a.extra(Extra::Lightmap).is_none());
        b.put(device, queue, Extra::Lightmap, &[[1.0f32; 2]; 7])
            .unwrap();
        assert!(a.extra(Extra::Lightmap).is_some());
        assert!(a.extra(Extra::Lightmap) == b.extra(Extra::Lightmap));
        assert!(first.extra(Extra::Lightmap).is_none());
        shelves.clear();
        let after = shelves
            .hold(device, queue, &[[0.0f32; 8]; 5], &[0], false)
            .unwrap();
        assert!(after.vertices() != a.vertices());
    }

    /// A card without room for a shared buffer may still have room for the mesh.
    #[test]
    fn a_mesh_is_by_itself_when_a_shared_buffer_does_not_fit() {
        let renderer = match crate::Renderer::new_offscreen((4, 4)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (device, queue) = (renderer.device_for_tests(), renderer.queue_for_tests());
        let mut shelves = Shelves::default();
        let mut hold = || {
            let made = shelves.hold(device, queue, &[[0.0f32; 8]; 5], &[0, 1, 2], false);
            made.unwrap()
        };
        let full = crate::guarded::pretend_over(1000);
        let (a, b) = (hold(), hold());
        assert!(a.vertices() != b.vertices() && a.indices() != b.indices());
        assert_eq!((a.room(), a.range(), b.range()), (5, 0..3, 0..3));
        drop(full);
        assert_eq!(
            hold().room(),
            5,
            "not asked for again before the next level"
        );
        shelves.clear();
        let after = shelves.hold(device, queue, &[[0.0f32; 8]; 5], &[0, 1, 2], false);
        assert_eq!(after.unwrap().room(), VERTICES[0]);
    }
}
