//! What moves a placed prop (roadmap T07-068, a slice of T09-124): the hits that push it and the
//! walking player or enemy who shoves it, so that a crate can be knocked or pushed into the water and float
//! there (T07-064).
//!
//! **What the original does.** A prop whose mechanism has a body is a rigid body of the physics:
//! the hitscan shot gives the body it hits an impulse of `normalize(forward + up x ratio) x impulse`
//! at the point hit, `bp_fDefaultBulletForceImpulse` 250 with the up ratio 0.5 for every weapon of the
//! game (`docs/re/hitscan-shot.md` section 5.2); a projectile's explosion gives the bodies in range its
//! range impulse (`bp_fRangeForceImpulse`, 1,500 in most files that set one,
//! `docs/re/projectile-classes.md`); the player is a body driven by a motion joint with the force of his
//! mass times his acceleration ([`PLAYER_DRIVE`]), so walking into a prop pushes it when that force
//! beats the prop's friction on the floor, and a prop too heavy for it stops him. A body in water
//! floats or sinks ([`crate::fluids`]). The enemies are such bodies too, each with its own mass and
//! acceleration (T09-939). A prop nobody has touched sleeps where the editor put it.
//!
//! **What this is.** A prop that is hit or pushed wakes as the [`crate::free_body::FreeBody`] a
//! thrown prop already is (T09-158), swept as its own hulls (T09-814, `crate::prop_body`), with gravity, the surfaces' friction on
//! what it lies on, and the water's lift and drag. [`hit_impulse`] is the hit's impulse; the push is
//! [`push_kick`]; [`limit`] keeps the walker from walking into the side of a prop he pushes (so he
//! does not climb it: he pushes it, or jumps onto it).
//!
//! **Turning** (T09-124). The impulse acts where the hit met the prop, so one off the middle turns
//! it as well ([`twist`]). One that lies on the floor turns over only when the hit gives it the
//! energy to get over its own edge or into the air ([`turns_over`]); a weaker one slides it. The
//! body itself is still that of [`crate::free_body`], the turning is
//! [`crate::entities::GameplayWorld`]'s for a thrown prop.
//!
//! **Stand-ins, labelled.** The energy rule stands for the solver's contacts; the blast of a
//! projectile whose file is not known any more (one that was in the air when the game was saved) pushes
//! with [`BLAST_IMPULSE_PER_DAMAGE`] times the damage it does; of the melee blows only a scripted swing
//! pushes; the saw (whose impulse is 1), flames, cold and the beam do not
//! push; the player's push acts on the box round the prop's hulls, from the side only, and only on
//! props taller than [`PUSH_OVER`] over his feet (lower ones he steps onto, as before).
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Aabb;
use ss2_sim::EntityId;

use crate::player_hull::PLAYER_HULL_RADIUS;
use crate::projectile::{DamageHit, DamageType};
use crate::solid_bodies::PLAYER_DRIVE;

/// `bp_fDefaultBulletForceImpulse` of the global parameters (every weapon's shooter says -1, the
/// default), kilogram metres per second per pellet.
pub const BULLET_IMPULSE: f32 = 250.0;
/// `bp_fBulletUpImpulseRatio`: how much up is added to a pellet's way before its impulse is applied.
pub const BULLET_UP_RATIO: f32 = 0.5;
/// The impulse of an explosion per point of damage it does to a prop (**stand-in**: 1,500, the
/// commonest range impulse of the data, for 100 points).
pub const BLAST_IMPULSE_PER_DAMAGE: f32 = 15.0;
/// The most impulse one explosion gives (the largest range impulse of the data).
pub const BLAST_IMPULSE_MAX: f32 = 4000.0;
/// The up ratio of an explosion's impulse (`bp_fRangeForceImpulseUpRatio` of 91 files).
pub const BLAST_UP_RATIO: f32 = 0.5;
/// A prop whose top is less than this over the player's feet is stepped onto, not pushed, metres.
pub const PUSH_OVER: f32 = 0.5;
/// A prop this close to the player's side (past his radius) is touched by him, metres.
pub const TOUCH: f32 = 0.05;
/// Props further than this from the player's feet are not looked at, metres.
pub const NEAR: f32 = 6.0;

/// A hit further than this from the box round a prop's hulls does not say where it met it (the
/// middle of a blast, a puppet's reach), metres.
const MET_WITHIN: f32 = 0.3;

