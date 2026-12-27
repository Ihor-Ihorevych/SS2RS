//! Drawing the clips level scripts start (roadmap T09-106): the pose a static model or a character
//! shows while `PlayAnim`, `PlayAnimStay`, `PlayAnimLoop`, `PlayAnimNLoops` or `PlayAnimWait` is on it.
//!
//! `ss2_game::entities::GameplayWorld::macro_animations` keeps the clips a script started (name,
//! mode, start tick, offset); this module turns them into a bone palette.
//!
//! ## The rules (read from the engine's animation queue and the two entity classes' play functions)
//!
//! A model keeps a **stack of states**. A state holds the clips that play in it and a **fade time**;
//! every script command that changes what plays (a play, a stop, the end of an `NLoops` clip) pushes a
//! new state that **copies** the clips still alive and applies the change, so the old state keeps
//! evolving underneath while the new one fades in.
//!
//! * The fade time is 0.2 s for a static model's plays and stops (`PlayAnimWait`'s own argument, the
//!   default 0.2 s) and the character's own default animation lerp time for a character (module
//!   `ss2_game::entities::GameplayWorld::macro_blend_seconds`).
//! * The pose of the model is the oldest state that is fully faded in, **mixed with each newer state
//!   by `age / fade`** (rotations along the shorter arc). A state's pose is its **base** (what the
//!   model plays by itself: the placement's own player, a character's intent clip) with every clip of
//!   the state laid over it in order, each **mixed in by its weight**, bone by bone, **only for the
//!   bones the clip has keys for**.
//! * A clip's play flag decides what happens at its end: `PlayAnimLoop`/`NLoops` repeat; `PlayAnimStay`
//!   holds the last frame at weight 1; `PlayAnim`/`PlayAnimWait` hold it only to **fade out**: from
//!   the clip's last frame its weight falls from 1 to 0 over the state's fade time (at once when the
//!   fade is 0), after which the clip no longer counts and the base shows again.
//! * A clip's time is `now - start + offset` seconds into the clip (loops wrap by the clip's
//!   duration, the others stop at its last frame), times its speed for a clip that plays faster
//!   (a ride's gun clip fitted to its shot period, T09-233).
//!
//! **What this does not do:** a character's base is one clip here (the intent's) where the engine
//! layers two (the "all" and the "body" groups) under the macro group. A camera's clips are T09-107.
//!
//! **Cost:** only an entity that has a script clip (or is still fading one) is evaluated; its pose is
//! one `local_pose` per clip and one palette, the allocations the puppets' own pose already makes.
//! The static models of a level (hundreds of placements, most of them of a few models played the same
//! way) share their palettes ([`PaletteCache`], T09-770): what a palette is made of is written down
//! as a [`ScriptQueue::signature`], and placements with the same one are given one palette.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_game::entities::{GameplayWorld, MacroAnimMode, MacroAnimation};
use ss2_render_api::skinning::{BoneTransform, attachment_transform};
use ss2_sim::EntityId;
use ss2_world::scene::{
    AnimationPlayer, LevelScene, PlayMode, SkeletalAnimation, SkinnedModelData,
};

use crate::puppet_effects::SlotAt;
use crate::puppet_render::{Playing, Running, pass_of};

/// A static model's blend time: the engine's default for its plays and stops, seconds.
pub(crate) const STATIC_MODEL_FADE: f32 = 0.2;

/// What happens to a clip when it reaches its end (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipEnd {
    /// Repeats.
    Loop,
    /// Holds the last frame at full weight.
    Stay,
    /// Holds the last frame while its weight fades out.
    FadeOut,
}

impl From<MacroAnimMode> for ClipEnd {
    fn from(mode: MacroAnimMode) -> Self {
        match mode {
            MacroAnimMode::Once => Self::FadeOut,
            MacroAnimMode::Stay => Self::Stay,
            MacroAnimMode::Loop => Self::Loop,
        }
    }
}

/// How far into a clip `elapsed` seconds are, and the clip's weight there: the clip time is
/// returned as is (the pose function loops or clamps it) and the weight is 1 except for a
/// [`ClipEnd::FadeOut`] clip past its last key, where it falls linearly over `fade` seconds.
///
/// `last_key` is the time of the clip's last frame (the fade starts there, not at the clip's
/// length, which counts one more frame).
pub(crate) fn clip_weight(end: ClipEnd, elapsed: f32, last_key: f32, fade: f32) -> f32 {
    if end != ClipEnd::FadeOut || elapsed <= last_key {
        return 1.0;
    }
    if fade <= 0.0 {
        return 0.0;
    }
    (1.0 - (elapsed - last_key) / fade).clamp(0.0, 1.0)
}

