//! Threat sounds (T09-109, T09-118, [`crate::senses`] module docs): a scream of a puppet that has
//! had a foe for a while and a shot are heard by the puppets around that are looking for a foe.
//! A hearer takes the foe the sound is about, or, when it cannot see that foe, walks to the sound.

use ss2_core::math::Vec3;
use ss2_physics::query::SpatialQuery;
use ss2_physics::visibility::Perception;
use ss2_sim::EntityId;

use super::{GameplayWorld, puppet_forward};
use crate::enemy_attacks;
use crate::foe::{self, Foe, Roster};
use crate::senses::{self, Heard, Looker, Ranges};

/// Where a puppet that hears a sound it cannot place a foe from walks to
/// (`BS_EXAMINE_THREAT_SOUND`, [`super::PuppetRuntime::examine`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Examine {
    /// The sound's origin: the goal point.
    pub point: Vec3,
    /// The AI-clock time after which the walk is given up ([`senses::EXAMINE_TIMEOUT`]).
    pub until: f32,
}

/// One threat sound emitted this tick (`samEmanateThreatSound`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ThreatSound {
    /// The emitter's threat-sound position (a puppet's eye point).
    pub origin: Vec3,
    /// Whom the sound is about: the screamer's foe, or the shooter.
    pub about: Foe,
    /// How far it is heard.
    pub radius: f32,
}

impl GameplayWorld {
    /// A weapon was fired by `shooter` from `origin`: puppets within
    /// [`senses::WEAPON_FIRE_THREAT_DISTANCE`] that look for a foe hear it at the next think.
    fn emit_shot(&mut self, origin: Vec3, shooter: Foe) {
        // The AI listens once per think: a long-running burst does not pile up.
        if self.threat_sounds.len() < 64 {
            self.threat_sounds.push(ThreatSound {
                origin,
                about: shooter,
                radius: senses::WEAPON_FIRE_THREAT_DISTANCE,
            });
        }
    }

    /// The player fired a weapon from `origin` (the eye).
    pub fn emit_player_shot(&mut self, origin: Vec3) {
        self.emit_shot(origin, Foe::Player(0));
    }

    /// A puppet fired a weapon (a shot of its attack).
    pub fn emit_puppet_shot(&mut self, shooter: EntityId) {
        if let Some(position) = self.puppet(shooter).map(|p| p.position) {
            self.emit_shot(position, Foe::Puppet(shooter));
        }
    }

    /// Let every puppet whose scream is due scream, then let every puppet that is looking for a
    /// foe hear the screams and the shots of this tick: it is given the foe it hears about
    /// ([`crate::ai::Blackboard::heard_foe`], taken the next time that puppet looks) or, when it
    /// cannot see that foe and a ray to the sound is clear, a walk to the sound's origin
    /// ([`super::PuppetRuntime::examine`]). `roster` is where the foes are, `eye_height`
    /// is the stand-in eye height of a puppet without a body record
    /// ([`super::PuppetRuntime::eye_point`], the threat sound's origin is the screamer's eye
    /// point), `perception` casts the lines.
    pub(super) fn group_screams<S: SpatialQuery>(
        &mut self,
        physics: &S,
        roster: &Roster,
        perception: &Perception,
        eye_height: f32,
        now: f32,
    ) {
        let mut sounds: Vec<ThreatSound> = std::mem::take(&mut self.threat_sounds);
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let b = &mut puppet.blackboard;
            let Some(foe) = b.foe else { continue };
            let rnd = enemy_attacks::deterministic_unit(puppet.entity);
            if puppet.passive
                || b.screamed
                || now - b.foe_assigned_at <= senses::SCREAM_DELAY + rnd
                || roster.get(foe).is_none()
            {
                continue;
            }
            b.screamed = true;
            sounds.push(ThreatSound {
                origin: puppet.eye_point(eye_height),
                about: foe,
                radius: senses::PUPPET_THREAT_DISTANCE,
            });
        }
        if sounds.is_empty() {
            return;
        }
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            if puppet.passive
                || puppet.blackboard.foe.is_some()
                || puppet.blackboard.heard_foe.is_some()
                || puppet.script.ai_disabled
                || puppet.script.deaf
            {
                continue;
            }
            let eye = puppet.eye_point(eye_height);
            for sound in &sounds {
                let Some(about) = roster.get(sound.about) else {
                    continue;
                };
                let me = Foe::Puppet(puppet.entity);
                if me == sound.about
                    || !senses::within(sound.origin, puppet.position, sound.radius)
                    || !foe::may_be_enemies(me, puppet.alignment, &puppet.kind, about, false)
                {
                    continue;
                }
                let heard =
                    senses::threat_sound_reaction(&puppet.senses, (sound.origin - eye).length());
                if heard == Heard::Ignored {
                    continue;
                }
                if heard == Heard::Joins {
                    puppet.blackboard.heard_foe = Some(sound.about);
                    break;
                }
                let seen = {
                    let looker = Looker {
                        senses: &puppet.senses,
                        ranges: Ranges::UNLIMITED,
                        position: puppet.position,
                        eye,
                        forward: puppet_forward(puppet),
                        own_collider: puppet.collider_id,
                    };
                    (
                        senses::can_see(&looker, perception, physics, about.eye),
                        senses::can_see(&looker, perception, physics, sound.origin),
                    )
                };
                if seen.0 {
                    puppet.blackboard.heard_foe = Some(sound.about);
                    break;
                }
                // `ExamineSoundSource`: a puppet that is tied to a place, that follows markers
                // or a navigation path, or is a fixed mount does not walk to a sound.
                if seen.1
                    && puppet.senses.allowed_moving_range < 0.0
                    && !puppet.fixed_mount
                    && !puppet.patrol.is_patrolling()
                    && puppet.patrol.run.is_none()
                    && puppet.patrol.desired_tactic.is_none()
                {
                    puppet.examine = Some(Examine {
                        point: sound.origin,
                        until: now + senses::EXAMINE_TIMEOUT,
                    });
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_senses_tests.rs"]
mod tests;
