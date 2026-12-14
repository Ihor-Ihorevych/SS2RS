//! An enemy's bullets: what a shooting blast with `bf_ctBullets` above 0 fires (roadmap T09-112).
//!
//! 22 of the 168 blasts in the retail `.ep` files fire bullets instead of a projectile
//! (`docs/re/puppet-attacks.md` section 1: `zombieagent`, `zombiesoldier` and the big agent, a
//! lion, the helicopter, the two fighters, the machine-gun turrets and the autoturrets). The
//! original's shooter ("`GenericOwnerShootOntoFoe`", `FireBullets`, read in the decompiled game
//! code and checked against `puppet-attacks.md` section 5.2 step 4, `hitscan-shot.md` section 5
//! and `projectile-classes.md` section 6) does this for such a blast:
//!
//! * the **count** (`bf_ctBullets`), the **damage per bullet** (`bf_slBulletDamage`, a whole number
//!   times the owner's damage multiplier, 1 for an enemy, truncated), the **damage type** and the
//!   **bullet type** come from the blast's `CBulletFireing` ([`BulletShot`]);
//! * the **velocity** and **reach** are the global defaults (80 and 160 m, `CBulletParameters` of
//!   `GlobalGameParameters.rsc`, [`DEFAULT_BULLET_VELOCITY`], [`DEFAULT_BULLET_REACH`]) unless the
//!   blast gives a value above 0 (every blast stores -1 for the velocity; the reach is -1, 800 or
//!   1000);
//! * the shot's direction is turned by the **barrel clamp**: the heading and pitch it differs from
//!   where the puppet looks by are wrapped and clamped to `sb_fBarrelShootoutDeclineH` and `P`
//!   (45 degrees in 145 of the 168 blasts), so a gun can never fire further round than that
//!   ([`clamp_to_barrel`]);
//! * every bullet is deflected by the **scatter ring** of `docs/re/projectile-classes.md` section
//!   6.3 (the existing [`crate::hitscan::pellet_local_direction`], one pair of draws per bullet);
//! * a **ray bullet** (types 1, 2, 3: static trail, moving trail, no trail; 21 of the 22 blasts)
//!   hits at once: the ray goes `reach` metres from the origin, never hits its owner, and the
//!   first thing it meets takes the damage: level geometry stops it, another puppet takes the hit
//!   as an enemy-dealt one, the player takes it as a player hit ([`fire_rays`]);
//! * a **physical bullet** (type 0, only the helicopter's, 2 bullets a shot) is a small flying
//!   entity in the original; here it is a projectile ([`physical_bullet_class`]) flying at the
//!   bullet velocity for `reach / velocity` seconds that does its damage on the first touch.
//!
//! ## What is not exact
//!
//! * The original's ray is *thick* for entities (radius `en_fRayRadius`, 0.5 in the data: an entity
//!   within 0.5 m of the line is hit) and *thin* for solids. The player is hit with that radius
//!   ([`RAY_RADIUS`], added to the player's capsule); another puppet is hit by the thin centre ray
//!   only, since [`ss2_physics::query::QueryWorld`] has no radius-for-entities-only cast
//!   (`hitscan.rs` makes the same simplification for the player's own shots).
//! * The wall test of `hitscan-shot.md` section 5.1 step 2 (a muzzle behind geometry hits that
//!   geometry) is not made: the origin is the one [`crate::play`] hands over.
//! * No impulse is applied to what is hit and no trail or impact effect is made (the damage
//!   record's own knockback of [`crate::damage`] stands in for the player's push).

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{ParamObject, ParamValue};
use ss2_physics::ballistics::ray_hit;
use ss2_physics::geometry::{Capsule, Ray};
use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};

use crate::hitscan::{ScatterRng, pellet_local_direction};
use crate::player_hull::{PLAYER_HULL_RADIUS, PlayerHull};
use crate::projectile::{DamageHit, DamageTarget, DamageType, Pair, ProjectileClass, TargetId};

