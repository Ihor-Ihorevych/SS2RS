//! The clips of a model and the animation scheme that maps the names behaviours and scripts use to
//! them (T09-090).
//!
//! A `.cb` behaviour action (`SBAAnimation`) and a level script (`PlayAnim`, `PlayAnimWait`, ...)
//! never name a clip of the model directly: they name an animation **term** such as `Wound`. The
//! model's custom data carries an **animation scheme** (`ss2_format_mat::AnimationScheme`, embedded
//! or an external `.sca`, with a base scheme searched when a term is missing) that maps the term
//! to one of several weighted clips; a term the scheme chain does not have is looked up as a clip
//! name itself. The pick is random by weight, except that a single alternative needs no draw. If
//! the resulting name is not an animation of the model's animation host, the original refuses to
//! play it ("Can't find animation ... in model").
//!
//! A clip lasts `(last frame - first frame + 1)` frames at the clip's own frame rate (the engine's
//! own length function, taken with the "count both ends" flag every playing path uses).
//!
//! This module is **data only**: [`ModelClips::load`] reads the model and its animation sets once
//! (at level load, like the static sounds' lengths), and what the simulation keeps is a
//! [`ClipTable`] (the behaviour's ids resolved for one model) or plain lengths. Nothing here reads
//! a file while the simulation runs.
//!
//! Names are compared exactly first and ignoring ASCII case second ([`Resolution::case_folded`]
//! reports when the second was needed): the engine compares identifiers, whose relation to the
//! spelling is not read here.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::crew::once;
use ss2_core::math::Mat4;
use ss2_format_ans::AnimSet;
use ss2_format_mat::{AnimationScheme, MovingAnimationScheme, SchemeRef};
use ss2_format_mdl::{AnimSetSource, Model};
use ss2_vfs::{Vfs, VfsPath};

use crate::level_files;
use crate::model_attach::{AttachmentRig, Placement};
use crate::weapon_data::nth_member;

/// Deepest chain of base schemes followed.
const MAX_BASES: usize = 8;
/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own members (`ep-schema.md`).
const BODY_PARAMS_POS: usize = 1;
/// Position of `pbp_pmcModel` among `SPuppetBodyParams`'s own members (`ep-schema.md`).
const MODEL_POS: usize = 1;

/// Position of `pbp_fDefaultAnimationLerpTime` among `SPuppetBodyParams`'s own members.
const LERP_POS: usize = 3;

/// A puppet parameter file's visual model and the default blend time of its animations.
#[derive(Clone, Debug, PartialEq)]
pub struct PuppetModel {
    /// The model file.
    pub path: String,
    /// `pbp_fDefaultAnimationLerpTime`, seconds (negative: none given).
    pub lerp: f32,
    /// `pbp_bAutoAimable`: whether a player may aim at it by itself (T09-191).
    pub auto_aim: bool,
}

/// Between the model of a character's own and its parameter file ([`own_model_params`]). No file of the game has it in
/// its name.
const OWN_MODEL: char = '|';

/// The parameter file at `params_path` with `model` in place of the model it names, as one text (T09-886): what a
/// character placed with a model of its own is known by wherever its model matters. Everything that takes the path of a
/// character's parameter file for its model, its clips, its sounds or its effects takes this too. The parameter file
/// comes last, so the text still ends as the file's own path does.
#[must_use]
pub fn own_model_params(params_path: &str, model: &str) -> String {
    format!("{model}{OWN_MODEL}{params_path}")
}

/// The parameter file's own path in `params_path`, which may be an [`own_model_params`].
#[must_use]
pub fn params_file(params_path: &str) -> &str {
    split_own_model(params_path).1
}

/// The model of the character's own in `params_path`, if it is an [`own_model_params`], and the parameter file.
fn split_own_model(params_path: &str) -> (Option<&str>, &str) {
    match params_path.split_once(OWN_MODEL) {
        Some((model, params)) => (Some(model), params),
        None => (None, params_path),
    }
}

/// The visual model a puppet parameter file (`.ep`) names and its default animation lerp time,
/// `None` when the file cannot be read or has no body model. An [`own_model_params`] has the model it says.
#[must_use]
pub fn puppet_model(vfs: &dyn Vfs, params_path: &str) -> Option<PuppetModel> {
    let (own, _) = split_own_model(params_path);
    let params = level_files::params(vfs, params_path).ok()?;
    let body = nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)?.as_object()?;
    let named = || {
        nth_member(body, "SPuppetBodyParams", MODEL_POS)
            .and_then(ss2_format_ep::ParamValue::as_file)
    };
    let path = own.or_else(named)?.to_string();
    let lerp = nth_member(body, "SPuppetBodyParams", LERP_POS)
        .and_then(ss2_format_ep::ParamValue::as_f64)
        .map_or(-1.0, |v| v as f32);
    let auto_aim = body
        .get("SPuppetBodyParams", "pbp_bAutoAimable")
        .and_then(ss2_format_ep::ParamValue::as_i64)
        .is_none_or(|v| v != 0);
    Some(PuppetModel {
        path,
        lerp,
        auto_aim,
    })
}

/// The visual model file a puppet parameter file names ([`puppet_model`]). Shared with `ss2-app`.
#[must_use]
pub fn puppet_model_path(vfs: &dyn Vfs, params_path: &str) -> Option<String> {
    puppet_model(vfs, params_path).map(|m| m.path)
}

