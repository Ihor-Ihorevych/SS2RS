//! Where a model's named attachment is: the barrel a shot leaves from, the hand a blow lands with
//! (roadmap T09-113; `docs/re/puppet-attacks.md` sections 5.1 and 7).
//!
//! A shooting blast names `sb_idBarellAttachment` (default `Barrel01`) and a melee blast
//! `mb_idAttachment`; the original asks the puppet's model instance for that attachment's absolute
//! placement (`GetAttachmentAbsolutePlacement`): the position and orientation of the named slot on
//! the model *as it is posed at that moment*. The slots are the model's **attachment children**
//! (`ss2_format_mdl::AttachmentChild`: a name, the bone it hangs on, an offset from that bone); a
//! slot filled with another model (a zombie's shotgun, a soldier's rifle) also offers that model's
//! own slots, which is where most `Barrel01`s are: 209 of the 243 attachment names the 90 puppet
//! parameter files give resolve (204 as slots, 5 as bones; the rest are NPC gun carriers whose guns
//! are put in their hands by scripts, and unused defaults).
//!
//! [`AttachmentRig`] is the data half, read once at level load from the model and its skeleton
//! (and the attached models'): [`AttachmentRig::place_at`] gives the model-space [`Placement`] of
//! a slot at one frame of an animation, or at the **rest pose** when no animation is given. The
//! animation-time placement of every attack event of every clip is worked out at level load
//! ([`crate::model_clips`]) so the simulation reads no file and poses no skeleton while it runs.
//!
//! **A slot's bone is found by its name** (`AttachmentChild::parent_among`, T04-059): the skeleton may be stored
//! in the model, in a `.skl` or in a `.rsc` file, and only the name means the same in all three. A slot that names
//! no bone sits on the model's origin; one that names a bone its skeleton does not have is not made, as in the
//! original.
//!
//! **A slot's stretch carries down** (T04-061): the slots inside a stretched held model are as far from it as the
//! stretched model shows them.
//!
//! An attached model is placed at *its own* rest pose. For the enemies' own guns and staffs that is exact: they
//! have no clips (T09-122). The player's weapon models that characters carry (the Zap gun, also built into the
//! bride soldier's model; the Uzi) have clips; the original's puppet was not seen to play one on a tool it holds,
//! and which pose such a model then shows was not read, so for them the rest pose is a stand-in. Everything here is in **model space**: the
//! puppet's stretch comes in with the matrix a placement is taken through
//! ([`crate::entities::PuppetRuntime::world_from_model`], T09-147).

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ans::{AnimSet, Animation, LoopMode, Pose};
use ss2_format_mdl::{
    AnimSetSource, AttachedModel, AttachmentChild, Model, SkeletonSource, SlotParent,
};
use ss2_format_skl::Skeleton;
use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
use ss2_vfs::{Vfs, VfsPath};

/// How deep attached models are followed (a model holding a model holding a model).
const MAX_DEPTH: usize = 4;

/// A position and an orientation in a model's own space.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    /// Where.
    pub position: Vec3,
    /// How it faces (the slot's forward is its local -Z, the engine's convention).
    pub rotation: Quat,
}

impl Placement {
    /// A placement at `position` facing as `rotation`.
    #[must_use]
    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    /// The placement a transform gives.
    #[must_use]
    pub fn from_matrix(m: Mat4) -> Self {
        let (_, rotation, position) = m.to_scale_rotation_translation();
        Self { position, rotation }
    }

    /// This placement taken through `transform` (a model-to-world matrix): the world position and
    /// orientation.
    #[must_use]
    pub fn transformed(&self, transform: &Mat4) -> Self {
        let (_, model_rotation, _) = transform.to_scale_rotation_translation();
        Self {
            position: transform.transform_point3(self.position),
            rotation: model_rotation * self.rotation,
        }
    }

    /// The direction the slot faces (its local -Z).
    #[must_use]
    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }
}

