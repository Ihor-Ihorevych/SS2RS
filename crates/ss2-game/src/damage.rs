//! The unified damage pipeline (roadmap T09-003): one [`Damage`] record and one
//! [`receive_damage`] function implementing `docs/re/puppet-damage.md` section 1's order of
//! operations end to end — the dealer/alignment gate, the enemy-vs-enemy multiplier, the
//! co-op/difficulty `GetReceiveDamageMultiplier`, the floor to a minimum of 1, the sniper
//! multiplier, the armour-absorption split ([`crate::entities::apply_armor_split`], reused
//! unchanged), the knockback impulse (`ApplyDamageImpact`'s own exemption list) and the fatal-hit
//! signal a caller turns into kill credit (`OnIKilledPuppet`). **One path for both a puppet
//! ([`crate::entities::PuppetRuntime`]) and the player ([`crate::player::PlayerVitals`])**,
//! through the small [`DamageReceiver`] trait both implement — replacing the two separate,
//! multiplier-blind entry points T09-001 had (`PuppetRuntime::receive_damage` calling
//! [`crate::entities::apply_armor_split`] directly, and `PlayerVitals::apply_damage` calling
//! [`crate::entities::apply_damage_to_player`] directly, neither aware of the enemy-vs-enemy
//! multiplier, the co-op divisor, the sniper multiplier, the floor to a minimum of 1, knockback or
//! kill credit).
//!
//! ## What is wired into the live game today, and what is only tested directly
//!
//! This engine has no multiplayer session and no deathmatch mode yet (`crate::rules` module docs:
//! [`crate::rules::SinglePlayerCampaign`] is the only [`crate::rules::GameMode`]), so the only
//! dealer a live hit can name is the player ([`crate::play::PLAYER_TARGET`]), who is never
//! alignment [`crate::entities::Alignment::Evil`] — the enemy-vs-enemy multiplier and the co-op
//! divisor therefore never actually fire through [`crate::entities::PuppetRuntime`]'s own
//! [`crate::projectile::DamageTarget::receive_damage`] today, only through this module's own unit
//! tests, which build the formula's inputs by hand exactly as `docs/re/puppet-damage.md`'s test
//! vectors do. The difficulty multiplier, the floor to a minimum of 1, the sniper multiplier, the
//! armour split, knockback and kill credit *are* live, for a puppet hit by a hitscan pellet
//! ([`crate::hitscan::fire_hitscan`]) or an explosion ([`crate::projectile::apply_explosion`]) and
//! for the player hit by an AI attack ([`crate::play::PlaySession::update`]).
//!
//! ## Numbers, by source
//!
//! - **Spec** (`docs/re/puppet-entity-classes.md` section 7, `docs/re/puppet-damage.md` section 1
//!   step 1): the enemy-vs-enemy multiplier ([`ENEMY_VS_ENEMY_MULTIPLIER`], 6), the co-op/
//!   extra-enemy-strength formula ([`CoopEnemyStrength::multiplier`]): `m = 1 / (1 + 0.01 x (P-1)
//!   x S) x 1 / (1 + 0.01 x E)`; the floor to a minimum of 1 after that multiplier
//!   (`docs/re/puppet-damage.md` section 1 step 1: "never zero, never negative, unless it started
//!   negative"); the sniper multiplier applied, and floored again, after that (section 1 step 2,
//!   test vector D); `ApplyDamageImpact`'s exemption list ([`is_impact_exempt`]: types 24, 9, 14,
//!   15 — cross-checked against `docs/re/trigger-area-rules.md` section 1, an exact match).
//! - **Provisional** (`docs/re/puppet-damage.md` section 3's own table and section 4: "exact
//!   values unresolved"): the two impulse-scale constants (`IMPACT_SCALE`/`SOFT_IMPACT_SCALE`,
//!   the candidates the page names for `cutting 0.25`/`explosion 1.5`) and the impulse-to-metres
//!   conversion (`KNOCKBACK_METRES_PER_IMPULSE`) — this engine's puppets carry no mass or
//!   velocity (`crate::entities::PuppetRuntime` has only a position), so "the physical kick" is
//!   modelled as an instant position offset, not a real impulse on a body. The corpse's own fixed,
//!   smaller impulse scale (section 4: "≈66.7") is **not modelled**: a target already dead when a
//!   hit's call began never reaches the knockback step here either (section 1 step 3:
//!   "everything below this point ... only runs when the puppet was still alive").
//! - **Not modelled** (out of this task's scope, split off): the accumulated-damage/explosion
//!   threshold counter (`docs/re/puppet-record-members.md` section 5.1 — a "gib" mechanic, no
//!   caller exists yet); `OnHullTouched`'s kicker/material damage and `ApplyMaterialDamage`
//!   (section 6 of the spec); fall damage (the spec's own negative result, section 6.3).

