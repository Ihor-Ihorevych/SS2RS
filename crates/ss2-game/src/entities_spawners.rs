//! `GameplayWorld`'s spawners (roadmap T09-018, T09-074, T09-083; `docs/re/mechanism-classes-spawners.md`,
//! `docs/re/spawner-state-machine.md`, `docs/re/spawner-spawn-side.md`).
//!
//! A spawner is the same small state machine here as in the original: the stored state number
//! (`State`) says which function ran last, and **one pending think** says what runs next and when.
//! `SetState` schedules the state's function 0.00001 s ahead, which the original's stepped
//! simulation turns into "the next step"; every other wait (`en_fDelayInitial`, `...Single`,
//! `...Group`, `en_fSpawneeDeathDelay`, the 0.5 s retry) is one scheduled think. The cost of those
//! hops is what makes a spawner slower than its delays alone say: **a spawn takes three hops after
//! the delay** (the entry state, `StartSpawning`, the slot check), a maintain-group refill after a
//! death five. The shipped demos show it: `Demo_0003`'s kamikaze spawner (single delay 1.3 s) makes
//! one every 1.37 s, `Demo_0001`'s (single delay 0) one every 0.065 s, a 2 s delay 2.05 s. Here a
//! hop costs [`HOP_SECONDS`] of simulation time, the 51 steps per second those demos were
//! recorded at, so the cadence does not depend on how often the game draws.
//!
//! What a spawner does when its think is due (`spawner-state-machine.md` sections 6 to 10):
//!
//! * `CommonEntryPoint` (`SpawnerRuntime::common_entry`) picks the procedure of the command that
//!   started it: simple and group go to state 6, maintain group 10, respawn by group 12; a spawner
//!   with everything spawned (or a group spawner with no group owed) goes idle (state 0).
//! * The entry states choose the delay and schedule `StartSpawning`, which goes to state 5, the
//!   slot check: **`IsSpawningAllowed`** ([`GameplayWorld::spawning_allowed`]) refuses a spawn when
//!   the world's lag factor is over the chapter's limit (state 15, a retry of the whole entry
//!   after 0.5 s); with the single-player enemy multiplier of 1 it never refuses, because the
//!   occupied containers it counts are never filled (section 10). A spawner that has been
//!   waiting is also woken by the world info ([`GameplayWorld::wake_first_waiting`]).
//! * State 3 makes the spawnee, raises `SpawneeAvailable`, counts it (`OneSpawned`,
//!   `GroupSpawned`, `AllSpawned`) and runs `CommonEntryPoint` again.
//! * A death credited to the spawner ([`GameplayWorld::credit_spawnee_death`]) counts and raises
//!   `OneKilled`/`GroupKilled`/`AllKilled`, then moves a maintain-group spawner waiting for a death
//!   (9) and a respawn-by-group spawner waiting for all of them (11) on to the death delay (8). A
//!   picked item counts the same way with the `...Picked` events and moves the spawner on the
//!   same way ([`GameplayWorld::credit_spawnee_pick`]).
//!
//! A spawner a script gave a **spawn source** (`SetSpawnSource`, T09-159; `spawner-spawn-side.md`
//! sections 2 and 8: the dropships and the aircraft that drops the crates) does not make its
//! spawnees at its own place: it waits in state 1 and the spawnee leaves the source puppet at the
//! attachment the spawn effect configuration names, then falls. A source with a spawn animation
//! of its own releases at that clip's events (T09-114, the `sources` module below); one without
//! releases at once, with the attachment taken with the model at rest.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, Transform, World};

use super::{Alignment, GameplayWorld, MAX_SPAWNS_PER_THINK};

#[path = "entities_spawn_sources.rs"]
mod sources;
use crate::chapter_maxes::LevelLimit;
use crate::difficulty::Effective;
use crate::senses::Sensitivity;
use crate::spawn_shapes::{
    Formation, Launcher, MarkerList, Placement, Shape, SpawnCtx, choose_template, upright,
};
use crate::spawner_multiplier::{
    INITIAL_DELAY_SPREAD, Made, Places, Plan, SpawnCurves, Spawnee, Stored,
};
use crate::spawner_tweaks::{LevelTweaks, SpawnerTweakEffects, TweakOwner};
pub(super) use sources::SourceRun;

/// What one `SetState` hop costs, in simulation seconds: the original runs each state function on
/// a step of its own (module docs), and its demos were recorded at about 51 steps per second.
pub const HOP_SECONDS: f32 = 0.02;

/// `SkipSpawning`: how long a refused spawner waits before running `CommonEntryPoint` again.
pub const SLOT_RETRY_SECONDS: f32 = 0.5;

/// The spawn slot containers of the world info are indexed evil, good, misc
/// (`spawner-state-machine.md` section 10); a spawner's `en_scltSpawneeCountLimitType` picks one.
const fn container_of(limit_type: i32) -> Option<usize> {
    match limit_type {
        3 => Some(0),
        2 => Some(1),
        4 => Some(2),
        _ => None,
    }
}

/// One spawner recognised in the level (roadmap T09-018, `docs/re/mechanism-classes-spawners.md`,
/// `docs/re/spawner-spawn-side.md`, `docs/re/spawner-state-machine.md`): the design numbers read
/// straight off its own `SSpawnerEntity` record, plus a full copy of the spawnee's own record
/// (`en_henOwner`, `.120`, "the spawnee entity of the level") kept as the template every copy this
/// spawner makes is cloned from — **Chosen**: simpler and more faithful than parsing the inline
/// `en_hepSpawnProperties` copy at `.21` by hand (a nested structure the generic property
/// machinery has no shape for), since the owner record already carries every member the spawnee's
/// own class needs, exactly as the level's author placed it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct SpawnerSetup {
    pub(super) entity: EntityId,
    pub(super) position: Vec3,
    pub(super) rotation: [f32; 4],
    pub(super) ct_group: i32,
    pub(super) ct_total: i32,
    pub(super) delay_initial: f32,
    pub(super) delay_single: f32,
    pub(super) delay_group: f32,
    /// `en_fSpawneeDeathDelay` (`.23`): the maintain-group/respawn-by-group procedures' own
    /// "wait after a death" delay (`spawner-state-machine.md` section 7).
    pub(super) delay_death: f32,
    /// `en_scltSpawneeCountLimitType` (`mechanism-classes-spawners.md` section 3): 2 good, 3
    /// evil, 4 misc — misc is never scaled by [`Effective::spawn_count`] (`GetMultiplier`'s own
    /// short-circuit, section 6).
    pub(super) limit_type: i32,
    pub(super) template: Arc<Record>,
    /// Where and how the copies are placed (T09-075).
    pub(super) extras: Arc<SpawnExtras>,
    /// What `spawnertweaks.rsc` says about this spawner (T09-345,
    /// [`GameplayWorld::apply_spawner_tweaks`]); acts only under an enemy multiplier of 2 or more.
    #[serde(default)]
    pub(super) tweaks: SpawnerTweakEffects,
}

/// What decides where a spawner's copies appear and what they are (T09-075; spec
/// `docs/re/spawner-spawn-side.md`): its own placement (`en_qvOwnerProperties`, `.60`), the
/// formation (`en_hfFormation`, `.54`) and launcher (`en_hlcLauncher`, `.32`) it names, the
/// templates of a multi-spawner, its random base (`.100`) and the group-spawner flag.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct SpawnExtras {
    /// The spawner's own placement, when its record stores one.
    pub(super) origin: Option<Placement>,
    pub(super) formation: Option<Formation>,
    pub(super) launcher: Option<Launcher>,
    /// The formation of a markers launcher's first marker, which a multiplied spawner fits its
    /// group to instead of its own (T09-817); the launcher itself does not use it.
    pub(super) launcher_formation: Option<Formation>,
    pub(super) multi: Option<MultiTemplates>,
    /// `en_fRndBase`.
    pub(super) rnd: f32,
    /// `en_bGroupSpawner`: the formation gets the group size, not the total, as its count.
    pub(super) group_spawner: bool,
    /// `en_bAutoFallDown`: a spawnee is put on the ground below its spawn before it is launched.
    pub(super) auto_fall: bool,
    /// `en_sfcSpawnEffectConfig`.
    pub(super) effect: EffectConfig,
    /// The random launch cone a tweak switched on (`en_bUseRandomCone`): it overwrites the launcher's
    /// velocity (`spawner-spawn-side.md` section 5).
    pub(super) random_cone: Option<Launcher>,
    /// `en_iAddToY`: metres added to the spawn position of a single-template spawner.
    pub(super) add_to_y: f32,
    /// `en_bDisableSpawnSound` is stored and not set: whatever it makes is heard as it appears
    /// ([`crate::world_sounds::SPAWN_SOUND`]).
    #[serde(default)]
    pub(super) heard: bool,
}

/// A spawner's spawn effect configuration (`CSpawnEffectConfiguration`, spec section 6).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum EffectConfig {
    /// No configuration: the spawnee is made at once.
    #[default]
    None,
    /// Stored in the level.
    Inline(SpawnEffect),
    /// An external `.sfc` file, read by [`GameplayWorld::resolve_spawn_effects`].
    File(String),
}

/// What of a `CSpawnEffectConfiguration` decides when the spawnee appears: with an effect, a sound
/// or a carrying projectile the spawnee is made `sfx_fSpawnDelay` seconds after it was counted
/// (the original's `CSpawnDelayerEntity`); with none of them it is made at once. The particle
/// effect is handed to the presentation layer as an [`EffectEvent`] and its sound as a
/// [`crate::world_sounds::WorldSound::Spawned`]. Without a session that flies the carriers a
/// projectile-carried spawnee also appears after the delay, with the projectile's burst heard
/// there then ([`crate::world_sounds::WorldSound::Delivered`]). When a session flies them
/// ([`GameplayWorld::set_carriers_flown`], T09-311) the projectile is launched at that time instead,
/// along the launch velocity at its speed and with the configured life after a touch, and the
/// spawnee appears where it ends ([`GameplayWorld::deliver_carried`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpawnEffect {
    /// `sfx_fSpawnDelay`, seconds.
    pub delay: f32,
    /// An effect, a sound or a projectile is configured.
    pub active: bool,
    /// `sfxc_pefEffect`: the `.pfx` file of the effect, when it names one.
    pub effect: Option<String>,
    /// `sfxc_pbsSound`: the sound of the effect, when it names one.
    pub sound: Option<String>,
    /// `sfxc_idNoAnimAttachment`: where on a spawn source a spawnee leaves it.
    pub source_attachment: Option<String>,
    /// `sfxc_idSpawnSourceAnimation`: the animation a spawn source plays to let a spawnee go.
    #[serde(default)]
    pub source_animation: Option<String>,
    /// `sfxc_idSpawneeAnimation`: the animation a new spawnee plays before its brain starts.
    #[serde(default)]
    pub spawnee_animation: Option<String>,
    /// `sfxc_fSpawnSourceStopChance`: the chance a spawn source brakes to let a spawnee go.
    #[serde(default)]
    pub source_stop_chance: f32,
    /// `sfxc_bShouldMatchThrowDir`: a spawn source turns to where it throws.
    #[serde(default)]
    pub source_matches_throw: bool,
    /// `sfxc_pgppProjectileParams`: the file of the projectile that carries the spawnee.
    pub carrier: Option<String>,
    /// `sfxc_fProjectileLifeAfterTouch`: seconds the carrying projectile lives after its first touch
    /// (negative: until its own life time).
    #[serde(default = "no_life_after_touch")]
    pub life_after_touch: f32,
}

/// `sfxc_fProjectileLifeAfterTouch` when the configuration does not say.
fn no_life_after_touch() -> f32 {
    -1.0
}

/// How long past its life time a carrying projectile is waited for.
const CARRIER_GRACE_SECONDS: f64 = 2.0;

/// The attachment of a spawn source when the configuration names none.
const DEFAULT_SOURCE_ATTACHMENT: &str = "Barrel01";

/// A one-shot particle effect the game started (a spawn effect, `docs/re/spawner-spawn-side.md`
/// section 6: the original's `CSimpleEffectEntity` at the effect placement), for the presentation
/// layer to show: it is taken with [`GameplayWorld::take_effect_events`] and plays out by itself.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EffectEvent {
    /// The `.pfx` file.
    pub effect: String,
    /// Where it plays.
    pub position: Vec3,
    /// Which way it faces (its forward axis is -Z).
    pub rotation: Quat,
    /// Its size factor (`sfxc_fEffectStretch`, 1 in every retail configuration).
    pub stretch: f32,
}

/// A spawnee whose spawn effect is still playing (the original's spawn delayer).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DelayedSpawn {
    due: f64,
    spawner: EntityId,
    template: Arc<Record>,
    origin: Placement,
    launch: Launch,
    /// The projectile that carries it.
    carrier: Option<String>,
    /// `sfxc_fProjectileLifeAfterTouch` of its configuration.
    #[serde(default = "no_life_after_touch")]
    life_after_touch: f32,
}

/// A carrying projectile for the session to fly ([`GameplayWorld::take_carrier_launches`]): give it
/// the `token` ([`crate::projectile::ProjectileWorld::set_delivery`]) and, when it ends, hand the
/// token and the place back to [`GameplayWorld::deliver_carried`].
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CarrierLaunch {
    /// Which spawnee it carries.
    pub token: u64,
    /// The projectile file's class.
    pub class: crate::projectile::ProjectileClass,
    /// Where it starts: at the marker, off its floor ([`crate::projectile::clear_of_floor`]).
    pub position: Vec3,
    /// How far above a floor its body has to start, metres.
    #[serde(default = "crate::projectile::probe_radius")]
    pub rise: f32,
    /// The way it flies (a unit vector).
    pub direction: Vec3,
    /// How fast: the length of the launch velocity.
    pub speed: f32,
    /// `en_fProjectileLifeAfterTouch`.
    pub life_after_touch: f32,
    /// The radius of the ball that stands for its body (`ball_in`).
    #[serde(default = "crate::projectile::probe_radius")]
    pub ball: f32,
    /// The spawn source if there is one, else the spawner.
    pub owner: EntityId,
}

/// How a new spawnee leaves its spawner (`SpawnOneSpawnee` rule 8).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Launch {
    /// The velocity the launcher gave it (zero without one).
    velocity: Vec3,
    /// A launcher gave that velocity.
    launched: bool,
    /// The spawner's `en_bAutoFallDown`.
    auto_fall: bool,
    /// It left a spawn source in the air and falls from there.
    dropped: bool,
}

impl Launch {
    fn of(extras: &SpawnExtras, velocity: Vec3) -> Self {
        Self {
            velocity,
            launched: extras.launcher.is_some(),
            auto_fall: extras.auto_fall,
            dropped: false,
        }
    }
}

/// The templates a multi-spawner chooses among (`CMultiSpawnerProperties`, spec section 10): the
/// ones that exist and are marked as multi-spawner templates, with their weights.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct MultiTemplates {
    pub(super) templates: Vec<(Arc<Record>, u32)>,
    /// `ep_bRandomizeTemplateOrder`.
    pub(super) randomise: bool,
    /// The multi-spawner's own `ep_fRndBase`.
    pub(super) rnd: f32,
}

/// How many of a level's spawners have each placement feature resolved (diagnostics and the
/// data-gated census, [`GameplayWorld::spawn_feature_counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpawnFeatureCounts {
    /// Every recognised spawner.
    pub spawners: usize,
    /// Spawners with a formation: line, V, pie slice, rectangle, markers.
    pub formations: [usize; 5],
    /// Spawners with a launcher: cone, markers.
    pub launchers: [usize; 2],
    /// Spawners with `en_bAutoFallDown`.
    pub auto_fall: usize,
    /// Multi-spawners with at least one usable template, and their templates in all.
    pub multi_spawners: usize,
    /// The templates of those.
    pub multi_templates: usize,
    /// Spawners with a spawn effect configuration stored in the level.
    pub inline_effects: usize,
    /// Spawners with an external `.sfc` configuration.
    pub file_effects: usize,
    /// Spawners whose configuration delays the spawnee (needs [`GameplayWorld::resolve_spawn_effects`]
    /// for the external ones).
    pub delaying_effects: usize,
    /// Placed puppets linked to a death spawner.
    pub death_spawner_links: usize,
}

