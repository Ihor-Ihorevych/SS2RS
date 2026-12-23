//! The diamond hands of the Kleerofski arena (`CDiamondHandEntity`, roadmap T09-020d;
//! `docs/re/bouncer-motor-joint-rules.md` section 6, checked against the game module's own
//! `OnStep`, `OnReceiveDamage`, `GetHealthRatio`, `SetHealthRatio`, `Disable` and
//! `GetRandomBeamPassingDiamond`; nothing disagreed with the spec).
//!
//! Fourteen hands stand round the arena of `4_4_bossarena`, each holding a crystal. Shooting a
//! hand takes its health (500) down and the hand opens as far as the health is gone; a fully open
//! hand is `Activated`. The hands of the chain (the first, the links and the last; the other six
//! are for show) pass a beam on from the first one, hand by hand, as long as each is fully open,
//! and the beam grows at 40 units a second. When the last hand's beam reaches its full length the
//! circle is closed (`CircleClosed`): the arena script destroys the central diamond and the boss
//! can no longer heal on it.
//!
//! * **Health**: 0 to 500. A hit of the kicking kind does nothing, nor one dealt by an evil
//!   character (the boss's own fire cannot open the hands); a hand at 0 takes no more.
//!   `SetHealthRatio(r)` sets the health to the integer of `r x 500` **without a clamp** (the
//!   script's 100 closes a hand for good: 50,000 points, read back as a ratio of 100).
//! * **Opening**: the wanted ratio is `clamp(1 - health / 500, 0, 1)` and the hand's ratio moves
//!   to it by at most half a unit a second. `Activated` when it becomes exactly 1, `Deactivated`
//!   when it leaves 1; at half open the hand starts calling `HalfOpened` every
//!   `en_fActivatedOscilatorPeriod` seconds (15), and stops when it closes below half.
//! * **The beam** (run by the first hand): its target length is the sum of `en_fDistanceToNext`
//!   along the chain while each hand is fully open; one length shared by the chain follows it at
//!   40 a second, and each hand's beam is `clamp(length - en_fPathLength, 0,
//!   en_fDistanceToNext)` long, hidden at 0. A beam is set only when it changes by more than the
//!   tolerance (0.2), the same tolerance within which the last beam closes the circle.
//! * `Disable` hides a hand's beams and stops it (no opening, no beam, no event); hits still take
//!   its health.
//! * `GetRandomBeamPassingDiamond` (of the first hand only, else `NULL`): one of the fully open
//!   hands the beam has reached, at random.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_physics::query::ColliderId;
use ss2_sim::EntityId;

use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::prop_hulls::PlacedHull;

/// A hand's health when it is closed.
pub const FULL_HEALTH: i32 = 500;
/// The health of one ratio unit (`GetHealthRatio` = health x 0.002).
const HEALTH_PER_RATIO: f32 = 500.0;
/// How fast a hand opens or closes, ratio per second.
pub const OPENING_SPEED: f32 = 0.5;
/// How fast the beam grows or shrinks, units per second.
pub const BEAM_SPEED: f32 = 40.0;
/// A beam changes, and the circle closes, beyond (within) this much of a unit.
pub const BEAM_TOLERANCE: f32 = 0.2;
/// The length a co-op snapshot gives the beam of a disabled hand.
const STOPPED: f32 = -1.0;
/// The delay of the first `HalfOpened` after a hand passes half open, seconds.
const OSCILLATOR_START: f32 = 0.00001;

/// Where a hand is in the chain (`en_cptType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ChainPlace {
    /// Not in the chain (`CPT_FAKE`).
    Fake,
    /// Where the beam starts (`CPT_FIRST`).
    First,
    /// Between (`CPT_LINK`).
    Link,
    /// Where the circle closes (`CPT_LAST`).
    Last,
}

