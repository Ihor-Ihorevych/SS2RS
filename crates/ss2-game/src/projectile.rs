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
//! - **Bounce** (a class that does not explode on first touch): the original has none of its own,
//!   its physics body bounces by the contact rule [`crate::free_body`] uses for items: the
//!   restitution is the product of the bounce numbers of the body's material
//!   ([`ProjectileClass::body`]) and the touched one ([`ProjectileWorld::set_surfaces`]), friction
//!   takes the product of their friction numbers times the impulse, and it waits for its life time
//!   (or a puppet). The body is a solid ball that spins (T09-310): a contact's friction acts on the
//!   point of the ball that touches, so it slows the slide and turns the ball, and a ball that grips
//!   (no slip left at the touching point) rolls on, its turn following its speed
//!   ([`ProjectileView::turned`]). A ball that rolls loses a fifth of the friction a slide would, as
//!   a rolling resistance (**stand-in**). The body's bounce multiplier is taken as 1.
//! - **The body** (T09-814): the sweep's shape is the hull of the model's mechanism at the model's
//!   stretch ([`crate::shot_down::FlightHull`]): nearly every projectile's is a sphere (a cannon
//!   ball's has a radius of 0.94 m, a rocket's 0.45 m), and a capsule that lies across the flight
//!   (the spawn capsule, the egg, the plasma turret's ball) is swept as itself, turned as at the
//!   launch. A class without a hull is the ball of [`PROBE_RADIUS`], or of
//!   [`ProjectileWorld::set_ball`]. A body that starts well inside the level meets the level as that
//!   small ball until it is out. **Stand-ins:** a capsule along the flight is a ball of its radius, a
//!   disc (the blades) the ball of its thickness, only the hull nearest the origin counts, a ball's
//!   offset from the origin is left out, and the hit shape does not turn with the spin. Cost: one
//!   sweep a body and step, as before; one in a gap or by a wall costs an overlap and three sweeps.
//! - **Life after a touch** (`en_fProjectileLifeAfterTouch`, set by a spawn effect's carrying
//!   projectile, T09-310): with a value of 0 or more, the first touch of any kind starts a countdown of
//!   that many seconds, the projectile bounces on meanwhile and then explodes, whatever
//!   `explodes_on_first_touch` says; -1 (every projectile a weapon or an enemy fires) reads nothing.
//!   [`ProjectileWorld::set_life_after_touch`] sets it; the session sets it on a spawner's carrying
//!   projectile (T09-311, `entities_spawners`), and [`ProjectileWorld::set_delivery`] makes the world
//!   report where that projectile ended ([`ProjectileWorld::take_deliveries`]).
//! - **Target acquisition** (T09-015: `CBaseProjectileEntity::AcquireSeekTarget`/`OnStep`): a homing
//!   projectile starts with no target, an enemy's as much as a player's (T09-880: no launcher tells
//!   it whom it was aimed at), and searches every `seek.frequency` seconds, the first time that
//!   long after its launch, among the living characters its shooter's side can be hostile to (an
//!   evil puppet's: every player, [`ProjectileWorld::set_player`] and
//!   [`ProjectileWorld::set_other_players`], and who stands with them) for
//!   the best one inside its seeking cone and range and outside its own turning circles, aims ahead
//!   of it by `seek.prediction_ratio`, and gives the target up once it is gone, closer than
//!   `stop_seeking_distance` or behind it. The plasma rifle, the Klodovik gun and the zap gun
//!   launch homing projectiles.
//! - **A stuck homing shot bursts** (T09-846): once more than `bp_fSeekMovedCheckPeriod` seconds have
//!   passed since its last checkpoint, a homing projectile that has got less than
//!   `bp_fSeekMovedCheckDistanceRatio` of that period's flight at its launch speed away from it
//!   explodes; else the checkpoint moves to where it is.
//! - **Piercing** (T09-787): [`DamageTarget::piercing_resilience`].
//! - **Not modelled**: the random spin a model gets at creation (a rendering
//!   concern, out of scope here).
//! - **Shot out of the air** (T09-785): [`crate::shot_down`].

use std::collections::BTreeSet;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::ballistics::ignore_collider;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{
    ColliderId, DynamicCollider, Hit, QueryFilter, QueryWorld, Shape, SpatialQuery,
};

use crate::combat_fx::{ProjectileBurst, ProjectileContact, ProjectileSource, ProjectileView};
use crate::damage::{Dealer, KillCredit};
use crate::free_body::{Surface, SurfaceTable, bounce_over, solid_filter};
use crate::shot_down::{Missile, ShotDown};

/// How long the carriers of spawners' spawnees pass each other, seconds (T09-786).
const CARRIERS_PASS_SECONDS: f32 = 2.0;

/// The ball of a projectile whose model gives no hull (**provisional**), and the one a bigger body
/// meets the level as when it starts inside it.
pub const PROBE_RADIUS: f32 = 0.1;

/// How long a missile launched by a remote seat is judged against the targets where that seat saw
/// them (T08-066, [`ProjectileWorld::step_lagged`]); afterwards it flies in the live world.
pub const LAG_FLIGHT_SECONDS: f32 = 1.0;

/// The share of the friction that slows a body rolling along a surface. **Stand-in**.
const ROLL_SLOWING: f32 = 0.2;

/// The gap a sliding body keeps from its surface, so that its next sweep does not start in it.
const SLIDE_GAP: f32 = 0.002;

/// Where a body that has to be `rise` metres above a floor starts when it is thrown from `at`: there,
/// or higher when the level's floor is right under it (or a hair above it: the markers of a level lie
/// on its floor to the last bit).
#[must_use]
pub fn clear_of_floor(world: &dyn SpatialQuery, at: Vec3, rise: f32) -> Vec3 {
    let filter = QueryFilter {
        dynamics: false,
        front_only: true,
        ..QueryFilter::default()
    };
    let from = at + Vec3::Y * PROBE_RADIUS;
    let floor = ss2_physics::geometry::Ray::new(from, Vec3::NEG_Y)
        .and_then(|ray| world.raycast(&ray, rise + PROBE_RADIUS, &filter));
    let lift = floor.map_or(0.0, |hit| hit.point.y + rise - at.y);
    at + Vec3::Y * lift.max(0.0)
}

/// The shape `p` is swept as and where its middle is from the projectile's origin: the ball, or
/// for a capsule that lies across the flight the capsule, turned as at the launch (**stand-in**:
/// the hit shape does not turn with the body's spin, so a turn never brings it into a floor).
fn body_shape(p: &Projectile) -> (Shape, Vec3) {
    let hull = p.class.shot_down.hull.at(p.fire_power);
    let level = Vec3::new(p.facing.x, 0.0, p.facing.z);
    let heading = if level.length_squared() > 1e-4 {
        (-level.x).atan2(-level.z)
    } else {
        0.0
    };
    let pitch = p.facing.y.clamp(-1.0, 1.0).asin();
    let facing = Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch);
    // The middle is where the model has it: Kwongo's rock stands on its origin, 4.6 m under it.
    if hull.half_height <= 0.0 {
        return (Shape::Sphere { radius: p.ball }, facing * hull.centre);
    }
    let axis = (facing * hull.axis).try_normalize().unwrap_or(Vec3::Y);
    let shape = Shape::TurnedCapsule {
        half_height: hull.half_height,
        radius: hull.radius,
        rotation: Quat::from_rotation_arc(Vec3::Y, axis),
    };
    (shape, facing * hull.centre)
}

impl Projectile {
    /// Whether this shot of a player ends on the player in `slot`: another's with friendly fire
    /// on, and his own once [`ProjectileClass::ignore_launcher_period`] is over (T09-944): a
    /// grenade that comes back bursts on him who fired it.
    fn can_end_on_seat(&self, slot: u8, friends_too: bool) -> bool {
        if self.shooter == slot {
            self.age > self.class.ignore_launcher_period
        } else {
            friends_too
        }
    }
}

/// Where between `low` and `high` a function with one low point is lowest.
fn lowest(f: impl Fn(f32) -> f32, mut low: f32, mut high: f32) -> f32 {
    for _ in 0..32 {
        let third = (high - low) / 3.0;
        if f(low + third) < f(high - third) {
            high -= third;
        } else {
            low += third;
        }
    }
    low
}

/// Where on a straight way of `length` metres, as a part of it, `off` first is 0 or less; `off` is how far two bodies are from
/// each other there, metres, one of them moving along the way.
///
/// No body comes nearer than it flies, so one look from the start is enough for all that are out of reach (T09-954): the search
/// takes thousands of looks at a long body, and nearly every shot in the air is far from every player.
fn first_touch(off: impl Fn(f32) -> f32, length: f32) -> Option<f32> {
    let start = off(0.0);
    if start <= 0.0 {
        return Some(0.0);
    }
    if start > length + 0.01 {
        return None;
    }
    let (mut free, mut met) = (0.0, lowest(&off, 0.0, 1.0));
    if off(met) > 0.0 {
        return None;
    }
    for _ in 0..16 {
        let middle = (free + met) * 0.5;
        if off(middle) <= 0.0 {
            met = middle;
        } else {
            free = middle;
        }
    }
    Some(met)
}

/// How far `p`'s body with its origin at `at` is from the player's, metres; negative where they
/// overlap (T09-940). A small body counts as one that reaches
/// [`ENEMY_SHOT_HIT_RADIUS`](crate::play::ENEMY_SHOT_HIT_RADIUS).
fn off_player(p: &Projectile, at: Vec3, hull: &crate::player_hull::PlayerHull) -> f32 {
    let (shape, offset) = body_shape(p);
    let middle = at + offset;
    let (away, radius) = match shape {
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => {
            let arm = rotation * Vec3::Y * half_height;
            let off = |t: f32| hull.axis_distance(middle + arm * t);
            (off(lowest(off, -1.0, 1.0)), radius)
        }
        _ => (hull.axis_distance(middle), p.ball),
    };
    away - (crate::player_hull::PLAYER_HULL_RADIUS + radius).max(crate::play::ENEMY_SHOT_HIT_RADIUS)
}

/// Whether `p` ends on the player when its origin is at `at`: their bodies touch, no wall is
/// between, and it is one that a touch of a body ends at all (a spawner's egg rolls on).
fn touches_player(
    p: &Projectile,
    at: Vec3,
    hull: &crate::player_hull::PlayerHull,
    world: &dyn SpatialQuery,
) -> bool {
    if !(p.class.explodes_on_first_touch || p.class.explodes_on_puppets)
        || off_player(p, at, hull) > 0.0
    {
        return false;
    }
    let (feet, head) = hull.axis();
    let middle = at + body_shape(p).1;
    [feet, (feet + head) * 0.5, head]
        .into_iter()
        .any(|to| blast_reaches(world, middle, to, None))
}

