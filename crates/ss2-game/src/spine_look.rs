//! How a walking character's upper body follows what it looks at (T09-103).
//!
//! The parameter file of nearly every walking character names a **spine file** (`.pss`): two to seven bones and the
//! share of the look angle each takes, with a matrix that says which of the bone's own axes the heading and the
//! pitch turn it about. The angle is the look direction less the heading of the model, no farther than the
//! character's look-around limits, so a character that stands turned aside from its foe twists its chest or its
//! neck to it. Three directions follow one another:
//!
//! * the **body** turns as [`crate::facing`] says,
//! * the **model** follows the body at [`MODEL_TURN_SPEED`] at most,
//! * the **look** follows the look target at [`LOOK_TURN_SPEED`], or at the character's own speed.
//!
//! The drawing follows it at the picture's own pace. The simulation keeps a look of its own for each character
//! ([`crate::entities::PuppetRuntime::look`], T09-868), because a shot leaves from the barrel on the twisted model
//! and may bend only so far from where that barrel points ([`Aiming`]): a tank that drives round the player shoots
//! at him from its turned turret. It also waits for the look, not for its body, before it shoots.
//!
//! T09-871: that look is the one place that says how the upper body is turned. The picture reads it
//! ([`crate::entities::PuppetRuntime::aiming`]); so do the barrels, the places a scripted swing's blows are measured
//! from (at the moment the blow lands) and, for the characters whose hit volumes follow their bones, the volumes
//! that hang on a bone of the spine ([`crate::bone_pose`]). It is stepped once a tick for each character, before the
//! bones, on the host and on a co-op client alike. A character that sits on a ride turns its upper body but not
//! its model ([`Look::seat`]).
//!
//! **Stand-ins:** a character looks at its look target whenever it has one (the few movers that look where they walk
//! do not say so here) and straight ahead without one; a rider looks at its foe like any walker (the original turns
//! it by a placement it takes from its seat, whose input is not known here); a character whose hit volumes do not
//! follow its bones (`pbp_bBonesMoveHulls`, 106 of the 126 files) keeps them where the model rests, as the original
//! does.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamTree, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

use crate::facing::wrap;
use crate::model_attach::{AttachmentRig, Placement};

/// `ggp_fLeggedPuppetRenderableRotation`: how fast the model follows the body, radians per second.
pub const MODEL_TURN_SPEED: f32 = std::f32::consts::TAU;
/// `ggp_fLeggedPuppetLookRotation`: how fast the look direction turns, radians per second, for a character that has
/// no speed of its own.
pub const LOOK_TURN_SPEED: f32 = std::f32::consts::FRAC_PI_2;
/// The longest step one frame takes, seconds: a character seen again after a pause does not jump.
const MAX_STEP: f32 = 0.25;

/// One bone that bends with the look.
#[derive(Clone, Debug, PartialEq)]
pub struct SpineBone {
    /// The bone's name.
    pub name: String,
    /// Its share of the angle.
    pub ratio: f32,
}

/// How far and how fast a walking character looks about.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LookLimits {
    /// `lpbp_fMaxLookAroundAngleH`, radians.
    pub max_heading: f32,
    /// `lpbp_fMaxLookAroundAngleP`, radians.
    pub max_pitch: f32,
    /// How fast the look turns, radians per second.
    pub speed: f32,
}

impl LookLimits {
    /// Those of a parameter file; `None` when it is no walking character's or names no spine.
    #[must_use]
    pub fn of(params: &EntityParams) -> Option<Self> {
        let body = body_of(params)?;
        body.get(BODY, "lpbp_psdPuppetSpineData")?.as_file()?;
        let number = |name: &str| {
            body.get(BODY, name)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
        };
        Some(Self {
            max_heading: number("lpbp_fMaxLookAroundAngleH")?.to_radians(),
            max_pitch: number("lpbp_fMaxLookAroundAngleP")?.to_radians(),
            speed: number("lpbp_fLookRotationOverride")
                .filter(|v| *v >= 0.0)
                .map_or(LOOK_TURN_SPEED, f32::to_radians),
        })
    }
}

/// The class of the record a walking character's look is in.
const BODY: &str = "SLeggedPuppetBodyParams";

