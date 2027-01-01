//! Burning puppets: what the flamer leaves behind (roadmap T09-015, `CFlameEntity` and its
//! `CFlameHitData` records, `docs/re/projectile-classes.md` section 5.4).
//!
//! A flamer projectile that touches a puppet **that takes damage from its shooter** sets it on fire
//! ([`Flames::ignite`]): the puppet gets one flame entity (made on the first hit, found again after
//! that) and one more flame per hit up to [`MAX_FLAMES`]; a hit that lands within
//! [`REUSE_DISTANCE`] of a burning spot renews that flame instead, and a hit while all of them burn
//! does nothing. [`Flames::step`] then hurts the puppet by [`DAMAGE_AMOUNT`] every
//! [`APPLY_INCREMENT`] seconds while a flame is alive, lets each flame go out [`FLAME_LIFETIME`]
//! seconds after it was made or renewed, and drops the whole entity when its life is over or the
//! puppet wades into water.
//!
//! **Where the numbers come from.** The eleven members of the global parameter file's
//! `ggp_ffpFlamerFlameParams`, named by the member-order rule (`docs/re/projectile-classes.md`
//! section 5.4, **medium**): the damage amount 5, the increment 1.0 s, the flame lifetime 4.0 s,
//! the entity lifetime 7.5 s and the most flames 5. They are restated here, not read at run time,
//! like the other global-parameter numbers this crate keeps (`crate::power_ups`).
//!
//! **Read in the decompiled game module and the machine code (T09-015l), which the spec left
//! open:**
//!
//! * a puppet that cannot be hurt by the shooter (the side rule `ReceivesDamageFrom`: the Simbas
//!   and civilians to the player) does not catch fire; the caller asks
//!   (`GameplayWorld::burn_facts`);
//! * the flame entity puts itself out when its puppet is in water: it is deleted at the first
//!   step where the puppet's immersion (the fluid value it is given, as the walker measures it)
//!   is above [`WATER_OUT`], without a last damage; [`Flames::step`] takes the immersion of every
//!   puppet from the caller;
//! * a hit with the flames full renews nothing (the count is tested before anything else), and a
//!   hit within half a metre of a burning flame renews that one: the spot is kept as an offset
//!   from the puppet's feet (**stand-in**: the original keeps the flame effect's own position,
//!   which rides on a bone);
//! * the entity lives [`ENTITY_LIFE`] seconds, **twice** the parameter: the end time is made
//!   as now plus the parameter and the check adds the parameter again (read in the machine code,
//!   it is not an error of this port), and it does **not** go out when its last flame does:
//!   the damage timer only moves while a flame lives, so a puppet set on fire again later in the
//!   entity's life is hurt at once, once per step, until the timer has caught up;
//! * the step that applies damage does nothing else (no flame is removed in it);
//! * nothing asks whether the puppet lives: its body burns on until it is gone (T09-942).
//!
//! **Not modelled.** The first damage application comes one increment after the ignition (the
//! entity's timer starts then); the model flame on a thing that is not a puppet (the effect on a
//! prop the flamer touches) is the presentation's.
//!
//! Sim-safe like [`crate::projectile`]: a `BTreeMap`, a `dt` the caller gives, no wall clock.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;

use crate::entities::GameplayWorld;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};

/// `ffp_slDamageAmount`: the damage of one application.
pub const DAMAGE_AMOUNT: f32 = 5.0;
/// `ffp_fApplyDamageIncrement`: seconds between two applications.
pub const APPLY_INCREMENT: f32 = 1.0;
/// `ffp_fFlameLifetime`: seconds one flame lasts (renewed when the puppet is hit again).
pub const FLAME_LIFETIME: f32 = 4.0;
/// `ffp_fFlameEntityLifetime`: seconds the flame entity itself lives.
pub const ENTITY_LIFETIME: f32 = 7.5;
/// `ffp_ctMaxFlames`: the most flames on one puppet.
pub const MAX_FLAMES: usize = 5;
/// How long the entity really lives, seconds: twice `ffp_fFlameEntityLifetime` (module docs).
pub const ENTITY_LIFE: f32 = ENTITY_LIFETIME * 2.0;
/// A hit closer than this (metres) to a burning flame renews it instead of adding one.
pub const REUSE_DISTANCE: f32 = 0.5;
/// The puppet's immersion (0 dry, 1 under) above which the fire goes out.
pub const WATER_OUT: f32 = 0.3;

/// One burning puppet's flame entity.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Burn {
    /// Seconds each flame has left.
    flames: Vec<f32>,
    /// Where each flame took hold, from the puppet's feet (parallel to `flames`; a flame from an
    /// older save has none and is never renewed by a hit).
    spots: Vec<[f32; 3]>,
    /// Seconds the entity itself has left.
    entity_left: f32,
    /// Seconds until the next damage application; it goes below zero while no flame burns.
    apply_in: f32,
    /// T09-855: the seat of the player who set it alight last.
    seat: u32,
}

