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
//! ## T09-112 and T09-113: bullets, attachments and aim
//!
//! A blast's own record carries more than the projectile: [`ShootBlast::bullets`]
//! ([`crate::enemy_bullets`]: 22 blasts fire rays or a physical bullet), the attachment the shot
//! leaves from ([`ShootBlast::attachment`], [`MeleeBlast::attachment`]; placed on the model at
//! level load, [`crate::model_attach`], [`crate::model_clips`]) and [`ShootBlast::aim`]
//! ([`crate::aim`]: barrel declines, scatter ring and its graph over a burst, miss offset,
//! prediction, lob pitch, throwing speed range). A melee blast also keeps its damage type, kick
//! impulse and launch direction ([`Blow`]), and a shooting process the mover it forces
//! ([`ShootSeries::forced_mover`]).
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
use crate::aim::AimSpec;
use crate::charge::{LeapRecord, RunOverRecord};
use crate::enemy_bullets::BulletShot;
use crate::model_attach::Placement;
use crate::projectile::{DamageType, ProjectileClass};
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
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
    /// The first blast's own projectile class, already loaded (`None` for a bullets-only blast).
    pub projectile: Option<ProjectileClass>,
    /// The first blast's bullets (`None` for a blast that launches a projectile instead).
    pub bullets: Option<BulletShot>,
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

/// An animation, wait or flag of a shooting process that names nothing: the data's `empty`
/// identifier or no text at all.
#[must_use]
pub fn is_unset_id(id: &str) -> bool {
    id.is_empty() || id.eq_ignore_ascii_case("empty")
}

/// One blast of a melee attack (`CMeleeBlast`): the attack lands when the swing's animation
/// reaches the `Melee blast` event that names it (`docs/re/puppet-attacks.md` section 7).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MeleeBlast {
    /// `mb_idBlast`.
    pub id: String,
    /// `mb_fDamageRadius`, metres.
    pub radius: f32,
    /// `mb_slDamage`.
    pub damage: f32,
    /// `mb_idAttachment`: the attachment the blow is measured from (empty: none named).
    pub attachment: String,
    /// `mb_dtDamageType` (4, `DMT_PUNCH`, in every blast).
    pub damage_type: DamageType,
    /// `mb_fFoeKickImpulse`: the impulse the victim's body takes.
    pub kick_impulse: f32,
    /// `mb_fLaunchHeading`, degrees: turns the kick's direction about the puppet's up axis,
    /// positive towards its -X.
    pub launch_heading: f32,
    /// `mb_fLaunchPitch`, degrees: lifts the kick.
    pub launch_pitch: f32,
    /// `mb_slEnvironmentDamageOverride` when above -1: what a victim that is not a character
    /// takes instead of [`Self::damage`] (500 in the one blast that has it, the Transformer's
    /// `RightHandSmash`, which breaks the houses of `6_5_bossarena`).
    pub environment_damage: Option<f32>,
}

impl MeleeBlast {
    /// A blast of a hand-built attack: a punch with no attachment and no kick.
    #[must_use]
    pub fn new(id: impl Into<String>, radius: f32, damage: f32) -> Self {
        Self {
            id: id.into(),
            radius,
            damage,
            attachment: String::new(),
            damage_type: DamageType::Punch,
            kick_impulse: 0.0,
            launch_heading: 0.0,
            launch_pitch: 0.0,
            environment_damage: None,
        }
    }

    /// What lands when this blast's event fires with its attachment at `origin` (model space).
    #[must_use]
    pub fn blow(&self, origin: Option<Placement>) -> Blow {
        Blow {
            radius: self.radius,
            origin,
            damage_type: self.damage_type,
            kick_impulse: self.kick_impulse,
            launch_heading: self.launch_heading,
            launch_pitch: self.launch_pitch,
            environment_damage: self.environment_damage,
        }
    }
}

