//! Two smoothings of how a character is drawn, neither of which the simulation sees (T09-881): [`Glide`], a body drawn between
//! the ticks of a co-op host, and [`Dwell`], a movement clip kept for a few frames before another takes its place.
//!
//! # Glide: a body between the ticks of a co-op host
//!
//! A co-op host steps the world in ticks of 60 a second whatever its frame rate is, so a body that walks is somewhere new
//! only at a tick: at 144 frames a second it stood for two frames and moved on the third, at 60 a frame with no tick in it
//! (the frame pacing of a display) held it for two ticks. A single player steps the world with the frame, and a guest draws
//! the bodies between two snapshots; the host alone drew them as stepped. [`Glide`] draws a body, from one tick to the
//! next, the way the guest draws it: the pose it moves to is reached over the time the last step took, one tick behind.
//! Only the picture is smoothed: where a body is hit and what it hits stay with the simulation.
//!
//! Stand-in: the original steps its world at a rate of its own, and draws what it has stepped, with no gliding; the
//! gliding is ours.

use ss2_core::math::{Mat4, Quat, Vec3};

/// The shortest time a clip of the moving-animation scheme is drawn before another replaces it, seconds: one step of the
/// original, which chooses the clip once a step and so cannot change it more often. A body that stands and turns a little
/// asked for its stand clip and its turn clip in turns, frame by frame, at 144 frames a second, where a step of the
/// simulation is as short as a frame; one that runs against a crowd likewise, run and stand.
pub(crate) const DWELL: f32 = 0.05;

/// Which movement clip of one body is drawn, and since when.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Dwell {
    shown: Option<u32>,
    since: f32,
}

impl Dwell {
    /// The clip to draw at `time` when the simulation asks for `wanted`: the one drawn so far until it has been drawn for
    /// [`DWELL`] seconds.
    pub(crate) fn pick(&mut self, wanted: u32, time: f32) -> u32 {
        match self.shown {
            Some(shown) if shown == wanted || time - self.since < DWELL => shown,
            _ => {
                self.shown = Some(wanted);
                self.since = time;
                wanted
            }
        }
    }

    /// The body draws no movement clip now: whatever it asks for next is drawn at once.
    pub(crate) fn forget(&mut self) {
        self.shown = None;
    }
}

/// A carried placement (a lift, a platform) of a co-op host drawn on from the last tick as far as the frame is past it (T09-882):
/// at 144 frames a second the host drew each of them where the tick had put it, so that they moved with every second or third
/// frame and a walker they carried, whose view [`ss2_game::play::PlaySession::set_view_ahead`] draws on, slid on them.
/// The way of the last tick is gone on with, for the part of a tick the frame is past it; a placement that stands is not moved.
///
/// Stand-in: the original draws what it has stepped; this is ours.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ahead {
    /// The tick last seen, how many ticks the way from the first placement to the second took, and the two.
    last: Option<(u32, u32, Mat4, Mat4)>,
}

impl Ahead {
    /// The matrix to draw when the game's tick `tick` has put the placement at `target`, `ticks` ticks (a part of one) ago.
    pub(crate) fn show(&mut self, target: Mat4, tick: u32, ticks: f32) -> Mat4 {
        let (took, previous, current) = match self.last {
            Some((seen, took, previous, current)) if seen == tick => (took, previous, current),
            // A frame longer than a tick has two or more of them in it: the way seen is that of all.
            Some((seen, _, _, current)) if seen < tick => (tick - seen, current, target),
            // The first, or the ticks began anew.
            _ => (1, target, target),
        };
        // A placement the tick put far from where it was was put there (a script moved it): it is not carried on.
        let put = previous
            .w_axis
            .truncate()
            .distance(current.w_axis.truncate())
            > PUT;
        let previous = if put { current } else { previous };
        self.last = Some((tick, took, previous, current));
        let ticks = ticks.clamp(0.0, 1.0) / took as f32;
        let (scale_p, turn_p, place_p) = previous.to_scale_rotation_translation();
        let (scale_c, turn_c, place_c) = current.to_scale_rotation_translation();
        // A part a script made to vanish has no scale to go on with.
        if ticks <= 0.0
            || (scale_p - scale_c).abs().max_element() > 1e-4
            || scale_c.min_element() <= 0.0
        {
            return current;
        }
        let on = Quat::IDENTITY.slerp(turn_c * turn_p.inverse(), ticks) * turn_c;
        Mat4::from_scale_rotation_translation(
            scale_c,
            on.normalize(),
            place_c + (place_c - place_p) * ticks,
        )
    }
}

