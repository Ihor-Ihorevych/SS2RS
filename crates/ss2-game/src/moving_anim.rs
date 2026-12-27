//! Which animation a character shows for how it moves (`docs/re/puppet-moving-anim.md`).
//!
//! The model's **moving-animation scheme** lists animations by pose, moving direction, speed class
//! and a few states of the character. The movement step names the direction (the walk seen from the
//! body: forward, backward, left, right; or the turn of a standing puppet) and the speed, the
//! chooser takes the best record of the scheme and its bases, and the clip is played at the speed
//! it moves over the ground: `speed / nominal / stretch` for a record that gives a nominal speed.
//!
//! The clock is kept here, in seconds of the clip, so a rebuild of the renderer's draws does not
//! restart a walk and the frame rate does not change it.
//!
//! The **upper-body override** ([`choose_body`], the scheme's second list) is laid over the arms
//! and the chest of whatever the legs play when the "all" record allows it and does not already
//! fit the held tools and the character's state exactly ([`Locomotion::body`]). The puppets and
//! the player's body in the third person draw it; their callers name the tools held to the
//! chooser (the neanderthal has walks of its own for its club and shield).

use ss2_core::math::Vec3;
use ss2_format_mat::{
    BodyOverride, MOVING_ANY, MovingAnimation, MovingAnimationScheme, PoseTransition,
};

use crate::facing::{heading_of, wrap};
use crate::model_clips::{ModelClips, pick};

/// `MovingAnimationPose`.
pub mod pose {
    /// Standing.
    pub const STAND: i32 = 0;
    /// Crouching (`CBACrouch`: a downward desired velocity).
    pub const CROUCH: i32 = 1;
    /// Diving (all but a hundredth under water).
    pub const DIVE: i32 = 2;
    /// Swimming.
    pub const SWIM: i32 = 3;
    /// Flying.
    pub const FLY: i32 = 4;
    /// Falling (`PP_FALL`: in the air on a land puppet's own legs, or thrown).
    pub const FALL: i32 = 5;
    /// Knocked out.
    pub const KNOCKED_OUT: i32 = 7;
    /// Dead (the pose a few bosses name instead of knocked out).
    pub const DEATH: i32 = 10;
}

/// `MovingAnimationDirection`.
pub mod direction {
    /// Forward.
    pub const FORWARD: i32 = 0;
    /// Backward.
    pub const BACKWARD: i32 = 1;
    /// Left.
    pub const LEFT: i32 = 2;
    /// Right.
    pub const RIGHT: i32 = 3;
    /// Turning left on the spot.
    pub const TURN_LEFT: i32 = 4;
    /// Turning right on the spot.
    pub const TURN_RIGHT: i32 = 5;
    /// Up.
    pub const UP: i32 = 6;
    /// Down.
    pub const DOWN: i32 = 7;
    /// Not moving.
    pub const NOT_MOVING: i32 = 8;
}

/// `MovingAnimationSpeed`.
pub mod speed {
    /// Running.
    pub const FAST: i32 = 0;
    /// Walking.
    pub const SLOW: i32 = 1;
    /// Standing still.
    pub const IDLE: i32 = 2;
}

/// The part of a pose-change clip that is not waited for: the moving animation takes over this many
/// seconds before the clip ends (`PlayPoseChangedAnim`).
pub const POSE_CHANGE_TAIL: f32 = 0.2;
/// The shortest wait for a pose-change clip, seconds.
pub const POSE_CHANGE_LEAST: f32 = 0.1;
/// The walking speed limit of an environment record that gives none, metres per second.
pub const DEFAULT_SLOW_LIMIT: f32 = 2.5;
/// A speed change below this keeps the speed class and the playing rate, metres per second.
pub const SPEED_HYSTERESIS: f32 = 0.25;
/// A standing body turning faster than this shows its turn, radians per second (the original asks
/// for 0.001 rad in one of its steps).
pub const TURNING_RATE: f32 = 0.02;

/// The shield selector's own wildcard.
const ANY_SHIELD: i32 = -1;

