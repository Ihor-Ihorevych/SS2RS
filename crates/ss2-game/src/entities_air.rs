//! The body of a flying boss and the healing of a puppet (T09-020b: ZumZum; the behaviour of
//! the original's `CPuppetEntity` healing and kicking read in the decompiled game code, the
//! healing members of `docs/re/bosses.md` and the movers of `docs/re/behavior-mover-steering.md`).
//!
//! * **Healing** (`php_slHealingStart`/`End`/`PerSec`): while recharging is allowed
//!   (`macAllowRecharging`), a puppet under the start health begins to heal
//!   (`HealingStarted`) and heals until it reaches the end health (`HealingStopped`),
//!   invulnerable or not.
//! * **Flight**: a flying boss moves in three dimensions with the acceleration, deceleration and
//!   speed of its air record. To a marker it flies straight; at its foe the movers keep it at the
//!   behaviour's altitude over him (`cb_pgrAltitudeMin`/`Max`).
//! * **Kicking**: what a flying boss touches takes its kick, the player's character or a static
//!   model, each at most once in its period; the player is thrown off.
//!
//! **Stand-ins**: the original's run at its foe (`CMCTowardsFoe`) has no stand-off of its own;
//! what keeps that boss off the player there was not found, so an attacking boss holds at the
//! inner range of its behaviour's circling mover (30 m for ZumZum). An attacking boss meets no scenery but the standing breakable things; its body
//! rests no lower than on the floor its foe stands on; the throw's speed comes from the impulse
//! by the factor of the melee blows, not from the player's mass; no puppet but a flying boss
//! flies in three dimensions or kicks (the others move at their placement height).

use ss2_core::math::Vec3;
use ss2_physics::query::Shape;

use super::{GameplayWorld, PuppetRuntime};
use crate::hull::Hull;
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::puppet_body::Kick;
use crate::triggers::GameEvent;

/// The radius the player is kicked at, metres.
const PLAYER_RADIUS: f32 = 0.4;

/// What a puppet's healing and flight remember.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vigour {
    healing: bool,
    /// Seconds not yet turned into health.
    heal_clock: f32,
    /// The velocity of its flight.
    velocity: Vec3,
    /// Seconds until the next kick of a character, and of anything else.
    kick_wait: f32,
    kick_wait_other: f32,
}

impl Vigour {
    /// Stand still in the air.
    pub(super) fn stop_flying(&mut self) {
        self.velocity = Vec3::ZERO;
    }

    /// Whether it is healing.
    #[must_use]
    pub fn healing(&self) -> bool {
        self.healing
    }
}

/// The move period, seconds: a mover's goal is this much travel away.
pub(super) const MOVE_PERIOD: f32 = 0.1;

/// The height over its foe a behaviour wants at `distance`: the minimum graph, or half way to the
/// maximum graph when there is one. `None` without a minimum graph.
pub(super) fn wanted_height(
    min: Option<&ss2_format_cb::Graph>,
    max: Option<&ss2_format_cb::Graph>,
    distance: f32,
) -> Option<f32> {
    let low = min?.value(distance)?;
    Some(
        max.and_then(|g| g.value(distance))
            .map_or(low, |high| (high + low) * 0.5),
    )
}

/// The altitude rule of the movers (`behavior-mover-steering.md` section 1.3): the goal is one
/// `step` along the way to `point`, `height` over the foe's feet. Straight over or under `point`
/// it is left as it is.
pub(super) fn adjust_altitude(
    from: Vec3,
    point: Vec3,
    foe_height: f32,
    height: f32,
    step: f32,
) -> Vec3 {
    match (point - from).try_normalize() {
        Some(u) if u.x.hypot(u.z) > 0.1 => Vec3::new(
            from.x + u.x * step,
            foe_height + height,
            from.z + u.z * step,
        ),
        _ => point,
    }
}

/// The goal of an attack flight at the foe standing on `feet`: a run towards him at `height` over
/// him, which ends `stand_off` short of him (the flier holds there, at that height). The flag
/// says whether it flies on through the goal.
pub(super) fn attack_goal(
    from: Vec3,
    feet: Vec3,
    height: f32,
    stand_off: f32,
    step: f32,
) -> (Vec3, bool) {
    if (from.x - feet.x).hypot(from.z - feet.z) <= stand_off {
        return (Vec3::new(from.x, feet.y + height, from.z), false);
    }
    (adjust_altitude(from, feet, feet.y, height, step), true)
}

