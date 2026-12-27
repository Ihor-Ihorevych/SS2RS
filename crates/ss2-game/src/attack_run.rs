//! The melee swing and the series of shots as latent behaviours (roadmap T09-087).
//!
//! The original does not hurt or shoot at the think point. A `.cb` `SBAMelee` or `SBAShoot`
//! spawns a *generic behaviour* that asks the puppet to run an attack; the brain stops thinking
//! until the puppet reports the attack finished, and the world is touched only where the
//! animation says so (`docs/re/puppet-attacks.md` sections 3, 4 and 7, `behavior-generic-puppet.md`
//! sections 1 and 2; the decompiled `CBAMelee`/`CBAShoot` actions, their behaviour entities and the
//! puppet's melee and shooting states were re-read for this port). [`MeleeRun`] and [`ShootRun`]
//! are those two behaviours; [`crate::action_run::ActionRunner`] holds the one that runs.
//!
//! ## The melee swing ([`MeleeRun`])
//!
//! * **Start**: refused unless the puppet can see the foe (`CanSeeFoe`, [`ExecContext::foe_visible`]).
//!   There is no reach test at the start: a band whose edge is farther than the blast radius
//!   swings and misses, as in the original (the old stand-in refused such a swing).
//! * The puppet stops for the whole swing and plays `ma_idAnimation`, a term of the model's
//!   animation scheme; the swing ends after `max(clip length - blend time, 1e-5)`.
//! * **The blow lands at the animation's `Melee blast (<id>)` event**, once per event, in the
//!   blast of that id: everything inside `mb_fDamageRadius` of the blast's attachment on the
//!   model is hit at that moment, the foe and everybody else but the puppet itself (T09-822; the
//!   play session does it, `play_blows`). Where the attachment is not known, only the foe is, and the eye-to-foe reach plus the foe's body radius
//!   ([`ExecContext::melee_slack`] without a body) stands in, **labelled**. A blast whose
//!   attachment the model lacks (T09-312) lands nothing, as in the original. A clip with no such event hurts nobody,
//!   as in the original.
//! * No clips read (a puppet whose model could not be read, a hand-built puppet): a **stand-in**
//!   swing of [`ExecContext::melee_busy`] with the first blast landing in the middle.
//!
//! ## The series of shots ([`ShootRun`], the "consecutive generic shooting" chain)
//!
//! Start: the process must exist, the foe must be visible unless `sp_bAttackTargetIfCantBeSeen`,
//! and `CBAShoot`'s two draws are made: the **shot count** (`sp_ctMinShoots` to `sp_ctMaxShoots`,
//! scaled by the two count graphs when set, at least 1) and the **stop flag**: the puppet stops
//! for the whole series with probability `1 - p`, `p` the "shoot while moving" graph over the
//! distance ratio (else over the area ratio) clamped to `[0, 1]`, 0 without a graph.
//!
//! Then, in order, each phase taking the time the original schedules:
//!
//! 1. **Wait for the distance** (only when `sp_fStartAttackDistance` is above 0): a poll after
//!    1e-5 s and then every 0.1 s; the series goes on when the foe's horizontal distance is below
//!    the start distance or the puppet has no foe, and **gives up** when more than
//!    `sp_fMaxWaitStartAttackPeriod` seconds passed since the order. The puppet walks (or not)
//!    meanwhile as the stop flag says.
//! 2. **Pose**: `sp_bMustStopToShoot` stops the puppet for the rest of the series; the pause to
//!    turn towards the foe ([`ExecContext::turn_time`], 1e-5 s with `sp_bSkipLookMatchPause`).
//! 3. `sp_fWaitBeforeShooting`; the prepare animation (its length); the aim animation for
//!    `sp_fAimTime` (not its length; no aim animation, no aim phase).
//! 4. **Each shot**: the series ends when `sp_fStopAttackAngle` is above 0 and the foe is
//!    further than that off the puppet's front; the shoot animation is
//!    `sp_asaShootAnimations[blast events fired so far mod count]`; a shot lasts
//!    `sa_fShootPeriod` when above 0, else the clip's length, never less than the time since the
//!    last shot started; the clip plays at `length / period` times its speed when the period is set
//!    and `sa_bScaleAnimationSpeed`. **The shot leaves at the clip's `Shoot blast (<id>)` events**
//!    (scaled by that speed), firing the blast of that id; a clip with no such event fires
//!    nothing. A looping clip starts once and its events recur every pass. After each shot the
//!    consecutive-reload animation plays when the process has one; the series ends after exactly
//!    the drawn number of shots.
//! 5. The leave animation (the prepare clip backwards when `sp_bUnprepareAsInvertedPrepare`, else
//!    `sp_idReloadAnimation`), `sp_fWaitAfterShooting`, and the puppet is back in its default
//!    state a tick later: the generic behaviour has finished.
//!
//! A blast of **bullets** (`bf_ctBullets` above 0, 22 blasts, T09-112) leaves at the same event as
//! a projectile does, as [`Fire::Bullets`] (see [`crate::enemy_bullets`]).
//!
//! The character mover a process may force for its duration (`sp_pmcCharacterMover`, 17 of 123
//! processes) is forced only when the brain's mover is the band's or none
//! ([`ExecContext::mover_held`]). Not modelled: the look time back to the default pose after the series and the
//! ammunition counter (placed puppets have unlimited ammunition). Where a shot leaves from (the
//! blast's attachment at the event) and how it is aimed ([`crate::aim`]) travel with the
//! [`Fire`]; [`crate::play`] does the aiming.

