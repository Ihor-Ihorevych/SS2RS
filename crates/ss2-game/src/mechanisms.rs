//! Mechanisms: doors and animated movers (roadmap T07-012). `CDoorEntity`/`CAnimatedMoverEntity`
//! placements become [`DoorRuntime`]/[`MoverRuntime`] state machines the gameplay world ticks,
//! drives by script command and reacts to with a touch/trigger — `docs/re/door-mover-rules.md`
//! (sections 3-5 for doors, section 8 for movers) and `docs/re/mechanism-classes-movers.md`.
//!
//! ## Scope and what is simplified here
//!
//! **Doors** are modelled closely: the four [`DoorState`]s, the lock flag's real effect on `Open`/
//! `Lock` (both lock, `door-mover-rules.md` section 4's own correction), the auto-close delay that
//! re-arms on every touch while open, and a move that **reverses from wherever it currently is**
//! (so a half-open door closes in the time it would take to finish opening, not the full move) —
//! all per section 5's `SetState`/`DoOpening`/`DoClosing`. One reading is folded, labelled: the
//! spec's own `FinishedMoving` (ends the move) then `FinishedMoving2` one *simulation step* later
//! (actually flips the state) are one call here, [`DoorRuntime::tick`], the instant the move's
//! timer reaches zero — a one-tick-early state flip, not worth a second queued event in an engine
//! with no fixed step of its own (`main-loop.md` section 2's own "no tick rate").
//!
//! **The door's own animation length** (`en_fAnimLen`, read off the model's open animation in the
//! original) is not resolved here: this crate has no model loader. [`DoorRuntime::anim_len`]
//! starts at [`DEFAULT_DOOR_ANIM_LEN`] (a placeholder, labelled) and a caller that *can* read the
//! real model (`ss2-app`, which already loads one per door the same way a puppet's own model is
//! loaded standalone, T09-040's `puppet_render` module) is meant to overwrite it once resolved
//! (`GameplayWorld::set_door_anim_len`) — split off as a follow-up (report).
//!
//! **The detection hull's exact box** (`door-mover-rules.md` section 7: extra area, safety
//! offset, front/back) is `docs/re/wld-physics.md`'s own open question (T01-306); like
//! [`crate::triggers::DEFAULT_TRIGGER_RADIUS`], a door's own proximity test
//! (`GameplayWorld::spawn_records`) uses a plain sphere, labelled the same way. A door with a
//! detector on neither side has no hull at all (45 of 176, T09-158): only a script opens it.
//!
//! **Animated movers** keep the [`MoverState`]/script-command rules (`PlayAnim`, `PlayAnimLoop`/
//! `Start`, `Stop`, `OnTrigger` — section 8) and the "stays in state 1 at the end of a one-shot
//! clip until `Stop`" rule. [`MoverRuntime::progress`]/[`MoverRuntime::elapsed`] are the
//! fraction/seconds of the current clip the pose shows (the state machine does not know about
//! envelopes);
//! turning that into a real world placement is [`sample_mover_placement`] (**T07-057**): it reads
//! a mover's own two envelopes (translation, rotation of the bone named `"AnimatedMover"`,
//! `mechanism-classes-movers.md` section 3's own `EnvelopeProvider`) off an
//! [`ss2_format_ans::AnimSet`] [`ss2_sim::wld_records::mover_anim_sets`] resolves from the
//! mover's own `ep_peacAnimConfig` (`CEntityAnimConfiguration` -> `CAnimHost` ->
//! `CAnimSetInstance` -> `CAnimSet`, the same object shape `.ans`/`.mdl` data already uses), and
//! composes the sampled pose with the mover's own default placement (`en_qvDefault`) per
//! `en_bRelativePath`'s own rule (section 8's `EvalFrame`). `crate::entities::GameplayWorld`
//! resolves this once per level (`GameplayWorld::spawn_level`) and re-poses the mover's own entity
//! every tick (`GameplayWorld::think_mechanisms`) — which also moves, automatically, every
//! placement the data already parents to the mover (`EntityModel`'s generic parent tree,
//! unrelated to this task: `mechanism-classes-movers.md` section 3's own "parent for other
//! entities"), the model-less mover's own visible stand-in.
//!
//! **Which clip plays** (T07-060): a mover carries 1 to 10 clips. `PlayAnim(id)`,
//! `PlayAnimLoop(id)`/`Start(id)` and `PlayAnimWait(id)` make the clip named *id* current
//! (`en_idCurrentAnimation`, [`MoverRuntime::clip`]); an omitted id means the mover's
//! `ep_idAnimation`, which is `AnimatedMover` in all 277 retail movers and names none of their
//! clips. A name the mover's set does not have plays nothing: the original queues the id, finds no
//! animation for it when it evaluates the pose, and the pose stays at `en_qvDefault`; its
//! `PlayAnimWait` length is then 0. `OnTrigger` restarts whatever clip is current, which after
//! boot is none. The clip's own frames give the lengths ([`mover_clip_seconds`]): a one-shot clip
//! runs `(last - first) / fps` and holds its last frame; a looping clip's pass is one frame longer,
//! `(last - first + 1) / fps`, the frame position wrapping modulo that count the way the
//! original's queue does (between the last frame and the wrap the pose holds the last key: how the
//! original interpolates there is not read, `ans.md`).
//!
//! **Events of the clips** (T09-164): mover clips carry `CSamMacroEvent`s (124 over the install, all
//! with flags 0) that scripts wait for on the mover (`Fuze_End`,
//! `Lift_Lowered`, `Rised`, `SpikesRise`, `Portal_Zombie_01`, `EndRide`, ...). A clip has its own
//! clock, which keeps running while the mover is stopped (`Stop` only stops evaluating it, as
//! the original's animation queue does), and every tick in state 1 evaluates the span of that
//! clock since the last evaluation ([`MoverRuntime::event_window`]); [`mover_clip_events`] gives
//! the events whose frame lies in it, by the rules of the original's event evaluation, and
//! `GameplayWorld::think_mechanisms` raises each one's name ([`macro_event_name`]) on the mover.
//! So a stopped mover raises nothing, and one that `OnTrigger` resumes jumps to where its clip's
//! clock is and raises the events it passed meanwhile. Movers never play a clip backwards and have
//! no seek command.
//!
//! `PlayAnimWait` suspends its script (`crate::entities`' level flow commands, module docs) for
//! [`MoverRuntime::play_anim_wait_len`] seconds.

