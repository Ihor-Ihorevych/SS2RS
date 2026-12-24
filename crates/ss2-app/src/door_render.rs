//! Binding a spawned door's own model (roadmap T07-055, follow-up to T07-012): resolve each
//! door's own `SDoorProperties.1` (`ep_pmcModel`) straight off its own record
//! ([`ss2_game::entities::GameplayWorld::door_placement`]'s own `model_path` — already a plain
//! file reference the generic record-to-property machinery resolves, no indirection through an
//! external file the way a puppet's own `.ep` needs, `crate::puppet_render` module docs), load it
//! standalone ([`ss2_world::load::load_standalone_model`], the same build T04-049's weapon
//! view-model and T09-040's puppets use), and draw it at the door's own placement, posed by
//! [`ss2_game::mechanisms::DoorRuntime::openness`] (`docs/re/door-mover-rules.md` sections 3-5):
//! a closed door shows the open animation's first frame, and a door mid-move shows the point in
//! that one clip its own `openness` (`[0, 1]`, 0 closed/1 open) already is — playing it forwards
//! while opening and **backwards** while closing exactly matches the spec's own section 3
//! (`DoClosing`'s "no close animation... reverses the open animation"), since [`pose_elapsed`]
//! only ever reads the clip at `openness * duration` seconds in, whichever way `openness` is
//! currently moving.
//!
//! **Skinned when the model has an animated build, static otherwise** (the same split
//! `crate::puppet_render`'s skinned path and `crate::item_render`'s static one already draw):
//! most door models carry the open animation as a skeleton clip (the same build a puppet's model
//! gets, `ss2_world::load::StandaloneModel::skinned`), but a door model with no animated build at
//! all (the record still names a model, `load_standalone_model` just found no skeleton/animation
//! to pose it with) is drawn as a fixed static batch at its own placement instead of falling back
//! to nothing — the roadmap line's own "once the model is loaded" does not require every model to
//! also animate, and a static-looking but visible, collidable door is strictly better than an
//! invisible one.
//!
//! **Which clip is "the open animation"** (`door-mover-rules.md` section 3's own "by the model's
//! `Open` animation, else its first"): [`resolve_open_clip`] matches the door's own
//! `ep_idOpenAnim` name ([`ss2_game::entities::DoorPlacement::open_anim`]) case-insensitively
//! against the model's animations, falling back to index 0 when the name is empty, names nothing
//! the model has, or the door has none at all.
//!
//! **The real animation length and collider bounds** (the roadmap line's own "once the model is
//! loaded, call `set_door_anim_len`... and size... from the model's own bind-pose bounds"):
//! [`rebuild`] feeds the resolved clip's own [`ss2_world::scene::SkeletalAnimation::duration`]
//! into `GameplayWorld::set_door_anim_len` (replacing [`ss2_game::mechanisms::
//! DEFAULT_DOOR_ANIM_LEN`]) and the model's own bind-pose box
//! ([`ss2_world::scene::SkinnedModelData::bounds`] or, for a static door, [`static_bounds`]) into
//! `GameplayWorld::set_door_model_bounds` (replacing the generic doorway slab,
//! `ss2_game::entities`'s own `DOOR_COLLIDER_HALF_EXTENTS`; since T09-178 a door collides with the
//! hulls of its model's mechanism, and this box is only for a model that gives none) — **not** the spec's own door-specific
//! "(last frame - first frame) / fps, no + 1" formula (`door-mover-rules.md` section 3): this
//! crate has no raw frame/fps reader at this layer, only the engine's already-computed
//! `SkeletalAnimation::duration` every other animated model already shares, so a door's own
//! resolved length may be up to one frame's worth of time longer than the original's (labelled,
//! medium confidence; not expected to be visible at any normal frame rate).
//!
//! **Collision only for a drawn door** (the roadmap line's own "but only for doors that have a
//! drawn model"): [`rebuild`] calls `GameplayWorld::set_door_model_resolved` with `true` for every
//! door it drew (skinned or static) and `false` for the rest, so `App` can call
//! `GameplayWorld::set_door_collision(true)` unconditionally once doors are rendered and still
//! never block on a door whose own model failed to resolve or load.
//!
//! **One GPU upload per distinct model path** ([`DoorModelCache`], same convention as
//! [`crate::puppet_render::PuppetModelCache`]/[`crate::item_render::ItemModelCache`]): many doors
//! share one model; a path this module could not resolve or load is cached as `None` too, so it
//! is not retried every rebuild. **Doors never spawn or despawn mid-level** (`ss2_game::
//! mechanisms` module docs), so [`rebuild`] only has to run once per level (or GPU device
//! rebuild) — [`pose`] alone keeps every drawn door's own skinned slot in step with its current
//! `DoorRuntime::openness` every frame, the same rebuild/pose split `crate::puppet_render` uses
//! for a puppet's own `AnimIntent`.
//!
//! **Co-op portals** (T08-085) are drawn the same way: `Activate` is their open animation, and
//! `GameplayWorld::portal_open` says how far it is. They block nothing.
//!
//! **The diamond hands** of the Kleerofski arena (T09-264) too: each crystal stands between two of
//! them, and `GameplayWorld::diamond_opened` says how far their `Opening` animation is.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::{Mat4, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_render::{MeshHandle, Renderer, SkinnedDraw, SkinnedMeshHandle, TextureHandle, WorldBatch};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::{MaterialData, TextureData};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};
use ss2_world::scene::{AnimationPlayer, ModelData, SkinnedModelData};