/// Which attack event a clip carries: `Melee blast (<id>)` (`SMeleeDamageAnimEvent.mdae_idBlast`)
/// or `Shoot blast (<id>)` (`SPuppetFireAnimEvent.pfae_idBlast`), `docs/re/helper-classes-events.md`
/// section 2. The attack lands at this moment of the animation, not at a fixed time
/// (`docs/re/puppet-attacks.md` sections 4 and 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BlastKind {
    /// `Melee blast`.
    Melee,
    /// `Shoot blast`.
    Shoot,
    /// Not a blast: a `CSamMacroEvent`, an event the scripts are given (its name is the `id`).
    Macro,
    /// Not a blast (T09-215, `docs/re/puppet-tools.md` section 4): a drawn tool starts to grow
    /// (`CDrawToolAnimEvent`, over its [`BlastEvent::period`]).
    DrawTool,
    /// A tool put away starts to shrink (`CStoreToolAnimEvent`, over its period).
    StoreTool,
    /// A picked object starts to fly into the hand (`CAttachToolAnimEvent`, over its period).
    AttachTool,
    /// A thrown tool leaves the hand (`CDetachToolAnimEvent`).
    DetachTool,
    /// A dying character's tools fly off (`CThrowDeathToolsAnimEvent`).
    DeathTools,
    /// T09-347: the puppet vanishes at this moment of its disappear animation
    /// (`CPuppetDisappearAnimEvent`; no parameters).
    PuppetDisappear,
    /// T09-347: the puppet appears at this moment of its appear animation
    /// (`CPuppetAppearAnimEvent`; no parameters).
    PuppetAppear,
    /// T09-114: a spawn source lets a spawnee go at this moment of its spawn animation
    /// (`CPuppetReleaseSpawneeAnimEvent`); the event's `id` names the attachment it leaves.
    ReleaseSpawnee,
    /// T09-850: the clip hides an attachment slot of the model (`CHideAttachmentAnimEvent`, the
    /// thrown ball); the event's `id` names the slot.
    HideAttachment,
    /// T09-850: the clip shows a slot again (`CShowAttachmentAnimEvent`).
    ShowAttachment,
    /// The same in a draw clip, for when it is played backwards to put the tool away (T09-218): its
    /// [`BlastEvent::seconds`] are still counted from the clip's start.
    StoreToolBackwards,
}

/// One attack event of a clip.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BlastEvent {
    /// Which kind of attack event.
    pub kind: BlastKind,
    /// The blast the event names (`mb_idBlast` of a melee attack's blast, `sb_idBlast` of a
    /// shooting process's blast).
    pub id: String,
    /// Seconds from the start of the clip at playing speed 1 (`(frame - first frame) / fps`).
    pub seconds: f32,
    /// The seconds a tool event lasts (the drawing, storing or picking period); 0 for the others.
    pub period: f32,
    /// Where every attachment of the model is, in the model's space, with the clip posed at this
    /// event's frame (T09-113, [`crate::model_attach`]): by attachment name. Empty for a model
    /// with no attachments or one whose clips were not posed.
    pub places: Vec<(String, Placement)>,
    /// `AnimEventFlags` bit 1: in a looping play it comes in the first round only.
    #[serde(default)]
    pub first_pass_only: bool,
}

impl BlastEvent {
    /// The placement of attachment `name` (ignoring ASCII case) at this event.
    #[must_use]
    pub fn place(&self, name: &str) -> Option<Placement> {
        self.places
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, p)| *p)
    }
}

/// One clip of a model: its name, its length and its attack events.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Clip {
    /// The clip's name as the model spells it.
    pub name: String,
    /// Its length, seconds.
    pub seconds: f32,
    /// The attack events, sorted by time.
    pub blasts: Vec<BlastEvent>,
}

impl Clip {
    /// A clip with no attack events.
    #[must_use]
    pub fn plain(name: impl Into<String>, seconds: f32) -> Self {
        Self {
            name: name.into(),
            seconds,
            blasts: Vec::new(),
        }
    }
}

/// One clip a term may resolve to.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ClipAlternative {
    /// Relative probability (1 in every retail alternative).
    pub weight: u32,
    /// The clip's name as the model spells it.
    pub clip: String,
    /// The clip's length in seconds; `None` when the model has no such clip (the original refuses
    /// to play it).
    pub seconds: Option<f32>,
    /// The clip's attack events (empty without the clip).
    pub blasts: Vec<BlastEvent>,
}

/// What one term resolves to ([`ModelClips::resolve`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    /// The alternatives to draw from (one when the scheme has no term or a single alternative).
    pub alternatives: Vec<ClipAlternative>,
    /// A scheme term was found (otherwise the term is itself the clip name).
    pub from_scheme: bool,
    /// Some name only matched ignoring case.
    pub case_folded: bool,
}

/// One clip drawn for a term.
#[derive(Clone, Debug, PartialEq)]
pub struct PickedClip {
    /// The clip's name.
    pub clip: String,
    /// Its length, seconds.
    pub seconds: f32,
    /// Its attack events.
    pub blasts: Vec<BlastEvent>,
}

/// A model's clips and animation scheme, read once.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ModelClips {
    /// Every clip of the animation host in the host's order (the first of a name wins).
    pub(crate) clips: Vec<Clip>,
    /// The scheme chain, the model's own scheme first, then its bases.
    schemes: Vec<AnimationScheme>,
    /// The moving-animation scheme chain ([`crate::moving_anim`]), the model's own first.
    moving: Vec<MovingAnimationScheme>,
    /// Every attachment of the model at its rest pose, in model space, by name.
    rest: Vec<(String, Placement)>,
    /// T09-020g: for each clip of an upper-body override of the moving scheme, the mechanism
    /// parts (as [`crate::hull::part_id`] of the bone of the same name) that the clip moves from
    /// where they rest by its last frame, with how it moves them: the Pyramid's doors and
    /// crystal in `Door_Opened`.
    opened: Vec<(String, Vec<MovedPart>)>,
    /// T09-450: the skeleton and animations for the bones that carry hulls, from which the
    /// simulation poses a puppet whose hulls follow its bones ([`crate::bone_pose`]). `None`
    /// for a model without hulls or a skeleton; not saved (read again with the model).
    #[serde(skip)]
    rig: Option<Arc<crate::bone_pose::BoneRig>>,
    /// T09-066: the stiff body it turns into part of the way through its fall; not saved either.
    #[serde(skip)]
    limp: Option<Arc<crate::limp_body::LimpBody>>,
    /// What hangs on what in it (T09-868); not saved either.
    #[serde(skip)]
    attachments: Option<Arc<AttachmentRig>>,
}

/// T09-020g: a mechanism part an upper-body override clip moves ([`ModelClips::moved_parts`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MovedPart {
    /// The part, as [`crate::hull::part_id`] of its bone's name.
    pub part: u64,
    /// Model space at rest to model space at the clip's last frame, for the part's hulls.
    pub moved: Mat4,
}

/// The time an upper-body override comes on and goes off over, seconds: the puppet's animation
/// lerp time (`pbp_fDefaultAnimationLerpTime`, 0.2 s in 117 of 126 files).
pub const OPENING_LERP: f32 = 0.2;

