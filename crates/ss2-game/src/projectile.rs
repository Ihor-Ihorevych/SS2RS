//! The projectile framework: kinematic/physics flight, lifetimes, impact to explosion and area
//! damage, homing, bounce (roadmap T09-013). Pure logic, like [`crate::weapon_state`]: a tick
//! only ever advances by the `dt` [`ProjectileWorld::step`] is given (never a wall clock), there
//! is no randomness anywhere in this module, and no `HashMap`/`HashSet`, so the same sequence of
//! [`ProjectileWorld::spawn`]/[`ProjectileWorld::step`] calls against the same
//! [`ss2_physics::query::SpatialQuery`] world always gives the same flight and the same
//! [`Explosion`] events — the "replication-friendly" half of the roadmap line: a client that
//! receives one [`ProjectileSpawn`] (the whole launch, by value) over the network and steps it
//! itself reproduces the flight exactly, with no further synchronisation needed until the next
//! spawn.
//!
//! **No rendering, no app wiring, no weapon firing here** (T09-035 fires a weapon's own shot —
//! hitscan or projectile — into the world and owns the wall test and the "immediately hit" entity
//! of `docs/re/projectile-launch.md` section 2.3; neither is modelled by this module, which only
//! simulates a projectile once it already has a spawn position, direction and velocity). There are
//! no enemies yet, so a damageable thing ([`DamageTarget`]) is a small trait, not a concrete
//! puppet; [`apply_explosion`] is a free function a caller runs against whatever implements it.
//!
//! ## Where each number comes from
//!
//! - **The spec, by position** (`docs/re/projectile-classes.md` section 4's 48+2-member table,
//!   confirmed by the member-order rule): [`ProjectileClass`]'s `falls_under_gravity`/`homing`
//!   (`bp_ulFlags`, **not a true bitmask** — the data never has 3, so a file is exactly one of
//!   `PF_NONE`/`PF_FALLING`/`PF_SEEK_TARGET`), `flying_speed` (`bp_fFlyingSpeed`),
//!   `add_shooter_velocity`, `direct_damage`/`area_damage`/`damage_hotspot`/`damage_falloff`
//!   (the four (value at fire power 0, value at fire power 1) pairs, [`Pair::lerp`]),
//!   `damage_type` (`bp_dtDirectDamageType`, [`DamageType`] — shared by the direct hit and the
//!   area damage, `docs/re/weapon-runtime-behaviour.md` section 3's own new finding), `life_time`
//!   (`bp_fLifeTime`), `ignore_launcher_period` (`bp_fIgnoreLauncherPeriod`), `dont_explode_period`
//!   (`bp_fDontExplodePeriod`), `explodes_on_first_touch` (`bp_bExplodesOnFirstTouch`: 0 means the
//!   projectile bounces instead, `projectile-classes.md` section 5.1's `CollisionCheck` row),
//!   `range_damage_owner_multiplier`/`direct_damage_owner_multiplier`, `stop_seeking_distance`,
//!   `seeking_angular_velocity_deg` (the homing **turn rate**, degrees per second at full power)
//!   and `min_power_seeking_ratio` (the turn rate at fire power 0, as a share of the full one).
//! - **Provisional, not in the spec** (`docs/re/projectile-classes.md` section 5.1's own open
//!   question 1 and the "Open questions" list leave the exact bounce physics and collision radius
//!   unresolved): [`ProjectileSpawn::bounce_factor`] (a restitution — the fraction of speed a
//!   bounce keeps) and [`ProjectileSpawn::max_bounces`] (a cap, so a degenerate bit of geometry
//!   cannot bounce a grenade forever) are **not loaded from any `.ep` member** — nothing in the
//!   data names either number — and are given per spawn instead, by whatever launches the
//!   projectile (a provisional default is the launcher's business, not this module's).
//!   [`PROBE_RADIUS`], the sphere this module casts to detect a touch, is likewise provisional:
//!   the projectile's own collision radius (its mechanism's hull) is not a value this crate's
//!   clean-room sources give a number for.
//! - **Provisional, the area-damage fall-off curve** ([`area_damage_at`]): linear from full area
//!   damage inside `damage_hotspot` to zero at `damage_hotspot + damage_falloff` is the natural
//!   reading of "a radius, then another radius", but `docs/re/weapon-runtime-behaviour.md` section
//!   4 says plainly the spatial shape was **not confirmed** ("low/open") — a disassembly pass or a
//!   live measurement could show a different curve.
//! - **Not modelled**: target acquisition (`AcquireSeekTarget`'s cone/distance scoring — there are
//!   no enemies to score yet; a homing projectile is given its target once, at spawn, through
//!   [`ProjectileSpawn::homing_target`], and simply stops steering once within
//!   `stop_seeking_distance`); piercing; the random spin a model gets at creation (a rendering
//!   concern, out of scope here); puppet-only effects (`bp_bExplodesOnPuppets`); a projectile's own
//!   health (`gpp_slHealth`, "a rocket can be shot out of the air" — no incoming-damage entry point
//!   exists for a projectile here, since there is nothing yet to shoot one down with).