use crate::action_run::ClipPlay;
use crate::action_select::UnitRng;
use crate::aim::ShotAim;
use crate::brain::ExecContext;
use crate::enemy_attacks::{
    Blow, MIN_SHOOT_COOLDOWN, MeleeAttack, MeleeSwing, ShootAnim, ShootAttack, ShootBlast,
    ShootSeries, is_unset_id,
};
use crate::enemy_bullets::BulletShot;
use crate::model_attach::Placement;
use crate::model_clips::{BlastKind, ClipTable, PickedClip, SharedClips};
use crate::projectile::ProjectileClass;
use crate::spine_look::{Aiming, Joint};

/// The scheduler's smallest delay: what a "call at once" or a zero wait costs (`main-loop.md`).
pub const MIN_DELAY: f32 = 1e-5;

/// How often a series that waits for the foe to come near checks (`puppet-attacks.md` section 4,
/// step 2).
pub const DISTANCE_POLL: f32 = 0.1;

/// Most phase changes one tick may pass through (a guard: every phase but a zero wait costs time).
const MAX_PHASES_PER_TICK: usize = 64;

/// What a swing or a series did to the world this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fire {
    /// A melee blast hit the foe.
    Melee {
        /// `mb_slDamage`.
        damage: f32,
        /// Where the blow was measured from and what the victim's body is pushed by.
        blow: Blow,
    },
    /// A leap touched somebody ([`crate::charge::LeapRun`]).
    Touch {
        /// `la_slInflictedDamage`.
        damage: f32,
        /// Whom it touched.
        by: crate::foe::Foe,
        /// What it does to him.
        blow: Blow,
    },
    /// A shooting blast left the puppet.
    Shoot {
        /// The blast's projectile.
        projectile: ProjectileClass,
        /// How many to launch (1 for a blast of a real clip; the stand-in series launches all the
        /// process's blasts at once).
        blast_count: u32,
        /// How the blast is aimed and where it leaves from.
        aim: ShotAim,
    },
    /// A shooting blast with bullets left the puppet (T09-112, [`crate::enemy_bullets`]).
    Bullets {
        /// The blast's bullets.
        shot: BulletShot,
        /// How the blast is aimed and where it leaves from.
        aim: ShotAim,
    },
}

/// One tick of a swing or a series.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    /// What happened to the world, in order.
    pub fires: Vec<Fire>,
    /// The puppet stands still this tick (else its mover steers as usual).
    pub halt: bool,
    /// The behaviour ended this tick.
    pub done: bool,
    /// The mover the series forces on the puppet while it runs (`sp_pmcCharacterMover`), unless
    /// the puppet is told to stand still.
    pub forced_mover: Option<crate::movers::MoverKind>,
}

// ---- the swing -----------------------------------------------------------------------------------

/// A melee swing in progress (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MeleeRun {
    clip: Option<String>,
    elapsed: f32,
    length: f32,
    /// Every blow still to land, by time.
    hits: Vec<PlannedBlow>,
    next: usize,
}

/// One blow of a swing: when it lands, for how much, and its geometry.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PlannedBlow {
    pub(crate) at: f32,
    pub(crate) damage: f32,
    pub(crate) blow: Blow,
    /// The spine bones its attachment goes with (T09-868).
    #[serde(default)]
    pub(crate) joints: Vec<Joint>,
}

/// The blows of the clip `picked` of the swing `sw`: one at each `Melee blast` event of the clip
/// that names a blast of the attack, none later than the swing's `length`. A blast whose
/// attachment the model does not have lands nothing (`puppet-attacks.md` section 7 step 4: the
/// original prints a complaint and does nothing); that is only said when the model's attachments
/// are known (the event carries some), else the blow stays and is measured by the stand-in.
/// `table` is the clip's, for a swing that goes with what the character looks at.
pub(crate) fn planned_blows(
    picked: &PickedClip,
    sw: &MeleeSwing,
    length: f32,
    table: Option<&ClipTable>,
) -> Vec<PlannedBlow> {
    picked
        .blasts
        .iter()
        .filter(|e| e.kind == BlastKind::Melee)
        .filter_map(|e| {
            let blast = sw.blasts.iter().find(|b| b.id == e.id)?;
            if !e.places.is_empty() && e.place(&blast.attachment).is_none() {
                return None;
            }
            Some(PlannedBlow {
                at: e.seconds.min(length),
                damage: blast.damage,
                blow: blast.blow(e.place(&blast.attachment)),
                joints: table.map_or_else(Vec::new, |t| t.joints(e, &blast.attachment)),
            })
        })
        .collect()
}