/// The parts `weight` of the way from `from` to `to` (T09-270); a part only one side moves goes
/// from or to its rest. `to` itself from 1 on.
#[must_use]
pub fn blend_moved(from: &[MovedPart], to: &[MovedPart], weight: f32) -> Vec<MovedPart> {
    if weight >= 1.0 {
        return to.to_vec();
    }
    let of = |list: &[MovedPart], part| {
        list.iter()
            .find(|m| m.part == part)
            .map_or(Mat4::IDENTITY, |m| m.moved)
    };
    from.iter()
        .chain(to.iter().filter(|t| !from.iter().any(|f| f.part == t.part)))
        .map(|m| {
            let (s0, r0, t0) = of(from, m.part).to_scale_rotation_translation();
            let (s1, r1, t1) = of(to, m.part).to_scale_rotation_translation();
            MovedPart {
                part: m.part,
                moved: Mat4::from_scale_rotation_translation(
                    s0.lerp(s1, weight),
                    r0.slerp(r1, weight),
                    t0.lerp(t1, weight),
                ),
            }
        })
        .collect()
}

/// How far, in model units, a bone has to move by a clip's end for its part to count as moved.
const MOVED_DISTANCE: f32 = 1.0;

/// For each upper-body override clip of `moving`, the parts with hulls (`hulled`) whose bone the
/// clip has moved more than [`MOVED_DISTANCE`] from its rest by its last frame, and how
/// ([`ModelClips::moved_parts`]).
fn moved_parts(
    rig: &AttachmentRig,
    moving: &[MovingAnimationScheme],
    sets: &[&AnimSet],
    hulled: &[u64],
) -> Vec<(String, Vec<MovedPart>)> {
    // Only the bones that name a part with hulls: what a shot meets.
    let bones: Vec<String> = rig
        .bone_names()
        .into_iter()
        .filter(|b| hulled.contains(&crate::hull::part_id(b)))
        .collect();
    if bones.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(String, Vec<MovedPart>)> = Vec::new();
    for body in moving.iter().flat_map(|m| &m.bodies) {
        if out
            .iter()
            .any(|(c, _)| c.eq_ignore_ascii_case(&body.animation))
        {
            continue;
        }
        let Some(animation) = sets
            .iter()
            .flat_map(|s| &s.animations)
            .find(|a| a.name.eq_ignore_ascii_case(&body.animation))
        else {
            continue;
        };
        let last = animation.frame_count().saturating_sub(1) as f32;
        let parts: Vec<MovedPart> = bones
            .iter()
            .filter_map(|bone| {
                let rest = rig.place_at_rest(bone)?;
                let end = rig.place_at(bone, animation, last)?;
                if rest.position.distance(end.position) <= MOVED_DISTANCE {
                    return None;
                }
                let turn = end.rotation * rest.rotation.inverse();
                Some(MovedPart {
                    part: crate::hull::part_id(bone),
                    moved: Mat4::from_rotation_translation(
                        turn,
                        end.position - turn * rest.position,
                    ),
                })
            })
            .collect();
        if !parts.is_empty() {
            out.push((body.animation.clone(), parts));
        }
    }
    out
}

/// External animation sets already read, by path: each one's clip names and lengths.
#[derive(Debug, Default)]
pub struct SetCache(BTreeMap<String, Option<Arc<AnimSet>>>);

impl SetCache {
    /// Add the sets `other` has read.
    pub(crate) fn take_over(&mut self, other: Self) {
        for (path, set) in other.0 {
            self.0.entry(path).or_insert(set);
        }
    }
}

/// The clips of `set`, their attack events posed on `rig`'s attachments `names`.
fn set_lengths(set: &AnimSet, rig: &AttachmentRig, names: &[String]) -> Vec<Clip> {
    set.animations
        .iter()
        .map(|a| Clip {
            name: a.name.clone(),
            seconds: clip_length(a),
            blasts: blast_events(a, rig, names),
        })
        .collect()
}

/// The `Melee blast` and `Shoot blast` events of an animation, by time, with its macro events
/// and its tool events (T09-215). `AnimEventFlags` bit 1 holds an event back only in the later
/// passes of a looping play (`docs/re/helper-classes-events.md` section 1), so it is kept
/// with [`BlastEvent::first_pass_only`] for the clips that are looped. A tool event flagged for
/// the other way of playing
/// (bit 4) is left out, but for the store events of a draw clip, kept
/// as [`BlastKind::StoreToolBackwards`] for the clip played backwards.
fn blast_events(
    a: &ss2_format_ans::Animation,
    rig: &AttachmentRig,
    names: &[String],
) -> Vec<BlastEvent> {
    let mut out: Vec<BlastEvent> = a
        .events
        .iter()
        .filter_map(|e| {
            let (kind, member) = match e.class.as_str() {
                "SMeleeDamageAnimEvent" | "CMeleeDamageAnimEvent" => {
                    (BlastKind::Melee, "mdae_idBlast")
                }
                "SPuppetFireAnimEvent" | "CPuppetFireAnimEvent" => {
                    (BlastKind::Shoot, "pfae_idBlast")
                }
                "CSamMacroEvent" => (BlastKind::Macro, "sme_idEvent"),
                "CHideAttachmentAnimEvent" => (BlastKind::HideAttachment, "haae_idAttachment"),
                "CShowAttachmentAnimEvent" => (BlastKind::ShowAttachment, "saae_idAttachment"),
                "CDrawToolAnimEvent" => (BlastKind::DrawTool, "dtae_fDrawingPeriod"),
                "CStoreToolAnimEvent" => (BlastKind::StoreTool, "stae_fStoringPeriod"),
                "CAttachToolAnimEvent" => (BlastKind::AttachTool, "atae_fLerpPeriod"),
                "CDetachToolAnimEvent" => (BlastKind::DetachTool, ""),
                "CThrowDeathToolsAnimEvent" => (BlastKind::DeathTools, ""),
                "CPuppetDisappearAnimEvent" => (BlastKind::PuppetDisappear, ""),
                "CPuppetAppearAnimEvent" => (BlastKind::PuppetAppear, ""),
                "SPuppetReleaseSpawneeAnimEvent" | "CPuppetReleaseSpawneeAnimEvent" => {
                    (BlastKind::ReleaseSpawnee, "psae_idAttachment")
                }
                _ => return None,
            };
            if matches!(kind, BlastKind::PuppetDisappear | BlastKind::PuppetAppear) {
                return Some(BlastEvent {
                    first_pass_only: e.flags & 1 != 0,
                    kind,
                    id: String::new(),
                    seconds: ((e.frame - a.first_frame as f32) * a.seconds_per_frame).max(0.0),
                    period: 0.0,
                    places: Vec::new(),
                });
            }
            let tool = !matches!(
                kind,
                BlastKind::Melee
                    | BlastKind::Shoot
                    | BlastKind::Macro
                    | BlastKind::ReleaseSpawnee
                    | BlastKind::HideAttachment
                    | BlastKind::ShowAttachment
            );
            let kind = match (tool && e.flags & 4 != 0, kind) {
                (false, kind) => kind,
                (true, BlastKind::StoreTool) => BlastKind::StoreToolBackwards,
                (true, _) => return None,
            };
            let (id, period) = if tool {
                // The class's default period when the file stores none (0.5 s).
                let period = match e.param(member) {
                    Some(ss2_format_ans::EventValue::Float(f)) if f.is_finite() => *f,
                    _ if member.is_empty() => 0.0,
                    _ => 0.5,
                };
                (String::new(), period)
            } else {
                (e.name_param(member)?.to_string(), 0.0)
            };
            Some(BlastEvent {
                first_pass_only: e.flags & 1 != 0,
                kind,
                id,
                seconds: ((e.frame - a.first_frame as f32) * a.seconds_per_frame).max(0.0),
                period,
                places: names
                    .iter()
                    .filter_map(|n| Some((n.clone(), rig.place_at(n, a, e.frame)?)))
                    .collect(),
            })
        })
        .collect();
    out.sort_by(|x, y| x.seconds.total_cmp(&y.seconds));
    out
}

