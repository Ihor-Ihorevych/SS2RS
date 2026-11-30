//! Per-enemy attack richness (roadmap T09-048): each puppet's own `.ep` attack record — speed
//! range, melee range/damage, a shooting process's own pacing and projectile class — in place of
//! T09-041's one shared, provisional [`crate::ai::AiProfile`] (Kleer's own numbers for every
//! puppet).
//!
//! Specs: `docs/re/enemy-runtime-behavior.md`, `docs/re/enemy-runtime-tables.md`,
//! `docs/re/puppet-attacks.md`, `docs/re/puppet-record-members.md` section 8.
//!
//! ## T09-063 update: the real `.cb` replaces this stand-in wherever a file loads
//!
//! `ss2-format-cb` reads the character behaviour files and [`crate::behavior`]/[`crate::brain`]
//! run them: a puppet whose placed record names a loadable `.cb`
//! ([`crate::entities::PuppetRuntime::brain`]) walks the behaviour's own per-state, per-medium
//! bands and its band/state/behaviour-wide action lists, and its `SBAMelee`/`SBAShoot` actions
//! resolve to the attack records of this puppet's own `.ep` **by id** ([`AttackTables`]). What
//! this module still provides for such a puppet is the nominal speed, the knock-out record and
//! the attack tables; the two-band stand-in below ([`EnemyAttackProfile::bands`],
//! [`band_handler`]) is now only the fallback for a puppet whose `.cb` is missing (or whose
//! behaviour cannot be compiled), as the sections below describe it.
//!
//! ## Scope: the `.ep` side only, not the full `.cb` band/weighted-selection model
//!
//! *(Historical, T09-048: this describes the stand-in the fallback still uses.)*
//!
//! `enemy-runtime-behavior.md` section 1 is explicit that the real action-selection formula
//! (weights, validity terms, the frequency-over-position graph) is **still open** — T01-126,
//! closed by the oracle capture T01-434 — and the roadmap line for this task says to use "the
//! simplest rule the spec supports" and label it. **No `.cb` behavior-file reader exists in this
//! codebase** (one is a sizeable new format crate on its own, out of this task's budget), so this
//! module reads only the `.ep` side of the join `enemy-runtime-behavior.md` already did by hand:
//! a puppet's own `CPuppetAttack` record (`pp_paPuppetAttack`: `pa_cmaMelee`'s first attack's
//! first blast, `pa_aspShoot`'s first process and its first blast's projectile). The **band
//! distances** `.cb` would otherwise supply (`enemy-runtime-tables.md`'s "Dist" column) are
//! approximated from numbers already in the `.ep` file: a melee attack's own blast radius
//! (`mb_fDamageRadius`) stands in for the band's own outer distance — true in every worked
//! example `enemy-runtime-behavior.md` section 1 gives except SciFi_Grunt's `Kick` (band 2 m,
//! radius 3 m; kept as the data's own number, not forced to the band's) — and a shooting
//! process's own `sp_fStartAttackDistance` gates the shot exactly as the real engine's
//! `WaitStartAttackDistance` does (`puppet-attacks.md` section 4 step 2).
//!
//! **Chosen band/selection rule** (labelled, not a reading): melee whenever the horizontal
//! distance is within the melee blast's own radius (closing the distance first is still `ai.md`'s
//! own inferred nearest-first order, already T09-041's choice); otherwise shoot whenever the
//! shooting process's own gate allows it (`sp_fStartAttackDistance` `-1`/non-positive means
//! "always available", the common case: 106 of 123 processes, `puppet-attacks.md` section 1). The
//! two are never both tried in the same tick, and a puppet with neither simply does not attack
//! (falls back, below). **Left to a follow-up** (split off, not attempted here): a real `.cb`
//! reader, multiple states/bands/movers per character, and the weighted selection formula
//! (T01-126/T01-434 already own the formula itself; a new task would own just the reader).
//!
//! **T09-042 update**: the old rule here ("melee whenever in radius, else shoot whenever its own
//! gate allows") is now [`EnemyAttackProfile::bands`] fed through `crate::ai::band_lookup`
//! (`brain-movement.md` section 2's own lookup, unsimplified), rather than a hand-rolled
//! if/else — melee no longer wins just because it is tried first in code: whichever of the two
//! bands is *narrower* (ascending by distance, as the data's own `.cb` lists always are) wins at
//! a given distance, matching the spec's own "the narrowest band that still contains the foe"
//! rule even when a shoot gate happens to be smaller than a melee radius.
//! [`EnemyAttackProfile::engage_range`] is now the **farther** of the two band distances, not
//! always the melee one, so
//! `crate::entities::GameplayWorld::think_ai` stops the chase once the puppet is inside *either*
//! band and then re-runs the band lookup each tick (while stationary, in `AiPhase::Attack`) to
//! decide which of the two actually fires at the frozen distance — closer to the spec's "the
//! band changes as the distance changes" than the old single static range.
//!
//! **A real limitation this still accepts**: a puppet with *both* a melee and a shooting record
//! (Kleer's own `Slash` band plus its behavior-wide `Chainballs`, the common shape in
//! `enemy-runtime-tables.md`) still only ever fires the one the band lookup currently resolves to
//! at its *stopped* distance — the original can shoot *while still approaching*, since a
//! behavior-wide shot has no band and is evaluated independently of the mover/band state, but
//! this engine's state machine is a single Idle/Chase/Attack phase with one stop distance, not
//! several concurrent evaluations running every tick while still moving. Letting a dual-capable
//! enemy shoot while approaching too is exactly the weighted/concurrent selection formula's job
//! (T01-126/T01-434), still out of scope.
//!
//! ## Fallback
//!
//! [`EnemyAttackProfile::fallback`] is T09-041's old shared [`crate::ai::AiProfile`] numbers read
//! as a melee-only profile — used whenever a puppet has no `params_path`, the file does not
//! parse, it is not a legged puppet (no three-environment-record land speed range), or it has
//! neither a melee nor a shooting record at all. [`EnemyAttackCounts`] (returned by
//! [`crate::entities::GameplayWorld::resolve_enemy_attacks`]) reports how many of each.
//!
//! ## The per-puppet nominal speed
//!
//! `puppet-record-members.md` section 8: `GetDeclaredNominalVelocity = SpeedMin + (SpeedMax -
//! SpeedMin) x rnd`, where `rnd` is the puppet's own `en_fRnd`, drawn once at creation (uniform in
//! `[0, 1)`) and fixed for its life — so two placed copies of the same enemy walk at two
//! different, but each individually constant, speeds. This engine does not yet store a per-puppet
//! random seed at creation (no such field exists on [`crate::entities::PuppetRuntime`] today), so
//! [`nominal_speed`] draws a **deterministic stand-in** instead: a fixed hash of the puppet's own
//! [`EntityId`] into `[0, 1)`. This keeps the one property the formula and this task's own
//! determinism test actually need — the *same* puppet always gets the *same* nominal speed, every
//! run — without claiming to reproduce the original's true random draw.
//!
//! `deterministic_unit` is also handed to `crate::movers`/`crate::ai::Blackboard::observe_band`
//! as the puppet's own `en_fRnd` stand-in for mover selection (`CMCCircleAroundFoe`'s own
//! `circle_right` draw, `CMCStayInArea`/`CMCCircleAroundFoe`'s own radius `blend`, T09-043's own
//! module docs): one deterministic per-puppet value standing in for what the original draws
//! independently per mover/member.