impl MeleeRun {
    /// Start the swing of `attack`; `None` when it is refused (the foe cannot be seen).
    /// `swing` is the attack's animation and blasts, `clips` the puppet's resolved clips.
    pub fn start(
        attack: &MeleeAttack,
        swing: Option<&MeleeSwing>,
        clips: Option<&SharedClips>,
        rng: &mut dyn UnitRng,
        ctx: &ExecContext,
    ) -> Option<Self> {
        if !ctx.foe_visible {
            return None;
        }
        let real = match (clips, swing) {
            (Some(table), Some(sw)) if !is_unset_id(&sw.animation) => Some((table, sw)),
            _ => None,
        };
        let Some((table, sw)) = real else {
            // The stand-in swing (module docs).
            let length = ctx.melee_busy.max(MIN_DELAY);
            return Some(Self {
                clip: None,
                elapsed: 0.0,
                length,
                hits: vec![PlannedBlow {
                    at: length * 0.5,
                    damage: attack.damage,
                    blow: Blow {
                        radius: attack.range,
                        ..Blow::STAND_IN
                    },
                    joints: Vec::new(),
                }],
                next: 0,
            });
        };
        let Some(picked) = table.pick(&sw.animation, || rng.next_unit()) else {
            // The model lacks the clip: nothing plays and nothing lands.
            return Some(Self {
                clip: None,
                elapsed: 0.0,
                length: MIN_DELAY,
                hits: Vec::new(),
                next: 0,
            });
        };
        let length = (picked.seconds - table.lerp()).max(MIN_DELAY);
        let hits = planned_blows(&picked, sw, length, Some(table));
        Some(Self {
            clip: Some(picked.clip),
            elapsed: 0.0,
            length,
            hits,
            next: 0,
        })
    }

    /// The clip the swing plays, `None` for the stand-in.
    #[must_use]
    pub fn clip(&self) -> Option<&str> {
        self.clip.as_deref()
    }

    /// Advance the swing by `dt`.
    pub fn advance(&mut self, dt: f32, ctx: &ExecContext) -> Step {
        self.elapsed += dt;
        let mut fires = Vec::new();
        while let Some(planned) = self.hits.get(self.next)
            && planned.at <= self.elapsed
        {
            self.next += 1;
            // A blow with its attachment's place lands on whatever its sphere meets, the foe or
            // not (`land_script_blow` decides); it only needs a target to happen at all.
            let lands = if planned.blow.origin.is_some() {
                ctx.foe_distance.is_some()
            } else {
                blow_reaches(&planned.blow, ctx)
            };
            if lands {
                // T09-868: the arm is where the upper body turned and bent it.
                let turned = |place| ctx.aiming.turned(&place, &planned.joints);
                fires.push(Fire::Melee {
                    damage: planned.damage,
                    blow: Blow {
                        origin: planned.blow.origin.map(turned),
                        ..planned.blow
                    },
                });
            }
        }
        Step {
            fires,
            halt: true,
            done: self.elapsed >= self.length,
            forced_mover: None,
        }
    }
}

/// Whether a blow without the attachment's geometry (a model whose attachments were not read, a
/// hand-built puppet) reaches the foe. The stand-in: the puppet-to-foe reach to the foe's eye, less the foe's body radius when the body is known (the nearest point
/// of the body is that much closer than its eye), else plus [`ExecContext::melee_slack`].
fn blow_reaches(blow: &Blow, ctx: &ExecContext) -> bool {
    let slack = ctx.foe_body.map_or(ctx.melee_slack, |b| b.radius);
    ctx.foe_distance.is_some_and(|d| d <= blow.radius + slack)
}

// ---- the series ----------------------------------------------------------------------------------

/// What a puppet-side `SBAShoot` drew (`CBAShoot::Execute`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShootDraw {
    /// The number of shots, at least 1.
    pub count: i32,
    /// The puppet stops for the whole series.
    pub stop: bool,
}

