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
//! This is what is drawn; nothing in the simulation reads it. **Stand-ins:** a character looks at its look target
//! whenever it has one (the few movers that look where they walk do not say so here) and straight ahead without
//! one; a rider does not twist on its seat; the volumes a shot meets do not twist.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamTree, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

use crate::facing::wrap;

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

/// How a character looks about: its limits and its spine.
#[derive(Clone, Debug, PartialEq)]
pub struct LookParams {
    /// `lpbp_fMaxLookAroundAngleH`, radians.
    pub max_heading: f32,
    /// `lpbp_fMaxLookAroundAngleP`, radians.
    pub max_pitch: f32,
    /// How fast the look turns, radians per second.
    pub speed: f32,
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
        let body = params
            .root
            .members
            .iter()
            .filter_map(|m| m.value.as_object())
            .find(|o| o.class == "SLeggedPuppetBodyParams")?;
        let member = |name: &str| body.get("SLeggedPuppetBodyParams", name);
        let number = |name: &str| member(name).and_then(ParamValue::as_f64).map(|v| v as f32);
        let spine = member("lpbp_psdPuppetSpineData")?.as_file()?;
        let bytes = vfs.read(&VfsPath::new(spine).ok()?).ok()?;
        let tree = ParamTree::from_bytes(&bytes, "puppet spine data").ok()?;
        let (axes, bones) = spine_of(&tree.root)?;
        Some(Self {
            max_heading: number("lpbp_fMaxLookAroundAngleH")?.to_radians(),
            max_pitch: number("lpbp_fMaxLookAroundAngleP")?.to_radians(),
            speed: number("lpbp_fLookRotationOverride")
                .filter(|v| *v >= 0.0)
                .map_or(LOOK_TURN_SPEED, f32::to_radians),
            axes,
            bones,
        })
    }

    /// What bone `bone` is turned by, in its own frame, on top of its animation, for the look angle `bend`
    /// (heading, pitch).
    #[must_use]
    pub fn turn_of(&self, bone: &SpineBone, bend: (f32, f32)) -> Quat {
        let angle = Vec3::new(bend.0, bend.1, 0.0) * bone.ratio;
        let [heading, pitch, banking] = self.axes.map(|row| row.dot(angle));
        Quat::from_rotation_y(heading)
            * Quat::from_rotation_x(pitch)
            * Quat::from_rotation_z(banking)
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
#[derive(Clone, Copy, Debug, PartialEq)]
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
    pub fn step(&mut self, params: &LookParams, body: f32, wanted: Option<(f32, f32)>, time: f32) {
        let dt = (time - self.at).clamp(0.0, MAX_STEP);
        self.at = time;
        let towards = |from: f32, to: f32, speed: f32| {
            let most = speed * dt;
            wrap(from + wrap(to - from).clamp(-most, most))
        };
        self.model = towards(self.model, body, MODEL_TURN_SPEED);
        let (heading, pitch) = wanted.unwrap_or((body, 0.0));
        self.heading = towards(self.heading, heading, params.speed);
        self.pitch = towards(self.pitch, pitch, params.speed);
    }

    /// How far the model is turned from the body, whose heading is `body`.
    #[must_use]
    pub fn model_offset(&self, body: f32) -> f32 {
        wrap(self.model - body)
    }

    /// The angle the spine takes (heading, pitch), inside the character's limits.
    #[must_use]
    pub fn bend(&self, params: &LookParams) -> (f32, f32) {
        let (h, p) = (params.max_heading.max(0.0), params.max_pitch.max(0.0));
        (
            wrap(self.heading - self.model).clamp(-h, h),
            self.pitch.clamp(-p, p),
        )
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
            max_heading: 1.0,
            max_pitch: 0.5,
            speed: LOOK_TURN_SPEED,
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
        look.step(&p, 0.0, Some((0.5, -0.1)), 0.1);
        let (h, v) = look.bend(&p);
        assert!((h - LOOK_TURN_SPEED * 0.1).abs() < 1e-5 && (v + 0.1).abs() < 1e-5);
        for i in 2..40 {
            look.step(&p, 0.0, Some((2.0, -1.5)), i as f32 * 0.1);
        }
        assert_eq!(look.bend(&p), (1.0, -0.5));
        // Without a target it looks ahead again.
        for i in 40..80 {
            look.step(&p, 0.0, None, i as f32 * 0.1);
        }
        let (h, v) = look.bend(&p);
        assert!(h.abs() < 1e-5 && v.abs() < 1e-5);
    }

    #[test]
    fn the_model_follows_a_fast_body_at_a_turn_a_second() {
        let p = params();
        let mut look = Look::ahead(0.0, 0.0);
        look.step(&p, 3.0, None, 0.1);
        assert!((look.model_offset(3.0) + 3.0 - MODEL_TURN_SPEED * 0.1).abs() < 1e-5);
        look.step(&p, 3.0, None, 0.3);
        look.step(&p, 3.0, None, 0.5);
        assert!(look.model_offset(3.0).abs() < 1e-5);
        // The short way round.
        let mut look = Look::ahead(3.0, 0.0);
        look.step(&p, -3.0, None, 0.2);
        assert!(look.model_offset(-3.0).abs() < 1e-5);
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
