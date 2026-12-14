//! `CMCAirAttack` (`docs/re/behavior-mover-steering.md` 8): the mover the shooting processes of
//! flying enemies force on their puppet (roadmap T09-200). It comes in along its altitude graph,
//! aims at a point frozen once within the freeze distance and, as it is about to pass over, locks
//! its heading and flies straight on. Without it the flier ran at its foe and stayed there, over
//! his head.
//!
//! **Stand-ins, labelled:** the graphs are read as [`crate::air_flight`] reads them; no
//! horizontal offset graph (none is stored); the front is the puppet's horizontal facing; a
//! flier over its target commits to the way it is going (T09-266, [`AirPass::goal`]).
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_format_cb::{Graph, Mover, MoverKind};

use crate::air_flight::{MOVE_PERIOD, wanted_height};
use crate::brain::ExecContext;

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
        Some(Self {
            altitude: altitude.clone(),
            max_altitude: max_altitude.clone(),
            factor: *altitude_factor,
            freeze: *freeze_distance,
            fly_away: *max_fly_away,
            frozen_foe: None,
            frozen_front: None,
            mostly_front: false,
        })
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
        let ahead = from + front * reach;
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
                .is_some_and(|f| front.dot(f) > std::f32::consts::FRAC_1_SQRT_2);
        } else if front.dot(to_foe) > 0.0
            && (foe - (from + front * (0.5 * ctx.nominal_speed))).dot(front) < 0.0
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