/// What the chooser is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    /// [`pose`].
    pub pose: i32,
    /// [`direction`].
    pub direction: i32,
    /// [`speed`].
    pub speed: i32,
    /// 1 with a foe, else 0.
    pub readiness: i32,
    /// `CharacterShieldStatus`.
    pub shield: i32,
    /// `CharacterEmotion`.
    pub emotion: i32,
    /// The identifiers of the tools held.
    pub tools: Vec<String>,
}

/// 2 for the same value, 1 for the record's wildcard, 0 otherwise.
fn level(record: i32, wanted: i32, wild: i32) -> u32 {
    if record == wanted {
        2
    } else if record == wild {
        1
    } else {
        0
    }
}

/// How well a record's tools fit the ones held; `None` when it asks for one that is not.
fn tool_score(record: &[String], held: &[String]) -> Option<u32> {
    let (mut score, mut any) = (0, 0);
    for tool in record {
        if held.contains(tool) {
            score += 3;
        } else if tool == "<Any>" && any < held.len() {
            any += 1;
            score += 2;
        } else {
            return None;
        }
    }
    Some(score)
}

/// The animation of a standing or moving character: the greatest record by pose, direction, speed,
/// tools, readiness, shield and emotion; the first one of equals, the model's own scheme first.
#[must_use]
pub fn choose<'a>(
    chain: &'a [MovingAnimationScheme],
    wanted: &Selector,
) -> Option<&'a MovingAnimation> {
    let mut best: Option<([u32; 7], &MovingAnimation)> = None;
    for record in chain.iter().flat_map(|s| &s.animations) {
        let Some(tools) = tool_score(&record.tools, &wanted.tools) else {
            continue;
        };
        let key = [
            level(record.pose, wanted.pose, MOVING_ANY),
            level(record.direction, wanted.direction, MOVING_ANY),
            level(record.speed, wanted.speed, MOVING_ANY),
            tools,
            level(record.readiness, wanted.readiness, MOVING_ANY),
            level(record.shield, wanted.shield, ANY_SHIELD),
            level(record.emotion, wanted.emotion, MOVING_ANY),
        ];
        if best.is_none_or(|(k, _)| key > k) {
            best = Some((key, record));
        }
    }
    best.map(|(_, r)| r)
}

/// The most tools the chooser looks at (the selector holds four).
const MAX_TOOLS: usize = 4;

/// The upper-body override laid over `all`, the "all" record [`choose`] gave for `wanted`, or
/// `None`.
///
/// None is looked for when the record forbids it (`ama_bDisableBodyOverride`) or when it already
/// fits exactly: every held tool named (a tool score of three a tool) and readiness, shield and
/// emotion equal to the selector's, not by a wildcard. Otherwise the best record of the second
/// lists of the chain, by tool score first (a record that asks for a tool not held still competes
/// with -1), then pose, readiness, shield and emotion; the first one of equals. It is taken only
/// when it asks for no missing tool and none of its four selectors mismatches.
#[must_use]
pub fn choose_body<'a>(
    chain: &'a [MovingAnimationScheme],
    wanted: &Selector,
    all: &MovingAnimation,
) -> Option<&'a BodyOverride> {
    if all.no_body {
        return None;
    }
    let held = &wanted.tools[..wanted.tools.len().min(MAX_TOOLS)];
    let full = 3 * held.len() as u32;
    if tool_score(&all.tools, held) == Some(full)
        && all.readiness == wanted.readiness
        && all.shield == wanted.shield
        && all.emotion == wanted.emotion
    {
        return None;
    }
    let mut best: Option<((i64, [u32; 4]), &BodyOverride)> = None;
    for record in chain.iter().flat_map(|s| &s.bodies) {
        let tools = tool_score(&record.tools, held).map_or(-1, i64::from);
        let levels = [
            level(record.pose, wanted.pose, MOVING_ANY),
            level(record.readiness, wanted.readiness, MOVING_ANY),
            level(record.shield, wanted.shield, ANY_SHIELD),
            level(record.emotion, wanted.emotion, MOVING_ANY),
        ];
        if best.is_none_or(|(k, _)| (tools, levels) > k) {
            best = Some(((tools, levels), record));
        }
    }
    best.filter(|((tools, levels), _)| *tools >= 0 && !levels.contains(&0))
        .map(|(_, r)| r)
}

