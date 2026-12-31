//! Where the bones of a puppet's model are, worked out by the simulation (T09-450).
//!
//! A puppet whose hulls follow its bones (`pbp_bBonesMoveHulls`, T09-440) is hit where its clip
//! puts each part. That pose used to come from what the app drew last; here it is derived from
//! the puppet's own state, so a headless run, a replay and the peer of a lockstep game all meet
//! the same body, whatever any of them draws:
//!
//! - the clip of its movement and the upper-body override on top of it
//!   ([`crate::moving_anim::Locomotion`], which the simulation already advances),
//! - the clip of an attack or a behaviour's action, timed by [`ActionClock`] (the same restart
//!   rule the draw uses: a new clip name or a new play serial starts it again),
//! - the clip a level script plays on it ([`crate::entities::GameplayWorld::macro_animations`]),
//!   timed by the macro clock.
//!
//! They are laid over each other in that order, each moving only the bones it has keys for, as
//! the draw does ([`BoneRig::parts`]). The upper body of a character that looks about is turned on top of
//! them as the draw turns it (T09-871: [`crate::spine_look`], the puppet's own look), and the model with it
//! when it lags behind its body, so a shot meets the arm where it is seen. Only the bones that carry hulls are
//! looked at afterwards.
//!
//! **Stand-ins:** the cross-fade between two clips (the draw blends over the puppet's lerp time;
//! here a clip changes at once), the turret gun's tilt, the fall and the knock-out clip, and the
//! idle clip of a model without a moving-animation scheme (the bind pose stands there). A script
//! clip shows at full weight from its first moment.
//!
//! Sim-safe: no clock but the simulation's own, no hash maps.

use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_format_ans::{AnimSet, Animation, LoopMode};
use ss2_render_api::skinning::{BoneTransform, SkeletonData};

use crate::entities::{GameplayWorld, MacroAnimMode, PuppetRuntime};
use crate::model_attach::posed_local;
use crate::model_clips::MovedPart;

/// How far a bone has to move from its rest placement, in any matrix element, for its part to
/// count as moved by the clip shown.
pub(crate) const MOVED_EPSILON: f32 = 1e-3;

/// A model's skeleton and animations, kept for the bones that carry hulls
/// ([`crate::model_clips::ModelClips::bone_rig`]).
#[derive(Clone, Debug)]
pub struct BoneRig {
    skeleton: SkeletonData,
    /// Model space of every bone at rest.
    rest: Vec<Mat4>,
    /// The animation sets of the model, in the order its clips are found.
    sets: Vec<Arc<AnimSet>>,
    /// The bones that carry a hull: the bone and its part ([`crate::hull::part_id`]).
    hulled: Vec<(usize, u64)>,
}

/// One clip of a pose: which and how far into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer<'a> {
    /// The clip's name (exact, else ignoring case, else containing it).
    pub clip: &'a str,
    /// Seconds into it.
    pub seconds: f32,
    /// Whether it repeats (else it holds its last frame).
    pub looping: bool,
}

impl BoneRig {
    /// The rig of `skeleton` with the animations of `sets`, for the parts `hulled` (as
    /// [`crate::hull::part_id`] of the bone's name); `None` when no bone carries a hull.
    #[must_use]
    pub fn new(skeleton: SkeletonData, sets: Vec<Arc<AnimSet>>, hulled: &[u64]) -> Option<Self> {
        let bones: Vec<(usize, u64)> = (0..skeleton.bones().len())
            .filter_map(|i| {
                let part = crate::hull::part_id(skeleton.bone_name(i)?);
                (part != 0 && hulled.contains(&part)).then_some((i, part))
            })
            .collect();
        if bones.is_empty() {
            return None;
        }
        let rest = skeleton.model_transforms(&skeleton.rest_pose()).ok()?;
        Some(Self {
            skeleton,
            rest,
            sets,
            hulled: bones,
        })
    }

    /// How many parts carry hulls.
    #[must_use]
    pub fn hulled_count(&self) -> usize {
        self.hulled.len()
    }

