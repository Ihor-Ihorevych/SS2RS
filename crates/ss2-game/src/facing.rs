//! Puppets turn (roadmap T09-097): which way a walking puppet's body faces, how fast it turns, and
//! whether it may walk at all while it is not facing its way.
//!
//! Specs: `docs/re/brain-movement.md` section 3, `behavior-mover-steering.md` section 1.2,
//! `puppet-record-members.md` section 8, `puppet-moving-anim.md` section 6. **Read in the
//! decompiled game code** (the legged movement step is T01-141, still unspecified): the legged
//! `LerpToDesiredVelocityAndLook` (heading part), `CalculateDesiredTempoAndLookDir`,
//! `CanAddHorizontalThrustInDirection`, the legged `GetQuadrant`, and the base mover's look
//! setting.
//!
//! ## The rules (one step, goal-point movement, the only kind the brain issues)
//!
//! Headings are the engine's: 0 faces -Z and a positive heading turns towards -X
//! ([`heading_of`], [`direction_of`]).
//!
//! 1. **What the mover asks for.** The base mover sets the puppet's look target to the foe and its
//!    look-ahead flag to *not* `mc_bLookAtFoe` (`Mover::look_at_foe`, set in 311 of the 324 band
//!    movers; a band without a mover gets a default `CMCTowardsFoe`, whose flag is also set). Look-ahead means "face the way you walk"; otherwise the puppet **looks at the foe**.
//! 2. **Thrust.** A puppet whose abilities lack `MA_CANSTRAFEH` may walk only while the angle
//!    between its front and the wanted direction is inside `ma_fAllowedHorAngleForMovingForward`
//!    (10 to 360 degrees in the data; with `MA_CANMOVEBACKWARD` either end of the axis counts):
//!    otherwise it **stands and turns** with its *standing* rotation speed, and the moment it is
//!    inside the angle it walks with its *moving* one. A puppet that can strafe always walks.
//! 3. **While it walks** (a wanted speed above 0.01 m/s) the body faces the walking direction
//!    plus a quarter turn: the angle from the walking direction to the look direction is cut into
//!    quadrants (`GetQuadrant`: forward inside 60 degrees, backward beyond 120 degrees if the
//!    puppet can walk backward, left or right if it can strafe, else forward), with a 10 degree
//!    hysteresis on a change of quadrant, and the body turns to `walking direction + quadrant x
//!    90 degrees`. A strafing puppet therefore faces the foe to within 45 degrees whichever way it
//!    walks; one that cannot strafe faces where it goes.
//! 4. **While it stands** the body turns to the look direction only when that direction lies
//!    outside the puppet's look cone (`lpbp_fMaxLookAroundAngleH`; 0 when look-ahead is on, which
//!    then keeps the heading), and then keeps turning to the direction that triggered it.
//! 5. **The turn speed** is the `.ep` environment record's rotation range blended by the puppet's
//!    `en_fRnd`, times the band's rotation multiplier (T09-088's `en_ava`), moving or standing as
//!    above. The heading moves by at most that per second, except that a puppet with an active
//!    goal point lands exactly on its target when it is within 0.05 s of turning from it (the
//!    original's snap window; without a goal point the window is one step).
//!
//! **Labelled stand-ins**: the original's model turns separately from the body, at most 360
//! degrees per second behind it (`ggp_fLeggedPuppetRenderableRotation`); here the model *is* the
//! body. Aircraft use the same rules with their flight record's heading rate
//! (`app_fAngVelH`, no angular acceleration) and no look cone.

use ss2_core::math::Vec3;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::motion::{MA_CAN_MOVE_BACKWARD, MA_CAN_STRAFE_H};

/// The angle each quadrant adds to the walking direction: 90 degrees.
pub const QUADRANT_ANGLE: f32 = FRAC_PI_2;
/// `GetQuadrant`: the relative angle below which the body faces the walking direction (60 degrees).
pub const FORWARD_LIMIT: f32 = PI / 3.0;
/// `GetQuadrant`: the relative angle beyond which the body faces away (120 degrees).
pub const BACKWARD_LIMIT: f32 = 2.0 * PI / 3.0;
/// How far the look direction must move from the angle a quadrant was chosen at before another
/// quadrant is taken (10 degrees).
pub const QUADRANT_HYSTERESIS: f32 = 0.174_532_94;
/// A puppet with a goal point lands exactly on its target when it is this many seconds of turning
/// away from it (the original's 0.05 s).
pub const SNAP_WINDOW: f32 = 0.05;
/// A wanted speed at or below this (metres per second) is "not moving" (the original's 0.01).
pub const MIN_WANTED_SPEED: f32 = 0.01;

/// `angle` wrapped into `[-pi, pi)`.
#[must_use]
pub fn wrap(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// The heading of a horizontal direction: 0 faces -Z, positive turns towards -X.
#[must_use]
pub fn heading_of(direction: Vec3) -> f32 {
    (-direction.x).atan2(-direction.z)
}

/// The unit horizontal direction a heading faces.
#[must_use]
pub fn direction_of(heading: f32) -> Vec3 {
    Vec3::new(-heading.sin(), 0.0, -heading.cos())
}

/// Where a puppet looks (module docs, rule 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Face the way it walks (`en_bLookAhead`).
    Ahead,
    /// Face this heading: the foe.
    At(f32),
    /// No look target and no look-ahead: nothing pulls the body round while it stands.
    Nothing,
}

/// What survives from one step to the next (the quadrant and its hysteresis angle, the heading a
/// standing puppet is turning to).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Turning {
    quadrant: i8,
    relative: f32,
    latched: Option<f32>,
}