/// The first thing `p`'s body meets on its way of `delta`; the hit's distance is how far the
/// projectile has then flown.
///
/// A body bigger than the old ball of [`PROBE_RADIUS`] that starts well inside the level (fired
/// by a wall or along a floor, or in a gap narrower than it) meets the level as that ball, so it
/// never stops where the ball went through; the moving colliders meet the whole body.
fn meet(
    p: &Projectile,
    world: &dyn SpatialQuery,
    delta: Vec3,
    filter: &QueryFilter,
) -> Option<Hit> {
    let (shape, offset) = body_shape(p);
    let at = p.position + offset;
    let hit = world.shapecast(&shape, at, delta, filter).unwrap_or(None);
    let in_level = hit.is_some_and(|h| h.started_overlapping && h.collider.is_none());
    if !in_level || !deep_in_level(&shape, at, world, filter) {
        return hit;
    }
    let movers = QueryFilter {
        statics: false,
        ..*filter
    };
    let whole = world.shapecast(&shape, at, delta, &movers).unwrap_or(None);
    let ball = Shape::Sphere {
        radius: PROBE_RADIUS,
    };
    let core = world
        .shapecast(&ball, p.position, delta, filter)
        .unwrap_or(None);
    match (whole, core) {
        (Some(a), Some(b)) => Some(if a.distance <= b.distance { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// Whether `shape` at `at` is in the level by more than it may be when it merely touches.
fn deep_in_level(shape: &Shape, at: Vec3, world: &dyn SpatialQuery, filter: &QueryFilter) -> bool {
    let less = |radius: f32| (radius - 2.0 * SLIDE_GAP).max(0.0);
    let smaller = match *shape {
        Shape::Sphere { radius } if radius > PROBE_RADIUS => Shape::Sphere {
            radius: less(radius),
        },
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => Shape::TurnedCapsule {
            half_height,
            radius: less(radius),
            rotation,
        },
        _ => return false,
    };
    let statics = QueryFilter {
        dynamics: false,
        ..*filter
    };
    let mut found = Vec::new();
    world.overlap(&smaller, at, &statics, &mut found).is_ok() && !found.is_empty()
}

/// The velocity and spin after a contact with a surface of unit `normal` (module docs, "Bounce"),
/// and whether it bounced: an arrival no faster than `over` leaves the surface alone and only
/// slides. The body is a solid ball of `radius`: the friction impulse (at most what
/// stops the touching point from slipping, the 2/7 of the slip) acts on the velocity and, through
/// the lever of the radius, on the spin.
fn contact(
    (velocity, spin): (Vec3, Vec3),
    radius: f32,
    normal: Vec3,
    mu: f32,
    bounce: f32,
    over: f32,
) -> (Vec3, Vec3, bool) {
    let into = -velocity.dot(normal);
    if into <= 0.0 {
        return (velocity, spin, false);
    }
    let bounced = into > over && bounce > 0.0;
    let back = if bounced { into * bounce } else { 0.0 };
    let mut along = velocity + normal * into;
    let mut spin = spin;
    let arm = -normal * radius;
    let slip = along + spin.cross(arm);
    let slip_speed = slip.length();
    let friction = mu.max(0.0) * (into + back);
    let grip = slip_speed * 2.0 / 7.0;
    if slip_speed > 1e-6 {
        let impulse = -slip / slip_speed * friction.min(grip);
        along += impulse;
        spin += arm.cross(impulse) * (2.5 / (radius * radius));
    }
    if friction >= grip {
        // Rolling: the resistance slows the roll and the turn together.
        let speed = along.length();
        if speed > 0.0 {
            let keep = ((speed - friction * ROLL_SLOWING).max(0.0)) / speed;
            along *= keep;
            let about = normal * spin.dot(normal);
            spin = about + (spin - about) * keep;
        }
    }
    (along + normal * back, spin, bounced)
}

/// Stable identity of a damageable target (`docs/re/puppet-damage.md`'s "health and armour belong
/// to the thing hit, not the weapon"), independent of the physics layer's own [`ColliderId`] — a
/// target may exist in the damage model a tick before or after it has a body.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct TargetId(pub u64);

/// The dealer of a hit nobody dealt: a level script's `macInflictDamage` (the original hands
/// such damage an empty dealer, so no side rule refuses it, T09-227). Never a real target: puppet
/// ids are an entity id plus one and the player is `0`.
pub const NO_DEALER: TargetId = TargetId(u64::MAX);

/// The dealer of the blast of a thing that broke (a barrel): a dealer, but no character, so it has
/// no side (T09-946). Never a real target either.
pub const THING_DEALER: TargetId = TargetId(u64::MAX - 1);

/// Identity of one live projectile, handed back by [`ProjectileWorld::spawn`].
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct ProjectileId(pub u64);

/// The binary's `EDamageType` enumeration (`docs/re/trigger-area-rules.md` section 1, cross-checked
/// by `docs/re/projectile-classes.md` section 3 and `docs/re/puppet-damage.md`), the type every
/// projectile's direct hit and area damage share (`weapon-runtime-behaviour.md` section 3: there is
/// no second, "area damage type" member in the data — one type is applied twice). Values 0 and 10
/// are not in the binary's table; a raw value not named here (never produced by this module's own
/// loader) becomes [`DamageType::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectileClass {
    /// Which parameter file the class was read from, for the presentation to find the model's effects
    /// ([`crate::combat_fx`]); [`ProjectileSource::NONE`] for a class made by hand. Nothing in the flight uses it.
    pub source: ProjectileSource,
    /// `bp_ulFlags == PF_FALLING` (1): the body's gravity is on, so it falls like a thrown object.
    pub falls_under_gravity: bool,
    /// `bp_ulFlags == PF_SEEK_TARGET` (2): steers towards [`ProjectileSpawn::homing_target`] every
    /// step (never both flags: `docs/re/projectile-classes.md` invariant 2).
    pub homing: bool,
    /// `bp_bAddShooterVelocity`: the launcher's own velocity is added to the launch speed.
    pub add_shooter_velocity: bool,
    /// `bp_bHorizontalProjectile` (the fighters' and the helicopter's bombs): the launch is levelled
    /// before the velocity is taken from it, so a bomb thrown at a foe below leaves level and falls
    /// from there (T09-157). Read as a medium-confidence rule of `docs/re/projectile-classes.md`.
    #[serde(default)]
    pub horizontal_launch: bool,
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
    /// The mass of its physics body at stretch 1, kilograms, from its model's mechanism; 0 when
    /// unknown (a force field then takes [`crate::force_fields::PROJECTILE_MASS`]).
    #[serde(default)]
    pub mass: f32,
    /// The material of the projectile's physics body, for its bounces.
    #[serde(default)]
    pub body: Surface,
    /// `bp_bExplodesOnPuppets`: explode when the thing touched is a puppet even though the class
    /// bounces off everything else (the grenade, the cannon ball, the Klodovik).
    pub explodes_on_puppets: bool,
    /// `bp_slDirectDamage`/`Max`: the hit entity's own damage pair.
    pub direct_damage: Pair,
    /// `bp_slAreaDamage`/`Max`: the area (splash) damage pair at the blast centre.
    pub area_damage: Pair,
    /// `bp_fDamageHotspot`/`Max`: radius of full area damage.
    pub damage_hotspot: Pair,
    /// `bp_fDamageFalloff`/`Max`: distance beyond the hot spot over which the area damage falls to
    /// zero ([`area_damage_at`]).
    pub damage_falloff: Pair,
    /// `bp_dtDirectDamageType`: the direct hit's. The area damage is [`DamageType::Explosion`].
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
    /// How a homing projectile finds its target (`bp_fSeek*`, [`SeekParams`]).
    pub seek: SeekParams,
    /// What it takes to shoot it out of the air (T09-785). Only the machine that decides about
    /// damage needs it: it is saved, not sent (`Projectile::for_replica`). This and the two
    /// below stay the last members: a snapshot's positions rest on it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shot_down: ShotDown,
    /// `bp_slPiercingPowerMin`/`Max` (T09-787): it kills what has less left than this and flies
    /// on ([`Self::piercing_power`]). Saved and not sent, like [`Self::shot_down`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub piercing: Pair,
    /// How it pushes what it hits. Saved and not sent, like [`Self::shot_down`]: without it
    /// a blast pushes by its damage ([`crate::prop_push::hit_impulse`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub push: Option<Push>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// How a projectile pushes, kilogram metres per second (0 or less: not at all), and the share of
/// up added to the way of each push before its length is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Push {
    /// `bp_fImpactForceImpulse`: what it touches.
    pub impact: f32,
    /// `bp_fImpactForceImpulseUpRatio`.
    pub impact_up: f32,
    /// `bp_fRangeForceImpulse`: what its blast reaches, falling off as the damage does.
    pub range: f32,
    /// `bp_fRangeForceImpulseUpRatio`.
    pub range_up: f32,
}

/// The impulse of `size` along `way` (a unit vector), tilted up by the share `up`.
#[must_use]
pub fn tilted_impulse(way: Vec3, up: f32, size: f32) -> Vec3 {
    (way + Vec3::Y * up).normalize_or_zero() * size.max(0.0)
}

/// The members of a homing projectile's file that choose a target (`docs/re/projectile-classes.md`
/// section 4, positions 30 to 34 and 39). All zero for a file that does not home.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SeekParams {
    /// `bp_fSeekFrequency`: seconds between two target searches while there is no live target.
    pub frequency: f32,
    /// `bp_fSeekPredictionRatio`: how far along the target's own velocity the projectile aims
    /// (0 = at the target, 1 = at the point the target reaches by the time the projectile does).
    pub prediction_ratio: f32,
    /// `bp_fSeekingConeDeg`: half angle of the cone, around the flight direction, a target must
    /// lie in to be picked.
    pub cone_deg: f32,
    /// `bp_fSeekingAngVSDistRatio`: weight of the distance score against the angle score when two
    /// candidates are compared (0 = angle only, 1 = distance only).
    pub ang_vs_dist_ratio: f32,
    /// `bp_fSeekingMaxDistance`: candidates farther than this are ignored.
    pub max_distance: f32,
    /// `bp_bSeekMoreTimes`: pick a new target after the first one is lost (otherwise the
    /// projectile flies straight on once its target is gone or passed).
    pub more_times: bool,
    /// `bp_fSeekMovedCheckPeriod`: seconds between two looks at how far the shot has got.
    pub moved_period: f32,
    /// `bp_fSeekMovedCheckDistanceRatio`: the share of the period's flight it must have covered.
    pub moved_ratio: f32,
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
    /// The target a homing projectile starts with. A shot of the game has none (T09-880): it looks for
    /// one itself, the first time `bp_fSeekFrequency` after its launch. Ignored when
    /// [`ProjectileClass::homing`] is `false`.
    pub homing_target: Option<TargetId>,
    /// Touches left before the projectile explodes outright even though
    /// [`ProjectileClass::explodes_on_first_touch`] is `false`: [`u32::MAX`] for a launcher's shot
    /// (the original has no cap), 0 for what bursts on whatever it meets.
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
    /// [`ProjectileClass::push`].
    pub push: Option<Push>,
    /// The direct hit's (`docs/re/weapon-runtime-behaviour.md` section 3); the area damage is
    /// [`DamageType::Explosion`].
    pub damage_type: DamageType,
    /// [`ProjectileClass::range_damage_owner_multiplier`].
    pub range_damage_owner_multiplier: f32,
    /// [`ProjectileClass::direct_damage_owner_multiplier`].
    pub direct_damage_owner_multiplier: f32,
    /// The seat of the player who launched it (T08-052; `0` for the host and for what no player
    /// launched): a player-owned blast is "own" only for that seat.
    pub shooter: u8,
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
    /// What kind of hit it is (`docs/re/weapon-runtime-behaviour.md` section 3).
    pub damage_type: DamageType,
    /// Who dealt it (the shooter's own [`TargetId`]; for kill credit).
    pub dealer: TargetId,
    /// The way it came.
    pub direction: Vec3,
    /// The impulse it gives the body it hits, kilogram metres per second; `None` leaves it to the
    /// kind of damage ([`crate::prop_push::hit_impulse`]).
    pub impulse: Option<Vec3>,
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
    /// Where the target is right now (its placement).
    fn position(&self) -> Vec3;
    /// The point a homing projectile steers towards (`GetViewTarget(LRP_SHOOT)`: a puppet's
    /// shoot target at its stretch, T09-147). The position unless the target says otherwise.
    fn aim_point(&self) -> Vec3 {
        self.position()
    }
    /// The points a blast measures its distance to, the nearest setting the area damage (the
    /// original's range damage measures to the two ends and the middle of a hull). The position
    /// alone unless the target says otherwise.
    fn blast_points(&self) -> [Vec3; 3] {
        [self.position(); 3]
    }
    /// The distance from a blast at `centre` to the nearest of [`Self::blast_points`].
    fn blast_distance(&self, centre: Vec3) -> f32 {
        self.blast_points()
            .iter()
            .map(|p| (*p - centre).length())
            .fold(f32::INFINITY, f32::min)
    }
    /// [`Self::blast_points`] as a blast at `centre` sees them: a target as big as a house is
    /// met at its nearest.
    fn blast_points_at(&self, _centre: Vec3) -> Vec<Vec3> {
        self.blast_points().to_vec()
    }
    /// The point of this target a kicker at `centre` touches (T09-204): the nearest of
    /// [`Self::blast_points_at`] unless the target has a body to measure to.
    fn kick_point_at(&self, centre: Vec3) -> Vec3 {
        self.blast_points_at(centre)
            .into_iter()
            .min_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)))
            .unwrap_or_else(|| self.position())
    }
    /// Whether `triangle` of the static world is this target's (scenery that breaks, T09-163).
    fn owns_triangle(&self, _triangle: u32) -> bool {
        false
    }
    /// Whether a blast reaches this target at all (`CanReceiveRangeDamage`); what it touches directly is hit all the
    /// same. `true` by default.
    fn takes_area_damage(&self) -> bool {
        true
    }
    /// How fast the target is moving, for a homing projectile's lead (`SeekParams::prediction_ratio`).
    /// Zero by default: this engine's puppets are moved by their own AI step, not by a velocity
    /// the projectile could read, so a target that does not say anything is taken as standing
    /// still (**provisional**: the aim then points at where the target is, not where it is going).
    fn velocity(&self) -> Vec3 {
        Vec3::ZERO
    }
    /// Whether a projectile launched by the player may home in on this target (the original asks
    /// the world info `CanBeEnemyToMyAlignment` with the projectile owner's alignment). `true` by
    /// default.
    fn is_enemy_of_player(&self) -> bool {
        true
    }
    /// Whether a projectile launched by an evil puppet may home in on this target: the same rule
    /// from the other side (T09-880). `false` by default.
    fn is_enemy_of_evil(&self) -> bool {
        false
    }
    /// Whether the beam gun's beam ends at this target instead of going through it
    /// (`GetPiercingProjectileResilience` below 0, [`crate::beam_gun`]). Puppets are gone
    /// through.
    fn stops_beam(&self) -> bool {
        false
    }
    /// Whether this is a puppet (`CPuppetEntity`): the flamer's flame flies on through one and
    /// bursts on any other body it touches (T09-328). `false` by default.
    fn is_puppet(&self) -> bool {
        false
    }
    /// `ForcesPiercingProjectileToExplode`: a shot that would fly through this puppet bursts on
    /// it (T09-328). `false` by default.
    fn forces_piercing_to_explode(&self) -> bool {
        false
    }
    /// `GetPiercingProjectileResilience` (T09-787): a piercing projectile of `dealer`'s with more
    /// power than this destroys the target and flies on; `None`: it never does, and bursts on it.
    fn piercing_resilience(&self, _dealer: TargetId) -> Option<f32> {
        None
    }
    /// Apply `hit`. Returns whether this hit was fatal, for a caller that wants kill credit
    /// (e.g. [`apply_explosion`]'s own [`KillCredit`]s).
    fn receive_damage(&mut self, hit: DamageHit) -> bool;
    /// A melee blow's kick on the body itself (T09-122), given before its damage and whether or
    /// not that is refused. Nothing by default: a blast's impulse does not come this way.
    fn body_kick(&mut self, _impulse: Vec3) {}
}