use ss2_core::math::Vec3;

use crate::entities::{Alignment, KILL_SENTINEL, apply_armor_split};
use crate::projectile::{DamageType, TargetId};

/// `ggp_fEnemyVSEnemyDamageMultiplier` (`docs/re/puppet-damage.md` section 1 step 1): both dealer
/// and target alignment [`Alignment::Evil`], gated by `gpp_bEnemiesCanFightEachother`
/// ([`ReceiveContext::enemies_can_fight_each_other`]).
pub const ENEMY_VS_ENEMY_MULTIPLIER: f32 = 6.0;

/// Who dealt a hit (`docs/re/puppet-damage.md` section 1 step 6: "if the dealer is itself a
/// puppet entity"). This engine's only caller that can name a dealer today is the player (module
/// docs); [`Self::World`] covers every hit with no dealer puppet (a kicker, material damage, an AI
/// attack — none of which are modelled with a real dealer yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dealer {
    /// A puppet (including the player's own) by its stable [`TargetId`].
    Puppet(TargetId),
    /// No dealer puppet: the world, an environment hazard, or a source this engine does not
    /// track a `TargetId` for yet.
    World,
}

/// One hit, fully addressed (`docs/re/puppet-damage.md`'s own `CDamage` record): `amount` is the
/// **raw, pre-multiplier** amount (negative for a healing record, `>=` `KILL_SENTINEL`
/// (`crate::entities::KILL_SENTINEL`) for the kill-all/Serious-Bomb sentinel); `direction`/
/// `point` feed the knockback impulse (module docs: an instant position offset, not a real
/// physics impulse).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Damage {
    /// The raw amount, before any multiplier in [`receive_damage`].
    pub amount: f32,
    /// Shared by the direct hit and area damage (`docs/re/weapon-runtime-behaviour.md` section
    /// 3); only [`DamageType::SniperBullet`] and [`is_impact_exempt`]'s four types change this
    /// pipeline's own behaviour.
    pub damage_type: DamageType,
    /// Who dealt it (for the enemy-vs-enemy gate and the caller's own kill credit).
    pub dealer: Dealer,
    /// The force direction for the knockback impulse (not required to be unit length; a zero
    /// vector produces no knockback at all).
    pub direction: Vec3,
    /// Where the hit happened (kept for a future hit-FX consumer; not read by this pipeline).
    pub point: Vec3,
}

/// `docs/re/puppet-entity-classes.md` section 7's `GetReceiveDamageMultiplier` co-op/
/// extra-enemy-strength formula, for an **evil** puppet only (module docs: the player's own
/// override ignores this entirely, reading only difficulty). [`Self::SOLO`] (one player, no extra
/// strength) always gives 1.0, matching a fresh single-player game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoopEnemyStrength {
    /// The number of players, P (a world-info count; treated as at least 1).
    pub players: u32,
    /// `sgp_iExtraEnemyStrength`, E, a percentage (0 = none).
    pub extra_enemy_strength: i32,
    /// `sgp_iEnemyStrengthPerPlayer`, S, a percentage per extra player.
    pub enemy_strength_per_player: i32,
}

