//! What the console's cheat commands (`crate::cheats`, T10-134) do to the running session. Every one
//! that takes effect marks the level as cheated (T10-152). The app applies them in the single-player
//! game only.
//!
//! **Stand-ins**: the names `give` takes and what each hands out, kill all using the Serious Bomb's
//! reach (it spares a puppet told to be invulnerable), and `skip` taking the first next level the
//! chapters name.

use super::{Mode, PlaySession};
use crate::player::PlayerVitals;
use crate::projectile::DamageType;
use crate::weapon_data::{AmmoKind, ammo_cap, player_weapon_indices, weapon_named};
use crate::weapon_switch::PlayerWeapons;

impl PlaySession {
    /// Switch god mode (no hit hurts, as with invulnerability) and notarget (no enemy sees a player).
    pub fn set_cheats(&mut self, god: bool, notarget: bool) {
        self.cheat_god = god;
        self.cheat_notarget = notarget;
        self.cheated |= god || notarget;
    }

    /// The world's clock was slowed or hurried by a time command (T09-817): the level is a cheated one.
    pub fn cheat_time(&mut self) {
        self.cheated = true;
    }

    /// Fly through walls (`true`) or walk again. `false` when that cannot be done now (dead, or at a wheel).
    pub fn cheat_flying(&mut self, on: bool) -> bool {
        if self.drive.is_some() || !self.vitals.is_alive() {
            return false;
        }
        if on != (self.mode == Mode::Fly) {
            self.switch_fly_mode();
        }
        true
    }

    /// Kill every enemy of the level. Returns how many died.
    pub fn cheat_kill_all(&mut self) -> usize {
        self.cheated = true;
        self.kill_every_enemy(DamageType::KillAllCheat)
    }

    /// End the level as if its way out had been reached. `false` when the level names no next one.
    pub fn cheat_skip_level(&mut self) -> bool {
        let done = self.gameplay.exit_to_next_level();
        self.cheated |= done;
        done
    }

    /// `give <item> [amount]`: `health`, `armor`, an ammunition kind (`amount` of them), a weapon
    /// by name, or `all` (every weapon with full ammunition). `weapons` is the player's inventory,
    /// `None` where there is none. Returns what was done.
    ///
    /// # Errors
    /// The reason, for the console, when nothing could be given.
    pub fn cheat_give(
        &mut self,
        weapons: Option<&mut PlayerWeapons>,
        item: &str,
        amount: u32,
    ) -> Result<String, String> {
        if !self.vitals.is_alive() {
            return Err("the player is dead".to_owned());
        }
        let (health, armor) = (self.vitals.health(), self.vitals.armor());
        let lower = item.to_ascii_lowercase();
        let ammo = AmmoKind::ALL
            .into_iter()
            .find(|k| format!("{k:?}").eq_ignore_ascii_case(item));
        let weapon = weapon_named(item);
        let done = match lower.as_str() {
            "health" => {
                self.vitals = PlayerVitals::spawn(health + amount as f32, armor);
                format!("health {:.0}", self.vitals.health())
            }
            "armor" | "armour" => {
                self.vitals = PlayerVitals::spawn(health, armor + amount as f32);
                format!("armour {:.0}", self.vitals.armor())
            }
            _ if lower != "all" && ammo.is_none() && weapon.is_none() => {
                return Err(format!(
                    "there is nothing called {item}: health, armor, all, a weapon (such as \
                     rocketlauncher) or ammunition (such as cannonballs)"
                ));
            }
            _ => {
                let Some(weapons) = weapons else {
                    return Err("there are no weapons here".to_owned());
                };
                if lower == "all" {
                    for index in player_weapon_indices() {
                        weapons.receive_weapon(index);
                    }
                    for kind in AmmoKind::ALL {
                        let most = weapons.ammo().most(kind);
                        weapons.ammo_mut().set_cap(kind, ammo_cap(kind));
                        weapons.ammo_mut().set_count(kind, most);
                    }
                    "every weapon, full ammunition".to_owned()
                } else if let Some(kind) = ammo {
                    weapons.ammo_mut().set_cap(kind, ammo_cap(kind));
                    weapons.ammo_mut().add(kind, amount);
                    format!("{lower} {}", weapons.ammo().count(kind))
                } else if let Some(index) = weapon {
                    weapons.receive_weapon(index);
                    lower
                } else {
                    return Err(format!("there is nothing called {item}"));
                }
            }
        };
        self.cheated = true;
        Ok(done)
    }
}
