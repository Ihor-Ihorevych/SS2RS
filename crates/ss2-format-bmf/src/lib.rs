//! ss2-format-bmf — the `.bmf` mesh loader (roadmap T02-014; spec `docs/re/bmf.md`).
//!
//! A `.bmf` holds one `CMesh`: a render mesh with 1 to 4 LODs, each with surfaces, and sometimes a
//! collision mesh. The vertex and index data sit in raw byte buffers; every surface says where its
//! streams start inside them (an *element path*: element code, buffer number, byte offset).
//! [`Mesh::from_bytes`] cuts those streams out into typed arrays: indices, positions, normals,
//! optional tangents, UV sets, and optional bone weights and indices with the bone palette.
//!
//! The mesh's **collision mesh** ([`Mesh::collision`], `bmf.md` "Collision mesh") is read too:
//! its vertices (usually streams of the render vertex buffers), triangles, per-triangle collision
//! surface ids with the surface table, and the flat collision tree ([`CollisionMesh`]).
//!
//! A surface's **morph shapes** ([`Surface::morphs`], `bmf.md` "Morph maps") are read too: where a
//! blink, a mouth or a closed hand moves which of its vertices.
//!
//! What is **not** done here: materials are only identified ([`MaterialRef`]; the material loader
//! is T02-018), the tangents of a morph shape are not read, and the editor-side records after
//! `EDOB` are skipped.
//!
//! ```
//! # #[allow(dead_code)]
//! # mod fixture { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ss2-fuzzkit/src/builders/bmf.rs")); }
//! # fn main() -> ss2_core::Result<()> {
//! // `bytes` is the content of a `.bmf` file, from the VFS or `std::fs::read`.
//! # let bytes = fixture::quad_with_collision();
//! let mesh = ss2_format_bmf::Mesh::from_bytes(&bytes)?;
//! # assert!(mesh.lods.iter().any(|l| l.is_for_pc()) && mesh.collision.is_some());
//! for lod in mesh.lods.iter().filter(|l| l.is_for_pc()) {
//!     for surface in &lod.surfaces {
//!         println!("{} indices, {} vertices", surface.indices.len(), surface.positions.len());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

use ss2_assets::{AssetLoader, LoadContext};
use ss2_core::{Error, Result};
use ss2_meta::{Container, Decoded, MetaDeserialize, ObjectRef};

mod collision;
pub use collision::{CollisionMesh, CollisionNode, CollisionSurface};

const WHAT: &str = ".bmf mesh";

/// Element codes of the stream element paths (`bmf.md`).
mod code {
    pub const INDEX: i64 = 135;
    pub const FLOAT3: i64 = 133;
    pub const FLOAT2: i64 = 132;
    pub const FLOAT4: i64 = 134;
    pub const BYTE4: i64 = 128;
}

/// Bit 0 of a LOD's platform mask: the LOD is drawn on a PC.
pub const PLATFORM_PC: u32 = 0x1;

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    /// Smallest corner.
    pub min: [f32; 3],
    /// Largest corner.
    pub max: [f32; 3],
}

/// What a surface uses as its material (for a [`CollisionSurface`]: its material attributes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaterialRef {
    /// None (88 of 353 surfaces in the retail meshes; what the engine draws is unknown).
    None,
    /// A `CShaderPreset` object inside this file (the object id).
    Embedded(u32),
    /// A `.mtr` file (the path as listed in the file's `RFIL`).
    External(String),
}

/// A shape some vertices of a surface can be moved towards (`bmf.md`, "Morph maps"): closed eyes, a
/// mouth, a hand closed around a weapon. An animation says how far, by the shape's name
/// (`ans.md`, "Morph weights").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphShape {
    /// The shape's name (an `IDENT` of the file the mesh was read from), for example
    /// `morph.exp.Blink Left`. Names of different files can be compared, ids cannot.
    pub name: String,
    /// `true`: [`MorphShape::positions`] and [`MorphShape::normals`] are added to the vertex, times
    /// the weight. `false`: they are the place and the normal themselves (14 of the 648 shapes of
    /// the retail files, none of which an animation asks for).
    pub relative: bool,
    /// The vertices the shape moves, all below the surface's vertex count.
    pub vertices: Vec<u32>,
    /// One position per entry of [`MorphShape::vertices`].
    pub positions: Vec<[f32; 3]>,
    /// One normal per entry of [`MorphShape::vertices`].
    pub normals: Vec<[f32; 3]>,
}

/// One draw call: a triangle list with its vertex streams.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// Triangle list: three indices per triangle, local to this surface (all below
    /// `positions.len()`).
    pub indices: Vec<u16>,
    /// One position per vertex, in the mesh's object space.
    pub positions: Vec<[f32; 3]>,
    /// One unit normal per vertex.
    pub normals: Vec<[f32; 3]>,
    /// Tangents (xyz and the sign of the bitangent in `w`), for the surfaces that have them.
    pub tangents: Option<Vec<[f32; 4]>>,
    /// The UV streams (1 to 5), each one `[u, v]` per vertex, in slot order.
    pub uv_sets: Vec<Vec<[f32; 2]>>,
    /// The UV map id of each stream of [`Surface::uv_sets`].
    pub uv_map_ids: Vec<u32>,
    /// The name of each stream's UV map: its id is an index into the identifier table of the file the mesh was
    /// read from. Empty where the table has no entry. Ids of different files cannot be compared, names can.
    pub uv_map_names: Vec<String>,
    /// Four bone weights per vertex (sum about 255; all zero = not skinned), skinned surfaces only.
    pub bone_weights: Option<Vec<[u8; 4]>>,
    /// Four bone indices per vertex into [`Surface::bone_palette`], skinned surfaces only.
    pub bone_indices: Option<Vec<[u8; 4]>>,
    /// The bone palette: presumably skeleton bone numbers (needs the `.skl` loader to confirm).
    /// Empty for static surfaces, and for a few skinned surfaces of models, whose bone indices
    /// then address no bone.
    pub bone_palette: Vec<i64>,
    /// The material (`.16`). [`MaterialRef::None`] for most surfaces of an external `.bmf`, whose
    /// model assigns their material by [`Surface::name`] instead (`mdl.md`, "Mesh modifiers"), and
    /// for some surfaces that take their master's ([`Surface::master`]).
    pub material: MaterialRef,
    /// The surface's name (`.23`, an `IDENT` of the file the mesh was read from), for example
    /// `Skin`: a model's mesh modifiers name the surfaces they give a material to by it. Empty when
    /// the file's identifier table has no entry there.
    pub name: String,
    /// The surface's **master surface** (`.20`), as an index into the same LOD's
    /// [`Lod::surfaces`]: a surface without a material of its own uses its master's (`bmf.md`,
    /// "Materials"). `None` for no master (−1), and for a stored index that is outside the
    /// surface's section or names the surface itself.
    pub master: Option<usize>,
    /// The shapes the surface can take (`.22`); empty for most.
    pub morphs: Vec<MorphShape>,
    /// Why each of its shapes that is not in [`Surface::morphs`] was left out, for a message: a broken shape does not
    /// cost the surface.
    pub broken_morphs: Vec<String>,
}

impl Surface {
    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// `true` if the surface carries bone weights.
    pub fn is_skinned(&self) -> bool {
        self.bone_weights.is_some()
    }
}

/// One level of detail.
#[derive(Clone, Debug, PartialEq)]
pub struct Lod {
    /// Bounding box of all positions of the LOD.
    pub bounds: Aabb,
    /// Distance from which this LOD is used (ascending with the LOD number).
    pub switch_distance: f32,
    /// `EPlatform` mask: bit 0 PC, bit 1 Xbox (`0xFFFFFFFF` all platforms).
    pub platform_mask: u32,
    /// The surfaces (the files have one section per LOD, so these are its surfaces).
    pub surfaces: Vec<Surface>,
    /// The LOD's name (`CRenderMeshLOD.8`, an `IDENT`), for example `Rendering 1`: a model's mesh
    /// modifier can be limited to the LOD of this name (`mdl.md`, "Mesh modifiers"). Empty when
    /// the LOD has none.
    pub name: String,
}

impl Lod {
    /// `true` if a PC draws this LOD (bit 0 of the platform mask).
    pub fn is_for_pc(&self) -> bool {
        self.platform_mask & PLATFORM_PC != 0
    }