/// One spawner's design numbers and progress, for diagnostics ([`GameplayWorld::spawner_infos`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnerInfo {
    /// The spawner's entity.
    pub entity: EntityId,
    /// Where its copies appear.
    pub position: Vec3,
    /// The template's own `.ep` path, when the template is a puppet.
    pub template_params: Option<String>,
    /// `ep_ctGroup`.
    pub group: i32,
    /// `ep_ctTotal`.
    pub total: i32,
    /// `ep_fDelayInitial`.
    pub delay_initial: f32,
    /// `ep_fDelaySingle`.
    pub delay_single: f32,
    /// `ep_fDelayGroup`.
    pub delay_group: f32,
    /// `ep_fSpawneeDeathDelay`.
    pub delay_death: f32,
    /// `en_scltSpawneeCountLimitType`.
    pub limit_type: i32,
    /// The procedure it runs (`None`: never started).
    pub kind: Option<String>,
    /// How many spawnees it has made.
    pub spawned: u32,
    /// How many of them were credited dead or picked.
    pub killed: u32,
    /// The chapter it was placed for (`SBaseEntity.1`), when it names one.
    pub chapter: Option<EntityId>,
}

/// Which script command started a [`SpawnerRuntime`] (`spawner-state-machine.md` section 4: "the
/// procedure is chosen by the script command, not by data") — `en_stSpawningType` 1-5. A
/// spawner only ever asked for `SpawnOne` has no runtime of its own (module docs on
/// [`GameplayWorld::trigger_spawner_spawn_one`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum SpawnerKind {
    /// `SpawnSimple`: make `total` spawnees one by one.
    Simple,
    /// `SpawnGroup`: make `group`-sized groups, one group per command
    /// (`en_ctGroupsToSpawn`/[`SpawnerRuntime::groups_to_spawn`] counts the still-queued commands).
    Group,
    /// `SpawnMaintainGroup`: keep `group` spawnees alive until `total` have been made in all.
    MaintainGroup,
    /// `RespawnByGroup`: make a group, wait until every member of it has died, make the next.
    RespawnByGroup,
    /// A running procedure that `SpawnOne` took over: what was pending still runs, and every
    /// entry makes one spawnee and stops.
    SpawnOne,
}

/// The stored state number of `SpawnerState` (`spawner-state-machine.md` section 2) — only the
/// numbers code acts on. The number says which function ran last, not what is pending
/// ([`Think`] says that).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum State {
    /// 0: nothing pending, waiting for a command or a poke.
    Idle,
    /// 1: waiting for the spawn source to release the spawnee.
    Source,
    /// 3: make the spawnee (`SpawnSourceAndSpawnEffect`).
    Spawn,
    /// 5: the slot check (`SpawnEntityProcedure`).
    Slot,
    /// 6: simple/group entry (`SimpleSpawnerEntryPoint`).
    Simple,
    /// 7: wait the single delay, then spawn (`DelaySingleAndSpawn`).
    Single,
    /// 8: wait `en_fSpawneeDeathDelay` (`WaitSpawneeDeathDelay`).
    DeathDelay,
    /// 9: maintain group, waiting for a death.
    WaitDeath,
    /// 10: maintain-group entry.
    Maintain,
    /// 11: respawn by group, waiting for all of the group to die (`WaitAllSpawneesToDie`).
    WaitAll,
    /// 12: respawn-by-group entry.
    Rbg,
    /// 15: refused, retry in [`SLOT_RETRY_SECONDS`] (`SkipSpawning`).
    Retry,
}

/// The one pending think of a spawner: what runs when it is due.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Think {
    /// The function of a state `SetState` entered.
    Run(State),
    /// `StartSpawning` (its whole body is `SetState(5)`).
    StartSpawning,
    /// `CommonEntryPoint`.
    CommonEntry,
    /// The direct path of `SpawnOne` inside `CommonEntryPoint`: one spawnee, at once.
    Direct,
}

/// Which spawnee of its run one is.
#[derive(Clone, Copy, Default)]
struct Turn {
    /// How many came before it.
    index: usize,
    /// How many the run makes.
    total: usize,
    /// How many a group has.
    group: usize,
    /// The session's multiplier makes more of them than the level has.
    multiplied: bool,
}

impl Turn {
    /// Its place and how many there are, for a formation or a launcher: one of the whole run, or,
    /// `in_groups`, of a group. A multiplied spawner fills the places of its group again and again
    /// (T09-949, `docs/re/spawner-spawn-side.md` section 2).
    fn in_formation(self, in_groups: bool) -> (usize, usize) {
        if self.multiplied {
            let group = self.group.max(1);
            (self.index % group, group)
        } else if in_groups {
            (self.index, self.group)
        } else {
            (self.index, self.total)
        }
    }
}

impl SpawnerRuntime {
    /// Which one its next spawnee is.
    fn turn(&self) -> Turn {
        Turn {
            index: self.spawned as usize,
            total: self.total as usize,
            group: self.group as usize,
            multiplied: self.times > 1,
        }
    }
}

/// One spawner's own running procedure (module docs), advanced by
/// [`GameplayWorld::think_spawners`] once one of the `trigger_spawner_*` methods starts it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct SpawnerRuntime {
    pub(super) entity: EntityId,
    template: Arc<Record>,
    position: Vec3,
    rotation: [f32; 4],
    pub(super) kind: SpawnerKind,
    extras: Arc<SpawnExtras>,
    state: State,
    /// What runs next and at which spawner-clock time (seconds): the original's one pending think.
    think: Option<(Think, f64)>,
    /// `en_ctInitialTotal * multiplier` (`mechanism-classes-spawners.md` section 6): the
    /// difficulty/player-count-scaled count, resolved once at trigger time.
    total: u32,
    /// `en_ctInitialGroup`, **not** scaled: the cadence that picks [`Self::delay_single`] vs
    /// [`Self::delay_group`] between spawnees, and — for the maintain-group and respawn-by-group
    /// kinds — how many are kept alive or made per group.
    group: u32,
    delay_initial: f32,
    delay_single: f32,
    delay_group: f32,
    /// `en_fSpawneeDeathDelay` (section 7): only read in [`State::DeathDelay`].
    delay_death: f32,
    limit_type: i32,
    /// `en_fPuppetLagFactor` (1 in every stored spawner).
    lag_factor: f32,
    spawned: u32,
    /// `en_ctKilledSpawnees`: every credited death or pick of one of this spawner's own spawnees.
    killed: u32,
    /// `en_iMultiplier`: how many spawnees make one `One...` event (0 in an old save means 1).
    #[serde(default)]
    times: u32,
    /// `en_ctInitialGroup`: the group the `Group...` events count, whatever group the multiplied
    /// procedure keeps alive (0 in an old save means `group`).
    #[serde(default)]
    event_group: u32,
    /// `SpawnerKind::Group` only: `en_ctGroupsToSpawn`, the number of `SpawnGroup` commands
    /// still owed a group (section 4/8).
    groups_to_spawn: u32,
    /// `SpawnerKind::RespawnByGroup` only: `en_bRBGSpawnerIsSpawningGroup`.
    rbg_flag: bool,
    /// `en_bIgnoreMax` (the "ignore max" tweak): the lag-factor gate does not refuse this spawner.
    #[serde(default)]
    ignore_max: bool,
    /// Set for a spawner whose delays the enemy multiplier replaced (T09-782): its shortest single
    /// delay (`en_fMinDelay`) and when it was started, by the spawner clock.
    #[serde(default)]
    pace: Option<(f32, f64)>,
}

/// What the tweaks of a spawner change when it starts under a multiplier (T09-345).
struct TweakedStart {
    ignore_max: bool,
    extras: SpawnExtras,
}

impl TweakedStart {
    fn of(setup: &SpawnerSetup) -> Self {
        let t = &setup.tweaks;
        let mut extras = (*setup.extras).clone();
        // A spawner that is not multiplied has no crowd to throw apart: the cone is dropped.
        if let Some([min_pitch, max_pitch, angle_h, min_velocity, max_velocity]) =
            t.cone.filter(|_| !t.no_multiplier)
        {
            extras.random_cone = Some(Launcher::Cone {
                min_pitch,
                max_pitch,
                angle_h,
                min_velocity,
                max_velocity,
            });
        }
        if let Some((r, p)) = t.placement {
            extras.origin = Some(Placement {
                rotation: Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize(),
                position: Vec3::new(p[0], p[1], p[2]),
            });
        }
        if t.null_launcher {
            extras.launcher = None;
        }
        if let Some(y) = t.add_to_y {
            extras.add_to_y = y;
        }
        Self {
            ignore_max: t.ignore_max,
            extras,
        }
    }
}

impl SpawnerRuntime {
    /// The group the `Group...` events count.
    fn event_group(&self) -> u32 {
        if self.event_group == 0 {
            self.group.max(1)
        } else {
            self.event_group
        }
    }

    /// Everything spawned and nothing left to do: [`GameplayWorld::running_spawner_count`] does not
    /// count it, and a further command on it is a no-op for good (`en_stSpawningType` is never reset).
    fn finished(&self) -> bool {
        self.state == State::Idle && self.spawned >= self.total
    }

    /// Replace the pending think (the scheduler keeps one per entity, `spawner-state-machine.md`
    /// section 3).
    fn schedule(&mut self, think: Think, due: f64) {
        self.think = Some((think, due));
    }

    /// `SetState(n)`: store the state and, for the states that have a function, schedule it one hop
    /// ahead (state 15: [`SLOT_RETRY_SECONDS`]); 0 and 9 schedule nothing.
    fn set_state(&mut self, state: State, now: f64) {
        self.state = state;
        match state {
            State::Idle | State::WaitDeath => {}
            State::Retry => {
                self.schedule(Think::Run(state), now + f64::from(SLOT_RETRY_SECONDS));
            }
            _ => self.schedule(Think::Run(state), now + f64::from(HOP_SECONDS)),
        }
    }

    /// `CommonEntryPoint`, steps 7 and 9: the procedure the command chose.
    fn common_entry(&mut self, now: f64) {
        if self.spawned >= self.total {
            self.set_state(State::Idle, now);
            return;
        }
        match self.kind {
            SpawnerKind::Simple => self.set_state(State::Simple, now),
            SpawnerKind::Group if self.groups_to_spawn > 0 => self.set_state(State::Simple, now),
            SpawnerKind::Group => self.set_state(State::Idle, now),
            SpawnerKind::MaintainGroup => self.set_state(State::Maintain, now),
            SpawnerKind::RespawnByGroup => self.set_state(State::Rbg, now),
            SpawnerKind::SpawnOne => {
                self.set_state(State::Idle, now);
                self.schedule(Think::Direct, now);
            }
        }
    }

    /// The delay table of the simple entry (`spawner-state-machine.md` section 7), also the
    /// respawn-by-group table's last two rows: the initial delay before the first spawnee, the
    /// group delay at the start of a group, the single delay inside one.
    fn simple_delay(&self) -> f32 {
        // `SpawnOne` made the cadence's group 1: every later spawnee starts a group.
        let group = match self.kind {
            SpawnerKind::SpawnOne => 1,
            _ => self.group.max(1),
        };
        if self.spawned == 0 {
            self.delay_initial
        } else if self.spawned.is_multiple_of(group) {
            self.delay_group
        } else {
            self.delay_single
        }
    }

    /// The function of the entry and wait states: schedule the next think (`StartSpawning` or
    /// `CommonEntryPoint`) after the state's delay, or move on to another state.
    fn run_state(&mut self, state: State, now: f64) {
        let after = |delay: f32| now + f64::from(delay.max(0.0));
        match state {
            State::Simple => self.schedule(Think::StartSpawning, after(self.simple_delay())),
            State::Single => self.schedule(Think::StartSpawning, after(self.delay_single)),
            State::DeathDelay => self.schedule(Think::CommonEntry, after(self.delay_death)),
            State::Maintain => {
                let group = self.group.max(1);
                if self.spawned == 0 {
                    self.schedule(Think::StartSpawning, after(self.delay_initial));
                } else if self.spawned < group {
                    self.schedule(Think::StartSpawning, after(self.delay_single));
                } else if self.spawned.saturating_sub(self.killed) < group {
                    self.set_state(State::Single, now);
                } else {
                    self.set_state(State::WaitDeath, now);
                }
            }
            State::Rbg => {
                if self.spawned == 0 {
                    self.rbg_flag = true;
                    self.schedule(Think::StartSpawning, after(self.delay_initial));
                } else if !self.rbg_flag {
                    self.set_state(State::WaitAll, now);
                } else {
                    self.schedule(Think::StartSpawning, after(self.simple_delay()));
                }
            }
            State::WaitAll => {
                // `WaitAllSpawneesToDie`'s own immediate check: every member already dead.
                if self.killed >= self.spawned {
                    self.rbg_flag = true;
                    self.common_entry(now);
                }
            }
            State::Retry => self.common_entry(now),
            State::Idle | State::Source | State::Spawn | State::Slot | State::WaitDeath => {}
        }
    }

    /// `EntitySpawnedInternalNotification`, after the spawn events (section 8).
    fn after_spawn_events(&mut self, now: f64, curves: &SpawnCurves) {
        if let Some((min_delay, started)) = self.pace {
            self.delay_single = curves.single_delay((now - started) as f32, min_delay);
        }
        let multiple = self.spawned.is_multiple_of(self.group.max(1));
        match self.kind {
            SpawnerKind::Group if multiple => {
                self.groups_to_spawn = self.groups_to_spawn.saturating_sub(1);
            }
            SpawnerKind::RespawnByGroup if self.rbg_flag && multiple => self.rbg_flag = false,
            _ => {}
        }
    }
}

/// The world info's spawn slot bookkeeping (`spawner-state-machine.md` section 10,
/// `mechanism-classes-world-info.md` section 3): the waiting containers, the enemy lag factor and
/// the numbers `IsSpawningAllowed` compares.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct SpawnSlots {
    /// The waiting container of each limit type, evil, good, misc ([`container_of`]): every active
    /// spawner of that type in order of arrival.
    waiting: [Vec<EntityId>; 3],
    /// `en_fEnemyLagFactor`: a load estimate raised by every evil spawn and lowered when the
    /// spawnee dies.
    lag: f32,
    /// `GetEnemyMultiplier()`: the session's enemy multiplier. At 1 (single player) the lag-factor
    /// gate is off and the container counts, which are always 0, decide.
    multiplier: i32,
    /// The level's limit of evil spawnees at once out of `ChapterMaxes.txt` (T09-788,
    /// [`crate::chapter_maxes`]); `None` leaves it to the current chapter's own.
    level_limit: Option<LevelLimit>,
    /// `sgp_iEnemyMaxMultiplier`, per cent: what the level's limit is scaled by.
    max_multiplier: i32,
    /// The level is one of the three arenas (`7_3` to `7_5`), whose spawners the original never
    /// multiplies (T09-560, [`is_arena_level`]).
    arena_level: bool,
    /// How the multiplier changes a spawner ([`GameplayWorld::set_spawn_curves`], T09-782).
    curves: SpawnCurves,
}

/// The levels whose every spawner the original's code sets to "no multiplier" before it reads the
/// tweak table (`docs/re/mechanism-classes-spawner-tweaks.md` section 4): the three stadiums. The
/// case of `level` does not matter.
#[must_use]
pub fn is_arena_level(level: &str) -> bool {
    [
        "7_3_arenas_desertstadium",
        "7_4_arenas_junglestadium",
        "7_5_arenas_lavastadium",
    ]
    .iter()
    .any(|arena| arena.eq_ignore_ascii_case(level))
}

impl Default for SpawnSlots {
    fn default() -> Self {
        Self {
            waiting: [Vec::new(), Vec::new(), Vec::new()],
            lag: 0.0,
            multiplier: 1,
            level_limit: None,
            max_multiplier: 100,
            arena_level: false,
            curves: SpawnCurves::default(),
        }
    }
}

/// `IsSpawningAllowed`'s limit when the lag-factor gate has nothing better (section 9).
const DEFAULT_LAG_LIMIT: f32 = 30.0;

/// Whether `setup` picks what it makes from a list of templates.
fn is_multi(setup: &SpawnerSetup) -> bool {
    setup
        .template
        .find(&MemberKey::named("SMultiSpawnerProperties", "2"))
        .is_some()
}

