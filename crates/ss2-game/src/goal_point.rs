//! When a puppet has reached a point it runs through (T09-133): the original's movement step, read in
//! the decompiled game code (`CPuppetEntity::CalculateDesiredTempoAndLookDir`, `SetupGoalPoint`,
//! `GoalPointCommonReset`).
//!
//! A goal point is given with the place the puppet stands at then. A point it **stops** at is reached
//! when it is close enough to brake for it. A point it **runs through** (a waypoint of a path, a marker
//! it does not wait at, a foe it walks at) is reached when the puppet has come as far from where it
//! was given the point as the point is, a step's travel included, and is within 30 degrees of the
//! way to it. So a puppet another one shoved aside, or one that cuts a corner, passes its waypoint
//! instead of turning back for it, and one that a wall holds back or that wandered off to the side
//! has not reached it, however long it walks. Heights count only for a puppet that moves in three
//! dimensions.
//!
//! The step that counts is not the puppet's own for one with a parameter file: its enemy size class
//! names a speed ([`crate::motion::Motion::pass_speed`]), so a big enemy passes a waypoint earlier.
//! **Stand-in:** the puppet's own stride still counts when it is the longer of the two, so that
//! none passes its point later than it did (this engine's step ends exactly on a point).
//!
//! Here a point the puppet stops at, or one given where it stands, is still reached by standing on
//! it ([`crate::tactics::GOAL_REACHED_RADIUS`]): this engine's step ends exactly on a point it
//! stops at.
//!
//! **How often a goal is given** (T09-877, [`HeldGoal`]): the brain asks its mover once in a move
//! period ([`crate::navigation::move_period_of`]) and when an action begins or ends; in between the
//! puppet goes on to the goal it has, and past a goal it has run through it goes on the same way.
//! This engine asks in every tick (**stand-in**), which for periods of a tenth of a second beside the
//! foe differs little. It does not for a mover with a long period of its own: the Transformer in the
//! air goes for the place where his foe was, for five seconds, so that one who flies on is not there
//! when he comes. Those goals are held.
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;

use crate::ai::BandId;

/// The cosine of the widest angle between the way to the point and the way the puppet has come.
const CONE: f32 = 0.866_025_4;
/// The longest step that counts ahead of the puppet, metres (a script's teleport is no step).
const MOST_STRIDE: f32 = 1.0;
/// Two points closer than this are the same goal, metres.
const SAME_GOAL: f32 = 1.0e-4;

/// A point the puppet runs through, from the moment it was given it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RunThrough {
    goal: Vec3,
    /// Where the puppet was when it was given the point.
    from: Vec3,
    /// Where it was at the last look.
    last: Vec3,
}

impl RunThrough {
    /// One look a tick at the puppet at `at` on its way to `goal`: whether it has run through it.
    /// `run` remembers the point; another point starts anew. `reach` is the size class's speed
    /// times the step, metres (0 for a puppet without parameters).
    pub fn look(run: &mut Option<Self>, goal: Vec3, at: Vec3, in_3d: bool, reach: f32) -> bool {
        let r = run.get_or_insert(Self {
            goal,
            from: at,
            last: at,
        });
        if r.goal.distance(goal) > SAME_GOAL {
            *r = Self {
                goal,
                from: at,
                last: at,
            };
        }
        let flat = |v: Vec3| if in_3d { v } else { Vec3::new(v.x, 0.0, v.z) };
        let stride = flat(at - r.last).length().min(MOST_STRIDE);
        r.last = at;
        let (way, gone) = (flat(goal - r.from), flat(at - r.from));
        let (whole, done) = (way.length(), gone.length());
        let along = way.dot(gone);
        whole < done + stride.max(reach) && along > 0.0 && along > CONE * whole * done
    }
}

/// How far ahead the point lies that a puppet goes for once it has run through its goal, metres.
const ONWARDS: f32 = 1000.0;

/// What a brain knows in the tick it looks at its [`HeldGoal`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Asking {
    /// The AI clock.
    pub now: f32,
    /// Where the puppet is.
    pub at: Vec3,
    /// Where its mover would send it now: to its foe, or to where it saw him last.
    pub goal: Vec3,
    /// It sees its foe, and so runs through the goal instead of stopping there.
    pub through: bool,
    /// An action is running.
    pub busy: bool,
    /// The distance band whose mover it is.
    pub band: Option<BandId>,
    /// The size class's step, metres ([`RunThrough::look`]).
    pub reach: f32,
}