/// The mix factor of a state `age` seconds old with fade time `fade`: 1 once faded in (and always
/// for a state with no fade).
pub(crate) fn state_factor(age: f32, fade: f32) -> f32 {
    if fade <= 0.0 {
        1.0
    } else {
        (age / fade).clamp(0.0, 1.0)
    }
}

/// One clip in a state.
#[derive(Clone, Debug, PartialEq)]
struct Clip {
    /// The name and start tick the script's clip was recognised by.
    key: (String, u64),
    /// Index into the model's animations.
    anim: usize,
    end: ClipEnd,
    /// The app time at which the clip's own time is `offset`.
    start: f32,
    offset: f32,
    /// How fast it plays (`MacroAnimation::speed`: a ride's gun clip fits its shot period).
    speed: f32,
    /// The time of the clip's last key.
    last_key: f32,
}

impl Clip {
    fn elapsed(&self, now: f32) -> f32 {
        (now - self.start) * self.speed + self.offset
    }
}

/// One state of the stack (module docs).
#[derive(Clone, Debug, PartialEq)]
struct State {
    start: f32,
    fade: f32,
    clips: Vec<Clip>,
}

impl State {
    fn faded_in(&self, now: f32) -> bool {
        self.fade <= 0.0 || now - self.start >= self.fade
    }

    /// Whether every clip is past its fade-out (the state then shows its base alone).
    fn all_dead(&self, now: f32) -> bool {
        self.clips.iter().all(|c| {
            c.end == ClipEnd::FadeOut
                && clip_weight(c.end, c.elapsed(now), c.last_key, self.fade) <= 0.0
        })
    }
}

/// The stack of states of one model (module docs).
#[derive(Clone, Debug, Default)]
pub(crate) struct ScriptQueue {
    states: Vec<State>,
    /// The clips the world listed last time, to see when a command changed them.
    observed: Vec<(String, u64)>,
}

impl ScriptQueue {
    /// Whether anything is left to evaluate.
    pub(crate) fn is_live(&self) -> bool {
        !self.states.is_empty()
    }

