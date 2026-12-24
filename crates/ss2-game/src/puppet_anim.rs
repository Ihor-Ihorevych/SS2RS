//! Per-puppet attack and locomotion animation intent (roadmap T09-004).
//!
//! **What this module owns**: the *sim-side* decision of which family of clip a puppet should be
//! showing right now — [`AnimIntent`] — and the pure priority rule that picks it
//! ([`resolve_intent`]). It never touches a model, a clip name or a GPU handle: `ss2-app` (which
//! has the VFS and the renderer this crate does not) is the one that turns an [`AnimIntent`] into
//! an actual animation index on a puppet's own model and plays it with
//! `ss2_world::scene::AnimationPlayer` (`crate::entities::PuppetRuntime::anim`,
//! `ss2-app/src/puppet_render.rs`).
//!
//! **Priority** (`resolve_intent`, highest first): knocked out (`docs/re/puppet-legged-sequences.md`
//! section 1: "it doesn't move or attack" — so nothing below this can apply while it holds) > a
//! melee or shoot attack that fired this tick (`crate::ai::AttackEvent`: only puppets without a
//! behaviour file's own attack actions) > locomotion, by the puppet's own instantaneous speed this
//! tick (idle, walk or run). Death is deliberately **not** one of [`AnimIntent`]'s live states: a
//! dead puppet is destroyed and dropped from the AI roster at once (`crate::entities::
//! GameplayWorld::sync_deaths`, "Gameplay death ... stays immediate"); its corpse
//! (`crate::entities::Corpse`) always plays the death clip, with no further intent to resolve.
//! [`AnimIntent::Death`] still exists as a variant so `ss2-app`'s own clip-name table
//! (`puppet_render.rs`) has one place that lists every clip family, corpse included.
//!
//! **A hit has no animation of its own** (T09-193): a wounded enemy's reaction is its behaviour's
//! `Damage` action (`SBAAnimation` `Wound`, mostly every so much damage,
//! `docs/re/behavior-validity-terms.md`), which shows as [`AnimIntent::Scripted`]. A hit between
//! two such reactions leaves the running animation alone.
//!
//! **Walk vs run, no documented threshold either**: `docs/re/puppet-moving-anim.md` section 2
//! step 2 names the real split (`pep_fWalkVelocity`, `SPuppetEnvironmentParams`'s member 7,
//! `enemies.md`'s own ".7" column) but no reader of that member exists yet in this engine
//! (`crate::enemy_attacks::EnemyAttackProfile` has no such field) — the same open gap
//! `enemies.md` itself names. [`WALK_RUN_SPEED_SPLIT`] stands in for it: half of the puppet's own
//! resolved chase speed (or the shared fallback profile's, for one `resolve_enemy_attacks` never
//! ran on), the same "provisional constant, not a guess dressed as a reading" convention
//! `crate::entities::KNOCK_OUT_GET_UP_SECONDS` already uses for its own unmodelled number.

use crate::action_run::ClipPlay;
use crate::entities::PuppetRuntime;
use crate::model_clips::{BlastEvent, BlastKind};

/// Which family of clip a puppet should be showing, resolved fresh every [`crate::entities::
/// GameplayWorld::think_ai`] tick (module docs). `Default` is [`AnimIntent::Idle`] (a freshly
/// spawned puppet, same as [`crate::ai::AiState`]'s own default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AnimIntent {
    /// Not moving, not acting.
    #[default]
    Idle,
    /// Moving slower than [`WALK_RUN_SPEED_SPLIT`] of this puppet's own chase speed.
    Walk,
    /// Moving at or above that split.
    Run,
    /// Standing and turning the body to the left (T09-097: the moving-animation selector's
    /// `MAD_TURNLEFT`, `docs/re/puppet-moving-anim.md` section 6: a standing puppet whose body
    /// turned more than 0.001 rad this step).
    TurnLeft,
    /// Standing and turning the body to the right (`MAD_TURNRIGHT`).
    TurnRight,
    /// A melee blast fired this tick (`crate::ai::AttackKind::Melee`).
    AttackMelee,
    /// A shooting blast fired this tick (`crate::ai::AttackKind::Shoot`).
    AttackShoot,
    /// Down for the count (`crate::entities::KnockOutState::Down`).
    KnockedOut,
    /// A `.cb` animation action plays (`SBAAnimation`, T09-086): the clip is the model's own
    /// animation of the id [`crate::action_run::ActionRunner::animation`] names.
    Scripted,
    /// A corpse's own, permanent intent (module docs): never set on a live [`PuppetRuntime::anim`]
    /// — `ss2-app`'s own corpse draw ([`crate::entities::Corpse`]) picks the death clip directly,
    /// with no [`resolve_intent`] call at all, since a corpse has nothing left to prioritise
    /// against.
    Death,
}

