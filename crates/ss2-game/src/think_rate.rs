//! **Think rate by distance and sight** (roadmap T09-017b): the puppets that have nothing to do are stepped less often the farther they are from every player, and the less anyone can
//! see them, by the [`crate::ai_budget`] scheduler.
//!
//! The original does not scale a puppet's think rate by distance as such: what it spaces out is the foe manager's look ([`crate::foe::sleep_time`], T09-047: 0.1 s near, 5 s beyond the
//! behaviour's active range). What this module adds is the cost *around* that look: a puppet with no foe, no action, no patrol, no path and no damage to answer would otherwise run the whole
//! think step every tick only to find nothing to do. Such a **quiet** puppet ([`is_quiet`]) is stepped on the scheduler's ticks only; on the others it **coasts** (it stays settled on the
//! floor and keeps its idle animation moving, as a passive puppet does).
//!
//! Anything that makes a puppet busy makes it think every tick again at once, so a puppet that is near, hurt, alerted, fighting or walking behaves exactly as before. The only thing a
//! quiet puppet can lose is a few ticks of delay (never more than [`RatePolicy::max_interval`], half a second at 60 ticks a second) in noticing something that is not a damage, a scream or a
//! sound: the foe manager's own sleep is longer than that beyond the distance where the slowest rate applies.
//!
//! **Stand-in:** "visible" is a clear line from the nearest player's eye to the puppet's eye, whichever way the player faces (a puppet behind the player counts as seen, which only makes it
//! think more often than it needs to). Counting it as unseen would halve its rate, so that an enemy at the player's back noticed him later than one in front of him:
//! the view is left out on purpose (T09-327). The rates are [`RatePolicy::default`]'s, which are not the original's (it has none by distance); the per-tick cap is [`THOUGHT_CAP`].
//! What a step costs, and why the numbers stay: `docs/PROFILING.md`.

use std::collections::{BTreeMap, BTreeSet};

use crate::ai_budget::{AiScheduler, RatePolicy};
use crate::entities::PuppetRuntime;
use crate::puppet_anim::AnimIntent;

/// The most quiet puppets stepped on one tick. A horde of this many far puppets thinks over several ticks instead of all at once.
pub const THOUGHT_CAP: usize = 150;

/// Whether `puppet` has nothing in progress that needs stepping every tick: it walks on the ground, has no foe or sound to look into, no damage to answer, no action, animation, patrol,
/// tactic or path running, is not knocked out, riding or script-driven, and stands settled on its floor.
#[must_use]
pub fn is_quiet(puppet: &PuppetRuntime) -> bool {
    puppet.present()
        && !puppet.passive
        && puppet.brain.is_some()
        && puppet.walks_on_ground()
        && !puppet.is_riding()
        && !puppet.script.boss
        && !puppet.script.ai_disabled
        && puppet.script.forced_moment.is_none()
        && puppet.script.instance.is_none()
        && puppet.script.look.is_none()
        && matches!(puppet.ko, crate::entities::KnockOutState::None)
        && puppet.anim == AnimIntent::Idle
        && puppet.blackboard.foe.is_none()
        && puppet.blackboard.heard_foe.is_none()
        && puppet.blackboard.mover_reason == crate::ai::MoverReason::None
        && puppet.foes.pending().is_none()
        && puppet.examine.is_none()
        && puppet.damaged_by.is_none()
        && puppet.touched_by.is_none()
        && !puppet.just_spawned
        && !puppet.damaged_pending
        && puppet.accumulated_damage == 0
        && puppet.moments.is_booted()
        && puppet.moments.pending_hits() == 0
        && !puppet.moments.hears_ride_change()
        && !puppet.actions.is_busy()
        && !puppet.nav.is_navigating()
        && !puppet.nav.is_failed()
        && puppet.patrol.brain.is_none()
        // An auto patrol waiting for the body to stand still looks again every 0.1 s.
        && puppet.patrol.recheck_at.is_none()
        && puppet.patrol.current_tactic.is_none()
        && puppet.patrol.desired_tactic.is_none()
        && puppet.patrol.run.is_none()
        && puppet.ground.is_settled_at(puppet.position)
}

/// Who is stepped this tick and who coasts, among the quiet puppets.
///
/// Saved with the game (T09-574): a loaded game goes on with the same puppets held back, so that when
/// each one looks next is what it would have been without the save. The rates are the build's own and
/// are not saved.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ThinkGate {
    #[serde(skip)]
    policy: RatePolicy,
    scheduler: AiScheduler,
    /// Whether a player had a clear line to the puppet at its last step; a puppet not stepped yet counts as seen.
    seen: BTreeMap<u64, bool>,
    /// The quiet puppets that are not stepped this tick.
    coasting: BTreeSet<u64>,
}

