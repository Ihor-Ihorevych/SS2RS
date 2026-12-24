//! Threat sounds (T09-109, T09-118, [`crate::senses`] module docs): a scream of a puppet that has
//! had a foe for a while and a shot are heard by the puppets around that are looking for a foe.
//! A hearer takes the foe the sound is about, or, when it cannot see that foe, walks to the sound.

use ss2_core::math::Vec3;
use ss2_physics::query::SpatialQuery;
use ss2_physics::visibility::Perception;
use ss2_sim::EntityId;

use super::{GameplayWorld, puppet_forward};
use crate::enemy_attacks;
use crate::foe::{self, Candidate, Foe, Roster};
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

/// Whom a threat sound is about (the emitter's brain, `brain-senses.md` 5.2 steps 5 and 6).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Subject {
    /// A character that is still there: the screamer's foe, or the shooter.
    Foe(Foe),
    /// A puppet that died making the sound (`OnShouldDie`): gone from the roster by the time
    /// it is heard, so its state at the moment of death is kept.
    Dying(Candidate),
    /// An emitter without a brain (the alarm entity).
    Nobody,
}

/// One threat sound emitted this tick (`samEmanateThreatSound`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ThreatSound {
    /// The emitter's threat-sound position (a puppet's eye point).
    pub origin: Vec3,
    /// Whom the sound is about.
    pub about: Subject,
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
                about: Subject::Foe(shooter),
                radius: senses::WEAPON_FIRE_THREAT_DISTANCE,
            });
        }
    }

    /// An alarm entity sounds (`CAlarmEntity::EmanateThreatSound`): the puppets within `radius`
    /// (the alarm's own `ep_fHeardDistance`) of `origin` that look for a foe walk to it. The
    /// sound is about nobody: sensitivity 7 walks at once, the others after the ray test. No
    /// world of the retail game places an alarm and no script calls it, so nothing in the
    /// running game reaches this yet; a level script action can.
    pub fn emit_alarm(&mut self, origin: Vec3, radius: f32) {
        if self.threat_sounds.len() < 64 {
            self.threat_sounds.push(ThreatSound {
                origin,
                about: Subject::Nobody,
                radius,
            });
        }
    }

    /// A puppet died (`OnShouldDie` of its brain): a sound of [`senses::PUPPET_THREAT_DISTANCE`]
    /// about it at its eye point, kept as it was at the moment of death. Called once per death
    /// from [`GameplayWorld::note_deaths`](super::GameplayWorld).
    pub(super) fn emit_death(&mut self, dying: Candidate) {
        if self.threat_sounds.len() < 64 {
            self.threat_sounds.push(ThreatSound {
                origin: dying.eye,
                about: Subject::Dying(dying),
                radius: senses::PUPPET_THREAT_DISTANCE,
            });
        }
    }

    /// The player fired a weapon from `origin` (the eye).
    pub fn emit_player_shot(&mut self, origin: Vec3) {
        let seat = self.acting_slot();
        // A player who is not hunted (dead, unseen) is nobody a hearer can take.
        if let Some(index) = super::foes_glue::index_of(&self.ai_player_slots, seat) {
            self.emit_shot(origin, Foe::Player(index));
        }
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
                about: Subject::Foe(foe),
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
                // `ThreatSoundHeard`'s first two tests (T09-822): a turret ignores every
                // sound, and so does one whose mover needs no foe (a patrol, a way to a
                // marker); neither takes the foe the sound is about.
                || puppet.fixed_mount
                || puppet.patrol.is_patrolling()
                || puppet.patrol.run.is_some()
            {
                continue;
            }
            let eye = puppet.eye_point(eye_height);
            for sound in &sounds {
                let about = match &sound.about {
                    Subject::Foe(f) => match roster.get(*f) {
                        Some(c) => Some(c),
                        None => continue,
                    },
                    Subject::Dying(c) => Some(c),
                    Subject::Nobody => None,
                };
                let me = Foe::Puppet(puppet.entity);
                if !senses::within(sound.origin, puppet.position, sound.radius)
                    || about.is_some_and(|a| {
                        me == a.foe
                            || !foe::may_be_enemies(me, puppet.alignment, &puppet.kind, a, false)
                    })
                {
                    continue;
                }
                let heard =
                    senses::threat_sound_reaction(&puppet.senses, (sound.origin - eye).length());
                if heard == Heard::Ignored {
                    continue;
                }
                let sees = |puppet: &super::PuppetRuntime, target: Vec3| {
                    let looker = Looker {
                        senses: &puppet.senses,
                        ranges: Ranges::UNLIMITED,
                        position: puppet.position,
                        eye,
                        forward: puppet_forward(puppet),
                        own_collider: puppet.collider_id,
                    };
                    senses::can_see(&looker, perception, physics, target)
                };
                let walks = match about {
                    // A sound about a brain: the foe is taken at once (sensitivity 7) or when
                    // seen; otherwise the hearer walks to the sound if a ray to it is clear.
                    Some(a) => {
                        if heard == Heard::Joins || sees(puppet, a.eye) {
                            puppet.blackboard.heard_foe = Some(a.foe);
                            break;
                        }
                        sees(puppet, sound.origin)
                    }
                    // An alarm: no foe to take; sensitivity 7 walks at once.
                    None => heard == Heard::Joins || sees(puppet, sound.origin),
                };
                // `ExamineSoundSource`: a puppet that is tied to a place, that follows markers
                // or a navigation path, or is a fixed mount does not walk to a sound.
                if walks
                    && puppet.senses.allowed_moving_range < 0.0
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