/// The angular impulse, about its middle, of `impulse` applied at `point` to a body in `bounds`
/// (T09-124): zero for a point away from the body, whose push acts at the middle.
#[must_use]
pub fn twist(bounds: &Aabb, point: Vec3, impulse: Vec3) -> Vec3 {
    let met = bounds.closest_point(point);
    if !point.is_finite() || met.distance(point) > MET_WITHIN {
        return Vec3::ZERO;
    }
    (met - bounds.center()).cross(impulse)
}

/// The spin, radians per second, of a box of half size `half` and `mass` kilograms lying on the
/// floor under a pull of `gravity`, when `impulse` and the angular impulse `twist` about its middle
/// turn it over; `None` when they only slide it. It turns over when the energy of its turning about
/// its far lower edge and of its rise is more than getting over that edge takes.
#[must_use]
pub fn turns_over(half: Vec3, mass: f32, impulse: Vec3, twist: Vec3, gravity: f32) -> Option<Vec3> {
    if mass.is_nan() || mass <= 0.0 || !(impulse + twist).is_finite() {
        return None;
    }
    // Of a box the same all through, taken as equal about every axis.
    let inertia = (mass * half.length_squared() * (2.0 / 9.0)).max(1.0e-3);
    let rise = 0.5 * impulse.y.max(0.0).powi(2) / mass;
    let level = Vec3::new(impulse.x, 0.0, impulse.z).normalize_or_zero();
    // How far ahead of the middle the lower edge is that it would turn over.
    let ahead = (half.x * level.x.abs()).max(half.z * level.z.abs());
    let edge = level * ahead + Vec3::NEG_Y * half.y;
    let over = (twist - edge.cross(impulse))
        .dot(Vec3::Y.cross(level))
        .max(0.0);
    let turning = 0.5 * over * over / (inertia + mass * edge.length_squared());
    let needed = mass * gravity.max(0.0) * (edge.length() - half.y).max(0.0);
    (rise + turning > needed).then(|| twist / inertia)
}

/// The impulse a hit gives the body of the prop it hits, kilogram metres per second (zero for a hit
/// that does not push).
#[must_use]
pub fn hit_impulse(hit: &DamageHit) -> Vec3 {
    if hit.amount.is_nan() || hit.amount <= 0.0 {
        return Vec3::ZERO;
    }
    if let Some(impulse) = hit.impulse {
        return impulse;
    }
    let (magnitude, up) = match hit.damage_type {
        DamageType::Bullet | DamageType::SniperBullet | DamageType::Slug | DamageType::Piercing => {
            (BULLET_IMPULSE, BULLET_UP_RATIO)
        }
        DamageType::Explosion | DamageType::Impact | DamageType::Shockwave | DamageType::Plasma => {
            (
                (hit.amount * BLAST_IMPULSE_PER_DAMAGE).min(BLAST_IMPULSE_MAX),
                BLAST_UP_RATIO,
            )
        }
        _ => return Vec3::ZERO,
    };
    let way = hit.direction.try_normalize().unwrap_or(Vec3::ZERO) + Vec3::Y * up;
    way.try_normalize().map_or(Vec3::ZERO, |w| w * magnitude)
}

/// How much faster a prop of `mass` kilograms that presses on the floor with `weight` newtons (its
/// weight less what the water carries) becomes in `dt` seconds when the player pushes it at `wanted`
/// metres per second and it already goes `along` that way: his drive over its mass, up to his speed.
/// A prop whose friction (`friction`, the coefficient of its surface on the floor's, times
/// `weight`) his drive does not beat does not move; the friction of one that does is taken by its
/// body's own contact as it slides.
#[must_use]
pub fn push_kick(mass: f32, weight: f32, friction: f32, along: f32, wanted: f32, dt: f32) -> f32 {
    push_kick_by(PLAYER_DRIVE, mass, weight, friction, along, wanted, dt)
}

/// [`push_kick`] of a body whose legs push with `drive` newtons (T09-939: an enemy's mass times its acceleration).
#[must_use]
pub fn push_kick_by(
    drive: f32,
    mass: f32,
    weight: f32,
    friction: f32,
    along: f32,
    wanted: f32,
    dt: f32,
) -> f32 {
    if !(mass > 0.0 && mass.is_finite() && dt > 0.0 && dt.is_finite() && wanted > along)
        || friction * weight.max(0.0) >= drive
    {
        return 0.0;
    }
    (wanted - along).min(drive / mass * dt)
}

/// A bump that would make a prop less fast than this leaves it asleep, metres per second.
const LEAST_BUMP: f32 = 0.3;

