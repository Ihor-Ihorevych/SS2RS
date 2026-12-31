//! Binding a spawned puppet's real model (roadmap T09-040, split off T09-001): resolve a
//! puppet's own `.ep` parameters file (`en_pppPuppetParams`/`ep_pppPuppetParams`,
//! `ss2_game::entities::PuppetRuntime::params_path`) to the `.mdl` its
//! `SPuppetBodyParams.pbp_pmcModel` names, load it standalone the way a weapon's own view-model
//! does (T04-049, `ss2_world::load::load_standalone_model`), upload it as a skinned mesh posed by
//! its idle animation (`SkinnedModelData::default_player`), and draw it at the puppet's own world
//! transform (a model with no animation to pose is drawn as it stands, with the world's static
//! batches: the rolling balls) — appended, after the level's own animated placements, to the renderer's one
//! skinned-draw pool (`crate::level_session::WorldUpload::base_skinned`, which stay as they are;
//! `Renderer::set_skinned_after` replaces what follows them, [`PoolDraws`]).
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
//! **State-driven animation, hit reactions and death (roadmap T09-004)**: a puppet no longer
//! always shows the one fixed idle animation T09-040 left it with. Every living puppet carries
//! its own live [`AnimIntent`] (`ss2_game::entities::PuppetRuntime::anim`, recomputed every
//! `GameplayWorld::think_ai` tick — idle, walk/run by speed, a melee or shoot attack the tick it
//! fires, knocked out while down); [`pose`] re-checks it every frame and,
//! on a change, starts a fresh [`AnimationPlayer`] on the best-matching clip [`resolve_clip`]
//! finds by name on the puppet's own model — looping for idle/walk/run, played once (then held at
//! its last frame) for an attack or knock-out, [`play_mode`]'s own split — falling back to
//! the model's own idle when no clip matches at all (module docs' own "fall back to idle", same
//! convention [`SkinnedModelData::default_player`] already uses for a plain placement). While the
//! intent is one of standing, walking or turning, the clip, its place and its speed come from the
//! model's moving-animation scheme instead (T09-105, `ss2_game::moving_anim`): strafing,
//! backpedalling and turning clips by the walk seen from the body. **Clip
//! names are read from the actual retail models** (a throwaway data probe over `2_3_branchester`'s
//! own puppets, not committed): `Walk`/`Run`, `Melee`, `Fire` (shoot), `Wound*` (the behaviour's own wound action),
//! `Knockdown*` (knock-out) and, rarely, `Death` — [`candidates`] is that table.
//!
//! **Death and the corpse**: a dead puppet is destroyed and dropped from the AI/damage rosters at
//! once (`ss2_game::entities::GameplayWorld::sync_deaths`'s own docs: "gameplay death stays
//! immediate"). One that bursts apart leaves only its explosion (T09-190); for any other the
//! draw does not vanish with it — [`rebuild`] also draws every
//! `ss2_game::entities::GameplayWorld::corpses` entry, each playing the death clip once (anchored
//! so it starts exactly at the puppet's own moment of death, however many frames ago `rebuild`
//! itself runs) and then holding its last frame for the rest of `GameplayWorld::tick_corpses`'s
//! own cleanup budget. A corpse whose model does not resolve simply is not drawn (not even the
//! debug box a living, unresolved puppet still gets: scope cut, module docs).
//!
//! **A known limitation, inherited from T09-040's own "the whole pool is rebuilt on any death"
//! design** (module docs, further down): [`rebuild`] recreates every living puppet's `Slot` from
//! scratch, so a puppet mid-way through an attack "once" clip restarts its *current* intent's
//! clip from `time` the instant any other puppet dies or any corpse's cleanup budget runs out —
//! a brief, cosmetic restart, not a replayed hit or attack, and not worth a bigger redesign at
//! this slice's own budget.
//!
//! **Held models (attachments)**: a puppet's visible, filled attachment slots (a Barbarian's
//! weapon, `ss2_world::scene::Attachment`; `docs/re/mdl.md`, "Attachment children") are uploaded
//! once with its model and drawn as plain world batches on their bone, the way a level's own
//! animated placements draw theirs (T04-046, `crate::level_session::pose_attachments`):
//! [`attachment_batches`] poses them every frame from each puppet's current animation, and the
//! caller sends them with the world. An empty slot is not drawn, nor a hidden one (most of them:
//! muzzle flashes and the like) until the parameter file or a clip's event shows it (T09-849,
//! T09-850).
//!
//! **Character tools in hand** (T09-214, T09-215, `docs/re/puppet-tools.md` section 4 and
//! `mounted-tools.md`): what each character holds is the game's
//! ([`ss2_game::entities::GameplayWorld::held_tools`]: the neanderthals' club and shield their
//! parameter file mounts, the Simbas' shells, health and double shotgun a level script draws,
//! growing while they are drawn, and what a body still holds). Each `.ctl` is read once
//! ([`PuppetModelCache`]): its model takes the place and offset of the puppet model's attachment
//! slot it names (`ct_idAttachment`, the `Bat` and `Shield` slots that are hidden and empty in the
//! model itself), else hangs on its target bone at its own offset, at the tool's stretch times
//! how far it has grown. [`tool_batches`] poses them like the held models. A tool that flies off
//! (the shield, a body's tools) is a piece of debris (`crate::debris_view`).
//!
//! **Size** (roadmap T09-147): every draw here is placed by `PuppetRuntime::world_from_model`
//! (`Corpse::world_from_model`): the placement and the puppet's stretch, the same the hull, the
//! eyes and the attack origins are made at. Held models hang on the same matrix, so they scale
//! with their puppet.
//!
//! **Position follows the AI**: [`pose`] moves a living puppet's draw to its current
//! placement every frame it has changed (`set_skinned_transform`), as well as re-posing the
//! animation clip; a corpse's draw stays where the puppet died.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_game::action_run::ClipPlay;
use ss2_game::entities::{Alignment, GameplayWorld, MacroAnimMode, PuppetRuntime};
use ss2_game::model_clips::params_file;
use ss2_game::puppet_anim::AnimIntent;
use ss2_render::{
    MeshHandle, PassLook, Renderer, ShadeLook, SkinnedDraw, SkinnedMeshHandle, TextureHandle,
    WorldBatch,
};
use ss2_render_api::Aabb;
use ss2_render_api::model_lod::MeshLod;
use ss2_render_api::scene_data::{MaterialData, TextureData};
use ss2_render_api::skinning::{BoneTransform, attachment_transform};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneModel, load_standalone_model};
use ss2_world::scene::{
    AnimationPlayer, Attachment, PlayMode, SkeletalAnimation, SkinnedModelData, SkinnedPart,
};

use crate::level_session::{
    Moment, alpha_cutoff, create_part_mesh, create_skinned_part_mesh, moment_of, pass_looks,
    shade_look, skinned_part_uvs, skinned_refraction,
};
use crate::power_up_look::PowerUpLooks;
use crate::puppet_glide::{Dwell, Glide};
use crate::script_anim::{
    Action, Base, ClipEnd, Faded, Fades, Layers, ScriptAnims, base_pose, clip_weight,
    last_key_time, lay_over,
};
use ss2_game::spine_look::LookParams;

/// Read puppet parameters file `path`'s own visual model path (module docs), or the model a puppet has in its
/// place ([`ss2_game::model_clips::own_model_params`], T09-886). `None` when the file
/// cannot be read or parsed, or either position is missing or not the expected shape (an
/// `SPuppetParams`-derived root with no body record, or a body record with no model) — a puppet
/// whose `.ep` file this module cannot make sense of simply gets no model, not an error that
/// would stop the rest of the level's puppets from resolving theirs.
///
/// # Errors
/// Never: failure is folded into `None` (module docs).
pub(crate) fn resolve_model_path(vfs: &dyn Vfs, path: &VfsPath) -> Option<String> {
    ss2_game::model_clips::puppet_model_path(vfs, path.as_str())
}

/// The attachment slots the parameter file at `path` shows (`pp_aiShownAttachments`: the
/// footballer's `Ball`), by name; empty when it cannot be read or names none.
fn shown_attachments(vfs: &dyn Vfs, path: &VfsPath) -> Vec<String> {
    let Some(params) = VfsPath::new(params_file(path.as_str()))
        .ok()
        .and_then(|file| vfs.read(&file).ok())
        .and_then(|bytes| EntityParams::from_bytes(&bytes).ok())
    else {
        return Vec::new();
    };
    let Some(ParamValue::List(names)) = params.root.find("pp_aiShownAttachments") else {
        return Vec::new();
    };
    names
        .iter()
        .filter_map(|n| match n {
            ParamValue::Ident(name) if !name.is_empty() => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// Unhide the slots of `attachments` that `shown` names (`ShowDefaultAttachments`, T09-849). The
/// clips' events that hide and show a slot again are not read (T09-850).
fn show_attachments(attachments: &mut [Attachment], shown: &[String]) {
    for attachment in attachments {
        if shown
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&attachment.name))
        {
            attachment.hidden = false;
        }
    }
}

/// Candidate clip names for one [`AnimIntent`] (module docs' own "Clip names are read from the
/// actual retail models"), in preference order: [`resolve_clip`] tries every name here as an
/// exact, case-insensitive match first, then as a case-insensitive substring — so a model that
/// names its pain clip `Wound01` or `Fly_WoundHard` still matches `"wound"` on the substring pass
/// even though neither is an exact `"wound"`.
fn candidates(intent: AnimIntent) -> &'static [&'static str] {
    match intent {
        AnimIntent::Idle => &["idle", "default"],
        AnimIntent::Walk => &["walk"],
        AnimIntent::Run => &["run"],
        AnimIntent::TurnLeft => &["turnleft", "turn_left", "turn left"],
        AnimIntent::TurnRight => &["turnright", "turn_right", "turn right"],
        AnimIntent::AttackMelee => &["melee"],
        AnimIntent::AttackShoot => &["fire", "shoot"],
        AnimIntent::KnockedOut => &["knockdown", "knockout", "ko"],
        AnimIntent::Death => &["death", "die"],
        // A `.cb` animation action names its own clip (`start_scripted_player`).
        AnimIntent::Scripted => &[],
    }
}

/// The index of `skinned`'s own clip that best matches `intent` ([`candidates`]'s own order): an
/// exact, case-insensitive name match to one of them first, then any name that merely contains
/// one (same order again) — `None` when nothing matches at all (module docs' own "fall back to
/// idle", which the caller, not this function, applies).
pub(crate) fn resolve_clip(skinned: &SkinnedModelData, intent: AnimIntent) -> Option<u32> {
    let names = candidates(intent);
    for name in names {
        if let Some(i) = skinned
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))
        {
            return Some(i as u32);
        }
    }
    for name in names {
        if let Some(i) = skinned
            .animations
            .iter()
            .position(|a| a.name.to_ascii_lowercase().contains(name))
        {
            return Some(i as u32);
        }
    }
    None
}

/// Loop for a continuous locomotion state, play once (then hold the last frame,
/// `AnimationPlayer::once`'s own docs) for a momentary one (module docs' own "loop for idle and
/// walk, once for attack and death" — [`AnimIntent::Run`] joins the loop side as the same
/// kind of continuous state as walk, and [`AnimIntent::KnockedOut`] the once side, as a transition
/// held until the puppet gets back up).
fn play_mode(intent: AnimIntent) -> PlayMode {
    match intent {
        AnimIntent::Idle
        | AnimIntent::Walk
        | AnimIntent::Run
        | AnimIntent::TurnLeft
        | AnimIntent::TurnRight => PlayMode::Loop,
        AnimIntent::AttackMelee
        | AnimIntent::AttackShoot
        | AnimIntent::KnockedOut
        | AnimIntent::Scripted
        | AnimIntent::Death => PlayMode::Once,
    }
}

/// A fresh [`AnimationPlayer`] for `intent`, starting now (`time`): [`resolve_clip`]'s own match
/// played with [`play_mode`]'s mode, or `skinned`'s own idle ([`SkinnedModelData::default_player`])
/// when `intent`'s clip is missing from this model altogether (module docs' own "fall back to
/// idle").
///
/// A model without a clip to stand in plays `life`, the one of being alive, if it has it: the original plays nothing
/// else on what does not walk (T09-900).
fn start_player(
    skinned: &SkinnedModelData,
    intent: AnimIntent,
    life: Option<AnimationPlayer>,
    time: f32,
) -> AnimationPlayer {
    match resolve_clip(skinned, intent) {
        Some(clip) => match play_mode(intent) {
            PlayMode::Loop => AnimationPlayer::looping(clip, time),
            PlayMode::Once => AnimationPlayer::once(clip, time),
        },
        None => life
            .filter(|_| resolve_clip(skinned, AnimIntent::Idle).is_none())
            .unwrap_or_else(|| skinned.default_player()),
    }
}

/// The clip of a `.cb` action (`SBAAnimation`, T09-086; a swing or a shot): the model's clip
/// called `id`. The simulation has already mapped the behaviour's id through the model's animation
/// scheme (T09-090, `ss2_game::model_clips`), so `id` is the clip's own name (an exact,
/// case-insensitive match); a puppet whose model the simulation could not read still passes the
/// behaviour's id, matched as before by a name that contains it, else nothing.
fn scripted_action(
    skinned: &SkinnedModelData,
    id: &str,
    play: ClipPlay,
    time: f32,
) -> Option<Action> {
    let id = id.to_ascii_lowercase();
    let clip = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(&id))
        .or_else(|| {
            skinned
                .animations
                .iter()
                .position(|a| a.name.to_ascii_lowercase().contains(&id))
        });
    clip.map(|clip| Action {
        player: if play.looping {
            AnimationPlayer::looping(clip as u32, time)
        } else {
            AnimationPlayer::once(clip as u32, time)
        },
        speed: play.speed,
    })
}

/// Whether `intent` is an attack or an action: a clip over whatever the puppet stands or moves
/// with (T09-276). A knock-out and a death replace all of it.
fn is_action(intent: AnimIntent) -> bool {
    matches!(
        intent,
        AnimIntent::Scripted | AnimIntent::AttackMelee | AnimIntent::AttackShoot
    )
}

