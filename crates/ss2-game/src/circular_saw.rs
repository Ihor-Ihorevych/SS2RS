//! The circular saw (weapon 0, T09-015g): what one firing of the spun-up saw cuts, and the
//! numbers around it. Pure logic over [`SpatialQuery`] and [`DamageTarget`], like
//! [`crate::hitscan`].
//!
//! **When it cuts.** The saw is a spin-up weapon ([`crate::weapon_state`]): holding the trigger
//! spins it up (`bwp_fSpinUpTime`, 0.6 s), and at full speed it fires every [`CUT_PERIOD`] until
//! the trigger is released. Every firing is one cut. It uses no ammunition.
//!
//! **What a cut is** (read in the decompiled `CCircularSawWeaponEntity`, its `CutWithSaw`; the
//! damage expression from the machine code, where the decompiler lost it). Three thin rays start
//! at the shooting placement: one to the point [`SawParams::range`] ahead, and one to each of the
//! two points [`SawParams::wide`] left and right of that point (so the far edge of the volume is
//! twice `cswp_fCuttingWide` across, and the side rays are longer than the middle one). Each ray
//! that meets something damages it on its own: a puppet near enough to meet all three takes three
//! times the damage. The damage of one ray is the cutting damage per second times the cut period
//! times the owner's damage multiplier, truncated, of type `DMT_CUTTING`. The damage per second
//! is not in the weapon file: the entity's constructor sets 200, 400 in a deathmatch.
//!
//! **Impulse.** Each ray also pushes the body it meets by `cswp_fCuttingForceImpulse` along the
//! ray ([`SawRayHit::impulse`]); it goes with the damage ([`DamageHit::impulse`]), which a free prop and a
//! falling corpse take. The retail number is 1 kg m/s, so it hardly moves anything. Living puppets are moved
//! by their AI and take none.
//!
//! **Contact.** Only the middle ray plays the effect of what it meets (the surface material's
//! `ChainSaw` event) and decides how hard the view shakes ([`SawShake`]).
//!
//! **Not modelled:** the threat sound the AI hears, and the turning of the saw's chain bone.
//!
//! **The blades.** `CircularSawBladesWeapon.ep` describes a second weapon that throws the blades
//! projectile (speed 100, direct damage 50). In the retail game nothing can ever hold it: it has
//! no weapon index, the weapon factory and the table of parameter paths have no case for it, and
//! its entity class adds no behaviour to the base weapon. So no input throws blades here either;
//! [`load_blades_projectile`] and [`throw_blade`] only keep the projectile usable.

use ss2_core::math::{Quat, Vec2, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_physics::ballistics::{ignore_collider, ray_hit};
use ss2_physics::query::{ColliderId, PhysMaterialId, SpatialQuery};
use ss2_vfs::{Vfs, VfsPath};

use crate::projectile::{
    DamageHit, DamageTarget, DamageType, ProjectileClass, ProjectileId, ProjectileSpawn,
    ProjectileWorld, TargetId,
};
use crate::projectile_data::load_projectile_for_weapon_file;
use crate::weapon_contact::Touched;
use crate::weapon_data::{nth_member, weapon_params_path};
use crate::weapon_fire::Placement;

/// The saw's `WeaponIndex`.
pub const CIRCULAR_SAW: u16 = 0;

/// Seconds between two cuts at full speed: the saw's own recoil duration, set by its entity's
/// constructor (the file's `bwp_fMinRecoilDuration` is 0 and not used).
pub const CUT_PERIOD: f32 = 0.05;

/// The cutting damage per second in single player and co-op (set by the constructor, no data
/// member).
pub const CUTTING_DAMAGE_PER_SECOND: f32 = 200.0;

/// The same in a deathmatch.
pub const CUTTING_DAMAGE_PER_SECOND_DEATHMATCH: f32 = 400.0;

/// The view shake's amplitude after a cut whose middle ray met something.
pub const SHAKE_ON_CONTACT: f32 = 0.85;
/// The amplitude after a cut through the air.
pub const SHAKE_FREE: f32 = 0.2;
/// Metres of view offset at amplitude 1.
const SHAKE_METRES: f32 = 0.03;
/// The periods of the sideways and the upward part of the shake, seconds.
const SHAKE_PERIODS: (f64, f64) = (0.109_09, 0.124_13);
/// How long the shake goes on after the last cut. **Stand-in:** the original shakes while the
/// cutting loop sound is on, that is until the trigger is let go; two cut periods end it as soon
/// as no further cut comes.
const SHAKE_HOLD: f32 = 2.0 * CUT_PERIOD;

const OWNER: &str = "SCircularSawWeaponParams";

/// The six sounds the saw's file names (no animation event does): the engine's and the
/// cutting's start, loop and stop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SawSoundFiles {
    /// `cswp_pbsEngineStart`: as the saw is brought up.
    pub engine_start: Option<String>,
    /// `cswp_pbsEngineLoop`: while it is held.
    pub engine_loop: Option<String>,
    /// `cswp_pbsEngineStop`: as it is put down.
    pub engine_stop: Option<String>,
    /// `cswp_pbsCuttingStart`: as the trigger is pressed.
    pub cutting_start: Option<String>,
    /// `cswp_pbsCuttingLoop`: from the first cut on.
    pub cutting_loop: Option<String>,
    /// `cswp_pbsCuttingStop`: as the trigger is released.
    pub cutting_stop: Option<String>,
}