use ss2_format_ans::Animation;
use ss2_sim::Transform;

/// `EDoorState` (`door-mover-rules.md` section 1, the binary's own enumeration table): the four
/// states a door is ever in. The discriminants match the binary's own numbers (`1..=4`), not used
/// by this crate but kept as a visible cross-check against the spec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DoorState {
    /// `DS_CLOSED` (1): at rest, shut.
    #[default]
    Closed = 1,
    /// `DS_CLOSING` (2): playing the move towards shut.
    Closing = 2,
    /// `DS_OPENING` (3): playing the move towards open.
    Opening = 3,
    /// `DS_OPEN` (4): at rest, open; the auto-close timer runs here while unlocked.
    Open = 4,
}

impl DoorState {
    /// Whether this state is a move in progress (`door-mover-rules.md` section 5's own
    /// *moving(s)*: `s` is 2 or 3).
    #[must_use]
    pub const fn moving(self) -> bool {
        matches!(self, Self::Closing | Self::Opening)
    }
}

/// A placeholder open-animation length in seconds, used until a real one is resolved (module
/// docs): the data's own median open length (`door-mover-rules.md` section 3: "1.0 s in 87" of
/// 176 doors is the single most common value).
pub const DEFAULT_DOOR_ANIM_LEN: f32 = 1.0;

/// One spawned `CDoorEntity` (module docs; `docs/re/door-mover-rules.md` sections 2-6).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DoorRuntime {
    /// `en_dsState`.
    pub state: DoorState,
    /// `en_bLocked` (section 4: stops touches and the auto-close; **not** the record's own
    /// `ep_bLocked`, which only seeds this at boot — `en_bInitiallyLocked`).
    pub locked: bool,
    /// `en_fClosingDelayTime` (`ep_fClosingDelayTime`): seconds an unlocked open door waits before
    /// it auto-closes.
    pub closing_delay: f32,
    /// `en_fAnimLen`: the current move's own length in seconds (module docs: not resolved from a
    /// model here).
    pub anim_len: f32,
    /// `ep_bPlayersOnly`: only a player's touch opens the door (module docs on the proximity
    /// test's own sphere, like [`crate::triggers::TriggerArea::players_only`]).
    pub players_only: bool,
    /// How far into the current state's own move this door is, in `[0, 1]` (0 = fully closed, 1 =
    /// fully open) — continuous across a reversal (module docs): [`Self::do_opening`]/
    /// [`Self::do_closing`] never reset it, only [`Self::tick`] advances it.
    openness: f32,
    /// Seconds left before `AutoClose` fires, while [`DoorState::Open`] and unlocked; `None`
    /// otherwise (section 5 step 5, section 4's `AutoClose`).
    auto_close: Option<f32>,
}

impl DoorRuntime {
    /// A fresh door at rest, closed (`OnBoot`, section 5): `locked` is the record's own
    /// `ep_bLocked`/`en_bInitiallyLocked`, `closing_delay` its `ep_fClosingDelayTime` (clamped to
    /// at least 0), `players_only` its `ep_bPlayersOnly`.
    #[must_use]
    pub fn new(locked: bool, closing_delay: f32, players_only: bool) -> Self {
        Self {
            state: DoorState::Closed,
            locked,
            closing_delay: closing_delay.max(0.0),
            anim_len: DEFAULT_DOOR_ANIM_LEN,
            players_only,
            openness: 0.0,
            auto_close: None,
        }
    }

    /// How open this door is right now, `0` (shut) to `1` (fully open) — what a caller with a
    /// real model poses the open animation's playback time at (module docs).
    #[must_use]
    pub const fn openness(&self) -> f32 {
        self.openness
    }

    /// How open this door will be `seconds` from now if the move it is in goes on as it goes (T09-882): the picture of a
    /// co-op host, whose world is stepped in ticks, draws the door as far on as the frame is past the last tick. A door at rest
    /// stays as it is; none is drawn past shut or open.
    #[must_use]
    pub fn openness_after(&self, seconds: f32) -> f32 {
        let by = seconds.max(0.0) / self.anim_len.max(1e-3);
        match self.state {
            DoorState::Opening => (self.openness + by).min(1.0),
            DoorState::Closing => (self.openness - by).max(0.0),
            DoorState::Closed | DoorState::Open => self.openness,
        }
    }

    /// Whether a door whose hulls no animation moves blocks its doorway: in every state but fully
    /// open. A door with moving hulls collides where they are instead (T09-177).
    #[must_use]
    pub const fn blocking(&self) -> bool {
        !matches!(self.state, DoorState::Open)
    }

    /// `DoOpening` (section 3): acts only in [`DoorState::Closed`]/[`DoorState::Closing`] — a
    /// touch or script command while [`DoorState::Opening`] does nothing (section 4's own "a touch
    /// during state 3 does nothing"), and while already [`DoorState::Open`] this just lets the
    /// auto-close timer keep running (callers that mean "re-arm it" call [`Self::touch`] instead).
    pub fn do_opening(&mut self) {
        if matches!(self.state, DoorState::Closed | DoorState::Closing) {
            self.state = DoorState::Opening;
            self.auto_close = None;
        }
    }

    /// `DoClosing` (section 3): acts only in [`DoorState::Opening`]/[`DoorState::Open`].
    pub fn do_closing(&mut self) {
        if matches!(self.state, DoorState::Opening | DoorState::Open) {
            self.state = DoorState::Closing;
            self.auto_close = None;
        }
    }

