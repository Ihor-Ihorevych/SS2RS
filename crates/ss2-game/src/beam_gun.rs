//! The beam gun (weapon 15, T09-015h): what one damage tick of the continuous beam reaches, and
//! the numbers around it. Pure logic over [`SpatialQuery`] and [`DamageTarget`], like
//! [`crate::hitscan`].
//!
//! **When it ticks.** The gun's part spins up like the minigun's (`bwp_fSpinUpTime`, 0.25 s,
//! 0.5 s in a deathmatch); at full speed the beam starts and deals damage at once and then every
//! `bwp_fDamageFrequency` while the trigger is held; plasma is drained every
//! `bwp_fDrainAmmoFrequency` and once more on release ([`crate::weapon_state`]).
//!
//! **What a tick reaches** (read in the decompiled `CBeamGunWeaponEntity::DoDamage`, the damage
//! expression from the machine code). The beam runs from the shooting placement for at most
//! `bwp_fMaxRange`. It goes through puppets and through props that have a health to break, up to
//! [`MAX_THINGS`] of them, and ends at the first other thing (a wall, a door). Along that length
//! a second ray of radius `bwp_fDamageRadius` damages what it meets: every puppet and prop, up to
//! [`MAX_THINGS`], ending at anything else. Each takes `bwp_slDamage` times the owner's damage
//! multiplier, truncated, of type `DMT_PLASMA`. Everything met plays the event
//! `bwp_idHitMaterialEffect` of its material; when nothing at all was met the effect
//! `bwp_pefEffect` plays at the beam's end.
//!
//! **Stand-ins.** The thick ray is five thin ones (the middle one and four the radius away from
//! it), since the collision queries have no swept sphere that goes through things. A prop goes
//! through while its model has a health of 0 or more (`GetPiercingProjectileResilience`, taken to
//! be that number). The original also skips a puppet that takes no damage from the shooter.
//!
//! **Not modelled:** the beam's own model in the world (the view's is `ss2-app`'s `beam_view`), the threat sound.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_physics::ballistics::ignore_collider;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, Hit, PhysMaterialId, SpatialQuery};
use ss2_vfs::Vfs;

use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::weapon_contact::Touched;
use crate::weapon_data::{nth_member, weapon_params_path};
use crate::weapon_fire::Placement;

/// The beam gun's `WeaponIndex`.
pub const BEAM_GUN: u16 = 15;

/// The most things the beam goes through, and the most a tick damages.
pub const MAX_THINGS: usize = 4;

const OWNER: &str = "SBeamGunWeaponParams";

/// The beam gun's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct BeamParams {
    /// `bwp_slDamage`: the damage of one tick.
    pub damage: f32,
    /// `bwp_fDamageFrequency`: seconds between ticks.
    pub damage_period: f32,
    /// `bwp_fDamageRadius`: the radius of the damaging ray.
    pub radius: f32,
    /// `bwp_fMaxRange`.
    pub range: f32,
    /// `bwp_fDrainAmmoFrequency`: seconds between two units of plasma.
    pub drain_period: f32,
    /// `bwp_pmcModel`: the model of the beam itself (`BeamLooping.mdl`), stretched along its length.
    pub model: Option<String>,
    /// `bwp_idHitMaterialEffect`: the material event played on what the beam meets.
    pub hit_event: String,
    /// `bwp_pefEffect`: the effect at the end of a beam that meets nothing.
    pub miss_effect: Option<String>,
    /// `bwp_idSoundTerm`'s sibling the code names itself: the model's sound event of the loop.
    pub loop_event: String,
    /// `bwp_idFirePressedSoundTerm`: the sound event as the beam starts.
    pub start_event: String,
    /// `bwp_idFireReleaseSoundTerm`: the sound event as the trigger is let go.
    pub stop_event: String,
}

impl BeamParams {
    /// The damage of one tick for an owner whose damage multiplier is `multiplier`.
    #[must_use]
    pub fn damage_of_a_tick(&self, multiplier: f32) -> f32 {
        (self.damage * multiplier).trunc()
    }
}

