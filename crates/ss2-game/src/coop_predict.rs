//! What a co-op client does so that nothing feels late (T08-042): prediction with reconciliation
//! of the local player, interpolation of everything else, and the host's rewound world for shots.
//!
//! # What the app calls
//!
//! * Each client tick: [`crate::coop::CoopReplica::predict`] (as before). The session keeps a ring of the last
//!   [`HISTORY`] predicted ticks (input, `dt`, the whole [`Walker`] after the step).
//! * Each snapshot: [`crate::coop::CoopReplica::apply_snapshot`] (as before). It carries the host's state of the
//!   local player after the input `acked_input_tick`. If the stored prediction of that tick is
//!   within [`POSITION_TOLERANCE`] and [`VELOCITY_TOLERANCE`], nothing happens. Otherwise the walker
//!   is **rewound** to the host's position, velocity and grounded flag and every input after
//!   the acknowledged one is **replayed** with the same controller code. The jump between where the player's
//!   eye was drawn and where it now is is kept as a visual offset that decays ([`SMOOTH_TAU`], never
//!   faster than [`SLIDE_SPEED`] while it is small). [`PlaySession::feet`] and [`PlaySession::camera`] are
//!   the true predicted place (shots leave from it); only [`PlaySession::rendered_camera`] adds the offset.
//!   Past [`SNAP_DISTANCE`] (a respawn, a teleport) the player is put at the host's place at once, without that
//!   offset, and the inputs the host has not seen are replayed from there. The view
//!   angles are never corrected: the mouse wins. Nothing a replayed step does is seen or heard a second
//!   time (`Feel`).
//! * Each frame, [`PlaySession::set_render_time_us`] with `server_time - interpolation_delay`
//!   (in the host's tick clock, see [`tick_time_us`]): the other players and the puppets are then
//!   drawn between the two snapshots around that time ([`RemoteInterpolator`]), extrapolated for at most
//!   [`MAX_EXTRAPOLATION_US`] when snapshots are late. Without a render time they stand where the
//!   newest snapshot put them.
//! * A shot of the player of a seat on the host: [`PlaySession::with_rewound_world`] with the
//!   input's `view_tick`, around the weapon's firing call. The shot then meets the targets where
//!   they stood at that host tick (at most [`MAX_REWIND_TICKS`] back; a tick in the future or `0`
//!   means "now").
//! * Weapon effects: the client plays the muzzle flash, sound and tracer of its own shots at once
//!   and drops the host's event for the same shot: [`PlaySession::is_local`] says whether an event's
//!   slot is the local one ([`PlaySession::suppress_host_weapon_event`] is the same test as the
//!   app needs it, true only on a replica).
//!
//! **Stand-ins.** The snapshot carries position, velocity, grounded and crouched of the local
//! player; the rest of what the controller keeps (water pose, air control window, footstep phase,
//! eye blend, a pushing platform's grip) is taken from the client's own stored walker of the
//! acknowledged tick and so is not corrected. A crouch that differs is not corrected either.
//! Replaying the inputs also replays the controller's side effects on the client (footstep
//! events); the effects of the other players are the host's.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_net::snapshots::{Interpolate, Sample, SnapshotBuffer, SnapshotConfig, SnapshotFlags};
use ss2_physics::controller::{POSE_HOLD, Walker, WaterPose};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, DynamicCollider, QueryFilter, QueryWorld, SpatialQuery as _};
use ss2_physics::spatial::Layers;
use ss2_sim::EntityId;

use super::PlaySession;
use super::coop_replication::{POSITION_UNIT, PlayerNet};
use crate::coop::{NetInput, PlayerSlot, TICK_HZ};
use crate::coop_past::Past;
use crate::entities::replica::{BodyNet, WorldNet};
use crate::projectile::ProjectileId;
use crate::rules::GameMode as _;

/// How many predicted ticks are kept (about two seconds).
pub const HISTORY: usize = 128;
/// The prediction of a tick is right when the feet are this close to the host's, metres, once the
/// snapshot's rounding (half of 1.6 cm per axis) is forgiven (see `position_error`).
pub const POSITION_TOLERANCE: f32 = 0.02;
/// ... and the velocity this close, metres per second.
pub const VELOCITY_TOLERANCE: f32 = 0.25;
/// Further off than this the player is put at the host's place at once, metres.
pub const SNAP_DISTANCE: f32 = 2.0;
/// ... and a ride, which goes several times as fast as he walks, metres (T08-167).
pub const RIDE_SNAP_DISTANCE: f32 = 6.0;
/// The time constant of the visual correction, seconds.
pub const SMOOTH_TAU: f32 = 0.07;
/// The fastest a small visual correction slides, metres per second (T08-071: an exponential decay alone moved
/// the eye by up to 12 cm in the first frame after a shove).
pub const SLIDE_SPEED: f32 = 1.5;
/// A correction longer than [`SLIDE_SPEED`] / this slides faster, in proportion, per second: a big one must
/// not leave the eye far from the body for long.
const SLIDE_RATE: f32 = 3.0;
/// How far past the newest snapshot a remote entity is guessed forward, microseconds.
pub const MAX_EXTRAPOLATION_US: u64 = 150_000;
/// A remote entity that moves further than this between two snapshots was teleported: no blend.
pub const TELEPORT_DISTANCE: f32 = 5.0;
/// Host ticks after which an entity whose news may be put off (it is far) is taken to stand: a little more than the four
/// snapshots a far one waits (T08-170).
const PUT_OFF_TICKS: u32 = 12;
/// The news of a puppet this near to a player come with the next snapshot whatever the budget (metres; a little less than
/// the host's [`super::coop_replication::relevancy::Budget::always_m`]).
const AT_ONCE_M: f32 = 34.0;
/// The farthest back a shot is judged against, in host ticks (750 ms at 60 Hz). What a client shows is further back than
/// its ping: by what it smooths over (66 ms and twice the jitter) and by the margin its inputs are sent with (50 to 133
/// ms). With 40 ms of jitter that is 35 ticks at a ping of 300 ms and 41 at 400 ms (T08-196, measured in
/// `the_view_of_a_slow_player_is_within_the_hosts_memory` of ss2-app; it was 30, which ended at about 200 ms). The players
/// are a team, so nobody loses by a long one.
pub const MAX_REWIND_TICKS: u32 = 45;
/// How many host ticks of target positions are kept for the rewind.
pub const LAG_HISTORY: usize = MAX_REWIND_TICKS as usize + 1;
/// T08-123: a remote puppet whose place changes by more than this in one frame beyond what its run of the frame before
/// predicts (a guess that was wrong, the end of a silence), and less than [`TELEPORT_DISTANCE`], slides to the right place
/// instead of stepping, metres.
pub const EASE_STEP: f32 = 0.9;
/// How fast that slide is: the time constant of the remaining difference, seconds. A rhino at 15 m/s steps 0.25 m a
/// frame; the slide of a 2 m error moves 0.3 m a frame more for the first frames, and is under 10 cm after 0.25 s.
pub const EASE_TAU: f32 = 0.1;
/// The most entities one interpolator follows.
const MAX_TRACKS: usize = 32_768;

/// The host clock time of tick `tick`, microseconds. The render time given to
/// [`PlaySession::set_render_time_us`] is in this clock.
#[must_use]
pub fn tick_time_us(tick: u32) -> u64 {
    u64::from(tick) * 1_000_000 / u64::from(TICK_HZ)
}

/// The host tick nearest to `time_us` of the host's clock ([`tick_time_us`]).
#[must_use]
pub fn tick_at_us(time_us: u64) -> u32 {
    let tick = time_us
        .saturating_mul(u64::from(TICK_HZ))
        .saturating_add(500_000)
        / 1_000_000;
    u32::try_from(tick).unwrap_or(u32::MAX)
}

// ---- the local player --------------------------------------------------------------------------

/// One predicted tick.
#[derive(Clone, Debug)]
struct Predicted {
    tick: u32,
    input: NetInput,
    dt: f32,
    /// The walker after the step.
    walker: Walker,
    /// The bodies he is let through after the step (T08-071: it is state of the step, so the
    /// rewind must bring it back too).
    grip: crate::solid_bodies::Grip,
    /// The own ride after the step (T08-167), when he drove one.
    drive: Option<super::rides::RideDrive>,
}

/// T10-202: after this many judgements in a row that only fit a walk, while the player held the sprint button, the host is
/// taken for one that does not let its players sprint.
const WALKS_NOT_SPRINTS: u32 = 3;

/// How long (seconds of predicted time) a position error counts as the knockback of a hit the host reported.
const HIT_WINDOW: f64 = 0.5;

/// What the walker was against when the host's word put him somewhere else than his prediction did (T08-150): the log of
/// the corrections says what they came from, so that a session that is played tells more than that it was corrected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    /// A character's body (an enemy, a bystander) within [`TOUCHING`] of him.
    Character,
    /// A free prop within [`TOUCHING`] of him.
    Prop,
    /// Standing on a mover or a door.
    Mover,
    /// Another player within [`TOUCHING_PLAYER`] of him.
    Player,
    /// None of these: a free walk.
    Nothing,
}

/// How close a body or a prop is to count as touched, metres.
pub const TOUCHING: f32 = 0.3;
/// How close another player is to count as touched, metres (the players are not obstacles of each other: this is only the
/// distance at which a difference in where he stands could be told).
pub const TOUCHING_PLAYER: f32 = 1.0;

/// How many corrections came with each [`Touch`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchCounts {
    /// See [`Touch::Character`].
    pub character: u64,
    /// See [`Touch::Prop`].
    pub prop: u64,
    /// See [`Touch::Mover`].
    pub mover: u64,
    /// See [`Touch::Player`].
    pub player: u64,
    /// See [`Touch::Nothing`].
    pub nothing: u64,
}

impl TouchCounts {
    fn slot(&mut self, touch: Touch) -> &mut u64 {
        match touch {
            Touch::Character => &mut self.character,
            Touch::Prop => &mut self.prop,
            Touch::Mover => &mut self.mover,
            Touch::Player => &mut self.player,
            Touch::Nothing => &mut self.nothing,
        }
    }
}

