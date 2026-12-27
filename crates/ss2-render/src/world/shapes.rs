//! The shapes of skinned meshes (RFC 0013 amendment 70): closed eyes, a mouth, a hand closed around a weapon.
//!
//! They are blended on the processor and not in the shader, which would need the shapes in storage buffers or in more
//! vertex attributes than old and small GPUs give (and the pipelines twice). Few vertices are concerned (a few dozen for
//! an eyelid, up to about a thousand for a face that speaks), and only of the draws that are seen: a draw whose shapes
//! show gets the vertices of its mesh as a [`Region`] of its own in the pool, and what its shapes move is written there
//! when their weights change. A draw that shows none is drawn from its mesh's own vertices, as every other.

use ss2_core::math::Mat4;
use ss2_render_api::skinning::{MeshShape, SkinnedMeshData, SkinnedVertex};

use super::pool::{Pool, Region};

/// What the vertices of a mesh with shapes are made of.
pub(super) struct MeshShapes {
    /// The mesh's vertices, as they were given.
    vertices: Vec<SkinnedVertex>,
    /// The ones some shape moves, in order.
    moved: Vec<u32>,
    /// The shapes; the vertices they name are places in `moved`.
    shapes: Vec<MeshShape>,
}

/// The vertices of one draw whose shapes show, or did.
pub(super) struct Shaped {
    region: Region,
    /// How far `region` is towards each shape.
    weights: Vec<f32>,
    /// Whether a shape shows now.
    shows: bool,
}

impl Shaped {
    /// The vertices, if they are other ones than the mesh's.
    pub(super) fn slice(&self, mesh: &MeshShapes) -> Option<wgpu::BufferSlice<'_>> {
        let bytes = size_of_val(mesh.vertices.as_slice()) as u64;
        self.shows.then(|| self.region.slice(0, bytes))
    }
}

impl MeshShapes {
    /// `None` for a mesh without shapes. `mesh` is a valid one ([`SkinnedMeshData::validate`]).
    pub(super) fn of(mesh: &SkinnedMeshData) -> Option<Self> {
        if mesh.shapes.is_empty() {
            return None;
        }
        let mut moved: Vec<u32> = (mesh.shapes.iter())
            .flat_map(|s| s.vertices.iter().copied())
            .collect();
        moved.sort_unstable();
        moved.dedup();
        let shapes = (mesh.shapes.iter())
            .map(|s| MeshShape {
                vertices: (s.vertices.iter())
                    .map(|v| moved.partition_point(|m| m < v) as u32)
                    .collect(),
                ..s.clone()
            })
            .collect();
        Some(Self {
            vertices: mesh.vertices.clone(),
            moved,
            shapes,
        })
    }

    /// Make `shaped` the vertices of a draw in the pose `palette`.
    pub(super) fn show(
        &self,
        device: &wgpu::Device,
        pool: &mut Pool,
        shaped: &mut Option<Shaped>,
        palette: &[Mat4],
    ) {
        let weights = || self.shapes.iter().map(|s| s.weight(palette));
        if weights().all(|w| w == 0.0) {
            if let Some(shaped) = shaped {
                shaped.shows = false;
            }
            return;
        }
        let shaped = shaped.get_or_insert_with(|| {
            let bytes = size_of_val(self.vertices.as_slice());
            let region = pool.region(device, bytes, 0);
            pool.write(&region, 0, bytemuck::cast_slice(&self.vertices));
            Shaped {
                region,
                weights: vec![0.0; self.shapes.len()],
                shows: true,
            }
        });
        shaped.shows = true;
        if weights().eq(shaped.weights.iter().copied()) {
            return;
        }
        shaped.weights.clear();
        shaped.weights.extend(weights());
        let mut now: Vec<SkinnedVertex> = (self.moved.iter())
            .map(|&v| self.vertices[v as usize])
            .collect();
        for (shape, &weight) in self.shapes.iter().zip(&shaped.weights) {
            if weight != 0.0 {
                shape.add_to(&mut now, weight);
            }
        }
        // Vertices that follow each other are written as one piece.
        let mut rest = now.as_slice();
        for run in self.moved.chunk_by(|a, b| a + 1 == *b) {
            let (piece, others) = rest.split_at(run.len());
            rest = others;
            let at = run[0] as usize * size_of::<SkinnedVertex>();
            pool.write(&shaped.region, at, bytemuck::cast_slice(piece));
        }
    }
}
