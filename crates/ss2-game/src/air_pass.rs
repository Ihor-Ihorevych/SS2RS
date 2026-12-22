//! `CMCAirAttack` (`docs/re/behavior-mover-steering.md` 8): the mover the shooting processes of
//! flying enemies force on their puppet (roadmap T09-200). It comes in along its altitude graph,
//! aims at a point frozen once within the freeze distance and, as it is about to pass over, locks
//! its heading and flies straight on. Without it the flier ran at its foe and stayed there, over
//! his head.
//!
//! **The front** (T09-121) is the puppet's facing with its pitch: an aircraft's is level, a legged
//! flier's (dragon, transformer, zumzum) goes up and down with its look.
//!
//! **Stand-ins, labelled:** the graphs are read as [`crate::air_flight`] reads them; no
//! horizontal offset graph (none is stored); a legged flier's pitch is that of its flight
//! velocity ([`look_pitch`]), and its body is not drawn pitched; a flier over its target commits
//! to the way it is going (T09-266, [`AirPass::goal`]).
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_format_cb::{Graph, Mover, MoverKind};

use crate::air_flight::{MOVE_PERIOD, wanted_height};
use crate::brain::ExecContext;

/// The steepest a legged flier's look follows its flight, radians.
const MAX_LOOK_PITCH: f32 = 75.0 * std::f32::consts::PI / 180.0;

/// The pitch a flier that looks where it flies has at `velocity`, radians, positive up.
#[must_use]
pub fn look_pitch(velocity: Vec3) -> f32 {
    let level = velocity.x.hypot(velocity.z);
    if level.hypot(velocity.y) > 1e-3 {
        velocity
            .y
            .atan2(level)
            .clamp(-MAX_LOOK_PITCH, MAX_LOOK_PITCH)
    } else {
        0.0
    }
}

/// `to`, not below `lowest` for a flier that comes from height `from_y` (a pass never takes it
/// under the floor its foe stands on; one already under it is not thrown up).
#[must_use]
pub fn above_floor(from_y: f32, to: Vec3, lowest: f32) -> Vec3 {
    Vec3::new(to.x, to.y.max(lowest.min(from_y)), to.z)
}

/// One flier's passes, with the record's members.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AirPass {
    altitude: Option<Graph>,
    max_altitude: Option<Graph>,
    factor: f32,
    freeze: f32,
    fly_away: f32,
    frozen_foe: Option<Vec3>,
    frozen_front: Option<Vec3>,
    mostly_front: bool,
}

impl AirPass {
    /// The passes of `mover`, `None` for a mover of another class.
    #[must_use]
    pub fn of(mover: &Mover) -> Option<Self> {
        let MoverKind::AirAttack {
            altitude,
            max_altitude,
            altitude_factor,
            freeze_distance,
            max_fly_away,
        } = &mover.kind
        else {
            return None;
        };
        let mut pass = Self::flat(*altitude_factor, *freeze_distance, *max_fly_away);
        pass.altitude = altitude.clone();
        pass.max_altitude = max_altitude.clone();
        Some(pass)
    }

    /// The passes without altitude graphs (a tactic's mover, which stores none): at the foe's
    /// height.
    #[must_use]
    pub fn flat(factor: f32, freeze: f32, fly_away: f32) -> Self {
        Self {
            altitude: None,
            max_altitude: None,
            factor,
            freeze,
            fly_away,
            frozen_foe: None,
            frozen_front: None,
            mostly_front: false,
        }
    }

    fn height(&self, at: f32) -> f32 {
        wanted_height(self.altitude.as_ref(), self.max_altitude.as_ref(), at).unwrap_or(0.0)
    }