/// What the prediction did, for a future `net_graph` overlay ([`PlaySession::prediction_stats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PredictionStats {
    /// Snapshots whose acknowledged tick could be compared with the stored prediction.
    pub checks: u64,
    /// Comparisons that were off and made a rewind and replay.
    pub corrections: u64,
    /// Rewinds whose position was within [`POSITION_TOLERANCE`] and only the velocity differed (T08-071: a body
    /// pressed against another one: nothing is seen of them, so they are not counted in `corrections`).
    pub velocity_fixes: u64,
    /// Mismatches that went away when the acknowledged steps were run again with the puppet poses that had
    /// arrived by then (T08-071: nothing is seen of them either).
    pub resims: u64,
    /// Position errors that came within half a second of a hit the host told this player about
    /// (T08-071: the blow's knockback is added on the host and nothing the client has before the
    /// snapshot says so, so one such error per hit is the floor; they are not counted in `corrections`).
    pub hit_fixes: u64,
    /// Corrections that were too big to smooth (the player was put at the host's place).
    pub snaps: u64,
    /// Mean position error of the corrections, metres.
    pub mean_error: f32,
    /// The biggest position error, metres.
    pub max_error: f32,
    /// Corrections in the last second (of predicted time).
    pub corrections_per_second: f32,
    /// What the walker was against at each correction counted in `corrections` (T08-150).
    pub touched: TouchCounts,
    /// How many ticks of input are still unacknowledged by the host.
    pub unacked: usize,
}

/// The prediction history and correction of a replica's local player.
#[derive(Debug, Default)]
pub struct Prediction {
    history: VecDeque<Predicted>,
    /// The state after the last acknowledged tick, as judged (T08-071: the start of a re-judgement).
    base: Option<Predicted>,
    resims: u64,
    /// What is added to the true position to get the drawn one; decays to zero.
    offset: Vec3,
    clock: f64,
    recent: VecDeque<f64>,
    checks: u64,
    corrections: u64,
    velocity_fixes: u64,
    hit_fixes: u64,
    /// When the host last told this player he was hurt, and the last correction counted (its time and error).
    hurt_at: Option<f64>,
    last_correction: Option<(f64, f32, Touch)>,
    touched: TouchCounts,
    snaps: u64,
    error_sum: f64,
    max_error: f32,
    /// T10-202: how many judgements in a row fitted a walk where a sprint was predicted.
    walked: u32,
}

/// Whether the player asked for a sprint forward in every one of `steps`.
fn sprints(steps: &[Predicted]) -> bool {
    !steps.is_empty()
        && steps
            .iter()
            .all(|e| e.input.buttons & crate::coop::held::SPRINT != 0 && e.input.movement[2] > 0)
}

/// Whether the walker of `s` is where the host has the player, and as fast.
fn agrees(s: &PlaySession, host: &PlayerNet) -> bool {
    position_error(s.walker.position, host.feet) <= POSITION_TOLERANCE
        && (s.walker.velocity - host.velocity).length() <= VELOCITY_TOLERANCE
}

impl PlaySession {
    /// Whether the sprint button says anything to the host now (T10-202): in a ride, or in a game that lets this player
    /// sprint. A host steps a guest by its own rule, so one who has the option off must not ask.
    #[must_use]
    pub fn sprint_button_counts(&self) -> bool {
        self.in_ride() || self.game_mode.rules().sprint_enabled()
    }
}

impl Prediction {
    /// The visual offset still to decay.
    #[must_use]
    pub fn offset(&self) -> Vec3 {
        self.offset
    }

    fn push(&mut self, entry: Predicted) {
        if self.history.back().is_some_and(|b| entry.tick <= b.tick) {
            // The client's tick counter restarted: the old inputs mean nothing now.
            self.history.clear();
        }
        self.history.push_back(entry);
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
    }

    fn tick(&mut self, dt: f32) {
        self.clock += f64::from(dt.max(0.0));
        let dt_s = dt.max(0.0);
        let step = self.offset * (1.0 - (-dt_s / SMOOTH_TAU).exp());
        let cap = SLIDE_SPEED.max(self.offset.length() * SLIDE_RATE) * dt_s;
        self.offset -= step.clamp_length_max(cap);
        if self.offset.length_squared() < 1.0e-8 {
            self.offset = Vec3::ZERO;
        }
        while self.recent.front().is_some_and(|t| self.clock - t > 1.0) {
            self.recent.pop_front();
        }
    }

    /// The host told this player he was hurt (T08-071): a correction just before it, or one just after,
    /// follows the blow's knockback and is counted as such.
    fn note_hurt(&mut self) {
        self.hurt_at = Some(self.clock);
        if let Some((at, error, touch)) = self.last_correction.take()
            && self.clock - at <= HIT_WINDOW
        {
            self.corrections = self.corrections.saturating_sub(1);
            let slot = self.touched.slot(touch);
            *slot = slot.saturating_sub(1);
            self.error_sum -= f64::from(error);
            self.recent.pop_back();
            self.hit_fixes += 1;
        }
    }

    fn note_correction(&mut self, error: f32, snapped: bool, touch: Touch) {
        if !snapped && self.hurt_at.is_some_and(|t| self.clock - t <= HIT_WINDOW) {
            self.max_error = self.max_error.max(error);
            self.hit_fixes += 1;
            return;
        }
        self.last_correction = Some((self.clock, error, touch));
        self.corrections += 1;
        *self.touched.slot(touch) += 1;
        self.snaps += u64::from(snapped);
        self.error_sum += f64::from(error);
        self.max_error = self.max_error.max(error);
        self.recent.push_back(self.clock);
    }

    fn stats(&self) -> PredictionStats {
        PredictionStats {
            checks: self.checks,
            corrections: self.corrections,
            velocity_fixes: self.velocity_fixes,
            resims: self.resims,
            hit_fixes: self.hit_fixes,
            snaps: self.snaps,
            mean_error: if self.corrections == 0 {
                0.0
            } else {
                (self.error_sum / self.corrections as f64) as f32
            },
            max_error: self.max_error,
            corrections_per_second: self.recent.len() as f32,
            touched: self.touched,
            unacked: self.history.len(),
        }
    }
}

/// The sequence after `shots` shots, never `0`.
fn next_seq(shots: u8) -> u8 {
    match shots.wrapping_add(1) {
        0 => 1,
        n => n,
    }
}

/// The step of the local player, the same one the host takes for this input
/// ([`PlaySession::step_seats`]); no weapons, no world.
fn step_local_among(s: &mut PlaySession, tick: u32, input: &NetInput, dt: f32) {
    let moved = s.place_bodies_for_prediction(tick);
    // T08-187: a power-up ends in the step in which it ends on the host, which takes this input later than its last word:
    // one step for each input since the one it had seen then.
    let told = s.play_time;
    s.play_time = told + s.ticks_past_the_word(tick) * TICK_SECONDS;
    step_local(s, input, dt);
    s.play_time = told;
    s.restore_bodies(&moved);
}

/// A step run again after a snapshot: the lifts and doors near the walker are where they were on that
/// tick (T08-015).
fn replay_step(s: &mut PlaySession, tick: u32, input: &NetInput, dt: f32) {
    s.mechanisms_for(tick, true);
    step_local_among(s, tick, input, dt);
}

fn step_local(s: &mut PlaySession, input: &NetInput, dt: f32) {
    s.camera.set_view(input.yaw, input.pitch);
    let mut play = super::seats::play_input_of(input);
    // Using things is the host's.
    play.use_object = false;
    // T08-097: before the walk, for the host runs its pads before this player's step.
    s.thrown_by_a_pad(dt);
    s.update(&play, dt);
}

/// `CoopReplica::predict`: step the local player and remember the step.
pub(super) fn predict(s: &mut PlaySession, tick: u32, input: &NetInput, dt: f32) {
    s.mechanisms_for(tick, false);
    // T08-167: the step goes on from where the ride is, not from where a fading correction draws it.
    s.put_own_ride(Vec3::ZERO);
    step_local_among(s, tick, input, dt);
    // T08-111: using is the host's, but the markers it brings up (the beacon, the objectives) are this screen's.
    if input.pressed & crate::coop::pressed::USE != 0 && s.vitals.is_alive() {
        s.since_use = 0.0;
    }
    s.step_replica_death(dt);
    s.advance_riders(dt);
    s.feel_cold(dt);
    s.gameplay_mut().replica_advance(dt);
    // T08-078: the fades of the host's music run here (`update` steps them on a host only).
    s.gameplay_mut().step_music(dt);
    // T08-067: the missiles this client made itself fly on its screen until the host's replace them.
    s.projectiles
        .step_predicted(dt, &s.physics, s.scene.gravity);
    let walker = s.walker.clone();
    let grip = s.grip.clone();
    let drive = s.own_ride_state();
    let Some(replica) = s.replica.as_mut() else {
        return;
    };
    let p = &mut replica.predict;
    p.push(Predicted {
        tick,
        input: *input,
        dt,
        walker,
        grip,
        drive,
    });
    p.tick(dt);
    let offset = p.offset;
    replica.view_clock += f64::from(dt);
    s.put_own_ride(offset);
}

/// The host's word about the local player, after its input `acked`; the active seat of `s` is the
/// local player.
pub(super) fn reconcile(s: &mut PlaySession, acked: u32, host: &PlayerNet) {
    // T08-091: in a ride that he does not drive ahead of the host's word nothing is predicted.
    let rides = s.own_ride().is_some();
    if s.in_ride() && !rides {
        s.forget_predictions();
        return;
    }
    let Some(mut pred) = s.replica.as_mut().map(|r| std::mem::take(&mut r.predict)) else {
        return;
    };
    let feel = Feel::of(s);
    if rides {
        reconcile_ride(s, &mut pred, acked, host);
    } else {
        reconcile_with(s, &mut pred, acked, host);
    }
    feel.restore(s);
    if let Some(r) = s.replica.as_mut() {
        r.predict = pred;
    }
}

