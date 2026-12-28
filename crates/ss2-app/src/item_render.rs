//! Binding a spawned item pickup's real model (roadmap T09-061, follow-up to T09-016/T09-040):
//! read each item's own model path straight off its record
//! ([`ss2_game::entities::ItemRuntime::model_path`], `docs/re/item-classes.md` section 3's
//! `en_strBodyPath`), resolve the actual visible prop models (module docs, "the wrapper and its
//! attachments") and load them standalone (T04-049/T09-040, `ss2_world::load::
//! load_standalone_model`), cache one GPU upload per distinct model path, and draw it with one
//! static batch per model part — the same `ss2_render::WorldBatch` instancing
//! `crate::level_session::upload` already uses for the level's own static models — appended,
//! after the level's own static batches (and any posed attachments), to the renderer's one world
//! draw list (`crate::level_session::pose_attachments`'s own `extra` batches, `Renderer::
//! set_world` replacing the whole list each time either part changes).
//!
//! **The wrapper and its attachments**, checked directly against the retail data, not
//! guessed: `en_strBodyPath` names a thin `.mdl` (e.g. `Health/Large_Item.mdl`) whose own
//! `CModelConfiguration` has **no mesh of its own** (`ss2_world::load`'s `MeshSource::None`,
//! "the model has no mesh") — only a one-bone skeleton (`ItemHolder`) and one or more visible
//! (`hidden: false`) attachment children naming the real prop `.mdl`s (e.g. `Health/Large.mdl`,
//! `docs/re/mdl.md`'s "Attachment children"). A prop may have attachments of its own, and theirs
//! more: the armour pickups are put together so, and the biggest one's own model has a render
//! mesh with no level of detail at all. [`resolve_prop_models`] walks that tree and every model in
//! it that has a mesh is drawn, each where its slot is on its bone (T04-061: with the slot's
//! stretch, a weapon pickup's prop is its held model made up to five times larger), which becomes
//! [`ItemModel::local_offset`], applied on top of the item's own world placement. A named model
//! that has a mesh of its own (a crate) is drawn itself, with what is attached to it.
//!
//! **Static, not skinned**: every attachment child this module has loaded from the real data
//! (`2_3_branchester`'s own 21 recognised items) is itself a plain static prop — no skeleton — so
//! this module draws `StandaloneModel::model`'s plain triangles instead of
//! [`crate::puppet_render`]'s skinned path.
//!
//! **The one exception** (T09-902): an item whose model plays a clip as long as it lies there (Klodovik) is drawn from the
//! pool of animated meshes instead, see `item_alive.rs`; this module leaves its items out of the batches.
//!
//! **Turning and bobbing** (T09-273): the original plays `MediumOscilation` (`docs/re/item-classes.md`
//! section 3) looped on the *wrapper*, from the item's creation: a clip of the wrapper's `ItemHolder`
//! bone, which turns the prop once round and lets it sink and rise. A wrapper whose animation sets
//! have no such clip (several story items: keys, coins) stands still. The prop of a turning item is
//! posed anew every frame ([`ItemModelCache::turning`]); only the picture moves — the item's place,
//! body and pickup hull do not.
//!
//! **One GPU upload per distinct wrapper model path** ([`ItemModelCache`]): many items share one
//! kind (every health-M pickup draws the same wrapper); a path this module could not resolve or
//! load is cached as `None` too, so it is not retried every rebuild. Items of the same model
//! share one [`ss2_render::WorldBatch`] per model part, each instanced once per item placement —
//! the same "one mesh, one batch, many instances" convention `crate::level_session::upload`
//! already uses for the level's own static models.
//!
//! **A swung platform** (T09-145, `ss2_game::hanging`): a prop whose slab has swung is drawn in two:
//! the triangles the slab's bone moves at the slab's place and the rest where the prop stands
//! (`ss2_world::load::load_model_parted_by_bone`).
//!
//! **Moved and removed**: an item is drawn at its body's place
//! (`ItemRuntime::drawn_transform`). When one falls or
//! is thrown ([`ss2_game::entities::GameplayWorld::items_revision`]) or is picked up or made
//! ([`ss2_game::entities::GameplayWorld::item_count`]), the caller calls [`rebuild`] again,
//! which replaces the whole item batch set from whatever
//! [`ss2_game::entities::GameplayWorld::alive_items`] reports now — a picked-up item's instance
//! is simply not in that next build.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::{Mat4, Vec3};
use ss2_format_mdl::{AttachedModel, MeshSource, Model};
use ss2_game::entities::GameplayWorld;
use ss2_game::items::ItemEffect;
use ss2_game::model_attach::{SlotMotion, slot_at_rest};
use ss2_render::{MeshHandle, RefractionBatch, Renderer, TextureHandle, WorldBatch};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::{MaterialData, TextureData};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneModel, load_model_parted_by_bone, load_world_models};
use ss2_world::scene::{ModelData, ModelPart};

#[path = "item_alive.rs"]
mod alive;
use alive::{AliveBuild, AliveItems};

use crate::level_session::{
    GlassPart, alpha_cutoff, create_part_mesh, model_part_uvs, pass_looks, shade_look,
};
use crate::load_ahead::{Prepared, key_of, memo};
use crate::vis_things::VisThings;

