//! What the game's own rules make audible, as events (roadmap T06-030): the gameplay notes **what happened**, and
//! a presentation layer (the app's sound wiring) decides what to play for it from the data.
//!
//! **Presentation only.** Nothing in the game reads any of this back, and every queue is bounded
//! ([`MAX_QUEUED`], the oldest dropped), so a session nobody listens to does not grow.

use std::collections::VecDeque;

use ss2_core::math::Vec3;
use ss2_physics::query::PhysMaterialId;

use crate::action_run::SoundRequest;

/// The most events a queue holds.
pub const MAX_QUEUED: usize = 256;
/// The event of a puppet model's sound scheme played when it dies and leaves a body (`PlayDeathSound`).
pub const DEATH_EVENT: &str = "Death";

/// One thing the game wants heard.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldSound {
    /// A phase of a model broke: the sounds of its destruction configuration play where it stood.
    Broke {
        /// The `.mdl` that broke.
        model: String,
        /// Where.
        position: Vec3,
    },
    /// A spawn effect started: its sound, where it plays.
    Spawned {
        /// The sound file.
        sound: String,
        /// Where.
        position: Vec3,
    },
    /// A spawnee a projectile carried has appeared: the projectile's burst, where it lands.
    Delivered {
        /// The projectile's parameter file.
        projectile: String,
        /// Where.
        position: Vec3,
    },
    /// The player took an item: `Pickup` of the item model's sound scheme.
    PickedUp {
        /// The item's `.mdl`.
        model: String,
    },
    /// The player's own voice: this event of the player model's sound scheme ([`PlayerVoice`]).
    Player {
        /// The scheme event.
        event: &'static str,
    },
    /// The player put a foot down: `Step` of the material's sound scheme.
    Step {
        /// The physical material underfoot.
        material: PhysMaterialId,
        /// Where.
        position: Vec3,
    },
}

/// The least time between two cries of pain, seconds (`OnDamageTaken`).
const WOUND_GAP: f32 = 1.5;
/// A hit below this many health points is a weak wound; one below [`STRONG_WOUND`] a medium one.
const MEDIUM_WOUND: f32 = 5.0;
/// A hit of this many health points or more is a strong wound.
const STRONG_WOUND: f32 = 25.0;
/// How long in the air before coming down is a landing, and the least time between two, seconds.
const LAND_AIR: f32 = 0.4;
const LAND_GAP: f32 = 0.5;

/// When the player cries out: which event of its sound scheme a wound, a jump or a landing plays,
/// if any. The death cry (`Death`) has no condition. The original's water events are not played
/// (there is no water).
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerVoice {
    wound_wait: f32,
    land_wait: f32,
    airborne: f32,
}

impl PlayerVoice {
    /// Time passes.
    pub fn tick(&mut self, dt: f32) {
        self.wound_wait = (self.wound_wait - dt).max(0.0);
        self.land_wait = (self.land_wait - dt).max(0.0);
    }

    /// The player was hurt by `amount` health points.
    pub fn wounded(&mut self, amount: f32) -> Option<&'static str> {
        if self.wound_wait > 0.0 {
            return None;
        }
        self.wound_wait = WOUND_GAP;
        Some(if amount < MEDIUM_WOUND {
            "WoundWeak"
        } else if amount < STRONG_WOUND {
            "WoundMedium"
        } else {
            "WoundStrong"
        })
    }

    /// One step of walking: whether the player stands now, and whether it just jumped.
    pub fn moved(&mut self, grounded: bool, jumped: bool, dt: f32) -> Option<&'static str> {
        if !grounded {
            self.airborne += dt;
            return jumped.then_some("Jump");
        }
        let fell = std::mem::take(&mut self.airborne);
        if fell > LAND_AIR && self.land_wait <= 0.0 {
            self.land_wait = LAND_GAP;
            return Some("Land");
        }
        None
    }
}

/// The events waiting for the presentation.
#[derive(Clone, Debug, Default)]
pub struct WorldSounds {
    events: VecDeque<WorldSound>,
    /// The death cries of puppets already gone from the roster.
    pub(crate) deaths: Vec<SoundRequest>,
}

impl WorldSounds {
    /// Add `event`, dropping the oldest when [`MAX_QUEUED`] wait.
    pub fn push(&mut self, event: WorldSound) {
        if self.events.len() >= MAX_QUEUED {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    /// Add a death cry.
    pub(crate) fn push_death(&mut self, request: SoundRequest) {
        if self.deaths.len() < MAX_QUEUED {
            self.deaths.push(request);
        }
    }

    /// Everything waiting, oldest first.
    pub fn take(&mut self) -> Vec<WorldSound> {
        std::mem::take(&mut self.events).into()
    }
}

#[cfg(test)]
#[path = "world_sounds_tests.rs"]
mod tests;