/// Whether what `setup` makes are enemies, and whether a death spawner they carry counts in the kills total. A
/// multi-spawner's template is no puppet: the original counts it by the spawner's own limit type (3, evil) instead of an
/// alignment.
fn made_of(setup: &SpawnerSetup) -> (bool, bool) {
    if is_multi(setup) {
        return (setup.limit_type == 3, false);
    }
    let alignment = setup
        .template
        .find(&MemberKey::named("SPuppetEntity", "en_baAlignment"));
    let evil = matches!(alignment, Some(RecordValue::Int(1)));
    (evil, evil || alignment.is_none())
}

impl GameplayWorld {
    /// Every recognised spawner, idle until [`Self::trigger_spawner_simple`] (T09-018's own
    /// diagnostic/test surface, and the data-gated "spawners per level" count).
    #[must_use]
    pub fn spawner_count(&self) -> usize {
        self.spawner_setups.len()
    }

    /// Every spawner id [`Self::spawn_records`] recognised, in no particular order (T09-072's own
    /// entry point to find them: it reads the level's macro script, not this list, to know
    /// *which* spawner a `SpawnSimple` command names — this is for tests and diagnostics).
    pub fn spawner_ids(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.spawner_setups.keys().copied()
    }

    /// The level's enemy count, the second number of the statistics screen's kills (`CalculateGameTotalStats`):
    /// every evil puppet placed live counts 1, and every spawner that makes evil puppets
    /// counts what it will make (its total scaled like a started spawner's, [`Effective::spawn_count`]).
    /// A multi-spawner of the evil limit type counts too (`1_1_jungle`'s dropship soldiers were
    /// missing from the total).
    ///
    /// A death spawner does not count by itself but with each enemy, prop or static model that
    /// carries it: 1 for each of them if it makes evil puppets (T09-937). That is the original's
    /// rule, one that makes two enemies included; the totals are those its own recordings of four
    /// levels name.
    #[must_use]
    pub fn kills_total(&self) -> u32 {
        let of_templates = self
            .spawner_setups
            .values()
            .filter_map(|s| self.death_spawner_of(&s.template));
        let on_death: BTreeSet<EntityId> = (self.placed_deaths.iter().map(|&(s, _)| s))
            .chain(of_templates)
            .collect();
        let placed = self.placed_deaths.iter().filter(|(_, counts)| *counts);
        let mut total = placed.fold(self.placed_enemies, |sum, &(s, _)| {
            sum.saturating_add(self.made_by_deaths(s, 1, 0))
        });
        for (id, setup) in &self.spawner_setups {
            if on_death.contains(id) {
                continue;
            }
            let makes = self.total_of(setup);
            let (enemies, carries_on) = made_of(setup);
            if enemies {
                total = total.saturating_add(makes);
            }
            if carries_on && let Some(next) = self.death_spawner_of(&setup.template) {
                total = total.saturating_add(self.made_by_deaths(next, makes, 0));
            }
        }
        total
    }

    /// How many `setup` makes in all in the running game.
    fn total_of(&self, setup: &SpawnerSetup) -> u32 {
        self.spawner_total(
            setup,
            self.multiplier_plan(setup).as_ref(),
            &self.spawn_effective,
        )
    }

    /// What the death spawner `id`, carried by `carriers`, adds to the kills total, what the ones
    /// it makes carry included.
    fn made_by_deaths(&self, id: EntityId, carriers: u32, depth: u32) -> u32 {
        // A chain that goes round never ends by itself.
        const DEEPEST: u32 = 8;
        let Some(setup) = self.spawner_setups.get(&id) else {
            return 0;
        };
        if is_multi(setup) || depth >= DEEPEST {
            return 0;
        }
        let (enemies, carries_on) = made_of(setup);
        let own = if enemies { carriers } else { 0 };
        let next = match self.death_spawner_of(&setup.template) {
            Some(next) if carries_on => self.made_by_deaths(next, self.total_of(setup), depth + 1),
            _ => 0,
        };
        own.saturating_add(next)
    }

    /// Note which death spawners the level's own puppets, props and static models carry
    /// ([`Self::kills_total`]): what breaks or dies forgets its own.
    pub(super) fn collect_placed_deaths(&mut self) {
        let carried = self.death_spawners.iter().map(|(id, &spawner)| {
            let harmless = self
                .puppets
                .get(id)
                .is_some_and(|p| p.alignment != Alignment::Evil);
            (spawner, !harmless)
        });
        let scenery = self.scenery_death_spawners().map(|s| (s, true));
        self.placed_deaths = carried.chain(scenery).collect();
    }

    /// One line per recognised spawner for diagnostics (`ss2-app --demo-compare`'s `spawners.csv`):
    /// where it is, what it makes, its design numbers and what it has done so far.
    #[must_use]
    pub fn spawner_infos(&self) -> Vec<SpawnerInfo> {
        self.spawner_setups
            .values()
            .map(|s| {
                let runtime = self.spawners.iter().find(|r| r.entity == s.entity);
                SpawnerInfo {
                    entity: s.entity,
                    position: s.position,
                    template_params: match s
                        .template
                        .find(&MemberKey::named("SPuppetEntity", "en_pppPuppetParams"))
                    {
                        Some(RecordValue::File(p) | RecordValue::Text(p)) => Some(p.clone()),
                        _ => None,
                    },
                    group: s.ct_group,
                    total: s.ct_total,
                    delay_initial: s.delay_initial,
                    delay_single: s.delay_single,
                    delay_group: s.delay_group,
                    delay_death: s.delay_death,
                    limit_type: s.limit_type,
                    kind: runtime.map(|r| format!("{:?}", r.kind)),
                    spawned: runtime.map_or(0, |r| r.spawned),
                    killed: runtime.map_or(0, |r| r.killed),
                    chapter: self.chapters.linked.get(&s.entity).copied(),
                }
            })
            .collect()
    }

    /// How many spawner procedures are currently running (not yet finished; one that went idle
    /// between two queued groups still counts).
    #[must_use]
    pub fn running_spawner_count(&self) -> usize {
        self.spawners.iter().filter(|s| !s.finished()).count()
    }

    /// The session's enemy multiplier (`sgp_iEnemyMultiplier`, T09-053 feeds it): above 1 the
    /// spawn slot check becomes the lag-factor gate (module docs). 1 until set; never below 1.
    pub fn set_enemy_multiplier(&mut self, multiplier: i32) {
        self.slots.multiplier = multiplier.max(1);
    }

    /// The curves an enemy multiplier sets the spawners up by (T09-782,
    /// [`crate::spawner_multiplier`]); the retail file's until set.
    pub fn set_spawn_curves(&mut self, curves: SpawnCurves) {
        self.slots.curves = curves;
    }

    /// Tell the world which level it is (T09-560, [`is_arena_level`]): in the three arenas the original
    /// gives every spawner the "no multiplier" result, so the count a spawner makes there never
    /// scales with the players.
    pub fn set_arena_level(&mut self, arena: bool) {
        self.slots.arena_level = arena;
    }

    /// The level's limit of evil spawnees at once under an enemy multiplier (T09-788,
    /// [`crate::chapter_maxes`]); `None`: the current chapter's own, else 30.
    pub fn set_level_spawn_limit(&mut self, limit: Option<LevelLimit>) {
        self.slots.level_limit = limit;
    }

    /// The session's "enemy max multiplier" option (`sgp_iEnemyMaxMultiplier`), per cent: it scales the
    /// level's limit.
    pub fn set_enemy_max_multiplier(&mut self, percent: i32) {
        self.slots.max_multiplier = percent;
    }

    #[cfg(test)]
    pub(crate) fn enemy_multipliers(&self) -> (i32, i32) {
        (self.slots.multiplier, self.slots.max_multiplier)
    }

    /// The session's two multiplier options as `before` has them (T09-930).
    pub(super) fn keep_enemy_multiplier_of(&mut self, before: &Self) {
        self.slots.multiplier = before.slots.multiplier;
        self.slots.max_multiplier = before.slots.max_multiplier;
    }

    /// How many evil spawnees the lag-factor gate allows at once.
    fn lag_limit(&self) -> f32 {
        match self.slots.level_limit {
            Some(limit) => limit.at(self.slots.max_multiplier) as f32,
            None => self
                .current_chapter_evil_limit()
                .map_or(DEFAULT_LAG_LIMIT, |limit| limit as f32),
        }
    }

    /// The world info's lag factor (`en_fEnemyLagFactor`): diagnostics and tests.
    #[must_use]
    pub fn enemy_lag_factor(&self) -> f32 {
        self.slots.lag
    }

    /// No enemy lives: the lag factor starts from nothing again (T09-791; the original does it in every step, in
    /// `PuppetWithFoeExists`). A spawnee is counted when its spawn effect begins and lives only when that ends, so
    /// the first of a fight is forgotten, and one more than the limit can be alive.
    pub(super) fn forget_enemy_lag(&mut self) {
        self.slots.lag = 0.0;
    }

    /// How many spawners wait in the world info's containers (evil, good, misc).
    #[must_use]
    pub fn spawn_slot_waiting(&self) -> [usize; 3] {
        [
            self.slots.waiting[0].len(),
            self.slots.waiting[1].len(),
            self.slots.waiting[2].len(),
        ]
    }

    /// Whether nothing multiplies `setup`: a "misc" spawner, an arena, a "no multiplier" tweak.
    fn never_multiplied(&self, setup: &SpawnerSetup) -> bool {
        setup.limit_type == 4
            || self.slots.arena_level
            || self.slots.multiplier >= 2 && setup.tweaks.no_multiplier
    }

    /// What the session's enemy multiplier makes of `setup` (T09-782, [`crate::spawner_multiplier`]);
    /// `None` below a multiplier of 2 and for a spawner nothing multiplies.
    fn multiplier_plan(&self, setup: &SpawnerSetup) -> Option<Plan> {
        if self.slots.multiplier < 2 || self.never_multiplied(setup) {
            return None;
        }
        let extras = &setup.extras;
        let spawnee = self.spawnee_of(&setup.template);
        let places = (extras.formation.is_some() || extras.launcher.is_some()).then(|| {
            let mut formation = extras.formation.as_ref();
            let mut markers = 0;
            if let Some(Launcher::Markers { list, .. }) = &extras.launcher {
                markers = list.items.len() as u32;
                // The first marker's own formation takes the spawner's place.
                formation = extras.launcher_formation.as_ref().or(formation);
            }
            Places {
                formation: formation.map(|f| f.shape.places(spawnee.size)),
                markers,
            }
        });
        let stored = Stored {
            total: setup.ct_total.max(1) as u32,
            group: setup.ct_group.max(1) as u32,
            single: setup.delay_single.max(0.0),
            evil: setup.limit_type == 3,
            launcher: extras.launcher.is_some(),
            places,
        };
        Some(Plan::new(
            &self.slots.curves,
            self.slots.multiplier,
            &stored,
            &Spawnee {
                ignore_cant_move: setup.tweaks.ignore_cant_move,
                ..spawnee
            },
            setup.tweaks.multiplier_factor,
        ))
    }

    /// What `template` says about the enemy a spawner makes; its health and whether it flies come from
    /// its parameter file ([`Self::resolve_enemy_attacks`]), the stored health is the same for all.
    fn spawnee_of(&self, template: &Record) -> Spawnee {
        let find = |name: &str| template.find(&MemberKey::named("SPuppetEntity", name));
        let file = |name: &str| match find(name) {
            Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
            _ => None,
        };
        let params = super::template_model_params(template);
        let stem = params
            .as_deref()
            .and_then(|p| p.rsplit(['/', '\\']).next())
            .and_then(|name| name.split('.').next())
            .unwrap_or_default();
        let keeps_delays = ["worm", "spawner"]
            .iter()
            .any(|name| stem.eq_ignore_ascii_case(name));
        let resolved = params
            .map(|p| (p, file("en_pcbCharacterBehavior")))
            .and_then(|key| self.resolved_cache.get(&key));
        let health = resolved
            .and_then(|r| r.body?.max_health)
            .or_else(|| match find("en_slHealthMax") {
                Some(RecordValue::Int(v)) => Some(*v as f32),
                _ => None,
            })
            .unwrap_or(100.0);
        Spawnee {
            made: Made::of_class(&template.class),
            health: health as i32,
            flies: resolved
                .and_then(|r| r.motion)
                .is_some_and(|m| m.abilities & crate::motion::MA_FLY != 0),
            moving_range: match find("en_fAllowedMovingRange") {
                Some(RecordValue::Float(v)) => *v as f32,
                _ => -1.0,
            },
            ignore_cant_move: false,
            keeps_delays,
            size: resolved.map_or(1, |r| r.enemy_size),
        }
    }

    /// How many `setup` makes in all: `plan` times its count, else the count with the co-op step of
    /// `effective` (1 unless a caller sets one).
    fn spawner_total(
        &self,
        setup: &SpawnerSetup,
        plan: Option<&Plan>,
        effective: &Effective,
    ) -> u32 {
        let base = setup.ct_total.max(0) as u32;
        match plan {
            Some(plan) => base.saturating_mul(plan.times),
            None if self.never_multiplied(setup) => base,
            None => effective.spawn_count(base),
        }
    }