impl Default for ThinkGate {
    fn default() -> Self {
        Self::new(RatePolicy::default(), THOUGHT_CAP)
    }
}

impl ThinkGate {
    /// A gate with `policy`'s rates and at most `cap` quiet puppets stepped per tick.
    #[must_use]
    pub fn new(policy: RatePolicy, cap: usize) -> Self {
        Self {
            policy,
            scheduler: AiScheduler::new(cap),
            seen: BTreeMap::new(),
            coasting: BTreeSet::new(),
        }
    }

    /// Decide `tick`. `quiet` lists every quiet puppet as `(key, distance to the nearest player)`. A puppet that thinks every tick anyway (the first band) is not held back. Returns
    /// the keys that are stepped now and were held back before, so the caller can look whether they are seen ([`Self::note_seen`]).
    pub fn plan(&mut self, tick: u64, quiet: &[(u64, f32)]) -> Vec<u64> {
        let live: BTreeSet<u64> = quiet.iter().map(|(k, _)| *k).collect();
        self.seen.retain(|k, _| live.contains(k));
        let agents: Vec<(u64, u32)> = quiet
            .iter()
            .map(|&(key, distance)| {
                let seen = self.seen.get(&key).copied().unwrap_or(true);
                (key, self.policy.interval(distance, seen))
            })
            .collect();
        let held: Vec<(u64, u32)> = agents.iter().copied().filter(|a| a.1 > 1).collect();
        let thinking: Vec<u64> = self
            .scheduler
            .plan(tick, &held)
            .into_iter()
            .map(|t| t.key)
            .collect();
        self.coasting = held
            .iter()
            .map(|a| a.0)
            .filter(|k| !thinking.contains(k))
            .collect();
        thinking
    }

    /// Whether the quiet puppet `key` is not stepped this tick.
    #[must_use]
    pub fn coasts(&self, key: u64) -> bool {
        self.coasting.contains(&key)
    }

    /// Whether a player had a clear line to `key` at its step: it thinks less often when not.
    pub fn note_seen(&mut self, key: u64, seen: bool) {
        self.seen.insert(key, seen);
    }