/// Read the beam gun's file (single player, or `deathmatch`).
///
/// # Errors
/// The file cannot be read or parsed, or lacks the damage, a period or the range.
pub fn load_beam_params(vfs: &dyn Vfs, deathmatch: bool) -> Result<BeamParams, String> {
    let path = weapon_params_path(BEAM_GUN, deathmatch)
        .ok_or_else(|| "the beam gun has no parameter file".to_string())?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    let member = |pos: usize| nth_member(&params.root, OWNER, pos);
    let num = |pos: usize, what: &str| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .ok_or_else(|| format!("{}: no {what}", path.as_str()))
    };
    let ident = |pos: usize, fallback: &str| match member(pos) {
        Some(ParamValue::Ident(name)) if !name.is_empty() => name.clone(),
        _ => fallback.to_string(),
    };
    // By position: damage, damage frequency, radius, range, drain frequency, model, hit effect,
    // miss effect, fire animation, sound term, pressed term, release term.
    Ok(BeamParams {
        damage: num(0, "damage")?,
        damage_period: num(1, "damage frequency")?,
        radius: num(2, "damage radius")?,
        range: num(3, "range")?,
        drain_period: num(4, "drain frequency")?,
        model: member(5).and_then(ParamValue::as_file).map(str::to_string),
        hit_event: ident(6, "BeamHit"),
        miss_effect: member(7).and_then(ParamValue::as_file).map(str::to_string),
        loop_event: ident(9, "Fire"),
        start_event: ident(10, "FireStart"),
        stop_event: ident(11, "FireStop"),
    })
}

/// What the beam met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamHit {
    /// Where.
    pub point: Vec3,
    /// The surface's normal there.
    pub normal: Vec3,
    /// The surface's physical material (the static level; 0 otherwise).
    pub material: PhysMaterialId,
    /// The moving collider met; `None` for the static level.
    pub collider: Option<ColliderId>,
    /// The damageable thing met, if it was one.
    pub target: Option<TargetId>,
    /// Whether this tick killed it.
    pub killed: bool,
}

impl BeamHit {
    /// This hit, met by a beam running along `direction`, as a contact with a surface
    /// ([`crate::weapon_contact`]).
    #[must_use]
    pub fn touched(&self, direction: Vec3) -> Touched {
        Touched {
            point: self.point,
            normal: self.normal,
            direction,
            material: self.material,
            collider: self.collider,
        }
    }
}

/// The effect files the beam can start (either file's miss effect), for a presentation layer to
/// read when a level loads.
#[must_use]
pub fn effect_files(vfs: &dyn Vfs) -> std::collections::BTreeSet<String> {
    [false, true]
        .into_iter()
        .filter_map(|deathmatch| load_beam_params(vfs, deathmatch).ok()?.miss_effect)
        .collect()
}

/// One damage tick of the beam.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeamTick {
    /// Where the beam starts.
    pub origin: Vec3,
    /// Which way it runs (unit).
    pub direction: Vec3,
    /// How long it is.
    pub length: f32,
    /// The effect that plays at the end of a beam that met nothing (the file's).
    pub miss_effect: Option<String>,
    /// What it met, nearest first.
    pub hits: Vec<BeamHit>,
}

impl BeamTick {
    /// Where the miss effect plays: the beam's end, when nothing was met.
    #[must_use]
    pub fn miss_point(&self) -> Option<Vec3> {
        self.hits
            .is_empty()
            .then(|| self.origin + self.direction * self.length)
    }

    /// Which way the miss effect faces: back along the beam.
    #[must_use]
    pub fn miss_rotation(&self) -> Quat {
        Quat::from_rotation_arc(Vec3::NEG_Z, -self.direction)
    }
}

fn target_of(targets: &[&mut dyn DamageTarget], hit: &Hit) -> Option<usize> {
    targets
        .iter()
        .position(|t| crate::projectile::met(&**t, hit))
}