    /// Take note of the clips the world lists for the entity now. When they differ from the last
    /// call a new state starts (module docs): `world_now` is the macro clock, `now` the app clock
    /// (the two are tied together at the moment a clip is first seen), `fade` the state's fade time.
    pub(crate) fn sync(
        &mut self,
        model: &SkinnedModelData,
        listed: &[MacroAnimation],
        world_now: f32,
        now: f32,
        fade: f32,
    ) {
        let same = self.observed.len() == listed.len()
            && self
                .observed
                .iter()
                .zip(listed)
                .all(|(o, l)| o.1 == l.started_tick && o.0 == l.clip);
        if same {
            return;
        }
        let previous = self.states.last();
        let mut clips = Vec::with_capacity(listed.len());
        let mut newest_start = f32::NEG_INFINITY;
        for l in listed {
            let key = (l.clip.clone(), l.started_tick);
            if let Some(old) = previous.and_then(|s| s.clips.iter().find(|c| c.key == key)) {
                clips.push(old.clone());
                continue;
            }
            let Some(anim) = model
                .animations
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(&l.clip))
            else {
                continue;
            };
            let age = world_now - GameplayWorld::macro_tick_seconds(l.started_tick);
            let start = now - age.max(0.0);
            newest_start = newest_start.max(start);
            clips.push(Clip {
                key,
                anim,
                end: l.mode.into(),
                start,
                offset: l.offset.max(0.0),
                speed: pace(l),
                last_key: last_key_time(&model.animations[anim]),
            });
        }
        self.observed = listed
            .iter()
            .map(|l| (l.clip.clone(), l.started_tick))
            .collect();
        if self.states.is_empty() && clips.is_empty() {
            return;
        }
        if self.states.is_empty() {
            // What the model showed before the first command: the base alone.
            self.states.push(State {
                start: f32::NEG_INFINITY,
                fade: 0.0,
                clips: Vec::new(),
            });
        }
        // A change seen late starts its fade where the command actually happened.
        let start = if newest_start.is_finite() {
            newest_start
        } else {
            now
        };
        self.states.push(State { start, fade, clips });
    }

    /// Drop the states that can never show again at `now`, and the whole stack when it shows the base
    /// alone; `None` when nothing is left to show.
    fn settle(&mut self, now: f32) -> Option<()> {
        let newest = self.states.len().checked_sub(1)?;
        // States under the newest fully faded-in one can never show again.
        let oldest = (0..=newest)
            .rev()
            .find(|&i| self.states[i].faded_in(now))
            .unwrap_or(0);
        self.states.drain(..oldest);
        if self.states.len() == 1 && self.states[0].all_dead(now) {
            self.states.clear();
            return None;
        }
        Some(())
    }

    /// Write into `out` what [`Self::palette`] of `model` over the placement's own player `base` at `now` is
    /// made of, and nothing else: the animation and the time into it of the base (and whether it loops), then for every state its mix
    /// factor and the animation, time, whether it loops and weight of each clip that counts. Two palettes with the same
    /// numbers are the same palette, whichever queue they came from (T09-770). `None` when there is no
    /// palette (the same cases as `palette`), with the queue left as `palette` would leave it.
    pub(crate) fn signature(
        &mut self,
        model: &SkinnedModelData,
        base: &AnimationPlayer,
        now: f32,
        out: &mut Vec<u32>,
    ) -> Option<()> {
        self.settle(now)?;
        match model.animations.get(base.animation as usize) {
            Some(anim) => out.extend([
                base.animation,
                sample_at(anim, now - base.start, base.mode == PlayMode::Loop).to_bits(),
                // A loop goes from its last key to its first, a clip played once holds its last (T09-881): the same time
                // is not the same pose.
                u32::from(base.mode == PlayMode::Loop),
            ]),
            None => out.push(u32::MAX),
        }
        out.push(index_bits(self.states.len()));
        for (i, state) in self.states.iter().enumerate() {
            // The oldest state is the start of the mix; it has no factor.
            if i > 0 {
                out.push(state_factor(now - state.start, state.fade).to_bits());
            }
            let count_at = out.len();
            out.push(0);
            let mut counted = 0;
            for clip in &state.clips {
                let elapsed = clip.elapsed(now);
                let weight = clip_weight(clip.end, elapsed, clip.last_key, state.fade);
                let Some(anim) = model.animations.get(clip.anim) else {
                    continue;
                };
                // `lay_over` leaves the pose as it is for these.
                if weight <= 0.0 {
                    continue;
                }
                out.extend([
                    index_bits(clip.anim),
                    sample_at(anim, elapsed, clip.end == ClipEnd::Loop).to_bits(),
                    u32::from(clip.end == ClipEnd::Loop),
                    weight.to_bits(),
                ]);
                counted += 1;
            }
            out[count_at] = counted;
        }
        Some(())
    }

    /// The palette of the model now, or `None` when the clips leave the base pose as it is (the
    /// caller then poses the base itself).
    pub(crate) fn palette(
        &mut self,
        model: &SkinnedModelData,
        base: impl Base,
        now: f32,
    ) -> Option<Vec<Mat4>> {
        self.settle(now)?;
        let base = base.base_pose(model, now);
        let mut pose = state_pose(model, &base, &self.states[0], now);
        for state in &self.states[1..] {
            let next = state_pose(model, &base, state, now);
            mix_pose(
                &mut pose,
                &next,
                state_factor(now - state.start, state.fade),
            );
        }
        model.skeleton.model_transforms(&pose).ok()
    }
}