    /// `Open`/`AssureOpened` (section 4): lock, then open — "holds the door open" until `Unlock`.
    pub fn script_open(&mut self) {
        self.locked = true;
        self.do_opening();
    }

    /// `Lock`/`AssureLocked` (section 4): lock, then close.
    pub fn script_lock(&mut self) {
        self.locked = true;
        self.do_closing();
    }

    /// `Unlock` (section 4): clear the lock; if currently [`DoorState::Open`], (re-)arm the
    /// auto-close.
    pub fn script_unlock(&mut self) {
        self.locked = false;
        if matches!(self.state, DoorState::Open) {
            self.auto_close = Some(self.closing_delay);
        }
    }

    /// A reset of the level leaves this door shut down (its chapter is over, T09-242): it stays as
    /// it is and only forgets the wait for its auto-close, as the reset drops every pending think.
    pub(crate) fn leave_shut_down(&mut self) {
        self.auto_close = None;
    }

    /// `OnHullTouched` (section 4): ignored while [`Self::locked`]; re-arms the auto-close while
    /// [`DoorState::Open`], otherwise starts opening.
    pub fn touch(&mut self) {
        if self.locked {
            return;
        }
        if matches!(self.state, DoorState::Open) {
            self.auto_close = Some(self.closing_delay);
        } else {
            self.do_opening();
        }
    }

    /// Advance by `dt` seconds (`en_fAnimLen`'s own playback, plus `AutoClose`'s timer). Does
    /// nothing for a non-finite or negative `dt`.
    pub fn tick(&mut self, dt: f32) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        let rate = 1.0 / self.anim_len.max(1e-3);
        match self.state {
            DoorState::Opening => {
                self.openness = (self.openness + dt * rate).min(1.0);
                if self.openness >= 1.0 {
                    self.state = DoorState::Open;
                    if !self.locked {
                        self.auto_close = Some(self.closing_delay);
                    }
                }
            }
            DoorState::Closing => {
                self.openness = (self.openness - dt * rate).max(0.0);
                if self.openness <= 0.0 {
                    self.state = DoorState::Closed;
                }
            }
            DoorState::Open => {
                if let Some(left) = &mut self.auto_close {
                    *left -= dt;
                    if *left <= 0.0 {
                        self.auto_close = None;
                        // A script may have locked it open while the delay ran (T09-837).
                        if !self.locked {
                            self.do_closing();
                        }
                    }
                }
            }
            DoorState::Closed => {}
        }
    }
}

/// `AnimatedMoverState` (`door-mover-rules.md` section 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum MoverState {
    /// `AMS_IDLE` (0).
    #[default]
    Idle = 0,
    /// `AMS_MOVING` (1).
    Moving = 1,
}

/// A placeholder animation length in seconds (module docs on [`DEFAULT_DOOR_ANIM_LEN`]):
/// `mechanism-classes-movers.md` section 3's own data median, 3 s.
pub const DEFAULT_MOVER_ANIM_LEN: f32 = 3.0;

/// One spawned `CAnimatedMoverEntity` (module docs; section 8).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MoverRuntime {
    /// `en_amsState`.
    pub state: MoverState,
    /// `en_bIsAnimLooping`.
    pub looping: bool,
    /// `en_fPlayedAnimationLength`'s own positive case: the current animation's length in seconds
    /// (module docs: not resolved from a model here).
    pub anim_len: f32,
    /// The clip's own clock: seconds since [`Self::play`] started it (T09-164). It keeps running
    /// while the mover is stopped, as the original's animation queue does (`Stop` only stops
    /// evaluating it), so `OnTrigger` resumes the clip where its clock is now.
    clock: f64,
    /// The clock at which the pose and the clip's events were last evaluated, by the last tick in
    /// [`MoverState::Moving`] (the original's event handler's "last evaluation"); `None` since
    /// the clip started until its first tick.
    shown: Option<f64>,
    /// The clock span the last tick evaluated the clip's events over (`from`, `to`): `None` when
    /// it was not in [`MoverState::Moving`]; `from` is `None` on the first tick of a clip (from
    /// before its start). [`mover_clip_events`] turns it into the events that fire.
    window: Option<(Option<f64>, f64)>,
    /// `en_idCurrentAnimation`, resolved to the index of the clip in the mover's own set (T07-060,
    /// module docs): `None` after boot and when the id the script passed names none of the
    /// mover's clips, both of which leave the mover at its default placement.
    pub clip: Option<usize>,
}