/// `bp_fDefaultBulletVelocity` of `CBulletParameters` (`GlobalGameParameters.rsc`, 80; the spec
/// `docs/re/projectile-classes.md` section 6.6 lists it, it is not read from the file here).
pub const DEFAULT_BULLET_VELOCITY: f32 = 80.0;

/// `bp_fDefaultBulletReach` (160, same source).
pub const DEFAULT_BULLET_REACH: f32 = 160.0;

/// `en_fRayRadius` of a shooter (0.5 in every stored shooter; the global ray diameter 1.0 times
/// one half, `docs/re/hitscan-shot.md` section 2): how far from the line an entity is still hit.
pub const RAY_RADIUS: f32 = 0.5;

/// `EBulletType`: how a bullet flies and which trail it leaves (`docs/re/hitscan-shot.md` section
/// 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BulletKind {
    /// 0 `BT_PHYSICAL`: a flying bullet entity (the helicopter).
    Physical,
    /// 1 `BT_RAY_STATIC_TRAIL`: a ray, a static trail.
    RayStaticTrail,
    /// 2 `BT_RAY_MOVING_TRAIL`: a ray, a moving trail.
    RayMovingTrail,
    /// 3 `BT_RAY_NO_TRAIL`: a ray, no trail.
    RayNoTrail,
}

impl BulletKind {
    /// From the stored value; a value the binary has no name for is a plain ray.
    #[must_use]
    pub fn from_raw(value: i64) -> Self {
        match value {
            0 => Self::Physical,
            2 => Self::RayMovingTrail,
            3 => Self::RayNoTrail,
            _ => Self::RayStaticTrail,
        }
    }

    /// Whether the bullet is hit-scan (anything but [`Self::Physical`]).
    #[must_use]
    pub fn is_ray(self) -> bool {
        self != Self::Physical
    }
}

/// The scatter ring of a blast (`sb_fScatteringDistance`, `sb_fMinScatteringRange`,
/// `sb_fMaxScatteringRange`; `docs/re/projectile-classes.md` section 6.3): bullets are spread
/// uniformly over the ring between the angles `atan(min / distance)` and `atan(max / distance)`.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScatterRing {
    /// The distance at which the two radii apply.
    pub distance: f32,
    /// The smallest radius there.
    pub min: f32,
    /// The largest radius there.
    pub max: f32,
}

/// What one shooting blast fires when it has bullets: `CBulletFireing` (module docs); how they
/// are aimed and scattered is the blast's [`crate::aim::AimSpec`].
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BulletShot {
    /// `bf_ctBullets`: bullets per blast, above 0.
    pub count: u32,
    /// `bf_slBulletDamage`: damage of one bullet.
    pub damage: f32,
    /// `bf_dtDamageType` (19, `DMT_BULLET`, in every blast).
    pub damage_type: DamageType,
    /// `bf_btBulletType`.
    pub kind: BulletKind,
    /// `bf_fBulletVelocity`, the global default when not above 0.
    pub velocity: f32,
    /// `bf_fBulletReach`, the global default when not above 0.
    pub reach: f32,
}

impl BulletShot {
    /// The bullets of one `CSingleBlast` record; `None` when it fires none (`bf_ctBullets` 0 or
    /// no `CBulletFireing`).
    #[must_use]
    pub fn from_blast(blast: &ParamObject) -> Option<Self> {
        let fireing = blast.find("sb_bfcBulletFireing")?.as_object()?;
        let number = |obj: &ParamObject, name: &str| obj.find(name).and_then(ParamValue::as_f64);
        let count = number(fireing, "bf_ctBullets")? as i64;
        if count <= 0 {
            return None;
        }
        let above_zero = |name: &str, default: f32| {
            number(fireing, name)
                .map(|v| v as f32)
                .filter(|v| *v > 0.0)
                .unwrap_or(default)
        };
        Some(Self {
            count: count as u32,
            damage: number(fireing, "bf_slBulletDamage").unwrap_or(0.0) as f32,
            damage_type: fireing
                .find("bf_dtDamageType")
                .and_then(ParamValue::as_i64)
                .map_or(DamageType::Bullet, DamageType::from_raw),
            kind: BulletKind::from_raw(
                fireing
                    .find("bf_btBulletType")
                    .and_then(ParamValue::as_i64)
                    .unwrap_or(1),
            ),
            velocity: above_zero("bf_fBulletVelocity", DEFAULT_BULLET_VELOCITY),
            reach: above_zero("bf_fBulletReach", DEFAULT_BULLET_REACH),
        })
    }

