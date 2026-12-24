//! The seven [`PowerUpIndex`] timers and effects (roadmap T09-049), on top of T09-016's
//! [`crate::items::PlayerPickups::has_powerup`] (which only remembers that one was taken at least
//! once, with no timing). [`PowerUpTimers`] is the sim-safe clock
//! (`docs/re/players-session-classes.md` section 7.3's own `pi_atmPowerUp`, one end time per
//! index, kept here as sim seconds rather than wall time — no clock, no hash map, matching
//! `ss2-physics`'/`ss2-sim`'s own "sim-safe" rule even though this crate is not on that list) and
//! [`crate::play::PlaySession`] is what actually calls [`PowerUpTimers::receive`] on a pickup and
//! reads [`PowerUpTimers::is_active`]/[`PowerUpTimers::seconds_left`] to apply each effect and
//! drive the HUD.
//!
//! ## The "later end time wins" rule
//!
//! `docs/re/players-session-classes.md` section 7.3: "`ReceivePowerUp(index, seconds)` stores the
//! end time now + seconds only if it is later than the stored one: a second pickup extends, never
//! shortens." `docs/re/item-classes-vitals.md` section 5 then **corrects that page's own
//! wording**: the inventory actually stores a *start* time (`pi_atmPowerUp`), `ReceivePowerUp`
//! sets `start = now - wasted` and keeps it only if later than the stored start, and
//! `IsPowerUpActive` tests `start <= now < start + duration(index)` — "wasted" is how long a
//! *dropped* power-up (`DropPowerUp`, picked up again by someone else) had already run before it
//! was dropped. This engine has no drop mechanic (no deathmatch, no second player to drop a
//! power-up for) — module docs of `crate::items`' own "single player only" scope — so `wasted` is
//! always 0 here, which makes "later start" and "later end" the exact same comparison (the
//! duration for one index never changes between two pickups of it in the same session). This
//! module therefore stores the **end** time directly ([`PowerUpTimers::receive`]'s own `now +
//! duration`), the simpler of the two equivalent framings for the one case this engine actually
//! has, and the one the roadmap task names.
//!
//! ## Numbers, by source
//!
//! - **Spec, per-mode durations** (`docs/re/player-rules.md`'s own table, cross-checked against
//!   `docs/re/item-classes-vitals.md` section 5's "60 s in single player, 20 to 40 s in
//!   multiplayer" and `docs/re/players-session-classes.md` section 7.1's `CPowerUpDurations`
//!   member order): [`duration_seconds`]. Single player is **60 s for every one of the seven**;
//!   deathmatch/multiplayer durations are kept too (`deathmatch: bool`) even though no deathmatch
//!   mode exists yet in this engine (`crate::rules` module docs: [`crate::rules::SinglePlayerCampaign`]
//!   is the only [`crate::rules::GameMode`]) — every caller in this codebase passes `false` today,
//!   same convention as `crate::damage::ReceiveContext::single_player`.
//! - **Spec, speed** (`docs/re/player-rules.md`, `docs/re/player-movement-constants.md` line 119):
//!   `ppp_fSpeedPowerUpMultiplier` = **2.0** (data, high), [`SPEED_MULTIPLIER`].
//! - **Spec, serious damage** (`docs/re/players-session-classes.md` section 7.2
//!   `GetApplyDamageMultiplier`): **4.0** in single player/co-op, **2.5** in deathmatch (code,
//!   medium), [`damage_multiplier`].
//! - **Spec, serious score** (`docs/re/player-rules.md`'s `ggp_slSeriousScoreMultiplier`): **5**
//!   (data, high), one global number — not per-mode — [`SCORE_MULTIPLIER`].
//! - **Spec, serious jump** (`docs/re/item-classes-vitals.md` section 5's own `CSeriousJumpItem`
//!   member table): the four placed items (and their 8 records) all carry **3.8** jump
//!   multiplier, 5 s air-control period, 0.5 air-control factor, 2.2 air-control velocity
//!   multiplier — not the constructor's own different defaults (5, 5, 0.5, 1), which no placed
//!   item actually uses. [`JUMP_SPEED_MULTIPLIER`] applies only the jump multiplier, to
//!   [`ss2_physics::controller::WalkInput::jump_multiplier`]; the air-control three
//!   ([`JUMP_AIR_CONTROL`], T07-089) go to
//!   [`ss2_physics::controller::WalkInput::air_power_up`]: a jump while the power-up is on keeps the
//!   air-control window open for 5 s instead of 0.5 s, and the wished speed in the window is
//!   multiplied by 2.2 for as long as the power-up lasts.
//! - **Strength is the original's proteins** (T09-817): while it runs the player carries and throws up to
//!   1000 kg ([`crate::weights::ObjectManipulation::PROTEINS`]).
//! - **Open — labelled, not guessed** (what else [`PowerUpIndex::Strength`] does): `docs/re/player-rules.md`
//!   line 50: "the help file also says ... strength increased: only the speed and score numbers
//!   are in the data." No spec page in this repository gives a number or even a named mechanic
//!   for what "increased" means (more melee damage? a push-back resistance? something else
//!   entirely) — [`crate::play::PlaySession`] starts and shows this power-up's timer like every
//!   other one, and applies no other effect for it than the carry limits, rather than invent one.
//! - **Inferred mechanism — invulnerability**: `docs/re/players-session-classes.md` section 7.2
//!   `IsInvulnerable`: "invulnerable while `PUI_INVULNERABILITY` is active ... otherwise the
//!   parent's rule" (the vehicle-riding grace period this engine has no vehicles to need). Applied
//!   as a full block on incoming damage while active — `crate::play::PlaySession::
//!   apply_damage_to_player`'s own doc comment.
//! - **Inferred mechanism — invisibility**: no spec page states the power-up's own effect in so
//!   many words, but `docs/re/foe-manager-numbers.md` section 5 describes the *cheat* with the
//!   same name doing exactly this to the AI's own target search: "the player puppet's cheat-flag
//!   word has a bit ... that the 'Cheat - Invisible' command toggles; `CanBecomeMyEnemy` and
//!   `AssignFoe` refuse such a player." The roadmap task names "hiding the player from AI
//!   perception" as this power-up's own deliverable, and the cheat is the nearest documented
//!   mechanism for exactly that outcome under a different trigger (a timer instead of a toggle) —
//!   `crate::play::PlaySession::update` drops the player out of the list of positions handed to
//!   `crate::entities::GameplayWorld::think_ai` while this power-up is active, so no puppet can
//!   ever choose the player as its target for the duration (**medium**: the mechanism is a
//!   reading of the cheat, not of the power-up itself).