use ss2_core::math::{Quat, Vec3};
use ss2_physics::ballistics::{ignore_collider, sweep_hit};
use ss2_physics::query::{ColliderId, SpatialQuery};

use crate::damage::{Dealer, KillCredit};

/// The sphere this module casts each step to detect a touch against the world. **Provisional**
/// (module docs): the real projectile's own collision radius is not a number the clean-room specs
/// give.
pub const PROBE_RADIUS: f32 = 0.1;

/// Stable identity of a damageable target (`docs/re/puppet-damage.md`'s "health and armour belong
/// to the thing hit, not the weapon"), independent of the physics layer's own [`ColliderId`] — a
/// target may exist in the damage model a tick before or after it has a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TargetId(pub u64);

/// Identity of one live projectile, handed back by [`ProjectileWorld::spawn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectileId(pub u64);

/// The binary's `EDamageType` enumeration (`docs/re/trigger-area-rules.md` section 1, cross-checked
/// by `docs/re/projectile-classes.md` section 3 and `docs/re/puppet-damage.md`), the type every
/// projectile's direct hit and area damage share (`weapon-runtime-behaviour.md` section 3: there is
/// no second, "area damage type" member in the data — one type is applied twice). Values 0 and 10
/// are not in the binary's table; a raw value not named here (never produced by this module's own
/// loader) becomes [`DamageType::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageType {
    /// -1 `DMT_NONE`.
    Unset,
    /// 1 `DMT_PIERCING`.
    Piercing,
    /// 2 `DMT_CUT`.
    Cut,
    /// 3 `DMT_CUTTING`.
    Cutting,
    /// 4 `DMT_PUNCH`.
    Punch,
    /// 5 `DMT_BLUNT`.
    Blunt,
    /// 6 `DMT_CRUSHING`.
    Crushing,
    /// 7 `DMT_KICKING`.
    Kicking,
    /// 8 `DMT_IMPACT` — the rocket launcher, the grenade launcher, the cannon, the Klodovik gun and
    /// the hand grenade (`docs/re/weapon-runtime-behaviour.md` section 3).
    Impact,
    /// 9 `DMT_FALLING`.
    Falling,
    /// 11 `DMT_EXPLOSION`.
    Explosion,
    /// 12 `DMT_SHOCKWAVE`.
    Shockwave,
    /// 13 `DMT_DROWNING`.
    Drowning,
    /// 14 `DMT_HEAT` — the flamer.
    Heat,
    /// 15 `DMT_COLD`.
    Cold,
    /// 16 `DMT_ELECTRICITY`.
    Electricity,
    /// 17 `DMT_ACID`.
    Acid,
    /// 18 `DMT_PLASMA` — the plasma rifle and the zap gun.
    Plasma,
    /// 19 `DMT_BULLET`.
    Bullet,
    /// 20 `DMT_SNIPER_BULLET`.
    SniperBullet,
    /// 21 `DMT_SLUG`.
    Slug,
    /// 22 `DMT_KILL_ALL_CHEAT`.
    KillAllCheat,
    /// 23 `DMT_SERIOUS_BOMB`.
    SeriousBomb,
    /// 24 `DMT_KILLER`.
    Killer,
    /// 25 `DMT_ABYSS`.
    Abyss,
    /// A raw value the binary's table does not name.
    Other(i32),
}

impl DamageType {
    /// From the raw stored value (an `.ep` file's `EDamageType` member, or any other source of the
    /// same enumeration).
    pub fn from_raw(value: i64) -> Self {
        match value {
            -1 => Self::Unset,
            1 => Self::Piercing,
            2 => Self::Cut,
            3 => Self::Cutting,
            4 => Self::Punch,
            5 => Self::Blunt,
            6 => Self::Crushing,
            7 => Self::Kicking,
            8 => Self::Impact,
            9 => Self::Falling,
            11 => Self::Explosion,
            12 => Self::Shockwave,
            13 => Self::Drowning,
            14 => Self::Heat,
            15 => Self::Cold,
            16 => Self::Electricity,
            17 => Self::Acid,
            18 => Self::Plasma,
            19 => Self::Bullet,
            20 => Self::SniperBullet,
            21 => Self::Slug,
            22 => Self::KillAllCheat,
            23 => Self::SeriousBomb,
            24 => Self::Killer,
            25 => Self::Abyss,
            other => Self::Other(other as i32),
        }
    }
}

