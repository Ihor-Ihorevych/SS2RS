//! How long every list of a played level is (roadmap T03-108): the gameplay world's ([`GameplayWorld::sizes`]), the projectiles'
//! and the session's own, for the measurement of an evening's play, and the exact sum of the seconds played. The lists
//! change nothing.

use super::PlaySession;

impl PlaySession {
    /// Every list that lives longer than a frame, by name, with its length.
    #[must_use]
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        let mut out = self.gameplay.sizes();
        out.extend(self.projectiles.sizes());
        out.extend([
            ("combat effects waiting", self.fx.len()),
            ("burning", self.flames.len()),
            ("impact marks", self.impact_marks.len()),
            ("last explosions", self.last_explosions.len()),
            ("last kills", self.last_kills.len()),
            ("player hits", self.player_hits.len()),
            ("weapon contacts", self.weapon_contacts.len()),
            ("body terms", self.body_terms.len()),
            ("coop events", self.coop_events.len()),
            ("killer hits", self.killer_hits.len()),
            ("player looks", self.player_looks.len()),
        ]);
        out
    }
}

impl PlaySession {
    /// Add `dt` to the seconds played ([`Self::play_time`]), summed in `f64` so that a level left running for hours keeps the
    /// time of its steps: an `f32` sum of sixtieths of a second is over ten minutes off at eight hours, and so would be the statistics
    /// and the power-ups' timers. A value that is not the one this sum was last rounded to was set from outside (a save, which does not
    /// hold the `f64`, or the host's snapshot): the sum goes on from it, however little it differs.
    pub(super) fn advance_play_clock(&mut self, dt: f32) {
        if (self.play_clock as f32).to_bits() != self.play_time.to_bits() {
            self.play_clock = f64::from(self.play_time);
        }
        self.play_clock += f64::from(dt);
        self.play_time = self.play_clock as f32;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use ss2_world::collision::build_static;
    use ss2_world::scene::LevelScene;

    fn session() -> PlaySession {
        let room = Arc::new(LevelScene::test_room());
        let physics = build_static(&room).unwrap();
        PlaySession::new(room, physics)
    }

    /// T03-108: the seconds played of a level left running overnight (the statistics, the power-ups' timers) are the seconds of its
    /// steps: ten hours of sixtieths of a second add up to ten hours, where the `f32` sum drifts by minutes.
    #[test]
    fn the_seconds_played_keep_the_time_of_ten_hours_of_steps() {
        let mut s = session();
        let dt = 1.0_f32 / 60.0;
        for _ in 0..(10 * 3600 * 60_u64) {
            s.advance_play_clock(dt);
        }
        assert!(
            (f64::from(s.play_time) - 36000.0).abs() < 0.01,
            "{}",
            s.play_time
        );
    }

    /// And the session's own update is what feeds it.
    #[test]
    fn an_update_adds_its_step_to_the_seconds_played() {
        let mut s = session();
        for _ in 0..120 {
            s.update(&super::super::PlayInput::default(), 1.0 / 60.0);
        }
        assert!((s.stats().time - 2.0).abs() < 0.01, "{}", s.stats().time);
    }

    /// A time that a snapshot or a restored game set is where the sum goes on from.
    #[test]
    fn a_time_that_was_set_goes_on_from_where_it_was_set() {
        let mut s = session();
        s.advance_play_clock(1.0);
        s.play_time = 500.0;
        s.advance_play_clock(0.5);
        assert!((s.play_time - 500.5).abs() < 1e-3, "{}", s.play_time);
        // The host corrects a guest's time by little: that is not thrown away.
        s.play_time += 0.2;
        s.advance_play_clock(0.1);
        assert!((s.play_time - 500.8).abs() < 1e-3, "{}", s.play_time);
    }
}
