//! The foe manager at work in the world (T09-171, rules in [`crate::foe`]): who is there to be
//! fought this tick, which foe each puppet takes, keeps and changes, and who its attacks go at.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_physics::query::SpatialQuery;
use ss2_physics::visibility::Perception;
use ss2_sim::EntityId;

use super::{Alignment, GameplayWorld, PuppetRuntime, player_slot_of, puppet_forward};
use crate::action_select::{ActionRng, UnitRng as _};
use crate::foe::{self, Candidate, Foe, Rank, Request, Roster};
use crate::projectile::{DamageTarget as _, TargetId};
use crate::senses::{self, Looker, Ranges, Sensitivity};

/// Whom a puppet's blow or shot is meant for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AttackTarget {
    /// The player.
    Player,
    /// Another puppet.
    Puppet {
        /// Its damage target.
        target: TargetId,
        /// What is aimed at.
        aim: Vec3,
        /// Its feet.
        position: Vec3,
        /// How fast it moves (what a shot leads it by).
        velocity: Vec3,
    },
    /// Nobody: the foe is gone, or the attacker has none and is not against the player.
    Nobody,
}

/// The character `dealer` names; `seat` is who it was, should it be a player.
fn foe_of(dealer: TargetId, seat: u32, seats: &[u32]) -> Option<Foe> {
    match dealer.0.checked_sub(1) {
        Some(bits) => Some(Foe::Puppet(EntityId::from_u64(bits))),
        None => index_of(seats, seat).map(Foe::Player),
    }
}

/// The seat of the player at `index` of the list the AI is given. `seats` is empty until a
/// session says ([`GameplayWorld::set_ai_player_slots`]): the index is the seat then.
pub(super) fn seat_of(seats: &[u32], index: usize) -> u32 {
    seats
        .get(index)
        .copied()
        .unwrap_or_else(|| u32::try_from(index).unwrap_or(0))
}

/// The place of seat `seat` in that list; `None` for a player who is not in it (dead, unseen).
pub(super) fn index_of(seats: &[u32], seat: u32) -> Option<usize> {
    if seats.is_empty() {
        return usize::try_from(seat).ok();
    }
    seats.iter().position(|&s| s == seat)
}

/// What the puppet looks from.
fn looker<'a>(puppet: &PuppetRuntime, senses: &'a senses::Senses, eye: Vec3) -> Looker<'a> {
    Looker {
        senses,
        ranges: puppet.brain.as_ref().map_or(Ranges::UNLIMITED, |b| Ranges {
            active: b.def.active_range,
            sense: b.def.sense_range,
        }),
        position: puppet.position,
        eye,
        forward: puppet_forward(puppet),
        own_collider: puppet.collider_id(),
    }
}

/// Whether nothing but characters stands between the puppet's eyes and `target`.
pub(super) fn clear_of_walls<S: SpatialQuery>(
    puppet: &PuppetRuntime,
    perception: &Perception,
    physics: &S,
    eye: Vec3,
    target: Vec3,
) -> bool {
    let senses = puppet.senses;
    senses::can_see(&looker(puppet, &senses, eye), perception, physics, target)
}

/// Ask the foe manager for `candidate` (`AssignFoe`); `true` when it is the new foe. A low rank
/// asked of a puppet with no foe only starts the reaction delay `delay` ([`foe::reaction_delay`]).
fn assign(
    puppet: &mut PuppetRuntime,
    candidate: &Candidate,
    rank: Rank,
    now: f32,
    delay: f32,
) -> bool {
    let request = Request {
        foe: candidate.foe,
        rank,
        evil: puppet.alignment == Alignment::Evil,
        allow_player: puppet.actions.foe.allow_player,
        allow_non_player: puppet.actions.foe.allow_non_player,
        now,
        delay,
    };
    if !puppet.foes.assign(puppet.blackboard.foe, request) {
        return false;
    }
    observe_foe(puppet, candidate, now);
    true
}

/// The foe is taken: the blackboard learns of it.
fn observe_foe(puppet: &mut PuppetRuntime, candidate: &Candidate, now: f32) {
    let health = puppet.blackboard.health_ratio;
    puppet
        .blackboard
        .observe_sight(Some((candidate.foe, candidate.eye)), health, now);
}

/// How long this puppet takes to react to a first sighting, with the difficulty's `scale`.
fn reaction_delay(puppet: &PuppetRuntime, scale: f32) -> f32 {
    foe::reaction_delay(
        puppet.brain.as_ref().map(|b| b.def.initial_reaction_period),
        scale,
    )
}

