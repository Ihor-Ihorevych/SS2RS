//! The world info's `macAddScore(points)` (roadmap T09-172): a boss arena's script hands out the
//! boss's 5,000 points when it dies. The original passes them to the game info's `ReceiveScore`
//! with no player and no multiplier (the serious-score power-up is applied by the player's own
//! brain on kills only), where they count toward the extra lives like any other score.
//!
//! The world only collects the points; [`crate::play::PlaySession`] takes them once a tick
//! ([`GameplayWorld::take_script_score`]) and credits the game mode.

use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};

impl GameplayWorld {
    /// `macAddScore` on the world info; `None` for anything else.
    pub(super) fn score_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if name != "macAddScore" {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        // A missing or non-numeric argument is 0 points.
        let points = args.first().and_then(MacroValue::number).unwrap_or(0.0);
        if points.is_finite() {
            self.script_score = self.script_score.saturating_add(points as i64);
        }
        Some(ActionOutcome::Done)
    }

    /// Test-only: what `macAddScore` leaves behind, without a level's world info.
    #[cfg(test)]
    pub(crate) fn add_script_score_for_test(&mut self, points: i64) {
        self.script_score += points;
    }

    /// The points scripts gave since the last call.
    pub(crate) fn take_script_score(&mut self) -> i64 {
        std::mem::take(&mut self.script_score)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world_with_info() -> (GameplayWorld, EntityId) {
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[ss2_sim::Record::new(1, "CWorldInfoEntity")]);
        let info = report.entities[0].1.expect("a world info");
        world.music.world_info = Some(info);
        (world, info)
    }

    #[test]
    fn the_points_a_script_adds_are_taken_once() {
        let (mut world, info) = world_with_info();
        let done = world.score_action(&[info], "macAddScore", &[MacroValue::Int(5000)]);
        assert_eq!(done, Some(ActionOutcome::Done));
        world.score_action(&[info], "macAddScore", &[MacroValue::Float(250.0)]);
        assert_eq!(world.take_script_score(), 5250);
        assert_eq!(world.take_script_score(), 0);
    }

    #[test]
    fn the_script_host_hands_the_points_over() {
        let (mut world, info) = world_with_info();
        let outcome = world.action_for_test(
            MacroValue::Entity(info),
            "macAddScore",
            &[MacroValue::Int(5000)],
        );
        assert_eq!(outcome, ActionOutcome::Done);
        assert_eq!(world.take_script_score(), 5000);
    }

    #[test]
    fn only_the_world_info_hands_out_points() {
        let (mut world, _) = world_with_info();
        let other = EntityId::new(9, 0);
        assert_eq!(
            world.score_action(&[other], "macAddScore", &[MacroValue::Int(1)]),
            None
        );
        assert_eq!(
            world.score_action(&[other], "Start", &[MacroValue::Int(1)]),
            None
        );
        assert_eq!(world.take_script_score(), 0);
    }
}
