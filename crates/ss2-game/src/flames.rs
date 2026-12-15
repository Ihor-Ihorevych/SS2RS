//! Burning puppets: what the flamer leaves behind (roadmap T09-015, `CFlameEntity` and its
//! `CFlameHitData` records, `docs/re/projectile-classes.md` section 5.4).
//!
//! A flamer projectile that touches a puppet sets it on fire ([`Flames::ignite`]): the puppet gets
//! one flame entity (made on the first hit, found again after that) and one more flame per hit up
//! to [`MAX_FLAMES`]; a hit while all of them burn renews the oldest. [`Flames::step`] then hurts
//! the puppet by [`DAMAGE_AMOUNT`] every [`APPLY_INCREMENT`] seconds while at least one flame is
//! alive, lets each flame go out [`FLAME_LIFETIME`] seconds after it was made or renewed, and
//! drops the whole entity when the last flame is out or [`ENTITY_LIFETIME`] seconds have passed.
//!
//! **Where the numbers come from.** The eleven members of the global parameter file's
//! `ggp_ffpFlamerFlameParams`, named by the member-order rule (`docs/re/projectile-classes.md`
//! section 5.4, **medium**): the damage amount 5, the increment 1.0 s, the flame lifetime 4.0 s,
//! the entity lifetime 7.5 s and the most flames 5. They are restated here, not read at run time,
//! like the other global-parameter numbers this crate keeps (`crate::power_ups`).
//!
//! **Not modelled.** The burning sound (the mixer's; the flames' effect, placed on the bones, is the
//! app's from [`Flames::burning`], T04-054), and the cases where a puppet cannot burn (immune
//! puppets, a puppet in water: "not resolved" in the spec) — every hit puppet burns here. The first
//! damage application comes one increment after the ignition (the spec does not say whether the
//! original applies one at once).
//!
//! Sim-safe like [`crate::projectile`]: a `BTreeMap`, a `dt` the caller gives, no wall clock.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;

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

/// One burning puppet's flame entity.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Burn {
    /// Seconds each live flame has left.
    flames: Vec<f32>,
    /// Seconds the entity itself has left.
    entity_left: f32,
    /// Seconds until the next damage application.
    apply_in: f32,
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

    /// A flamer projectile hit `target` (`CFlameEntity::AddFlame`): the first hit creates the
    /// entity, every hit adds a flame, or renews the one closest to going out when all
    /// [`MAX_FLAMES`] already burn.
    pub fn ignite(&mut self, target: TargetId) {
        let burn = self.burning.entry(target).or_insert_with(|| Burn {
            flames: Vec::new(),
            entity_left: ENTITY_LIFETIME,
            apply_in: APPLY_INCREMENT,
        });
        if burn.flames.len() < MAX_FLAMES {
            burn.flames.push(FLAME_LIFETIME);
        } else if let Some(oldest) = burn
            .flames
            .iter_mut()
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        {
            *oldest = FLAME_LIFETIME;
        }
    }

    /// Advance every fire by `dt` seconds and hurt the burning puppets (`CFlameEntity::OnStep`).
    /// `targets` is every living puppet; one that is no longer among them stops burning. The damage
    /// is [`DamageType::Heat`], dealt by `dealer` (whoever lit them: the player). Returns every
    /// puppet this killed. A non-positive or non-finite `dt` does nothing.
    pub fn step(
        &mut self,
        dt: f32,
        dealer: TargetId,
        targets: &mut [&mut dyn DamageTarget],
    ) -> Vec<TargetId> {
        let mut killed = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return killed;
        }
        self.burning.retain(|id, burn| {
            let Some(target) = targets.iter_mut().find(|t| t.target_id() == *id) else {
                return false;
            };
            burn.entity_left -= dt;
            for left in &mut burn.flames {
                *left -= dt;
            }
            burn.flames.retain(|left| *left > 0.0);
            if burn.flames.is_empty() || burn.entity_left <= 0.0 {
                return false;
            }
            burn.apply_in -= dt;
            if burn.apply_in <= 0.0 {
                burn.apply_in += APPLY_INCREMENT;
                let fatal = target.receive_damage(DamageHit {
                    amount: DAMAGE_AMOUNT,
                    damage_type: DamageType::Heat,
                    dealer,
                    direction: Vec3::ZERO,
                    point: target.position(),
                });
                if fatal {
                    killed.push(*id);
                    return false;
                }
            }
            true
        });
        killed
    }
}

#[cfg(test)]
#[path = "flames_tests.rs"]
mod tests;
