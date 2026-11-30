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
//!   picked item counts the same way with the `...Picked` events
//!   ([`GameplayWorld::credit_spawnee_pick`]).
//!
//! Not modelled yet (T09-075): multi-spawner templates, formations, launchers, spawn effects and
//! sources, death spawners.

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, Transform, World};

use super::{GameplayWorld, MAX_SPAWNS_PER_THINK};
use crate::difficulty::Effective;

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
#[derive(Clone, Debug, PartialEq)]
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
}

/// Which script command started a [`SpawnerRuntime`] (`spawner-state-machine.md` section 4: "the
/// procedure is chosen by the script command, not by data") — `en_stSpawningType` 1-4; type 5
/// (`SpawnOne`) has no runtime of its own (module docs on
/// [`GameplayWorld::trigger_spawner_spawn_one`]: no delays, no states, it spawns and returns at
/// once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

/// The stored state number of `SpawnerState` (`spawner-state-machine.md` section 2) — only the
/// numbers code acts on. The number says which function ran last, not what is pending
/// ([`Think`] says that).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    /// 0: nothing pending, waiting for a command or a poke.
    Idle,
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Think {
    /// The function of a state `SetState` entered.
    Run(State),
    /// `StartSpawning` (its whole body is `SetState(5)`).
    StartSpawning,
    /// `CommonEntryPoint`.
    CommonEntry,
}

/// One spawner's own running procedure (module docs), advanced by
/// [`GameplayWorld::think_spawners`] once one of the `trigger_spawner_*` methods starts it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SpawnerRuntime {
    pub(super) entity: EntityId,
    template: Arc<Record>,
    position: Vec3,
    rotation: [f32; 4],
    pub(super) kind: SpawnerKind,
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
    /// `SpawnerKind::Group` only: `en_ctGroupsToSpawn`, the number of `SpawnGroup` commands
    /// still owed a group (section 4/8).
    groups_to_spawn: u32,
    /// `SpawnerKind::RespawnByGroup` only: `en_bRBGSpawnerIsSpawningGroup`.
    rbg_flag: bool,
}

impl SpawnerRuntime {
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
        }
    }

    /// The delay table of the simple entry (`spawner-state-machine.md` section 7), also the
    /// respawn-by-group table's last two rows: the initial delay before the first spawnee, the
    /// group delay at the start of a group, the single delay inside one.
    fn simple_delay(&self) -> f32 {
        if self.spawned == 0 {
            self.delay_initial
        } else if self.spawned.is_multiple_of(self.group.max(1)) {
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
            State::Idle | State::Spawn | State::Slot | State::WaitDeath => {}
        }
    }

    /// `EntitySpawnedInternalNotification`, after the spawn events (section 8).
    fn after_spawn_events(&mut self) {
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
#[derive(Clone, Debug, PartialEq)]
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
    /// The current chapter's limit of evil spawnees: `ChapterMaxes.txt`'s entry for it, else its
    /// own `ep_ctMaxEvilSpawneesAtOnce`; `None` is the 10,000 "no limit" of nearly every chapter,
    /// which the lag-factor gate reads as 30.
    chapter_limit: Option<f32>,
}

impl Default for SpawnSlots {
    fn default() -> Self {
        Self {
            waiting: [Vec::new(), Vec::new(), Vec::new()],
            lag: 0.0,
            multiplier: 1,
            chapter_limit: None,
        }
    }
}

