//! What a ride the player drives runs into takes its kick (T09-238: the rolling ball of
//! `1_4_approachingcity` hurt nobody). A child of `entities`.
//!
//! **What the original does** (`CPuppetEntity::OnHullTouched`, read in the decompiled game code):
//! whenever the hull of a kicker (`ka_bIsKicker`) touches another body, the share of its declared
//! nominal speed that goes along the contact's normal is the kick's speed ratio. Under
//! `ka_fMinKickVelocityRatio` nothing happens; from there the damage is drawn between
//! `ka_slMinKickDamage` and `ka_slMaxKickDamage`, rising with the ratio up to
//! `ka_fMaxKickVelocityRatio` ([`Kick::damage_at`]). A character is kicked when exactly one of the
//! two is evil, or always with `ka_bKickAllPuppets`, at most once in `ka_fMinKickPeriod`; anything
//! else (a prop, a breakable model) at most once in `ka_fMinKickPeriodNonPuppets`, its damage
//! times `ka_fEnvDamageMultiplier`. The kicked body is thrown off by `ka_fKickImpulse`, swung out
//! by `ka_fLaunchAngleH` and raised by `ka_fLaunchAngleV` ([`Kick::push`]). The damage is of the
//! kicking kind. The rolling ball's declared nominal speed is `rbpp_fMaxLinearVelocity`; a ridden
//! dinosaur's is its record's running speed.
//!
//! **Here** a driven ride kicks what is within [`REACH`] of its hull: the characters by their
//! capsule, the props and the breakable scenery by their nearest point to the hull's upright
//! axis. Its side is its driver's, the player's: it kicks the evil characters (all of them with
//! `ka_bKickAllPuppets`),
//! never its own riders. With `ka_bAllowTrampling` it also kicks a character it lands on. A character that lives through the kick and walks is thrown on the arc
//! of a launched spawnee (`GameplayWorld::launch_puppet`).
//!
//! **Every other kicker** (T09-204: a walking kicker, an aircraft; the player's own ride keeps
//! the rule above) kicks the same way, on the side of its own alignment, at the speed its mover
//! asked of the step ([`GameplayWorld::kick_around`], called by the contact kicks of
//! `entities_air`): the characters on the other side (or all, with `ka_bKickAllPuppets`), the
//! props and the breakable scenery, each once in its period, the dead spared. A character that
//! is a kicker itself takes `ka_fKickedDamageMultiplier` of the damage. The damage is credited
//! to the kicker. The character it runs into takes it as its foe, whomever it fought before, when
//! their sides may fight (T09-750, `OnTouchedByBrain`, the rank `FH_TOUCHED`).
//!
//! A prop that holds under the kick is thrown off as a body by the kick's impulse, swung out and raised
//! as a character's is (T09-124; `Kick::push` with a mass of 1: the body divides by its own).
//!
//! **Stand-ins, labelled:** the touch is measured to the capsule, the hulls' box of a prop and the blast points, not to the
//! collision shapes; the speed is the ride's speed before or after its step, whichever runs more
//! into the thing (the walker the ride moves as stops at a body, which the original's physics
//! would have pushed); trampling (T09-244) counts a character whose head is no higher than half a
//! metre over the ride's underside as under it, and kicks it by the speed of the fall; the
//! impulse becomes a speed by the factor of the melee blows, not by the victim's mass.
//!
//! **A boss too wide for one capsule** (T09-262, `PuppetRuntime::walks_free`): its hull taken from
//! the model is 129 m in radius for Kwongo, 13 m for Prince Chan, 8.3 m for the Transformer and
//! 5.3 m for ZumZum, so measuring a touch to that capsule kicked everything within a hull's radius
//! of it. Such a boss touches what its own parts' hulls touch (`PuppetRuntime::hit_volumes`,
//! as its clips pose them): a character whose body is within [`REACH`] of a part, a prop or a
//! breakable of the level whose nearest point to a part is. The kick only hurts and throws; it
//! never stops the boss, which nothing in the scenery does either (a boss that does not reach its
//! place breaks the level).
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use std::collections::BTreeSet;

use ss2_core::math::Vec3;
use ss2_physics::query::Shape;
use ss2_sim::EntityId;

use super::{Alignment, GameplayWorld};
use crate::enemy_bullets::PlayerBody;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::puppet_body::distance_outside;

/// A touch counts when the gap between the ride's hull and the thing is no more than this,
/// metres: the walker the ride moves as stops a little short of a body.
pub const REACH: f32 = 0.2;

