//! The body of a flying boss and the healing of a puppet (T09-020b: ZumZum; the behaviour of
//! the original's `CPuppetEntity` healing and kicking read in the decompiled game code, the
//! healing members of `docs/re/bosses.md` and the movers of `docs/re/behavior-mover-steering.md`).
//!
//! * **Healing** (`php_slHealingStart`/`End`/`PerSec`): while recharging is allowed
//!   (`macAllowRecharging`), a puppet under the start health begins to heal
//!   (`HealingStarted`) and heals until it reaches the end health (`HealingStopped`),
//!   invulnerable or not.
//! * **Flight**: a flying boss moves in three dimensions. To a marker it flies straight; at its
//!   foe it is a pass: it turns towards the foe no faster than its turn rate and goes on past it.
//! * **Kicking**: what a flying boss touches takes its kick, the player's character or a static
//!   model, each at most once in its period.
//!
//! **Stand-ins**: the flight has no acceleration and meets no scenery; the kick does not throw
//! the player; no puppet but a flying boss flies in three dimensions or kicks (the others move
//! at their placement height).

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::Shape;

use super::{GameplayWorld, PuppetRuntime};
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::triggers::GameEvent;

/// The radius the player is kicked at, metres.
const PLAYER_RADIUS: f32 = 0.4;

/// What a puppet's healing and flight remember.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vigour {
    healing: bool,
    /// Seconds not yet turned into health.
    heal_clock: f32,
    /// The direction of the running pass.
    heading: Vec3,
    /// Seconds until the next kick of a character, and of anything else.
    kick_wait: f32,
    kick_wait_other: f32,
}

impl Vigour {
    /// Whether it is healing.
    #[must_use]
    pub fn healing(&self) -> bool {
        self.healing
    }
}

/// Where a flier at `from` is after `dt` seconds at `speed` towards `goal`. `pass`: it does not
/// stop there but turns at `turn_rate` (radians a second) and flies on, never under the goal's
/// height when it comes from above.
pub(super) fn fly(
    vigour: &mut Vigour,
    from: Vec3,
    goal: Vec3,
    pass: bool,
    speed: f32,
    turn_rate: f32,
    dt: f32,
) -> Vec3 {
    let to = goal - from;
    let step = speed.max(0.0) * dt;
    if !pass {
        vigour.heading = Vec3::ZERO;
        return if to.length() <= step {
            goal
        } else {
            from + to.normalize() * step
        };
    }
    let Some(wanted) = to.try_normalize() else {
        return from + vigour.heading * step;
    };
    let heading = match vigour.heading.try_normalize() {
        Some(now) if turn_rate > 0.0 => {
            let angle = now.angle_between(wanted);
            let turn = turn_rate * dt;
            if angle <= turn {
                wanted
            } else {
                let axis = now.cross(wanted).try_normalize().unwrap_or(Vec3::Y);
                Quat::from_axis_angle(axis, turn) * now
            }
        }
        _ => wanted,
    };
    vigour.heading = heading;
    let mut at = from + heading * step;
    if from.y >= goal.y {
        at.y = at.y.max(goal.y);
    }
    at
}

impl PuppetRuntime {
    /// A flier the app moves in three dimensions (module docs).
    pub(super) fn flies_free(&self) -> bool {
        self.script.boss && !self.fixed_mount && self.medium() == ss2_format_cb::Medium::Air
    }
}

impl GameplayWorld {
    /// Healing and kicking of this tick (part of [`Self::think_ai`]).
    pub(super) fn step_vigour(&mut self, dt: f32) {
        let mut events = Vec::new();
        for puppet in self.puppets.values_mut().filter(|p| p.present()) {
            let vigour = &mut puppet.vigour;
            vigour.kick_wait = (vigour.kick_wait - dt).max(0.0);
            vigour.kick_wait_other = (vigour.kick_wait_other - dt).max(0.0);
            let Some(healing) = puppet.body.and_then(|b| b.healing) else {
                continue;
            };
            if puppet.script.no_recharge {
                continue;
            }
            if !vigour.healing {
                if puppet.health < healing.start {
                    vigour.healing = true;
                    vigour.heal_clock = 0.0;
                    events.push((puppet.entity, "HealingStarted"));
                }
                continue;
            }
            vigour.heal_clock += dt;
            let points = (vigour.heal_clock * healing.per_second).floor();
            if points < 1.0 {
                continue;
            }
            vigour.heal_clock -= points / healing.per_second;
            puppet.health = (puppet.health + points).min(puppet.max_health);
            if puppet.health >= healing.end.min(puppet.max_health) {
                vigour.healing = false;
                events.push((puppet.entity, "HealingStopped"));
            }
        }
        for (object, name) in events {
            self.triggers.send_after(
                GameEvent::Named {
                    name: name.to_string(),
                    object: Some(object),
                },
                0.0,
                super::TRIGGER_TICK_HZ,
            );
        }
        self.step_kicks();
    }

    /// What the flying boss touches takes its kick.
    fn step_kicks(&mut self) {
        let kickers: Vec<_> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.flies_free())
            .filter_map(|p| {
                let kick = p.body.and_then(|b| b.kick)?;
                let low = p.position + Vec3::new(-p.hull.radius, p.hull.bottom, -p.hull.radius);
                let high = p.position + Vec3::new(p.hull.radius, p.hull.top, p.hull.radius);
                Some((p.entity, p.target_id(), p.position, low, high, kick))
            })
            .collect();
        for (id, target, at, low, high, kick) in kickers {
            let radius = (high.x - low.x) * 0.5;
            let touches_player = self.players.keys().any(|&player| {
                self.players[&player].alive
                    && self.player_hull(player).is_some_and(|h| {
                        let flat = Vec3::new(h.feet.x - at.x, 0.0, h.feet.z - at.z);
                        flat.length() < radius + PLAYER_RADIUS
                            && h.feet.y < high.y
                            && h.feet.y + h.height > low.y
                    })
            });
            let touched = self.mover_part_colliders().find_map(|c| {
                let Shape::Box { half_extents } = c.shape else {
                    return None;
                };
                let overlaps = (c.position - half_extents).cmple(high).all()
                    && (c.position + half_extents).cmpge(low).all();
                overlaps
                    .then(|| {
                        self.statics
                            .values()
                            .find(|s| s.collider_id() == c.id)
                            .map(|s| s.entity)
                    })
                    .flatten()
            });
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            if touches_player && puppet.vigour.kick_wait <= 0.0 {
                puppet.vigour.kick_wait = kick.period;
                self.boss_hurts_player(kick.damage);
            }
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            if let Some(model) = touched.and_then(|m| self.statics.get_mut(&m))
                && puppet.vigour.kick_wait_other <= 0.0
            {
                puppet.vigour.kick_wait_other = kick.period_non_puppets;
                model.receive_damage(DamageHit {
                    amount: kick.damage * kick.env_multiplier,
                    damage_type: DamageType::Kicking,
                    dealer: target,
                    direction: (model.position() - at)
                        .try_normalize()
                        .unwrap_or(Vec3::ZERO),
                    point: at,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_air_tests.rs"]
mod tests;