/// That record of a parameter file.
fn body_of(params: &EntityParams) -> Option<&ParamObject> {
    params
        .root
        .members
        .iter()
        .filter_map(|m| m.value.as_object())
        .find(|o| o.class == BODY)
}

/// How a character looks about: its limits and its spine.
#[derive(Clone, Debug, PartialEq)]
pub struct LookParams {
    /// How far and how fast.
    pub limits: LookLimits,
    /// The rows of the matrix from heading, pitch and banking to the bone's own.
    pub axes: [Vec3; 3],
    /// The bones.
    pub bones: Vec<SpineBone>,
}

impl LookParams {
    /// Read those of the parameter file at `path`; `None` when it is no walking character's or names no spine.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, path: &str) -> Option<Self> {
        let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
        let params = EntityParams::from_bytes(&bytes).ok()?;
        let limits = LookLimits::of(&params)?;
        let spine = body_of(&params)?
            .get(BODY, "lpbp_psdPuppetSpineData")?
            .as_file()?;
        let bytes = vfs.read(&VfsPath::new(spine).ok()?).ok()?;
        let tree = ParamTree::from_bytes(&bytes, "puppet spine data").ok()?;
        let (axes, bones) = spine_of(&tree.root)?;
        Some(Self {
            limits,
            axes,
            bones,
        })
    }

    /// What bone `bone` is turned by, in its own frame, on top of its animation, for the look angle `bend`
    /// (heading, pitch).
    #[must_use]
    pub fn turn_of(&self, bone: &SpineBone, bend: (f32, f32)) -> Quat {
        turn_about(&self.axes.map(|row| row * bone.ratio), bend)
    }
}

/// The matrix and the bones of a spine file.
fn spine_of(root: &ParamObject) -> Option<([Vec3; 3], Vec<SpineBone>)> {
    let mut numbers = Vec::new();
    numbers_in(root.find("psd_mSwizzling")?, &mut numbers);
    let [a, b, c, d, e, f, g, h, i] = <[f32; 9]>::try_from(numbers).ok()?;
    let axes = [Vec3::new(a, b, c), Vec3::new(d, e, f), Vec3::new(g, h, i)];
    let mut bones = Vec::new();
    bones_in(root.find("psd_apsbBones")?, &mut bones);
    let finite = axes.iter().all(|r| r.is_finite()) && bones.iter().all(|b| b.ratio.is_finite());
    (finite && !bones.is_empty()).then_some((axes, bones))
}

/// Every number in `value`, in order.
fn numbers_in(value: &ParamValue, out: &mut Vec<f32>) {
    match value {
        ParamValue::Object(o) => o.members.iter().for_each(|m| numbers_in(&m.value, out)),
        ParamValue::List(l) => l.iter().for_each(|v| numbers_in(v, out)),
        v => out.extend(v.as_f64().map(|v| v as f32)),
    }
}

/// Every spine bone in `value`, in order.
fn bones_in(value: &ParamValue, out: &mut Vec<SpineBone>) {
    match value {
        ParamValue::Object(o) => {
            if let (Some(ParamValue::Ident(name)), Some(ratio)) = (
                o.find("psb_idName"),
                o.find("psb_fBendRatio").and_then(ParamValue::as_f64),
            ) {
                out.push(SpineBone {
                    name: name.clone(),
                    ratio: ratio as f32,
                });
            } else {
                o.members.iter().for_each(|m| bones_in(&m.value, out));
            }
        }
        ParamValue::List(l) => l.iter().for_each(|v| bones_in(v, out)),
        _ => {}
    }
}

/// Where a character's model and look are turned now, world headings in radians (0 faces -Z, positive to the left).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Look {
    model: f32,
    heading: f32,
    pitch: f32,
    at: f32,
}

impl Look {
    /// A character first seen at `time` with its body turned to `body`: it looks straight ahead.
    #[must_use]
    pub fn ahead(body: f32, time: f32) -> Self {
        Self {
            model: body,
            heading: body,
            pitch: 0.0,
            at: time,
        }
    }