    /// How many of the parts that carry hulls hang on a bone `params` bends: those the upper body takes with it
    /// (T09-871).
    #[must_use]
    pub fn parts_on_spine(&self, params: &crate::spine_look::LookParams) -> usize {
        let spine: Vec<usize> = params
            .bones
            .iter()
            .filter_map(|b| self.skeleton.index_of_name(&b.name))
            .collect();
        self.hulled
            .iter()
            .filter(|(bone, _)| {
                let mut at = Some(*bone);
                // A skeleton is a forest: the walk ends at a root.
                for _ in 0..self.skeleton.bones().len() {
                    let Some(i) = at else { return false };
                    if spine.contains(&i) {
                        return true;
                    }
                    at = self.skeleton.bones()[i]
                        .parent
                        .and_then(|p| self.skeleton.index_of(p));
                }
                false
            })
            .count()
    }

    /// The animation called `name`: exact, else ignoring ASCII case, else one whose name
    /// contains it (as a behaviour's id is matched in the draw).
    fn animation(&self, name: &str) -> Option<&Animation> {
        let all = || self.sets.iter().flat_map(|s| &s.animations);
        all()
            .find(|a| a.name == name)
            .or_else(|| all().find(|a| a.name.eq_ignore_ascii_case(name)))
            .or_else(|| {
                let name = name.to_ascii_lowercase();
                all().find(|a| a.name.to_ascii_lowercase().contains(&name))
            })
    }

    /// The length of the clip called `name`, seconds (frames, both ends, at its own rate).
    #[must_use]
    pub fn seconds_of(&self, name: &str) -> Option<f32> {
        let a = self.animation(name)?;
        Some(a.frame_count() as f32 * a.seconds_per_frame)
    }

    /// Lay `layer` over `local`: the bones its clip has keys for take its values.
    fn lay(&self, local: &mut [BoneTransform], layer: &Layer<'_>) {
        let Some(animation) = self.animation(layer.clip) else {
            return;
        };
        let mode = if layer.looping {
            LoopMode::Loop
        } else {
            LoopMode::Once
        };
        let frame = animation.frame_at(f64::from(layer.seconds), mode) as f32;
        let over = posed_local(&self.skeleton, animation, &animation.sample_frame(frame));
        let bone = |name: &str| self.skeleton.index_of_name(name);
        for track in &animation.translations {
            if let Some(i) = bone(&track.target)
                && let (Some(under), Some(over)) = (local.get_mut(i), over.get(i))
            {
                under.translation = over.translation;
            }
        }
        for track in &animation.rotations {
            if let Some(i) = bone(&track.target)
                && let (Some(under), Some(over)) = (local.get_mut(i), over.get(i))
            {
                under.rotation = over.rotation;
            }
        }
    }

    /// The parts with hulls that `layers`, laid over each other in order, have moved from where
    /// they rest, and how: what a shot meets ([`PuppetRuntime::drawn_parts`]). Parts that sit
    /// where they rest are left out. `turned` is how the character's upper body is turned on top of
    /// its clips, with the spine file that says which bones take it (T09-871).
    #[must_use]
    pub fn parts(
        &self,
        layers: &[Layer<'_>],
        turned: Option<(&crate::spine_look::LookParams, crate::spine_look::Aiming)>,
    ) -> Vec<MovedPart> {
        let turned = turned.filter(|(_, aiming)| *aiming != crate::spine_look::Aiming::default());
        if layers.is_empty() && turned.is_none() {
            return Vec::new();
        }
        let mut local = self.skeleton.rest_pose();
        for layer in layers {
            self.lay(&mut local, layer);
        }
        if let Some((params, aiming)) = turned {
            for bone in &params.bones {
                if let Some(i) = self.skeleton.index_of_name(&bone.name)
                    && let Some(local) = local.get_mut(i)
                {
                    local.rotation =
                        (local.rotation * params.turn_of(bone, aiming.bend)).normalize();
                }
            }
        }
        let Ok(posed) = self.skeleton.model_transforms(&local) else {
            return Vec::new();
        };
        // The model behind its body turns all of it about the placement.
        let behind = turned.map_or(Mat4::IDENTITY, |(_, aiming)| {
            Mat4::from_rotation_y(aiming.model)
        });
        let mut out: Vec<MovedPart> = Vec::new();
        for &(bone, part) in &self.hulled {
            let (Some(now), Some(was)) = (posed.get(bone), self.rest.get(bone)) else {
                continue;
            };
            let moved = behind * *now * was.inverse();
            if moved.is_finite()
                && !moved.abs_diff_eq(Mat4::IDENTITY, MOVED_EPSILON)
                && !out.iter().any(|m| m.part == part)
            {
                out.push(MovedPart { part, moved });
            }
        }
        out
    }
}

/// How long the clip of an attack or a behaviour's action has been playing.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ActionClock {
    /// Which start of which clip it is timing ([`crate::action_run::ClipPlay::serial`]).
    key: Option<(String, u64)>,
    /// Seconds since that start.
    seconds: f32,
}