/// The length of an animation of the model: its frame count (both ends) at its own frame rate.
fn clip_length(a: &ss2_format_ans::Animation) -> f32 {
    let frames = (i64::from(a.last_frame) - i64::from(a.first_frame) + 1).max(0);
    frames as f32 * a.seconds_per_frame
}

impl ModelClips {
    /// The clips (names and lengths only) of a model whose animation sets are all stored inside
    /// it, such as one embedded in a world file (T09-108). `None` when a set is external or could
    /// not be read: what the model's clips are is then not known.
    #[must_use]
    pub fn from_embedded_sets(sets: &[AnimSetSource]) -> Option<Self> {
        let mut clips = Vec::new();
        for source in sets {
            match source {
                AnimSetSource::Embedded(set) => clips.extend(
                    set.animations
                        .iter()
                        .map(|a| Clip::plain(a.name.clone(), clip_length(a))),
                ),
                AnimSetSource::None => {}
                AnimSetSource::External(_) | AnimSetSource::Unreadable(_) => return None,
            }
        }
        Some(Self {
            clips,
            ..Self::default()
        })
    }

    /// Read the model at `model_path` through `vfs`: its animation sets (embedded or external
    /// `.ans`) and its animation scheme chain.
    ///
    /// # Errors
    /// The path or the file's reading problem as text; an unreadable *external* scheme or set is
    /// not an error here (it is left out, the model keeps what could be read).
    pub fn load(vfs: &dyn Vfs, model_path: &str) -> Result<Self, String> {
        Self::load_cached(vfs, model_path, &mut SetCache::default())
    }

    /// [`Self::load`], reading each external animation set once however many models share it (the
    /// bipeds share two sets of several megabytes).
    ///
    /// # Errors
    /// As [`Self::load`].
    pub fn load_cached(
        vfs: &dyn Vfs,
        model_path: &str,
        cache: &mut SetCache,
    ) -> Result<Self, String> {
        let path = VfsPath::new(model_path).map_err(|e| format!("{model_path}: {e}"))?;
        let bytes = vfs.read(&path).map_err(|e| format!("{model_path}: {e}"))?;
        let model = Model::from_bytes(&bytes).map_err(|e| format!("{model_path}: {e}"))?;
        let rig = AttachmentRig::from_model(vfs, &model);
        let names = rig.names();
        let rest = names
            .iter()
            .filter_map(|n| Some((n.clone(), rig.place_at_rest(n)?)))
            .collect();
        let mut clips = Vec::new();
        for source in &model.anim_sets {
            match source {
                AnimSetSource::Embedded(set) => clips.extend(set_lengths(set, &rig, &names)),
                AnimSetSource::External(p) => {
                    let set = cache.0.entry(p.clone()).or_insert_with(|| {
                        level_files::anim_set(vfs, p)
                            .map_err(|why| tracing::warn!("animation set {p}: {why}"))
                            .ok()
                    });
                    if let Some(set) = set {
                        clips.extend(set_lengths(set, &rig, &names));
                    }
                }
                AnimSetSource::Unreadable(_) | AnimSetSource::None => {}
            }
        }
        let schemes = match AnimationScheme::of_model(&bytes) {
            Ok(root) => scheme_chain(vfs, root),
            Err(why) => {
                tracing::warn!("{model_path}: animation scheme: {why}");
                Vec::new()
            }
        };
        let moving = match MovingAnimationScheme::of_model(&bytes) {
            Ok(root) => moving_chain(vfs, root),
            Err(why) => {
                tracing::warn!("{model_path}: moving-animation scheme: {why}");
                Vec::new()
            }
        };
        let shared: Vec<Arc<AnimSet>> = model
            .anim_sets
            .iter()
            .filter_map(|source| match source {
                AnimSetSource::Embedded(set) => Some(Arc::new(set.clone())),
                AnimSetSource::External(p) => cache.0.get(p).and_then(Clone::clone),
                _ => None,
            })
            .collect();
        let sets: Vec<&AnimSet> = shared.iter().map(|s| &**s).collect();
        let read = |file: &str| vfs.read(&VfsPath::new(file).ok()?).ok();
        let hulled: Vec<u64> = crate::hull::primitives_from_model(&bytes, &read)
            .iter()
            .map(|p| p.part)
            .filter(|&p| p != 0)
            .collect();
        let opened = moved_parts(&rig, &moving, &sets, &hulled);
        let limp = rig
            .skeleton()
            .and_then(|skeleton| crate::limp_body::LimpBody::read(&bytes, &read, skeleton, &shared))
            .map(Arc::new);
        let bones = rig
            .skeleton()
            .cloned()
            .and_then(|skeleton| crate::bone_pose::BoneRig::new(skeleton, shared.clone(), &hulled))
            .map(Arc::new);
        Ok(Self {
            clips,
            schemes,
            moving,
            rest,
            opened,
            rig: bones,
            limp,
            attachments: Some(Arc::new(rig)),
        })
    }