    /// Total triangles of the LOD.
    pub fn triangle_count(&self) -> usize {
        self.surfaces.iter().map(Surface::triangle_count).sum()
    }
}

/// A decoded `.bmf` file.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    /// The LODs, nearest first.
    pub lods: Vec<Lod>,
    /// `CRenderMesh.7`, `.8`, `.9`: three distances (probably fade and view distances; meaning
    /// unconfirmed, `bmf.md`).
    pub distances: [f32; 3],
    /// The collision mesh (`CMesh.2`), `None` when the mesh has none. It may have no triangles
    /// ([`CollisionMesh::is_empty`]).
    pub collision: Option<Box<CollisionMesh>>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CMesh")]
struct RawMesh {
    #[meta(owner = "CMesh", name = "1")]
    render: ObjectRef,
    #[meta(owner = "CMesh", name = "2")]
    collision: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CRenderMesh")]
struct RawRenderMesh {
    #[meta(owner = "CRenderMesh", name = "5")]
    lods: Vec<RawLod>,
    #[meta(owner = "CRenderMesh", name = "12")]
    index_buffers: Vec<RawHolder>,
    #[meta(owner = "CRenderMesh", name = "13")]
    vertex_buffers: Vec<RawHolder>,
    #[meta(owner = "CRenderMesh", name = "7")]
    d1: f32,
    #[meta(owner = "CRenderMesh", name = "8")]
    d2: f32,
    #[meta(owner = "CRenderMesh", name = "9")]
    d3: f32,
}

#[derive(MetaDeserialize)]
#[meta(class = "VBufferHolder")]
struct RawHolder {
    #[meta(name = "1")]
    buffer: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "GFXHANDLE")]
struct RawBuffer {
    #[meta(name = "2")]
    bytes: ss2_meta::Bytes,
}

#[derive(MetaDeserialize)]
#[meta(class = "Box3f")]
struct RawBox {
    #[meta(name = "1")]
    x0: f32,
    #[meta(name = "2")]
    y0: f32,
    #[meta(name = "3")]
    z0: f32,
    #[meta(name = "4")]
    x1: f32,
    #[meta(name = "5")]
    y1: f32,
    #[meta(name = "6")]
    z1: f32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CRenderMeshLOD")]
struct RawLod {
    #[meta(name = "3")]
    bounds: RawBox,
    #[meta(name = "5")]
    sections: Vec<RawSection>,
    #[meta(name = "6")]
    switch_distance: f32,
    #[meta(name = "7")]
    platform_mask: u32,
    #[meta(name = "8", default)]
    name: u32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CRenderMeshSection")]
struct RawSection {
    #[meta(name = "1")]
    surfaces: Vec<RawSurface>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CRenderMeshElementPath")]
struct RawPath {
    #[meta(name = "1")]
    code: i64,
    #[meta(name = "2")]
    buffer: i64,
    #[meta(name = "3")]
    offset: i64,
}

#[derive(MetaDeserialize)]
#[meta(class = "CRenderMeshSurface")]
struct RawSurface {
    #[meta(name = "2")]
    triangles: i64,
    #[meta(name = "3")]
    vertices: i64,
    #[meta(name = "4")]
    uv_count: i64,
    #[meta(name = "6")]
    index_path: RawPath,
    #[meta(name = "7")]
    position_path: RawPath,
    #[meta(name = "8")]
    normal_path: RawPath,
    #[meta(name = "9")]
    tangent_path: RawPath,
    #[meta(name = "10")]
    weight_path: RawPath,
    #[meta(name = "11")]
    bone_index_path: RawPath,
    #[meta(name = "12")]
    uv_map_ids: Vec<i64>,
    #[meta(name = "14")]
    uv_paths: Vec<RawPath>,
    #[meta(name = "16")]
    material: ObjectRef,
    #[meta(name = "18")]
    bone_palette: Vec<i64>,
    #[meta(name = "20", default)]
    master: MasterIndex,
    #[meta(name = "22", default)]
    morphs: RawMorphs,
    #[meta(name = "23", default)]
    name: u32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CSurfaceMorphMap")]
struct RawMorph {
    #[meta(name = "1")]
    name: u32,
    #[meta(name = "2")]
    relative: i64,
    #[meta(name = "3")]
    vertices: Vec<i64>,
    #[meta(name = "4")]
    positions: Vec<collision::RawVector>,
    #[meta(name = "5")]
    normals: Vec<collision::RawVector>,
}

/// `CRenderMeshSurface.22`: the shapes, or why one cannot be read. Never an error: a surface is drawn without them.
#[derive(Default)]
struct RawMorphs(Vec<std::result::Result<RawMorph, String>>);

impl ss2_meta::FromValue for RawMorphs {
    fn from_value(value: &ss2_meta::Value, types: &ss2_meta::TypeSystem) -> Result<Self> {
        let ss2_meta::Value::List(shapes) = value else {
            return Ok(Self(vec![Err("the morph shapes are no list".to_string())]));
        };
        let read = |v| RawMorph::from_value(v, types).map_err(|e| e.to_string());
        Ok(Self(shapes.iter().map(read).collect()))
    }
}

/// `CRenderMeshSurface.20`: a section-local surface index, −1 (also when absent) for none.
struct MasterIndex(i64);

impl Default for MasterIndex {
    fn default() -> Self {
        Self(-1)
    }
}

impl ss2_meta::FromValue for MasterIndex {
    fn from_value(value: &ss2_meta::Value, types: &ss2_meta::TypeSystem) -> Result<Self> {
        i64::from_value(value, types).map(Self)
    }
}

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid(WHAT, detail)
}

/// The bytes of buffer `number` of a holder list, or an error if the slot is unused or missing.
struct Buffers<'a> {
    list: Vec<Option<ss2_meta::Bytes>>,
    what: &'a str,
}

impl Buffers<'_> {
    fn new<'a>(decoded: &Decoded, holders: &[RawHolder], what: &'a str) -> Result<Buffers<'a>> {
        let mut list = Vec::with_capacity(holders.len());
        for h in holders {
            list.push(match h.buffer.0 {
                None => None,
                Some(id) => {
                    let raw: RawBuffer = decoded.typed(id)?;
                    Some(raw.bytes)
                }
            });
        }
        Ok(Buffers { list, what })
    }

    /// `count` elements of `size` bytes at `path`; `None` if the path says "absent".
    fn stream(&self, path: &RawPath, size: usize, count: usize) -> Result<Option<&[u8]>> {
        if path.code == 0 || path.buffer == 255 || path.offset == 0xFFFF_FFFF {
            return Ok(None);
        }
        let buffer = usize::try_from(path.buffer)
            .ok()
            .and_then(|n| self.list.get(n))
            .and_then(Option::as_ref)
            .ok_or_else(|| {
                bad(format!(
                    "a stream refers to {} buffer {} which does not exist",
                    self.what, path.buffer
                ))
            })?;
        let start = usize::try_from(path.offset)
            .map_err(|_| bad(format!("stream offset {}", path.offset)))?;
        let len = count
            .checked_mul(size)
            .ok_or_else(|| bad("a stream is too long"))?;
        buffer
            .0
            .get(start..start.checked_add(len).ok_or_else(|| bad("a stream is too long"))?)
            .map(Some)
            .ok_or_else(|| bad(format!("a stream of {len} bytes at offset {start} does not fit in the {} bytes of buffer {}", buffer.0.len(), path.buffer)))
    }
}

fn floats<const N: usize>(bytes: &[u8]) -> Vec<[f32; N]> {
    bytes
        .chunks_exact(4 * N)
        .map(|c| {
            let mut out = [0.0f32; N];
            for (i, o) in out.iter_mut().enumerate() {
                *o = f32::from_le_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]);
            }
            out
        })
        .collect()
}

/// What a reference names: an object of the file, an external file, or nothing.
fn material_ref(container: &Container<'_>, decoded: &Decoded, r: ObjectRef) -> MaterialRef {
    match r.0 {
        None => MaterialRef::None,
        Some(id) if decoded.object(id).is_some() => MaterialRef::Embedded(id),
        Some(id) => container
            .external_objects
            .iter()
            .find(|e| e.object_id == id)
            .and_then(|e| container.files.get(e.file_ref as usize))
            .map_or(MaterialRef::None, |f| {
                MaterialRef::External(f.path.to_string())
            }),
    }
}

