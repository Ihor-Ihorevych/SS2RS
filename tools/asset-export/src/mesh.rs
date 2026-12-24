//! `.bmf` to glTF 2.0 (`.gltf` with the buffer embedded as a data URI, or binary `.glb`).
//!
//! What is written: per LOD one glTF mesh, per surface one triangle-list primitive with
//! `POSITION`, `NORMAL`, optional `TANGENT` and one `TEXCOORD_n` per UV stream, `UNSIGNED_SHORT`
//! indices, and the bounding box of the LOD in the node's `extras`. Materials come from the
//! surface's `.mtr` reference or embedded preset (`ss2-format-mtr`); the textures are **external
//! references** (relative URIs of the PNG the texture exporter writes for the same path), never
//! embedded. A `.bmf` names no skeleton, so its bone data is left out (the export says so); a
//! `.mdl` does, and [`crate::model`] hands the skeleton and its animations to [`write`], which
//! makes a glTF skin, joint nodes and glTF animations.
//!
//! The engine's handedness, triangle winding and UV orientation are unknown (`bmf.md`, open
//! questions): coordinates and UVs are written as stored and the materials are double sided;
//! `--flip-winding` swaps the winding of every triangle.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use ss2_core::math::Quat;
use ss2_format_ans::Animation;
use ss2_format_bmf::{Lod, MaterialRef, Mesh, Surface};
use ss2_format_mtr::{Material, MaterialFile, Param, ShaderClass, ShaderConfig, TextureRef};
use ss2_meta::Container;
use ss2_render_api::skinning::SkeletonData;
use ss2_world::load::retarget_scale;

use crate::base64;
use crate::error::{ExportError, Result};

const GENERATOR: &str = concat!("ss2 asset-export ", env!("CARGO_PKG_VERSION"));
const FLOAT: u32 = 5126;
const UNSIGNED_SHORT: u32 = 5123;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// Which LODs to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LodSel {
    /// One LOD by number (0 is the nearest).
    One(u32),
    /// Every LOD, each as its own node.
    All,
}

/// The file flavour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GltfFormat {
    /// JSON with the buffer as a base64 data URI (one self-contained file).
    Gltf,
    /// Binary container (one file).
    Glb,
}

/// Options of a mesh export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshOptions {
    /// LODs to write.
    pub lods: LodSel,
    /// Output flavour.
    pub format: GltfFormat,
    /// Swap two indices of every triangle.
    pub flip_winding: bool,
    /// Write normals and tangents exactly as stored. By default a normal or tangent whose xyz is
    /// zero or not of unit length (the Khronos validator rejects those, and some retail meshes
    /// have zero ones) is normalised, or replaced by +Y / +X when it is zero, and counted in the
    /// warnings.
    pub raw_vectors: bool,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self {
            lods: LodSel::One(0),
            format: GltfFormat::Glb,
            flip_winding: false,
            raw_vectors: false,
        }
    }
}

/// Where the exporter reads the `.mtr` files a surface may reference.
pub trait Resolver {
    /// The bytes of the file at the install path `path`, if it can be read.
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}

/// A resolver that finds nothing (a mesh read from a plain file, without an install).
pub struct NoResolver;

impl Resolver for NoResolver {
    fn read(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
}

/// What the exporter needs to know about the file besides its bytes.
pub struct MeshContext<'a> {
    /// The name of the mesh (the file stem), used for node and mesh names.
    pub name: &'a str,
    /// The folder of the mesh inside the install, lower case, `/` separated, without a leading
    /// or trailing slash (`""` for the root or when unknown); texture URIs are relative to it.
    pub dir: &'a str,
    /// Reader of the referenced material files.
    pub resolver: &'a dyn Resolver,
}

/// The facts about an export, for reports and manifests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshInfo {
    /// LODs in the file.
    pub lods_in_file: usize,
    /// LODs written.
    pub lods_written: usize,
    /// Primitives (surfaces) written.
    pub primitives: usize,
    /// Vertices written.
    pub vertices: usize,
    /// Triangles written.
    pub triangles: usize,
    /// Materials written.
    pub materials: usize,
    /// External textures referenced, as lower-case install paths, sorted.
    pub textures: Vec<String>,
    /// Normals that were zero or not of unit length and were repaired (see
    /// [`MeshOptions::raw_vectors`]).
    pub repaired_normals: usize,
    /// Tangents that were zero, not of unit length or had a bad sign and were repaired.
    pub repaired_tangents: usize,
    /// Surfaces that carry bone data.
    pub skinned_surfaces: usize,
    /// Primitives written with joints and weights.
    pub skinned_primitives: usize,
    /// Joints of the skeleton written.
    pub joints: usize,
    /// Animations written.
    pub animations: usize,
    /// Union box of the written LODs (`None` if nothing was written).
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// Things that were left out or could not be resolved.
    pub warnings: Vec<String>,
}

/// A glTF file and what is in it.
#[derive(Clone, Debug)]
pub struct MeshExport {
    /// The file bytes (`.gltf` JSON or `.glb`).
    pub bytes: Vec<u8>,
    /// The facts about it.
    pub info: MeshInfo,
}

// ---------------------------------------------------------------------------------------------
// Paths and URIs

/// The lower-case PNG path (`/` separated) the texture exporter writes for the `.tex` path
/// `path` of a material file.
pub fn texture_png_key(path: &str) -> String {
    let p = path.replace('\\', "/").to_lowercase();
    let p = p.trim_start_matches('/');
    match p.strip_suffix(".tex") {
        Some(stem) => format!("{stem}.png"),
        None => format!("{p}.png"),
    }
}

fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The relative URI that leads from the folder `from_dir` to the file `to` (both install paths
/// without leading slash, `/` separated, `from_dir` may be empty). Segments are percent-encoded.
pub fn relative_uri(from_dir: &str, to: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    // The file name itself is never "common" (it is not a folder of `from`).
    let common = common.min(to.len().saturating_sub(1));
    let mut parts: Vec<String> = vec!["..".to_string(); from.len() - common];
    parts.extend(to[common..].iter().map(|s| percent_encode_segment(s)));
    parts.join("/")
}

// ---------------------------------------------------------------------------------------------
// Materials

/// What the exporter keeps of one material.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialInfo {
    /// Name for the glTF material.
    pub name: String,
    /// Where it came from (`embedded preset 5` or the `.mtr` path).
    pub origin: String,
    /// The shader class, if known.
    pub shader: Option<String>,
    /// Every external texture of the chosen config: `(member number, install path)`.
    pub textures: Vec<(u32, String)>,
    /// The texture used as the base colour: install path and the UV map id it names.
    pub base_color: Option<(String, Option<u32>)>,
    /// Why the material is incomplete, if it is.
    pub warning: Option<String>,
}

/// The member number of the base (diffuse) map of a shader's arguments (`mtr.md`: the shade
/// shader's group 1 at `.10`, the specular shader's base colour map at `.21`, the reflection and
/// pixel-light shaders' base map at `.10`). Other shaders have none we can name.
pub fn base_color_member(shader: ShaderClass) -> Option<u32> {
    match shader {
        ShaderClass::Shade | ShaderClass::Reflection | ShaderClass::PolyBump => Some(10),
        ShaderClass::Specular => Some(21),
        _ => None,
    }
}

fn pick_config(material: &Material) -> Option<&ShaderConfig> {
    material
        .configs
        .iter()
        .find(|c| c.platform_mask & 1 != 0)
        .or_else(|| material.configs.first())
}

/// Describe `material` (a preset of a `.mtr` or a `.bmf`) for glTF.
pub fn describe_material(material: &Material, name: String, origin: String) -> MaterialInfo {
    let Some(config) = pick_config(material) else {
        return MaterialInfo {
            name,
            origin,
            shader: None,
            textures: Vec::new(),
            base_color: None,
            warning: Some("the preset has no shader config".to_string()),
        };
    };
    let textures: Vec<(u32, String)> = config
        .textures()
        .map(|(m, p)| (m, p.replace('\\', "/").to_lowercase()))
        .collect();
    let base_color =
        base_color_member(config.shader).and_then(|member| match config.param(member) {
            Some(Param::Texture(TextureRef::External(path))) => Some((
                path.replace('\\', "/").to_lowercase(),
                config.uv_map_of(member),
            )),
            _ => None,
        });
    MaterialInfo {
        name,
        origin,
        shader: Some(format!("{:?}", config.shader)),
        textures,
        base_color,
        warning: None,
    }
}

fn file_stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub(crate) fn resolve_material(
    reference: &MaterialRef,
    container: &Container<'_>,
    decoded: &ss2_meta::Decoded,
    resolver: &dyn Resolver,
) -> Option<MaterialInfo> {
    match reference {
        MaterialRef::None => None,
        MaterialRef::Embedded(id) => {
            let name = format!("preset-{id}");
            let origin = format!("embedded preset {id}");
            Some(match Material::from_preset(container, decoded, *id) {
                Ok(m) => describe_material(&m, name, origin),
                Err(e) => incomplete(name, origin, format!("the preset cannot be read: {e}")),
            })
        }
        MaterialRef::External(path) => {
            let name = file_stem(path).to_string();
            let origin = path.clone();
            let lookup = path.replace('\\', "/").to_lowercase();
            Some(match resolver.read(&lookup) {
                None => incomplete(
                    name,
                    origin,
                    "the material file was not read (no install given, or not found)".to_string(),
                ),
                Some(bytes) => match MaterialFile::from_bytes(&bytes) {
                    Ok(file) => match file.presets.first() {
                        Some(m) => describe_material(m, name, origin),
                        None => incomplete(name, origin, "the file has no preset".to_string()),
                    },
                    Err(e) => incomplete(name, origin, format!("the file cannot be read: {e}")),
                },
            })
        }
    }
}

fn incomplete(name: String, origin: String, warning: String) -> MaterialInfo {
    MaterialInfo {
        name,
        origin,
        shader: None,
        textures: Vec::new(),
        base_color: None,
        warning: Some(warning),
    }
}

// ---------------------------------------------------------------------------------------------
// The glTF document

/// Binary buffer plus the views and accessors that index it.
#[derive(Default)]
struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Builder {
    fn pad4(&mut self) {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
    }

    /// Append `bytes` as a buffer view (4-byte aligned) and add an accessor for it. Returns the
    /// accessor index.
    fn accessor(&mut self, bytes: &[u8], target: u32, spec: Value) -> usize {
        let accessor = self.data_accessor(bytes, spec);
        let view = self.views.len() - 1;
        self.views[view]["target"] = json!(target);
        accessor
    }

    /// As [`Builder::accessor`] for data that no GPU buffer holds (matrices, animation keys):
    /// the view has no target.
    fn data_accessor(&mut self, bytes: &[u8], spec: Value) -> usize {
        self.pad4();
        let view = self.views.len();
        self.views.push(json!({
            "buffer": 0,
            "byteOffset": self.bin.len(),
            "byteLength": bytes.len(),
        }));
        self.bin.extend_from_slice(bytes);
        let mut acc = spec;
        acc["bufferView"] = json!(view);
        acc["byteOffset"] = json!(0);
        self.accessors.push(acc);
        self.accessors.len() - 1
    }
}