use crate::items::{POWERUP_COUNT, PowerUpIndex};

/// `ppp_fSpeedPowerUpMultiplier` (module docs): the ground-speed multiplier while
/// [`PowerUpIndex::Speed`] is active.
pub const SPEED_MULTIPLIER: f32 = 2.0;

/// `docs/re/item-classes-vitals.md` section 5 (module docs): the jump-speed multiplier while
/// [`PowerUpIndex::Jump`] is active (the data's own placed-item value, not the constructor
/// default no world uses).
pub const JUMP_SPEED_MULTIPLIER: f32 = 3.8;

/// The "serious jump" power-up's own air-control window (T07-089; the same placed-item record:
/// 5 s, factor 0.5, wished speed times 2.2), handed to
/// [`ss2_physics::controller::WalkInput::air_power_up`] while [`PowerUpIndex::Jump`] is active.
pub const JUMP_AIR_CONTROL: ss2_physics::controller::AirControl =
    ss2_physics::controller::AirControl {
        period: 5.0,
        factor: 0.5,
        velocity_multiplier: 2.2,
    };

/// `ggp_slSeriousScoreMultiplier` (module docs): one global factor, not per-mode.
pub const SCORE_MULTIPLIER: i64 = 5;

/// `GetApplyDamageMultiplier` (module docs): the player's own outgoing-damage multiplier while
/// [`PowerUpIndex::Damage`] is active.
#[must_use]
pub const fn damage_multiplier(deathmatch: bool) -> f32 {
    if deathmatch { 2.5 } else { 4.0 }
}

/// How long a pickup of `index` lasts, in `deathmatch` or not (module docs' own per-mode table).
#[must_use]
pub const fn duration_seconds(index: PowerUpIndex, deathmatch: bool) -> f32 {
    let (single_player, multiplayer) = match index {
        PowerUpIndex::Strength => (60.0, 40.0),
        PowerUpIndex::Speed => (60.0, 20.0),
        PowerUpIndex::Jump => (60.0, 40.0),
        PowerUpIndex::Damage => (60.0, 30.0),
        PowerUpIndex::Score => (60.0, 40.0),
        PowerUpIndex::Invulnerability => (60.0, 30.0),
        PowerUpIndex::Invisibility => (60.0, 30.0),
    };
    if deathmatch {
        multiplayer
    } else {
        single_player
    }
}