/// One attachment slot of a model.
#[derive(Clone, Debug)]
struct Slot {
    name: String,
    /// The bone it hangs on (index into the skeleton), `None`: the model's origin.
    bone: Option<usize>,
    /// The slot's offset from its bone and the stretch of what fills it ([`AttachmentChild::local_matrix`]).
    offset: Mat4,
    /// The model that fills it, with its own slots.
    held: Option<Box<AttachmentRig>>,
}

/// A model's attachment slots and the skeleton they hang on (module docs).
#[derive(Clone, Debug, Default)]
pub struct AttachmentRig {
    skeleton: Option<SkeletonData>,
    slots: Vec<Slot>,
    rest: Vec<Mat4>,
}

/// The posed form of LOD 0 of `skeleton`, bones named; also what `asset-export` writes (T11-014b).
#[must_use]
pub fn skeleton_data(skeleton: &Skeleton) -> Option<SkeletonData> {
    let lod = skeleton.lods().first()?;
    let bones = lod
        .bones()
        .iter()
        .map(|b| SkeletonBone {
            id: b.id,
            parent: b.parent,
            rest: BoneTransform::new(b.local_rotation, b.local_translation),
            inverse_bind: b.inverse_bind,
        })
        .collect();
    SkeletonData::new(bones)
        .and_then(|s| s.with_bone_names(lod.bones().iter().map(|b| b.name.clone())))
        .ok()
}

/// The skeleton of `model`, embedded or an external file read through `vfs` (`.skl` or `.rsc`).
fn model_skeleton(vfs: &dyn Vfs, model: &Model) -> Option<SkeletonData> {
    match &model.skeleton {
        SkeletonSource::Embedded(s) => skeleton_data(s),
        SkeletonSource::External(path) => VfsPath::new(path)
            .ok()
            .and_then(|p| vfs.read(&p).ok())
            .and_then(|b| Skeleton::parse(&b).ok())
            .and_then(|s| skeleton_data(&s)),
        _ => None,
    }
}

/// The clip called `clip` of `model`, from its own animation sets or the files they are in.
fn model_clip(vfs: &dyn Vfs, model: &Model, clip: &str) -> Option<Animation> {
    let find = |set: &AnimSet| set.animation(clip).cloned();
    model.anim_sets.iter().find_map(|source| match source {
        AnimSetSource::Embedded(set) => find(set),
        AnimSetSource::External(path) => {
            let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
            find(&AnimSet::from_bytes(&bytes).ok()?)
        }
        AnimSetSource::Unreadable(_) | AnimSetSource::None => None,
    })
}

/// The bones of `model` in the first frame of the clip `clip`, at rest without one (an empty name,
/// or a clip it does not have): each by name, in the model's space. `None` without a skeleton.
pub(crate) fn bones_at(vfs: &dyn Vfs, model: &Model, clip: &str) -> Option<Vec<(String, Mat4)>> {
    let skeleton = model_skeleton(vfs, model)?;
    let local = model_clip(vfs, model, clip).map_or_else(
        || skeleton.rest_pose(),
        |a| posed_local(&skeleton, &a, &a.sample_frame(0.0)),
    );
    let at = skeleton.model_transforms(&local).ok()?;
    Some(
        at.iter()
            .enumerate()
            .filter_map(|(i, m)| Some((skeleton.bone_name(i)?.to_string(), *m)))
            .collect(),
    )
}

/// The bone (an index into `skeleton`, `None`: the model's origin) `child` sits on; `None` when it names a bone
/// that is not there, so the slot does not exist (module docs).
fn slot_bone(child: &AttachmentChild, skeleton: Option<&SkeletonData>) -> Option<Option<usize>> {
    let names = skeleton
        .into_iter()
        .flat_map(|s| (0..s.bones().len()).map(|i| s.bone_name(i).unwrap_or_default()));
    match child.parent_among(names) {
        SlotParent::Origin => Some(None),
        SlotParent::Bone(i) => Some(Some(i)),
        SlotParent::Missing => None,
    }
}

