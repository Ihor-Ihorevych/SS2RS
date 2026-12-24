//! Loads a [`crate::projectile::ProjectileClass`] from the install's own `.ep` files (roadmap
//! T09-013, the data half of the projectile framework — same split as
//! [`crate::weapon_data`]/[`crate::weapon_state`]).
//!
//! **Scope: the four player weapons the roadmap line names** — the rocket launcher, the grenade
//! launcher, the cannon and the plasma rifle ([`load_projectile_for_weapon`]'s own doc comment
//! lists their weapon indices). A projectile file is found the way the real engine finds it: by
//! reading the *weapon's* own parameters file first and following its own
//! `bwp_pgppProjectileParams` member (`docs/re/weapon-classes.md` section 4.1, position 21 of
//! `SBaseWeaponParams`) to the projectile's `.ep` path, exactly as
//! `docs/re/projectile-launch.md` section 2.1 describes the owner puppet's launch functions doing
//! — never a hand-written, hard-coded path (the data's own folder name is inconsistently spelled
//! across versions, `docs/re/ep.md` section "Common_Projetctiles", so resolving it through the
//! weapon's own reference instead of guessing a literal path is also the more robust choice, not
//! just the clean-room one).
//!
//! [`load_projectile_class`] then reads [`crate::projectile::ProjectileClass`]'s fields by
//! position from `SBaseProjectileParams` (`docs/re/projectile-classes.md` section 4's 48+2-member
//! table; the same member-order rule `weapon_data.rs`'s own module docs already cite for the
//! weapon side) — see [`crate::projectile`]'s own module docs for which binary member each
//! position is and which numbers are provisional.
//!
//! [`load_launch_velocity`] (roadmap T09-035) reads the weapon's own `SBaseWeaponParams`
//! positions 15/16 (`docs/re/weapon-classes.md` section 4.1): the launch-velocity pair this
//! module's own docs originally left to T09-035, since it is a property of the **weapon**'s file,
//! not the projectile's.

use ss2_format_ep::{EntityParams, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

use crate::combat_fx::ProjectileSource;
use crate::free_body::Surface;
use crate::projectile::{DamageType, Pair, ProjectileClass, Push, SeekParams};
use crate::prop_hulls::{DEFAULT_MECHANISM, PropMechanism};
use crate::shot_down::{FlightHull, ShotDown};
use crate::weapon_data::{nth_member, weapon_params_path};

const PARAMS_OWNER: &str = "SBaseProjectileParams";

/// Position of `bwp_pgppProjectileParams` in `SBaseWeaponParams` (`docs/re/weapon-classes.md`
/// section 4.1, row 21: "the projectile parameter file; null means a hitscan weapon").
const WEAPON_PROJECTILE_MEMBER_POS: usize = 21;

/// The shape of the model of the projectile parameters file at `path` (`bp_pmcModel`, position 0).
pub(crate) fn body_of(vfs: &dyn Vfs, path: &str) -> Option<crate::hull::Hull> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    hull_of(vfs, &EntityParams::from_bytes(&bytes).ok()?)
}

fn hull_of(vfs: &dyn Vfs, params: &EntityParams) -> Option<crate::hull::Hull> {
    let read = |p: &str| vfs.read(&VfsPath::new(p).ok()?).ok();
    let model = nth_member(&params.root, PARAMS_OWNER, 0)?.as_file()?;
    crate::hull::Hull::from_model(&read(model)?, &read)
}

/// The hull the flight of the parameters' projectile is swept as (T09-814), with its model's
/// stretch (positions 7 and 8).
fn flight_hull_of(vfs: &dyn Vfs, params: &EntityParams) -> FlightHull {
    let read = |p: &str| vfs.read(&VfsPath::new(p).ok()?).ok();
    let shapes = nth_member(&params.root, PARAMS_OWNER, 0)
        .and_then(ParamValue::as_file)
        .and_then(read)
        .map(|bytes| crate::hull::primitives_from_model(&bytes, &read))
        .unwrap_or_default();
    let stretch = |pos| {
        nth_member(&params.root, PARAMS_OWNER, pos)
            .and_then(ParamValue::as_f64)
            .unwrap_or(1.0) as f32
    };
    FlightHull {
        stretch: (stretch(7), stretch(8)),
        ..flight_hull(&shapes)
    }
}