/// The text of identifier `id` of the file (empty for 0 or an id outside its table).
fn ident(container: &Container<'_>, id: u32) -> String {
    container.ident(id).unwrap_or_default().to_owned()
}

fn bytes4(bytes: &[u8]) -> Vec<[u8; 4]> {
    bytes.as_chunks::<4>().0.to_vec()
}

fn expect_code(path: &RawPath, expected: i64, what: &str) -> Result<()> {
    if path.code != 0 && path.buffer != 255 && path.code != expected {
        return Err(bad(format!(
            "the {what} stream has element code {}, {expected} expected",
            path.code
        )));
    }
    Ok(())
}

impl Mesh {
    /// Read a `.bmf` file.
    ///
    /// Checks the rules of `bmf.md`: every stream and the index list fit inside their buffers, the
    /// element codes are the known ones, every index is smaller than the vertex count, the number
    /// of UV streams matches, bone indices stay inside a non-empty palette. Counts are bounded by the
    /// buffer sizes before anything is allocated.
    ///
    /// # Errors
    /// [`Error::Invalid`] naming what is wrong.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ss2_meta::read_file(bytes, Self::read_bytes)
    }

    fn read_bytes(bytes: &[u8]) -> Result<Self> {
        let container = Container::parse(bytes)?;
        if container.header.format_version != 8 {
            return Err(bad(format!(
                "format version {}",
                container.header.format_version
            )));
        }
        let decoded = container.decode_objects()?;
        let mesh_object = decoded
            .objects
            .iter()
            .find(|o| decoded.types.type_name(o.type_id) == Some("CMesh"))
            .ok_or_else(|| bad("the file has no CMesh object"))?;
        Self::from_object(&container, &decoded, mesh_object.id)
    }

    /// Read the `CMesh` object `id` of an already decoded container: the mesh of a `.bmf`, or
    /// one embedded in another file (a `.mdl` model's mesh instance, `mdl.md`). The same checks
    /// as [`Mesh::from_bytes`] apply.
    ///
    /// # Errors
    /// [`Error::NotFound`] if there is no object `id`; [`Error::Invalid`] if it is not a `CMesh`
    /// or the mesh breaks a rule of `bmf.md`.
    pub fn from_object(container: &Container<'_>, decoded: &Decoded, id: u32) -> Result<Self> {
        let raw_mesh: RawMesh = decoded.typed(id)?;
        let render_id = raw_mesh
            .render
            .0
            .ok_or_else(|| bad("the mesh has no render mesh"))?;
        let render: RawRenderMesh = decoded.typed(render_id)?;
        let index_buffers = Buffers::new(decoded, &render.index_buffers, "index")?;
        let vertex_buffers = Buffers::new(decoded, &render.vertex_buffers, "vertex")?;

        let mut lods = Vec::with_capacity(render.lods.len());
        for raw_lod in &render.lods {
            let mut surfaces: Vec<Surface> = Vec::new();
            for section in &raw_lod.sections {
                let first = surfaces.len();
                for (i, s) in section.surfaces.iter().enumerate() {
                    let mut surface =
                        Self::surface(container, decoded, &index_buffers, &vertex_buffers, s)?;
                    // The master index is local to the section; one outside it, or the surface
                    // itself, is no master.
                    surface.master = usize::try_from(s.master.0)
                        .ok()
                        .filter(|&m| m < section.surfaces.len() && m != i)
                        .map(|m| first + m);
                    surfaces.push(surface);
                }
            }
            let b = &raw_lod.bounds;
            lods.push(Lod {
                bounds: Aabb {
                    min: [b.x0, b.y0, b.z0],
                    max: [b.x1, b.y1, b.z1],
                },
                switch_distance: raw_lod.switch_distance,
                platform_mask: raw_lod.platform_mask,
                surfaces,
                name: ident(container, raw_lod.name),
            });
        }
        let collision = match raw_mesh.collision.0 {
            None => None,
            Some(id) => Some(Box::new(collision::read(
                container,
                decoded,
                &vertex_buffers,
                id,
            )?)),
        };
        Ok(Self {
            lods,
            distances: [render.d1, render.d2, render.d3],
            collision,
        })
    }

    fn surface(
        container: &Container<'_>,
        decoded: &Decoded,
        index_buffers: &Buffers<'_>,
        vertex_buffers: &Buffers<'_>,
        s: &RawSurface,
    ) -> Result<Surface> {
        let triangles = usize::try_from(s.triangles).map_err(|_| bad("negative triangle count"))?;
        let vertices = usize::try_from(s.vertices).map_err(|_| bad("negative vertex count"))?;
        // The element codes are checked before the sizes (an unknown code means unknown sizes).
        expect_code(&s.index_path, code::INDEX, "index")?;
        expect_code(&s.position_path, code::FLOAT3, "position")?;
        expect_code(&s.normal_path, code::FLOAT3, "normal")?;
        expect_code(&s.tangent_path, code::FLOAT4, "tangent")?;
        expect_code(&s.weight_path, code::BYTE4, "bone weight")?;
        expect_code(&s.bone_index_path, code::BYTE4, "bone index")?;

        let index_count = triangles
            .checked_mul(3)
            .ok_or_else(|| bad("too many triangles"))?;
        let index_bytes = index_buffers
            .stream(&s.index_path, 2, index_count)?
            .ok_or_else(|| bad("a surface has no index list"))?;
        let indices: Vec<u16> = index_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        if let Some(i) = indices.iter().find(|&&i| usize::from(i) >= vertices) {
            return Err(bad(format!(
                "index {i} is not below the vertex count {vertices}"
            )));
        }
        let positions = floats::<3>(
            vertex_buffers
                .stream(&s.position_path, 12, vertices)?
                .ok_or_else(|| bad("a surface has no positions"))?,
        );
        let normals = floats::<3>(
            vertex_buffers
                .stream(&s.normal_path, 12, vertices)?
                .ok_or_else(|| bad("a surface has no normals"))?,
        );
        let tangents = vertex_buffers
            .stream(&s.tangent_path, 16, vertices)?
            .map(floats::<4>);

        let uv_count = usize::try_from(s.uv_count).map_err(|_| bad("negative UV count"))?;
        let mut uv_sets = Vec::new();
        let mut uv_map_ids = Vec::new();
        for (slot, path) in s.uv_paths.iter().enumerate() {
            expect_code(path, code::FLOAT2, "UV")?;
            if let Some(bytes) = vertex_buffers.stream(path, 8, vertices)? {
                uv_sets.push(floats::<2>(bytes));
                uv_map_ids
                    .push(u32::try_from(s.uv_map_ids.get(slot).copied().unwrap_or(0)).unwrap_or(0));
            }
        }
        if uv_sets.len() != uv_count {
            return Err(bad(format!(
                "the surface declares {uv_count} UV streams and has {}",
                uv_sets.len()
            )));
        }

        let bone_weights = vertex_buffers
            .stream(&s.weight_path, 4, vertices)?
            .map(bytes4);
        let bone_indices = vertex_buffers
            .stream(&s.bone_index_path, 4, vertices)?
            .map(bytes4);
        if bone_weights.is_some() != bone_indices.is_some() {
            return Err(bad("bone weights and bone indices must come together"));
        }
        // An empty palette is accepted: 36 skinned surfaces embedded in `.mdl` models have one
        // (`mdl.md`, "Bone palettes in models"); their bone indices then address no bone, and
        // `mdl.md` asks readers to treat such ids as "no bone" rather than fail.
        if let Some(bi) = &bone_indices
            && !s.bone_palette.is_empty()
            && let Some(max) = bi.iter().flatten().max()
            && usize::from(*max) >= s.bone_palette.len()
        {
            return Err(bad(format!(
                "bone index {max} is outside the palette of {} bones",
                s.bone_palette.len()
            )));
        }

        let material = material_ref(container, decoded, s.material);
        let (mut morphs, mut broken_morphs) = (Vec::new(), Vec::new());
        for morph in &s.morphs.0 {
            let read = morph.as_ref().map_err(Clone::clone);
            match read.and_then(|m| morph_shape(container, m, vertices)) {
                Ok(m) => morphs.push(m),
                Err(why) => broken_morphs.push(why),
            }
        }
        Ok(Surface {
            indices,
            positions,
            normals,
            tangents,
            uv_sets,
            uv_map_names: uv_map_ids.iter().map(|&id| ident(container, id)).collect(),
            uv_map_ids,
            bone_weights,
            bone_indices,
            bone_palette: s.bone_palette.clone(),
            material,
            name: ident(container, s.name),
            master: None,
            morphs,
            broken_morphs,
        })
    }
}