/// Whether `hit` met `target`: its collider, or a triangle of the static world that is its.
#[must_use]
pub fn met(target: &dyn DamageTarget, hit: &ss2_physics::query::Hit) -> bool {
    match hit.collider {
        Some(collider) => target.collider_id() == collider,
        None => hit
            .triangle
            .is_some_and(|triangle| target.owns_triangle(triangle)),
    }
}

/// The area damage at `distance` from the blast centre, given the resolved hot-spot radius,
/// fall-off radius and area damage at the centre: full damage inside `hotspot`, then linear down to
/// zero at `falloff`, which is the outer radius of the blast (not a width beyond the hot spot), as
/// a puppet's death explosion reads the same pair.
pub fn area_damage_at(distance: f32, hotspot: f32, falloff: f32, area_damage: f32) -> f32 {
    if area_damage == 0.0 || distance < 0.0 {
        return 0.0;
    }
    if distance <= hotspot {
        return area_damage;
    }
    if distance >= falloff {
        return 0.0;
    }
    area_damage * (falloff - distance) / (falloff - hotspot)
}

/// Whether a ray of range damage from `centre` gets to `to`: nothing solid but characters in the
/// way (the level, its doors, movers and props). `victim`'s own collider or triangles are not in its
/// way.
#[must_use]
pub fn blast_reaches(
    world: &dyn SpatialQuery,
    centre: Vec3,
    to: Vec3,
    victim: Option<&dyn DamageTarget>,
) -> bool {
    let delta = to - centre;
    // A hull's lowest point may lie on the ground itself: the ray stops just short of its end.
    let distance = delta.length() - 0.01;
    let Some(ray) = Ray::new(centre, delta).filter(|_| distance > 0.0) else {
        return true;
    };
    world
        .raycast(&ray, distance, &solid_filter())
        .is_none_or(|hit| victim.is_some_and(|v| met(v, &hit)))
}

/// Apply one [`Explosion`] to `targets`: to what the projectile touched (if anything) its direct
/// damage **and** the whole range damage (no fall-off, no ray), and area damage by distance
/// ([`area_damage_at`]) to every **other** target in range, measured to the nearest of its
/// [`DamageTarget::blast_points_at`] that the blast reaches through `world` ([`blast_reaches`]),
/// each scaled by the owner multiplier when that target *is* the explosion's own owner
/// (`docs/re/projectile-classes.md` section 5.1: "when that entity is the owner the amount ... is
/// scaled by `bp_fDirectDamageOwnerMultiplier`" / `bp_fRangeDamageOwnerMultiplier`). The original
/// passes the touched entity to its range damage as the one to skip, but first hits it with a
/// record of the whole range damage of its own (T09-306), so a rocket in the face does its direct
/// and its range damage, as Kwongo's rock (direct 0, range 300) must. A target that ends up
/// owed nothing is not called at all. The knockback direction (`crate::damage` module docs) is
/// outward from the blast centre, falling back to no knockback at all for a target standing exactly at the centre (a zero direction).
///
/// Returns a [`KillCredit`] for every target this explosion actually killed (T09-003, for the
/// score work, T09-050).
pub fn apply_explosion(
    explosion: &Explosion,
    world: &dyn SpatialQuery,
    targets: &mut [&mut dyn DamageTarget],
) -> Vec<KillCredit> {
    let mut kills = Vec::new();
    for t in targets.iter_mut() {
        let is_owner = t.target_id() == explosion.owner;
        let touched = explosion.direct_hit
            == Some(DirectHit {
                target: t.target_id(),
            });
        // What the projectile touched takes two hits (the original's `OnExplode`): its direct
        // damage, and the **whole** range damage with no fall-off or ray, each with its own
        // owner multiplier. It is then left out of the area damage everyone else gets. The range
        // damage is an explosion's whatever the direct damage is (T09-943).
        let own = |multiplier: f32| if is_owner { multiplier } else { 1.0 };
        let (direct, area, share) = if touched {
            (explosion.direct_damage, explosion.area_damage, 1.0)
        } else {
            let centre = explosion.position;
            // Nearest first, so that rays are cast only until one arrives.
            let mut points = t.blast_points_at(centre);
            points.sort_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)));
            let reached = points
                .into_iter()
                .map(|p| ((p - centre).length(), p))
                .filter(|&(d, _)| {
                    t.takes_area_damage()
                        && explosion.area_damage != 0.0
                        && (d < explosion.damage_falloff || d <= explosion.damage_hotspot)
                })
                .find(|&(_, p)| blast_reaches(world, centre, p, Some(&**t)))
                .map(|(d, _)| d);
            let area = reached.map_or(0.0, |distance| {
                area_damage_at(
                    distance,
                    explosion.damage_hotspot,
                    explosion.damage_falloff,
                    explosion.area_damage,
                )
            });
            let share = area / explosion.area_damage.max(f32::MIN_POSITIVE);
            (0.0, area, share)
        };
        let direction = (t.position() - explosion.position)
            .try_normalize()
            .unwrap_or(Vec3::ZERO);
        let push = explosion.push;
        let impact = push
            .filter(|_| touched)
            .map(|p| tilted_impulse(direction, p.impact_up, p.impact));
        // Without direct damage its push comes with the blast.
        let (with_direct, with_blast) = if direct == 0.0 {
            (None, impact)
        } else {
            (impact, None)
        };
        let hits = [
            (
                direct * own(explosion.direct_damage_owner_multiplier),
                explosion.damage_type,
                with_direct,
            ),
            (
                area * own(explosion.range_damage_owner_multiplier),
                DamageType::Explosion,
                push.map(|p| {
                    tilted_impulse(direction, p.range_up, p.range) * share
                        + with_blast.unwrap_or(Vec3::ZERO)
                }),
            ),
        ];
        for (amount, damage_type, impulse) in hits {
            if amount == 0.0 {
                continue;
            }
            let hit = DamageHit {
                amount,
                damage_type,
                dealer: explosion.owner,
                direction,
                impulse,
                point: explosion.position,
            };
            if t.receive_damage(hit) {
                kills.push(KillCredit {
                    victim: t.target_id(),
                    dealer: Dealer::Puppet(explosion.owner),
                    damage_type,
                });
            }
        }
    }
    kills
}

/// The player as a homing candidate or target (the player is not a [`DamageTarget`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeekPoint {
    /// Who this is (the player's own [`TargetId`]).
    pub id: TargetId,
    /// Where (the eye).
    pub position: Vec3,
    /// How fast it is moving.
    pub velocity: Vec3,
}

/// A living player as a shot meets him (T09-855).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShotBody {
    /// His seat.
    pub slot: u8,
    pub hull: crate::player_hull::PlayerHull,
    /// Whether the shots of the other seats hit him (friendly fire).
    pub friends_too: bool,
}