/// The two draws of `CBAShoot::Execute`: the number of shots and whether the puppet stops
/// (module docs). `distance_ratio` and `area_ratio` are the situation's.
pub fn draw_shoot(
    action: &ss2_format_cb::ShootAction,
    distance_ratio: f32,
    area_ratio: f32,
    rng: &mut dyn UnitRng,
) -> ShootDraw {
    let (lo, hi) = (action.min_shoots, action.max_shoots.max(action.min_shoots));
    let span = (hi - lo + 1).max(1);
    let mut count = lo + ((rng.next_unit() * span as f32) as i32).min(span - 1);
    let factor = action
        .count_over_distance
        .as_ref()
        .map(|g| g.value(distance_ratio))
        .or_else(|| action.count_over_area.as_ref().map(|g| g.value(area_ratio)));
    if let Some(Some(f)) = factor {
        count = (count as f32 * f) as i32;
    }
    let p = action
        .while_moving_over_distance
        .as_ref()
        .map(|g| g.value(distance_ratio))
        .or_else(|| {
            action
                .while_moving_over_area
                .as_ref()
                .map(|g| g.value(area_ratio))
        })
        .flatten()
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    ShootDraw {
        count: count.max(1),
        stop: rng.next_unit() <= 1.0 - p,
    }
}

/// A shooting process the process table has no full record for (a hand-built table): its pacing
/// summary read as a series with the stand-in timings (no clips are read for it either).
fn stand_in_series(s: &ShootAttack) -> ShootSeries {
    ShootSeries {
        start_distance: s.start_distance,
        max_wait: 10.0,
        wait_before: s.wait_before.max(0.0) + s.aim_time.max(0.0),
        wait_after: s.wait_after.max(0.0),
        animations: vec![ShootAnim {
            id: String::new(),
            looping: false,
            period: 0.0,
            scale_speed: false,
            snap: false,
        }],
        blasts: (0..s.blast_count.max(1))
            .map(|_| ShootBlast::new(String::new(), s.projectile, s.bullets))
            .collect(),
        ..ShootSeries::default()
    }
}

/// Where the series is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Phase {
    /// Waiting for the foe to come near: time to the next poll.
    Distance { next_poll: f32 },
    /// A plain timer; `then` says what comes after.
    Timer { left: f32, then: After },
    /// The shot's animation plays: `t` seconds in, a shot lasts `length`.
    Shot { t: f32, length: f32 },
    /// The behaviour ended.
    Done,
}

/// What follows a [`Phase::Timer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum After {
    /// The pose pause is over: wait before shooting.
    Pose,
    /// `sp_fWaitBeforeShooting` is over: prepare.
    WaitBefore,
    /// The prepare animation is over: aim.
    Prepare,
    /// The aim time is over: the first shot.
    Aim,
    /// The gap that keeps two shots a period apart: play the shot.
    ShotGap,
    /// The consecutive-reload animation is over.
    Reload,
    /// The leave animation is over: the wait after shooting.
    Unprepare,
    /// The wait after shooting is over: the look goes back.
    LeaveWait,
    /// The look is back: the behaviour ends.
    LookBack,
}

/// One blast event of a playing shot clip: the time in the clip's own (scaled) timeline and the
/// blast it fires.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Event {
    at: f32,
    blast: String,
    /// The blast's attachment, model space, with the clip posed at this event.
    place: Option<Placement>,
    /// The spine bones it goes with (T09-868).
    #[serde(default)]
    joints: Vec<Joint>,
}

/// A clip that loops through the series: its events recur every pass.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct LoopClip {
    clock: f32,
    pass: f32,
    events: Vec<Event>,
}

/// The shots a series spent of its puppet's shot counts since they were last taken (T09-246,
/// `macSetPrimaryAmmo`), and whether it ended on an empty one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AmmoUse {
    /// The shots started with the primary (`sp_pfPlayerFire` 1) and the secondary (2) count.
    pub spent: [i64; 2],
    /// A shot was due with none left: the series ended and the empty click is to play.
    pub dry: bool,
}

impl AmmoUse {
    /// Add what `more` spent.
    pub fn add(&mut self, more: Self) {
        self.spent[0] += more.spent[0];
        self.spent[1] += more.spent[1];
        self.dry |= more.dry;
    }
}

/// A series of shots in progress (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShootRun {
    /// The shots spent, not yet taken ([`Self::take_ammo_use`]).
    used: AmmoUse,
    series: ShootSeries,
    clips: Option<SharedClips>,
    /// No clip data: lengths are 0, a shot lasts its period (or [`MIN_SHOOT_COOLDOWN`]) and fires
    /// every blast when it starts.
    blind: bool,
    count: i32,
    /// `en_iCurrentConsecutiveShooting`: finished shots (a looping clip counts at its start).
    index: i32,
    /// Blast events fired, which picks the next shoot animation.
    blasts_fired: usize,
    halt: bool,
    /// How the upper body is turned this tick.
    #[serde(default)]
    aiming: Aiming,
    /// The added pitch of the look, radians up, from the pose on ([`Self::added_pitch`]).
    #[serde(default)]
    throw_pitch: f32,
    /// `sp_pmcCharacterMover` as the movement catalogue's kind, for the whole series.
    forced: Option<crate::movers::MoverKind>,
    /// The same mover when it is `CMCAirAttack` ([`crate::air_pass`]).
    air: Option<crate::air_pass::AirPass>,
    phase: Phase,
    /// Seconds since the order (the wait for the distance gives up on it).
    since_order: f32,
    /// Seconds since the last shoot animation started, `None` before the first.
    since_shot: Option<f32>,
    /// The playing shot's events not fired yet.
    events: Vec<Event>,
    next_event: usize,
    /// The playing shot's animation loops.
    shot_looping: bool,
    looping: Option<LoopClip>,
    clip: Option<String>,
    /// How `clip` is played (T09-276); `serial` counts its starts.
    play: ClipPlay,
}