    /// The damage one bullet delivers: `trunc(damage x multiplier)`, the owner's multiplier being
    /// 1 for an enemy (`docs/re/hitscan-shot.md` section 5.3).
    #[must_use]
    pub fn damage_dealt(&self) -> f32 {
        self.damage.trunc()
    }
}

// ---- the barrel clamp -------------------------------------------------------------------------

/// Heading and pitch of a direction, radians: heading 0 looks along -Z and grows towards -X
/// (the engine's convention, `docs/re/puppet-attacks.md` section 5.2 step 2), pitch is the angle
/// above the horizon. A direction within a hair of straight up or down has heading 0.
#[must_use]
pub fn heading_pitch(direction: Vec3) -> (f32, f32) {
    let d = direction.try_normalize().unwrap_or(Vec3::NEG_Z);
    let pitch = d.y.clamp(-1.0, 1.0).asin();
    let heading = if d.y.abs() > 0.99 {
        0.0
    } else {
        (-d.x).atan2(-d.z)
    };
    (heading, pitch)
}

/// The unit direction of a heading and a pitch (the inverse of [`heading_pitch`]).
#[must_use]
pub fn direction_of(heading: f32, pitch: f32) -> Vec3 {
    Vec3::new(
        -heading.sin() * pitch.cos(),
        pitch.sin(),
        -heading.cos() * pitch.cos(),
    )
}

fn wrap_pi(angle: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut a = (angle + std::f32::consts::PI).rem_euclid(tau);
    if a < 0.0 {
        a += tau;
    }
    a - std::f32::consts::PI
}

/// `ClampShootOriginAngles` (`docs/re/puppet-attacks.md` section 5.6): the difference between the
/// aim's heading and the owner's, and between their pitches, each wrapped into [-pi, pi) and
/// clamped to plus or minus the blast's decline (degrees), added back to the owner's own heading
/// and pitch. So a barrel turns at most `decline` from where the puppet looks, whatever the foe's
/// position.
#[must_use]
pub fn clamp_to_barrel(
    aim: Vec3,
    owner_forward: Vec3,
    decline_heading_deg: f32,
    decline_pitch_deg: f32,
) -> Vec3 {
    let (aim_heading, aim_pitch) = heading_pitch(aim);
    let (owner_heading, owner_pitch) = heading_pitch(owner_forward);
    let limit_h = decline_heading_deg.max(0.0).to_radians();
    let limit_p = decline_pitch_deg.max(0.0).to_radians();
    let dh = wrap_pi(aim_heading - owner_heading).clamp(-limit_h, limit_h);
    let dp = wrap_pi(aim_pitch - owner_pitch).clamp(-limit_p, limit_p);
    direction_of(owner_heading + dh, owner_pitch + dp)
}

// ---- physical bullets -------------------------------------------------------------------------

/// A physical bullet (`BT_PHYSICAL`, `CBulletEntity`) as a projectile of the existing machinery:
/// it flies straight at the bullet velocity for `reach / velocity` seconds (the original schedules
/// its "nothing hit" end by that time), is not pulled down by gravity, and hits the first thing it
/// touches for one bullet's damage; no area damage. The owner's own body is ignored for a moment
/// at the start (the bullet is made at the barrel, inside the owner's hull here).
#[must_use]
pub fn physical_bullet_class(shot: &BulletShot) -> ProjectileClass {
    ProjectileClass {
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        homing: false,
        add_shooter_velocity: false,
        flying_speed: shot.velocity,
        life_time: shot.reach / shot.velocity.max(1e-3),
        ignore_launcher_period: 0.1,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        direct_damage: Pair::flat(shot.damage_dealt()),
        area_damage: Pair::flat(0.0),
        damage_hotspot: Pair::flat(0.0),
        damage_falloff: Pair::flat(0.0),
        damage_type: shot.damage_type,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 0.0,
        seek: crate::projectile::SeekParams::default(),
    }
}