    /// Go on to `time`: the body is turned to `body` and the character wants to look along `wanted` (heading and
    /// pitch), or straight ahead.
    pub fn step(&mut self, limits: &LookLimits, body: f32, wanted: Option<(f32, f32)>, time: f32) {
        let dt = (time - self.at).clamp(0.0, MAX_STEP);
        self.at = time;
        let towards = |from: f32, to: f32, speed: f32| {
            let most = speed * dt;
            wrap(from + wrap(to - from).clamp(-most, most))
        };
        self.model = towards(self.model, body, MODEL_TURN_SPEED);
        let (heading, pitch) = wanted.unwrap_or((body, 0.0));
        self.heading = towards(self.heading, heading, limits.speed);
        self.pitch = towards(self.pitch, pitch, limits.speed);
    }

    /// A character that sits on a ride has its model carried by the seat, not following its body: it is turned as the
    /// body is (T09-871).
    pub fn seat(&mut self, body: f32) {
        self.model = body;
    }

    /// How far the model is turned from the body, whose heading is `body`.
    #[must_use]
    pub fn model_offset(&self, body: f32) -> f32 {
        wrap(self.model - body)
    }

    /// The angle the spine takes (heading, pitch), inside the character's limits.
    #[must_use]
    pub fn bend(&self, limits: &LookLimits) -> (f32, f32) {
        let (h, p) = (limits.max_heading.max(0.0), limits.max_pitch.max(0.0));
        (
            wrap(self.heading - self.model).clamp(-h, h),
            self.pitch.clamp(-p, p),
        )
    }
}

impl Look {
    /// How long the look needs to get to `wanted`, seconds (`GetMatchDesiredLookTime`); 0 for a look that does not
    /// turn.
    #[must_use]
    pub fn time_to(&self, limits: &LookLimits, wanted: (f32, f32)) -> f32 {
        if limits.speed <= 0.0 {
            return 0.0;
        }
        let heading = wrap(wanted.0 - self.heading).abs();
        heading.max(wrap(wanted.1 - self.pitch).abs()) / limits.speed
    }

    /// The way it looks now, a unit vector of the world.
    #[must_use]
    pub fn direction(&self) -> Vec3 {
        Quat::from_rotation_y(self.heading) * Quat::from_rotation_x(self.pitch) * Vec3::NEG_Z
    }

    /// How the model is turned for a shot, with its body turned to `body`.
    #[must_use]
    pub fn aiming(&self, limits: &LookLimits, body: f32) -> Aiming {
        Aiming {
            model: self.model_offset(body),
            bend: self.bend(limits),
        }
    }
}

/// How a character is turned from its body's front when a shot leaves, radians.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Aiming {
    /// How far the model is behind the body ([`Look::model_offset`]).
    pub model: f32,
    /// The angle its spine takes ([`Look::bend`]).
    pub bend: (f32, f32),
}

impl crate::entities::PuppetRuntime {
    /// How this character's upper body is turned now, the one answer the picture, its barrels, its blows and what a
    /// shot meets are given (T09-871); nothing turned for one that does not look about.
    #[must_use]
    pub fn aiming(&self) -> Aiming {
        self.look.zip(self.body.and_then(|b| b.look)).map_or_else(
            Aiming::default,
            |(look, limits)| {
                let body = crate::facing::heading_of(crate::entities::puppet_forward(self));
                look.aiming(&limits, body)
            },
        )
    }
}

/// A spine bone a barrel hangs on, as a clip poses it at the shot.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Joint {
    /// The bone in model space.
    pub at: Placement,
    /// [`LookParams::axes`] times the bone's share.
    pub axes: [Vec3; 3],
}

impl Aiming {
    /// Where the barrel that its clip puts at `barrel` is and points, in the space of the body: `joints` are the
    /// spine bones above it, the root first.
    #[must_use]
    pub fn turned(&self, barrel: &Placement, joints: &[Joint]) -> Placement {
        let mut out = *barrel;
        for joint in joints.iter().rev() {
            let turn = joint.at.rotation
                * turn_about(&joint.axes, self.bend)
                * joint.at.rotation.inverse();
            out = Placement::new(
                joint.at.position + turn * (out.position - joint.at.position),
                turn * out.rotation,
            );
        }
        let model = Quat::from_rotation_y(self.model);
        Placement::new(model * out.position, model * out.rotation)
    }
}