/// One model of an item, uploaded once and shared by every item whose record names it (module
/// docs): its static mesh parts, the textures/materials they draw with, and the wrapper-to-prop
/// offset (module docs, "the wrapper and its attachments") every instance applies on top of the
/// item's own world placement.
struct ItemModel {
    model: ModelData,
    meshes: Vec<MeshHandle>,
    /// What draws each part in the refraction pass (T04-087); `None` for one that is not glass.
    glass: Vec<Option<GlassPart>>,
    textures: Vec<TextureHandle>,
    materials: Vec<MaterialData>,
    local_offset: Mat4,
    /// The clip that carries the prop round, in place of `local_offset`, for an item that turns.
    motion: Option<SlotMotion>,
    /// The box of its meshes in the item's own space, `local_offset` applied (T05-101: what a blob shadow is sized by).
    bounds: Option<Aabb>,
    /// Its animated build, when the model plays a clip as long as it lies in the world (T09-902): an item of it is drawn
    /// from the pool of animated meshes, not as a still batch.
    alive: Option<AliveBuild>,
}

/// The box of `model`'s meshes once `offset` has placed them.
fn placed_bounds(model: &ModelData, offset: Mat4) -> Option<Aabb> {
    Aabb::from_points(model.parts.iter().flat_map(|part| {
        part.mesh
            .vertices
            .iter()
            .map(move |v| offset.transform_point3(Vec3::from_array(v.position)))
    }))
    .filter(|b| b.min.is_finite() && b.max.is_finite())
}

/// The clip of an item wrapper played on every item lying in the world.
const OSCILLATION: &str = "MediumOscilation";

/// How deep attached models are followed (a prop on a prop on a wrapper).
const MAX_DEPTH: usize = 4;

/// One model [`resolve_prop_models`] found to load (module docs): its path, and where it is on
/// the item's own world placement.
pub(crate) struct PropModel {
    pub(crate) path: String,
    pub(crate) local_offset: Mat4,
    /// How an item lying in the world moves it ([`OSCILLATION`]), when the wrapper does.
    pub(crate) motion: Option<SlotMotion>,
}

/// The models `model_path` shows (module docs, "the wrapper and its attachments"): itself when it
/// has a mesh to draw, and every model in its visible attachment slots and in theirs, each offset
/// to where its slot is at rest ([`ss2_game::model_attach::slot_at_rest`]). Empty (with a logged
/// reason) when the wrapper cannot be read or parsed, or nothing in it has a mesh.
pub(crate) fn resolve_prop_models(vfs: &dyn Vfs, model_path: &str) -> Vec<PropModel> {
    let mut found = Vec::new();
    let path = match VfsPath::new(model_path) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "item wrapper: bad path");
            return found;
        }
    };
    let bytes = match vfs.read(&path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "item wrapper not read");
            return found;
        }
    };
    let model = match Model::from_bytes(&bytes) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "item wrapper not parsed");
            return found;
        }
    };
    let top = PropModel {
        path: model_path.to_string(),
        local_offset: Mat4::IDENTITY,
        motion: None,
    };
    collect_models(vfs, &model, top, 0, &mut found);
    if found.is_empty() {
        tracing::warn!(
            model = model_path,
            "item wrapper has no mesh of its own and no visible attachment child \
             (not drawn; the debug box stays)"
        );
    }
    found
}

/// Whether `model` itself has something to draw: a mesh, and (of one stored in it) a level of
/// detail for the PC.
fn has_mesh(model: &Model) -> bool {
    match model.mesh() {
        MeshSource::None => false,
        MeshSource::Embedded(mesh) => mesh.lods.iter().any(|l| l.is_for_pc()),
        MeshSource::External(_) => true,
    }
}

/// Add to `found` the model `here` (decoded as `model`) if it has a mesh, then what is attached
/// to it.
fn collect_models(
    vfs: &dyn Vfs,
    model: &Model,
    here: PropModel,
    depth: usize,
    found: &mut Vec<PropModel>,
) {
    let (at, motion) = (here.local_offset, here.motion.clone());
    // Only a wrapper's own slots are moved by its clip; deeper ones are carried by their parent.
    let wrapper = depth == 0 && !has_mesh(model);
    if has_mesh(model) {
        found.push(here);
    }
    if depth >= MAX_DEPTH {
        return;
    }
    for child in model.children.iter().filter(|c| !c.hidden) {
        let AttachedModel::External(child_path) = &child.model else {
            continue;
        };
        let Some(slot) = slot_at_rest(vfs, model, child) else {
            continue;
        };
        let attached = PropModel {
            path: child_path.clone(),
            local_offset: at * slot,
            motion: match &motion {
                Some(m) => Some(m.clone().carrying(slot)),
                None if wrapper => SlotMotion::load(vfs, model, child, OSCILLATION),
                None => None,
            },
        };
        let decoded = VfsPath::new(child_path)
            .ok()
            .and_then(|p| vfs.read(&p).ok())
            .and_then(|b| Model::from_bytes(&b).ok());
        match decoded {
            Some(m) => collect_models(vfs, &m, attached, depth + 1, found),
            // Loading it says why it cannot be drawn.
            None => found.push(attached),
        }
    }
}