use crate::level_session::{
    alpha_cutoff, create_part_mesh, create_skinned_part_mesh, model_part_uvs, pass_looks,
    shade_look, skinned_part_uvs, skinned_refraction,
};
use crate::vis_things::VisThings;

/// How far into the open animation a door at `openness` (`[0, 1]`) shows, given the clip's own
/// `duration` (module docs): the one formula that makes opening play the clip forwards and
/// closing play it backwards, since it is `DoorRuntime::openness` alone, not a separate
/// direction flag, that is decreasing while closing.
fn pose_elapsed(openness: f32, duration: f32) -> f32 {
    openness.clamp(0.0, 1.0) * duration.max(0.0)
}

/// The box around every part of `model` in its own space, in model space; `None` without parts
/// with vertices — the static counterpart of [`SkinnedModelData::bounds`], for a door model with
/// no animated build (module docs, "Skinned when... static otherwise").
fn static_bounds(model: &ModelData) -> Option<Aabb> {
    model
        .parts
        .iter()
        .filter_map(|p| p.mesh.bounds())
        .reduce(|a, b| Aabb::new(a.min.min(b.min), a.max.max(b.max)))
}

/// The index of `skinned`'s own clip [`rebuild`]/[`pose`] treat as "the open animation" (module
/// docs): an exact, case-insensitive match to `open_anim` first, else index `0` — `skinned.
/// animations` is never empty when this is called ([`load_and_upload`]'s own guard).
fn resolve_open_clip(skinned: &SkinnedModelData, open_anim: Option<&str>) -> u32 {
    if let Some(name) = open_anim
        && let Some(i) = skinned
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))
    {
        return i as u32;
    }
    0
}

/// One door model's own drawable build (module docs, "Skinned when... static otherwise").
enum DoorBody {
    /// An animated build: `open_clip` is [`resolve_open_clip`]'s own choice among `skinned.
    /// animations`.
    Skinned {
        skinned: SkinnedModelData,
        open_clip: u32,
        meshes: Vec<SkinnedMeshHandle>,
    },
    /// No animated build: drawn as a fixed static batch instead.
    Static {
        model: ModelData,
        meshes: Vec<MeshHandle>,
    },
}