/// Scatter draws made beforehand, one pair per bullet: the caller takes them from the shooter's
/// own seeded generator, which it cannot lend while it borrows the other puppets as targets. Once
/// the pairs run out it repeats the last one (a caller draws as many as the shot has bullets).
#[derive(Clone, Debug, Default)]
pub struct DrawnPairs {
    pairs: Vec<(f32, f32)>,
    next: usize,
}

impl DrawnPairs {
    /// `count` pairs drawn from `rng`, two draws each (`u1` first).
    pub fn draw(count: u32, rng: &mut dyn crate::action_select::UnitRng) -> Self {
        Self {
            pairs: (0..count)
                .map(|_| {
                    let u1 = rng.next_unit();
                    (u1, rng.next_unit())
                })
                .collect(),
            next: 0,
        }
    }
}

impl ScatterRng for DrawnPairs {
    fn next_pair(&mut self) -> (f32, f32) {
        let pair = self
            .pairs
            .get(self.next)
            .or(self.pairs.last())
            .copied()
            .unwrap_or((0.0, 0.0));
        self.next += 1;
        pair
    }
}

// ---- ray bullets ------------------------------------------------------------------------------

/// The player as a target of a ray or a blow: a vertical capsule from the feet up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerBody {
    /// Where the feet are.
    pub feet: Vec3,
    /// The body's radius.
    pub radius: f32,
    /// The body's height (shorter while crouched).
    pub height: f32,
}

impl PlayerBody {
    /// The body of the player's hull ([`crate::player_hull`]).
    #[must_use]
    pub fn of(hull: &PlayerHull) -> Self {
        Self {
            feet: hull.feet,
            radius: PLAYER_HULL_RADIUS,
            height: hull.height,
        }
    }

    /// The body of a standing player whose eye is at `eye`: the walker's eye height above the
    /// feet.
    #[must_use]
    pub fn below_eye(eye: Vec3) -> Self {
        let walk = ss2_physics::controller::WalkConfig::PROVISIONAL;
        Self::of(&PlayerHull::standing(eye - Vec3::Y * walk.eye_height))
    }

    /// How far `point` is from the body's surface (negative inside): a vertical capsule.
    #[must_use]
    pub fn distance_to(&self, point: Vec3) -> f32 {
        let c = Capsule::new(
            self.feet + Vec3::Y * self.radius.min(self.height * 0.5),
            self.feet + Vec3::Y * (self.height - self.radius).max(self.radius),
            self.radius,
        );
        c.signed_distance(point)
    }

    /// The capsule a ray of [`RAY_RADIUS`] hits.
    fn hit_capsule(&self) -> Capsule {
        let radius = self.radius + RAY_RADIUS;
        let low = self.feet + Vec3::Y * self.radius.min(self.height * 0.5);
        let high = self.feet + Vec3::Y * (self.height - self.radius).max(self.radius);
        Capsule::new(low, high.max(low), radius)
    }
}

/// What one ray bullet met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RayEnd {
    /// Nothing within the reach.
    Nothing,
    /// Level geometry, or something that is not a damage target.
    World,
    /// A puppet, which took the hit (`killed`: the hit was fatal).
    Puppet {
        /// Whom.
        target: TargetId,
        /// The hit was fatal.
        killed: bool,
    },
    /// The player: the damage to deliver through the player's own pipeline.
    Player(DamageHit),
}

/// One ray bullet's flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayShot {
    /// Where it started.
    pub origin: Vec3,
    /// Its direction after the scatter, unit.
    pub direction: Vec3,
    /// Where it ended: the hit point, or the end of its reach.
    pub point: Vec3,
    /// How far it flew.
    pub distance: f32,
    /// What it met.
    pub end: RayEnd,
}

