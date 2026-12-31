//! T08-151: what a character does over what it stands or moves with, for a guest.
//!
//! The clip of a blow, a shot or an action of the behaviour ([`crate::action_run::ActionRunner::animation`]) is known on the
//! host alone: a guest was told that there is one and not which, so he saw none, and the hulls that follow the bones stood
//! where the walk had them. Now a snapshot ends with the clip of every character that plays one: which start of it
//! this is, how it is played, and since which tick of the host (a number that stays, so it costs next to nothing while the
//! clip plays). Versions up to 0.1.5 read a snapshot as far as they know it and no further, so they do not mind.

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::{GameplayWorld, PuppetRuntime};
use crate::action_run::ClipPlay;

/// The clip of one character's blow, shot or action.
#[derive(Clone, Debug, PartialEq)]
pub struct Deed {
    /// Where the character is, for the reach of a snapshot (not sent).
    pub at: Vec3,
    /// The clip's name in the character's model.
    pub clip: String,
    /// How it is played; its serial is another one when it starts again (a guest gets the last eight bits).
    pub play: ClipPlay,
    /// Seconds since it began.
    pub seconds: f32,
}

impl PuppetRuntime {
    /// The clip of the blow, the shot or the action it is at, and how that is played: its own, or on a guest the host's.
    #[must_use]
    pub fn deed(&self) -> Option<(&str, ClipPlay)> {
        match &self.told_deed {
            Some(told) => Some((&told.clip, told.play)),
            None => Some((self.actions.animation()?, self.actions.animation_play())),
        }
    }
}

impl GameplayWorld {
    /// What the characters do now, by id.
    pub(super) fn deeds_now(&self) -> Vec<(EntityId, Deed)> {
        self.puppets
            .iter()
            .filter(|(_, p)| p.alive && p.present())
            .filter_map(|(&id, p)| {
                let (clip, play) = p.deed()?;
                let deed = Deed {
                    at: p.position,
                    clip: clip.to_owned(),
                    play,
                    seconds: p.action_clock.seconds_of(clip, play.serial),
                };
                Some((id, deed))
            })
            .collect()
    }

    /// A guest's characters hide and show what they carry as the clips the host told of say (T09-850).
    pub(super) fn deeds_go_on(&mut self, dt: f32) {
        for p in self.puppets.values_mut() {
            if let Some(told) = &p.told_deed {
                let events = p.actions.events_named(&told.clip);
                p.slot_shows.advance(&told.clip, told.play, events, dt);
            } else {
                p.slot_shows.stop();
            }
        }
    }

    /// The host says what the characters do: those he does not name do nothing.
    pub(super) fn deeds_follow(&mut self, deeds: &[(EntityId, Deed)]) {
        for p in self.puppets.values_mut() {
            p.told_deed = None;
        }
        for (host, deed) in deeds {
            if let Some(local) = self.replica_puppet_id(*host)
                && let Some(p) = self.puppets.get_mut(&local)
            {
                p.action_clock
                    .put(&deed.clip, deed.play.serial, deed.seconds);
                p.told_deed = Some(deed.clone());
            }
        }
    }
}