/// One puppet model, uploaded once and shared by every puppet whose `.ep` file names it (module
/// docs): its skinned mesh parts and the textures/materials they draw with.
struct PuppetModel {
    skinned: SkinnedModelData,
    /// How a walking character's upper body follows its look (T09-103).
    look: Option<LookParams>,
    /// What it plays as long as it lives (T09-900).
    life: Life,
    /// What draws one of it, still to be placed ([`model_draws`]).
    draws: Vec<SkinnedDraw>,
    /// The visible, filled attachment slots, uploaded (module docs, "Held models").
    held: Vec<HeldModel>,
    /// The box of its idle pose in the model's own space, for its blob shadow (T05-100); `None` for a model with no
    /// vertex.
    bounds: Option<Aabb>,
}

/// One drawn part of a held model.
struct HeldPart {
    mesh: MeshHandle,
    texture: Option<TextureHandle>,
    tint: [f32; 4],
    alpha_cutoff: Option<f32>,
    shade: Option<ShadeLook>,
    /// Its material's later configs (RFC 0013 amendment 26).
    passes: Vec<PassLook>,
}

/// A visible, filled attachment slot of a puppet's model: the bone it follows (an index into the
/// model's skeleton), its bone-space offset and its held model's parts.
struct HeldModel {
    /// The slot's name, and whether it is drawn while no clip event of the puppet has said
    /// otherwise (T09-850).
    name: String,
    shown: bool,
    bone: usize,
    offset: Mat4,
    parts: Vec<HeldPart>,
}

/// Load and upload the model at `model_path` (module docs: the same build T04-049's weapon
/// view-model uses, `load_standalone_model`). `None` when it has no animated build to pose (it
/// is then drawn as it stands, [`PuppetModelCache::load_static`]), and (with a logged reason)
/// when it cannot be read or a mesh/texture upload fails.
fn load_and_upload(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    model_path: &str,
    shown: &[String],
) -> Option<PuppetModel> {
    let built = read_puppet_model(vfs, model_path)?;
    upload_puppet_model(renderer, model_path, built, shown)
}

/// The first half of [`load_and_upload`]: read the model and everything it names and build it. It needs no renderer, so
/// a thread of its own can do it (T03-098).
fn read_puppet_model(vfs: &dyn Vfs, model_path: &str) -> Option<StandaloneModel> {
    let path = match VfsPath::new(model_path) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "puppet model: bad path");
            return None;
        }
    };
    match crate::load_ahead::standalone(vfs, &path) {
        Ok(b) => Some(b),
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "puppet model not loaded");
            None
        }
    }
}

/// The meshes of a model's finest level of detail, and those of each coarser one.
pub(crate) type LevelMeshes = (Vec<SkinnedMeshHandle>, Vec<Vec<SkinnedMeshHandle>>);

/// Put the meshes of `skinned` on the GPU, every level of detail of it, each drawn at its own distances.
///
/// # Errors
/// The renderer refused one, or a number of the model's.
pub(crate) fn upload_skinned_meshes(
    renderer: &mut Renderer,
    skinned: &SkinnedModelData,
) -> Result<LevelMeshes, String> {
    let said = |e: ss2_render::RenderError| e.to_string();
    let mut upload = |parts: &[SkinnedPart]| {
        let handles = parts.iter().map(|p| create_skinned_part_mesh(renderer, p));
        handles.collect::<Result<Vec<_>, _>>().map_err(said)
    };
    let meshes = upload(&skinned.parts)?;
    let coarser = skinned.lods.coarser.iter().map(|parts| upload(parts));
    let coarser = coarser.collect::<Result<Vec<_>, _>>()?;
    // T04-024b: each level's meshes are drawn only at the distances of that level.
    if let Some(distances) = skinned.lods.distances() {
        let levels = std::iter::once(&meshes).chain(&coarser);
        for (level, handles) in levels.enumerate() {
            for &mesh in handles {
                let tag = MeshLod::new(distances.clone(), level as u8);
                let tag = tag.map_err(|e| e.to_string())?;
                renderer.set_skinned_mesh_lod(mesh, tag).map_err(said)?;
            }
        }
    }
    let cull = skinned.mesh_cull();
    for &mesh in meshes.iter().chain(coarser.iter().flatten()) {
        // T04-085: where the model's blended surfaces go in the draw order.
        renderer
            .set_skinned_mesh_fade_distance(mesh, skinned.fade_distance)
            .map_err(said)?;
        // T04-024c: every level is gone past the model's cull distance, fading out before it.
        if let Some(cull) = &cull {
            renderer
                .set_skinned_mesh_cull(mesh, cull.clone())
                .map_err(said)?;
        }
    }
    Ok((meshes, coarser))
}

/// The second half of [`load_and_upload`]: what `built` is, on the GPU.
fn upload_puppet_model(
    renderer: &mut Renderer,
    model_path: &str,
    built: StandaloneModel,
    shown: &[String],
) -> Option<PuppetModel> {
    for line in &built.skipped {
        tracing::debug!(model = model_path, "skipped: {line}");
    }
    let Some(mut skinned) = built.skinned else {
        tracing::debug!(
            model = model_path,
            "the model has no animated build: drawn as it stands"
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
    let (meshes, lod_meshes) = match upload_skinned_meshes(renderer, &skinned) {
        Ok(meshes) => meshes,
        Err(e) => {
            tracing::warn!(model = model_path, error = %e, "puppet mesh not uploaded");
            return None;
        }
    };
    show_attachments(&mut skinned.attachments, shown);
    let held = upload_held(renderer, model_path, &skinned, &built.materials, &textures);
    let bounds = idle_bounds(&skinned);
    let draws = model_draws(
        &skinned,
        (&meshes, &lod_meshes),
        &built.materials,
        &textures,
    );
    Some(PuppetModel {
        skinned,
        look: None,
        life: Life::default(),
        draws,
        held,
        bounds,
    })
}

/// The box around `skinned`'s vertices in its idle pose at its first moment, in the model's own space (T05-100: the
/// box the blob shadow is sized by, as the engine sizes it by the model instance's box).
fn idle_bounds(skinned: &SkinnedModelData) -> Option<Aabb> {
    let clip = resolve_clip(skinned, AnimIntent::Idle)
        .map_or(skinned.default_animation as usize, |c| c as usize);
    let palette = skinned.palette(clip, 0.0);
    let points = skinned.parts.iter().flat_map(|part| {
        (0..part.mesh.vertices.len()).filter_map(|i| part.mesh.skinned_position(i, &palette))
    });
    Aabb::from_points(points).filter(|b| b.min.is_finite() && b.max.is_finite())
}

/// Whether a slot is drawn: what the puppet's clips' events last said of it, else its own.
fn slot_shown(name: &str, shown: bool, events: &BTreeMap<String, bool>) -> bool {
    events
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map_or(shown, |(_, s)| *s)
}

/// Upload the held models of `skinned`'s filled attachment slots, hidden ones too (a clip may
/// show one) (module docs, "Held
/// models"). A part that cannot be uploaded is left out with a warning; it never stops the puppet.
fn upload_held(
    renderer: &mut Renderer,
    model_path: &str,
    skinned: &SkinnedModelData,
    materials: &[MaterialData],
    textures: &[TextureHandle],
) -> Vec<HeldModel> {
    let mut held = Vec::new();
    for attachment in &skinned.attachments {
        let Some(model) = attachment.model.as_ref() else {
            continue;
        };
        let mut parts = Vec::with_capacity(model.parts.len());
        for part in &model.parts {
            let Some(material) = materials.get(part.material as usize) else {
                continue;
            };
            match create_part_mesh(renderer, part, material) {
                Ok((mesh, second)) => parts.push(HeldPart {
                    mesh,
                    texture: material
                        .base_texture
                        .and_then(|t| textures.get(t as usize).copied()),
                    tint: material.base_color,
                    alpha_cutoff: alpha_cutoff(material),
                    shade: shade_look(material, second, |t| textures.get(t as usize).copied()),
                    passes: pass_looks(material, second, |t| textures.get(t as usize).copied()),
                }),
                Err(e) => tracing::warn!(
                    model = model_path,
                    slot = attachment.name,
                    error = %e,
                    "held model part not uploaded"
                ),
            }
        }
        if !parts.is_empty() {
            held.push(HeldModel {
                name: attachment.name.clone(),
                shown: !attachment.hidden,
                bone: attachment.bone,
                offset: attachment.local_matrix(),
                parts,
            });
        }
    }
    held
}

/// A character tool as it is drawn in a hand (module docs, "Character tools in hand").
struct ToolLook {
    /// The model's attachment slot whose place and offset it takes (`ct_idAttachment`).
    slot: String,
    /// Without that slot: the bone it hangs on (`ct_idTargetBone`) ...
    bone: String,
    /// ... at this placement (`ct_qvTargetOffset`).
    offset: Mat4,
    /// `ct_fStretch`.
    stretch: f32,
    /// Where the drawn prop sits in the tool's model: identity, or the offset of the prop an
    /// item holder model shows (`crate::item_render::resolve_prop_models`: the thrown items'
    /// models are such holders).
    local: Mat4,
    parts: Arc<Vec<HeldPart>>,
}

/// The model of a character tool, read and uploaded once for every tool that names it: a weapon's tools for the right
/// and the left hand are two files with the same model (T03-046).
#[derive(Clone)]
struct ToolModel {
    parts: Arc<Vec<HeldPart>>,
    /// The bones and where they are with the model at rest; `None` for a model without bones.
    rest: Option<Arc<ToolRest>>,
}

/// The bones of a tool's model at rest.
struct ToolRest {
    names: Vec<String>,
    palette: Vec<Mat4>,
}

impl ToolRest {
    fn of(built: &StandaloneModel) -> Option<Self> {
        let skinned = built.skinned.as_ref()?;
        let bones = 0..skinned.skeleton.bones().len();
        Some(Self {
            names: bones
                .map(|i| {
                    skinned
                        .skeleton
                        .bone_name(i)
                        .unwrap_or_default()
                        .to_string()
                })
                .collect(),
            palette: skinned.palette(usize::MAX, 0.0),
        })
    }
}

/// Read the tool at `ctl_path` and upload its model (module docs, "Character tools in hand").
fn load_tool(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    models: &mut BTreeMap<String, ToolModel>,
    ctl_path: &str,
) -> Option<ToolLook> {
    let bytes = vfs.read(&VfsPath::new(ctl_path).ok()?).ok()?;
    let tool = match ss2_format_rsc::CharacterTool::from_bytes(&bytes) {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(tool = ctl_path, error = %e, "character tool not read");
            return None;
        }
    };
    let model = tool.model.as_deref()?;
    let mut local = Mat4::IDENTITY;
    let mut parts = models
        .entry(model.to_ascii_lowercase())
        .or_insert_with(|| {
            let built = read_static(vfs, model);
            ToolModel {
                parts: Arc::new(
                    built
                        .as_ref()
                        .map_or_else(Vec::new, |b| upload_built(renderer, b)),
                ),
                rest: built.as_ref().and_then(ToolRest::of).map(Arc::new),
            }
        })
        .parts
        .clone();
    if parts.is_empty()
        && let Some(prop) = crate::item_render::resolve_prop_models(vfs, model)
            .into_iter()
            .next()
    {
        parts = Arc::new(upload_static(renderer, vfs, &prop.path));
        local = prop.local_offset;
    }
    if parts.is_empty() {
        tracing::warn!(tool = ctl_path, "character tool model not loaded");
        return None;
    }
    let [x, y, z, w] = tool.target_offset.rotation;
    let rotation = ss2_core::math::Quat::from_xyzw(x, y, z, w).normalize();
    Some(ToolLook {
        slot: tool.attachment,
        bone: tool.target_bone,
        offset: Mat4::from_rotation_translation(
            rotation,
            Vec3::from_array(tool.target_offset.position),
        ),
        stretch: tool.stretch,
        local,
        parts,
    })
}

/// Resolved/uploaded puppet models, keyed by the puppet's own `.ep` path (module docs): shared by
/// every puppet that names the same file; `None` is cached too for a file this module could not
/// resolve or load, so it is not retried every [`rebuild`].
#[derive(Default)]
pub(crate) struct PuppetModelCache {
    models: BTreeMap<String, Option<PuppetModel>>,
    /// T09-214: each character tool read, by its `.ctl` path in lower case.
    tools: BTreeMap<String, Option<ToolLook>>,
    /// The models of those tools, by their path in lower case.
    tool_models: BTreeMap<String, ToolModel>,
    /// T09-162: puppets whose model has no animated build (the rolling balls), by `.ep` path.
    statics: BTreeMap<String, Vec<HeldPart>>,
    /// What the players' bodies are made from (`puppet_player.rs`).
    players: player::PlayerParts,
    /// What the power-ups look like (T04-164), once read.
    power_ups: Option<PowerUpLooks>,
}

impl PuppetModelCache {
    /// Bodies that are first asked for in play are read by a thread, from `vfs` (T03-098).
    pub(crate) fn read_in_background(&mut self, vfs: std::sync::Arc<dyn Vfs>) {
        self.players.read_in_background(vfs);
    }

    /// Read what the power-ups look like, unless they are read already.
    pub(crate) fn load_power_ups(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
    ) -> &PowerUpLooks {
        self.power_ups
            .get_or_insert_with(|| PowerUpLooks::load(renderer, vfs))
    }

    /// What the power-ups look like; `None` before they are read.
    pub(crate) fn power_ups(&self) -> Option<&PowerUpLooks> {
        self.power_ups.as_ref()
    }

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
                Ok(path) => resolve_model_path(vfs, &path).and_then(|model_path| {
                    let shown = shown_attachments(vfs, &path);
                    let model = load_and_upload(renderer, vfs, &model_path, &shown)?;
                    Some(PuppetModel {
                        life: Life::read(vfs, &model_path, &model.skinned),
                        look: LookParams::read(vfs, ep_path),
                        ..model
                    })
                }),
                Err(e) => {
                    tracing::warn!(ep_path, error = %e, "puppet params: bad path");
                    None
                }
            };
            self.models.insert(ep_path.to_string(), model);
        }
        self.models.get(ep_path).and_then(Option::as_ref)
    }

    /// Read the model of the parameter file `ep_path` as [`rebuild`] will want it, so that the frame in which its
    /// puppet first appears does not (T03-047).
    pub(crate) fn preload(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, ep_path: &str) {
        if self.get_or_load(renderer, vfs, ep_path).is_none() {
            self.load_static(renderer, vfs, ep_path);
        }
    }

    /// Whether the model of the parameter file `ep_path` has been read and can be drawn.
    #[cfg(test)]
    pub(crate) fn holds(&self, ep_path: &str) -> bool {
        self.models.get(ep_path).is_some_and(Option::is_some)
            || self.statics.get(ep_path).is_some_and(|p| !p.is_empty())
    }

    /// Read and upload every tool of `paths` not read yet (module docs, "Character tools in
    /// hand"): the tools the level's characters may hold are loaded with its puppets.
    pub(crate) fn load_tools(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, paths: &[String]) {
        for path in paths {
            let key = path.to_ascii_lowercase();
            self.tools
                .entry(key)
                .or_insert_with(|| load_tool(renderer, vfs, &mut self.tool_models, path));
        }
    }

    /// The unanimated parts of the model `ep_path` names, loaded the first time.
    fn load_static(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, ep_path: &str) -> bool {
        if !self.statics.contains_key(ep_path) {
            let parts = VfsPath::new(ep_path)
                .ok()
                .and_then(|path| resolve_model_path(vfs, &path))
                .map(|model| upload_static(renderer, vfs, &model))
                .unwrap_or_default();
            if parts.is_empty() {
                tracing::warn!(ep_path, "puppet not drawn (the debug box stays)");
            }
            self.statics.insert(ep_path.to_string(), parts);
        }
        self.statics.get(ep_path).is_some_and(|p| !p.is_empty())
    }
}