/// Sim seconds before zero every timer starts at (module docs: "no power-up is active" —
/// `docs/re/item-classes-vitals.md` section 5's own "1,000 s before time zero", restated here on
/// this module's own sim-seconds clock, which also starts at/near 0).
const NEVER: f32 = -1_000.0;

/// One end time per [`PowerUpIndex`] (module docs): built only by [`Self::new`], so every power-up
/// starts inactive.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PowerUpTimers {
    end: [f32; POWERUP_COUNT],
}

impl PowerUpTimers {
    /// Every power-up inactive (module docs).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            end: [NEVER; POWERUP_COUNT],
        }
    }

    /// A pickup of `index` at sim time `now`, lasting `duration_seconds(index, deathmatch)`
    /// (module docs' own "later end time wins" rule): `now + duration` replaces the stored end
    /// time only if it is later, so a pickup while already active extends rather than restarts
    /// the remaining time, and one with much of a session's time left is never shortened by a
    /// second, shorter-duration pickup of a different kind (each index has its own slot). A
    /// non-finite `now` does nothing (defensive: this would otherwise poison every future
    /// comparison with a `NaN`).
    pub fn receive(&mut self, index: PowerUpIndex, now: f32, deathmatch: bool) {
        if !now.is_finite() {
            return;
        }
        let end = now + duration_seconds(index, deathmatch);
        let slot = &mut self.end[index.slot()];
        if end > *slot {
            *slot = end;
        }
    }

    /// Whether `index` is active at sim time `now` (`start <= now < end`, module docs; here
    /// equivalently `now < end`, since nothing ever moves `now` backwards within a session).
    #[must_use]
    pub fn is_active(&self, index: PowerUpIndex, now: f32) -> bool {
        now.is_finite() && now < self.end[index.slot()]
    }

    /// Seconds left on `index`'s timer at sim time `now`, for the HUD
    /// (`docs/re/hud-classes-simple.md`'s own `CPowerUpHudElement`: "the remaining seconds as
    /// text"); `None` while inactive.
    #[must_use]
    pub fn seconds_left(&self, index: PowerUpIndex, now: f32) -> Option<f32> {
        if !now.is_finite() {
            return None;
        }
        let left = self.end[index.slot()] - now;
        (left > 0.0).then_some(left)
    }

    /// Seconds left of each power-up at `now`, in hundredths, `0` for an inactive one (T08-045: what a
    /// co-op host tells its clients).
    #[must_use]
    pub fn centis_left(&self, now: f32) -> [u16; POWERUP_COUNT] {
        let mut out = [0; POWERUP_COUNT];
        for index in PowerUpIndex::ALL {
            if let Some(left) = self.seconds_left(index, now) {
                out[index.slot()] = (left * 100.0).round().clamp(1.0, 65535.0) as u16;
            }
        }
        out
    }

    /// Make every timer read as the host says at `now` (hundredths of a second left, `0` for none).
    pub fn set_centis_left(&mut self, now: f32, left: &[u16; POWERUP_COUNT]) {
        if !now.is_finite() {
            return;
        }
        for index in PowerUpIndex::ALL {
            let centis = left[index.slot()];
            self.end[index.slot()] = if centis == 0 {
                NEVER
            } else {
                now + f32::from(centis) / 100.0
            };
        }
    }

    /// Every active power-up at sim time `now`, in `PowerUpIndex::ALL` order, with its own
    /// seconds left — for a HUD that lists all of them at once
    /// (`docs/re/hud-classes-simple.md`'s `CPowerUpHudElement` family, one element per index).
    #[must_use]
    pub fn active(&self, now: f32) -> Vec<(PowerUpIndex, f32)> {
        PowerUpIndex::ALL
            .into_iter()
            .filter_map(|index| self.seconds_left(index, now).map(|left| (index, left)))
            .collect()
    }
}

impl Default for PowerUpTimers {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "power_ups_tests.rs"]
mod tests;