/// Where `child`, a slot of `model`, is in the model's own space with its skeleton at rest, with the stretch of what
/// fills it (the matrix to draw the held model with); `None` when the slot
/// does not exist (it names a bone that is not there). For a caller that holds the child itself, where several
/// slots share a name (an item's wrapper model).
#[must_use]
pub fn slot_at_rest(vfs: &dyn Vfs, model: &Model, child: &AttachmentChild) -> Option<Mat4> {
    let skeleton = model_skeleton(vfs, model);
    let Some(bone) = slot_bone(child, skeleton.as_ref())? else {
        return Some(child.local_matrix());
    };
    let skeleton = skeleton?;
    let rest = skeleton.model_transforms(&skeleton.rest_pose()).ok()?;
    Some(*rest.get(bone)? * child.local_matrix())
}

/// The parent-relative pose of `skeleton` in `pose` of `animation`: the rest pose with the keyed bones set.
pub(crate) fn posed_local(
    skeleton: &SkeletonData,
    animation: &Animation,
    pose: &Pose,
) -> Vec<BoneTransform> {
    // T09-228: a translation is scaled to this skeleton's bone, as the drawn pose is.
    skeleton.pose_from_named_tracks(
        animation
            .translations
            .iter()
            .zip(pose.translations.iter().copied())
            .map(|(t, value)| {
                let scale = skeleton.index_of_name(&t.target).map_or(1.0, |bone| {
                    ss2_world::load::retarget_scale(t.inverse_bone_length, skeleton, bone)
                });
                (t.target.as_str(), value.map(|c| c * scale))
            }),
        animation
            .rotations
            .iter()
            .map(|t| t.target.as_str())
            .zip(pose.rotations.iter().copied()),
    )
}

/// The model-space matrices of `skeleton`'s bones in `pose` of `animation`.
fn posed_palette(skeleton: &SkeletonData, animation: &Animation, pose: &Pose) -> Option<Vec<Mat4>> {
    skeleton
        .model_transforms(&posed_local(skeleton, animation, pose))
        .ok()
}

/// A slot carried round by a looping clip of its model's own skeleton (T09-273: an item's prop on the
/// wrapper's `ItemHolder` bone, which the clip turns and bobs).
#[derive(Clone, Debug)]
pub struct SlotMotion {
    skeleton: SkeletonData,
    bone: usize,
    local: Mat4,
    animation: Animation,
}

impl SlotMotion {
    /// The clip `clip` of `model` carrying its slot `child`; `None` when the slot sits on no bone or the model
    /// has no such clip, so nothing moves it.
    #[must_use]
    pub fn load(vfs: &dyn Vfs, model: &Model, child: &AttachmentChild, clip: &str) -> Option<Self> {
        let skeleton = model_skeleton(vfs, model)?;
        let bone = slot_bone(child, Some(&skeleton))??;
        let animation = model_clip(vfs, model, clip)?;
        Some(Self::new(skeleton, bone, child.local_matrix(), animation))
    }

    /// From its parts: `local` is the slot on `bone`.
    #[must_use]
    pub fn new(skeleton: SkeletonData, bone: usize, local: Mat4, animation: Animation) -> Self {
        Self {
            skeleton,
            bone,
            local,
            animation,
        }
    }

    /// The same motion carrying a slot `then` of the model that fills this one: what hangs on a
    /// turning prop turns with it.
    #[must_use]
    pub fn carrying(mut self, then: Mat4) -> Self {
        self.local *= then;
        self
    }

    /// Where the slot is in the model's own space `seconds` after the clip started, looping.
    #[must_use]
    pub fn at(&self, seconds: f64) -> Mat4 {
        let pose = self.animation.sample(seconds, LoopMode::Loop);
        posed_palette(&self.skeleton, &self.animation, &pose)
            .and_then(|palette| palette.get(self.bone).copied())
            .map_or(self.local, |bone| bone * self.local)
    }
}