    /// The clips of the model at `model_path`, read once for a load (T02-048): the enemies, the statues a script moves
    /// and the player's own figure share models. `None`, and a line in the log, when it cannot be read.
    #[must_use]
    pub(crate) fn shared(
        vfs: &dyn Vfs,
        model_path: &str,
        cache: &mut SetCache,
    ) -> Option<Arc<Self>> {
        let read = once("model clips", model_path, || {
            Self::load_cached(vfs, model_path, cache)
                .map_err(|why| tracing::warn!("animation lengths: {why}"))
                .ok()
                .map(Arc::new)
        });
        (*read).clone()
    }

    /// The stiff body a puppet of this model turns into while it falls dead, if it does (T09-066).
    #[must_use]
    pub fn limp_body(&self) -> Option<&crate::limp_body::LimpBody> {
        self.limp.as_deref()
    }

    /// The same clips with that body.
    #[cfg(test)]
    pub(crate) fn with_limp_body(mut self, limp: crate::limp_body::LimpBody) -> Self {
        self.limp = Some(Arc::new(limp));
        self
    }

    /// The mechanism parts the upper-body override clip `clip` moves, and how (T09-020g: the
    /// Pyramid's doors open on its crystal); empty for any other clip.
    #[must_use]
    pub fn moved_parts(&self, clip: &str) -> &[MovedPart] {
        self.opened
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(clip))
            .map_or(&[], |(_, parts)| parts.as_slice())
    }

    /// The model with this bone rig (tests and callers that built one already).
    #[must_use]
    pub fn with_bone_rig(mut self, rig: crate::bone_pose::BoneRig) -> Self {
        self.rig = Some(Arc::new(rig));
        self
    }

    /// The skeleton and animations that pose the bones carrying hulls (T09-450,
    /// [`crate::bone_pose`]); `None` for a model without hulls or a skeleton.
    #[must_use]
    pub fn bone_rig(&self) -> Option<&crate::bone_pose::BoneRig> {
        self.rig.as_deref()
    }

    /// The length of the clip called `name` (exact, else ignoring ASCII case) and the clip's own
    /// spelling.
    #[must_use]
    pub fn clip(&self, name: &str) -> Option<(&str, f32, bool)> {
        self.clip_info(name)
            .map(|(c, folded)| (c.name.as_str(), c.seconds, folded))
    }

    /// The clip called `name` (exact, else ignoring ASCII case; the flag says the second was
    /// needed).
    #[must_use]
    pub fn clip_info(&self, name: &str) -> Option<(&Clip, bool)> {
        self.clips
            .iter()
            .find(|c| c.name == name)
            .map(|c| (c, false))
            .or_else(|| {
                self.clips
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                    .map(|c| (c, true))
            })
    }

    /// A model with these clips (name, seconds) and no scheme: for callers that know the clips
    /// already, and for tests.
    #[must_use]
    pub fn with_clips(clips: impl IntoIterator<Item = (String, f32)>) -> Self {
        Self {
            clips: clips
                .into_iter()
                .map(|(name, seconds)| Clip::plain(name, seconds))
                .collect(),
            schemes: Vec::new(),
            moving: Vec::new(),
            rest: Vec::new(),
            opened: Vec::new(),
            rig: None,
            limp: None,
            attachments: None,
        }
    }

    /// A model with these clips (attack events included) and no scheme.
    #[must_use]
    pub fn with_full_clips(clips: impl IntoIterator<Item = Clip>) -> Self {
        Self {
            clips: clips.into_iter().collect(),
            schemes: Vec::new(),
            moving: Vec::new(),
            rest: Vec::new(),
            opened: Vec::new(),
            rig: None,
            limp: None,
            attachments: None,
        }
    }

    /// The model with these moving-animation schemes (tests and callers that read them already).
    #[must_use]
    pub fn with_moving_schemes(mut self, moving: Vec<MovingAnimationScheme>) -> Self {
        self.moving = moving;
        self
    }

    /// Attachment `name` (ignoring ASCII case) with the model at rest, in model space.
    #[must_use]
    pub fn rest_attachment(&self, name: &str) -> Option<Placement> {
        self.rest
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, p)| *p)
    }

    /// The model with these rest attachments (tests and callers that know them already).
    #[must_use]
    pub fn with_rest_attachments(mut self, rest: Vec<(String, Placement)>) -> Self {
        self.rest = rest;
        self
    }

    /// The moving-animation schemes, the model's own first; empty when it has none.
    #[must_use]
    pub fn moving_schemes(&self) -> &[MovingAnimationScheme] {
        &self.moving
    }

    /// How many clips the model has.
    #[must_use]
    pub fn clip_count(&self) -> usize {
        self.clips.len()
    }

    /// Whether the model has an animation scheme at all.
    #[must_use]
    pub fn has_scheme(&self) -> bool {
        !self.schemes.is_empty()
    }

    /// What the term `id` resolves to: the first scheme of the chain that has the term (an empty
    /// term, or one with no weight, counts as not found: the original then keeps the term itself),
    /// else the term as a clip name.
    #[must_use]
    pub fn resolve(&self, id: &str) -> Resolution {
        let mut case_folded = false;
        let term = self
            .schemes
            .iter()
            .find_map(|s| s.term(id))
            .or_else(|| {
                let t = self.schemes.iter().find_map(|s| s.term_ignoring_case(id));
                case_folded |= t.is_some();
                t
            })
            .filter(|t| t.alternatives.iter().any(|a| a.weight > 0));
        let alternatives = match term {
            Some(t) => t
                .alternatives
                .iter()
                .map(|a| {
                    // An alternative that names no animation (Fido's `Wound`) is the invalid
                    // identifier: the original then keeps the term itself.
                    let name = if a.animation.is_empty() {
                        id
                    } else {
                        &a.animation
                    };
                    self.alternative(name, a.weight, &mut case_folded)
                })
                .collect(),
            None => vec![self.alternative(id, 1, &mut case_folded)],
        };
        Resolution {
            alternatives,
            from_scheme: term.is_some(),
            case_folded,
        }
    }

    /// The clip called `name`, used as it is (no scheme term): what an animation id that is not a
    /// term names, like a shooting process's shoot, prepare or aim animation
    /// (`docs/re/puppet-attacks.md` section 4).
    #[must_use]
    pub fn resolve_plain(&self, name: &str) -> ClipAlternative {
        self.alternative(name, 1, &mut false)
    }

    fn alternative(&self, name: &str, weight: i64, case_folded: &mut bool) -> ClipAlternative {
        let found = self.clip_info(name);
        *case_folded |= found.is_some_and(|(_, folded)| folded);
        ClipAlternative {
            weight: u32::try_from(weight.max(0)).unwrap_or(u32::MAX),
            clip: found.map_or_else(|| name.to_string(), |(c, _)| c.name.clone()),
            seconds: found.map(|(c, _)| c.seconds),
            blasts: found.map_or_else(Vec::new, |(c, _)| c.blasts.clone()),
        }
    }
}