/// The geometry of a melee blow that landed (T09-113, `docs/re/puppet-attacks.md` section 7):
/// where it was measured from, and what the victim's body is pushed by.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Blow {
    /// `mb_fDamageRadius`.
    pub radius: f32,
    /// The blast's attachment in the puppet's model space with the swing's clip posed at the
    /// event; `None` when it is not known (the blow is then measured from the puppet's eye).
    pub origin: Option<Placement>,
    /// `mb_dtDamageType`.
    pub damage_type: DamageType,
    /// `mb_fFoeKickImpulse`.
    pub kick_impulse: f32,
    /// `mb_fLaunchHeading`, degrees.
    pub launch_heading: f32,
    /// `mb_fLaunchPitch`, degrees.
    pub launch_pitch: f32,
    /// `mb_slEnvironmentDamageOverride` when above -1 ([`MeleeBlast::environment_damage`]).
    pub environment_damage: Option<f32>,
}

impl Blow {
    /// A blow of a hand-built attack: measured from the eye, a punch with no kick.
    pub const STAND_IN: Self = Self {
        radius: 0.0,
        origin: None,
        damage_type: DamageType::Punch,
        kick_impulse: 0.0,
        launch_heading: 0.0,
        launch_pitch: 0.0,
        environment_damage: None,
    };

    /// The direction of the kick in the puppet's own frame (`puppet-attacks.md` section 7 step
    /// 6): `(-cos P sin H, sin P, -cos P cos H)`; heading 0, pitch 0 pushes straight along its
    /// front and a positive heading turns the push towards its -X.
    #[must_use]
    pub fn kick_direction_local(&self) -> ss2_core::math::Vec3 {
        let (h, p) = (
            self.launch_heading.to_radians(),
            self.launch_pitch.to_radians(),
        );
        ss2_core::math::Vec3::new(-p.cos() * h.sin(), p.sin(), -p.cos() * h.cos())
    }
}

/// What a melee attack plays and which blasts it has (`CMeleeAttack`, beside the first blast's own
/// numbers in [`MeleeAttack`]).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MeleeSwing {
    /// `ma_idAnimation`: a term of the model's animation scheme (empty: none).
    pub animation: String,
    /// `sp_cmbMeleeBlasts` (the stored name of the melee attack's blast list), in order.
    pub blasts: Vec<MeleeBlast>,
}

/// One shoot animation of a shooting process (`CShootAnimation`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShootAnim {
    /// `sa_idShootAnimation`: the clip's own name (`sa_bTerm` is 0 in all 137 stored records, so
    /// it is not a scheme term; a record that sets it is read the same).
    pub id: String,
    /// `sa_bLoopShootAnimation`.
    pub looping: bool,
    /// `sa_fShootPeriod`: the time one shot takes when above 0, else the clip's length.
    pub period: f32,
    /// `sa_bScaleAnimationSpeed`: play the clip faster or slower so that it fits the period.
    pub scale_speed: bool,
    /// `sa_bLerpShootAnimation` is off: the clip starts at once, with no cross-fade (T09-849).
    #[serde(default)]
    pub snap: bool,
}

/// One blast of a shooting process (`CSingleBlast`): what an `Shoot blast` event of that id fires.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShootBlast {
    /// `sb_idBlast`.
    pub id: String,
    /// `sb_pgppProjectileParams` loaded (`None`: a blast with bullets, or with neither).
    pub projectile: Option<ProjectileClass>,
    /// `sb_bfcBulletFireing` when it fires bullets (`bf_ctBullets` above 0): 22 of the 168 blasts
    /// ([`crate::enemy_bullets`]); never together with a projectile in the data.
    pub bullets: Option<BulletShot>,
    /// `sb_idBarellAttachment` (default `Barrel01`): the attachment the shot leaves from.
    pub attachment: String,
    /// How the blast is aimed (T09-113, [`crate::aim`]).
    pub aim: AimSpec,
}

impl ShootBlast {
    /// A blast of a hand-built shooting process: no attachment named, the stand-in aim.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        projectile: Option<ProjectileClass>,
        bullets: Option<BulletShot>,
    ) -> Self {
        Self {
            id: id.into(),
            projectile,
            bullets,
            attachment: "Barrel01".to_string(),
            aim: AimSpec::STAND_IN,
        }
    }
}