/// The shortest and the longest time between two ticks that is believed, seconds: a tick at 120 and at 20 a second.
const GAP: (f32, f32) = (1.0 / 120.0, 1.0 / 20.0);
/// The time between two ticks before any was seen, seconds: one tick.
const FIRST_GAP: f32 = 1.0 / 60.0;
/// How much of the time between the ticks a pose takes to be reached: a little more than all of it, so that a frame that
/// comes a little late does not find the body arrived and standing.
const REACH: f32 = 1.25;
/// How much of the last time between two ticks goes into the estimate of the next.
const LEARN: f32 = 0.2;
/// A body that moved further than this between two ticks was put there (a teleport, a spawn): it is drawn there at once,
/// metres.
const PUT: f32 = 2.5;
/// A rest longer than this makes the next step the first one of a movement, seconds.
const REST: f32 = 0.1;

/// One body's pose as it is drawn: the one it was at, the one it moves to, and since when.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    from: Mat4,
    to: Mat4,
    /// The frame time `to` was seen at.
    since: f32,
    /// How long it takes to get there.
    span: f32,
    /// How long the ticks are apart, as far as seen.
    gap: f32,
}

impl Default for Glide {
    fn default() -> Self {
        Self {
            from: Mat4::IDENTITY,
            to: Mat4::IDENTITY,
            since: f32::NEG_INFINITY,
            span: FIRST_GAP * REACH,
            gap: FIRST_GAP,
        }
    }
}

/// `a` moved `t` of the way to `b`: the place straight, the turn along the shorter arc; a scale is `a`'s.
fn between(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    let (scale, turn_a, place_a) = a.to_scale_rotation_translation();
    let (_, turn_b, place_b) = b.to_scale_rotation_translation();
    let turn: Quat = turn_a.slerp(turn_b, t);
    Mat4::from_scale_rotation_translation(scale, turn, place_a.lerp(place_b, t))
}

fn place(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}

impl Glide {
    /// Where the body is drawn at frame time `time`, when the simulation has it at `target` (the pose of the last tick).
    pub(crate) fn show(&mut self, target: Mat4, time: f32) -> Mat4 {
        if !self.since.is_finite() || place(self.to).distance(place(target)) > PUT {
            *self = Self {
                from: target,
                to: target,
                since: time,
                ..Self::default()
            };
            return target;
        }
        if target != self.to {
            let was = self.at(time);
            let seen = time - self.since;
            self.gap = if seen > REST {
                FIRST_GAP
            } else {
                self.gap * (1.0 - LEARN) + seen.clamp(GAP.0, GAP.1) * LEARN
            };
            self.span = self.gap * REACH;
            (self.from, self.to, self.since) = (was, target, time);
        }
        self.at(time)
    }