/// Upload the parts of the model at `model_path` as they stand; a part or texture that cannot be
/// uploaded is left out.
fn upload_static(renderer: &mut Renderer, vfs: &dyn Vfs, model_path: &str) -> Vec<HeldPart> {
    read_static(vfs, model_path).map_or_else(Vec::new, |built| upload_built(renderer, &built))
}

fn read_static(vfs: &dyn Vfs, model_path: &str) -> Option<StandaloneModel> {
    let path = VfsPath::new(model_path).ok()?;
    crate::load_ahead::standalone(vfs, &path).ok()
}

/// [`upload_static`] of a model that has been read.
fn upload_built(renderer: &mut Renderer, built: &StandaloneModel) -> Vec<HeldPart> {
    let textures: Vec<Option<TextureHandle>> = built
        .textures
        .iter()
        .map(|t| {
            renderer
                .supports(t.format)
                .then(|| renderer.create_texture(t).ok())
                .flatten()
        })
        .collect();
    built
        .model
        .parts
        .iter()
        .filter_map(|part| {
            let material = built.materials.get(part.material as usize)?;
            let (mesh, second) = create_part_mesh(renderer, part, material).ok()?;
            Some(HeldPart {
                mesh,
                texture: material
                    .base_texture
                    .and_then(|t| textures.get(t as usize).copied().flatten()),
                tint: material.base_color,
                alpha_cutoff: alpha_cutoff(material),
                shade: shade_look(material, second, |t| {
                    textures.get(t as usize).copied().flatten()
                }),
                passes: pass_looks(material, second, |t| {
                    textures.get(t as usize).copied().flatten()
                }),
            })
        })
        .collect()
}

/// Where one puppet's (or corpse's) own skinned draws sit in the renderer's one skinned pool
/// (module docs): appended after the level's own [`crate::level_session::WorldUpload::
/// base_skinned`]. Carries its own [`AnimationPlayer`], started by [`start_player`] at creation
/// ([`rebuild`]) and re-started on an intent change (`living_intent`'s own docs, [`pose`]).
struct Slot {
    first: usize,
    parts: usize,
    /// The puppet's (or corpse's) model-to-world matrix, for its held models.
    transform: Mat4,
    ep_path: String,
    player: AnimationPlayer,
    /// The attack or action clip over it.
    action: Option<Action>,
    /// The [`AnimIntent`] last shown, re-checked every [`pose`] call against
    /// the puppet's own live `ss2_game::entities::PuppetRuntime::anim` — `None` for a corpse slot
    /// (module docs on [`rebuild`]'s own corpse pass): its player is fixed once at creation and
    /// never revisited, since a corpse has only ever the one, permanent, death intent.
    living_intent: Option<AnimIntent>,
    /// The slots its clips' events have hidden or shown, kept for its body (T09-850). A co-op
    /// client has none: it draws every slot as the model and the parameter file have it.
    shown: BTreeMap<String, bool>,
    /// The `.cb` animation id `action` plays while the intent is [`AnimIntent::Scripted`], and
    /// which start of it.
    scripted: Option<(String, u64)>,
    /// `player` is the movement clip of the puppet's moving-animation scheme (T09-105).
    moving: bool,
    /// What it plays as long as it lives, under all else (T09-900).
    life: Option<AnimationPlayer>,
    /// The upper-body override over the movement clip, while there is one.
    body: Option<AnimationPlayer>,
    /// The clips it played before, fading out.
    fades: Fades,
    /// The palette of this frame when it is not `player`'s alone: the upper-body override over
    /// it, a level script's clip (T09-106, `crate::script_anim`) or a cross-fade of two movement
    /// clips. Its held models and tools follow it too.
    blended: Option<Arc<[Mat4]>>,
    /// The palette `player` alone gives and the moment of its clip it is of ([`moment_of`]), while that is what the
    /// renderer was given last: a body that has fallen is not posed again, and what is held or put on a bone asks
    /// for the pose of the frame without working it out again (T03-104).
    posed: Option<(Moment, Arc<[Mat4]>)>,
    /// `player` is its seat's sitting or moving clip: it rides (T09-169, [`rider::seat_clip`]).
    seated: bool,
}

impl Slot {
    /// Where its bones are in its model's space as it is drawn at `time`; `model` is its model.
    fn palette(&self, model: &SkinnedModelData, time: f32) -> Arc<[Mat4]> {
        if let Some(blended) = &self.blended {
            return Arc::clone(blended);
        }
        match &self.posed {
            Some((at, palette)) if *at == moment_of(model, &self.player, time) => {
                Arc::clone(palette)
            }
            _ => model.palette_of(&self.player, time).into(),
        }
    }

    /// The clip it plays of its own, with the override over it.
    fn layers(&self) -> Layers {
        Layers {
            life: self.life,
            player: self.player,
            body: self.body,
            action: self.action,
        }
    }

    /// Take over what `old`, the same puppet's slot in the last build, was playing; `died` is when it died, for a
    /// corpse that was alive in `old`.
    fn go_on_from(&mut self, old: &Slot, died: f32) {
        self.fades = old.fades.clone();
        self.shown.clone_from(&old.shown);
        match (self.living_intent, old.living_intent) {
            (Some(_), Some(intent)) => {
                self.player = old.player;
                self.action = old.action;
                self.living_intent = Some(intent);
                self.scripted = old.scripted.clone();
                self.moving = old.moving;
                self.life = old.life;
                self.body = old.body;
                self.seated = old.seated;
            }
            (None, Some(_)) => self.fades.replace(old.layers(), died),
            (_, None) => {}
        }
    }
}

/// What is drawn for every spawned puppet with a resolved model, this build (module docs):
/// [`rebuild`] replaces the whole set (a puppet only ever loses its living slot to death, gaining
/// a corpse one in the same rebuild, module docs on T09-004); [`pose`] re-poses every slot's own
/// current clip every frame without re-uploading anything.
#[derive(Default)]
pub(crate) struct PuppetDraws {
    slots: BTreeMap<EntityId, Slot>,
    /// T09-162: the puppets drawn unanimated: their place and `.ep` path.
    statics: BTreeMap<EntityId, (Mat4, String)>,
    /// T09-881: the world is stepped in ticks that are not the frames (a co-op host): a living body is drawn gliding from
    /// one tick's pose to the next ([`Glide`]).
    glide: bool,
    /// T08-167: a guest's own ride, which goes with the ticks too: it glides as a host's bodies do.
    glide_ride: Option<EntityId>,
    glides: BTreeMap<EntityId, Glide>,
    /// T09-881: which movement clip of each living body is drawn and since when ([`Dwell`]).
    dwells: BTreeMap<EntityId, Dwell>,
}

impl PuppetDraws {
    /// Whether the living bodies are drawn gliding between the ticks of the world (T09-881): a co-op host's, whose world
    /// steps at 60 a second whatever the frames do. A single player's world steps with the frame, and a guest's bodies are
    /// placed between the host's snapshots already.
    pub(crate) fn glide_between_ticks(&mut self, on: bool) {
        if self.glide != on {
            self.glide = on;
            self.glides.clear();
        }
    }

    /// The ride a co-op guest drives himself (T08-167): his steps move it, 60 a second, and it is drawn gliding between them.
    pub(crate) fn glide_ride(&mut self, ride: Option<EntityId>) {
        if self.glide_ride != ride {
            for id in [self.glide_ride, ride].into_iter().flatten() {
                self.glides.remove(&id);
            }
            self.glide_ride = ride;
        }
    }

    /// Whether `id` is one of the **living** puppets this build drew with a real model — for
    /// `ss2_game::debug_viz::draw_puppets`'s own `has_model` argument, so its debug box is the
    /// fallback for exactly the rest. `false` for a corpse's own entity id (module docs: a corpse
    /// never gets the debug-box fallback either way, so it does not need to answer yes here).
    pub(crate) fn has_model(&self, id: EntityId) -> bool {
        self.slots
            .get(&id)
            .is_some_and(|s| s.living_intent.is_some())
            || self.statics.contains_key(&id)
    }

    /// The puppets that cast a blob shadow (T05-100): every living puppet and corpse drawn with an animated model,
    /// at the place its draw is at now, with its model's box.
    pub(crate) fn shadow_casters(
        &self,
        cache: &PuppetModelCache,
        world: &GameplayWorld,
    ) -> Vec<crate::blob_shadow::Caster> {
        self.slots
            .iter()
            // A living puppet a script has made disappear (or that is gone) is not drawn and casts nothing; a corpse
            // has no puppet of its own any more.
            .filter(|(id, slot)| slot.living_intent.is_none() || world.puppet(**id).is_some())
            .filter_map(|(id, slot)| {
                let bounds = cache.models.get(&slot.ep_path)?.as_ref()?.bounds?;
                Some(crate::blob_shadow::Caster {
                    transform: slot.transform,
                    bounds,
                    character: Some(crate::blob_shadow::Character::Puppet(*id)),
                })
            })
            .collect()
    }

    /// The skinned instances that draw `id` and where its bones are at `time` seconds (T04-011: its shadow's outline).
    pub(crate) fn pose_of(
        &self,
        cache: &PuppetModelCache,
        id: EntityId,
        time: f32,
    ) -> Option<crate::outline_shadow::Pose> {
        let slot = self.slots.get(&id)?;
        let points = bone_positions(self, cache, id, time);
        (points.len() > 1).then(|| (slot.first..slot.first + slot.parts, points))
    }