/// What the player sees and hears of his own steps (T08-071). A replay runs ticks that were already
/// shown, so everything a step advances for the presentation is put back after it: otherwise each
/// correction moved the walk bob and the landing dip on by the replayed ticks, played their footsteps
/// and cries again, and set the view back to the last sent tick's (losing the mouse movement of the
/// frames since).
struct Feel {
    view: crate::player_view::PlayerView,
    angles: (f32, f32),
    voice: crate::world_sounds::PlayerVoice,
    breath: crate::fluids::Breath,
    saw_shake: crate::circular_saw::SawShake,
    third_person: crate::third_person::ThirdPerson,
    grenade: super::grenade::Throwing,
    spawn_protection: f32,
    since_use: f32,
    death_message: f32,
    fx: usize,
    sounds: (usize, usize),
}

impl Feel {
    fn of(s: &PlaySession) -> Self {
        Self {
            view: s.view,
            angles: (s.camera.yaw(), s.camera.pitch()),
            voice: s.voice,
            breath: s.breath,
            saw_shake: s.saw_shake,
            third_person: s.third_person,
            grenade: s.grenade,
            spawn_protection: s.spawn_protection,
            since_use: s.since_use,
            death_message: s.death_message,
            fx: s.fx.len(),
            sounds: s.gameplay().world_sounds_pending(),
        }
    }

    fn restore(self, s: &mut PlaySession) {
        s.view = self.view;
        s.camera.set_view(self.angles.0, self.angles.1);
        s.voice = self.voice;
        s.breath = self.breath;
        s.saw_shake = self.saw_shake;
        s.third_person = self.third_person;
        s.grenade = self.grenade;
        s.spawn_protection = self.spawn_protection;
        s.since_use = self.since_use;
        s.death_message = self.death_message;
        s.fx.truncate(self.fx);
        s.gameplay_mut().truncate_world_sounds(self.sounds);
    }
}

fn reconcile_with(s: &mut PlaySession, pred: &mut Prediction, acked: u32, host: &PlayerNet) {
    let confirmed = (acked != 0)
        .then(|| pred.history.iter().find(|e| e.tick == acked).cloned())
        .flatten();
    let Some(stored) = confirmed else {
        // Nothing to compare with (before the first input, or the ring has moved on).
        if (s.walker.position - host.feet).length() > SNAP_DISTANCE {
            snap(
                s,
                pred,
                acked,
                host,
                (s.walker.position - host.feet).length(),
            );
        }
        return;
    };
    // The steps the host has seen, and the state before them.
    let base = pred.base.take();
    let steps: Vec<Predicted> = pred
        .history
        .iter()
        .filter(|e| e.tick <= acked)
        .cloned()
        .collect();
    while pred.history.front().is_some_and(|e| e.tick <= acked) {
        pred.history.pop_front();
    }
    pred.checks += 1;
    let error = position_error(stored.walker.position, host.feet);
    let velocity_error = (stored.walker.velocity - host.velocity).length();
    if error > SNAP_DISTANCE {
        snap(s, pred, acked, host, error);
        return;
    }
    if error <= POSITION_TOLERANCE && velocity_error <= VELOCITY_TOLERANCE {
        if sprints(&steps) {
            pred.walked = 0;
        }
        pred.base = Some(stored);
        return;
    }
    let drawn = s.walker.eye(&s.walk) + pred.offset;
    // T08-071: the stored steps were taken with puppet poses carried past the newest snapshot; now the
    // snapshots up to the acknowledged tick have arrived, so run them again with the exact poses and
    // judge that.
    if let Some(base) = base
        && steps.first().is_some_and(|f| f.tick == base.tick + 1)
        && steps.windows(2).all(|w| w[1].tick == w[0].tick + 1)
    {
        let run_again = |s: &mut PlaySession| {
            s.walker = base.walker.clone();
            s.grip = base.grip.clone();
            s.stand_at(base.tick);
            for e in &steps {
                replay_step(s, e.tick, &e.input, e.dt);
            }
            agrees(s, host)
        };
        if run_again(s) {
            pred.base = Some(Predicted {
                walker: s.walker.clone(),
                grip: s.grip.clone(),
                ..stored
            });
            for entry in &mut pred.history {
                replay_step(s, entry.tick, &entry.input, entry.dt);
                entry.walker = s.walker.clone();
                entry.grip = s.grip.clone();
            }
            keep_drawn_eye(s, pred, drawn);
            pred.resims += 1;
            return;
        }
        // T10-202: nothing on the wire says whether the host lets its players sprint, but where he puts a player who
        // holds the button does. Predicting a sprint that he does not allow would pull the player back with every
        // snapshot.
        if s.game_mode.rules().sprint_enabled() && sprints(&steps) {
            s.game_mode.rules_mut().set_sprint_enabled(false);
            pred.walked = if run_again(s) { pred.walked + 1 } else { 0 };
            if pred.walked < WALKS_NOT_SPRINTS {
                s.game_mode.rules_mut().set_sprint_enabled(true);
            } else {
                pred.walked = 0;
                tracing::info!("co-op: this host does not let its players sprint");
            }
        }
    }
    // Rewind to the host's state of the acknowledged tick and replay what it has not seen.
    let touch = s.touching(stored.walker.position, stored.walker.crouched());
    let position = rewind_position(stored.walker.position, host.feet);
    let mut walker = stored.walker;
    walker.position = position;
    walker.velocity = host.velocity;
    walker.grounded = host.grounded;
    s.walker = walker;
    s.grip = stored.grip.clone();
    s.stand_at(acked);
    pred.base = Some(Predicted {
        walker: s.walker.clone(),
        grip: stored.grip,
        ..stored
    });
    for entry in &mut pred.history {
        replay_step(s, entry.tick, &entry.input, entry.dt);
        entry.walker = s.walker.clone();
        entry.grip = s.grip.clone();
    }
    keep_drawn_eye(s, pred, drawn);
    if error <= POSITION_TOLERANCE {
        pred.velocity_fixes += 1;
    } else {
        pred.note_correction(error, false, touch);
    }
}

/// The host's word about the ride the local player drives (T08-167), as [`reconcile_with`] on foot. The snapshot has put
/// the ride where the host had it then, so it is put back in any case. The first word that he sits in one finds steps on
/// foot behind it: they are taken again in the ride, from where the host has it.
fn reconcile_ride(s: &mut PlaySession, pred: &mut Prediction, acked: u32, host: &PlayerNet) {
    let Some(ride) = s.own_ride() else {
        return;
    };
    let step = (acked != 0)
        .then(|| pred.history.iter().find(|e| e.tick == acked).cloned())
        .flatten();
    let up = step.as_ref().is_some_and(|e| e.input.movement[1] > 0);
    let after = step.and_then(|e| e.drive).filter(|d| d.is_of(ride));
    while pred.history.front().is_some_and(|e| e.tick <= acked) {
        pred.history.pop_front();
    }
    // A full ring has lost steps the host has not seen: what is left does not begin here.
    if pred.history.len() >= HISTORY {
        pred.history.clear();
    }
    pred.base = None;
    if let Some(after) = &after {
        pred.checks += 1;
        if s.ride_agrees(after, host) {
            s.put_own_ride(pred.offset);
            return;
        }
    }
    let error = after
        .as_ref()
        .map(|after| super::rides::ride_error(after, host));
    let drawn = s.own_ride_at().map(|at| at + pred.offset);
    s.ride_from_the_host(after, host, up);
    for entry in &mut pred.history {
        replay_step(s, entry.tick, &entry.input, entry.dt);
        entry.walker = s.walker.clone();
        entry.grip = s.grip.clone();
        entry.drive = s.own_ride_state();
    }
    pred.offset = drawn
        .zip(s.own_ride_at())
        .map(|(drawn, at)| drawn - at)
        .filter(|offset| offset.length() <= RIDE_SNAP_DISTANCE)
        .unwrap_or(Vec3::ZERO);
    s.put_own_ride(pred.offset);
    if let Some(error) = error {
        if error <= POSITION_TOLERANCE {
            pred.velocity_fixes += 1;
        } else {
            let touch = s.touching(host.feet, false);
            pred.note_correction(error, error > RIDE_SNAP_DISTANCE, touch);
        }
    }
}

/// After a replay: the camera is at the corrected eye, and the offset keeps the eye drawn where it was.
fn keep_drawn_eye(s: &mut PlaySession, pred: &mut Prediction, drawn: Vec3) {
    let eye = s.walker.eye(&s.walk);
    let offset = drawn - eye;
    pred.offset = if offset.length() > SNAP_DISTANCE {
        Vec3::ZERO
    } else {
        offset
    };
    s.camera.set_position(eye);
}

/// How far the stored prediction is from the host's feet, metres, **after** the snapshot's own rounding is
/// forgiven: the host's feet come in units of [`POSITION_UNIT`], so on each axis half a unit of difference is
/// no error at all.
pub(super) fn position_error(predicted: Vec3, host: Vec3) -> f32 {
    let slack = POSITION_UNIT * 0.5;
    let d = (predicted - host).abs();
    Vec3::new(
        (d.x - slack).max(0.0),
        (d.y - slack).max(0.0),
        (d.z - slack).max(0.0),
    )
    .length()
}

/// Where a corrected walker starts: the host's feet, except on the axes where the prediction is within the
/// rounding of them already (the rounded value would only add a shift that the host's real path does not have).
pub(super) fn rewind_position(predicted: Vec3, host: Vec3) -> Vec3 {
    let slack = POSITION_UNIT * 0.5;
    let pick = |p: f32, h: f32| if (p - h).abs() <= slack { p } else { h };
    Vec3::new(
        pick(predicted.x, host.x),
        pick(predicted.y, host.y),
        pick(predicted.z, host.z),
    )
}