/// Every burning puppet of a level (module docs).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Flames {
    burning: BTreeMap<TargetId, Burn>,
}

impl Flames {
    /// Nothing burns.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many puppets burn.
    #[must_use]
    pub fn len(&self) -> usize {
        self.burning.len()
    }

    /// Whether nothing burns.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.burning.is_empty()
    }

    /// Whether `target` is burning.
    #[must_use]
    pub fn is_burning(&self, target: TargetId) -> bool {
        self.burning.contains_key(&target)
    }

    /// How many flames `target` carries (0 when it does not burn).
    #[must_use]
    pub fn flame_count(&self, target: TargetId) -> usize {
        self.burning.get(&target).map_or(0, |b| b.flames.len())
    }

    /// Every burning puppet and how many flames it carries (for the presentation, T04-054).
    pub fn burning(&self) -> impl Iterator<Item = (TargetId, usize)> + '_ {
        self.burning.iter().map(|(&id, b)| (id, b.flames.len()))
    }

    /// A flamer projectile hit `target` at `spot`, metres from the puppet's feet
    /// (`CFlameEntity::AddFlame`): the first hit creates the entity; with all [`MAX_FLAMES`] burning
    /// nothing happens; a flame within [`REUSE_DISTANCE`] of `spot` is renewed; otherwise a flame is added.
    pub fn ignite(&mut self, target: TargetId, spot: Vec3) {
        let burn = self.burning.entry(target).or_insert_with(|| Burn {
            flames: Vec::new(),
            spots: Vec::new(),
            entity_left: ENTITY_LIFE,
            apply_in: APPLY_INCREMENT,
            seat: 0,
        });
        burn.seat = GameplayWorld::acting_seat_now();
        if burn.flames.len() >= MAX_FLAMES {
            return;
        }
        let near = burn.spots.iter().position(|s| {
            Vec3::new(s[0], s[1], s[2]).distance_squared(spot) < REUSE_DISTANCE * REUSE_DISTANCE
        });
        if let Some(index) = near.filter(|&i| i < burn.flames.len()) {
            burn.flames[index] = FLAME_LIFETIME;
            return;
        }
        // A save of before the spots: pad the list so that indices stay parallel.
        while burn.spots.len() < burn.flames.len() {
            burn.spots.push([f32::INFINITY; 3]);
        }
        burn.flames.push(FLAME_LIFETIME);
        burn.spots.push(spot.to_array());
    }

    /// Advance every fire by `dt` seconds and hurt the burning puppets (`CFlameEntity::OnStep`).
    /// `targets` is every living puppet; one that is no longer among them stops burning unless its
    /// body `lies` there, which burns on until it is gone; so does one for which `immersion` (how far into water the puppet stands, 0 to 1) is above
    /// [`WATER_OUT`]. The damage is [`DamageType::Heat`], dealt by `dealer` (whoever lit them: the
    /// player). Returns every puppet this killed. A non-positive or non-finite `dt` does nothing.
    /// The seat who lit `target`, if it burns.
    #[must_use]
    pub fn lit_by(&self, target: TargetId) -> Option<u32> {
        self.burning.get(&target).map(|b| b.seat)
    }

    pub fn step(
        &mut self,
        dt: f32,
        dealer: TargetId,
        targets: &mut [&mut dyn DamageTarget],
        immersion: &dyn Fn(TargetId) -> f32,
        lies: &dyn Fn(TargetId) -> bool,
    ) -> Vec<TargetId> {
        let mut killed = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return killed;
        }
        self.burning.retain(|id, burn| {
            let target = targets.iter_mut().find(|t| t.target_id() == *id);
            if target.is_none() && !lies(*id) {
                return false;
            }
            if immersion(*id) > WATER_OUT {
                return false;
            }
            burn.entity_left -= dt;
            for left in &mut burn.flames {
                *left -= dt;
            }
            burn.apply_in -= dt;
            if let Some(target) = target
                && burn.apply_in <= 0.0
                && !burn.flames.is_empty()
            {
                burn.apply_in += APPLY_INCREMENT;
                // T09-855: the tick hurts in the name of who lit it, whoever's turn it is.
                let before = GameplayWorld::blame_seat(burn.seat);
                let fatal = target.receive_damage(DamageHit {
                    impulse: None,
                    amount: DAMAGE_AMOUNT,
                    damage_type: DamageType::Heat,
                    dealer,
                    direction: Vec3::ZERO,
                    point: target.position(),
                });
                GameplayWorld::blame_seat(before);
                if fatal {
                    killed.push(*id);
                }
                return true;
            }
            if burn.entity_left <= 0.0 {
                return false;
            }
            let mut index = 0;
            burn.flames.retain(|left| {
                let keep = *left > 0.0;
                if !keep && index < burn.spots.len() {
                    burn.spots.remove(index);
                } else {
                    index += 1;
                }
                keep
            });
            true
        });
        killed
    }
}

#[cfg(test)]
#[path = "flames_tests.rs"]
mod tests;