    /// This tick's goal point, `None` without a foe.
    pub fn goal(&mut self, ctx: &ExecContext) -> Option<Vec3> {
        let foe = ctx.foe_point?;
        let from = ctx.position;
        let front = Vec3::new(ctx.forward.x, 0.0, ctx.forward.z).try_normalize()?;
        let to_foe = foe - from;
        let flat = Vec3::new(to_foe.x, 0.0, to_foe.z);
        let distance = flat.length();
        let reach = ctx.nominal_speed * MOVE_PERIOD;
        if let Some(way) = self.frozen_front {
            if self.fly_away >= 0.0 && distance > self.fly_away {
                // Far enough: turn for a new pass.
                self.frozen_front = None;
                self.mostly_front = false;
            } else {
                // The graph is read over the signed distance: negative once the foe is passed.
                let side = if flat.dot(way) < 0.0 { -1.0 } else { 1.0 };
                let goal = from + way * (2.0 * reach);
                return Some(Vec3::new(
                    goal.x,
                    foe.y + self.height(side * distance),
                    goal.z,
                ));
            }
        }
        if self.frozen_foe.is_none() && distance < self.freeze {
            self.frozen_foe = Some(foe);
        }
        let target = self.frozen_foe.unwrap_or(foe);
        // The front with the puppet's pitch; its level part is shorter the steeper it is.
        let (up, along) = ctx.look_pitch.sin_cos();
        let pitched = front * along + Vec3::Y * up;
        let level = front * along;
        let ahead = from + pitched * reach;
        let height = self.height((ahead - target).length());
        let d = target - from;
        let way = Vec3::new(d.x, 0.0, d.z).try_normalize().unwrap_or(front);
        let goal = from + way * (2.0 * reach);
        // **Stand-in** (T09-266): the original's flier turns towards its goal and flies along its
        // front, so it is facing its target by the time it gets there and commits as below. Ours
        // steps straight at the goal: one that reached its target facing away from it stepped
        // over it, turned the goal round, stepped back and hung there over the foe (the Dragon
        // over the crossbow turret's rider, never breathing). Over the target, it commits to the
        // way it is going.
        if Vec3::new(d.x, 0.0, d.z).length() <= 2.0 * reach {
            self.frozen_front = Some(way);
            return Some(Vec3::new(
                goal.x,
                from.y + (target.y + height - from.y) * self.factor,
                goal.z,
            ));
        }
        if !self.mostly_front {
            self.mostly_front = flat
                .try_normalize()
                .is_some_and(|f| pitched.dot(f) > std::f32::consts::FRAC_1_SQRT_2);
        } else if level.dot(to_foe) > 0.0
            && (foe - (from + level * (0.5 * ctx.nominal_speed))).dot(level) < 0.0
        {
            self.frozen_front = Some(front);
        }
        Some(Vec3::new(
            goal.x,
            from.y + (target.y + height - from.y) * self.factor,
            goal.z,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_passes_over_its_foe_and_flies_on() {
        let mut pass = AirPass {
            altitude: Some(Graph::Constant(10.0)),
            max_altitude: None,
            factor: 0.5,
            freeze: 20.0,
            fly_away: -1.0,
            frozen_foe: None,
            frozen_front: None,
            mostly_front: false,
        };
        let mut ctx = ExecContext {
            position: Vec3::new(0.0, 30.0, 200.0),
            forward: Vec3::NEG_Z,
            foe_point: Some(Vec3::ZERO),
            nominal_speed: 50.0,
            ..ExecContext::default()
        };
        for _ in 0..80 {
            let goal = pass.goal(&ctx).unwrap();
            let way = (goal - ctx.position).normalize();
            ctx.position += way * (ctx.nominal_speed * MOVE_PERIOD);
        }
        // 400 m flown from 200 m out: well past the foe, up at the graph's height.
        assert!(ctx.position.z < -150.0, "{}", ctx.position);
        assert!((ctx.position.y - 10.0).abs() < 3.0, "{}", ctx.position);
    }

    /// The rising altitude graph of the data: 10 m over the foe, 15 m at 100 m out.
    fn rising(fly_away: f32) -> AirPass {
        let mut pass = AirPass::flat(0.5, 20.0, fly_away);
        pass.altitude = Some(Graph::Linear {
            x_scale: 1.0,
            y_scale: 1.0,
            points: vec![(0.0, 10.0), (100.0, 15.0)],
        });
        pass
    }

    /// Fly `pass` from `from` at the foe at the origin for `ticks`: each tick's position.
    fn flown(pass: &mut AirPass, from: Vec3, pitched: bool, ticks: usize) -> Vec<Vec3> {
        let mut ctx = ExecContext {
            position: from,
            forward: Vec3::NEG_Z,
            foe_point: Some(Vec3::ZERO),
            nominal_speed: 50.0,
            ..ExecContext::default()
        };
        let mut way = Vec3::NEG_Z;
        (0..ticks)
            .map(|_| {
                let goal = pass.goal(&ctx).unwrap();
                way = (goal - ctx.position).normalize_or(way);
                ctx.position += way * (ctx.nominal_speed * MOVE_PERIOD);
                ctx.forward = Vec3::new(way.x, 0.0, way.z).normalize_or(ctx.forward);
                if pitched {
                    ctx.look_pitch = look_pitch(way);
                }
                ctx.position
            })
            .collect()
    }

    #[test]
    fn it_approaches_passes_and_turns_back_within_its_heights() {
        for pitched in [false, true] {
            let mut pass = rising(100.0);
            let way = flown(&mut pass, Vec3::new(0.0, 40.0, 150.0), pitched, 600);
            // Over the foe and out the far side, then back again.
            let out = way.iter().position(|p| p.z < -80.0).expect("it passes");
            assert!(way[out..].iter().any(|p| p.z > 0.0), "it turns back");
            for p in &way {
                assert!(p.y > 5.0 && p.y <= 41.0, "height {p} (pitched {pitched})");
                assert!(p.z.abs() < 220.0, "it does not leave: {p}");
            }
        }
    }

    #[test]
    fn a_pass_never_goes_under_the_floor() {
        let at = |from_y, to_y| above_floor(from_y, Vec3::new(1.0, to_y, 2.0), 3.0).y;
        assert_eq!(at(10.0, -5.0), 3.0);
        assert_eq!(at(10.0, 7.0), 7.0);
        // Already under it: it goes no further down, and is not thrown up.
        assert_eq!(at(1.0, -5.0), 1.0);
        assert_eq!(at(1.0, 2.0), 2.0);
    }

    #[test]
    fn a_look_follows_the_flight_up_to_its_limit() {
        assert_eq!(look_pitch(Vec3::ZERO), 0.0);
        assert!((look_pitch(Vec3::new(0.0, 1.0, -1.0)) - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        assert_eq!(look_pitch(Vec3::NEG_Y), -MAX_LOOK_PITCH);
    }

    #[test]
    fn a_pass_without_graphs_still_passes() {
        let mut pass = AirPass::flat(0.8, 20.0, -1.0);
        let way = flown(&mut pass, Vec3::new(0.0, 20.0, 100.0), false, 60);
        let end = way[way.len() - 1];
        assert!(end.z < -80.0 && end.y >= -0.1, "{end}");
    }

    /// T09-266: a flier that starts its pass a few metres from its foe, never facing him (its
    /// body cannot follow a goal that turns round every tick), passes over and flies on instead
    /// of hanging over his head.
    #[test]
    fn a_flier_over_its_foe_facing_aside_flies_on() {
        let mut pass = AirPass {
            altitude: Some(Graph::Constant(10.0)),
            max_altitude: None,
            factor: 0.5,
            freeze: 20.0,
            fly_away: -1.0,
            frozen_foe: None,
            frozen_front: None,
            mostly_front: false,
        };
        let mut ctx = ExecContext {
            position: Vec3::new(3.0, 10.0, 0.0),
            forward: Vec3::Z,
            foe_point: Some(Vec3::ZERO),
            nominal_speed: 120.0,
            ..ExecContext::default()
        };
        // The step the game takes towards the goal: 2 m a tick, the body still facing aside.
        for _ in 0..60 {
            let goal = pass.goal(&ctx).unwrap();
            let way = Vec3::new(goal.x - ctx.position.x, 0.0, goal.z - ctx.position.z);
            ctx.position += way.clamp_length_max(2.0);
        }
        let flat = Vec3::new(ctx.position.x, 0.0, ctx.position.z);
        assert!(
            flat.length() > 50.0,
            "it hung over the foe at {}",
            ctx.position
        );
    }
}
