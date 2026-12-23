//! The body a dead puppet turns into part of the way through its fall (T09-066).
//!
//! The clip a puppet falls with carries a `Ragdoll` event (0.6 to 1.2 s in for the walkers of the campaign). There
//! the original swaps the hulls the puppet walked in for the mechanism its model calls `RagdollSimple`, which for the
//! most enemies is one stiff body on one bone, and lets the physics have it with the speed it had: the
//! bone goes where the body goes, and the clip moves the rest of the skeleton about it. (The jointed `Ragdoll`
//! mechanism is behind a developer's switch that is off.)
//!
//! `LimpBody::read` takes that out of a model: the friction and bounce of the body, and for each such clip when the
//! event comes, the shape of the body then, and how the clip moves the bone from there on, so that the draw can be
//! placed for the bone to sit in the body.
//!
//! **Stand-in:** a mechanism of several parts on joints (the Albino's) is one stiff body too, with every part where
//! the clip has put it at the event.
//!
//! Sim-safe: no clock, no hash maps.

use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ans::{AnimSet, Animation};
use ss2_meta::Value;
use ss2_render_api::skinning::SkeletonData;

use crate::debris::boxes::corners;
use crate::hull::with_template;
use crate::model_attach::posed_local;
use crate::prop_hulls::{HullKind, PlacedHull, PropMechanism, bounds_of};

/// The mechanism a body turns into.
const MECHANISM: &str = "RagdollSimple";
/// What the class of the event is called, without its prefix.
const EVENT: &str = "RagdollAnimEvent";
/// The most of a clip kept after its event, frames.
const MOST_FRAMES: u32 = 600;

/// The body a model turns into, and the clips in which it does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LimpBody {
    /// How many times the usual friction it has.
    pub friction: f32,
    /// How many times the usual bounce it has.
    pub bounce: f32,
    falls: Vec<LimpFall>,
}

/// A clip in which the body goes limp.
#[derive(Clone, Debug, PartialEq)]
pub struct LimpFall {
    clip: String,
    /// Seconds into the clip at which it does.
    pub after: f32,
    /// Half the box round the body, metres, at stretch 1.
    pub half: Vec3,
    /// The middle of that box in the model's own space, with the body's bone at rest.
    pub centre: Vec3,
    /// What it touches the level with: balls, each its place from that middle and its radius.
    pub balls: Vec<(Vec3, f32)>,
    seconds_per_frame: f32,
    /// How far the clip has moved the body from where it rests, at the event and each frame after it.
    moved: Vec<(Vec3, Quat)>,
}

impl LimpFall {
    /// How the clip has moved the body from where it rests, `seconds` into it: the shift and the turn, in the
    /// model's own space. What is at `p` at rest is at `turn * p + shift`.
    #[must_use]
    pub fn moved_at(&self, seconds: f32) -> (Vec3, Quat) {
        let at = ((seconds - self.after) / self.seconds_per_frame).max(0.0);
        let last = self.moved.len() - 1;
        let i = (at as usize).min(last);
        let (a, b) = (self.moved[i], self.moved[(i + 1).min(last)]);
        let part = (at - i as f32).clamp(0.0, 1.0);
        (a.0.lerp(b.0, part), a.1.slerp(b.1, part).normalize())
    }

    /// When the clip has stopped moving the body, seconds into it.
    #[must_use]
    pub fn ends(&self) -> f32 {
        self.after + (self.moved.len() - 1) as f32 * self.seconds_per_frame
    }

    fn of(
        animation: &Animation,
        skeleton: &SkeletonData,
        bone: usize,
        rest: &[Mat4],
        hulls: &[(usize, PlacedHull)],
    ) -> Option<Self> {
        let event = animation.events.iter().find(|e| e.class.contains(EVENT))?;
        let frame_seconds = animation.seconds_per_frame;
        if !(frame_seconds.is_finite() && frame_seconds > 0.0 && event.frame.is_finite()) {
            return None;
        }
        let (first, last) = (animation.first_frame as f32, animation.last_frame as f32);
        let start = event.frame.clamp(first, last);
        let frames = ((last - start).ceil() as u32).min(MOST_FRAMES);
        let posed = |frame: f32| {
            let local = posed_local(skeleton, animation, &animation.sample_frame(frame));
            skeleton.model_transforms(&local).ok()
        };
        let moved = |now: &[Mat4], bone: usize| {
            let moved = *now.get(bone)? * rest.get(bone)?.inverse();
            let (_, turn, shift) = moved.to_scale_rotation_translation();
            (turn.is_finite() && shift.is_finite()).then_some((shift, turn))
        };
        let way = (0..=frames)
            .map(|i| moved(&posed((start + i as f32).min(last))?, bone))
            .collect::<Option<Vec<_>>>()?;
        // The shape at the event, seen from the body's bone at rest.
        let (at_event, (shift, turn)) = (posed(start)?, *way.first()?);
        let shape = hulls
            .iter()
            .map(|(part, hull)| {
                let (own_shift, own_turn) = moved(&at_event, *part)?;
                let placed = hull.moved(own_turn, Vec3::ZERO, own_shift - shift);
                Some(placed.moved(turn.inverse(), Vec3::ZERO, Vec3::ZERO))
            })
            .collect::<Option<Vec<_>>>()?;
        let bounds = bounds_of(&shape)?;
        let half = (bounds.max - bounds.min) * 0.5;
        if !(half.is_finite() && half.min_element() > 0.0) {
            return None;
        }
        let centre = (bounds.min + bounds.max) * 0.5;
        Some(Self {
            clip: animation.name.clone(),
            after: (start - first) * frame_seconds,
            half,
            centre,
            balls: shape.iter().flat_map(|h| balls_of(h, centre)).collect(),
            seconds_per_frame: frame_seconds,
            moved: way,
        })
    }