/// The saw's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct SawParams {
    /// `cswp_fCuttingRange`: how far ahead the cut reaches.
    pub range: f32,
    /// `cswp_fCuttingWide`: how far to each side the two side rays aim at that distance.
    pub wide: f32,
    /// `cswp_fCuttingForceImpulse`.
    pub impulse: f32,
    /// The cutting damage per second ([`CUTTING_DAMAGE_PER_SECOND`], or the deathmatch one).
    pub damage_per_second: f32,
    /// The sounds the file names.
    pub sounds: SawSoundFiles,
}

impl SawParams {
    /// The damage of one ray of one cut for an owner whose damage multiplier is `multiplier`.
    #[must_use]
    pub fn damage_of_a_ray(&self, multiplier: f32) -> f32 {
        (CUT_PERIOD * self.damage_per_second * multiplier).trunc()
    }
}

/// Read the saw's file (single player, or `deathmatch`).
///
/// # Errors
/// The file cannot be read or parsed, or it lacks the range or the width.
pub fn load_saw_params(vfs: &dyn Vfs, deathmatch: bool) -> Result<SawParams, String> {
    let path = weapon_params_path(CIRCULAR_SAW, deathmatch)
        .ok_or_else(|| "the circular saw has no parameter file".to_string())?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    // By position: range, width, impulse, then the six sounds.
    let num = |pos: usize| nth_member(&params.root, OWNER, pos).and_then(ParamValue::as_f64);
    let file = |pos: usize| {
        nth_member(&params.root, OWNER, pos)
            .and_then(ParamValue::as_file)
            .map(str::to_string)
    };
    Ok(SawParams {
        range: num(0).ok_or_else(|| format!("{}: no cutting range", path.as_str()))? as f32,
        wide: num(1).ok_or_else(|| format!("{}: no cutting width", path.as_str()))? as f32,
        impulse: num(2).unwrap_or(0.0) as f32,
        damage_per_second: if deathmatch {
            CUTTING_DAMAGE_PER_SECOND_DEATHMATCH
        } else {
            CUTTING_DAMAGE_PER_SECOND
        },
        sounds: SawSoundFiles {
            engine_start: file(3),
            engine_loop: file(4),
            engine_stop: file(5),
            cutting_start: file(6),
            cutting_loop: file(7),
            cutting_stop: file(8),
        },
    })
}

/// The three points the rays of a cut aim at: the middle one `range` ahead of `position`, then
/// the ones `wide` to its left and to its right.
#[must_use]
pub fn cut_points(position: Vec3, orientation: Quat, range: f32, wide: f32) -> [Vec3; 3] {
    let middle = position + orientation * Vec3::NEG_Z * range;
    let side = orientation * Vec3::X * wide;
    [middle, middle - side, middle + side]
}

/// What one ray of a cut met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SawRayHit {
    /// 0 the middle ray, 1 the left one, 2 the right one.
    pub ray: u8,
    /// Where it met it.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// Which way the ray ran (unit).
    pub direction: Vec3,
    /// The push on the body met (module docs).
    pub impulse: Vec3,
    /// The surface's physical material (the static level; 0 otherwise).
    pub material: PhysMaterialId,
    /// The moving collider met; `None` for the static level.
    pub collider: Option<ColliderId>,
    /// The damageable thing met, if it was one.
    pub target: Option<TargetId>,
    /// Whether this ray's damage killed it.
    pub killed: bool,
}

impl SawRayHit {
    /// This hit as a contact with a surface ([`crate::weapon_contact`]).
    #[must_use]
    pub fn touched(&self) -> Touched {
        Touched {
            point: self.point,
            normal: self.normal,
            direction: self.direction,
            material: self.material,
            collider: self.collider,
        }
    }
}

/// What one cut did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SawCut {
    /// Every ray that met something, in ray order.
    pub hits: Vec<SawRayHit>,
}