/// Put the player where the host had him after its input `acked`, and run what the host has not seen yet from there.
/// Without those steps he would stand where the host had him a round trip ago: on a lift that goes faster than
/// [`SNAP_DISTANCE`] in a round trip that is far off again, so every snapshot put him back and he hung over the
/// lift, or fell under it, until it stopped (T07-100).
fn snap(s: &mut PlaySession, pred: &mut Prediction, acked: u32, host: &PlayerNet, error: f32) {
    let touch = s.touching(s.walker.position, s.walker.crouched());
    s.teleport(host.feet);
    s.walker.velocity = host.velocity;
    s.walker.grounded = host.grounded;
    s.mechanisms_for(acked, true);
    s.walker.find_floor(&s.physics, &s.walk, POSITION_UNIT);
    s.stand_at(acked);
    while pred.history.front().is_some_and(|e| e.tick <= acked) {
        pred.history.pop_front();
    }
    // A full ring has lost steps the host has not seen: what is left does not begin here.
    if pred.history.len() >= HISTORY {
        pred.history.clear();
    }
    for entry in &mut pred.history {
        replay_step(s, entry.tick, &entry.input, entry.dt);
        entry.walker = s.walker.clone();
        entry.grip = s.grip.clone();
    }
    s.camera.set_position(s.walker.eye(&s.walk));
    pred.base = None;
    pred.offset = Vec3::ZERO;
    pred.note_correction(error, true, touch);
}

/// How far over and under the feet of another player the lift he stands on is looked for, metres.
const LIFT_PROBE: f32 = 0.5;
/// Puppets farther than this from the local player are not moved for a predicted step, metres.
const BODY_REACH: f32 = 8.0;
/// Over how many host ticks the speed of a puppet is taken for the prediction.
const VELOCITY_SPAN_TICKS: u32 = 6;
/// How many host ticks past its newest snapshot a puppet is carried on for the prediction.
const MAX_CARRY_TICKS: u32 = 9;

/// A tick of a co-op game, seconds.
const TICK_SECONDS: f32 = 1.0 / 60.0;
/// The most ticks a step is taken to be away from the host's last word: no connection is that slow.
const WORD_REACH: i64 = 600;

impl PlaySession {
    /// How many ticks input `tick` of this client comes after the newest one the host's last snapshot had seen (before it: less
    /// than zero, for a step that is run again); `0` before the first.
    fn ticks_past_the_word(&self, tick: u32) -> f32 {
        let acked = self.replica.as_ref().map_or(0, |r| r.acked_input_tick);
        if acked == 0 {
            return 0.0;
        }
        (i64::from(tick) - i64::from(acked)).clamp(-WORD_REACH, WORD_REACH) as f32
    }

    /// The clock of what moves the view by itself (the swim wobble, the saw's shake), seconds: the time played, and on a client
    /// that of its own steps, for the host's comes only with the snapshots (T08-187).
    pub(super) fn view_time(&self) -> f64 {
        self.replica
            .as_ref()
            .map_or(f64::from(self.play_time), |r| r.view_clock)
    }

    /// T08-071: the host steps this seat against its puppets as they are when the input arrives, a
    /// round trip after the client's tick, while the replica draws them behind the newest snapshot.
    /// For the predicted step of client tick `tick` the puppets near the walker are put where the
    /// host will have them then (the snapshots' own motion carried on); returns where they stood.
    pub(super) fn place_bodies_for_prediction(&mut self, tick: u32) -> Vec<(EntityId, Vec3)> {
        let Some(r) = self.replica.as_ref() else {
            return Vec::new();
        };
        let ahead = tick.saturating_add(r.remote.lead_ticks);
        let here = self.walker.position;
        let w = &r.remote.puppets;
        // T08-167: the ride he drives is moved by his step itself.
        let own = self.own_ride();
        let poses: Vec<(u64, Vec3, bool)> = w
            .keys()
            .filter(|k| own.is_none_or(|own| self.gameplay.replica_local_id(*k) != own))
            .filter_map(|k| {
                let (newest, pose) = w.newest_with_tick(k)?;
                let (position, guess) = if ahead <= newest {
                    (w.placement(k, tick_time_us(ahead))?.position, false)
                } else {
                    // Past the newest snapshot: its position carried on at the speed of the last
                    // few snapshots (one pair's quantised steps would make a noisy speed).
                    let span = newest.min(VELOCITY_SPAN_TICKS);
                    let before = w.placement(k, tick_time_us(newest - span))?.position;
                    let per_tick = (pose.position - before) / span.max(1) as f32;
                    let carry = (ahead - newest).min(MAX_CARRY_TICKS) as f32;
                    (pose.position + per_tick * carry, true)
                };
                Some((k, position, guess))
            })
            .filter(|(_, p, _)| (*p - here).length() < BODY_REACH)
            .collect();
        let mut moved = Vec::new();
        for (id, position, guess) in poses {
            let id = EntityId::from_u64(id);
            if let Some(old) = self
                .gameplay_mut()
                .replica_set_puppet_pose(id, position, guess)
            {
                moved.push((id, old));
            }
        }
        moved
    }

    /// Put the doors and movers where the host will have them when it takes the step of client tick
    /// `tick` (T08-015), and the moving colliders with them. `near`: only if one near the walker moves.
    fn mechanisms_for(&mut self, tick: u32, near: bool) {
        let Some(gap) = self.replica.as_ref().and_then(|r| r.remote.clock_gap) else {
            return;
        };
        let at = (i64::from(tick) + gap) as f64;
        self.mechanisms_at(at, near.then_some(&[self.walker.position]));
        if !near && let Some(r) = self.replica.as_mut() {
            r.remote.mechanisms_at = Some(at);
        }
    }

    /// Whether anything moved.
    fn mechanisms_at(&mut self, host_tick: f64, near: Option<&[Vec3]>) -> bool {
        let moved = self.gameplay.replica_mechanisms_at(host_tick, near);
        if moved {
            self.gameplay.place_colliders(&mut self.physics);
        }
        moved
    }

    /// Back to the tick the local player was last predicted at, after a snapshot or a replay.
    pub(super) fn mechanisms_to_newest(&mut self) {
        let newest = self
            .replica
            .as_ref()
            .and_then(|r| r.predict.history.back())
            .map(|e| e.tick);
        if let Some(tick) = newest {
            self.mechanisms_for(tick, false);
        }
    }

    /// The walker was put back to the end of client tick `tick`: what he stood on then carries him from
    /// where it was then.
    fn stand_at(&mut self, tick: u32) {
        self.mechanisms_for(tick, true);
        let ground = self.walker.ground_collider();
        // In the air: the part he left, where it is now (T07-100).
        self.rider = if self.walker.grounded {
            self.gameplay.rider_on(ground)
        } else {
            self.rider.and_then(|on| self.gameplay.ride_again(on))
        };
        self.door_rider = self.gameplay.door_rider_on(ground, self.walker.position);
    }

    /// The other players and the puppets are drawn at the render time, the lifts later, with the local player: one
    /// who stands on a lift is drawn on it, not under or over it (T08-015, T08-088).
    fn keep_on_lifts(&mut self, players: &mut [(u8, PlayerPose)], puppets: &mut [(u64, BodyPose)]) {
        let Some((render, drawn)) = self.replica.as_ref().and_then(|r| {
            let t = r.remote.render_time_us? as f64 * f64::from(TICK_HZ) / 1.0e6;
            Some((t, r.remote.mechanisms_at?))
        }) else {
            return;
        };
        let mut standing: Vec<&mut Vec3> = Vec::new();
        for (_, pose) in players.iter_mut().filter(|(_, p)| p.grounded) {
            standing.push(&mut pose.feet);
        }
        // The matrix of a puppet goes with it below.
        let before: Vec<Vec3> = puppets.iter().map(|(_, p)| p.position).collect();
        standing.extend(puppets.iter_mut().map(|(_, p)| &mut p.position));
        let feet: Vec<Vec3> = standing.iter().map(|p| **p).collect();
        // Nothing near them moves.
        if feet.is_empty() || !self.mechanisms_at(render, Some(&feet)) {
            return;
        }
        let mut riding = Vec::new();
        for (i, feet) in feet.iter().enumerate() {
            let Some(ray) = Ray::new(*feet + Vec3::Y * LIFT_PROBE, Vec3::NEG_Y) else {
                continue;
            };
            let filter = QueryFilter {
                mask: Layers::PLATFORM,
                ..QueryFilter::default()
            };
            let ground = self.physics.raycast(&ray, 2.0 * LIFT_PROBE, &filter);
            if let Some(on) = self.gameplay.rider_on(ground.and_then(|h| h.collider)) {
                riding.push((i, on));
            }
        }
        self.mechanisms_at(drawn, None);
        for (i, on) in riding {
            if let Some((to, _)) = self.gameplay.carry_rider(on, feet[i]) {
                *standing[i] = to;
            }
        }
        for ((_, pose), before) in puppets.iter_mut().zip(before) {
            pose.translation += pose.position - before;
        }
    }

    /// Put back what [`Self::place_bodies_for_prediction`] moved.
    pub(super) fn restore_bodies(&mut self, moved: &[(EntityId, Vec3)]) {
        for (id, old) in moved {
            self.gameplay_mut().replica_set_puppet_position(*id, *old);
        }
    }

    /// What a walker standing at `feet` is against ([`Touch`], T08-150), for the log of the corrections.
    fn touching(&self, feet: Vec3, crouched: bool) -> Touch {
        let height = if crouched {
            crate::player_hull::PLAYER_HULL_CROUCH_HEIGHT
        } else {
            crate::player_hull::PLAYER_HULL_HEIGHT
        };
        if self
            .gameplay()
            .player_solids(feet)
            .iter()
            .any(|b| b.contact(feet, height).is_some_and(|c| c.gap < TOUCHING))
        {
            return Touch::Character;
        }
        if self
            .gameplay()
            .prop_obstacles(feet)
            .iter()
            .any(|p| p.side(feet, height).is_some_and(|(gap, _)| gap < TOUCHING))
        {
            return Touch::Prop;
        }
        if self.rider.is_some() || self.door_rider.is_some() {
            return Touch::Mover;
        }
        let local = self.replica.as_ref().map(|r| r.local);
        let near_player = self.replica_players().iter().any(|p| {
            Some(p.slot) != local
                && Vec3::new(p.feet.x - feet.x, 0.0, p.feet.z - feet.z).length() < TOUCHING_PLAYER
                && (p.feet.y - feet.y).abs() < height
        });
        if near_player {
            return Touch::Player;
        }
        Touch::Nothing
    }

