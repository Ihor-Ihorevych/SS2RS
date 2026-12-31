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

/// T08-174: what else the host's think makes of a body and a guest makes by itself.
impl GameplayWorld {
    /// The parts of an armoured body that its override clip opens, how the characters turn their upper bodies to whom the
    /// host says they look at, and who is under water: read by the picture, the sounds and the hulls.
    pub(super) fn replica_body_shows(&mut self, dt: f32) {
        let clips = &self.anims.puppet_clips;
        for p in self.puppets.values_mut().filter(|p| p.tools.has_armour()) {
            let Some((clips, _)) = p.model_params().and_then(|m| clips.get(m)) else {
                continue;
            };
            let clips = std::sync::Arc::clone(clips);
            let target = p.locomotion.body().map(|(clip, _)| clip.to_owned());
            let target = target.filter(|clip| !clips.moved_parts(clip).is_empty());
            p.open_towards(&clips, target.as_deref(), dt);
        }
        self.turn_looks(self.macro_clock_seconds());
        self.step_fluid_contacts();
        for p in self.puppets.values_mut() {
            let Some(period) = p.keep_breath else {
                continue;
            };
            if p.alive && p.present() {
                // What it says of a dive comes from the host.
                let _ = p.breath.step(p.fluid.ratio, dt, period, p.max_health);
            } else {
                p.breath.reset();
            }
        }
    }

    /// The full health of the characters whose health a script set.
    pub(super) fn full_health_now(&self) -> Vec<(EntityId, f32)> {
        let set = |p: &&PuppetRuntime| p.script.health_set && p.alive && p.present();
        let all = self.puppets.values().filter(set);
        all.map(|p| (p.entity, p.max_health)).collect()
    }

    /// A guest's characters have the full health the host's have, for the bars and the crosshair: what the host `told`,
    /// else what their files say at the difficulty of the host (which a guest learns after its level was made).
    pub(super) fn full_health_follows(&mut self, told: &[(EntityId, f32)]) {
        let factor = self.enemy_health_multiplier();
        for p in self.puppets.values_mut().filter(|p| p.alive) {
            if let Some(nominal) = p.body.and_then(|b| b.max_health) {
                p.max_health = if p.alignment == crate::entities::Alignment::Evil {
                    super::enemy_nominal_health(nominal, factor)
                } else {
                    nominal
                };
            }
        }
        for &(host, health) in told {
            if let Some(local) = self.replica_puppet_id(host)
                && let Some(p) = self.puppets.get_mut(&local)
            {
                p.max_health = health;
            }
        }
        for p in self.puppets.values_mut() {
            p.max_health = p.max_health.max(p.health);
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
