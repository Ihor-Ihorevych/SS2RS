//! **Carry-over**: what of a player's state crosses the boundary between two levels.
//!
//! **Spec**: `player-rules.md` and `help-digest.md` say that a *chapter* holds the player's **start inventory** (weapons, ammo, health, armor,
//! preferred weapon); they say nothing about what a player takes from one level into the next. **Chosen**: a player who is alive carries health,
//! armor, weapons, ammo and items, and the next level raises each of them to the next chapter's start inventory where it is lower
//! ([`PlayerCarry::merged_with_floor`]): the better of what they have and what the chapter gives.
//!
//! The shape of the inventory is a plain map of string key to count; this module does not know what a key means (a weapon, an ammunition type, a
//! key card), nor any cap on a count (the player entity, T09-006, owns the caps).

use std::collections::BTreeMap;

/// The most entries of one map (weapons, ammo or items) of one player.
pub const MAX_ENTRIES: usize = 256;
/// The longest key of a map, in bytes.
pub const MAX_KEY_LEN: usize = 64;

/// Why a value was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarryError {
    /// A key that is empty, longer than [`MAX_KEY_LEN`] or has a control character.
    BadKey {
        /// Which map (`weapons`, `ammo`, `items`, `preferred weapon`).
        map: &'static str,
    },
    /// More than [`MAX_ENTRIES`] entries.
    TooManyEntries {
        /// Which map.
        map: &'static str,
    },
    /// An entry with a count of zero (an absent key is how "none" is written).
    ZeroCount {
        /// Which map.
        map: &'static str,
    },
    /// The preferred weapon is not among the weapons.
    PreferredNotOwned,
}

impl std::fmt::Display for CarryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadKey { map } => write!(
                f,
                "a key of {map} is empty, too long or has a control character"
            ),
            Self::TooManyEntries { map } => write!(f, "too many entries in {map}"),
            Self::ZeroCount { map } => write!(f, "an entry of {map} has a count of zero"),
            Self::PreferredNotOwned => f.write_str("the preferred weapon is not among the weapons"),
        }
    }
}

impl std::error::Error for CarryError {}

/// What a player carries (and what a chapter's start inventory holds): the same shape.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerCarry {
    /// Health points.
    pub health: u32,
    /// Armor points.
    pub armor: u32,
    /// The weapon in hand when the level ended, which must be one of `weapons`.
    pub preferred_weapon: Option<String>,
    /// Weapons owned, key to count (1 for a single weapon, 2 for a pair).
    pub weapons: BTreeMap<String, u32>,
    /// Ammunition, key (the ammunition type) to rounds.
    pub ammo: BTreeMap<String, u32>,
    /// Everything else (key cards, stored power-ups), key to count.
    pub items: BTreeMap<String, u32>,
}

fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= MAX_KEY_LEN && !k.chars().any(char::is_control)
}

fn check_map(name: &'static str, m: &BTreeMap<String, u32>) -> Result<(), CarryError> {
    if m.len() > MAX_ENTRIES {
        return Err(CarryError::TooManyEntries { map: name });
    }
    for (k, v) in m {
        if !valid_key(k) {
            return Err(CarryError::BadKey { map: name });
        }
        if *v == 0 {
            return Err(CarryError::ZeroCount { map: name });
        }
    }
    Ok(())
}

fn raise(base: &BTreeMap<String, u32>, floor: &BTreeMap<String, u32>) -> BTreeMap<String, u32> {
    let mut out = base.clone();
    for (k, v) in floor {
        let e = out.entry(k.clone()).or_insert(0);
        *e = (*e).max(*v);
    }
    out
}

impl PlayerCarry {
    /// Check the limits.
    ///
    /// # Errors
    /// The first problem, see [`CarryError`].
    pub fn validate(&self) -> Result<(), CarryError> {
        check_map("weapons", &self.weapons)?;
        check_map("ammo", &self.ammo)?;
        check_map("items", &self.items)?;
        if let Some(w) = &self.preferred_weapon {
            if !valid_key(w) {
                return Err(CarryError::BadKey {
                    map: "preferred weapon",
                });
            }
            if !self.weapons.contains_key(w) {
                return Err(CarryError::PreferredNotOwned);
            }
        }
        Ok(())
    }

    /// `CarryFloor`: this state raised to `floor` where it is lower: health and armor are the larger of the two, each key of the
    /// maps has the larger count. The preferred weapon is the floor's when it names one, else this player's
    /// (`docs/re/chapter-restore-players.md` section 2.3: the chapter's preferred weapon is selected last).
    #[must_use]
    pub fn merged_with_floor(&self, floor: &Self) -> Self {
        Self {
            health: self.health.max(floor.health),
            armor: self.armor.max(floor.armor),
            preferred_weapon: floor
                .preferred_weapon
                .clone()
                .or_else(|| self.preferred_weapon.clone()),
            weapons: raise(&self.weapons, &floor.weapons),
            ammo: raise(&self.ammo, &floor.ammo),
            items: raise(&self.items, &floor.items),
        }
    }
}

#[cfg(test)]
#[path = "carry_tests.rs"]
mod tests;