    /// Start a fresh spawner run of `kind` (shared by all four `trigger_spawner_*` methods below:
    /// section 4's command bodies all begin "only if type is 0"). Scales the design total by
    /// [`Effective::spawn_count`] (count/difficulty/player-count scaling,
    /// `mechanism-classes-spawners.md` section 6) — **except** for a "misc"-limited spawner
    /// (`en_scltSpawneeCountLimitType` 4), which the original's own `GetMultiplier` never scales.
    /// Returns `false` for an id this world never recognised as a spawner, one already running
    /// *any* procedure (including a finished one — only [`Self::trigger_spawner_group`] queues
    /// another group on a running spawner), or a scaled total of `0`. The first
    /// `CommonEntryPoint` registers the spawner with the world info's waiting container of its
    /// type (`INeedSpawnSlot`) and runs the entry the kind chooses, whose function runs one hop
    /// later.
    fn start_spawner(
        &mut self,
        spawner: EntityId,
        effective: &Effective,
        kind: SpawnerKind,
    ) -> bool {
        // `SpawnOne` leaves the spawner's type set: no command starts it afterwards.
        if self.spawners.iter().any(|s| s.entity == spawner)
            || self.spawn_one_count.contains_key(&spawner)
        {
            return false;
        }
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            return false;
        };
        // T09-345: the tweaks of `spawnertweaks.rsc` are applied by the code that sets a spawner up for a
        // multiplier, which the original skips when the multiplier is below 2 (module docs of
        // `crate::spawner_tweaks`): in a single-player game they change nothing.
        let tweaked = (self.slots.multiplier >= 2 && !setup.tweaks.is_empty())
            .then(|| TweakedStart::of(setup));
        let plan = self.multiplier_plan(setup);
        let times = plan.as_ref().map_or(1, |p| p.times);
        let total = self.spawner_total(setup, plan.as_ref(), effective);
        if total == 0 {
            return false;
        }
        if let Some(log) = &mut self.event_log {
            log.push((
                format!(
                    "Spawner start {kind:?} total={total} group={} initial={:.2}",
                    setup.ct_group, setup.delay_initial
                ),
                Some(spawner),
            ));
        }
        let now = self.spawner_clock;
        let mut runtime = SpawnerRuntime {
            entity: setup.entity,
            template: Arc::clone(&setup.template),
            position: setup.position,
            rotation: setup.rotation,
            kind,
            extras: Arc::clone(&setup.extras),
            state: State::Idle,
            think: None,
            total,
            group: setup.ct_group.max(1) as u32,
            delay_initial: setup.delay_initial.max(0.0),
            delay_single: setup.delay_single.max(0.0),
            delay_group: setup.delay_group.max(0.0),
            delay_death: setup.delay_death.max(0.0),
            limit_type: setup.limit_type,
            lag_factor: 1.0,
            spawned: 0,
            killed: 0,
            times: times.max(1),
            event_group: setup.ct_group.max(1) as u32,
            groups_to_spawn: u32::from(kind == SpawnerKind::Group),
            rbg_flag: false,
            ignore_max: false,
            pace: None,
        };
        // The multiplier set a procedure up, so a tweak does not name the wait between groups.
        let paced = plan.as_ref().is_some_and(|p| p.pace.is_some());
        if let Some(plan) = plan {
            if plan.turret {
                runtime.lag_factor = 0.0;
                runtime.event_group = 1;
                runtime.delay_initial = 0.0;
                runtime.delay_group = 0.0;
                runtime.pace = Some((0.0, now));
            }
            if plan.random_start {
                runtime.delay_initial = self.spawn_fresh.next_fraction() * INITIAL_DELAY_SPREAD;
            }
            if let Some(cone) = plan.cone {
                let mut extras = (*runtime.extras).clone();
                extras.random_cone = Some(cone);
                runtime.extras = Arc::new(extras);
            }
            // A tweak that names the delays keeps its first and its shortest one (below); the
            // procedure, the group and the wait between groups are the multiplier's all the same.
            if let Some(pace) = plan.pace {
                runtime.kind = SpawnerKind::Simple;
                runtime.group = pace.group;
                if pace.keep_alive.is_some() {
                    runtime.kind = SpawnerKind::MaintainGroup;
                }
                runtime.delay_group = pace.group_delay;
                runtime.delay_death = 0.0;
                // One that makes no more than the level says keeps the level's wait inside a group.
                runtime.pace = (plan.times > 1).then_some((pace.min_delay, now));
            }
        }
        if let Some(tweaked) = tweaked {
            // The cone the multiplier gave stays unless the tweak has its own.
            let cone = runtime.extras.random_cone.clone();
            if let Some([shortest, group, initial]) = setup.tweaks.delays {
                runtime.delay_initial = initial.max(0.0);
                if !paced {
                    runtime.delay_group = group.max(0.0);
                }
                if setup.limit_type == 3 && times > 1 {
                    runtime.pace = Some((shortest.max(0.0), now));
                }
            }
            let mut extras = tweaked.extras;
            extras.random_cone = extras.random_cone.or(cone);
            runtime.extras = Arc::new(extras);
            runtime.ignore_max = tweaked.ignore_max;
        }
        if let Some(c) = container_of(setup.limit_type)
            && !self.slots.waiting[c].contains(&spawner)
        {
            self.slots.waiting[c].push(spawner);
        }
        runtime.common_entry(now);
        self.spawners.push(runtime);
        true
    }

    /// `SpawnSimple` (`docs/re/spawner-state-machine.md` sections 4 and 7): start `spawner`'s
    /// **Simple** procedure if it is a recognised, idle spawner (module docs on
    /// `Self::start_spawner`).
    pub fn trigger_spawner_simple(&mut self, spawner: EntityId, effective: &Effective) -> bool {
        self.start_spawner(spawner, effective, SpawnerKind::Simple)
    }

    /// `SpawnGroup` (`spawner-state-machine.md` sections 4, 7 and 8): make one more group of
    /// `ep_ctGroup` spawnees. A fresh (type 0) spawner is started exactly like
    /// [`Self::trigger_spawner_simple`] with one group queued (module docs on
    /// `Self::start_spawner`); a spawner already running `SpawnerKind::Group` just has
    /// another group queued (`en_ctGroupsToSpawn` += 1, section 8) and, if it had gone idle
    /// after its last queued group, is reactivated — paying the group delay next, since going
    /// idle only ever happens right after completing a group (`ReActivateInactiveSpawner` only
    /// re-enters `CommonEntryPoint` from state 0). Returns `false` for an unrecognised spawner,
    /// one running a *different* procedure or already finished (`en_ctTotal` reached), or (a
    /// fresh spawner only) a scaled total of `0`.
    pub fn trigger_spawner_group(&mut self, spawner: EntityId, effective: &Effective) -> bool {
        let now = self.spawner_clock;
        if let Some(runtime) = self.spawners.iter_mut().find(|s| s.entity == spawner) {
            if runtime.kind != SpawnerKind::Group || runtime.finished() {
                return false;
            }
            runtime.groups_to_spawn += 1;
            if runtime.state == State::Idle {
                runtime.common_entry(now);
            }
            return true;
        }
        self.start_spawner(spawner, effective, SpawnerKind::Group)
    }

    /// [`Self::trigger_spawner_group`] on a spawner that nothing has started yet; no other is touched (T08-165).
    pub(super) fn start_spawner_group_once(
        &mut self,
        spawner: EntityId,
        effective: &Effective,
    ) -> bool {
        self.start_spawner(spawner, effective, SpawnerKind::Group)
    }

    /// `SpawnMaintainGroup` (`spawner-state-machine.md` sections 4 and 7): start `spawner`'s
    /// **maintain group** procedure — keep `ep_ctGroup` spawnees alive, topping up a death
    /// (credited through [`Self::credit_spawnee_death`]) after `en_fSpawneeDeathDelay`, until
    /// `en_ctTotal` have been made in all (module docs on `Self::start_spawner`). **Not
    /// modelled**: the command's own multiplier-dependent `en_ctGroup := en_ctInitialTotal`
    /// override (section 4) — this engine's difficulty/player-count scaling is a different
    /// mechanism (`Effective::spawn_count`) and does not set that flag.
    pub fn trigger_spawner_maintain_group(
        &mut self,
        spawner: EntityId,
        effective: &Effective,
    ) -> bool {
        self.start_spawner(spawner, effective, SpawnerKind::MaintainGroup)
    }

    /// `RespawnByGroup` (`spawner-state-machine.md` sections 4 and 7): start `spawner`'s
    /// **respawn by group** procedure — make a group of `ep_ctGroup`, wait until every member of
    /// it has died (credited through [`Self::credit_spawnee_death`]), wait
    /// `en_fSpawneeDeathDelay` more, make the next group, until `en_ctTotal` have been made in
    /// all (module docs on `Self::start_spawner`).
    pub fn trigger_spawner_respawn_by_group(
        &mut self,
        spawner: EntityId,
        effective: &Effective,
    ) -> bool {
        self.start_spawner(spawner, effective, SpawnerKind::RespawnByGroup)
    }

    /// `SpawnOne` (`spawner-state-machine.md` section 4, section 6 step 10): make exactly **one**
    /// spawnee from `spawner`'s own template and return it — no ammo test, no multiplier, no
    /// delay between spawnees and no states. On a spawner with no procedure it is counted like any
    /// other spawn (`OneSpawned` and, its group being 1 from now on, `GroupSpawned` each time,
    /// `AllSpawned` at the total), it makes no more than the spawner's total, its spawn effect
    /// plays first (the answer is then the spawnee made before, if any), and the other commands
    /// do nothing on that spawner afterwards. On a spawner whose procedure runs, the spawnee is
    /// counted into that run, the group of the events and delays becomes 1, and what the procedure had pending still
    /// runs: it makes its spawnee, one more follows at once, and the spawner stops (T09-827).
    /// Returns `None` for an id this world never recognised
    /// as a spawner, one that has made its total, or when the copy itself is refused (module docs
    /// on `Self::spawn_copy`).
    pub fn trigger_spawner_spawn_one(&mut self, spawner: EntityId) -> Option<EntityId> {
        if let Some(i) = self.runtime_index(spawner) {
            let rt = &mut self.spawners[i];
            if rt.spawned >= rt.total {
                return None;
            }
            rt.kind = SpawnerKind::SpawnOne;
            // Only the group the events count becomes 1: the group the formation and the
            // launcher are handed stays.
            (rt.event_group, rt.times) = (1, 1);
            let now = self.spawner_clock;
            self.direct_spawn(i, now, &mut Vec::new());
            return self.last_spawned(spawner);
        }
        let setup = self.spawner_setups.get(&spawner)?;
        let (template, extras) = (Arc::clone(&setup.template), Arc::clone(&setup.extras));
        let base = extras.origin.unwrap_or(Placement {
            rotation: Quat::from_xyzw(
                setup.rotation[0],
                setup.rotation[1],
                setup.rotation[2],
                setup.rotation[3],
            ),
            position: setup.position,
        });
        let total = setup.ct_total.max(1) as usize;
        let group = setup.ct_group.max(1) as usize;
        // Each `SpawnOne` counts as a spawn for the formation's slot (`en_ctSpawned`).
        let k = self.spawn_one_count.entry(spawner).or_insert(0);
        let index = *k as usize;
        if index >= total {
            return None;
        }
        *k += 1;
        // A spawn source gives the origin instead of the spawner and its formation.
        let from_source = self
            .spawn_source_of(spawner)
            .and_then(|source| self.source_placement(source, &extras));
        let (extras, base) = match from_source {
            Some(at) => (Arc::new(without_formation(&extras)), at),
            None => (extras, base),
        };
        let (template, origin, velocity) = self.plan_spawn(
            &extras,
            &template,
            base,
            Turn {
                index,
                total,
                group,
                multiplied: false,
            },
        );
        let launch = Launch {
            dropped: from_source.is_some(),
            ..Launch::of(&extras, velocity)
        };
        let made = if self.effect_delay(&extras).is_some() {
            let before = self.last_spawned(spawner);
            let now = self.spawner_clock;
            self.delay_spawnee(spawner, &extras, template, origin, launch, now);
            before
        } else {
            Some(self.make_spawnee(spawner, &template, origin, launch)?)
        };
        self.raise_spawner_event("OneSpawned", spawner);
        self.raise_spawner_event("GroupSpawned", spawner);
        if index + 1 == total {
            self.raise_spawner_event("AllSpawned", spawner);
        }
        made
    }

    /// `Spawner.SetSpawnSource(entity)`: from now on `spawner`'s spawnees leave `source` (`None`:
    /// its own place again).
    pub(super) fn set_spawn_source(&mut self, spawner: EntityId, source: Option<EntityId>) {
        match source {
            Some(source) => self.spawn_sources.insert(spawner, source),
            None => self.spawn_sources.remove(&spawner),
        };
    }

    /// The puppet `spawner`'s spawnees leave, when a script gave it one and its spawn effect
    /// configuration lets it use it (without one the original logs an error and spawns in place).
    fn spawn_source_of(&self, spawner: EntityId) -> Option<EntityId> {
        let source = *self.spawn_sources.get(&spawner)?;
        let setup = self.spawner_setups.get(&spawner)?;
        let configured = self.spawn_effect(&setup.extras).is_some();
        (configured && self.puppets.contains_key(&source)).then_some(source)
    }

    /// Where a spawnee leaves `source` now: its attachment of the configuration's name, `None`
    /// when the source is dead or gone.
    fn source_placement(&self, source: EntityId, extras: &SpawnExtras) -> Option<Placement> {
        let puppet = self
            .puppets
            .get(&source)
            .filter(|p| p.alive && p.present())?;
        let name = self
            .spawn_effect(extras)
            .and_then(|e| e.source_attachment.as_deref())
            .unwrap_or(DEFAULT_SOURCE_ATTACHMENT);
        let at = puppet
            .model_params()
            .and_then(|p| self.anims.puppet_clips.get(p))
            .and_then(|(clips, _)| clips.rest_attachment(name))
            .unwrap_or_else(|| crate::model_attach::Placement::new(Vec3::ZERO, Quat::IDENTITY))
            .transformed(&puppet.world_from_model());
        Some(Placement {
            rotation: at.rotation,
            position: at.position,
        })
    }

    /// Every spawner with a run whose spawn source has died is told now, not at its next spawn
    /// (T09-114): what waits for the last of its enemies goes on at once. That holds between two
    /// `SpawnGroup` commands too, where it has no spawn pending (T09-827).
    pub(super) fn lose_dead_spawn_sources(&mut self) {
        let lost: Vec<usize> = (self.spawn_sources.iter())
            .filter(|(_, source)| self.puppets.get(source).is_some_and(|p| !p.alive))
            .filter_map(|(&spawner, _)| self.runtime_index(spawner))
            .filter(|&i| self.spawn_source_of(self.spawners[i].entity).is_some())
            .collect();
        for i in lost {
            self.lose_spawn_source(i, self.spawner_clock);
        }
    }

    /// `OnSpawnSourceDied`: everything the spawner still had to make counts as made and killed,
    /// and its run is over.
    fn lose_spawn_source(&mut self, i: usize, now: f64) {
        let rt = &mut self.spawners[i];
        let (spawner, limit_type) = (rt.entity, rt.limit_type);
        let owed = rt.total.saturating_sub(rt.spawned);
        rt.spawned = rt.total;
        rt.set_state(State::Idle, now);
        // Its next spawn may already be due at a later time.
        rt.think = None;
        self.spawn_sources.remove(&spawner);
        for _ in 0..owed {
            self.count_one_gone(spawner, ["OneKilled", "GroupKilled", "AllKilled"]);
        }
        self.release_waiting_slot(spawner, limit_type);
    }

    /// This world's own difficulty/co-op/player-count scaling for a spawner a level script
    /// starts (module docs on `Self::spawn_effective` the field): `PlaySession` calls this
    /// every update from its own `effective_difficulty` so a later difficulty or player-count
    /// change is reflected before the next script-triggered spawn, exactly as
    /// `PlaySession::spawn_gameplay_entities` already did for T09-018's own stopgap.
    pub fn set_spawn_effective(&mut self, effective: Effective) {
        self.spawn_effective = effective;
    }

    /// The co-op enemy strength every puppet reads on each hit it takes (T09-055): the number of
    /// seats connected right now and the session's two strength settings. [`PlaySession`] sets it
    /// every update, so a player who joins or leaves changes the next hit, for enemies already
    /// alive too. [`CoopEnemyStrength::SOLO`] (one seat) is a factor of exactly 1.
    ///
    /// [`PlaySession`]: crate::play::PlaySession
    /// [`CoopEnemyStrength::SOLO`]: crate::damage::CoopEnemyStrength::SOLO
    pub fn set_coop_strength(&mut self, strength: crate::damage::CoopEnemyStrength) {
        for puppet in self.puppets.values_mut() {
            puppet.coop_strength = strength;
        }
    }

    /// How many recognised spawners no level script ever starts: [`Self::boot_macros`] counts the
    /// spawners that no pending macro instance's program names (through `This`, a variable or a
    /// group/`foreach` variable) as the target of `SpawnSimple`/`SpawnGroup`/`SpawnMaintainGroup`/
    /// `RespawnByGroup`/`SpawnOne` (`entities_macros` module docs). **They are left idle**:
    /// `docs/re/spawner-state-machine.md` section 2 says a spawner starts in state 0 and only a
    /// script command moves it — T09-018/T09-072's old fallback of starting every such spawner
    /// itself (1,674 of the retail data's 3,783 before the walk also understood groups) made enemies
    /// appear at load that the original never creates. Diagnostic only; `0` before the chapter
    /// boot runs.
    #[must_use]
    pub const fn spawners_unreferenced(&self) -> usize {
        self.spawners_unreferenced
    }

    /// Count `name` on [`Self::named_event_counts`] and deliver it to the level's own macro
    /// scripts at once (`Self::deliver_macro_event`, `object` is the spawner, exactly as a
    /// detector's own `Activated` names the detector) — the spawn-side events
    /// `mechanism-classes-spawners.md` section 4 describes as immediate, not run through the
    /// general delayed-send queue [`Self::send_event_after`] uses (module docs there): nothing
    /// in the spec puts a delay on them.
    pub(super) fn raise_spawner_event(&mut self, name: &str, spawner: EntityId) {
        if let Some(log) = &mut self.event_log {
            log.push((name.to_string(), Some(spawner)));
        }
        *self.named_event_counts.entry(name.to_string()).or_insert(0) += 1;
        self.deliver_macro_event(name, Some(spawner));
    }

    /// Clone `template`, place the copy at `position`/`rotation` (`spawner-spawn-side.md` section
    /// 1: "the spawner has its origin in `en_qvSpawnOrigin`", here the spawner's own stored
    /// placement), spawn it and register it exactly as a placed entity of the same class
    /// would be ([`Self::build_puppet_runtime`]/[`Self::build_item_runtime`]: health, AI, kill
    /// score, the item/model draw — whatever that class already gets). `None` when
    /// [`ss2_sim::EntityModel::spawn_records`] itself refuses the copy (module docs on
    /// [`ss2_sim::SpawnReport::refused`]: a bug in the template's own class, not expected of the
    /// retail data).
    pub(super) fn spawn_copy(
        &mut self,
        template: &Record,
        position: Vec3,
        rotation: [f32; 4],
    ) -> Option<EntityId> {
        let mut record = template.clone();
        record.id = 0;
        record.parent = None;
        record.placement = Some(Transform {
            rotation,
            translation: position.to_array(),
        });
        let report = self.model.spawn_records(std::slice::from_ref(&record));
        let id = report.entities.first().copied().and_then(|(_, id)| id)?;
        let is_puppet = self
            .model
            .world()
            .class_of(id)
            .is_ok_and(|c| self.model.world().registry().is_a(c, self.classes.puppet));
        if is_puppet {
            let mut puppet = self.build_puppet_runtime(id);
            puppet.passive = super::has_no_behavior(template);
            self.attach_behavior(&mut puppet, template);
            self.give_orders(&mut puppet, template);
            puppet.just_spawned = true;
            super::foes_glue::insert_puppet(&mut self.friends, &mut self.puppets, id, puppet);
            self.copy_barrier_mode(id, template);
            self.rides.queue_mounts(id, template);
            if let Some(spawner) = self.death_spawner_of(template) {
                self.death_spawners.insert(id, spawner);
            }
            self.roster_serial += 1;
        } else if let Some(item) = self.build_item_runtime(id, template) {
            self.items.insert(id, item);
        } else if self
            .model
            .world()
            .class_of(id)
            .is_ok_and(|c| c == self.classes.prop)
            && let Some(prop) = self.build_prop_runtime(id, template)
        {
            // T09-084: a spawner's prop.
            self.props.insert(id, prop);
            self.props_revision += 1;
            self.enable_prop_usage(id, template);
            if let Some(spawner) = self.death_spawner_of(template) {
                self.death_spawners.insert(id, spawner);
            }
        }
        Some(id)
    }

    /// `GetLastSpawned` (T09-072's own entry point): the most recent entity `spawner` has made
    /// through any of the `trigger_spawner_*` methods, kept past that run's own lifetime (module
    /// docs on [`Self::last_spawned`] the field).
    #[must_use]
    pub fn last_spawned(&self, spawner: EntityId) -> Option<EntityId> {
        self.last_spawned.get(&spawner).copied()
    }

    /// Whether this is one of the three arenas ([`Self::set_arena_level`]).
    pub(super) fn arena_level(&self) -> bool {
        self.slots.arena_level
    }

    /// Whether `spawner` runs, or ran, the procedure `kind`.
    pub(super) fn spawner_runs_as(&self, spawner: EntityId, kind: SpawnerKind) -> bool {
        self.runtime_index(spawner)
            .is_some_and(|i| self.spawners[i].kind == kind)
    }

    /// The runtime of `spawner`, if one has been started.
    fn runtime_index(&self, spawner: EntityId) -> Option<usize> {
        self.spawners.iter().position(|s| s.entity == spawner)
    }

    /// `IsSpawningAllowed(spawner)` (`spawner-state-machine.md` section 9,
    /// `mechanism-classes-world-info.md` section 3). With the enemy multiplier above 1 the
    /// lag-factor gate decides for every limited type: the spawner's own lag factor added to the
    /// world's must not pass the limit, and only an allowed spawn commits the sum.
    /// Otherwise (single player) an evil spawn adds its lag factor unconditionally and the occupied
    /// container's count is compared with the limit: **the occupied containers are never filled in
    /// the original** (section 10), so the count is 0 and the spawn is allowed.
    fn spawning_allowed(&mut self, spawner: EntityId) -> bool {
        let Some(rt) = self.runtime_index(spawner).map(|i| &self.spawners[i]) else {
            return true;
        };
        let (limit_type, lag_factor) = (rt.limit_type, rt.lag_factor);
        if limit_type == 1 || container_of(limit_type).is_none() || rt.ignore_max {
            return true;
        }
        if self.slots.multiplier > 1 {
            let candidate = lag_factor + self.slots.lag;
            if candidate > self.lag_limit() {
                return false;
            }
            self.slots.lag = candidate;
            return true;
        }
        if limit_type == 3 {
            self.slots.lag += lag_factor;
        }
        true
    }

    /// `UnregisterSpawnSlot`'s wake (`OnSpawnSlotAvailable`): `CommonEntryPoint` on the first spawner
    /// of the waiting container of `limit_type` — not necessarily one that was refused (section 10).
    /// It restarts that spawner's current wait; on one with nothing running it does nothing.
    fn wake_first_waiting(&mut self, limit_type: i32) {
        let Some(c) = container_of(limit_type) else {
            return;
        };
        let Some(&first) = self.slots.waiting[c].first() else {
            return;
        };
        let now = self.spawner_clock;
        if let Some(i) = self.runtime_index(first)
            && !self.spawners[i].finished()
        {
            self.spawners[i].common_entry(now);
        }
    }

    /// `IDontNeedSpawnSlot`: only an evil spawner leaves its waiting container (section 10).
    fn release_waiting_slot(&mut self, spawner: EntityId, limit_type: i32) {
        if limit_type == 3 {
            self.slots.waiting[0].retain(|&s| s != spawner);
        }
    }

    /// `OnSpawneeKilled` + `OnSpawneeKilledInternalNotification` (`spawner-state-machine.md`
    /// section 7): credit a dead `spawnee` back to the spawner that made it
    /// (`spawned_by`) — counts it, raises `OneKilled`/`GroupKilled`/`AllKilled`, hands the
    /// world's lag factor back for an evil spawnee (`CharacterDied`) and, for
    /// `SpawnerKind::MaintainGroup`/`SpawnerKind::RespawnByGroup`, starts the
    /// `en_fSpawneeDeathDelay` wait once the right condition is met ("a death in state 9 sets
    /// state 8"; "if state is 11 and killed >= spawned: RBG := 1 and `SetState(8)`").
    /// [`Self::sync_deaths`] calls this for every puppet it destroys; does nothing for an id
    /// nothing here ever spawned. The events are raised at `m` = 1 (`OneKilled` every death,
    /// `GroupKilled` every `en_ctGroup`-th, `AllKilled` at the scaled total): this engine scales
    /// counts through [`Effective::spawn_count`], not a literal multiplier.
    pub fn credit_spawnee_death(&mut self, spawnee: EntityId) {
        self.launch_velocities.remove(&spawnee);
        let Some(spawner) = self.spawned_by.remove(&spawnee) else {
            return;
        };
        // T08-165: the spawner never made it.
        if self.copied_from(spawnee).is_some() {
            return;
        }
        let Some(i) = self.runtime_index(spawner) else {
            // T09-162: a spawner only ever asked for `SpawnOne` counts its dead too
            // (`5_2_seasidetownapproaching` waits for such a spawner's `AllKilled`).
            self.count_without_procedure(spawner, ["OneKilled", "GroupKilled", "AllKilled"]);
            return;
        };
        if self.spawners[i].limit_type == 3 && self.puppets.contains_key(&spawnee) {
            let lag = self.spawners[i].lag_factor;
            self.slots.lag = (self.slots.lag - lag).max(0.0);
        }
        self.count_one_gone(spawner, ["OneKilled", "GroupKilled", "AllKilled"]);
        self.spawnee_gone_notification(spawner);
    }

    /// `OnSpawneeKilledInternalNotification`, after a death or a pick was counted: a handler of
    /// the events may have moved the spawner on, so the state is read again.
    fn spawnee_gone_notification(&mut self, spawner: EntityId) {
        let now = self.spawner_clock;
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let rt = &mut self.spawners[i];
        match rt.state {
            State::WaitDeath => rt.set_state(State::DeathDelay, now),
            State::WaitAll if rt.killed >= rt.spawned => {
                rt.rbg_flag = true;
                rt.set_state(State::DeathDelay, now);
            }
            _ => {}
        }
    }

    /// `OnSpawneePicked`: an item `spawnee` made by a spawner was picked up. It counts like a death
    /// with the `OnePicked`/`GroupPicked`/`AllPicked` events, releases the spawner's slot (which
    /// wakes the first waiting spawner of its type) and then, as a death does, calls the internal
    /// notification: a maintain-group spawner of items refills after its death delay, and a
    /// respawn-by-group one makes its next group once the whole group is picked (T09-020e: the
    /// crossbow arrows of `5_7_bossarena`, eight for a boss that takes ten). Read in the
    /// decompiled game code: the pick ends with the same call as the death;
    /// `spawner-state-machine.md` section 8 said it did not (medium). [`Self::collect_pickups`]
    /// calls this for every item it grants; does nothing for an id nothing here ever spawned.
    pub fn credit_spawnee_pick(&mut self, spawnee: EntityId) {
        self.launch_velocities.remove(&spawnee);
        let Some(spawner) = self.spawned_by.remove(&spawnee) else {
            return;
        };
        let Some(i) = self.runtime_index(spawner) else {
            // T09-142: a spawner with no procedure running (`SpawnOne`, a death spawner) counts
            // its picks as any other does.
            self.count_without_procedure(spawner, ["OnePicked", "GroupPicked", "AllPicked"]);
            return;
        };
        let limit_type = self.spawners[i].limit_type;
        // T09-271: the slot is released before the count, as the original does.
        self.wake_first_waiting(limit_type);
        self.count_one_gone(spawner, ["OnePicked", "GroupPicked", "AllPicked"]);
        self.spawnee_gone_notification(spawner);
    }

    /// [`Self::count_one_gone`] for a spawner no script has started: its counter is kept
    /// aside, its group and total are its record's.
    fn count_without_procedure(&mut self, spawner: EntityId, names: [&str; 3]) {
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            return;
        };
        let total = setup.ct_total.max(1) as u32;
        let group = if self.spawn_one_count.contains_key(&spawner) {
            1
        } else {
            setup.ct_group.max(1) as u32
        };
        let gone = self.gone_without_procedure.entry(spawner).or_insert(0);
        *gone += 1;
        let gone = *gone;
        self.raise_spawner_event(names[0], spawner);
        if gone.is_multiple_of(group) {
            self.raise_spawner_event(names[1], spawner);
        }
        if gone == total {
            self.raise_spawner_event(names[2], spawner);
        }
    }

    /// The counting of `OnSpawneeKilled`/`OnSpawneePicked` (section 4): the counter and the three
    /// events named by `names` (one, group, all).
    fn count_one_gone(&mut self, spawner: EntityId, names: [&str; 3]) {
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let rt = &mut self.spawners[i];
        rt.killed += 1;
        let (killed, total, group, times) = (rt.killed, rt.total, rt.event_group(), rt.times);
        if killed.is_multiple_of(times.max(1)) {
            self.raise_spawner_event(names[0], spawner);
        }
        if killed.is_multiple_of(group) {
            self.raise_spawner_event(names[1], spawner);
        }
        if killed == total {
            self.raise_spawner_event(names[2], spawner);
        }
    }

    /// Whether `id` is a spawner (a running one or one that can be started). `PauseSpawning`
    /// (T09-020a made it stop the spawner; T09-085 corrected it) only needs to know that.
    pub(super) fn is_spawner(&self, id: EntityId) -> bool {
        self.spawners.iter().any(|s| s.entity == id) || self.spawner_setups.contains_key(&id)
    }

    /// Advance every running spawner by `dt` seconds of simulation time: each pending think that
    /// falls due runs, in due order per spawner, and may schedule the next one (module docs). A
    /// spawner whose whole remaining run fits inside `dt` makes every spawnee of it, as the
    /// original's back-to-back hops would. Raises `SpawneeAvailable` once per spawn (and the
    /// spawn-count events, module docs). Returns every entity spawned this call, in spawn order,
    /// for a caller that wants to resolve their AI/kill-score profile or draw them at once. Does
    /// nothing for a non-finite or non-positive `dt`.
    pub fn think_spawners(&mut self, dt: f32) -> Vec<EntityId> {
        let mut made = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return made;
        }
        let end = self.spawner_clock + f64::from(dt);
        self.lose_dead_spawn_sources();
        self.advance_spawn_sources(end, &mut made);
        // **Chosen**, not a reading: a handful of real "misc" ambient spawners store a design total
        // in the tens or hundreds of thousands at a near-zero delay
        // (`docs/re/mechanism-classes-spawners.md` section 2's own "misc" examples). The original
        // spreads that over real steps (one spawn per three), this engine over calls: once a call
        // has made `MAX_SPAWNS_PER_THINK` spawnees the rest resume on the next one (a due think
        // keeps its due time, so nothing is skipped or double-counted).
        self.finish_delayed_spawns(end, &mut made);
        self.finish_lost_carriers(end, &mut made);
        let mut i = 0;
        'spawners: while i < self.spawners.len() {
            while let Some((think, due)) = self.spawners[i].think {
                if due > end {
                    break;
                }
                if made.len() >= MAX_SPAWNS_PER_THINK {
                    break 'spawners;
                }
                self.fire(i, think, due, &mut made);
            }
            i += 1;
        }
        self.spawner_clock = end;
        made
    }

    /// Run one due think of spawner `i` at its own due time `now`.
    fn fire(&mut self, i: usize, think: Think, now: f64, made: &mut Vec<EntityId>) {
        self.spawners[i].think = None;
        match think {
            Think::StartSpawning => self.spawners[i].set_state(State::Slot, now),
            Think::CommonEntry => self.spawners[i].common_entry(now),
            Think::Direct => self.direct_spawn(i, now, made),
            Think::Run(State::Slot) => {
                let spawner = self.spawners[i].entity;
                let next = if self.spawners[i].limit_type != 3 || self.spawning_allowed(spawner) {
                    State::Spawn
                } else {
                    State::Retry
                };
                self.spawners[i].set_state(next, now);
            }
            Think::Run(State::Spawn) => {
                if self.spawn_source_of(self.spawners[i].entity).is_some() {
                    self.spawners[i].set_state(State::Source, now);
                } else {
                    self.spawn_one(i, now, made, None, false);
                }
            }
            Think::Run(State::Source) => {
                let rt = &self.spawners[i];
                let (spawner, extras) = (rt.entity, Arc::clone(&rt.extras));
                let source = self.spawn_source_of(spawner);
                match source.and_then(|s| Some((s, self.source_placement(s, &extras)?))) {
                    Some((source, at)) => {
                        if !self.wait_for_source(i, source, now) {
                            self.spawn_one(i, now, made, Some(at), false);
                        }
                    }
                    None => self.lose_spawn_source(i, now),
                }
            }
            Think::Run(state) => self.spawners[i].run_state(state, now),
        }
    }

    /// The branch of `DoSpawnEffect` with an effect: its sound and particle effect start at
    /// `origin` now and the spawnee is made when its delay is over.
    fn delay_spawnee(
        &mut self,
        spawner: EntityId,
        extras: &SpawnExtras,
        template: Arc<Record>,
        origin: Placement,
        launch: Launch,
        now: f64,
    ) {
        let Some(delay) = self.effect_delay(extras) else {
            return;
        };
        if let Some(sound) = self.spawn_effect(extras).and_then(|e| e.sound.clone()) {
            self.sounds.push(crate::world_sounds::WorldSound::Spawned {
                sound,
                position: origin.position,
            });
        }
        if let Some(effect) = self.effect_file(extras) {
            let event = EffectEvent {
                effect,
                position: origin.position,
                rotation: effect_facing(launch.velocity, origin.rotation),
                stretch: 1.0,
            };
            self.queue_effect(event, None);
        }
        self.delayed_spawns.push(DelayedSpawn {
            due: now + f64::from(delay),
            spawner,
            template,
            origin,
            launch,
            carrier: self.spawn_effect(extras).and_then(|e| e.carrier.clone()),
            life_after_touch: self
                .spawn_effect(extras)
                .map_or_else(no_life_after_touch, |e| e.life_after_touch),
        });
    }

    /// State 3 (`SpawnSourceAndSpawnEffect` → `SpawnOneSpawnee` → `CountOneSpawned`): make the
    /// spawnee, raise `SpawneeAvailable`, count it, and run `CommonEntryPoint` again.
    /// `from_source` is where the spawn source released it (`SpawnReady`: no formation then).
    fn spawn_one(
        &mut self,
        i: usize,
        now: f64,
        made: &mut Vec<EntityId>,
        from_source: Option<Placement>,
        direct: bool,
    ) {
        let rt = &self.spawners[i];
        let (spawner, extras, template) =
            (rt.entity, Arc::clone(&rt.extras), Arc::clone(&rt.template));
        let base = extras.origin.unwrap_or(Placement {
            rotation: Quat::from_xyzw(
                rt.rotation[0],
                rt.rotation[1],
                rt.rotation[2],
                rt.rotation[3],
            ),
            position: rt.position,
        });
        let turn = rt.turn();
        let (extras, base) = match from_source {
            Some(at) => (Arc::new(without_formation(&extras)), at),
            None => (extras, base),
        };
        let (template, origin, velocity) = self.plan_spawn(&extras, &template, base, turn);
        let launch = Launch {
            dropped: from_source.is_some(),
            ..Launch::of(&extras, velocity)
        };
        if self.effect_delay(&extras).is_some() {
            // The spawn effect plays first: the spawnee is counted now and made later.
            self.delay_spawnee(spawner, &extras, template, origin, launch, now);
        } else if let Some(id) = self.make_spawnee(spawner, &template, origin, launch) {
            made.push(id);
        } else {
            // `CancelSpawningInProgress` (section 5): hand the slot and the lag back, and retry at
            // the next step of the procedure rather than abandon the run.
            let (limit_type, lag) = (self.spawners[i].limit_type, self.spawners[i].lag_factor);
            self.slots.lag = (self.slots.lag - lag).max(0.0);
            self.wake_first_waiting(limit_type);
            if !direct {
                self.spawners[i].common_entry(now);
            }
            return;
        }
        // `CountOneSpawned`: the handlers above may have changed the runtime, so look it up again.
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        self.spawners[i].spawned += 1;
        let (spawned, total, group, limit_type, times) = {
            let rt = &self.spawners[i];
            (
                rt.spawned,
                rt.total,
                rt.event_group(),
                rt.limit_type,
                rt.times,
            )
        };
        // A multiplied spawner raises its `One...` event every `times`-th spawnee, so that the
        // level's scripts see as many of them as in single player.
        if spawned.is_multiple_of(times.max(1)) {
            self.raise_spawner_event("OneSpawned", spawner);
        }
        if spawned.is_multiple_of(group) {
            self.raise_spawner_event("GroupSpawned", spawner);
        }
        if spawned == total {
            self.raise_spawner_event("AllSpawned", spawner);
            self.release_waiting_slot(spawner, limit_type);
        }
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let curves = self.slots.curves;
        self.spawners[i].after_spawn_events(now, &curves);
        if !direct {
            self.spawners[i].common_entry(now);
        }
    }

    /// `SpawnOne`'s direct path on a runtime: one spawnee, leaving whatever think is pending.
    fn direct_spawn(&mut self, i: usize, now: f64, made: &mut Vec<EntityId>) {
        let rt = &mut self.spawners[i];
        rt.state = State::Idle;
        if rt.spawned >= rt.total {
            return;
        }
        let (spawner, extras) = (rt.entity, Arc::clone(&rt.extras));
        let from_source = self
            .spawn_source_of(spawner)
            .and_then(|source| self.source_placement(source, &extras));
        self.spawn_one(i, now, made, from_source, true);
    }
}

