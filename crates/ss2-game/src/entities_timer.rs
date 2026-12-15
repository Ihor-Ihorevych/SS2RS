//! The world info's script timer (roadmap T09-027b; `docs/re/main-loop.md`, "World-info timer"):
//! `ActivateTimer(seconds)` starts it, `StopTimer` stops it, and the step on which the time is up
//! raises `TimerFinished` once. The stadium fights move on by it.
//!
//! The world info also keeps one script counter (`CWorldInfoEntity`; the retail campaign's scripts do not use it, mods
//! do): `StartCountDown(n)` sets both the count and its target to `n`, `IncreaseCounter` raises the count up to the
//! target, `DecreaseCounter` lowers it and, on reaching 0, ends the counter and raises `CounterFinished`;
//! `StopCountDown` ends it. The HUD's counter element shows it (`counter_bar`).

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
        if !matches!(
            name,
            "ActivateTimer"
                | "StopTimer"
                | "StartCountDown"
                | "StopCountDown"
                | "IncreaseCounter"
                | "DecreaseCounter"
        ) {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        if matches!(
            name,
            "StartCountDown" | "StopCountDown" | "IncreaseCounter" | "DecreaseCounter"
        ) {
            return self.counter_action(world_info, name, args);
        }
        self.timer = match name {
            "ActivateTimer" => Some(args.first().and_then(MacroValue::number)? as f32),
            _ => None,
        };
        self.timer_total = self.timer.unwrap_or(0.0);
        Some(ActionOutcome::Done)
    }

    /// The script counter's four actions (see the module docs).
    fn counter_action(
        &mut self,
        world_info: EntityId,
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        match name {
            "StartCountDown" => {
                let n = args.first().and_then(MacroValue::number)? as i32;
                self.counter = (n >= 0).then_some((n, n));
            }
            "StopCountDown" => self.counter = None,
            "IncreaseCounter" => {
                if let Some((count, target)) = &mut self.counter
                    && *count < *target
                {
                    *count += 1;
                }
            }
            _ => {
                if let Some((count, _)) = &mut self.counter
                    && *count > 0
                {
                    *count -= 1;
                    if *count == 0 {
                        self.counter = None;
                        self.raise_spawner_event("CounterFinished", world_info);
                    }
                }
            }
        }
        Some(ActionOutcome::Done)
    }

    /// What the HUD's counter element shows while a script counter runs: the count and the number it counts to
    /// (`CCounterSimpleHudElement`: hidden while none runs).
    #[must_use]
    pub fn counter_bar(&self) -> Option<(i32, i32)> {
        self.counter
    }

    /// What the HUD's time bar shows while the world info's timer runs: the seconds left and the seconds it was
    /// started with (`CTimeSimpleHudElement`: hidden while no timer runs).
    #[must_use]
    pub fn timer_bar(&self) -> Option<(f32, f32)> {
        let left = self.timer.filter(|l| *l > 0.0)?;
        Some((left, self.timer_total.max(left)))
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
    fn the_time_bar_follows_the_running_timer() {
        let mut world = GameplayWorld::new();
        let records = [Record::new(1, "CWorldInfoEntity")];
        let report = world.spawn_records(&records);
        world.collect_music(&records, &report);
        let info = report.entities[0].1.unwrap();
        assert_eq!(world.timer_bar(), None);
        world.timer_action(&[info], "ActivateTimer", &[MacroValue::Int(60)]);
        world.step_timer(15.0);
        assert_eq!(world.timer_bar(), Some((45.0, 60.0)));
        world.timer_action(&[info], "StopTimer", &[]);
        assert_eq!(world.timer_bar(), None);
    }

    #[test]
    fn the_counter_counts_and_ends_with_its_event() {
        let mut world = GameplayWorld::new();
        let records = [Record::new(1, "CWorldInfoEntity")];
        let report = world.spawn_records(&records);
        world.collect_music(&records, &report);
        let info = report.entities[0].1.unwrap();
        world.set_event_log(true);
        assert_eq!(world.counter_bar(), None);
        world.timer_action(&[info], "StartCountDown", &[MacroValue::Int(2)]);
        assert_eq!(world.counter_bar(), Some((2, 2)));
        world.timer_action(&[info], "DecreaseCounter", &[]);
        assert_eq!(world.counter_bar(), Some((1, 2)));
        world.timer_action(&[info], "IncreaseCounter", &[]);
        world.timer_action(&[info], "IncreaseCounter", &[]);
        assert_eq!(world.counter_bar(), Some((2, 2)), "capped at the target");
        world.timer_action(&[info], "DecreaseCounter", &[]);
        assert!(world.take_event_log().is_empty());
        world.timer_action(&[info], "DecreaseCounter", &[]);
        assert_eq!(world.counter_bar(), None);
        assert_eq!(
            world.take_event_log(),
            [("CounterFinished".to_string(), Some(info))]
        );
        world.timer_action(&[info], "StartCountDown", &[MacroValue::Int(3)]);
        world.timer_action(&[info], "StopCountDown", &[]);
        assert_eq!(world.counter_bar(), None);
    }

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
