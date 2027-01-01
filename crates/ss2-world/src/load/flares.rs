//! The world's flares (roadmap T04-089) become [`LevelScene::flares`](crate::LevelScene::flares): their parts read
//! from the world or from their `.lfx` file, their images added to the scene's textures, and the ones standing in the
//! sky's little scene marked as background.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_format_wld::{FlareConfiguration, FlarePart, FlareSource, Sky};
use ss2_render_api::flares::{Flare, FlarePart as ScenePart};
use ss2_vfs::VfsPath;

use super::Loader;
use crate::scene::SkyViewer;

/// The sky viewer's reach per unit of the sky entity's size, for a sky that does not say (`environment.md`,
/// "The cube's extent and the background view").
const REACH_PER_SIZE: f32 = 0.87;

/// Where the scene of `sky` is seen from.
pub(super) fn sky_viewer(sky: &Sky) -> SkyViewer {
    SkyViewer {
        position: sky.translation + Vec3::Y * sky.viewer_y,
        reach: sky.viewer_value.unwrap_or(sky.size * REACH_PER_SIZE),
    }
}

/// The flares of a world; `viewer` is where its sky is seen from, and the background flares with it.
pub(super) fn flares(
    loader: &mut Loader<'_>,
    flares: &[ss2_format_wld::Flare],
    viewer: Option<SkyViewer>,
) -> (Vec<Flare<u32>>, Vec<(usize, u32)>) {
    let mut files: BTreeMap<String, Option<Vec<FlarePart>>> = BTreeMap::new();
    let mut out = Vec::with_capacity(flares.len());
    let mut parents = Vec::new();
    for flare in flares {
        let parts = match &flare.configuration {
            FlareSource::Embedded(parts) => parts.clone(),
            FlareSource::File(path) => {
                if !files.contains_key(path) {
                    let read = VfsPath::new(path)
                        .map_err(|e| e.to_string())
                        .and_then(|p| loader.vfs.read(&p).map_err(|e| e.to_string()))
                        .and_then(|b| {
                            FlareConfiguration::from_bytes(&b).map_err(|e| e.to_string())
                        });
                    let read = match read {
                        Ok(c) => Some(c.parts),
                        Err(e) => {
                            loader.skip(format!("flare configuration `{path}`: {e}"));
                            None
                        }
                    };
                    files.insert(path.clone(), read);
                }
                match &files[path] {
                    Some(parts) => parts.clone(),
                    None => continue,
                }
            }
        };
        let finite = [flare.near, flare.far, flare.radius, flare.glare]
            .iter()
            .all(|v| v.is_finite());
        if !finite || !flare.translation.is_finite() {
            loader.skip(format!("flare {}: a value is not finite", flare.serial));
            continue;
        }
        let parts = parts
            .iter()
            .filter_map(|p| match VfsPath::new(&p.texture) {
                Ok(texture) => Some(ScenePart {
                    texture: loader.texture_id(texture),
                    color: p.color,
                    offset: p.offset,
                    size: p.size,
                    aspect: p.aspect,
                    amplification: p.amplification,
                    desaturation: p.desaturation,
                    falloff: p.falloff,
                    rotation: p.rotation,
                    flags: p.flags,
                }),
                Err(e) => {
                    loader.skip(format!("flare texture path `{}`: {e}", p.texture));
                    None
                }
            })
            .collect();
        // The entity keeps its far distance beyond its near one and its source at least a centimetre.
        let near = flare.near.max(0.0);
        let background = viewer.filter(|v| v.sees(flare.translation));
        parents.extend(flare.parent.map(|parent| (out.len(), parent)));
        out.push(Flare {
            position: background.map_or(flare.translation, |v| flare.translation - v.position),
            background: background.is_some(),
            color: flare.color,
            near,
            far: flare.far.max(near + 0.001),
            radius: flare.radius.max(0.01),
            glare: flare.glare.clamp(0.0, 1.0),
            parts,
        });
    }
    (out, parents)
}