use ss2_vfs::{Vfs, VfsPath};

use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_sim::EntityId;

use crate::ai::AiProfile;
use crate::projectile::ProjectileClass;
use crate::projectile_data::load_projectile_class;
use crate::weapon_data::nth_member;

/// `puppet-attacks.md` section 4 step 4's own "as fast as the animation allows" case (every
/// pacing number 0) has no animation length in this clean-room's data; a small, labelled floor so
/// such a process still paces at a bounded rate rather than firing every tick.
pub const MIN_SHOOT_COOLDOWN: f32 = 0.2;

/// A default engagement distance for a shoot-only enemy (no melee record) whose process has no
/// start-distance gate (`-1`, the common case). **Chosen**, like `AiProfile::attack_cooldown`,
/// not read from data: close enough that the puppet still has to approach, far enough that it is
/// not melee range.
pub const DEFAULT_RANGED_ENGAGE_DISTANCE: f32 = 20.0;

/// One resolved melee attack: `CMeleeBlast`'s own radius and damage (`puppet-attacks.md` section
/// 1 / `enemy-runtime-tables.md`'s "melee: damage x radius" column).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeleeAttack {
    /// `mb_fDamageRadius`, metres — this profile's own stand-in for the `.cb` band's outer
    /// distance (module docs).
    pub range: f32,
    /// `mb_slDamage`.
    pub damage: f32,
}