impl ShootRun {
    /// Start the series of `process` with the drawn `draw`; `None` when it is refused (the foe
    /// cannot be seen and the process does not shoot unseen foes).
    #[must_use]
    pub fn start(
        process: &ShootAttack,
        series: Option<&ShootSeries>,
        clips: Option<&SharedClips>,
        draw: ShootDraw,
        ctx: &ExecContext,
    ) -> Option<Self> {
        let series = series.cloned().unwrap_or_else(|| stand_in_series(process));
        if !series.shoot_unseen && !ctx.foe_visible {
            return None;
        }
        // `PrepareForCGS` forces the process's mover only on a brain whose mover reason is
        // `MR_NONE` or `MR_AREA`: a puppet on a tactic (ZumZum on its markers) keeps it and
        // shoots from where the tactic takes it (T09-020b, read in the decompiled game code).
        let own_mover = series.forced_mover.as_ref().filter(|_| !ctx.mover_held);
        let series_forced = own_mover.map(|m| crate::behavior::mover_kind_of(m, ctx.puppet_rnd));
        let air = own_mover.and_then(crate::air_pass::AirPass::of);
        let mut run = Self {
            used: AmmoUse::default(),
            air,
            series,
            clips: clips.cloned(),
            blind: clips.is_none(),
            count: draw.count,
            index: 0,
            blasts_fired: 0,
            halt: draw.stop,
            throw_pitch: 0.0,
            aiming: Aiming::default(),
            forced: series_forced,
            phase: Phase::Done,
            since_order: 0.0,
            since_shot: None,
            events: Vec::new(),
            next_event: 0,
            shot_looping: false,
            looping: None,
            clip: None,
            play: ClipPlay::default(),
        };
        run.phase = if run.series.start_distance > 0.0 {
            Phase::Distance {
                next_poll: MIN_DELAY,
            }
        } else {
            run.enter_pose(ctx)
        };
        Some(run)
    }

    /// Where the series' air-attack mover flies to this tick, `None` for a series without one.
    pub fn air_goal(&mut self, ctx: &ExecContext) -> Option<ss2_core::math::Vec3> {
        self.air.as_mut().and_then(|a| a.goal(ctx))
    }

    /// Count the shooting blasts from `fired`, the puppet's count before this series: the
    /// original never resets it, so one-shot series still take their shoot animations in turn.
    pub(crate) fn count_blasts_from(&mut self, fired: usize) {
        self.blasts_fired = fired;
    }

    /// The puppet's shooting blasts so far.
    pub(crate) fn blasts_fired(&self) -> usize {
        self.blasts_fired
    }

    /// The shots the series spent since the last call: the caller takes them off the puppet's counts.
    pub fn take_ammo_use(&mut self) -> AmmoUse {
        std::mem::take(&mut self.used)
    }

    /// How long the look takes to go up by the throw's pitch, or down again; 0 for a puppet with no look of its own.
    fn time_to_raise(&self, ctx: &ExecContext) -> f32 {
        if ctx.look_speed > 0.0 {
            self.throw_pitch.abs() / ctx.look_speed
        } else {
            0.0
        }
    }

    /// The number of shots this series makes.
    #[must_use]
    pub fn shots(&self) -> i32 {
        self.count
    }

    /// How far the puppet's aim is raised now, radians up (T09-823): the throw's pitch of a lobbing series from its
    /// pose until the look turns back.
    #[must_use]
    pub fn added_pitch(&self) -> f32 {
        let over = matches!(
            self.phase,
            Phase::Done
                | Phase::Timer {
                    then: After::LookBack,
                    ..
                }
        );
        if over { 0.0 } else { self.throw_pitch }
    }

    /// The clip the series plays now, if one is.
    #[must_use]
    pub fn clip(&self) -> Option<&str> {
        self.clip.as_deref()
    }

    /// How that clip is played: each shot starts it again.
    #[must_use]
    pub fn clip_play(&self) -> ClipPlay {
        self.play
    }

    /// Start `clip` anew at `speed` (below 0: backwards).
    fn show(&mut self, clip: Option<String>, speed: f32, looping: bool) {
        self.clip = clip;
        self.play = ClipPlay {
            serial: self.play.serial + 1,
            speed,
            looping,
            snap: false,
        };
    }

