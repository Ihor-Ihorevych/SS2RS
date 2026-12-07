//! The world info's script timer (roadmap T09-027b; `docs/re/main-loop.md`, "World-info timer"):
//! `ActivateTimer(seconds)` starts it, `StopTimer` stops it, and the step on which the time is up
//! raises `TimerFinished` once. The stadium fights move on by it.

use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};

impl GameplayWorld {
    /// `ActivateTimer`/`StopTimer` on the world info; `None` for anything else.
    pub(super) fn timer_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(name, "ActivateTimer" | "StopTimer") {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        self.timer = match name {
            "ActivateTimer" => Some(args.first().and_then(MacroValue::number)? as f32),
            _ => None,
        };
        Some(ActionOutcome::Done)
    }

    /// Count the timer down by `dt` seconds.
    pub(super) fn step_timer(&mut self, dt: f32) {
        let Some(left) = self.timer else { return };
        let left = left - dt;
        self.timer = (left > 0.0).then_some(left);
        if self.timer.is_none()
            && let Some(world_info) = self.music.world_info
        {
            self.raise_spawner_event("TimerFinished", world_info);
        }
    }
}

#[cfg(test)]
mod tests {
    use ss2_sim::Record;

    use super::*;

    #[test]
    fn the_timer_raises_its_event_once_when_the_time_is_up() {
        let mut world = GameplayWorld::new();
        let records = [Record::new(1, "CWorldInfoEntity")];
        let report = world.spawn_records(&records);
        world.collect_music(&records, &report);
        let info = report.entities[0].1.unwrap();
        world.set_event_log(true);
        let start = |world: &mut GameplayWorld| {
            world.timer_action(&[info], "ActivateTimer", &[MacroValue::Int(1)])
        };
        assert_eq!(start(&mut world), Some(ActionOutcome::Done));
        world.step_timer(0.9);
        assert!(world.take_event_log().is_empty());
        world.step_timer(0.2);
        world.step_timer(5.0);
        assert_eq!(
            world.take_event_log(),
            [("TimerFinished".to_string(), Some(info))]
        );
        start(&mut world);
        world.timer_action(&[info], "StopTimer", &[]);
        world.step_timer(5.0);
        assert!(world.take_event_log().is_empty());
    }
}