impl ChainPlace {
    /// From the record's number; `None` for one the game does not know.
    #[must_use]
    pub fn from_number(n: i64) -> Option<Self> {
        Some(match n {
            0 => Self::Fake,
            1 => Self::First,
            2 => Self::Link,
            3 => Self::Last,
            _ => return None,
        })
    }
}

/// One hand.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiamondHand {
    /// Its entity.
    pub entity: EntityId,
    /// Where its crystal is: what a blast or a homing shot measures to.
    pub centre: Vec3,
    /// What a shot meets of it: the hulls of its two hands and its crystal where the level stores
    /// them (at rest: they do not open with it).
    pub hulls: Vec<PlacedHull>,
    /// The damage dealers that are evil characters now (their hits do nothing).
    pub(crate) evil: Vec<TargetId>,
    /// Its place in the chain.
    pub place: ChainPlace,
    /// The next hand of the chain (`en_henNext`).
    pub next: Option<EntityId>,
    /// How far along the chain from the first hand it is (`en_fPathLength`).
    pub path_length: f32,
    /// The length of its beam (`en_fDistanceToNext`).
    pub distance_to_next: f32,
    /// Seconds between two `HalfOpened` (`en_fActivatedOscilatorPeriod`).
    pub oscillator_period: f32,
    health: i32,
    ratio: f32,
    /// Its beam's length; `None` while hidden.
    beam: Option<f32>,
    /// The beam's length when last shown (a hidden beam keeps it).
    beam_length: f32,
    circle_closed_sent: bool,
    /// `Disable` stopped it.
    disabled: bool,
    /// Seconds until the next `HalfOpened`, while at least half open.
    oscillator: Option<f32>,
}

impl DiamondHand {
    /// A closed hand, as it boots (`OnBoot`: health 500, closed, beams hidden).
    #[must_use]
    pub fn new(
        entity: EntityId,
        place: ChainPlace,
        next: Option<EntityId>,
        path_length: f32,
        distance: f32,
    ) -> Self {
        Self {
            entity,
            centre: Vec3::ZERO,
            hulls: Vec::new(),
            evil: Vec::new(),
            place,
            next,
            path_length,
            distance_to_next: distance,
            oscillator_period: 15.0,
            health: FULL_HEALTH,
            ratio: 0.0,
            beam: None,
            beam_length: distance,
            circle_closed_sent: false,
            disabled: false,
            oscillator: None,
        }
    }

    /// Its health.
    #[must_use]
    pub fn health(&self) -> i32 {
        self.health
    }

    /// `GetHealthRatio`.
    #[must_use]
    pub fn health_ratio(&self) -> f32 {
        self.health as f32 / HEALTH_PER_RATIO
    }

    /// `SetHealthRatio` (module docs: no clamp).
    pub fn set_health_ratio(&mut self, ratio: f32) {
        let health = (ratio * HEALTH_PER_RATIO).trunc();
        self.health = if health.is_finite() {
            health.clamp(i32::MIN as f32, i32::MAX as f32) as i32
        } else {
            0
        };
    }

    /// How far open it is, 0 to 1.
    #[must_use]
    pub fn opened(&self) -> f32 {
        self.ratio
    }

    /// The length of its beam, `None` while hidden.
    #[must_use]
    pub fn beam(&self) -> Option<f32> {
        self.beam
    }

    /// Make it look as the host of a co-op game says (T09-264): what [`Self::beam_look`] gave there.
    pub(crate) fn set_look(&mut self, opened: f32, beam: Option<f32>) {
        self.ratio = opened;
        self.disabled = beam == Some(STOPPED);
        self.beam = beam.filter(|_| !self.disabled);
    }

    /// Its beam for a co-op snapshot: the length, or [`STOPPED`] for a hand that is disabled.
    pub(crate) fn beam_look(&self) -> Option<f32> {
        if self.disabled {
            Some(STOPPED)
        } else {
            self.beam
        }
    }

    /// Whether `Disable` stopped it.
    #[must_use]
    pub fn disabled(&self) -> bool {
        self.disabled
    }