impl ActionClock {
    /// Start `serial` of `clip` has played for `seconds` (a guest is told, T08-151).
    pub(crate) fn put(&mut self, clip: &str, serial: u64, seconds: f32) {
        if !self.times(clip, serial) {
            self.key = Some((clip.to_string(), serial));
        }
        self.seconds = seconds;
    }

    /// For how long start `serial` of `clip` has played; 0 when it is another one that is timed.
    pub(crate) fn seconds_of(&self, clip: &str, serial: u64) -> f32 {
        if self.times(clip, serial) {
            self.seconds
        } else {
            0.0
        }
    }

    fn times(&self, clip: &str, serial: u64) -> bool {
        (self.key.as_ref()).is_some_and(|(c, s)| c == clip && *s == serial)
    }

    /// Move the clock on by `dt`; a clip other than the last, or the same one started again,
    /// starts it from 0, and none stops it.
    pub(crate) fn advance(&mut self, now: Option<(&str, u64)>, dt: f32) {
        match now {
            None => *self = Self::default(),
            Some((clip, serial)) => {
                if self.times(clip, serial) {
                    self.seconds += dt.max(0.0);
                } else {
                    self.key = Some((clip.to_string(), serial));
                    self.seconds = 0.0;
                }
            }
        }
    }
}

/// The pace of a script's clip: its own speed when that is a real one, else 1.
fn pace(speed: f32) -> f32 {
    if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        1.0
    }
}

impl PuppetRuntime {
    /// Move [`Self::drawn_parts`] to where the clips this puppet shows now put its parts
    /// (module docs). Only a puppet whose hulls follow its bones has them.
    pub(crate) fn follow_bones(
        &mut self,
        rig: &BoneRig,
        spine: Option<&crate::spine_look::LookParams>,
        scripts: &[crate::entities::MacroAnimation],
        macro_now: f32,
    ) {
        let deed = self.deed().map(|(clip, play)| (clip.to_string(), play));
        let mut layers: Vec<Layer<'_>> = Vec::with_capacity(4);
        if let Some(playing) = self.locomotion.playing() {
            layers.push(Layer {
                clip: &playing.clip,
                seconds: playing.time(),
                looping: !self.locomotion.plays_once(),
            });
            if !self.tools.has_armour()
                && let Some((clip, phase)) = self.locomotion.body()
            {
                layers.push(Layer {
                    clip,
                    seconds: phase,
                    looping: true,
                });
            }
        }
        if let Some((clip, play)) = &deed {
            let length = rig.seconds_of(clip).unwrap_or(0.0);
            let elapsed = self.action_clock.seconds * play.speed.abs();
            layers.push(Layer {
                clip,
                seconds: if play.speed < 0.0 {
                    (length - elapsed).max(0.0)
                } else {
                    elapsed
                },
                looping: play.looping,
            });
        }
        if let Some(listed) = scripts.last()
            && let Some(length) = rig.seconds_of(&listed.clip)
        {
            let since = (macro_now - GameplayWorld::macro_tick_seconds(listed.started_tick))
                * pace(listed.speed)
                + listed.offset.max(0.0);
            let looped = listed.mode == MacroAnimMode::Loop;
            if looped || since <= length {
                layers.push(Layer {
                    clip: &listed.clip,
                    seconds: since,
                    looping: looped,
                });
            }
        }
        // T09-871: where the upper body is turned now, as the picture and the barrels have it.
        let turned = spine.map(|params| (params, self.aiming()));
        let parts = rig.parts(&layers, turned);
        if parts != self.drawn_parts {
            self.drawn_parts = parts;
        }
    }
}

#[cfg(test)]
#[path = "bone_pose_tests.rs"]
pub(crate) mod tests;