/// Load and upload every model the wrapper at `model_path` shows ([`resolve_prop_models`]), drawn
/// here as plain static batches rather than skinned (module docs, "static, not skinned"). One that
/// cannot be read, parsed or uploaded is left out with a logged reason.
fn load_and_upload(renderer: &mut Renderer, vfs: &dyn Vfs, model_path: &str) -> Vec<ItemModel> {
    let props = crate::load_ahead::memo("props", &crate::load_ahead::key_of(model_path), || {
        resolve_prop_models(vfs, model_path)
    });
    props
        .into_iter()
        .filter_map(|prop| {
            let path = match VfsPath::new(&prop.path) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(model = model_path, prop = prop.path, error = %e, "item prop: bad path");
                    return None;
                }
            };
            let built = match crate::load_ahead::standalone(vfs, &path) {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(model = model_path, error = %e, "item model not loaded");
                    return None;
                }
            };
            // T09-902: the clip of the term `Alive`, if the model has one.
            let life = alive::life_of(vfs, &prop.path, &built);
            let mut model = upload_with(renderer, model_path, built, prop.local_offset, life)?;
            model.motion = prop.motion;
            Some(model)
        })
        .collect()
}

/// Upload a loaded model's textures and meshes; `None` (with a logged reason) when it has no parts
/// or an upload fails.
fn upload(
    renderer: &mut Renderer,
    model_path: &str,
    built: StandaloneModel,
    local_offset: Mat4,
) -> Option<ItemModel> {
    upload_with(renderer, model_path, built, local_offset, None)
}

/// [`upload`], with the animated build of a model that plays `life` while it lies in the world (T09-902).
fn upload_with(
    renderer: &mut Renderer,
    model_path: &str,
    mut built: StandaloneModel,
    local_offset: Mat4,
    life: Option<crate::puppet_render::Life>,
) -> Option<ItemModel> {
    for line in &built.skipped {
        tracing::debug!(model = model_path, "skipped: {line}");
    }
    if built.model.parts.is_empty() {
        tracing::warn!(
            model = model_path,
            "the model has no parts to draw (not drawn; the debug box stays)"
        );
        return None;
    }
    let white = TextureData::solid([255; 4]);
    let mut textures = Vec::with_capacity(built.textures.len());
    for t in &built.textures {
        let handle = if renderer.supports(t.format) {
            renderer.create_texture(t).ok()
        } else {
            None
        };
        let handle = match handle {
            Some(h) => h,
            None => match renderer.create_texture(&white) {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!(model = model_path, error = %e, "item texture not uploaded");
                    return None;
                }
            },
        };
        textures.push(handle);
    }
    let mut meshes = Vec::with_capacity(built.model.parts.len());
    let mut glass = Vec::with_capacity(built.model.parts.len());
    for part in &built.model.parts {
        let Some(material) = built.materials.get(part.material as usize) else {
            tracing::warn!(model = model_path, "item part without a material");
            return None;
        };
        match create_part_mesh(renderer, part, material) {
            Ok((h, _)) => meshes.push(h),
            Err(e) => {
                tracing::warn!(model = model_path, error = %e, "item mesh not uploaded");
                return None;
            }
        }
        glass.push(
            GlassPart::upload(
                renderer,
                &part.mesh,
                part.mask_uvs.as_deref(),
                material,
                &textures,
            )
            .inspect_err(
                |e| tracing::warn!(model = model_path, error = %e, "item glass not uploaded"),
            )
            .ok()
            .flatten(),
        );
    }
    let bounds = placed_bounds(&built.model, local_offset);
    let alive = life.and_then(|life| {
        let skinned = built.skinned.take()?;
        AliveBuild::upload(
            renderer,
            model_path,
            skinned,
            life,
            &built.materials,
            &textures,
        )
    });
    Some(ItemModel {
        model: built.model,
        meshes,
        glass,
        textures,
        materials: built.materials,
        local_offset,
        motion: None,
        bounds,
        alive,
    })
}

/// The name the two parts of a swung platform are set aside under by a plan, with [`parted_key`].
const PARTED: &str = "parted model";

fn parted_key(model_path: &str, bone: &str) -> String {
    format!("{} {bone}", key_of(model_path))
}

/// A model and the parts of it that a bone moves, or why there are none.
type ReadParted = Result<(StandaloneModel, Vec<ModelPart>), String>;

fn read_parted(vfs: &dyn Vfs, model_path: &str, bone: &str) -> ReadParted {
    let path = VfsPath::new(model_path).map_err(|e| e.to_string())?;
    load_model_parted_by_bone(vfs, &path, bone, &LoadOptions::default()).map_err(|e| e.to_string())
}

/// Read the platform at `model_path` for the step that loads its parts ([`ItemModelCache::load_parted`]).
pub(crate) fn plan_parted(vfs: &dyn Vfs, model_path: &str, bone: &str, out: &mut Prepared) {
    let read = read_parted(vfs, model_path, bone);
    out.put(PARTED, &parted_key(model_path, bone), read);
}

/// The model of a swung platform, uploaded as the part that stays and the part the bone `bone`
/// moves (module docs).
fn load_parted(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    model_path: &str,
    bone: &str,
) -> Option<[ItemModel; 2]> {
    let read = memo(PARTED, &parted_key(model_path, bone), || {
        read_parted(vfs, model_path, bone)
    });
    let (rest, moved) = match read {
        Ok(parted) => parted,
        Err(e) => {
            tracing::warn!(model = model_path, bone, error = %e, "platform not drawn in parts");
            return None;
        }
    };
    let mut moving = rest.clone();
    moving.model.parts = moved;
    Some([
        upload(renderer, model_path, rest, Mat4::IDENTITY)?,
        upload(renderer, model_path, moving, Mat4::IDENTITY)?,
    ])
}