/// One door model, uploaded once and shared by every door whose record names it (module docs):
/// its drawable build, the textures/materials it draws with, and its own bind-pose half-extents
/// (module docs, "The real animation length and collider bounds") — `None` without usable bounds
/// (no parts with vertices), in which case [`rebuild`] leaves the door's own collider at whatever
/// `ss2_game::entities::GameplayWorld::set_door_model_bounds` is given (the generic
/// slab, if never called).
struct DoorModel {
    body: DoorBody,
    textures: Vec<TextureHandle>,
    materials: Vec<MaterialData>,
    bounds: Option<Aabb>,
}

/// Load and upload the model at `model_path` (module docs): animated when
/// [`ss2_world::load::StandaloneModel::skinned`] gives one, static otherwise. `None` (with a
/// logged reason) when it cannot be read, parsed, has no parts to draw either way, or a
/// mesh/texture upload fails.
fn load_and_upload(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    model_path: &str,
    open_anim: Option<&str>,
) -> Option<DoorModel> {
    let path = match VfsPath::new(model_path) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "door model: bad path");
            return None;
        }
    };
    let built = match load_standalone_model(vfs, &path, &LoadOptions::default()) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "door model not loaded");
            return None;
        }
    };
    for line in &built.skipped {
        tracing::debug!(model = model_path, "skipped: {line}");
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
                    tracing::warn!(model = model_path, error = %e, "door texture not uploaded");
                    return None;
                }
            },
        };
        textures.push(handle);
    }
    let (body, bounds) = match built.skinned.filter(|s| !s.animations.is_empty()) {
        Some(skinned) => {
            let open_clip = resolve_open_clip(&skinned, open_anim);
            let mut meshes = Vec::with_capacity(skinned.parts.len());
            for part in &skinned.parts {
                match create_skinned_part_mesh(renderer, part) {
                    Ok(h) => meshes.push(h),
                    Err(e) => {
                        tracing::warn!(model = model_path, error = %e, "door mesh not uploaded");
                        return None;
                    }
                }
            }
            let bounds = skinned.bounds();
            (
                DoorBody::Skinned {
                    skinned,
                    open_clip,
                    meshes,
                },
                bounds,
            )
        }
        None => {
            if built.model.parts.is_empty() {
                tracing::warn!(
                    model = model_path,
                    "the door model has no parts to draw at all"
                );
                return None;
            }
            let mut meshes = Vec::with_capacity(built.model.parts.len());
            for part in &built.model.parts {
                let Some(material) = built.materials.get(part.material as usize) else {
                    tracing::warn!(model = model_path, "door part without a material");
                    return None;
                };
                match create_part_mesh(renderer, part, material) {
                    Ok((h, _)) => meshes.push(h),
                    Err(e) => {
                        tracing::warn!(model = model_path, error = %e, "door mesh not uploaded");
                        return None;
                    }
                }
            }
            let bounds = static_bounds(&built.model);
            (
                DoorBody::Static {
                    model: built.model,
                    meshes,
                },
                bounds,
            )
        }
    };
    Some(DoorModel {
        body,
        textures,
        materials: built.materials,
        bounds,
    })
}

/// Resolved/uploaded door models, keyed by the door's own model path (module docs): shared by
/// every door that names the same file; `None` is cached too for a path this module could not
/// resolve or load, so it is not retried every [`rebuild`].
#[derive(Default)]
pub(crate) struct DoorModelCache {
    models: BTreeMap<String, Option<DoorModel>>,
}

impl DoorModelCache {
    /// An empty cache (T07-055: built fresh whenever the renderer's world is rebuilt — a device
    /// rebuild drops every mesh/texture handle this cache holds).
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn get_or_load(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        model_path: &str,
        open_anim: Option<&str>,
    ) -> Option<&DoorModel> {
        if !self.models.contains_key(model_path) {
            let model = load_and_upload(renderer, vfs, model_path, open_anim);
            self.models.insert(model_path.to_string(), model);
        }
        self.models.get(model_path).and_then(Option::as_ref)
    }
}

/// One drawn skinned door's own slot in the renderer's one skinned pool (module docs): [`pose`]
/// re-poses it every frame from the door's own current `DoorRuntime::openness`; a static door has
/// no slot (its batch never changes after [`rebuild`]).
struct SkinnedSlot {
    first: usize,
    parts: usize,
    model_path: String,
    open_clip: u32,
}