fn check_finite(what: &str, surface: usize, values: impl Iterator<Item = f32>) -> Result<()> {
    for v in values {
        if !v.is_finite() {
            return Err(ExportError::Encode(format!(
                "surface {surface}: a {what} value is not a finite number ({v}); glTF cannot hold it"
            )));
        }
    }
    Ok(())
}

fn f32_bytes<const N: usize>(values: &[[f32; N]]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|v| v.iter().flat_map(|c| c.to_le_bytes()))
        .collect()
}

fn min_max(positions: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in positions {
        for c in 0..3 {
            min[c] = min[c].min(p[c]);
            max[c] = max[c].max(p[c]);
        }
    }
    (min, max)
}

fn num3(v: [f32; 3]) -> Value {
    json!([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])])
}

struct Doc<'a> {
    builder: Builder,
    materials: Vec<Value>,
    material_index: BTreeMap<String, usize>,
    images: Vec<Value>,
    textures: Vec<Value>,
    texture_index: BTreeMap<String, usize>,
    dir: &'a str,
    /// Bones a palette names and the skeleton lacks.
    missing_bones: BTreeSet<String>,
    /// Skinned vertices with no weight on a bone of the skeleton.
    unbound_vertices: usize,
    info: MeshInfo,
}

impl Doc<'_> {
    fn texture(&mut self, path: &str) -> usize {
        if let Some(i) = self.texture_index.get(path) {
            return *i;
        }
        let uri = relative_uri(self.dir, &texture_png_key(path));
        self.images.push(json!({ "uri": uri, "name": path }));
        self.textures
            .push(json!({ "source": self.images.len() - 1 }));
        let i = self.textures.len() - 1;
        self.texture_index.insert(path.to_string(), i);
        i
    }

    /// The glTF material index for `info` used on a surface with `uv_count` UV streams and the
    /// UV map ids `uv_map_ids`.
    fn material(&mut self, info: &MaterialInfo, uv_map_ids: &[u32], uv_count: usize) -> usize {
        // Which TEXCOORD the base colour reads: the stream whose map id the material names.
        let texcoord = info.base_color.as_ref().and_then(|(_, uv_map)| {
            let at = uv_map
                .and_then(|id| uv_map_ids.iter().position(|m| *m == id))
                .unwrap_or(0);
            (at < uv_count).then_some(at)
        });
        let key = format!("{}|{}|{:?}", info.origin, info.name, texcoord);
        if let Some(i) = self.material_index.get(&key) {
            return *i;
        }
        let mut pbr = json!({ "metallicFactor": 0.0, "roughnessFactor": 1.0 });
        if let (Some((path, _)), Some(tc)) = (&info.base_color, texcoord) {
            let index = self.texture(path);
            pbr["baseColorTexture"] = json!({ "index": index, "texCoord": tc });
        }
        let textures: Vec<Value> = info
            .textures
            .iter()
            .map(|(m, p)| json!({ "member": m, "path": p }))
            .collect();
        for (_, p) in &info.textures {
            if !self.info.textures.contains(p) {
                self.info.textures.push(p.clone());
            }
        }
        let mut ss2 = json!({ "origin": info.origin, "textures": textures });
        if let Some(shader) = &info.shader {
            ss2["shader"] = json!(shader);
        }
        if let Some(w) = &info.warning {
            ss2["warning"] = json!(w);
            self.info
                .warnings
                .push(format!("material {}: {w}", info.name));
        }
        self.materials.push(json!({
            "name": info.name,
            "doubleSided": true,
            "pbrMetallicRoughness": pbr,
            "extras": { "ss2": ss2 },
        }));
        let i = self.materials.len() - 1;
        self.material_index.insert(key, i);
        i
    }
}

/// How far from 1 the length of a unit vector may be before it is repaired (the Khronos validator
/// allows 0.0005).
const UNIT_TOLERANCE: f32 = 1e-4;

/// `normal` made a unit vector: kept if it is one, normalised if it only has the wrong length,
/// +Y if it is zero. The flag says whether it was changed.
fn repair_normal(n: [f32; 3]) -> ([f32; 3], bool) {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if (len - 1.0).abs() <= UNIT_TOLERANCE {
        (n, false)
    } else if len > 1e-6 {
        ([n[0] / len, n[1] / len, n[2] / len], true)
    } else {
        ([0.0, 1.0, 0.0], true)
    }
}

/// `tangent` with a unit xyz (as for normals; +X if zero) and a handedness `w` of exactly +1 or -1.
fn repair_tangent(t: [f32; 4]) -> ([f32; 4], bool) {
    let (xyz, changed) = repair_normal([t[0], t[1], t[2]]);
    let xyz = if changed && xyz == [0.0, 1.0, 0.0] {
        [1.0, 0.0, 0.0]
    } else {
        xyz
    };
    let w = if t[3] < 0.0 { -1.0 } else { 1.0 };
    ([xyz[0], xyz[1], xyz[2], w], changed || w != t[3])
}

fn primitive(
    doc: &mut Doc<'_>,
    surface: &Surface,
    number: usize,
    opts: &MeshOptions,
    material: Option<usize>,
    bound: Option<&Bound>,
) -> Result<Option<Value>> {
    let flip = opts.flip_winding;
    let vertices = surface.positions.len();
    if vertices == 0 || surface.indices.is_empty() {
        doc.info.warnings.push(format!(
            "surface {number} has no vertices or no triangles and was left out"
        ));
        return Ok(None);
    }
    if !surface.indices.len().is_multiple_of(3) {
        return Err(ExportError::Encode(format!(
            "surface {number}: {} indices are not a whole number of triangles",
            surface.indices.len()
        )));
    }
    check_finite(
        "position",
        number,
        surface.positions.iter().flatten().copied(),
    )?;
    check_finite("normal", number, surface.normals.iter().flatten().copied())?;
    if let Some(t) = &surface.tangents {
        check_finite("tangent", number, t.iter().flatten().copied())?;
    }
    for set in &surface.uv_sets {
        check_finite("UV", number, set.iter().flatten().copied())?;
    }
    let (min, max) = min_max(&surface.positions);
    let mut normals = surface.normals.clone();
    let mut tangents = surface.tangents.clone();
    if !opts.raw_vectors {
        for n in &mut normals {
            let (fixed, changed) = repair_normal(*n);
            *n = fixed;
            doc.info.repaired_normals += usize::from(changed);
        }
        for t in tangents.iter_mut().flatten() {
            let (fixed, changed) = repair_tangent(*t);
            *t = fixed;
            doc.info.repaired_tangents += usize::from(changed);
        }
    }
    let mut attributes = Map::new();
    let b = &mut doc.builder;
    attributes.insert(
        "POSITION".into(),
        json!(b.accessor(
            &f32_bytes(&surface.positions),
            ARRAY_BUFFER,
            json!({
                "componentType": FLOAT, "count": vertices, "type": "VEC3",
                "min": num3(min), "max": num3(max),
            })
        )),
    );
    if normals.len() == vertices {
        attributes.insert(
            "NORMAL".into(),
            json!(b.accessor(
                &f32_bytes(&normals),
                ARRAY_BUFFER,
                json!({ "componentType": FLOAT, "count": vertices, "type": "VEC3" })
            )),
        );
    }
    if let Some(t) = tangents.as_ref().filter(|t| t.len() == vertices) {
        attributes.insert(
            "TANGENT".into(),
            json!(b.accessor(
                &f32_bytes(t),
                ARRAY_BUFFER,
                json!({ "componentType": FLOAT, "count": vertices, "type": "VEC4" })
            )),
        );
    }
    for (n, set) in surface.uv_sets.iter().enumerate() {
        if set.len() != vertices {
            continue;
        }
        attributes.insert(
            format!("TEXCOORD_{n}"),
            json!(b.accessor(
                &f32_bytes(set),
                ARRAY_BUFFER,
                json!({ "componentType": FLOAT, "count": vertices, "type": "VEC2" })
            )),
        );
    }
    if let Some(bound) = bound {
        let joints: Vec<u8> = bound
            .joints
            .iter()
            .flatten()
            .flat_map(|j| j.to_le_bytes())
            .collect();
        attributes.insert(
            "JOINTS_0".into(),
            json!(b.accessor(
                &joints,
                ARRAY_BUFFER,
                json!({ "componentType": UNSIGNED_SHORT, "count": vertices, "type": "VEC4" })
            )),
        );
        attributes.insert(
            "WEIGHTS_0".into(),
            json!(b.accessor(
                &f32_bytes(&bound.weights),
                ARRAY_BUFFER,
                json!({ "componentType": FLOAT, "count": vertices, "type": "VEC4" })
            )),
        );
    }
    let mut indices = surface.indices.clone();
    if flip {
        for tri in indices.as_chunks_mut::<3>().0 {
            tri.swap(1, 2);
        }
    }
    let index_bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let index_accessor = b.accessor(
        &index_bytes,
        ELEMENT_ARRAY_BUFFER,
        json!({ "componentType": UNSIGNED_SHORT, "count": indices.len(), "type": "SCALAR" }),
    );
    let mut prim = json!({
        "attributes": Value::Object(attributes),
        "indices": index_accessor,
        "mode": 4,
    });
    if let Some(m) = material {
        prim["material"] = json!(m);
    }
    doc.info.primitives += 1;
    doc.info.vertices += vertices;
    doc.info.triangles += indices.len() / 3;
    Ok(Some(prim))
}

fn union(a: Option<([f32; 3], [f32; 3])>, b: ([f32; 3], [f32; 3])) -> Option<([f32; 3], [f32; 3])> {
    Some(match a {
        None => b,
        Some((amin, amax)) => (
            [0, 1, 2].map(|c| amin[c].min(b.0[c])),
            [0, 1, 2].map(|c| amax[c].max(b.1[c])),
        ),
    })
}

