//! Spawned enemies that are out of the game are removed (roadmap T09-794). Read in the original's
//! `PuppetWithFoeExists`, the world-info entity's look over every puppet in every step
//! (`docs/re/mechanism-classes-world-info.md` section 5).
//!
//! Both rules take **only the puppets a spawner of the evil count limit made**: a puppet the level
//! places, a spawnee of a good or misc spawner and a player are never touched.
//!
//! * **Lost enemies.** An evil puppet that is no indestructible thing and no worm, that had a foe
//!   and has none, is killed [`PURGE_TIME`] after its foe was last seen (or given to it). Bosses and
//!   invulnerable puppets survive.
//! * **Height range.** One below or above the level's enemy heights dies, whatever its side and
//!   whether it ever had a foe. Only a registered boss survives.
//!
//! **Our own.** Both rules leave a spawnee alone for [`SPAWN_GRACE`]; the original does so only in
//! the first. The fighters of `1_4_approachingcity` appear at 184 to 186 m and come under the upper
//! height of 180 m within a second: without the grace they would die as they appear. Whether they do
//! in the original was not seen.
//!
//! **The player** out of the same heights is not killed but put back over the chapter's place
//! (`PlaySession::keep_in_the_level`, `play_checkpoint.rs`).
//!
//! **Stand-ins.** A rider and a ride with riders are left alone by the first rule (our rides keep
//! their foes their own way). The HUD's "got bored" line is not shown: no caller of it was found in
//! the retail libraries. The worm is told by its parameter file's name.

use std::collections::BTreeSet;

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::music_glue::is_living_enemy;
use super::{GameplayWorld, KILL_SENTINEL, PuppetRuntime};
use crate::projectile::{DamageHit, DamageTarget as _, DamageType};
use crate::senses::Sensitivity;

/// `sam_fEnemyWithNoFoePurgeTime`, its default: seconds without a foe. We have no console variable.
const PURGE_TIME: f32 = 60.0;
/// A spawnee is left alone for this long after it was made.
const SPAWN_GRACE: f32 = 5.0;

/// What the two rules remember of a puppet, in the AI clock's seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct PurgeMemory {
    /// When a spawner of the evil count limit made it; `None` for every other puppet.
    pub(super) spawned_at: Option<f32>,
    /// When its foe was last seen or given to it; `None` if it never had one.
    foe_at: Option<f32>,
    /// It held a foe at the last look.
    holds_foe: bool,
}

/// The heights outside which a spawned enemy is out of the level (`ChapterMaxes.txt`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct EnemyHeights {
    min: f32,
    max: f32,
}

impl Default for EnemyHeights {
    fn default() -> Self {
        Self {
            min: -150.0,
            max: 180.0,
        }
    }
}

impl PurgeMemory {
    /// `sees_through` is the sensitivity "see through walls": the original counts its foe as seen
    /// at every look, without a line of sight.
    fn note(&mut self, holds_foe: bool, sees_through: bool, last_seen: f32, now: f32) {
        if holds_foe && (sees_through || !self.holds_foe) {
            self.foe_at = Some(now);
        }
        self.holds_foe = holds_foe;
        self.foe_at = self.foe_at.map(|at| at.max(last_seen));
    }
}

impl GameplayWorld {
    /// The level's enemy heights; `None` keeps the original's -150 and 180.
    pub fn set_enemy_heights(&mut self, min: Option<i32>, max: Option<i32>) {
        let default = EnemyHeights::default();
        self.enemy_heights = EnemyHeights {
            min: min.map_or(default.min, |v| v as f32),
            max: max.map_or(default.max, |v| v as f32),
        };
    }

    /// The lowest and the highest height the level lets a character be at, metres: under the first or
    /// over the second a player is put back and an enemy dies.
    #[must_use]
    pub fn enemy_height_range(&self) -> (f32, f32) {
        (self.enemy_heights.min, self.enemy_heights.max)
    }

    /// Whether the height `y` is below or above the level's enemy heights.
    #[must_use]
    pub(crate) fn is_out_of_enemy_heights(&self, y: f32) -> bool {
        y < self.enemy_heights.min || y > self.enemy_heights.max
    }

    /// Kill the spawned puppets that are out of the game (module docs), once per world tick after
    /// the think. Returns how many died; the caller settles them ([`Self::sync_deaths`]).
    pub fn remove_lost_enemies(&mut self) -> usize {
        // A co-op replica is told who died.
        if self.replica_mode {
            return 0;
        }
        let now = self.ai_time;
        let carrying: BTreeSet<EntityId> = self
            .puppets
            .keys()
            .copied()
            .filter(|&id| !self.riders_of(id).is_empty())
            .collect();
        let heights = self.enemy_heights;
        let mut killed = 0;
        for (id, puppet) in &mut self.puppets {
            let holds = puppet.blackboard.foe.is_some();
            let last_seen = puppet.blackboard.last_seen_at;
            let sees_through = puppet.senses.sensitivity == Sensitivity::SeeThroughWalls;
            puppet.purge.note(holds, sees_through, last_seen, now);
            let Some(spawned_at) = puppet.purge.spawned_at.filter(|_| puppet.present()) else {
                continue;
            };
            if now - spawned_at <= SPAWN_GRACE {
                continue;
            }
            let out = puppet.position.y < heights.min || puppet.position.y > heights.max;
            let damage_type = if out {
                DamageType::Abyss
            } else if is_lost(puppet, now) && !puppet.is_riding() && !carrying.contains(id) {
                // The original's purge: the kill-all damage, which invulnerability stops.
                DamageType::KillAllCheat
            } else {
                continue;
            };
            let hit = DamageHit {
                impulse: None,
                amount: KILL_SENTINEL,
                damage_type,
                dealer: puppet.target_id(),
                direction: Vec3::ZERO,
                point: puppet.position,
            };
            if puppet.receive_damage(hit) {
                killed += 1;
                tracing::info!("enemy at {} was purged ({damage_type:?})", puppet.position);
            }
        }
        killed
    }
}

/// The first rule: an enemy that had a foe and has been without one for too long.
fn is_lost(puppet: &PuppetRuntime, now: f32) -> bool {
    is_living_enemy(puppet)
        && puppet.blackboard.foe.is_none()
        && puppet.purge.foe_at.is_some_and(|at| now - at > PURGE_TIME)
}