/// One resolved shooting process: its own gate distance and CGS pacing (`puppet-attacks.md`
/// section 4), the blast count, and the first blast's own projectile class when it has one
/// (`sb_pgppProjectileParams`, resolved eagerly here so firing it later needs no further I/O).
#[derive(Clone, Debug, PartialEq)]
pub struct ShootAttack {
    /// `sp_fStartAttackDistance`: `-1` (or any non-positive value) means "always available".
    pub start_distance: f32,
    /// `sp_fWaitBeforeShooting`.
    pub wait_before: f32,
    /// `sp_fAimTime`.
    pub aim_time: f32,
    /// `sp_fWaitAfterShooting`.
    pub wait_after: f32,
    /// How many blasts `sp_csbBlasts` lists (at least 1).
    pub blast_count: u32,
    /// The first blast's own projectile class, already loaded (`None` for a bullets-only blast —
    /// not modelled here, a follow-up).
    pub projectile: Option<ProjectileClass>,
}

impl ShootAttack {
    /// `wait_before + aim_time + wait_after` (each clamped to `0` first: `-1` means "disabled" in
    /// the data, not "negative wait"), floored at [`MIN_SHOOT_COOLDOWN`] (module docs).
    #[must_use]
    pub fn cooldown(&self) -> f32 {
        let sum = self.wait_before.max(0.0) + self.aim_time.max(0.0) + self.wait_after.max(0.0);
        sum.max(MIN_SHOOT_COOLDOWN)
    }

    /// Whether `horizontal_distance` passes this process's own gate (module docs: "Chosen
    /// band/selection rule").
    #[must_use]
    pub fn in_range(&self, horizontal_distance: f32) -> bool {
        self.start_distance <= 0.0 || horizontal_distance <= self.start_distance
    }
}

/// `SKnockOutParams` (roadmap T09-058, `docs/re/puppet-legged-sequences.md` section 1): the two
/// numbers `CheckImpulseForKnockOut`/`StartKO` need once `kop_bCanBeInKO` is set — the reader
/// below only ever builds one when it is, so there is no separate flag to carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnockOutParams {
    /// `kop_fKOKickImpulse`: the impulse-vector-length threshold `CheckImpulseForKnockOut` gates
    /// on (`crate::damage::knockback_impulse_magnitude`'s own units).
    pub kick_impulse: f32,
    /// `kop_fKOSleep`: the minimum knock-down time for a living puppet (section 1 step 3's own
    /// "the wait is ... `max(d, kop_fKOSleep)`"), used here as the whole knock-down wait itself —
    /// **provisional** (`crate::entities` module docs on `PuppetRuntime::ko`): this engine has no
    /// transition-animation length to take the other side of that `max` with, so the data's own
    /// sleep number stands in for the full "down" duration the spec's own test vector already
    /// shows it usually dominates (0.8 s transition, 2.0 s sleep -> 2.0 s wait).
    pub sleep: f32,
}

/// One puppet's own resolved attack numbers (module docs), covering this task's priority slice:
/// speed, melee, shoot, knock-out.
#[derive(Clone, Debug, PartialEq)]
pub struct EnemyAttackProfile {
    /// [`nominal_speed`]'s own draw, metres/second.
    pub chase_speed: f32,
    /// `None` when the puppet's file has no melee attack at all (e.g. a pure shooter).
    pub melee: Option<MeleeAttack>,
    /// `None` when the puppet's file has no shooting process at all (e.g. a pure melee fighter).
    pub shoot: Option<ShootAttack>,
    /// `None` when `kop_bCanBeInKO` is unset (72 of 82 legged parameter files,
    /// `docs/re/puppet-legged-sequences.md` section 1's invariant 2) or no knock-out record at
    /// all exists (every non-legged/fallback profile): this puppet can never be knocked out.
    pub knockout: Option<KnockOutParams>,
}