/// The whole of a shooting process (`CShootingProcess`) that its series of shots needs: the gates,
/// the pauses, the animations and the blasts (`docs/re/puppet-attacks.md` section 4). Beside the
/// pacing summary in [`ShootAttack`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ShootSeries {
    /// `sp_fStartAttackDistance`: wait until the foe is nearer than this when above 0.
    pub start_distance: f32,
    /// `sp_pfPlayerFire`: 1 spends the puppet's primary shot count (`macSetPrimaryAmmo`) a shot, 2 its secondary
    /// count, 0 none (T09-246).
    pub player_fire: u8,
    /// `sp_fMaxWaitStartAttackPeriod`: give up waiting after this long.
    pub max_wait: f32,
    /// `sp_bAttackTargetIfCantBeSeen`: shoot at a foe that cannot be seen.
    pub shoot_unseen: bool,
    /// `sp_fStopAttackAngle`: a shot ends the series when the foe is further than this off the
    /// puppet's front, degrees; 0 or less never.
    pub stop_angle: f32,
    /// `sp_bMustStopToShoot`.
    pub must_stop: bool,
    /// `sp_bSkipLookMatchPause`.
    pub skip_look_pause: bool,
    /// `sp_bAdjustPicthToThrow` (the spelling is the game's): a puppet about to lob raises its aim (T09-823).
    pub adjust_pitch: bool,
    /// `sp_fWaitBeforeShooting`.
    pub wait_before: f32,
    /// `sp_idPrepareAnimation` (empty: none).
    pub prepare: String,
    /// `sp_idAimAnimation` (empty: none).
    pub aim_animation: String,
    /// `sp_bLerpInAimAnimation` is off: the aim clip starts at once, with no cross-fade (T09-849).
    #[serde(default)]
    pub aim_snap: bool,
    /// `sp_fAimTime`.
    pub aim_time: f32,
    /// `sp_asaShootAnimations`.
    pub animations: Vec<ShootAnim>,
    /// `sp_idConsecutiveShootReloadAnimation` (empty: none).
    pub consecutive_reload: String,
    /// `sp_bUnprepareAsInvertedPrepare`.
    pub unprepare_inverted: bool,
    /// `sp_idReloadAnimation`, the one played at the end (empty: none).
    pub reload: String,
    /// `sp_fWaitAfterShooting`.
    pub wait_after: f32,
    /// `sp_csbBlasts`.
    pub blasts: Vec<ShootBlast>,
    /// `sp_pmcCharacterMover` (set in 17 of 123 processes): the mover the brain is made to use
    /// from the moment the series is ordered until it ends (`puppet-attacks.md` section 4,
    /// `PrepareForCGS`/`OnEndCGS`).
    pub forced_mover: Option<ss2_format_cb::Mover>,
}