/// Which kind of attack fired this tick (module docs on [`resolve_intent`]'s `fired` argument):
/// mirrors `crate::ai::AttackKind`'s own two live variants, without pulling that enum's `Shoot`
/// payload (a projectile class and a blast count) into a plain animation choice that only cares
/// which *family* of clip to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackFireKind {
    /// `crate::ai::AttackKind::Melee`.
    Melee,
    /// `crate::ai::AttackKind::Shoot`.
    Shoot,
}

/// Locomotion speeds below this (m/s) resolve to [`AnimIntent::Idle`] regardless of phase: a
/// puppet nudged a few millimetres by knockback, or one whose mover target lies within its own
/// goal tolerance, should not flicker into a walk clip for one tick.
pub const IDLE_SPEED_EPSILON: f32 = 1e-3;

/// The fraction of a puppet's own chase speed that splits [`AnimIntent::Walk`] from
/// [`AnimIntent::Run`] (module docs: **provisional**, no `pep_fWalkVelocity` reader exists yet).
pub const WALK_RUN_SPEED_SPLIT: f32 = 0.5;

/// The live [`AnimIntent`] for one puppet this tick (module docs' own priority order).
/// `knocked_out` and `fired` are this tick's own momentary signals (`puppet.ko`, and this tick's
/// `crate::ai::step` result); `speed` is the puppet's own instantaneous locomotion speed this tick
/// (metres/second, always `>= 0.0`); `run_threshold` is [`WALK_RUN_SPEED_SPLIT`] of this puppet's
/// own chase speed.
#[must_use]
pub fn resolve_intent(
    knocked_out: bool,
    fired: Option<AttackFireKind>,
    speed: f32,
    run_threshold: f32,
) -> AnimIntent {
    if knocked_out {
        return AnimIntent::KnockedOut;
    }
    if let Some(kind) = fired {
        return match kind {
            AttackFireKind::Melee => AnimIntent::AttackMelee,
            AttackFireKind::Shoot => AnimIntent::AttackShoot,
        };
    }
    if speed <= IDLE_SPEED_EPSILON {
        AnimIntent::Idle
    } else if speed < run_threshold.max(IDLE_SPEED_EPSILON) {
        AnimIntent::Walk
    } else {
        AnimIntent::Run
    }
}

/// A turn of the body below this many radians in one step is no turn (the selector's 0.001).
pub const TURN_EPSILON: f32 = 0.001;

/// `intent` with the standing turn folded in (T09-097): an idle puppet whose body turned by
/// `turned` radians this step (positive is to the left) shows the turn animation instead
/// (`puppet-moving-anim.md` section 6: the direction of a standing puppet is chosen by the body's
/// turn angle). Anything but [`AnimIntent::Idle`] (moving, attacking) stays as it is.
#[must_use]
pub fn with_turn(intent: AnimIntent, turned: f32) -> AnimIntent {
    match intent {
        AnimIntent::Idle if turned > TURN_EPSILON => AnimIntent::TurnLeft,
        AnimIntent::Idle if turned < -TURN_EPSILON => AnimIntent::TurnRight,
        other => other,
    }
}

/// [`resolve_intent`]'s own `run_threshold` argument for `puppet` (module docs): half of its own
/// resolved [`crate::enemy_attacks::EnemyAttackProfile::chase_speed`], or `fallback_chase_speed`
/// (the shared [`crate::ai::AiProfile::chase_speed`] `crate::entities::GameplayWorld::think_ai` is
/// called with) for a puppet `resolve_enemy_attacks` never ran on ([`PuppetRuntime::attack`] is
/// `None`, same fallback convention as `think_ai`'s own band list).
#[must_use]
pub fn run_threshold_of(puppet: &PuppetRuntime, fallback_chase_speed: f32) -> f32 {
    let chase_speed = puppet
        .attack
        .as_ref()
        .map_or(fallback_chase_speed, |a| a.chase_speed);
    chase_speed * WALK_RUN_SPEED_SPLIT
}

/// T09-850: which attachment slots of a puppet's model its clips have hidden or shown (the
/// footballer's ball leaves his hand when he throws it and is back when he reloads). A slot no
/// event has named is as the model and its parameter file have it. An event comes only when its
/// clip plays up to it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SlotShows {
    /// The clip playing and which start of it.
    play: Option<(String, u64)>,
    /// How far into that clip it has played, seconds of the clip.
    at: f32,
    /// The slots events have named, and whether the last one showed them.
    pub shown: std::collections::BTreeMap<String, bool>,
}

