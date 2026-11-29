//! Binding a spawned puppet's real model (roadmap T09-040, split off T09-001): resolve a
//! puppet's own `.ep` parameters file (`en_pppPuppetParams`/`ep_pppPuppetParams`,
//! `ss2_game::entities::PuppetRuntime::params_path`) to the `.mdl` its
//! `SPuppetBodyParams.pbp_pmcModel` names, load it standalone the way a weapon's own view-model
//! does (T04-049, `ss2_world::load::load_standalone_model`), upload it as a skinned mesh posed by
//! its idle animation (`SkinnedModelData::default_player`), and draw it at the puppet's own world
//! transform — appended, after the level's own animated placements, to the renderer's one
//! skinned-draw pool (`crate::level_session::WorldUpload::base_skinned`; `Renderer::set_skinned`
//! replaces that whole pool, so every rebuild here resends the level's own part unchanged
//! alongside this module's).
//!
//! **Puppets only, by the task's own priority** ("puppets first, since they are what the player
//! shoots"): a static model's own model-configuration object (`CStaticModelEntity`'s `.6` member,
//! `Ptr<CModelConfiguration>`) is already drawn by the level loader's own static batches
//! (T04-049, `ss2_world::load::scene_of_world`) — nothing here touches it, and nothing needs to:
//! there is no debug box standing in for a static model to begin with.
//!
//! **Resolving the model** (`docs/re/ep.md`, `docs/re/puppet-record-members.md` section 2's own
//! position table; the position convention is the member-order rule `ss2_game::weapon_data`'s own
//! module docs already use for weapons — a member's position among its *declaring* class's own
//! members, not a literal name, even where the data happens to name it): a puppet's `.ep` root
//! object (`SLeggedPuppetParams`, `SAircraftPuppetParams`, `STurretPuppetParams`, ...; every one
//! derives from `SPuppetParams`) stores `SPuppetBodyParams` at position 1 of `SPuppetParams`'s own
//! 18 declared members (`SPuppetParams.2` in `ep-schema.md`'s 1-based display), and the model
//! itself (`pbp_pmcModel`, a `Ptr<CModelConfiguration>` the `.ep` loader already resolves to a
//! plain file path, exactly like a weapon's own `bwp_pmcModel`) at position 1 of
//! `SPuppetBodyParams`'s own 16 ([`resolve_model_path`]).
//!
//! **One GPU upload per distinct `.ep` file** ([`PuppetModelCache`]): many puppets share one kind
//! (and so one `.ep` file, one model); a file this module could not resolve or load is cached as
//! `None` too, so it is not retried every rebuild — [`ss2_game::debug_viz::draw_puppets`] keeps
//! drawing its debug box for exactly those.
//!
//! **No AI exists yet** (`ss2_game::entities` module docs): a puppet's `model_transform` is fixed
//! at spawn, so this module never re-poses it; only the idle animation still plays, sampled fresh
//! every frame ([`pose`]) the same way a weapon's own view-model idle plays
//! (`crate::viewmodel::pose`). A puppet's death removes its draws the next time [`rebuild`] runs
//! (`ss2_game::entities::GameplayWorld::sync_deaths` already destroys the entity; this module only
//! has to notice it is no longer among [`ss2_game::entities::GameplayWorld::alive_puppets`]).

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_game::entities::GameplayWorld;
use ss2_game::weapon_data::nth_member;
use ss2_render::{Renderer, SkinnedDraw, SkinnedMeshHandle, TextureHandle};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::{MaterialData, TextureData};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};
use ss2_world::scene::SkinnedModelData;

use crate::level_session::alpha_cutoff;

/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own 18 declared members (module docs;
/// `ep-schema.md`'s `SPuppetParams.2`).
const BODY_PARAMS_POS: usize = 1;
/// Position of `pbp_pmcModel` among `SPuppetBodyParams`'s own 16 declared members (module docs;
/// `ep-schema.md`'s `SPuppetBodyParams.pbp_pmcModel`).
const MODEL_POS: usize = 1;

/// Read puppet parameters file `path`'s own visual model path (module docs). `None` when the file
/// cannot be read or parsed, or either position is missing or not the expected shape (an
/// `SPuppetParams`-derived root with no body record, or a body record with no model) — a puppet
/// whose `.ep` file this module cannot make sense of simply gets no model, not an error that
/// would stop the rest of the level's puppets from resolving theirs.
///
/// # Errors
/// Never: failure is folded into `None` (module docs).
pub(crate) fn resolve_model_path(vfs: &dyn Vfs, path: &VfsPath) -> Option<String> {
    let bytes = vfs.read(path).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    let body = nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)?.as_object()?;
    nth_member(body, "SPuppetBodyParams", MODEL_POS)
        .and_then(ParamValue::as_file)
        .map(str::to_string)
}