/// `index` as a number of a [`ScriptQueue::signature`].
fn index_bits(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// The time into `anim` its pose is sampled at when it is asked for `elapsed` seconds: wrapped by its duration for
/// `looping` (`SkeletalAnimation::local_pose`), clamped to its length otherwise (`local_pose_once`), 0 when
/// `elapsed` is not a number. Two `elapsed` with the same result give the same pose.
fn sample_at(anim: &SkeletalAnimation, elapsed: f32, looping: bool) -> f32 {
    if looping {
        if elapsed.is_finite() && anim.duration > 0.0 {
            elapsed.rem_euclid(anim.duration)
        } else {
            0.0
        }
    } else if elapsed.is_finite() {
        elapsed.clamp(0.0, anim.duration.max(0.0))
    } else {
        0.0
    }
}

/// The palettes the script-animated static models of a level were given in the last two frames, by their
/// [`ScriptQueue::signature`] (T09-770): placements whose palettes are made of the same numbers (one model, the same base
/// and the same clips at the same time, which is most of a level's hundreds) are given one palette, made once, and
/// one that is still the same in the next frame (a clip held at its end, a base that is held) is not made again.
/// What is given is bit for bit what [`ScriptQueue::palette`] would have made for each.
#[derive(Debug, Default)]
pub(crate) struct PaletteCache {
    current: BTreeMap<Vec<u32>, Arc<[Mat4]>>,
    previous: BTreeMap<Vec<u32>, Arc<[Mat4]>>,
    /// The signature being looked up.
    key: Vec<u32>,
    /// How many palettes were made, for the tests.
    #[cfg(test)]
    made: usize,
}

impl PaletteCache {
    /// A new frame starts: what was not asked for in the last one is dropped.
    pub(crate) fn next_frame(&mut self) {
        self.previous = std::mem::take(&mut self.current);
    }

    /// The palette `queue` shows `model` (the level's model number `model_index`) over the placement's own player
    /// `base` at `now`, as [`ScriptQueue::palette`] gives it, shared with every placement that shows the same.
    pub(crate) fn palette(
        &mut self,
        queue: &mut ScriptQueue,
        model_index: usize,
        model: &SkinnedModelData,
        base: &AnimationPlayer,
        now: f32,
    ) -> Option<Arc<[Mat4]>> {
        self.key.clear();
        self.key.push(index_bits(model_index));
        queue.signature(model, base, now, &mut self.key)?;
        if let Some(found) = self.current.get(self.key.as_slice()) {
            return Some(Arc::clone(found));
        }
        let palette = match self.previous.remove(self.key.as_slice()) {
            Some(kept) => kept,
            None => {
                #[cfg(test)]
                {
                    self.made += 1;
                }
                Arc::from(queue.palette(model, base, now)?)
            }
        };
        self.current.insert(self.key.clone(), Arc::clone(&palette));
        Some(palette)
    }
}

/// How fast a script's clip plays: its own speed when that is a real one, else 1.
pub(crate) fn pace(clip: &MacroAnimation) -> f32 {
    if clip.speed.is_finite() && clip.speed > 0.0 {
        clip.speed
    } else {
        1.0
    }
}

/// Seconds into `clip` now, at its own speed and not wrapped.
fn seconds_into(world: &GameplayWorld, clip: &MacroAnimation) -> f32 {
    let since = world.macro_clock_seconds() - GameplayWorld::macro_tick_seconds(clip.started_tick);
    (since * pace(clip) + clip.offset).max(0.0)
}

/// The clips level scripts and authored starts have running on `id` (T09-905): one played once is among them until it has
/// faded out over `fade` seconds.
pub(crate) fn running(
    world: &GameplayWorld,
    id: EntityId,
    fade: f32,
) -> impl Iterator<Item = Running<'_>> {
    world.macro_animations(id).iter().filter_map(move |clip| {
        let since = seconds_into(world, clip);
        let last = clip.seconds.unwrap_or(0.0);
        (clip_weight(clip.mode.into(), since, last, fade) > 0.0).then_some(Running {
            clip: &clip.clip,
            since,
            looped: clip.mode == MacroAnimMode::Loop,
        })
    })
}

/// What the static models of the level that `wanted` asks for by model file play now, one entry per clip (T09-905). One
/// that is broken or made to disappear plays nothing.
pub(crate) fn static_playing(
    world: &GameplayWorld,
    wanted: impl Fn(&str) -> bool,
) -> Vec<Playing<'_>> {
    let mut out = Vec::new();
    for id in world.script_animated() {
        let Some((model, _)) = world.static_model_sound(id).filter(|(m, _)| wanted(m)) else {
            continue;
        };
        let (Some(_), Some(position)) = (world.static_model_motion(id), world.entity_position(id))
        else {
            continue;
        };
        for clip in world.macro_animations(id) {
            let since = seconds_into(world, clip);
            let looped = clip.mode == MacroAnimMode::Loop;
            out.push(Playing {
                id,
                ep_path: model,
                clip: &clip.clip,
                phase: match clip.seconds.filter(|s| *s > 0.0) {
                    Some(length) if looped => since.rem_euclid(length),
                    Some(length) => since.min(length),
                    None => since,
                },
                looped,
                pass: pass_of(since, clip.seconds.unwrap_or(0.0), looped),
                position,
                evil: false,
                alive: false,
                wading: None,
            });
        }
    }
    out
}

/// The time of the last key of `anim`'s tracks (its duration when it has none).
pub(crate) fn last_key_time(anim: &SkeletalAnimation) -> f32 {
    let last = anim
        .tracks
        .iter()
        .flat_map(|t| {
            t.translations
                .last()
                .map(|k| k.time)
                .into_iter()
                .chain(t.rotations.last().map(|k| k.time))
        })
        .fold(f32::NEG_INFINITY, f32::max);
    if last.is_finite() {
        last
    } else {
        anim.duration
    }
}

