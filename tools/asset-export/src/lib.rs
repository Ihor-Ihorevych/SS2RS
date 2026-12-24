//! `asset-export`: textures to PNG and models to glTF 2.0, for modders and spec reviewers
//! (roadmap T11-014; documented in `docs/ASSET_EXPORT.md`).
//!
//! * [`tex`]: a `.tex` file to a PNG (mip level, cube face, channel handling); the DXT1/3/5 block
//!   decoders are in [`image`].
//! * [`png2tex`]: a PNG to a `.tex` file, for mods.
//! * [`sheet`]: many textures as thumbnails in one PNG, with a JSON list of the cells.
//! * [`mesh`]: a `.bmf` mesh to a `.gltf` or `.glb` file: positions, normals, tangents, UV sets,
//!   indices, materials with external texture references and the bounding box.
//! * [`model`]: a `.mdl` model to glTF: its meshes and materials, and its skeleton and
//!   animations as a skin and glTF animations.
//! * [`levels`]: the entity classes every level places (a table or JSON).
//! * [`batch`]: a whole folder of an install (or on disk) with a deterministic manifest.
//!
//! Nothing here panics on damaged input: every problem is an [`ExportError`].
//!
//! ```
//! use asset_export::tex::{TexOptions, export_texture};
//! # fn demo(tex_file: &[u8]) -> Result<(), asset_export::ExportError> {
//! let out = export_texture(tex_file, &TexOptions::default())?;
//! assert!(out.png.starts_with(b"\x89PNG"));
//! # Ok(()) }
//! ```

pub mod base64;
pub mod batch;
pub mod coverage;
pub mod error;
pub mod glob;
pub mod image;
pub mod levels;
pub mod mesh;
pub mod model;
pub mod numbers;
pub mod png2tex;
pub mod sheet;
pub mod source;
pub mod tex;

// The `.tex` writer and the block encoders of `png2tex`; the mesh fixtures serve the tests only.
#[cfg_attr(not(test), allow(dead_code))]
mod fixtures;

pub use error::{ExportError, Result};