impl EnemyAttackProfile {
    /// T09-041's old shared profile, read as a melee-only [`EnemyAttackProfile`] (module docs:
    /// "Fallback").
    #[must_use]
    pub fn fallback(profile: &AiProfile) -> Self {
        Self {
            chase_speed: profile.chase_speed,
            melee: Some(MeleeAttack {
                range: profile.attack_range,
                damage: profile.attack_damage,
            }),
            shoot: None,
            knockout: None,
        }
    }

    /// This profile's own band list (module docs: "T09-042 update"), fed to
    /// `crate::ai::band_lookup` in ascending-distance order (`brain-movement.md` section 2's own
    /// invariant): [`crate::ai::BandId::Melee`]'s distance is the melee blast's own radius
    /// (`mb_fDamageRadius`, the enclosing module's own band-distance stand-in);
    /// [`crate::ai::BandId::Shoot`]'s is the shooting process's own gate distance
    /// (`sp_fStartAttackDistance`) when positive, else [`DEFAULT_RANGED_ENGAGE_DISTANCE`] (the
    /// same stand-in [`Self::engage_range`] already used before this task). At most two entries
    /// (no `.cb` reader exists, module docs), so a fixed-size array, never a `Vec`: the second
    /// return value is how many of the two slots are populated.
    #[must_use]
    pub fn bands(&self) -> ([crate::ai::Band<crate::ai::BandId>; 2], usize) {
        let mut bands = [
            crate::ai::Band {
                id: crate::ai::BandId::Melee,
                distance: 0.0,
            },
            crate::ai::Band {
                id: crate::ai::BandId::Shoot,
                distance: 0.0,
            },
        ];
        let mut len = 0;
        if let Some(melee) = &self.melee {
            bands[len] = crate::ai::Band {
                id: crate::ai::BandId::Melee,
                distance: melee.range,
            };
            len += 1;
        }
        if let Some(shoot) = &self.shoot {
            let distance = if shoot.start_distance > 0.0 {
                shoot.start_distance
            } else {
                DEFAULT_RANGED_ENGAGE_DISTANCE
            };
            bands[len] = crate::ai::Band {
                id: crate::ai::BandId::Shoot,
                distance,
            };
            len += 1;
        }
        // The data's own bands are always ascending (`brain-movement.md` section 2.4); this
        // crate builds the two from independent `.ep` numbers, so enforce it defensively rather
        // than assume a melee radius is always the smaller of the two.
        if len == 2 && bands[0].distance > bands[1].distance {
            bands.swap(0, 1);
        }
        (bands, len)
    }

    /// The distance at which the puppet should stop chasing and start running the band lookup
    /// each tick (module docs: "T09-042 update"): the farther of [`Self::bands`]' own distances,
    /// or `0.0` for a puppet with neither (should not happen: [`resolve_one`] refuses such a
    /// file, and [`Self::fallback`] always has a melee).
    #[must_use]
    pub fn engage_range(&self) -> f32 {
        let (bands, len) = self.bands();
        bands[..len]
            .iter()
            .map(|b| b.distance)
            .fold(0.0_f32, f32::max)
    }
}

/// The attack an action list can pick (T09-044): the two kinds this crate resolves from a `.ep`
/// file, standing in for the real action catalogue (`SBAMelee`, `SBAShoot`) until a `.cb` reader
/// supplies the lists (T09-063).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackAction {
    /// The melee blast.
    Melee,
    /// The shooting process.
    Shoot,
    /// An action of a real `.cb` behaviour (T09-063): an index into
    /// [`crate::behavior::CompiledBehavior::action`]'s table. What it does is
    /// [`crate::brain::resolve_action`]'s business.
    Behavior(u32),
}