/// The parent-relative pose `player` gives `model` at `time`.
pub(crate) fn base_pose(
    model: &SkinnedModelData,
    player: &AnimationPlayer,
    time: f32,
) -> Vec<BoneTransform> {
    match model.animations.get(player.animation as usize) {
        Some(a) => {
            let elapsed = time - player.start;
            match player.mode {
                PlayMode::Loop => a.local_pose(&model.skeleton, elapsed),
                PlayMode::Once => a.local_pose_once(&model.skeleton, elapsed),
            }
        }
        None => model.skeleton.rest_pose(),
    }
}

/// What a character plays of its own, in the original's three groups: the clip it stands or
/// moves with, over its arms and chest the upper-body override of its moving-animation scheme,
/// and over both the clip of an attack or a behaviour's action (T09-276). Under all of them lies
/// the clip it plays as long as it lives (T09-900). Each moves only the bones it has keys for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layers {
    pub life: Option<AnimationPlayer>,
    pub player: AnimationPlayer,
    pub body: Option<AnimationPlayer>,
    pub action: Option<Action>,
}

/// The clip of an attack or of a behaviour's action.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Action {
    pub player: AnimationPlayer,
    /// Times the clip's own speed; below 0 it plays backwards.
    pub speed: f32,
}

impl Action {
    /// Whether it is the same start of the same clip.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.player.animation == other.player.animation
            && self.player.start.to_bits() == other.player.start.to_bits()
    }

    /// The time into its clip at `time`.
    pub(crate) fn clip_time(&self, model: &SkinnedModelData, time: f32) -> f32 {
        let elapsed = (time - self.player.start) * self.speed.abs();
        match model.animations.get(self.player.animation as usize) {
            Some(a) if self.speed < 0.0 => (a.duration - elapsed).max(0.0),
            _ => elapsed,
        }
    }
}

impl From<&AnimationPlayer> for Layers {
    fn from(player: &AnimationPlayer) -> Self {
        Self {
            life: None,
            player: *player,
            body: None,
            action: None,
        }
    }
}

impl Layers {
    /// The parent-relative pose they give `model` at `time`.
    pub(crate) fn pose(&self, model: &SkinnedModelData, time: f32) -> Vec<BoneTransform> {
        let mut pose = match &self.life {
            Some(life) => {
                let mut pose = base_pose(model, life, time);
                lay_over(
                    &mut pose,
                    model,
                    self.player.animation as usize,
                    time - self.player.start,
                    self.player.mode == PlayMode::Loop,
                    1.0,
                );
                pose
            }
            None => base_pose(model, &self.player, time),
        };
        if let Some(body) = &self.body {
            lay_over(
                &mut pose,
                model,
                body.animation as usize,
                time - body.start,
                body.mode == PlayMode::Loop,
                1.0,
            );
        }
        if let Some(action) = &self.action {
            lay_over(
                &mut pose,
                model,
                action.player.animation as usize,
                action.clip_time(model, time),
                action.player.mode == PlayMode::Loop,
                1.0,
            );
        }
        pose
    }
}

/// What a script's clips are laid over: the pose the model has of its own.
pub(crate) trait Base {
    /// The parent-relative pose of `model` at `time`.
    fn base_pose(&self, model: &SkinnedModelData, time: f32) -> Vec<BoneTransform>;
}

impl Base for &AnimationPlayer {
    fn base_pose(&self, model: &SkinnedModelData, time: f32) -> Vec<BoneTransform> {
        base_pose(model, self, time)
    }
}

impl Base for Layers {
    fn base_pose(&self, model: &SkinnedModelData, time: f32) -> Vec<BoneTransform> {
        self.pose(model, time)
    }
}

/// The most replaced clips still fading at once; an older one is dropped.
const MAX_FADES: usize = 4;

/// The clips a character was playing before its present ones, still fading out (T09-128): each fades into the one
/// after it over the character's lerp time from the moment it was replaced, so a change in the middle of a fade
/// goes on from the pose that is seen instead of jumping to the full pose of the clip it interrupts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fades(Vec<(Layers, f32)>);

impl Fades {
    /// `was` is replaced at `time`.
    pub(crate) fn replace(&mut self, was: Layers, time: f32) {
        if self.0.len() == MAX_FADES {
            self.0.remove(0);
        }
        self.0.push((was, time));
    }