/// One puppet model, uploaded once and shared by every puppet whose `.ep` file names it (module
/// docs): its skinned mesh parts and the textures/materials they draw with.
struct PuppetModel {
    skinned: SkinnedModelData,
    meshes: Vec<SkinnedMeshHandle>,
    textures: Vec<TextureHandle>,
    materials: Vec<MaterialData>,
}

/// Load and upload the model at `model_path` (module docs: the same build T04-049's weapon
/// view-model uses, `load_standalone_model`). `None` (with a logged reason) when it cannot be
/// read, has no animated build to pose with an idle player, or a mesh/texture upload fails.
fn load_and_upload(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    model_path: &str,
) -> Option<PuppetModel> {
    let path = match VfsPath::new(model_path) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "puppet model: bad path");
            return None;
        }
    };
    let built = match load_standalone_model(vfs, &path, &LoadOptions::default()) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "puppet model not loaded");
            return None;
        }
    };
    for line in &built.skipped {
        tracing::debug!(model = model_path, "skipped: {line}");
    }
    let Some(skinned) = built.skinned else {
        tracing::warn!(
            model = model_path,
            "the model has no animated build, so no idle pose (not drawn; the debug box stays)"
        );
        return None;
    };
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
                    tracing::warn!(model = model_path, error = %e, "puppet texture not uploaded");
                    return None;
                }
            },
        };
        textures.push(handle);
    }
    let mut meshes = Vec::with_capacity(skinned.parts.len());
    for part in &skinned.parts {
        match renderer.create_skinned_mesh(&part.mesh) {
            Ok(h) => meshes.push(h),
            Err(e) => {
                tracing::warn!(model = model_path, error = %e, "puppet mesh not uploaded");
                return None;
            }
        }
    }
    Some(PuppetModel {
        skinned,
        meshes,
        textures,
        materials: built.materials,
    })
}

/// Resolved/uploaded puppet models, keyed by the puppet's own `.ep` path (module docs): shared by
/// every puppet that names the same file; `None` is cached too for a file this module could not
/// resolve or load, so it is not retried every [`rebuild`].
#[derive(Default)]
pub(crate) struct PuppetModelCache {
    models: BTreeMap<String, Option<PuppetModel>>,
}

impl PuppetModelCache {
    /// An empty cache (T09-040: built fresh whenever the renderer's world is rebuilt — a device
    /// rebuild drops every mesh/texture handle this cache holds).
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The model `ep_path` names, loading and uploading it the first time this `ep_path` is seen
    /// (module docs); borrows `self` immutably afterwards since the cache already has the answer.
    fn get_or_load(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        ep_path: &str,
    ) -> Option<&PuppetModel> {
        if !self.models.contains_key(ep_path) {
            let model = match VfsPath::new(ep_path) {
                Ok(path) => resolve_model_path(vfs, &path)
                    .and_then(|model_path| load_and_upload(renderer, vfs, &model_path)),
                Err(e) => {
                    tracing::warn!(ep_path, error = %e, "puppet params: bad path");
                    None
                }
            };
            self.models.insert(ep_path.to_string(), model);
        }
        self.models.get(ep_path).and_then(Option::as_ref)
    }
}

/// Where one puppet's own skinned draws sit in the renderer's one skinned pool (module docs):
/// appended after the level's own [`crate::level_session::WorldUpload::base_skinned`].
struct Slot {
    first: usize,
    parts: usize,
    ep_path: String,
}

/// What is drawn for every spawned puppet with a resolved model, this build (module docs):
/// [`rebuild`] replaces the whole set (there is no later spawn to add to, only death to drop);
/// [`pose`] re-poses every slot's idle animation every frame without re-uploading anything.
#[derive(Default)]
pub(crate) struct PuppetDraws {
    slots: BTreeMap<EntityId, Slot>,
}

impl PuppetDraws {
    /// Whether `id` is one of the puppets this build drew with a real model — for
    /// `ss2_game::debug_viz::draw_puppets`'s own `has_model` argument, so its debug box is the
    /// fallback for exactly the rest.
    pub(crate) fn has_model(&self, id: EntityId) -> bool {
        self.slots.contains_key(&id)
    }
}