    /// Advance the series by `dt`.
    pub fn advance(&mut self, dt: f32, ctx: &ExecContext) -> Step {
        let mut budget = dt.max(0.0);
        let mut fires = Vec::new();
        self.aiming = ctx.aiming;
        for _ in 0..MAX_PHASES_PER_TICK {
            let (used, ended) = self.run_phase(budget, ctx, &mut fires);
            budget -= used;
            if !ended || matches!(self.phase, Phase::Done) {
                break;
            }
        }
        let done = matches!(self.phase, Phase::Done);
        Step {
            fires,
            halt: self.halt,
            done,
            forced_mover: self.forced.filter(|_| !done),
        }
    }

    /// Spend up to `budget` seconds in the current phase: how much was used and whether the
    /// phase ended (so the next one starts with what is left).
    fn run_phase(&mut self, budget: f32, ctx: &ExecContext, fires: &mut Vec<Fire>) -> (f32, bool) {
        match self.phase.clone() {
            Phase::Done => (0.0, false),
            Phase::Distance { next_poll } => {
                let used = next_poll.min(budget);
                self.clock(used, fires);
                if next_poll > budget {
                    self.phase = Phase::Distance {
                        next_poll: next_poll - budget,
                    };
                    return (used, false);
                }
                self.phase = match ctx.horizontal_distance {
                    None => self.enter_pose(ctx),
                    Some(_) if self.since_order > self.series.max_wait => Phase::Done,
                    Some(d) if d < self.series.start_distance => self.enter_pose(ctx),
                    Some(_) => Phase::Distance {
                        next_poll: DISTANCE_POLL,
                    },
                };
                (used, true)
            }
            Phase::Timer { left, then } => {
                let used = left.min(budget);
                self.clock(used, fires);
                if left > budget {
                    self.phase = Phase::Timer {
                        left: left - budget,
                        then,
                    };
                    return (used, false);
                }
                self.phase = self.after_timer(then, ctx);
                (used, true)
            }
            Phase::Shot { t, length } => {
                let used = (length - t).min(budget);
                self.clock(used, fires);
                self.fire_events(t + used, fires);
                if length - t > budget {
                    self.phase = Phase::Shot {
                        t: t + budget,
                        length,
                    };
                    return (used, false);
                }
                self.phase = self.shot_finished(ctx);
                (used, true)
            }
        }
    }

    /// Time passes beside the phases: since the order, since the last shot started, and a looping
    /// clip's events.
    fn clock(&mut self, used: f32, fires: &mut Vec<Fire>) {
        if used <= 0.0 {
            return;
        }
        self.since_order += used;
        if let Some(since) = &mut self.since_shot {
            *since += used;
        }
        let Some(l) = &mut self.looping else {
            return;
        };
        let (from, to, pass) = (l.clock, l.clock + used, l.pass);
        l.clock = to;
        let events = l.events.clone();
        let (first, last) = ((from / pass).floor() as i64, (to / pass).floor() as i64);
        for k in first..=last {
            for e in &events {
                let at = k as f32 * pass + e.at;
                if at >= from && at < to {
                    self.fire_blast(&e.blast, self.barrel(e), fires);
                }
            }
        }
    }

    // ---- phase entry points ---------------------------------------------------------------------

    fn timer(left: f32, then: After) -> Phase {
        Phase::Timer { left, then }
    }

    /// `AdjustPoseForCGS`.
    fn enter_pose(&mut self, ctx: &ExecContext) -> Phase {
        if self.series.must_stop {
            self.halt = true;
        }
        // The pitch graph is read at the distance to the foe (**stand-in**: from the puppet's eyes, not from the
        // barrel), without one at the blast's scatter distance.
        self.throw_pitch = self
            .series
            .blasts
            .first()
            .filter(|b| {
                self.series.adjust_pitch && b.projectile.is_some_and(|p| p.falls_under_gravity)
            })
            .map_or(0.0, |b| {
                let distance = ctx.reach_distance.or(ctx.foe_distance);
                b.aim
                    .throw_pitch(distance.unwrap_or(b.aim.scatter.distance))
            });
        let pause = if self.series.skip_look_pause {
            MIN_DELAY
        } else {
            ctx.turn_time.max(self.time_to_raise(ctx)).max(MIN_DELAY)
        };
        Self::timer(pause, After::Pose)
    }