/// The hull of `shapes` that stands for the body in flight: of the one nearest the origin, a
/// sphere as it is; a capsule that lies along the flight as a ball of its radius (swept, it
/// covers the same way); one that lies across it as itself; a cylinder or a box as the ball that
/// fits in it (**stand-in**: a cylinder cannot be swept, and a disc's ball is its thickness).
fn flight_hull(shapes: &[crate::hull::Primitive]) -> FlightHull {
    let Some(shape) = shapes
        .iter()
        .min_by(|a, b| a.centre.length().total_cmp(&b.centre.length()))
    else {
        return FlightHull::default();
    };
    let [a, b, c] = shape.size;
    let (radius, half_height) = match shape.kind {
        0 => (a * 0.5, 0.0),
        2 => {
            let across = shape.axes[1].z.abs() < 0.9;
            let straight = ((b - a) * 0.5).max(0.0);
            (a * 0.5, if across { straight } else { 0.0 })
        }
        3 => (a.min(b) * 0.5, 0.0),
        _ => (a.min(b).min(c) * 0.5, 0.0),
    };
    FlightHull {
        // No smaller than the ball of a projectile without a hull: it would slip past more.
        radius: radius.max(crate::projectile::PROBE_RADIUS),
        half_height,
        axis: shape.axes[1],
        // A ball keeps no offset along the flight: it bursts at its origin, which one behind
        // would have carried through the wall.
        centre: if half_height > 0.0 {
            shape.centre
        } else {
            shape.centre.with_z(0.0)
        },
        stretch: (1.0, 1.0),
    }
}

/// The mass of the default mechanism of the parameters' model (`bp_pmcModel`, position 0).
fn mass_of(vfs: &dyn Vfs, params: &EntityParams) -> Option<f32> {
    let read = |p: &str| vfs.read(&VfsPath::new(p).ok()?).ok();
    let model = nth_member(&params.root, PARAMS_OWNER, 0)?.as_file()?;
    let mass = PropMechanism::read(&read(model)?, DEFAULT_MECHANISM, &read)
        .ok()?
        .mass;
    (mass.is_finite() && mass > 0.0).then_some(mass)
}