/// How many of a level's puppets [`rebuild`] drew with a real model, for the caller to log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PuppetModelReport {
    /// Puppets alive when this build ran.
    pub(crate) total: usize,
    /// Of those, drawn with a real model (the rest fall back to the debug box).
    pub(crate) resolved: usize,
}

/// Append one [`PuppetModel`]'s own skinned draws, at `transform`, to `draws`; returns how many
/// parts were pushed (the model's own part count), for [`Slot::parts`].
fn push_draws(draws: &mut Vec<SkinnedDraw>, model: &PuppetModel, transform: Mat4) -> usize {
    let palette = model
        .skinned
        .palette_of(&model.skinned.default_player(), 0.0);
    let bounds = model
        .skinned
        .culling_bounds()
        .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO));
    let mut pushed = 0;
    for (part, mesh) in model.skinned.parts.iter().zip(&model.meshes) {
        let material = model.materials[part.material as usize];
        draws.push(SkinnedDraw {
            mesh: *mesh,
            texture: material.base_texture.map(|t| model.textures[t as usize]),
            tint: material.base_color,
            alpha_cutoff: alpha_cutoff(&material),
            transform,
            palette: palette.clone(),
            bounds,
            lightmap: None,
        });
        pushed += 1;
    }
    pushed
}

/// Resolve and draw every living puppet's own model (module docs): `base_skinned` (the level's own
/// animated placements, [`crate::level_session::WorldUpload::base_skinned`]) plus one skinned
/// draw per part of every puppet [`PuppetModelCache::get_or_load`] resolves a model for, in
/// `world`'s own puppet order. Called once right after a level (or a GPU device rebuild) comes up,
/// and again every time a puppet with a resolved model dies (the caller notices by
/// `GameplayWorld::puppet_count()` changing) — never on a frame where nothing changed, since the
/// whole pool would otherwise be resent for nothing.
///
/// # Errors
/// Never: a model this module cannot resolve or load just falls back to the debug box (module
/// docs); the draws are still returned so the caller can `Renderer::set_skinned` them.
pub(crate) fn rebuild(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    world: &GameplayWorld,
    cache: &mut PuppetModelCache,
    base_skinned: &[SkinnedDraw],
) -> (Vec<SkinnedDraw>, PuppetDraws, PuppetModelReport) {
    let mut draws = base_skinned.to_vec();
    let mut slots = BTreeMap::new();
    let mut report = PuppetModelReport::default();
    for puppet in world.alive_puppets() {
        report.total += 1;
        let Some(ep_path) = &puppet.params_path else {
            continue;
        };
        let Some(model) = cache.get_or_load(renderer, vfs, ep_path) else {
            continue;
        };
        let first = draws.len();
        let parts = push_draws(&mut draws, model, puppet.model_transform);
        slots.insert(
            puppet.entity,
            Slot {
                first,
                parts,
                ep_path: ep_path.clone(),
            },
        );
        report.resolved += 1;
    }
    (draws, PuppetDraws { slots }, report)
}