/// How far the beam reaches (module docs): `range`, or less where the first thing it does not go
/// through is.
fn beam_length(
    world: &dyn SpatialQuery,
    ray: &Ray,
    range: f32,
    owner_exclude: Option<ColliderId>,
    targets: &[&mut dyn DamageTarget],
) -> f32 {
    let mut hits = Vec::new();
    world.raycast_all(ray, range, &ignore_collider(owner_exclude), &mut hits);
    let mut through: Vec<usize> = Vec::new();
    for hit in &hits {
        match target_of(targets, hit) {
            Some(t) if !targets[t].stops_beam() => {
                if !through.contains(&t) {
                    through.push(t);
                    if through.len() > MAX_THINGS {
                        break;
                    }
                }
            }
            _ => return hit.distance,
        }
    }
    range
}

/// One thing the damaging ray reaches: a target, the static level or another collider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    Target(usize),
    Static,
    Other(ColliderId),
}

/// Everything within `radius` of the beam up to `length`, each at its nearest, nearest first.
fn along_the_beam(
    world: &dyn SpatialQuery,
    placement: Placement,
    direction: Vec3,
    radius: f32,
    length: f32,
    owner_exclude: Option<ColliderId>,
    targets: &[&mut dyn DamageTarget],
) -> Vec<(Thing, Hit)> {
    let right = placement.orientation * Vec3::X * radius;
    let up = placement.orientation * Vec3::Y * radius;
    let mut found: Vec<(Thing, Hit)> = Vec::new();
    let mut hits = Vec::new();
    for offset in [Vec3::ZERO, right, -right, up, -up] {
        let Some(ray) = Ray::new(placement.position + offset, direction) else {
            continue;
        };
        hits.clear();
        world.raycast_all(
            &ray,
            length + radius,
            &ignore_collider(owner_exclude),
            &mut hits,
        );
        for hit in &hits {
            let thing = match (target_of(targets, hit), hit.collider) {
                (Some(t), _) => Thing::Target(t),
                (None, Some(c)) => Thing::Other(c),
                (None, None) => Thing::Static,
            };
            match found.iter_mut().find(|(t, _)| *t == thing) {
                // The middle ray comes first: its point is kept unless another one is nearer.
                Some(entry) => {
                    if hit.distance < entry.1.distance - 1e-3 {
                        entry.1 = *hit;
                    }
                }
                None => found.push((thing, *hit)),
            }
        }
    }
    found.sort_by(|a, b| a.1.distance.total_cmp(&b.1.distance));
    found
}

/// One damage tick from `placement` (module docs). `owner` is who the damage is credited to,
/// `owner_exclude` the owner's own collider if the world has one.
pub fn tick(
    params: &BeamParams,
    placement: Placement,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    world: &dyn SpatialQuery,
    targets: &mut [&mut dyn DamageTarget],
) -> BeamTick {
    let direction = (placement.orientation * Vec3::NEG_Z)
        .try_normalize()
        .unwrap_or(Vec3::NEG_Z);
    let range = params.range.max(0.0);
    let Some(ray) = Ray::new(placement.position, direction) else {
        return BeamTick::default();
    };
    let length = beam_length(world, &ray, range, owner_exclude, targets);
    let amount = params.damage_of_a_tick(damage_multiplier);
    let mut out = BeamTick {
        origin: placement.position,
        direction,
        length,
        miss_effect: params.miss_effect.clone(),
        hits: Vec::new(),
    };
    let found = along_the_beam(
        world,
        placement,
        direction,
        params.radius,
        length,
        owner_exclude,
        targets,
    );
    for (thing, hit) in found.into_iter().take(MAX_THINGS) {
        let mut met = BeamHit {
            point: hit.point,
            normal: hit.normal,
            material: hit.material,
            collider: hit.collider,
            target: None,
            killed: false,
        };
        if let Thing::Target(t) = thing {
            let target = &mut targets[t];
            met.target = Some(target.target_id());
            if amount != 0.0 {
                met.killed = target.receive_damage(DamageHit {
                    impulse: None,
                    amount,
                    damage_type: DamageType::Plasma,
                    dealer: owner,
                    direction,
                    point: hit.point,
                });
            }
            out.hits.push(met);
        } else {
            out.hits.push(met);
            break;
        }
    }
    out
}

#[cfg(test)]
#[path = "beam_gun_tests.rs"]
mod tests;