impl CoopEnemyStrength {
    /// One player, no extra strength: the formula's own 1.0 (module docs).
    pub const SOLO: Self = Self {
        players: 1,
        extra_enemy_strength: 0,
        enemy_strength_per_player: 0,
    };

    /// `m = 1 / (1 + 0.01 x (P-1) x S) x 1 / (1 + 0.01 x E)` (`docs/re/puppet-entity-classes.md`
    /// section 7; `docs/re/puppet-damage.md` test vector B). A setting pathological enough to make
    /// either factor non-positive falls back to 1.0 — a defensive clamp, not a reading (no data
    /// supports a negative strength).
    #[must_use]
    pub fn multiplier(&self) -> f32 {
        let extra_players = (self.players.max(1) - 1) as f32;
        let a = 1.0 + 0.01 * extra_players * self.enemy_strength_per_player as f32;
        let b = 1.0 + 0.01 * self.extra_enemy_strength as f32;
        if a > 0.0 && b > 0.0 {
            1.0 / (a * b)
        } else {
            1.0
        }
    }
}

impl Default for CoopEnemyStrength {
    fn default() -> Self {
        Self::SOLO
    }
}

/// The session context [`receive_damage`] needs beyond the hit and the target's own state
/// (`docs/re/puppet-damage.md` section 1): whether this is a deathmatch-type session (module
/// docs: never true in this engine today — no deathmatch mode exists), whether
/// `gpp_bEnemiesCanFightEachother` is on, the co-op/extra-enemy-strength settings and the
/// difficulty's own player-damage multiplier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReceiveContext {
    /// Deathmatch-type session: skips the knockback accumulator entirely
    /// (`docs/re/puppet-damage.md` section 1 step 2/section 5) and the player's own multiplier is
    /// 1.0 regardless of difficulty (section 1 step 1).
    pub deathmatch: bool,
    /// `gpp_bEnemiesCanFightEachother`: gates the enemy-vs-enemy multiplier.
    pub enemies_can_fight_each_other: bool,
    /// The co-op/extra-enemy-strength settings (ignored for a player target).
    pub coop_enemy_strength: CoopEnemyStrength,
    /// `dif_fPlayerDamageMultiplier` of the active difficulty, already resolved to 1.0 if
    /// `deathmatch` (`docs/re/puppet-damage.md` section 1 step 1); ignored for a non-player
    /// target.
    pub player_damage_multiplier: f32,
}

impl ReceiveContext {
    /// Single-player, solo, no enemy-vs-enemy (module docs: this engine's only real mode today).
    #[must_use]
    pub fn single_player(player_damage_multiplier: f32) -> Self {
        Self {
            deathmatch: false,
            enemies_can_fight_each_other: false,
            coop_enemy_strength: CoopEnemyStrength::SOLO,
            player_damage_multiplier,
        }
    }
}

/// What [`receive_damage`] needs to read and write on the thing being hit — implemented by
/// [`crate::entities::PuppetRuntime`] and [`crate::player::PlayerVitals`] (module docs: "one path
/// for both").
pub trait DamageReceiver {
    /// Current health.
    fn health(&self) -> f32;
    /// Current armour.
    fn armor(&self) -> f32;
    /// Write both back at once (`docs/re/puppet-damage.md` section 1 step 5: "the setters are each
    /// called only when the computed value actually differs" — an implementor that cares may skip
    /// a no-op write itself; this pipeline always calls it once health or armour changed).
    fn set_health_armor(&mut self, health: f32, armor: f32);
    /// Whether this target was alive **before** this hit (section 1 step 3's gate).
    fn is_alive(&self) -> bool;
    /// Mark dead or alive (this pipeline only ever calls it with `false`, on a fatal hit).
    fn set_alive(&mut self, alive: bool);
    /// The Team component, for the enemy-vs-enemy test. The player's own implementation may
    /// answer anything but [`Alignment::Evil`] (module docs: a player is never evil).
    fn alignment(&self) -> Alignment;
    /// Whether this is the **player's own** puppet (section 1 step 1: the player's override of
    /// `GetReceiveDamageMultiplier` ignores co-op/alignment entirely and reads only difficulty).
    fn is_player(&self) -> bool;
    /// `mpp_fSniperDamageMultiplier` (default 1.0; `docs/re/puppet-record-members.md` section 7).
    fn sniper_multiplier(&self) -> f32;
}