/// Reading a spawner's placement objects from the level's records (T09-075).
fn float(record: &Record, owner: &str, name: &str) -> f32 {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Float(v)) => *v as f32,
        Some(RecordValue::Int(v)) => *v as f32,
        _ => 0.0,
    }
}

fn flag(record: &Record, owner: &str, name: &str) -> bool {
    matches!(record.find(&MemberKey::named(owner, name)), Some(RecordValue::Int(v)) if *v != 0)
}

fn reference(record: &Record, owner: &str, name: &str) -> Option<u32> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Ref(Some(id))) => Some(*id),
        _ => None,
    }
}

fn floats(values: &[ss2_sim::RecordMember]) -> Vec<f32> {
    values
        .iter()
        .map(|m| match &m.value {
            RecordValue::Float(v) => *v as f32,
            RecordValue::Int(v) => *v as f32,
            _ => 0.0,
        })
        .collect()
}

/// A stored `QuatVect` (a quaternion then a position, each a structure) as a placement.
fn quat_vect(value: &RecordValue) -> Option<Placement> {
    let RecordValue::Struct(parts) = value else {
        return None;
    };
    let (RecordValue::Struct(q), RecordValue::Struct(p)) =
        (&parts.first()?.value, &parts.get(1)?.value)
    else {
        return None;
    };
    let (q, p) = (floats(q), floats(p));
    if q.len() < 4 || p.len() < 3 {
        return None;
    }
    Some(Placement {
        rotation: Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize(),
        position: Vec3::new(p[0], p[1], p[2]),
    })
}

