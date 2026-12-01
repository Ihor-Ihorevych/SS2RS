//! The group scream (T09-109, [`crate::senses`] module docs): a puppet that has had a foe for a
//! while tells the puppets around it that are looking for one.

use std::collections::BTreeSet;

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, SpatialQuery};
use ss2_physics::visibility::Perception;

use super::{Alignment, GameplayWorld, puppet_forward};
use crate::enemy_attacks;
use crate::senses::{self, Heard, Looker, Ranges};

impl GameplayWorld {
    /// Let every puppet whose scream is due scream, and give each puppet that is looking for a
    /// foe and hears it the foe it hears about ([`crate::ai::Blackboard::heard_foe`], taken the
    /// next time that puppet looks). `players` are the positions the foes index into, `eye_height`
    /// is the threat sound's origin above a puppet's placement, `perception` casts the lines.
    pub(super) fn group_screams<S: SpatialQuery>(
        &mut self,
        physics: &S,
        players: &[Vec3],
        perception: &Perception,
        eye_height: f32,
        now: f32,
    ) {
        // `(where, the foe it screams about)`: the origin is the screamer's eye point.
        let mut screams: Vec<(Vec3, usize)> = Vec::new();
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let b = &mut puppet.blackboard;
            let Some(foe) = b.foe else { continue };
            let rnd = enemy_attacks::deterministic_unit(puppet.entity);
            if puppet.passive
                || b.screamed
                || now - b.foe_assigned_at <= senses::SCREAM_DELAY + rnd
                || foe >= players.len()
            {
                continue;
            }
            b.screamed = true;
            screams.push((puppet.position + Vec3::Y * eye_height, foe));
        }
        if screams.is_empty() {
            return;
        }
        let bodies: BTreeSet<ColliderId> = self.puppets.values().map(|p| p.collider_id).collect();
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            if puppet.passive
                || puppet.blackboard.foe.is_some()
                || puppet.blackboard.heard_foe.is_some()
                || !senses::can_be_enemy_to_alignment(puppet.alignment, Alignment::Good)
            {
                continue;
            }
            let eye = puppet.position + Vec3::Y * eye_height;
            for &(origin, foe) in &screams {
                if !senses::within_scream(origin, puppet.position) {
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
                            bodies: &bodies,
                        };
                        senses::can_see(&looker, perception, physics, players[foe])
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