    fn after_timer(&mut self, then: After, ctx: &ExecContext) -> Phase {
        match then {
            After::Pose => {
                if self.series.wait_before > 0.0 {
                    Self::timer(self.series.wait_before, After::WaitBefore)
                } else {
                    self.after_timer(After::WaitBefore, ctx)
                }
            }
            After::WaitBefore => {
                if is_unset_id(&self.series.prepare) {
                    self.after_timer(After::Prepare, ctx)
                } else {
                    let name = self.series.prepare.clone();
                    let len = self.plain_length(&name);
                    self.show(Some(name), 1.0, false);
                    Self::timer(len.max(MIN_DELAY), After::Prepare)
                }
            }
            After::Prepare => {
                self.clip = None;
                if self.series.aim_time > 0.0 && !is_unset_id(&self.series.aim_animation) {
                    self.show(Some(self.series.aim_animation.clone()), 1.0, false);
                    self.play.snap = self.series.aim_snap;
                    Self::timer(self.series.aim_time, After::Aim)
                } else {
                    self.after_timer(After::Aim, ctx)
                }
            }
            After::Aim => {
                self.clip = None;
                self.enter_shot(ctx)
            }
            After::ShotGap => self.play_shot(ctx),
            After::Reload => {
                self.clip = None;
                self.single_shot_finished(ctx)
            }
            After::Unprepare => {
                self.clip = None;
                self.enter_wait_after(ctx)
            }
            After::LeaveWait => self.enter_look_back(ctx),
            After::LookBack => Phase::Done,
        }
    }

    /// `DoConsecutiveGenericShooting`.
    fn enter_shot(&mut self, ctx: &ExecContext) -> Phase {
        let angle = self.series.stop_angle;
        if angle > 0.0 && ctx.foe_angle_deg.is_some_and(|a| a > angle) {
            return self.enter_unprepare(ctx);
        }
        let Some(anim) = self.current_animation() else {
            // "Shoot animation is not defined": the series ends.
            return self.enter_unprepare(ctx);
        };
        // `DoConsecutiveGenericShooting`: a process of a player fire key spends one shot of the puppet's
        // count of it (a count below 0 is no limit); with none left the series ends at once (T09-246).
        let slot = match self.series.player_fire {
            1 => Some(0),
            2 => Some(1),
            _ => None,
        };
        if let Some(slot) = slot
            && let Some(count) = ctx.ammo[slot]
        {
            if count - self.used.spent[slot] <= 0 {
                self.used.dry = true;
                return self.enter_unprepare(ctx);
            }
            self.used.spent[slot] += 1;
        }
        let (length, _) = self.shot_timing(&anim);
        match self.since_shot {
            Some(since) if length > since => Self::timer(length - since, After::ShotGap),
            _ => self.play_shot(ctx),
        }
    }

    fn current_animation(&self) -> Option<ShootAnim> {
        let anims = &self.series.animations;
        if anims.is_empty() {
            return None;
        }
        let a = &anims[self.blasts_fired % anims.len()];
        (self.blind || !is_unset_id(&a.id)).then(|| a.clone())
    }

    /// `(length of a shot, playing speed)` of `anim`.
    fn shot_timing(&self, anim: &ShootAnim) -> (f32, f32) {
        let clip_len = self.plain_length(&anim.id);
        let length = if anim.period > 0.0 {
            anim.period
        } else if self.blind {
            MIN_SHOOT_COOLDOWN
        } else {
            clip_len
        };
        let speed = if anim.period > 0.0 && anim.scale_speed && clip_len > 0.0 {
            clip_len / anim.period
        } else {
            1.0
        };
        (length.max(MIN_DELAY), speed)
    }

    /// `PlayCGSAnim`: the shot's animation starts now.
    fn play_shot(&mut self, ctx: &ExecContext) -> Phase {
        let Some(anim) = self.current_animation() else {
            return self.enter_unprepare(ctx);
        };
        let (length, speed) = self.shot_timing(&anim);
        self.since_shot = Some(0.0);
        let picked: Option<PickedClip> = self.clips.as_ref().and_then(|t| t.plain(&anim.id));
        let clip = picked.as_ref().map(|p| p.clip.clone());
        let events: Vec<Event> = if self.blind {
            // No clip data: every blast leaves when the shot starts.
            self.series
                .blasts
                .iter()
                .map(|b| Event {
                    at: 0.0,
                    blast: b.id.clone(),
                    place: None,
                    joints: Vec::new(),
                })
                .collect()
        } else {
            picked
                .iter()
                .flat_map(|p| p.blasts.iter())
                .filter(|e| e.kind == BlastKind::Shoot)
                .map(|e| {
                    let blast = self.series.blasts.iter().find(|b| b.id == e.id);
                    let barrel = blast.map(|b| b.attachment.as_str());
                    Event {
                        at: e.seconds / speed,
                        blast: e.id.clone(),
                        place: barrel.and_then(|name| e.place(name)),
                        joints: self
                            .clips
                            .as_ref()
                            .zip(barrel)
                            .map_or_else(Vec::new, |(table, name)| table.joints(e, name)),
                    }
                })
                .collect()
        };
        self.shot_looping = anim.looping && !self.blind;
        // A looping clip goes on over the later shots; any other starts again with each.
        if !(self.shot_looping && self.index > 0 && self.clip == clip) {
            self.show(clip, speed, self.shot_looping);
            self.play.snap = anim.snap;
        }
        if self.shot_looping {
            // A looping clip starts with the first shot and its events recur each pass.
            if self.index == 0 {
                let pass = picked.as_ref().map_or(length, |p| p.seconds / speed);
                self.looping = Some(LoopClip {
                    clock: 0.0,
                    pass: pass.max(MIN_DELAY),
                    events,
                });
            }
            self.events = Vec::new();
            self.index += 1;
        } else {
            self.events = events;
        }
        self.next_event = 0;
        Phase::Shot { t: 0.0, length }
    }

