//! The player's own vitals (roadmap T09-006): health and armour, death, and respawn with a
//! chapter's start values. `crate::entities::apply_armor_split`/[`crate::entities::
//! apply_damage_to_player`] (T09-001) already implement the armour-absorption split and the
//! difficulty-scaled player-damage path; this module is the state those functions mutate for a
//! live [`crate::play::PlaySession`], plus the caps a pickup or a heal must respect.
//!
//! ## Numbers, by source
//!
//! - **Spec**: the nominal (un-boosted) player health is **100**
//!   (`docs/re/player-rules.md`'s own test vector; `docs/re/players-session-classes.md`'s
//!   `GetNominalHealth`, read independently, agrees). The health **ceiling** a pickup or a heal
//!   may raise health to is **200** (`players-session-classes.md` section 7.2's
//!   `GetInitialMaxHealth`).
//! - **Chosen** (no reading resolves a player-specific number, `docs/re/item-classes-vitals.md`
//!   open question 2: "the player's maximum health and armor at start" is still open for
//!   armour): the armour ceiling is taken as **200** too, by analogy with the armour item
//!   classes' own largest size (`SArmorItemXXLEntity` gives 200,
//!   `docs/re/item-classes-vitals.md`). A chapter that grants no explicit start armour (no
//!   `CChapterInfoEntity` found, or a non-positive value) starts the player with **no** armour —
//!   the data's own silence on a default, `docs/re/player-rules.md`: "a chapter sets the
//!   player's start inventory (weapons, ammo, health, armor ...)".
//!
//! ## Death and respawn
//!
//! [`PlayerVitals::apply_damage`] marks the player dead once health reaches zero, mirroring
//! `docs/re/puppet-damage.md` section 1 invariant 4: a second hit on an already-dead player
//! changes nothing further. [`crate::play::PlaySession::respawn`] is what actually gives the
//! player a fresh [`PlayerVitals::spawn`] at the level's nearest `CChapterInfoEntity`
//! (`crate::entities::GameplayWorld::nearest_player_start`) — this module only holds the numbers,
//! not the level lookup.

use crate::difficulty::Modifiers;
use crate::entities::apply_damage_to_player;

/// Spec: the nominal player health (module docs).
pub const NOMINAL_HEALTH: f32 = 100.0;
/// Spec: the health ceiling a pickup or a heal may raise health to (module docs).
pub const MAX_HEALTH: f32 = 200.0;
/// Chosen: the armour ceiling (module docs).
pub const MAX_ARMOR: f32 = 200.0;
/// Chosen: the default starting armour when no chapter info entity says otherwise (module docs).
pub const DEFAULT_START_ARMOR: f32 = 0.0;

/// The player's current health and armour, and whether they are alive. Built only by
/// [`Self::spawn`], so a `PlayerVitals` is always in range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerVitals {
    health: f32,
    armor: f32,
    alive: bool,
}

impl PlayerVitals {
    /// A fresh spawn or respawn: `start_health`/`start_armor` clamped into `[0, MAX_HEALTH]`/
    /// `[0, MAX_ARMOR]` (a chapter info whose own numbers are somehow out of range never breaks
    /// the cap). A non-finite or non-positive `start_health` becomes [`NOMINAL_HEALTH`] instead
    /// (defends against a record with no `en_slHealth` member, which reads as `0.0`,
    /// `docs/ENTITIES.md`'s own "missing property" rule — a player cannot start dead); a
    /// non-finite or non-positive `start_armor` becomes [`DEFAULT_START_ARMOR`] (no armour).
    #[must_use]
    pub fn spawn(start_health: f32, start_armor: f32) -> Self {
        let health = if start_health.is_finite() && start_health > 0.0 {
            start_health.min(MAX_HEALTH)
        } else {
            NOMINAL_HEALTH
        };
        let armor = if start_armor.is_finite() && start_armor > 0.0 {
            start_armor.min(MAX_ARMOR)
        } else {
            DEFAULT_START_ARMOR
        };
        Self {
            health,
            armor,
            alive: true,
        }
    }

    /// Current health.
    #[must_use]
    pub const fn health(&self) -> f32 {
        self.health
    }

    /// Current armour.
    #[must_use]
    pub const fn armor(&self) -> f32 {
        self.armor
    }

    /// Whether the player is alive (false once health has reached zero, until the caller
    /// respawns them with a fresh [`Self::spawn`]).
    #[must_use]
    pub const fn is_alive(&self) -> bool {
        self.alive
    }

    /// Apply one hit of `raw_damage` through [`apply_damage_to_player`] (module docs): does
    /// nothing and returns `false` once already dead — a second hit on a corpse cannot lower
    /// health/armour further, `docs/re/puppet-damage.md` section 1 invariant 4. Returns whether
    /// this hit was fatal.
    pub fn apply_damage(&mut self, modifiers: &Modifiers, raw_damage: f32) -> bool {
        if !self.alive {
            return false;
        }
        let dead = apply_damage_to_player(modifiers, raw_damage, &mut self.health, &mut self.armor);
        if dead {
            self.alive = false;
        }
        dead
    }