    /// How many puppets coast this tick.
    #[must_use]
    pub fn coasting(&self) -> usize {
        self.coasting.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn far(n: u64) -> Vec<(u64, f32)> {
        (0..n).map(|k| (k, 300.0)).collect()
    }

    #[test]
    fn a_far_quiet_puppet_is_stepped_on_its_interval_only() {
        let mut gate = ThinkGate::default();
        let quiet = far(1);
        // 300 units away, seen: every 16th tick.
        let stepped: usize = (0..160).map(|t| gate.plan(t, &quiet).len()).sum();
        assert_eq!(stepped, 10);
    }

    /// T09-574: a gate put back from a save steps the same puppets on the same ticks.
    #[test]
    fn a_saved_gate_goes_on_with_the_same_steps() {
        let mut gate = ThinkGate::default();
        let quiet = [(1u64, 300.0f32), (2, 120.0), (3, 60.0), (4, 5.0)];
        for tick in 0..37 {
            gate.plan(tick, &quiet);
            gate.note_seen(2, tick % 3 == 0);
        }
        let bytes = rmp_serde::to_vec_named(&gate).expect("encodes");
        let mut loaded: ThinkGate = rmp_serde::from_slice(&bytes).expect("decodes");
        for tick in 37..200 {
            assert_eq!(
                gate.plan(tick, &quiet),
                loaded.plan(tick, &quiet),
                "tick {tick}"
            );
            for key in 1..=4 {
                assert_eq!(
                    gate.coasts(key),
                    loaded.coasts(key),
                    "tick {tick}, puppet {key}"
                );
            }
        }
    }

    #[test]
    fn a_near_puppet_is_never_held_back() {
        let mut gate = ThinkGate::default();
        let quiet = [(1u64, 5.0f32), (2, 14.9)];
        for tick in 0..50 {
            gate.plan(tick, &quiet);
            assert!(!gate.coasts(1) && !gate.coasts(2));
        }
    }

    #[test]
    fn an_unseen_puppet_is_stepped_half_as_often() {
        let mut seen = ThinkGate::default();
        let mut hidden = ThinkGate::default();
        hidden.note_seen(0, false);
        let quiet = far(1);
        let a: usize = (0..320).map(|t| seen.plan(t, &quiet).len()).sum();
        let b: usize = (0..320).map(|t| hidden.plan(t, &quiet).len()).sum();
        assert_eq!(a, 20);
        assert_eq!(b, 10);
    }

    #[test]
    fn a_puppet_that_comes_near_is_stepped_at_once() {
        let mut gate = ThinkGate::default();
        for tick in 0..5 {
            gate.plan(tick, &[(7, 300.0)]);
        }
        gate.plan(5, &[(7, 10.0)]);
        assert!(!gate.coasts(7));
    }

    /// The horde stress test: 800 quiet puppets spread from 20 to 420 units, a third of them unseen. A quick bench of the gate itself (no physics, no AI): it holds the work per tick far
    /// below stepping all of them, never above the cap, and no puppet goes longer than the slowest rate allows without a step.
    #[test]
    fn a_horde_of_800_is_stepped_a_fraction_of_the_time() {
        let mut gate = ThinkGate::default();
        let n = 800u64;
        let quiet: Vec<(u64, f32)> = (0..n)
            .map(|k| (k, 20.0 + (k as f32 * 0.5) % 400.0))
            .collect();
        for k in 0..n {
            gate.note_seen(k, k % 3 != 0);
        }
        let mut last = vec![0u64; n as usize];
        let mut longest = 0u64;
        let (ticks, mut total) = (600u64, 0usize);
        for tick in 0..ticks {
            let stepped = gate.plan(tick, &quiet);
            let always = quiet.iter().filter(|(k, _)| !gate.coasts(*k)).count();
            // Stepped = those the scheduler chose plus those never held back.
            assert!(stepped.len() <= THOUGHT_CAP);
            total += always;
            for (k, _) in quiet.iter().filter(|(k, _)| !gate.coasts(*k)) {
                longest = longest.max(tick - last[*k as usize]);
                last[*k as usize] = tick;
            }
        }
        let mean = total as f32 / ticks as f32;
        assert!(mean < n as f32 / 3.0, "stepped {mean} of {n} a tick");
        assert!(longest <= 32, "a puppet waited {longest} ticks");
    }

    mod world {
        use std::sync::Arc;

        use ss2_core::math::Vec3;
        use ss2_physics::query::QueryWorld;
        use ss2_physics::spatial::TriMesh;
        use ss2_sim::{Record, RecordValue, Transform};

        use crate::ai::AiProfile;
        use crate::behavior::CompiledBehavior;
        use crate::behavior::tests::sample_behavior;
        use crate::brain::PuppetBrain;
        use crate::enemy_attacks::AttackTables;
        use crate::entities::GameplayWorld;

        fn world_with_a_puppet() -> GameplayWorld {
            let record = Record {
                placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
                ..Record::new(7, "SLeggedCharacterEntity")
            }
            .member("CEntity", "1", RecordValue::Int(7))
            .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
            .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
            .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
            let mut world = GameplayWorld::new();
            let id = world.spawn_records(&[record]).entities[0].1.unwrap();
            let puppet = world.puppet_mut(id).unwrap();
            puppet.brain = Some(PuppetBrain {
                def: Arc::new(CompiledBehavior::compile(&sample_behavior()).unwrap()),
                attacks: AttackTables::default(),
            });
            world
        }

        /// A floor at height 0 under the puppet.
        fn floor() -> QueryWorld {
            let corners = [
                Vec3::new(-100.0, 0.0, -100.0),
                Vec3::new(-100.0, 0.0, 100.0),
                Vec3::new(100.0, 0.0, 100.0),
                Vec3::new(100.0, 0.0, -100.0),
            ];
            let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
            let mut world = QueryWorld::new();
            world.set_static(mesh, vec![Default::default(); 2]).unwrap();
            world
        }

        /// How many of `ticks` ticks the puppet coasted with the player `player` units away.
        fn coasted(player: f32, ticks: usize) -> usize {
            let mut world = world_with_a_puppet();
            let physics = floor();
            let profile = AiProfile::default();
            let players = [Vec3::new(player, 0.0, 0.0)];
            (0..ticks)
                .map(|_| {
                    let _ = world.think_ai(&physics, &players, &profile, 1.0 / 60.0);
                    world.coasting_for_test()
                })
                .sum()
        }

        #[test]
        fn a_quiet_puppet_far_from_the_player_coasts_between_its_steps() {
            // 400 units away and unfought: most ticks are skipped (every 16th is a step).
            assert!(coasted(400.0, 240) > 120);
        }

        #[test]
        fn a_puppet_near_the_player_is_stepped_every_tick() {
            assert_eq!(coasted(5.0, 240), 0);
        }
    }
}