/// The transition from `wanted.pose` into pose `to`: only records whose every selector fits; the
/// most exact one, the later of equals.
#[must_use]
pub fn choose_transition<'a>(
    chain: &'a [MovingAnimationScheme],
    wanted: &Selector,
    to: i32,
) -> Option<&'a PoseTransition> {
    let mut best: Option<([u32; 8], &PoseTransition)> = None;
    for record in chain.iter().flat_map(|s| &s.transitions) {
        let levels = [
            level(record.to, to, MOVING_ANY),
            level(record.from, wanted.pose, MOVING_ANY),
            level(record.direction, wanted.direction, MOVING_ANY),
            level(record.speed, wanted.speed, MOVING_ANY),
            level(record.readiness, wanted.readiness, MOVING_ANY),
            level(record.shield, wanted.shield, ANY_SHIELD),
            level(record.emotion, wanted.emotion, MOVING_ANY),
        ];
        let Some(tools) = tool_score(&record.tools, &wanted.tools) else {
            continue;
        };
        if levels.contains(&0) {
            continue;
        }
        let [to, from, dir, spd, ready, shield, emotion] = levels;
        let key = [to, from, dir, spd, tools, ready, shield, emotion];
        if best.is_none_or(|(k, _)| key >= k) {
            best = Some((key, record));
        }
    }
    best.map(|(_, r)| r)
}

/// The speed class of `speed` metres per second.
#[must_use]
pub fn speed_class(speed: f32, slow_limit: f32) -> i32 {
    if speed <= 0.0 {
        speed::IDLE
    } else if speed < slow_limit {
        speed::SLOW
    } else {
        speed::FAST
    }
}

/// The direction of a walk in `quadrant` of the body ([`crate::facing::quadrant`] of the walk's
/// heading seen from the body's).
#[must_use]
pub fn walking_direction(quadrant: i8) -> i32 {
    match quadrant {
        0 => direction::FORWARD,
        1 => direction::LEFT,
        -1 => direction::RIGHT,
        _ => direction::BACKWARD,
    }
}

/// The direction of a puppet that does not walk and turns at `rate` radians per second (positive
/// to the left).
#[must_use]
pub fn standing_direction(rate: f32) -> i32 {
    if rate > TURNING_RATE {
        direction::TURN_LEFT
    } else if rate < -TURNING_RATE {
        direction::TURN_RIGHT
    } else {
        direction::NOT_MOVING
    }
}

/// Below this a push does not say which way a body falls, metres per second (or any unit).
const MIN_FALL_PUSH: f32 = 0.01;
/// A blow from this far above or below level is from above or below, radians (70 degrees).
const FALL_PITCH: f32 = 1.221_730_5;
/// A blow from within this of the body's heading is from the front, radians (30 degrees).
const FALL_FORWARD: f32 = std::f32::consts::FRAC_PI_6;
/// A blow from beyond this from the body's heading is from behind, radians (150 degrees).
const FALL_BACKWARD: f32 = 2.617_994;

/// The direction of the knock-out or death animation of a body that faces the heading `yaw`
/// ([`crate::facing::heading_of`]) under `push`: the side the blow came *from*, so
/// [`direction::FORWARD`] for one from the front (`Knockdown_Front`, on which it falls on its back,
/// away from the shooter).
#[must_use]
pub fn fall_direction(push: Vec3, yaw: f32) -> i32 {
    let length = push.length();
    if !length.is_finite() || length < MIN_FALL_PUSH {
        return direction::FORWARD;
    }
    let from = -push;
    let pitch = (from.y / length).clamp(-1.0, 1.0).asin();
    if pitch >= FALL_PITCH {
        return direction::UP;
    }
    if pitch <= -FALL_PITCH {
        return direction::DOWN;
    }
    let heading = wrap(heading_of(from) - yaw);
    if heading.abs() < FALL_FORWARD {
        direction::FORWARD
    } else if heading.abs() > FALL_BACKWARD {
        direction::BACKWARD
    } else if heading > 0.0 {
        direction::LEFT
    } else {
        direction::RIGHT
    }
}