/// What draws a set of models: their solid parts, with the world, and their glass, in the refraction
/// pass (T04-087, T09-264).
#[derive(Default)]
struct Parts {
    solid: Vec<WorldBatch>,
    glass: Vec<RefractionBatch>,
    /// Where the solid parts stand that are in a vis group, and the group (T04-145).
    vis: Vec<(Mat4, Option<usize>)>,
}

impl Parts {
    /// `model`, each part instanced at `instances`.
    fn push(&mut self, model: &ItemModel, instances: &[Mat4]) {
        self.push_in(model, instances, &[]);
    }

    /// [`Self::push`], with the vis group of each instance (`groups` is shorter or empty for instances in none).
    fn push_in(&mut self, model: &ItemModel, instances: &[Mat4], groups: &[Option<usize>]) {
        let placed: Vec<Mat4> = instances.iter().map(|t| *t * model.local_offset).collect();
        self.vis.extend(
            placed
                .iter()
                .zip(groups)
                .filter(|(_, g)| g.is_some())
                .map(|(m, g)| (*m, *g)),
        );
        push_placed(&mut self.solid, &mut self.glass, model, &placed);
    }
}

/// One batch per part of `model`, its mesh drawn at each of `placed`; its glass parts go to `glass`.
fn push_placed(
    solid: &mut Vec<WorldBatch>,
    glass: &mut Vec<RefractionBatch>,
    model: &ItemModel,
    placed: &[Mat4],
) {
    for (i, part) in model.glass.iter().enumerate() {
        match part {
            Some(part) => glass.push(part.batch(placed.to_vec())),
            None => solid.push(part_batch(model, i, placed)),
        }
    }
}

/// The batch of part `i` of `model` at each of `placed`.
fn part_batch(model: &ItemModel, i: usize, placed: &[Mat4]) -> WorldBatch {
    let part = &model.model.parts[i];
    let material = &model.materials[part.material as usize];
    WorldBatch {
        mesh: model.meshes[i],
        texture: material.base_texture.map(|t| model.textures[t as usize]),
        tint: material.base_color,
        alpha_cutoff: alpha_cutoff(material),
        instances: placed.to_vec(),
        lightmap: None,
        // T04-084: the mesh carries its second coordinates exactly when the material reads them.
        shade: shade_look(material, model_part_uvs(material, part), |t| {
            model.textures.get(t as usize).copied()
        }),
        passes: pass_looks(material, model_part_uvs(material, part), |t| {
            model.textures.get(t as usize).copied()
        }),
    }
}

/// Resolved/uploaded item models, keyed by the item's own model path (module docs): shared by
/// every item that names the same file; `None` is cached too for a path this module could not
/// load, so it is not retried every [`rebuild`].
#[derive(Default)]
pub(crate) struct ItemModelCache {
    /// Each named model's drawn models; none for one that cannot be drawn.
    models: BTreeMap<String, Vec<ItemModel>>,
    /// The swung platforms' models in their two parts, by (model, bone).
    parted: BTreeMap<(String, String), Option<[ItemModel; 2]>>,
    /// When each turning item was first drawn: its clip runs from then.
    born: BTreeMap<EntityId, f64>,
    /// The wrapper models that show one with an animated build (T09-902): empty for nearly every level.
    alive_paths: BTreeSet<String>,
    /// The items that are drawn from the pool of animated meshes (T09-902).
    alive: AliveItems,
}

impl ItemModelCache {
    /// An empty cache (T09-061: built fresh whenever the renderer's world is rebuilt — a device
    /// rebuild drops every mesh/texture handle this cache holds).
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The models for another game in the same level (T02-049): no item has turned yet.
    pub(crate) fn begun_anew(self) -> Self {
        let Self {
            models,
            parted,
            born: _,
            alive_paths,
            alive: _,
        } = self;
        Self {
            models,
            parted,
            born: BTreeMap::new(),
            alive_paths,
            alive: AliveItems::default(),
        }
    }

    /// Add to `batches` the model at `model_path` at every one of `instances` (T09-160's debris), and to `glass` its
    /// glass parts (T04-087); nothing for a model that cannot be loaded.
    pub(crate) fn push(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        model_path: &str,
        instances: &[Mat4],
        batches: &mut Vec<WorldBatch>,
        glass: &mut Vec<RefractionBatch>,
    ) {
        for model in self.get_or_load(renderer, vfs, model_path) {
            let placed: Vec<Mat4> = instances.iter().map(|t| *t * model.local_offset).collect();
            push_placed(batches, glass, model, &placed);
        }
    }