    /// The pose drawn at `time`.
    fn at(&self, time: f32) -> Mat4 {
        let t = ((time - self.since) / self.span).clamp(0.0, 1.0);
        between(self.from, self.to, t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placement_a_tick_moves_is_drawn_on_with_the_frame_and_one_that_stands_stays() {
        // 144 frames a second against ticks of 60: the part of a tick the frame is past goes 0, 0.42, 0.83 and so on.
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let mut a = Ahead::default();
        let mut shown = Vec::new();
        for frame in 0..48 {
            let time = frame as f32 / 144.0;
            let tick = (time * 60.0) as u32;
            let past = time * 60.0 - tick as f32;
            // Moving 1 m a tick.
            shown.push(a.show(at(tick as f32), tick, past).w_axis.x);
        }
        // From the second tick on the steps are even: no frame stands and none jumps.
        let steps: Vec<f32> = shown.windows(2).skip(4).map(|w| w[1] - w[0]).collect();
        let (lo, hi) = steps
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), s| (l.min(*s), h.max(*s)));
        assert!(lo > 0.3 && hi < 0.55, "{steps:?}");
        // At 40 frames a second a frame has one tick in it or two: the steps are as even.
        let mut slow = Ahead::default();
        let shown: Vec<f32> = (0..24)
            .map(|frame| {
                let time = frame as f32 * 1.5 + 0.25;
                let tick = time as u32;
                slow.show(at(tick as f32), tick, time.fract()).w_axis.x
            })
            .collect();
        for w in shown.windows(2).skip(2) {
            assert!((w[1] - w[0] - 1.5).abs() < 1e-3, "{shown:?}");
        }
        // Ticks that begin anew (another game) have no way behind them.
        assert_eq!(slow.show(at(1.0), 1, 0.5).w_axis.x, 1.0);
        // One that stands is where it is.
        let mut still = Ahead::default();
        for tick in 0..6 {
            assert_eq!(still.show(at(3.0), tick, 0.7).w_axis.x, 3.0);
        }
        // One put far away is not carried on from where it was.
        let mut put = Ahead::default();
        put.show(at(0.0), 1, 0.0);
        put.show(at(1.0), 2, 0.0);
        assert!((put.show(at(30.0), 3, 0.5).w_axis.x - 30.0).abs() < 1e-4);
        // A part a script made vanish stays as it is.
        let gone = Mat4::from_scale(Vec3::ZERO);
        let mut vanish = Ahead::default();
        vanish.show(at(1.0), 1, 0.0);
        assert_eq!(vanish.show(gone, 2, 0.5), gone);
    }

    #[test]
    fn a_clip_that_flips_every_frame_is_changed_once_in_a_step_of_the_original() {
        // Made-up asks: 144 frames a second, run and stand in turns, then stand for good.
        let mut d = Dwell::default();
        let mut shown = Vec::new();
        for f in 0..144 {
            let time = f as f32 / 144.0;
            let wanted = if f < 100 { f % 2 } else { 1 };
            shown.push(d.pick(wanted, time));
        }
        let changes = shown.windows(2).filter(|w| w[0] != w[1]).count();
        // Every change is at least a dwell after the last one.
        let mut last = 0.0_f32;
        for (f, w) in shown.windows(2).enumerate() {
            if w[0] != w[1] {
                let time = (f + 1) as f32 / 144.0;
                assert!(time - last >= DWELL - 1e-4 || last == 0.0, "{time} {last}");
                last = time;
            }
        }
        assert!(changes <= 144 / 7 + 1, "{changes}");
        // What it settles on is what is asked for.
        assert_eq!(*shown.last().unwrap(), 1);
    }

    #[test]
    fn a_clip_asked_for_first_or_after_a_forgetting_is_drawn_at_once() {
        let mut d = Dwell::default();
        assert_eq!(d.pick(3, 10.0), 3);
        assert_eq!(d.pick(4, 10.01), 3);
        assert_eq!(d.pick(4, 10.06), 4);
        d.forget();
        assert_eq!(d.pick(7, 10.07), 7);
    }