/// One step's inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnInput {
    /// The body's heading now.
    pub yaw: f32,
    /// The step, seconds (positive).
    pub dt: f32,
    /// The heading of the wanted walk, `None` when the puppet is not walking this step.
    pub want: Option<f32>,
    /// Where it looks.
    pub look: Look,
    /// The turn speed while it walks, radians per second.
    pub moving_rate: f32,
    /// The turn speed while it stands, radians per second.
    pub standing_rate: f32,
    /// `ma_fAllowedHorAngleForMovingForward`, degrees.
    pub allowed_angle: f32,
    /// The moving abilities now.
    pub abilities: u32,
    /// The look cone in radians (already 0 under look-ahead).
    pub cone: f32,
}

/// One step's result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnOutput {
    /// The body's heading after the step.
    pub yaw: f32,
    /// How far it turned: positive is a turn to the left.
    pub turned: f32,
    /// Whether the puppet may walk this step (module docs, rule 2); `false` when it was not
    /// asked to.
    pub thrust: bool,
}

/// `CanAddHorizontalThrustInDirection` for a goal-point walk: may a puppet whose body faces `yaw`
/// walk towards `want`?
#[must_use]
pub fn can_thrust(yaw: f32, want: f32, abilities: u32, allowed_angle: f32) -> bool {
    if abilities & MA_CAN_STRAFE_H != 0 {
        return true;
    }
    let mut dot = direction_of(yaw).dot(direction_of(want));
    if abilities & MA_CAN_MOVE_BACKWARD != 0 {
        dot = dot.abs();
    }
    dot > allowed_angle.clamp(0.0, 180.0).to_radians().cos()
}

/// `GetQuadrant`: 0 forward, 1 left, -1 right, 2 backward, for the angle `relative` from the
/// walking direction to the look direction.
#[must_use]
pub fn quadrant(relative: f32, abilities: u32) -> i8 {
    if relative.abs() < FORWARD_LIMIT {
        0
    } else if relative.abs() > BACKWARD_LIMIT {
        if abilities & MA_CAN_MOVE_BACKWARD != 0 {
            2
        } else {
            0
        }
    } else if abilities & MA_CAN_STRAFE_H == 0 {
        0
    } else if relative < 0.0 {
        -1
    } else {
        1
    }
}

impl Turning {
    /// Turn the body one step of a goal-point walk.
    pub fn step(&mut self, input: &TurnInput) -> TurnOutput {
        self.step_with(input, true)
    }

    /// Turn the body one step; `goal_point` says the puppet walks to a goal point (the snap window
    /// of rule 5 applies) and not on a move command with a wanted velocity (a ridden walker,
    /// T09-495: the window is the step).
    pub fn step_with(&mut self, input: &TurnInput, goal_point: bool) -> TurnOutput {
        self.turn(input, goal_point, 0.0)
    }

    /// [`Self::step`] of an aircraft (T09-858): with less than `within` radians left to turn
    /// (`ma_fHorAngleForMaxSteering`), its turn speed falls with what is left.
    pub fn step_eased(&mut self, input: &TurnInput, within: f32) -> TurnOutput {
        self.turn(input, true, within)
    }

    fn turn(&mut self, input: &TurnInput, goal_point: bool, within: f32) -> TurnOutput {
        let TurnInput {
            yaw,
            dt,
            want,
            look,
            moving_rate,
            standing_rate,
            allowed_angle,
            abilities,
            cone,
        } = *input;
        let thrust = want.is_some_and(|w| can_thrust(yaw, w, abilities, allowed_angle));
        let rate = if thrust { moving_rate } else { standing_rate };
        let target = match want {
            Some(walk) => {
                let look = match look {
                    Look::At(h) => h,
                    Look::Ahead | Look::Nothing => walk,
                };
                let mut relative = wrap(look - walk);
                let mut q = quadrant(relative, abilities);
                if q != self.quadrant && wrap(relative - self.relative).abs() < QUADRANT_HYSTERESIS
                {
                    relative = self.relative;
                    q = self.quadrant;
                }
                self.relative = relative;
                self.quadrant = q;
                wrap(walk + f32::from(q) * QUADRANT_ANGLE)
            }
            None => {
                let look = match look {
                    Look::At(h) => h,
                    Look::Ahead | Look::Nothing => yaw,
                };
                if wrap(look - yaw).abs() > cone {
                    self.latched = Some(look);
                    look
                } else {
                    self.latched.unwrap_or(yaw)
                }
            }
        };
        let window = if want.is_some() && goal_point {
            SNAP_WINDOW
        } else {
            dt
        };
        let delta = wrap(target - yaw);
        let limit = window * rate;
        let speed = if within > 0.0 {
            let eased = rate * (delta / within).clamp(-1.0, 1.0);
            // Never past the way it turns to.
            if (eased * dt).abs() > delta.abs() {
                delta / dt
            } else {
                eased
            }
        } else if delta < -limit {
            -rate
        } else if delta > limit {
            rate
        } else {
            delta / dt
        };
        let turned = if speed.is_finite() { speed * dt } else { 0.0 };
        TurnOutput {
            yaw: wrap(yaw + turned),
            turned,
            thrust,
        }
    }
}

/// The angle a standing puppet's foe may be off its front before the body turns: none when it
/// looks ahead or a marker says which way to face (`square`) or when an attack turns it to its
/// foe, else its look-around `cone`.
#[must_use]
pub fn body_cone(movement: crate::action_run::Movement, square: bool, cone: f32) -> f32 {
    if square || movement == crate::action_run::Movement::FaceFoe {
        0.0
    } else {
        cone
    }
}

#[cfg(test)]
#[path = "facing_tests.rs"]
mod tests;