    /// `OnReceiveDamage` of a hit of `amount` points (module docs); `kick` for the kicking kind,
    /// `by_evil` for a hit an evil character dealt. Whether the health changed.
    pub fn receive_damage(&mut self, amount: f32, kick: bool, by_evil: bool) -> bool {
        if kick || by_evil || self.health <= 0 || !amount.is_finite() {
            return false;
        }
        let before = self.health;
        let left = self.health as f32 - amount.trunc();
        self.health = left.clamp(0.0, FULL_HEALTH as f32) as i32;
        self.health != before
    }

    /// `Disable`: the beams hide and the hand stops.
    pub fn disable(&mut self) {
        self.beam = None;
        self.disabled = true;
    }

    /// Move the ratio for `dt` seconds; the events it raises, in order.
    fn step_opening(&mut self, dt: f32, events: &mut Vec<&'static str>) {
        let before = self.ratio;
        let wanted = (1.0 - self.health as f32 / HEALTH_PER_RATIO).clamp(0.0, 1.0);
        let most = dt * OPENING_SPEED;
        let change = (wanted - before).clamp(-most, most);
        if change > 0.0 {
            self.ratio = (before + change).min(wanted);
        } else if change < 0.0 {
            self.ratio = (before + change).max(wanted);
        }
        if before < 0.5 && self.ratio >= 0.5 {
            self.oscillator = Some(OSCILLATOR_START);
        } else if before >= 0.5 && self.ratio < 0.5 {
            self.oscillator = None;
        }
        if before < 1.0 && self.ratio == 1.0 {
            events.push("Activated");
        } else if before == 1.0 && self.ratio != 1.0 {
            events.push("Deactivated");
        }
        if let Some(left) = self.oscillator.as_mut() {
            *left -= dt;
            if *left <= 0.0 {
                events.push("HalfOpened");
                *left += self.oscillator_period.max(dt.max(f32::EPSILON));
            }
        }
    }

    /// Show the beam at `length` (hidden at 0), when it changed by more than the tolerance.
    fn set_beam(&mut self, length: f32) {
        let shown = self.beam.unwrap_or(self.beam_length);
        if (shown - length).abs() <= BEAM_TOLERANCE {
            return;
        }
        if length == 0.0 {
            self.beam = None;
        } else {
            self.beam = Some(length);
            self.beam_length = length;
        }
    }
}

impl DamageTarget for DiamondHand {
    fn target_id(&self) -> TargetId {
        TargetId(self.entity.to_u64() + 1)
    }

    fn collider_id(&self) -> ColliderId {
        ColliderId(self.entity.to_u64())
    }

    fn position(&self) -> Vec3 {
        self.centre
    }

    fn blast_points(&self) -> [Vec3; 3] {
        let (low, high) = self
            .hulls
            .iter()
            .fold((self.centre, self.centre), |(l, h), hull| {
                (l.min(hull.position), h.max(hull.position))
            });
        [low, self.centre, high]
    }

    /// Scenery: no homing at it.
    fn is_enemy_of_player(&self) -> bool {
        false
    }

    fn stops_beam(&self) -> bool {
        true
    }

    /// Never a kill.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        let kick = hit.damage_type == DamageType::Kicking;
        let by_evil = self.evil.contains(&hit.dealer);
        DiamondHand::receive_damage(self, hit.amount, kick, by_evil);
        false
    }
}

/// The hands of a level and the beam they share.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DiamondChain {
    /// Every hand, by entity.
    pub hands: BTreeMap<EntityId, DiamondHand>,
    /// The length the beam grows to.
    target: f32,
    /// The beam's length now.
    length: f32,
}

impl DiamondChain {
    /// The beam's length now.
    #[must_use]
    pub fn beam_length(&self) -> f32 {
        self.length
    }