impl AttachmentRig {
    /// The rig of `model`: its skeleton (embedded, or an external file through `vfs`) and its
    /// slots, followed into the models that fill them.
    #[must_use]
    pub fn from_model(vfs: &dyn Vfs, model: &Model) -> Self {
        Self::build(vfs, model, 0)
    }

    fn build(vfs: &dyn Vfs, model: &Model, depth: usize) -> Self {
        let skeleton = model_skeleton(vfs, model);
        let rest = skeleton.as_ref().map_or_else(Vec::new, |s| {
            s.model_transforms(&s.rest_pose()).unwrap_or_default()
        });
        let slots = model
            .children
            .iter()
            .filter_map(|c| Some((c, slot_bone(c, skeleton.as_ref())?)))
            .map(|(c, bone)| Slot {
                name: c.name.clone(),
                bone,
                offset: c.local_matrix(),
                held: match &c.model {
                    AttachedModel::External(path) if depth < MAX_DEPTH => VfsPath::new(path)
                        .ok()
                        .and_then(|p| vfs.read(&p).ok())
                        .and_then(|b| Model::from_bytes(&b).ok())
                        .map(|m| Box::new(Self::build(vfs, &m, depth + 1))),
                    _ => None,
                },
            })
            .collect();
        Self {
            skeleton,
            slots,
            rest,
        }
    }

    /// A rig from slots at fixed offsets from the model's origin (a hand-built model, tests).
    #[must_use]
    pub fn with_origin_slots(slots: impl IntoIterator<Item = (String, Placement)>) -> Self {
        Self {
            skeleton: None,
            slots: slots
                .into_iter()
                .map(|(name, p)| Slot {
                    name,
                    bone: None,
                    offset: Mat4::from_rotation_translation(p.rotation, p.position),
                    held: None,
                })
                .collect(),
            rest: Vec::new(),
        }
    }

    /// A rig from a skeleton and slots `(name, id of the bone it hangs on, offset)` (a hand-built
    /// model, tests); a slot whose bone is not in the skeleton hangs at the origin.
    #[must_use]
    pub fn from_parts(
        skeleton: SkeletonData,
        slots: impl IntoIterator<Item = (String, u32, Placement)>,
    ) -> Self {
        let rest = skeleton
            .model_transforms(&skeleton.rest_pose())
            .unwrap_or_default();
        let slots = slots
            .into_iter()
            .map(|(name, bone, p)| Slot {
                name,
                bone: skeleton.index_of(bone),
                offset: Mat4::from_rotation_translation(p.rotation, p.position),
                held: None,
            })
            .collect();
        Self {
            skeleton: Some(skeleton),
            slots,
            rest,
        }
    }

