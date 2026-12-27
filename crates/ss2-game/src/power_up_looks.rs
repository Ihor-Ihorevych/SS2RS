//! What a power-up looks like on the player who has it (roadmap T04-164): a material laid over the body and the weapons
//! in the hands, and a particle effect at the feet, both from `PowerUpEffects.rsc`.
//!
//! Studied in the original's behaviour and written here as our own code. While a power-up is active its material is one
//! of the layers of the player's look. The layers are sorted by their rank; one that is worn *instead of* the player's
//! own materials takes the place of those and of every layer below it, any other is drawn over what is below. The
//! same look is on the body and on the weapon in each hand, so the player's own view shows it too. The body's shadow is
//! drawn as long as every active power-up allows one.
//!
//! The retail file: the invulnerable player is chrome (rank 110) and the invisible one glass, without a shadow (rank
//! 120), both instead of their own look; the damage power-up is glowing magma over whatever is there (rank 130), with
//! sparks; the speed one is an effect alone. The jump and score power-ups show nothing.

use std::collections::BTreeSet;

use ss2_format_ep::{ParamObject, ParamValue};
use ss2_format_rsc::ResourceDatabase;
use ss2_vfs::{Vfs, VfsPath};

use crate::items::PowerUpIndex;

const EFFECTS: &str = "Content/SeriousSam2/Databases/PowerUpEffects.rsc";

/// A material worn while a power-up is active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WornMaterial {
    /// The `.mtr` file.
    pub path: String,
    /// It is worn instead of the wearer's own materials and of every layer of a lower rank; else it is drawn over them.
    pub instead: bool,
    /// Where it is among the layers: a higher one is drawn later.
    pub rank: i64,
}

/// What one power-up looks like.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerUpLook {
    /// The power-up.
    pub power_up: PowerUpIndex,
    /// The material it puts on the player.
    pub material: Option<WornMaterial>,
    /// The particle effect that plays at the player's feet, a `.pfx` file.
    pub effect: Option<String>,
    /// Whether the player has a shadow with it.
    pub shadow: bool,
}

/// What a player wears: which looks of the list, and what of the player's own is left.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worn {
    /// The first of `layers` takes the place of the player's own materials.
    pub instead: bool,
    /// The looks whose materials are drawn, by their place in the list, the lowest first.
    pub layers: Vec<usize>,
}

impl Worn {
    /// Whether the player looks as without any power-up.
    #[must_use]
    pub fn is_nothing(&self) -> bool {
        self.layers.is_empty()
    }
}

/// What a player with the `active` power-ups wears of `looks`.
#[must_use]
pub fn worn(looks: &[PowerUpLook], active: &[PowerUpIndex]) -> Worn {
    let mut layers: Vec<(usize, &WornMaterial)> = looks
        .iter()
        .enumerate()
        .filter(|(_, look)| active.contains(&look.power_up))
        .filter_map(|(i, look)| Some((i, look.material.as_ref()?)))
        .collect();
    layers.sort_by_key(|(_, material)| material.rank);
    let last_instead = layers.iter().rposition(|(_, material)| material.instead);
    let from = last_instead.unwrap_or(0);
    Worn {
        instead: last_instead.is_some(),
        layers: layers[from..].iter().map(|(i, _)| *i).collect(),
    }
}

/// Whether a player with the `active` power-ups has a shadow.
#[must_use]
pub fn casts_shadow(looks: &[PowerUpLook], active: &[PowerUpIndex]) -> bool {
    looks
        .iter()
        .all(|look| look.shadow || !active.contains(&look.power_up))
}

/// The looks of the `PowerUpEffects.rsc` that `vfs` serves (a mod may bring its own).
///
/// # Errors
/// The file is missing or does not parse.
pub fn read(vfs: &dyn Vfs) -> Result<Vec<PowerUpLook>, String> {
    let path = VfsPath::new(EFFECTS).map_err(|e| e.to_string())?;
    let bytes = vfs.read(&path).map_err(|e| format!("{EFFECTS}: {e}"))?;
    let db = ResourceDatabase::from_bytes(&bytes).map_err(|e| e.to_string())?;
    let list = db
        .root
        .get("CPowerUpEffectDatabase", "1")
        .and_then(ParamValue::as_list)
        .ok_or_else(|| format!("{EFFECTS}: no list of effects"))?;
    Ok(list
        .iter()
        .filter_map(|value| look_of(value.as_object()?))
        .collect())
}

/// [`read`], or no looks with a warning when it fails: the power-ups work as ever and nobody sees them.
#[must_use]
pub fn read_or_none(vfs: &dyn Vfs) -> Vec<PowerUpLook> {
    read(vfs).unwrap_or_else(|e| {
        tracing::warn!("what the power-ups look like: {e}");
        Vec::new()
    })
}

/// The particle effects of the power-ups, for a presentation layer to read when a level loads.
#[must_use]
pub fn effect_files(vfs: &dyn Vfs) -> BTreeSet<String> {
    let looks = read_or_none(vfs);
    looks.into_iter().filter_map(|look| look.effect).collect()
}

/// The power-ups with the `numbers` of a list like `3,5`, as `PowerUpEffects.rsc` numbers them; others are left out.
#[must_use]
pub fn numbered(numbers: &str) -> Vec<PowerUpIndex> {
    let numbers = numbers.split(',').filter_map(|n| n.trim().parse().ok());
    numbers
        .filter_map(|n: usize| PowerUpIndex::ALL.get(n).copied())
        .collect()
}

/// One entry of the file; `None` for one of no power-up there is.
fn look_of(entry: &ParamObject) -> Option<PowerUpLook> {
    let member = |name: &str| entry.get("CPowerUpEffect", name);
    let number = member("1").and_then(ParamValue::as_i64)?;
    let power_up = *PowerUpIndex::ALL.get(usize::try_from(number).ok()?)?;
    let material = member("2").and_then(ParamValue::as_object);
    Some(PowerUpLook {
        power_up,
        material: material.and_then(material_of),
        effect: member("3").and_then(ParamValue::as_file).map(str::to_owned),
        shadow: member("4").and_then(ParamValue::as_i64) != Some(0),
    })
}

/// The material of an entry; `None` for one that names no file.
fn material_of(component: &ParamObject) -> Option<WornMaterial> {
    let member = |name: &str| component.get("CMaterialComponent", name);
    let number = |name: &str| member(name).and_then(ParamValue::as_i64).unwrap_or(0);
    Some(WornMaterial {
        path: member("4").and_then(ParamValue::as_file)?.to_owned(),
        instead: number("1") != 0,
        rank: number("2"),
    })
}

#[cfg(test)]
#[path = "power_up_looks_tests.rs"]
mod tests;