/// `IsSpawningAllowed`'s limit when the lag-factor gate has nothing better (section 9).
const DEFAULT_LAG_LIMIT: f32 = 30.0;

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

    /// The current chapter's limit of evil spawnees at once, for the lag-factor gate (module
    /// docs); `None` is "no limit set" (the gate then uses 30).
    pub fn set_chapter_spawn_limit(&mut self, limit: Option<f32>) {
        self.slots.chapter_limit = limit;
    }

    /// The world info's lag factor (`en_fEnemyLagFactor`): diagnostics and tests.
    #[must_use]
    pub fn enemy_lag_factor(&self) -> f32 {
        self.slots.lag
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
        if self.spawners.iter().any(|s| s.entity == spawner) {
            return false;
        }
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            return false;
        };
        let base_total = setup.ct_total.max(0) as u32;
        let total = if setup.limit_type == 4 {
            base_total
        } else {
            effective.spawn_count(base_total)
        };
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
            groups_to_spawn: u32::from(kind == SpawnerKind::Group),
            rbg_flag: false,
        };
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
    /// spawnee from `spawner`'s own template at once and return it — "no ammo test, no
    /// multiplier, no delay, no states": unlike the other four commands this does not touch
    /// `Self::spawners` at all, so it works regardless of whatever procedure (if any) is
    /// already running, and does not count toward that procedure's own `total`/`spawned`.
    /// Updates [`Self::last_spawned`] and raises `"SpawneeAvailable"` exactly like a spawn from
    /// the ticked procedures. Returns `None` for an id this world never recognised as a spawner,
    /// or when the copy itself is refused (module docs on `Self::spawn_copy`).
    pub fn trigger_spawner_spawn_one(&mut self, spawner: EntityId) -> Option<EntityId> {
        let setup = self.spawner_setups.get(&spawner)?;
        let template = Arc::clone(&setup.template);
        let (position, rotation) = (setup.position, setup.rotation);
        let id = self.spawn_copy(&template, position, rotation)?;
        self.last_spawned.insert(spawner, id);
        self.raise_spawner_event("SpawneeAvailable", spawner);
        Some(id)
    }

    /// This world's own difficulty/co-op/player-count scaling for a spawner a level script
    /// starts (module docs on `Self::spawn_effective` the field): `PlaySession` calls this
    /// every update from its own `effective_difficulty` so a later difficulty or player-count
    /// change is reflected before the next script-triggered spawn, exactly as
    /// `PlaySession::spawn_gameplay_entities` already did for T09-018's own stopgap.
    pub fn set_spawn_effective(&mut self, effective: Effective) {
        self.spawn_effective = effective;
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
            self.puppets.insert(id, puppet);
            self.roster_serial += 1;
        } else if let Some(item) = self.build_item_runtime(id) {
            self.items.insert(id, item);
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

    /// The runtime of `spawner`, if one has been started.
    fn runtime_index(&self, spawner: EntityId) -> Option<usize> {
        self.spawners.iter().position(|s| s.entity == spawner)
    }

    /// `IsSpawningAllowed(spawner)` (`spawner-state-machine.md` section 9,
    /// `mechanism-classes-world-info.md` section 3). With the enemy multiplier above 1 the
    /// lag-factor gate decides for every limited type: the spawner's own lag factor added to the
    /// world's must stay below the chapter's limit, and only an allowed spawn commits the sum.
    /// Otherwise (single player) an evil spawn adds its lag factor unconditionally and the occupied
    /// container's count is compared with the limit: **the occupied containers are never filled in
    /// the original** (section 10), so the count is 0 and the spawn is allowed.
    fn spawning_allowed(&mut self, spawner: EntityId) -> bool {
        let Some(rt) = self.runtime_index(spawner).map(|i| &self.spawners[i]) else {
            return true;
        };
        let (limit_type, lag_factor) = (rt.limit_type, rt.lag_factor);
        if limit_type == 1 || container_of(limit_type).is_none() {
            return true;
        }
        if self.slots.multiplier > 1 {
            let candidate = lag_factor + self.slots.lag;
            let limit = self.slots.chapter_limit.unwrap_or(DEFAULT_LAG_LIMIT);
            if candidate >= limit {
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
    /// ([`Self::spawned_by`]) — counts it, raises `OneKilled`/`GroupKilled`/`AllKilled`, hands the
    /// world's lag factor back for an evil spawnee (`CharacterDied`) and, for
    /// `SpawnerKind::MaintainGroup`/`SpawnerKind::RespawnByGroup`, starts the
    /// `en_fSpawneeDeathDelay` wait once the right condition is met ("a death in state 9 sets
    /// state 8"; "if state is 11 and killed >= spawned: RBG := 1 and `SetState(8)`").
    /// [`Self::sync_deaths`] calls this for every puppet it destroys; does nothing for an id
    /// nothing here ever spawned. The events are raised at `m` = 1 (`OneKilled` every death,
    /// `GroupKilled` every `en_ctGroup`-th, `AllKilled` at the scaled total): this engine scales
    /// counts through [`Effective::spawn_count`], not a literal multiplier.
    pub fn credit_spawnee_death(&mut self, spawnee: EntityId) {
        let Some(spawner) = self.spawned_by.remove(&spawnee) else {
            return;
        };
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        if self.spawners[i].limit_type == 3 && self.puppets.contains_key(&spawnee) {
            let lag = self.spawners[i].lag_factor;
            self.slots.lag = (self.slots.lag - lag).max(0.0);
        }
        self.count_one_gone(spawner, ["OneKilled", "GroupKilled", "AllKilled"]);
        // The internal notification: a handler of the events above may have moved the spawner on.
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
    /// wakes the first waiting spawner of its type) and does **not** call the internal
    /// notification, so a maintain-group spawner of items does not refill on a pick
    /// (`spawner-state-machine.md` section 8). [`Self::collect_pickups`] calls this for every item
    /// it grants; does nothing for an id nothing here ever spawned.
    pub fn credit_spawnee_pick(&mut self, spawnee: EntityId) {
        let Some(spawner) = self.spawned_by.remove(&spawnee) else {
            return;
        };
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let limit_type = self.spawners[i].limit_type;
        self.count_one_gone(spawner, ["OnePicked", "GroupPicked", "AllPicked"]);
        self.wake_first_waiting(limit_type);
    }

    /// The counting of `OnSpawneeKilled`/`OnSpawneePicked` (section 4): the counter and the three
    /// events named by `names` (one, group, all).
    fn count_one_gone(&mut self, spawner: EntityId, names: [&str; 3]) {
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let rt = &mut self.spawners[i];
        rt.killed += 1;
        let (killed, total, group) = (rt.killed, rt.total, rt.group.max(1));
        self.raise_spawner_event(names[0], spawner);
        if killed.is_multiple_of(group) {
            self.raise_spawner_event(names[1], spawner);
        }
        if killed >= total {
            self.raise_spawner_event(names[2], spawner);
        }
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
        // **Chosen**, not a reading: a handful of real "misc" ambient spawners store a design total
        // in the tens or hundreds of thousands at a near-zero delay
        // (`docs/re/mechanism-classes-spawners.md` section 2's own "misc" examples). The original
        // spreads that over real steps (one spawn per three), this engine over calls: once a call
        // has made `MAX_SPAWNS_PER_THINK` spawnees the rest resume on the next one (a due think
        // keeps its due time, so nothing is skipped or double-counted).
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
            Think::Run(State::Slot) => {
                let spawner = self.spawners[i].entity;
                let next = if self.spawners[i].limit_type != 3 || self.spawning_allowed(spawner) {
                    State::Spawn
                } else {
                    State::Retry
                };
                self.spawners[i].set_state(next, now);
            }
            Think::Run(State::Spawn) => self.spawn_one(i, now, made),
            Think::Run(state) => self.spawners[i].run_state(state, now),
        }
    }

    /// State 3 (`SpawnSourceAndSpawnEffect` → `SpawnOneSpawnee` → `CountOneSpawned`): make the
    /// spawnee, raise `SpawneeAvailable`, count it, and run `CommonEntryPoint` again.
    fn spawn_one(&mut self, i: usize, now: f64, made: &mut Vec<EntityId>) {
        let rt = &self.spawners[i];
        let (spawner, template, position, rotation) = (
            rt.entity,
            Arc::clone(&rt.template),
            rt.position,
            rt.rotation,
        );
        let Some(id) = self.spawn_copy(&template, position, rotation) else {
            // `CancelSpawningInProgress` (section 5): hand the slot and the lag back, and retry at
            // the next step of the procedure rather than abandon the run.
            let (limit_type, lag) = (self.spawners[i].limit_type, self.spawners[i].lag_factor);
            self.slots.lag = (self.slots.lag - lag).max(0.0);
            self.wake_first_waiting(limit_type);
            self.spawners[i].common_entry(now);
            return;
        };
        made.push(id);
        self.spawned_by.insert(id, spawner);
        self.last_spawned.insert(spawner, id);
        self.raise_spawner_event("SpawneeAvailable", spawner);
        // `CountOneSpawned`: the handlers above may have changed the runtime, so look it up again.
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        self.spawners[i].spawned += 1;
        let (spawned, total, group, limit_type) = {
            let rt = &self.spawners[i];
            (rt.spawned, rt.total, rt.group.max(1), rt.limit_type)
        };
        self.raise_spawner_event("OneSpawned", spawner);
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
        self.spawners[i].after_spawn_events();
        self.spawners[i].common_entry(now);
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