/// The turn of a bone for the look angle `bend`, in its own frame.
fn turn_about(axes: &[Vec3; 3], bend: (f32, f32)) -> Quat {
    let angle = Vec3::new(bend.0, bend.1, 0.0);
    let [heading, pitch, banking] = axes.map(|row| row.dot(angle));
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(banking)
}

/// The spine of a model for what hangs on it: which of its bones each barrel goes with.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Twist {
    /// By the attachment's name in lower case: the spine bones above it, the root first, and their [`Joint::axes`].
    above: std::collections::BTreeMap<String, Vec<(String, [Vec3; 3])>>,
}

impl Twist {
    /// The spine `params` of the model `rig` for its attachments `names`.
    #[must_use]
    pub fn new(
        params: &LookParams,
        rig: &AttachmentRig,
        names: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut bones: Vec<&SpineBone> = params.bones.iter().collect();
        // The root first: it has the fewest of the others above it.
        bones.sort_by_key(|b| {
            let above = |o: &&SpineBone| rig.hangs_on(&b.name, &o.name);
            params.bones.iter().filter(above).count()
        });
        let above = names.into_iter().map(|name| {
            let on = bones
                .iter()
                .filter(|b| rig.hangs_on(&name, &b.name))
                .map(|b| (b.name.clone(), params.axes.map(|row| row * b.ratio)))
                .collect();
            (name.to_ascii_lowercase(), on)
        });
        Self {
            above: above.collect(),
        }
    }

    /// The joints above the attachment `name` at the clip event `event`, the root first.
    #[must_use]
    pub fn joints(&self, event: &crate::model_clips::BlastEvent, name: &str) -> Vec<Joint> {
        let Some(above) = self.above.get(&name.to_ascii_lowercase()) else {
            return Vec::new();
        };
        above
            .iter()
            .filter_map(|(bone, axes)| {
                Some(Joint {
                    at: event.place(bone)?,
                    axes: *axes,
                })
            })
            .collect()
    }
}

