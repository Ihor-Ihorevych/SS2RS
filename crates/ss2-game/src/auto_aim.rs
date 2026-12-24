//! The player's auto-aim (roadmap T09-236): a shot bends towards an evil, vulnerable puppet the
//! player's view passes close to, by as much as the difficulty allows.
//!
//! Read in the decompiled original (`CPlayerBrainEntity::ProcessAutoAiming`,
//! `ProcessViewRayCasting` and `IsAutoAimingSupported`, `CBaseWeaponEntity::GetShootingPlacement`,
//! `CPuppetEntity::IsAutoAimable` and `GetViewTarget`) and written here as our own code; nothing
//! was taken from machine code. `docs/re/players-session-classes.md` section 4.1 and
//! `docs/re/hitscan-shot.md` section 3 describe the same rules.
//!
//! **Who is aimed at.** Every frame the brain forgets its target and chooses again:
//!
//! 1. The player's straight view ray ([`crate::play::PlaySession::aimed_puppet`]) is cast first.
//!    When it rests on a puppet the original may aim at (see below), that puppet is the target.
//!    When it rests on a projectile that may be aimed at (`IsAimable`: a solid one, not magic,
//!    from a parameter file, fired by an evil puppet that is still there; hit points do not
//!    matter), that projectile is the target and the shot bends to where it is. A projectile is
//!    chosen this way only, never by the margin below.
//! 2. Otherwise every such puppet is a candidate. For a candidate `P` is its *shoot target* (the
//!    point others aim at to hit it, [`crate::entities::PuppetRuntime::shoot_target`]) and `d` its
//!    distance from the eye. The parameter file's angle graph (`ggp_ghAutoAimingAngle`: degrees,
//!    5 at the eye falling to 0.25 at 100 m in the retail data), read at `d` and times the
//!    difficulty's `dif_fAutoAimingFactor` (1.25 on Tourist to 0.8 on Serious), gives a margin of
//!    `tan(angle) x d` metres. The candidate's box grown by that margin on every side is tested
//!    with the view ray; the candidates it pierces are sorted by `d` and the nearest one whose
//!    line from the eye to `P` is clear (nothing, or the candidate itself, is first met) is the
//!    target.
//!
//! **Who may be aimed at** (`IsAutoAimable`): a living puppet that is evil, not invulnerable, and
//! whose parameter file does not say `pbp_bAutoAimable` is 0 ([`crate::entities::AimedPuppet::marked`]).
//!
//! **When it works** (`IsAutoAimingSupported`): the player's own option is on (a cheat toggles it;
//! the profile option is not in this engine, so it is **on**), the game is single player or
//! co-operative, and at least one of the two hands holds a weapon that supports it. Every weapon
//! does but the sniper rifle and the Serious Bomb. **In a ride** (T09-240) a seat that lets the
//! rider fire his own weapon keeps that rule; on any other the ride's parameter file decides: a
//! file with a shooting attack (`pa_aspShoot` not empty) gives auto-aim, and the ride's own shots
//! go to the target ([`crate::play::PlaySession::auto_aimed`]).
//!
//! **How the shot bends** (`GetShootingPlacement`): the shot keeps its place (the muzzle) and its
//! direction becomes the one from there to the target's shoot target, with heading and pitch only
//! (no roll). That is every shot of every weapon, hitscan or projectile, saw and beam included; the
//! sniper rifle zoomed uses the plain eye.
//!
//! **The box** is the one round every hull of the puppet's mechanism at rest, turned with the body
//! (`GetBoundingBoxForAutoAiming`; [`crate::entities::PuppetRuntime::auto_aim_box`]), not the
//! narrower movement hull. A puppet whose model gave no hulls has the movement hull's box.
//!
//! **Stand-ins.** Only the default mechanism's box is read; a projectile's body is a ball as wide
//! as its collision body; a rider's view ray is the ride camera's and only what is beyond the
//! ride counts; a rider fires no weapon of his own in this engine, whatever his seat. The option
//! is not read from a profile.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{ParamObject, ParamValue};
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

use crate::aim::AimGraph;
use crate::difficulty::GLOBAL_PARAMS_PATH;

/// `ggp_ghAutoAimingAngle` of `GlobalGameParameters.rsc`.
pub const ANGLE_MEMBER: &str = "ggp_ghAutoAimingAngle";

/// The angle the original's capture cone has at `distance`: a graph holder, so a graph when it
/// has one and its plain value when it has not (`CGraphHolder::GetValue`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoAimAngle {
    value: f32,
    graph: Option<AimGraph>,
}

impl AutoAimAngle {
    /// What the retail file has (degrees at the eye and at 100 m, linear between, held beyond):
    /// the stand-in when the file cannot be read.
    #[must_use]
    pub fn retail() -> Self {
        Self {
            value: 7.5,
            graph: Some(AimGraph::linear(&[(0.0, 5.0), (100.0, 0.25)])),
        }
    }

    /// The angle in degrees at `distance` metres, before the difficulty's factor.
    #[must_use]
    pub fn degrees(&self, distance: f32) -> f32 {
        self.graph.map_or(self.value, |g| g.value(distance))
    }

    /// The holder `object` of the file (`gh_fValue` and `gh_pgrGraph`).
    #[must_use]
    pub fn from_object(object: &ParamObject) -> Option<Self> {
        let value = object.find("gh_fValue").and_then(ParamValue::as_f64)? as f32;
        let graph = match object.find("gh_pgrGraph") {
            Some(ParamValue::Object(g)) => Some(AimGraph::from_object(g)?),
            _ => None,
        };
        Some(Self { value, graph })
    }

