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
//! **Not exact**: an attached model is placed at *its own* rest pose (a held gun that has an
//! animation of its own is not animated); a skeleton stored as an external `.rsc` (10 models) is
//! not read and its slots hang at the model's origin. Everything here is in **model space**: the
//! puppet's stretch comes in with the matrix a placement is taken through
//! ([`crate::entities::PuppetRuntime::world_from_model`], T09-147).

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ans::Animation;
use ss2_format_mdl::{AttachedModel, Model, SkeletonSource};
use ss2_format_skl::Skeleton;
use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
use ss2_vfs::{Vfs, VfsPath};

/// How deep attached models are followed (a model holding a model holding a model).
const MAX_DEPTH: usize = 4;

/// A position and an orientation in a model's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// The slot's offset from its bone.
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

fn skeleton_data(skeleton: &Skeleton) -> Option<SkeletonData> {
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

impl AttachmentRig {
    /// The rig of `model`: its skeleton (embedded, or an external `.skl` through `vfs`) and its
    /// slots, followed into the models that fill them.
    #[must_use]
    pub fn from_model(vfs: &dyn Vfs, model: &Model) -> Self {
        Self::build(vfs, model, 0)
    }

    fn build(vfs: &dyn Vfs, model: &Model, depth: usize) -> Self {
        let skeleton = match &model.skeleton {
            SkeletonSource::Embedded(s) => skeleton_data(s),
            SkeletonSource::External(path) if path.to_ascii_lowercase().ends_with(".skl") => {
                VfsPath::new(path)
                    .ok()
                    .and_then(|p| vfs.read(&p).ok())
                    .and_then(|b| Skeleton::parse(&b).ok())
                    .and_then(|s| skeleton_data(&s))
            }
            _ => None,
        };
        let rest = skeleton.as_ref().map_or_else(Vec::new, |s| {
            s.model_transforms(&s.rest_pose()).unwrap_or_default()
        });
        let slots = model
            .children
            .iter()
            .map(|c| Slot {
                name: c.name.clone(),
                bone: skeleton.as_ref().and_then(|s| s.index_of(c.parent_bone)),
                offset: Mat4::from_rotation_translation(c.rotation, c.translation),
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
        let pose = animation.sample_frame(frame);
        let local = skeleton.pose_from_named_tracks(
            animation
                .translations
                .iter()
                .map(|t| t.target.as_str())
                .zip(pose.translations.iter().copied()),
            animation
                .rotations
                .iter()
                .map(|t| t.target.as_str())
                .zip(pose.rotations.iter().copied()),
        );
        let palette = skeleton.model_transforms(&local).ok()?;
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