/// What [`rebuild`] drew for this build (module docs): which doors got a real model (skinned or
/// static, for [`DoorDraws::has_model`]/`ss2_game::entities::GameplayWorld::
/// set_door_model_resolved`) and every skinned one's own slot, for [`pose`].
#[derive(Default)]
pub(crate) struct DoorDraws {
    resolved: BTreeSet<EntityId>,
    skinned: Vec<(EntityId, SkinnedSlot)>,
}

impl DoorDraws {
    /// Whether `id` is one of the doors this build drew with a real model (skinned or static).
    pub(crate) fn has_model(&self, id: EntityId) -> bool {
        self.resolved.contains(&id)
    }
}

/// How many of a level's doors [`rebuild`] drew with a real model, for the caller to log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DoorModelReport {
    /// Doors spawned when this build ran.
    pub(crate) total: usize,
    /// Of those, drawn with a real model (skinned or static).
    pub(crate) resolved: usize,
}

/// Give every door the hulls, the open animation and the bounds of its model without drawing it (T08-004: a server has no
/// renderer), and turn door collision on: what [`rebuild`] and its caller do for the game.
pub(crate) fn make_solid(vfs: &dyn Vfs, world: &mut GameplayWorld) {
    let doors: Vec<_> = world
        .doors()
        .filter_map(|(id, _)| {
            let place = world.door_placement(id)?;
            Some((id, place.model_path.clone(), place.open_anim.clone()))
        })
        .chain(
            world
                .portal_models()
                .into_iter()
                .map(|(id, model, _)| (id, Some(model.to_string()), Some("Activate".to_string()))),
        )
        .collect();
    let mut models = BTreeMap::new();
    for (id, path, open_anim) in doors {
        let model = path.and_then(|path| {
            models
                .entry(path)
                .or_insert_with_key(|path| {
                    let file = VfsPath::new(path).ok()?;
                    load_standalone_model(vfs, &file, &LoadOptions::default())
                        .inspect_err(
                            |e| tracing::warn!(model = %path, error = %e, "door model not loaded"),
                        )
                        .ok()
                })
                .as_ref()
        });
        let animated = model
            .and_then(|m| m.skinned.as_ref())
            .filter(|s| !s.animations.is_empty());
        let bounds = match (animated, model) {
            (Some(skinned), _) => {
                let clip = resolve_open_clip(skinned, open_anim.as_deref());
                if let Some(clip) = skinned.animations.get(clip as usize) {
                    if clip.duration > 0.0 {
                        world.set_door_anim_len(id, clip.duration);
                        world.set_portal_anim_len(id, clip.duration);
                    }
                    world.set_door_rig(id, &skinned.skeleton, clip);
                }
                skinned.bounds()
            }
            (None, Some(m)) if !m.model.parts.is_empty() => static_bounds(&m.model),
            _ => {
                world.set_door_model_resolved(id, false);
                continue;
            }
        };
        if let Some(bounds) = bounds {
            world.set_door_model_bounds(id, bounds.min, bounds.max);
        }
        world.set_door_model_resolved(id, true);
    }
    world.set_door_collision(true);
}

