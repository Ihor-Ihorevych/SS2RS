//! Data-gated census: do the meshes of lit placements name a UV stream as the oven modifier does (T01-419), and how
//! often would the guess from the layout alone have taken another? Run it in a release build.

use std::collections::BTreeSet;

use ss2_vfs::levels::discover_levels;

use super::*;

/// What one model's first PC level of detail says about the streams.
struct Entry {
    surfaces: Vec<Surface>,
    /// The stream guessed from the layout alone, as for a mesh without the name.
    guess: Option<LightStream>,
}

fn entry(vfs: &dyn Vfs, world: &World, wld: &VfsPath, key: &ModelKey) -> Option<Entry> {
    let mut loader = Loader::new(vfs);
    let file;
    let model = match key {
        ModelKey::File(path) => {
            file = Model::from_bytes(&vfs.read(path).ok()?).ok()?;
            &file
        }
        ModelKey::Embedded(id) => world.embedded_model(*id)?.model.as_ref().ok()?,
    };
    let bmf;
    let (mesh, presets): (&Mesh, Option<Vec<Material>>) = match model.mesh() {
        MeshSource::Embedded(mesh) => (mesh, None),
        MeshSource::External(raw) => {
            bmf = read_bmf(&vfs.read(&VfsPath::new(raw).ok()?).ok()?).ok()?;
            (&bmf.0, Some(bmf.1.clone()))
        }
        _ => return None,
    };
    let lookup = |id: u32| match &presets {
        Some(m) => m.binary_search_by_key(&id, |m| m.id).ok().map(|i| &m[i]),
        None => model.material(id),
    };
    let lod = mesh.lods.iter().find(|l| l.is_for_pc())?;
    let materials = loader.surface_materials(wld.as_str(), model, 0, lod, &lookup);
    let ids: Vec<Vec<u32>> = materials
        .iter()
        .map(|m| m.as_ref().map(material_uv_ids).unwrap_or_default())
        .collect();
    Some(Entry {
        guess: lightmap::choose(&lod.surfaces, "", &ids),
        surfaces: lod.surfaces.clone(),
    })
}

/// Counts over every lit placement of every level (worlds with the same bytes once).
#[derive(Debug, Default)]
struct Census {
    lit: usize,
    unread: usize,
    /// Every drawn surface has a stream of the modifier's name.
    named: usize,
    /// Only some have one, or none has.
    partly_named: usize,
    unnamed: usize,
    /// Named placements for which the guess took no stream, or another one.
    guess_none: usize,
    guess_other: usize,
    /// Named placements where the named stream leaves [0, 1].
    named_out_of_range: usize,
}

#[test]
fn meshes_name_their_lightmap_stream() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut seen = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut all = Census::default();
    let mut unnamed_models = BTreeSet::new();
    // The positions of the named streams, by world and model.
    let mut wanted: BTreeMap<(String, Option<ModelKey>), BTreeSet<Vec<usize>>> = BTreeMap::new();
    for info in discover_levels(&vfs).unwrap() {
        let bytes = vfs.read(&info.wld).unwrap();
        if !seen.insert(bytes.clone()) {
            continue;
        }
        let world = World::from_bytes(&bytes).unwrap();
        let mut cache: BTreeMap<ModelKey, Option<Entry>> = BTreeMap::new();
        let mut level = Census::default();
        for m in &world.static_models {
            let Some(lm) = &m.lightmap else { continue };
            level.lit += 1;
            names.insert(lm.uv_map.name.clone());
            let key = match &m.model {
                ModelRef::External(raw) => VfsPath::new(raw).ok().map(ModelKey::File),
                ModelRef::Embedded(id) => Some(ModelKey::Embedded(*id)),
            };
            let Some(e) = key.clone().and_then(|key| {
                cache
                    .entry(key.clone())
                    .or_insert_with(|| entry(&vfs, &world, &info.wld, &key))
                    .as_ref()
            }) else {
                level.unread += 1;
                continue;
            };
            let drawn: Vec<&Surface> = e.surfaces.iter().filter(|s| s.indices.len() >= 3).collect();
            let named = |s: &Surface| s.uv_map_names.iter().position(|n| *n == lm.uv_map.name);
            let with = drawn.iter().filter(|s| named(s).is_some()).count();
            if with != drawn.len() {
                if with == 0 {
                    level.unnamed += 1;
                } else {
                    level.partly_named += 1;
                }
                unnamed_models.insert(format!("{} {key:?} {with}/{}", info.id, drawn.len()));
                continue;
            }
            level.named += 1;
            wanted
                .entry((info.id.clone(), key.clone()))
                .or_default()
                .insert(drawn.iter().filter_map(|s| named(s)).collect());
            let out = drawn.iter().any(|s| {
                let uvs = &s.uv_sets[named(s).unwrap()];
                s.indices.iter().any(|&i| {
                    uvs[usize::from(i)]
                        .iter()
                        .any(|c| !(-lightmap::RANGE_EPS..=1.0 + lightmap::RANGE_EPS).contains(c))
                })
            });
            level.named_out_of_range += usize::from(out);
            match &e.guess {
                None => level.guess_none += 1,
                Some(guess) => {
                    level.guess_other += usize::from(drawn.iter().any(|s| guess.of(s) != named(s)));
                }
            }
        }
        eprintln!("{}: {level:?}", info.id);
        all.lit += level.lit;
        all.unread += level.unread;
        all.named += level.named;
        all.partly_named += level.partly_named;
        all.unnamed += level.unnamed;
        all.guess_none += level.guess_none;
        all.guess_other += level.guess_other;
        all.named_out_of_range += level.named_out_of_range;
    }
    let several = wanted.values().filter(|w| w.len() > 1).count();
    eprintln!("modifier UV map names: {names:?}");
    eprintln!(
        "placements without the name (level, model, surfaces with it): {}",
        unnamed_models.len()
    );
    for line in unnamed_models.iter().take(60) {
        eprintln!("  {line}");
    }
    eprintln!("{} worlds: {all:?}", seen.len());
    // Retail: 58 worlds. The unnamed ones are 8 models, which the layout guess serves. The loader takes the name of
    // a model's first lit placement: no model of a world has placements that differ.
    assert_eq!(several, 0);
    assert_eq!(
        (
            all.lit,
            all.unread,
            all.named,
            all.partly_named,
            all.unnamed
        ),
        (18_195, 1, 18_136, 0, 58)
    );
}