    /// Every attachment name the rig can place, its own slots first, then those of the models
    /// held in them, then the names of its bones (no repeats).
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        self.collect_names(&mut out);
        out
    }

    fn collect_names(&self, out: &mut Vec<String>) {
        let mut add = |n: &str| {
            if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
                out.push(n.to_string());
            }
        };
        for s in &self.slots {
            add(&s.name);
        }
        let mut deeper = Vec::new();
        for s in &self.slots {
            if let Some(h) = &s.held {
                h.collect_names(&mut deeper);
            }
        }
        for n in &deeper {
            add(n);
        }
        if let Some(sk) = &self.skeleton {
            for i in 0..sk.bones().len() {
                if let Some(n) = sk.bone_name(i) {
                    add(n);
                }
            }
        }
    }

    /// The model's own slots, in the file's order, each with the name of the bone it sits on (`None`: the
    /// model's origin). Slots that do not exist (module docs) are not among them.
    pub fn slot_bones(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.slots.iter().map(|s| {
            let bone = s
                .bone
                .and_then(|b| self.skeleton.as_ref().and_then(|sk| sk.bone_name(b)));
            (s.name.as_str(), bone)
        })
    }

    /// Where the bone `name` is in model space with the skeleton at rest (its pivot); `None`
    /// without such a bone.
    #[must_use]
    pub fn bone_point(&self, name: &str) -> Option<Vec3> {
        let index = self.skeleton.as_ref()?.index_of_name(name)?;
        self.rest.get(index).map(|m| m.transform_point3(Vec3::ZERO))
    }

    /// The model's skeleton, `None` for a rig without one.
    #[must_use]
    pub fn skeleton(&self) -> Option<&SkeletonData> {
        self.skeleton.as_ref()
    }

    /// The names of the skeleton's bones, in bone order (none without a skeleton; a bone with no
    /// name is left out).
    #[must_use]
    pub fn bone_names(&self) -> Vec<String> {
        let Some(sk) = &self.skeleton else {
            return Vec::new();
        };
        (0..sk.bones().len())
            .filter_map(|i| {
                sk.bone_name(i)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
            })
            .collect()
    }

    /// Whether the attachment (or bone) `name` hangs on the bone `ancestor` or on one of its
    /// descendants (ignoring ASCII case): a slot is on its bone, a bone on itself.
    #[must_use]
    pub fn hangs_on(&self, name: &str, ancestor: &str) -> bool {
        let Some(sk) = &self.skeleton else {
            return false;
        };
        let bone = self
            .slots
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                // A slot of a held model goes with the slot the model is in.
                let held = |s: &&Slot| s.held.as_ref().is_some_and(|h| h.has(name));
                self.slots.iter().find(held)
            })
            .map_or_else(|| sk.index_of_name(name), |s| s.bone);
        let Some(target) = sk.index_of_name(ancestor) else {
            return false;
        };
        let mut at = bone;
        // A skeleton is a forest: the walk ends at a root.
        for _ in 0..sk.bones().len() {
            let Some(i) = at else {
                return false;
            };
            if i == target {
                return true;
            }
            at = sk.bones()[i].parent.and_then(|p| sk.index_of(p));
        }
        false
    }

    /// Whether the rig has the attachment `name` (ignoring ASCII case).
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.find(name, &self.rest).is_some()
    }

    /// The model-space placement of attachment `name` with the skeleton at its rest pose.
    #[must_use]
    pub fn place_at_rest(&self, name: &str) -> Option<Placement> {
        self.find(name, &self.rest).map(Placement::from_matrix)
    }

    /// The model-space placement of attachment `name` at `frame` of `animation` (the animation's
    /// own frame number, as an event stores it).
    #[must_use]
    pub fn place_at(&self, name: &str, animation: &Animation, frame: f32) -> Option<Placement> {
        let Some(skeleton) = &self.skeleton else {
            return self.place_at_rest(name);
        };
        let palette = posed_palette(skeleton, animation, &animation.sample_frame(frame))?;
        self.find(name, &palette).map(Placement::from_matrix)
    }

    /// The matrix of the attachment, given this model's palette.
    fn find(&self, name: &str, palette: &[Mat4]) -> Option<Mat4> {
        let base = |s: &Slot| {
            s.bone
                .and_then(|b| palette.get(b))
                .copied()
                .unwrap_or(Mat4::IDENTITY)
        };
        if let Some(s) = self
            .slots
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
        {
            return Some(base(s) * s.offset);
        }
        for s in &self.slots {
            if let Some(held) = &s.held
                && let Some(m) = held.find(name, &held.rest)
            {
                return Some(base(s) * s.offset * m);
            }
        }
        // A bone itself.
        let sk = self.skeleton.as_ref()?;
        let i = sk.index_of_name(name).or_else(|| {
            (0..sk.bones().len()).find(|i| {
                sk.bone_name(*i)
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
        })?;
        palette.get(i).copied()
    }
}

#[cfg(test)]
#[path = "model_attach_tests.rs"]
mod tests;