/// What one [`receive_damage`] call did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReceiveOutcome {
    /// D, after every multiplier, before the armour split (diagnostics/tests —
    /// `docs/re/puppet-damage.md`'s own test vectors are given in terms of this number).
    pub scaled_amount: f32,
    /// Whether this hit was fatal: the caller's own cue for kill credit/`OnIKilledPuppet`
    /// (section 1 step 6 — this module only signals it; the caller already knows the `Dealer` and
    /// both target ids).
    pub died: bool,
    /// The knockback displacement to add to the target's own position (module docs: an instant
    /// offset, not a real impulse); `None` for an exempt damage type, a non-positive D, a
    /// deathmatch-type session, a zero direction, or a target already dead when the call began.
    pub knockback: Option<Vec3>,
}

/// `ApplyDamageImpact`'s exemption list (`docs/re/puppet-damage.md` section 4; cross-checked
/// against `docs/re/trigger-area-rules.md` section 1 — an exact match, the spec's own invariant
/// 3): killer, falling, heat and cold never produce a knockback impulse.
#[must_use]
pub fn is_impact_exempt(damage_type: DamageType) -> bool {
    matches!(
        damage_type,
        DamageType::Killer | DamageType::Falling | DamageType::Heat | DamageType::Cold
    )
}

/// **Provisional** (module docs): the two impulse-scale constants of `ApplyDamageImpact` section
/// 4, candidates for the `cutting 0.25`/`explosion 1.5` entries (exact floats unresolved).
const IMPACT_SCALE: f32 = 1.5;
const SOFT_IMPACT_SCALE: f32 = 0.25;

/// **Provisional** (module docs): turns the clamped impulse magnitude into a position offset in
/// metres.
pub const KNOCKBACK_METRES_PER_IMPULSE: f32 = 1.0 / 500.0;

/// Recovers the raw, pre-metres impulse magnitude a [`ReceiveOutcome::knockback`] vector was
/// built from (the inverse of this module's own metres-per-impulse conversion) — the same units
/// `kop_fKOKickImpulse` is stored in (`docs/re/puppet-legged-sequences.md` section 1,
/// `SKnockOutParams`). This engine models no real physics impulse for `CheckImpulseForKnockOut`
/// to read directly (module docs: "an instant position offset, not a real impulse on a body"),
/// so [`receive_damage`]'s own knockback vector — the roadmap line for the knock-out task names it
/// "the natural source of the vector to gate on" — is reused here, unscaled back to impulse units.
/// A zero vector (no knockback this hit: an exempt type, deathmatch, a fatal hit, or a zero
/// direction) gives `0.0`, which never exceeds a positive `kop_fKOKickImpulse`.
#[must_use]
pub fn knockback_impulse_magnitude(knockback: Vec3) -> f32 {
    knockback.length() / KNOCKBACK_METRES_PER_IMPULSE
}

/// The impulse magnitude of `d` (already the post-multiplier, pre-armour-split amount) for
/// `damage_type`: clamped to 0..=5,000, then scaled per `docs/re/puppet-damage.md` section 4.
fn impulse_magnitude(d: f32, damage_type: DamageType) -> f32 {
    let clamped = d.clamp(0.0, 5000.0);
    let scale = match damage_type {
        DamageType::Explosion | DamageType::Impact => IMPACT_SCALE,
        DamageType::Drowning | DamageType::Cutting => SOFT_IMPACT_SCALE,
        _ => 1.0,
    };
    clamped * scale
}