    /// The host said the local player was hurt (T08-071): the position errors around it are the blow's.
    pub(super) fn note_hurt_for_prediction(&mut self) {
        if let Some(r) = self.replica.as_mut() {
            r.predict.note_hurt();
        }
    }

    /// What the prediction of the local player has done so far (all zero on a host).
    #[must_use]
    pub fn prediction_stats(&self) -> PredictionStats {
        self.replica
            .as_ref()
            .map(|r| r.predict.stats())
            .unwrap_or_default()
    }

    /// Where the local player is drawn: the predicted feet plus the correction of the view that is still
    /// fading ([`SMOOTH_TAU`]).
    #[must_use]
    pub fn visual_feet(&self) -> Vec3 {
        self.feet()
            + self
                .replica
                .as_ref()
                .map_or(Vec3::ZERO, |r| r.predict.offset)
    }

    /// The fire sequence the next shot of this client carries (T08-067): what its input states, so that the host stamps
    /// the missiles of that shot with it, and what the predicted missile of that shot is tagged with. `0` on a session that
    /// is not a replica (it means none); never `0` otherwise, the counter skips it.
    #[must_use]
    pub fn next_fire_seq(&self) -> u8 {
        self.replica.as_ref().map_or(0, |r| next_seq(r.shots))
    }

    /// Say which fire sequence the missiles the host's seat of this player makes next carry (T08-067); `0` for none.
    pub fn set_launch_shot(&mut self, shot: u8) {
        self.projectiles.set_launch_shot(shot);
    }

    /// How many missiles this client predicts and shows now (T08-067).
    #[must_use]
    pub fn predicted_missiles(&self) -> usize {
        self.projectiles.predicted_len()
    }

    /// Whether `slot` is the player of this machine ([`PlaySession::local_player`]).
    #[must_use]
    pub fn is_local(&self, slot: PlayerSlot) -> bool {
        slot == self.local
    }

    /// Whether the host's event of a weapon fired by `slot` is a duplicate of what this machine
    /// already played at the moment of the shot: true on a replica for its own slot.
    #[must_use]
    pub fn suppress_host_weapon_event(&self, slot: PlayerSlot) -> bool {
        self.replica.is_some() && self.is_local(slot)
    }

    /// The time the remote entities are drawn at, in the host clock ([`tick_time_us`]):
    /// `server_time - interpolation_delay`. Moves the other players and the puppets there at once.
    pub fn set_render_time_us(&mut self, time_us: u64) {
        if let Some(r) = self.replica.as_mut() {
            r.remote.render_time_us = Some(time_us);
        }
        self.place_remote();
    }

    /// How each remote puppet is drawn at the render time `at` (host clock, microseconds), by the host's id: how its
    /// track is read, where it is drawn, and the host times of its newest two snapshots (a diagnostic of the co-op
    /// tools, which do not draw).
    #[must_use]
    pub fn remote_puppet_probe(&self, at: u64) -> Vec<RemoteProbe> {
        let Some(r) = self.replica.as_ref() else {
            return Vec::new();
        };
        r.remote
            .puppets
            .keys()
            .map(|key| {
                let (kind, times) = r.remote.puppets.probe(key, at);
                RemoteProbe {
                    key,
                    kind,
                    render_us: at,
                    newest_us: times.map_or(0, |t| t.0),
                    before_us: times.and_then(|t| t.1),
                    drawn: r.remote.puppets.placement(key, at).map(|p| p.position),
                    newest_at: r.remote.puppets.newest(key).map(|p| p.position),
                }
            })
            .collect()
    }

    /// Where each other player is drawn at the render time `at`, by seat (feet; a diagnostic of the co-op tools).
    #[must_use]
    pub fn remote_player_probe(&self, at: u64) -> Vec<(u8, Vec3)> {
        let Some(r) = self.replica.as_ref() else {
            return Vec::new();
        };
        r.remote
            .players
            .keys()
            .filter_map(|k| Some((k, r.remote.players.placement(k, at)?.feet)))
            .collect()
    }

    /// Go back to showing the newest snapshot ([`PlaySession::set_render_time_us`] undone).
    pub fn clear_render_time(&mut self) {
        if let Some(r) = self.replica.as_mut() {
            r.remote.render_time_us = None;
        }
    }

    /// Feed the interpolators the remote entities of a snapshot of host tick `tick`.
    ///
    /// In a partial `world` the puppets listed are only those the host chose to send (T08-051); the others
    /// stay, and only the ids it says are destroyed are forgotten.
    pub(super) fn remote_push(
        &mut self,
        tick: u32,
        players: &[PlayerNet],
        puppets: &[PuppetRef],
        world: &WorldNet,
        still: &[PuppetRef],
    ) {
        let Some(r) = self.replica.as_mut() else {
            return;
        };
        let local = r.local;
        let w = &mut r.remote;
        // (An id is of one kind only: what has no track in one of them is passed over.)
        let still: Vec<(u64, BodyPose, bool)> = still
            .iter()
            .map(|p| {
                let near = |of: &PlayerNet| of.feet.distance(p.position) < AT_ONCE_M;
                let pose = BodyPose::of(p.position, &p.transform);
                (p.id.to_u64(), pose, players.iter().any(near))
            })
            .collect();
        for kind in [&mut w.puppets, &mut w.props, &mut w.items] {
            kind.push_still(tick, &still);
        }
        let others: Vec<(u8, PlayerPose)> = players
            .iter()
            .filter(|p| p.slot != local)
            .map(|p| (p.slot.0, PlayerPose::of(p)))
            .collect();
        w.players.push_all(tick, &others);
        let bodies: Vec<(u64, BodyPose)> = puppets
            .iter()
            .map(|p| (p.id.to_u64(), BodyPose::of(p.position, &p.transform)))
            .collect();
        let destroyed: Vec<u64> = world.destroyed.iter().map(|id| id.to_u64()).collect();
        if world.partial {
            w.puppets.push_some(tick, &bodies, &destroyed);
        } else {
            w.puppets.push_all(tick, &bodies);
        }
        let placed = |bodies: &[BodyNet]| -> Vec<(u64, BodyPose)> {
            bodies
                .iter()
                .map(|p| (p.id.to_u64(), BodyPose::of(p.position, &p.transform)))
                .collect()
        };
        // T08-015: a prop that no snapshot lists any more has not moved, nor has an item (T08-088).
        w.props.push_some(tick, &placed(&world.props), &[]);
        w.items.push_some(tick, &placed(&world.items), &destroyed);
    }

    /// The local player was put somewhere else: what was predicted before means nothing (T08-091).
    pub(super) fn forget_predictions(&mut self) {
        let local = self.active;
        if let Some(r) = self.replica.as_mut().filter(|r| r.local == local) {
            r.predict.history.clear();
            r.predict.base = None;
            r.predict.offset = Vec3::ZERO;
        }
    }

    /// Put the remote players and the puppets where the interpolators say they are at the render
    /// time (or at the newest snapshot without one).
    pub(super) fn place_remote(&mut self) {
        let Some(r) = self.replica.as_ref() else {
            return;
        };
        let at = r.remote.render_time_us;
        let local = r.local;
        let mut players: Vec<(u8, PlayerPose)> = r
            .remote
            .players
            .keys()
            .filter_map(|k| {
                let pose = at.map_or_else(
                    || r.remote.players.newest(k),
                    |t| r.remote.players.placement(k, t),
                )?;
                Some((k, pose))
            })
            .collect();
        let mut bodies: Vec<(u64, BodyPose)> = at
            .map(|t| {
                r.remote
                    .puppets
                    .keys()
                    .filter_map(|k| Some((k, r.remote.puppets.placement(k, t)?)))
                    .collect()
            })
            .unwrap_or_default();
        // T08-015: never past the newest pose: a prop or an item that lies still is not listed again.
        let loose = |w: &RemoteInterpolator<u64, BodyPose>| -> Vec<(u64, Mat4)> {
            let Some(t) = at else {
                return Vec::new();
            };
            w.keys()
                .filter_map(|k| {
                    let (newest, last) = w.newest_with_tick(k)?;
                    let pose = if t >= tick_time_us(newest) {
                        last
                    } else {
                        w.placement(k, t)?
                    };
                    Some((k, pose.transform()))
                })
                .collect()
        };
        let (props, items) = (loose(&r.remote.props), loose(&r.remote.items));
        for (id, transform) in props {
            self.gameplay_mut()
                .replica_show_prop(EntityId::from_u64(id), transform);
        }
        for (id, transform) in items {
            self.gameplay_mut()
                .replica_show_item(EntityId::from_u64(id), transform);
        }
        self.keep_on_lifts(&mut players, &mut bodies);
        if let (Some(r), Some(at)) = (self.replica.as_mut(), at) {
            r.remote.ease_puppets(&mut bodies, at);
        }
        // T08-167: the ride the local player drives is where his own steps put it, not where the host had it.
        let own = self.own_ride();
        for (id, pose) in bodies {
            if own.is_some_and(|own| self.gameplay.replica_local_id(id) == own) {
                continue;
            }
            self.gameplay_mut().replica_place_puppet(
                EntityId::from_u64(id),
                pose.position,
                pose.transform(),
            );
        }
        self.gameplay_mut().replica_roll_balls();
        let Some(r) = self.replica.as_mut() else {
            return;
        };
        let now = at.unwrap_or_else(|| tick_time_us(r.last_tick));
        let mut known = std::mem::take(&mut r.remote.bodies);
        known.retain(|k, _| players.iter().any(|(slot, _)| slot == k));
        for (slot, pose) in players {
            let body = known.entry(slot).or_default();
            let slot = PlayerSlot(slot);
            if slot == local {
                continue;
            }
            self.as_player(slot, |s| {
                // T08-091: one in a ride is where the ride is.
                if s.in_ride() {
                    s.camera.set_view(pose.yaw, pose.pitch);
                    s.follow_the_ride();
                    return;
                }
                s.teleport(pose.feet);
                s.walker.velocity = pose.velocity;
                s.walker.grounded = pose.grounded;
                // T08-173: crouched, swimming or in the air as on the host, for his model, his name and his steps.
                let held = s
                    .gameplay
                    .fluid_at(pose.feet, crate::player_hull::PLAYER_HULL_HEIGHT)
                    .and_then(|c| {
                        let ratio = c.ratio(pose.feet.y, s.walk.radius, s.walk.fluid_height);
                        s.walk.held_pose(ratio, c.density)
                    });
                s.third_person.air_time = body.go_on(now, pose.grounded, held);
                s.walker.show_as(pose.crouched, body.pose);
                let wanted = s.walker.eye(&s.walk).y - pose.feet.y;
                let eye = pose.feet + Vec3::Y * body.eye_towards(now, wanted);
                s.camera.set_view(pose.yaw, pose.pitch);
                s.camera.set_position(eye);
            });
        }
        if let Some(r) = self.replica.as_mut() {
            r.remote.bodies = known;
        }
    }
}