    /// Heal by `amount`, clamped at [`MAX_HEALTH`]. Does nothing to a dead player, and `amount`
    /// at or below zero or non-finite does nothing either (no partial/negative heal).
    pub fn heal(&mut self, amount: f32) {
        if !self.alive || !amount.is_finite() || amount <= 0.0 {
            return;
        }
        self.health = (self.health + amount).min(MAX_HEALTH);
    }

    /// Add armour, clamped at [`MAX_ARMOR`]. Does nothing to a dead player, and `amount` at or
    /// below zero or non-finite does nothing either.
    pub fn add_armor(&mut self, amount: f32) {
        if !self.alive || !amount.is_finite() || amount <= 0.0 {
            return;
        }
        self.armor = (self.armor + amount).min(MAX_ARMOR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difficulty::{Difficulty, DifficultyTable};

    fn normal() -> Modifiers {
        *DifficultyTable::PC.get(Difficulty::Normal)
    }

    #[test]
    fn spawn_uses_the_given_start_values_clamped_to_the_caps() {
        let v = PlayerVitals::spawn(80.0, 25.0);
        assert_eq!((v.health(), v.armor(), v.is_alive()), (80.0, 25.0, true));

        // Over the ceiling: clamped, not rejected.
        let v = PlayerVitals::spawn(500.0, 500.0);
        assert_eq!((v.health(), v.armor()), (MAX_HEALTH, MAX_ARMOR));
    }

    #[test]
    fn spawn_without_usable_numbers_falls_back_to_the_defaults() {
        for bad_health in [0.0, -10.0, f32::NAN, f32::INFINITY] {
            let v = PlayerVitals::spawn(bad_health, 10.0);
            assert_eq!(v.health(), NOMINAL_HEALTH, "{bad_health}");
        }
        for bad_armor in [0.0, -10.0, f32::NAN, f32::INFINITY] {
            let v = PlayerVitals::spawn(100.0, bad_armor);
            assert_eq!(v.armor(), DEFAULT_START_ARMOR, "{bad_armor}");
        }
    }

    #[test]
    fn apply_damage_matches_the_armour_split_and_kills_at_zero_health() {
        let mut v = PlayerVitals::spawn(100.0, 50.0);
        // The spec's own 50-damage/Normal test vector: armour 17, health 83.
        let dead = v.apply_damage(&normal(), 50.0);
        assert_eq!((v.health(), v.armor(), dead), (83.0, 17.0, false));
        assert!(v.is_alive());

        let mut v = PlayerVitals::spawn(10.0, 0.0);
        let dead = v.apply_damage(&normal(), 999.0);
        assert!(dead);
        assert!(!v.is_alive());
        assert_eq!((v.health(), v.armor()), (0.0, 0.0));
    }

    #[test]
    fn a_dead_player_takes_no_further_damage() {
        let mut v = PlayerVitals::spawn(10.0, 0.0);
        assert!(v.apply_damage(&normal(), 10.0));
        let before = v;
        assert!(
            !v.apply_damage(&normal(), 999.0),
            "already dead: no second kill"
        );
        assert_eq!(v, before);
    }

    #[test]
    fn heal_and_add_armor_clamp_at_the_ceiling_and_do_nothing_once_dead() {
        let mut v = PlayerVitals::spawn(190.0, 190.0);
        v.heal(50.0);
        v.add_armor(50.0);
        assert_eq!(
            (v.health(), v.armor()),
            (MAX_HEALTH, MAX_ARMOR),
            "over-max caps"
        );

        let mut v = PlayerVitals::spawn(10.0, 0.0);
        assert!(v.apply_damage(&normal(), 10.0));
        v.heal(50.0);
        v.add_armor(50.0);
        assert_eq!((v.health(), v.armor()), (0.0, 0.0), "no healing a corpse");

        let mut v = PlayerVitals::spawn(100.0, 0.0);
        v.heal(-5.0);
        v.heal(f32::NAN);
        v.add_armor(0.0);
        assert_eq!(
            (v.health(), v.armor()),
            (100.0, 0.0),
            "non-positive/NaN is a no-op"
        );
    }

    #[test]
    fn apply_damage_is_deterministic() {
        let run = || {
            let mut v = PlayerVitals::spawn(100.0, 50.0);
            let mut trace = Vec::new();
            for hit in [10.0, 25.0, 5.0, 60.0] {
                let dead = v.apply_damage(&normal(), hit);
                trace.push((v.health(), v.armor(), dead));
            }
            trace
        };
        assert_eq!(run(), run());
    }
}