/// A record's placement in the world: its own, under its parents' (a record's `placement` is
/// relative to its parent).
fn world_placement(records: &[Record], id: u32) -> Option<Placement> {
    let mut chain = Vec::new();
    let mut at = Some(id);
    while let Some(current) = at {
        if chain.len() > 16 {
            return None;
        }
        let record = records.iter().find(|r| r.id == current)?;
        chain.push(record.placement?);
        at = record.parent;
    }
    let mut world = Placement::at(Vec3::ZERO);
    for t in chain.into_iter().rev() {
        let rotation =
            Quat::from_xyzw(t.rotation[0], t.rotation[1], t.rotation[2], t.rotation[3]).normalize();
        world = Placement {
            rotation: world.rotation * rotation,
            position: world.local_point(Vec3::from_array(t.translation)),
        };
    }
    Some(world)
}

/// `CWeightedFormationMarkers`: its items that name a marker with a placement, in list order.
fn marker_list(
    value: &RecordValue,
    records: &[Record],
    objects: &BTreeMap<u32, Record>,
    depth: u8,
    follow: &dyn Fn(u32) -> Option<EntityId>,
) -> MarkerList {
    let mut list = MarkerList {
        items: Vec::new(),
        follow: Vec::new(),
        own: Vec::new(),
        randomise: false,
        closest_to_player: false,
    };
    let RecordValue::Struct(parts) = value else {
        return list;
    };
    if let Some(RecordValue::List(items)) = parts.first().map(|m| &m.value) {
        for item in items {
            let RecordValue::Struct(fields) = item else {
                continue;
            };
            // The marker's entity, or its saved record (never both: spec section 3).
            let marker = fields.iter().take(2).find_map(|f| match f.value {
                RecordValue::Ref(Some(id)) => Some(id),
                _ => None,
            });
            let weight = match fields.get(2).map(|f| &f.value) {
                Some(RecordValue::Int(w)) => (*w).max(0) as u32,
                _ => 1,
            };
            if let Some(at) = marker.and_then(|id| world_placement(records, id)) {
                list.items.push((at, weight));
                list.follow.push(marker.and_then(follow));
                list.own.push(marker.and_then(|id| {
                    marker_own_formation(id, records, objects, depth, follow).map(Box::new)
                }));
            }
        }
    }
    list.randomise = matches!(parts.get(1).map(|m| &m.value), Some(RecordValue::Int(v)) if *v != 0);
    list.closest_to_player =
        matches!(parts.get(2).map(|m| &m.value), Some(RecordValue::Int(v)) if *v != 0);
    list
}

/// A formation marker's own formation (`CFormationMarkerEntity` member `.2`, or the same member of
/// its properties record): the spawnees that picked the marker are spread by it. A markers
/// formation inside a marker is read one level deep only (the data has one; a loop is not meant).
fn marker_own_formation(
    marker: u32,
    records: &[Record],
    objects: &BTreeMap<u32, Record>,
    depth: u8,
    follow: &dyn Fn(u32) -> Option<EntityId>,
) -> Option<Formation> {
    if depth >= 1 {
        return None;
    }
    let record = records.iter().find(|r| r.id == marker)?;
    let id = record.members.iter().find_map(|m| {
        let owner_ok =
            m.owner == "CFormationMarkerEntity" || m.owner == "CFormationMarkerProperties";
        match (&m.value, owner_ok && m.name == "2") {
            (RecordValue::Ref(Some(id)), true) => Some(*id),
            _ => None,
        }
    })?;
    formation_of(objects.get(&id)?, records, objects, depth + 1, follow)
}

fn first_struct(record: &Record) -> Option<&RecordValue> {
    record
        .members
        .iter()
        .find(|m| matches!(m.value, RecordValue::Struct(_)))
        .map(|m| &m.value)
}

/// A formation object as a [`Formation`].
fn formation_of(
    object: &Record,
    records: &[Record],
    objects: &BTreeMap<u32, Record>,
    depth: u8,
    follow: &dyn Fn(u32) -> Option<EntityId>,
) -> Option<Formation> {
    let shape = match object.class.as_str() {
        "CLineFormation" => Shape::Line {
            length: float(object, "CLineFormation", "1"),
        },
        "CVFormation" => Shape::V {
            length: float(object, "CVFormation", "1"),
            angle: float(object, "CVFormation", "2"),
        },
        "CPieSliceFormation" => Shape::PieSlice {
            inner: float(object, "CPieSliceFormation", "1"),
            outer: float(object, "CPieSliceFormation", "2"),
            width: float(object, "CPieSliceFormation", "3"),
        },
        "CRectFormation" => Shape::Rect {
            width_a: float(object, "CRectFormation", "1"),
            width_b: float(object, "CRectFormation", "2"),
            depth_a: float(object, "CRectFormation", "3"),
            depth_b: float(object, "CRectFormation", "4"),
        },
        "CMarkersFormation" => Shape::Markers(marker_list(
            object
                .find(&MemberKey::named("CMarkersFormation", "1"))
                .or_else(|| first_struct(object))?,
            records,
            objects,
            depth,
            follow,
        )),
        _ => return None,
    };
    Some(Formation {
        shape,
        reverse: flag(object, "CFormation", "1"),
        turned: flag(object, "CFormation", "3"),
        permute: flag(object, "CFormation", "2"),
        random: flag(object, "CFormation", "5"),
    })
}

/// A launcher object as a [`Launcher`].
fn launcher_of(
    object: &Record,
    records: &[Record],
    objects: &BTreeMap<u32, Record>,
    follow: &dyn Fn(u32) -> Option<EntityId>,
) -> Option<Launcher> {
    match object.class.as_str() {
        "SRelativeRandomConeLauncher" => Some(Launcher::Cone {
            min_pitch: float(object, "SRelativeRandomConeLauncher", "1"),
            max_pitch: float(object, "SRelativeRandomConeLauncher", "2"),
            angle_h: float(object, "SRelativeRandomConeLauncher", "3"),
            min_velocity: float(object, "SRelativeRandomConeLauncher", "4"),
            max_velocity: float(object, "SRelativeRandomConeLauncher", "5"),
        }),
        "SMarkersLauncher" => {
            let power = match object.find(&MemberKey::named("SMarkersLauncher", "2")) {
                Some(RecordValue::Float(p)) => *p as f32,
                _ => 1.0,
            };
            Some(Launcher::Markers {
                power,
                list: marker_list(first_struct(object)?, records, objects, 1, follow),
            })
        }
        _ => None,
    }
}

/// A `CSpawnEffectConfiguration` object as a [`SpawnEffect`].
fn effect_of(object: &Record) -> SpawnEffect {
    let set = |name: &str| {
        matches!(
            object.find(&MemberKey::named("CSpawnEffectConfiguration", name)),
            Some(RecordValue::Ref(Some(_)) | RecordValue::File(_))
        )
    };
    SpawnEffect {
        delay: float(object, "CSpawnEffectConfiguration", "sfx_fSpawnDelay"),
        active: set("sfxc_pefEffect") || set("sfxc_pbsSound") || set("sfxc_pgppProjectileParams"),
        effect: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_pefEffect",
        )) {
            Some(RecordValue::File(path)) => Some(path.clone()),
            _ => None,
        },
        sound: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_pbsSound",
        )) {
            Some(RecordValue::File(path)) => Some(path.clone()),
            _ => None,
        },
        source_attachment: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_idNoAnimAttachment",
        )) {
            Some(RecordValue::Text(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        },
        source_animation: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_idSpawnSourceAnimation",
        )) {
            Some(RecordValue::Text(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        },
        spawnee_animation: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_idSpawneeAnimation",
        )) {
            Some(RecordValue::Text(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        },
        source_stop_chance: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_fSpawnSourceStopChance",
        )) {
            Some(RecordValue::Float(v)) => *v as f32,
            Some(RecordValue::Int(v)) => *v as f32,
            _ => 0.0,
        },
        source_matches_throw: matches!(
            object.find(&MemberKey::named(
                "CSpawnEffectConfiguration",
                "sfxc_bShouldMatchThrowDir",
            )),
            Some(RecordValue::Int(v)) if *v != 0
        ),
        carrier: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_pgppProjectileParams",
        )) {
            Some(RecordValue::File(path)) => Some(path.clone()),
            _ => None,
        },
        life_after_touch: match object.find(&MemberKey::named(
            "CSpawnEffectConfiguration",
            "sfxc_fProjectileLifeAfterTouch",
        )) {
            Some(RecordValue::Float(v)) => *v as f32,
            Some(RecordValue::Int(v)) => *v as f32,
            _ => no_life_after_touch(),
        },
    }
}

/// Whether spawner `record` has an inline spawn effect configuration that names no animation for a
/// spawn source (an external `.sfc` file is not read here).
pub(super) fn releases_without_animation(record: &Record, objects: &BTreeMap<u32, Record>) -> bool {
    reference(record, "SSpawnerEntity", "en_sfcSpawnEffectConfig")
        .and_then(|id| objects.get(&id))
        .is_some_and(|config| effect_of(config).source_animation.is_none())
}

/// `extras` as `SpawnReady` uses them: the spawn source replaced the formation.
fn without_formation(extras: &SpawnExtras) -> SpawnExtras {
    SpawnExtras {
        formation: None,
        ..extras.clone()
    }
}

/// The radius of the ball about a carrying projectile's origin that stands for its `body` in flight
/// (T09-797): what fits in the body, no less than the one every other projectile has.
fn ball_in(body: &crate::hull::Hull) -> f32 {
    body.radius
        .min(-body.bottom)
        .max(crate::projectile::PROBE_RADIUS)
}

/// How far a carrying projectile's `body`, a capsule along its own vertical axis, reaches below its
/// origin when it is turned by `facing`.
pub(super) fn depth_below(body: &crate::hull::Hull, facing: Quat) -> f32 {
    let up = (facing * Vec3::Y).y;
    let middle = 0.5 * (body.top + body.bottom);
    let straight = (0.5 * (body.top - body.bottom) - body.radius).max(0.0);
    body.radius + straight * up.abs() - middle * up
}

/// The rotation of a spawn effect (spec section 6, "Orientation"): its forward axis along the
/// launch velocity when there is one, else the origin's own forward axis; no banking, heading 0
/// when the axis is (nearly) vertical.
pub(super) fn effect_facing(velocity: Vec3, origin: Quat) -> Quat {
    let forward = if velocity.length() > 0.00001 {
        velocity.normalize()
    } else {
        origin * Vec3::NEG_Z
    };
    let pitch = forward.y.clamp(-1.0, 1.0).asin();
    let heading = if forward.y.abs() > 0.99 {
        0.0
    } else {
        (-forward.x).atan2(-forward.z)
    };
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch)
}