    /// Go on with what was shown before the build that made these draws (`before`): every one is new in it, though
    /// all that happened is that something else died or appeared (T09-128). A living puppet keeps its clips, their
    /// times and its fades; a corpse keeps its fades.
    ///
    /// T09-324: a puppet killed since then has a corpse slot here that starts its death clip: it fades in from what
    /// the living puppet was playing, over the puppet's lerp time, as any other clip change does (T09-226). `time`
    /// is the animation time now.
    pub(crate) fn carry_over(&mut self, before: &PuppetDraws, world: &GameplayWorld, time: f32) {
        self.glide = before.glide;
        self.glide_ride = before.glide_ride;
        self.glides.clone_from(&before.glides);
        self.dwells.clone_from(&before.dwells);
        for (id, new) in &mut self.slots {
            let Some(old) = before.slots.get(id) else {
                continue;
            };
            if new.ep_path == old.ep_path {
                let died = world.corpses().find(|c| c.entity == *id);
                new.go_on_from(old, died.map_or(time, |c| time - c.age()));
            }
        }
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

/// The skinned draws that follow the level's own animated placements in the renderer's pool: its characters, the
/// players' bodies and its doors. They are gathered anew whenever one of them comes or goes; the level's own, a few
/// hundred of them, stay in the renderer as they are (T03-104).
pub(crate) struct PoolDraws {
    /// How many of the level's own come first.
    known: usize,
    draws: Vec<SkinnedDraw>,
}

impl PoolDraws {
    /// None yet, after the `known` draws of the level (`crate::level_session::WorldUpload::base_skinned`).
    pub(crate) fn after(known: usize) -> Self {
        Self {
            known,
            draws: Vec::new(),
        }
    }

    /// The renderer's number for the draw that is added next.
    pub(crate) fn next(&self) -> usize {
        self.known + self.draws.len()
    }

    pub(crate) fn push(&mut self, draw: SkinnedDraw) {
        self.draws.push(draw);
    }

    /// The draws added, without the level's own.
    #[cfg(test)]
    pub(crate) fn added(&self) -> &[SkinnedDraw] {
        &self.draws
    }

    /// Have the renderer draw them after the level's own.
    ///
    /// # Errors
    /// The renderer refused one, or does not have the level's own.
    pub(crate) fn send(&self, renderer: &mut Renderer) -> Result<(), ss2_render::RenderError> {
        renderer.set_skinned_after(self.known, &self.draws)
    }

    /// Append `model`'s own draws, at `transform`; returns the number of the first and how many there are, for
    /// [`Slot::first`] and [`Slot::parts`].
    fn push_model(&mut self, model: &PuppetModel, transform: Mat4) -> (usize, usize) {
        let first = self.next();
        self.draws.extend(model.draws.iter().map(|d| SkinnedDraw {
            transform,
            ..d.clone()
        }));
        (first, model.draws.len())
    }
}

/// What draws one of the model `skinned`, whose parts were uploaded as `meshes` and its coarser levels' as
/// `lod_meshes`, at rest and nowhere in particular.
pub(crate) fn model_draws(
    skinned: &SkinnedModelData,
    (meshes, lod_meshes): (&[SkinnedMeshHandle], &[Vec<SkinnedMeshHandle>]),
    materials: &[MaterialData],
    textures: &[TextureHandle],
) -> Vec<SkinnedDraw> {
    let palette: Arc<[Mat4]> = skinned.palette_of(&skinned.default_player(), 0.0).into();
    let bounds = skinned
        .culling_bounds()
        .unwrap_or_else(|| Aabb::new(Vec3::ZERO, Vec3::ZERO));
    // The finest level's parts, then every coarser level's: the renderer draws the ones of the level the distance
    // chooses (T04-024b); they are all posed and moved together.
    let coarser = skinned
        .lods
        .coarser
        .iter()
        .zip(lod_meshes)
        .flat_map(|(parts, meshes)| parts.iter().zip(meshes));
    let texture = |t: u32| textures.get(t as usize).copied();
    let parts = skinned.parts.iter().zip(meshes).chain(coarser);
    parts
        .map(|(part, mesh)| {
            let material = &materials[part.material as usize];
            SkinnedDraw {
                mesh: *mesh,
                texture: material.base_texture.map(|t| textures[t as usize]),
                tint: material.base_color,
                alpha_cutoff: alpha_cutoff(material),
                transform: Mat4::IDENTITY,
                palette: Arc::clone(&palette),
                bounds,
                lightmap: None,
                shade: shade_look(material, skinned_part_uvs(part), texture),
                passes: pass_looks(material, skinned_part_uvs(part), texture),
                refraction: skinned_refraction(material, part.mask_uvs.is_some(), textures),
            }
        })
        .collect()
}

/// Resolve and draw every living puppet's own model, plus every still-drawn
/// `ss2_game::entities::Corpse`'s (module
/// docs): one skinned draw per part of every puppet or corpse
/// [`PuppetModelCache::get_or_load`] resolves a model for, living puppets first in `world`'s own
/// order and then its corpses, to follow the `known` draws of the level's own animated placements
/// ([`crate::level_session::WorldUpload::base_skinned`]). Called once right after a level (or a GPU device rebuild) comes
/// up, and again every time the living count or the corpse count changes (a death moves a puppet
/// from the first to the second in the very same call; `GameplayWorld::tick_corpses` dropping an
/// expired one changes only the second) — never on a frame where neither changed, since the whole
/// pool would otherwise be resent for nothing. `time` seeds every fresh slot's own
/// [`AnimationPlayer`] ([`start_player`] for a living puppet, its own death clip anchored to its
/// actual moment of death for a corpse, module docs).
///
/// # Errors
/// Never: a model this module cannot resolve or load just falls back to the debug box for a
/// living puppet, or to nothing at all for a corpse (module docs); the draws are still returned
/// so the caller can [`PoolDraws::send`] them.
pub(crate) fn rebuild(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    world: &GameplayWorld,
    cache: &mut PuppetModelCache,
    known: usize,
    time: f32,
) -> (PoolDraws, PuppetDraws, PuppetModelReport) {
    let mut draws = PoolDraws::after(known);
    let mut slots = BTreeMap::new();
    let mut statics = BTreeMap::new();
    let mut report = PuppetModelReport::default();
    // T09-214, T09-215: the tools the level's characters may hold.
    cache.load_tools(renderer, vfs, &world.tool_paths());
    for puppet in world.alive_puppets() {
        report.total += 1;
        // T09-886: with its own model, when it was placed with one.
        let Some(ep_path) = puppet.model_params() else {
            continue;
        };
        let Some(model) = cache.get_or_load(renderer, vfs, ep_path) else {
            // A model with nothing to animate is drawn as it stands: the rolling balls, ridden
            // or not.
            if cache.load_static(renderer, vfs, ep_path) {
                statics.insert(
                    puppet.entity,
                    (static_transform(world, puppet), ep_path.to_owned()),
                );
                report.resolved += 1;
            }
            continue;
        };
        // T09-147: the model at the puppet's stretch, as its hull is.
        let transform = puppet.world_from_model();
        let (first, parts) = draws.push_model(model, transform);
        // What it does now is laid over this at the next `pose`.
        let clip = model.life.pick(puppet.entity);
        let life = clip.map(|clip| AnimationPlayer::looping(clip, time));
        let player = start_player(&model.skinned, AnimIntent::Idle, life, time);
        slots.insert(
            puppet.entity,
            Slot {
                first,
                parts,
                transform,
                ep_path: ep_path.to_owned(),
                player,
                action: None,
                living_intent: Some(AnimIntent::Idle),
                shown: BTreeMap::new(),
                scripted: None,
                moving: false,
                life,
                body: None,
                fades: Fades::default(),
                blended: None,
                posed: None,
                seated: false,
            },
        );
        report.resolved += 1;
    }
    for corpse in world.corpses() {
        let Some(ep_path) = &corpse.params_path else {
            continue;
        };
        let Some(model) = cache.get_or_load(renderer, vfs, ep_path) else {
            continue;
        };
        let (first, parts) = draws.push_model(model, corpse.world_from_model());
        // The death clip's own `start` is anchored on how long ago this corpse actually died
        // (`Corpse::age`), not on `time` itself — `rebuild` may run a frame or
        // two after the death tick that created it (the same tuple-changed trigger that brings a
        // corpse into this loop in the first place), and a death clip that started late would
        // visibly jump instead of playing from its own beginning.
        let player = corpse_player(&model.skinned, corpse.clip.as_deref(), time - corpse.age());
        slots.insert(
            corpse.entity,
            Slot {
                first,
                parts,
                transform: corpse.world_from_model(),
                ep_path: ep_path.to_owned(),
                player,
                action: None,
                living_intent: None,
                shown: BTreeMap::new(),
                scripted: None,
                moving: false,
                life: None,
                body: None,
                fades: Fades::default(),
                blended: None,
                posed: None,
                seated: false,
            },
        );
    }
    (
        draws,
        PuppetDraws {
            slots,
            statics,
            ..PuppetDraws::default()
        },
        report,
    )
}

/// Where a puppet drawn unanimated is drawn: its placement, but the rolling ball's shell turned as
/// it has rolled (T09-238, `ss2_game::entities::GameplayWorld::ball_turn`; the model is one
/// shell about its middle, all of it on the `Main` bone the original's physics rolls).
fn static_transform(world: &GameplayWorld, puppet: &PuppetRuntime) -> Mat4 {
    let placed = puppet.world_from_model();
    match world.ball_turn(puppet.entity) {
        Some(turn) => {
            let (scale, _, at) = placed.to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(scale, turn, at)
        }
        None => placed,
    }
}

/// Tilt the gun of a turret in `pose` up by `pitch` radians (T09-225): the gun bone
/// (`ss2_game::rides::GUN_BONES`, the first the skeleton has) is turned about its own pivot on top
/// of what its clip does, so a shooting clip still plays. Nothing when the skeleton has no such
/// bone.
fn tilt_gun(model: &SkinnedModelData, pose: &mut [BoneTransform], pitch: f32) {
    let bone = ss2_game::rides::GUN_BONES
        .iter()
        .find_map(|name| model.skeleton.index_of_name(name));
    if let Some(local) = bone.and_then(|b| pose.get_mut(b)) {
        local.rotation = (Quat::from_rotation_x(pitch) * local.rotation).normalize();
    }
}

/// Turn the spine of a walking character in `pose` by the look angle `bend` (T09-103), each bone by its share on top
/// of what its clip does. A bone the skeleton does not have is left out.
fn bend_spine(
    model: &SkinnedModelData,
    pose: &mut [BoneTransform],
    params: &LookParams,
    bend: (f32, f32),
) {
    for bone in &params.bones {
        let index = model.skeleton.index_of_name(&bone.name);
        if let Some(local) = index.and_then(|b| pose.get_mut(b)) {
            local.rotation = (local.rotation * params.turn_of(bone, bend)).normalize();
        }
    }
}

/// Re-pose every puppet/corpse draw's own current clip at `time` seconds (module docs: the same
/// per-instance `Renderer::set_bone_palette` pattern `crate::level_session::pose_skinned` uses for
/// the level's own animated placements). A living slot whose puppet's own
/// `ss2_game::entities::PuppetRuntime::anim` has changed since the last call starts the new
/// intent's clip (an attack or action over the movement clip); a corpse slot's player is
/// never touched here (module docs on [`Slot::living_intent`]). Nothing happens for a slot whose
/// model fell out of `cache` (should not happen: `cache` is never cleared without also rebuilding
/// `draws`), or whose own puppet is no longer alive by the time this runs (a one-tick race between
/// a death and the next `rebuild`: the slot just keeps playing whatever it was already showing).
///
/// # Errors
/// When the renderer refuses a palette (an instance index `rebuild` itself just set up, so this
/// would mean a GPU-side mismatch).
pub(crate) fn pose(
    renderer: &mut Renderer,
    draws: &mut PuppetDraws,
    cache: &PuppetModelCache,
    world: &GameplayWorld,
    scripts: &mut ScriptAnims,
    time: f32,
) -> Result<(), String> {
    for (&id, (transform, _)) in &mut draws.statics {
        if let Some(puppet) = world.puppet(id) {
            let at = static_transform(world, puppet);
            *transform = if draws.glide || draws.glide_ride == Some(id) {
                draws.glides.entry(id).or_default().show(at, time)
            } else {
                at
            };
        }
    }
    for (&id, slot) in &mut draws.slots {
        let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
            continue;
        };
        // T09-190: a corpse sinks into the floor before it is gone.
        if slot.living_intent.is_none()
            && let Some(corpse) = world.corpses().find(|c| c.entity == id)
        {
            let sunk = corpse.world_from_model();
            if sunk != slot.transform {
                for i in 0..slot.parts {
                    renderer
                        .set_skinned_transform(slot.first + i, sunk)
                        .map_err(|e| e.to_string())?;
                }
                slot.transform = sunk;
            }
        }
        // T09-169: a rider sits on its seat ([`rider::place_riders`] puts it there below).
        let seat_clip = slot
            .living_intent
            .and_then(|_| world.ride_of(id))
            .and_then(|(ride, seat)| rider::seat_clip(&model.skinned, world, ride, seat));
        // A walking puppet's model follows it: the AI moves `PuppetRuntime::model_transform`
        // every tick, and without this the draw stayed where the last `rebuild` put it while the
        // real puppet attacked from somewhere else (or from behind a wall).
        // T09-103: the model of a walking character follows its body at a turn a second at most, and its look goes
        // to what it looks at. T09-871: the simulation says how (`PuppetRuntime::aiming`), the one answer that the
        // barrels, the blows and what a shot meets go by too; a rider's upper body turns on its seat.
        let (mut turned, mut bend) = (0.0, (0.0, 0.0));
        if slot.living_intent.is_some()
            && model.look.is_some()
            && let Some(puppet) = world
                .puppet(id)
                .filter(|p| p.anim != AnimIntent::KnockedOut)
        {
            let aiming = puppet.aiming();
            (turned, bend) = (aiming.model, aiming.bend);
        }
        let wanted = if seat_clip.is_none() {
            wanted_transform(slot, world.puppet(id), turned)
        } else {
            None
        };
        // T09-881: a host's bodies glide from one tick to the next.
        let wanted = match wanted {
            Some(at) if draws.glide || draws.glide_ride == Some(id) => {
                Some(draws.glides.entry(id).or_default().show(at, time))
            }
            other => other,
        };
        if let Some(moved) = wanted.filter(|m| *m != slot.transform) {
            for i in 0..slot.parts {
                renderer
                    .set_skinned_transform(slot.first + i, moved)
                    .map_err(|e| e.to_string())?;
            }
            slot.transform = moved;
        }
        if let Some(puppet) = world.puppet(id)
            && slot.shown != puppet.slot_shows.shown
        {
            slot.shown.clone_from(&puppet.slot_shows.shown);
        }
        let fade_seconds = world.macro_blend_seconds(id);
        if let Some(clip) = seat_clip {
            if !slot.seated || slot.player.animation != clip {
                slot.player = AnimationPlayer::looping(clip, time);
                slot.fades.clear();
            }
            slot.seated = true;
            slot.life = None;
            slot.body = None;
            slot.action = None;
            slot.moving = false;
            slot.scripted = None;
            if let Some(puppet) = world.puppet(id) {
                slot.living_intent = Some(puppet.anim);
            }
        } else if let Some(last_intent) = slot.living_intent {
            let puppet = world.puppet(id);
            let mut intent = puppet.map_or(AnimIntent::Idle, |p| p.anim);
            // T09-193: the clip of a blow or shot outlasts the one tick that fired it.
            if is_movement(intent)
                && attack_playing(&model.skinned, last_intent, slot.action.as_ref(), time)
            {
                intent = last_intent;
            }
            let scripted = puppet.and_then(scripted_play);
            let key = scripted
                .as_ref()
                .map(|(id, play)| (id.clone(), play.serial));
            // T09-276: an attack or action goes over what the puppet stands or moves with.
            let acting = is_action(intent);
            let action = if !acting {
                None
            } else if intent == last_intent && key == slot.scripted {
                slot.action
            } else {
                match &scripted {
                    Some((id, play)) => scripted_action(&model.skinned, id, *play, time),
                    None => resolve_clip(&model.skinned, intent).map(|clip| Action {
                        player: AnimationPlayer::once(clip, time),
                        speed: 1.0,
                    }),
                }
            };
            let movement = puppet
                .filter(|p| is_movement(intent) || acting || lies_down(intent, p))
                .and_then(|p| movement_clip(&model.skinned, p));
            // T09-881: a clip of the scheme is drawn for a step of the original at least before another takes its place;
            // the clip the simulation asked for goes on in its own time (`hull`s follow the simulation, not this).
            let movement = match movement {
                Some((animation, at)) if !puppet.is_some_and(|p| lies_down(intent, p)) => {
                    let dwell = draws.dwells.entry(id).or_default();
                    if !slot.moving {
                        dwell.forget();
                    }
                    let shown = dwell.pick(animation, time);
                    if shown == animation || slot.player.animation != shown {
                        Some((animation, at))
                    } else {
                        Some((shown, time - slot.player.start))
                    }
                }
                other => other,
            };
            let body = puppet
                .filter(|_| movement.is_some())
                .and_then(|p| body_clip(&model.skinned, p))
                .map(|(animation, at)| AnimationPlayer::looping(animation, time - at));
            let before = slot.layers();
            let acted = match (&before.action, &action) {
                (Some(old), Some(new)) => !old.same(new),
                (old, new) => old.is_some() != new.is_some(),
            };
            // T09-849: an aim or shot clip whose file asks for no blend starts at once.
            let snap = acted && scripted.as_ref().is_some_and(|(_, play)| play.snap);
            if let Some((animation, at)) = movement {
                let changed = slot.player.animation != animation
                    || slot.body.map(|b| b.animation) != body.map(|b| b.animation);
                if snap {
                    slot.fades.clear();
                } else if acted || (slot.moving && changed) {
                    slot.fades.replace(before, time);
                }
                slot.player = if puppet.is_some_and(|p| lies_down(intent, p)) {
                    AnimationPlayer::once(animation, time - at)
                } else {
                    AnimationPlayer::looping(animation, time - at)
                };
            } else {
                // Under an action what already loops goes on.
                let restart = if acting {
                    slot.player.mode != PlayMode::Loop
                } else {
                    intent != last_intent || slot.moving || slot.seated
                };
                if restart {
                    let under = if acting { AnimIntent::Idle } else { intent };
                    slot.player = start_player(&model.skinned, under, slot.life, time);
                }
                // T09-226: a clip that replaces another (a wound over a walk, a stand after a blow) is
                // cross-faded from it over the puppet's lerp time; a seat's clip is not.
                if !snap && (acted || (restart && !slot.seated)) {
                    slot.fades.replace(before, time);
                } else if restart || snap {
                    slot.fades.clear();
                }
            }
            slot.body = body;
            slot.action = action;
            slot.moving = movement.is_some();
            slot.living_intent = Some(intent);
            if intent == AnimIntent::KnockedOut {
                slot.life = None;
            }
            slot.scripted = key;
            slot.seated = false;
        }
        let fading = slot.fades.settle(time, fade_seconds);
        let now = slot.layers();
        let shown = || Faded {
            fades: &slot.fades,
            now,
            seconds: fade_seconds,
        };
        // T09-106: a clip a level script started shows over the puppet's own animation.
        slot.blended = if slot.living_intent.is_some() {
            scripts
                .palette(world, id, &model.skinned, shown(), fade_seconds, time)
                .map(Arc::from)
        } else {
            None
        };
        // T09-020g: the upper-body override that moved parts out of the way (the Pyramid's open
        // doors) shows over the rest, held at its end, so what a shot meets is what is seen.
        // T09-225: a turret's gun is tilted to the way it aims.
        if slot.blended.is_none() {
            let living = slot.living_intent.is_some();
            let opening = world
                .puppet(id)
                .filter(|_| living)
                .filter(|p| p.opening_clip.is_some() || p.opening_from.is_some());
            let pitch = world.gun_pitch(id).filter(|_| living);
            let layered = slot.body.is_some()
                || slot.action.is_some()
                || slot
                    .life
                    .is_some_and(|life| life.animation != slot.player.animation);
            // The cross-fade from what was shown before, while it lasts.
            let bent = model.look.as_ref().filter(|_| bend != (0.0, 0.0));
            if fading || layered || opening.is_some() || pitch.is_some() || bent.is_some() {
                let mut pose = shown().base_pose(&model.skinned, time);
                if let Some(puppet) = opening {
                    // T09-270: the old override goes as the new one comes.
                    let weight = puppet.opening_weight();
                    let now_open = puppet.opening_clip.as_deref();
                    if let Some(clip) = puppet.opening_from.as_deref() {
                        let left = if now_open.is_some() {
                            1.0
                        } else {
                            1.0 - weight
                        };
                        open_over(&mut pose, &model.skinned, clip, left);
                    }
                    if let Some(clip) = now_open {
                        open_over(&mut pose, &model.skinned, clip, weight);
                    }
                }
                if let Some(pitch) = pitch {
                    tilt_gun(&model.skinned, &mut pose, pitch);
                }
                if let Some(params) = bent {
                    bend_spine(&model.skinned, &mut pose, params, bend);
                }
                slot.blended = model
                    .skinned
                    .skeleton
                    .model_transforms(&pose)
                    .ok()
                    .map(Arc::from);
            }
        }
        // T04-023b: kept by the renderer and multiplied and written in the first frame a part is drawn (T09-281),
        // so the parts of a model's coarser levels and a puppet out of view or too far cost a reference, not a
        // multiplication and a GPU write each (a horde of 200 spent 5.3 of 6 ms of this function on those writes).
        let palette = slot.palette(&model.skinned, time);
        if slot.blended.is_some() {
            slot.posed = None;
        } else {
            let at = moment_of(&model.skinned, &slot.player, time);
            if slot.posed.as_ref().is_some_and(|(sent, _)| *sent == at) {
                continue;
            }
            slot.posed = Some((at, Arc::clone(&palette)));
        }
        for i in 0..slot.parts {
            renderer
                .set_bone_palette_shared(slot.first + i, &palette)
                .map_err(|e| e.to_string())?;
        }
    }
    rider::place_riders(renderer, draws, cache, world, time)
}

/// What a puppet or a corpse drawn with a model plays at one time (T06-030: its animation's
/// sound events).
pub(crate) struct Playing<'a> {
    pub id: EntityId,
    /// Its parameter file.
    pub ep_path: &'a str,
    /// The animation's name.
    pub clip: &'a str,
    /// Seconds into this pass of the animation.
    pub phase: f32,
    pub looped: bool,
    /// How many passes of a looping animation came before this one (0 for one played once).
    pub pass: u32,
    pub position: Vec3,
    /// Whether it is an enemy: how far it is heard.
    pub evil: bool,
    /// Whether it is a living puppet and not a body (T04-111: it keeps its alive effects only while it lives).
    pub alive: bool,
    /// The water it stands in, if any (T07-065: its steps splash).
    pub wading: Option<ss2_game::fluids::Wading>,
}