/// How one remote puppet is drawn ([`PlaySession::remote_puppet_probe`]).
#[derive(Clone, Debug)]
pub struct RemoteProbe {
    /// The puppet's id on the host.
    pub key: u64,
    /// How the track is read at the render time.
    pub kind: &'static str,
    /// The render time, host clock, microseconds.
    pub render_us: u64,
    /// The host time of the newest snapshot of the puppet.
    pub newest_us: u64,
    /// The host time of the one before it.
    pub before_us: Option<u64>,
    /// Where the puppet is drawn at the render time (what a player's screen shows).
    pub drawn: Option<Vec3>,
    /// Where its newest snapshot put it.
    pub newest_at: Option<Vec3>,
}

/// A puppet of a snapshot, as far as the interpolation needs it.
pub(super) struct PuppetRef {
    pub(super) id: EntityId,
    pub(super) position: Vec3,
    pub(super) transform: Mat4,
}

// ---- the others --------------------------------------------------------------------------------

/// A pose that can be shown between two snapshots.
pub trait Placement: Interpolate {
    /// How far apart two poses are, metres (to tell a teleport from a run).
    fn distance(&self, other: &Self) -> f32;
}

/// One entity's snapshots.
#[derive(Debug)]
struct Track<P: Placement> {
    buffer: SnapshotBuffer<P>,
    newest: Option<(u32, P)>,
    /// The newest is of a snapshot that had nothing new of it (T08-170).
    still: bool,
}

/// Renders remote entities between the two snapshots around a render time (generic over the
/// replicated placement `P`), with at most [`MAX_EXTRAPOLATION_US`] of guessing when the
/// snapshots are late. Entities that a snapshot no longer lists are forgotten.
#[derive(Debug)]
pub struct RemoteInterpolator<K: Ord + Copy, P: Placement> {
    tracks: BTreeMap<K, Track<P>>,
}

impl<K: Ord + Copy, P: Placement> Default for RemoteInterpolator<K, P> {
    fn default() -> Self {
        Self {
            tracks: BTreeMap::new(),
        }
    }
}

impl<K: Ord + Copy, P: Placement> RemoteInterpolator<K, P> {
    /// The entities that have a track.
    pub fn keys(&self) -> impl Iterator<Item = K> + '_ {
        self.tracks.keys().copied()
    }

    /// The snapshot of host tick `tick`: the whole list of entities that exist in it.
    pub fn push_all(&mut self, tick: u32, entities: &[(K, P)]) {
        self.push_poses(tick, entities);
        // What this snapshot does not list is gone (unless the snapshot is an old one).
        let keep: BTreeSet<K> = entities.iter().map(|(k, _)| *k).collect();
        self.tracks.retain(|k, t| {
            keep.contains(k) || t.newest.as_ref().is_some_and(|(newest, _)| *newest > tick)
        });
    }

    /// A partial snapshot of host tick `tick` (T08-051): the entities it lists get a new pose, the
    /// others keep their track, and only `removed` are forgotten.
    pub fn push_some(&mut self, tick: u32, entities: &[(K, P)], removed: &[K]) {
        self.push_poses(tick, entities);
        if !removed.is_empty() {
            self.tracks.retain(|k, _| !removed.contains(k));
        }
    }

    /// T08-170: the entities that the snapshot of host tick `tick` has nothing new of, with what the host last said of them. One
    /// whose news always come at once (`true`) stands there since: silence of it is no lost snapshot, and it is not carried on
    /// past its place. One that the host may have put off stands when nothing came for 12 ticks.
    pub fn push_still(&mut self, tick: u32, entities: &[(K, P, bool)]) {
        let time = tick_time_us(tick);
        for (key, pose, at_once) in entities {
            let Some(track) = self.tracks.get_mut(key) else {
                continue;
            };
            let Some((newest, last)) = track.newest.as_ref() else {
                continue;
            };
            if tick <= *newest || last.distance(pose) > TELEPORT_DISTANCE {
                continue;
            }
            if track.still {
                // It stands on: its last word is of now.
                track.buffer.forget(u64::from(*newest));
            } else if !at_once && tick - *newest < PUT_OFF_TICKS {
                continue;
            }
            (track.buffer).push(
                u64::from(tick),
                time,
                pose.clone(),
                SnapshotFlags::default(),
            );
            track.newest = Some((tick, pose.clone()));
            track.still = true;
        }
    }

    fn push_poses(&mut self, tick: u32, entities: &[(K, P)]) {
        let time = tick_time_us(tick);
        for (key, pose) in entities {
            // A host that names new entities without end does not grow this without end.
            if self.tracks.len() >= MAX_TRACKS && !self.tracks.contains_key(key) {
                continue;
            }
            let track = self.tracks.entry(*key).or_insert_with(|| Track {
                buffer: SnapshotBuffer::new(SnapshotConfig {
                    capacity: 32,
                    max_extrapolation_us: MAX_EXTRAPOLATION_US,
                }),
                newest: None,
                still: false,
            });
            if track.newest.as_ref().is_some_and(|(t, _)| tick <= *t) {
                continue;
            }
            let teleport = track
                .newest
                .as_ref()
                .is_some_and(|(_, last)| last.distance(pose) > TELEPORT_DISTANCE);
            track.buffer.push(
                u64::from(tick),
                time,
                pose.clone(),
                SnapshotFlags { teleport },
            );
            track.newest = Some((tick, pose.clone()));
            track.still = false;
        }
    }

    /// What to draw of `key` at host-clock time `render_time_us`, and how it was found.
    pub fn sample(&self, key: K, render_time_us: u64) -> Sample<P> {
        self.tracks
            .get(&key)
            .map_or(Sample::Gone, |t| t.buffer.sample(render_time_us))
    }

    /// The pose of `key` at the render time; stale or held poses count, `None` only when the
    /// entity is unknown.
    pub fn placement(&self, key: K, render_time_us: u64) -> Option<P> {
        match self.sample(key, render_time_us) {
            Sample::Gone => None,
            Sample::Held(p)
            | Sample::Interpolated(p)
            | Sample::Extrapolated(p)
            | Sample::Stale(p) => Some(p),
        }
    }

    /// How `key` is found at `render_time_us`, and the host times of its newest two snapshots (a diagnostic of the
    /// co-op tools: the word is `interpolated`, `extrapolated`, `stale`, `held` or `gone`).
    #[must_use]
    pub fn probe(&self, key: K, render_time_us: u64) -> (&'static str, Option<(u64, Option<u64>)>) {
        let kind = match self.sample(key, render_time_us) {
            Sample::Gone => "gone",
            Sample::Held(_) => "held",
            Sample::Interpolated(_) => "interpolated",
            Sample::Extrapolated(_) => "extrapolated",
            Sample::Stale(_) => "stale",
        };
        (
            kind,
            self.tracks
                .get(&key)
                .and_then(|t| t.buffer.newest_times_us()),
        )
    }

    /// The newest snapshot's tick and pose of `key`.
    pub fn newest_with_tick(&self, key: K) -> Option<(u32, P)> {
        self.tracks.get(&key)?.newest.clone()
    }

    /// The newest snapshot's pose of `key`.
    pub fn newest(&self, key: K) -> Option<P> {
        self.tracks
            .get(&key)?
            .newest
            .as_ref()
            .map(|(_, p)| p.clone())
    }
}

impl RemoteWorld {
    /// T08-123: move the puppets of this frame (`bodies`, at render time `at`) by their ease ([`Ease`]).
    fn ease_puppets(&mut self, bodies: &mut [(u64, BodyPose)], at: u64) {
        let dt = match self.ease_time_us.replace(at) {
            Some(before) if at > before => (at - before) as f32 / 1.0e6,
            Some(_) => {
                // The same frame again (or the clock went back): the eases stand as they are.
                for (id, pose) in bodies.iter_mut() {
                    if let Some(e) = self.ease.get(id) {
                        pose.shift(e.offset);
                    }
                }
                return;
            }
            None => 0.0,
        };
        // The eases of this frame's puppets, taken over from the last frame's: one that is gone is dropped (n log n).
        let mut now = BTreeMap::new();
        for (id, pose) in bodies.iter_mut() {
            let mut ease = self
                .ease
                .remove(id)
                .unwrap_or_else(|| Ease::new(pose.position));
            let offset = ease.next(pose.position, dt);
            pose.shift(offset);
            now.insert(*id, ease);
        }
        self.ease = now;
    }
}

/// One remote puppet's visual ease (T08-123): where it was truly a frame ago and how fast it moved, and how far its drawn
/// place still is from the true one.
#[derive(Clone, Copy, Debug)]
pub struct Ease {
    true_at: Vec3,
    /// The velocity of the last frame, and of the run (the last frame that was not a surprise), metres per second.
    true_velocity: Vec3,
    run_velocity: Vec3,
    /// Whether a frame has gone by since the puppet was first seen (before that there is no velocity to compare with).
    seen: bool,
    offset: Vec3,
}