/// Where a puppet with a [`HeldGoal`] goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// The point to go to.
    pub point: Vec3,
    /// It goes on through it.
    pub through: bool,
}

/// The goal a brain gave its puppet when it last asked its mover (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldGoal {
    goal: Vec3,
    through: bool,
    /// The AI-clock time the mover is asked again.
    until: f32,
    /// Whether an action was running then.
    busy: bool,
    /// The band whose mover gave the goal.
    band: Option<BandId>,
    run: Option<RunThrough>,
    /// The way it goes.
    way: Vec3,
    /// It has run through the goal and goes on.
    past: bool,
}

impl HeldGoal {
    /// Where the puppet goes in this tick. The mover is asked for a new goal when there is none, the
    /// time is up, or an action began or ended; `period` says how long it holds: the seconds of the
    /// mover of the given band, which is the one that ran up to now (the brain reads its period
    /// before it chooses a mover anew).
    pub fn look(
        held: &mut Option<Self>,
        a: &Asking,
        period: impl FnOnce(Option<BandId>) -> f32,
    ) -> Way {
        let last = held.filter(|h| a.now < h.until && h.busy == a.busy);
        let mut h = last.unwrap_or_else(|| Self {
            goal: a.goal,
            through: a.through,
            until: a.now + period(held.map_or(a.band, |h| h.band)),
            busy: a.busy,
            band: a.band,
            run: None,
            way: Vec3::ZERO,
            past: false,
        });
        if h.through && !h.past {
            h.past =
                RunThrough::look(&mut h.run, h.goal, a.at, true, a.reach) && h.way != Vec3::ZERO;
            if !h.past {
                h.way = (h.goal - a.at).normalize_or_zero();
            }
        }
        *held = Some(h);
        Way {
            point: if h.past {
                a.at + h.way * ONWARDS
            } else {
                h.goal
            },
            through: h.through,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(now: f32, at: Vec3, goal: Vec3) -> Asking {
        Asking {
            now,
            at,
            goal,
            through: true,
            busy: false,
            band: None,
            reach: 0.0,
        }
    }

    #[test]
    fn a_held_goal_is_where_the_foe_was_until_the_period_is_over() {
        let mut held = None;
        let first = Vec3::X * 100.0;
        let look = |held: &mut _, a: Asking| HeldGoal::look(held, &a, |_| 5.0).point;
        assert_eq!(look(&mut held, asking(0.0, Vec3::ZERO, first)), first);
        // The foe is somewhere else: not looked at.
        let moved = Vec3::Z * 50.0;
        assert_eq!(look(&mut held, asking(4.9, Vec3::X * 10.0, moved)), first);
        assert_eq!(look(&mut held, asking(5.0, Vec3::X * 11.0, moved)), moved);
        // An action that begins or ends asks at once.
        let begins = Asking {
            busy: true,
            ..asking(5.5, Vec3::X * 12.0, first)
        };
        assert_eq!(look(&mut held, begins), first);
        assert_eq!(look(&mut held, asking(6.0, Vec3::X * 13.0, moved)), moved);
    }

    #[test]
    fn past_its_goal_it_goes_on_the_same_way() {
        let mut held = None;
        let goal = Vec3::X * 10.0;
        let mut at = Vec3::ZERO;
        for tick in 0..40 {
            let way = HeldGoal::look(&mut held, &asking(tick as f32 * 0.1, at, goal), |_| 5.0);
            assert!(way.through);
            at += (way.point - at).normalize() * 0.5;
        }
        assert!((at - Vec3::X * 20.0).length() < 1e-3, "{at}");
        // One that lost its foe from sight stops where it saw him last.
        let blind = Asking {
            through: false,
            ..asking(9.0, at, goal)
        };
        let way = HeldGoal::look(&mut held, &blind, |_| 5.0);
        assert_eq!((way.point, way.through), (goal, false));
        let there = HeldGoal::look(&mut held, &Asking { at: goal, ..blind }, |_| 5.0);
        assert_eq!(there.point, goal);
    }

    #[test]
    fn a_goal_holds_as_long_as_the_mover_before_it_says() {
        // The brain reads its period before it takes the mover of another band.
        let mut held = None;
        let seconds = |band: Option<BandId>| {
            if band == Some(BandId::Area(1)) {
                5.0
            } else {
                1.0
            }
        };
        let mut goal_at = |now: f32, band: u16, x: f32| {
            let a = Asking {
                band: Some(BandId::Area(band)),
                ..asking(now, Vec3::ZERO, Vec3::X * x)
            };
            HeldGoal::look(&mut held, &a, seconds).point.x
        };
        assert_eq!(goal_at(0.0, 2, 100.0), 100.0);
        assert_eq!(
            goal_at(1.0, 1, 200.0),
            200.0,
            "the far mover's second is over"
        );
        assert_eq!(
            goal_at(2.0, 1, 300.0),
            300.0,
            "and it was the last one's period"
        );
        assert_eq!(goal_at(6.9, 1, 400.0), 300.0);
        assert_eq!(goal_at(7.0, 2, 500.0), 500.0);
        assert_eq!(goal_at(11.9, 2, 600.0), 500.0, "the near mover's five");
    }

    /// Walk a puppet through `steps` and say after which of them the point is reached.
    fn reached_at(goal: Vec3, steps: &[Vec3], in_3d: bool) -> Option<usize> {
        let mut run = None;
        steps
            .iter()
            .position(|&at| RunThrough::look(&mut run, goal, at, in_3d, 0.0))
    }

    fn line(to: Vec3, metres: f32, step: f32) -> Vec<Vec3> {
        let way = to.normalize();
        (0..=(metres / step) as usize)
            .map(|i| way * (i as f32 * step))
            .collect()
    }

    #[test]
    fn a_puppet_runs_through_a_point_a_step_before_it() {
        let goal = Vec3::X * 10.0;
        let at = reached_at(goal, &line(Vec3::X, 12.0, 0.1), false).expect("reached");
        assert!((98..=100).contains(&at), "{at}");
    }

    #[test]
    fn one_shoved_aside_passes_it_and_one_off_the_way_does_not() {
        let goal = Vec3::X * 10.0;
        // 20 degrees off the way: past it 3.4 m to the side.
        let aside = Vec3::new(
            20.0_f32.to_radians().cos(),
            0.0,
            20.0_f32.to_radians().sin(),
        );
        assert!(reached_at(goal, &line(aside, 12.0, 0.1), false).is_some());
        let off = Vec3::new(
            40.0_f32.to_radians().cos(),
            0.0,
            40.0_f32.to_radians().sin(),
        );
        assert_eq!(reached_at(goal, &line(off, 30.0, 0.1), false), None);
        assert_eq!(reached_at(goal, &line(Vec3::NEG_X, 30.0, 0.1), false), None);
    }

    #[test]
    fn one_held_back_short_of_it_never_reaches_it() {
        let mut steps = line(Vec3::X, 9.0, 0.1);
        steps.extend([Vec3::X * 9.0; 500]);
        assert_eq!(reached_at(Vec3::X * 10.0, &steps, false), None);
        assert_eq!(reached_at(Vec3::ZERO, &[Vec3::ZERO; 5], false), None);
    }

    #[test]
    fn a_big_enemy_passes_it_a_size_class_step_early() {
        // Class 5 (25 m/s) at a step of 0.05 s counts 1.25 m ahead.
        let goal = Vec3::X * 10.0;
        let mut run = None;
        let walk = line(Vec3::X, 12.0, 0.05);
        let early = walk
            .iter()
            .position(|&p| RunThrough::look(&mut run, goal, p, false, 25.0 * 0.05))
            .expect("reached");
        assert!(walk[early].x < 8.85, "{}", walk[early].x);
        let small = reached_at(goal, &walk, false).expect("reached");
        assert!(walk[small].x > 9.9, "{}", walk[small].x);
    }

    #[test]
    fn a_new_point_starts_from_where_the_puppet_is() {
        let mut run = None;
        for at in line(Vec3::X, 9.0, 0.1) {
            assert!(!RunThrough::look(&mut run, Vec3::X * 10.0, at, false, 0.0));
        }
        // From (9, 0, 0) now: a metre on is not there yet, three are.
        let next = Vec3::new(9.0, 0.0, 3.0);
        assert!(!RunThrough::look(&mut run, next, Vec3::X * 9.0, false, 0.0));
        assert!(!RunThrough::look(
            &mut run,
            next,
            Vec3::new(9.0, 0.0, 1.0),
            false,
            0.0
        ));
        assert!(RunThrough::look(
            &mut run,
            next,
            Vec3::new(9.0, 0.0, 2.95),
            false,
            0.0
        ));
    }

    #[test]
    fn the_height_counts_for_a_flier_only() {
        let goal = Vec3::new(10.0, 30.0, 0.0);
        let steps = line(Vec3::X, 12.0, 0.1);
        assert!(reached_at(goal, &steps, false).is_some());
        assert_eq!(reached_at(goal, &steps, true), None);
    }
}