/// The nearest character of `roster` the puppet may fight that `wanted` accepts.
fn nearest<'a>(
    puppet: &PuppetRuntime,
    roster: &'a Roster,
    wanted: impl Fn(&Candidate) -> bool,
) -> Option<(&'a Candidate, f32)> {
    let me = Foe::Puppet(puppet.entity);
    roster
        .enemies(me, puppet.alignment, &puppet.kind)
        .filter(|c| wanted(c))
        .map(|c| (c, c.position.distance(puppet.position)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// `SwitchToClosestPlayer`.
fn switch_to_closest_player(puppet: &mut PuppetRuntime, roster: &Roster, now: f32) -> bool {
    let Some((player, _)) = nearest(puppet, roster, |c| c.foe.is_player()) else {
        return false;
    };
    assign(puppet, player, Rank::Always, now, 0.0)
}

/// Whether the behaviour changes foes by itself (`fad_fAutoChangeFoeChance` above zero).
fn auto_change_chance(puppet: &PuppetRuntime) -> f32 {
    puppet
        .brain
        .as_ref()
        .map_or(0.0, |b| b.def.auto_change_foe_chance)
}

/// One look of the foe manager: damage taken and screams heard are turned into foes, a foe
/// held is kept, changed or lost, and without one the next candidate is looked at. Answers the
/// foe **seen** now: who, where, and whether a clear line reaches it. `reaction_scale` is the
/// difficulty's `dif_fInitialDelayMultiplier`.
///
/// The manager sleeps between looks ([`foe::sleep_time`]): in between, a held foe is answered from
/// the last look. Damage, a scream, a first spawn step and a waiting reaction delay wake it.
#[allow(clippy::too_many_arguments)]
pub(super) fn choose_foe<S: SpatialQuery>(
    puppet: &mut PuppetRuntime,
    roster: &Roster,
    perception: &Perception,
    physics: &S,
    eye: Vec3,
    now: f32,
    reaction_scale: f32,
    seats: &[u32],
) -> Option<(Foe, Vec3, bool)> {
    let awake = puppet.blackboard.heard_foe.is_some()
        || puppet.damaged_by.is_some()
        || puppet.touched_by.is_some()
        || puppet.just_spawned
        || puppet.foes.pending().is_some()
        || puppet.foes.retarget
        || puppet.examine.is_some();
    if !awake && puppet.foes.look_at.is_some_and(|at| now < at) {
        // Nobody to look for yet: nothing to answer.
        let foe = puppet.blackboard.foe?;
        // Still asleep: the foe is where it is now, seen as it was at the last look.
        if let Some(held) = roster.get(foe) {
            return puppet
                .foes
                .last_look
                .map(|line_of_sight| (held.foe, held.eye, line_of_sight));
        }
    }
    let before = puppet.blackboard.foe;
    let born = puppet.just_spawned;
    let answer = look(
        puppet,
        roster,
        perception,
        physics,
        eye,
        now,
        reaction_scale,
        seats,
    );
    puppet.foes.last_look = answer.map(|(_, _, line)| line);
    // A puppet with no behaviour file does not sleep (a stand-in: the original's brainless puppets
    // look every 5 s, but every one the game places is passive and never looks at all).
    puppet.foes.look_at = Some(
        if puppet.blackboard.foe != before || born || puppet.brain.is_none() {
            // A new foe enters the tracking state, which looks again at once; the step after the
            // birth is no look.
            now
        } else {
            let me = Foe::Puppet(puppet.entity);
            let nearest = roster
                .enemies(me, puppet.alignment, &puppet.kind)
                .map(|c| c.position.distance(puppet.position))
                .min_by(f32::total_cmp);
            let (active, threat) = puppet
                .brain
                .as_ref()
                .map_or((0.0, 0.0), |b| (b.def.active_range, b.def.threat_range));
            now + foe::sleep_time(nearest, active, threat)
        },
    );
    answer
}

/// One look of the foe manager, awake.
#[allow(clippy::too_many_arguments)]
fn look<S: SpatialQuery>(
    puppet: &mut PuppetRuntime,
    roster: &Roster,
    perception: &Perception,
    physics: &S,
    eye: Vec3,
    now: f32,
    reaction_scale: f32,
    seats: &[u32],
) -> Option<(Foe, Vec3, bool)> {
    let heard = puppet.blackboard.heard_foe.take();
    if std::mem::take(&mut puppet.just_spawned) {
        // The first look comes a step after the birth: the script that made the puppet has
        // had its say by then (`macDisablePlayerFoes` on `SpawneeAvailable`).
        return None;
    }
    let damaged_by = puppet.damaged_by.take();
    let touched_by = puppet.touched_by.take();
    if puppet.script.ai_disabled
        || puppet.script.deaf
        || now < puppet.actions.foe.search_blocked_until
    {
        return None;
    }
    let me = Foe::Puppet(puppet.entity);
    // The foe died.
    if let Some(held @ Foe::Puppet(_)) = puppet.blackboard.foe
        && roster.get(held).is_none()
    {
        if roster
            .enemies(me, puppet.alignment, &puppet.kind)
            .next()
            .is_some()
        {
            puppet.blackboard.forget();
        } else {
            // `AllFoesDied`; the foe is dropped when the moment is raised.
            puppet.moments.foes_died();
            return None;
        }
    }
    let mut senses = puppet.senses;
    if puppet.examine.is_some() {
        // `GetFoeSeekingFOVDeg` is 360 while it walks to a sound.
        senses.fov_override = senses::CHARACTER_FOV_DEGREES;
    }
    let delay = reaction_delay(puppet, reaction_scale);
    // `OnBrainDamaged`.
    if senses.sensitivity.raw() > 1
        && let Some(by) = damaged_by
            .and_then(|d| foe_of(d, puppet.damaged_by_seat, seats))
            .and_then(|f| roster.get(f))
        && foe::may_be_enemies(me, puppet.alignment, &puppet.kind, by, true)
    {
        assign(puppet, by, Rank::Damaged, now, 0.0);
    }
    // `OnTouchedByBrain` (T09-750): only the alignment rule is asked.
    if let Some(by) = touched_by
        .and_then(|t| foe_of(t, 0, seats))
        .and_then(|f| roster.get(f))
        && foe::may_be_enemies(me, puppet.alignment, &puppet.kind, by, false)
    {
        assign(puppet, by, Rank::Touched, now, 0.0);
    }
    // The reaction delay of a first foe is over: it is the foe now, whether it is still in sight
    // or not (`AssignFoeNow`; the brain's `FoeAssigned` follows from the foe changing).
    if puppet.blackboard.foe.is_none()
        && let Some((waiting, rank)) = puppet.foes.take_due(now)
        && let Some(waiting) = roster.get(waiting)
        && foe::may_be_enemies(me, puppet.alignment, &puppet.kind, waiting, false)
        && if waiting.foe.is_player() {
            puppet.actions.foe.allow_player
        } else {
            puppet.actions.foe.allow_non_player
        }
    {
        puppet.foes.take(waiting.foe, rank);
        observe_foe(puppet, waiting, now);
    }
    // A scream.
    if puppet.blackboard.foe.is_none()
        && let Some(about) = heard.and_then(|f| roster.get(f))
        && foe::may_be_enemies(me, puppet.alignment, &puppet.kind, about, false)
    {
        let rank = if senses.sensitivity == Sensitivity::HearThroughWalls {
            Rank::Heard
        } else {
            Rank::Seen
        };
        if assign(puppet, about, rank, now, delay) {
            return Some((about.foe, about.eye, false));
        }
    }
    // T09-322: the player foe is gone from the list (died, left, out of lives): the nearest player
    // left is the foe at once, whatever the sleep and the reaction delay; the checks below go on from it.
    if std::mem::take(&mut puppet.foes.retarget) && puppet.blackboard.foe.is_none() {
        switch_to_closest_player(puppet, roster, now);
    }
    let evil = puppet.alignment == Alignment::Evil;
    let steady = auto_change_chance(puppet) <= 0.0;
    let last_was_other = puppet.foes.last_was_player == Some(false);
    if puppet.blackboard.foe.is_none() {
        if !(evil && steady && last_was_other && switch_to_closest_player(puppet, roster, now)) {
            let candidate = foe::next_candidate(
                roster,
                me,
                puppet.alignment,
                &puppet.kind,
                puppet.foes.last_tested,
                crate::enemy_attacks::deterministic_unit(puppet.entity),
            )?;
            if !senses.sensitivity.looks_for_foe() {
                return None;
            }
            puppet.foes.last_tested = Some(candidate.foe);
            let sight = senses::look_for_foe(
                &looker(puppet, &senses, eye),
                perception,
                physics,
                &[candidate.eye],
            )?;
            let rank = if sight.line_of_sight || senses.sensitivity == Sensitivity::SeeThroughWalls
            {
                Rank::Seen
            } else {
                Rank::Sensed
            };
            return assign(puppet, candidate, rank, now, delay).then_some((
                candidate.foe,
                candidate.eye,
                sight.line_of_sight,
            ));
        }
    } else {
        if evil
            && !puppet.script.boss
            && steady
            && last_was_other
            && now - puppet.blackboard.foe_assigned_at > foe::PLAYER_SWITCH_SECONDS
        {
            switch_to_closest_player(puppet, roster, now);
        }
        // A possible foe inside the threat range takes over.
        let threat = puppet.brain.as_ref().map_or(0.0, |b| b.def.threat_range);
        if let Some((near, distance)) = nearest(puppet, roster, |_| true)
            && distance < threat
        {
            assign(puppet, near, Rank::Near, now, 0.0);
        }
    }
    // Tracking: can the foe still be seen?
    let held = roster.get(puppet.blackboard.foe?)?;
    let sight = senses::track_foe(
        &looker(puppet, &senses, eye),
        perception,
        physics,
        0,
        held.eye,
    )?;
    Some((held.foe, held.eye, sight.line_of_sight))
}

/// `TrySwitchingToAnotherFoe`, with the behaviour's chance, after an attack of the puppet ended:
/// the nearest other foe in a clear line, not much farther than the one held.
pub(super) fn try_other_foe<S: SpatialQuery>(
    puppet: &mut PuppetRuntime,
    roster: &Roster,
    perception: &Perception,
    physics: &S,
    eye: Vec3,
    now: f32,
) {
    let chance = auto_change_chance(puppet);
    if chance <= 0.0 {
        return;
    }
    let Some(held) = puppet.blackboard.foe.and_then(|f| roster.get(f)) else {
        return;
    };
    let reach = held.position.distance(puppet.position) * foe::SWITCH_REACH;
    let draw = puppet
        .blackboard
        .action_rng
        .get_or_insert_with(|| ActionRng::for_key(puppet.entity.to_u64()))
        .next_unit();
    if draw >= chance {
        return;
    }
    let me = Foe::Puppet(puppet.entity);
    let mut others: Vec<(f32, &Candidate)> = roster
        .enemies(me, puppet.alignment, &puppet.kind)
        .filter(|c| c.foe != held.foe)
        .map(|c| (c.position.distance(puppet.position), c))
        .filter(|(d, _)| *d <= reach)
        .collect();
    others.sort_by(|a, b| a.0.total_cmp(&b.0));
    let senses = puppet.senses;
    let seen = others
        .into_iter()
        .find(|(_, c)| senses::can_see(&looker(puppet, &senses, eye), perception, physics, c.eye));
    if let Some((_, other)) = seen {
        assign(puppet, other, Rank::Always, now, 0.0);
    }
}

/// The character class of `puppet`: its parameter file's name. `None` for one without a file,
/// which is nobody's kin.
fn class_of(puppet: &PuppetRuntime) -> Option<String> {
    let path = puppet.params_path.as_deref()?;
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    (!stem.is_empty()).then(|| stem.to_ascii_lowercase())
}

/// Add a puppet to the world, tell everybody whose hits are not an evil character's
/// ([`PuppetRuntime::friends`]), and tell its kind about it ([`PuppetRuntime::kin`]).
pub(super) fn insert_puppet(
    friends: &mut Arc<BTreeSet<TargetId>>,
    puppets: &mut BTreeMap<EntityId, PuppetRuntime>,
    id: EntityId,
    mut puppet: PuppetRuntime,
) {
    if puppet.alignment != Alignment::Evil {
        Arc::make_mut(friends).insert(puppet.target_id());
        for other in puppets.values_mut() {
            other.friends = friends.clone();
        }
    }
    puppet.friends = friends.clone();
    if let Some(class) = class_of(&puppet) {
        let is_kin = |other: &PuppetRuntime| class_of(other).as_ref() == Some(&class);
        let mut kin: BTreeSet<TargetId> = puppets
            .values()
            .filter(|p| is_kin(p))
            .map(|p| p.target_id())
            .collect();
        kin.insert(puppet.target_id());
        let kin = Arc::new(kin);
        for other in puppets.values_mut().filter(|p| is_kin(p)) {
            other.kin = kin.clone();
        }
        puppet.kin = kin;
    }
    puppets.insert(id, puppet);
}

#[cfg(test)]
impl GameplayWorld {
    /// For tests that need a puppet to have its foe on the next tick: the puppets look at
    /// `players` (the first look comes a step after the birth, so twice), then the clock runs
    /// past every reaction delay (T09-096: a first foe of low rank waits 0.5 s times the
    /// difficulty's multiplier, 0.75 s at most). The next tick takes the foe. Answers the attacks
    /// the ticks fired (a puppet that already had its foe may fire).
    pub(crate) fn wait_out_reaction_delay<S: SpatialQuery>(
        &mut self,
        physics: &S,
        players: &[Vec3],
        profile: &crate::ai::AiProfile,
    ) -> Vec<crate::ai::AttackEvent> {
        let mut fired = Vec::new();
        for _ in 0..2 {
            fired.extend(self.think_ai(physics, players, profile, 1e-3));
        }
        self.ai_time += 1.0;
        fired
    }
}

impl GameplayWorld {
    /// The list of players the AI is given changed (a player died, came back or went invisible):
    /// every puppet's player foe keeps pointing at the same player. `map` gives a player's new
    /// index, `None` when that player is not in the list any more; a puppet that hunted such a
    /// player lets go of it, so that its next look takes the nearest one left (T08-052).
    pub fn remap_foe_players(&mut self, map: impl Fn(usize) -> Option<usize>) {
        let remap = |foe: Foe| match foe {
            Foe::Player(i) => map(i).map(Foe::Player),
            other => Some(other),
        };
        for puppet in self.puppets.values_mut() {
            if let Some(foe) = puppet.blackboard.foe
                && remap(foe) != Some(foe)
            {
                match remap(foe) {
                    Some(now) => puppet.blackboard.foe = Some(now),
                    None => {
                        puppet.blackboard.forget();
                        // T09-322: the next player is taken at once (a puppet asleep between two
                        // looks would stand idle for up to 5 s).
                        puppet.foes.retarget = true;
                    }
                }
            }
            puppet.blackboard.heard_foe = puppet.blackboard.heard_foe.and_then(remap);
            puppet.foes.last_tested = puppet.foes.last_tested.and_then(remap);
            puppet.foes.remap_pending(remap);
            puppet.moments.remap_known_foe(remap);
            // Who is there to be fought changed: every manager looks again now.
            puppet.foes.look_at = None;
        }
    }

    /// The list of players the AI is given changed without a foe to keep (the first player came, or
    /// returned after everybody was gone): every foe manager looks again now, so no puppet sleeps
    /// through the arrival of a player in its range (T09-322).
    pub fn wake_foe_managers(&mut self) {
        for puppet in self.puppets.values_mut() {
            puppet.foes.look_at = None;
        }
    }

    /// Which seat each player of the list the AI is given stands for (T08-052).
    pub fn set_ai_player_slots(&mut self, slots: Vec<u32>) {
        self.ai_player_slots = slots;
    }

    /// Everybody who can be fought this tick: the players at `players`, then the puppets.
    pub(super) fn foe_roster(&self, players: &[Vec3], eye_height: f32) -> Roster {
        let ridden = self.player_ridden();
        let players = players.iter().enumerate().map(|(i, &at)| Candidate {
            foe: Foe::Player(i),
            eye: at,
            position: at,
            alignment: Alignment::Good,
            kind: foe::Kind::default(),
        });
        let puppets = self
            .puppets
            .values()
            .filter(|p| p.present() && !ridden.contains(&p.entity))
            .map(|p| Candidate {
                foe: Foe::Puppet(p.entity),
                eye: p.eye_point(eye_height),
                position: p.position,
                alignment: p.alignment,
                kind: p.kind.clone(),
            });
        Roster::new(players.chain(puppets).collect())
    }

    /// The index (into the player list [`Self::think_ai`] was given) of the player `attacker`
    /// hunts, if it hunts one.
    #[must_use]
    pub fn attack_foe_player(&self, attacker: EntityId) -> Option<usize> {
        match self.puppet(attacker)?.blackboard.foe {
            Some(Foe::Player(i)) => Some(i),
            _ => None,
        }
    }

    /// Whom the attacks of `attacker` are meant for now.
    #[must_use]
    pub fn attack_target(&self, attacker: EntityId) -> AttackTarget {
        let Some(puppet) = self.puppet(attacker) else {
            return AttackTarget::Nobody;
        };
        match puppet.blackboard.foe {
            Some(foe) => self.target_of(foe),
            None if senses::can_be_enemy_to_alignment(puppet.alignment, Alignment::Good) => {
                AttackTarget::Player
            }
            None => AttackTarget::Nobody,
        }
    }

    /// `foe` as the target of an attack: nobody when it is a puppet that is gone.
    pub(crate) fn target_of(&self, foe: Foe) -> AttackTarget {
        let Foe::Puppet(id) = foe else {
            return AttackTarget::Player;
        };
        self.puppet(id)
            .map_or(AttackTarget::Nobody, |foe| AttackTarget::Puppet {
                target: foe.target_id(),
                aim: if foe.body.is_some() {
                    foe.shoot_target()
                } else {
                    foe.position + Vec3::Y * ((foe.hull.bottom + foe.hull.top) * 0.5)
                },
                position: foe.position,
                velocity: foe.velocity,
            })
    }

    /// A melee blow's kick on the body of the puppet `target` ([`PuppetRuntime::body_kick`]).
    pub(crate) fn kick_target(&mut self, target: TargetId, impulse: Vec3) {
        if let Some(puppet) = self
            .puppets
            .values_mut()
            .find(|p| p.present() && p.target_id() == target)
        {
            puppet.body_kick(impulse);
        }
    }

    /// Hurt the puppet whose damage target is `target`.
    pub(crate) fn hurt_target(&mut self, target: TargetId, hit: crate::projectile::DamageHit) {
        if let Some(puppet) = self
            .puppets
            .values_mut()
            .find(|p| p.present() && p.target_id() == target)
        {
            puppet.receive_damage(hit);
        }
    }

    /// The script commands of the foe manager: `macDisablePlayerFoes`,
    /// `macDisableNonPlayerFoes` (their argument is `TRUE` when left out), `HuntFoe` and
    /// `ForceFoe`.
    pub(super) fn foe_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[crate::macros::MacroValue],
    ) -> Option<crate::macros::ActionOutcome> {
        use crate::macros::{ActionOutcome, MacroValue};
        let disable = args
            .first()
            .and_then(MacroValue::number)
            .is_none_or(|v| v != 0.0);
        let hunted = match name {
            "macDisablePlayerFoes" | "macDisableNonPlayerFoes" => None,
            "HuntFoe" | "ForceFoe" => {
                let id = args.first().and_then(MacroValue::entity)?;
                match player_slot_of(id) {
                    // Nobody to hunt when that player is dead or unseen.
                    Some(slot) => index_of(&self.ai_player_slots, slot).map(|index| Candidate {
                        foe: Foe::Player(index),
                        eye: self.entity_position(id).unwrap_or(Vec3::ZERO),
                        position: self.entity_position(id).unwrap_or(Vec3::ZERO),
                        alignment: Alignment::Good,
                        kind: foe::Kind::default(),
                    }),
                    None => {
                        let p = self.puppet(id)?;
                        Some(Candidate {
                            foe: Foe::Puppet(id),
                            eye: p.eye_point(crate::ai::AiProfile::default().eye_height),
                            position: p.position,
                            alignment: p.alignment,
                            kind: p.kind.clone(),
                        })
                    }
                }
            }
            _ => return None,
        };
        let now = self.ai_time;
        let mut any = false;
        for &id in targets {
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            any = true;
            match (name, &hunted) {
                ("macDisablePlayerFoes", _) => {
                    puppet.actions.foe.allow_player = !disable;
                    puppet.foes.look_at = None;
                }
                ("macDisableNonPlayerFoes", _) => {
                    puppet.actions.foe.allow_non_player = !disable;
                    puppet.foes.look_at = None;
                }
                // T09-194: a forced foe need not be an enemy (the fighter of 1_2 is told
                // to shoot the villagers' plane).
                ("ForceFoe", Some(prey)) => {
                    assign(puppet, prey, Rank::Forced, now, 0.0);
                }
                (_, Some(prey)) => {
                    let me = Foe::Puppet(id);
                    if foe::may_be_enemies(me, puppet.alignment, &puppet.kind, prey, false) {
                        assign(puppet, prey, Rank::Hunting, now, 0.0);
                    }
                }
                _ => {}
            }
        }
        any.then_some(ActionOutcome::Done)
    }
}

#[cfg(test)]
#[path = "entities_foes_tests.rs"]
mod tests;
