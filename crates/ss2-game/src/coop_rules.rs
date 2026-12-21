//! T08-023: the rules of a co-op team as the original's session options state them, as small pure
//! functions. The host asks them; a client is a replica and never does.
//!
//! The defaults are the original's own (`docs/COOP_RULES.md`, section "What the original does").
//! Single player never asks any of this: with one player every factor is exactly 1.

use crate::difficulty::{CoopScaling, Milli};

/// Which pickups a co-op "stays" option is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickupKind {
    /// A weapon pickup.
    Weapon,
    /// An ammunition pickup (a pack included).
    Ammo,
    /// A health or armour pickup.
    HealthArmor,
}

/// Where a player who died comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RespawnPlace {
    /// Where the body fell.
    InPlace,
    /// The placement of the current chapter.
    Chapter,
}

/// The co-op session options of the original that this slice uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoopRules {
    /// Players hurt each other (`sgp_bFriendlyFire`, off).
    pub friendly_fire: bool,
    /// A player comes back where he died (`sgp_bRespawnInPlaceInCoop`, on).
    pub respawn_in_place: bool,
    /// Extra toughness of enemies per extra player, in percent (`sgp_iEnemyStrengthPerPlayer`, 50).
    pub enemy_strength_per_player: u32,
    /// A weapon pickup stays for the others after one took it (`sgp_bWeaponStaysInCoop`, on).
    pub weapons_stay: bool,
    /// An ammunition pickup stays (`sgp_bAmmoStaysInCoop`, on).
    pub ammo_stays: bool,
    /// A health or armour pickup stays (`sgp_bHealthAndArmorStayInCoop`, on).
    pub health_armor_stay: bool,
}

impl CoopRules {
    /// The original's defaults.
    pub const ORIGINAL: Self = Self {
        friendly_fire: false,
        respawn_in_place: true,
        enemy_strength_per_player: 50,
        weapons_stay: true,
        ammo_stays: true,
        health_armor_stay: true,
    };

    /// The factor an enemy's toughness is multiplied by with `players` in the team: the original
    /// divides the damage an enemy takes by `1 + 0.01 * (players - 1) * strength_per_player`, which
    /// is the same as a health factor of that value. 1.0 for one player.
    #[must_use]
    pub fn enemy_toughness(&self, players: u8) -> f32 {
        let extra = f32::from(players.max(1) - 1);
        // Percent steps are small whole numbers; the cast to f32 is exact.
        #[allow(clippy::cast_precision_loss)]
        let step = self.enemy_strength_per_player as f32 * 0.01;
        1.0 + step * extra
    }

    /// The same rule as the game's [`CoopScaling`]: a linear health step per extra player (the
    /// formula is linear, so the two agree exactly). No step for the number of enemies a spawner
    /// makes: the original's spawn-count rule is not known (`T08-023b`).
    #[must_use]
    pub fn scaling(&self) -> CoopScaling {
        let step = Milli::from_thousandths(self.enemy_strength_per_player.min(10_000) * 10);
        CoopScaling::new(step, Milli::ZERO).unwrap_or(CoopScaling::NONE)
    }

    /// Whether a taken pickup of `kind` stays in the world for the other players.
    #[must_use]
    pub const fn pickup_stays(&self, kind: PickupKind) -> bool {
        match kind {
            PickupKind::Weapon => self.weapons_stay,
            PickupKind::Ammo => self.ammo_stays,
            PickupKind::HealthArmor => self.health_armor_stay,
        }
    }

    /// Where a dead player comes back. The original respawns in place when the option is on,
    /// except after a fall into an abyss, where the chapter's placement is used.
    #[must_use]
    pub const fn respawn_place(&self, died_in_abyss: bool) -> RespawnPlace {
        if self.respawn_in_place && !died_in_abyss {
            RespawnPlace::InPlace
        } else {
            RespawnPlace::Chapter
        }
    }
}

impl Default for CoopRules {
    fn default() -> Self {
        Self::ORIGINAL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_player_changes_nothing() {
        let r = CoopRules::ORIGINAL;
        assert!((r.enemy_toughness(1) - 1.0).abs() < f32::EPSILON);
        assert_eq!(r.scaling().health_factor(1).unwrap(), Milli::ONE);
    }

    #[test]
    fn enemies_get_half_as_tough_again_per_extra_player() {
        let r = CoopRules::ORIGINAL;
        assert!((r.enemy_toughness(2) - 1.5).abs() < 1e-6);
        assert!((r.enemy_toughness(4) - 2.5).abs() < 1e-6);
    }

    #[test]
    fn the_scaling_agrees_with_the_formula() {
        let r = CoopRules::ORIGINAL;
        for p in 1..=8u8 {
            let milli = r.scaling().health_factor(p).unwrap().thousandths();
            assert_eq!(milli as f32 / 1000.0, r.enemy_toughness(p), "players {p}");
        }
        // The documented test vector: 100 percent per player, two players: damage halves.
        let two = CoopRules {
            enemy_strength_per_player: 100,
            ..CoopRules::ORIGINAL
        };
        assert!((1.0 / two.enemy_toughness(2) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn pickups_stay_by_default_and_follow_their_option() {
        let r = CoopRules::ORIGINAL;
        assert!(r.pickup_stays(PickupKind::Weapon));
        let r = CoopRules {
            ammo_stays: false,
            ..r
        };
        assert!(!r.pickup_stays(PickupKind::Ammo));
        assert!(r.pickup_stays(PickupKind::HealthArmor));
    }

    #[test]
    fn a_respawn_is_in_place_except_after_an_abyss() {
        let r = CoopRules::ORIGINAL;
        assert_eq!(r.respawn_place(false), RespawnPlace::InPlace);
        assert_eq!(r.respawn_place(true), RespawnPlace::Chapter);
        let off = CoopRules {
            respawn_in_place: false,
            ..r
        };
        assert_eq!(off.respawn_place(false), RespawnPlace::Chapter);
    }

    #[test]
    fn friendly_fire_is_off_by_default() {
        assert!(!CoopRules::default().friendly_fire);
    }
}