/// `SKnockOutParams` (roadmap T09-058, `docs/re/puppet-legged-sequences.md` section 1): the two
/// numbers `CheckImpulseForKnockOut`/`StartKO` need once `kop_bCanBeInKO` is set — the reader
/// below only ever builds one when it is, so there is no separate flag to carry.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KnockOutParams {
    /// `kop_fKOKickImpulse`: the impulse-vector-length threshold `CheckImpulseForKnockOut` gates
    /// on, kilogram metres per second.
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
#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AttackTables {
    /// `CMeleeAttack`'s `ma_idName` and its first blast.
    pub melee: Vec<(String, MeleeAttack)>,
    /// `CShootingProcess`'s `sp_idName` and the process.
    pub shoot: Vec<(String, ShootAttack)>,
    /// The same melee attacks' animation and all their blasts ([`MeleeSwing`]); a table built
    /// without them (by hand) swings with a stand-in.
    pub swings: Vec<(String, MeleeSwing)>,
    /// The same shooting processes' whole record ([`ShootSeries`]); a table built without them
    /// shoots with a stand-in.
    pub series: Vec<(String, ShootSeries)>,
    /// `CLeapAttack`'s `la_idName` and the record.
    pub leaps: Vec<(String, LeapRecord)>,
    /// `CRunOverFoeAttack`'s `rof_idName` and the record.
    pub run_overs: Vec<(String, RunOverRecord)>,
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

    /// The leap called `id`.
    #[must_use]
    pub fn leap_named(&self, id: &str) -> Option<&LeapRecord> {
        self.leaps.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }

    /// The run-over called `id`.
    #[must_use]
    pub fn run_over_named(&self, id: &str) -> Option<&RunOverRecord> {
        self.run_overs.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }

    /// The animation and blasts of the melee attack called `id`.
    #[must_use]
    pub fn swing_named(&self, id: &str) -> Option<&MeleeSwing> {
        self.swings.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }

    /// The whole record of the shooting process called `id`.
    #[must_use]
    pub fn series_named(&self, id: &str) -> Option<&ShootSeries> {
        self.series.iter().find(|(n, _)| n == id).map(|(_, a)| a)
    }

    /// Every animation the attacks play, for the clips to be resolved once at level load:
    /// `(scheme terms, plain clip names)`, each once. A melee attack's animation is a scheme
    /// term; a shooting process's own animations are clip names.
    #[must_use]
    pub fn animation_ids(&self) -> (Vec<String>, Vec<String>) {
        let mut terms = std::collections::BTreeSet::new();
        let mut plain = std::collections::BTreeSet::new();
        let swung = self.swings.iter().map(|(_, w)| &w.animation);
        let leapt = self.leaps.iter().map(|(_, l)| &l.animation);
        let kicked = self.run_overs.iter().map(|(_, r)| &r.kick.animation);
        let turned = self.leaps.iter().map(|(_, l)| &l.after_animation);
        for animation in swung.chain(leapt).chain(turned).chain(kicked) {
            if !is_unset_id(animation) {
                terms.insert(animation.clone());
            }
        }
        for (_, sr) in &self.series {
            for id in [
                &sr.prepare,
                &sr.aim_animation,
                &sr.consecutive_reload,
                &sr.reload,
            ] {
                if !is_unset_id(id) {
                    plain.insert(id.clone());
                }
            }
            for a in &sr.animations {
                if !is_unset_id(&a.id) {
                    plain.insert(a.id.clone());
                }
            }
        }
        (terms.into_iter().collect(), plain.into_iter().collect())
    }
}

fn ident_of(obj: &ParamObject, name: &str) -> String {
    match obj.find(name) {
        Some(ParamValue::Ident(s) | ParamValue::Text(s)) => s.clone(),
        _ => String::new(),
    }
}

fn flag_of(obj: &ParamObject, name: &str) -> bool {
    obj.find(name)
        .and_then(ParamValue::as_i64)
        .is_some_and(|v| v != 0)
}

fn objects_of<'a>(obj: &'a ParamObject, name: &str) -> impl Iterator<Item = &'a ParamObject> {
    obj.find(name)
        .and_then(ParamValue::as_list)
        .unwrap_or(&[])
        .iter()
        .filter_map(ParamValue::as_object)
}

/// The animation and every blast of one `CMeleeAttack`.
fn melee_swing_of(ma: &ParamObject) -> MeleeSwing {
    swing_of(ma, "ma_idAnimation", "sp_cmbMeleeBlasts")
}

/// An animation and the melee blasts in the list `blasts` of `ma`.
fn swing_of(ma: &ParamObject, animation: &str, blasts: &str) -> MeleeSwing {
    MeleeSwing {
        animation: ident_of(ma, animation),
        blasts: objects_of(ma, blasts)
            .map(|b| MeleeBlast {
                id: ident_of(b, "mb_idBlast"),
                radius: as_f32(b, "mb_fDamageRadius").unwrap_or(0.0),
                damage: as_f32(b, "mb_slDamage").unwrap_or(0.0),
                attachment: ident_of(b, "mb_idAttachment"),
                damage_type: b
                    .find("mb_dtDamageType")
                    .and_then(ParamValue::as_i64)
                    .map_or(DamageType::Punch, DamageType::from_raw),
                kick_impulse: as_f32(b, "mb_fFoeKickImpulse").unwrap_or(0.0),
                launch_heading: as_f32(b, "mb_fLaunchHeading").unwrap_or(0.0),
                launch_pitch: as_f32(b, "mb_fLaunchPitch").unwrap_or(0.0),
                environment_damage: as_f32(b, "mb_slEnvironmentDamageOverride")
                    .filter(|&d| d > -1.0),
            })
            .collect(),
    }
}