impl Default for MoverRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl MoverRuntime {
    /// A fresh mover, idle (`OnBoot`, section 8).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: MoverState::Idle,
            looping: false,
            anim_len: DEFAULT_MOVER_ANIM_LEN,
            clock: 0.0,
            shown: None,
            window: None,
            clip: None,
        }
    }

    /// `PlayAnim(id)`/`PlayAnimLoop(id)` with the id already resolved (T07-060, module docs):
    /// make `clip` current and play it from its start for `anim_len` seconds, once or looping.
    pub fn start(&mut self, clip: Option<usize>, anim_len: f32, looping: bool) {
        if looping {
            self.play_loop(anim_len);
        } else {
            self.play(anim_len);
        }
        self.clip = clip;
    }

    /// `PlayAnim(id)` (section 8): play `anim_len` once, from the start, moving.
    pub fn play(&mut self, anim_len: f32) {
        self.looping = false;
        self.anim_len = anim_len.max(1e-3);
        self.clock = 0.0;
        self.shown = None;
        self.window = None;
        self.state = MoverState::Moving;
    }

    /// `PlayAnimLoop(id)`/`Start(id)` (section 8): the same, looping.
    pub fn play_loop(&mut self, anim_len: f32) {
        self.play(anim_len);
        self.looping = true;
    }

    /// `Stop` (section 8): `SetState(0)`.
    pub fn stop(&mut self) {
        self.state = MoverState::Idle;
    }

    /// `OnTrigger` (section 8): unless already moving, enter state 1 again with **whatever
    /// animation is current** (this runtime's own [`Self::clip`]/[`Self::anim_len`]/
    /// [`Self::looping`], unchanged). The original does not restart the clip: its clock ran on
    /// while the mover was stopped (T09-164), so the mover jumps to where the clip is now, and the
    /// events it passed meanwhile fire on the next tick.
    pub fn on_trigger(&mut self) {
        if matches!(self.state, MoverState::Moving) {
            return;
        }
        self.state = MoverState::Moving;
    }

    /// How far into the current move the pose is, `0` to `1` (clamped) — [`Self::elapsed`] over
    /// [`Self::anim_len`].
    #[must_use]
    pub fn progress(&self) -> f32 {
        (self.elapsed() / self.anim_len.max(1e-3)).clamp(0.0, 1.0)
    }

    /// Seconds into the clip the pose shows — what [`sample_mover_placement`] (T07-057) evaluates
    /// the envelope at: the clip's clock at the last tick in [`MoverState::Moving`] (0 before the
    /// clip's first tick; held while stopped, section 8), wrapped by [`Self::anim_len`] while
    /// looping and held at it otherwise.
    #[must_use]
    pub fn elapsed(&self) -> f32 {
        let t = self.shown.unwrap_or(0.0);
        let len = f64::from(self.anim_len.max(1e-3));
        if self.looping {
            t.rem_euclid(len) as f32
        } else {
            t.min(len) as f32
        }
    }

    /// The clip's own clock, seconds since it started, unwrapped (T09-164).
    #[must_use]
    pub const fn clock(&self) -> f64 {
        self.clock
    }

    /// The clock span the last [`Self::tick`] evaluated the clip's events over (T09-164): `None`
    /// when that tick was not in [`MoverState::Moving`]; otherwise `(from, to)` with `from`
    /// `None` on the clip's first tick. Hand it to [`mover_clip_events`].
    #[must_use]
    pub const fn event_window(&self) -> Option<(Option<f64>, f64)> {
        self.window
    }

    /// Advance by `dt` seconds (section 8): the clip's clock always runs; in
    /// [`MoverState::Moving`] the pose follows it and the span since the last evaluation becomes
    /// [`Self::event_window`]. Does nothing for a non-finite or negative `dt`.
    pub fn tick(&mut self, dt: f32) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        self.clock += f64::from(dt);
        if matches!(self.state, MoverState::Moving) {
            self.window = Some((self.shown, self.clock));
            self.shown = Some(self.clock);
        } else {
            self.window = None;
        }
    }

    /// `PlayAnimWait`'s own suspend length (section 8: "(last frame - first frame + 1) / frame
    /// rate", **not** the door's own "no + 1" formula) — a plain helper for a caller that reads
    /// the frame data.
    #[must_use]
    pub fn play_anim_wait_len(first_frame: f32, last_frame: f32, frame_rate: f32) -> f32 {
        if frame_rate <= 0.0 {
            return 0.0;
        }
        ((last_frame - first_frame + 1.0) / frame_rate).max(0.0)
    }
}

/// `EvalFrame` (roadmap T07-057; `docs/re/door-mover-rules.md` section 8): a mover's own sampled
/// world placement `elapsed` seconds into its current move, reading `anim`'s two envelopes named
/// `"AnimatedMover"` (translation and rotation — `mechanism-classes-movers.md` section 3's own
/// `EnvelopeProvider`, the same object shape [`ss2_format_ans`] already reads for `.ans`/`.mdl`
/// data, `ss2_sim::wld_records::mover_anim_sets`) and composing the sampled pose with `default`
/// (`en_qvDefault`) the way `en_bRelativePath` (**1 in all 277 records**, `door-mover-rules.md`
/// section 8's own member table) says: "rotation := default rotation times the sampled rotation,
/// position := default position + (default rotation applied to the sampled position)" — exactly
/// [`Transform::mul`]'s own `self × local`. The non-relative-path case (`en_bRelativePath` 0) is
/// never in the data and not modelled.
///
/// `looping` picks the looping or the one-shot frame rule of [`mover_clip_frame`] (section 8's
/// own "a non-looping animation leaves the mover... at its end until `Stop`"). Falls back to `default` untouched when `anim` has no track named
/// `"AnimatedMover"` on both channels (the data invariant "every one of the 648 animations has
/// exactly two envelopes" never observed to fail, but a caller that built or found a stranger
/// `AnimSet` should not panic over it).
#[must_use]
pub fn sample_mover_placement(
    elapsed: f32,
    looping: bool,
    anim: &Animation,
    default: Transform,
) -> Transform {
    const BONE: &str = "AnimatedMover";
    let (Some(ti), Some(ri)) = (anim.translation_index(BONE), anim.rotation_index(BONE)) else {
        return default;
    };
    let pose = anim.sample_frame(mover_clip_frame(anim, elapsed, looping));
    let (Some(&translation), Some(&rotation)) = (pose.translations.get(ti), pose.rotations.get(ri))
    else {
        return default;
    };
    default.mul(&Transform::new(rotation, translation))
}

/// How many frames one pass of `anim` takes on a mover (T07-060, module docs): `last - first` for
/// a one-shot play, one more for a looping one (the original wraps the frame position modulo
/// `last - first + 1`). Never below a frame's worth of a hair, so a division by it is safe.
fn mover_clip_frames(anim: &Animation, looping: bool) -> f64 {
    let span = (i64::from(anim.last_frame) - i64::from(anim.first_frame)) as f64;
    if looping { span + 1.0 } else { span }.max(0.0)
}

/// The length in seconds of `anim` played on a mover (T07-060, module docs): what
/// [`MoverRuntime::start`] is given, so a one-shot clip holds at its end and a looping one wraps
/// with the original's own period. 0 for a clip whose frame rate is not positive.
#[must_use]
pub fn mover_clip_seconds(anim: &Animation, looping: bool) -> f32 {
    if anim.fps.is_nan() || anim.fps <= 0.0 {
        return 0.0;
    }
    (mover_clip_frames(anim, looping) / f64::from(anim.fps)) as f32
}