/// The moving-animation scheme chain from `root`, bases read through `vfs`.
fn moving_chain(
    vfs: &dyn Vfs,
    root: SchemeRef<MovingAnimationScheme>,
) -> Vec<MovingAnimationScheme> {
    let mut chain = Vec::new();
    let mut next = root;
    while chain.len() < MAX_BASES {
        let scheme = match next {
            SchemeRef::None => break,
            SchemeRef::Embedded(s) => *s,
            SchemeRef::External(path) => {
                let loaded = VfsPath::new(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|p| vfs.read(&p).map_err(|e| e.to_string()))
                    .and_then(|b| MovingAnimationScheme::from_bytes(&b).map_err(|e| e.to_string()));
                match loaded {
                    Ok(s) => s,
                    Err(why) => {
                        tracing::warn!("moving-animation scheme {path}: {why}");
                        break;
                    }
                }
            }
        };
        next = scheme.base.clone();
        chain.push(scheme);
    }
    chain
}

/// What the term `id` stands for in the animation scheme of the model at `model_path`: names of clips with their
/// weights, as [`ModelClips::resolve`] has them, without reading the model's animations (T09-900). `id` itself when no
/// scheme has the term.
#[must_use]
pub fn scheme_names(vfs: &dyn Vfs, model_path: &str, id: &str) -> Vec<(u32, String)> {
    let mut model = ModelClips::with_clips([]);
    model.schemes = VfsPath::new(model_path)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .and_then(|bytes| AnimationScheme::of_model(&bytes).ok())
        .map(|root| scheme_chain(vfs, root))
        .unwrap_or_default();
    let found = model.resolve(id).alternatives;
    found.into_iter().map(|a| (a.weight, a.clip)).collect()
}

/// The scheme and its bases, nearest first.
fn scheme_chain(vfs: &dyn Vfs, root: SchemeRef<AnimationScheme>) -> Vec<AnimationScheme> {
    let mut chain = Vec::new();
    let mut next = root;
    while chain.len() < MAX_BASES {
        let scheme = match next {
            SchemeRef::None => break,
            SchemeRef::Embedded(s) => *s,
            SchemeRef::External(path) => {
                let loaded = VfsPath::new(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|p| vfs.read(&p).map_err(|e| e.to_string()))
                    .and_then(|b| AnimationScheme::from_bytes(&b).map_err(|e| e.to_string()));
                match loaded {
                    Ok(s) => s,
                    Err(why) => {
                        tracing::warn!("animation scheme {path}: {why}");
                        break;
                    }
                }
            }
        };
        next = scheme.base.clone();
        chain.push(scheme);
    }
    chain
}

/// Draw one alternative by weight: `unit` is a uniform number in `[0, 1)`, drawn only when there is
/// a real choice (more than one alternative), as the original draws only then. `None` when
/// there is nothing to draw from (no alternative, or none with weight).
pub fn pick(
    alternatives: &[ClipAlternative],
    unit: impl FnOnce() -> f32,
) -> Option<&ClipAlternative> {
    match alternatives {
        [] => None,
        [only] => Some(only),
        _ => {
            let total: u64 = alternatives.iter().map(|a| u64::from(a.weight)).sum();
            if total == 0 {
                return None;
            }
            let roll =
                ((f64::from(unit().clamp(0.0, 0.999_999)) * total as f64) as u64).min(total - 1);
            let mut sum = 0;
            alternatives.iter().find(|a| {
                sum += u64::from(a.weight);
                roll < sum
            })
        }
    }
}

/// A behaviour's animation ids resolved for one model: what the simulation keeps (module docs).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ClipTable {
    entries: BTreeMap<String, Vec<ClipAlternative>>,
    /// Clips named by their own name, not as scheme terms ([`ModelClips::resolve_plain`]).
    plain: BTreeMap<String, ClipAlternative>,
    /// The model's default blend time, seconds ([`ClipTable::lerp`]).
    lerp: f32,
    /// The spine the barrels of a character that looks about go with (T09-868).
    twist: Option<crate::spine_look::Twist>,
}

/// `en_fAnimLerpTime` of a puppet whose parameter file gives none (`pbp_fDefaultAnimationLerpTime`
/// negative), seconds (`docs/re/puppet-record-members.md` section 4).
pub const DEFAULT_ANIMATION_LERP: f32 = 0.2;