/// A value given at fire power 0 and at fire power 1, interpolated linearly in between
/// (`docs/re/projectile-classes.md` section 4: direct damage, area damage, hot spot, fall-off all
/// come as such a pair).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pair {
    /// The value at fire power 0.
    pub at_zero: f32,
    /// The value at fire power 1.
    pub at_one: f32,
}

impl Pair {
    /// The same value at both ends (a file with `min == max`).
    pub const fn flat(v: f32) -> Self {
        Self {
            at_zero: v,
            at_one: v,
        }
    }

    /// `at_zero + (at_one - at_zero) * power`, `power` clamped to `0..=1`
    /// (`docs/re/projectile-classes.md` section 5.1's `OnExplode`: "(max - min) x fire power + min").
    pub fn lerp(self, power: f32) -> f32 {
        let p = power.clamp(0.0, 1.0);
        self.at_zero + (self.at_one - self.at_zero) * p
    }
}

/// One projectile class's data (`docs/re/projectile-classes.md` section 4's
/// `SBaseProjectileParams` and `SGenericProjectileParams` together, the 48+2 members every `.ep`
/// file under `GenericProjectiles/` shares; [`crate::projectile_data::load_projectile_for_weapon`]
/// loads one from the install). Pure data: `Copy`, no handles, replication-friendly by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileClass {
    /// `bp_ulFlags == PF_FALLING` (1): the body's gravity is on, so it falls like a thrown object.
    pub falls_under_gravity: bool,
    /// `bp_ulFlags == PF_SEEK_TARGET` (2): steers towards [`ProjectileSpawn::homing_target`] every
    /// step (never both flags: `docs/re/projectile-classes.md` invariant 2).
    pub homing: bool,
    /// `bp_bAddShooterVelocity`: the launcher's own velocity is added to the launch speed.
    pub add_shooter_velocity: bool,
    /// `bp_fFlyingSpeed`: used when the spawn gives no launch velocity of its own
    /// (`docs/re/projectile-launch.md`: "a launch velocity of -1 means use this").
    pub flying_speed: f32,
    /// `bp_fLifeTime`: seconds until the projectile explodes by itself.
    pub life_time: f32,
    /// `bp_fIgnoreLauncherPeriod`: seconds after spawn during which the owner's own collider is
    /// excluded from the touch test.
    pub ignore_launcher_period: f32,
    /// `bp_fDontExplodePeriod`: seconds after spawn during which a touch is ignored outright (no
    /// bounce, no explosion — the projectile simply keeps flying).
    pub dont_explode_period: f32,
    /// `bp_bExplodesOnFirstTouch`: `false` means the projectile bounces instead of exploding, until
    /// its life time (or its bounces, see [`ProjectileSpawn::max_bounces`]) runs out.
    pub explodes_on_first_touch: bool,
    /// `bp_slDirectDamage`/`Max`: the hit entity's own damage pair.
    pub direct_damage: Pair,
    /// `bp_slAreaDamage`/`Max`: the area (splash) damage pair at the blast centre.
    pub area_damage: Pair,
    /// `bp_fDamageHotspot`/`Max`: radius of full area damage.
    pub damage_hotspot: Pair,
    /// `bp_fDamageFalloff`/`Max`: distance beyond the hot spot over which the area damage falls to
    /// zero ([`area_damage_at`] — **provisional** spatial curve, module docs).
    pub damage_falloff: Pair,
    /// `bp_dtDirectDamageType`: shared by the direct hit and the area damage.
    pub damage_type: DamageType,
    /// `bp_fRangeDamageOwnerMultiplier`: scales the area damage when the target hit is the
    /// projectile's own owner.
    pub range_damage_owner_multiplier: f32,
    /// `bp_fDirectDamageOwnerMultiplier`: the same, for the direct hit.
    pub direct_damage_owner_multiplier: f32,
    /// `bp_fStopSeekingDistance`: closer than this to the homing target, steering stops (straight
    /// flight from then on).
    pub stop_seeking_distance: f32,
    /// `bp_fSeekingAngularVelocity`: the homing turn rate, degrees per second, at fire power 1.
    pub seeking_angular_velocity_deg: f32,
    /// `bp_fMinPowerSeekingRatio`: the turn rate at fire power 0, as a share of the full one — the
    /// effective rate is `seeking_angular_velocity_deg * ((1 - ratio) * fire_power + ratio)`
    /// (`docs/re/projectile-classes.md` section 5.1's `OnStep`).
    pub min_power_seeking_ratio: f32,
}