/// One clip something drawn plays, whichever of its layers it is on (T09-905).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Running<'a> {
    /// The animation's name.
    pub clip: &'a str,
    /// Seconds since it began, at its own speed and not wrapped.
    pub since: f32,
    pub looped: bool,
}

/// Every clip the puppet or corpse `id` plays at `time` seconds (T09-905), where [`playing`] gives the one that is
/// heard: what level scripts started on it, its attack or action, the upper-body override, what it stands, moves
/// or lies with and what it plays as long as it lives. One played once over the others is among them until it has faded out; what it lies with, as long as
/// it is drawn.
pub(crate) fn running<'a>(
    draws: &'a PuppetDraws,
    cache: &'a PuppetModelCache,
    world: &'a GameplayWorld,
    id: EntityId,
    time: f32,
) -> Vec<Running<'a>> {
    let mut out = Vec::new();
    let Some(slot) = draws.slots.get(&id) else {
        return out;
    };
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return out;
    };
    let fade = world.macro_blend_seconds(id);
    if slot.living_intent.is_some() {
        out.extend(crate::script_anim::running(world, id, fade));
    }
    out.extend(own_clips(slot, &model.skinned, fade, time));
    out
}

/// The clips of [`running`] that `slot` plays of its own, on every layer.
fn own_clips<'a>(
    slot: &Slot,
    model: &'a SkinnedModelData,
    fade: f32,
    time: f32,
) -> impl Iterator<Item = Running<'a>> {
    let of = |player: &AnimationPlayer, speed: f32| {
        let animation = model.animations.get(player.animation as usize)?;
        // A held first frame never starts.
        player.start.is_finite().then(|| Running {
            clip: &animation.name,
            since: (time - player.start) * speed,
            looped: player.mode == PlayMode::Loop,
        })
    };
    let action = slot.action.as_ref().and_then(|action| {
        let clip = of(&action.player, action.speed.abs())?;
        let last = last_key_time(&model.animations[action.player.animation as usize]);
        let end = if clip.looped {
            ClipEnd::Loop
        } else {
            ClipEnd::FadeOut
        };
        (clip_weight(end, clip.since, last, fade) > 0.0).then_some(clip)
    });
    let body = slot.body.as_ref().and_then(|body| of(body, 1.0));
    // T09-900: under all else what it plays as long as it lives, if that is not what it stands with.
    let life = slot.life.filter(|life| *life != slot.player);
    let life = life.and_then(|life| of(&life, 1.0));
    [action, body, of(&slot.player, 1.0), life]
        .into_iter()
        .flatten()
}

/// How many passes of an animation `length` seconds long came before the one `since` seconds after its start.
pub(crate) fn pass_of(since: f32, length: f32, looped: bool) -> u32 {
    if looped && length > 0.0 {
        // A negative or NaN count is 0.
        (since / length).floor() as u32
    } else {
        0
    }
}

/// What everything drawn with a model plays at `time` seconds. A clip a level script started
/// on a living puppet is what it plays while it runs (T09-198: the swings at the village wall of
/// `1_2` are heard).
pub(crate) fn playing<'a>(
    draws: &'a PuppetDraws,
    cache: &'a PuppetModelCache,
    world: &'a GameplayWorld,
    time: f32,
) -> impl Iterator<Item = Playing<'a>> + 'a {
    draws.slots.iter().filter_map(move |(&id, slot)| {
        let model = cache.models.get(&slot.ep_path)?.as_ref()?;
        let scripted = slot
            .living_intent
            .and_then(|_| script_clip(&model.skinned, world, id));
        let (animation, since, looped) = match scripted {
            Some(clip) => clip,
            None => {
                let (player, speed) = slot
                    .action
                    .map_or((slot.player, 1.0), |a| (a.player, a.speed.abs()));
                (
                    model.skinned.animations.get(player.animation as usize)?,
                    // A held first frame never starts.
                    player
                        .start
                        .is_finite()
                        .then_some((time - player.start) * speed)?,
                    player.mode == PlayMode::Loop,
                )
            }
        };
        let phase = if looped && animation.duration > 0.0 {
            since.rem_euclid(animation.duration)
        } else {
            since.clamp(0.0, animation.duration.max(0.0))
        };
        Some(Playing {
            id,
            ep_path: &slot.ep_path,
            clip: &animation.name,
            phase,
            looped,
            pass: pass_of(since, animation.duration, looped),
            position: slot.transform.w_axis.truncate(),
            // A body is no longer on the roster: only an enemy's is noisy.
            evil: world
                .puppet(id)
                .is_none_or(|p| p.alignment == Alignment::Evil),
            alive: world.puppet(id).is_some(),
            wading: world.puppet_wading(id),
        })
    })
}

/// The newest clip a level script has running on `id`, how long it has run and whether it
/// repeats; `None` when there is none or it is over.
fn script_clip<'a>(
    model: &'a SkinnedModelData,
    world: &GameplayWorld,
    id: EntityId,
) -> Option<(&'a SkeletalAnimation, f32, bool)> {
    let listed = world.macro_animations(id).last()?;
    let animation = model
        .animations
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&listed.clip))?;
    let since = (world.macro_clock_seconds()
        - GameplayWorld::macro_tick_seconds(listed.started_tick))
        * crate::script_anim::pace(listed)
        + listed.offset.max(0.0);
    let looped = listed.mode == MacroAnimMode::Loop;
    (looped || since <= animation.duration).then_some((animation, since, looped))
}

/// Where the bones of the living puppet `id` are in the world as it is drawn at `time` seconds (T04-054: its flames
/// sit on them); empty when it is not drawn with a model.
pub(crate) fn bone_positions(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    time: f32,
) -> Vec<Vec3> {
    let Some(slot) = draws.slots.get(&id) else {
        return Vec::new();
    };
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return Vec::new();
    };
    let palette = slot.palette(&model.skinned, time);
    crate::combat_particles::bone_points(slot.transform, &model.skinned.skeleton, &palette)
}

/// What the pose scan (T09-881) reads of a drawn body at `time`: the draw's model-to-world matrix, every bone's matrix in
/// the model's space as drawn, and the names of the clip it plays and of the action clip over it, and how far into the first one it is. `None` when `id` is not
/// drawn with a model.
#[cfg(test)]
pub(crate) type DrawnPose = (Mat4, Arc<[Mat4]>, String, Option<String>, f32);

/// See [`DrawnPose`].
#[cfg(test)]
pub(crate) fn drawn_pose(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    time: f32,
) -> Option<DrawnPose> {
    let slot = draws.slots.get(&id)?;
    let model = cache.models.get(&slot.ep_path)?.as_ref()?;
    let name = |clip: u32| {
        model
            .skinned
            .animations
            .get(clip as usize)
            .map_or_else(|| "?".to_string(), |a| a.name.clone())
    };
    Some((
        slot.transform,
        slot.palette(&model.skinned, time),
        name(slot.player.animation),
        slot.action.map(|a| name(a.player.animation)),
        time - slot.player.start,
    ))
}