impl ClipTable {
    /// Resolve every id of `ids` against `model`.
    pub fn new<'a>(model: &ModelClips, ids: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            entries: ids
                .into_iter()
                .map(|id| (id.to_string(), model.resolve(id).alternatives))
                .collect(),
            plain: BTreeMap::new(),
            lerp: DEFAULT_ANIMATION_LERP,
            twist: None,
        }
    }

    /// Add clips used by their own name ([`ModelClips::resolve_plain`]) and the model's default
    /// blend time (`pbp_fDefaultAnimationLerpTime`; negative keeps [`DEFAULT_ANIMATION_LERP`]).
    #[must_use]
    pub fn with_plain<'a>(
        mut self,
        model: &ModelClips,
        names: impl IntoIterator<Item = &'a str>,
        lerp: f32,
    ) -> Self {
        for n in names {
            self.plain.insert(n.to_string(), model.resolve_plain(n));
        }
        if lerp >= 0.0 {
            self.lerp = lerp;
        }
        self
    }

    /// With the spine `look` of the model for its attachments `barrels` (T09-868).
    #[must_use]
    pub fn with_spine(
        mut self,
        model: &ModelClips,
        look: Option<&crate::spine_look::LookParams>,
        barrels: impl IntoIterator<Item = String>,
    ) -> Self {
        self.twist = look
            .zip(model.attachments.as_deref())
            .map(|(look, rig)| crate::spine_look::Twist::new(look, rig, barrels));
        self
    }

    /// The spine bones above the barrel `name` at the shot `event`.
    #[must_use]
    pub fn joints(&self, event: &BlastEvent, name: &str) -> Vec<crate::spine_look::Joint> {
        self.twist
            .as_ref()
            .map_or_else(Vec::new, |t| t.joints(event, name))
    }

    /// The model's default animation blend time, seconds (`en_fAnimLerpTime`).
    #[must_use]
    pub fn lerp(&self) -> f32 {
        self.lerp
    }

    /// The clip called `name` as it is, `None` when it was not added or the model lacks it.
    #[must_use]
    pub fn plain(&self, name: &str) -> Option<PickedClip> {
        let a = self.plain.get(name)?;
        Some(PickedClip {
            clip: a.clip.clone(),
            seconds: a.seconds?,
            blasts: a.blasts.clone(),
        })
    }

    /// The events of the clip a puppet plays by the id `name`: a clip added by its own name,
    /// else the term's first clip, else the clip of that name among the terms'.
    pub(crate) fn events_of(&self, name: &str) -> &[BlastEvent] {
        self.plain
            .get(name)
            .or_else(|| self.entries.get(name).and_then(|a| a.first()))
            .or_else(|| {
                self.entries
                    .values()
                    .flatten()
                    .find(|a| a.clip.eq_ignore_ascii_case(name))
            })
            .map_or(&[], |a| &a.blasts)
    }

    /// A table from already resolved ids (for tests and for callers that resolve themselves).
    pub fn from_resolved(
        entries: impl IntoIterator<Item = (String, Vec<ClipAlternative>)>,
    ) -> Self {
        Self {
            entries: entries.into_iter().collect(),
            plain: BTreeMap::new(),
            lerp: DEFAULT_ANIMATION_LERP,
            twist: None,
        }
    }

    /// The clip the model spells `name`, among every resolved one; `None` when none of them is
    /// it.
    #[must_use]
    pub fn clip_called(&self, name: &str) -> Option<PickedClip> {
        let a = self
            .entries
            .values()
            .flatten()
            .chain(self.plain.values())
            .find(|a| a.seconds.is_some() && a.clip.eq_ignore_ascii_case(name))?;
        Some(PickedClip {
            clip: a.clip.clone(),
            seconds: a.seconds?,
            blasts: a.blasts.clone(),
        })
    }

    /// Draw the clip for `id`: `None` when the id was not resolved here or the model does not have
    /// the drawn clip (the original refuses to play it).
    pub fn pick(&self, id: &str, unit: impl FnOnce() -> f32) -> Option<PickedClip> {
        let alternative = pick(self.entries.get(id)?, unit)?;
        Some(PickedClip {
            clip: alternative.clip.clone(),
            seconds: alternative.seconds?,
            blasts: alternative.blasts.clone(),
        })
    }

    /// The ids this table resolved.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The alternatives of one id.
    #[must_use]
    pub fn alternatives(&self, id: &str) -> Option<&[ClipAlternative]> {
        self.entries.get(id).map(Vec::as_slice)
    }
}

/// Every animation id the behaviour's actions name (`SBAAnimation`'s `baa_idAnimation`), once each.
#[must_use]
pub fn behavior_animation_ids(def: &crate::behavior::CompiledBehavior) -> Vec<String> {
    let mut ids = std::collections::BTreeSet::new();
    for index in 0..def.action_count() {
        if let Some(ss2_format_cb::ActionKind::Animation { id, .. }) =
            u32::try_from(index).ok().and_then(|i| def.action(i))
            && !id.is_empty()
        {
            ids.insert(id.clone());
        }
    }
    ids.into_iter().collect()
}

/// A shared [`ClipTable`], as a puppet's action runner holds it.
pub type SharedClips = Arc<ClipTable>;

#[cfg(test)]
mod tests {
    use super::*;