/// Keep a flier's body out of the breakable things that stand (`solid`: the corners of their
/// boxes): the move, else its level or its vertical part alone, else nothing. A box the body is
/// already in does not hold it.
pub(super) fn keep_out(from: Vec3, to: Vec3, hull: &Hull, solid: &[(Vec3, Vec3)]) -> Vec3 {
    let inside = |at: Vec3, (min, max): &(Vec3, Vec3)| {
        at.x + hull.radius > min.x
            && at.x - hull.radius < max.x
            && at.z + hull.radius > min.z
            && at.z - hull.radius < max.z
            && at.y + hull.top > min.y
            && at.y + hull.bottom < max.y
    };
    let free = |at: Vec3| !solid.iter().any(|b| inside(at, b) && !inside(from, b));
    [
        to,
        Vec3::new(to.x, from.y, to.z),
        Vec3::new(from.x, to.y, from.z),
    ]
    .into_iter()
    .find(|&at| free(at))
    .unwrap_or(from)
}

/// Where a flier at `from` is after `dt` seconds. Its velocity turns towards the way to `goal`
/// no faster than its `acceleration`, or its `deceleration` while that slows it. With `pass` it
/// wants `speed` all the way and does not stop; without, it slows to arrive at the goal.
pub(super) fn fly(
    vigour: &mut Vigour,
    from: Vec3,
    goal: Vec3,
    pass: bool,
    speed: f32,
    (acceleration, deceleration): (f32, f32),
    dt: f32,
) -> Vec3 {
    let to = goal - from;
    let distance = to.length();
    let speed = speed.max(0.0);
    let arriving = if pass || deceleration <= 0.0 {
        speed
    } else {
        speed.min((2.0 * deceleration * distance).sqrt())
    };
    let wanted = to.try_normalize().map_or(vigour.velocity, |u| u * arriving);
    let change = wanted - vigour.velocity;
    let limit = if change.dot(vigour.velocity) < 0.0 {
        deceleration
    } else {
        acceleration
    };
    vigour.velocity += if limit > 0.0 {
        change.clamp_length_max(limit * dt)
    } else {
        change
    };
    let step = vigour.velocity * dt;
    if !pass && step.length() >= distance {
        vigour.velocity = Vec3::ZERO;
        return goal;
    }
    from + step
}

/// How near a flier's body counts as touching a thing, metres.
const TOUCH_SLACK: f32 = 0.25;

/// The speed a kick throws the player off with: the kick's impulse, away from the kicker and
/// raised by its launch angle (the impulse-to-speed factor is the one of the melee blows).
pub(super) fn launch(kicker: Vec3, feet: Vec3, kick: &Kick) -> Vec3 {
    let away = Vec3::new(feet.x - kicker.x, 0.0, feet.z - kicker.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    let (up, along) = kick.launch_pitch.to_radians().sin_cos();
    (away * along + Vec3::Y * up) * kick.impulse * crate::damage::KNOCKBACK_METRES_PER_IMPULSE
}

impl PuppetRuntime {
    /// A flier the app moves in three dimensions (module docs).
    pub(super) fn flies_free(&self) -> bool {
        self.script.boss && !self.fixed_mount && self.medium() == ss2_format_cb::Medium::Air
    }
}

impl GameplayWorld {
    /// The corners of the boxes of the standing breakable things, which stop a flier; empty
    /// while nothing flies.
    pub(super) fn flier_obstacles(&self) -> Vec<(Vec3, Vec3)> {
        if !self.puppets.values().any(|p| p.present() && p.flies_free()) {
            return Vec::new();
        }
        self.mover_part_colliders()
            .filter(|c| self.statics.values().any(|s| s.collider_id() == c.id))
            .filter_map(|c| match c.shape {
                Shape::Box { half_extents } => {
                    Some((c.position - half_extents, c.position + half_extents))
                }
                _ => None,
            })
            .collect()
    }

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
            let touches_player = self.players.keys().find_map(|&player| {
                let h = self.player_hull(player)?;
                let flat = Vec3::new(h.feet.x - at.x, 0.0, h.feet.z - at.z);
                (self.players[&player].alive
                    && flat.length() < radius + PLAYER_RADIUS
                    && h.feet.y < high.y
                    && h.feet.y + h.height > low.y)
                    .then_some(h.feet)
            });
            // What the flight was kept out of is touched too.
            let (near_low, near_high) = (
                low - Vec3::splat(TOUCH_SLACK),
                high + Vec3::splat(TOUCH_SLACK),
            );
            let touched = self.mover_part_colliders().find_map(|c| {
                let Shape::Box { half_extents } = c.shape else {
                    return None;
                };
                let overlaps = (c.position - half_extents).cmple(near_high).all()
                    && (c.position + half_extents).cmpge(near_low).all();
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
            if let Some(feet) = touches_player
                && puppet.vigour.kick_wait <= 0.0
            {
                puppet.vigour.kick_wait = kick.period;
                self.boss_kicks_player(kick.damage, launch(at, feet, &kick));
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
