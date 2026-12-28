//! Loads a [`crate::hitscan::ScatterClass`] from the install's own `.ep` files (roadmap T09-035,
//! the data half of hitscan firing — same split as [`crate::weapon_data`]/[`crate::weapon_state`]
//! and [`crate::projectile_data`]/[`crate::projectile`]).
//!
//! **Scope: the six hitscan weapons** (`docs/re/hitscan-shot.md` section 1): the Colt, the Uzi,
//! the minigun, the auto shotgun, the double shotgun and the sniper.
//!
//! [`load_hitscan_for_weapon`] reads the weapon's own parameters file (`deathmatch` selects the
//! `_dm` file, exactly like [`crate::weapon_data::load_weapon`]) twice over:
//!
//! - the **positional** `SBaseScatterWeaponParams` members every one of the six shares
//!   (`docs/re/weapon-classes.md` section 4.2's 9-member table, the same member-order rule
//!   [`crate::weapon_data::nth_member`] already uses) — the scatter distance and the two radii,
//!   and the range;
//! - the **named** members each weapon's own derived class adds on top (section 4.3: these
//!   members, unlike the positional ones, keep their real name in the data) — the per-pellet
//!   damage (`cwp_slBulletDamage`, `uwp_slBulletDamage`, …) and, for the two shotguns only, the
//!   pellet count (`aswp_ctBullets`/`dswp_ctBullets`) and the pattern stretch
//!   (`bswp_vPatternStretch`, itself positional at `SBaseScatterWeaponParams` position 4).
//!
//! **Not loaded from the data at all** (module docs of [`crate::hitscan`]): the damage type
//! (`docs/re/hitscan-shot.md` section 1's table — a value the weapon's own `OnCreate` hard-codes,
//! not an `.ep` member, so this loader restates it the same way
//! [`crate::weapon_data`]'s charging/spin-up/discrete-power flags are restated, not read);
//! `en_fRayRadius`, the impulse pair and the bullet velocity (not modelled, module docs); the
//! sniper's zoomed damage (`swp_slBulletDamageInZoomMode`: always the unzoomed `swp_slBulletDamage`
//! here, since zooming is not wired into the app yet); the two pellet-pattern **tables**
//! themselves (`PATTERN_AUTO_SHOTGUN`/`PATTERN_DOUBLE_SHOTGUN` below), which are static tables in
//! the binary (`docs/re/hitscan-shot.md` section 2.4), not `.ep` data, so they are literal
//! constants copied from that section's own table rather than read from any file.

use ss2_format_ep::{EntityParams, ParamValue};
use ss2_vfs::Vfs;

use crate::hitscan::ScatterClass;
use crate::projectile::DamageType;
use crate::weapon_data::{nth_member, weapon_params_path};

const SCATTER_OWNER: &str = "SBaseScatterWeaponParams";

/// The auto shotgun's 7-entry pellet pattern (`docs/re/hitscan-shot.md` section 2.4): offsets `(x
/// right, y up)` in tangent units at one metre, before the stretch.
const PATTERN_AUTO_SHOTGUN: [(f32, f32); 7] = [
    (-0.06, 0.02),
    (0.00, 0.02),
    (0.06, 0.02),
    (-0.08, -0.02),
    (-0.02, -0.02),
    (0.02, -0.02),
    (0.08, -0.02),
];

/// The double shotgun's 14-entry pellet pattern (same source).
const PATTERN_DOUBLE_SHOTGUN: [(f32, f32); 14] = [
    (-0.09, 0.045),
    (0.00, 0.045),
    (0.09, 0.045),
    (-0.12, 0.015),
    (-0.03, 0.015),
    (0.03, 0.015),
    (0.12, 0.015),
    (-0.09, -0.015),
    (0.00, -0.015),
    (0.09, -0.015),
    (-0.12, -0.045),
    (-0.03, -0.045),
    (0.03, -0.045),
    (0.12, -0.045),
];

/// The most pellets one shot of a weapon fires: the retail weapons fire a few dozen at most, and a file that says billions
/// (a mod, a slip of a digit) would otherwise set aside memory for all of them and loop through them.
pub const MOST_PELLETS: u32 = 1000;

/// A pellet count out of a file: never negative, never above [`MOST_PELLETS`].
fn pellets_from(value: f64) -> u32 {
    (value.max(0.0) as u32).min(MOST_PELLETS)
}

/// How to read one hitscan weapon's own damage/pellet members, which `docs/re/weapon-classes.md`
/// section 4.3 says keep their real name in the data (unlike the positional base-class members),
/// plus the fixed facts no `.ep` member carries at all (the damage type, section 1's table).
struct HitscanFixed {
    index: u16,
    /// The weapon's own derived parameter class, the `owner` of its named members.
    class_name: &'static str,
    damage_member: &'static str,
    /// `None` for the four weapons whose pellet count is "1 (fixed in code)" — none of their
    /// classes carries a pellet-count member at all (section 2.3's table).
    pellets_member: Option<&'static str>,
    /// Empty for the four weapons with no pattern.
    pattern: &'static [(f32, f32)],
    damage_type: DamageType,
}