fn glb(json_text: &str, bin: &[u8]) -> Vec<u8> {
    let mut json_bytes = json_text.as_bytes().to_vec();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut bin = bin.to_vec();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((json_bytes.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&json_bytes);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(&bin);
    out
}

/// The keys of one track as `(seconds, values)`, strictly ascending and finite.
fn keys<const N: usize>(
    clip: &Animation,
    keys: impl Iterator<Item = (i32, [f32; N])>,
) -> (Vec<f32>, Vec<[f32; N]>) {
    let (mut times, mut values): (Vec<f32>, Vec<[f32; N]>) = (Vec::new(), Vec::new());
    for (frame, value) in keys {
        let time = (i64::from(frame) - i64::from(clip.first_frame)) as f32 * clip.seconds_per_frame;
        let ascending = times.last().is_none_or(|&last| time > last);
        if time.is_finite() && time >= 0.0 && ascending && value.iter().all(|v| v.is_finite()) {
            times.push(time);
            values.push(value);
        }
    }
    (times, values)
}

/// The glTF animation of `clip` on the joints that start at node `first`; `None` when no track
/// reaches a bone. Translations are scaled to the skeleton's bones as the engine poses them;
/// float channels and events have no glTF counterpart.
fn animation(
    builder: &mut Builder,
    clip: &Animation,
    skeleton: &SkeletonData,
    first: usize,
) -> Option<Value> {
    // By node and path: a later track of the same bone wins, as in the engine.
    let mut translations = BTreeMap::new();
    for track in &clip.translations {
        if let Some(bone) = skeleton.index_of_name(&track.target) {
            let scale = retarget_scale(track.inverse_bone_length, skeleton, bone);
            let scaled = track
                .keys
                .iter()
                .map(|k| (k.frame, k.value.map(|c| c * scale)));
            translations.insert(bone, keys(clip, scaled));
        }
    }
    let mut rotations = BTreeMap::new();
    for track in &clip.rotations {
        if let Some(bone) = skeleton.index_of_name(&track.target) {
            let unit = track.keys.iter().filter_map(|k| {
                let q = Quat::from_array(k.value);
                (q.length_squared() > 1e-12).then(|| (k.frame, q.normalize().to_array()))
            });
            rotations.insert(bone, keys(clip, unit));
        }
    }
    let (mut channels, mut samplers) = (Vec::new(), Vec::new());
    let mut channel = |builder: &mut Builder,
                       bone: usize,
                       path: &str,
                       times: &[f32],
                       bytes: &[u8],
                       kind: &str| {
        let (Some(&min), Some(&max)) = (times.first(), times.last()) else {
            return;
        };
        let time_bytes: Vec<u8> = times.iter().flat_map(|t| t.to_le_bytes()).collect();
        let input = builder.data_accessor(
            &time_bytes,
            json!({
                "componentType": FLOAT, "count": times.len(), "type": "SCALAR",
                "min": [min], "max": [max],
            }),
        );
        let output = builder.data_accessor(
            bytes,
            json!({ "componentType": FLOAT, "count": times.len(), "type": kind }),
        );
        samplers.push(json!({ "input": input, "output": output, "interpolation": "LINEAR" }));
        channels.push(json!({
            "sampler": samplers.len() - 1,
            "target": { "node": first + bone, "path": path },
        }));
    };
    for (bone, (times, values)) in &translations {
        channel(
            builder,
            *bone,
            "translation",
            times,
            &f32_bytes(values),
            "VEC3",
        );
    }
    for (bone, (times, values)) in &rotations {
        channel(
            builder,
            *bone,
            "rotation",
            times,
            &f32_bytes(values),
            "VEC4",
        );
    }
    if channels.is_empty() {
        return None;
    }
    Some(json!({ "name": clip.name, "channels": channels, "samplers": samplers }))
}

fn lod_bounds_json(lod: &Lod) -> Value {
    json!({ "min": num3(lod.bounds.min), "max": num3(lod.bounds.max) })
}

/// One mesh to write, with what its surfaces need from the file that holds it.
pub(crate) struct Part<'a> {
    pub(crate) mesh: &'a Mesh,
    /// The material of surface `index` of `lod`.
    #[allow(clippy::type_complexity)]
    pub(crate) material: Box<dyn Fn(&Lod, usize) -> Option<MaterialInfo> + 'a>,
    /// The bone name a palette entry stands for (an identifier of the mesh's file).
    pub(crate) bone_name: Box<dyn Fn(i64) -> Option<String> + 'a>,
}

/// The skeleton and the clips a model is written with.
pub(crate) struct Skinning<'a> {
    pub(crate) skeleton: &'a SkeletonData,
    pub(crate) clips: Vec<&'a Animation>,
}

/// The joints and weights of the vertices of one skinned surface.
struct Bound {
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
}

/// The surface's bone data against the skeleton: palette entries by name, weights made to sum
/// to 1. `None` for a surface without usable bone data.
fn bind(
    doc: &mut Doc<'_>,
    part: &Part<'_>,
    surface: &Surface,
    skeleton: &SkeletonData,
) -> Option<Bound> {
    let (weights, indices) = (
        surface.bone_weights.as_ref()?,
        surface.bone_indices.as_ref()?,
    );
    let vertices = surface.positions.len();
    if surface.bone_palette.is_empty() || weights.len() != vertices || indices.len() != vertices {
        return None;
    }
    let palette: Vec<Option<usize>> = surface
        .bone_palette
        .iter()
        .map(|&entry| {
            let name = (part.bone_name)(entry)?;
            let bone = skeleton.index_of_name(&name);
            if bone.is_none() {
                doc.missing_bones.insert(name);
            }
            bone
        })
        .collect();
    let mut bound = Bound {
        joints: Vec::with_capacity(vertices),
        weights: Vec::with_capacity(vertices),
    };
    for (w, i) in weights.iter().zip(indices) {
        // At most four bones; two entries for one bone are added up.
        let mut found: Vec<(u16, f32)> = Vec::with_capacity(4);
        for (&w, &i) in w.iter().zip(i) {
            let bone = palette.get(usize::from(i)).copied().flatten();
            let Some(bone) = bone.and_then(|b| u16::try_from(b).ok()).filter(|_| w > 0) else {
                continue;
            };
            match found.iter_mut().find(|(j, _)| *j == bone) {
                Some((_, sum)) => *sum += f32::from(w),
                None => found.push((bone, f32::from(w))),
            }
        }
        let total: f32 = found.iter().map(|(_, w)| w).sum();
        let mut joints = [0u16; 4];
        let mut out = [0.0f32; 4];
        if total > 0.0 {
            for (slot, (j, w)) in found.into_iter().enumerate() {
                joints[slot] = j;
                out[slot] = w / total;
            }
        } else {
            // glTF wants weights that sum to 1: the vertex goes with the first bone.
            out[0] = 1.0;
            doc.unbound_vertices += 1;
        }
        bound.joints.push(joints);
        bound.weights.push(out);
    }
    Some(bound)
}

/// Read the `.bmf` file in `bytes` and write it as glTF.
///
/// # Errors
/// The reader's refusal ([`ExportError::Format`]); a LOD that does not exist
/// ([`ExportError::Option`]); a file without any geometry or with a value glTF cannot hold
/// ([`ExportError::Encode`]).
pub fn export_mesh(bytes: &[u8], ctx: &MeshContext<'_>, opts: &MeshOptions) -> Result<MeshExport> {
    let mesh = Mesh::from_bytes(bytes).map_err(|e| ExportError::from_reader(&e))?;
    // The container is parsed a second time for the embedded material presets.
    let container = Container::parse(bytes).map_err(|e| ExportError::from_reader(&e))?;
    let decoded = container
        .decode_objects()
        .map_err(|e| ExportError::from_reader(&e))?;
    let part = Part {
        mesh: &mesh,
        material: Box::new(|lod, s| {
            resolve_material(
                &lod.surfaces.get(s)?.material,
                &container,
                &decoded,
                ctx.resolver,
            )
        }),
        bone_name: Box::new(|_| None),
    };
    write(&[part], None, Vec::new(), ctx, opts)
}

