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
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;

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

#[cfg(test)]
mod tests {
    use super::*;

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