/// T09-576: whether the player waves off a hit at once, before it touches health or armour, a hit flash or a
/// pain cry. On **Tourist and Easy** the player puppet drops damage of the explosion type that the player
/// himself dealt (his own rocket, grenade or cannon ball); from Normal up it counts, with the weapon's own
/// blast multiplier. Read in the decompiled original (the player's own damage handler, which checks the
/// difficulty after the rocket-jumping push); the check does not look at the amount, and the kill sentinel
/// of a script is never of the explosion type, so it is not special-cased.
#[must_use]
pub fn waves_off_own_blast(
    difficulty: crate::difficulty::Difficulty,
    damage: &Damage,
    player: TargetId,
) -> bool {
    use crate::difficulty::Difficulty;
    matches!(difficulty, Difficulty::Tourist | Difficulty::Easy)
        && damage.damage_type == DamageType::Explosion
        && damage.dealer == Dealer::Puppet(player)
}

/// How far down (radians) the player has to look for his own blast to throw him.
const ROCKET_JUMP_PITCH: f32 = -0.6;
/// The share of the blast's impulse the rocket-jumping option adds.
const ROCKET_JUMP_SHARE: f32 = 0.75;

/// The speed the rocket-jumping option (`sgp_bEnableRocketJumping`, T09-774) adds to a player whose
/// own blast of `area_damage` (at his distance, before the owner's multiplier) is `away` from him,
/// with the view at `pitch` (positive is up): nothing unless he looks well down.
///
/// The pitch limit and the share are the original's. **Stand-in:** the impulse itself is the one a
/// blast gives a prop ([`crate::prop_push`]), over the player's mass, with the same up ratio.
#[must_use]
pub fn rocket_jump_push(pitch: f32, area_damage: f32, away: Vec3) -> Vec3 {
    use crate::prop_push::{BLAST_IMPULSE_MAX, BLAST_IMPULSE_PER_DAMAGE, BLAST_UP_RATIO};
    if pitch >= ROCKET_JUMP_PITCH || area_damage.is_nan() || area_damage <= 0.0 {
        return Vec3::ZERO;
    }
    let impulse = (area_damage * BLAST_IMPULSE_PER_DAMAGE).min(BLAST_IMPULSE_MAX);
    let way = away.try_normalize().unwrap_or(Vec3::Y) + Vec3::Y * BLAST_UP_RATIO;
    way.try_normalize().unwrap_or(Vec3::Y)
        * (impulse * ROCKET_JUMP_SHARE / crate::solid_bodies::PLAYER_MASS)
}

