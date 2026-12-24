//! The level's camera shakers (`SShakerEffectEntity`, roadmap T09-255; the numbers are
//! [`crate::shaker`]). A child of `entities`.
//!
//! A script's `StartShaking` starts the shake from this tick, `StopShaking` ends it. The level's
//! own shakers all wait for a script (the entity's last property is 1; a shaker made by a
//! model's destruction starts at once, which is T09-065). The play session asks
//! [`GameplayWorld::view_shake`] for the shake of the view at the eye's place every frame.
//!
//! The shaker's place is its entity's, so one that hangs on another entity (the thunder switch of
//! `1_7`) is where that is now.

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};

use super::{GameplayWorld, hazard_glue::number};
use crate::macros::ActionOutcome;
use crate::shaker::{Shaker, ShakingParams, ViewShake};

/// The shaker properties' own member that holds the ten numbers.
const OWNER: &str = "SShakerEffectProperties";

/// The most shakes of breaking models and of animations that run at once.
const MAX_BURST_SHAKES: usize = 64;

/// The numbers of a shaker record (`ep_spShakingParams`).
fn params_of(record: &Record) -> Option<ShakingParams> {
    let RecordValue::Struct(members) =
        record.find(&MemberKey::named(OWNER, "ep_spShakingParams"))?
    else {
        return None;
    };
    let get = |name: &str| -> Option<f32> {
        members
            .iter()
            .find(|m| m.owner == "CShakingParams" && m.name == name)
            .and_then(|m| match m.value {
                RecordValue::Float(v) => Some(v as f32),
                RecordValue::Int(v) => Some(v as f32),
                _ => None,
            })
    };
    let defaults = ShakingParams::default();
    let params = ShakingParams {
        hot_spot: get("sp_fHotSpot").unwrap_or(defaults.hot_spot),
        fall_off: get("sp_fFallOff").unwrap_or(defaults.fall_off),
        damping: get("sp_fDamping").unwrap_or(defaults.damping),
        y_intensity: get("sp_fYIntensity").unwrap_or(defaults.y_intensity),
        z_intensity: get("sp_fZIntensity").unwrap_or(defaults.z_intensity),
        b_intensity: get("sp_fBIntensity").unwrap_or(defaults.b_intensity),
        y_freq: get("sp_fYFreq").unwrap_or(defaults.y_freq),
        z_freq: get("sp_fZFreq").unwrap_or(defaults.z_freq),
        b_freq: get("sp_fBFreq").unwrap_or(defaults.b_freq),
        const_period: get("sp_fConstIntensityPeriod").unwrap_or(defaults.const_period),
    };
    let finite = [
        params.hot_spot,
        params.fall_off,
        params.damping,
        params.y_intensity,
        params.z_intensity,
        params.b_intensity,
        params.y_freq,
        params.z_freq,
        params.b_freq,
        params.const_period,
    ]
    .iter()
    .all(|v| v.is_finite());
    finite.then_some(params)
}

impl GameplayWorld {
    /// Read the level's shakers.
    pub(super) fn collect_shakers(&mut self, records: &[Record], report: &SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(&report.entities) {
            if record.class != "SShakerEffectEntity" {
                continue;
            }
            let (Some(id), Some(params)) = (id, params_of(record)) else {
                continue;
            };
            let mut shaker = Shaker::new(params);
            // A shaker whose last property says so starts with the level (the destruction ones).
            if number(record, OWNER, "10") == 0.0
                && record.find(&MemberKey::named(OWNER, "10")).is_some()
            {
                shaker.start(self.shake_clock);
            }
            self.shakers.insert(id, shaker);
        }
    }

    /// `StartShaking` and `StopShaking` on shakers.
    pub(super) fn shaker_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
    ) -> Option<ActionOutcome> {
        let start = match name {
            "StartShaking" => true,
            "StopShaking" => false,
            _ => return None,
        };
        if targets.is_empty() || !targets.iter().all(|t| self.shakers.contains_key(t)) {
            return None;
        }
        let now = self.shake_clock;
        for t in targets {
            if let Some(shaker) = self.shakers.get_mut(t) {
                if start {
                    shaker.start(now);
                } else {
                    shaker.stop();
                }
            }
        }
        Some(ActionOutcome::Done)
    }

    /// The shakers' clock goes on; the shakes that died down are forgotten.
    pub(super) fn step_shakes(&mut self, dt: f32) {
        self.shake_clock += f64::from(dt);
        let now = self.shake_clock;
        self.burst_shakes.retain(|(_, s)| !s.is_over(now));
    }

    /// What the shakers do to a view whose eye is at `eye` now.
    #[must_use]
    pub fn view_shake(&self, eye: Vec3) -> ViewShake {
        let mut total = ViewShake::default();
        for (&id, shaker) in &self.shakers {
            if shaker.started_at().is_none() {
                continue;
            }
            let Some(place) = self.entity_position(id) else {
                continue;
            };
            total += shaker.view_shake(self.shake_clock, place.distance(eye));
        }
        for (place, shaker) in &self.burst_shakes {
            total += shaker.view_shake(self.shake_clock, place.distance(eye));
        }
        total
    }

    /// A model's destruction shaker (T09-201, `CDFXShaker`) or an animation's shake event (T09-500) went off at `place`: the view shakes by `params` from now
    /// until it dies down. At most 64 at once, the oldest dropped.
    pub fn shake_from(&mut self, place: Vec3, params: ShakingParams) {
        if !place.is_finite() {
            return;
        }
        let mut shaker = Shaker::new(params);
        shaker.start(self.shake_clock);
        if self.burst_shakes.len() >= MAX_BURST_SHAKES {
            self.burst_shakes.remove(0);
        }
        self.burst_shakes.push((place, shaker));
    }

    /// How many shakes of breaking models and animations are still running.
    #[must_use]
    pub fn burst_shake_count(&self) -> usize {
        self.burst_shakes.len()
    }

    /// The level's shakers.
    pub fn shaker_ids(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.shakers.keys().copied()
    }

    /// Start the shaker `id` as `StartShaking` does; false when it is not a shaker.
    pub fn start_shaking(&mut self, id: EntityId) -> bool {
        let now = self.shake_clock;
        self.shakers.get_mut(&id).map(|s| s.start(now)).is_some()
    }

    /// How many shakers the level has.
    #[must_use]
    pub fn shaker_count(&self) -> usize {
        self.shakers.len()
    }

    /// The shaker `id` of the level, when it is one.
    #[must_use]
    pub fn shaker(&self, id: EntityId) -> Option<&Shaker> {
        self.shakers.get(&id)
    }

    /// The simulation seconds the shakers have run.
    #[must_use]
    pub fn shake_time(&self) -> f64 {
        self.shake_clock
    }
}

#[cfg(test)]
impl GameplayWorld {
    /// Put a shaker into a world made without a level file: a record-less entity `id` carries it.
    pub(crate) fn insert_shaker(&mut self, id: EntityId, shaker: Shaker) {
        self.shakers.insert(id, shaker);
    }
}

#[cfg(test)]
#[path = "entities_shakers_tests.rs"]
mod tests;