    /// Load and upload the models stored in the level file `wld` that props show (T09-154),
    /// under the names the game knows them by (`models`, by object id).
    pub(crate) fn load_in_world(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        wld: &VfsPath,
        models: &BTreeMap<u32, String>,
    ) {
        if models.is_empty() {
            return;
        }
        let objects: Vec<u32> = models.keys().copied().collect();
        let built = match load_world_models(vfs, wld, &objects, &LoadOptions::default()) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(level = wld.as_str(), error = %e, "props' models not loaded");
                return;
            }
        };
        for (object, built) in built {
            let Some(name) = models.get(&object) else {
                continue;
            };
            let model = upload(renderer, name, built, Mat4::IDENTITY);
            self.models
                .insert(name.clone(), model.into_iter().collect());
            self.note_alive(name);
        }
    }

    /// Load and upload the model at `model_path` now, if it is not yet (T09-282).
    pub(crate) fn load(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, model_path: &str) {
        self.get_or_load(renderer, vfs, model_path);
    }

    /// The batches of the items of `draws` that turn, as they stand `time` seconds into the level
    /// ([`rebuild`] leaves them out of its own), their glass added to `glass`. Made anew every frame.
    pub(crate) fn turning(
        &mut self,
        draws: &ItemDraws,
        time: f64,
        glass: &mut Vec<RefractionBatch>,
        drawn: &[bool],
    ) -> Vec<WorldBatch> {
        let mut batches = Vec::new();
        for (model_path, items) in &draws.turning {
            for model in self.models.get(model_path).into_iter().flatten() {
                // T09-902: one that plays a clip is drawn from the pool.
                let (Some(motion), None) = (&model.motion, &model.alive) else {
                    continue;
                };
                let placed: Vec<Mat4> = items
                    .iter()
                    .filter_map(|(entity, transform)| {
                        let born = *self.born.entry(*entity).or_insert(time);
                        // T04-145: the item of a group the eye is too far from is not drawn.
                        let hidden = draws
                            .groups
                            .get(entity)
                            .is_some_and(|&g| drawn.get(g) == Some(&false));
                        (!hidden).then(|| *transform * motion.at(time - born))
                    })
                    .collect();
                if !placed.is_empty() {
                    push_placed(&mut batches, glass, model, &placed);
                }
            }
        }
        batches
    }

    /// The box around everything the model at `model_path` shows, in the item's own space; `None` for a path that was
    /// not loaded or draws nothing.
    fn bounds_of(&self, model_path: &str) -> Option<Aabb> {
        let boxes = self.models.get(model_path)?.iter().filter_map(|m| m.bounds);
        boxes.reduce(|a, b| Aabb::new(a.min.min(b.min), a.max.max(b.max)))
    }

    /// The models `model_path` shows, loading and uploading them the first time this path is seen
    /// (module docs); borrows `self` immutably afterwards since the cache already has the answer.
    fn get_or_load(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        model_path: &str,
    ) -> &[ItemModel] {
        if !self.models.contains_key(model_path) {
            let models = load_and_upload(renderer, vfs, model_path);
            self.models.insert(model_path.to_string(), models);
            self.note_alive(model_path);
        }
        self.models.get(model_path).map_or(&[], Vec::as_slice)
    }

    /// Read and upload the two parts of the platform at `model_path` now, not in the frame its slab first swings (T03-109).
    pub(crate) fn load_parted(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        model_path: &str,
        bone: &str,
    ) {
        self.get_or_load_parted(renderer, vfs, model_path, bone);
    }

    /// The model `model_path` in its two parts about the bone `bone`, loaded the first time.
    fn get_or_load_parted(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        model_path: &str,
        bone: &str,
    ) -> Option<&[ItemModel; 2]> {
        let key = (model_path.to_string(), bone.to_string());
        if !self.parted.contains_key(&key) {
            let parted = load_parted(renderer, vfs, model_path, bone);
            self.parted.insert(key.clone(), parted);
        }
        self.parted.get(&key).and_then(Option::as_ref)
    }
}

/// Which still-in-the-world items this build drew with a real model (module docs): the fallback
/// debug box (`ss2_game::debug_viz::draw_items`) is for everything else.
#[derive(Default)]
pub(crate) struct ItemDraws {
    resolved: BTreeSet<EntityId>,
    /// The items that turn, by model path, each with its placement ([`ItemModelCache::turning`]).
    turning: Vec<(String, Vec<(EntityId, Mat4)>)>,
    /// The glass of those that stand still, for [`Renderer::set_moving_refraction`].
    pub(crate) glass: Vec<RefractionBatch>,
    /// The vis box of each item that is in a group and stands where the level put it (T04-145,
    /// [`crate::vis_things`]): those that turn are judged by it each frame, and so are their glows.
    pub(crate) groups: BTreeMap<EntityId, usize>,
}

impl ItemDraws {
    /// Whether `id` is one of the items this build drew with a real model.
    pub(crate) fn has_model(&self, id: EntityId) -> bool {
        self.resolved.contains(&id)
    }
}

/// How many of a level's items [`rebuild`] drew with a real model, for the caller to log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ItemModelReport {
    /// Items still in the world when this build ran.
    pub(crate) total: usize,
    /// Of those, drawn with a real model (the rest fall back to the debug box).
    pub(crate) resolved: usize,
}

/// The things this module draws that cast a blob shadow (T05-101), where they are now: the weapon pickups (the
/// original's weapon item turns the dynamic shadow on; every other item and every projectile and piece of debris
/// leaves it off) and the props whose record asks for a dynamic shadow. A thing whose model is not loaded casts none.
pub(crate) fn shadow_casters(
    world: &GameplayWorld,
    cache: &ItemModelCache,
) -> Vec<crate::blob_shadow::Caster> {
    let weapons = world
        .alive_items()
        .zip(world.item_effects())
        .filter(|(_, effect)| matches!(effect, ItemEffect::Weapon { .. }))
        .map(|(item, _)| {
            let path = item.model_path.as_deref().map(Cow::Borrowed);
            (path, item.drawn_transform())
        });
    let props = world
        .alive_props()
        .filter(|p| p.casts_shadow && p.swung_part().is_none())
        .map(|p| (p.model_key(), p.drawn_transform()));
    weapons
        .chain(props)
        .filter_map(|(path, transform)| {
            let bounds = cache.bounds_of(&path?)?;
            Some(crate::blob_shadow::Caster {
                transform,
                bounds,
                character: None,
            })
        })
        .collect()
}