/// What the clip of the body `id` alone (its own clips and the fade from the last ones, none of the bends and tilts laid over
/// them) puts the bones at, `time` seconds in, in the order of [`drawn_pose`]'s matrices: for the pose scan to tell a stroke of
/// the animation from a jump of ours (T09-882).
#[cfg(test)]
pub(crate) fn drawn_clip_pose(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    time: f32,
    fade_seconds: f32,
) -> Option<Vec<Mat4>> {
    use crate::script_anim::Base as _;
    let slot = draws.slots.get(&id)?;
    let model = cache.models.get(&slot.ep_path)?.as_ref()?;
    let faded = crate::script_anim::Faded {
        fades: &slot.fades,
        now: slot.layers(),
        seconds: fade_seconds,
    };
    model
        .skinned
        .skeleton
        .model_transforms(&faded.base_pose(&model.skinned, time))
        .ok()
}

/// The names of the bones of the body `id` is drawn with, in the order of [`drawn_pose`]'s matrices.
#[cfg(test)]
pub(crate) fn drawn_bone_names(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
) -> Vec<String> {
    let Some(slot) = draws.slots.get(&id) else {
        return Vec::new();
    };
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return Vec::new();
    };
    let skeleton = &model.skinned.skeleton;
    (0..skeleton.bones().len())
        .map(|i| skeleton.bone_name(i).unwrap_or("?").to_string())
        .collect()
}

/// The keys of one bone in one clip of the body `id` is drawn with, as text lines, for the pose scan (T09-882): the time and
/// the value of every translation and rotation key.
#[cfg(test)]
pub(crate) fn drawn_keys(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    clip: &str,
    bone: &str,
) -> Vec<String> {
    let Some(slot) = draws.slots.get(&id) else {
        return Vec::new();
    };
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return Vec::new();
    };
    let skinned = &model.skinned;
    let Some(a) = skinned.animations.iter().find(|a| a.name == clip) else {
        return vec![format!("no clip {clip}")];
    };
    let mut out = vec![format!("clip {clip} length {:.4}", a.duration)];
    for track in &a.tracks {
        if skinned.skeleton.bone_name(track.bone as usize) != Some(bone) {
            continue;
        }
        for k in &track.translations {
            out.push(format!("T {:.5} {:?}", k.time, k.value));
        }
        for k in &track.rotations {
            out.push(format!("R {:.5} {:?}", k.time, k.value));
        }
    }
    out
}

/// What the clips of the body `id` is drawn with do at their seams, for the pose scan (T09-881): for each clip its name, its
/// length, the time of its last key, how far its pose at the end is from its pose at the start (degrees of the largest turn,
/// metres of the largest shift of a bone), how long it stands still at the start and at the end, seconds, and its largest
/// step between two 1/240 s apart poses (degrees).
#[cfg(test)]
pub(crate) fn drawn_clip_facts(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
) -> Vec<(String, [f32; 7])> {
    let Some(slot) = draws.slots.get(&id) else {
        return Vec::new();
    };
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return Vec::new();
    };
    let skinned = &model.skinned;
    let mut out = Vec::new();
    for a in &skinned.animations {
        let last_key = a
            .tracks
            .iter()
            .flat_map(|t| {
                t.translations
                    .iter()
                    .map(|k| k.time)
                    .chain(t.rotations.iter().map(|k| k.time))
            })
            .fold(0.0_f32, f32::max);
        let gap = |p: &[BoneTransform], q: &[BoneTransform]| {
            let mut turn = 0.0_f32;
            let mut shift = 0.0_f32;
            for (x, y) in p.iter().zip(q) {
                turn = turn.max(x.rotation.angle_between(y.rotation).to_degrees());
                shift = shift.max(x.translation.distance(y.translation));
            }
            (turn, shift)
        };
        let first = a.local_pose(&skinned.skeleton, 0.0);
        let end = a.local_pose(&skinned.skeleton, (a.duration - 1e-4).max(0.0));
        let (seam_deg, seam_m) = gap(&first, &end);
        let steps = ((a.duration * 240.0).ceil() as usize).max(1);
        let mut previous = first.clone();
        let (mut still_start, mut still_end, mut biggest) = (None::<f32>, 0.0_f32, 0.0_f32);
        for i in 1..=steps {
            let t = (i as f32 / 240.0).min(a.duration - 1e-4).max(0.0);
            let pose = a.local_pose(&skinned.skeleton, t);
            let (turn, shift) = gap(&previous, &pose);
            biggest = biggest.max(turn);
            if turn < 0.01 && shift < 1e-4 {
                still_end += 1.0 / 240.0;
            } else {
                still_start.get_or_insert((i - 1) as f32 / 240.0);
                still_end = 0.0;
            }
            previous = pose;
        }
        out.push((
            a.name.clone(),
            [
                a.duration,
                last_key,
                seam_deg,
                seam_m,
                still_start.unwrap_or(a.duration),
                still_end,
                biggest,
            ],
        ));
    }
    out
}

/// Where the bones `names` of the puppet `id` (the one with the parameter file `ep_path`) were as it burst apart:
/// each bone's matrix to the model's space, as it was drawn at `time` seconds (T09-390: the debris its model places
/// on a bone starts there). A puppet no longer drawn is posed at rest. A name the skeleton does not have is left out.
pub(crate) fn bone_poses(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    ep_path: &str,
    names: &[String],
    time: f32,
) -> Vec<(String, Mat4)> {
    let slot = draws.slots.get(&id).filter(|s| s.ep_path == ep_path);
    let Some(Some(model)) = cache
        .models
        .get(slot.map_or(ep_path, |s| s.ep_path.as_str()))
    else {
        return Vec::new();
    };
    let palette = match slot {
        Some(slot) => slot.palette(&model.skinned, time),
        None => model
            .skinned
            .skeleton
            .model_transforms(&model.skinned.skeleton.rest_pose())
            .unwrap_or_default()
            .into(),
    };
    let skeleton = &model.skinned.skeleton;
    names
        .iter()
        .filter_map(|name| {
            let bone = (0..skeleton.bones().len()).find(|&i| {
                skeleton
                    .bone_name(i)
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })?;
            Some((name.clone(), *palette.get(bone)?))
        })
        .collect()
}

/// Where the slot `name` of the model of the puppet `id` (`None`: the model itself) is in the world as it is drawn
/// at `time` seconds (T09-014: the effects its animations play there), the stretches included; `None` when it is not
/// drawn with a model that has the slot.
pub(crate) fn slot_matrix(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    id: EntityId,
    name: Option<&str>,
    time: f32,
) -> Option<Mat4> {
    let slot = draws.slots.get(&id)?;
    let Some(name) = name else {
        return Some(slot.transform);
    };
    let model = cache.models.get(&slot.ep_path)?.as_ref()?;
    let at = model
        .skinned
        .attachments
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name))?;
    let palette = slot.palette(&model.skinned, time);
    attachment_transform(slot.transform, &palette, at.bone, at.local_matrix())
}

/// What a corpse plays, once and then held: the fall its scheme chose, else a clip named for
/// death, else nothing new (the first frame of the model's own animation, held still).
fn corpse_player(skinned: &SkinnedModelData, clip: Option<&str>, start: f32) -> AnimationPlayer {
    let chosen = clip.and_then(|name| {
        let index = skinned
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))?;
        u32::try_from(index).ok()
    });
    match chosen.or_else(|| resolve_clip(skinned, AnimIntent::Death)) {
        Some(clip) => AnimationPlayer::once(clip, start),
        None => AnimationPlayer::held(skinned.default_animation),
    }
}

/// Whether `action` still has an attack's clip, started for `intent`, left to play at `time`.
fn attack_playing(
    skinned: &SkinnedModelData,
    intent: AnimIntent,
    action: Option<&Action>,
    time: f32,
) -> bool {
    matches!(intent, AnimIntent::AttackMelee | AnimIntent::AttackShoot)
        && action.is_some_and(|action| {
            action.player.mode == PlayMode::Once
                && skinned
                    .animations
                    .get(action.player.animation as usize)
                    .is_some_and(|a| time - action.player.start < a.duration)
        })
}

/// Whether `intent` only says how the puppet stands or moves, so the movement clip of its model's
/// moving-animation scheme shows (T09-105).
fn is_movement(intent: AnimIntent) -> bool {
    matches!(
        intent,
        AnimIntent::Idle
            | AnimIntent::Walk
            | AnimIntent::Run
            | AnimIntent::TurnLeft
            | AnimIntent::TurnRight
    )
}

/// Whether `puppet` is knocked out and falls, lies or gets up with a clip of its own (T09-066).
fn lies_down(intent: AnimIntent, puppet: &PuppetRuntime) -> bool {
    intent == AnimIntent::KnockedOut && puppet.locomotion.plays_once()
}

/// The animation of `skinned` and the time into it that `puppet`'s movement asks for; `None` when
/// its model has no moving-animation scheme or not that clip (the intent's clip shows then).
fn movement_clip(skinned: &SkinnedModelData, puppet: &PuppetRuntime) -> Option<(u32, f32)> {
    let playing = puppet.locomotion.playing()?;
    let index = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(&playing.clip))?;
    Some((u32::try_from(index).ok()?, playing.time()))
}

/// The upper-body override clip of `puppet`'s movement and the time into it. A body with armour
/// of its own has its override laid by [`open_over`] instead (T09-020g).
fn body_clip(skinned: &SkinnedModelData, puppet: &PuppetRuntime) -> Option<(u32, f32)> {
    let (clip, at) = puppet.locomotion.body()?;
    if puppet.tools.has_armour() {
        return None;
    }
    let index = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(clip))?;
    Some((u32::try_from(index).ok()?, at))
}

/// T09-020g: lay clip `clip` of `skinned` over `pose` at its last frame; nothing when the model
/// has no such clip.
fn open_over(pose: &mut [BoneTransform], skinned: &SkinnedModelData, clip: &str, weight: f32) {
    let found = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(clip));
    if let Some(anim) = found {
        let end = skinned.animations[anim].duration;
        lay_over(pose, skinned, anim, end, false, weight);
    }
}

/// The `.cb` animation a puppet plays now and how, when its intent is [`AnimIntent::Scripted`].
fn scripted_play(puppet: &PuppetRuntime) -> Option<(String, ClipPlay)> {
    if puppet.anim != AnimIntent::Scripted {
        return None;
    }
    let id = puppet.actions.animation()?.to_string();
    Some((id, puppet.actions.animation_play()))
}

/// The model-to-world matrix a living slot's draw is to have: its puppet's place and heading (`None` for a corpse slot,
/// whose draw never moves, or a puppet that is gone). `turned` is how far its model is still behind its body, radians
/// (T09-103).
fn wanted_transform(slot: &Slot, puppet: Option<&PuppetRuntime>, turned: f32) -> Option<Mat4> {
    slot.living_intent?;
    let mut transform = puppet?.world_from_model();
    if turned != 0.0 {
        transform *= Mat4::from_rotation_y(turned);
    }
    Some(transform)
}

/// [`wanted_transform`] when it is not where the slot is.
#[cfg(test)]
fn moved_transform(slot: &Slot, puppet: Option<&PuppetRuntime>, turned: f32) -> Option<Mat4> {
    wanted_transform(slot, puppet, turned).filter(|m| *m != slot.transform)
}

/// Every drawn puppet's and corpse's held models (module docs, "Held models"), posed at `time` on
/// the bone they follow in the puppet's current animation: plain world batches, one per held
/// part, for the caller to send with the world (`crate::level_session::pose_attachments`'s
/// `extra`). Empty when no drawn puppet holds anything.
pub(crate) fn attachment_batches(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    time: f32,
) -> Vec<WorldBatch> {
    let mut batches = Vec::new();
    for (transform, ep_path) in draws.statics.values() {
        for part in cache.statics.get(ep_path).into_iter().flatten() {
            batches.push(WorldBatch {
                mesh: part.mesh,
                texture: part.texture,
                tint: part.tint,
                alpha_cutoff: part.alpha_cutoff,
                instances: vec![*transform],
                lightmap: None,
                shade: part.shade.clone(),
                passes: part.passes.clone(),
            });
        }
    }
    for slot in draws.slots.values() {
        let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
            continue;
        };
        if !model
            .held
            .iter()
            .any(|held| slot_shown(&held.name, held.shown, &slot.shown))
        {
            continue;
        }
        let palette = slot.palette(&model.skinned, time);
        for held in &model.held {
            if !slot_shown(&held.name, held.shown, &slot.shown) {
                continue;
            }
            let Some(world) =
                attachment_transform(slot.transform, &palette, held.bone, held.offset)
            else {
                continue;
            };
            for part in &held.parts {
                batches.push(WorldBatch {
                    mesh: part.mesh,
                    texture: part.texture,
                    tint: part.tint,
                    alpha_cutoff: part.alpha_cutoff,
                    instances: vec![world],
                    lightmap: None,
                    shade: part.shade.clone(),
                    passes: part.passes.clone(),
                });
            }
        }
    }
    batches
}

/// The character tools in the hands of every drawn puppet and body (module docs, "Character
/// tools in hand"), posed at `time`: those `held` says it holds, each with how far it has grown
/// (0 to 1). Plain world batches, like [`attachment_batches`]'.
pub(crate) fn tool_batches(
    draws: &PuppetDraws,
    cache: &PuppetModelCache,
    time: f32,
    held: impl Fn(EntityId) -> Vec<(String, f32)>,
) -> Vec<WorldBatch> {
    let mut batches = Vec::new();
    for (&id, slot) in &draws.slots {
        let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
            continue;
        };
        let tools = held(id);
        if tools.is_empty() {
            continue;
        }
        let palette = slot.palette(&model.skinned, time);
        for (path, size) in &tools {
            let Some(Some(look)) = cache.tools.get(&path.to_ascii_lowercase()) else {
                continue;
            };
            let Some((bone, offset)) = tool_place(&model.skinned, look) else {
                continue;
            };
            let offset = offset * Mat4::from_scale(Vec3::splat(look.stretch * size)) * look.local;
            let Some(world) = attachment_transform(slot.transform, &palette, bone, offset) else {
                continue;
            };
            for part in look.parts.iter() {
                batches.push(WorldBatch {
                    mesh: part.mesh,
                    texture: part.texture,
                    tint: part.tint,
                    alpha_cutoff: part.alpha_cutoff,
                    instances: vec![world],
                    lightmap: None,
                    shade: part.shade.clone(),
                    passes: part.passes.clone(),
                });
            }
        }
    }
    batches
}