/// One launch, replication-friendly by itself: a client that receives this (and the same static
/// world) reproduces the exact flight by stepping it, with no further messages needed until impact
/// or expiry. `Copy`: no handles, no allocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileSpawn {
    /// The projectile's own class (by value — small and `Copy`, so one spawn event is the whole
    /// launch).
    pub class: ProjectileClass,
    /// Where it starts.
    pub position: Vec3,
    /// The direction it starts flying in (normalised internally; a zero vector flies nowhere).
    pub direction: Vec3,
    /// `None` uses the class's own [`ProjectileClass::flying_speed`] (the file's `-1` sentinel,
    /// already resolved by the caller); `Some` is the launcher's own speed
    /// (`docs/re/projectile-launch.md` section 4: `min + (max - min) x fire power` for the three
    /// scaling weapons).
    pub launch_velocity: Option<f32>,
    /// Added to the launch velocity when [`ProjectileClass::add_shooter_velocity`] is set.
    pub shooter_velocity: Vec3,
    /// 0 to 1: interpolates every [`Pair`] of the class (`docs/re/projectile-launch.md` section 5).
    pub fire_power: f32,
    /// Who launched it (`docs/re/projectile-classes.md` section 5.1's `en_henOwner`): excluded from
    /// the touch test for [`ProjectileClass::ignore_launcher_period`], and the target the owner
    /// multipliers compare against in [`apply_explosion`].
    pub owner: TargetId,
    /// `en_fDamageMultiplier`: the owner's own damage multiplier at launch (the Serious Damage
    /// power-up, `docs/re/projectile-classes.md` section 6.2 — already resolved by the caller, not
    /// recomputed here), applied to both damage pairs once at spawn.
    pub damage_multiplier: f32,
    /// A homing projectile's target, fixed for the whole flight (module docs: no acquisition here).
    /// Ignored when [`ProjectileClass::homing`] is `false`.
    pub homing_target: Option<TargetId>,
    /// **Provisional** (module docs): the fraction of speed a bounce keeps, `0..=1`. Only matters
    /// when [`ProjectileClass::explodes_on_first_touch`] is `false`.
    pub bounce_factor: f32,
    /// **Provisional** (module docs): bounces left before the projectile explodes outright even
    /// though [`ProjectileClass::explodes_on_first_touch`] is `false` (a safety cap — the real
    /// engine's own limit, if it has one, is not in the data).
    pub max_bounces: u32,
}

/// Who, if anyone, the projectile actually touched at the moment of its explosion (`None` for an
/// explosion by expiry, or a touch against bare static geometry with no [`DamageTarget`] at that
/// [`ColliderId`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DirectHit {
    /// The target that was touched.
    pub target: TargetId,
}

/// A projectile's end: impact or expiry (`docs/re/projectile-classes.md` section 5.1's `OnExplode`
/// — "the direct hit ... then the area damage"). Replication-friendly: every field is plain data,
/// so this is exactly what a client needs to show the blast and a server needs to apply it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Explosion {
    /// Where it happened.
    pub position: Vec3,
    /// The projectile's own owner (for the owner-multiplier rows below).
    pub owner: TargetId,
    /// The thing actually touched, if the explosion was caused by a touch (not an expiry) and that
    /// collider was a known [`DamageTarget`].
    pub direct_hit: Option<DirectHit>,
    /// The resolved direct-hit amount (the pair already lerped by fire power and scaled by the
    /// launch's own damage multiplier).
    pub direct_damage: f32,
    /// The resolved area-damage amount at the blast centre (same scaling).
    pub area_damage: f32,
    /// The resolved hot-spot radius.
    pub damage_hotspot: f32,
    /// The resolved fall-off distance.
    pub damage_falloff: f32,
    /// Shared by the direct hit and the area damage (`docs/re/weapon-runtime-behaviour.md` section
    /// 3).
    pub damage_type: DamageType,
    /// [`ProjectileClass::range_damage_owner_multiplier`].
    pub range_damage_owner_multiplier: f32,
    /// [`ProjectileClass::direct_damage_owner_multiplier`].
    pub direct_damage_owner_multiplier: f32,
}

