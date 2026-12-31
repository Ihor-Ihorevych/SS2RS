//! Where a melee blow lands: on everything within the blast's reach of its attachment, the
//! players, the other characters and the props, whether an enemy swung (T09-822) or a level script
//! ordered the swing (T09-198); `docs/re/puppet-attacks.md` section 7. A blast without an
//! attachment's place (a leap's touch, a hand-built puppet) lands on the foe alone.
//!
//! A thing that is not a character (a prop, a house) takes the blast's
//! `mb_slEnvironmentDamageOverride` instead of its damage when the blast has one (T09-267: the
//! Transformer's `RightHandSmash` does 30 to a character and 500 to a house).
//!
//! **Stand-ins:** the reach is measured to a character's capsule, to a prop's points and to the
//! box around a static model, not to their collision shapes.

use std::collections::BTreeSet;

use ss2_core::math::Vec3;

use super::PlaySession;
use crate::damage::{Damage, Dealer};
use crate::enemy_attacks::Blow;
use crate::enemy_bullets::PlayerBody;
use crate::entities::ScriptBlow;
use crate::projectile::{DamageHit, DamageTarget, TargetId};
use crate::solid_bodies::PLAYER_MASS;

impl PlaySession {
    /// The player takes the blow `blow` of `owner`, pushed along `direction`.
    pub(super) fn blow_hits_player(
        &mut self,
        owner: TargetId,
        damage: f32,
        blow: &Blow,
        direction: Vec3,
    ) {
        // T09-801: the kick pushes the player's body as it pushes a puppet's, impulse over mass, also
        // when the damage that comes with it is refused, but not what no impulse moves (T09-928).
        let push = if self.takes_impulses() {
            direction * blow.kick_impulse / PLAYER_MASS
        } else {
            Vec3::ZERO
        };
        self.walker.velocity += push;
        // A kick's throw lifts him off the ground, or its friction would eat it (T09-287).
        if push.y > 0.0 {
            self.walker.grounded = false;
        }
        self.apply_damage_to_player(Damage {
            amount: damage.trunc(),
            damage_type: blow.damage_type,
            dealer: Dealer::Puppet(owner),
            direction,
            point: self.camera.position(),
        });
    }

    /// A blow of a swing: every character, prop and breakable static model within the
    /// blast's radius of its attachment takes it, the attacker excepted, and so does every player.
    pub(super) fn land_script_blow(&mut self, swing: &ScriptBlow) {
        let Some(puppet) = self.gameplay.puppet(swing.attacker) else {
            return;
        };
        let owner = puppet.target_id();
        let model = puppet.world_from_model();
        let centre = swing.blow.origin.map_or_else(
            || puppet.position + Vec3::Y * ((puppet.hull.bottom + puppet.hull.top) * 0.5),
            |at| at.transformed(&model).position,
        );
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let direction = (rotation * swing.blow.kick_direction_local())
            .try_normalize()
            .unwrap_or(Vec3::ZERO);
        let radius = swing.blow.radius;
        let mut characters = BTreeSet::new();
        let mut reached = BTreeSet::new();
        for other in self.gameplay.alive_puppets() {
            let id = other.target_id();
            characters.insert(id);
            let body = PlayerBody {
                feet: other.position + Vec3::Y * other.hull.bottom,
                radius: other.hull.radius,
                height: other.hull.top - other.hull.bottom,
            };
            if id != owner && body.distance_to(centre) <= radius {
                reached.insert(id);
            }
        }
        let hit = DamageHit {
            impulse: Some(direction * swing.blow.kick_impulse),
            amount: swing.damage.trunc(),
            damage_type: swing.blow.damage_type,
            dealer: owner,
            direction,
            point: centre,
        };
        let mut targets = self.gameplay.damage_targets_mut();
        for target in &mut targets {
            let id = target.target_id();
            let near = if characters.contains(&id) {
                reached.contains(&id)
            } else {
                target.blast_distance(centre) <= radius
            };
            if near {
                let amount = if characters.contains(&id) {
                    hit.amount
                } else {
                    swing.blow.environment_damage.map_or(hit.amount, f32::trunc)
                };
                target.body_kick(direction * swing.blow.kick_impulse);
                target.receive_damage(DamageHit { amount, ..hit });
            }
        }
        drop(targets);
        if self.gameplay.sync_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
        for slot in self.seated() {
            self.as_player(slot, |s| {
                if s.vitals.is_alive()
                    && PlayerBody::of(&s.hit_hull()).distance_to(centre) <= radius
                {
                    s.blow_hits_player(owner, swing.damage, &swing.blow, direction);
                }
            });
        }
    }
}
