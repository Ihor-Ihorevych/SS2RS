//! T08-023: the rules of a co-op team as the original's session options state them, as small pure
//! functions. The host asks them; a client is a replica and never does.
//!
//! The defaults are the original's own (`docs/COOP_RULES.md`, section "What the original does").
//! Single player never asks any of this: with one player every factor is exactly 1.

use crate::difficulty::{CoopScaling, Milli};

/// The original's `GetEnemyMultiplier` (T09-053): the number of times a spawner makes its enemies.
/// `base` is `sgp_iEnemyMultiplier` (below 1 is read as 1); with more than one player seated the
/// per-player term is added: `trunc(per_player * 0.01 * players)`, never below 0 (a "not set" -1
/// adds nothing). One player is the single-player game: `max(1, base)`.
///
/// The original computes the term on the x87 stack with the constant 0.01 held as a 32-bit float
/// (0.0099999998), so a result that would be a whole number comes out a hair below it and the
/// truncation drops it: 100 per cent with 2 players adds 1, with 1 player nothing. Reproduced here
/// with the same constant in double precision. Note that the original also counts a lone host of a
/// co-op session as a co-op player; here one seat is a single-player game (**stand-in**).
#[must_use]
pub fn enemy_multiplier(base: i32, per_player: i32, players: u8) -> i32 {
    let base = base.max(1);
    if players <= 1 {
        return base;
    }
    let term = (f64::from(per_player) * f64::from(0.01_f32) * f64::from(players)).trunc();
    // The term is small: at most 1000 per cent times 8 players.
    #[allow(clippy::cast_possible_truncation)]
    let term = term.max(0.0) as i32;
    base.saturating_add(term)
}

/// Who may change the difficulty of a co-op game (T09-237): the host only. The difficulty is the
/// host's game rule; a client is a replica and takes what the host runs.
#[must_use]
pub const fn may_change_difficulty(is_client: bool) -> bool {
    !is_client
}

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
    /// Nobody gets a Serious Bomb (`sgp_bDisableSeriousBombs`, off).
    pub disable_serious_bombs: bool,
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
        disable_serious_bombs: false,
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
    fn the_enemy_multiplier_is_one_in_single_player_and_with_the_defaults() {
        assert_eq!(enemy_multiplier(-1, -1, 1), 1);
        assert_eq!(enemy_multiplier(0, -1, 4), 1);
        assert_eq!(
            enemy_multiplier(3, 500, 1),
            3,
            "one seat: the per-player term is off"
        );
        assert_eq!(enemy_multiplier(-1, -1, 4), 1, "-1 adds nothing");
    }

    #[test]
    fn the_enemy_multiplier_adds_a_term_per_player() {
        assert_eq!(enemy_multiplier(2, 100, 2), 3);
        assert_eq!(enemy_multiplier(1, 200, 3), 6);
        assert_eq!(enemy_multiplier(1, 500, 4), 20);
        // The float constant of the original drops a whole result by a hair.
        assert_eq!(enemy_multiplier(1, 25, 4), 1);
        assert_eq!(enemy_multiplier(1, 50, 2), 1);
    }

    #[test]
    fn only_the_host_may_change_the_difficulty() {
        assert!(may_change_difficulty(false));
        assert!(!may_change_difficulty(true));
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