    /// The angle of the `GlobalGameParameters.rsc` that `vfs` serves (a mod's, when one ships it).
    ///
    /// # Errors
    /// The file is missing, does not parse or has no usable `ggp_ghAutoAimingAngle`.
    pub fn read(vfs: &dyn Vfs) -> Result<Self, String> {
        let path = VfsPath::new(GLOBAL_PARAMS_PATH).map_err(|e| e.to_string())?;
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        let db = ResourceDatabase::from_bytes(&bytes).map_err(|e| e.to_string())?;
        db.root
            .find(ANGLE_MEMBER)
            .and_then(ParamValue::as_object)
            .and_then(Self::from_object)
            .ok_or_else(|| format!("no usable `{ANGLE_MEMBER}`"))
    }

    /// [`Self::read`], or [`Self::retail`] with a warning when it fails.
    #[must_use]
    pub fn read_or_retail(vfs: &dyn Vfs) -> Self {
        Self::read(vfs).unwrap_or_else(|e| {
            tracing::warn!("auto-aim angle: {GLOBAL_PARAMS_PATH}: {e}; using the retail curve");
            Self::retail()
        })
    }

    /// The margin around a candidate's box at `distance`, metres: `tan(angle x factor) x distance`.
    /// An angle the tangent cannot take (a factor that makes it 90 degrees or more) is held below.
    #[must_use]
    pub fn margin(&self, distance: f32, factor: f32) -> f32 {
        let degrees = (self.degrees(distance) * factor).clamp(0.0, MAX_DEGREES);
        degrees.to_radians().tan() * distance.max(0.0)
    }
}

/// The widest angle a margin is made from (the tangent grows without bound at 90).
const MAX_DEGREES: f32 = 89.0;

/// Whether the weapon `index` in a hand allows auto-aim (`en_bSupportAutoAiming`: set by the base
/// weapon class, cleared by the sniper rifle and the Serious Bomb).
#[must_use]
pub fn weapon_supports(index: u16) -> bool {
    !matches!(
        index,
        crate::sniper_zoom::SNIPER | crate::weapon_data::SERIOUS_BOMB_INDEX
    )
}

/// Whether the weapons in the two hands allow auto-aim: either one is enough.
#[must_use]
pub fn hands_support(right: Option<u16>, left: Option<u16>) -> bool {
    right.is_some_and(weapon_supports) || left.is_some_and(weapon_supports)
}

/// A puppet auto-aim may choose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate<K> {
    /// Whoever the caller knows it by.
    pub key: K,
    /// Its shoot target.
    pub point: Vec3,
    /// Where its box stands, in the world.
    pub origin: Vec3,
    /// How its box is turned (the box is the body's own and turns with it).
    pub rotation: Quat,
    /// The corners of its box, from `origin` along the axes of `rotation`.
    pub min: Vec3,
    /// The corners of its box.
    pub max: Vec3,
}

/// Where the ray from `from` along the unit vector `along` is inside the box (`min`, `max`):
/// `(near, far)`, `None` when it misses or the box is behind it.
fn ray_span(from: Vec3, along: Vec3, min: Vec3, max: Vec3) -> Option<(f32, f32)> {
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for axis in 0..3 {
        if along[axis].abs() < 1.0e-9 {
            if from[axis] < min[axis] || from[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let a = (min[axis] - from[axis]) / along[axis];
        let b = (max[axis] - from[axis]) / along[axis];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far && far >= 0.0).then_some((near, far))
}

/// The candidates the view ray `from` along `along` passes within their margin of, nearest first
/// (by the distance of their shoot target from `from`; equal distances keep the caller's order).
#[must_use]
pub fn in_reach<K: Copy>(
    candidates: &[Candidate<K>],
    from: Vec3,
    along: Vec3,
    angle: &AutoAimAngle,
    factor: f32,
) -> Vec<Candidate<K>> {
    let Some(along) = along.try_normalize() else {
        return Vec::new();
    };
    let mut reached: Vec<(f32, Candidate<K>)> = candidates
        .iter()
        .filter_map(|c| {
            let distance = (c.point - from).length();
            let margin = Vec3::splat(angle.margin(distance, factor));
            // The ray in the box's own axes.
            let back = c.rotation.inverse();
            ray_span(
                back * (from - c.origin),
                back * along,
                c.min - margin,
                c.max + margin,
            )?;
            Some((distance, *c))
        })
        .collect();
    reached.sort_by(|a, b| a.0.total_cmp(&b.0));
    reached.into_iter().map(|(_, c)| c).collect()
}

/// The orientation that looks from `from` at `to` with heading and pitch only, no roll (forward
/// is -Z, up is +Y); `keep` when the two are the same point or the way is straight up or down
/// (the heading is then the one it had).
#[must_use]
pub fn look_at(from: Vec3, to: Vec3, keep: Quat) -> Quat {
    let way = to - from;
    let length = way.length();
    if !way.is_finite() || length <= MIN_BEND {
        return keep;
    }
    let way = way / length;
    let pitch = way.y.clamp(-1.0, 1.0).asin();
    let flat = Vec3::new(way.x, 0.0, way.z);
    let heading = if flat.length() < 1.0e-5 {
        let forward = keep * Vec3::NEG_Z;
        (-forward.x).atan2(-forward.z)
    } else {
        (-way.x).atan2(-way.z)
    };
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch)
}

/// The shortest way a shot is bent over (the original's own tiny threshold).
const MIN_BEND: f32 = 1.2e-7;

#[cfg(test)]
#[path = "auto_aim_tests.rs"]
mod tests;