    /// A body that walks `speed` metres a second along x, with a heading that turns at `turn` radians a second, in ticks of
    /// 60 a second, seen by frames of `rate` a second for `seconds`: (the places drawn, the places the ticks put it).
    fn walk(rate: f32, speed: f32, turn: f32, seconds: f32, glide: bool) -> Vec<Vec3> {
        let mut g = Glide::default();
        let mut out = Vec::new();
        let frames = (seconds * rate) as u32;
        for f in 0..frames {
            let time = f as f32 / rate;
            // The tick the frame is in: the world is where the last tick put it.
            let tick = (time * 60.0).floor() / 60.0;
            let target = Mat4::from_rotation_translation(
                Quat::from_rotation_y(turn * tick),
                Vec3::new(speed * tick, 0.0, 0.0),
            );
            let shown = if glide { g.show(target, time) } else { target };
            out.push(place(shown));
        }
        out
    }

    fn steps(places: &[Vec3]) -> Vec<f32> {
        places.windows(2).map(|w| w[0].distance(w[1])).collect()
    }

    #[test]
    fn a_body_walking_in_ticks_is_drawn_to_move_with_every_frame_at_144() {
        let steady = |glide| {
            let s = steps(&walk(144.0, 6.0, 1.0, 2.0, glide));
            // After the first tick or two: the steps between the frames.
            let s = &s[20..];
            let mean = s.iter().sum::<f32>() / s.len() as f32;
            (
                s.iter().cloned().fold(0.0, f32::max) / mean,
                s.iter().cloned().fold(f32::MAX, f32::min) / mean,
            )
        };
        // As stepped it stands still for a frame or two and then moves two or three frames' worth.
        let (high, low) = steady(false);
        assert!(high > 2.0 && low < 0.1, "{high} {low}");
        // Glided every frame moves, and by nearly the same.
        let (high, low) = steady(true);
        assert!(high < 1.4 && low > 0.7, "{high} {low}");
    }

    #[test]
    fn it_keeps_up_with_the_body_one_tick_behind_at_most() {
        let raw = walk(144.0, 6.0, 0.0, 2.0, false);
        let shown = walk(144.0, 6.0, 0.0, 2.0, true);
        for (r, s) in raw.iter().zip(&shown).skip(30) {
            // Never ahead of the tick, never more than three ticks behind it.
            assert!(s.x <= r.x + 1e-4, "{} {}", s.x, r.x);
            assert!(r.x - s.x < 6.0 * 3.0 / 60.0 + 1e-3, "{} {}", s.x, r.x);
        }
    }

    #[test]
    fn a_body_put_somewhere_is_drawn_there_at_once_and_a_turn_is_smooth() {
        let mut g = Glide::default();
        let at = |x: f32, yaw: f32| {
            Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(x, 0.0, 0.0))
        };
        g.show(at(0.0, 0.0), 0.0);
        g.show(at(0.1, 0.0), 1.0 / 60.0);
        // A teleport.
        assert_eq!(place(g.show(at(40.0, 0.0), 2.0 / 60.0)).x, 40.0);
        // A turn of a quarter, over a tick, passes through the half way on the shorter arc.
        g.show(at(40.0, 0.0), 3.0 / 60.0);
        let (_, mid, _) = g
            .show(at(40.0, 1.0), 4.0 / 60.0 + 0.001)
            .to_scale_rotation_translation();
        let (_, a, _) = g
            .show(at(40.0, 1.0), 4.0 / 60.0 + 0.009)
            .to_scale_rotation_translation();
        assert!(mid.angle_between(Quat::IDENTITY) < a.angle_between(Quat::IDENTITY));
        assert!(a.angle_between(Quat::IDENTITY) < 1.0);
    }

    #[test]
    fn a_body_that_starts_to_walk_after_a_rest_eases_in_over_a_tick() {
        let mut g = Glide::default();
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        for f in 0..30 {
            g.show(at(0.0), f as f32 / 60.0);
        }
        let first = place(g.show(at(0.1), 1.0)).x;
        let later = place(g.show(at(0.1), 1.0 + 1.0 / 120.0)).x;
        assert!(
            first < 1e-4 && later > 0.03 && later < 0.06,
            "{first} {later}"
        );
    }
}