/// Write `parts` as one glTF document, with a skin and animations when `skinning` is given.
/// `warnings` are what the caller already left out.
///
/// # Errors
/// As [`export_mesh`].
pub(crate) fn write(
    parts: &[Part<'_>],
    skinning: Option<&Skinning<'_>>,
    warnings: Vec<String>,
    ctx: &MeshContext<'_>,
    opts: &MeshOptions,
) -> Result<MeshExport> {
    let in_file = parts.iter().map(|p| p.mesh.lods.len()).max().unwrap_or(0);
    if let LodSel::One(n) = opts.lods
        && n as usize >= in_file
    {
        return Err(ExportError::Option(format!(
            "LOD {n} does not exist: the mesh has {in_file} LOD{}",
            if in_file == 1 { "" } else { "s" }
        )));
    }

    let mut doc = Doc {
        builder: Builder::default(),
        materials: Vec::new(),
        material_index: BTreeMap::new(),
        images: Vec::new(),
        textures: Vec::new(),
        texture_index: BTreeMap::new(),
        dir: ctx.dir,
        missing_bones: BTreeSet::new(),
        unbound_vertices: 0,
        info: MeshInfo {
            lods_in_file: in_file,
            warnings,
            ..MeshInfo::default()
        },
    };
    let mut meshes = Vec::new();
    let mut nodes: Vec<Value> = Vec::new();

    for (instance, part) in parts.iter().enumerate() {
        for (number, lod) in part.mesh.lods.iter().enumerate() {
            if matches!(opts.lods, LodSel::One(n) if n as usize != number) {
                continue;
            }
            // glTF gives a skin to a node, so skinned and rigid surfaces go to two nodes.
            let (mut rigid, mut skinned) = (Vec::new(), Vec::new());
            for (s, surface) in lod.surfaces.iter().enumerate() {
                if surface.is_skinned() {
                    doc.info.skinned_surfaces += 1;
                }
                let info = (part.material)(lod, s);
                let material = info
                    .as_ref()
                    .map(|i| doc.material(i, &surface.uv_map_ids, surface.uv_sets.len()));
                let bound = skinning.and_then(|k| bind(&mut doc, part, surface, k.skeleton));
                if let Some(p) = primitive(&mut doc, surface, s, opts, material, bound.as_ref())? {
                    if bound.is_some() {
                        doc.info.skinned_primitives += 1;
                        skinned.push(p);
                    } else {
                        rigid.push(p);
                    }
                }
            }
            if rigid.is_empty() && skinned.is_empty() {
                doc.info
                    .warnings
                    .push(format!("LOD {number} has no geometry"));
                continue;
            }
            let mut name = ctx.name.to_string();
            if parts.len() > 1 {
                name = format!("{name}_mesh{instance}");
            }
            if matches!(opts.lods, LodSel::All) && part.mesh.lods.len() > 1 {
                name = format!("{name}_lod{number}");
            }
            let both = !rigid.is_empty() && !skinned.is_empty();
            for (prims, skin) in [(rigid, false), (skinned, true)] {
                if prims.is_empty() {
                    continue;
                }
                let name = if both && skin {
                    format!("{name}_skinned")
                } else {
                    name.clone()
                };
                meshes.push(json!({ "name": name, "primitives": prims }));
                let mut node = json!({
                    "name": name,
                    "mesh": meshes.len() - 1,
                    "extras": { "ss2": {
                        "lod": number,
                        "switch_distance": f64::from(lod.switch_distance),
                        "platform_mask": lod.platform_mask,
                        "bounds": lod_bounds_json(lod),
                    } },
                });
                if skin {
                    node["skin"] = json!(0);
                }
                nodes.push(node);
            }
            doc.info.lods_written += 1;
            doc.info.bounds = union(doc.info.bounds, (lod.bounds.min, lod.bounds.max));
        }
    }
    if meshes.is_empty() {
        return Err(ExportError::Encode(
            "the mesh has no geometry to export (no surface with vertices and triangles)"
                .to_string(),
        ));
    }

    let mut scene: Vec<usize> = (0..nodes.len()).collect();
    let mut skins = Vec::new();
    let mut animations = Vec::new();
    if let Some(k) = skinning {
        // The joint node of bone `i` is node `first + i`.
        let first = nodes.len();
        let bones = k.skeleton.bones();
        let mut children = vec![Vec::new(); bones.len()];
        let mut roots = Vec::new();
        for (i, bone) in bones.iter().enumerate() {
            match bone.parent.and_then(|id| k.skeleton.index_of(id)) {
                Some(p) => children[p].push(first + i),
                None => roots.push(first + i),
            }
        }
        for (i, (bone, children)) in bones.iter().zip(children).enumerate() {
            let q = bone.rest.rotation.normalize();
            let t = bone.rest.translation;
            let name = k
                .skeleton
                .bone_name(i)
                .map_or_else(|| format!("bone{}", bone.id), str::to_string);
            let mut node = json!({
                "name": name,
                "rotation": [q.x, q.y, q.z, q.w],
                "translation": [t.x, t.y, t.z],
            });
            if !children.is_empty() {
                node["children"] = json!(children);
            }
            nodes.push(node);
        }
        doc.info.joints = bones.len();
        // The joints of a glTF skin need a common root: several root bones hang on one node.
        if roots.len() > 1 {
            scene.push(nodes.len());
            nodes.push(json!({ "name": format!("{}_skeleton", ctx.name), "children": roots }));
        } else {
            scene.append(&mut roots);
        }
        if doc.info.skinned_primitives > 0 {
            let binds: Vec<[f32; 16]> = bones
                .iter()
                .map(|b| b.inverse_bind.to_cols_array())
                .collect();
            let accessor = doc.builder.data_accessor(
                &f32_bytes(&binds),
                json!({ "componentType": FLOAT, "count": bones.len(), "type": "MAT4" }),
            );
            let joints: Vec<usize> = (first..first + bones.len()).collect();
            skins.push(json!({ "joints": joints, "inverseBindMatrices": accessor }));
        }
        for clip in &k.clips {
            match animation(&mut doc.builder, clip, k.skeleton, first) {
                Some(a) => animations.push(a),
                None => doc.info.warnings.push(format!(
                    "animation {}: no key of it moves a bone of the skeleton, left out",
                    clip.name
                )),
            }
        }
        doc.info.animations = animations.len();
    }

    if doc.info.skinned_surfaces > doc.info.skinned_primitives {
        let left = doc.info.skinned_surfaces - doc.info.skinned_primitives;
        let why = if skinning.is_none() {
            "no skeleton (a .bmf names none: export the .mdl that uses it)"
        } else {
            "no bone palette or no geometry"
        };
        doc.info.warnings.push(format!(
            "{left} skinned surface{}: bone weights, bone indices and the palette are not exported: {why}",
            if left == 1 { "" } else { "s" }
        ));
    }
    if !doc.missing_bones.is_empty() {
        let names: Vec<&str> = doc.missing_bones.iter().map(String::as_str).collect();
        doc.info.warnings.push(format!(
            "bones of the palette that the skeleton does not have, their weights left out: {}",
            names.join(", ")
        ));
    }
    if doc.unbound_vertices > 0 {
        doc.info.warnings.push(format!(
            "{} vertices have no weight on a bone of the skeleton and follow the first bone",
            doc.unbound_vertices
        ));
    }
    if doc.info.repaired_normals + doc.info.repaired_tangents > 0 {
        doc.info.warnings.push(format!(
            "{} normals and {} tangents were zero or not of unit length and were repaired (--raw-vectors keeps them as stored)",
            doc.info.repaired_normals, doc.info.repaired_tangents
        ));
    }
    doc.info.materials = doc.materials.len();
    doc.info.textures.sort();

    let mut ss2 = json!({
        "source": ctx.name,
        "lods_in_file": in_file,
        "distances": parts.first().map(|p| p.mesh.distances.map(f64::from)),
        "has_collision_mesh": parts.iter().any(|p| p.mesh.collision.is_some()),
        "winding_flipped": opts.flip_winding,
        "raw_vectors": opts.raw_vectors,
        "notes": [
            "coordinates, winding and UV orientation are written as stored; the engine's conventions are not confirmed (docs/re/bmf.md)",
            "morph maps and the collision mesh are not exported",
        ],
    });
    if !doc.info.warnings.is_empty() {
        ss2["warnings"] = json!(doc.info.warnings);
    }
    let mut root = json!({
        "asset": { "version": "2.0", "generator": GENERATOR },
        "scene": 0,
        "scenes": [{ "name": ctx.name, "nodes": scene, "extras": { "ss2": ss2 } }],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": doc.builder.accessors,
        "bufferViews": doc.builder.views,
    });
    if !skins.is_empty() {
        root["skins"] = json!(skins);
    }
    if !animations.is_empty() {
        root["animations"] = json!(animations);
    }
    if !doc.materials.is_empty() {
        root["materials"] = json!(doc.materials);
    }
    if !doc.textures.is_empty() {
        root["images"] = json!(doc.images);
        root["textures"] = json!(doc.textures);
    }
    let bin_len = {
        doc.builder.pad4();
        doc.builder.bin.len()
    };
    let bytes = match opts.format {
        GltfFormat::Gltf => {
            root["buffers"] = json!([{
                "byteLength": bin_len,
                "uri": format!(
                    "data:application/octet-stream;base64,{}",
                    base64::encode(&doc.builder.bin)
                ),
            }]);
            serde_json::to_vec_pretty(&root)
                .map_err(|e| ExportError::Encode(format!("JSON: {e}")))?
        }
        GltfFormat::Glb => {
            root["buffers"] = json!([{ "byteLength": bin_len }]);
            let text = serde_json::to_string(&root)
                .map_err(|e| ExportError::Encode(format!("JSON: {e}")))?;
            glb(&text, &doc.builder.bin)
        }
    };
    Ok(MeshExport {
        bytes,
        info: doc.info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;
    use ss2_core::math::{Mat4, Vec3};
    use ss2_format_ans::{Key, RotationTrack, TranslationTrack};
    use ss2_format_mtr::{PhysicalMaterial, ShaderConfig};
    use ss2_render_api::skinning::{BoneTransform, SkeletonBone};

    const NONE: &NoResolver = &NoResolver;

    fn ctx() -> MeshContext<'static> {
        MeshContext {
            name: "thing",
            dir: "content/models/props",
            resolver: NONE,
        }
    }

    fn glb_opts() -> MeshOptions {
        MeshOptions::default()
    }

    fn gltf_opts() -> MeshOptions {
        MeshOptions {
            format: GltfFormat::Gltf,
            ..MeshOptions::default()
        }
    }

    /// Split a GLB into its JSON and BIN chunks, checking the container rules.
    fn split_glb(bytes: &[u8]) -> (Value, Vec<u8>) {
        assert_eq!(&bytes[..4], b"glTF");
        let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
        assert_eq!(u32_at(4), 2, "version");
        assert_eq!(u32_at(8), bytes.len(), "total length");
        let json_len = u32_at(12);
        assert_eq!(&bytes[16..20], b"JSON");
        assert_eq!(json_len % 4, 0, "JSON chunk is 4-byte aligned");
        let json: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        let bin_at = 20 + json_len;
        let bin_len = u32_at(bin_at);
        assert_eq!(&bytes[bin_at + 4..bin_at + 8], b"BIN\0");
        assert_eq!(bin_len % 4, 0, "BIN chunk is 4-byte aligned");
        assert_eq!(bin_at + 8 + bin_len, bytes.len());
        (json, bytes[bin_at + 8..].to_vec())
    }

    fn f32_at(bin: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(bin[at..at + 4].try_into().unwrap())
    }

    /// The accessor `n` of `doc` as a flat list of floats, read straight from the buffer.
    fn floats(doc: &Value, bin: &[u8], n: usize) -> Vec<f32> {
        let acc = &doc["accessors"][n];
        let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let comps = match acc["type"].as_str().unwrap() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            t => panic!("{t}"),
        };
        let start = view["byteOffset"].as_u64().unwrap() as usize
            + acc["byteOffset"].as_u64().unwrap_or(0) as usize;
        (0..acc["count"].as_u64().unwrap() as usize * comps)
            .map(|i| f32_at(bin, start + 4 * i))
            .collect()
    }

    fn indices(doc: &Value, bin: &[u8], n: usize) -> Vec<u16> {
        let acc = &doc["accessors"][n];
        assert_eq!(acc["componentType"], 5123);
        let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        (0..acc["count"].as_u64().unwrap() as usize)
            .map(|i| u16::from_le_bytes(bin[start + 2 * i..start + 2 * i + 2].try_into().unwrap()))
            .collect()
    }

    #[test]
    fn a_quad_becomes_a_well_formed_glb() {
        let out = export_mesh(&quad_file(), &ctx(), &glb_opts()).unwrap();
        let (doc, bin) = split_glb(&out.bytes);
        assert_eq!(doc["asset"]["version"], "2.0");
        assert!(
            doc["asset"]["generator"]
                .as_str()
                .unwrap()
                .contains("asset-export")
        );
        assert_eq!(doc["scene"], 0);
        assert_eq!(doc["scenes"][0]["nodes"], json!([0]));
        assert_eq!(doc["nodes"][0]["name"], "thing");
        assert_eq!(doc["nodes"][0]["mesh"], 0);
        let prim = &doc["meshes"][0]["primitives"][0];
        assert_eq!(prim["mode"], 4);
        let attrs = prim["attributes"].as_object().unwrap();
        let mut names: Vec<_> = attrs.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["NORMAL", "POSITION", "TEXCOORD_0"]);
        // Accessor contents are exactly the input streams.
        let pos = attrs["POSITION"].as_u64().unwrap() as usize;
        assert_eq!(
            floats(&doc, &bin, pos),
            [
                -1.0, 0.0, -1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 1.0
            ]
        );
        let acc = &doc["accessors"][pos];
        assert_eq!(
            (
                acc["count"].as_u64(),
                acc["type"].as_str(),
                acc["componentType"].as_u64()
            ),
            (Some(4), Some("VEC3"), Some(5126))
        );
        assert_eq!(acc["min"], json!([-1.0, 0.0, -1.0]));
        assert_eq!(acc["max"], json!([1.0, 0.0, 1.0]));
        let nrm = attrs["NORMAL"].as_u64().unwrap() as usize;
        assert_eq!(floats(&doc, &bin, nrm), [0.0, 1.0, 0.0].repeat(4));
        let uv = attrs["TEXCOORD_0"].as_u64().unwrap() as usize;
        assert_eq!(
            floats(&doc, &bin, uv),
            [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]
        );
        let idx = prim["indices"].as_u64().unwrap() as usize;
        assert_eq!(indices(&doc, &bin, idx), [0, 1, 2, 2, 1, 3]);
        // Every buffer view is aligned and inside the buffer; every accessor inside its view.
        let buffer_len = doc["buffers"][0]["byteLength"].as_u64().unwrap();
        assert_eq!(
            buffer_len as usize,
            bin.len(),
            "buffer length is the padded BIN chunk"
        );
        assert!(doc["buffers"][0].get("uri").is_none());
        for v in doc["bufferViews"].as_array().unwrap() {
            let (o, l) = (
                v["byteOffset"].as_u64().unwrap(),
                v["byteLength"].as_u64().unwrap(),
            );
            assert_eq!(o % 4, 0, "view offset aligned");
            assert!(o + l <= buffer_len);
            assert!(v["target"] == 34962 || v["target"] == 34963);
        }
        assert_eq!(doc["accessors"].as_array().unwrap().len(), 4);
        // The node carries the LOD facts and the bounding box of the file.
        let ss2 = &doc["nodes"][0]["extras"]["ss2"];
        assert_eq!(ss2["lod"], 0);
        assert_eq!(ss2["switch_distance"], 150.0);
        assert_eq!(ss2["bounds"]["min"], json!([-1.0, 0.0, -1.0]));
        assert_eq!(ss2["bounds"]["max"], json!([1.0, 1.0, 1.0]));
        assert_eq!(
            doc["scenes"][0]["extras"]["ss2"]["has_collision_mesh"],
            false
        );
        // The info record.
        let i = out.info;
        assert_eq!(
            (
                i.lods_in_file,
                i.lods_written,
                i.primitives,
                i.vertices,
                i.triangles
            ),
            (1, 1, 1, 4, 2)
        );
        assert_eq!(i.bounds, Some(([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0])));
        assert!(i.warnings.is_empty());
    }

    #[test]
    fn gltf_embeds_the_same_buffer_as_a_data_uri() {
        let glb = export_mesh(&quad_file(), &ctx(), &glb_opts()).unwrap();
        let gltf = export_mesh(&quad_file(), &ctx(), &gltf_opts()).unwrap();
        let (mut glb_doc, glb_bin) = split_glb(&glb.bytes);
        let doc: Value = serde_json::from_slice(&gltf.bytes).unwrap();
        let uri = doc["buffers"][0]["uri"].as_str().unwrap();
        let prefix = "data:application/octet-stream;base64,";
        assert!(uri.starts_with(prefix));
        // Decode with the independent reader's base64 (python is not needed: round trip by hand).
        let decoded = decode_base64(&uri[prefix.len()..]);
        assert_eq!(decoded, glb_bin);
        assert_eq!(doc["buffers"][0]["byteLength"], decoded.len());
        // Apart from the buffer the documents are equal.
        glb_doc["buffers"] = doc["buffers"].clone();
        assert_eq!(glb_doc, doc);
    }

    fn decode_base64(s: &str) -> Vec<u8> {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => 0,
        };
        let mut out = Vec::new();
        for chunk in s.as_bytes().chunks(4) {
            let n = chunk
                .iter()
                .fold(0u32, |a, &c| (a << 6) | u32::from(val(c)));
            let pad = chunk.iter().filter(|&&c| c == b'=').count();
            let bytes = n.to_be_bytes();
            out.extend(&bytes[1..4 - pad]);
        }
        out
    }

    #[test]
    fn the_independent_gltf_reader_reads_back_what_was_written() {
        let src = rich_file();
        for opts in [
            MeshOptions {
                lods: LodSel::All,
                ..glb_opts()
            },
            MeshOptions {
                lods: LodSel::All,
                ..gltf_opts()
            },
        ] {
            let out = export_mesh(&src, &ctx(), &opts).unwrap();
            let parsed = gltf::Gltf::from_slice(&out.bytes).expect("the gltf crate accepts it");
            let blob: Vec<u8> = match opts.format {
                GltfFormat::Glb => parsed.blob.clone().expect("BIN chunk"),
                GltfFormat::Gltf => {
                    let doc: Value = serde_json::from_slice(&out.bytes).unwrap();
                    let uri = doc["buffers"][0]["uri"].as_str().unwrap();
                    decode_base64(uri.split_once(',').unwrap().1)
                }
            };
            let mesh = Mesh::from_bytes(&src).unwrap();
            let doc = parsed.document;
            assert_eq!(doc.meshes().len(), 2);
            for (lod, gm) in mesh.lods.iter().zip(doc.meshes()) {
                assert_eq!(gm.primitives().len(), lod.surfaces.len());
                for (surface, prim) in lod.surfaces.iter().zip(gm.primitives()) {
                    let reader = prim.reader(|_| Some(&blob[..]));
                    let pos: Vec<[f32; 3]> = reader.read_positions().unwrap().collect();
                    assert_eq!(pos, surface.positions);
                    let nrm: Vec<[f32; 3]> = reader.read_normals().unwrap().collect();
                    assert_eq!(nrm, surface.normals);
                    let uv: Vec<[f32; 2]> = reader.read_tex_coords(0).unwrap().into_f32().collect();
                    assert_eq!(uv, surface.uv_sets[0]);
                    let idx: Vec<u32> = reader.read_indices().unwrap().into_u32().collect();
                    let want: Vec<u32> = surface.indices.iter().map(|&i| u32::from(i)).collect();
                    assert_eq!(idx, want);
                    assert_eq!(
                        reader.read_tangents().map(Iterator::collect::<Vec<_>>),
                        surface.tangents.clone()
                    );
                    let bb = prim.bounding_box();
                    let (min, max) = min_max(&surface.positions);
                    assert_eq!((bb.min, bb.max), (min, max));
                }
            }
        }
    }

    #[test]
    fn lods_surfaces_tangents_materials_and_warnings() {
        let src = rich_file();
        // Default: LOD 0 only, three surfaces.
        let out = export_mesh(&src, &ctx(), &glb_opts()).unwrap();
        let (doc, _) = split_glb(&out.bytes);
        assert_eq!(doc["meshes"].as_array().unwrap().len(), 1);
        let prims = doc["meshes"][0]["primitives"].as_array().unwrap();
        assert_eq!(prims.len(), 3);
        assert!(prims[1]["attributes"].get("TANGENT").is_some());
        assert!(prims[0]["attributes"].get("TANGENT").is_none());
        let tangent = prims[1]["attributes"]["TANGENT"].as_u64().unwrap() as usize;
        assert_eq!(doc["accessors"][tangent]["type"], "VEC4");
        // The first surface names the embedded (empty) preset 5: a material with a warning.
        assert_eq!(prims[0]["material"], 0);
        assert!(prims[1].get("material").is_none());
        assert_eq!(doc["materials"][0]["name"], "preset-5");
        assert_eq!(doc["materials"][0]["doubleSided"], true);
        assert!(doc["materials"][0]["extras"]["ss2"]["warning"].is_string());
        let i = &out.info;
        assert_eq!(
            (i.primitives, i.vertices, i.triangles, i.materials),
            (3, 10, 4, 1)
        );
        assert_eq!(i.skinned_surfaces, 1);
        assert!(
            i.warnings.iter().any(|w| w.contains("bone weights")),
            "{:?}",
            i.warnings
        );
        assert!(
            i.warnings
                .iter()
                .any(|w| w.starts_with("material preset-5"))
        );
        assert_eq!(
            doc["scenes"][0]["extras"]["ss2"]["warnings"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // LOD 1 has one surface; all LODs make two nodes with the LOD in the name.
        let lod1 = export_mesh(
            &src,
            &ctx(),
            &MeshOptions {
                lods: LodSel::One(1),
                ..glb_opts()
            },
        )
        .unwrap();
        let (doc1, _) = split_glb(&lod1.bytes);
        assert_eq!(doc1["meshes"][0]["primitives"].as_array().unwrap().len(), 1);
        assert_eq!(doc1["nodes"][0]["extras"]["ss2"]["lod"], 1);
        assert_eq!(doc1["nodes"][0]["extras"]["ss2"]["switch_distance"], 600.0);
        assert_eq!(
            doc1["nodes"][0]["name"], "thing",
            "a single LOD keeps the plain name"
        );
        let all = export_mesh(
            &src,
            &ctx(),
            &MeshOptions {
                lods: LodSel::All,
                ..glb_opts()
            },
        )
        .unwrap();
        let (doc_all, _) = split_glb(&all.bytes);
        assert_eq!(doc_all["scenes"][0]["nodes"], json!([0, 1]));
        assert_eq!(doc_all["nodes"][0]["name"], "thing_lod0");
        assert_eq!(doc_all["nodes"][1]["name"], "thing_lod1");
        assert_eq!(all.info.lods_written, 2);
        // The material is shared between LODs (the same preset).
        assert_eq!(doc_all["materials"].as_array().unwrap().len(), 1);
        // The union of both LOD boxes.
        assert_eq!(all.info.bounds, Some(([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0])));

        let err = export_mesh(
            &src,
            &ctx(),
            &MeshOptions {
                lods: LodSel::One(2),
                ..glb_opts()
            },
        )
        .unwrap_err();
        assert!(matches!(err, ExportError::Option(_)));
        assert!(err.to_string().contains("LOD 2") && err.to_string().contains("2 LODs"));
    }

    #[test]
    fn flipping_the_winding_swaps_two_indices_of_every_triangle() {
        let plain = export_mesh(&quad_file(), &ctx(), &glb_opts()).unwrap();
        let flipped = export_mesh(
            &quad_file(),
            &ctx(),
            &MeshOptions {
                flip_winding: true,
                ..glb_opts()
            },
        )
        .unwrap();
        let get = |bytes: &[u8]| {
            let (doc, bin) = split_glb(bytes);
            let n = doc["meshes"][0]["primitives"][0]["indices"]
                .as_u64()
                .unwrap() as usize;
            (indices(&doc, &bin, n), doc)
        };
        let (a, _) = get(&plain.bytes);
        let (b, doc) = get(&flipped.bytes);
        assert_eq!(a, [0, 1, 2, 2, 1, 3]);
        assert_eq!(b, [0, 2, 1, 2, 3, 1]);
        assert_eq!(doc["scenes"][0]["extras"]["ss2"]["winding_flipped"], true);
    }

    #[test]
    fn non_finite_values_are_refused_not_written() {
        let (spec, idx, mut vtx) = quad();
        vtx[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        let file = mesh_file(&[lod(vec![spec.clone()])], &idx, &vtx);
        let err = export_mesh(&file, &ctx(), &glb_opts()).unwrap_err();
        assert!(matches!(err, ExportError::Encode(_)), "{err}");
        assert!(err.to_string().contains("position"));
        // Infinite normal.
        let (spec, idx, mut vtx) = quad();
        vtx[48..52].copy_from_slice(&f32::INFINITY.to_le_bytes());
        let file = mesh_file(&[lod(vec![spec])], &idx, &vtx);
        let err = export_mesh(&file, &ctx(), &glb_opts()).unwrap_err();
        assert!(err.to_string().contains("normal"));
        // UV.
        let (spec, idx, mut vtx) = quad();
        vtx[96..100].copy_from_slice(&f32::NEG_INFINITY.to_le_bytes());
        let file = mesh_file(&[lod(vec![spec])], &idx, &vtx);
        let err = export_mesh(&file, &ctx(), &glb_opts()).unwrap_err();
        assert!(err.to_string().contains("UV"));
    }

    #[test]
    fn a_mesh_without_triangles_is_an_error_and_junk_is_a_format_error() {
        let (mut spec, idx, vtx) = quad();
        spec.triangles = 0;
        let file = mesh_file(&[lod(vec![spec])], &idx, &vtx);
        // Whether the reader or the exporter refuses it, it is an error and not a panic.
        assert!(export_mesh(&file, &ctx(), &glb_opts()).is_err());
        assert!(matches!(
            export_mesh(b"junk", &ctx(), &glb_opts()),
            Err(ExportError::Format(_))
        ));
    }

    #[test]
    fn output_is_deterministic() {
        let a = export_mesh(&rich_file(), &ctx(), &gltf_opts())
            .unwrap()
            .bytes;
        let b = export_mesh(&rich_file(), &ctx(), &gltf_opts())
            .unwrap()
            .bytes;
        assert_eq!(a, b);
    }

    #[test]
    fn every_truncation_and_single_byte_corruption_is_survived() {
        let good = rich_file();
        let opts = MeshOptions {
            lods: LodSel::All,
            ..glb_opts()
        };
        for len in (0..good.len()).step_by(5) {
            let _ = export_mesh(&good[..len], &ctx(), &opts);
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xFF;
            let _ = export_mesh(&bad, &ctx(), &opts);
        }
    }

    // ----- paths, URIs and materials ---------------------------------------------------------

    #[test]
    fn texture_paths_become_lower_case_png_keys() {
        assert_eq!(
            texture_png_key("Content/SeriousSam2/Models/Tank/Textures/Body.tex"),
            "content/seriousSam2/models/tank/textures/body.png".to_lowercase()
        );
        assert_eq!(texture_png_key("A\\B\\C.TEX"), "a/b/c.png");
        assert_eq!(texture_png_key("/x/y"), "x/y.png");
        assert_eq!(texture_png_key("t.tga"), "t.tga.png");
    }

    #[test]
    fn relative_uris_walk_up_and_down() {
        assert_eq!(relative_uri("a/b", "a/b/t.png"), "t.png");
        assert_eq!(relative_uri("a/b", "a/c/t.png"), "../c/t.png");
        assert_eq!(relative_uri("a/b/c", "x/t.png"), "../../../x/t.png");
        assert_eq!(relative_uri("", "x/y/t.png"), "x/y/t.png");
        assert_eq!(relative_uri("a", "a/t.png"), "t.png");
        // A folder that is a prefix of the file name is not common.
        assert_eq!(relative_uri("a/t", "a/t.png"), "../t.png");
        assert_eq!(relative_uri("", "t.png"), "t.png");
        assert_eq!(relative_uri("a/b", "a/b c/t#1.png"), "../b%20c/t%231.png");
        // A folder named like the file does not swallow the file name.
        assert_eq!(relative_uri("a/t.png", "a/t.png"), "../t.png");
    }

    fn config(shader: ShaderClass, mask: u32, params: Vec<(u32, Param)>) -> ShaderConfig {
        ShaderConfig {
            shader,
            platform_mask: mask,
            args_class: "CShadeShaderArgs".to_string(),
            common: Vec::new(),
            params,
            modifiers: Vec::new(),
        }
    }

    fn tex_param(path: &str) -> Param {
        Param::Texture(TextureRef::External(path.to_string()))
    }

    fn material(configs: Vec<ShaderConfig>) -> Material {
        Material {
            id: 7,
            configs,
            physical: PhysicalMaterial::None,
        }
    }

    #[test]
    fn the_base_colour_member_depends_on_the_shader() {
        assert_eq!(base_color_member(ShaderClass::Shade), Some(10));
        assert_eq!(base_color_member(ShaderClass::Reflection), Some(10));
        assert_eq!(base_color_member(ShaderClass::PolyBump), Some(10));
        assert_eq!(base_color_member(ShaderClass::Specular), Some(21));
        for other in [
            ShaderClass::Refraction,
            ShaderClass::BlendLayers,
            ShaderClass::Terrain,
            ShaderClass::Water,
            ShaderClass::Other(5),
        ] {
            assert_eq!(base_color_member(other), None);
        }
    }

    #[test]
    fn a_material_is_described_from_the_pc_config() {
        let xbox = config(
            ShaderClass::Shade,
            0x2,
            vec![(10, tex_param("Xbox/Only.tex"))],
        );
        let pc = config(
            ShaderClass::Shade,
            0x1,
            vec![
                (10, tex_param("Content\\Models\\Body.TEX")),
                (11, Param::UvMap(4)),
                (20, tex_param("content/models/normal.tex")),
                (30, Param::Texture(TextureRef::None)),
                (31, Param::Float(1.0)),
            ],
        );
        let info = describe_material(&material(vec![xbox, pc]), "m".into(), "origin".into());
        assert_eq!(info.shader.as_deref(), Some("Shade"));
        assert_eq!(
            info.base_color,
            Some(("content/models/body.tex".to_string(), Some(4)))
        );
        assert_eq!(
            info.textures,
            [
                (10, "content/models/body.tex".to_string()),
                (20, "content/models/normal.tex".to_string())
            ]
        );
        assert!(info.warning.is_none());
        // No PC config: the first one is used.
        let only = config(ShaderClass::Specular, 0x2, vec![(21, tex_param("a/b.tex"))]);
        let info = describe_material(&material(vec![only]), "m".into(), "o".into());
        assert_eq!(info.base_color, Some(("a/b.tex".to_string(), None)));
        // A shader without a known base map has textures but no base colour.
        let water = config(ShaderClass::Water, 0x1, vec![(2, tex_param("w.tex"))]);
        let info = describe_material(&material(vec![water]), "m".into(), "o".into());
        assert!(info.base_color.is_none());
        assert_eq!(info.textures.len(), 1);
        // No config at all.
        let info = describe_material(&material(vec![]), "m".into(), "o".into());
        assert!(info.warning.is_some() && info.shader.is_none());
    }

    fn doc_for(dir: &str) -> Doc<'_> {
        Doc {
            builder: Builder::default(),
            materials: Vec::new(),
            material_index: BTreeMap::new(),
            images: Vec::new(),
            textures: Vec::new(),
            texture_index: BTreeMap::new(),
            dir,
            missing_bones: BTreeSet::new(),
            unbound_vertices: 0,
            info: MeshInfo::default(),
        }
    }

    #[test]
    fn material_json_references_the_texture_by_relative_uri_and_picks_the_uv_set() {
        let info = MaterialInfo {
            name: "body".into(),
            origin: "x.mtr".into(),
            shader: Some("Shade".into()),
            textures: vec![
                (10, "content/models/tank/textures/body.tex".into()),
                (20, "content/models/tank/textures/body_n.tex".into()),
            ],
            base_color: Some(("content/models/tank/textures/body.tex".into(), Some(7))),
            warning: None,
        };
        let mut doc = doc_for("content/models/tank");
        // The surface has UV streams with map ids [3, 7]: map 7 is TEXCOORD_1.
        let m = doc.material(&info, &[3, 7], 2);
        assert_eq!(m, 0);
        let mat = &doc.materials[0];
        assert_eq!(
            mat["pbrMetallicRoughness"]["baseColorTexture"],
            json!({"index": 0, "texCoord": 1})
        );
        assert_eq!(doc.images[0]["uri"], "textures/body.png");
        assert_eq!(doc.textures[0]["source"], 0);
        assert_eq!(mat["extras"]["ss2"]["shader"], "Shade");
        assert_eq!(
            mat["extras"]["ss2"]["textures"].as_array().unwrap().len(),
            2
        );
        assert_eq!(doc.info.textures.len(), 2);
        // The same material on a surface with the same layout is reused; another layout is not.
        assert_eq!(doc.material(&info, &[3, 7], 2), 0);
        assert_eq!(doc.material(&info, &[7], 1), 1, "map 7 is TEXCOORD_0 here");
        assert_eq!(doc.textures.len(), 1, "the image is shared");
        assert_eq!(
            doc.materials[1]["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"],
            0
        );
        // An unknown map id falls back to the first stream; no UV stream at all: no texture.
        assert_eq!(doc.material(&info, &[5], 1), 1);
        let none = doc.material(&info, &[], 0);
        assert!(
            doc.materials[none]["pbrMetallicRoughness"]
                .get("baseColorTexture")
                .is_none()
        );
    }

    struct MapResolver(Vec<(String, Vec<u8>)>);

    impl Resolver for MapResolver {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, b)| b.clone())
        }
    }

    #[test]
    fn an_unreadable_external_material_is_a_warning_not_an_error() {
        let d = decoded_for_tests();
        let r = MapResolver(vec![("a/m.mtr".to_string(), b"junk".to_vec())]);
        let reference = MaterialRef::External("A\\M.mtr".to_string());
        let info = resolve_material(&reference, &d.0, &d.1, &r).unwrap();
        assert_eq!(info.name, "M");
        assert!(info.warning.unwrap().contains("cannot be read"));
        let info =
            resolve_material(&MaterialRef::External("zz/none.mtr".into()), &d.0, &d.1, &r).unwrap();
        assert!(info.warning.unwrap().contains("not read"));
        assert!(resolve_material(&MaterialRef::None, &d.0, &d.1, &r).is_none());
        let info = resolve_material(&MaterialRef::Embedded(9999), &d.0, &d.1, &r).unwrap();
        assert!(info.warning.unwrap().contains("cannot be read"));
        assert_eq!(info.name, "preset-9999");
    }

    fn decoded_for_tests() -> (Container<'static>, ss2_meta::Decoded) {
        let bytes: &'static [u8] = Box::leak(quad_file().into_boxed_slice());
        let container = Container::parse(bytes).unwrap();
        let decoded = container.decode_objects().unwrap();
        (container, decoded)
    }

    #[test]
    fn glb_chunks_are_padded() {
        // JSON of 5 bytes -> padded with spaces; BIN of 3 bytes -> padded with zeros.
        let out = glb("{\"a\"}", &[1, 2, 3]);
        assert_eq!(out.len(), 12 + 8 + 8 + 8 + 4);
        assert_eq!(&out[20..28], b"{\"a\"}   ");
        assert_eq!(&out[28..32], &4u32.to_le_bytes());
        assert_eq!(&out[36..40], &[1, 2, 3, 0]);
        assert_eq!(
            u32::from_le_bytes(out[8..12].try_into().unwrap()) as usize,
            out.len()
        );
    }

    // ---- skins and animations ------------------------------------------------------------------

    /// Two bones: a root turned a quarter about Z and moved, and a child one unit along its X.
    fn two_bones() -> SkeletonData {
        let root = BoneTransform::new(Quat::from_rotation_z(0.5), Vec3::new(0.0, 1.0, 0.0));
        let child = BoneTransform::new(Quat::from_rotation_x(0.3), Vec3::new(2.0, 0.0, 0.0));
        let bone = |id, parent, rest, model: Mat4| SkeletonBone {
            id,
            parent,
            rest,
            inverse_bind: model.inverse(),
        };
        SkeletonData::new(vec![
            bone(1, None, root, root.to_mat4()),
            bone(2, Some(1), child, root.to_mat4() * child.to_mat4()),
        ])
        .unwrap()
        .with_bone_names(["Root", "Tip"])
        .unwrap()
    }

    fn bend(length: f32) -> Animation {
        let turn = Quat::from_rotation_y(1.2).to_array();
        Animation {
            name: "bend".into(),
            first_frame: 2,
            last_frame: 4,
            seconds_per_frame: 0.5,
            fps: 2.0,
            translations: vec![TranslationTrack {
                target: "Tip".into(),
                target_id: 1,
                inverse_bone_length: length,
                keys: vec![
                    Key {
                        frame: 2,
                        value: [1.0, 0.0, 0.0],
                    },
                    Key {
                        frame: 4,
                        value: [1.0, 0.5, 0.0],
                    },
                ],
            }],
            rotations: vec![RotationTrack {
                target: "Root".into(),
                target_id: 2,
                keys: vec![
                    Key {
                        frame: 2,
                        value: [0.0, 0.0, 0.0, 1.0],
                    },
                    Key {
                        frame: 4,
                        value: turn,
                    },
                ],
            }],
            scalars: Vec::new(),
            events: Vec::new(),
        }
    }

    fn skinned_document(
        weights: [u8; 4],
        palette_names: [&'static str; 2],
        clip: &Animation,
    ) -> (Value, Vec<u8>, MeshInfo) {
        let (bytes, info) = skinned_with(&two_bones(), weights, palette_names, clip);
        let (doc, bin) = split_glb(&bytes);
        (doc, bin, info)
    }

    fn skinned_with(
        skeleton: &SkeletonData,

        weights: [u8; 4],
        palette_names: [&'static str; 2],
        clip: &Animation,
    ) -> (Vec<u8>, MeshInfo) {
        let mut mesh = Mesh::from_bytes(&quad_file()).unwrap();
        let surface = &mut mesh.lods[0].surfaces[0];
        surface.bone_palette = vec![0, 1];
        surface.bone_weights = Some(vec![weights; 4]);
        surface.bone_indices = Some(vec![[0, 1, 0, 0]; 4]);
        let part = Part {
            mesh: &mesh,
            material: Box::new(|_, _| None),
            bone_name: Box::new(move |i| {
                palette_names
                    .get(usize::try_from(i).ok()?)
                    .map(|n| (*n).to_string())
            }),
        };
        let skinning = Skinning {
            skeleton,
            clips: vec![clip],
        };
        let out = write(&[part], Some(&skinning), Vec::new(), &ctx(), &glb_opts()).unwrap();
        (out.bytes, out.info)
    }

    /// The model-space matrix of every node, with `local` replacing a node's transform.
    fn globals(doc: &Value, local: &BTreeMap<usize, (Option<Quat>, Option<Vec3>)>) -> Vec<Mat4> {
        let nodes = doc["nodes"].as_array().unwrap();
        let list = |v: &Value| -> Vec<f32> {
            v.as_array()
                .into_iter()
                .flatten()
                .map(|x| x.as_f64().unwrap() as f32)
                .collect()
        };
        let mut out = vec![Mat4::IDENTITY; nodes.len()];
        let mut stack: Vec<(usize, Mat4)> = doc["scenes"][0]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| (n.as_u64().unwrap() as usize, Mat4::IDENTITY))
            .collect();
        while let Some((n, parent)) = stack.pop() {
            let q = list(&nodes[n]["rotation"]);
            let t = list(&nodes[n]["translation"]);
            let (new_q, new_t) = local.get(&n).copied().unwrap_or_default();
            let q = new_q.unwrap_or_else(|| {
                if q.is_empty() {
                    Quat::IDENTITY
                } else {
                    Quat::from_slice(&q)
                }
            });
            let t = new_t.unwrap_or_else(|| {
                if t.is_empty() {
                    Vec3::ZERO
                } else {
                    Vec3::from_slice(&t)
                }
            });
            out[n] = parent * Mat4::from_rotation_translation(q, t);
            for child in nodes[n]["children"].as_array().into_iter().flatten() {
                stack.push((child.as_u64().unwrap() as usize, out[n]));
            }
        }
        out
    }

    /// glTF skinning of the first primitive, from the file alone.
    fn skin(doc: &Value, bin: &[u8], at: &[Mat4]) -> Vec<Vec3> {
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        let acc = |n: &Value| n.as_u64().unwrap() as usize;
        let positions = floats(doc, bin, acc(&attrs["POSITION"]));
        let weights = floats(doc, bin, acc(&attrs["WEIGHTS_0"]));
        let joints = u16s(doc, bin, acc(&attrs["JOINTS_0"]));
        let skin = &doc["skins"][0];
        let ibm_acc = &doc["accessors"][acc(&skin["inverseBindMatrices"])];
        assert_eq!(ibm_acc["type"], "MAT4");
        let view = &doc["bufferViews"][acc(&ibm_acc["bufferView"])];
        let start = acc(&view["byteOffset"]);
        let matrices: Vec<Mat4> = skin["joints"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let m: [f32; 16] = std::array::from_fn(|k| f32_at(bin, start + 64 * i + 4 * k));
                at[acc(node)] * Mat4::from_cols_array(&m)
            })
            .collect();
        positions
            .chunks(3)
            .enumerate()
            .map(|(v, p)| {
                (0..4)
                    .map(|k| {
                        matrices[usize::from(joints[4 * v + k])]
                            .transform_point3(Vec3::from_slice(p))
                            * weights[4 * v + k]
                    })
                    .sum()
            })
            .collect()
    }

    fn u16s(doc: &Value, bin: &[u8], n: usize) -> Vec<u16> {
        let acc = &doc["accessors"][n];
        assert_eq!(
            (&acc["componentType"], &acc["type"]),
            (&json!(5123), &json!("VEC4"))
        );
        let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        (0..acc["count"].as_u64().unwrap() as usize * 4)
            .map(|i| u16::from_le_bytes(bin[start + 2 * i..start + 2 * i + 2].try_into().unwrap()))
            .collect()
    }

    fn close(a: &[Vec3], b: &[Vec3]) {
        assert!(
            a.iter().zip(b).all(|(a, b)| a.distance(*b) < 1e-4),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn the_skin_poses_vertices_as_the_engine_does_at_rest_and_in_a_keyed_frame() {
        // A track made for a bone twice as short: its translations are scaled by two.
        let clip = bend(1.0);
        let (doc, bin, info) = skinned_document([51, 204, 0, 0], ["Root", "Tip"], &clip);
        assert_eq!(
            (info.joints, info.animations, info.skinned_primitives),
            (2, 1, 1)
        );
        assert!(info.warnings.is_empty(), "{:?}", info.warnings);
        assert_eq!(doc["nodes"][0]["skin"], 0);
        assert_eq!(doc["skins"][0]["joints"], json!([1, 2]));
        assert_eq!(
            doc["scenes"][0]["nodes"],
            json!([0, 1]),
            "the child is not a root"
        );

        let quad: Vec<Vec3> = Mesh::from_bytes(&quad_file()).unwrap().lods[0].surfaces[0]
            .positions
            .iter()
            .map(|p| Vec3::from_array(*p))
            .collect();
        // At rest the pose is the bind pose.
        close(&skin(&doc, &bin, &globals(&doc, &BTreeMap::new())), &quad);

        // The last keys, read from the file, against the engine's own posing.
        let anim = &doc["animations"][0];
        assert_eq!(anim["name"], "bend");
        let mut local: BTreeMap<usize, (Option<Quat>, Option<Vec3>)> = BTreeMap::new();
        for channel in anim["channels"].as_array().unwrap() {
            let sampler = &anim["samplers"][channel["sampler"].as_u64().unwrap() as usize];
            let input = sampler["input"].as_u64().unwrap() as usize;
            assert_eq!(floats(&doc, &bin, input), [0.0, 1.0]);
            assert_eq!(doc["accessors"][input]["max"], json!([1.0]));
            let out = floats(&doc, &bin, sampler["output"].as_u64().unwrap() as usize);
            let node = channel["target"]["node"].as_u64().unwrap() as usize;
            let entry = local.entry(node).or_default();
            match channel["target"]["path"].as_str().unwrap() {
                "rotation" => entry.0 = Some(Quat::from_slice(&out[out.len() - 4..])),
                "translation" => entry.1 = Some(Vec3::from_slice(&out[out.len() - 3..])),
                other => panic!("{other}"),
            }
        }
        let skeleton = two_bones();
        let turn = clip.rotations[0].keys[1].value;
        let pose = skeleton.pose_from_named_tracks([("Tip", [2.0, 1.0, 0.0])], [("Root", turn)]);
        let engine: Vec<Mat4> = skeleton.model_transforms(&pose).unwrap();
        let expected: Vec<Vec3> = quad
            .iter()
            .map(|p| {
                let a = (engine[0] * skeleton.bones()[0].inverse_bind).transform_point3(*p);
                let b = (engine[1] * skeleton.bones()[1].inverse_bind).transform_point3(*p);
                a * 0.2 + b * 0.8
            })
            .collect();
        close(&skin(&doc, &bin, &globals(&doc, &local)), &expected);
    }

    #[test]
    fn a_bone_the_skeleton_lacks_is_warned_and_its_weight_left_out() {
        let (doc, bin, info) = skinned_document([51, 204, 0, 0], ["Root", "Nose"], &bend(0.0));
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        let w = floats(&doc, &bin, attrs["WEIGHTS_0"].as_u64().unwrap() as usize);
        assert_eq!(&w[..4], [1.0, 0.0, 0.0, 0.0]);
        assert!(
            info.warnings.iter().any(|w| w.contains("Nose")),
            "{:?}",
            info.warnings
        );
        let (_, _, info) = skinned_document([0, 0, 0, 0], ["Root", "Tip"], &bend(0.0));
        assert!(
            info.warnings.iter().any(|w| w.starts_with("4 vertices")),
            "{:?}",
            info.warnings
        );
    }

    #[test]
    fn several_root_bones_hang_on_one_node_and_keep_their_bind_pose() {
        let at = |x| BoneTransform::new(Quat::from_rotation_z(0.4), Vec3::new(x, 0.0, 0.0));
        let bone = |id, rest: BoneTransform| SkeletonBone {
            id,
            parent: None,
            rest,
            inverse_bind: rest.to_mat4().inverse(),
        };
        let skeleton = SkeletonData::new(vec![bone(1, at(1.0)), bone(2, at(-2.0))])
            .unwrap()
            .with_bone_names(["Root", "Tip"])
            .unwrap();
        let (bytes, _) = skinned_with(&skeleton, [128, 127, 0, 0], ["Root", "Tip"], &bend(0.0));
        let (doc, bin) = split_glb(&bytes);
        assert_eq!(doc["scenes"][0]["nodes"], json!([0, 3]));
        assert_eq!(doc["nodes"][3]["children"], json!([1, 2]));
        assert_eq!(doc["skins"][0]["joints"], json!([1, 2]));
        let quad = Mesh::from_bytes(&quad_file()).unwrap().lods[0].surfaces[0]
            .positions
            .iter()
            .map(|p| Vec3::from_array(*p))
            .collect::<Vec<_>>();
        close(&skin(&doc, &bin, &globals(&doc, &BTreeMap::new())), &quad);
    }

    #[test]
    fn an_independent_reader_validates_and_reads_the_skin_and_the_animation() {
        let (bytes, _) = skinned_with(&two_bones(), [51, 204, 0, 0], ["Root", "Tip"], &bend(1.0));
        // `from_slice` validates the document.
        let gltf = gltf::Gltf::from_slice(&bytes).unwrap();
        let data = |_: gltf::Buffer<'_>| gltf.blob.as_deref();
        let primitive = gltf.meshes().next().unwrap().primitives().next().unwrap();
        let reader = primitive.reader(data);
        let joints: Vec<[u16; 4]> = reader.read_joints(0).unwrap().into_u16().collect();
        let weights: Vec<[f32; 4]> = reader.read_weights(0).unwrap().into_f32().collect();
        assert_eq!(joints, vec![[0, 1, 0, 0]; 4]);
        assert_eq!(weights, vec![[0.2, 0.8, 0.0, 0.0]; 4]);
        let skin = gltf.skins().next().unwrap();
        let binds: Vec<Mat4> = skin
            .reader(data)
            .read_inverse_bind_matrices()
            .unwrap()
            .map(|m| Mat4::from_cols_array_2d(&m))
            .collect();
        let expected: Vec<Mat4> = two_bones().bones().iter().map(|b| b.inverse_bind).collect();
        assert_eq!(binds, expected);
        let animation = gltf.animations().next().unwrap();
        let channel = animation.channels().next().unwrap();
        assert_eq!(channel.target().node().index(), 2, "the bone Tip");
        let keys = channel.reader(data);
        assert_eq!(keys.read_inputs().unwrap().collect::<Vec<_>>(), [0.0, 1.0]);
        let gltf::animation::util::ReadOutputs::Translations(moves) = keys.read_outputs().unwrap()
        else {
            panic!("a translation channel");
        };
        assert_eq!(
            moves.collect::<Vec<_>>(),
            [[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]]
        );
    }
}

#[cfg(test)]
mod repair_tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn normals_are_kept_normalised_or_replaced() {
        assert_eq!(repair_normal([0.0, 0.0, 1.0]), ([0.0, 0.0, 1.0], false));
        // Within the tolerance: kept as stored.
        let almost = [0.0, 1.00005, 0.0];
        assert_eq!(repair_normal(almost), (almost, false));
        // Wrong length: normalised.
        assert_eq!(repair_normal([0.0, 2.0, 0.0]), ([0.0, 1.0, 0.0], true));
        let (n, changed) = repair_normal([3.0, 0.0, 4.0]);
        assert!(changed && (n[0] - 0.6).abs() < 1e-6 && (n[2] - 0.8).abs() < 1e-6);
        // Just outside the tolerance.
        assert!(repair_normal([0.0, 1.0002, 0.0]).1);
        // Zero: +Y.
        assert_eq!(repair_normal([0.0, 0.0, 0.0]), ([0.0, 1.0, 0.0], true));
        assert_eq!(repair_normal([1e-8, 0.0, 0.0]), ([0.0, 1.0, 0.0], true));
    }

    #[test]
    fn tangents_get_a_unit_xyz_and_a_sign() {
        assert_eq!(
            repair_tangent([1.0, 0.0, 0.0, 1.0]),
            ([1.0, 0.0, 0.0, 1.0], false)
        );
        assert_eq!(
            repair_tangent([0.0, 0.0, 1.0, -1.0]),
            ([0.0, 0.0, 1.0, -1.0], false)
        );
        assert_eq!(
            repair_tangent([0.0, 0.0, 0.0, 1.0]),
            ([1.0, 0.0, 0.0, 1.0], true)
        );
        assert_eq!(
            repair_tangent([0.0, 0.0, 2.0, 0.5]),
            ([0.0, 0.0, 1.0, 1.0], true)
        );
        assert_eq!(
            repair_tangent([0.0, 0.0, 1.0, -3.0]),
            ([0.0, 0.0, 1.0, -1.0], true)
        );
        // A real +Y tangent is not mistaken for the zero fallback.
        assert_eq!(
            repair_tangent([0.0, 1.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0, 1.0], false)
        );
    }

    /// A mesh whose first normal and first tangent are zero.
    fn damaged_vectors_file() -> Vec<u8> {
        let (spec, idx, mut vtx) = quad();
        let mut spec = spec;
        // Zero the first normal (bytes 48..60).
        vtx[48..60].fill(0);
        // Append tangents: first one zero, the rest fine.
        let at = vtx.len() as u32;
        vtx.extend(f32s(&[0.0, 0.0, 0.0, 1.0]));
        vtx.extend(f32s(&[1.0, 0.0, 0.0, 1.0].repeat(3)));
        spec.tangent_offset = Some(at);
        mesh_file(&[lod(vec![spec])], &idx, &vtx)
    }

    fn glb_chunks(bytes: &[u8]) -> (Value, Vec<u8>) {
        let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        (doc, bytes[28 + json_len..].to_vec())
    }

    fn accessor_floats(doc: &Value, bin: &[u8], n: usize) -> Vec<f32> {
        let acc = &doc["accessors"][n];
        let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let comps = if acc["type"] == "VEC4" { 4 } else { 3 };
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        (0..acc["count"].as_u64().unwrap() as usize * comps)
            .map(|i| f32::from_le_bytes(bin[start + 4 * i..start + 4 * i + 4].try_into().unwrap()))
            .collect()
    }

    #[test]
    fn zero_vectors_are_repaired_by_default_and_kept_with_raw_vectors() {
        let file = damaged_vectors_file();
        let ctx = MeshContext {
            name: "t",
            dir: "",
            resolver: &NoResolver,
        };
        let out = export_mesh(&file, &ctx, &MeshOptions::default()).unwrap();
        assert_eq!(
            (out.info.repaired_normals, out.info.repaired_tangents),
            (1, 1)
        );
        assert!(
            out.info
                .warnings
                .iter()
                .any(|w| w.contains("1 normals and 1 tangents"))
        );
        let (doc, bin) = glb_chunks(&out.bytes);
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        let normals = accessor_floats(&doc, &bin, attrs["NORMAL"].as_u64().unwrap() as usize);
        assert_eq!(&normals[..6], &[0.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
        let tangents = accessor_floats(&doc, &bin, attrs["TANGENT"].as_u64().unwrap() as usize);
        assert_eq!(&tangents[..8], &[1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]);

        let raw = MeshOptions {
            raw_vectors: true,
            ..MeshOptions::default()
        };
        let out = export_mesh(&file, &ctx, &raw).unwrap();
        assert_eq!(
            (out.info.repaired_normals, out.info.repaired_tangents),
            (0, 0)
        );
        let (doc, bin) = glb_chunks(&out.bytes);
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        let normals = accessor_floats(&doc, &bin, attrs["NORMAL"].as_u64().unwrap() as usize);
        assert_eq!(&normals[..3], &[0.0, 0.0, 0.0]);
        assert_eq!(doc["scenes"][0]["extras"]["ss2"]["raw_vectors"], true);
    }

    #[test]
    fn intact_meshes_report_no_repairs() {
        let ctx = MeshContext {
            name: "t",
            dir: "",
            resolver: &NoResolver,
        };
        let out = export_mesh(&rich_file(), &ctx, &MeshOptions::default()).unwrap();
        assert_eq!(
            (out.info.repaired_normals, out.info.repaired_tangents),
            (0, 0)
        );
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;
    use crate::fixtures::*;

    const NONE: &NoResolver = &NoResolver;

    fn ctx() -> MeshContext<'static> {
        MeshContext {
            name: "thing",
            dir: "content/models/props",
            resolver: NONE,
        }
    }

    fn glb_opts() -> MeshOptions {
        MeshOptions::default()
    }

    fn split_glb(bytes: &[u8]) -> (Value, Vec<u8>) {
        let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        (doc, bytes[28 + json_len..].to_vec())
    }

    #[test]
    fn every_buffer_view_of_a_rich_mesh_is_four_byte_aligned() {
        // Odd index counts (3 indices = 6 bytes) would misalign the next view without padding.
        let out = export_mesh(&rich_file(), &ctx(), &glb_opts()).unwrap();
        let (doc, bin) = split_glb(&out.bytes);
        let views = doc["bufferViews"].as_array().unwrap();
        assert!(views.len() > 8);
        let mut end = 0;
        for v in views {
            let (o, l) = (
                v["byteOffset"].as_u64().unwrap() as usize,
                v["byteLength"].as_u64().unwrap() as usize,
            );
            assert_eq!(o % 4, 0, "view at {o}");
            assert!(o >= end, "views do not overlap");
            end = o + l;
        }
        assert!(end <= bin.len() && bin.len() - end < 4);
        assert!(
            views
                .iter()
                .any(|v| v["byteLength"].as_u64().unwrap() % 4 == 2)
        );
    }

    #[test]
    fn the_union_of_lod_boxes_takes_the_extremes_of_each_side() {
        let (spec, idx, vtx) = quad();
        let mut near = lod(vec![spec.clone()]);
        near.bounds = ([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0]);
        let mut far = lod(vec![spec]);
        far.bounds = ([-3.0, 0.5, 0.0], [0.5, 2.0, 1.0]);
        let file = mesh_file(&[near, far], &idx, &vtx);
        let opts = MeshOptions {
            lods: LodSel::All,
            ..glb_opts()
        };
        let out = export_mesh(&file, &ctx(), &opts).unwrap();
        assert_eq!(out.info.bounds, Some(([-3.0, 0.0, -1.0], [1.0, 2.0, 1.0])));
    }
}