    /// Nothing fades any more.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Forget what has faded out by `time`, and say whether something is left.
    pub(crate) fn settle(&mut self, time: f32, fade: f32) -> bool {
        let gone = self
            .0
            .iter()
            .rposition(|(_, at)| state_factor(time - at, fade) >= 1.0);
        self.0.drain(..gone.map_or(0, |i| i + 1));
        !self.0.is_empty()
    }
}

/// A character's own pose: `now` with what it replaced fading out under it over `seconds`.
pub(crate) struct Faded<'a> {
    pub fades: &'a Fades,
    pub now: Layers,
    pub seconds: f32,
}

impl Base for Faded<'_> {
    fn base_pose(&self, model: &SkinnedModelData, time: f32) -> Vec<BoneTransform> {
        let mut shown: Option<(Vec<BoneTransform>, f32)> = None;
        let present = (self.now, f32::NAN);
        for (layers, replaced) in self.fades.0.iter().chain([&present]) {
            let next = layers.pose(model, time);
            let pose = match shown.take() {
                Some((mut pose, since)) => {
                    mix_pose(&mut pose, &next, state_factor(time - since, self.seconds));
                    pose
                }
                None => next,
            };
            shown = Some((pose, *replaced));
        }
        shown.map(|(pose, _)| pose).unwrap_or_default()
    }
}

/// A state's pose: the base with its clips laid over it.
fn state_pose(
    model: &SkinnedModelData,
    base: &[BoneTransform],
    state: &State,
    now: f32,
) -> Vec<BoneTransform> {
    let mut pose = base.to_vec();
    for clip in &state.clips {
        let elapsed = clip.elapsed(now);
        let weight = clip_weight(clip.end, elapsed, clip.last_key, state.fade);
        lay_over(
            &mut pose,
            model,
            clip.anim,
            elapsed,
            clip.end == ClipEnd::Loop,
            weight,
        );
    }
    pose
}

/// Lay animation `anim` of `model`, `time` seconds in (looped or held at its end), over `pose`
/// by `weight` (0 to 1), bone by bone, only for the bones it has keys for (module docs). Also the
/// layers of the player's body in the third person (`crate::puppet_render::PlayerBody`).
pub(crate) fn lay_over(
    pose: &mut [BoneTransform],
    model: &SkinnedModelData,
    anim: usize,
    time: f32,
    looping: bool,
    weight: f32,
) {
    let Some(anim) = model.animations.get(anim) else {
        return;
    };
    if weight <= 0.0 {
        return;
    }
    let local = if looping {
        anim.local_pose(&model.skeleton, time)
    } else {
        anim.local_pose_once(&model.skeleton, time)
    };
    for track in &anim.tracks {
        let (Some(under), Some(over)) = (
            pose.get_mut(track.bone as usize),
            local.get(track.bone as usize),
        ) else {
            continue;
        };
        if !track.translations.is_empty() {
            under.translation = under.translation.lerp(over.translation, weight);
        }
        if !track.rotations.is_empty() {
            under.rotation = under.rotation.slerp(over.rotation, weight).normalize();
        }
    }
}

/// `pose` moved towards `other` by `factor`, every bone.
pub(crate) fn mix_pose(pose: &mut [BoneTransform], other: &[BoneTransform], factor: f32) {
    if factor >= 1.0 {
        pose.copy_from_slice(other);
        return;
    }
    for (a, b) in pose.iter_mut().zip(other) {
        a.translation = a.translation.lerp(b.translation, factor);
        a.rotation = a.rotation.slerp(b.rotation, factor).normalize();
    }
}

/// The script-animated entities' queues, one per entity (module docs).
#[derive(Debug, Default)]
pub(crate) struct ScriptAnims {
    queues: BTreeMap<EntityId, ScriptQueue>,
    /// Scratch for the entities to look at this frame.
    ids: Vec<EntityId>,
    /// Show no script clip at all (a diagnostic: `--no-clips` of a level screenshot, to put a shot
    /// with the clips beside one without).
    pub(crate) disabled: bool,
}

impl ScriptAnims {
    /// The palette entity `id`'s model shows now with its script clips over `base`, `None` when
    /// they change nothing (no clip, or every one has faded out).
    pub(crate) fn palette(
        &mut self,
        world: &GameplayWorld,
        id: EntityId,
        model: &SkinnedModelData,
        base: impl Base,
        fade: f32,
        now: f32,
    ) -> Option<Vec<Mat4>> {
        self.with_queue(world, id, model, fade, now, |queue| {
            queue.palette(model, base, now)
        })
    }