/// Re-pose every puppet draw's idle animation at `time` seconds (module docs: the same per-
/// instance `Renderer::set_bone_palette` pattern `crate::level_session::pose_skinned` uses for the
/// level's own animated placements). Nothing happens for a slot whose model fell out of `cache`
/// (should not happen: `cache` is never cleared without also rebuilding `draws`).
///
/// # Errors
/// When the renderer refuses a palette (an instance index `rebuild` itself just set up, so this
/// would mean a GPU-side mismatch).
pub(crate) fn pose(
    renderer: &mut Renderer,
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    time: f32,
) -> Result<(), String> {
    for slot in draws.slots.values() {
        let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
            continue;
        };
        let palette = model
            .skinned
            .palette_of(&model.skinned.default_player(), time);
        for i in 0..slot.parts {
            renderer
                .set_bone_palette(slot.first + i, &palette)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
    use ss2_vfs::MemoryVfs;

    /// A minimal `SLeggedPuppetParams`-shaped file, structured exactly like
    /// `ss2_game::viewmodel`'s own weapon `.ep` fixture (`crates/ss2-app/src/viewmodel.rs`
    /// `weapon_ep_files`): a `CResourceFile` whose `rf_crsShared` holds the one root object
    /// (`SLeggedPuppetParams` deriving from `SPuppetParams` deriving from `CEntityParams`).
    /// `SPuppetParams.2` (position 1, this module's own `BODY_PARAMS_POS`) is an embedded
    /// `SPuppetBodyParams` whose `pbp_pmcModel` (position 1, `MODEL_POS`) is a pointer to the
    /// external object that names `model_path`.
    fn puppet_ep_file(model_path: &str) -> Vec<u8> {
        let mut b = MetaBuilder::new();
        let model = b.file_ref(model_path, 0x4_0000);
        b.external_type(100, "CModelConfiguration");
        b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
        b.type_block(TypeBlock::pointer(1, "CModelConfiguration*", 100));
        // `SPuppetBodyParams`: position 0 a filler member ("10"), position 1 the model.
        b.type_block(TypeBlock::class(
            2,
            "SPuppetBodyParams",
            1,
            5,
            None,
            &[("10", 0), ("pbp_pmcModel", 1)],
        ));
        b.type_block(TypeBlock::short(3, "CDynamicContainer<CResource>", 0, 8, 4));
        b.type_block(TypeBlock::class(4, "CResource", 4, 5, None, &[("1", 0)]));
        b.type_block(TypeBlock::class(
            5,
            "CResourceFile",
            3,
            5,
            None,
            &[("rf_crsShared", 3)],
        ));
        b.type_block(TypeBlock::class(6, "CEntityParams", 1, 5, None, &[]));
        // `SPuppetParams`: position 0 a filler member ("1"), position 1 the body record.
        b.type_block(TypeBlock::class(
            7,
            "SPuppetParams",
            1,
            5,
            Some(6),
            &[("1", 0), ("2", 2)],
        ));
        b.type_block(TypeBlock::class(
            8,
            "SLeggedPuppetParams",
            1,
            5,
            Some(7),
            &[],
        ));
        b.external_object(5, model, 1, 100);
        b.object(0, 5, ObjectBytes::new().dynamic_container(&[1]).finish());
        b.object(
            1,
            8,
            ObjectBytes::new()
                .i32(0) // SPuppetParams.1, a filler
                .i32(0) // SPuppetBodyParams.10, a filler
                .object_ref(Some(5)) // pbp_pmcModel -> the external model object
                .finish(),
        );
        b.build().unwrap()
    }

    #[test]
    fn a_puppet_s_model_path_is_resolved_from_its_ep_file() {
        let vfs = MemoryVfs::from_files([(
            "content/serioussam2/databases/puppets/enemies/kleer.ep",
            puppet_ep_file("Content/SeriousSam2/Models/Enemies/Kleer/Kleer.mdl").as_slice(),
        )])
        .unwrap();
        let path = VfsPath::new("content/serioussam2/databases/puppets/enemies/kleer.ep").unwrap();
        let resolved = resolve_model_path(&vfs, &path);
        assert_eq!(
            resolved.as_deref(),
            Some("Content/SeriousSam2/Models/Enemies/Kleer/Kleer.mdl")
        );
    }

    #[test]
    fn a_missing_or_unparseable_file_resolves_to_no_model_not_an_error() {
        let vfs = MemoryVfs::from_files([]).unwrap();
        let path =
            VfsPath::new("content/serioussam2/databases/puppets/enemies/missing.ep").unwrap();
        assert_eq!(resolve_model_path(&vfs, &path), None);
    }

    /// Data-gated: most of real `2_3_branchester`'s puppets resolve a model path from their own
    /// `.ep` file (no GPU needed — [`resolve_model_path`] alone, the VFS-only half of
    /// [`rebuild`]). Skips cleanly without `SS2_DATA_DIR`.
    #[test]
    fn most_of_branchester_s_puppets_resolve_a_model_path() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels
            .iter()
            .find(|l| l.id == "2_3_branchester")
            .expect("2_3_branchester is in the retail install");
        let wld_bytes = vfs.read(&level.wld).unwrap();
        let mut world = ss2_game::entities::GameplayWorld::new();
        world.spawn_level(&wld_bytes).unwrap();
        let total = world.puppet_count();
        let resolved = world
            .alive_puppets()
            .filter(|p| {
                p.params_path
                    .as_deref()
                    .and_then(|s| VfsPath::new(s).ok())
                    .and_then(|path| resolve_model_path(&vfs, &path))
                    .is_some()
            })
            .count();
        eprintln!("2_3_branchester: {resolved}/{total} puppets resolve a model path");
        assert!(total > 0, "the level has no puppets at all");
        assert!(
            resolved * 2 >= total,
            "most of {total} puppets should resolve a model path, only {resolved} did"
        );
    }
}