impl Ease {
    /// A puppet seen for the first time at `at`.
    #[must_use]
    pub fn new(at: Vec3) -> Self {
        Self {
            true_at: at,
            true_velocity: Vec3::ZERO,
            run_velocity: Vec3::ZERO,
            seen: false,
            offset: Vec3::ZERO,
        }
    }

    /// The puppet is truly at `at` now, `dt` seconds after the last call: how far its drawn place is from it (add this
    /// to the true place). A step that its run does not predict (what it did in `dt` seconds at the speed of the frames
    /// before: a frame that took longer, because the machine hitched, makes a longer step and is no surprise) is spread
    /// over the next frames; one of [`TELEPORT_DISTANCE`] or more is a teleport and is not eased. With no time passed
    /// nothing changes.
    pub fn next(&mut self, at: Vec3, dt: f32) -> Vec3 {
        if dt.is_nan() || dt <= 0.0 {
            return self.offset;
        }
        let step = at - self.true_at;
        let velocity = step / dt;
        self.offset *= (-dt / EASE_TAU).exp();
        // A step is a surprise when it is not like what the last frame's speed nor the run's speed makes in `dt` (one that
        // jumps and is then back to its run is a jump; one that is fast, or that starts to be, is not): the difference to
        // the run is slid away.
        if step.length() > TELEPORT_DISTANCE || !step.is_finite() {
            self.offset = Vec3::ZERO;
            self.run_velocity = Vec3::ZERO;
            self.true_velocity = Vec3::ZERO;
        } else {
            let surprise = step - self.run_velocity * dt;
            if self.seen
                && surprise.length() > EASE_STEP
                && (step - self.true_velocity * dt).length() > EASE_STEP
            {
                self.offset -= surprise;
                self.true_velocity = velocity;
            } else {
                self.run_velocity = velocity;
                self.true_velocity = velocity;
            }
            self.seen = true;
        }
        self.true_at = at;
        self.offset
    }
}

/// What a replica keeps of remote entities.
#[derive(Debug, Default)]
pub struct RemoteWorld {
    pub(super) players: RemoteInterpolator<u8, PlayerPose>,
    pub(super) puppets: RemoteInterpolator<u64, BodyPose>,
    pub(super) props: RemoteInterpolator<u64, BodyPose>,
    pub(super) items: RemoteInterpolator<u64, BodyPose>,
    pub(super) render_time_us: Option<u64>,
    /// T08-173: what is told of the players' bodies by time.
    bodies: BTreeMap<u8, RemoteBody>,
    /// T08-123: the visual ease of each puppet, and the render time of the frame before.
    pub(super) ease: BTreeMap<u64, Ease>,
    pub(super) ease_time_us: Option<u64>,
    /// The host's tick minus the client's tick of the same step (T08-015); `None` before the first
    /// acknowledged input.
    pub(super) clock_gap: Option<i64>,
    /// The host tick the doors and movers are drawn at.
    mechanisms_at: Option<f64>,
    /// How many host ticks an input waits between the client's tick and the host's step
    /// (newest snapshot's tick minus the input tick it acknowledges, T08-071).
    pub(super) lead_ticks: u32,
}

impl RemoteWorld {
    /// The newest snapshot's tick and transform of the host's puppet `key`.
    pub(super) fn newest_puppet(&self, key: u64) -> Option<(u32, Mat4)> {
        let (tick, pose) = self.puppets.newest_with_tick(key)?;
        Some((tick, pose.transform()))
    }

    /// How fast the host's puppet `key` went over its last few snapshots, metres per second.
    pub(super) fn puppet_speed(&self, key: u64) -> Option<Vec3> {
        let (newest, pose) = self.puppets.newest_with_tick(key)?;
        let span = newest.min(VELOCITY_SPAN_TICKS);
        let before = self.puppets.placement(key, tick_time_us(newest - span))?;
        let way = pose.position - before.position;
        Some(way * (TICK_HZ as f32 / span.max(1) as f32))
    }
}

fn lerp_f(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn ppm(f: u32) -> f32 {
    f as f32 / 1_000_000.0
}

fn extrapolate_vec(now: Vec3, previous: Vec3, span_us: u64, ahead_us: u64) -> Vec3 {
    if span_us == 0 {
        return now;
    }
    now + (now - previous) * (ahead_us as f32 / span_us as f32)
}

/// A remote player as drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerPose {
    /// Feet.
    pub feet: Vec3,
    /// View yaw, radians.
    pub yaw: f32,
    /// View pitch, radians.
    pub pitch: f32,
    /// Body velocity.
    pub velocity: Vec3,
    /// On the ground.
    pub grounded: bool,
    /// Crouched.
    pub crouched: bool,
}

impl PlayerPose {
    fn of(p: &PlayerNet) -> Self {
        Self {
            feet: p.feet,
            yaw: p.yaw,
            pitch: p.pitch,
            velocity: p.velocity,
            grounded: p.grounded,
            crouched: p.crouched,
        }
    }
}

/// How fast the eyes of a remote player go to the height of a new pose, metres per second (his own machine takes
/// [`ss2_physics::controller::EYE_BLEND`] seconds for it).
const REMOTE_EYE_SPEED: f32 = 6.0;

/// What the snapshots do not say of a remote player's body and this machine tells by its time (T08-173): how long it is
/// off the ground, and the water's hold on it, by the walker's own rules.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RemoteBody {
    /// When it was last placed, stood on the ground and was held by the water, host clock.
    seen_us: u64,
    ground_us: Option<u64>,
    water_us: u64,
    pose: WaterPose,
    /// The height of the eyes above the feet.
    eye: Option<f32>,
}

impl RemoteBody {
    /// The time is `now_us`, the body is `grounded` or not and the water holds it in the pose `held`: how long it has
    /// been in the air, seconds.
    fn go_on(&mut self, now_us: u64, grounded: bool, held: Option<WaterPose>) -> f32 {
        let since = |at: u64| now_us.saturating_sub(at) as f32 / 1.0e6;
        let left = *self.ground_us.get_or_insert(now_us);
        if grounded {
            self.ground_us = Some(now_us);
        }
        if let Some(pose) = held {
            self.water_us = now_us;
            self.pose = pose;
        } else if grounded || since(self.water_us) >= POSE_HOLD {
            self.pose = WaterPose::Land;
        }
        if grounded { 0.0 } else { since(left) }
    }

    /// The eyes' height on their way to `wanted` at `now_us`.
    fn eye_towards(&mut self, now_us: u64, wanted: f32) -> f32 {
        let most = now_us.saturating_sub(self.seen_us) as f32 / 1.0e6 * REMOTE_EYE_SPEED;
        let eye = self.eye.unwrap_or(wanted);
        let eye = eye + (wanted - eye).clamp(-most, most);
        (self.seen_us, self.eye) = (now_us, Some(eye));
        eye
    }
}

fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut d = (b - a) % tau;
    if d > std::f32::consts::PI {
        d -= tau;
    } else if d < -std::f32::consts::PI {
        d += tau;
    }
    a + d * t
}

impl Interpolate for PlayerPose {
    fn lerp(&self, to: &Self, fraction_ppm: u32) -> Self {
        let t = ppm(fraction_ppm);
        Self {
            feet: self.feet.lerp(to.feet, t),
            yaw: lerp_angle(self.yaw, to.yaw, t),
            pitch: lerp_f(self.pitch, to.pitch, t),
            velocity: self.velocity.lerp(to.velocity, t),
            grounded: if t < 0.5 { self.grounded } else { to.grounded },
            crouched: if t < 0.5 { self.crouched } else { to.crouched },
        }
    }

    fn extrapolate(&self, previous: &Self, span_us: u64, ahead_us: u64) -> Option<Self> {
        Some(Self {
            feet: extrapolate_vec(self.feet, previous.feet, span_us, ahead_us),
            ..*self
        })
    }
}

impl Placement for PlayerPose {
    fn distance(&self, other: &Self) -> f32 {
        (self.feet - other.feet).length()
    }
}

/// A puppet (or any placed thing) as drawn: where it stands and its model matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyPose {
    /// Where it stands.
    pub position: Vec3,
    /// Matrix translation.
    pub translation: Vec3,
    /// Matrix rotation.
    pub rotation: Quat,
    /// Matrix scale.
    pub scale: Vec3,
}

impl BodyPose {
    /// The pose of a body at `position` with model matrix `transform`.
    #[must_use]
    pub fn of(position: Vec3, transform: &Mat4) -> Self {
        let (scale, rotation, translation) = transform.to_scale_rotation_translation();
        Self {
            position,
            translation,
            rotation,
            scale,
        }
    }