    /// [`Self::palette`] for a static model over its placement's own player `base`, shared through `cache`
    /// with the placements that show the same (T09-770).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shared_palette(
        &mut self,
        cache: &mut PaletteCache,
        world: &GameplayWorld,
        id: EntityId,
        model_index: usize,
        model: &SkinnedModelData,
        base: &AnimationPlayer,
        fade: f32,
        now: f32,
    ) -> Option<Arc<[Mat4]>> {
        self.with_queue(world, id, model, fade, now, |queue| {
            cache.palette(queue, model_index, model, base, now)
        })
    }

    /// Bring entity `id`'s queue up to the clips the world lists, run `f` on it, and drop the queue when
    /// nothing is left of it.
    fn with_queue<T>(
        &mut self,
        world: &GameplayWorld,
        id: EntityId,
        model: &SkinnedModelData,
        fade: f32,
        now: f32,
        f: impl FnOnce(&mut ScriptQueue) -> Option<T>,
    ) -> Option<T> {
        let listed = world.macro_animations(id);
        if self.disabled || (listed.is_empty() && !self.queues.contains_key(&id)) {
            return None;
        }
        let queue = self.queues.entry(id).or_default();
        queue.sync(model, listed, world.macro_clock_seconds(), now, fade);
        let found = f(queue);
        if !queue.is_live() && listed.is_empty() {
            self.queues.remove(&id);
        }
        found
    }
}

/// Where one script-animated static model's draws sit in the renderer's skinned pool.
#[derive(Clone, Copy, Debug)]
struct StaticTarget {
    first: usize,
    parts: usize,
    model: usize,
    base: AnimationPlayer,
    /// Where the placement stands (model to world, as baked).
    transform: Mat4,
}

/// The level's animated placements that a static model entity stands behind, found once per level
/// (the scene's own and the ones a mover carries).
#[derive(Debug, Default)]
pub(crate) struct StaticTargets {
    by_entity: BTreeMap<EntityId, StaticTarget>,
    /// The palettes given in the last frames, shared by the placements that show the same (T09-770).
    palettes: PaletteCache,
}

impl StaticTargets {
    /// Index `scene`'s animated placements by the static model entity of their serial: the scene's own
    /// are drawn first in placement order, one draw per part (`crate::level_session::upload`), then
    /// come the ones `movers` drew.
    pub(crate) fn build(
        scene: &LevelScene,
        world: &GameplayWorld,
        movers: &crate::mover_render::MoverDraws,
    ) -> Self {
        let mut by_entity = BTreeMap::new();
        let mut first = 0;
        for inst in &scene.skinned_instances {
            let parts = scene.skinned_models[inst.model as usize].parts.len();
            if let Some(entity) = inst.entity.and_then(|s| world.static_model_by_serial(s)) {
                by_entity.insert(
                    entity,
                    StaticTarget {
                        first,
                        parts,
                        model: inst.model as usize,
                        base: inst.animation,
                        transform: inst.transform.matrix(),
                    },
                );
            }
            first += parts;
        }
        let carried_before = scene.movable.instances.len();
        for (i, inst) in scene.movable.skinned_instances.iter().enumerate() {
            let Some(entity) = inst.entity.and_then(|s| world.static_model_by_serial(s)) else {
                continue;
            };
            if let Some((first, parts)) = movers.draw_range(carried_before + i) {
                by_entity.insert(
                    entity,
                    StaticTarget {
                        first,
                        parts,
                        model: inst.model as usize,
                        base: inst.animation,
                        transform: inst.transform.matrix(),
                    },
                );
            }
        }
        Self {
            by_entity,
            palettes: PaletteCache::default(),
        }
    }

    /// Where the animated placement of static model entity `id` stands (as baked).
    pub(crate) fn placement(&self, id: EntityId) -> Option<Mat4> {
        self.by_entity.get(&id).map(|t| t.transform)
    }