/// The clip of a puppet that falls dead and its length: the transition of its scheme from
/// `wanted.pose` into the knocked out pose, else into the dead one. `seed` picks among the
/// alternatives of a term. `None` for a model that has none.
#[must_use]
pub fn death_clip(clips: &ModelClips, wanted: &Selector, seed: u64) -> Option<(String, f32)> {
    let chain = clips.moving_schemes();
    let record = choose_transition(chain, wanted, pose::KNOCKED_OUT)
        .or_else(|| choose_transition(chain, wanted, pose::DEATH))?;
    let resolved = clips.resolve(&record.animation);
    let alternative = pick(&resolved.alternatives, || unit_of(seed))?;
    Some((alternative.clip.clone(), alternative.seconds?))
}

/// The clip that takes a model from the pose of `wanted` into pose `to`, and its length. `None` for a model that has none.
#[must_use]
pub fn transition_clip(
    clips: &ModelClips,
    wanted: &Selector,
    to: i32,
    seed: u64,
) -> Option<(String, f32)> {
    let record = choose_transition(clips.moving_schemes(), wanted, to)?;
    let resolved = clips.resolve(&record.animation);
    let picked = pick(&resolved.alternatives, || unit_of(seed))?;
    Some((picked.clip.clone(), picked.seconds.filter(|s| *s > 0.0)?))
}

/// The clip playing for the movement, and where in it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Playing {
    /// The identifier the scheme gave.
    id: String,
    /// The model's clip.
    pub clip: String,
    /// Its length, seconds.
    seconds: f32,
    reverse: bool,
    nominal: f32,
    /// Clip seconds per second.
    pub rate: f32,
    phase: f32,
    /// The identifier of the upper-body override chosen with it.
    body: Option<String>,
}

impl Playing {
    /// How far into the clip to pose it, seconds.
    #[must_use]
    pub fn time(&self) -> f32 {
        if self.reverse {
            (self.seconds - self.phase).max(0.0)
        } else {
            self.phase
        }
    }
}

/// The upper-body override playing over the legs, looped at its own speed.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Overlay {
    clip: String,
    seconds: f32,
    phase: f32,
}

/// A pose-change clip running as [`Locomotion::playing`]: the moving animation waits for it
/// (T09-325).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct PoseChange {
    /// Seconds until the moving animation is chosen again.
    left: f32,
}

/// Whether a change from pose `from` to `to` is the stand and crouch pair or the stand and fall
/// pair (T09-131: the scheme's (stand, fall) and (fall, stand) pose-change clips, the take-off
/// and the landing), the ones a land puppet's pose follows without its medium changing.
fn is_crouch_change(from: i32, to: i32) -> bool {
    matches!(
        (from, to),
        (pose::STAND, pose::CROUCH)
            | (pose::CROUCH, pose::STAND)
            | (pose::STAND, pose::FALL)
            | (pose::FALL, pose::STAND)
    )
}

/// One step's movement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The speed over the ground the puppet wants, metres per second; 0 when it does not move.
    pub speed: f32,
    /// The walking speed limit of its environment record.
    pub slow_limit: f32,
    /// The puppet's size.
    pub stretch: f32,
    /// The step, seconds.
    pub dt: f32,
}

/// What one puppet's movement animation keeps between steps.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Locomotion {
    class: Option<i32>,
    /// The speed the class and the rate were last set at.
    speed: f32,
    playing: Option<Playing>,
    body: Option<Overlay>,
    changes: u32,
    /// The pose of the last step.
    pose: Option<i32>,
    /// The pose-change clip being waited for.
    change: Option<PoseChange>,
}

impl Locomotion {
    /// What is playing, `None` for a model without a moving scheme (or without the clip).
    #[must_use]
    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// The upper-body override clip over [`Self::playing`] and how far into it, seconds.
    #[must_use]
    pub fn body(&self) -> Option<(&str, f32)> {
        self.body.as_ref().map(|b| (b.clip.as_str(), b.phase))
    }

    /// The speed class of the last step ([`speed`]).
    #[must_use]
    pub fn class(&self) -> i32 {
        self.class.unwrap_or(speed::IDLE)
    }