/// The (fractional) frame of `anim` a mover shows `elapsed` seconds into it (T07-060, module
/// docs): `first + elapsed * fps`, held at the last frame by a one-shot play and wrapped modulo
/// `last - first + 1` frames by a looping one. Negative and non-finite times count as 0.
#[must_use]
pub fn mover_clip_frame(anim: &Animation, elapsed: f32, looping: bool) -> f32 {
    let t = if elapsed.is_finite() {
        f64::from(elapsed.max(0.0))
    } else {
        0.0
    };
    let frames = t * f64::from(anim.fps.max(0.0));
    let first = f64::from(anim.first_frame);
    let period = mover_clip_frames(anim, looping);
    let offset = if looping {
        if period > 0.0 {
            frames.rem_euclid(period)
        } else {
            0.0
        }
    } else {
        frames.min(period)
    };
    (first + offset) as f32
}

/// How far before the last frame an event placed exactly on it is taken to lie (T09-164), in
/// frames: the original's own nudge, so such an event fires as the clip reaches its end.
const LAST_FRAME_NUDGE: f64 = 1.0e-4;

/// `AnimEventFlags` bit: the event fires only in the first pass of a looping play.
const EVENT_ONLY_FIRST_LOOP: u32 = 1;
/// `AnimEventFlags` bit: the event does not fire in forward play (movers always play forward).
const EVENT_NOT_FORWARD: u32 = 4;

/// The (fractional, unwrapped for a one-shot play) frame position of `anim` at clip time `t`,
/// as the original's animation queue computes it for its events (T09-164): a one-shot play runs
/// on past its last frame; a looping one wraps modulo `last - first + 1` frames.
fn event_frame(anim: &Animation, t: f64, looping: bool) -> f64 {
    let first = f64::from(anim.first_frame);
    let frames = t.max(0.0) * f64::from(anim.fps.max(0.0));
    if looping {
        let period = mover_clip_frames(anim, true);
        first
            + if period > 0.0 {
                frames.rem_euclid(period)
            } else {
                0.0
            }
    } else {
        first + frames
    }
}

/// The events of `anim`, played on a mover, that fire over the clip-clock span `from..to`
/// (T09-164; [`MoverRuntime::event_window`]), in the order they fire. `from` `None` means from
/// before the clip's start.
///
/// The rules are the original animation queue's: an event fires when its frame lies in
/// `[frame(from), frame(to))` (frame positions of `event_frame`; from before the start, a
/// one-shot play counts every frame below the first and a looping one starts at the first frame);
/// an event placed exactly on the last frame counts as a hair before it, so it fires as a
/// one-shot clip reaches its end. A looping play whose frame position wrapped during the span
/// fires the events from `frame(from)` to the end of the pass and from the first frame to
/// `frame(to)` (the original misses those when one step jumps over more than a frame; a step is
/// shorter than a frame for every mover clip but the fastest). Flag 1 limits an event to the
/// first pass of a looping play (the play's clock not yet past one pass); flag 4 keeps it from
/// firing in forward play, which is how a mover always plays. Every mover event of the install
/// has flags 0.
#[must_use]
pub fn mover_clip_events(
    anim: &Animation,
    from: Option<f64>,
    to: f64,
    looping: bool,
) -> Vec<&ss2_format_ans::AnimEvent> {
    let first = f64::from(anim.first_frame);
    let last = f64::from(anim.last_frame);
    let now = event_frame(anim, to, looping);
    let prev = match from {
        Some(t) => event_frame(anim, t, looping),
        None if looping => first,
        None => f64::NEG_INFINITY,
    };
    let windows: Vec<(f64, f64)> = if looping && from.is_some() && now < prev {
        vec![(prev, first + mover_clip_frames(anim, true)), (first, now)]
    } else {
        vec![(prev, now)]
    };
    let fps = f64::from(anim.fps);
    let first_pass = !looping || fps <= 0.0 || to <= mover_clip_frames(anim, true) / fps;
    let mut out = Vec::new();
    for (lo, hi) in windows {
        for e in &anim.events {
            let mut frame = f64::from(e.frame);
            if frame == last {
                frame -= LAST_FRAME_NUDGE;
            }
            let gated = (e.flags & EVENT_ONLY_FIRST_LOOP != 0 && !first_pass)
                || e.flags & EVENT_NOT_FORWARD != 0;
            if !gated && lo <= frame && frame < hi {
                out.push(e);
            }
        }
    }
    out
}