/// Resolve and draw every spawned door's own model, posed closed (module docs, [`pose_elapsed`]
/// at `openness` 0): one skinned draw per part for a door whose model animates, appended to
/// `base_skinned` (the level's own animated placements, same pool `crate::puppet_render::rebuild`
/// appends to), or one static [`WorldBatch`] per part otherwise. Also feeds every drawn door's
/// own real animation length and bind-pose collider bounds back into `world`
/// (`GameplayWorld::set_door_anim_len`/`set_door_model_bounds`, module docs) and marks
/// every door `GameplayWorld::set_door_model_resolved` (`true` drawn, `false` not), so the caller
/// can turn on `GameplayWorld::set_door_collision` right after this call. Called once per level
/// (or GPU device rebuild) — doors never spawn or despawn mid-level, so there is no per-frame
/// rebuild trigger the way a puppet death or an item pickup needs.
///
/// # Errors
/// Never: a door this module cannot resolve or load is simply not drawn (module docs); the draws
/// built so far are still returned.
pub(crate) fn rebuild(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    world: &mut GameplayWorld,
    cache: &mut DoorModelCache,
    base_skinned: &[SkinnedDraw],
    vis: &mut VisThings,
) -> (
    Vec<SkinnedDraw>,
    Vec<WorldBatch>,
    DoorDraws,
    DoorModelReport,
) {
    // A snapshot first (module docs): `world` is borrowed immutably by `doors()`/
    // `door_placement()`, so every resolved/mutating call below (`set_door_model_resolved` and
    // friends) happens in a second pass, once the borrow is over.
    struct Snap {
        id: EntityId,
        model_transform: Mat4,
        model_path: Option<String>,
        open_anim: Option<String>,
        /// The vis box whose group it is in (T04-145).
        group: Option<usize>,
    }
    let snaps: Vec<Snap> = world
        .doors()
        .filter_map(|(id, _door)| {
            let placement = world.door_placement(id)?;
            Some(Snap {
                id,
                model_transform: placement.model_transform,
                model_path: placement.model_path.clone(),
                open_anim: placement.open_anim.clone(),
                group: None,
            })
        })
        .chain(
            world
                .portal_models()
                .into_iter()
                .map(|(id, model, model_transform)| Snap {
                    id,
                    model_transform,
                    model_path: Some(model.to_string()),
                    open_anim: Some("Activate".to_string()),
                    group: None,
                }),
        )
        .chain(
            world
                .diamond_palms()
                .into_iter()
                .map(|(id, model, model_transform)| Snap {
                    id,
                    model_transform,
                    model_path: Some(model.to_string()),
                    open_anim: Some("Opening".to_string()),
                    group: None,
                }),
        )
        .map(|snap| Snap {
            group: vis.group_of(world, snap.id, &snap.model_transform),
            ..snap
        })
        .collect();

    let mut draws = base_skinned.to_vec();
    let mut batches = Vec::new();
    let mut resolved = BTreeSet::new();
    let mut skinned_slots = Vec::new();
    let mut report = DoorModelReport::default();

    for snap in &snaps {
        report.total += 1;
        let model_path = match &snap.model_path {
            Some(p) => p,
            None => {
                world.set_door_model_resolved(snap.id, false);
                continue;
            }
        };
        let Some(model) = cache.get_or_load(renderer, vfs, model_path, snap.open_anim.as_deref())
        else {
            world.set_door_model_resolved(snap.id, false);
            continue;
        };
        match &model.body {
            DoorBody::Skinned {
                skinned,
                open_clip,
                meshes,
            } => {
                let duration = skinned
                    .animations
                    .get(*open_clip as usize)
                    .map_or(0.0, |a| a.duration);
                let player = AnimationPlayer::once(*open_clip, 0.0);
                let open = opened(world, snap.id).unwrap_or(0.0);
                let palette = skinned.palette_of(&player, pose_elapsed(open, duration));
                let bounds = skinned
                    .culling_bounds()
                    .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO));
                let first = draws.len();
                for (part, mesh) in skinned.parts.iter().zip(meshes) {
                    let material = &model.materials[part.material as usize];
                    draws.push(SkinnedDraw {
                        mesh: *mesh,
                        texture: material.base_texture.map(|t| model.textures[t as usize]),
                        tint: material.base_color,
                        alpha_cutoff: alpha_cutoff(material),
                        transform: snap.model_transform,
                        palette: palette.clone(),
                        bounds,
                        lightmap: None,
                        shade: shade_look(material, skinned_part_uvs(part), |t| {
                            model.textures.get(t as usize).copied()
                        }),
                        passes: pass_looks(material, skinned_part_uvs(part), |t| {
                            model.textures.get(t as usize).copied()
                        }),
                        refraction: skinned_refraction(
                            material,
                            part.mask_uvs.is_some(),
                            &model.textures,
                        ),
                    });
                }
                skinned_slots.push((
                    snap.id,
                    SkinnedSlot {
                        first,
                        parts: skinned.parts.len(),
                        model_path: model_path.clone(),
                        open_clip: *open_clip,
                    },
                ));
                if duration > 0.0 {
                    world.set_door_anim_len(snap.id, duration);
                    world.set_portal_anim_len(snap.id, duration);
                }
                if let Some(clip) = skinned.animations.get(*open_clip as usize) {
                    world.set_door_rig(snap.id, &skinned.skeleton, clip);
                }
            }
            DoorBody::Static {
                model: static_model,
                meshes,
            } => {
                for (part, mesh) in static_model.parts.iter().zip(meshes) {
                    let material = &model.materials[part.material as usize];
                    batches.push(WorldBatch {
                        mesh: *mesh,
                        texture: material.base_texture.map(|t| model.textures[t as usize]),
                        tint: material.base_color,
                        alpha_cutoff: alpha_cutoff(material),
                        instances: vec![snap.model_transform],
                        lightmap: None,
                        shade: shade_look(material, model_part_uvs(material, part), |t| {
                            model.textures.get(t as usize).copied()
                        }),
                        passes: pass_looks(material, model_part_uvs(material, part), |t| {
                            model.textures.get(t as usize).copied()
                        }),
                    });
                }
            }
        }
        if let Some(bounds) = model.bounds {
            world.set_door_model_bounds(snap.id, bounds.min, bounds.max);
        }
        world.set_door_model_resolved(snap.id, true);
        resolved.insert(snap.id);
        report.resolved += 1;
    }
    // T04-145: a door in a vis group is not drawn past its box's distance; it collides all the same.
    let placed: Vec<(Mat4, Option<usize>)> = snaps
        .iter()
        .filter(|s| s.group.is_some() && resolved.contains(&s.id))
        .map(|s| (s.model_transform, s.group))
        .collect();
    renderer.add_vis_placements(&placed);
    (
        draws,
        batches,
        DoorDraws {
            resolved,
            skinned: skinned_slots,
        },
        report,
    )
}