    /// The speed the last step moved at, metres a second, as near as a step keeps it ([`SPEED_HYSTERESIS`]); `None` for a
    /// model without a moving scheme, whose steps choose nothing (T06-090).
    #[must_use]
    pub fn speed(&self) -> Option<f32> {
        self.class.map(|class| {
            if class == speed::IDLE || self.change.is_some() {
                0.0
            } else {
                self.speed
            }
        })
    }

    /// How many times another clip was started: tells draws of the same clip apart and picks the
    /// alternative of a term.
    #[must_use]
    pub fn changes(&self) -> u32 {
        self.changes
    }

    /// This with how far every clip has played set to zero: what stays equal between a host and a replica, whose
    /// replica plays the clips on between two snapshots (T08-050).
    #[must_use]
    pub fn without_phase(&self) -> Self {
        let mut l = self.clone();
        if let Some(p) = &mut l.playing {
            p.phase = 0.0;
        }
        if let Some(b) = &mut l.body {
            b.phase = 0.0;
        }
        l
    }

    /// Play `clip`, `seconds` long, once and hold its end, until [`Self::start_afresh`] (a knock-out, T09-066):
    /// [`Self::advance`] moves it on.
    pub fn play_once(&mut self, clip: String, seconds: f32) {
        self.changes = self.changes.wrapping_add(1);
        self.body = None;
        self.playing = Some(Playing {
            id: clip.clone(),
            clip,
            seconds,
            reverse: false,
            nominal: -1.0,
            rate: 1.0,
            phase: 0.0,
            body: None,
        });
        self.change = Some(PoseChange { left: seconds });
    }

    /// Whether [`Self::playing`] plays once and holds its end.
    #[must_use]
    pub fn plays_once(&self) -> bool {
        self.change.is_some()
    }

    /// Forget what is playing: the next step chooses anew.
    pub fn start_afresh(&mut self) {
        (self.playing, self.body, self.change, self.pose) = (None, None, None, None);
    }

    /// Plays the clips on by `dt` seconds without choosing anything: what a co-op replica does
    /// between two snapshots of the host (T08-036), which chooses.
    pub fn advance(&mut self, dt: f32) {
        if let Some(p) = &mut self.playing
            && p.seconds > 0.0
        {
            p.phase = if self.change.is_some() {
                (p.phase + dt).min(p.seconds)
            } else {
                (p.phase + dt * p.rate).rem_euclid(p.seconds)
            };
        }
        if let Some(b) = &mut self.body
            && b.seconds > 0.0
        {
            b.phase = (b.phase + dt).rem_euclid(b.seconds);
        }
    }

    /// The first part of a puppet's step: follow its pose. When it changed between stand and
    /// crouch, the scheme's pose-change clip plays once and the moving animation waits for it; this
    /// returns `true` while it does, and the step is then done (no [`Self::update`]). The player's
    /// body overlays its pose changes itself and does not call this.
    pub fn follow_pose(
        &mut self,
        clips: &ModelClips,
        wanted: &Selector,
        step: Step,
        seed: u64,
    ) -> bool {
        let before = self.pose.replace(wanted.pose);
        if let Some(from) = before
            && is_crouch_change(from, wanted.pose)
        {
            self.begin_pose_change(clips, wanted, from, seed);
        }
        let Some(change) = &mut self.change else {
            return false;
        };
        // The whole body plays the clip once; the arms' override is off meanwhile.
        if let Some(p) = &mut self.playing {
            p.phase = (p.phase + step.dt).min(p.seconds);
        }
        change.left -= step.dt;
        if change.left > 0.0 {
            return true;
        }
        // Over: the moving animation starts afresh.
        self.change = None;
        self.playing = None;
        self.body = None;
        false
    }