/// The `Action` handler of one band, built from what [`EnemyAttackProfile`] knows: a single
/// action of weight 1 and no term — the shape of the great majority of stored band lists (852 of
/// 853 stored actions have weight 1 or more, and 749 carry no term). **Labelled stand-in, now
/// only the fallback** (T09-063): a puppet whose `.cb` loads gets the real list (several weighted
/// actions, `Pass on handling`/`Do nothing` entries, validity terms, [`crate::behavior`]); with
/// one entry the weighted draw is certain, so it picks exactly what
/// the band lookup already named, but it now goes through the real selection
/// ([`crate::action_select::handle_moment`]) and its random stream.
#[must_use]
pub fn band_handler(band: crate::ai::BandId) -> crate::action_select::MomentHandler<AttackAction> {
    use crate::action_select::{ActionEntry, ActionKind, Moment, MomentHandler};
    let action = match band {
        crate::ai::BandId::Melee => AttackAction::Melee,
        crate::ai::BandId::Shoot => AttackAction::Shoot,
        // A real band's handler is built by `crate::behavior`, never by this stand-in.
        crate::ai::BandId::Area(_) => AttackAction::Melee,
    };
    MomentHandler::single(
        Moment::Action,
        vec![ActionEntry::new(ActionKind::Act(action), 1.0)],
    )
}

/// Every attack record of one puppet's `.ep` file by its own id (T09-063): what a real `.cb`
/// action's id (`SBAMelee.mel_idMeleeAttack`, `SBAShoot.as_idShoot`) names
/// (`docs/re/enemy-runtime-behavior.md` section 1: the join of the two files). The profile above
/// keeps only the first of each kind, for the stand-in bands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttackTables {
    /// `CMeleeAttack`'s `ma_idName` and its first blast.
    pub melee: Vec<(String, MeleeAttack)>,
    /// `CShootingProcess`'s `sp_idName` and the process.
    pub shoot: Vec<(String, ShootAttack)>,
}

impl AttackTables {
    /// The melee attack called `id`.
    #[must_use]
    pub fn melee_named(&self, id: &str) -> Option<&MeleeAttack> {
        self.melee.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }

    /// The shooting process called `id`.
    #[must_use]
    pub fn shoot_named(&self, id: &str) -> Option<&ShootAttack> {
        self.shoot.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }
}

/// How many puppets resolved their own attack record versus fell back to
/// [`EnemyAttackProfile::fallback`] (`crate::entities::GameplayWorld::resolve_enemy_attacks`'s own
/// report).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnemyAttackCounts {
    /// Resolved its own melee/shoot record from its own `.ep` file.
    pub resolved: usize,
    /// Fell back to [`EnemyAttackProfile::fallback`] (no path, a parse failure, not a legged
    /// puppet, or neither a melee nor a shoot record).
    pub fallback: usize,
    /// Puppets that run their real `.cb` behaviour (T09-063, `crate::brain`).
    pub behaviors: usize,
    /// Puppets whose record names a `.cb` file that did not load or compile: they keep the
    /// stand-in bands.
    pub behaviors_missing: usize,
}

/// A fixed hash of `id` into `[0, 1)` (module docs: "The per-puppet nominal speed") — splitmix64's
/// own finalizer mix, chosen only for being a simple, well-mixed, allocation-free integer hash,
/// not for any property the original's own random generator has.
pub(crate) fn deterministic_unit(id: EntityId) -> f32 {
    let mut x = id.to_u64().wrapping_add(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) / (1u64 << 24) as f32
}

/// `SpeedMin + (SpeedMax - SpeedMin) x rnd` (`puppet-record-members.md` section 8), `rnd` the
/// deterministic stand-in (module docs). `min` above `max` swaps them first (defensive: the
/// install never stores this, `puppet-record-members.md` invariant 5).
#[must_use]
pub fn nominal_speed(min: f32, max: f32, id: EntityId) -> f32 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    lo + (hi - lo) * deterministic_unit(id)
}