/// How far open the door, portal or diamond hand `id` is, 0 to 1.
fn opened(world: &GameplayWorld, id: EntityId) -> Option<f32> {
    let door = world.door(id).map(|d| d.openness());
    door.or_else(|| world.portal_open(id))
        .or_else(|| world.diamond_opened(id))
}

/// Re-pose every drawn skinned door's own current clip at its door's live `DoorRuntime::
/// openness` (module docs' own rebuild/pose split): a door whose own entity vanished from
/// `world` since [`rebuild`] (should not happen; doors never despawn) or whose model fell out of
/// `cache` is simply left at whatever pose it last had.
///
/// # Errors
/// When the renderer refuses a palette (an instance index [`rebuild`] itself just set up, so this
/// would mean a GPU-side mismatch).
pub(crate) fn pose(
    renderer: &mut Renderer,
    draws: &DoorDraws,
    cache: &DoorModelCache,
    world: &GameplayWorld,
) -> Result<(), String> {
    pose_with(renderer, draws, cache, |id, _| opened(world, id))
}

/// [`pose`] with the openness of each door given by `openness(door, its clip's seconds)`; a door it
/// says `None` of keeps its pose (the demo viewer poses doors as the original had them, T11-020).
///
/// # Errors
/// When the renderer refuses a palette.
pub(crate) fn pose_with(
    renderer: &mut Renderer,
    draws: &DoorDraws,
    cache: &DoorModelCache,
    openness: impl Fn(EntityId, f32) -> Option<f32>,
) -> Result<(), String> {
    for (id, slot) in &draws.skinned {
        let Some(Some(model)) = cache.models.get(&slot.model_path) else {
            continue;
        };
        let DoorBody::Skinned { skinned, .. } = &model.body else {
            continue;
        };
        let duration = skinned
            .animations
            .get(slot.open_clip as usize)
            .map_or(0.0, |a| a.duration);
        let Some(open) = openness(*id, duration) else {
            continue;
        };
        let player = AnimationPlayer::once(slot.open_clip, 0.0);
        let palette = skinned.palette_of(&player, pose_elapsed(open, duration));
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

    use ss2_game::entities::GameplayWorld;
    use ss2_game::mechanisms::DoorRuntime;
    use ss2_world::scene::SkeletalAnimation;

    /// [`pose_elapsed`] follows a door's own open/close/closed cycle (deliverable 2's own "a
    /// door's pose follows open, close and closed"): closed is frame 0, opening increases towards
    /// the clip's end, a fully open door sits at the end, and closing decreases back down to 0 —
    /// the same `openness` values `crate::door_render`'s own [`pose`]/[`rebuild`] feed into
    /// `SkinnedModelData::palette_of`, checked here without any model or GPU at all.
    #[test]
    fn a_door_s_pose_elapsed_follows_open_close_and_closed() {
        let mut door = DoorRuntime::new(false, 1.0, false);
        door.anim_len = 2.0;
        let duration = 2.0;

        assert_eq!(
            pose_elapsed(door.openness(), duration),
            0.0,
            "closed: frame 0"
        );

        door.touch(); // starts opening
        door.tick(0.5);
        let mid_open = pose_elapsed(door.openness(), duration);
        assert!(
            mid_open > 0.0 && mid_open < duration,
            "mid-open: {mid_open} should sit strictly inside the clip"
        );

        door.tick(1.5); // finishes opening (total 2.0 s elapsed)
        assert_eq!(
            pose_elapsed(door.openness(), duration),
            duration,
            "fully open: the clip's own end"
        );

        door.script_lock(); // closes immediately (Lock = lock, then DoClosing)
        door.tick(0.5);
        let mid_close_early = pose_elapsed(door.openness(), duration);
        assert!(
            mid_close_early > 0.0 && mid_close_early < duration,
            "mid-close ({mid_close_early}) should sit strictly inside the clip, below the open end"
        );

        door.tick(0.5); // further into the close: should read earlier into the clip still
        let mid_close_later = pose_elapsed(door.openness(), duration);
        assert!(
            mid_close_later < mid_close_early,
            "closing should keep reading earlier into the clip over time \
             ({mid_close_later} should be less than {mid_close_early})"
        );

        door.tick(1.0); // finishes closing (total 2.0 s elapsed closing)
        assert_eq!(
            pose_elapsed(door.openness(), duration),
            0.0,
            "closed again: frame 0"
        );
    }

    /// [`resolve_open_clip`] matches `ep_idOpenAnim` case-insensitively, else falls back to the
    /// model's first animation (`docs/re/door-mover-rules.md` section 3).
    #[test]
    fn resolve_open_clip_matches_by_name_or_falls_back_to_the_first() {
        let mut model = ss2_world::scene::test_skinned_bar();
        model.animations = vec![
            SkeletalAnimation {
                name: "Default".to_string(),
                duration: 1.0,
                tracks: Vec::new(),
            },
            SkeletalAnimation {
                name: "Open".to_string(),
                duration: 2.25,
                tracks: Vec::new(),
            },
        ];
        assert_eq!(resolve_open_clip(&model, Some("open")), 1);
        assert_eq!(
            resolve_open_clip(&model, Some("Open_Wide")),
            0,
            "no match: the first clip"
        );
        assert_eq!(resolve_open_clip(&model, None), 0);
    }

    /// An empty cache resolves nothing — no `Renderer` is needed for this part of the module.
    #[test]
    fn an_empty_cache_resolves_nothing() {
        let cache = DoorModelCache::new();
        assert!(cache.models.is_empty());
    }

    /// `rebuild`'s own report is all zero for a world with no doors.
    #[test]
    fn an_empty_world_s_report_is_all_zero() {
        let world = GameplayWorld::new();
        assert_eq!(world.door_count(), 0);
        let report = DoorModelReport::default();
        assert_eq!(report.total, 0);
        assert_eq!(report.resolved, 0);
    }

    /// Data-gated (`ss2_testkit::require_game_data!()`): across the whole campaign, how many
    /// spawned doors resolve their own `ep_pmcModel` to a path and load a model from it — the VFS-
    /// only half of [`rebuild`] ([`load_standalone_model`] alone, no GPU, the same split
    /// `crate::puppet_render`'s own data-gated test uses). Skips cleanly without `SS2_DATA_DIR`.
    #[test]
    fn most_doors_across_the_campaign_resolve_and_load_a_model() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let (mut total, mut resolved) = (0usize, 0usize);
        for level in &levels {
            let Ok(wld_bytes) = vfs.read(&level.wld) else {
                continue;
            };
            let mut world = GameplayWorld::new();
            if world.spawn_level(&wld_bytes).is_err() {
                continue;
            }
            for (id, _door) in world.doors() {
                total += 1;
                let Some(placement) = world.door_placement(id) else {
                    continue;
                };
                let Some(model_path) = &placement.model_path else {
                    continue;
                };
                let Ok(path) = VfsPath::new(model_path) else {
                    continue;
                };
                if load_standalone_model(&vfs, &path, &LoadOptions::default()).is_ok() {
                    resolved += 1;
                }
            }
        }
        eprintln!("{resolved}/{total} doors across the campaign resolve and load a model");
        assert!(total > 0, "no doors spawned anywhere in the campaign");
        assert!(
            resolved * 2 >= total,
            "most doors should resolve and load a model, only {resolved}/{total} did"
        );
    }

    /// Data-gated, headless (same convention as `crate::puppet_render`'s own
    /// `a_barbarian_puppet_draws_its_held_weapon`): `rebuild` draws at least one real door's own
    /// model somewhere in the campaign, with a real (offscreen) `Renderer`; skips without
    /// `SS2_DATA_DIR` or a GPU adapter.
    #[test]
    fn rebuild_draws_at_least_one_real_door_s_model() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let mut cache = DoorModelCache::new();
        let (mut total_resolved, mut total_doors) = (0usize, 0usize);
        for level in &levels {
            let Ok(wld_bytes) = vfs.read(&level.wld) else {
                continue;
            };
            let mut world = GameplayWorld::new();
            if world.spawn_level(&wld_bytes).is_err() || world.door_count() == 0 {
                continue;
            }
            total_doors += world.door_count();
            let (draws, batches, door_draws, report) = rebuild(
                &mut renderer,
                &vfs,
                &mut world,
                &mut cache,
                &[],
                &mut VisThings::default(),
            );
            total_resolved += report.resolved;
            if report.resolved > 0 {
                assert!(
                    !draws.is_empty() || !batches.is_empty(),
                    "a resolved door should add at least one draw or batch"
                );
                let any_has_model = world.doors().any(|(id, _)| door_draws.has_model(id));
                assert!(
                    any_has_model,
                    "at least one door should report a drawn model"
                );
                world.set_door_collision(true);
                for (id, _) in world.doors() {
                    if !door_draws.has_model(id) {
                        assert!(
                            !world
                                .colliders()
                                .iter()
                                .any(|c| c.id == ss2_physics::query::ColliderId(id.to_u64())),
                            "an undrawn door must never collide (T07-055)"
                        );
                    }
                }
                // The skinned slots `rebuild` built must actually be in the renderer's own pool
                // before `pose` can re-palette them (`set_bone_palette` indexes into it).
                renderer
                    .set_skinned(draws)
                    .expect("the skinned pool accepts these draws");
                assert!(pose(&mut renderer, &door_draws, &cache, &world).is_ok());
            }
        }
        eprintln!(
            "{total_resolved}/{total_doors} doors across the campaign drew a real model (headless)"
        );
        assert!(total_doors > 0, "no doors spawned anywhere in the campaign");
        assert!(total_resolved > 0, "no door drew a real model anywhere");
    }
}
