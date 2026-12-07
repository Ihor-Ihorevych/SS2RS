//! The group scream (T09-109, [`crate::senses`] module docs): a puppet that has had a foe for a
//! while tells the puppets around it that are looking for one.

use ss2_core::math::Vec3;
use ss2_physics::query::SpatialQuery;
use ss2_physics::visibility::Perception;

use super::{GameplayWorld, puppet_forward};
use crate::enemy_attacks;
use crate::foe::{self, Foe, Roster};
use crate::senses::{self, Heard, Looker, Ranges};

impl GameplayWorld {
    /// Let every puppet whose scream is due scream, and give each puppet that is looking for a
    /// foe and hears it the foe it hears about ([`crate::ai::Blackboard::heard_foe`], taken the
    /// next time that puppet looks). `roster` is where the foes are, `eye_height`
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
        // `(where, the foe it screams about)`: the origin is the screamer's eye point.
        let mut screams: Vec<(Vec3, Foe)> = Vec::new();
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
            screams.push((puppet.eye_point(eye_height), foe));
        }
        if screams.is_empty() {
            return;
        }
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            if puppet.passive
                || puppet.blackboard.foe.is_some()
                || puppet.blackboard.heard_foe.is_some()
            {
                continue;
            }
            let eye = puppet.eye_point(eye_height);
            for &(origin, foe) in &screams {
                let Some(about) = roster.get(foe) else {
                    continue;
                };
                let me = Foe::Puppet(puppet.entity);
                if !senses::within_scream(origin, puppet.position)
                    || !foe::may_be_enemies(me, puppet.alignment, &puppet.kind, about, false)
                {
                    continue;
                }
                let heard = senses::threat_sound_reaction(&puppet.senses, (origin - eye).length());
                let joins = match heard {
                    Heard::Ignored => false,
                    Heard::Joins => true,
                    Heard::JoinsIfSeen => {
                        let looker = Looker {
                            senses: &puppet.senses,
                            ranges: Ranges::UNLIMITED,
                            position: puppet.position,
                            eye,
                            forward: puppet_forward(puppet),
                            own_collider: puppet.collider_id,
                        };
                        senses::can_see(&looker, perception, physics, about.eye)
                    }
                };
                if joins {
                    puppet.blackboard.heard_foe = Some(foe);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_senses_tests.rs"]
mod tests;