/// One live projectile's mutable state. Not public: callers only ever see a [`ProjectileId`] plus
/// [`ProjectileWorld`]'s own read accessors.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Projectile {
    id: ProjectileId,
    class: ProjectileClass,
    position: Vec3,
    velocity: Vec3,
    /// The launch direction, for the presentation ([`ProjectileView::facing`]).
    facing: Vec3,
    owner: TargetId,
    /// The seat that launched it ([`ProjectileWorld::set_launch_slot`]).
    #[serde(default)]
    shooter: u8,
    /// T08-066: the ticks the shooter's view was behind the host when a remote seat launched it
    /// (0: none). Not replicated, not saved: the host alone judges the touch with it.
    #[serde(skip)]
    lag_ticks: u8,
    fire_power: f32,
    damage_multiplier: f32,
    age: f32,
    bounces_left: u32,
    homing_target: Option<TargetId>,
    /// `en_bTargetMissed`: the target was lost, passed or reached; no more steering unless the
    /// class seeks more than once.
    target_missed: bool,
    /// `en_bBeenLookingTowardsTarget`: the flight direction has pointed at the target at least
    /// once; pointing away afterwards means it has been passed.
    looking_toward: bool,
    /// The age at which the last target search ran (`en_tmLastSeekTime`).
    last_seek_age: f32,
    /// The speed it was launched with, without the shooter's own velocity.
    #[serde(default)]
    launch_speed: f32,
    /// Where and at what age a homing shot was last found to have moved; `None` (a loaded shot of
    /// an older save) takes one at the next step.
    #[serde(default)]
    moved_checkpoint: Option<(Vec3, f32)>,
    /// The radius of the ball that stands for its body ([`ProjectileWorld::set_ball`]).
    #[serde(default = "probe_radius")]
    ball: f32,
    /// The body's angular velocity, radians per second about the world axes (T09-310).
    #[serde(default)]
    spin: Vec3,
    /// How the body has turned by its spin since its first touch.
    #[serde(default)]
    turned: Quat,
    /// The age at its first touch that did not end it.
    #[serde(default)]
    touched_at: Option<f32>,
    /// `en_fProjectileLifeAfterTouch`: seconds it lives after its first touch; negative reads
    /// nothing.
    #[serde(default = "no_life_after_touch")]
    life_after_touch: f32,
    /// The age at which that countdown ends, once a touch has started it.
    #[serde(default)]
    explode_at: Option<f32>,
    /// Told at launch that it hit something already (a muzzle behind a wall): it ends on its first step where it
    /// stands, whatever its fuse period.
    #[serde(default)]
    hit_at_once: bool,
    /// What it was told it hit, when that was something that takes damage.
    #[serde(default)]
    hit_at_once_on: Option<TargetId>,
    /// What the session handed to [`ProjectileWorld::set_delivery`]: told back at its end.
    #[serde(default)]
    delivery: Option<u64>,
    /// What a flame or a piercing projectile has flown through, none of it hit twice (T09-328).
    #[serde(default)]
    pierced: Vec<TargetId>,
    /// What its owner rides, for a rider's shot: ignored with the owner for
    /// [`ProjectileClass::ignore_launcher_period`], all of its volumes (T09-871).
    #[serde(default)]
    launcher_mount: Option<TargetId>,
    /// T08-067: the owner's fire sequence of the shot that made it (`0`: none), as the owner's input
    /// stated it; a co-op client matches its own predicted missile with it.
    #[serde(default)]
    shot: u8,
    /// T08-067: on a co-op client, a missile that only looks like the one the host will make
    /// (never replicated, never saved).
    #[serde(skip)]
    predicted: Option<Predicted>,
    /// T08-067: how far the drawn missile is from its place, decaying; what is left of the jump from a
    /// predicted missile to the host's one.
    #[serde(skip)]
    blend: Vec3,
    /// T08-015: on a co-op client, how long it has flown on by itself since the last snapshot, seconds.
    #[serde(skip)]
    coasted: f32,
    /// What is left of [`ProjectileClass::shot_down`]'s hit points. Saved, not sent; the last
    /// member, as a snapshot leaves it out.
    #[serde(default, skip_serializing_if = "is_default")]
    health: f32,
}

impl Projectile {
    /// What a co-op snapshot carries of it: not what only the host's judging of damage reads.
    fn for_replica(&self) -> Self {
        let mut copy = self.clone();
        copy.class.shot_down = ShotDown::default();
        copy.class.piercing = Pair::default();
        copy.class.push = None;
        copy.health = 0.0;
        copy
    }
}

/// What a predicted missile remembers (T08-067).
#[derive(Clone, Copy, Debug)]
struct Predicted {
    /// The input tick the shot was made with; the host's missile of it is in the snapshots that
    /// acknowledge that tick.
    fired_tick: u32,
}

/// How long a predicted missile may fly, seconds, whatever happens (T08-067).
pub const PREDICTED_LIFE: f32 = 1.5;
/// Input ticks after which a predicted missile that the host did not make is dropped: 250 ms (T08-067).
pub const PREDICTED_GRACE_TICKS: u32 = 15;
/// The time constant of the blend from a predicted missile to the host's, seconds (T08-067): about
/// 100 ms until it is gone.
pub const BLEND_TAU: f32 = 0.03;
/// How long the host's projectile flies on by itself on a client when no snapshot comes, seconds (T08-015).
pub const MAX_COAST: f32 = 0.15;
/// The host's missile older than this, seconds, is not matched with the shot before its own (T08-067).
const FALLBACK_MATCH_AGE: f32 = 0.3;
/// A predicted missile this close to the host's burst, metres, is the one that burst (T08-070).
pub const BURST_MATCH_RADIUS: f32 = 4.0;
/// How near the way it flew has to pass the burst, metres, and for how many seconds that is looked back (T08-194).
const BURST_PASS_RADIUS: f32 = 2.0;
const BURST_LOOK_BACK: f32 = 0.5;
/// A blend longer than this, metres, is not worth showing: the missile is just drawn where the host has it.
const MAX_BLEND: f32 = 12.0;

/// The value of `en_fProjectileLifeAfterTouch` that reads nothing.
/// The launch direction with its pitch dropped (`bp_bHorizontalProjectile`): the heading alone, level. A
/// launch straight up or down has no heading and goes along the default one.
fn level_direction(direction: Vec3) -> Vec3 {
    Vec3::new(direction.x, 0.0, direction.z)
        .try_normalize()
        .filter(|d| d.x.hypot(d.z) > 1.0e-4)
        .unwrap_or(Vec3::NEG_Z)
}

/// The fire sequence before `shot`, skipping `0` (which means none).
fn previous_shot(shot: u8) -> u8 {
    match shot.wrapping_sub(1) {
        0 => u8::MAX,
        s => s,
    }
}

pub(crate) fn probe_radius() -> f32 {
    PROBE_RADIUS
}

fn no_life_after_touch() -> f32 {
    -1.0
}

/// What a pierced prop is dealt, as a multiple of what breaks it.
const PIERCED_PROP_DAMAGE: f32 = 10.0;

enum StepOutcome {
    Fly,
    /// Flew on through what it touched, at the point (T09-328); the damage that destroys it, for a
    /// piercing projectile (T09-787), else the class's own.
    Through(TargetId, Vec3, Option<f32>),
    Explode(Option<TargetId>, Option<ProjectileContact>),
}

impl ProjectileClass {
    /// The piercing power at `fire_power`; under 1 it pierces nothing (T09-787).
    #[must_use]
    pub fn piercing_power(&self, fire_power: f32) -> f32 {
        if self.piercing.at_one > 0.0 {
            self.piercing.lerp(fire_power)
        } else {
            self.piercing.at_zero
        }
    }

    /// The damage that destroys `target` when this projectile, fired by `owner`, goes through it.
    fn pierces(&self, fire_power: f32, owner: TargetId, target: &dyn DamageTarget) -> Option<f32> {
        if self.piercing.at_zero < 1.0 || target.forces_piercing_to_explode() {
            return None;
        }
        let resilience = target.piercing_resilience(owner)?;
        (resilience < self.piercing_power(fire_power)).then_some(if target.is_puppet() {
            crate::entities::KILL_SENTINEL
        } else {
            // Enough for any armour of a prop's material, and no more push than that.
            (resilience + 1.0) * PIERCED_PROP_DAMAGE
        })
    }
}

/// A sim-safe world of flying projectiles (module docs): [`spawn`](Self::spawn) adds one from a
/// [`ProjectileSpawn`], [`step`](Self::step) advances every live one by `dt` and returns the
/// [`Explosion`]s that happened this step (impact or expiry) — applying them to the game's own
/// targets is the caller's job, through the free function [`apply_explosion`].
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProjectileWorld {
    next_id: u64,
    live: Vec<Projectile>,
    /// The player, as a homing candidate/target ([`Self::set_player`]).
    player: Option<SeekPoint>,
    /// Whether that player is dead ([`Self::set_player_alive`]).
    #[serde(skip)]
    player_down: bool,
    /// The other players of a team ([`Self::set_other_players`]).
    #[serde(skip)]
    others: Vec<SeekPoint>,
    /// The players' bodies a shot can meet on its way ([`Self::set_player_bodies`]).
    #[serde(skip)]
    bodies: Vec<ShotBody>,
    /// The projectiles that burst and were not yet taken ([`Self::take_bursts`]), for the presentation only; at
    /// most [`crate::combat_fx::MAX_QUEUED`], the oldest dropped.
    bursts: std::collections::VecDeque<ProjectileBurst>,
    /// How fast each of the last to burst was flying ([`Self::burst_velocity`]).
    #[serde(skip)]
    burst_velocities: std::collections::VecDeque<(ProjectileId, Vec3)>,
    /// The materials of the level's triangles ([`Self::set_surfaces`]).
    #[serde(default)]
    surfaces: SurfaceTable,
    /// The ends of the projectiles that carry something ([`Self::set_delivery`]), not yet taken.
    #[serde(default)]
    deliveries: Vec<(u64, Vec3)>,
    /// What flames flew through a puppet this step ([`Self::take_touches`]); not saved.
    #[serde(skip)]
    touches: Vec<Explosion>,
    /// The seat the next [`Self::spawn`] belongs to (T08-052).
    #[serde(default)]
    launch_slot: u8,
    /// The lag in ticks of the next [`Self::spawn`] (T08-066, [`Self::set_launch_lag`]).
    #[serde(skip)]
    launch_lag: u8,
    /// The fire sequence of the next [`Self::spawn`] (T08-067, [`Self::set_launch_shot`]).
    #[serde(skip)]
    launch_shot: u8,
    /// A co-op client's shot being made: its sequence and input tick; what is spawned meanwhile is a
    /// predicted missile ([`Self::set_launch_predicted`]).
    #[serde(skip)]
    launch_predicted: Option<(u8, u32)>,
}

impl ProjectileWorld {
    /// Say which fire sequence of its owner the next spawns carry (T08-067); `0` for none.
    pub fn set_launch_shot(&mut self, shot: u8) {
        self.launch_shot = shot;
    }

    /// Make what is spawned next a client's predicted missiles of shot `shot` made with input tick
    /// `tick` (T08-067), or ordinary ones with `None`.
    pub fn set_launch_predicted(&mut self, predicted: Option<(u8, u32)>) {
        self.launch_predicted = predicted;
    }