const HITSCAN_FIXED: &[HitscanFixed] = &[
    HitscanFixed {
        index: 12, // Colt
        class_name: "SColtWeaponParams",
        damage_member: "cwp_slBulletDamage",
        pellets_member: None,
        pattern: &[],
        damage_type: DamageType::Bullet,
    },
    HitscanFixed {
        index: 4, // Uzi
        class_name: "SUziWeaponParams",
        damage_member: "uwp_slBulletDamage",
        pellets_member: None,
        pattern: &[],
        damage_type: DamageType::Bullet,
    },
    HitscanFixed {
        index: 5, // minigun
        class_name: "SMiniGunWeaponParams",
        damage_member: "mgwp_slBulletDamage",
        pellets_member: None,
        pattern: &[],
        damage_type: DamageType::Bullet,
    },
    HitscanFixed {
        index: 2, // auto shotgun
        class_name: "SAutoShotgunWeaponParams",
        damage_member: "aswp_slBulletDamage",
        pellets_member: Some("aswp_ctBullets"),
        pattern: &PATTERN_AUTO_SHOTGUN,
        damage_type: DamageType::Slug,
    },
    HitscanFixed {
        index: 3, // double shotgun
        class_name: "SDoubleShotgunWeaponParams",
        damage_member: "dswp_slBulletDamage",
        pellets_member: Some("dswp_ctBullets"),
        pattern: &PATTERN_DOUBLE_SHOTGUN,
        damage_type: DamageType::Slug,
    },
    HitscanFixed {
        index: 13, // sniper
        class_name: "SSniperWeaponParams",
        damage_member: "swp_slBulletDamage",
        pellets_member: None,
        pattern: &[],
        damage_type: DamageType::SniperBullet,
    },
];

/// The first two numbers of a `Vector3f`-shaped member (`docs/re/ep-schema.md`'s `Vector3f`: an
/// owned object of floats, the same shape `ss2-app`'s `viewmodel.rs` reads for the weapon's own
/// view placement), or `(1.0, 1.0)` when the member is missing or not shaped that way (harmless:
/// a missing stretch only matters for a weapon with a pattern, and both retail pattern weapons
/// carry theirs).
fn stretch_member(value: Option<&ParamValue>) -> (f32, f32) {
    let Some(obj) = value.and_then(ParamValue::as_object) else {
        return (1.0, 1.0);
    };
    let mut floats = obj.members.iter().filter_map(|m| m.value.as_f64());
    match (floats.next(), floats.next()) {
        (Some(x), Some(y)) => (x as f32, y as f32),
        _ => (1.0, 1.0),
    }
}

/// The ray radius a weapon gives its shooter (`docs/re/hitscan-shot.md`, summary point 5): the
/// sniper's ray is thin, deathmatch narrows the Colt's and the shotguns'.
fn ray_radius(weapon_index: u16, deathmatch: bool) -> f32 {
    match (weapon_index, deathmatch) {
        (13, _) => 0.0,
        (12, true) => 0.1,
        (2 | 3, true) => 0.3,
        _ => 0.5,
    }
}

/// Read one [`ScatterClass`] from `weapon_index`'s own parameters file (single player, or
/// `deathmatch` deathmatch).
///
/// # Errors
/// `weapon_index` is not one of the six hitscan weapons, it has no parameter file, that file
/// cannot be read or parsed, or it is missing its own damage member (the one thing this loader
/// treats as required — every positional member defaults the way `docs/re/hitscan-shot.md`
/// section 2.2's shooter-constructor defaults show it, so a short or unusual file still loads
/// something usable).
pub fn load_hitscan_for_weapon(
    vfs: &dyn Vfs,
    weapon_index: u16,
    deathmatch: bool,
) -> Result<ScatterClass, String> {
    let fixed = HITSCAN_FIXED
        .iter()
        .find(|f| f.index == weapon_index)
        .ok_or_else(|| format!("weapon index {weapon_index} is not a hitscan weapon"))?;
    let path = weapon_params_path(weapon_index, deathmatch)
        .ok_or_else(|| format!("weapon index {weapon_index} has no parameter file"))?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{}: {e}", path.as_str()))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))?;
    let num =
        |pos: usize| nth_member(&params.root, SCATTER_OWNER, pos).and_then(ParamValue::as_f64);

    let scatter_distance = num(1).unwrap_or(10.0) as f32;
    let radius_min = num(2).unwrap_or(0.0) as f32;
    let radius_max = num(3).unwrap_or(0.0) as f32;
    let stretch = stretch_member(nth_member(&params.root, SCATTER_OWNER, 4));
    let range = num(6).unwrap_or(100.0) as f32;

    let damage = params
        .root
        .get(fixed.class_name, fixed.damage_member)
        .and_then(ParamValue::as_f64)
        .ok_or_else(|| format!("{}: no {}", path.as_str(), fixed.damage_member))?
        as f32;
    let pellets = match fixed.pellets_member {
        None => 1,
        Some(name) => params
            .root
            .get(fixed.class_name, name)
            .and_then(ParamValue::as_f64)
            .map(pellets_from)
            .unwrap_or(1),
    };

    Ok(ScatterClass {
        pellets,
        damage,
        damage_type: fixed.damage_type,
        scatter_distance,
        radius_min,
        radius_max,
        pattern: fixed.pattern,
        stretch,
        range,
        ray_radius: ray_radius(weapon_index, deathmatch),
    })
}

#[cfg(test)]
#[path = "hitscan_data_tests.rs"]
mod tests;