/// The whole record of one `CShootingProcess`.
pub(crate) fn shoot_series_of(sp: &ParamObject, vfs: &dyn Vfs) -> ShootSeries {
    let f = |name: &str, default: f32| as_f32(sp, name).unwrap_or(default);
    ShootSeries {
        player_fire: match sp.find("sp_pfPlayerFire") {
            Some(ParamValue::Enum { value, .. }) => u8::try_from(*value).unwrap_or(0).min(2),
            other => other
                .and_then(ParamValue::as_i64)
                .map_or(0, |v| u8::try_from(v).unwrap_or(0).min(2)),
        },
        start_distance: f("sp_fStartAttackDistance", -1.0),
        max_wait: f("sp_fMaxWaitStartAttackPeriod", 10.0),
        shoot_unseen: flag_of(sp, "sp_bAttackTargetIfCantBeSeen"),
        stop_angle: f("sp_fStopAttackAngle", -1.0),
        must_stop: flag_of(sp, "sp_bMustStopToShoot"),
        skip_look_pause: flag_of(sp, "sp_bSkipLookMatchPause"),
        adjust_pitch: flag_of(sp, "sp_bAdjustPicthToThrow"),
        wait_before: f("sp_fWaitBeforeShooting", 0.0),
        prepare: ident_of(sp, "sp_idPrepareAnimation"),
        aim_animation: ident_of(sp, "sp_idAimAnimation"),
        aim_time: f("sp_fAimTime", 0.0),
        aim_snap: !flag_of(sp, "sp_bLerpInAimAnimation"),
        animations: objects_of(sp, "sp_asaShootAnimations")
            .map(|a| ShootAnim {
                id: ident_of(a, "sa_idShootAnimation"),
                looping: flag_of(a, "sa_bLoopShootAnimation"),
                period: as_f32(a, "sa_fShootPeriod").unwrap_or(-1.0),
                scale_speed: flag_of(a, "sa_bScaleAnimationSpeed"),
                snap: !flag_of(a, "sa_bLerpShootAnimation"),
            })
            .collect(),
        consecutive_reload: ident_of(sp, "sp_idConsecutiveShootReloadAnimation"),
        unprepare_inverted: flag_of(sp, "sp_bUnprepareAsInvertedPrepare"),
        reload: ident_of(sp, "sp_idReloadAnimation"),
        wait_after: f("sp_fWaitAfterShooting", 0.0),
        forced_mover: sp
            .find("sp_pmcCharacterMover")
            .and_then(ParamValue::as_object)
            .and_then(|m| ss2_format_cb::mover_from_object(m).ok()),
        blasts: objects_of(sp, "sp_csbBlasts")
            .map(|b| ShootBlast {
                id: ident_of(b, "sb_idBlast"),
                projectile: b
                    .find("sb_pgppProjectileParams")
                    .and_then(ParamValue::as_file)
                    .and_then(|p| VfsPath::new(p).ok())
                    .and_then(|path| load_projectile_class(vfs, &path).ok()),
                bullets: BulletShot::from_blast(b),
                attachment: match ident_of(b, "sb_idBarellAttachment") {
                    a if is_unset_id(&a) => "Barrel01".to_string(),
                    a => a,
                },
                aim: AimSpec::from_blast(b),
            })
            .collect(),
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
    /// Templates of spawners that carry their own moment handler (T09-095).
    pub orders: usize,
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
    let bullets = blasts
        .first()
        .and_then(ParamValue::as_object)
        .and_then(BulletShot::from_blast);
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
        bullets,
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

fn leap_of(la: &ParamObject) -> LeapRecord {
    let f = |name: &str| as_f32(la, name).unwrap_or(0.0);
    LeapRecord {
        animation: ident_of(la, "la_idAnimation"),
        forward: f("la_fForwardVelocityMultiplier"),
        up: f("la_fUpVelocityImpulse"),
        damage: f("la_slInflictedDamage"),
        damage_type: la
            .find("la_dtDamageType")
            .and_then(ParamValue::as_i64)
            .map_or(DamageType::Punch, DamageType::from_raw),
        kick_impulse: f("la_fFoeKickImpulse"),
        launch_heading: f("la_fLaunchHeading"),
        launch_pitch: f("la_fLaunchPitch"),
        run_away: f("la_fRunAwayTime"),
        wait_after: f("la_fWaitAfterAttackTime"),
        rotate: flag_of(la, "la_bRotateTowardsFoeDuringWait"),
        after_animation: ident_of(la, "la_idAfterRotateAnimation"),
        after_probability: f("la_fAfterAnimationProbability"),
    }
}

fn run_over_of(rof: &ParamObject) -> RunOverRecord {
    let f = |name: &str, default: f32| as_f32(rof, name).unwrap_or(default);
    RunOverRecord {
        speed: f("rof_fSpeedMultiplier", 1.0),
        time_min: f("rof_fRunOverFoeTimeMin", 1.0),
        time_max: f("rof_fRunOverFoeTimeMax", 1.0),
        run_through: f("rof_fRunTroughDistance", -1.0),
        kick_distance: f("rof_fKickAnimDistance", 0.0),
        post_wait: f("rof_fPostAttackWait", 0.0),
        kick: swing_of(rof, "rof_idKickAnim", "rof_cmbMeleeBlasts"),
    }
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
        if let Some(ParamValue::Ident(id)) = ma.find("ma_idName") {
            // An attack without a blast (the NPCs' `Happy_Jump`, `TakingBow`, `IdleCrouch_Panic`:
            // an animation and nothing to hit with) has no damage record, but a script can still
            // order it by name (`AttackMelee`) and waits for its clip.
            if let Some(a) = melee_attack_of(ma) {
                tables.melee.push((id.clone(), a));
            }
            tables.swings.push((id.clone(), melee_swing_of(ma)));
        }
    }
    for la in objects("pa_claLeap") {
        if let Some(ParamValue::Ident(id)) = la.find("la_idName") {
            tables.leaps.push((id.clone(), leap_of(la)));
        }
    }
    for rof in objects("pa_crofRunOverFoe") {
        if let Some(ParamValue::Ident(id)) = rof.find("rof_idName") {
            tables.run_overs.push((id.clone(), run_over_of(rof)));
        }
    }
    for sp in objects("pa_aspShoot") {
        if let Some(ParamValue::Ident(id)) = sp.find("sp_idName") {
            tables.shoot.push((id.clone(), shoot_process_of(sp, vfs)));
            tables.series.push((id.clone(), shoot_series_of(sp, vfs)));
        }
    }
    tables
}

/// What a puppet does when it dies with `pdp_bExplodes` set (`SPuppetDeathParams`,
/// `docs/re/puppet-record-members.md` section 5; the decompiled death routine, explosion state
/// and radius-damage service were re-read for T09-087).
///
/// * The puppet explodes (instead of just dying) when its health is 0 or less and the damage it
///   took, counted by [`Self::counts`], reaches [`Self::threshold`] (0: always).
/// * The explosion hurts everything with a collision hull within [`Self::falloff`] of the puppet
///   that has a clear line from the puppet to one of three points on its hull, except the puppet
///   itself: full damage inside [`Self::hotspot`], falling linearly to nothing at the fall-off
///   distance (see [`crate::play::PlaySession`]'s application).
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DeathExplosion {
    /// `pdp_slExplodingDamage`: the accumulated damage a death needs to explode (0: always).
    pub threshold: i32,
    /// `pdp_bDisableBulletDamageAccumulation`: bullet, sniper-bullet and slug hits do not count.
    pub ignore_bullets: bool,
    /// `pdp_fExplosionDamage` (an explosion damage record, type `DMT_EXPLOSION`).
    pub damage: f32,
    /// `pdp_fExplosionFallOff`, metres: the radius where the damage reaches 0.
    pub falloff: f32,
    /// `pdp_fExplosionHotSpot`, metres: full damage up to here.
    pub hotspot: f32,
    /// `pdp_fExplosionForceImpulse`.
    pub impulse: f32,
    /// `pdp_fExplosionForceImpulseUpRatio`.
    pub up_ratio: f32,
}

impl DeathExplosion {
    /// The share of [`Self::damage`] a victim `distance` metres away takes: all of it up to the
    /// hot spot, then falling linearly to nothing at the fall-off distance (the radius-damage
    /// service's own scale).
    #[must_use]
    pub fn scale_at(&self, distance: f32) -> f32 {
        if distance <= self.hotspot {
            1.0
        } else if distance < self.falloff {
            (self.falloff - distance) / (self.falloff - self.hotspot)
        } else {
            0.0
        }
    }

    /// Whether a hit of `amount` and `damage_type` adds to the accumulated damage that decides
    /// the explosion (`OnReceiveDamage`: not a heal, and not a bullet kind when the record says so).
    #[must_use]
    pub fn counts(&self, damage_type: crate::projectile::DamageType) -> bool {
        use crate::projectile::DamageType;
        !(self.ignore_bullets
            && matches!(
                damage_type,
                DamageType::Bullet | DamageType::SniperBullet | DamageType::Slug
            ))
    }
}

/// `SPuppetParams.pp_pdpDeathParams` of the parameter file at `params_path`, `None` when the
/// puppet does not explode (`pdp_bExplodes` 0: 12 of 126 files) or the file cannot be read.
#[must_use]
pub fn resolve_death(vfs: &dyn Vfs, params_path: &str) -> Option<DeathExplosion> {
    /// Position of `SPuppetDeathParams` among `SPuppetParams`'s own members (`ep-schema.md`).
    const DEATH_POS: usize = 9;
    let bytes = vfs.read(&VfsPath::new(params_path).ok()?).ok()?;
    let ep = EntityParams::from_bytes(&bytes).ok()?;
    let death = nth_member(&ep.root, "SPuppetParams", DEATH_POS)?.as_object()?;
    let member = |pos: usize| nth_member(death, "SPuppetDeathParams", pos);
    let float = |pos: usize, default: f32| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .map_or(default, |v| v as f32)
    };
    // `.1` is `pdp_bExplodes`, `.2` the damage, `.3` the fall-off, `.4` the hot spot; the
    // other members have names (`puppet-record-members.md` section 5).
    if member(0).and_then(ParamValue::as_i64).unwrap_or(0) == 0 {
        return None;
    }
    Some(DeathExplosion {
        threshold: as_f32(death, "pdp_slExplodingDamage").unwrap_or(0.0) as i32,
        ignore_bullets: flag_of(death, "pdp_bDisableBulletDamageAccumulation"),
        damage: float(3, 25.0),
        falloff: float(4, 10.0),
        hotspot: float(5, 5.0),
        impulse: as_f32(death, "pdp_fExplosionForceImpulse").unwrap_or(2000.0),
        up_ratio: as_f32(death, "pdp_fExplosionForceImpulseUpRatio").unwrap_or(0.5),
    })
}