/// Where a tool hangs on `skinned` (`AttachTool`, `docs/re/puppet-tools.md` section 4): the bone
/// and offset of the model's attachment slot the tool names, else its target bone and its own
/// offset. `None` when the model has neither.
fn tool_place(skinned: &SkinnedModelData, look: &ToolLook) -> Option<(usize, Mat4)> {
    if !look.slot.is_empty()
        && let Some(slot) = skinned
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&look.slot))
    {
        return Some((
            slot.bone,
            Mat4::from_rotation_translation(slot.offset.rotation, slot.offset.translation),
        ));
    }
    if look.bone.is_empty() {
        return None;
    }
    let bone = skinned.skeleton.index_of_name(&look.bone).or_else(|| {
        (0..skinned.skeleton.bones().len()).find(|&i| {
            skinned
                .skeleton
                .bone_name(i)
                .is_some_and(|n| n.eq_ignore_ascii_case(&look.bone))
        })
    })?;
    Some((bone, look.offset))
}

#[path = "puppet_ghost.rs"]
mod ghost;
pub(crate) use ghost::{GhostSlot, add_ghost, hide_ghost, place_ghost};

/// What a puppet plays as long as it lives (T09-900).
#[path = "puppet_life.rs"]
mod life;
pub(crate) use life::Life;
#[path = "puppet_player.rs"]
mod player;
#[cfg(test)]
pub(crate) use player::load_body;
pub(crate) use player::{
    PlayerBody, keep_seats, plan_held, plan_tools, preload_body, preload_held, preload_look,
};
#[path = "puppet_rider.rs"]
mod rider;