    /// The model matrix.
    #[must_use]
    pub fn transform(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

impl Interpolate for BodyPose {
    fn lerp(&self, to: &Self, fraction_ppm: u32) -> Self {
        let t = ppm(fraction_ppm);
        Self {
            position: self.position.lerp(to.position, t),
            translation: self.translation.lerp(to.translation, t),
            rotation: self.rotation.slerp(to.rotation, t),
            scale: self.scale.lerp(to.scale, t),
        }
    }

    fn extrapolate(&self, previous: &Self, span_us: u64, ahead_us: u64) -> Option<Self> {
        Some(Self {
            position: extrapolate_vec(self.position, previous.position, span_us, ahead_us),
            translation: extrapolate_vec(self.translation, previous.translation, span_us, ahead_us),
            ..*self
        })
    }
}

impl BodyPose {
    /// The same pose, `by` further on.
    fn shift(&mut self, by: Vec3) {
        self.position += by;
        self.translation += by;
    }
}

impl Placement for BodyPose {
    fn distance(&self, other: &Self) -> f32 {
        (self.position - other.position).length()
    }
}

// ---- the host's rewound world ------------------------------------------------------------------

/// The last [`LAG_HISTORY`] host ticks of the target colliders.
#[derive(Debug, Default)]
pub struct LagHistory {
    ring: VecDeque<(u32, Past)>,
    /// T09-786: where the solid projectiles in flight were at each of those ticks.
    missile_ring: VecDeque<(u32, Vec<(ProjectileId, Vec3)>)>,
    /// The projectiles as the shooter of the shot being judged saw them (inside
    /// [`PlaySession::with_rewound_world`]).
    view: Option<Vec<(ProjectileId, Vec3)>>,
    /// T08-010b, inside the same: how far each character, door and prop is from where it is now.
    moved: BTreeMap<ColliderId, Vec3>,
}

/// The entry of `ring` a shot that looked at host tick `view_tick` is judged against, seen from `now`
/// (see [`LagHistory::at`]).
fn entry_for<T>(ring: &VecDeque<(u32, T)>, now: u32, view_tick: u32) -> Option<&T> {
    if view_tick == 0 || view_tick >= now {
        return None;
    }
    let wanted = view_tick.max(now.saturating_sub(MAX_REWIND_TICKS));
    let i = ring.partition_point(|(t, _)| *t <= wanted);
    let entry = if i == 0 {
        ring.front()
    } else {
        ring.get(i - 1)
    };
    entry.map(|(_, c)| c)
}

impl LagHistory {
    fn record(&mut self, tick: u32, colliders: Past) {
        self.ring.push_back((tick, colliders));
        while self.ring.len() > LAG_HISTORY {
            self.ring.pop_front();
        }
    }

    /// The colliders as of host tick `view_tick`, seen from `now`: `None` when the shot is to be
    /// judged now (`view_tick` is `0`, in the future, or `now`). A tick further back than
    /// [`MAX_REWIND_TICKS`] is taken as that limit; one older than the history, as its oldest entry.
    #[must_use]
    pub fn at(&self, now: u32, view_tick: u32) -> Option<&Past> {
        entry_for(&self.ring, now, view_tick)
    }

    /// T09-786: keep where the solid projectiles in flight are at host tick `tick`.
    fn record_missiles(&mut self, tick: u32, missiles: Vec<(ProjectileId, Vec3)>) {
        self.missile_ring.push_back((tick, missiles));
        while self.missile_ring.len() > LAG_HISTORY {
            self.missile_ring.pop_front();
        }
    }

    /// T09-786: inside [`PlaySession::with_rewound_world`] the projectiles a shot may shoot down stand where its
    /// shooter saw them, and one that did not exist yet at that tick is not there; outside it nothing changes.
    pub(super) fn missiles_as_seen(&self, missiles: &mut Vec<crate::shot_down::Missile>) {
        let Some(view) = &self.view else {
            return;
        };
        missiles.retain_mut(|m| match view.iter().find(|(id, _)| *id == m.id) {
            Some((_, at)) => {
                m.at = *at;
                true
            }
            None => false,
        });
    }

    /// T08-010b: from where the owner of `collider` is now to where the shooter of the shot being judged saw it;
    /// zero outside [`PlaySession::with_rewound_world`].
    pub(super) fn seen_from_now(&self, collider: ColliderId) -> Vec3 {
        self.moved.get(&collider).copied().unwrap_or(Vec3::ZERO)
    }

    /// The projectiles as they were at host tick `view_tick`, seen from `now` (as [`Self::at`]).
    fn missiles_at(&self, now: u32, view_tick: u32) -> Option<&[(ProjectileId, Vec3)]> {
        entry_for(&self.missile_ring, now, view_tick).map(Vec::as_slice)
    }
}

impl PlaySession {
    /// The host tick of the last [`PlaySession::step_seats`]: the one the app stamps its snapshots with
    /// ([`crate::coop::CoopHost::set_host_tick`]; a session nobody tells counts its own steps from zero).
    #[must_use]
    pub fn net_tick(&self) -> u32 {
        self.net_tick
    }

    /// T12-027: the coming step is host tick `tick`. The connection counts on over the levels, each of which is a
    /// session of its own.
    pub(super) fn set_net_tick(&mut self, tick: u32) {
        self.net_tick = tick.wrapping_sub(1);
    }

    /// Count a host tick and keep the targets' positions of it (only in a team: a lone player
    /// has nobody to be late).
    pub(super) fn record_lag_tick(&mut self) {
        self.net_tick = self.net_tick.wrapping_add(1);
        if self.is_coop() {
            // What the collision world holds of the lifts and the scenery is not placed again.
            let mut parts = self.physics.moving().assemblies();
            self.gameplay.place_parts(&mut parts);
            let past = Past::new(self.gameplay.loose_colliders(), &parts);
            self.lag_history.record(self.net_tick, past);
            let missiles = self
                .projectiles
                .solid_in_flight()
                .into_iter()
                .map(|(m, _)| (m.id, m.at))
                .collect();
            self.lag_history.record_missiles(self.net_tick, missiles);
        }
    }

    /// The target colliders as they were at host tick `view_tick` (see [`LagHistory::at`]); `None`
    /// when the shot is judged against the live world.
    #[must_use]
    pub fn rewound_puppet_positions(&self, view_tick: u32) -> Option<Vec<DynamicCollider>> {
        self.lag_history
            .at(self.net_tick, view_tick)
            .map(|past| past.colliders().copied().collect())
    }

    /// Run `f` (a remote player's weapon firing: [`PlaySession::fire_weapon_shot_from`], a
    /// projectile launch) with the targets where they stood at host tick `view_tick`. Static
    /// geometry is the live one: nothing is hit through a wall that exists now. Targets that no
    /// longer exist are not hit.
    ///
    /// T08-010b: the whole of the session's collision world is of that tick meanwhile, for the exact line of a
    /// pellet, the saw, the beam and the view ray ask it; the auto-aim, which goes by the puppets themselves,
    /// takes how far each has gone since from the lag history.
    pub fn with_rewound_world<R>(&mut self, view_tick: u32, f: impl FnOnce(&mut Self) -> R) -> R {
        let then = self.lag_history.at(self.net_tick, view_tick).map(|then| {
            // The first collider of each: a body may have several.
            let mut now = BTreeMap::new();
            for c in self.gameplay.loose_colliders() {
                now.entry(c.id).or_insert(c.position);
            }
            // The scenery that is there now, in whatever phase, and the lifts.
            let (mut ids, mut parts) = (BTreeSet::new(), BTreeSet::new());
            for part in self.gameplay.part_assemblies() {
                parts.insert(part.index);
                ids.extend(part.id);
            }
            let there = |id| now.contains_key(&id) || ids.contains(&id);
            let then = then.only(
                |c| there(c.id),
                |part| part.id.map_or(parts.contains(&part.index), there),
            );
            let mut moved = BTreeMap::new();
            for c in then.loose() {
                if let Some(at) = now.remove(&c.id) {
                    moved.insert(c.id, c.position - at);
                }
            }
            (then, moved)
        });
        let live = then.map(|(then, moved)| {
            let live = std::mem::replace(self.physics.moving_mut(), then.moving());
            self.rewound = Some(then);
            self.lag_history.moved = moved;
            live
        });
        self.lag_history.view = self
            .lag_history
            .missiles_at(self.net_tick, view_tick)
            .map(<[_]>::to_vec);
        // T08-066: a missile launched now is judged against the targets of this lag for a while.
        let lag = if self.rewound.is_some() {
            let wanted = view_tick.max(self.net_tick.saturating_sub(MAX_REWIND_TICKS));
            u8::try_from(self.net_tick - wanted).unwrap_or(0)
        } else {
            0
        };
        self.projectiles.set_launch_lag(lag);
        let out = f(self);
        self.projectiles.set_launch_lag(0);
        self.rewound = None;
        if let Some(live) = live {
            *self.physics.moving_mut() = live;
            self.gameplay.place_colliders(&mut self.physics);
        }
        self.lag_history.view = None;
        self.lag_history.moved.clear();
        out
    }

    /// The colliders of the targets `ids` a shot may meet, and `others`: the rewound ones inside
    /// [`Self::with_rewound_world`], otherwise the live ones.
    pub(super) fn shot_world(
        &self,
        ids: &BTreeSet<ColliderId>,
        others: impl Iterator<Item = DynamicCollider>,
    ) -> QueryWorld {
        match &self.rewound {
            Some(then) => then.world_of(ids, others),
            None => self.gameplay.world_of(ids, &self.physics, others),
        }
    }

    /// The characters a shot may meet, where [`Self::shot_world`] has them.
    pub(super) fn shot_characters(&self) -> Vec<DynamicCollider> {
        match &self.rewound {
            Some(then) => {
                let mut all = then.loose().to_vec();
                all.retain(|c| c.layers == crate::hull::PUPPET_LAYER);
                all
            }
            None => self.gameplay.character_colliders(),
        }
    }
}

#[cfg(test)]
#[path = "coop_predict_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "coop_between_tests.rs"]
mod between_tests;

#[cfg(test)]
#[path = "coop_hit_fairness_tests.rs"]
mod hit_fairness_tests;

impl PlaySession {
    /// Before a shot of the local player on a replica (T08-067): what the shot spawns is predicted, tagged with the
    /// sequence its input carried and the input tick it is made with. Returns the sequence, `None` off a replica.
    pub(super) fn begin_predicted_shot(&mut self) -> Option<u8> {
        let replica = self.replica.as_ref()?;
        let seq = next_seq(replica.shots);
        let tick = replica.predict.history.back().map_or(0, |e| e.tick);
        self.projectiles.set_launch_predicted(Some((seq, tick)));
        Some(seq)
    }

    /// After it: the sequence is used up when the shot made a missile.
    pub(super) fn end_predicted_shot(&mut self, spawned: bool) {
        self.projectiles.set_launch_predicted(None);
        if spawned && let Some(r) = self.replica.as_mut() {
            r.shots = next_seq(r.shots);
        }
    }
}

#[cfg(test)]
#[path = "coop_near_enemies_tests.rs"]
mod near_enemies_tests;

#[cfg(test)]
#[path = "coop_rewound_shots_tests.rs"]
mod rewound_shots_tests;

#[cfg(test)]
#[path = "coop_missile_lag_tests.rs"]
mod missile_lag_tests;