/// The script event a mover clip's event raises (T09-164): a `CSamMacroEvent`'s
/// `sme_idEvent`, the name a script waits for on the mover. `None` for any other event class.
#[must_use]
pub fn macro_event_name(event: &ss2_format_ans::AnimEvent) -> Option<&str> {
    if event.class != "CSamMacroEvent" {
        return None;
    }
    match event.param("sme_idEvent")? {
        ss2_format_ans::EventValue::Name(n) | ss2_format_ans::EventValue::Text(n) => {
            Some(n.as_str())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- doors ----------------------------------------------------------------------------------

    #[test]
    fn a_door_in_its_move_is_drawn_on_as_far_as_the_frame_is_past_the_tick() {
        // T09-882: a move of 2 s, a quarter of the way: 0.1 s later it is 0.05 further, and never past its ends.
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 2.0;
        d.touch();
        d.tick(0.5);
        assert_eq!(d.state, DoorState::Opening);
        assert!((d.openness() - 0.25).abs() < 1e-5);
        assert!((d.openness_after(0.1) - 0.30).abs() < 1e-5);
        assert_eq!(d.openness_after(10.0), 1.0);
        assert_eq!(d.openness_after(-1.0), d.openness());
        d.tick(2.0);
        assert_eq!(d.state, DoorState::Open);
        assert_eq!(d.openness_after(0.1), 1.0);
        let closed = DoorRuntime::new(false, 1.0, false);
        assert_eq!(closed.openness_after(0.1), 0.0);
    }

    #[test]
    fn a_script_s_open_holds_a_door_a_touch_had_opened() {
        let mut d = DoorRuntime::new(false, 1.0, true);
        d.anim_len = 1.0;
        d.touch();
        d.tick(1.0);
        assert_eq!(d.state, DoorState::Open);
        d.script_open();
        d.tick(2.0);
        assert_eq!(d.state, DoorState::Open);
        // `Unlock` starts the delay again.
        d.script_unlock();
        d.tick(1.0);
        assert_eq!(d.state, DoorState::Closing);
    }

    #[test]
    fn a_fresh_door_is_closed_and_unlocked_at_rest() {
        let d = DoorRuntime::new(false, 1.0, false);
        assert_eq!(d.state, DoorState::Closed);
        assert!(d.blocking());
        assert_eq!(d.openness(), 0.0);
    }

    #[test]
    fn touching_an_unlocked_closed_door_opens_it_and_clears_its_collision() {
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 2.25;
        d.touch();
        assert_eq!(d.state, DoorState::Opening);
        assert!(d.blocking(), "still blocking mid-swing (module docs)");
        d.tick(2.25);
        assert_eq!(d.state, DoorState::Open);
        assert!(!d.blocking(), "a fully open door lets you through");
    }

    #[test]
    fn a_locked_door_ignores_every_touch() {
        let mut d = DoorRuntime::new(true, 1.0, false);
        d.touch();
        assert_eq!(d.state, DoorState::Closed);
    }

    #[test]
    fn open_holds_the_door_open_until_unlock() {
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 1.0;
        d.script_open();
        d.tick(1.0);
        assert_eq!(d.state, DoorState::Open);
        // Open sets the lock, so no auto-close is armed.
        d.tick(100.0);
        assert_eq!(d.state, DoorState::Open, "locked open: never auto-closes");
        d.script_unlock();
        d.tick(1.0 + 1e-3);
        assert_eq!(d.state, DoorState::Closing, "unlock re-arms the auto-close");
    }

    #[test]
    fn lock_closes_and_locks_the_door() {
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 1.0;
        d.touch();
        d.tick(1.0);
        assert_eq!(d.state, DoorState::Open);
        d.script_lock();
        assert_eq!(d.state, DoorState::Closing);
        d.touch(); // locked: ignored even mid-close
        d.tick(1.0);
        assert_eq!(d.state, DoorState::Closed);
        assert!(d.locked);
    }

    #[test]
    fn a_touch_while_opening_does_nothing_section_4() {
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 2.0;
        d.touch();
        d.tick(0.5);
        assert_eq!(d.state, DoorState::Opening);
        d.touch();
        assert_eq!(
            d.state,
            DoorState::Opening,
            "a touch during state 3 does nothing"
        );
    }

    /// `door-mover-rules.md` section 6's own worked timeline, folded to this crate's one-tick
    /// `FinishedMoving`/`FinishedMoving2` (module docs): open 2.25 s, auto-close delay 1 s.
    #[test]
    fn the_spec_s_own_worked_timeline_matches() {
        let mut d = DoorRuntime::new(false, 1.0, false);
        d.anim_len = 2.25;
        d.touch(); // t = 0: opens
        d.tick(2.25); // t = 2.25: finishes opening, arms the 1 s auto-close
        assert_eq!(d.state, DoorState::Open);
        d.tick(0.55); // t = 2.80: a touch here restarts the delay
        d.touch();
        d.tick(1.0); // the re-armed 1 s elapses: starts auto-closing
        assert_eq!(d.state, DoorState::Closing);
        // A touch 0.55 s into the 2.25 s close reverses it from here (section 6's own second
        // example: offset 2.25 - 0.55 = 1.70, so re-opening finishes in exactly 0.55 s).
        d.tick(0.55);
        d.touch();
        d.tick(0.55);
        assert_eq!(d.state, DoorState::Open, "reversed back to open in 0.55 s");
    }

    #[test]
    fn door_ticking_is_deterministic() {
        let mut a = DoorRuntime::new(false, 1.0, true);
        let mut b = a;
        a.touch();
        b.touch();
        for dt in [0.016, 0.3, 0.9, 1.4, 0.016] {
            a.tick(dt);
            b.tick(dt);
            assert_eq!(a, b);
        }
    }

    // ---- animated movers --------------------------------------------------------------------

    #[test]
    fn a_fresh_mover_is_idle() {
        assert_eq!(MoverRuntime::new().state, MoverState::Idle);
    }

    #[test]
    fn play_anim_runs_once_then_holds_at_state_moving() {
        let mut m = MoverRuntime::new();
        m.play(3.0);
        m.tick(3.0);
        assert_eq!(m.state, MoverState::Moving, "section 8: stays in state 1");
        assert_eq!(m.progress(), 1.0);
        m.tick(10.0);
        assert_eq!(m.progress(), 1.0, "held, not wrapped");
        m.stop();
        assert_eq!(m.state, MoverState::Idle);
    }

    #[test]
    fn play_anim_loop_wraps_its_progress() {
        let mut m = MoverRuntime::new();
        m.play_loop(2.0);
        m.tick(2.5);
        assert!((m.progress() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn on_trigger_starts_an_idle_mover_but_not_one_already_moving() {
        let mut m = MoverRuntime::new();
        m.play(4.0);
        m.tick(1.0);
        m.on_trigger(); // already moving: no effect (section 8)
        assert!((m.progress() - 0.25).abs() < 1e-6);
        m.stop();
        m.tick(1.0); // stopped: the clip's clock runs, the pose holds
        assert!((m.progress() - 0.25).abs() < 1e-6);
        m.on_trigger();
        assert_eq!(m.state, MoverState::Moving);
        m.tick(0.0);
        assert!(
            (m.progress() - 0.5).abs() < 1e-6,
            "resumed where the clip's own clock is (T09-164), not restarted"
        );
    }

    #[test]
    fn play_anim_wait_len_matches_the_spec_s_worked_example() {
        // `door-mover-rules.md` test vector 3: frames 0..420 at 30 fps -> 14.03... s (rounded).
        let len = MoverRuntime::play_anim_wait_len(0.0, 420.0, 30.0);
        assert!((len - 14.0333).abs() < 1e-3, "got {len}");
    }

    #[test]
    fn mover_ticking_is_deterministic() {
        let mut a = MoverRuntime::new();
        let mut b = a;
        a.play_loop(2.5);
        b.play_loop(2.5);
        for dt in [0.1, 0.9, 1.6, 3.0] {
            a.tick(dt);
            b.tick(dt);
            assert_eq!(a, b);
        }
    }

    // ---- envelope sampling (T07-057) -------------------------------------------------------

    use ss2_format_ans::{Key, RotationTrack, TranslationTrack};

    /// An `AnimSet`-shaped animation with one `"AnimatedMover"` translation track moving linearly
    /// from `from` to `to` over `frames` frames at `fps`, and a constant `rotation` on the same
    /// bone (two keys, same value, like every static bone of the real data, `ans.md`).
    fn mover_anim(
        from: [f32; 3],
        to: [f32; 3],
        rotation: [f32; 4],
        frames: i32,
        fps: f32,
    ) -> Animation {
        Animation {
            name: "Test".to_string(),
            first_frame: 0,
            last_frame: frames,
            seconds_per_frame: 1.0 / fps,
            fps,
            translations: vec![TranslationTrack {
                target: "AnimatedMover".to_string(),
                target_id: 1,
                inverse_bone_length: 0.0,
                keys: vec![
                    Key {
                        frame: 0,
                        value: from,
                    },
                    Key {
                        frame: frames,
                        value: to,
                    },
                ],
            }],
            rotations: vec![RotationTrack {
                target: "AnimatedMover".to_string(),
                target_id: 1,
                keys: vec![
                    Key {
                        frame: 0,
                        value: rotation,
                    },
                    Key {
                        frame: frames,
                        value: rotation,
                    },
                ],
            }],
            scalars: Vec::new(),
            events: Vec::new(),
        }
    }

    /// `door-mover-rules.md` section 8's own `EvalFrame`, the plain case (`en_qvDefault` =
    /// identity): the sampled translation alone is the world placement, linearly between the
    /// envelope's two keys.
    #[test]
    fn sample_mover_placement_follows_a_linear_translation_envelope() {
        let anim = mover_anim(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 0.0, 1.0],
            30,
            30.0,
        );
        let at = |t: f32| sample_mover_placement(t, false, &anim, Transform::IDENTITY).translation;
        assert_eq!(at(0.0), [0.0, 0.0, 0.0]);
        assert!((at(0.5)[2] - 5.0).abs() < 1e-4, "{:?}", at(0.5));
        assert_eq!(at(1.0), [0.0, 0.0, 10.0]);
    }

    /// `EvalFrame`'s own composition rule: "position := default position + (default rotation
    /// applied to the sampled position)" — a 180 degree default rotation about Y turns the
    /// envelope's own `+x` into `-x` before the default's own translation is added.
    #[test]
    fn sample_mover_placement_composes_with_a_rotated_default_en_qv_default() {
        let anim = mover_anim(
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            10,
            10.0,
        );
        let default = Transform::new([0.0, 1.0, 0.0, 0.0], [5.0, 0.0, 0.0]);
        let placed = sample_mover_placement(0.0, false, &anim, default);
        assert!(
            (placed.translation[0] - 4.0).abs() < 1e-5,
            "180 degrees about Y turns the envelope's +x into -x before the default's own \
                 +5 is added, got {:?}",
            placed.translation
        );
        assert_eq!(
            placed.rotation, default.rotation,
            "sampled rotation is identity here"
        );
    }

    #[test]
    fn sample_mover_placement_falls_back_to_default_without_an_animatedmover_track() {
        let mut anim = mover_anim(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 0.0, 1.0],
            10,
            10.0,
        );
        anim.translations[0].target = "SomeOtherBone".to_string();
        let default = Transform::from_translation([1.0, 2.0, 3.0]);
        assert_eq!(sample_mover_placement(0.5, false, &anim, default), default);
    }

    #[test]
    fn sample_mover_placement_holds_once_but_wraps_looping_past_the_end() {
        let anim = mover_anim(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 2.0],
            [0.0, 0.0, 0.0, 1.0],
            2,
            1.0,
        );
        // 2 frames at 1 fps: a 2 s move. 3 s is past the end.
        let held = sample_mover_placement(3.0, false, &anim, Transform::IDENTITY);
        assert_eq!(
            held.translation,
            [0.0, 0.0, 2.0],
            "Once holds the last frame"
        );
        let wrapped = sample_mover_placement(3.0, true, &anim, Transform::IDENTITY);
        assert!(
            (wrapped.translation[2] - 2.0).abs() > 1e-3,
            "Loop wraps instead of holding, got {:?}",
            wrapped.translation
        );
    }

    /// T07-060: a looping clip's pass is one frame longer than a one-shot play of it, and the
    /// frame position wraps modulo `last - first + 1`.
    #[test]
    fn a_looping_clip_runs_one_frame_longer_than_a_one_shot_play() {
        let anim = mover_anim(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 2.0],
            [0.0, 0.0, 0.0, 1.0],
            2,
            0.5,
        );
        assert_eq!(mover_clip_seconds(&anim, false), 4.0);
        assert_eq!(mover_clip_seconds(&anim, true), 6.0);
        assert_eq!(
            mover_clip_frame(&anim, 5.0, false),
            2.0,
            "held at the last frame"
        );
        assert_eq!(
            mover_clip_frame(&anim, 5.0, true),
            2.5,
            "between last and wrap"
        );
        assert_eq!(mover_clip_frame(&anim, 7.0, true), 0.5, "wrapped");
        let held = sample_mover_placement(5.0, true, &anim, Transform::IDENTITY);
        assert_eq!(
            held.translation,
            [0.0, 0.0, 2.0],
            "the last key holds until the wrap"
        );
    }

    #[test]
    fn start_makes_the_clip_current() {
        let mut m = MoverRuntime::new();
        assert_eq!(m.clip, None, "none after boot");
        m.start(Some(2), 4.0, true);
        assert_eq!(m.clip, Some(2));
        assert!(m.looping);
        assert_eq!(m.state, MoverState::Moving);
        m.start(None, 1.0, false);
        assert_eq!(m.clip, None);
        assert!(!m.looping);
    }

    // ---- clip events (T09-164) ----------------------------------------------------------------

    fn with_events(mut anim: Animation, events: &[(&str, f32, u32)]) -> Animation {
        anim.events = events
            .iter()
            .map(|&(name, frame, flags)| ss2_format_ans::AnimEvent {
                class: "CSamMacroEvent".into(),
                frame,
                flags,
                only_in_first_loop: false,
                params: vec![ss2_format_ans::EventParam {
                    owner: "CSamMacroEvent".into(),
                    name: "sme_idEvent".into(),
                    value: ss2_format_ans::EventValue::Name(name.into()),
                }],
            })
            .collect();
        anim
    }

    fn names(events: Vec<&ss2_format_ans::AnimEvent>) -> Vec<&str> {
        events.into_iter().filter_map(macro_event_name).collect()
    }

    /// Frames 0..4 at 1 fps with events on frames 0, 2 and 4 (the last).
    fn clip_with_three_events() -> Animation {
        with_events(
            mover_anim([0.0; 3], [0.0; 3], [0.0, 0.0, 0.0, 1.0], 4, 1.0),
            &[("Start", 0.0, 0), ("Middle", 2.0, 0), ("End", 4.0, 0)],
        )
    }

    #[test]
    fn a_one_shot_clip_fires_each_event_once_as_its_frame_is_passed() {
        let a = clip_with_three_events();
        assert_eq!(names(mover_clip_events(&a, None, 0.1, false)), ["Start"]);
        assert!(mover_clip_events(&a, Some(0.1), 1.9, false).is_empty());
        assert_eq!(
            names(mover_clip_events(&a, Some(1.9), 2.1, false)),
            ["Middle"]
        );
        assert!(
            mover_clip_events(&a, Some(3.5), 3.9999, false).is_empty(),
            "the last frame's event lies a hair before it"
        );
        assert_eq!(
            names(mover_clip_events(&a, Some(3.9999), 4.0, false)),
            ["End"]
        );
        assert!(mover_clip_events(&a, Some(4.0), 100.0, false).is_empty());
        assert_eq!(
            names(mover_clip_events(&a, None, 100.0, false)),
            ["Start", "Middle", "End"],
            "one long step passes all of them"
        );
    }

    #[test]
    fn a_looping_clip_fires_its_events_every_pass_and_across_the_wrap() {
        // A pass is 5 frames (0..4 plus the wrap frame), 5 s at 1 fps.
        let a = clip_with_three_events();
        assert_eq!(names(mover_clip_events(&a, None, 0.5, true)), ["Start"]);
        assert_eq!(
            names(mover_clip_events(&a, Some(4.5), 5.5, true)),
            ["Start"]
        );
        assert_eq!(
            names(mover_clip_events(&a, Some(3.5), 5.5, true)),
            ["End", "Start"],
            "the end of one pass, then the start of the next"
        );
        assert_eq!(
            names(mover_clip_events(&a, Some(6.5), 7.5, true)),
            ["Middle"]
        );
    }

    #[test]
    fn event_flags_limit_to_the_first_pass_and_forward_play() {
        let a = with_events(
            mover_anim([0.0; 3], [0.0; 3], [0.0, 0.0, 0.0, 1.0], 4, 1.0),
            &[("Once", 1.0, 1), ("Backward", 2.0, 4)],
        );
        assert_eq!(names(mover_clip_events(&a, None, 3.0, true)), ["Once"]);
        assert!(
            mover_clip_events(&a, Some(5.5), 8.0, true).is_empty(),
            "second pass: flag 1 holds it back, flag 4 never fires forward"
        );
        assert_eq!(names(mover_clip_events(&a, None, 3.0, false)), ["Once"]);
    }

    #[test]
    fn a_mover_s_event_window_follows_its_moving_ticks_only() {
        let mut m = MoverRuntime::new();
        m.tick(1.0);
        assert_eq!(m.event_window(), None, "idle after boot");
        m.start(Some(0), 4.0, false);
        m.tick(0.5);
        assert_eq!(m.event_window(), Some((None, 0.5)), "from before the start");
        m.tick(0.5);
        assert_eq!(m.event_window(), Some((Some(0.5), 1.0)));
        m.stop();
        m.tick(2.0);
        assert_eq!(m.event_window(), None, "stopped: nothing evaluated");
        m.on_trigger();
        m.tick(0.5);
        assert_eq!(
            m.event_window(),
            Some((Some(1.0), 3.5)),
            "resumed: everything since the last evaluation"
        );
    }

    #[test]
    fn mover_envelope_sampling_is_deterministic() {
        let anim = mover_anim(
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 3.0],
            [0.0, 0.0, 0.0, 1.0],
            20,
            20.0,
        );
        let default = Transform::new([0.1, 0.2, 0.3, 0.9273], [1.0, -1.0, 2.0]);
        let mut a = MoverRuntime::new();
        let mut b = a;
        a.play_loop(1.0);
        b.play_loop(1.0);
        for dt in [0.016, 0.3, 0.9, 1.4, 0.016] {
            a.tick(dt);
            b.tick(dt);
            let pa = sample_mover_placement(a.elapsed(), a.looping, &anim, default);
            let pb = sample_mover_placement(b.elapsed(), b.looping, &anim, default);
            assert_eq!(pa, pb);
        }
    }
}