/// How a dead puppet's body stays, sinks and shows its disappearing (`CCorpseSinkConfig` and
/// `pdp_fStretchOverride` of `SPuppetDeathParams`; every puppet has this, exploding or not).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CorpseConfig {
    /// `pdp_fStretchOverride`: the size of the disappear effect when it is not -1.
    pub effect_size: Option<f32>,
    /// The puppet names a configuration of its own (`pdp_pcscCorpseSinkConfig`): its disappear
    /// effect (none in the one file that has it) replaces the global one.
    pub own_config: bool,
    /// `csc_fCorpseSteadyPeriod` of the own configuration, when it is not -1: seconds the body lies
    /// before it starts to go.
    pub steady: Option<f32>,
    /// `csc_fCorpseSinkDelay` of the own configuration: seconds from the effect to the sinking.
    pub delay: Option<f32>,
    /// `csc_fCorpseSinkPeriod` of the own configuration: seconds the body sinks.
    pub period: Option<f32>,
}

/// The corpse record of the parameter file at `params_path`; the default (all of the global
/// configuration's timing, the effect at its usual size) when the file cannot be read.
#[must_use]
pub fn resolve_corpse_config(vfs: &dyn Vfs, params_path: &str) -> CorpseConfig {
    /// Position of `SPuppetDeathParams` among `SPuppetParams`'s own members (`ep-schema.md`).
    const DEATH_POS: usize = 9;
    let read = || -> Option<CorpseConfig> {
        let bytes = vfs.read(&VfsPath::new(params_path).ok()?).ok()?;
        let ep = EntityParams::from_bytes(&bytes).ok()?;
        let death = nth_member(&ep.root, "SPuppetParams", DEATH_POS)?.as_object()?;
        Some(corpse_config_of(death))
    };
    read().unwrap_or_default()
}