/// The model paths [`ItemModelCache::warm`] reads, each once, in sorted order.
pub(crate) fn warm_paths(
    world: &GameplayWorld,
    substitutes: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut paths: BTreeSet<String> = substitutes.clone();
    paths.extend(world.alive_items().filter_map(|i| i.model_path.clone()));
    paths.extend(world.alive_props().filter_map(|p| p.model_path.clone()));
    paths.extend(
        world
            .diamond_models()
            .iter()
            .map(|(_, model, _)| (*model).to_string()),
    );
    paths
}

/// The platforms whose slab can swing, each model once: its path and the bone that moves the slab.
pub(crate) fn hinged_models(world: &GameplayWorld) -> BTreeSet<(String, String)> {
    let props = world.alive_props();
    props
        .filter_map(|p| Some((p.model_path.clone()?, p.hinged_bone()?.to_owned())))
        .collect()
}

/// Resolve every still-in-the-world item's own model and build one static [`WorldBatch`] per
/// model part, instanced once per item placement that shares it (module docs: the same "one
/// mesh, one batch, many instances" convention `crate::level_session::upload` uses for the
/// level's own static models). Items are grouped by their own model path first (`world`'s own
/// order within a group), so two placements of the same `.mdl` share one batch per part instead
/// of one each. Called once right after a level (or a GPU device rebuild) comes up, and again
/// when an item is made, picked up or moves (module docs).
///
/// # Errors
/// Never: a model this module cannot resolve or load just falls back to the debug box (module
/// docs); the batches built so far are still returned.
pub(crate) fn rebuild(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    world: &GameplayWorld,
    cache: &mut ItemModelCache,
    vis: &mut VisThings,
) -> (Vec<WorldBatch>, ItemDraws, ItemModelReport) {
    rebuild_with(renderer, vfs, world, cache, vis, true)
}