/// The land environment record's own speed range (`SLeggedPuppetParams.1`, the first of the
/// three environment records — land/air/water, `puppet-record-members.md` section 8 — positions
/// `.3`/`.4` within it, zero-indexed as [`nth_member`] takes them).
fn land_speed_range(root: &ParamObject) -> Option<(f32, f32)> {
    let env = nth_member(root, "SLeggedPuppetParams", 0)?.as_object()?;
    let min = nth_member(env, "SPuppetEnvironmentParams", 2)?.as_f64()? as f32;
    let max = nth_member(env, "SPuppetEnvironmentParams", 3)?.as_f64()? as f32;
    Some((min, max))
}

fn as_f32(obj: &ParamObject, name: &str) -> Option<f32> {
    obj.find(name)
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
}

/// The first blast of one `CMeleeAttack` (module docs: "Chosen band/selection rule").
fn melee_attack_of(first: &ParamObject) -> Option<MeleeAttack> {
    // `ep-schema.md`'s own (unusual) stored name for `CMeleeAttack`'s own blast list.
    let blast = first
        .find("sp_cmbMeleeBlasts")?
        .as_list()?
        .first()?
        .as_object()?;
    Some(MeleeAttack {
        range: as_f32(blast, "mb_fDamageRadius")?,
        damage: as_f32(blast, "mb_slDamage")?,
    })
}

/// `CPuppetAttack.pa_cmaMelee`'s first attack's first blast.
fn first_melee_attack(attack: &ParamObject) -> Option<MeleeAttack> {
    melee_attack_of(
        attack
            .find("pa_cmaMelee")?
            .as_list()?
            .first()?
            .as_object()?,
    )
}

/// One `CShootingProcess` (module docs).
fn shoot_process_of(sp: &ParamObject, vfs: &dyn Vfs) -> ShootAttack {
    let start_distance = as_f32(sp, "sp_fStartAttackDistance").unwrap_or(-1.0);
    let wait_before = as_f32(sp, "sp_fWaitBeforeShooting").unwrap_or(0.0);
    let aim_time = as_f32(sp, "sp_fAimTime").unwrap_or(0.0);
    let wait_after = as_f32(sp, "sp_fWaitAfterShooting").unwrap_or(0.0);
    let blasts = sp
        .find("sp_csbBlasts")
        .and_then(ParamValue::as_list)
        .unwrap_or(&[]);
    let blast_count = (blasts.len() as u32).max(1);
    let projectile = blasts
        .first()
        .and_then(ParamValue::as_object)
        .and_then(|b| b.find("sb_pgppProjectileParams"))
        .and_then(ParamValue::as_file)
        .and_then(|p| VfsPath::new(p).ok())
        .and_then(|path| load_projectile_class(vfs, &path).ok());
    ShootAttack {
        start_distance,
        wait_before,
        aim_time,
        wait_after,
        blast_count,
        projectile,
    }
}

/// `CPuppetAttack.pa_aspShoot`'s first process (module docs).
fn first_shoot_process(attack: &ParamObject, vfs: &dyn Vfs) -> Option<ShootAttack> {
    let sp = attack
        .find("pa_aspShoot")?
        .as_list()?
        .first()?
        .as_object()?;
    Some(shoot_process_of(sp, vfs))
}

/// Every melee attack and shooting process of `attack` by id (T09-063, [`AttackTables`]).
fn attack_tables(attack: &ParamObject, vfs: &dyn Vfs) -> AttackTables {
    let mut tables = AttackTables::default();
    let objects = |name: &str| {
        attack
            .find(name)
            .and_then(ParamValue::as_list)
            .unwrap_or(&[])
            .iter()
            .filter_map(ParamValue::as_object)
            .collect::<Vec<_>>()
    };
    for ma in objects("pa_cmaMelee") {
        if let (Some(ParamValue::Ident(id)), Some(a)) = (ma.find("ma_idName"), melee_attack_of(ma))
        {
            tables.melee.push((id.clone(), a));
        }
    }
    for sp in objects("pa_aspShoot") {
        if let Some(ParamValue::Ident(id)) = sp.find("sp_idName") {
            tables.shoot.push((id.clone(), shoot_process_of(sp, vfs)));
        }
    }
    tables
}