    /// The length of every list the world keeps, for a measurement of what only grows (T03-108).
    #[must_use]
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("projectiles", self.live.len()),
            ("projectile bursts", self.bursts.len()),
            ("projectile burst velocities", self.burst_velocities.len()),
            ("projectile deliveries", self.deliveries.len()),
            ("projectile touches", self.touches.len()),
            ("projectile other players", self.others.len()),
            ("projectile bodies", self.bodies.len()),
        ]
    }

    /// How many predicted missiles fly (T08-067).
    #[must_use]
    pub fn predicted_len(&self) -> usize {
        self.live.iter().filter(|p| p.predicted.is_some()).count()
    }

    /// The host's burst of a missile of `source` at `at` arrived as an event (T08-070): the predicted missile of that
    /// kind nearest to it, within [`BURST_MATCH_RADIUS`], ends at once, without a word (the burst is drawn from the
    /// host's event, so it never bursts twice). `true` when one ended.
    ///
    /// One that flew through the place of the burst comes first (T08-194): what it burst on here is not in its way, so by the
    /// time the host's word arrives it is as far behind that as it flies in the line's delay.
    pub fn end_predicted_at(&mut self, source: ProjectileSource, at: Vec3) -> bool {
        let found = self
            .live
            .iter()
            .enumerate()
            .filter(|(_, p)| p.predicted.is_some() && p.class.source == source)
            .filter_map(|(i, p)| {
                let flown = p.velocity * p.age.min(BURST_LOOK_BACK);
                let along = (p.position - at).dot(flown) / flown.length_squared().max(1e-6);
                let passed = (p.position - flown * along.clamp(0.0, 1.0) - at).length();
                let away = (p.position - at).length();
                let through = passed <= BURST_PASS_RADIUS;
                (through || away <= BURST_MATCH_RADIUS)
                    .then_some((i, (!through, if through { passed } else { away })))
            })
            .min_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        match found {
            Some((i, _)) => {
                self.live.remove(i);
                true
            }
            None => false,
        }
    }

    /// Fly the predicted missiles by `dt` (T08-067): straight, with gravity for what falls; one that meets
    /// the static `world`, or is older than [`PREDICTED_LIFE`], is gone without a word (the host's events
    /// draw the explosion). The host's own fly on until the next snapshot, [`MAX_COAST`] at most (T08-015),
    /// and their blends fade.
    pub fn step_predicted(&mut self, dt: f32, world: &dyn SpatialQuery, gravity: Vec3) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let fade = (-dt / BLEND_TAU).exp();
        self.live.retain_mut(|p| {
            if p.blend != Vec3::ZERO {
                p.blend *= fade;
                if p.blend.length_squared() < 1.0e-6 {
                    p.blend = Vec3::ZERO;
                }
            }
            // T08-015: the host's projectile goes on between two snapshots.
            let hosts = p.predicted.is_none();
            if hosts {
                if p.coasted >= MAX_COAST {
                    return true;
                }
                p.coasted += dt;
                if p.spin != Vec3::ZERO {
                    p.turned = (Quat::from_scaled_axis(p.spin * dt) * p.turned).normalize();
                }
            }
            p.age += dt;
            if !hosts && p.age >= PREDICTED_LIFE {
                return false;
            }
            // What lies still (a projectile that has come to rest) stays.
            if hosts && p.velocity == Vec3::ZERO {
                return true;
            }
            if p.class.falls_under_gravity {
                p.velocity += gravity * dt;
            }
            let delta = p.velocity * dt;
            if delta == Vec3::ZERO {
                return true;
            }
            let filter = QueryFilter {
                dynamics: false,
                front_only: true,
                ..QueryFilter::default()
            };
            let hit = meet(p, world, delta, &filter);
            if hit.is_some_and(|h| h.distance <= delta.length()) {
                // The host says what its own does there (a burst, a bounce): it waits at the wall.
                p.coasted = MAX_COAST;
                return hosts;
            }
            p.position += delta;
            true
        });
    }

    /// Say which seat launches what is spawned next (T08-052).
    pub fn set_launch_slot(&mut self, slot: u8) {
        self.launch_slot = slot;
    }

    /// Say how many host ticks behind the shooter's view is, for what is spawned next (T08-066):
    /// a missile of a remote seat meets the targets where that seat saw them, for the first
    /// [`LAG_FLIGHT_SECONDS`] of its flight ([`Self::step_lagged`]). `0` is the live world.
    pub fn set_launch_lag(&mut self, ticks: u8) {
        self.launch_lag = ticks;
    }

    /// An empty world.
    pub fn new() -> Self {
        Self {
            next_id: 0,
            live: Vec::new(),
            player: None,
            player_down: false,
            others: Vec::new(),
            bodies: Vec::new(),
            bursts: std::collections::VecDeque::new(),
            burst_velocities: std::collections::VecDeque::new(),
            surfaces: SurfaceTable::default(),
            deliveries: Vec::new(),
            touches: Vec::new(),
            launch_slot: 0,
            launch_lag: 0,
            launch_shot: 0,
            launch_predicted: None,
        }
    }

    /// Let `push(position, velocity, mass)` change the velocity of every live projectile whose
    /// flight keeps what is done to its body, when it answers `Some(new velocity)` (a force
    /// field's push, T09-395, T09-415). `mass` is the class's, 0 when unknown. The original sets a
    /// rocket's or a bolt's velocity once, at its launch, so a push stays; a homing one that
    /// steers at a target sets it again from its own course every step, so it is left out.
    /// Called before [`Self::step`].
    pub fn push_free(&mut self, push: impl Fn(Vec3, Vec3, f32) -> Option<Vec3>) {
        for p in &mut self.live {
            let steering = p.class.homing
                && p.homing_target.is_some()
                && (!p.target_missed || p.class.seek.more_times);
            if !steering && let Some(velocity) = push(p.position, p.velocity, p.class.mass) {
                p.velocity = velocity;
            }
        }
    }

    /// What the fluids do to every live projectile that falls under gravity, over `dt` (T07-067,
    /// [`crate::fluids`]): the lift against `gravity` by the density of its body's material, and
    /// the damping of its speed and spin. `soak(centre, radius)` says how its ball is in a fluid.
    /// One that flies by its own engine is not touched. Called before [`Self::step`].
    pub fn soak_falling(
        &mut self,
        soak: impl Fn(Vec3, f32) -> Option<crate::fluids::Soak>,
        gravity: Vec3,
        dt: f32,
    ) {
        for p in &mut self.live {
            if p.class.falls_under_gravity
                && let Some(water) = soak(p.position, p.ball)
            {
                let lift = crate::fluids::lift_in(water.density, water.ratio, p.class.body.density);
                let left = crate::fluids::damping_over(water.damping, dt);
                p.velocity = (p.velocity - gravity * (lift * dt)) * left;
                p.spin *= left;
            }
        }
    }

    /// The materials of the level's static triangles, for the bounces.
    pub fn set_surfaces(&mut self, surfaces: SurfaceTable) {
        self.surfaces = surfaces;
    }

    /// How many materials [`Self::set_surfaces`] gave.
    #[must_use]
    pub fn surface_count(&self) -> usize {
        self.surfaces.len()
    }

    /// Fly projectile `id` as a ball of `radius` metres instead of [`PROBE_RADIUS`] (T09-797: a
    /// spawner's carrying projectile, whose model says how big it is). Does nothing for one whose
    /// class has its hull (T09-814).
    pub fn set_ball(&mut self, id: ProjectileId, radius: f32) {
        let hull_less = |p: &&mut Projectile| p.class.shot_down.hull.radius <= 0.0;
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id).filter(hull_less) {
            p.ball = radius.max(0.01);
        }
    }

    /// Set `en_fProjectileLifeAfterTouch` of projectile `id` (module docs): seconds it lives after
    /// its first touch, negative for until its life time. Does nothing for a projectile that is gone.
    pub fn set_life_after_touch(&mut self, id: ProjectileId, seconds: f32) {
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id) {
            p.life_after_touch = seconds;
        }
    }

    /// Mark projectile `id` as carrying something (a spawner's spawnee): when it ends, in whatever
    /// way, [`Self::take_deliveries`] gives `token` back with the place it ended at.
    pub fn set_delivery(&mut self, id: ProjectileId, token: u64) {
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id) {
            p.delivery = Some(token);
        }
    }

    /// The tokens of the carrying projectiles that ended since the last call, with where each ended.
    pub fn take_deliveries(&mut self) -> Vec<(u64, Vec3)> {
        std::mem::take(&mut self.deliveries)
    }

    /// Every live projectile as the presentation sees it (its trail follows these).
    pub fn views(&self) -> impl Iterator<Item = ProjectileView> + '_ {
        self.live.iter().map(|p| ProjectileView {
            id: p.id,
            source: p.class.source,
            position: p.position + p.blend,
            velocity: p.velocity,
            fire_power: p.fire_power,
            facing: p.facing,
            age: p.age,
            homing: p.class.homing,
            turned: p.turned,
            touched_at: p.touched_at,
        })
    }

    /// How fast the projectile `id` was flying as it burst, metres a second: the pieces of its
    /// model take it (T09-829). Zero for one not known. **Stand-in:** it is
    /// the speed of its flight; what the original's contact leaves of it was not read.
    #[must_use]
    pub fn burst_velocity(&self, id: ProjectileId) -> Vec3 {
        self.burst_velocities
            .iter()
            .rev()
            .find(|(known, _)| *known == id)
            .map_or(Vec3::ZERO, |&(_, velocity)| velocity)
    }

    /// Remember how fast a projectile that burst on the co-op host was flying, and give the id to ask
    /// [`Self::burst_velocity`] with: the host's own id is not sent, and this world's are its predicted missiles'.
    pub(crate) fn note_replica_burst(&mut self, velocity: Vec3) -> ProjectileId {
        const FIRST: u64 = u64::MAX;
        const LAST: u64 = 1 << 63;
        let known = self.burst_velocities.iter().map(|(id, _)| id.0);
        let id = known
            .filter(|id| *id >= LAST)
            .min()
            .map_or(FIRST, |id| id - 1);
        if self.burst_velocities.len() >= crate::combat_fx::MAX_QUEUED {
            self.burst_velocities.pop_front();
        }
        self.burst_velocities
            .push_back((ProjectileId(id), velocity));
        ProjectileId(id)
    }

    /// The bursts since the last call, oldest first (presentation only: what to draw where a projectile ended).
    pub fn take_bursts(&mut self) -> Vec<ProjectileBurst> {
        std::mem::take(&mut self.bursts).into()
    }

    /// Note that `p` ended against `contact` (`None`: in the open).
    fn note_burst(&mut self, p: &Projectile, position: Vec3, contact: Option<ProjectileContact>) {
        if let Some(token) = p.delivery {
            self.deliveries.push((token, position));
        }
        if self.bursts.len() >= crate::combat_fx::MAX_QUEUED {
            self.bursts.pop_front();
        }
        if self.burst_velocities.len() >= crate::combat_fx::MAX_QUEUED {
            self.burst_velocities.pop_front();
        }
        self.burst_velocities.push_back((p.id, p.velocity));
        self.bursts.push_back(ProjectileBurst {
            id: p.id,
            source: p.class.source,
            fire_power: p.fire_power,
            position,
            direction: p.velocity.try_normalize().unwrap_or(Vec3::NEG_Z),
            contact,
        });
    }

    /// Tell the world where the player is and how it moves (call once per tick before
    /// [`Self::step`]). The player is not a [`DamageTarget`], but a homing projectile fired by a
    /// puppet has to find it, and a homing projectile fired by the player must not pick it.
    pub fn set_player(&mut self, player: Option<SeekPoint>) {
        self.player = player;
    }

    /// Say whether [`Self::set_player`]'s player lives: a dead one is nobody's homing target
    /// (T09-880). He lives until told otherwise.
    pub fn set_player_alive(&mut self, alive: bool) {
        self.player_down = !alive;
    }

    /// The flying projectiles as bytes, for a co-op replica (T08-036).
    #[must_use]
    pub(crate) fn replicate(&self) -> Vec<u8> {
        let live: Vec<Projectile> = self.live.iter().map(Projectile::for_replica).collect();
        rmp_serde::to_vec(&live).unwrap_or_default()
    }

    /// As [`Self::replicate`], only the projectiles within `radius` metres of any of `centres`
    /// (a partial co-op snapshot, T08-056).
    #[must_use]
    pub(crate) fn replicate_near(&self, centres: &[Vec3], radius: f32) -> Vec<u8> {
        let r2 = radius * radius;
        let near: Vec<Projectile> = self
            .live
            .iter()
            .filter(|p| {
                centres
                    .iter()
                    .any(|c| (*c - p.position).length_squared() <= r2)
            })
            .map(Projectile::for_replica)
            .collect();
        rmp_serde::to_vec(&near).unwrap_or_default()
    }

    /// Replaces the flying projectiles with what [`Self::replicate`] gave; `false` (and nothing
    /// changed) when the bytes are not that. On the client of seat `local` that has had its inputs up to tick
    /// `acked` confirmed (T08-067): the host's missiles of that seat replace the predicted ones of the same
    /// fire sequence (one for one, the one before when none is exact), the blend of the jump fades, and a
    /// predicted missile the host did not make within [`PREDICTED_GRACE_TICKS`] of its shot is dropped.
    /// What is left of them stays. `local: None` is the plain replace.
    pub(crate) fn apply_replicated_for(
        &mut self,
        bytes: &[u8],
        local: Option<u8>,
        acked: u32,
    ) -> bool {
        if !crate::play::coop_replication::free_of_nan(bytes) {
            return false;
        }
        let Ok(mut live) = rmp_serde::from_slice::<Vec<Projectile>>(bytes) else {
            return false;
        };
        live.retain(|p| p.position.is_finite() && p.velocity.is_finite() && p.facing.is_finite());
        self.next_id = self.next_id.max(
            live.iter()
                .map(|p| p.id.0.saturating_add(1))
                .max()
                .unwrap_or(0),
        );
        let mut predicted: Vec<Projectile> = Vec::new();
        let mut old = std::mem::take(&mut self.live);
        if let Some(local) = local {
            // The same projectile in the new list: drawn where it was drawn, the difference fades (T08-015: it
            // flew on by itself since the last snapshot).
            for p in &mut live {
                if let Some(o) = old.iter().find(|o| o.id == p.id && o.predicted.is_none()) {
                    let jump = o.position + o.blend - p.position;
                    if jump.length() <= MAX_BLEND {
                        p.blend = jump;
                    }
                }
            }
            old.retain_mut(|o| {
                if o.predicted.is_some() {
                    predicted.push(o.clone());
                    false
                } else {
                    true
                }
            });
            let mine: Vec<usize> = (0..live.len())
                .filter(|i| live[*i].shooter == local && live[*i].shot != 0)
                .collect();
            // Exact sequence first, then the one before (the host fired a tick later than the client).
            let mut matched = vec![false; live.len()];
            for exact in [true, false] {
                for &i in &mine {
                    let want = if exact {
                        live[i].shot
                    } else {
                        previous_shot(live[i].shot)
                    };
                    if matched[i] || (!exact && live[i].age > FALLBACK_MATCH_AGE) {
                        continue;
                    }
                    if let Some(at) = predicted.iter().position(|q| q.shot == want) {
                        matched[i] = true;
                        let q = predicted.remove(at);
                        let jump = q.position + q.blend - live[i].position;
                        if jump.length() <= MAX_BLEND {
                            live[i].blend = jump;
                        }
                    }
                }
            }
            predicted.retain(|q| {
                q.predicted.is_some_and(|m| {
                    acked == 0 || m.fired_tick.saturating_add(PREDICTED_GRACE_TICKS) > acked
                })
            });
        }
        self.live = live;
        self.live.append(&mut predicted);
        true
    }

    /// The other living players of a team as homing targets of puppets' shots (T08-041), each with
    /// an id of its own; a shot's search weighs them beside [`Self::set_player`]'s (T09-880).
    pub fn set_other_players(&mut self, others: Vec<SeekPoint>) {
        self.others = others;
    }

    /// The living players, for the shots that would otherwise pass them within one step.
    pub(crate) fn set_player_bodies(&mut self, bodies: Vec<ShotBody>) {
        self.bodies = bodies;
    }

    /// The living players, as homing targets.
    fn seek_players(&self) -> Vec<SeekPoint> {
        self.player
            .iter()
            .filter(|_| !self.player_down)
            .chain(&self.others)
            .copied()
            .collect()
    }

    /// Whether `owner`'s shots are on the players' side: a player's own, or those of a puppet that is
    /// not evil. The original keeps the side with the shot; here a shooter that is gone counts
    /// as evil (**stand-in**).
    fn on_players_side(&self, owner: TargetId, targets: &[&dyn DamageTarget]) -> bool {
        self.player.is_some_and(|pl| pl.id == owner)
            || targets
                .iter()
                .any(|t| t.target_id() == owner && !t.is_enemy_of_player())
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

    /// The factor `id`'s damage was launched with (the shooter's serious damage), for the tests.
    #[cfg(test)]
    pub(crate) fn damage_multiplier_of(&self, id: ProjectileId) -> Option<f32> {
        self.live
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.damage_multiplier)
    }

    /// `id`'s current velocity, or `None` once it has exploded (or never existed).
    pub fn velocity(&self, id: ProjectileId) -> Option<Vec3> {
        self.live.iter().find(|p| p.id == id).map(|p| p.velocity)
    }

    /// The target `id` is homing on right now (found by its own search or given at spawn), or
    /// `None` (not homing, nothing found yet, or it exploded).
    pub fn homing_target(&self, id: ProjectileId) -> Option<TargetId> {
        self.live
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.homing_target)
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
        self.next_id = self.next_id.wrapping_add(1);
        let speed = event.launch_velocity.unwrap_or(event.class.flying_speed);
        let direction = event.direction.try_normalize().unwrap_or(Vec3::ZERO);
        let direction = if event.class.horizontal_launch {
            level_direction(direction)
        } else {
            direction
        };
        let mut velocity = direction * speed;
        if event.class.add_shooter_velocity {
            velocity += event.shooter_velocity;
        }
        self.live.push(Projectile {
            id,
            class: event.class,
            position: event.position,
            velocity,
            facing: direction.try_normalize().unwrap_or(Vec3::NEG_Z),
            owner: event.owner,
            shooter: self.launch_slot,
            lag_ticks: self.launch_lag,
            fire_power: event.fire_power.clamp(0.0, 1.0),
            damage_multiplier: event.damage_multiplier,
            age: 0.0,
            bounces_left: event.max_bounces,
            homing_target: event.homing_target,
            target_missed: false,
            looking_toward: false,
            last_seek_age: 0.0,
            launch_speed: speed,
            moved_checkpoint: Some((event.position, 0.0)),
            spin: Vec3::ZERO,
            turned: Quat::IDENTITY,
            touched_at: None,
            ball: match event
                .class
                .shot_down
                .hull
                .at(event.fire_power.clamp(0.0, 1.0))
            {
                hull if hull.radius > 0.0 => hull.radius,
                _ => PROBE_RADIUS,
            },
            life_after_touch: no_life_after_touch(),
            explode_at: None,
            hit_at_once: false,
            hit_at_once_on: None,
            delivery: None,
            pierced: Vec::new(),
            launcher_mount: None,
            shot: self.launch_predicted.map_or(self.launch_shot, |(s, _)| s),
            predicted: self
                .launch_predicted
                .map(|(_, fired_tick)| Predicted { fired_tick }),
            blend: Vec3::ZERO,
            coasted: 0.0,
            health: event.class.shot_down.health,
        });
        id
    }

    /// The projectiles a shot of `shooter` can shoot out of the air, all but its own (T09-785);
    /// hand them back to [`Self::wound`] after the shot.
    #[must_use]
    pub fn shootable(&self, shooter: TargetId) -> Vec<Missile> {
        self.live
            .iter()
            .filter(|p| p.health > 0.0 && p.owner != shooter && !p.hit_at_once)
            .map(|p| Missile {
                id: p.id,
                at: p.position,
                radius: p.class.shot_down.radius,
                dealt: 0.0,
            })
            .collect()
    }

    /// The solid projectiles in flight, hit points or none, each with who fired it: those the
    /// player's auto-aim may choose when their owner is an enemy (T09-240, `IsAimable`).
    #[must_use]
    pub fn solid_in_flight(&self) -> Vec<(Missile, TargetId)> {
        self.live
            .iter()
            .filter(|p| p.class.shot_down.radius > 0.0 && !p.hit_at_once)
            .map(|p| {
                let missile = Missile {
                    id: p.id,
                    at: p.position,
                    radius: p.class.shot_down.radius,
                    dealt: 0.0,
                };
                (missile, p.owner)
            })
            .collect()
    }

    /// Take what `missiles` were dealt from the projectiles' hit points: one that has none left
    /// bursts where it is on its next step.
    pub fn wound(&mut self, missiles: &[Missile]) {
        for m in missiles.iter().filter(|m| m.dealt > 0.0) {
            if let Some(p) = self.live.iter_mut().find(|p| p.id == m.id) {
                p.health -= m.dealt;
                p.hit_at_once |= p.health <= 0.0;
            }
        }
    }

    /// Say that the owner of projectile `id` sits on `mount`: for the launcher-ignore period the shot passes it as it
    /// passes the owner (T09-871; the blast it makes afterwards does not spare it).
    pub fn set_launcher_mount(&mut self, id: ProjectileId, mount: TargetId) {
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id) {
            p.launcher_mount = Some(mount);
        }
    }

    /// Tell projectile `id` it hit something at the moment it was made (`docs/re/projectile-launch.md` section 2.3,
    /// a muzzle behind a wall): it explodes on its next step at its start, without moving, even inside its
    /// `bp_fDontExplodePeriod`. A piercing one is not told of a puppet ([`Self::pierces_at_all`]).
    pub fn hit_at_once(&mut self, id: ProjectileId) {
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id) {
            p.hit_at_once = true;
        }
    }

    /// Whether projectile `id` has a piercing power (the cannon ball).
    #[must_use]
    pub fn pierces_at_all(&self, id: ProjectileId) -> bool {
        self.live
            .iter()
            .any(|p| p.id == id && p.class.piercing_power(p.fire_power) >= 1.0)
    }

    /// [`hit_at_once`](Self::hit_at_once) with what it hit: that takes the direct damage too.
    pub fn hit_at_once_on(&mut self, id: ProjectileId, struck: TargetId) {
        if let Some(p) = self.live.iter_mut().find(|p| p.id == id) {
            p.hit_at_once = true;
            p.hit_at_once_on = Some(struck);
        }
    }

    /// Projectile `id` was made with its muzzle behind `met`: it has hit that already. A piercing
    /// one is not ended by a puppet: it flies on and meets it.
    pub(crate) fn hit_from_the_start(
        &mut self,
        id: ProjectileId,
        met: &ss2_physics::query::Hit,
        targets: &[&mut dyn DamageTarget],
    ) {
        match targets.iter().find(|t| self::met(&***t, met)) {
            Some(t) if t.is_puppet() && self.pierces_at_all(id) => {}
            Some(t) => self.hit_at_once_on(id, t.target_id()),
            None => self.hit_at_once(id),
        }
    }

    /// `AcquireSeekTarget`: the best candidate of `candidates` for `p`, or `None`.
    ///
    /// A candidate counts when its direction from the projectile lies inside the seeking cone
    /// around the current flight direction, it is no farther than `seek.max_distance`, and it is
    /// not inside either of the two circles the projectile could turn on at its current speed and
    /// turn rate (a target that tight cannot be reached). Its score is
    /// `distance_score * ratio + (1 - ratio) * angle_score`, with the angle score 0 at the cone's
    /// edge and 1 dead ahead, and the distance score 1 at the projectile and 0 at the maximum
    /// distance; the highest score above zero wins, the first one on a tie.
    fn acquire(p: &Projectile, candidates: &[SeekPoint]) -> Option<TargetId> {
        let speed = p.velocity.length();
        let forward = p.velocity.try_normalize().unwrap_or(Vec3::ZERO);
        let seek = p.class.seek;
        let cone_cos = seek.cone_deg.to_radians().cos();
        let turn_rate = p.class.seeking_angular_velocity_deg.to_radians();
        let turn_radius = if turn_rate > 0.0 {
            speed / turn_rate
        } else {
            0.0
        };
        // The two turning circles lie sideways of the flight direction (the projectile's own
        // right axis; for a straight-up or straight-down flight any horizontal axis will do).
        let right = forward.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        let mut best: Option<(f32, TargetId)> = None;
        for c in candidates {
            let to = c.position - p.position;
            let distance = to.length();
            let cos = if distance > 0.0 {
                to.dot(forward) / distance
            } else {
                1.0
            };
            if cos < cone_cos || distance > seek.max_distance {
                continue;
            }
            if (p.position - right * turn_radius - c.position).length() < turn_radius
                || (p.position + right * turn_radius - c.position).length() < turn_radius
            {
                continue;
            }
            let angle_score = if cos > cone_cos {
                ((cos - cone_cos) / (1.0 - cone_cos)).min(1.0)
            } else {
                0.0
            };
            let distance_score = if distance > 0.0 {
                if distance < seek.max_distance {
                    (seek.max_distance - distance) / seek.max_distance
                } else {
                    0.0
                }
            } else {
                1.0
            };
            let score = distance_score * seek.ang_vs_dist_ratio
                + (1.0 - seek.ang_vs_dist_ratio) * angle_score;
            if score > best.map_or(0.0, |b| b.0) {
                best = Some((score, c.id));
            }
        }
        best.map(|b| b.1)
    }

    /// `CBaseProjectileEntity::OnStep`, the homing half: keep, find or lose a target and turn the
    /// velocity (speed unchanged) towards it by at most `dt * turn rate * ((1 - ratio) * fire
    /// power + ratio)`. Does nothing for a class that does not home. `hunted` is the living players
    /// for a shot of their enemies, `None` for one of their own side.
    fn resolve_homing(
        p: &mut Projectile,
        dt: f32,
        targets: &[&dyn DamageTarget],
        hunted: Option<&[SeekPoint]>,
    ) {
        if !p.class.homing {
            return;
        }
        let point = |t: &&dyn DamageTarget| SeekPoint {
            id: t.target_id(),
            position: t.aim_point(),
            velocity: t.velocity(),
        };
        let players = hunted.unwrap_or_default();
        let lookup = |id: TargetId| -> Option<SeekPoint> {
            targets
                .iter()
                .find(|t| t.target_id() == id)
                .map(point)
                .or_else(|| players.iter().find(|pl| pl.id == id).copied())
        };
        // A target that is gone (the dead are neither in `targets` nor in `players`) is a missed one.
        let mut target = p.homing_target.and_then(lookup);
        if p.homing_target.is_some() && target.is_none() {
            p.target_missed = true;
        }
        if p.target_missed && !p.class.seek.more_times {
            return;
        }
        if target.is_none() {
            if p.age - p.last_seek_age < p.class.seek.frequency {
                return;
            }
            p.last_seek_age = p.age;
            // T09-880: a shot looks for every living character its shooter's side can be hostile to:
            // one of the players' side for evil puppets, an evil puppet's for the players and
            // whoever stands with them.
            let hostile = |t: &&&dyn DamageTarget| {
                t.target_id() != p.owner
                    && if hunted.is_some() {
                        t.is_enemy_of_evil()
                    } else {
                        t.is_enemy_of_player()
                    }
            };
            let candidates: Vec<SeekPoint> = players
                .iter()
                .copied()
                .chain(targets.iter().filter(hostile).map(point))
                .collect();
            let Some(found) = Self::acquire(p, &candidates) else {
                return;
            };
            p.homing_target = Some(found);
            target = candidates.into_iter().find(|c| c.id == found);
        }
        let Some(target) = target else {
            return;
        };
        let speed = p.velocity.length();
        if speed <= 1e-4 {
            return;
        }
        let forward = p.velocity / speed;
        // Aim ahead of a moving target by the time the projectile needs to get there, scaled by
        // `bp_fSeekPredictionRatio`.
        let lead = target.velocity * ((target.position - p.position).length() / speed);
        let aim = target.position + lead * p.class.seek.prediction_ratio;
        let to_aim = aim - p.position;
        if to_aim.length() < p.class.stop_seeking_distance {
            p.target_missed = true;
            return;
        }
        let Some(wanted) = to_aim.try_normalize() else {
            return;
        };
        let dot = wanted.dot(forward);
        if dot >= 0.0 {
            p.looking_toward = true;
        } else if p.looking_toward {
            p.target_missed = true;
            return;
        }
        let ratio = p.class.min_power_seeking_ratio;
        let turn = p.class.seeking_angular_velocity_deg.to_radians()
            * dt
            * ((1.0 - ratio) * p.fire_power + ratio);
        p.velocity = if dot <= turn.cos() {
            // Further off than one step can turn: rotate towards the aim by exactly one step.
            let axis = wanted
                .cross(forward)
                .try_normalize()
                .unwrap_or_else(|| forward.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X));
            Quat::from_axis_angle(axis, -turn) * forward * speed
        } else {
            wanted * speed
        };
    }

    /// The first thing the projectile meets on its way of `delta`, looking through the puppets a
    /// flame has already flown through (T09-328: none is hit twice).
    fn sweep_past_pierced(
        p: &Projectile,
        world: &dyn SpatialQuery,
        delta: Vec3,
        mut exclude: Option<ColliderId>,
        targets: &[&dyn DamageTarget],
    ) -> Option<ss2_physics::query::Hit> {
        let mut skipped: Vec<ColliderId> = targets
            .iter()
            .filter(|t| p.pierced.contains(&t.target_id()))
            .map(|t| t.collider_id())
            .collect();
        // What was left out to begin with (the launcher) stays left out, and what it rides, in the same period.
        skipped.extend(exclude);
        if p.age <= p.class.ignore_launcher_period
            && let Some(mount) = p.launcher_mount
        {
            skipped.extend(
                targets
                    .iter()
                    .filter(|t| t.target_id() == mount)
                    .map(|t| t.collider_id()),
            );
        }
        let mut passed: Vec<ColliderId> = Vec::new();
        for _ in 0..=skipped.len() {
            let filter = ignore_collider(exclude);
            let found = meet(p, world, delta, &filter);
            match found {
                Some(h) if h.collider.is_some_and(|c| skipped.contains(&c)) => {
                    let c = h.collider?;
                    if passed.contains(&c) {
                        break;
                    }
                    passed.push(c);
                    exclude = Some(c);
                }
                other => return other,
            }
        }
        // The body is in more than one of them at once and a cast leaves out only one: the level
        // still stops it (**stand-in**: a further mover is met once it is out of one of them).
        let level = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        meet(p, world, delta, &level)
    }

    /// The rest of a step of a projectile that went through what it met: up to the next thing in
    /// its way, which the next step meets. A wall right behind an enemy still stops it.
    fn fly_on(
        p: &mut Projectile,
        world: &dyn SpatialQuery,
        delta: Vec3,
        exclude: Option<ColliderId>,
        targets: &[&dyn DamageTarget],
    ) {
        let way = delta.length();
        let next = Self::sweep_past_pierced(p, world, delta, exclude, targets)
            .filter(|h| h.distance <= way);
        // A little short of it, so that the next sweep starts outside.
        let share = next.map_or(1.0, |h| ((h.distance - PROBE_RADIUS) / way).clamp(0.0, 1.0));
        p.position += delta * share;
    }

    /// Whether the homing shot `p` has hardly moved since its checkpoint, looked at once the
    /// check's period is over; a shot that has moved gets a new checkpoint.
    fn stuck(p: &mut Projectile) -> bool {
        let seek = p.class.seek;
        let Some((from, since)) = p.moved_checkpoint else {
            p.moved_checkpoint = Some((p.position, p.age));
            return false;
        };
        if p.age - since <= seek.moved_period {
            return false;
        }
        if p.position.distance(from) < seek.moved_ratio * seek.moved_period * p.launch_speed {
            return true;
        }
        p.moved_checkpoint = Some((p.position, p.age));
        false
    }

    fn step_one(
        p: &mut Projectile,
        dt: f32,
        world: &dyn SpatialQuery,
        gravity: Vec3,
        targets: &[&dyn DamageTarget],
        hunted: Option<&[SeekPoint]>,
        surfaces: &SurfaceTable,
    ) -> StepOutcome {
        p.age += dt;
        if p.hit_at_once {
            return StepOutcome::Explode(p.hit_at_once_on, None);
        }
        if p.class.homing && Self::stuck(p) {
            return StepOutcome::Explode(None, None);
        }
        if p.spin != Vec3::ZERO {
            p.turned = (Quat::from_scaled_axis(p.spin * dt) * p.turned).normalize();
        }
        Self::resolve_homing(p, dt, targets, hunted);
        if p.class.falls_under_gravity {
            p.velocity += gravity * dt;
        }
        let delta = p.velocity * dt;
        // `bp_fDontExplodePeriod` only holds the *explosion* back: the body still collides, so a
        // grenade thrown into a wall in its first second and a half bounces off it.
        let too_young_to_explode = p.age < p.class.dont_explode_period;
        let exclude = (p.age <= p.class.ignore_launcher_period)
            .then(|| targets.iter().find(|t| t.target_id() == p.owner))
            .flatten()
            .map(|t| t.collider_id());
        let hit = if delta == Vec3::ZERO {
            None
        } else {
            Self::sweep_past_pierced(p, world, delta, exclude, targets)
        };
        if let Some(h) = hit
            && h.distance <= delta.length()
        {
            let touched_target = targets.iter().find(|t| met(**t, &h));
            let touched = touched_target.map(|t| t.target_id());
            // T09-328: a flame flies on through a puppet it touches (once each), unless the
            // puppet's model makes piercing shots burst on it.
            if p.class.damage_type == DamageType::Heat
                && h.collider.is_some()
                && let Some(target) = touched_target
                && target.is_puppet()
                && !target.forces_piercing_to_explode()
            {
                let id = target.target_id();
                p.pierced.push(id);
                Self::fly_on(p, world, delta, exclude, targets);
                return StepOutcome::Through(id, h.point, None);
            }
            // T09-787: a cannon ball destroys what has less left than its power, and flies on.
            if let Some(target) = touched_target
                && !p.pierced.contains(&target.target_id())
                && let Some(deadly) = p.class.pierces(p.fire_power, p.owner, *target)
            {
                let id = target.target_id();
                p.pierced.push(id);
                if h.collider.is_some() {
                    Self::fly_on(p, world, delta, exclude, targets);
                } else {
                    // Breakable scenery is part of the static world until its damage is dealt.
                    p.position += delta * (h.distance / delta.length()).clamp(0.0, 1.0);
                }
                return StepOutcome::Through(id, h.point, Some(deadly));
            }
            // Where the body's origin is when it touches, whatever shape it has.
            p.position += delta * (h.distance / delta.length()).clamp(0.0, 1.0);
            let counts_down = p.life_after_touch >= 0.0;
            if counts_down && p.explode_at.is_none() {
                p.explode_at = Some(p.age + p.life_after_touch);
            }
            // A prop or scenery that breaks is no puppet: a grenade bounces off it (T09-944).
            let on_puppet =
                p.class.explodes_on_puppets && touched_target.is_some_and(|t| t.is_puppet());
            let bursts = !counts_down
                && (p.class.explodes_on_first_touch || on_puppet || p.bounces_left == 0);
            // The period holds back a burst on the level, never one on a puppet.
            if bursts && (!too_young_to_explode || (on_puppet && !counts_down)) {
                let contact = ProjectileContact {
                    point: h.point,
                    normal: h.normal,
                    material: h.material,
                    collider: h.collider,
                };
                return StepOutcome::Explode(touched, Some(contact));
            }
            p.bounces_left = p.bounces_left.saturating_sub(1);
            let (mu, bounce) = surfaces.for_body(p.class.body).between(h.material);
            let pull = if p.class.falls_under_gravity {
                gravity.length()
            } else {
                0.0
            };
            let over = bounce_over(pull, bounce) * dt;
            let (velocity, spin, bounced) =
                contact((p.velocity, p.spin), p.ball, h.normal, mu, bounce, over);
            p.velocity = velocity;
            p.spin = spin;
            p.touched_at.get_or_insert(p.age);
            if !bounced {
                // Sliding: the rest of this step runs along the surface.
                p.position += h.normal * SLIDE_GAP;
                let left = 1.0 - (h.distance / delta.length()).clamp(0.0, 1.0);
                let rest = velocity * (dt * left);
                if meet(p, world, rest, &QueryFilter::default()).is_none() {
                    p.position += rest;
                }
            }
        } else {
            p.position += delta;
        }
        // Checked whether or not this step bounced: a projectile resting/chattering against the
        // world (a slow grenade settling on a floor, say) would otherwise never reach this check,
        // since every step would take the touch/bounce branch above and `return` before it.
        if p.age >= p.class.life_time || p.explode_at.is_some_and(|at| p.age >= at) {
            return StepOutcome::Explode(None, None);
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
        self.step_lagged(dt, world, gravity, targets, &|_| QueryWorld::new(), &|_| {
            None
        })
    }

    /// [`Self::step`], where a projectile launched with a lag ([`Self::set_launch_lag`]) meets
    /// the targets where `past(lag)` has them (that many ticks ago) instead of the live ones, while
    /// it is younger than [`LAG_FLIGHT_SECONDS`]; the static world is always `world`'s, and what
    /// else moves (a door, a lift) is met where it is now: in `rest` of the targets' colliders, the
    /// world of all others (T08-195). Colliders of targets that no longer exist are left out (a dead
    /// puppet is not hit). The explosion and its damage are the live ones, as ever (T08-066).
    pub fn step_lagged(
        &mut self,
        dt: f32,
        world: &dyn SpatialQuery,
        gravity: Vec3,
        targets: &[&dyn DamageTarget],
        rest: &dyn Fn(&BTreeSet<ColliderId>) -> QueryWorld,
        past: &dyn Fn(u8) -> Option<Vec<DynamicCollider>>,
    ) -> Vec<Explosion> {
        let mut explosions = Vec::new();
        let others = std::cell::OnceCell::new();
        let mut views: Vec<(u8, Option<crate::projectile_lag::LagView<'_>>)> = Vec::new();
        let players = self.seek_players();
        let mut i = 0;
        while i < self.live.len() {
            let lag = self.live[i].lag_ticks;
            let lagged = lag > 0 && self.live[i].age < LAG_FLIGHT_SECONDS;
            if lagged && !views.iter().any(|(l, _)| *l == lag) {
                let view = past(lag).map(|mut then| {
                    let ids: BTreeSet<_> = targets.iter().map(|t| t.collider_id()).collect();
                    then.retain(|c| ids.contains(&c.id));
                    let mut bodies = QueryWorld::new();
                    bodies.set_dynamic(then);
                    let others = others.get_or_init(|| rest(&ids));
                    crate::projectile_lag::LagView::new(world, bodies, others)
                });
                views.push((lag, view));
            }
            let flight_world: &dyn SpatialQuery =
                match views.iter().find(|(l, _)| lagged && *l == lag) {
                    Some((_, Some(view))) => view,
                    _ => world,
                };
            let hunted = (self.live[i].class.homing
                && !self.on_players_side(self.live[i].owner, targets))
            .then_some(players.as_slice());
            let from = self.live[i].position;
            let outcome = Self::step_one(
                &mut self.live[i],
                dt,
                flight_world,
                gravity,
                targets,
                hunted,
                &self.surfaces,
            );
            // T09-855: a shot that passed a player's body on this way ends at him, not behind.
            let outcome = match self.met_on_the_way(i, from, world) {
                Some((at, slot))
                    if matches!(outcome, StepOutcome::Fly | StepOutcome::Explode(..)) =>
                {
                    self.live[i].position = at;
                    let p = &self.live[i];
                    if p.owner == crate::play::PLAYER_TARGET && p.shooter == slot {
                        // T09-944: his own, which bursts as on anything else.
                        explosions.push(self.burst(i, Some(crate::play::PLAYER_TARGET), None));
                        continue;
                    }
                    i += 1;
                    continue;
                }
                _ => outcome,
            };
            match outcome {
                StepOutcome::Fly => i += 1,
                StepOutcome::Through(target, at, deadly) => {
                    let p = &self.live[i];
                    // The direct damage alone: it goes on, and bursts only at its end.
                    self.touches.push(Explosion {
                        push: p.class.push.map(|push| Push { range: 0.0, ..push }),
                        position: at,
                        owner: p.owner,
                        direct_hit: Some(DirectHit { target }),
                        direct_damage: deadly.unwrap_or(
                            p.class.direct_damage.lerp(p.fire_power) * p.damage_multiplier,
                        ),
                        area_damage: 0.0,
                        damage_hotspot: 0.0,
                        damage_falloff: 0.0,
                        damage_type: p.class.damage_type,
                        range_damage_owner_multiplier: p.class.range_damage_owner_multiplier,
                        direct_damage_owner_multiplier: p.class.direct_damage_owner_multiplier,
                        shooter: p.shooter,
                    });
                    i += 1;
                }
                StepOutcome::Explode(direct_hit, contact) => {
                    explosions.push(self.burst(i, direct_hit, contact));
                    // `swap_remove` moved the last element into `i`; re-examine it next iteration
                    // without incrementing (it has not been stepped yet this tick if it was not
                    // `i` itself).
                }
            }
        }
        self.meet_each_other(dt, &mut explosions);
        explosions
    }

    /// Where on its way from `from` to where it is now projectile `i` first touches a player's body
    /// it can hit, when no wall is between, and the player's seat. It is left there for the
    /// session to end it on him ([`Self::detonate_on`]), unless it is his own.
    fn met_on_the_way(&self, i: usize, from: Vec3, world: &dyn SpatialQuery) -> Option<(Vec3, u8)> {
        let p = &self.live[i];
        let way = p.position - from;
        let by_player = p.owner == crate::play::PLAYER_TARGET;
        let along = self.bodies.iter().filter_map(|body| {
            if by_player && !p.can_end_on_seat(body.slot, body.friends_too) {
                return None;
            }
            // A little deep, so that it still touches when the session looks.
            let off = |t: f32| off_player(p, from + way * t, &body.hull) + 1e-3;
            let met = first_touch(off, way.length())?;
            let at = from + way * met;
            touches_player(p, at, &body.hull, world).then_some((met, (at, body.slot)))
        });
        // Of two in line he stands first whom it meets first.
        along.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, at)| at)
    }

    /// Take projectile `i` away as it bursts where it is.
    fn burst(
        &mut self,
        i: usize,
        direct_hit: Option<TargetId>,
        contact: Option<ProjectileContact>,
    ) -> Explosion {
        let p = self.live.swap_remove(i);
        self.note_burst(&p, p.position, contact);
        Explosion {
            push: p.class.push,
            position: p.position,
            owner: p.owner,
            direct_hit: direct_hit.map(|target| DirectHit { target }),
            direct_damage: p.class.direct_damage.lerp(p.fire_power) * p.damage_multiplier,
            area_damage: p.class.area_damage.lerp(p.fire_power) * p.damage_multiplier,
            damage_hotspot: p.class.damage_hotspot.lerp(p.fire_power),
            damage_falloff: p.class.damage_falloff.lerp(p.fire_power),
            damage_type: p.class.damage_type,
            range_damage_owner_multiplier: p.class.range_damage_owner_multiplier,
            direct_damage_owner_multiplier: p.class.direct_damage_owner_multiplier,
            shooter: p.shooter,
        }
    }

    /// The solid projectiles that flew into each other this step (T09-786). In the original's table of
    /// collision categories a solid projectile meets a solid one (and the bullets that are bodies); a magic one
    /// meets no projectile. A piercing one destroys what it meets and flies on, and two piercing ones burst both;
    /// otherwise each takes it as a touch: it bursts if it bursts on its first touch, or starts its countdown.
    /// Spawners' carriers pass each other for their first [`CARRIERS_PASS_SECONDS`].
    ///
    /// **Stand-ins:** the bodies are their balls on straight paths over the step; only two that come nearer
    /// meet (a volley that starts in one place and spreads does not); one that does not burst is not bounced
    /// off the other.
    fn meet_each_other(&mut self, dt: f32, explosions: &mut Vec<Explosion>) {
        let solid = |p: &Projectile| p.class.shot_down.radius > 0.0 && !p.hit_at_once;
        let mut burst = Vec::new();
        for i in 0..self.live.len() {
            for j in i + 1..self.live.len() {
                let (a, b) = (&self.live[i], &self.live[j]);
                if !solid(a) || !solid(b) {
                    continue;
                }
                let carried = |p: &Projectile| p.delivery.is_some();
                if carried(a) && carried(b) && a.age.min(b.age) < CARRIERS_PASS_SECONDS {
                    continue;
                }
                // Where one is from the other at the step's start, and how that changes over it.
                let way = a.velocity - b.velocity;
                let was = a.position - b.position - way * dt;
                let reach = a.class.shot_down.radius + b.class.shot_down.radius;
                if way.length_squared() <= 0.0 || was.dot(way) >= 0.0 {
                    continue;
                }
                let nearest = (-was.dot(way) / way.length_squared()).clamp(0.0, dt);
                if (was + way * nearest).length_squared() > reach * reach {
                    continue;
                }
                let pierces = |p: &Projectile| p.class.piercing_power(p.fire_power) >= 1.0;
                let (pa, pb) = (pierces(a), pierces(b));
                for (at, me, other) in [(i, pa, pb), (j, pb, pa)] {
                    let p = &mut self.live[at];
                    if me && !other {
                        continue;
                    }
                    if !other {
                        if p.life_after_touch >= 0.0 {
                            p.explode_at.get_or_insert(p.age + p.life_after_touch);
                            continue;
                        }
                        if !p.class.explodes_on_first_touch || p.age < p.class.dont_explode_period {
                            continue;
                        }
                    }
                    burst.push(at);
                }
            }
        }
        burst.sort_unstable();
        burst.dedup();
        for i in burst.into_iter().rev() {
            explosions.push(self.burst(i, None, None));
        }
    }

    /// The touches of puppets a flame flew on through since the last call (T09-328), each as the
    /// [`Explosion`] that applies its direct damage alone: no burst, no mark, no area damage.
    pub fn take_touches(&mut self) -> Vec<Explosion> {
        std::mem::take(&mut self.touches)
    }

    /// Take away every live projectile for which `doomed(class, position)` holds, without an
    /// explosion, a burst or damage (T07-065: a flamer's flame that touches water goes out); how
    /// many went.
    pub fn remove_where(&mut self, doomed: impl Fn(&ProjectileClass, Vec3) -> bool) -> usize {
        let before = self.live.len();
        self.live.retain(|p| !doomed(&p.class, p.position));
        before - self.live.len()
    }

    /// Ends the first live projectile that touches the player whose body is `hull`, as the touch
    /// that it is: the explosion, and the way it flew. The player has no
    /// [`ss2_physics::query::DynamicCollider`], so [`Self::step`] cannot end it on him itself
    /// (T09-048). `friend_of` is `None` for the shots of the puppets, and the player's seat for
    /// those of the other seats (T08-023b, friendly fire).
    ///
    /// The explosion's `direct_hit` is `None` (there is no [`DamageTarget`] to name): what was
    /// touched takes `direct_damage` and the whole `area_damage`.
    pub(crate) fn detonate_on(
        &mut self,
        hull: &crate::player_hull::PlayerHull,
        friend_of: Option<u8>,
        world: &dyn SpatialQuery,
    ) -> Option<(Explosion, Vec3)> {
        let i = self.live.iter().position(|p| {
            let by_player = p.owner == crate::play::PLAYER_TARGET;
            let can = friend_of.map_or(!by_player, |slot| by_player && p.shooter != slot);
            can && touches_player(p, p.position, hull, world)
        })?;
        let way = self.live[i].velocity;
        Some((self.burst(i, None, None), way))
    }
}

#[cfg(test)]
#[path = "projectile_tests.rs"]
mod tests;
