//! `.mdl` to glTF 2.0 (roadmap T11-014b): the model's meshes with the materials the game gives
//! their surfaces (`docs/re/mdl.md`, "Mesh modifiers"), its skeleton as joints and a skin, and
//! its animation sets as glTF animations. External `.bmf`, `.skl` and `.ans` files are read
//! through the context's resolver; what cannot be read is a warning, never a silent hole.
//! Attachment children are not exported.

use ss2_format_ans::AnimSet;
use ss2_format_bmf::{Lod, Mesh};
use ss2_format_mdl::{AnimSetSource, MeshSource, Model, SkeletonSource, SurfaceMaterial};
use ss2_format_skl::Skeleton;
use ss2_game::model_attach::skeleton_data;
use ss2_meta::{Container, Decoded};
use ss2_render_api::skinning::SkeletonData;

use crate::error::{ExportError, Result};
use crate::mesh::{
    MaterialInfo, MeshContext, MeshExport, MeshOptions, Part, Skinning, resolve_material, write,
};

/// An external mesh: its path and bytes.
struct External {
    instance: usize,
    path: String,
    bytes: Vec<u8>,
    mesh: Mesh,
}

fn lookup(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// The bytes of the file the model names, or why not.
fn referenced(ctx: &MeshContext<'_>, path: &str) -> std::result::Result<Vec<u8>, String> {
    ctx.resolver
        .read(&lookup(path))
        .ok_or_else(|| format!("{path} was not read (no install given, or not found)"))
}

fn parsed(bytes: &[u8]) -> Result<(Container<'_>, Decoded)> {
    let container = Container::parse(bytes).map_err(|e| ExportError::from_reader(&e))?;
    let decoded = container
        .decode_objects()
        .map_err(|e| ExportError::from_reader(&e))?;
    Ok((container, decoded))
}

/// The bone name of a palette entry: an identifier of the file that holds the mesh.
fn palette_name<'a>(container: &'a Container<'_>) -> Box<dyn Fn(i64) -> Option<String> + 'a> {
    Box::new(move |entry| {
        let id = u32::try_from(entry).ok()?;
        container.ident(id).map(str::to_string)
    })
}

fn skeleton(
    model: &Model,
    ctx: &MeshContext<'_>,
    warnings: &mut Vec<String>,
) -> Option<SkeletonData> {
    let found = match &model.skeleton {
        SkeletonSource::Embedded(s) => Ok(s.clone()),
        SkeletonSource::External(path) => referenced(ctx, path)
            .and_then(|b| Skeleton::parse(&b).map_err(|e| format!("{path} cannot be read: {e}"))),
        SkeletonSource::Unreadable(why) => Err(why.clone()),
        SkeletonSource::None => return None,
    };
    match found.and_then(|s| skeleton_data(&s).ok_or_else(|| "it has no usable LOD".to_string())) {
        Ok(data) => Some(data),
        Err(why) => {
            warnings.push(format!("skeleton left out: {why}"));
            None
        }
    }
}

fn anim_sets(model: &Model, ctx: &MeshContext<'_>, warnings: &mut Vec<String>) -> Vec<AnimSet> {
    let mut sets = Vec::new();
    for source in &model.anim_sets {
        let found = match source {
            AnimSetSource::Embedded(set) => Ok(set.clone()),
            AnimSetSource::External(path) => referenced(ctx, path).and_then(|b| {
                AnimSet::from_bytes(&b).map_err(|e| format!("{path} cannot be read: {e}"))
            }),
            AnimSetSource::Unreadable(why) => Err(why.clone()),
            AnimSetSource::None => continue,
        };
        match found {
            Ok(set) => sets.push(set),
            Err(why) => warnings.push(format!("animation set left out: {why}")),
        }
    }
    sets
}

/// Read the `.mdl` file in `bytes` and write it as glTF.
///
/// # Errors
/// As [`crate::mesh::export_mesh`]; also a model none of whose meshes can be read.
pub fn export_model(bytes: &[u8], ctx: &MeshContext<'_>, opts: &MeshOptions) -> Result<MeshExport> {
    let model = Model::from_bytes(bytes).map_err(|e| ExportError::from_reader(&e))?;
    let (container, decoded) = parsed(bytes)?;
    let mut warnings = Vec::new();

    let mut externals = Vec::new();
    for (instance, source) in model.meshes.iter().enumerate() {
        let MeshSource::External(path) = source else {
            continue;
        };
        let read = referenced(ctx, path).and_then(|bytes| {
            let mesh =
                Mesh::from_bytes(&bytes).map_err(|e| format!("{path} cannot be read: {e}"))?;
            Ok(External {
                instance,
                path: path.clone(),
                bytes,
                mesh,
            })
        });
        match read {
            Ok(external) => externals.push(external),
            Err(why) => warnings.push(format!("mesh left out: {why}")),
        }
    }
    let files = externals
        .iter()
        .map(|e| parsed(&e.bytes))
        .collect::<Result<Vec<_>>>()?;

    let (model, container, decoded) = (&model, &container, &decoded);
    let mut parts = Vec::new();
    for (instance, source) in model.meshes.iter().enumerate() {
        match source {
            MeshSource::Embedded(mesh) => parts.push(Part {
                mesh,
                material: Box::new(move |lod: &Lod, s| {
                    match model.surface_material(instance, lod, s) {
                        SurfaceMaterial::Mesh(r) | SurfaceMaterial::Model(r) => {
                            resolve_material(r, container, decoded, ctx.resolver)
                        }
                        SurfaceMaterial::None => None,
                    }
                }),
                bone_name: palette_name(container),
            }),
            MeshSource::External(_) => {
                let Some((e, (file, objects))) = externals
                    .iter()
                    .zip(&files)
                    .find(|(e, _)| e.instance == instance)
                else {
                    continue;
                };
                parts.push(Part {
                    mesh: &e.mesh,
                    material: Box::new(move |lod: &Lod, s| {
                        match model.surface_material(instance, lod, s) {
                            // A preset of the mesh file: its id means nothing in the model.
                            SurfaceMaterial::Mesh(r) => {
                                resolve_material(r, file, objects, ctx.resolver).map(|m| {
                                    MaterialInfo {
                                        origin: format!("{}: {}", e.path, m.origin),
                                        ..m
                                    }
                                })
                            }
                            SurfaceMaterial::Model(r) => {
                                resolve_material(r, container, decoded, ctx.resolver)
                            }
                            SurfaceMaterial::None => None,
                        }
                    }),
                    bone_name: palette_name(file),
                });
            }
            MeshSource::None => {}
        }
    }
    if parts.is_empty() {
        return Err(ExportError::Encode(format!(
            "the model has no mesh to export{}",
            warnings
                .first()
                .map_or_else(String::new, |w| format!(" ({w})"))
        )));
    }

    let skeleton = skeleton(model, ctx, &mut warnings);
    let sets = if skeleton.is_some() {
        anim_sets(model, ctx, &mut warnings)
    } else {
        if !model.anim_sets.is_empty() {
            warnings.push("animations left out: no skeleton to play them on".to_string());
        }
        Vec::new()
    };
    if !model.children.is_empty() {
        warnings.push(format!(
            "{} attachment slots are not exported",
            model.children.len()
        ));
    }
    let skinning = skeleton.as_ref().map(|skeleton| Skinning {
        skeleton,
        clips: sets.iter().flat_map(|s| &s.animations).collect(),
    });
    write(&parts, skinning.as_ref(), warnings, ctx, opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{quad_file, rich_file};
    use crate::mesh::{GltfFormat, LodSel, NoResolver, Resolver};
    use serde_json::Value;

    #[allow(dead_code)]
    mod mdl {
        include!("../../../crates/ss2-fuzzkit/src/builders/mdl.rs");
    }

    /// Serves one file as the `.bmf` every model names.
    struct Bmf(Vec<u8>);

    impl Resolver for Bmf {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            (path == "content/test/models/ext.bmf").then(|| self.0.clone())
        }
    }

    fn export(model: &[u8], resolver: &dyn Resolver, lods: LodSel) -> Result<(Value, MeshExport)> {
        let ctx = MeshContext {
            name: "thing",
            dir: "content/test/models",
            resolver,
        };
        let opts = MeshOptions {
            format: GltfFormat::Gltf,
            lods,
            ..MeshOptions::default()
        };
        let out = export_model(model, &ctx, &opts)?;
        Ok((serde_json::from_slice(&out.bytes).unwrap(), out))
    }

    #[test]
    fn an_embedded_mesh_is_written_with_its_preset() {
        let file = mdl::model_file(&mdl::Spec::new(&[mdl::Inst::Embedded]));
        let (doc, out) = export(&file, &NoResolver, LodSel::One(0)).unwrap();
        assert_eq!(out.info.primitives, 1);
        assert_eq!(out.info.materials, 1);
        let origin = doc["materials"][0]["extras"]["ss2"]["origin"].as_str();
        assert_eq!(origin, Some("embedded preset 6"), "{doc}");
    }

    #[test]
    fn an_external_mesh_is_read_and_its_lods_are_chosen() {
        let file = mdl::model_file(&mdl::Spec::new(&[mdl::Inst::External]));
        let bmf = Bmf(rich_file());
        let (_, one) = export(&file, &bmf, LodSel::One(1)).unwrap();
        assert_eq!((one.info.lods_in_file, one.info.lods_written), (2, 1));
        let (_, all) = export(&file, &bmf, LodSel::All).unwrap();
        assert_eq!(all.info.lods_written, 2);
        assert!(export(&file, &Bmf(quad_file()), LodSel::One(1)).is_err());
        let missing = export(&file, &NoResolver, LodSel::One(0)).unwrap_err();
        assert!(missing.to_string().contains("Ext.bmf"), "{missing}");
    }
}