impl SlotShows {
    /// Play `clip` (its events in time order) `dt` seconds on.
    pub fn advance(&mut self, clip: &str, play: ClipPlay, events: &[BlastEvent], dt: f32) {
        let same = matches!(&self.play, Some((c, s)) if c == clip && *s == play.serial);
        let after = if same {
            self.at
        } else {
            self.play = Some((clip.to_string(), play.serial));
            self.at = 0.0;
            -1.0
        };
        self.at += dt.max(0.0) * play.speed.max(0.0);
        for event in events {
            let show = match event.kind {
                BlastKind::ShowAttachment => true,
                BlastKind::HideAttachment => false,
                _ => continue,
            };
            if event.seconds > after && event.seconds <= self.at {
                self.shown.insert(event.id.clone(), show);
            }
        }
    }

    /// No clip is playing: the next one starts from its beginning.
    pub fn stop(&mut self) {
        self.play = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_puppet_that_turned_this_step_shows_the_turn_animation() {
        assert_eq!(with_turn(AnimIntent::Idle, 0.01), AnimIntent::TurnLeft);
        assert_eq!(with_turn(AnimIntent::Idle, -0.01), AnimIntent::TurnRight);
        assert_eq!(with_turn(AnimIntent::Idle, 0.0005), AnimIntent::Idle);
        assert_eq!(with_turn(AnimIntent::Idle, -0.0005), AnimIntent::Idle);
        // Moving and attacking puppets keep their own animation.
        for other in [
            AnimIntent::Walk,
            AnimIntent::Run,
            AnimIntent::AttackMelee,
            AnimIntent::Scripted,
        ] {
            assert_eq!(with_turn(other, 0.5), other);
        }
    }

    #[test]
    fn knocked_out_outranks_everything_else() {
        assert_eq!(
            resolve_intent(true, Some(AttackFireKind::Melee), 10.0, 1.0),
            AnimIntent::KnockedOut
        );
    }

    #[test]
    fn a_fired_attack_outranks_movement() {
        assert_eq!(
            resolve_intent(false, Some(AttackFireKind::Melee), 10.0, 1.0),
            AnimIntent::AttackMelee
        );
        assert_eq!(
            resolve_intent(false, Some(AttackFireKind::Shoot), 10.0, 1.0),
            AnimIntent::AttackShoot
        );
    }

    #[test]
    fn standing_still_is_idle() {
        assert_eq!(resolve_intent(false, None, 0.0, 1.0), AnimIntent::Idle);
        // Below the epsilon counts as standing still too.
        assert_eq!(
            resolve_intent(false, None, IDLE_SPEED_EPSILON / 2.0, 1.0),
            AnimIntent::Idle
        );
    }

    #[test]
    fn slower_than_the_split_is_a_walk_at_or_above_is_a_run() {
        assert_eq!(resolve_intent(false, None, 0.4, 1.0), AnimIntent::Walk);
        assert_eq!(resolve_intent(false, None, 1.0, 1.0), AnimIntent::Run);
        assert_eq!(resolve_intent(false, None, 5.0, 1.0), AnimIntent::Run);
    }

    #[test]
    fn a_zero_run_threshold_never_divides_by_zero() {
        // `run_threshold.max(IDLE_SPEED_EPSILON)` keeps the walk band from vanishing to nothing.
        assert_eq!(resolve_intent(false, None, 10.0, 0.0), AnimIntent::Run);
    }

    /// T09-850: the throw hides the ball at its frame and not before, the reload shows it again,
    /// and a clip cut short before its event changes nothing.
    #[test]
    fn a_clips_events_hide_and_show_a_slot_as_it_plays() {
        let event = |kind, seconds| BlastEvent {
            kind,
            id: "Ball".into(),
            seconds,
            period: 0.0,
            places: Vec::new(),
            first_pass_only: false,
        };
        let throw = [event(BlastKind::HideAttachment, 0.9)];
        let reload = [event(BlastKind::ShowAttachment, 0.2)];
        let play = |serial| ClipPlay {
            serial,
            speed: 1.0,
            looping: false,
            snap: false,
        };
        let mut slots = SlotShows::default();
        slots.advance("Fire", play(1), &throw, 0.5);
        assert!(slots.shown.is_empty());
        slots.advance("Fire", play(1), &throw, 0.5);
        assert_eq!(slots.shown.get("Ball"), Some(&false));
        slots.advance("Reload", play(2), &reload, 0.1);
        assert_eq!(slots.shown.get("Ball"), Some(&false));
        slots.advance("Reload", play(2), &reload, 0.2);
        assert_eq!(slots.shown.get("Ball"), Some(&true));
        slots.advance("Fire", play(3), &throw, 0.5);
        slots.stop();
        assert_eq!(slots.shown.get("Ball"), Some(&true));
    }
}