/// The inputs of [`fire_rays`] that do not change from bullet to bullet.
pub struct RayContext<'a> {
    /// The level and every collider that moves.
    pub world: &'a dyn SpatialQuery,
    /// The shooter, who is never hit by its own bullets.
    pub owner: TargetId,
    /// The shooter's own collider (excluded from every ray).
    pub owner_collider: Option<ColliderId>,
    /// The player's body, `None` when there is no player to hit.
    pub player: Option<PlayerBody>,
}

/// Fire every ray bullet of `shot` from `origin` along `aim` (already clamped, unit): each is
/// scattered over `ring` (one pair of draws from `rng` each), flies `shot.reach` metres, and the
/// nearest of level geometry, another puppet of `puppets` and the player takes it: a puppet
/// through [`DamageTarget::receive_damage`] as the shot's owner's hit, the player as a
/// [`RayEnd::Player`] for the caller to put through the player's own damage pipeline. A bullet
/// that meets nothing a damage target owns ends [`RayEnd::World`] or [`RayEnd::Nothing`].
pub fn fire_rays(
    shot: &BulletShot,
    ring: ScatterRing,
    origin: Vec3,
    aim: Vec3,
    ctx: &RayContext<'_>,
    rng: &mut dyn ScatterRng,
    puppets: &mut [&mut dyn DamageTarget],
) -> Vec<RayShot> {
    let aim = aim.try_normalize().unwrap_or(Vec3::NEG_Z);
    let orientation = Quat::from_rotation_arc(Vec3::NEG_Z, aim);
    let filter = QueryFilter {
        exclude: ctx.owner_collider,
        ..QueryFilter::default()
    };
    let capsule = ctx.player.map(|p| p.hit_capsule());
    let amount = shot.damage_dealt();
    let mut out = Vec::with_capacity(shot.count as usize);
    for index in 0..shot.count {
        let (u1, u2) = rng.next_pair();
        let local = pellet_local_direction(
            &[],
            (1.0, 1.0),
            ring.distance,
            ring.min,
            ring.max,
            u1,
            u2,
            index,
        );
        let direction = (orientation * local).try_normalize().unwrap_or(aim);
        let world_hit = ray_hit(ctx.world, origin, direction, shot.reach, &filter);
        let player_hit = Ray::new(origin, direction)
            .zip(capsule)
            .and_then(|(ray, capsule)| capsule.raycast(&ray, shot.reach))
            .map(|h| (h.t, h.point));
        let world_distance = world_hit.map_or(f32::INFINITY, |h| h.distance);
        let (point, distance, end) = match player_hit {
            Some((t, point)) if t <= world_distance => {
                let hit = DamageHit {
                    amount,
                    damage_type: shot.damage_type,
                    dealer: ctx.owner,
                    direction,
                    point,
                };
                (point, t, RayEnd::Player(hit))
            }
            _ => match world_hit {
                None => (origin + direction * shot.reach, shot.reach, RayEnd::Nothing),
                Some(h) => {
                    let target = puppets.iter().position(|t| {
                        crate::projectile::met(&**t, &h) && t.target_id() != ctx.owner
                    });
                    let end = match target {
                        Some(i) if amount != 0.0 => {
                            let id = puppets[i].target_id();
                            let killed = puppets[i].receive_damage(DamageHit {
                                amount,
                                damage_type: shot.damage_type,
                                dealer: ctx.owner,
                                direction,
                                point: h.point,
                            });
                            RayEnd::Puppet { target: id, killed }
                        }
                        _ => RayEnd::World,
                    };
                    (h.point, h.distance, end)
                }
            },
        };
        out.push(RayShot {
            origin,
            direction,
            point,
            distance,
            end,
        });
    }
    out
}

#[cfg(test)]
#[path = "enemy_bullets_tests.rs"]
mod tests;