    /// One step: choose the animation for `wanted` (its speed class is set here) and move the
    /// clip on. `seed` picks among the alternatives of a term.
    pub fn update(&mut self, clips: &ModelClips, mut wanted: Selector, step: Step, seed: u64) {
        let moved = (step.speed - self.speed).abs();
        let mut class = speed_class(step.speed, step.slow_limit);
        if let Some(old) = self.class
            && old != class
            && moved < SPEED_HYSTERESIS
        {
            class = old;
        }
        wanted.speed = class;
        let chain = clips.moving_schemes();
        let Some(record) = choose(chain, &wanted) else {
            self.playing = None;
            self.body = None;
            return;
        };
        let body = choose_body(chain, &wanted, record).map(|b| b.animation.as_str());
        let rate = if record.nominal > 0.0 && step.speed > 0.0 && step.stretch > 0.0 {
            step.speed / record.nominal / step.stretch
        } else {
            1.0
        };
        // Another of either layer starts both again (`PlayMoveAnim`).
        let same = self.playing.as_ref().is_some_and(|p| {
            p.id == record.animation && p.reverse == record.reverse && p.body.as_deref() == body
        });
        if same {
            if let Some(p) = &mut self.playing {
                if p.nominal != record.nominal || moved >= SPEED_HYSTERESIS {
                    p.nominal = record.nominal;
                    p.rate = rate;
                    self.speed = step.speed;
                }
                p.phase = (p.phase + step.dt * p.rate).rem_euclid(p.seconds);
            }
            if let Some(b) = &mut self.body {
                b.phase = (b.phase + step.dt).rem_euclid(b.seconds);
            }
        } else {
            let roll = seed.wrapping_add(u64::from(self.changes));
            let alternative = if record.term {
                let resolved = clips.resolve(&record.animation);
                pick(&resolved.alternatives, || unit_of(roll)).cloned()
            } else {
                Some(clips.resolve_plain(&record.animation))
            };
            self.changes = self.changes.wrapping_add(1);
            self.speed = step.speed;
            self.body = body.and_then(|id| {
                let clip = clips.resolve_plain(id);
                let seconds = clip.seconds.filter(|s| *s > 0.0)?;
                Some(Overlay {
                    clip: clip.clip,
                    seconds,
                    phase: 0.0,
                })
            });
            self.playing = alternative.and_then(|a| {
                let seconds = a.seconds.filter(|s| *s > 0.0)?;
                Some(Playing {
                    id: record.animation.clone(),
                    clip: a.clip,
                    seconds,
                    reverse: record.reverse,
                    nominal: record.nominal,
                    rate,
                    phase: 0.0,
                    body: body.map(str::to_string),
                })
            });
        }
        self.class = Some(class);
    }

    /// The pose went `from` to `wanted.pose`: play the scheme's pose-change clip, if it has one,
    /// and wait for it. The original waits the clip's length less 0.2 s, at least 0.1 s, so the
    /// moving animation fades in over its end (`PlayPoseChangedAnim`).
    fn begin_pose_change(&mut self, clips: &ModelClips, wanted: &Selector, from: i32, seed: u64) {
        let chain = clips.moving_schemes();
        let asked = Selector {
            pose: from,
            speed: speed_class(0.0, DEFAULT_SLOW_LIMIT),
            ..wanted.clone()
        };
        let Some(record) = choose_transition(chain, &asked, wanted.pose) else {
            return;
        };
        let roll = seed.wrapping_add(u64::from(self.changes));
        let resolved = clips.resolve(&record.animation);
        let Some((clip, seconds)) = pick(&resolved.alternatives, || unit_of(roll))
            .and_then(|a| Some((a.clip.clone(), a.seconds.filter(|s| *s > 0.0)?)))
        else {
            return;
        };
        self.changes = self.changes.wrapping_add(1);
        self.body = None;
        self.playing = Some(Playing {
            id: record.animation.clone(),
            clip,
            seconds,
            reverse: record.reverse,
            nominal: -1.0,
            rate: 1.0,
            phase: 0.0,
            body: None,
        });
        self.change = Some(PoseChange {
            left: (seconds - POSE_CHANGE_TAIL).max(POSE_CHANGE_LEAST),
        });
    }
}

/// A number in `0..1` from `n` (the cosmetic pick of an idle variant).
fn unit_of(n: u64) -> f32 {
    let x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((x >> 40) as f32) / 16_777_216.0
}

#[cfg(test)]
#[path = "moving_anim_tests.rs"]
mod tests;