/// A fully-addressed hit for [`DamageTarget::receive_damage`] (`crate::damage` module docs):
/// everything [`crate::damage::receive_damage`] needs beyond the target's own state. `amount`/
/// `damage_type` are already resolved the way they always were here (fire power, the owner
/// multiplier and the launch's own damage multiplier all applied before this is built); `dealer`/
/// `direction`/`point` are new with T09-003, for kill credit and the knockback impulse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageHit {
    /// The resolved amount (`crate::damage::Damage::amount`'s own "raw, pre-multiplier" meaning:
    /// pre-[`crate::damage::receive_damage`]'s own co-op/difficulty/sniper multipliers, but
    /// already past this weapon's own fire-power/owner scaling).
    pub amount: f32,
    /// Shared by the direct hit and area damage (`docs/re/weapon-runtime-behaviour.md` section
    /// 3).
    pub damage_type: DamageType,
    /// Who dealt it (the shooter's own [`TargetId`]; for kill credit).
    pub dealer: TargetId,
    /// The force direction for the knockback impulse.
    pub direction: Vec3,
    /// Where the hit happened.
    pub point: Vec3,
}

/// A thing [`apply_explosion`] can hit — the "small trait" the module docs promise, standing in
/// for a puppet until one exists (`crate::damage::receive_damage` and the rest of the health
/// pipeline are that future implementer's job, not this module's: all this trait does is hand
/// over a resolved [`DamageHit`]).
pub trait DamageTarget {
    /// This target's stable identity.
    fn target_id(&self) -> TargetId;
    /// The physics collider this target answers to, for matching a [`ss2_physics::query::Hit`]'s
    /// `collider` back to a target and for excluding the owner's own body
    /// ([`ProjectileClass::ignore_launcher_period`]).
    fn collider_id(&self) -> ColliderId;
    /// Where the target is right now (area-damage distance, and the point a homing projectile
    /// steers towards).
    fn position(&self) -> Vec3;
    /// Apply `hit`. A simplification of the original, which calls `InflictDamage` twice for a hit
    /// that is both the direct hit and within area-damage range — [`apply_explosion`] instead sums
    /// the two into one call. Returns whether this hit was fatal, for a caller that wants kill
    /// credit (e.g. [`apply_explosion`]'s own [`KillCredit`]s).
    fn receive_damage(&mut self, hit: DamageHit) -> bool;
}

/// The area damage at `distance` from the blast centre, given the resolved hot-spot radius,
/// fall-off distance and area damage at the centre. **Provisional** spatial curve (module docs):
/// full damage inside `hotspot`, linear down to zero at `hotspot + falloff`, zero beyond.
pub fn area_damage_at(distance: f32, hotspot: f32, falloff: f32, area_damage: f32) -> f32 {
    if area_damage == 0.0 || distance < 0.0 {
        return 0.0;
    }
    if distance <= hotspot {
        return area_damage;
    }
    if falloff <= 0.0 {
        return 0.0;
    }
    let edge = hotspot + falloff;
    if distance >= edge {
        return 0.0;
    }
    area_damage * (1.0 - (distance - hotspot) / falloff)
}