#[cfg(test)]
mod tests {
    /// Data-gated: the footballer's file shows the `Ball` slot his model hides and fills.
    #[test]
    fn the_footballers_file_shows_his_ball() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let ep = "Content/SeriousSam2/Databases/Puppets/Enemies/Footballer.ep";
        let path = ss2_vfs::VfsPath::new(ep).unwrap();
        let shown = super::shown_attachments(&vfs, &path);
        assert_eq!(shown, ["Ball"]);
        let model = super::resolve_model_path(&vfs, &path).unwrap();
        let model = ss2_vfs::VfsPath::new(&model).unwrap();
        let options = ss2_world::load::LoadOptions::default();
        let built = ss2_world::load::load_standalone_model(&vfs, &model, &options).unwrap();
        let mut skinned = built.skinned.unwrap();
        super::show_attachments(&mut skinned.attachments, &shown);
        let ball = skinned
            .attachments
            .iter()
            .find(|a| a.name == "Ball")
            .unwrap();
        assert!(!ball.hidden && ball.model.is_some());
    }

    /// T09-850: a clip event hides a slot that is drawn and shows one that is not.
    #[test]
    fn a_clip_event_overrides_the_slot_s_own_visibility() {
        let events = std::collections::BTreeMap::from([("Ball".to_string(), false)]);
        assert!(!super::slot_shown("ball", true, &events));
        assert!(super::slot_shown("Bat", true, &events));
        assert!(!super::slot_shown("Bat", false, &events));
    }

    /// T09-849: the parameter file's default attachments are drawn though the model hides them.
    #[test]
    fn a_slot_the_parameter_file_shows_is_not_hidden() {
        let slot = |name: &str| super::Attachment {
            name: name.to_string(),
            bone: 0,
            offset: ss2_render_api::skinning::BoneTransform::new(
                ss2_core::math::Quat::IDENTITY,
                ss2_core::math::Vec3::ZERO,
            ),
            stretch: ss2_core::math::Vec3::ONE,
            model: None,
            hidden: true,
        };
        let mut slots = [slot("Ball"), slot("Barrel01")];
        super::show_attachments(&mut slots, &["ball".to_string()]);
        assert!(!slots[0].hidden && slots[1].hidden);
    }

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
        // T09-886: one placed with a model of its own.
        let own = ss2_game::model_clips::own_model_params(path.as_str(), "Models/Own.mdl");
        let own = VfsPath::new(&own).unwrap();
        assert_eq!(
            resolve_model_path(&vfs, &own).as_deref(),
            Some("models/own.mdl")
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

    // ---- T09-004: clip-name resolution, with fallback ------------------------------------------

    /// A model naming exactly `names`, built on [`ss2_world::scene::test_skinned_bar`]'s own
    /// skeleton/mesh (irrelevant to [`resolve_clip`], which only ever reads `.animations`).
    fn model_with_clips(names: &[&str]) -> SkinnedModelData {
        let mut model = ss2_world::scene::test_skinned_bar();
        model.animations = names
            .iter()
            .map(|n| ss2_world::scene::SkeletalAnimation {
                name: n.to_string(),
                duration: 1.0,
                tracks: Vec::new(),
            })
            .collect();
        model.default_animation = 0;
        model
    }

    #[test]
    fn an_exact_case_insensitive_name_wins_over_a_mere_substring() {
        // "KnockoutHard" contains "knockout" too, but the exact name wins.
        let model = model_with_clips(&["KnockoutHard", "knockout"]);
        assert_eq!(resolve_clip(&model, AnimIntent::KnockedOut), Some(1));
    }

    #[test]
    fn a_substring_match_is_used_when_no_exact_name_exists() {
        // The retail convention: `Knockdown_Front` for knock-out, never the bare word alone.
        let model = model_with_clips(&["Idle", "Knockdown_Front"]);
        assert_eq!(resolve_clip(&model, AnimIntent::KnockedOut), Some(1));
    }

    #[test]
    fn an_attack_clip_plays_out_before_the_puppet_stands_again() {
        let model = model_with_clips(&["Idle", "Melee"]);
        let action = Action {
            player: start_player(&model, AnimIntent::AttackMelee, None, 2.0),
            speed: 1.0,
        };
        let length = model.animations[1].duration;
        let at = |intent, time| attack_playing(&model, intent, Some(&action), time);
        assert!(at(AnimIntent::AttackMelee, 2.0 + 0.5 * length));
        assert!(!at(AnimIntent::AttackMelee, 2.0 + length));
        assert!(!at(AnimIntent::Idle, 2.0));
    }

    #[test]
    fn a_missing_clip_resolves_to_none_so_the_caller_can_fall_back_to_idle() {
        let model = model_with_clips(&["Idle", "Walk"]);
        assert_eq!(resolve_clip(&model, AnimIntent::AttackMelee), None);
        assert_eq!(resolve_clip(&model, AnimIntent::Death), None);
    }

    /// T03-104: a pose is worked out and sent once for each moment of a clip: a body at the end of its fall is not
    /// posed again, and what asks for its bones in the frame is given the pose that was sent.
    #[test]
    fn a_body_that_lies_still_is_posed_once() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((16, 16)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let id = EntityId::new(1, 0);
        let mut cache = PuppetModelCache::new();
        cache.models.insert(
            "body.ep".to_string(),
            Some(PuppetModel {
                skinned: model_with_clips(&["Idle", "Death"]),
                look: None,
                life: Life::default(),
                draws: Vec::new(),
                held: Vec::new(),
                bounds: None,
            }),
        );
        let mut draws = PuppetDraws::default();
        draws.slots.insert(
            id,
            Slot {
                first: 0,
                parts: 0,
                transform: Mat4::IDENTITY,
                ep_path: "body.ep".to_string(),
                player: AnimationPlayer::once(1, 0.0),
                action: None,
                living_intent: None,
                shown: BTreeMap::new(),
                scripted: None,
                moving: false,
                life: None,
                body: None,
                fades: Fades::default(),
                blended: None,
                posed: None,
                seated: false,
            },
        );
        let world = GameplayWorld::new();
        let mut scripts = ScriptAnims::default();
        let mut posed_at = |draws: &mut PuppetDraws, time: f32| {
            pose(&mut renderer, draws, &cache, &world, &mut scripts, time).unwrap();
            let slot = &draws.slots[&id];
            let (_, sent) = slot.posed.clone().expect("its own clip alone");
            let model = cache.models["body.ep"].as_ref().unwrap();
            assert_eq!(
                sent.as_ref(),
                model.skinned.palette_of(&slot.player, time).as_slice()
            );
            assert!(Arc::ptr_eq(&sent, &slot.palette(&model.skinned, time)));
            sent
        };
        let falling = posed_at(&mut draws, 0.5);
        let lies = posed_at(&mut draws, 1.5);
        assert!(!Arc::ptr_eq(&falling, &lies), "it fell on");
        assert!(Arc::ptr_eq(&lies, &posed_at(&mut draws, 9.0)));
    }

    /// The draw of a walking puppet follows it: `moved_transform` reports the puppet's new matrix
    /// only for a living slot whose puppet has moved (a corpse slot, a standing puppet and a
    /// vanished one all stay put). Without the follow, the model stayed at its last-rebuild
    /// position while the real puppet attacked from elsewhere.
    /// T09-128: a death or a spawn builds every draw anew; a blow the others are in the middle of goes on.
    #[test]
    fn a_new_build_goes_on_with_the_clips_of_the_living() {
        let model = model_with_clips(&["Idle", "Attack"]);
        let slot = |living: bool| Slot {
            first: 0,
            parts: 1,
            transform: Mat4::IDENTITY,
            ep_path: String::new(),
            player: model.default_player(),
            action: None,
            living_intent: living.then_some(AnimIntent::Idle),
            shown: std::collections::BTreeMap::new(),
            scripted: None,
            moving: false,
            life: None,
            body: None,
            fades: Fades::default(),
            blended: None,
            posed: None,
            seated: false,
        };
        let mut old = slot(true);
        old.living_intent = Some(AnimIntent::AttackMelee);
        old.player = AnimationPlayer::looping(0, 3.0);
        old.action = Some(Action {
            player: AnimationPlayer::once(1, 4.0),
            speed: 1.0,
        });
        old.fades.replace(slot(true).layers(), 4.0);

        let mut new = slot(true);
        new.first = 7;
        new.go_on_from(&old, 5.0);
        assert_eq!(new.first, 7, "its place in the new pool is its own");
        assert_eq!(new.living_intent, Some(AnimIntent::AttackMelee));
        assert_eq!(new.player.start, 3.0);
        assert!(new.action.expect("the blow").same(&old.action.unwrap()));
        assert!(new.fades.settle(4.1, 0.2));

        // One that died fades from the blow, and keeps its own death clip.
        let mut dead = slot(false);
        dead.go_on_from(&old, 5.0);
        assert!(dead.living_intent.is_none() && dead.action.is_none());
        assert!(dead.fades.settle(5.1, 0.2));
    }

    #[test]
    fn a_living_slot_follows_its_puppet_and_a_corpse_slot_does_not() {
        let model = model_with_clips(&["Idle"]);
        let mut world = ss2_game::entities::GameplayWorld::new();
        let record = ss2_sim::Record::new(1, "SLeggedCharacterEntity")
            .member(
                "CEntityProperties",
                "4",
                ss2_sim::RecordValue::Text("Beheader".into()),
            )
            .member("CEntity", "1", ss2_sim::RecordValue::Int(1))
            .member(
                "SPuppetEntity",
                "en_slHealth",
                ss2_sim::RecordValue::Int(10),
            )
            .member(
                "SPuppetEntity",
                "en_slHealthMax",
                ss2_sim::RecordValue::Int(10),
            );
        let id = world.spawn_records(&[record]).entities[0].1.unwrap();
        let placed = world.puppet(id).unwrap().model_transform;
        let slot = |living: bool| Slot {
            first: 0,
            parts: 1,
            transform: placed,
            ep_path: String::new(),
            player: model.default_player(),
            action: None,
            living_intent: living.then_some(AnimIntent::Idle),
            shown: std::collections::BTreeMap::new(),
            scripted: None,
            moving: false,
            life: None,
            body: None,
            fades: Fades::default(),
            blended: None,
            posed: None,
            seated: false,
        };

        assert_eq!(moved_transform(&slot(true), world.puppet(id), 0.0), None);
        let moved = Mat4::from_translation(Vec3::new(5.0, 0.0, 9.0));
        world.puppet_mut(id).unwrap().model_transform = moved;
        assert_eq!(
            moved_transform(&slot(true), world.puppet(id), 0.0),
            Some(moved)
        );
        assert_eq!(moved_transform(&slot(false), world.puppet(id), 0.0), None);
        assert_eq!(moved_transform(&slot(true), None, 0.0), None);
        // A puppet that only turned on the spot (T09-097) is redrawn with its live rotation too.
        let (_, rotation, position) = placed.to_scale_rotation_translation();
        let turned = Mat4::from_rotation_translation(
            ss2_core::math::Quat::from_rotation_y(0.5) * rotation,
            position,
        );
        world.puppet_mut(id).unwrap().model_transform = turned;
        assert_eq!(
            moved_transform(&slot(true), world.puppet(id), 0.0),
            Some(turned)
        );
        // T09-147: a stretched puppet is drawn at its stretch: the draw's matrix scales it about
        // its feet.
        world.puppet_mut(id).unwrap().stretch = 3.0;
        let drawn = moved_transform(&slot(true), world.puppet(id), 0.0).expect("redrawn");
        assert_eq!(drawn.transform_point3(Vec3::ZERO), position);
        assert!(
            (drawn.transform_point3(Vec3::Y * 2.0) - (position + Vec3::Y * 6.0)).length() < 1e-5
        );
    }

    /// T09-905: the clips under an action go on beside it; an action is over once it has faded out.
    #[test]
    fn a_body_plays_the_clips_of_all_its_layers() {
        let mut model = model_with_clips(&["Run", "Fire", "Blink"]);
        model.animations[0].duration = 3.0;
        let mut slot = Slot {
            first: 0,
            parts: 1,
            transform: Mat4::IDENTITY,
            ep_path: String::new(),
            player: AnimationPlayer::looping(0, 0.0),
            action: Some(Action {
                player: AnimationPlayer::once(1, 5.0),
                speed: 2.0,
            }),
            living_intent: Some(AnimIntent::Scripted),
            shown: std::collections::BTreeMap::new(),
            scripted: None,
            moving: true,
            life: None,
            body: None,
            fades: Fades::default(),
            blended: None,
            posed: None,
            seated: false,
        };
        let at = |slot: &Slot, time: f32| {
            let clips = own_clips(slot, &model, 0.2, time);
            clips
                .map(|c| (c.clip.to_owned(), c.since, c.looped))
                .collect::<Vec<_>>()
        };
        let run = |since| ("Run".to_owned(), since, true);
        let fire = ("Fire".to_owned(), 0.5, false);
        assert_eq!(at(&slot, 5.25), [fire, run(5.25)]);
        // Its second is over after half of one at this speed, and then it fades.
        assert_eq!(at(&slot, 5.55).len(), 2, "fading out");
        assert_eq!(at(&slot, 5.75), [run(5.75)]);
        // What it plays as long as it lives, once also when it is all it plays.
        let blink = AnimationPlayer::looping(2, 1.0);
        slot.life = Some(blink);
        assert_eq!(at(&slot, 6.0), [run(6.0), ("Blink".to_owned(), 5.0, true)]);
        slot.player = blink;
        assert_eq!(at(&slot, 6.0).len(), 1);
        slot.life = None;
        // What a body lies with is held.
        slot.action = None;
        slot.player = AnimationPlayer::once(1, 0.0);
        assert_eq!(at(&slot, 60.0).len(), 1);
    }

    #[test]
    fn start_player_falls_back_to_the_model_s_own_idle_when_the_intent_s_clip_is_missing() {
        let model = model_with_clips(&["Idle"]);
        assert_eq!(
            start_player(&model, AnimIntent::AttackMelee, None, 5.0),
            model.default_player(),
            "no 'melee'-ish clip exists, so this is just the model's own idle player"
        );
    }

    /// T09-900: a helicopter has no clip to stand in; its rotor turns instead of its gun being held at its first shot.
    #[test]
    fn what_does_not_walk_plays_the_clip_of_being_alive() {
        let life = Some(AnimationPlayer::looping(1, 2.0));
        let flies = model_with_clips(&["Fire_Left", "Fly"]);
        let now = start_player(&flies, AnimIntent::Idle, life, 5.0);
        assert_eq!(Some(now), life);
        assert_eq!(
            start_player(&flies, AnimIntent::Idle, None, 5.0),
            flies.default_player()
        );
        // One that has a clip to stand in stands in it.
        let walks = model_with_clips(&["Idle", "Key_Rotate"]);
        let now = start_player(&walks, AnimIntent::Walk, life, 5.0);
        assert_eq!(now, walks.default_player());
    }

    #[test]
    fn start_player_loops_locomotion_and_plays_everything_else_once() {
        let model = model_with_clips(&[
            "Idle",
            "Walk",
            "Run",
            "TurnLeft",
            "TurnRight",
            "Melee",
            "Fire",
            "Wound",
            "Knockdown",
            "Death",
        ]);
        for looping in [
            AnimIntent::Idle,
            AnimIntent::Walk,
            AnimIntent::Run,
            AnimIntent::TurnLeft,
            AnimIntent::TurnRight,
        ] {
            assert_eq!(
                start_player(&model, looping, None, 3.0).mode,
                PlayMode::Loop
            );
        }
        // The standing turn (T09-097) plays the model's own turn clip, else its idle.
        assert_eq!(resolve_clip(&model, AnimIntent::TurnLeft), Some(3));
        assert_eq!(resolve_clip(&model, AnimIntent::TurnRight), Some(4));
        let without = model_with_clips(&["Idle", "Walk"]);
        assert_eq!(resolve_clip(&without, AnimIntent::TurnLeft), None);
        for once in [
            AnimIntent::AttackMelee,
            AnimIntent::AttackShoot,
            AnimIntent::KnockedOut,
            AnimIntent::Death,
        ] {
            assert_eq!(start_player(&model, once, None, 3.0).mode, PlayMode::Once);
        }
    }

    /// Data-gated: how many of `2_3_branchester`'s distinct puppet models name a clip
    /// [`resolve_clip`] matches for walking, an attack (melee or shoot) and death (module docs'
    /// own data probe: death is rarely a literally-named clip in this data, so that count is only
    /// reported, never asserted against). No GPU needed: `resolve_model_path` plus
    /// `load_standalone_model` alone, the same VFS-only path `most_of_branchester_s_puppets_
    /// resolve_a_model_path` already uses. Skips cleanly without `SS2_DATA_DIR`.
    #[test]
    fn branchester_s_puppet_models_clip_coverage() {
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
        // Most of a level's enemies are made by its spawners (the placed ones are dormant
        // templates): start every spawner so the live roster has the level's real puppets.
        let effective = ss2_game::difficulty::Effective::new(
            ss2_game::difficulty::DifficultyTable::PC.get(ss2_game::difficulty::Difficulty::Normal),
            &ss2_game::difficulty::CoopScaling::NONE,
            1,
        )
        .unwrap();
        let spawners: Vec<_> = world.spawner_ids().collect();
        for id in spawners {
            world.trigger_spawner_simple(id, &effective);
        }
        for _ in 0..100 {
            world.think_spawners(0.1);
        }

        let mut models = std::collections::BTreeSet::new();
        let (mut walk, mut attack, mut death, mut turn) = (0, 0, 0, 0);
        for puppet in world.alive_puppets() {
            let Some(ep) = puppet.params_path.as_deref() else {
                continue;
            };
            let Some(model_path) = VfsPath::new(ep)
                .ok()
                .and_then(|p| resolve_model_path(&vfs, &p))
            else {
                continue;
            };
            if !models.insert(model_path.clone()) {
                continue; // already counted this one (many puppets share a model).
            }
            let Some(mp) = VfsPath::new(&model_path).ok() else {
                continue;
            };
            let Ok(built) = load_standalone_model(&vfs, &mp, &LoadOptions::default()) else {
                continue;
            };
            let Some(skinned) = built.skinned else {
                continue;
            };
            if resolve_clip(&skinned, AnimIntent::Walk).is_some() {
                walk += 1;
            }
            if resolve_clip(&skinned, AnimIntent::AttackMelee).is_some()
                || resolve_clip(&skinned, AnimIntent::AttackShoot).is_some()
            {
                attack += 1;
            }
            if resolve_clip(&skinned, AnimIntent::Death).is_some() {
                death += 1;
            }
            if resolve_clip(&skinned, AnimIntent::TurnLeft).is_some()
                && resolve_clip(&skinned, AnimIntent::TurnRight).is_some()
            {
                turn += 1;
            }
        }
        let total = models.len();
        eprintln!(
            "2_3_branchester: {total} distinct puppet models, {walk} with a walk clip, \
             {attack} with an attack clip, {death} with a death clip, {turn} with turn clips"
        );
        assert!(total > 0, "no puppet model resolved at all");
        assert!(
            walk > 0 && attack > 0,
            "expected at least one of {total} models to name a walk and an attack clip"
        );
    }

    /// Data-gated, headless: a Barbarian holds its weapon in a visible, filled slot, so a drawn
    /// Barbarian puppet adds that model's parts as world batches, placed near the puppet.
    #[test]
    fn a_barbarian_puppet_draws_its_held_weapon() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let ep = "Content/SeriousSam2/Databases/Puppets/Enemies/Barbarian.ep";
        let mut cache = PuppetModelCache::new();
        let model = cache
            .get_or_load(&mut renderer, &vfs, ep)
            .expect("the Barbarian loads");
        assert!(!model.held.is_empty(), "the Barbarian holds something");
        let player = model.skinned.default_player();
        let at = Vec3::new(10.0, 0.0, -5.0);
        let mut draws = PuppetDraws::default();
        draws.slots.insert(
            EntityId::new(1, 0),
            Slot {
                first: 0,
                parts: 0,
                transform: Mat4::from_translation(at),
                ep_path: ep.to_string(),
                player,
                action: None,
                living_intent: None,
                shown: BTreeMap::new(),
                scripted: None,
                moving: false,
                life: None,
                body: None,
                fades: Fades::default(),
                blended: None,
                posed: None,
                seated: false,
            },
        );
        let batches = attachment_batches(&draws, &cache, 0.5);
        assert!(!batches.is_empty());
        for b in &batches {
            let place = b.instances[0].w_axis.truncate();
            assert!(
                (place - at).length() < 3.0,
                "a held part is placed at {place}, far from the puppet at {at}"
            );
        }
        // No drawn puppet, no batches.
        assert!(attachment_batches(&PuppetDraws::default(), &cache, 0.5).is_empty());
    }

    /// Data-gated, headless: `1_1_jungle`'s rolling ball has a skeleton and no animation, and
    /// nobody can sit in it; it is drawn as it stands.
    #[test]
    fn an_enemy_s_rolling_ball_is_drawn() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels.iter().find(|l| l.id == "1_1_jungle").unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        for spawner in world.spawner_ids().collect::<Vec<_>>() {
            let _ = world.trigger_spawner_spawn_one(spawner);
        }
        let ball = world
            .alive_puppets()
            .find(|p| {
                let params = p.params_path.as_deref().unwrap_or_default();
                params.ends_with("RollingBall.ep")
            })
            .expect("a rolling ball")
            .entity;
        assert!(world.ride_profile(ball).is_none(), "no seat in it");
        let mut cache = PuppetModelCache::new();
        let (_, draws, _) = rebuild(&mut renderer, &vfs, &world, &mut cache, 0, 0.0);
        assert!(draws.has_model(ball));
        assert!(!attachment_batches(&draws, &cache, 0.0).is_empty());
    }

    /// Data-gated, headless (T09-214, T09-215): the Neanderthal's shield and club fill the
    /// hidden `Shield` and `Bat` slots of its model; a puppet is drawn holding what the game says
    /// it holds, at the size it has grown to, a body too.
    #[test]
    fn a_neanderthal_holds_its_shield_and_club() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let ep = "Content/SeriousSam2/Databases/Puppets/Enemies/Neanderthal.ep";
        let paths = [
            "Content/SeriousSam2/Databases/Tools/NeanderthalShield.ctl".to_string(),
            "Content/SeriousSam2/Databases/Tools/NeanderthalClub.ctl".to_string(),
        ];
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let mut cache = PuppetModelCache::new();
        cache.load_tools(&mut renderer, &vfs, &paths);
        let model = cache
            .get_or_load(&mut renderer, &vfs, ep)
            .expect("the Neanderthal loads");
        let player = model.skinned.default_player();
        for path in &paths {
            let look = cache.tools[&path.to_ascii_lowercase()]
                .as_ref()
                .expect("the tool loads");
            let model = cache.models[ep].as_ref().unwrap();
            assert!(tool_place(&model.skinned, look).is_some(), "{}", look.slot);
        }
        let at = Vec3::new(10.0, 0.0, -5.0);
        let slot = |living| Slot {
            first: 0,
            parts: 0,
            transform: Mat4::from_translation(at),
            ep_path: ep.to_string(),
            player,
            action: None,
            living_intent: living,
            shown: std::collections::BTreeMap::new(),
            scripted: None,
            moving: false,
            life: None,
            body: None,
            fades: Fades::default(),
            blended: None,
            posed: None,
            seated: false,
        };
        let mut draws = PuppetDraws::default();
        draws
            .slots
            .insert(EntityId::new(1, 0), slot(Some(AnimIntent::Idle)));
        let both: Vec<(String, f32)> = paths.iter().map(|p| (p.clone(), 1.0)).collect();
        assert!(tool_batches(&draws, &cache, 0.5, |_| Vec::new()).is_empty());
        let held = tool_batches(&draws, &cache, 0.5, |_| both.clone());
        let parts: usize = paths
            .iter()
            .map(|p| {
                cache.tools[&p.to_ascii_lowercase()]
                    .as_ref()
                    .unwrap()
                    .parts
                    .len()
            })
            .sum();
        assert_eq!(held.len(), parts);
        for batch in &held {
            let place = batch.instances[0].w_axis.truncate();
            assert!((place - at).length() < 5.0, "{place:?}");
        }
        // A tool half grown is half its size.
        let half = tool_batches(&draws, &cache, 0.5, |_| vec![(paths[0].clone(), 0.5)]);
        let full = tool_batches(&draws, &cache, 0.5, |_| vec![(paths[0].clone(), 1.0)]);
        let scale = |b: &WorldBatch| b.instances[0].x_axis.truncate().length();
        assert!((scale(&half[0]) * 2.0 - scale(&full[0])).abs() < 1e-3);
        // A script's tool in a Simba's hand; a body holds what it is said to.
        let shotgun = "Content/SeriousSam2/Databases/Tools/NPC_DoubleShotgun_Item.ctl".to_string();
        cache.load_tools(&mut renderer, &vfs, std::slice::from_ref(&shotgun));
        assert!(cache.tools[&shotgun.to_ascii_lowercase()].is_some());
        let simba = "Content/SeriousSam2/Databases/Puppets/NPCs/Simba_Male.ep";
        cache
            .get_or_load(&mut renderer, &vfs, simba)
            .expect("the Simba loads");
        let mut simba_slot = slot(Some(AnimIntent::Idle));
        simba_slot.ep_path = simba.to_string();
        simba_slot.player = cache.models[simba]
            .as_ref()
            .unwrap()
            .skinned
            .default_player();
        let mut draws = PuppetDraws::default();
        draws.slots.insert(EntityId::new(2, 0), simba_slot);
        assert!(tool_batches(&draws, &cache, 0.5, |_| Vec::new()).is_empty());
        assert!(!tool_batches(&draws, &cache, 0.5, |_| vec![(shotgun.clone(), 1.0)]).is_empty());
        let mut draws = PuppetDraws::default();
        draws.slots.insert(EntityId::new(1, 0), slot(None));
        assert_eq!(
            tool_batches(&draws, &cache, 0.5, |_| both.clone()).len(),
            held.len()
        );
    }
}