/// The corpse members of one `SPuppetDeathParams`.
fn corpse_config_of(death: &ParamObject) -> CorpseConfig {
    // -1 means "not set" in both members.
    let set = |v: f32| (v != -1.0 && v.is_finite()).then_some(v);
    let own = death
        .find("pdp_pcscCorpseSinkConfig")
        .and_then(ParamValue::as_object);
    CorpseConfig {
        effect_size: as_f32(death, "pdp_fStretchOverride").and_then(set),
        own_config: own.is_some(),
        steady: own
            .and_then(|c| as_f32(c, "csc_fCorpseSteadyPeriod"))
            .and_then(set),
        delay: own
            .and_then(|c| as_f32(c, "csc_fCorpseSinkDelay"))
            .and_then(|v| (v >= 0.0 && v.is_finite()).then_some(v)),
        period: own
            .and_then(|c| as_f32(c, "csc_fCorpseSinkPeriod"))
            .and_then(|v| (v >= 0.0 && v.is_finite()).then_some(v)),
    }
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

/// Whether every attack a `CPuppetAttack` record lists came through into `tables`: named, so that a behaviour can
/// order it, a melee attack's blasts with their damage, every blast of a shooting process with bullets or a
/// projectile that loads. An attack of a list the engine does not read is not resolved. `None` when the record has
/// nothing to hit with (only blast-less animations, or nothing), which is no enemy (T11-012b).
pub(crate) fn attacks_resolved(attack: &ParamObject, tables: &AttackTables) -> Option<bool> {
    fn has<T>(table: &[(String, T)], id: &str) -> bool {
        table.iter().any(|(name, _)| name == id)
    }
    let ident = |o: &ParamObject, name: &str| match o.find(name) {
        Some(ParamValue::Ident(id)) => id.clone(),
        _ => String::new(),
    };
    let (mut armed, mut resolved) = (false, true);
    for member in attack.members.iter().filter(|m| m.name.starts_with("pa_")) {
        for entry in member.value.as_list().unwrap_or(&[]) {
            let Some(entry) = entry.as_object() else {
                continue;
            };
            let (hits, ok) = match member.name.as_str() {
                "pa_cmaMelee" => {
                    let id = ident(entry, "ma_idName");
                    let hits = entry
                        .find("sp_cmbMeleeBlasts")
                        .and_then(ParamValue::as_list)
                        .is_some_and(|b| !b.is_empty());
                    (
                        hits,
                        has(&tables.swings, &id) && (!hits || has(&tables.melee, &id)),
                    )
                }
                "pa_claLeap" => (true, has(&tables.leaps, &ident(entry, "la_idName"))),
                "pa_crofRunOverFoe" => (true, has(&tables.run_overs, &ident(entry, "rof_idName"))),
                "pa_aspShoot" => {
                    let id = ident(entry, "sp_idName");
                    let fires = tables.series.iter().any(|(name, series)| {
                        *name == id
                            && !series.blasts.is_empty()
                            && series
                                .blasts
                                .iter()
                                .all(|b| b.bullets.is_some() || b.projectile.is_some())
                    });
                    (true, fires)
                }
                _ => (true, false),
            };
            armed |= hits;
            resolved &= ok;
        }
    }
    armed.then_some(resolved)
}

#[cfg(test)]
#[path = "enemy_attacks_tests.rs"]
mod tests;