    /// Pose every script-animated placement at `now` over its own player; returns how many were
    /// given a script pose, and tells `memo` of each. Run **after** `crate::level_session::pose_skinned` and
    /// `crate::mover_render::pose`, which pose every placement by its own player.
    ///
    /// # Errors
    /// When the renderer refuses a palette.
    pub(crate) fn pose(
        &mut self,
        scripts: &mut ScriptAnims,
        renderer: &mut ss2_render::Renderer,
        scene: &LevelScene,
        world: &GameplayWorld,
        now: f32,
        memo: &mut crate::level_session::PoseMemo,
    ) -> Result<usize, String> {
        let mut posed = 0;
        if scripts.disabled {
            return Ok(0);
        }
        let mut ids = std::mem::take(&mut scripts.ids);
        ids.clear();
        ids.extend(world.script_animated());
        ids.extend(
            scripts
                .queues
                .iter()
                .filter(|(_, q)| q.is_live())
                .map(|(&id, _)| id),
        );
        ids.sort_unstable();
        ids.dedup();
        self.palettes.next_frame();
        let mut result = Ok(());
        for &id in &ids {
            let Some(target) = self.by_entity.get(&id) else {
                continue;
            };
            if renderer.skinned_count() < target.first + target.parts {
                continue;
            }
            let model = &scene.skinned_models[target.model];
            let Some(palette) = scripts.shared_palette(
                &mut self.palettes,
                world,
                id,
                target.model,
                model,
                &target.base,
                STATIC_MODEL_FADE,
                now,
            ) else {
                continue;
            };
            // The palette is the script's now, not the one `pose_skinned_memo` wrote.
            memo.forget(target.first);
            // One palette for the parts (and the placements that show the same), written when (and only if) they are drawn.
            for draw in target.first..target.first + target.parts {
                if let Err(e) = renderer.set_bone_palette_shared(draw, &palette) {
                    result = Err(e.to_string());
                    break;
                }
            }
            posed += 1;
        }
        scripts.ids = ids;
        result.map(|()| posed)
    }
}

/// What `crate::app` keeps per level to draw script clips: the queues and the placement index.
#[derive(Debug, Default)]
pub(crate) struct ScriptDraw {
    pub(crate) anims: ScriptAnims,
    targets: Option<StaticTargets>,
}

impl ScriptDraw {
    /// Where the animated placement of static model entity `id` stands, once [`Self::pose_static`] has built the index.
    pub(crate) fn placement(&self, id: EntityId) -> Option<Mat4> {
        self.targets.as_ref()?.placement(id)
    }

    /// Where the slot `at` of the animated placement of static model entity `id` is as it was posed last (T09-905): with
    /// the clips on it and the motion of what carries it, and without its stretch, which its effects do not take. `None`
    /// for one that is not animated, is broken or has no such attachment. `models` are the level's skinned models.
    pub(crate) fn slot_matrix(
        &self,
        models: &[SkinnedModelData],
        world: &GameplayWorld,
        id: EntityId,
        slot: &SlotAt,
        now: f32,
    ) -> Option<Mat4> {
        let target = self.targets.as_ref()?.by_entity.get(&id)?;
        let stands = world.static_model_motion(id)? * target.transform;
        let plain = |on: Mat4| {
            let (_, rotation, position) = (on * slot.local).to_scale_rotation_translation();
            Mat4::from_rotation_translation(rotation, position)
        };
        let Some(name) = slot.attachment.as_deref() else {
            return Some(plain(stands));
        };
        let model = models.get(target.model)?;
        let at = model
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))?;
        // Asked for a few placements a frame: the queue is copied, not kept posed for them.
        let palette = self
            .anims
            .queues
            .get(&id)
            .and_then(|queue| queue.clone().palette(model, &target.base, now))
            .unwrap_or_else(|| model.palette_of(&target.base, now));
        attachment_transform(stands, &palette, at.bone, at.local_matrix()).map(plain)
    }

    /// Forget the placement index (the level was uploaded again); queues survive.
    pub(crate) fn reset(&mut self) {
        self.targets = None;
    }

    /// Pose the script-animated static models over what `pose_skinned` and the movers' pose just
    /// gave them (see [`StaticTargets::pose`]); builds the placement index the first time.
    ///
    /// # Errors
    /// When the renderer refuses a palette.
    pub(crate) fn pose_static(
        &mut self,
        renderer: &mut ss2_render::Renderer,
        scene: &LevelScene,
        world: &GameplayWorld,
        movers: &crate::mover_render::MoverDraws,
        now: f32,
        memo: &mut crate::level_session::PoseMemo,
    ) -> Result<usize, String> {
        let targets = self
            .targets
            .get_or_insert_with(|| StaticTargets::build(scene, world, movers));
        targets.pose(&mut self.anims, renderer, scene, world, now, memo)
    }
}

#[cfg(test)]
#[path = "script_anim_tests.rs"]
mod tests;