/// Apply one [`Explosion`] to `targets`: the direct hit (if any, to the touched target only) plus
/// area damage by distance ([`area_damage_at`]) to every target in range, each scaled by the owner
/// multiplier when that target *is* the explosion's own owner
/// (`docs/re/projectile-classes.md` section 5.1: "when that entity is the owner the amount ... is
/// scaled by `bp_fDirectDamageOwnerMultiplier`" / `bp_fRangeDamageOwnerMultiplier`). A target that
/// ends up owed nothing (no direct hit, out of area range) is not called at all. The knockback
/// direction (`crate::damage` module docs) is outward from the blast centre, falling back to no
/// knockback at all for a target standing exactly at the centre (a zero direction).
///
/// Returns a [`KillCredit`] for every target this explosion actually killed (T09-003, for the
/// score work, T09-050).
pub fn apply_explosion(
    explosion: &Explosion,
    targets: &mut [&mut dyn DamageTarget],
) -> Vec<KillCredit> {
    let mut kills = Vec::new();
    for t in targets.iter_mut() {
        let is_owner = t.target_id() == explosion.owner;
        let mut amount = 0.0f32;
        if explosion.direct_hit
            == Some(DirectHit {
                target: t.target_id(),
            })
        {
            let mult = if is_owner {
                explosion.direct_damage_owner_multiplier
            } else {
                1.0
            };
            amount += explosion.direct_damage * mult;
        }
        let area = area_damage_at(
            (t.position() - explosion.position).length(),
            explosion.damage_hotspot,
            explosion.damage_falloff,
            explosion.area_damage,
        );
        if area != 0.0 {
            let mult = if is_owner {
                explosion.range_damage_owner_multiplier
            } else {
                1.0
            };
            amount += area * mult;
        }
        if amount != 0.0 {
            let direction = (t.position() - explosion.position)
                .try_normalize()
                .unwrap_or(Vec3::ZERO);
            let hit = DamageHit {
                amount,
                damage_type: explosion.damage_type,
                dealer: explosion.owner,
                direction,
                point: explosion.position,
            };
            let target_id = t.target_id();
            if t.receive_damage(hit) {
                kills.push(KillCredit {
                    victim: target_id,
                    dealer: Dealer::Puppet(explosion.owner),
                    damage_type: explosion.damage_type,
                });
            }
        }
    }
    kills
}

/// One live projectile's mutable state. Not public: callers only ever see a [`ProjectileId`] plus
/// [`ProjectileWorld`]'s own read accessors.
#[derive(Clone, Copy, Debug)]
struct Projectile {
    id: ProjectileId,
    class: ProjectileClass,
    position: Vec3,
    velocity: Vec3,
    owner: TargetId,
    fire_power: f32,
    damage_multiplier: f32,
    age: f32,
    bounces_left: u32,
    bounce_factor: f32,
    homing_target: Option<TargetId>,
}

enum StepOutcome {
    Fly,
    Explode(Option<TargetId>),
}

/// Rotate unit vector `from` at most `max_angle` (radians, non-negative) towards `to` (need not be
/// unit or non-zero), keeping `from`'s own length out of this function's concern (the caller
/// rescales). A zero `to` or a `from`/`to` pair closer than `max_angle` already snaps straight to
/// `to`'s direction; a `from` exactly opposite `to` turns around an arbitrary perpendicular axis
/// (there is no unique shortest turn in that case, but turning *some* way is still correct).
fn turn_towards(from: Vec3, to: Vec3, max_angle: f32) -> Vec3 {
    let from_n = from.try_normalize().unwrap_or(Vec3::Y);
    let Some(to_n) = to.try_normalize() else {
        return from_n;
    };
    let cos_angle = from_n.dot(to_n).clamp(-1.0, 1.0);
    let angle = cos_angle.acos();
    if angle <= max_angle || angle < 1e-6 {
        return to_n;
    }
    let axis = from_n
        .cross(to_n)
        .try_normalize()
        .unwrap_or_else(|| from_n.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X));
    Quat::from_axis_angle(axis, max_angle) * from_n
}

/// `v` reflected off a unit surface `normal` (the angle of incidence equals the angle of
/// reflection; a bounce's own speed loss is the caller's `bounce_factor`, applied separately).
fn reflect(v: Vec3, normal: Vec3) -> Vec3 {
    v - 2.0 * v.dot(normal) * normal
}

/// A sim-safe world of flying projectiles (module docs): [`spawn`](Self::spawn) adds one from a
/// [`ProjectileSpawn`], [`step`](Self::step) advances every live one by `dt` and returns the
/// [`Explosion`]s that happened this step (impact or expiry) — applying them to the game's own
/// targets is the caller's job, through the free function [`apply_explosion`].
#[derive(Default)]
pub struct ProjectileWorld {
    next_id: u64,
    live: Vec<Projectile>,
}

impl ProjectileWorld {
    /// An empty world.
    pub fn new() -> Self {
        Self {
            next_id: 0,
            live: Vec::new(),
        }
    }

    /// How many projectiles are currently flying.
    pub fn len(&self) -> usize {
        self.live.len()
    }

    /// Whether no projectile is currently flying.
    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// `id`'s current position, or `None` once it has exploded (or never existed).
    pub fn position(&self, id: ProjectileId) -> Option<Vec3> {
        self.live.iter().find(|p| p.id == id).map(|p| p.position)
    }