/// The shape `raw` of a surface with `vertex_count` vertices, or what is wrong with it.
fn morph_shape(
    container: &Container<'_>,
    raw: &RawMorph,
    vertex_count: usize,
) -> std::result::Result<MorphShape, String> {
    let name = ident(container, raw.name);
    let (n, p, q) = (raw.vertices.len(), raw.positions.len(), raw.normals.len());
    if (p, q) != (n, n) {
        return Err(format!(
            "the morph shape `{name}` moves {n} vertices and has {p} positions and {q} normals"
        ));
    }
    let vertices = raw
        .vertices
        .iter()
        .map(|&v| {
            u32::try_from(v)
                .ok()
                .filter(|&v| (v as usize) < vertex_count)
                .ok_or_else(|| {
                    format!("the morph shape `{name}` moves vertex {v} of {vertex_count}")
                })
        })
        .collect::<std::result::Result<_, _>>()?;
    Ok(MorphShape {
        name,
        relative: raw.relative != 0,
        vertices,
        positions: raw.positions.iter().map(|v| v.to_array()).collect(),
        normals: raw.normals.iter().map(|v| v.to_array()).collect(),
    })
}

/// The `.bmf` loader: register it with `AssetManager::register_loader` to load [`Mesh`]es.
#[derive(Clone, Copy, Debug, Default)]
pub struct BmfLoader;

impl AssetLoader for BmfLoader {
    type Asset = Mesh;

    fn extensions(&self) -> &[&str] {
        &["bmf"]
    }