    fn fire_events(&mut self, until: f32, fires: &mut Vec<Fire>) {
        while let Some(e) = self.events.get(self.next_event)
            && e.at <= until
        {
            let (blast, place) = (e.blast.clone(), self.barrel(e));
            self.next_event += 1;
            self.fire_blast(&blast, place, fires);
        }
    }

    /// Where the barrel of the event `e` is now, with the upper body turned as it is (T09-868).
    fn barrel(&self, e: &Event) -> Option<Placement> {
        e.place
            .as_ref()
            .map(|place| self.aiming.turned(place, &e.joints))
    }

    /// `OnAnimEventShootingBlast`: fire the blast named `id` (an unknown id does nothing).
    fn fire_blast(&mut self, id: &str, place: Option<Placement>, fires: &mut Vec<Fire>) {
        let Some(blast) = self.series.blasts.iter().find(|b| b.id == id) else {
            return;
        };
        self.blasts_fired += 1;
        // The ratio over consecutive shots, `r = index / (count - 1)` (`puppet-attacks.md`
        // section 5.1); above 1 on the last shot of a looping clip, where the graphs clamp.
        let ratio = if self.count > 1 {
            self.index as f32 / (self.count - 1) as f32
        } else {
            0.0
        };
        let aim = ShotAim {
            spec: blast.aim,
            ratio,
            origin: place,
            pitch: self.added_pitch(),
        };
        if let Some(shot) = blast.bullets {
            fires.push(Fire::Bullets { shot, aim });
        } else if let Some(projectile) = blast.projectile {
            fires.push(Fire::Shoot {
                projectile,
                blast_count: 1,
                aim,
            });
        }
    }

    /// The shot's time is up (`OnCGSAnimFinished`, or the looping clip's tick).
    fn shot_finished(&mut self, ctx: &ExecContext) -> Phase {
        if !self.shot_looping {
            self.index += 1;
            if !is_unset_id(&self.series.consecutive_reload) {
                let name = self.series.consecutive_reload.clone();
                let len = self.plain_length(&name);
                self.show(Some(name), 1.0, false);
                return Self::timer(len.max(MIN_DELAY), After::Reload);
            }
        }
        self.single_shot_finished(ctx)
    }

    /// `OnSingleShootFinished`.
    fn single_shot_finished(&mut self, ctx: &ExecContext) -> Phase {
        if self.index >= self.count {
            self.enter_unprepare(ctx)
        } else {
            self.enter_shot(ctx)
        }
    }

    /// `UnprepareCGS`.
    fn enter_unprepare(&mut self, ctx: &ExecContext) -> Phase {
        self.looping = None;
        self.events.clear();
        self.clip = None;
        let lerp = self.clips.as_ref().map_or(0.0, |t| t.lerp());
        let inverted = !is_unset_id(&self.series.prepare) && self.series.unprepare_inverted;
        let leave = if inverted {
            Some(self.series.prepare.clone())
        } else if !is_unset_id(&self.series.reload) {
            Some(self.series.reload.clone())
        } else {
            None
        };
        match leave {
            Some(name) => {
                let len = self.plain_length(&name);
                self.show(Some(name), if inverted { -1.0 } else { 1.0 }, false);
                Self::timer((len - lerp).max(MIN_DELAY), After::Unprepare)
            }
            None => self.enter_wait_after(ctx),
        }
    }

    /// `OnCGSFinished`: `sp_fWaitAfterShooting`, then the look back.
    fn enter_wait_after(&mut self, ctx: &ExecContext) -> Phase {
        if self.series.wait_after > 0.0 {
            Self::timer(self.series.wait_after, After::LeaveWait)
        } else {
            self.enter_look_back(ctx)
        }
    }

    /// `OnAfterShootingDelayFinished`: the time the look takes back to the default pose
    /// (`GetMatchDesiredLookTime`), then the behaviour is over.
    fn enter_look_back(&self, ctx: &ExecContext) -> Phase {
        let time = ctx.turn_time.max(self.time_to_raise(ctx));
        if time > MIN_DELAY {
            Self::timer(time, After::LookBack)
        } else {
            Phase::Done
        }
    }

    /// The length of the clip called `name`, 0 when the model lacks it or has not been read.
    fn plain_length(&self, name: &str) -> f32 {
        self.clips
            .as_ref()
            .and_then(|t| t.plain(name))
            .map_or(0.0, |p| p.seconds)
    }
}

#[cfg(test)]
#[path = "attack_run_tests.rs"]
mod tests;