/// How far a body (a capsule of `radius` standing at `feet`, `height` tall) is from the hulls
/// `parts` (`(centre, shape)` as `PuppetRuntime::hit_volumes` gives them), and the centre of the
/// nearest hull; sampled at the feet, the middle and the head.
fn gap_to_parts(
    parts: &[(Vec3, Shape)],
    feet: Vec3,
    height: f32,
    radius: f32,
) -> Option<(f32, Vec3)> {
    let points = [
        feet,
        feet + Vec3::Y * (height * 0.5),
        feet + Vec3::Y * height,
    ];
    parts
        .iter()
        .flat_map(|(centre, shape)| {
            points
                .iter()
                .map(move |p| (distance_outside(*centre, shape, *p) - radius, *centre))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The gap between the parts of a kicker and the parts of a victim that is not a walker (T09-877), and the centre
/// of the kicker's part nearest to it. A part of the victim is measured on the points along its axis, less its
/// radius; a box by the sphere inside it (**stand-in**).
fn gap_between_parts(kicker: &[(Vec3, Shape)], victim: &[(Vec3, Shape)]) -> Option<(f32, Vec3)> {
    kicker
        .iter()
        .flat_map(|(centre, shape)| {
            victim.iter().flat_map(move |(at, body)| {
                let (probes, radius) = probes_of(*at, body);
                probes
                    .into_iter()
                    .map(move |p| (distance_outside(*centre, shape, p) - radius, *centre))
            })
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The points along the axis of `shape` at `at`, and the radius round them.
fn probes_of(at: Vec3, shape: &Shape) -> (Vec<Vec3>, f32) {
    match *shape {
        Shape::Sphere { radius } => (vec![at], radius),
        Shape::Capsule {
            half_height,
            radius,
        } => (
            vec![at - Vec3::Y * half_height, at, at + Vec3::Y * half_height],
            radius,
        ),
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        }
        | Shape::Cylinder {
            half_height,
            radius,
            rotation,
        } => {
            let axis = rotation * Vec3::Y * half_height;
            (vec![at - axis, at, at + axis], radius)
        }
        Shape::Box { half_extents } | Shape::TurnedBox { half_extents, .. } => {
            (vec![at], half_extents.min_element())
        }
    }
}

/// The point of a target nearest to the hulls `parts` within [`REACH`] of one of them, and the
/// centre of that hull; `None` when the target is further off.
fn touch_of_parts(
    parts: &[(Vec3, Shape)],
    kick_point_at: impl Fn(Vec3) -> Vec3,
) -> Option<(Vec3, Vec3)> {
    parts
        .iter()
        .map(|(centre, shape)| {
            let near = kick_point_at(*centre);
            (distance_outside(*centre, shape, near), near, *centre)
        })
        .filter(|(gap, ..)| *gap <= REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, near, centre)| (near, centre))
}

/// What a pass of kicks over every kicker of a tick works out once (T03-100): the target ids of the characters and of
/// the dead. It holds until something is kicked, which may change who is there.
#[derive(Default)]
pub(super) struct KickScan {
    characters: Option<BTreeSet<TargetId>>,
    corpses: Option<BTreeSet<TargetId>>,
}

/// What one driven ride's kicks did this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RideKicks {
    /// The characters the kicks killed, for the kill score.
    pub killed: Vec<TargetId>,
    /// How many things were kicked.
    pub kicked: usize,
}

/// Whose side a kicker is on, for [`GameplayWorld::kick_around`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kicker {
    /// A ride the player drives: the player's side; it also rolls over the dead.
    PlayersRide,
    /// Any other puppet, on its own alignment's side.
    Puppet,
}

impl GameplayWorld {
    /// The kicks of `ride`, which the player drives at `velocities` (its speed before and after
    /// this tick's step) and whose declared nominal speed is `nominal`; `dealer` is who the
    /// damage is credited to (module docs).
    pub fn kick_from_ride(
        &mut self,
        ride: EntityId,
        velocities: [Vec3; 2],
        nominal: f32,
        dealer: TargetId,
    ) -> RideKicks {
        self.kick_around(ride, velocities, nominal, dealer, Kicker::PlayersRide)
    }

    /// What the kicker `ride` (a puppet with a kick record) runs into at `velocities`, whose
    /// declared nominal speed is `nominal`, takes its kick: a character on the other side, or any
    /// with `ka_bKickAllPuppets`, and the props and breakable scenery (module docs). `dealer` is
    /// who the damage is credited to; `side` is the kicker's.
    pub(super) fn kick_around(
        &mut self,
        ride: EntityId,
        velocities: [Vec3; 2],
        nominal: f32,
        dealer: TargetId,
        side: Kicker,
    ) -> RideKicks {
        self.kick_around_in(
            &mut KickScan::default(),
            ride,
            velocities,
            nominal,
            dealer,
            side,
        )
    }

    /// [`Self::kick_around`] for one kicker of a pass: what `scan` holds from the kickers before it is not worked
    /// out again, and it is dropped when this one kicks something.
    pub(super) fn kick_around_in(
        &mut self,
        scan: &mut KickScan,
        ride: EntityId,
        velocities: [Vec3; 2],
        nominal: f32,
        dealer: TargetId,
        side: Kicker,
    ) -> RideKicks {
        let out = self.kick_around_scanned(scan, ride, velocities, nominal, dealer, side);
        if out.kicked > 0 {
            *scan = KickScan::default();
        }
        out
    }

    fn kick_around_scanned(
        &mut self,
        scan: &mut KickScan,
        ride: EntityId,
        velocities: [Vec3; 2],
        nominal: f32,
        dealer: TargetId,
        side: Kicker,
    ) -> RideKicks {
        let mut out = RideKicks::default();
        let Some(kicker) = self.puppets.get(&ride).filter(|p| p.present()) else {
            return out;
        };
        let Some(kick) = kicker.body.and_then(|b| b.kick) else {
            return out;
        };
        if nominal <= 0.0 || !nominal.is_finite() {
            return out;
        }
        // A kicker that is not driven by the player is moved all the time and kicks only what
        // it runs into: nothing is looked at while its speed is under the least a kick needs
        // (the speed along any way is no more than its length).
        if side != Kicker::PlayersRide
            && !kick.kicks_at(
                velocities
                    .iter()
                    .map(|v| Vec3::new(v.x, 0.0, v.z).length() / nominal)
                    .fold(f32::MIN, f32::max),
            )
        {
            return out;
        }
        let kicker_evil = side == Kicker::Puppet && kicker.alignment == Alignment::Evil;
        let hull = kicker.hull;
        let centre = kicker.position + Vec3::Y * ((hull.bottom + hull.top) * 0.5);
        let forward = super::puppet_forward(kicker);
        let ready = kicker.vigour.kick_ready();
        let ready_other = kicker.vigour.kick_ready_other();
        let ride_target = kicker.target_id();
        // The share of the nominal speed that runs into a thing `out` of the centre.
        let ratio = |out: Vec3| {
            velocities
                .iter()
                .map(|v| out.dot(Vec3::new(v.x, 0.0, v.z)) / nominal)
                .fold(f32::MIN, f32::max)
        };
        // The speed of its fall over the nominal speed (T09-244): what a kicker that allows
        // trampling lands on a thing under it with.
        let fall = velocities
            .iter()
            .map(|v| -v.y / nominal)
            .fold(f32::MIN, f32::max);
        // The lowest and the highest point of the ride's hull.
        let underside = kicker.position.y + hull.bottom;
        let top = kicker.position.y + hull.top;
        // T09-262: a boss too wide for one capsule touches with its parts, and so does a flown
        // craft, which its hulls stop (T09-247).
        let flown = side == Kicker::PlayersRide
            && self
                .ride_profile(ride)
                .is_some_and(|p| matches!(p.kind, crate::rides::RideKind::Air(_)));
        let parts: Option<Vec<(Vec3, Shape)>> = (flown
            || side == Kicker::Puppet && kicker.walks_free())
        .then(|| kicker.upright_volumes());
        let riders: BTreeSet<EntityId> = self.riders_of(ride).into_iter().collect();
        // Who the characters are is the same for every kicker of a pass: the roster is walked for it by the first one,
        // and by the others only to look for a victim, when they may kick one.
        let known = scan.characters.is_some();
        let mut characters = BTreeSet::new();
        let mut victim = None;
        for puppet in self
            .puppets
            .values()
            .filter(|p| (ready || !known) && p.present())
        {
            if !known {
                characters.insert(puppet.target_id());
            }
            if !ready
                || victim.is_some()
                || puppet.entity == ride
                || riders.contains(&puppet.entity)
                || !(kick.kick_all || (puppet.alignment == Alignment::Evil) != kicker_evil)
            {
                continue;
            }
            let body = PlayerBody {
                feet: puppet.position + Vec3::Y * puppet.hull.bottom,
                radius: puppet.hull.radius,
                height: puppet.hull.top - puppet.hull.bottom,
            };
            let mut origin = centre;
            if let Some(parts) = &parts {
                // T09-877: an aircraft is touched where its own parts are, not by the capsule of
                // its model hull (the player's helicopter: 8.5 m in radius round a boom and a
                // rotor mast of a metre or two), which the Transformer's flyover kicked from 8 m off.
                let gap = if puppet.flies() {
                    gap_between_parts(parts, &puppet.upright_volumes())
                } else {
                    gap_to_parts(parts, body.feet, body.height, body.radius)
                };
                match gap {
                    Some((gap, part)) if gap <= REACH => origin = part,
                    _ => continue,
                }
            } else if body.distance_to(centre) - hull.radius > REACH {
                continue;
            }
            // A thing under the ride is kicked by the speed of the fall too (trampling); its
            // body reaches no higher than half a metre over the ride's underside.
            let beneath = kick.trampling && puppet.position.y + puppet.hull.top <= underside + 0.5;
            let side = Vec3::new(
                puppet.position.x - origin.x,
                0.0,
                puppet.position.z - origin.z,
            )
            .try_normalize();
            let Some(out) = side.or_else(|| beneath.then_some(forward)) else {
                continue;
            };
            let mut ratio = side.map_or(f32::MIN, ratio);
            if beneath {
                ratio = ratio.max(fall);
            }
            if kick.kicks_at(ratio) {
                // A kicker that is kicked itself takes its share of the damage.
                let share = puppet
                    .body
                    .and_then(|b| b.kick)
                    .map_or(1.0, |k| k.kicked_multiplier);
                victim = Some((puppet.entity, out, kick.damage_at(ratio) * share));
            }
        }
        let characters = scan.characters.get_or_insert(characters);
        if let Some((id, way, amount)) = victim
            && amount > 0.0
            && let Some(puppet) = self.puppets.get_mut(&id)
        {
            // Stand-in: a puppet is thrown as a body of 500, the damage knockback's own unit.
            let mass = crate::damage::KNOCKBACK_METRES_PER_IMPULSE.recip();
            let push = kick.push(way, forward, mass);
            let died = puppet.receive_damage(DamageHit {
                impulse: Some(kick.push(way, forward, 1.0)),
                amount,
                damage_type: DamageType::Kicking,
                dealer,
                direction: way,
                point: centre + way * hull.radius,
            });
            if side == Kicker::Puppet {
                puppet.touched_by = Some(ride_target);
            }
            out.kicked += 1;
            if died {
                out.killed.push(puppet.target_id());
            } else {
                self.launch_puppet(id, push, false);
            }
            if let Some(kicker) = self.puppets.get_mut(&ride) {
                kicker.vigour.kicked(kick.period);
            }
        }
        if !ready_other {
            return out;
        }
        let mut struck = false;
        // T09-124: what a prop is kicked by, when it is one.
        let mut kicked_at = None;
        // The bodies of the dead are passed through by the living, but a ride rolls over them.
        let nobody = BTreeSet::new();
        let corpses: &BTreeSet<TargetId> = if side == Kicker::PlayersRide {
            &nobody
        } else {
            scan.corpses
                .get_or_insert_with(|| self.corpses.iter().map(|c| c.target_id()).collect())
        };
        // The characters are all skipped below, so they are not listed.
        for target in self.damage_targets_but_puppets_mut() {
            let id = target.target_id();
            if struck || id == ride_target || characters.contains(&id) || corpses.contains(&id) {
                continue;
            }
            let (near, origin) = if let Some(parts) = &parts {
                // T09-262: what a part of the boss touches, the way from that part.
                let Some(touch) = touch_of_parts(parts, |at| target.kick_point_at(at)) else {
                    continue;
                };
                touch
            } else {
                // T09-259: measured from the hull's upright axis, not from its middle: a tall
                // kicker (Prince Chan) meets a house lower than half his height.
                let first = target.kick_point_at(centre);
                let level = Vec3::new(centre.x, first.y.min(top).max(underside), centre.z);
                let near = target.kick_point_at(level);
                let flat = Vec3::new(near.x - centre.x, 0.0, near.z - centre.z).length();
                if flat - hull.radius > REACH || near.y < underside - REACH || near.y > top + REACH
                {
                    continue;
                }
                (near, centre)
            };
            let Some(direction) =
                Vec3::new(near.x - origin.x, 0.0, near.z - origin.z).try_normalize()
            else {
                continue;
            };
            let ratio = ratio(direction);
            if !kick.kicks_at(ratio) {
                continue;
            }
            let amount = kick.damage_at(ratio) * kick.env_multiplier;
            if amount <= 0.0 {
                continue;
            }
            target.receive_damage(DamageHit {
                impulse: None,
                amount,
                damage_type: DamageType::Kicking,
                dealer,
                direction,
                point: near,
            });
            out.kicked += 1;
            struck = true;
            kicked_at = Some((id, direction, near));
        }
        // T09-124: a kicked prop is thrown off as a body: the kick's impulse, swung out and raised
        // as a character's is (a prop that is not free forgets it).
        if let Some((id, direction, near)) = kicked_at {
            let impulse = kick.push(direction, forward, 1.0);
            if let Some(prop) = self
                .props
                .values_mut()
                .find(|p| DamageTarget::target_id(*p) == id && !p.carried)
            {
                prop.strike(near, impulse);
            }
        }
        if struck && let Some(kicker) = self.puppets.get_mut(&ride) {
            kicker.vigour.kicked_other(kick.period_non_puppets);
        }
        out
    }
}

#[cfg(test)]
#[path = "entities_ride_kicks_tests.rs"]
mod tests;