/// Read one [`ProjectileClass`] from the projectile parameters file at `path`.
///
/// # Errors
/// The file cannot be read or parsed, or it is missing `bp_fLifeTime` (the one member this loader
/// treats as required; every other member defaults the way `docs/re/projectile-classes.md` section
/// 4's own data table shows it most commonly stored, so a short or unusual file still loads
/// something usable rather than failing outright).
pub fn load_projectile_class(vfs: &dyn Vfs, path: &VfsPath) -> Result<ProjectileClass, String> {
    let bytes = vfs
        .read(path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    let num = |pos: usize| nth_member(&params.root, PARAMS_OWNER, pos).and_then(ParamValue::as_f64);
    let int = |pos: usize| nth_member(&params.root, PARAMS_OWNER, pos).and_then(ParamValue::as_i64);
    let pair = |lo: usize, hi: usize| Pair {
        at_zero: num(lo).unwrap_or(0.0) as f32,
        at_one: num(hi).unwrap_or(0.0) as f32,
    };
    // `bp_ulFlags` (position 1) is a discrete value, not a true bitmask: the data never has 3
    // (docs/re/projectile-classes.md invariant 2), so a file is PF_NONE (0), PF_FALLING (1) xor
    // PF_SEEK_TARGET (2), never both.
    let flags = int(1).unwrap_or(0);
    let life_time = num(24).ok_or_else(|| format!("{}: no bp_fLifeTime", path.as_str()))? as f32;
    let explodes_on_first_touch = int(27).unwrap_or(1) != 0;
    // Only a bouncing class and a falling one need their body's material: that of its model's
    // (`bp_pmcModel`, position 0) default mechanism.
    let material = (!explodes_on_first_touch || flags == 1)
        .then(|| {
            let model = nth_member(&params.root, PARAMS_OWNER, 0)?.as_file()?;
            let bytes = vfs.read(&VfsPath::new(model).ok()?).ok()?;
            Surface::of_model(vfs, &bytes)
        })
        .flatten()
        .unwrap_or(Surface::DEFAULT);
    // A class that bursts on its first touch takes only the density, for the water (T07-067).
    let body = if explodes_on_first_touch {
        Surface {
            density: material.density,
            ..Surface::DEFAULT
        }
    } else {
        material
    };
    // T09-415: what a force field's push is shared by.
    let mass = mass_of(vfs, &params).unwrap_or(0.0);
    // T09-785: a solid one with hit points can be shot out of the air.
    let of = |name: &str| params.root.find(name);
    let solid = of("gpp_pnProjectileNature").and_then(ParamValue::as_i64) == Some(0);
    let health = of("gpp_slHealth")
        .and_then(ParamValue::as_i64)
        .unwrap_or(-1);
    // T09-240: a solid one without hit points keeps its body, for the player's auto-aim.
    let mut shot_down = if solid {
        ShotDown {
            health: health.max(0) as f32,
            radius: hull_of(vfs, &params).map_or(crate::projectile::PROBE_RADIUS, |h| h.radius),
            ..ShotDown::default()
        }
    } else {
        ShotDown::default()
    };
    shot_down.hull = flight_hull_of(vfs, &params);
    Ok(ProjectileClass {
        push: Some({
            let of =
                |name, default| of(name).and_then(ParamValue::as_f64).unwrap_or(default) as f32;
            Push {
                impact: of("bp_fImpactForceImpulse", -1.0),
                impact_up: of("bp_fImpactForceImpulseUpRatio", 0.5),
                range: of("bp_fRangeForceImpulse", -1.0),
                range_up: of("bp_fRangeForceImpulseUpRatio", 0.5),
            }
        }),
        shot_down,
        piercing: {
            let power = |name| of(name).and_then(ParamValue::as_f64).unwrap_or(-1.0) as f32;
            Pair {
                at_zero: power("bp_slPiercingPowerMin"),
                at_one: power("bp_slPiercingPowerMax"),
            }
        },
        source: ProjectileSource::of(path.as_str()),
        mass,
        body,
        falls_under_gravity: flags == 1,
        homing: flags == 2,
        add_shooter_velocity: int(3).unwrap_or(0) != 0,
        horizontal_launch: int(4).unwrap_or(0) != 0,
        flying_speed: num(2).unwrap_or(0.0) as f32,
        life_time,
        ignore_launcher_period: num(25).unwrap_or(0.0) as f32,
        dont_explode_period: num(26).unwrap_or(0.0) as f32,
        explodes_on_first_touch,
        explodes_on_puppets: int(28).unwrap_or(1) != 0,
        direct_damage: pair(12, 13),
        area_damage: pair(16, 17),
        damage_hotspot: pair(20, 21),
        damage_falloff: pair(22, 23),
        damage_type: DamageType::from_raw(int(11).unwrap_or(-1)),
        range_damage_owner_multiplier: num(46).unwrap_or(1.0) as f32,
        direct_damage_owner_multiplier: num(47).unwrap_or(1.0) as f32,
        stop_seeking_distance: num(35).unwrap_or(0.0) as f32,
        seeking_angular_velocity_deg: num(36).unwrap_or(0.0) as f32,
        min_power_seeking_ratio: num(40).unwrap_or(1.0) as f32,
        seek: SeekParams {
            frequency: num(30).unwrap_or(0.0) as f32,
            prediction_ratio: num(31).unwrap_or(0.0) as f32,
            cone_deg: num(32).unwrap_or(0.0) as f32,
            ang_vs_dist_ratio: num(33).unwrap_or(0.0) as f32,
            max_distance: num(34).unwrap_or(0.0) as f32,
            more_times: int(39).unwrap_or(0) != 0,
            moved_period: num(37).unwrap_or(0.0) as f32,
            moved_ratio: num(38).unwrap_or(0.0) as f32,
        },
    })
}

/// Read the projectile class a player weapon launches: `weapon_index`'s own parameters file (single
/// player, or `deathmatch`), followed to the projectile file its own `bwp_pgppProjectileParams`
/// names. The roadmap line's four weapons: **6** (rocket launcher), **7** (grenade launcher), **8**
/// (plasma rifle), **10** (cannon) — [`crate::weapon_data::WEAPON_STEMS`] has the full index table.
///
/// # Errors
/// `weapon_index` has no parameter file, that file cannot be read or has no
/// `bwp_pgppProjectileParams` member (a hitscan weapon, or one the roadmap line does not cover),
/// or [`load_projectile_class`] fails on the file it names.
pub fn load_projectile_for_weapon(
    vfs: &dyn Vfs,
    weapon_index: u16,
    deathmatch: bool,
) -> Result<ProjectileClass, String> {
    let weapon_path = weapon_params_path(weapon_index, deathmatch)
        .ok_or_else(|| format!("weapon index {weapon_index} has no parameter file"))?;
    load_projectile_for_weapon_file(vfs, &weapon_path)
}

/// [`load_projectile_for_weapon`] for a weapon file that no weapon index names (the circular
/// saw's blades, [`crate::circular_saw`]).
///
/// # Errors
/// As [`load_projectile_for_weapon`].
pub fn load_projectile_for_weapon_file(
    vfs: &dyn Vfs,
    weapon_path: &VfsPath,
) -> Result<ProjectileClass, String> {
    let bytes = vfs
        .read(weapon_path)
        .map_err(|e| format!("{}: {e}", weapon_path.as_str()))?;
    let weapon_params =
        EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", weapon_path.as_str()))?;
    let projectile_path_str = nth_member(
        &weapon_params.root,
        "SBaseWeaponParams",
        WEAPON_PROJECTILE_MEMBER_POS,
    )
    .and_then(ParamValue::as_file)
    .ok_or_else(|| {
        format!(
            "{}: no bwp_pgppProjectileParams (not a projectile weapon?)",
            weapon_path.as_str()
        )
    })?;
    let projectile_path =
        VfsPath::new(projectile_path_str).map_err(|e| format!("{projectile_path_str}: {e}"))?;
    load_projectile_class(vfs, &projectile_path)
}

/// Position of `bwp_fLaunchVelocityMin`/`Max` in `SBaseWeaponParams` (`docs/re/weapon-classes.md`
/// section 4.1, rows 15/16: "speed of the launched projectile at no charge"/"at full charge").
const WEAPON_LAUNCH_VELOCITY_MIN_POS: usize = 15;
const WEAPON_LAUNCH_VELOCITY_MAX_POS: usize = 16;

/// Read `weapon_index`'s own launch-velocity pair: `(0.0, 0.0)` for every weapon but the grenade
/// launcher, the cannon and the zap gun (`docs/re/projectile-launch.md` invariant 1 — a weapon
/// with both members 0 always launches at the projectile file's own `bp_fFlyingSpeed`, i.e.
/// [`crate::projectile::ProjectileSpawn::launch_velocity`] of `None`).
///
/// # Errors
/// `weapon_index` has no parameter file, or that file cannot be read or parsed.
pub fn load_launch_velocity(
    vfs: &dyn Vfs,
    weapon_index: u16,
    deathmatch: bool,
) -> Result<(f32, f32), String> {
    let weapon_path = weapon_params_path(weapon_index, deathmatch)
        .ok_or_else(|| format!("weapon index {weapon_index} has no parameter file"))?;
    let bytes = vfs
        .read(&weapon_path)
        .map_err(|e| format!("{}: {e}", weapon_path.as_str()))?;
    let weapon_params =
        EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", weapon_path.as_str()))?;
    let num = |pos: usize| {
        nth_member(&weapon_params.root, "SBaseWeaponParams", pos)
            .and_then(ParamValue::as_f64)
            .unwrap_or(0.0) as f32
    };
    Ok((
        num(WEAPON_LAUNCH_VELOCITY_MIN_POS),
        num(WEAPON_LAUNCH_VELOCITY_MAX_POS),
    ))
}

#[cfg(test)]
#[path = "projectile_data_tests.rs"]
mod tests;