/// The delay and the "has an effect, a sound or a projectile" of an external `.sfc` file.
fn read_sfc(bytes: &[u8]) -> Option<SpawnEffect> {
    let container = ss2_meta::Container::parse(bytes).ok()?;
    let decoded = container.decode_objects().ok()?;
    // An external reference's file path, by object id.
    let file_of = |id: u32| {
        container
            .external_objects
            .iter()
            .find(|x| x.object_id == id)
            .and_then(|x| container.files.get(x.file_ref as usize))
            .map(|f| f.path.to_string())
    };
    for o in decoded.objects.iter().chain(&decoded.extra) {
        if decoded.types.type_name(o.type_id) != Some("CSpawnEffectConfiguration") {
            continue;
        }
        let st = o.value.as_struct()?;
        let member = |name: &str| decoded.types.member(st, "CSpawnEffectConfiguration", name);
        let present = |name: &str| matches!(member(name), Some(ss2_meta::Value::Ref(Some(_))));
        return Some(SpawnEffect {
            delay: member("sfx_fSpawnDelay")
                .and_then(ss2_meta::Value::as_f64)
                .unwrap_or(0.0) as f32,
            active: present("sfxc_pefEffect")
                || present("sfxc_pbsSound")
                || present("sfxc_pgppProjectileParams"),
            effect: member("sfxc_pefEffect")
                .and_then(ss2_meta::Value::as_ref_id)
                .and_then(file_of),
            sound: member("sfxc_pbsSound")
                .and_then(ss2_meta::Value::as_ref_id)
                .and_then(file_of),
            source_attachment: match member("sfxc_idNoAnimAttachment") {
                Some(ss2_meta::Value::Ident(i)) => container
                    .ident(*i)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string),
                _ => None,
            },
            source_animation: match member("sfxc_idSpawnSourceAnimation") {
                Some(ss2_meta::Value::Ident(i)) => container
                    .ident(*i)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string),
                _ => None,
            },
            spawnee_animation: match member("sfxc_idSpawneeAnimation") {
                Some(ss2_meta::Value::Ident(i)) => container
                    .ident(*i)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string),
                _ => None,
            },
            source_stop_chance: member("sfxc_fSpawnSourceStopChance")
                .and_then(ss2_meta::Value::as_f64)
                .map_or(0.0, |v| v as f32),
            source_matches_throw: member("sfxc_bShouldMatchThrowDir")
                .and_then(ss2_meta::Value::as_i64)
                .is_some_and(|v| v != 0),
            carrier: member("sfxc_pgppProjectileParams")
                .and_then(ss2_meta::Value::as_ref_id)
                .and_then(file_of),
            life_after_touch: member("sfxc_fProjectileLifeAfterTouch")
                .and_then(ss2_meta::Value::as_f64)
                .map_or_else(no_life_after_touch, |v| v as f32),
        });
    }
    None
}

/// Whether a puppet record is marked as a multi-spawner template (`en_bMultiSpawnerTemplate`).
fn is_multi_template(record: &Record) -> bool {
    flag(record, "SPuppetEntity", "40") || flag(record, "SPropEntity", "52")
}

impl GameplayWorld {
    /// The objects a spawner points at that are not entities (formations, launchers, a
    /// multi-spawner's template list), read from the level by [`Self::spawn_level`]
    /// (`ss2_sim::wld_records::spawner_objects`), keyed by object id. Set before
    /// [`Self::spawn_records`] to give its spawners formations and launchers.
    pub fn set_spawner_objects(&mut self, objects: BTreeMap<u32, Record>) {
        self.spawner_objects = objects;
    }

    /// Fold the tweaks of the level's `spawnertweaks.rsc` table (T09-345,
    /// [`crate::spawner_tweaks::SpawnerTweakTable::for_level`]) into each spawner's setup. Call once after
    /// [`Self::spawn_records`]; returns how many spawners a condition matched.
    ///
    /// A condition names its spawners by the entity id of the spawnee, the spawnee's own name or a box the
    /// spawnee's placement is inside (strictly); the tweaks of every matching condition fold in file order, a
    /// later one of the same member winning. What they then do is decided when the spawner starts
    /// (`crate::spawner_tweaks` module docs: only under an enemy multiplier of 2 or more).
    pub fn apply_spawner_tweaks(&mut self, tweaks: &LevelTweaks) -> usize {
        let mut matched = 0;
        for setup in self.spawner_setups.values_mut() {
            let id = match setup.template.find(&MemberKey::named("CEntity", "1")) {
                Some(RecordValue::Int(v)) => Some(*v),
                _ => None,
            };
            let named = |name: &str| {
                matches!(
                    setup.template.find(&MemberKey::named("SPuppetEntity", "en_idPuppet")),
                    Some(RecordValue::Text(own)) if own.eq_ignore_ascii_case(name)
                )
            };
            let mut effects = SpawnerTweakEffects::default();
            for condition in &tweaks.conditions {
                let hit = match &condition.owner {
                    TweakOwner::Ids(ids) => id.is_some_and(|id| ids.contains(&id)),
                    TweakOwner::Name(name) => named(name),
                    TweakOwner::Location { min, max } => {
                        let p = setup.position;
                        min[0] < p.x
                            && p.x < max[0]
                            && min[1] < p.y
                            && p.y < max[1]
                            && min[2] < p.z
                            && p.z < max[2]
                    }
                };
                if hit {
                    effects.fold(&condition.tweaks);
                }
            }
            if !effects.is_empty() {
                matched += 1;
            }
            setup.tweaks = effects;
        }
        matched
    }

    /// What the spawner `spawner` was given by the tweak table, for tests and diagnostics.
    #[must_use]
    pub fn spawner_tweak_effects(&self, spawner: EntityId) -> Option<&SpawnerTweakEffects> {
        self.spawner_setups.get(&spawner).map(|s| &s.tweaks)
    }

    /// The placement extras of one spawner `record` whose template is `template` (module docs on
    /// [`SpawnExtras`]), resolved against this level's `records`.
    pub(super) fn build_spawn_extras(
        &self,
        record: &Record,
        template: &Record,
        records: &[Record],
    ) -> SpawnExtras {
        let object = |id: Option<u32>| id.and_then(|id| self.spawner_objects.get(&id));
        // T09-691: a marker the data parents to a mover is read from its entity at each spawn.
        let follow = |marker: u32| {
            records
                .iter()
                .find(|r| r.id == marker)
                .filter(|r| super::mover_parts::has_mover_ancestor(records, r))
                .and_then(|_| self.record_entities.get(&marker).copied())
        };
        let formation = object(reference(record, "SSpawnerEntity", "54"))
            .and_then(|o| formation_of(o, records, &self.spawner_objects, 0, &follow));
        let launcher_object = object(reference(record, "SSpawnerEntity", "32"));
        let launcher =
            launcher_object.and_then(|o| launcher_of(o, records, &self.spawner_objects, &follow));
        let launcher_formation = launcher_object
            .filter(|o| o.class == "SMarkersLauncher")
            .and_then(first_struct)
            .map(|v| marker_list(v, records, &self.spawner_objects, 0, &follow))
            .and_then(|list| list.own.into_iter().next().flatten())
            .map(|own| *own);
        let multi = reference(template, "SMultiSpawnerProperties", "2")
            .and_then(|id| self.spawner_objects.get(&id))
            .map(|provider| {
                let mut templates = Vec::new();
                if let Some(RecordValue::List(items)) =
                    provider.find(&MemberKey::named("CSpawnTemplateProvider", "1"))
                {
                    for item in items {
                        let RecordValue::Ref(Some(id)) = item else {
                            continue;
                        };
                        let Some(weighted) = self.spawner_objects.get(id) else {
                            continue;
                        };
                        let weight =
                            match weighted.find(&MemberKey::named("CWeightedSpawnTemplate", "3")) {
                                Some(RecordValue::Int(w)) => (*w).max(0) as u32,
                                _ => 1,
                            };
                        // `.4` is the template entity, `.2` a copy of its record.
                        let owner = reference(weighted, "CWeightedSpawnTemplate", "4")
                            .or_else(|| reference(weighted, "CWeightedSpawnTemplate", "2"))
                            .and_then(|id| records.iter().find(|r| r.id == id));
                        if let Some(owner) = owner
                            && is_multi_template(owner)
                        {
                            templates.push((Arc::new(owner.clone()), weight));
                        }
                    }
                }
                MultiTemplates {
                    templates,
                    randomise: flag(template, "SMultiSpawnerProperties", "3"),
                    rnd: float(template, "SMultiSpawnerProperties", "4"),
                }
            });
        SpawnExtras {
            origin: record
                .find(&MemberKey::named("SSpawnerEntity", "60"))
                .and_then(quat_vect),
            formation,
            launcher,
            launcher_formation,
            multi,
            rnd: float(record, "SSpawnerEntity", "100"),
            group_spawner: flag(record, "SSpawnerEntity", "en_bGroupSpawner"),
            auto_fall: flag(record, "SSpawnerEntity", "70"),
            effect: match record.find(&MemberKey::named(
                "SSpawnerEntity",
                "en_sfcSpawnEffectConfig",
            )) {
                Some(RecordValue::File(path)) if !path.is_empty() => {
                    EffectConfig::File(path.clone())
                }
                Some(RecordValue::Ref(Some(id))) => self
                    .spawner_objects
                    .get(id)
                    .map_or(EffectConfig::None, |o| EffectConfig::Inline(effect_of(o))),
                _ => EffectConfig::None,
            },
            random_cone: None,
            add_to_y: 0.0,
            heard: matches!(
                record.find(&MemberKey::named("SSpawnerEntity", "en_bDisableSpawnSound")),
                Some(RecordValue::Int(0))
            ),
        }
    }

    /// Read the external `.sfc` spawn effect configurations the level's spawners name
    /// (`EffectConfig::File`); called by [`Self::resolve_macro_files`], the one resolve pass the
    /// app already runs after loading a level. A file that does not read counts as no configuration.
    pub fn resolve_spawn_effects(&mut self, vfs: &dyn ss2_vfs::Vfs) {
        let paths: std::collections::BTreeSet<String> = self
            .spawner_setups
            .values()
            .filter_map(|s| match &s.extras.effect {
                EffectConfig::File(p) => Some(p.clone()),
                _ => None,
            })
            .collect();
        for path in paths {
            if self.spawn_effect_files.contains_key(&path) {
                continue;
            }
            let bytes = ss2_vfs::VfsPath::new(&path)
                .ok()
                .and_then(|p| vfs.read(&p).ok());
            let effect = bytes.as_deref().and_then(read_sfc);
            self.spawn_effect_files.insert(
                path,
                effect.unwrap_or(SpawnEffect {
                    delay: 0.0,
                    active: false,
                    effect: None,
                    sound: None,
                    source_attachment: None,
                    source_animation: None,
                    spawnee_animation: None,
                    source_stop_chance: 0.0,
                    source_matches_throw: false,
                    carrier: None,
                    life_after_touch: no_life_after_touch(),
                }),
            );
        }
        // The projectiles that carry spawnees: their classes, for a session that flies them.
        for file in self.spawn_effect_carrier_files() {
            if self.carrier_classes.contains_key(&file) {
                continue;
            }
            let class = ss2_vfs::VfsPath::new(&file)
                .map_err(|e| e.to_string())
                .and_then(|path| crate::projectile_data::load_projectile_class(vfs, &path));
            match class {
                Ok(class) => {
                    if let Some(body) = crate::projectile_data::body_of(vfs, &file) {
                        self.carrier_bodies.insert(file.clone(), body);
                    }
                    self.carrier_classes.insert(file, class);
                }
                Err(why) => tracing::warn!("a spawn projectile does not load: {why}"),
            }
        }
    }

    /// How long after it is counted a spawnee of `extras` is made, or `None` for at once.
    fn effect_delay(&self, extras: &SpawnExtras) -> Option<f32> {
        let effect = self.spawn_effect(extras)?;
        // The delayer's think is at least one hop away (`max(sfx_fSpawnDelay, 0.00001)`).
        effect.active.then(|| effect.delay.max(HOP_SECONDS))
    }

    /// The `.pfx` file of `extras`' spawn effect, if it names one.
    fn effect_file(&self, extras: &SpawnExtras) -> Option<String> {
        self.spawn_effect(extras)?.effect.clone()
    }

    fn spawn_effect<'a>(&'a self, extras: &'a SpawnExtras) -> Option<&'a SpawnEffect> {
        match &extras.effect {
            EffectConfig::None => None,
            EffectConfig::Inline(e) => Some(e),
            EffectConfig::File(path) => self.spawn_effect_files.get(path),
        }
    }

    /// Every sound file a spawner of the level may play: with its spawn effect, and as what it
    /// makes appears.
    #[must_use]
    pub fn spawn_effect_sound_files(&self) -> std::collections::BTreeSet<String> {
        let heard = self.spawner_setups.values().any(|s| s.extras.heard);
        self.spawner_setups
            .values()
            .filter_map(|s| self.spawn_effect(&s.extras)?.sound.clone())
            .chain(heard.then(|| crate::world_sounds::SPAWN_SOUND.to_owned()))
            .collect()
    }

    /// Every projectile file a spawner of the level may carry its spawnee in.
    #[must_use]
    pub fn spawn_effect_carrier_files(&self) -> std::collections::BTreeSet<String> {
        self.spawner_setups
            .values()
            .filter_map(|s| self.spawn_effect(&s.extras)?.carrier.clone())
            .collect()
    }

    /// Every `.pfx` file a spawner of the level may start as its spawn effect (inline
    /// configurations, and the `.sfc` files [`Self::resolve_spawn_effects`] read), so the
    /// presentation layer can read them all at level load.
    #[must_use]
    pub fn spawn_effect_particle_files(&self) -> std::collections::BTreeSet<String> {
        self.spawner_setups
            .values()
            .filter_map(|s| self.spawn_effect(&s.extras)?.effect.clone())
            .collect()
    }

    /// Take the one-shot particle effects the game started since the last call (spawn effects),
    /// in order; the presentation layer plays them.
    pub fn take_effect_events(&mut self) -> Vec<EffectEvent> {
        std::mem::take(&mut self.effect_events)
    }