/// The heading and the pitch from `eye` to `point`; `None` when they are the same place.
#[must_use]
pub fn direction_to(eye: Vec3, point: Vec3) -> Option<(f32, f32)> {
    let to = (point - eye).try_normalize()?;
    Some((crate::facing::heading_of(to), to.y.clamp(-1.0, 1.0).asin()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> LookParams {
        LookParams {
            limits: LookLimits {
                max_heading: 1.0,
                max_pitch: 0.5,
                speed: LOOK_TURN_SPEED,
            },
            // The usual spine file: the bone lies along its own -Z.
            axes: [Vec3::ZERO, Vec3::Y, Vec3::NEG_X],
            bones: vec![
                SpineBone {
                    name: "MidTorso".into(),
                    ratio: 0.4,
                },
                SpineBone {
                    name: "Chest".into(),
                    ratio: 0.6,
                },
            ],
        }
    }

    #[test]
    fn the_look_turns_at_its_speed_and_stops_at_the_limits() {
        let p = params();
        let mut look = Look::ahead(0.0, 0.0);
        look.step(&p.limits, 0.0, Some((0.5, -0.1)), 0.1);
        let (h, v) = look.bend(&p.limits);
        assert!((h - LOOK_TURN_SPEED * 0.1).abs() < 1e-5 && (v + 0.1).abs() < 1e-5);
        for i in 2..40 {
            look.step(&p.limits, 0.0, Some((2.0, -1.5)), i as f32 * 0.1);
        }
        assert_eq!(look.bend(&p.limits), (1.0, -0.5));
        // Without a target it looks ahead again.
        for i in 40..80 {
            look.step(&p.limits, 0.0, None, i as f32 * 0.1);
        }
        let (h, v) = look.bend(&p.limits);
        assert!(h.abs() < 1e-5 && v.abs() < 1e-5);
    }

    #[test]
    fn the_model_follows_a_fast_body_at_a_turn_a_second() {
        let p = params();
        let mut look = Look::ahead(0.0, 0.0);
        look.step(&p.limits, 3.0, None, 0.1);
        assert!((look.model_offset(3.0) + 3.0 - MODEL_TURN_SPEED * 0.1).abs() < 1e-5);
        look.step(&p.limits, 3.0, None, 0.3);
        look.step(&p.limits, 3.0, None, 0.5);
        assert!(look.model_offset(3.0).abs() < 1e-5);
        // The short way round.
        let mut look = Look::ahead(3.0, 0.0);
        look.step(&p.limits, -3.0, None, 0.2);
        assert!(look.model_offset(-3.0).abs() < 1e-5);
    }

    /// T09-868: a barrel is put where the bent skeleton has it, whatever the pose, and one below the spine stays.
    #[test]
    fn a_barrel_goes_with_the_spine_bones_it_hangs_on() {
        use crate::model_clips::{BlastEvent, BlastKind};
        use ss2_core::math::Mat4;
        use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
        let p = params();
        let bone = |id: u32, parent: Option<u32>, at: Vec3, turn: Quat| {
            SkeletonBone::at_rest(id, parent, BoneTransform::new(turn, at), Mat4::IDENTITY)
        };
        let upright = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let names = ["Root", "MidTorso", "Chest", "Arm", "Leg"];
        let skeleton = SkeletonData::new(vec![
            bone(1, None, Vec3::Y, Quat::IDENTITY),
            bone(2, Some(1), Vec3::Y * 0.2, upright),
            bone(3, Some(2), Vec3::NEG_Z * 0.4, Quat::from_rotation_y(0.2)),
            bone(4, Some(3), Vec3::X * 0.5, Quat::from_rotation_z(0.7)),
            bone(5, Some(1), Vec3::X * 0.2, Quat::from_rotation_x(0.3)),
        ])
        .unwrap()
        .with_bone_names(names.map(str::to_owned))
        .unwrap();
        let bend = (0.8, 0.3);
        // The skeleton as the drawing bends it.
        let mut pose = skeleton.rest_pose();
        for b in &p.bones {
            let i = skeleton.index_of_name(&b.name).unwrap();
            pose[i].rotation *= p.turn_of(b, bend);
        }
        let bent = skeleton.model_transforms(&pose).unwrap();
        let slot = Placement::new(Vec3::new(0.1, 0.2, -0.6), Quat::from_rotation_y(0.4));
        let rig = AttachmentRig::from_parts(
            skeleton,
            [
                ("Barrel01".to_owned(), 4, slot),
                ("Barrel02".to_owned(), 5, slot),
            ],
        );
        let event = BlastEvent {
            kind: BlastKind::Shoot,
            id: "Blast".into(),
            seconds: 0.0,
            period: 0.0,
            places: rig
                .names()
                .into_iter()
                .map(|n| (n.clone(), rig.place_at_rest(&n).unwrap()))
                .collect(),
            first_pass_only: false,
        };
        let twist = Twist::new(&p, &rig, ["Barrel01".to_owned(), "Barrel02".to_owned()]);
        let aiming = Aiming { model: 0.0, bend };
        for (name, bone) in [("barrel01", 3), ("Barrel02", 4)] {
            let place = event.place(name).unwrap();
            let got = aiming.turned(&place, &twist.joints(&event, name));
            let want = slot.transformed(&bent[bone]);
            assert!(got.position.distance(want.position) < 1e-4, "{name}");
            assert!(got.rotation.angle_between(want.rotation) < 1e-3, "{name}");
        }
        // The model behind its body turns all of it.
        let behind = Aiming {
            model: std::f32::consts::FRAC_PI_2,
            bend: (0.0, 0.0),
        };
        let got = behind.turned(&slot, &[]);
        assert!(got.position.distance(Vec3::new(-0.6, 0.2, -0.1)) < 1e-5);
    }

    #[test]
    fn the_bones_together_turn_an_upright_spine_by_the_whole_angle() {
        let p = params();
        // A bone that stands up: its -Z is the world's up, its X the world's.
        let upright = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let mut turned = upright;
        for bone in &p.bones {
            turned *= p.turn_of(bone, (0.8, 0.0));
        }
        let front = turned * (upright.inverse() * Vec3::NEG_Z);
        assert!(
            (crate::facing::heading_of(front) - 0.8).abs() < 1e-4,
            "{front}"
        );
        let up = upright * p.turn_of(&p.bones[1], (0.0, 0.5));
        assert!(
            (up * (upright.inverse() * Vec3::NEG_Z)).y > 0.1,
            "it looks up"
        );
    }
}