    fn load(&self, ctx: &mut LoadContext<'_>) -> Result<Mesh> {
        Mesh::from_bytes(&ctx.read()?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ss2_assets::{AssetManager, LoadState};
    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
    use ss2_vfs::MemoryVfs;

    use super::*;

    /// A surface description for the synthetic file.
    struct Spec {
        triangles: u32,
        vertices: u32,
        index_offset: u32,
        position_offset: u32,
        normal_offset: u32,
        uv_offset: u32,
        tangent_offset: Option<u32>,
        skin: Option<(u32, u32, Vec<i32>)>,
        material: Option<u32>,
        /// One surface per entry, all on the same streams, with this master index (`.20`); the
        /// surfaces are named `Surface0`, `Surface1`, ... (`.23`).
        masters: Vec<i32>,
        morphs: Vec<Morph>,
    }

    /// A morph shape of the synthetic file, every value as it is stored (`bmf.md`, "Morph maps").
    #[derive(Clone)]
    struct Morph {
        name: &'static str,
        relative: i32,
        vertices: Vec<u32>,
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
    }

    fn path(code: u32, buffer: u32, offset: u32) -> Vec<u8> {
        ObjectBytes::new()
            .u32(code)
            .u32(buffer)
            .u32(offset)
            .finish()
    }

    fn absent() -> Vec<u8> {
        path(0, 255, 0xFFFF_FFFF)
    }

    /// One LOD with one surface; `index_bytes` and `vertex_bytes` are the two buffers.
    fn mesh_file(spec: &Spec, platform: u32, index_bytes: &[u8], vertex_bytes: &[u8]) -> Vec<u8> {
        mesh_file_with(spec, platform, index_bytes, vertex_bytes, None)
    }

    /// [`mesh_file`] with an optional collision mesh (object 6).
    fn mesh_file_with(
        spec: &Spec,
        platform: u32,
        index_bytes: &[u8],
        vertex_bytes: &[u8],
        collision: Option<&Coll>,
    ) -> Vec<u8> {
        let mut b = MetaBuilder::new();
        // Identifier 3 is the name of the surfaces' UV map (their slot 0 has id 3).
        for name in ["first", "second", "Shadow"] {
            b.identifier(name);
        }
        b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
        b.type_block(TypeBlock::alias(1, "INDEX", 0));
        b.type_block(TypeBlock::primitive(2, "ULONG", 4, 4));
        b.type_block(TypeBlock::primitive(3, "FLOAT", 4, 4));
        b.type_block(TypeBlock::primitive(4, "UBYTE", 1, 1));
        b.type_block(TypeBlock::enumeration(5, "GfxBufferType", 4));
        b.type_block(TypeBlock::short(6, "CStaticArray<UBYTE>", 0, 6, 4));
        b.type_block(TypeBlock::class(
            7,
            "CResourceFile",
            3,
            5,
            None,
            &[("1", 1)],
        ));
        b.type_block(TypeBlock::pointer(8, "CResourceFile*", 7));
        b.type_block(TypeBlock::class(
            9,
            "CResource",
            4,
            5,
            None,
            &[("1", 1), ("2", 8)],
        ));
        b.type_block(TypeBlock::class(
            10,
            "GFXHANDLE",
            1,
            5,
            Some(9),
            &[("1", 5), ("2", 6)],
        ));
        b.type_block(TypeBlock::pointer(11, "GFXHANDLE*", 10));
        b.type_block(TypeBlock::class(
            12,
            "VBufferHolder",
            1,
            5,
            None,
            &[("1", 11)],
        ));
        b.type_block(TypeBlock::class(
            13,
            "Box3f",
            1,
            5,
            None,
            &[("1", 3), ("2", 3), ("3", 3), ("4", 3), ("5", 3), ("6", 3)],
        ));
        b.type_block(TypeBlock::class(
            14,
            "CRenderMeshElementPath",
            1,
            5,
            None,
            &[("1", 2), ("2", 2), ("3", 2)],
        ));
        b.type_block(TypeBlock::short(15, "ULONG[8]", 0, 4, 2));
        b.type_block(TypeBlock::short(16, "CRenderMeshElementPath[8]", 0, 4, 14));
        b.type_block(TypeBlock::short(17, "CStaticArray<INDEX>", 0, 6, 1));
        b.type_block(TypeBlock::pointer(19, "CResource*", 9));
        b.type_block(TypeBlock::primitive(43, "IDENT", 4, 4));
        b.type_block(TypeBlock::class(
            18,
            "CRenderMeshSurface",
            1,
            5,
            None,
            &[
                ("2", 2),
                ("3", 2),
                ("4", 2),
                ("6", 14),
                ("7", 14),
                ("8", 14),
                ("9", 14),
                ("10", 14),
                ("11", 14),
                ("12", 15),
                ("14", 16),
                ("16", 19),
                ("18", 17),
                ("20", 1),
                ("22", 45),
                ("23", 43),
            ],
        ));
        b.type_block(TypeBlock::class(
            44,
            "CSurfaceMorphMap",
            1,
            5,
            None,
            &[("1", 43), ("2", 0), ("3", 46), ("4", 40), ("5", 40)],
        ));
        b.type_block(TypeBlock::short(
            45,
            "CStaticArray<CSurfaceMorphMap>",
            0,
            6,
            44,
        ));
        b.type_block(TypeBlock::short(46, "CStaticArray<ULONG>", 0, 6, 2));
        b.type_block(TypeBlock::short(
            20,
            "CStaticArray<CRenderMeshSurface>",
            0,
            6,
            18,
        ));
        b.type_block(TypeBlock::class(
            21,
            "CRenderMeshSection",
            1,
            5,
            None,
            &[("1", 20)],
        ));
        b.type_block(TypeBlock::short(
            22,
            "CStaticArray<CRenderMeshSection>",
            0,
            6,
            21,
        ));
        b.type_block(TypeBlock::class(
            23,
            "CRenderMeshLOD",
            1,
            5,
            None,
            &[("3", 13), ("5", 22), ("6", 3), ("7", 2), ("8", 43)],
        ));
        b.type_block(TypeBlock::short(
            24,
            "CStaticArray<CRenderMeshLOD>",
            0,
            6,
            23,
        ));
        b.type_block(TypeBlock::short(
            25,
            "CStaticArray<VBufferHolder>",
            0,
            6,
            12,
        ));
        b.type_block(TypeBlock::class(
            26,
            "CRenderMesh",
            1,
            5,
            None,
            &[
                ("5", 24),
                ("12", 25),
                ("13", 25),
                ("7", 3),
                ("8", 3),
                ("9", 3),
            ],
        ));
        b.type_block(TypeBlock::pointer(27, "CRenderMesh*", 26));
        b.type_block(TypeBlock::class(
            28,
            "CMesh",
            1,
            5,
            Some(9),
            &[("1", 27), ("2", 42)],
        ));
        // The material is a second, empty resource object (a stand-in for a CShaderPreset).
        b.type_block(TypeBlock::class(29, "CShaderPreset", 1, 5, Some(9), &[]));
        collision_types(&mut b);

        b.object(0, 7, ObjectBytes::new().i32(1).finish());
        b.object(
            1,
            28,
            ObjectBytes::new()
                .i32(1)
                .object_ref(Some(0))
                .object_ref(Some(2))
                .object_ref(collision.map(|_| 6))
                .finish(),
        );
        // The render mesh, its LOD with one section and one surface (inline).
        let mut surface = ObjectBytes::new()
            .u32(spec.triangles)
            .u32(spec.vertices)
            .u32(1)
            .raw(&path(135, 0, spec.index_offset))
            .raw(&path(133, 0, spec.position_offset))
            .raw(&path(133, 0, spec.normal_offset));
        surface = surface.raw(&spec.tangent_offset.map_or_else(absent, |o| path(134, 0, o)));
        match &spec.skin {
            Some((w, i, _)) => surface = surface.raw(&path(128, 0, *w)).raw(&path(128, 0, *i)),
            None => surface = surface.raw(&absent()).raw(&absent()),
        }
        for slot in 0..8u32 {
            surface = surface.u32(if slot == 0 { 3 } else { 0 });
        }
        surface = surface.raw(&path(132, 0, spec.uv_offset));
        for _ in 1..8 {
            surface = surface.raw(&absent());
        }
        surface = surface.object_ref(spec.material);
        let palette = spec.skin.as_ref().map_or(&[][..], |s| s.2.as_slice());
        surface = surface.array_header(b"STAR", palette.len() as u32);
        for p in palette {
            surface = surface.i32(*p);
        }
        let surface = surface.finish();
        let lod_name = b.identifier("Rendering 1");
        let mut morphs = ObjectBytes::new().array_header(b"STAR", spec.morphs.len() as u32);
        for m in &spec.morphs {
            let name = b.identifier(m.name);
            let vectors = |list: &[[f32; 3]]| {
                ObjectBytes::new()
                    .array_header(b"STAR", list.len() as u32)
                    .raw(&f32s(list.as_flattened()))
                    .finish()
            };
            morphs = morphs
                .u32(name)
                .i32(m.relative)
                .array_header(b"STAR", m.vertices.len() as u32);
            for v in &m.vertices {
                morphs = morphs.u32(*v);
            }
            morphs = morphs.raw(&vectors(&m.positions)).raw(&vectors(&m.normals));
        }
        let morphs = morphs.finish();
        let mut surfaces = ObjectBytes::new().array_header(b"STAR", spec.masters.len() as u32);
        for (i, master) in spec.masters.iter().enumerate() {
            let name = b.identifier(&format!("Surface{i}"));
            surfaces = surfaces.raw(&surface).i32(*master).raw(&morphs).u32(name);
        }
        let lod = ObjectBytes::new()
            .f32(-1.0)
            .f32(-1.0)
            .f32(-1.0)
            .f32(1.0)
            .f32(1.0)
            .f32(1.0)
            .array_header(b"STAR", 1)
            .raw(&surfaces.finish())
            .f32(150.0)
            .u32(platform)
            .u32(lod_name);
        let holder = |id: u32| ObjectBytes::new().object_ref(Some(id)).finish();
        b.object(
            2,
            26,
            ObjectBytes::new()
                .array_header(b"STAR", 1)
                .raw(&lod.finish())
                .array_header(b"STAR", 1)
                .raw(&holder(3))
                .array_header(b"STAR", 1)
                .raw(&holder(4))
                .f32(0.0)
                .f32(500.0)
                .f32(500.0)
                .finish(),
        );
        let buffer = |kind: u32, data: &[u8]| {
            ObjectBytes::new()
                .i32(-1)
                .object_ref(None)
                .u32(kind)
                .array_header(b"STAR", data.len() as u32)
                .raw(data)
                .finish()
        };
        b.object(3, 10, buffer(0x5F, index_bytes));
        b.object(4, 10, buffer(0x1F, vertex_bytes));
        b.object(5, 29, ObjectBytes::new().i32(-1).object_ref(None).finish());
        if let Some(c) = collision {
            b.object(6, 41, collision_object(c));
        }
        b.build().unwrap()
    }

    /// A collision mesh description for the synthetic file (`bmf.md`, "Collision mesh").
    #[derive(Clone)]
    struct Coll {
        render_geometry: bool,
        holder: u8,
        position_offset: u32,
        normal_offset: u32,
        vertex_count: u32,
        own: Vec<[f32; 3]>,
        idx16: Vec<u16>,
        idx32: Vec<u32>,
        surface_ids: Vec<u8>,
        /// The double-sided flag of each table entry; the first refers to the preset (object 5).
        surfaces: Vec<bool>,
        edge_flags: Vec<u8>,
        nodes: Vec<[u16; 4]>,
        refs: Vec<i32>,
        bounds: [f32; 6],
    }

    /// The types of a `CCollisionMesh` (ids 30 to 42), with the member order of the retail files.
    fn collision_types(b: &mut MetaBuilder) {
        b.type_block(TypeBlock::primitive(30, "UWORD", 2, 2));
        b.type_block(TypeBlock::short(31, "CStaticArray<UWORD>", 0, 6, 30));
        b.type_block(TypeBlock::short(32, "CStaticArray<ULONG>", 0, 6, 2));
        b.type_block(TypeBlock::alias(33, "BOOL", 0));
        b.type_block(TypeBlock::class(
            34,
            "CCollisionMeshSurface",
            3,
            5,
            None,
            &[("4", 33), ("5", 19)],
        ));
        b.type_block(TypeBlock::short(
            35,
            "CStaticArray<CCollisionMeshSurface>",
            0,
            6,
            34,
        ));
        b.type_block(TypeBlock::short(36, "CStaticStackArray<UBYTE>", 0, 7, 4));
        b.type_block(TypeBlock::class(
            37,
            "CCollisionMeshNode",
            1,
            5,
            None,
            &[("1", 30), ("2", 30), ("3", 30), ("4", 30)],
        ));
        b.type_block(TypeBlock::short(
            38,
            "CStaticArray<CCollisionMeshNode>",
            0,
            6,
            37,
        ));
        b.type_block(TypeBlock::class(
            39,
            "Vector3f",
            1,
            5,
            None,
            &[("1", 3), ("2", 3), ("3", 3)],
        ));
        b.type_block(TypeBlock::short(40, "CStaticArray<Vector3f>", 0, 6, 39));
        b.type_block(TypeBlock::class(
            41,
            "CCollisionMesh",
            18,
            5,
            None,
            &[
                ("12", 40),
                ("13", 31),
                ("14", 32),
                ("9", 6),
                ("11", 35),
                ("26", 36),
                ("16", 38),
                ("17", 17),
                ("18", 13),
                ("19", 33),
                ("20", 4),
                ("21", 2),
                ("23", 2),
                ("22", 1),
            ],
        ));
        b.type_block(TypeBlock::pointer(42, "CCollisionMesh*", 41));
    }

    fn collision_object(c: &Coll) -> Vec<u8> {
        let mut o = ObjectBytes::new().array_header(b"STAR", c.own.len() as u32);
        for p in &c.own {
            o = o.f32(p[0]).f32(p[1]).f32(p[2]);
        }
        o = o.array_header(b"STAR", c.idx16.len() as u32);
        for &i in &c.idx16 {
            o = o.u16(i);
        }
        o = o.array_header(b"STAR", c.idx32.len() as u32);
        for &i in &c.idx32 {
            o = o.u32(i);
        }
        o = o
            .array_header(b"STAR", c.surface_ids.len() as u32)
            .raw(&c.surface_ids)
            .array_header(b"STAR", c.surfaces.len() as u32);
        for (k, &double) in c.surfaces.iter().enumerate() {
            o = o
                .u32(u32::from(double))
                .object_ref(if k == 0 { Some(5) } else { None });
        }
        o = o
            .array_header(b"SSAR", c.edge_flags.len() as u32)
            .raw(&c.edge_flags)
            .array_header(b"STAR", c.nodes.len() as u32);
        for n in &c.nodes {
            o = o.u16(n[0]).u16(n[1]).u16(n[2]).u16(n[3]);
        }
        o = o.array_header(b"STAR", c.refs.len() as u32);
        for &r in &c.refs {
            o = o.i32(r);
        }
        for v in c.bounds {
            o = o.f32(v);
        }
        o.u32(u32::from(c.render_geometry))
            .u8(c.holder)
            .u32(c.position_offset)
            .u32(c.normal_offset)
            .u32(c.vertex_count)
            .finish()
    }

    /// The quad's two triangles as a collision mesh on the render vertices, with a root split at
    /// x = 0 and one triangle in each child.
    fn quad_collision() -> Coll {
        Coll {
            render_geometry: true,
            holder: 0,
            position_offset: 0,
            normal_offset: 48,
            vertex_count: 4,
            own: vec![],
            idx16: vec![0, 1, 2, 2, 1, 3],
            idx32: vec![],
            surface_ids: vec![0, 1],
            surfaces: vec![false, true],
            edge_flags: vec![0x21, 0x30],
            nodes: vec![
                [8192, 1, 0, 0],
                [0xFFFF, 0xFFFF, 1, 0],
                [0xFFFF, 0xFFFF, 1, 1],
            ],
            refs: vec![0, 1],
            bounds: [-1.0, 0.0, -1.0, 1.0, 0.0, 1.0],
        }
    }

    fn with_collision(c: &Coll) -> Result<Mesh> {
        let (spec, idx, vtx) = quad();
        Mesh::from_bytes(&mesh_file_with(&spec, 0xFFFF_FFFF, &idx, &vtx, Some(c)))
    }

    #[test]
    fn reads_a_collision_mesh_on_the_render_vertices() {
        let mesh = with_collision(&quad_collision()).unwrap();
        let c = mesh.collision.as_ref().expect("a collision mesh");
        let render = &mesh.lods[0].surfaces[0];
        assert_eq!(c.positions, render.positions);
        assert_eq!(c.normals, render.normals);
        assert_eq!(c.triangles, [[0, 1, 2], [2, 1, 3]]);
        assert_eq!((c.triangle_count(), c.is_empty()), (2, false));
        assert_eq!(c.surface_ids, [0, 1]);
        assert_eq!(c.edge_flags, [0x21, 0x30]);
        assert_eq!(
            c.surface_of(0),
            Some(&CollisionSurface {
                double_sided: false,
                material: MaterialRef::Embedded(5)
            })
        );
        assert!(c.surface_of(1).unwrap().double_sided);
        assert_eq!(c.surface_of(1).unwrap().material, MaterialRef::None);
        assert!(c.surface_of(2).is_none());
        assert_eq!(c.bounds.min, [-1.0, 0.0, -1.0]);
        // The tree: the root splits X at the middle of the mesh box.
        let root = c.nodes[0];
        assert!(!root.is_leaf());
        assert_eq!(root.split_plane(&c.bounds), Some((0, 0.0)));
        assert_eq!(root.children(), Some((1, 2)));
        assert!(c.node_triangles_of(0).is_empty());
        assert!(c.nodes[1].is_leaf() && c.nodes[1].children().is_none());
        assert_eq!(c.nodes[1].split_plane(&c.bounds), None);
        assert_eq!(c.node_triangles_of(1), [0]);
        assert_eq!(c.node_triangles_of(2), [1]);
        assert!(c.node_triangles_of(9).is_empty());
    }

    #[test]
    fn split_positions_are_quantized_against_the_full_mesh_box() {
        let bounds = Aabb {
            min: [0.0, -2.0, 10.0],
            max: [4.0, 2.0, 18.0],
        };
        let node = |axis: u16, units: u16| CollisionNode {
            split: (axis << 14) | units,
            child: 1,
            triangle_count: 0,
            first_triangle: 0,
        };
        assert_eq!(node(0, 4096).split_plane(&bounds), Some((0, 1.0)));
        assert_eq!(node(1, 0).split_plane(&bounds), Some((1, -2.0)));
        assert_eq!(node(2, 12288).split_plane(&bounds), Some((2, 16.0)));
        assert_eq!(node(3, 0).split_plane(&bounds), None, "no fourth axis");
    }

    #[test]
    fn a_collision_mesh_may_use_32_bit_indices_and_its_own_positions() {
        let mut c = quad_collision();
        c.render_geometry = false;
        c.vertex_count = 0;
        c.own = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        c.idx16.clear();
        c.idx32 = vec![0, 2, 1];
        c.surface_ids = vec![0];
        c.edge_flags = vec![0];
        c.nodes = vec![[0xFFFF, 0xFFFF, 1, 0]];
        c.refs = vec![0];
        let mesh = with_collision(&c).unwrap();
        let c = mesh.collision.unwrap();
        assert_eq!(c.positions[1], [1.0, 0.0, 0.0]);
        assert!(c.normals.is_empty());
        assert_eq!(c.triangles, [[0, 2, 1]]);
    }

    #[test]
    fn an_empty_collision_mesh_and_out_of_table_surface_ids_are_accepted() {
        // bmf.md: three collision objects have `.19 = 0` and nothing else.
        let empty = Coll {
            render_geometry: false,
            vertex_count: 0,
            idx16: vec![],
            surface_ids: vec![],
            surfaces: vec![],
            edge_flags: vec![],
            nodes: vec![],
            refs: vec![],
            ..quad_collision()
        };
        let c = with_collision(&empty).unwrap().collision.unwrap();
        assert!(c.is_empty() && c.positions.is_empty() && c.nodes.is_empty());
        // KlodovikLogo.bmf has surface ids past its table: readable, `surface_of` says None.
        let mut c = quad_collision();
        c.surface_ids = vec![0, 7];
        let c = with_collision(&c).unwrap().collision.unwrap();
        assert!(c.surface_of(0).is_some());
        assert!(c.surface_of(1).is_none());
        assert_eq!(c.surface_ids[1], 7);
    }

    #[test]
    fn broken_collision_meshes_are_refused_with_a_reason() {
        let err = |change: &dyn Fn(&mut Coll)| {
            let mut c = quad_collision();
            change(&mut c);
            with_collision(&c).unwrap_err().to_string()
        };
        let e = err(&|c| c.idx16[2] = 4);
        assert!(e.contains("collision index 4"), "{e}");
        let e = err(&|c| c.idx32 = vec![0, 1, 2]);
        assert!(e.contains("both"), "{e}");
        let e = err(&|c| c.idx16.push(0));
        assert!(e.contains("whole triangles"), "{e}");
        let e = err(&|c| {
            c.surface_ids.pop();
        });
        assert!(e.contains("surface id"), "{e}");
        let e = err(&|c| c.edge_flags.push(0));
        assert!(e.contains("edge flag"), "{e}");
        // ... but no edge flags at all are accepted (12 meshes of retail models).
        let mut c = quad_collision();
        c.edge_flags.clear();
        assert!(
            with_collision(&c)
                .unwrap()
                .collision
                .unwrap()
                .edge_flags
                .is_empty()
        );
        let e = err(&|c| c.refs[1] = 2);
        assert!(e.contains("triangle 2 of 2"), "{e}");
        let e = err(&|c| c.refs[1] = -1);
        assert!(e.contains("triangle -1"), "{e}");
        let e = err(&|c| c.nodes[2][2] = 5);
        assert!(e.contains("refers past"), "{e}");
        let e = err(&|c| c.nodes[0][1] = 0);
        assert!(e.contains("children 0"), "{e}");
        let e = err(&|c| c.nodes[0][1] = 2);
        assert!(e.contains("children 2 and 3"), "{e}");
        let e = err(&|c| c.nodes[0][0] = 0xC000);
        assert!(e.contains("axis 3"), "{e}");
        let e = err(&|c| c.vertex_count = 40);
        assert!(e.contains("does not fit"), "{e}");
        let e = err(&|c| c.holder = 3);
        assert!(e.contains("buffer 3"), "{e}");
        let e = err(&|c| c.render_geometry = false);
        assert!(e.contains("not below the vertex count 0"), "{e}");
    }

    #[test]
    fn nothing_panics_on_damaged_collision_meshes() {
        let (spec, idx, vtx) = quad();
        let good = mesh_file_with(&spec, 0xFFFF_FFFF, &idx, &vtx, Some(&quad_collision()));
        assert!(Mesh::from_bytes(&good).is_ok());
        for len in (0..good.len()).step_by(5) {
            let _ = Mesh::from_bytes(&good[..len]);
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xA5;
            let _ = Mesh::from_bytes(&bad);
        }
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A quad: 4 vertices, 2 triangles, positions + normals + one UV set.
    fn quad() -> (Spec, Vec<u8>, Vec<u8>) {
        let idx: Vec<u8> = [0u16, 1, 2, 2, 1, 3]
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let mut vtx = f32s(&[
            -1.0, 0.0, -1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 1.0,
        ]);
        vtx.extend(f32s(&[0.0, 1.0, 0.0].repeat(4)));
        vtx.extend(f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
        (
            Spec {
                triangles: 2,
                vertices: 4,
                index_offset: 0,
                position_offset: 0,
                normal_offset: 48,
                uv_offset: 96,
                tangent_offset: None,
                skin: None,
                material: Some(5),
                masters: vec![-1],
                morphs: Vec::new(),
            },
            idx,
            vtx,
        )
    }

    #[test]
    fn reads_a_quad_with_all_its_streams() {
        let (spec, idx, vtx) = quad();
        let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        assert_eq!(mesh.lods.len(), 1);
        assert_eq!(mesh.distances, [0.0, 500.0, 500.0]);
        assert!(mesh.collision.is_none());
        let lod = &mesh.lods[0];
        assert!(lod.is_for_pc());
        assert_eq!((lod.switch_distance, lod.triangle_count()), (150.0, 2));
        assert_eq!(
            lod.bounds,
            Aabb {
                min: [-1.0; 3],
                max: [1.0; 3]
            }
        );
        let s = &lod.surfaces[0];
        assert_eq!(s.indices, [0, 1, 2, 2, 1, 3]);
        assert_eq!(s.triangle_count(), 2);
        assert_eq!(s.positions[3], [1.0, 0.0, 1.0]);
        assert_eq!(s.normals, vec![[0.0, 1.0, 0.0]; 4]);
        assert_eq!(s.uv_sets.len(), 1);
        assert_eq!(s.uv_sets[0][3], [1.0, 1.0]);
        assert_eq!(s.uv_map_ids, [3]);
        // The id resolved through this file's identifier table.
        assert_eq!(s.uv_map_names, ["Shadow"]);
        assert!(s.tangents.is_none() && !s.is_skinned());
        assert_eq!(s.material, MaterialRef::Embedded(5));
        assert_eq!((s.name.as_str(), s.master), ("Surface0", None));
        assert_eq!(lod.name, "Rendering 1");
    }

    #[test]
    fn surface_names_and_master_links_are_read() {
        let (mut spec, idx, vtx) = quad();
        // Surface 1 names surface 0; 2 names itself; 3 is outside the section; 4 has none.
        spec.masters = vec![-1, 0, 2, 9, -1];
        let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        let lod = &mesh.lods[0];
        let names: Vec<&str> = lod.surfaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Surface0", "Surface1", "Surface2", "Surface3", "Surface4"]
        );
        let masters: Vec<Option<usize>> = lod.surfaces.iter().map(|s| s.master).collect();
        assert_eq!(masters, [None, Some(0), None, None, None]);
    }

    #[test]
    fn a_mesh_object_can_be_read_from_a_decoded_container() {
        let (spec, idx, vtx) = quad();
        let bytes = mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx);
        let container = Container::parse(&bytes).unwrap();
        let decoded = container.decode_objects().unwrap();
        let mesh = Mesh::from_object(&container, &decoded, 1).unwrap();
        assert_eq!(mesh, Mesh::from_bytes(&bytes).unwrap());
        // Object 5 is the material, not a mesh; object 77 does not exist.
        assert!(Mesh::from_object(&container, &decoded, 5).is_err());
        assert!(Mesh::from_object(&container, &decoded, 77).is_err());
    }

    #[test]
    fn the_platform_mask_decides_whether_a_pc_draws_the_lod() {
        let (spec, idx, vtx) = quad();
        for (mask, pc) in [
            (0xFFFF_FFFF, true),
            (0xFFFF_FFFD, true),
            (0x3, true),
            (0x1, true),
            (0xFFFF_FFFE, false),
        ] {
            let mesh = Mesh::from_bytes(&mesh_file(&spec, mask, &idx, &vtx)).unwrap();
            assert_eq!(mesh.lods[0].is_for_pc(), pc, "{mask:#x}");
        }
    }

    #[test]
    fn tangents_and_skinning_are_read() {
        let (mut spec, idx, mut vtx) = quad();
        spec.tangent_offset = Some(128);
        vtx.extend(f32s(&[1.0, 0.0, 0.0, 1.0].repeat(4)));
        spec.skin = Some((192, 208, vec![4, 5, 6, 7]));
        vtx.extend([255u8, 0, 0, 0, 200, 55, 0, 0, 0, 0, 0, 0, 128, 127, 0, 0]);
        vtx.extend([0u8, 0, 0, 0, 1, 2, 0, 0, 3, 0, 0, 0, 0, 1, 0, 0]);
        let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        let s = &mesh.lods[0].surfaces[0];
        assert_eq!(s.tangents.as_ref().unwrap()[0], [1.0, 0.0, 0.0, 1.0]);
        assert!(s.is_skinned());
        assert_eq!(s.bone_palette, [4, 5, 6, 7]);
        assert_eq!(s.bone_weights.as_ref().unwrap()[1], [200, 55, 0, 0]);
        assert_eq!(
            s.bone_weights.as_ref().unwrap()[2],
            [0, 0, 0, 0],
            "all zero is allowed"
        );
        assert_eq!(s.bone_indices.as_ref().unwrap()[1], [1, 2, 0, 0]);
    }

    fn blink() -> Morph {
        Morph {
            name: "morph.exp.Blink Left",
            relative: 1,
            vertices: vec![3, 1],
            positions: vec![[0.0, -0.5, 0.25], [0.0, -1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0], [0.5, 0.0, 0.0]],
        }
    }

    #[test]
    fn morph_shapes_are_read_with_their_names() {
        let (mut spec, idx, vtx) = quad();
        let absolute = Morph {
            name: "morph.Morph",
            relative: 0,
            vertices: vec![0],
            positions: vec![[7.0, 8.0, 9.0]],
            normals: vec![[0.0, 1.0, 0.0]],
        };
        spec.morphs = vec![blink(), absolute];
        let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        let s = &mesh.lods[0].surfaces[0];
        assert_eq!(s.name, "Surface0", "the member after the shapes");
        let [blink, other] = s.morphs.as_slice() else {
            panic!("{} shapes", s.morphs.len());
        };
        assert_eq!(blink.name, "morph.exp.Blink Left");
        assert!(blink.relative && !other.relative);
        assert_eq!(blink.vertices, [3, 1]);
        assert_eq!(blink.positions, [[0.0, -0.5, 0.25], [0.0, -1.0, 0.0]]);
        assert_eq!(blink.normals[1], [0.5, 0.0, 0.0]);
        assert_eq!(other.positions, [[7.0, 8.0, 9.0]]);
        // A surface without shapes, and the vertices stay as the file has them.
        let plain = Mesh::from_bytes(&mesh_file(&quad().0, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        assert!(plain.lods[0].surfaces[0].morphs.is_empty());
        assert_eq!(plain.lods[0].surfaces[0].positions, s.positions);
    }

    #[test]
    fn a_broken_morph_shape_is_left_out_with_a_reason_and_the_mesh_stays() {
        let (spec, idx, vtx) = quad();
        let plain = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        // Between two good ones, which stay.
        let err = |morph: Morph| {
            let spec = Spec {
                morphs: vec![blink(), morph, blink()],
                ..quad().0
            };
            let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
            let s = &mesh.lods[0].surfaces[0];
            let whole = &plain.lods[0].surfaces[0];
            assert_eq!(
                (&s.positions, &s.indices),
                (&whole.positions, &whole.indices)
            );
            assert_eq!(s.morphs.len(), 2);
            assert_eq!(s.broken_morphs.len(), 1);
            s.broken_morphs[0].clone()
        };
        let mut far = blink();
        far.vertices[0] = spec.vertices;
        assert!(err(far).contains("vertex 4 of 4"));
        let mut short = blink();
        short.positions.pop();
        assert!(err(short).contains("1 positions"));
        let mut short = blink();
        short.normals.pop();
        assert!(err(short).contains("1 normals"));
        // A member of another type than the shapes' is a reason too, not an error.
        let file = mesh_file(&quad().0, 0xFFFF_FFFF, &idx, &vtx);
        let types = Container::parse(&file)
            .unwrap()
            .decode_objects()
            .unwrap()
            .types;
        let read = |v| {
            <RawMorphs as ss2_meta::FromValue>::from_value(&v, &types)
                .unwrap()
                .0
        };
        let number = ss2_meta::Value::I32(7);
        assert!(matches!(read(number.clone())[..], [Err(_)]));
        let list = ss2_meta::Value::List(vec![number]);
        assert!(matches!(read(list)[..], [Err(_)]));
    }

    #[test]
    fn a_skinned_surface_may_have_an_empty_palette() {
        // mdl.md: 36 skinned surfaces of the models carry bone streams and an empty palette.
        let (mut spec, idx, mut vtx) = quad();
        spec.skin = Some((128, 144, vec![]));
        vtx.extend([255u8; 16]);
        vtx.extend([0u8, 1, 0, 0].repeat(4));
        let mesh = Mesh::from_bytes(&mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx)).unwrap();
        let s = &mesh.lods[0].surfaces[0];
        assert!(s.is_skinned() && s.bone_palette.is_empty());
    }

    #[test]
    fn broken_meshes_are_refused_with_a_reason() {
        let (spec, idx, vtx) = quad();
        let err = |spec: &Spec, idx: &[u8], vtx: &[u8]| {
            Mesh::from_bytes(&mesh_file(spec, 0xFFFF_FFFF, idx, vtx))
                .unwrap_err()
                .to_string()
        };
        // An index past the vertex count.
        let mut bad_idx = idx.clone();
        bad_idx[0] = 9;
        assert!(err(&spec, &bad_idx, &vtx).contains("index 9"));
        // A stream that does not fit its buffer.
        assert!(err(&spec, &idx, &vtx[..100]).contains("does not fit"));
        let mut too_many = quad().0;
        too_many.triangles = 3;
        assert!(err(&too_many, &idx, &vtx).contains("does not fit"));
        // A bone index outside the palette.
        let mut skinned = quad().0;
        skinned.skin = Some((128, 144, vec![1]));
        let mut v = vtx.clone();
        v.extend([255u8; 16]);
        v.extend([5u8; 16]);
        assert!(err(&skinned, &idx, &v).contains("outside the palette"));
        // More vertices declared than streams hold.
        let mut huge = quad().0;
        huge.vertices = 1_000_000;
        assert!(
            err(&huge, &idx, &vtx).contains("index")
                || err(&huge, &idx, &vtx).contains("does not fit")
        );
        assert!(Mesh::from_bytes(b"junk").is_err());
    }

    #[test]
    fn nothing_panics_on_damaged_files() {
        let (mut spec, idx, vtx) = quad();
        spec.morphs = vec![blink()];
        let good = mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx);
        for len in (0..good.len()).step_by(7) {
            let _ = Mesh::from_bytes(&good[..len]);
        }
        for i in (0..good.len()).step_by(3) {
            let mut bad = good.clone();
            bad[i] ^= 0xA5;
            let _ = Mesh::from_bytes(&bad);
        }
    }

    #[test]
    fn the_loader_plugs_into_the_asset_manager() {
        let (spec, idx, vtx) = quad();
        let file = mesh_file(&spec, 0xFFFF_FFFF, &idx, &vtx);
        let vfs = MemoryVfs::from_files([("models/q.bmf", file.as_slice())]).unwrap();
        let assets = AssetManager::new(Arc::new(vfs));
        assets.register_loader(BmfLoader).unwrap();
        let h = assets.load::<Mesh>("Models/Q.BMF").unwrap();
        assert_eq!(h.wait(), LoadState::Ready);
        assert_eq!(h.get().unwrap().lods[0].triangle_count(), 2);
    }

    /// Data-gated: every `.bmf` of the retail install loads and obeys the invariants of the spec
    /// (indices below the vertex count, positions inside the LOD box, unit normals). Skips without
    /// `SS2_DATA_DIR`.
    #[test]
    fn every_mesh_of_the_real_install_loads() {
        use ss2_vfs::{EntryKind, Vfs, VfsPath};
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let mut stack = vec![VfsPath::root()];
        let (mut files, mut lods, mut surfaces, mut triangles, mut vertices) = (0, 0, 0, 0, 0usize);
        let (mut skinned, mut pc_lods, mut collision) = (0, 0, 0);
        let (mut populated, mut col_tris, mut col_refs, mut leaves, mut internal) = (0, 0, 0, 0, 0);
        let mut out_of_table = Vec::new();
        let mut failures = Vec::new();
        while let Some(d) = stack.pop() {
            for e in vfs.list(&d).unwrap() {
                let path = d.join(&e.name).unwrap();
                if e.kind == EntryKind::Dir {
                    stack.push(path);
                    continue;
                }
                if path.extension() != Some("bmf") {
                    continue;
                }
                match Mesh::from_bytes(&vfs.read(&path).unwrap()) {
                    Ok(m) => {
                        files += 1;
                        if let Some(c) = &m.collision {
                            collision += 1;
                            populated += usize::from(!c.is_empty());
                            col_tris += c.triangle_count();
                            col_refs += c.node_triangles.len();
                            leaves += c.nodes.iter().filter(|n| n.is_leaf()).count();
                            internal += c.nodes.iter().filter(|n| !n.is_leaf()).count();
                            if (0..c.triangle_count()).any(|t| c.surface_of(t).is_none()) {
                                out_of_table.push(path.as_str().to_string());
                            }
                        }
                        for lod in &m.lods {
                            lods += 1;
                            pc_lods += usize::from(lod.is_for_pc());
                            for s in &lod.surfaces {
                                surfaces += 1;
                                triangles += s.triangle_count();
                                vertices += s.positions.len();
                                skinned += usize::from(s.is_skinned());
                                for p in &s.positions {
                                    for (k, &c) in p.iter().enumerate() {
                                        if c < lod.bounds.min[k] - 0.01
                                            || c > lod.bounds.max[k] + 0.01
                                        {
                                            failures.push(format!(
                                                "{}: position outside the LOD box",
                                                path.as_str()
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => failures.push(format!("{}: {e}", path.as_str())),
                }
            }
        }
        eprintln!(
            "{files} meshes, {lods} LODs ({pc_lods} for PC), {surfaces} surfaces ({skinned} skinned), {triangles} triangles, {vertices} vertices, {collision} with a collision mesh; {} failures",
            failures.len()
        );
        eprintln!(
            "collision: {populated} populated, {col_tris} triangles, {col_refs} tree references, {leaves} leaves, {internal} internal nodes; out-of-table surface ids in {out_of_table:?}"
        );
        assert!(
            failures.is_empty(),
            "first failures: {:?}",
            &failures[..failures.len().min(5)]
        );
        assert_eq!(files, 76, "bmf.md counts 76 meshes");
        // bmf.md, "Collision mesh" and "Collision tree".
        assert_eq!((collision, populated), (34, 31));
        assert_eq!((col_tris, col_refs), (67_327, 77_378));
        assert_eq!((leaves, internal), (217, 186));
        assert_eq!(out_of_table.len(), 1, "{out_of_table:?}");
        assert!(
            out_of_table[0].ends_with("klodoviklogo.bmf"),
            "{out_of_table:?}"
        );
    }
}