/// `SLeggedPuppetParams.lpp_kopKnockOutParams` (`ep-schema.md`, a direct, uniquely-named member —
/// unlike [`land_speed_range`]'s positional environment record, [`ParamObject::find`] alone
/// reaches it). `None` when the member is missing (not a legged puppet, already excluded by
/// [`resolve_one`]'s own land-speed-range gate) or `kop_bCanBeInKO` is unset/absent (72 of 82
/// legged files — `docs/re/puppet-legged-sequences.md` section 1): this puppet simply cannot be
/// knocked out, not a parse failure.
fn knockout_params(root: &ParamObject) -> Option<KnockOutParams> {
    let kop = root.find("lpp_kopKnockOutParams")?.as_object()?;
    let can_be_ko = kop
        .find("kop_bCanBeInKO")
        .and_then(ParamValue::as_i64)
        .unwrap_or(0)
        != 0;
    if !can_be_ko {
        return None;
    }
    Some(KnockOutParams {
        kick_impulse: as_f32(kop, "kop_fKOKickImpulse")?,
        sleep: as_f32(kop, "kop_fKOSleep")?,
    })
}

/// Read one puppet's own [`EnemyAttackProfile`] from its `.ep` file at `params_path`.
///
/// # Errors
/// The path does not parse, the file cannot be read or decoded, it is not a legged puppet (no
/// three-environment-record land speed range, module docs: "Fallback"), or it has neither a
/// melee nor a shooting record at all.
pub fn resolve_one(
    vfs: &dyn Vfs,
    params_path: &str,
    id: EntityId,
) -> Result<EnemyAttackProfile, String> {
    resolve_with_range(vfs, params_path, id).map(|(profile, _)| profile)
}

/// [`resolve_one`] plus the land speed range the nominal speed was drawn from, so a copy of the
/// puppet made later (a spawner's spawnee, T09-063) can draw its own speed from the same range
/// without reading the file again ([`nominal_speed`]).
///
/// # Errors
/// As [`resolve_one`].
pub fn resolve_with_range(
    vfs: &dyn Vfs,
    params_path: &str,
    id: EntityId,
) -> Result<(EnemyAttackProfile, (f32, f32)), String> {
    let path = VfsPath::new(params_path).map_err(|e| format!("{params_path}: {e}"))?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let ep = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    let root = &ep.root;
    let (speed_min, speed_max) = land_speed_range(root)
        .or_else(|| crate::turret::turn_rate_of(root).map(|_| (0.0, 0.0)))
        .ok_or_else(|| {
            format!(
                "{}: neither a legged puppet (no land speed range) nor a turret",
                path.as_str()
            )
        })?;
    let attack = root
        .find("pp_paPuppetAttack")
        .and_then(ParamValue::as_object);
    let melee = attack.and_then(first_melee_attack);
    let shoot = attack.and_then(|a| first_shoot_process(a, vfs));
    if melee.is_none() && shoot.is_none() {
        return Err(format!(
            "{}: no melee or shoot attack record",
            path.as_str()
        ));
    }
    Ok((
        EnemyAttackProfile {
            chase_speed: nominal_speed(speed_min, speed_max, id),
            melee,
            shoot,
            knockout: knockout_params(root),
        },
        (speed_min, speed_max),
    ))
}

/// Every melee attack and shooting process of the puppet's `.ep` file by id (T09-063,
/// [`AttackTables`]), for any puppet kind with a `pp_paPuppetAttack` record (legged or not: a
/// turret's shots are looked up the same way).
///
/// # Errors
/// The path does not parse or the file cannot be read or decoded.
pub fn resolve_tables(vfs: &dyn Vfs, params_path: &str) -> Result<AttackTables, String> {
    let path = VfsPath::new(params_path).map_err(|e| format!("{params_path}: {e}"))?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let ep = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    Ok(ep
        .root
        .find("pp_paPuppetAttack")
        .and_then(ParamValue::as_object)
        .map(|a| attack_tables(a, vfs))
        .unwrap_or_default())
}

#[cfg(test)]
#[path = "enemy_attacks_tests.rs"]
mod tests;