    /// One step of every hand that is not disabled; the events, by hand, in order.
    pub fn step(&mut self, dt: f32) -> Vec<(EntityId, &'static str)> {
        let mut out = Vec::new();
        if !(dt.is_finite() && dt > 0.0) {
            return out;
        }
        let mut events = Vec::new();
        for (&id, hand) in self.hands.iter_mut().filter(|(_, h)| !h.disabled) {
            events.clear();
            hand.step_opening(dt, &mut events);
            out.extend(events.iter().map(|&e| (id, e)));
        }
        let firsts: Vec<EntityId> = self
            .hands
            .iter()
            .filter(|(_, h)| h.place == ChainPlace::First && !h.disabled)
            .map(|(&id, _)| id)
            .collect();
        for first in firsts {
            self.step_beam(first, dt);
        }
        for (&id, hand) in self.hands.iter_mut().filter(|(_, h)| !h.disabled) {
            if hand.place == ChainPlace::Last
                && !hand.circle_closed_sent
                && hand
                    .beam
                    .is_some_and(|b| (b - hand.distance_to_next).abs() < BEAM_TOLERANCE)
            {
                hand.circle_closed_sent = true;
                out.push((id, "CircleClosed"));
            }
        }
        out
    }

    /// The crystals the beam has reached and waits at: the ones to open next. Theirs glow in the other colour.
    #[must_use]
    pub fn waiting(&self) -> Vec<EntityId> {
        self.hands
            .iter()
            .filter(|(_, h)| h.place == ChainPlace::First && !h.disabled)
            .filter_map(|(&first, _)| {
                let chain = self.chain_from(first);
                let at = chain.iter().find(|id| {
                    let hand = &self.hands[id];
                    hand.beam.unwrap_or(0.0) < hand.distance_to_next - BEAM_TOLERANCE
                })?;
                // While the beam is on its way it is at no crystal.
                self.hands[at].beam.is_none().then_some(*at)
            })
            .collect()
    }

    /// The hands of the chain from `first`, in order (a loop is followed once).
    fn chain_from(&self, first: EntityId) -> Vec<EntityId> {
        let mut chain = Vec::new();
        let mut at = Some(first);
        while let Some(id) = at {
            if chain.contains(&id) || !self.hands.contains_key(&id) {
                break;
            }
            chain.push(id);
            at = self.hands[&id].next;
        }
        chain
    }

    /// The first hand's beam update (module docs).
    fn step_beam(&mut self, first: EntityId, dt: f32) {
        let chain = self.chain_from(first);
        let mut target = 0.0;
        for id in &chain {
            let hand = &self.hands[id];
            if hand.ratio != 1.0 {
                break;
            }
            target += hand.distance_to_next;
        }
        self.target = target;
        let most = dt * BEAM_SPEED;
        if (target - self.length).abs() <= most {
            self.length = target;
        } else {
            self.length += (target - self.length).clamp(-most, most);
        }
        let length = self.length;
        for id in chain {
            let hand = self.hands.get_mut(&id).expect("in the chain");
            let beam = (length - hand.path_length).clamp(0.0, hand.distance_to_next.max(0.0));
            hand.set_beam(beam);
        }
    }

    /// `GetRandomBeamPassingDiamond` of `first` with `fraction` in [0, 1) (module docs).
    #[must_use]
    pub fn random_beam_passing(&self, first: EntityId, fraction: f32) -> Option<EntityId> {
        let hand = self.hands.get(&first)?;
        if hand.place != ChainPlace::First || hand.ratio != 1.0 {
            return None;
        }
        let mut reached = Vec::new();
        for id in self.chain_from(first) {
            let hand = &self.hands[&id];
            if hand.ratio != 1.0 || hand.path_length > self.target {
                break;
            }
            reached.push(id);
        }
        if reached.is_empty() {
            return None;
        }
        let pick = (fraction * reached.len() as f32) as usize;
        reached.get(pick.min(reached.len() - 1)).copied()
    }
}

#[cfg(test)]
#[path = "diamond_hands_tests.rs"]
mod tests;