    /// One for tests: a box of the half size `half` round `centre` goes limp `after` seconds into
    /// `clip`, which then holds `moved`.
    #[cfg(test)]
    pub(crate) fn held(
        clip: &str,
        after: f32,
        (half, centre): (Vec3, Vec3),
        moved: (Vec3, Quat),
    ) -> Self {
        Self {
            clip: clip.to_string(),
            after,
            half,
            centre,
            balls: corners(half).to_vec(),
            seconds_per_frame: 1.0 / 30.0,
            moved: vec![moved],
        }
    }
}

impl LimpBody {
    /// The clip called `clip`, if the body goes limp in it.
    #[must_use]
    pub fn fall(&self, clip: &str) -> Option<&LimpFall> {
        self.falls
            .iter()
            .find(|f| f.clip.eq_ignore_ascii_case(clip))
    }

    /// The body of the model file `bytes`, whose skeleton is `skeleton` and whose clips are in `sets` (the first of a
    /// name wins); `read` fetches the file its mechanisms may be in. `None` for a model that has no such mechanism,
    /// or no clip in which it is used.
    pub(crate) fn read(
        bytes: &[u8],
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        skeleton: &SkeletonData,
        sets: &[Arc<AnimSet>],
    ) -> Option<Self> {
        let clips = || sets.iter().flat_map(|s| &s.animations);
        clips().find(|a| a.events.iter().any(|e| e.class.contains(EVENT)))?;
        let (part, bounce, friction) = root_part(bytes, read)?;
        let bone = skeleton.index_of_name(&part)?;
        // Every hull with the bone of its part; a part without a bone of its own goes with the root's.
        let hulls: Vec<(usize, PlacedHull)> = PropMechanism::read(bytes, MECHANISM, read)
            .ok()?
            .hulls
            .iter()
            .map(|h| {
                (
                    skeleton.index_of_name(&h.part).unwrap_or(bone),
                    h.place(Vec3::ZERO, Quat::IDENTITY, 1.0),
                )
            })
            .collect();
        let rest = skeleton.model_transforms(&skeleton.rest_pose()).ok()?;
        let mut falls: Vec<LimpFall> = Vec::new();
        for animation in clips() {
            if let Some(fall) = LimpFall::of(animation, skeleton, bone, &rest, &hulls)
                && !falls.iter().any(|f| f.clip == fall.clip)
            {
                falls.push(fall);
            }
        }
        (!falls.is_empty()).then_some(Self {
            friction,
            bounce,
            falls,
        })
    }

    /// One for tests.
    #[cfg(test)]
    pub(crate) fn of_falls(falls: Vec<LimpFall>) -> Self {
        Self {
            friction: 1.0,
            bounce: 0.0,
            falls,
        }
    }
}

/// The balls a hull touches the level with, seen from `centre`: a ball itself, the two ends of a capsule, the
/// corners of a box and of the box round a cylinder.
fn balls_of(hull: &PlacedHull, centre: Vec3) -> Vec<(Vec3, f32)> {
    let at = |local: Vec3| hull.position + hull.rotation * local - centre;
    match hull.kind {
        HullKind::Sphere { radius } => vec![(at(Vec3::ZERO), radius)],
        HullKind::Capsule {
            half_length,
            radius,
        } => {
            let end = Vec3::Y * (half_length - radius).max(0.0);
            vec![(at(end), radius), (at(-end), radius)]
        }
        HullKind::Box { half } => corners(half).map(|(c, r)| (at(c), r)).to_vec(),
        HullKind::Cylinder {
            half_length,
            radius,
        } => corners(Vec3::new(radius, half_length, radius))
            .map(|(c, r)| (at(c), r))
            .to_vec(),
    }
}

/// The name of the root part of the limp mechanism (its bone's), and how many times the usual bounce and friction
/// its body has.
fn root_part(bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(String, f32, f32)> {
    let of = |bytes: &[u8]| {
        with_template(bytes, MECHANISM, |decoded, template, named| {
            let root = template.values.get(2)?.as_struct()?;
            let Some(Value::Ident(id)) = root.values.first() else {
                return None;
            };
            let body = decoded.object(root.values.get(2)?.as_ref_id()?)?;
            let Value::Struct(body) = &body.value else {
                return None;
            };
            let times = |i: usize| match body.values.get(i) {
                Some(Value::F32(v)) if v.is_finite() => v.max(0.0),
                _ => 1.0,
            };
            Some((named(*id)?, times(1), times(2)))
        })
    };
    of(bytes).or_else(|| of(&crate::hull::external_templates(bytes, read)?))
}

#[cfg(test)]
#[path = "limp_body_tests.rs"]
mod tests;