    /// T09-114, T09-843: flag 1 (first pass of a loop only) drops nothing of a clip played once,
    /// neither a spawn source's release nor an attack's blast.
    #[test]
    fn a_first_loop_only_event_fires_in_a_clip_played_once() {
        let event = |class: &str, member: &str, flags| ss2_format_ans::AnimEvent {
            class: class.into(),
            frame: 20.0,
            flags,
            only_in_first_loop: false,
            params: vec![ss2_format_ans::EventParam {
                owner: class.into(),
                name: member.into(),
                value: ss2_format_ans::EventValue::Name("Barrel01".into()),
            }],
        };
        let animation = ss2_format_ans::Animation {
            name: "Spawn".into(),
            first_frame: 0,
            last_frame: 39,
            seconds_per_frame: 0.05,
            fps: 20.0,
            translations: Vec::new(),
            rotations: Vec::new(),
            scalars: Vec::new(),
            events: vec![
                event("SPuppetReleaseSpawneeAnimEvent", "psae_idAttachment", 1),
                event("SMeleeDamageAnimEvent", "mdae_idBlast", 1),
            ],
        };
        let events = blast_events(&animation, &AttachmentRig::default(), &[]);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.first_pass_only));
        assert_eq!(events[0].kind, BlastKind::ReleaseSpawnee);
        assert_eq!(events[0].id, "Barrel01");
        assert!((events[0].seconds - 1.0).abs() < 1e-6);
    }

    fn alt(weight: u32, clip: &str, seconds: Option<f32>) -> ClipAlternative {
        ClipAlternative {
            weight,
            clip: clip.into(),
            seconds,
            blasts: Vec::new(),
        }
    }

    fn model(clips: &[(&str, f32)], schemes: Vec<AnimationScheme>) -> ModelClips {
        ModelClips {
            clips: clips.iter().map(|(n, s)| Clip::plain(*n, *s)).collect(),
            schemes,
            moving: Vec::new(),
            rest: Vec::new(),
            opened: Vec::new(),
            rig: None,
            limp: None,
            attachments: None,
        }
    }

    fn scheme(
        terms: &[(&str, &[(i64, &str)])],
        base: SchemeRef<AnimationScheme>,
    ) -> AnimationScheme {
        AnimationScheme {
            terms: terms
                .iter()
                .map(|(name, alts)| ss2_format_mat::AnimationTerm {
                    name: (*name).into(),
                    alternatives: alts
                        .iter()
                        .map(|(w, a)| ss2_format_mat::AnimationAlternative {
                            weight: *w,
                            animation: (*a).into(),
                        })
                        .collect(),
                })
                .collect(),
            base,
        }
    }

    #[test]
    fn a_term_with_no_scheme_is_the_clip_name_itself() {
        let m = model(&[("Wound1", 0.5)], Vec::new());
        let r = m.resolve("Wound1");
        assert!(!r.from_scheme);
        assert_eq!(r.alternatives, [alt(1, "Wound1", Some(0.5))]);
        // A clip the model does not have is kept with no length: the action will be refused.
        assert_eq!(m.resolve("Nope").alternatives, [alt(1, "Nope", None)]);
        // A different spelling of the same name is found and reported.
        let r = m.resolve("wound1");
        assert!(r.case_folded);
        assert_eq!(r.alternatives, [alt(1, "Wound1", Some(0.5))]);
    }

    #[test]
    fn a_scheme_term_maps_to_weighted_clips_and_bases_are_searched() {
        let base = scheme(&[("Death", &[(1, "Die")])], SchemeRef::None);
        let own = scheme(
            &[("Wound", &[(1, "Wound1"), (3, "Wound2")])],
            SchemeRef::Embedded(Box::new(base.clone())),
        );
        let m = model(
            &[("Wound1", 1.0), ("Wound2", 2.0), ("Die", 3.0)],
            vec![own, base],
        );
        let wound = m.resolve("Wound");
        assert!(wound.from_scheme);
        assert_eq!(
            wound.alternatives,
            [alt(1, "Wound1", Some(1.0)), alt(3, "Wound2", Some(2.0))]
        );
        assert_eq!(m.resolve("Death").alternatives, [alt(1, "Die", Some(3.0))]);
        // Not in any scheme: itself.
        assert!(!m.resolve("Die").from_scheme);
    }

    #[test]
    fn an_alternative_without_a_name_keeps_the_term() {
        let own = scheme(&[("Wound", &[(1, "")])], SchemeRef::None);
        let m = model(&[("Wound", 1.0)], vec![own]);
        assert_eq!(
            m.resolve("Wound").alternatives,
            [alt(1, "Wound", Some(1.0))]
        );
    }

    #[test]
    fn a_term_with_no_weighted_alternative_keeps_its_own_name() {
        let own = scheme(&[("Alive", &[]), ("Idle", &[(0, "X")])], SchemeRef::None);
        let m = model(&[("Alive", 1.0), ("Idle", 2.0), ("X", 9.0)], vec![own]);
        assert_eq!(
            m.resolve("Alive").alternatives,
            [alt(1, "Alive", Some(1.0))]
        );
        assert_eq!(m.resolve("Idle").alternatives, [alt(1, "Idle", Some(2.0))]);
    }

    #[test]
    fn the_draw_follows_the_weights_and_only_happens_for_a_real_choice() {
        let one = [alt(5, "A", Some(1.0))];
        assert_eq!(
            pick(&one, || unreachable!("no draw for one alternative")).map(|a| a.clip.as_str()),
            Some("A")
        );
        let two = [alt(1, "A", Some(1.0)), alt(3, "B", Some(2.0))];
        let at = |u: f32| pick(&two, || u).map(|a| a.clip.as_str());
        assert_eq!(at(0.0), Some("A"));
        assert_eq!(at(0.24), Some("A"));
        assert_eq!(at(0.25), Some("B"));
        assert_eq!(at(0.999), Some("B"));
        assert_eq!(pick(&[], || 0.0), None);
        assert_eq!(pick(&[alt(0, "A", None), alt(0, "B", None)], || 0.0), None);
    }

    #[test]
    fn a_table_hands_out_the_length_and_refuses_a_missing_clip() {
        let m = model(&[("Wound", 0.75)], Vec::new());
        let t = ClipTable::new(&m, ["Wound", "Gone"]);
        assert_eq!(
            t.pick("Wound", || 0.0),
            Some(PickedClip {
                clip: "Wound".into(),
                seconds: 0.75,
                blasts: Vec::new()
            })
        );
        assert_eq!(t.pick("Gone", || 0.0), None);
        assert_eq!(t.pick("Unknown id", || 0.0), None);
    }

    /// T09-270: the parts of an upper-body override move over the lerp time, from rest and back.
    #[test]
    fn moved_parts_blend_from_rest_to_where_the_clip_leaves_them() {
        let open = [MovedPart {
            part: 7,
            moved: Mat4::from_translation(ss2_core::math::Vec3::X * 4.0),
        }];
        let half = blend_moved(&[], &open, 0.5);
        assert!((half[0].moved.w_axis.x - 2.0).abs() < 1e-5);
        let closing = blend_moved(&open, &[], 0.75);
        assert!((closing[0].moved.w_axis.x - 1.0).abs() < 1e-5);
        assert_eq!(blend_moved(&[], &open, 1.0), open);
        assert!(blend_moved(&open, &[], 1.0).is_empty());
    }

    /// Data-gated (T09-850): the footballer's throw hides the ball and his reload shows it.
    #[test]
    fn the_footballers_clips_hide_and_show_his_ball() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let ep = "Content/SeriousSam2/Databases/Puppets/Enemies/Footballer.ep";
        let path = puppet_model_path(&vfs, ep).unwrap();
        let model = ModelClips::load(&vfs, &path).unwrap();
        for (clip, kind) in [
            ("FootballPlayer_Fire", BlastKind::HideAttachment),
            ("FootballPlayer_Reload", BlastKind::ShowAttachment),
        ] {
            let found = model.resolve_plain(clip);
            assert!(
                found
                    .blasts
                    .iter()
                    .any(|e| e.kind == kind && e.id == "Ball"),
                "{clip}: {:?}",
                found.blasts
            );
        }
    }
}