    /// Every still-flying projectile's current position, in no particular order (T09-039: for
    /// drawing a marker per live one — `crate::debug_viz::draw_projectiles`).
    pub fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.live.iter().map(|p| p.position)
    }

    /// `id`'s current velocity, or `None` once it has exploded (or never existed).
    pub fn velocity(&self, id: ProjectileId) -> Option<Vec3> {
        self.live.iter().find(|p| p.id == id).map(|p| p.velocity)
    }

    /// Whether `id` is still flying.
    pub fn is_alive(&self, id: ProjectileId) -> bool {
        self.live.iter().any(|p| p.id == id)
    }

    /// Add one projectile from `event`. The launch velocity is resolved and
    /// [`ProjectileSpawn::shooter_velocity`] added right away
    /// (`docs/re/projectile-classes.md` section 5.1's `OnCreate`), so [`ProjectileWorld::velocity`]
    /// reflects the real starting speed from the very first step.
    pub fn spawn(&mut self, event: ProjectileSpawn) -> ProjectileId {
        let id = ProjectileId(self.next_id);
        self.next_id += 1;
        let speed = event.launch_velocity.unwrap_or(event.class.flying_speed);
        let direction = event.direction.try_normalize().unwrap_or(Vec3::ZERO);
        let mut velocity = direction * speed;
        if event.class.add_shooter_velocity {
            velocity += event.shooter_velocity;
        }
        self.live.push(Projectile {
            id,
            class: event.class,
            position: event.position,
            velocity,
            owner: event.owner,
            fire_power: event.fire_power.clamp(0.0, 1.0),
            damage_multiplier: event.damage_multiplier,
            age: 0.0,
            bounces_left: event.max_bounces,
            bounce_factor: event.bounce_factor.clamp(0.0, 1.0),
            homing_target: event.homing_target,
        });
        id
    }

    fn resolve_homing(p: &mut Projectile, dt: f32, targets: &[&dyn DamageTarget]) {
        if !p.class.homing {
            return;
        }
        let Some(target_pos) = p
            .homing_target
            .and_then(|id| targets.iter().find(|t| t.target_id() == id))
            .map(|t| t.position())
        else {
            return;
        };
        let to_target = target_pos - p.position;
        if to_target.length() <= p.class.stop_seeking_distance {
            return;
        }
        let ratio = p.class.min_power_seeking_ratio;
        let turn_rate_deg =
            p.class.seeking_angular_velocity_deg * ((1.0 - ratio) * p.fire_power + ratio);
        let max_angle = turn_rate_deg.max(0.0).to_radians() * dt;
        let speed = p.velocity.length();
        if speed <= 0.0 {
            return;
        }
        let new_dir = turn_towards(p.velocity, to_target, max_angle);
        p.velocity = new_dir * speed;
    }

    fn step_one(
        p: &mut Projectile,
        dt: f32,
        world: &dyn SpatialQuery,
        gravity: Vec3,
        targets: &[&dyn DamageTarget],
    ) -> StepOutcome {
        p.age += dt;
        Self::resolve_homing(p, dt, targets);
        if p.class.falls_under_gravity {
            p.velocity += gravity * dt;
        }
        let delta = p.velocity * dt;
        let ignoring_touches = p.age < p.class.dont_explode_period;
        let hit = if ignoring_touches || delta == Vec3::ZERO {
            None
        } else {
            let exclude = if p.age <= p.class.ignore_launcher_period {
                targets
                    .iter()
                    .find(|t| t.target_id() == p.owner)
                    .map(|t| t.collider_id())
            } else {
                None
            };
            let filter = ignore_collider(exclude);
            sweep_hit(world, PROBE_RADIUS, p.position, p.position + delta, &filter).unwrap_or(None)
        };
        if let Some(h) = hit
            && h.distance <= delta.length()
        {
            p.position = h.point + h.normal * PROBE_RADIUS;
            let touched = h
                .collider
                .and_then(|c| targets.iter().find(|t| t.collider_id() == c))
                .map(|t| t.target_id());
            if p.class.explodes_on_first_touch || p.bounces_left == 0 {
                return StepOutcome::Explode(touched);
            }
            p.bounces_left -= 1;
            p.velocity = reflect(p.velocity, h.normal) * p.bounce_factor;
        } else {
            p.position += delta;
        }
        // Checked whether or not this step bounced: a projectile resting/chattering against the
        // world (a slow grenade settling on a floor, say) would otherwise never reach this check,
        // since every step would take the touch/bounce branch above and `return` before it.
        if p.age >= p.class.life_time {
            return StepOutcome::Explode(None);
        }
        StepOutcome::Fly
    }

    /// Advance every live projectile by `dt` seconds. `world` answers the sphere-cast touch test
    /// against static (and, if given, moving) geometry; `gravity` is the level's own gravity
    /// vector, applied only to a projectile whose [`ProjectileClass::falls_under_gravity`] is set;
    /// `targets` is a read-only snapshot of every [`DamageTarget`] this tick (to resolve a homing
    /// target's position, to translate a touched [`ColliderId`] into a [`TargetId`] and to find the
    /// owner's own collider for [`ProjectileClass::ignore_launcher_period`]) — mutating a target
    /// (actually applying damage) is [`apply_explosion`]'s job, run by the caller against the
    /// returned [`Explosion`]s once this call returns and the borrow of `targets` has ended.
    ///
    /// Returns every [`Explosion`] that happened this step, in no particular guaranteed order
    /// relative to the targets slice, but **deterministically** for a given sequence of
    /// spawn/step calls (module docs).
    pub fn step(
        &mut self,
        dt: f32,
        world: &dyn SpatialQuery,
        gravity: Vec3,
        targets: &[&dyn DamageTarget],
    ) -> Vec<Explosion> {
        let mut explosions = Vec::new();
        let mut i = 0;
        while i < self.live.len() {
            let outcome = Self::step_one(&mut self.live[i], dt, world, gravity, targets);
            match outcome {
                StepOutcome::Fly => i += 1,
                StepOutcome::Explode(direct_hit) => {
                    let p = self.live.swap_remove(i);
                    explosions.push(Explosion {
                        position: p.position,
                        owner: p.owner,
                        direct_hit: direct_hit.map(|target| DirectHit { target }),
                        direct_damage: p.class.direct_damage.lerp(p.fire_power)
                            * p.damage_multiplier,
                        area_damage: p.class.area_damage.lerp(p.fire_power) * p.damage_multiplier,
                        damage_hotspot: p.class.damage_hotspot.lerp(p.fire_power),
                        damage_falloff: p.class.damage_falloff.lerp(p.fire_power),
                        damage_type: p.class.damage_type,
                        range_damage_owner_multiplier: p.class.range_damage_owner_multiplier,
                        direct_damage_owner_multiplier: p.class.direct_damage_owner_multiplier,
                    });
                    // `swap_remove` moved the last element into `i`; re-examine it next iteration
                    // without incrementing (it has not been stepped yet this tick if it was not
                    // `i` itself).
                }
            }
        }
        explosions
    }

    /// Forcibly ends the first live projectile found within `radius` of `point` that is not
    /// owned by `exclude_owner`, as if it had just struck something exactly at `point` (T09-048,
    /// `crate::play` module docs: this engine's player has no registered
    /// [`ss2_physics::query::DynamicCollider`], so a puppet's own shot can never be the kind of
    /// swept touch [`ProjectileWorld::step`] already detects against a [`DamageTarget`] —
    /// resolving that properly, by giving the player a real collider, is a follow-up, not this
    /// task's scope). The returned [`Explosion`]'s own `position` is `point` (so
    /// `area_damage_at(0.0, ..)` at the same point gives the full area-damage value too) and
    /// `direct_hit` is always `None` (there is no [`DamageTarget`] here to name) — a caller that
    /// wants the direct-hit amount reads `direct_damage` itself, exactly as it would combine both
    /// for an ordinary touch at distance zero. Returns `None` when nothing matched (no projectile
    /// that close, or the only one close enough is `exclude_owner`'s own).
    pub fn detonate_near(
        &mut self,
        point: Vec3,
        radius: f32,
        exclude_owner: TargetId,
    ) -> Option<Explosion> {
        let index = self
            .live
            .iter()
            .position(|p| p.owner != exclude_owner && (p.position - point).length() <= radius)?;
        let p = self.live.swap_remove(index);
        Some(Explosion {
            position: point,
            owner: p.owner,
            direct_hit: None,
            direct_damage: p.class.direct_damage.lerp(p.fire_power) * p.damage_multiplier,
            area_damage: p.class.area_damage.lerp(p.fire_power) * p.damage_multiplier,
            damage_hotspot: p.class.damage_hotspot.lerp(p.fire_power),
            damage_falloff: p.class.damage_falloff.lerp(p.fire_power),
            damage_type: p.class.damage_type,
            range_damage_owner_multiplier: p.class.range_damage_owner_multiplier,
            direct_damage_owner_multiplier: p.class.direct_damage_owner_multiplier,
        })
    }
}

#[cfg(test)]
#[path = "projectile_tests.rs"]
mod tests;