/// [`rebuild`], with or without the pickups: the demo viewer draws those itself, as the original had
/// them (T11-020).
pub(crate) fn rebuild_with(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    world: &GameplayWorld,
    cache: &mut ItemModelCache,
    vis: &mut VisThings,
    pickups: bool,
) -> (Vec<WorldBatch>, ItemDraws, ItemModelReport) {
    // One instance-transform list per distinct model path, in first-seen order, plus which
    // entities share it (for `ItemDraws`).
    let mut order: Vec<String> = Vec::new();
    let mut instances: BTreeMap<String, Vec<Mat4>> = BTreeMap::new();
    let mut entities: BTreeMap<String, Vec<EntityId>> = BTreeMap::new();
    // T04-145: the vis box of each, beside `instances`.
    let mut groups: BTreeMap<String, Vec<Option<usize>>> = BTreeMap::new();
    let mut report = ItemModelReport::default();
    // T09-084: the placed props (crates, barrels) are drawn the same way, at their own placement
    // with their stretch, as the model they show now (a broken one shows its substitute, a gone
    // one is not here).
    let drawn = world
        .alive_items()
        .filter(|_| pickups)
        .map(|i| {
            let path = i.model_path.as_deref().map(Cow::Borrowed);
            (path, i.drawn_transform(), i.entity)
        })
        .chain(
            world
                .alive_props()
                // A swung platform is drawn in parts, below.
                .filter(|p| p.swung_part().is_none())
                .map(|p| (p.model_key(), p.drawn_transform(), p.entity)),
        );
    // T09-020d: the diamond hands of `4_4_bossarena`, their crystals and the beams between them.
    let hands = world.diamond_models();
    let drawn = drawn.chain(
        hands
            .iter()
            .map(|(entity, model, transform)| (Some(Cow::Borrowed(*model)), *transform, *entity)),
    );
    for (model_path, transform, entity) in drawn {
        report.total += 1;
        let Some(model_path) = model_path.map(Cow::into_owned) else {
            continue;
        };
        groups
            .entry(model_path.clone())
            .or_default()
            .push(vis.group_of(world, entity, &transform));
        instances
            .entry(model_path.clone())
            .or_insert_with(|| {
                order.push(model_path.clone());
                Vec::new()
            })
            .push(transform);
        entities.entry(model_path).or_default().push(entity);
    }

    let items: BTreeSet<EntityId> = world.alive_items().map(|i| i.entity).collect();
    let mut parts = Parts::default();
    let mut resolved = BTreeSet::new();
    let mut item_groups = BTreeMap::new();
    let mut turning = Vec::new();
    for model_path in &order {
        let models = cache.get_or_load(renderer, vfs, model_path);
        if models.is_empty() {
            continue;
        }
        let mut turns_any = false;
        for model in models {
            // T09-273: an item on a turning wrapper is drawn each frame; a prop of the same model
            // is not.
            let (still, still_groups): (Vec<Mat4>, Vec<Option<usize>>) = entities[model_path]
                .iter()
                .zip(&instances[model_path])
                .zip(&groups[model_path])
                // T09-902: one that plays a clip is drawn from the pool, not here.
                .filter(|((entity, _), _)| {
                    (model.motion.is_none() && model.alive.is_none()) || !items.contains(entity)
                })
                .map(|((_, transform), group)| (*transform, *group))
                .unzip();
            turns_any |= still.len() < instances[model_path].len();
            if !still.is_empty() {
                parts.push_in(model, &still, &still_groups);
            }
        }
        if turns_any {
            let turns = entities[model_path]
                .iter()
                .copied()
                .zip(instances[model_path].iter().copied())
                .filter(|(entity, _)| items.contains(entity))
                .collect();
            turning.push((model_path.clone(), turns));
        }
        resolved.extend(entities[model_path].iter().copied());
        // The items that are in a vis group (T04-145), for what is drawn each frame and cannot go by its matrix.
        item_groups.extend(
            entities[model_path]
                .iter()
                .zip(&groups[model_path])
                .filter(|(entity, _)| items.contains(entity))
                .filter_map(|(entity, group)| Some((*entity, (*group)?))),
        );
        report.resolved += entities[model_path].len();
    }
    for prop in world.alive_props() {
        let (Some((bone, swung)), Some(model_path)) = (prop.swung_part(), &prop.model_path) else {
            continue;
        };
        report.total += 1;
        if let Some([rest, moving]) = cache.get_or_load_parted(renderer, vfs, model_path, bone) {
            parts.push(rest, &[prop.drawn_transform()]);
            parts.push(moving, &[swung]);
        } else {
            let models = cache.get_or_load(renderer, vfs, model_path);
            if models.is_empty() {
                continue;
            }
            for model in models {
                parts.push(model, &[prop.drawn_transform()]);
            }
        }
        resolved.insert(prop.entity);
        report.resolved += 1;
    }
    // T04-145: what stands in a group is judged by the renderer, from the next batches on.
    renderer.add_vis_placements(&parts.vis);
    let draws = ItemDraws {
        resolved,
        turning,
        glass: parts.glass,
        groups: item_groups,
    };
    (parts.solid, draws, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty cache resolves nothing — no `Renderer` is needed for this part of the module
    /// (`GameplayWorld::alive_items` alone decides whether `rebuild` would ever call one). The
    /// full `rebuild`, which does need a real `Renderer`, is exercised by `ss2-app`'s own
    /// data-gated smoke test (`crate::level_session`'s own real-install test, alongside the
    /// puppet one).
    #[test]
    fn an_empty_cache_resolves_nothing() {
        let cache = ItemModelCache::new();
        assert!(cache.models.is_empty());
    }

    /// Data-gated, headless: the props of `dm_metropolis` whose models the level stores itself
    /// are all drawn (T09-154). Skips without `SS2_DATA_DIR` or a GPU adapter.
    #[test]
    fn the_props_of_models_stored_in_the_world_are_drawn() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels.iter().find(|l| l.id == "dm_metropolis").unwrap();
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        let mut cache = ItemModelCache::new();
        cache.load_in_world(
            &mut renderer,
            &vfs,
            &level.wld,
            &world.in_world_prop_models(),
        );
        let stored: Vec<_> = world
            .alive_props()
            .filter(|p| p.model_path.is_none())
            .collect();
        let drawn = stored
            .iter()
            .filter(|p| p.model_key().is_some_and(|k| cache.bounds_of(&k).is_some()))
            .count();
        // Props, those whose model gives them health, those with a death spawner.
        eprintln!("census: {:?}", world.prop_census());
        eprintln!(
            "{drawn} of {} props of models stored in the world",
            stored.len()
        );
        assert!(drawn >= 14, "{drawn}");
        assert_eq!(drawn, stored.len());
    }

    /// Data-gated: every one of `2_3_branchester`'s recognised items whose wrapper `.mdl` has no
    /// mesh of its own resolves to its visible attachment children instead (module docs, "the
    /// wrapper and its attachments") — checked against the real retail data, not assumed.
    #[test]
    fn branchester_s_item_wrappers_resolve_a_prop_model() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels.iter().find(|l| l.id == "2_3_branchester").unwrap();
        let wld_bytes = vfs.read(&level.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&wld_bytes).unwrap();

        let total = world.item_count();
        let resolved = world
            .alive_items()
            .filter_map(|i| i.model_path.as_deref())
            .filter(|p| !resolve_prop_models(&vfs, p).is_empty())
            .count();
        eprintln!("2_3_branchester: {resolved}/{total} item wrappers resolve a prop model");
        assert!(total > 0, "the level has no recognised items at all");
        assert_eq!(
            resolved, total,
            "every recognised item's own wrapper should resolve a prop model"
        );
    }

    /// Data-gated: the armour pickups are put together out of attached models, some of them
    /// inside others, and the biggest one's own model has no mesh at all.
    #[test]
    fn an_armor_pickup_shows_every_model_attached_to_it() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let shown = |wrapper: &str| {
            let path = format!("Content/SeriousSam2/Models/Items/Armor/{wrapper}.mdl");
            resolve_prop_models(&vfs, &path)
        };
        let names = |pieces: &[PropModel]| -> Vec<String> {
            let name = |p: &PropModel| p.path.rsplit('/').next().unwrap().to_string();
            pieces.iter().map(name).collect()
        };
        let biggest = shown("ExtraLarge_Item");
        assert_eq!(
            names(&biggest),
            ["Large.mdl", "ExtraSmall.mdl", "Medium.mdl", "Small.mdl"]
        );
        assert_eq!(
            names(&shown("Large_Item")),
            ["Large.mdl", "ExtraSmall.mdl", "Medium.mdl"]
        );
        assert_eq!(
            names(&shown("Super_Item")),
            ["Super.mdl", "Large.mdl", "ExtraSmall.mdl", "Medium.mdl"]
        );
        // All of them turn, a piece inside another with it: it stays where it is on it.
        let (outer, inner) = (&biggest[0], &biggest[1]);
        let (Some(outer_motion), Some(inner_motion)) = (&outer.motion, &inner.motion) else {
            panic!("the armour turns");
        };
        let on_it = outer.local_offset.inverse() * inner.local_offset;
        let later = outer_motion.at(1.0).inverse() * inner_motion.at(1.0);
        assert!(later.abs_diff_eq(on_it, 1e-4), "{later} {on_it}");
    }

    /// Data-gated (T04-063): a weapon pickup draws every visible model on it, not the first only: the Uzi's
    /// pickup holds two Uzis, side by side, and the biggest armour's own model (a render mesh with no level of
    /// detail for the PC) is drawn through the models attached to it.
    #[test]
    fn a_pickup_with_several_children_draws_each_of_them() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let shown =
            |path: &str| resolve_prop_models(&vfs, &format!("Content/SeriousSam2/Models/{path}"));
        let uzis = shown("Weapons/Uzi/Uzi_Item.mdl");
        assert_eq!(uzis.len(), 2, "both Uzis");
        assert_eq!(uzis[0].path, uzis[1].path);
        assert!(
            !uzis[0].local_offset.abs_diff_eq(uzis[1].local_offset, 1e-4),
            "side by side, not one on the other"
        );
        // The armour and the gloves of the super pickup, and the biggest armour without a model of its own.
        let super_item = shown("Items/Armor/Super_Item.mdl");
        assert!(super_item.iter().any(|p| p.path.ends_with("/Super.mdl")));
        assert!(super_item.iter().any(|p| p.path.ends_with("/Large.mdl")));
        let extra_large = shown("Items/Armor/ExtraLarge.mdl");
        assert!(
            extra_large.len() >= 2,
            "no level of detail of its own: drawn through what is attached to it"
        );
    }

    /// A model of one triangle part with the given corners.
    fn triangle(corners: [[f32; 3]; 3]) -> ModelData {
        use ss2_render_api::scene_data::{MeshData, MeshVertex};
        let vertices = corners
            .iter()
            .map(|&position| MeshVertex {
                position,
                normal: [0.0, 1.0, 0.0],
                uv: [0.0; 2],
            })
            .collect();
        ModelData {
            lods: Default::default(),
            cull: None,
            fade_distance: 0.0,
            name: "triangle".into(),
            parts: vec![ss2_world::scene::ModelPart {
                mesh: MeshData {
                    vertices,
                    indices: vec![0, 1, 2],
                    lightmap_uvs: None,
                    tangents: None,
                },
                material: 0,
                mask_uvs: None,
                third_uvs: None,
            }],
            collision: None,
        }
    }

    #[test]
    fn a_model_s_box_is_that_of_its_meshes_placed_by_its_slot() {
        let model = triangle([[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 3.0]]);
        let there =
            placed_bounds(&model, Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0))).unwrap();
        assert_eq!(there.min, Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(there.max, Vec3::new(12.0, 1.0, 3.0));
        let nothing = ModelData {
            lods: Default::default(),
            cull: None,
            fade_distance: 0.0,
            parts: Vec::new(),
            ..model
        };
        assert!(placed_bounds(&nothing, Mat4::IDENTITY).is_none());
    }

    #[test]
    fn what_a_wrapper_shows_has_one_box_round_all_its_models() {
        let item = |bounds: Option<Aabb>| ItemModel {
            model: triangle([[0.0; 3]; 3]),
            meshes: Vec::new(),
            glass: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            local_offset: Mat4::IDENTITY,
            motion: None,
            bounds,
            alive: None,
        };
        let mut cache = ItemModelCache::new();
        cache.models.insert(
            "wrapper.mdl".into(),
            vec![
                item(Some(Aabb::new(
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(1.0, 1.0, 1.0),
                ))),
                item(None),
                item(Some(Aabb::new(
                    Vec3::new(-2.0, 0.5, 0.0),
                    Vec3::new(0.5, 3.0, 0.5),
                ))),
            ],
        );
        cache.models.insert("empty.mdl".into(), Vec::new());
        let all = cache.bounds_of("wrapper.mdl").unwrap();
        assert_eq!(all.min, Vec3::new(-2.0, 0.0, 0.0));
        assert_eq!(all.max, Vec3::new(1.0, 3.0, 1.0));
        assert!(
            cache.bounds_of("empty.mdl").is_none(),
            "nothing drawn, no box"
        );
        assert!(cache.bounds_of("never_loaded.mdl").is_none());
    }

    #[test]
    fn an_empty_world_s_report_is_all_zero() {
        let world = GameplayWorld::new();
        assert_eq!(world.item_count(), 0);
        let report = ItemModelReport::default();
        assert_eq!(report.total, 0);
        assert_eq!(report.resolved, 0);
    }
}