    /// What a multiplied spawner changes on the enemy it made (T09-345, T09-355): the tweaks of the
    /// level's table that are about the enemy itself, and the long sight every multiplied flier gets (it is
    /// thrown far out and would lose its foe). Nothing below a multiplier of 2; a multi-spawner's choice is
    /// left as it is.
    fn tweak_spawnee(&mut self, spawner: EntityId, id: EntityId) {
        if self.slots.multiplier < 2 {
            return;
        }
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            return;
        };
        let spawnee = self.spawnee_of(&setup.template);
        if spawnee.made == Made::Other {
            return;
        }
        let far_sight = spawnee.made == Made::Walker
            && spawnee.flies
            && setup.limit_type == 3
            && !spawnee.keeps_delays;
        let tweaks = setup.tweaks.clone();
        if let Some(mode) = tweaks.barrier_collision {
            self.set_barrier_mode(id, mode);
        }
        let Some(puppet) = self.puppets.get_mut(&id) else {
            return;
        };
        if tweaks.null_tactics {
            puppet.patrol.default_tactic = None;
            puppet.patrol.desired_tactic = None;
        }
        if let Some(on) = tweaks.auto_patrol {
            puppet.patrol.auto_patrol = on;
        }
        if let Some(speed) = tweaks.patrol_speed.filter(|s| *s > 0.0) {
            puppet.patrol.patrol_speed = speed;
            puppet.patrol.patrol_rotate_speed = speed;
        }
        if let Some(range) = tweaks.sense_range {
            puppet.senses.sense_range = range;
        }
        if let Some(level) = tweaks.threat_sensitivity {
            puppet.senses.sensitivity = Sensitivity::from_raw(level);
        }
        if far_sight {
            puppet.senses.sensitivity = Sensitivity::LongSighted;
        }
    }

    /// Make the spawnee a spawner planned: the copy, its launch, its spawner link and
    /// `SpawneeAvailable` (`SpawnOneSpawnee`, spec section 9).
    fn make_spawnee(
        &mut self,
        spawner: EntityId,
        template: &Record,
        origin: Placement,
        launch: Launch,
    ) -> Option<EntityId> {
        let id = self.spawn_copy(
            template,
            origin.position,
            [
                origin.rotation.x,
                origin.rotation.y,
                origin.rotation.z,
                origin.rotation.w,
            ],
        )?;
        self.tweak_spawnee(spawner, id);
        if launch.dropped {
            self.drop_prop(id, launch.velocity);
        }
        if launch.launched {
            self.launch_velocities.insert(id, launch.velocity);
        }
        if let Some(item) = self.items.get_mut(&id) {
            item.body.launch(launch.velocity, launch.auto_fall);
        }
        self.launch_puppet(id, launch.velocity, launch.auto_fall);
        self.launch_flier(id, launch.velocity);
        if launch.dropped {
            self.drop_puppet(id);
        }
        self.spawned_by.insert(id, spawner);
        if let Some(item) = self.items.get_mut(&id) {
            item.made_by = spawner;
        }
        // `SetSpawner`: a puppet whose configuration names an animation rises with it first.
        if let Some(clip) = self
            .spawner_setups
            .get(&spawner)
            .and_then(|s| self.spawn_effect(&s.extras)?.spawnee_animation.clone())
        {
            self.rise_spawnee(id, &clip);
        }
        // T09-794: only an evil spawner's puppet can be removed as lost.
        if self
            .spawner_setups
            .get(&spawner)
            .is_some_and(|s| s.limit_type == 3)
            && let Some(puppet) = self.puppets.get_mut(&id)
        {
            puppet.purge.spawned_at = Some(self.ai_time);
        }
        self.last_spawned.insert(spawner, id);
        self.note_team_craft(spawner, id);
        self.raise_spawner_event("SpawneeAvailable", spawner);
        // T06-030: it is heard as it appears, unless the level keeps the spawner quiet.
        if self
            .spawner_setups
            .get(&spawner)
            .is_some_and(|s| s.extras.heard)
        {
            self.sounds.push(crate::world_sounds::WorldSound::Spawned {
                sound: crate::world_sounds::SPAWN_SOUND.to_owned(),
                position: origin.position,
            });
        }
        Some(id)
    }

    /// `DeathSpawn(placement)` (`spawner-state-machine.md` section 11): a dying puppet, destroyed
    /// prop or static model with a death spawner calls it, and it spawns on every call: every
    /// copy of one template shares its death spawner. Only a spawner of the Serious Bomb does it
    /// once (`en_bDeathSpawningEnded`, set by the ammo test for that item alone). The spawnee is made at `at`, no formation, the launcher's velocity for index 0, and no
    /// counting, events of the counting kind or states (only `SpawneeAvailable`, of
    /// `SpawnOneSpawnee`). Returns the spawnee, or `None` for an unknown spawner, a second call of
    /// a Serious Bomb's spawner, or
    /// a spawn effect that delays it (it is made when the effect is over).
    pub fn death_spawn(&mut self, spawner: EntityId, at: Placement) -> Option<EntityId> {
        let setup = self.spawner_setups.get(&spawner)?;
        if setup.template.class == "SSeriousBombItemEntity" && !self.death_spawned.insert(spawner) {
            return None;
        }
        let template = Arc::clone(&setup.template);
        let extras = SpawnExtras {
            formation: None,
            multi: None,
            ..(*setup.extras).clone()
        };
        let (template, origin, velocity) = self.plan_spawn(&extras, &template, at, Turn::default());
        let launch = Launch::of(&extras, velocity);
        if self.effect_delay(&extras).is_some() {
            let now = self.spawner_clock;
            self.delay_spawnee(spawner, &extras, template, origin, launch, now);
            return None;
        }
        self.make_spawnee(spawner, &template, origin, launch)
    }

    /// Link every placed puppet that names a death spawner (`SPuppetEntity.en_henDeathSpawner`) to
    /// it, from the records just spawned; [`Self::sync_deaths`] fires it when the puppet dies.
    pub(super) fn collect_death_spawners(
        &mut self,
        records: &[Record],
        report: &ss2_sim::SpawnReport,
    ) {
        self.entity_of_record = report
            .entities
            .iter()
            .filter_map(|&(oid, e)| Some((oid, e?)))
            .collect();
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if (self.puppets.contains_key(&id) || self.props.contains_key(&id))
                && let Some(spawner) = self.death_spawner_of(record)
            {
                self.death_spawners.insert(id, spawner);
            }
        }
    }

    /// The death spawner a puppet record names (`SPuppetEntity.en_henDeathSpawner`), when it is a
    /// spawner of this level.
    pub(super) fn death_spawner_of(&self, record: &Record) -> Option<EntityId> {
        reference(record, "SPuppetEntity", "en_henDeathSpawner")
            .or_else(|| reference(record, "SPropEntity", "en_henDeathSpawner"))
            .and_then(|oid| self.entity_of_record.get(&oid))
            .filter(|s| self.spawner_setups.contains_key(s))
            .copied()
    }

    /// How many puppet records of the level name a death spawner, live or a spawner's template
    /// (the census test).
    #[must_use]
    pub fn death_spawner_templates(&self) -> usize {
        self.spawner_setups
            .values()
            .filter(|s| self.death_spawner_of(&s.template).is_some())
            .count()
    }

    /// What the level's spawners have resolved ([`SpawnFeatureCounts`]).
    #[must_use]
    pub fn spawn_feature_counts(&self) -> SpawnFeatureCounts {
        let mut c = SpawnFeatureCounts {
            spawners: self.spawner_setups.len(),
            death_spawner_links: self.death_spawners.len(),
            ..SpawnFeatureCounts::default()
        };
        for setup in self.spawner_setups.values() {
            let e = &setup.extras;
            if let Some(f) = &e.formation {
                let kind = match f.shape {
                    Shape::Line { .. } => 0,
                    Shape::V { .. } => 1,
                    Shape::PieSlice { .. } => 2,
                    Shape::Rect { .. } => 3,
                    Shape::Markers(_) => 4,
                };
                c.formations[kind] += 1;
            }
            match e.launcher {
                Some(Launcher::Cone { .. }) => c.launchers[0] += 1,
                Some(Launcher::Markers { .. }) => c.launchers[1] += 1,
                None => {}
            }
            c.auto_fall += usize::from(e.auto_fall);
            if let Some(m) = &e.multi
                && !m.templates.is_empty()
            {
                c.multi_spawners += 1;
                c.multi_templates += m.templates.len();
            }
            match &e.effect {
                EffectConfig::None => {}
                EffectConfig::Inline(_) => c.inline_effects += 1,
                EffectConfig::File(_) => c.file_effects += 1,
            }
            if self.effect_delay(e).is_some() {
                c.delaying_effects += 1;
            }
        }
        c
    }

    /// How many spawners store an own placement (`en_qvOwnerProperties`) more than half a unit away
    /// from where their template stands (the census test: the placement the copies start from).
    #[must_use]
    pub fn spawner_origin_differs_from_template(&self) -> usize {
        self.spawner_setups
            .values()
            .filter(|s| {
                s.extras
                    .origin
                    .is_some_and(|o| (o.position - s.position).length() > 0.5)
            })
            .count()
    }

    /// How many placed puppets have a death spawner (diagnostics, the census test).
    #[must_use]
    pub fn death_spawner_links(&self) -> usize {
        self.death_spawners.len()
    }

    /// Fire the death spawner of puppet `id`, which has just died at `at` (called by
    /// [`Self::sync_deaths`]).
    pub(super) fn fire_death_spawner(&mut self, id: EntityId, at: Placement) {
        if let Some(spawner) = self.death_spawners.remove(&id) {
            let _ = self.death_spawn(spawner, at);
        }
    }

    /// Make every spawnee whose spawn effect has played by `end` (module docs on
    /// [`SpawnEffect`]), in due order.
    fn finish_delayed_spawns(&mut self, end: f64, made: &mut Vec<EntityId>) {
        if self.delayed_spawns.is_empty() {
            return;
        }
        let mut due: Vec<DelayedSpawn> = Vec::new();
        self.delayed_spawns.retain(|d| {
            if d.due <= end {
                due.push(d.clone());
                false
            } else {
                true
            }
        });
        due.sort_by(|a, b| a.due.total_cmp(&b.due));
        for d in due {
            if let Some(class) = d
                .carrier
                .as_ref()
                .filter(|_| self.carriers_flown)
                .and_then(|file| self.carrier_classes.get(file).copied())
            {
                self.launch_carrier(d, class);
                continue;
            }
            if let Some(id) = self.make_spawnee(d.spawner, &d.template, d.origin, d.launch) {
                if let Some(projectile) = d.carrier {
                    self.sounds
                        .push(crate::world_sounds::WorldSound::Delivered {
                            projectile,
                            position: d.origin.position,
                        });
                }
                made.push(id);
            }
        }
    }

    /// Say that a session flies the projectiles that carry spawnees (T09-311): it takes
    /// [`Self::take_carrier_launches`], flies each and hands the end back to
    /// [`Self::deliver_carried`]. Without it a carried spawnee appears at its spawner when the
    /// configured delay is over, as before.
    pub fn set_carriers_flown(&mut self, flown: bool) {
        self.carriers_flown = flown;
    }

    /// The carrying projectiles started since the last call.
    pub fn take_carrier_launches(&mut self) -> Vec<CarrierLaunch> {
        std::mem::take(&mut self.carrier_launches)
    }

    /// The spawnee a carrier's token stands for appears at `at`, where the projectile ended
    /// (`FinishConfigurationSpawning`, spec section 7): upright, turned to the closest player, with
    /// no launch velocity of its own (**stand-in**: the original hands its launch parameters on, and
    /// which of them reach the spawnee is not recovered). `None` for a token that is not carried.
    pub fn deliver_carried(&mut self, token: u64, at: Vec3) -> Option<EntityId> {
        let d = self.carriers_in_flight.remove(&token)?;
        let toward = self
            .closest_player(at, f32::MAX)
            .and_then(|id| self.players.get(&id))
            .map(|p| p.position - at)
            .filter(|d| d.x.abs() + d.z.abs() > 1e-4);
        let rotation = toward.map_or(d.origin.rotation, |d| {
            Quat::from_rotation_y((-d.x).atan2(-d.z))
        });
        let launch = Launch {
            velocity: Vec3::ZERO,
            launched: false,
            auto_fall: d.launch.auto_fall,
            dropped: false,
        };
        let origin = Placement {
            rotation,
            position: at,
        };
        self.make_spawnee(d.spawner, &d.template, origin, launch)
    }

    /// Start the projectile that carries `d`'s spawnee and wait for its end.
    fn launch_carrier(&mut self, mut d: DelayedSpawn, class: crate::projectile::ProjectileClass) {
        let token = self.next_carrier;
        self.next_carrier += 1;
        let velocity = d.launch.velocity;
        let owner = self.spawn_source_of(d.spawner).unwrap_or(d.spawner);
        // T09-790, T09-797: a marker may lie on the floor, and the original starts the projectile right
        // there: its physics pushes the body out. Nothing pushes here: a body that starts half in the
        // floor may leave it downwards and bring its spawnee under the level. So the session lifts it
        // by what its own shape needs ([`crate::projectile::clear_of_floor`]).
        let facing = effect_facing(velocity, d.origin.rotation);
        let body = d.carrier.as_ref().and_then(|f| self.carrier_bodies.get(f));
        let ball = body.map_or(crate::projectile::PROBE_RADIUS, ball_in);
        let rise = body.map_or(ball, |b| depth_below(b, facing).max(ball));
        self.carrier_launches.push(CarrierLaunch {
            token,
            class,
            position: d.origin.position,
            rise,
            direction: facing * Vec3::NEG_Z,
            speed: velocity.length(),
            life_after_touch: d.life_after_touch,
            ball,
            owner,
        });
        // Should the projectile never report its end, the spawnee is made where it started once its
        // longest life is over.
        d.due += f64::from(class.life_time.max(0.0)) + CARRIER_GRACE_SECONDS;
        self.carriers_in_flight.insert(token, d);
    }

    /// Make the spawnees whose carrying projectile never reported its end (module docs).
    fn finish_lost_carriers(&mut self, end: f64, made: &mut Vec<EntityId>) {
        let lost: Vec<u64> = self
            .carriers_in_flight
            .iter()
            .filter(|(_, d)| d.due <= end)
            .map(|(&t, _)| t)
            .collect();
        for token in lost {
            if let Some(d) = self.carriers_in_flight.remove(&token)
                && let Some(id) = self.make_spawnee(d.spawner, &d.template, d.origin, d.launch)
            {
                made.push(id);
            }
        }
    }

    /// Where the spawnee of `turn` of `extras` appears and what it is: the template the multi-spawner chooses (or `template`), the formation's placement
    /// around the spawner's origin, the launcher's velocity, the upright orientation
    /// (`SpawnSourceAndSpawnEffect` steps 2 to 4, `SpawnOneSpawnee` steps 1 and 2).
    fn plan_spawn(
        &mut self,
        extras: &SpawnExtras,
        template: &Arc<Record>,
        base: Placement,
        turn: Turn,
    ) -> (Arc<Record>, Placement, Vec3) {
        // T09-691: the markers a mover carries are where it has taken them.
        let now = |e: EntityId| self.marker_now(e);
        let formation = extras.formation.as_ref().and_then(|f| f.moved(&now));
        let launcher = extras.launcher.as_ref().and_then(|l| l.moved(&now));
        let closest = self
            .closest_player(base.position, f32::MAX)
            .and_then(|id| self.players.get(&id))
            .map(|p| p.position);
        let ctx = SpawnCtx {
            table: &self.spawn_table,
            rnd: extras.rnd,
            closest,
            gravity: self.spawn_gravity,
        };
        let mut origin = base;
        if let Some(formation) = formation.as_ref().or(extras.formation.as_ref()) {
            let (k, count) = turn.in_formation(extras.group_spawner);
            origin = formation.placement(&ctx, &mut self.spawn_fresh, base, k, count);
        }
        if extras.add_to_y != 0.0 && extras.multi.is_none() {
            origin.position.y += extras.add_to_y;
        }
        let mut velocity = Vec3::ZERO;
        let (k, total) = turn.in_formation(false);
        if let Some(launcher) = launcher.as_ref().or(extras.launcher.as_ref()) {
            velocity = launcher.velocity(&ctx, origin, std::f32::consts::FRAC_PI_4, k, total);
            // A markers launcher also turns the spawnee to the marker's orientation.
            if let Launcher::Markers { list, .. } = launcher
                && let Some(marker) = list.placement(ctx.table, ctx.rnd, k, total, closest)
            {
                origin.rotation = marker.rotation;
            }
        }
        // A random cone a tweak switched on overwrites the launcher's velocity.
        if let Some(cone) = &extras.random_cone {
            velocity = cone.velocity(&ctx, origin, std::f32::consts::FRAC_PI_4, k, total);
        }
        // More spawnees only repeat the templates' cycle: the whole run counts.
        let (k, total) = (turn.index, turn.total);
        let chosen = extras
            .multi
            .as_ref()
            .and_then(|m| {
                let weights: Vec<u32> = m.templates.iter().map(|(_, w)| *w).collect();
                choose_template(&self.spawn_table, &weights, m.randomise, m.rnd, k, total)
                    .map(|i| Arc::clone(&m.templates[i].0))
            })
            .unwrap_or_else(|| Arc::clone(template));
        origin.rotation = upright(origin.rotation);
        (chosen, origin, velocity)
    }

    /// Where the marker entity `entity` is now (a marker a mover carries, T09-691): its live world
    /// placement; `None` for an entity the model does not know.
    fn marker_now(&self, entity: EntityId) -> Option<Placement> {
        let t = self.model.world_transform(entity).ok()?;
        let rotation = Quat::from_array(t.rotation);
        (rotation.is_finite() && rotation.length_squared() > 1e-12).then(|| Placement {
            rotation: rotation.normalize(),
            position: Vec3::from_array(t.translation),
        })
    }

    /// The velocity the launcher gave `spawnee` when it was made (zero without a launcher); an
    /// item flies off with it ([`crate::free_body`]).
    #[must_use]
    pub fn launch_velocity(&self, spawnee: EntityId) -> Option<Vec3> {
        self.launch_velocities.get(&spawnee).copied()
    }
}

/// The spawner state a test or a diagnostic can read without the private types.
impl GameplayWorld {
    /// The state number and pending think of `spawner`'s procedure, as `(state, due)`: `due` is the
    /// spawner-clock time its next think runs (`None`: nothing pending). Tests and diagnostics.
    #[must_use]
    pub fn spawner_state(&self, spawner: EntityId) -> Option<(String, Option<f64>)> {
        let rt = self.spawners.get(self.runtime_index(spawner)?)?;
        Some((format!("{:?}", rt.state), rt.think.map(|(_, due)| due)))
    }

    /// The spawner clock: the simulation seconds [`Self::think_spawners`] has advanced.
    #[must_use]
    pub const fn spawner_time(&self) -> f64 {
        self.spawner_clock
    }
}

#[cfg(test)]
#[path = "entities_spawners_tests.rs"]
mod tests;