/// How much faster a prop of `mass` kilograms that goes `along` becomes when a body of `by` kilograms runs into it at `speed`:
/// the two go on at the speed their masses leave them (T09-939, **stand-in** for the solver's contact).
#[must_use]
pub fn bump(by: f32, mass: f32, along: f32, speed: f32) -> f32 {
    let share = by / (by + mass);
    let faster = share * (speed - along);
    if share.is_finite() && by > 0.0 && mass > 0.0 && faster >= LEAST_BUMP {
        faster
    } else {
        0.0
    }
}

/// A body that walks into props.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pusher {
    /// Its lowest point, on its axis.
    pub feet: Vec3,
    /// From there to its top, metres.
    pub height: f32,
    /// Its radius, metres.
    pub radius: f32,
    /// A prop whose top is less than this over its feet is stepped onto, not pushed, metres.
    pub over: f32,
    /// The force of its legs, newtons.
    pub drive: f32,
    /// Its mass, kilograms, as far as its run counts when it bumps into a prop ([`bump`]): none for the player, whose walk
    /// into a prop is the push alone.
    pub mass: f32,
}

impl Pusher {
    /// The player.
    #[must_use]
    pub const fn player(feet: Vec3, height: f32) -> Self {
        Self {
            feet,
            height,
            radius: PLAYER_HULL_RADIUS,
            over: PUSH_OVER,
            drive: PLAYER_DRIVE,
            mass: 0.0,
        }
    }
}

/// A movable prop beside the walking player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
    /// The prop.
    pub id: EntityId,
    /// The box round its hulls.
    pub min: Vec3,
    /// Its other corner.
    pub max: Vec3,
}

impl Obstacle {
    /// How far the player on `feet` may still come towards the side of this box, and the horizontal
    /// way from the box to him; `None` when he is in it or over or under it (`height` tall).
    #[must_use]
    pub fn side(&self, feet: Vec3, height: f32) -> Option<(f32, Vec3)> {
        self.side_of(&Pusher::player(feet, height))
    }

    /// [`Self::side`] for any body.
    #[must_use]
    pub fn side_of(&self, by: &Pusher) -> Option<(f32, Vec3)> {
        let feet = by.feet;
        if self.max.y <= feet.y + by.over || self.min.y >= feet.y + by.height {
            return None;
        }
        let closest = Vec3::new(
            feet.x.clamp(self.min.x, self.max.x),
            feet.y,
            feet.z.clamp(self.min.z, self.max.z),
        );
        let away = feet - closest;
        let distance = away.length();
        (distance > 1.0e-4).then(|| (distance - by.radius, away / distance))
    }
}

/// `velocity`'s horizontal part without what would take a player at `feet` into the side of one of
/// `props` within `dt` seconds.
#[must_use]
pub fn limit(velocity: Vec3, feet: Vec3, height: f32, props: &[Obstacle], dt: f32) -> Vec3 {
    let mut v = Vec3::new(velocity.x, 0.0, velocity.z);
    if dt.is_nan() || dt <= 0.0 {
        return v;
    }
    for _ in 0..4 {
        let mut held = false;
        for (gap, out) in props.iter().filter_map(|p| p.side(feet, height)) {
            let over = -v.dot(out) - gap.max(0.0) / dt;
            if over > 1.0e-3 {
                v += out * over;
                held = true;
            }
        }
        if !held {
            break;
        }
    }
    v
}

/// The props that a player at `feet` who wants to go at `wish` (horizontal, metres per second)
/// pushes: each with the way it is pushed and how fast he goes into it.
#[must_use]
pub fn pushes(
    wish: Vec3,
    feet: Vec3,
    height: f32,
    props: &[Obstacle],
) -> Vec<(EntityId, Vec3, f32)> {
    pushes_by(wish, &Pusher::player(feet, height), props)
}

/// [`pushes`] for any body.
#[must_use]
pub fn pushes_by(wish: Vec3, by: &Pusher, props: &[Obstacle]) -> Vec<(EntityId, Vec3, f32)> {
    let wish = Vec3::new(wish.x, 0.0, wish.z);
    props
        .iter()
        .filter_map(|p| {
            let (gap, out) = p.side_of(by)?;
            let into = -wish.dot(out);
            (gap <= TOUCH && into > 0.0).then_some((p.id, -out, into))
        })
        .collect()
}

#[cfg(test)]
#[path = "prop_push_tests.rs"]
mod tests;