/// `docs/re/puppet-damage.md` section 1's order of operations, against any [`DamageReceiver`]:
///
/// 1. The enemy-vs-enemy multiplier, then, for a positive amount only, `GetReceiveDamageMultiplier`
///    (the player's own difficulty override, or the co-op/extra-enemy-strength formula for an evil
///    puppet, or 1.0 for anything else) and a floor to a minimum of 1 — skipped entirely for the
///    kill sentinel. A heal (negative) and a zero amount pass unscaled (T09-031b, read in the
///    decompiled original: the multiplier sits behind a "more than zero" test).
/// 2. The sniper multiplier, for a `DMT_SNIPER_BULLET` hit of non-negative D, floored again.
/// 3. If the target was already dead when this call began: no further change, no knockback.
/// 4. The health/armour change: the kill sentinel zeroes health and leaves armour; a negative D raises health alone
///    (armour's setter is never called, `docs/re/puppet-damage.md` section 2); otherwise
///    [`crate::entities::apply_armor_split`].
/// 5. The knockback impulse (module docs: a position offset), for a strictly positive D of a
///    non-exempt type, outside deathmatch, with a non-zero direction — **chosen**, skipped
///    entirely for a hit this call just made fatal: the spec's own order has the kick land
///    before the health/armour change (its step 4, this function's step 5); here the push of
///    the hits that kill a puppet goes to the body it leaves (T09-586,
///    `entities_corpse_fall.rs`), and this offset is for the living.
///
/// `dealer_alignment` is the dealer's own [`Alignment`] (`None` when [`Damage::dealer`] is
/// [`Dealer::World`] or the dealer's alignment is not tracked) — only read for the enemy-vs-enemy
/// gate.
pub fn receive_damage<T: DamageReceiver>(
    damage: &Damage,
    dealer_alignment: Option<Alignment>,
    target: &mut T,
    ctx: &ReceiveContext,
) -> ReceiveOutcome {
    let was_alive = target.is_alive();
    let is_kill_sentinel = damage.amount >= KILL_SENTINEL;

    // Step 1.
    let mut d = damage.amount;
    if !is_kill_sentinel {
        if ctx.enemies_can_fight_each_other
            && target.alignment() == Alignment::Evil
            && dealer_alignment == Some(Alignment::Evil)
        {
            d *= ENEMY_VS_ENEMY_MULTIPLIER;
        }
        // T09-031b: only a positive amount is scaled (and floored): a heal (negative) is not cut
        // by the difficulty, and a zero hit stays zero, as in the original.
        if d > 0.0 {
            d *= if target.is_player() {
                ctx.player_damage_multiplier
            } else if target.alignment() == Alignment::Evil {
                ctx.coop_enemy_strength.multiplier()
            } else {
                1.0
            };
            d = d.floor().max(1.0);
        }
    }

    // Step 2.
    if !is_kill_sentinel && d >= 0.0 && damage.damage_type == DamageType::SniperBullet {
        d = (d * target.sniper_multiplier()).floor();
    }

    // Step 3.
    if !was_alive {
        return ReceiveOutcome {
            scaled_amount: d,
            died: false,
            knockback: None,
        };
    }

    // Step 5, done ahead of step 4's knockback: a fatal hit gets no position offset (a puppet's
    // body is thrown instead, T09-586).
    let mut health = target.health();
    let mut armor = target.armor();
    let died = if d < 0.0 {
        health -= d;
        false
    } else {
        apply_armor_split(d, &mut health, &mut armor)
    };
    target.set_health_armor(health, armor);
    if died {
        target.set_alive(false);
    }

    // Step 4.
    let knockback = if !died && !ctx.deathmatch && d > 0.0 && !is_impact_exempt(damage.damage_type)
    {
        let dir = damage.direction.try_normalize().unwrap_or(Vec3::ZERO);
        if dir == Vec3::ZERO {
            None
        } else {
            Some(dir * impulse_magnitude(d, damage.damage_type) * KNOCKBACK_METRES_PER_IMPULSE)
        }
    } else {
        None
    };

    ReceiveOutcome {
        scaled_amount: d,
        died,
        knockback,
    }
}

/// Who killed whom (`docs/re/puppet-damage.md` section 1 step 6: `OnIKilledPuppet`) — an event
/// stream for the score work (T09-050) and, later, a kill-feed/HUD consumer. Built by a caller
/// that has both [`receive_damage`]'s [`ReceiveOutcome::died`] and the victim's own `TargetId`
/// (this module does not itself require one, to keep [`DamageReceiver`] usable by
/// [`crate::player::PlayerVitals`], which has none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KillCredit {
    /// The puppet that died.
    pub victim: TargetId,
    /// Who dealt the fatal hit.
    pub dealer: Dealer,
    /// The fatal hit's own damage type.
    pub damage_type: DamageType,
}

#[cfg(test)]
#[path = "damage_tests.rs"]
mod tests;
