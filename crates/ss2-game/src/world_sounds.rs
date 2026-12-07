//! What the game's own rules make audible, as events (roadmap T06-030): the gameplay notes **what happened**, and
//! a presentation layer (the app's sound wiring) decides what to play for it from the data.
//!
//! **Presentation only.** Nothing in the game reads any of this back, and every queue is bounded
//! ([`MAX_QUEUED`], the oldest dropped), so a session nobody listens to does not grow.

use std::collections::VecDeque;

use ss2_core::math::Vec3;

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