impl SawCut {
    /// What the middle ray met: the contact that is shown and heard.
    #[must_use]
    pub fn middle(&self) -> Option<&SawRayHit> {
        self.hits.iter().find(|h| h.ray == 0)
    }
}

/// One cut from `placement` (module docs). `owner` is who the damage is credited to,
/// `owner_exclude` the owner's own collider if the world has one, `damage_multiplier` the
/// owner's serious-damage multiplier.
pub fn cut(
    params: &SawParams,
    placement: Placement,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    world: &dyn SpatialQuery,
    targets: &mut [&mut dyn DamageTarget],
) -> SawCut {
    let filter = ignore_collider(owner_exclude);
    let amount = params.damage_of_a_ray(damage_multiplier);
    let points = cut_points(
        placement.position,
        placement.orientation,
        params.range,
        params.wide,
    );
    let mut out = SawCut::default();
    for (ray, point) in (0u8..).zip(points) {
        let to = point - placement.position;
        let length = to.length();
        let Some(direction) = to.try_normalize() else {
            continue;
        };
        let Some(hit) = ray_hit(world, placement.position, direction, length, &filter) else {
            continue;
        };
        let mut target = None;
        let mut killed = false;
        if let Some(t) = targets
            .iter_mut()
            .find(|t| crate::projectile::met(&***t, &hit))
        {
            target = Some(t.target_id());
            if amount != 0.0 {
                killed = t.receive_damage(DamageHit {
                    // T09-188: the ray's own push, which a prop's or a corpse's body takes.
                    impulse: Some(direction * params.impulse),
                    amount,
                    damage_type: DamageType::Cutting,
                    dealer: owner,
                    direction,
                    point: hit.point,
                });
            }
        }
        out.hits.push(SawRayHit {
            ray,
            point: hit.point,
            normal: hit.normal,
            direction,
            impulse: direction * params.impulse,
            material: hit.material,
            collider: hit.collider,
            target,
            killed,
        });
    }
    out
}

/// The view's shake while the saw cuts (`AlterViewOrigin`: the eye moves sideways and up on two
/// sine waves of different periods).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SawShake {
    amplitude: f32,
    left: f32,
}

impl SawShake {
    /// A cut just happened.
    pub fn note(&mut self, cut: &SawCut) {
        self.amplitude = if cut.middle().is_some() {
            SHAKE_ON_CONTACT
        } else {
            SHAKE_FREE
        };
        self.left = SHAKE_HOLD;
    }

    /// Let `dt` seconds pass.
    pub fn advance(&mut self, dt: f32) {
        self.left = (self.left - dt.max(0.0)).max(0.0);
    }

    /// The eye's offset (right, up) in metres at `time` seconds of play; zero when not cutting.
    #[must_use]
    pub fn offset(&self, time: f64) -> Vec2 {
        if self.left <= 0.0 {
            return Vec2::ZERO;
        }
        let wave = |period: f64| {
            let phase = (time / period).rem_euclid(1.0);
            (phase * std::f64::consts::TAU).sin() as f32 * self.amplitude * SHAKE_METRES
        };
        Vec2::new(wave(SHAKE_PERIODS.0), wave(SHAKE_PERIODS.1))
    }
}

/// The projectile of the blades' weapon file (module docs: nothing in the retail game can hold
/// that weapon).
///
/// # Errors
/// The weapon file or the projectile file it names cannot be read.
pub fn load_blades_projectile(vfs: &dyn Vfs, deathmatch: bool) -> Result<ProjectileClass, String> {
    let suffix = if deathmatch { "_DM" } else { "" };
    let path = VfsPath::new(&format!(
        "Content/SeriousSam2/Databases/EntityParams/CircularSawBladesWeapon{suffix}.ep"
    ))
    .map_err(|e| e.to_string())?;
    load_projectile_for_weapon_file(vfs, &path)
}

/// Throw one blade of `class` from `placement`: a projectile like any other (the file's own
/// flying speed, fire power 0).
pub fn throw_blade(
    class: ProjectileClass,
    placement: Placement,
    owner: TargetId,
    damage_multiplier: f32,
    projectiles: &mut ProjectileWorld,
) -> ProjectileId {
    projectiles.spawn(ProjectileSpawn {
        class,
        position: placement.position,
        direction: placement.orientation * Vec3::NEG_Z,
        launch_velocity: None,
        shooter_velocity: placement.velocity,
        fire_power: 0.0,
        owner,
        damage_multiplier,
        homing_target: None,
        max_bounces: 0,
    })
}

#[cfg(test)]
#[path = "circular_saw_tests.rs"]
mod tests;
