//! How an enemy's blast is aimed (roadmap T09-113): the exact target, the miss offset and the
//! scatter over consecutive shots, the foe's predicted motion, the lob pitch of a falling
//! projectile and the barrel clamp, each as the original's shooter does it
//! (`docs/re/puppet-attacks.md` sections 5.1, 5.2, 5.6 and 9; the decompiled shooter's
//! `GenericOwnerShootOntoFoe` and `GetExactShootTarget` were read for this port, and agree with the
//! spec on every rule used except the one noted under "Lead").
//!
//! One blast of a series (`ShotAim::ratio` is its place in the series, `r = index / (count - 1)`,
//! 0 for a single shot) is aimed like this, from the shot's origin `O`:
//!
//! 1. **The target** `T0` is the foe's view target, the player's eye (no foe: a point `D` ahead of
//!    the puppet along where it looks), `D` the blast's scatter distance.
//! 2. **The miss offset.** `P = O + unit(T0 - O) x D` is moved up or down by the up/down graph at
//!    `r` and left or right by the left/right graph (never set in the data), both along the axes
//!    of the frame of the aim's heading and pitch; the aim point becomes
//!    `O + unit(P' - O) x |T0 - O|`: the shot misses by an angle that depends on the shot's place
//!    in the series (17 blasts carry such a graph; most ramp from a miss that grows or shrinks with
//!    each shot of a burst).
//! 3. **The lead.** `k` is the prediction graph at `r`, else the blast's minimum prediction ratio
//!    (the maximum is never read, `puppet-attacks.md` section 5.2 step 3); the lead velocity is
//!    `k` times the foe's velocity **with its vertical component dropped**: the decompiled code
//!    stores a zero for it where the spec says "all three components" (**medium**: the spec's
//!    own wording differs; the effect is a jumping player is led by his ground motion only).
//!    Ray bullets are never led.
//! 4. **The solution.** A bullet ray points at the aim point. A physical bullet and a flat
//!    projectile (not `PF_FALLING`) take the *propelled* solution ([`solve_propelled`]): the
//!    direction at the shot's speed that meets the led target; nothing is fired when it does not
//!    converge in under 10 steps (a foe the shot cannot catch). A falling projectile takes the
//!    *free-fall* solution ([`solve_free_fall`]) at a fixed pitch: the elevation of the aim point
//!    plus the blast's pitch graph over the straight distance (45 degrees without a graph), capped
//!    at 81 degrees; the speed is then clamped into the blast's throwing velocity range (three
//!    blasts have a minimum equal to the maximum: a constant 50 or 60 m/s); nothing is fired when
//!    the target is above what the pitch reaches.
//! 5. **The barrel clamp** ([`crate::enemy_bullets::clamp_to_barrel`]) turns the direction at most
//!    the blast's declines from where the puppet looks.
//!
//! A flat projectile whose class has `bp_bAddShooterVelocity` also takes the shooter's own
//! velocity along its direction ([`with_shooter_velocity`]; a puppet's velocity is what it moved
//! over the last tick).
//!
//! A ridden puppet the player drives is aimed by him: its target is his auto-aimed one, else what
//! his view meets, with no lead (T09-120, `play_rides.rs`). An enemy that rides something aims
//! as any puppet does.

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{ParamObject, ParamValue};

use crate::enemy_bullets::{ScatterRing, clamp_to_barrel, heading_pitch};
use crate::model_attach::Placement;

/// The most pitch a lob may be given, radians (81 degrees, `puppet-attacks.md` section 5.2).
pub const MAX_LOB_PITCH: f32 = 1.413_716_7;

/// The pitch a falling projectile is lobbed at when its blast has no pitch graph, degrees.
pub const DEFAULT_LOB_PITCH_DEG: f32 = 45.0;

/// A graph of the blast records, evaluated at one argument: a constant, a piecewise-linear curve
/// of at most three control points, or a ramp between two (`CStepUpGraph` and `CStepDownGraph`
/// are the same code in the original: linear between the first two control points, held outside
/// them). `Copy` so a blast's whole aim can be handed to the world as plain data.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AimGraph {
    points: [(f32, f32); 3],
    count: u8,
    x_scale: f32,
    y_scale: f32,
}

impl Default for AimGraph {
    /// A graph without points: 0 everywhere.
    fn default() -> Self {
        Self::linear(&[])
    }
}

impl AimGraph {
    /// A graph that is `value` everywhere.
    #[must_use]
    pub const fn constant(value: f32) -> Self {
        Self {
            points: [(0.0, value); 3],
            count: 1,
            x_scale: 1.0,
            y_scale: 1.0,
        }
    }

    /// A piecewise-linear graph through `points` (the first three are kept).
    #[must_use]
    pub fn linear(points: &[(f32, f32)]) -> Self {
        let mut p = [(0.0, 0.0); 3];
        let count = points.len().min(3);
        p[..count].copy_from_slice(&points[..count]);
        Self {
            points: p,
            count: count as u8,
            x_scale: 1.0,
            y_scale: 1.0,
        }
    }

    /// The value at `x` (`puppet-attacks.md` section 9.3): `x` times the x stretch, the first y
    /// before the first point or with one point, the last y after the last, linear between, all
    /// times the y stretch.
    #[must_use]
    pub fn value(&self, x: f32) -> f32 {
        let points = &self.points[..usize::from(self.count)];
        let Some(first) = points.first() else {
            return 0.0;
        };
        let x = x * self.x_scale;
        let last = points[points.len() - 1];
        let y = if points.len() == 1 || x <= first.0 {
            first.1
        } else if x >= last.0 {
            last.1
        } else {
            let mut y = last.1;
            for pair in points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if x <= b.0 {
                    let span = b.0 - a.0;
                    y = if span <= 0.0 {
                        b.1
                    } else {
                        a.1 + (b.1 - a.1) * ((x - a.0) / span)
                    };
                    break;
                }
            }
            y
        };
        y * self.y_scale
    }

    /// Read a `CGraph` object of an `.ep` file; `None` for a class this does not know.
    #[must_use]
    pub fn from_object(g: &ParamObject) -> Option<Self> {
        let point = |p: &ParamValue| -> Option<(f32, f32)> {
            let v = p.as_object()?.find("3")?.as_object()?;
            Some((v.find("1")?.as_f64()? as f32, v.find("2")?.as_f64()? as f32))
        };
        let y_scale = g.find("7").and_then(ParamValue::as_f64).unwrap_or(1.0) as f32;
        let mut graph = match g.class.as_str() {
            "CValueGraph" => Self::constant(point(g.get("CValueGraph", "1")?)?.1),
            "CLinearGraph" => {
                let points: Vec<_> = g
                    .get("CLinearGraph", "2")?
                    .as_list()?
                    .iter()
                    .filter_map(point)
                    .collect();
                let mut graph = Self::linear(&points);
                graph.x_scale = g
                    .get("CLinearGraph", "1")
                    .and_then(ParamValue::as_f64)
                    .unwrap_or(1.0) as f32;
                graph
            }
            "CStepUpGraph" | "CStepDownGraph" => {
                let owner = g.class.as_str();
                let points: Vec<_> = g
                    .get(owner, "1")?
                    .as_list()?
                    .iter()
                    .filter_map(point)
                    .take(2)
                    .collect();
                Self::linear(&points)
            }
            _ => return None,
        };
        graph.y_scale = y_scale;
        Some(graph)
    }
}

/// The aim members of one `CSingleBlast` (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AimSpec {
    /// `sb_fBarrelShootoutDeclineH`, degrees.
    pub decline_heading: f32,
    /// `sb_fBarrelShootoutDeclineP`, degrees.
    pub decline_pitch: f32,
    /// The scatter ring (`sb_fScatteringDistance` and the two ranges).
    pub scatter: ScatterRing,
    /// `sb_pgrScateringOverConsecutiveShoots`: scales the ring over a series.
    pub scatter_graph: Option<AimGraph>,
    /// `sb_pgrPredictionOverConsecutiveShoots`.
    pub prediction_graph: Option<AimGraph>,
    /// `sb_fMinPredictionRatio` (the maximum is never read).
    pub prediction: f32,
    /// `sb_pgrUDMissOverConsecutiveShoots`: metres at the scatter distance.
    pub up_down_graph: Option<AimGraph>,
    /// `sb_pgrLRMissOverConsecutiveShoots` (never set in the data).
    pub left_right_graph: Option<AimGraph>,
    /// `sb_pgrPitchOverDistance`: degrees added to a lob's pitch.
    pub pitch_graph: Option<AimGraph>,
    /// `sb_fMinThrowingVelocity`.
    pub min_throw_velocity: f32,
    /// `sb_fMaxThrowingVelocity`.
    pub max_throw_velocity: f32,
}

impl AimSpec {
    /// What a blast with no aim data does: a 45 degree barrel, a ring of nothing, no miss, no
    /// lead, any lob speed. The stand-in of a hand-built shooting process.
    pub const STAND_IN: Self = Self {
        decline_heading: 45.0,
        decline_pitch: 45.0,
        scatter: ScatterRing {
            distance: 10.0,
            min: 0.0,
            max: 0.0,
        },
        scatter_graph: None,
        prediction_graph: None,
        prediction: 0.0,
        up_down_graph: None,
        left_right_graph: None,
        pitch_graph: None,
        min_throw_velocity: 0.0,
        max_throw_velocity: 1e6,
    };

    /// The aim members of a `CSingleBlast` record.
    #[must_use]
    pub fn from_blast(blast: &ParamObject) -> Self {
        let f = |name: &str, default: f32| {
            blast
                .find(name)
                .and_then(ParamValue::as_f64)
                .map_or(default, |v| v as f32)
        };
        let graph = |name: &str| {
            blast
                .find(name)
                .and_then(ParamValue::as_object)
                .and_then(AimGraph::from_object)
        };
        Self {
            decline_heading: f("sb_fBarrelShootoutDeclineH", 45.0),
            decline_pitch: f("sb_fBarrelShootoutDeclineP", 45.0),
            scatter: ScatterRing {
                distance: f("sb_fScatteringDistance", 10.0),
                min: f("sb_fMinScatteringRange", 0.0),
                max: f("sb_fMaxScatteringRange", 0.0),
            },
            scatter_graph: graph("sb_pgrScateringOverConsecutiveShoots"),
            prediction_graph: graph("sb_pgrPredictionOverConsecutiveShoots"),
            prediction: f("sb_fMinPredictionRatio", 0.0),
            up_down_graph: graph("sb_pgrUDMissOverConsecutiveShoots"),
            left_right_graph: graph("sb_pgrLRMissOverConsecutiveShoots"),
            pitch_graph: graph("sb_pgrPitchOverDistance"),
            min_throw_velocity: f("sb_fMinThrowingVelocity", 0.0),
            max_throw_velocity: f("sb_fMaxThrowingVelocity", 1e6),
        }
    }

    /// The pitch a lob at `distance` metres adds to the line to its mark, radians: the blast's pitch graph, else 45
    /// degrees. Also the added pitch of the puppet that prepares it (T09-823).
    #[must_use]
    pub fn throw_pitch(&self, distance: f32) -> f32 {
        self.pitch_graph
            .map_or(DEFAULT_LOB_PITCH_DEG, |graph| graph.value(distance))
            .to_radians()
    }

    /// The scatter ring of the shot at `ratio` of its series: both radii times the scatter graph.
    #[must_use]
    pub fn ring_at(&self, ratio: f32) -> ScatterRing {
        let s = self.scatter_graph.map_or(1.0, |g| g.value(ratio));
        ScatterRing {
            distance: self.scatter.distance,
            min: self.scatter.min * s,
            max: self.scatter.max * s,
        }
    }
}

/// One blast's aim as the shot's event hands it on: the blast's aim members, its place in the
/// series and where its attachment was when the event fired.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShotAim {
    /// The blast's aim members.
    pub spec: AimSpec,
    /// `r`: 0 for the first shot of a series and 1 for the last (0 for a series of one).
    pub ratio: f32,
    /// The blast's attachment in the puppet's model space with the clip posed at the event; `None`
    /// when the model or the clip is not known (the caller then starts the shot at the puppet's
    /// eye).
    pub origin: Option<Placement>,
    /// The added pitch of the series (`sp_bAdjustPicthToThrow`), radians up: how far the puppet's aim is raised, and
    /// with it the barrel's window (T09-823).
    #[serde(default)]
    pub pitch: f32,
}

impl ShotAim {
    /// A shot of a hand-built shooting process: nothing known about it (module docs).
    pub const STAND_IN: Self = Self {
        spec: AimSpec::STAND_IN,
        ratio: 0.0,
        origin: None,
        pitch: 0.0,
    };
}

/// The foe the shot is aimed at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foe {
    /// The point to hit (`GetViewTarget(LRP_SHOOT)`).
    pub target: Vec3,
    /// The foe's velocity.
    pub velocity: Vec3,
}

/// Everything the aim needs that changes from shot to shot.
#[derive(Clone, Copy, Debug)]
pub struct AimInput {
    /// The shot's origin `O`, world space.
    pub origin: Vec3,
    /// Where the puppet looks (the barrel clamp's reference, and the aim without a foe).
    pub forward: Vec3,
    /// The foe, `None` for a puppet that has none.
    pub foe: Option<Foe>,
}

/// The aim point of a shot (steps 1 and 2): the target moved by the miss offset, at the target's
/// own distance from the origin.
#[must_use]
pub fn aim_point(spec: &AimSpec, ratio: f32, input: &AimInput) -> Vec3 {
    let d = spec.scatter.distance;
    let forward = input.forward.try_normalize().unwrap_or(Vec3::NEG_Z);
    let target = input.foe.map_or(input.origin + forward * d, |f| f.target);
    let to = target - input.origin;
    let dist = to.length();
    let Some(u) = to.try_normalize() else {
        return target;
    };
    if d <= 0.0 {
        return input.origin + u * dist;
    }
    let ud = spec.up_down_graph.map_or(0.0, |g| g.value(ratio));
    let lr = spec.left_right_graph.map_or(0.0, |g| g.value(ratio));
    let (heading, pitch) = heading_pitch(u);
    // The frame of the aim's heading and pitch: its x axis is to the right, its y axis up.
    let right = Vec3::new(heading.cos(), 0.0, -heading.sin());
    let up = Vec3::new(
        heading.sin() * pitch.sin(),
        pitch.cos(),
        heading.cos() * pitch.sin(),
    );
    let moved = input.origin + u * d + right * lr + up * ud;
    let dir = (moved - input.origin).try_normalize().unwrap_or(u);
    input.origin + dir * dist
}

/// The lead velocity (step 3): `k` times the foe's ground velocity, `k` the prediction graph at
/// `ratio`, else the blast's minimum prediction ratio.
#[must_use]
pub fn lead_velocity(spec: &AimSpec, ratio: f32, foe: Option<&Foe>) -> Vec3 {
    let k = spec
        .prediction_graph
        .map_or(spec.prediction, |g| g.value(ratio));
    foe.map_or(Vec3::ZERO, |f| {
        Vec3::new(f.velocity.x * k, 0.0, f.velocity.z * k)
    })
}

/// The launch speed of a flat projectile that adds its shooter's velocity
/// (`puppet-attacks.md` section 5.2 step 5): the part of `shooter` along `direction` (unit) is
/// added to `speed`; the result is a speed, so a shooter backing off faster than that counts by
/// its size.
#[must_use]
pub fn with_shooter_velocity(direction: Vec3, speed: f32, shooter: Vec3) -> f32 {
    (speed + shooter.dot(direction)).abs()
}

/// `samGetPropelledLaunchParams`: the velocity at `speed` from `origin` that meets a target at
/// `target` moving at `lead`: the time of flight is found by repeating `t = |target + lead t -
/// origin| / speed` until it moves by 0.01 s or less. `None` when it has not settled in under 10
/// repetitions (a target the shot cannot catch), or `speed` is not above 0.
#[must_use]
pub fn solve_propelled(origin: Vec3, target: Vec3, lead: Vec3, speed: f32) -> Option<Vec3> {
    if speed <= 0.0 {
        return None;
    }
    let mut t = 0.0_f32;
    let mut steps = 0;
    let meet = loop {
        steps += 1;
        let meet = target + lead * t;
        let next = (meet - origin).length() / speed;
        if (next - t).abs() <= 0.01 || steps >= 10 {
            break meet;
        }
        t = next;
    };
    if steps >= 10 {
        return None;
    }
    (meet - origin).try_normalize().map(|d| d * speed)
}

/// `samGetFreeFallingLaunchParamsForFixedPitch` (`puppet-attacks.md` section 9.1): the velocity
/// that throws something from `origin` at `pitch` radians above the horizon to a target at
/// `target` moving at `lead`, under gravity `g` (metres per second squared, downwards). `None`
/// when the target is above what that pitch reaches.
#[must_use]
pub fn solve_free_fall(origin: Vec3, pitch: f32, target: Vec3, lead: Vec3, g: f32) -> Option<Vec3> {
    if g <= 0.0 {
        return None;
    }
    let mut meet = target;
    let mut previous = 0.0_f32;
    let mut last = (Vec3::ZERO, 0.0_f32);
    for _ in 0..10 {
        let d = meet - origin;
        let h = d.y;
        let r = Vec3::new(d.x, 0.0, d.z).length();
        let elevation = if r > 1e-6 {
            (h / r).atan()
        } else if h >= 0.0 {
            std::f32::consts::FRAC_PI_2
        } else {
            -std::f32::consts::FRAC_PI_2
        };
        if elevation > pitch {
            return None;
        }
        let t = (2.0 / g * (r * pitch.tan() - h)).max(0.0).sqrt();
        last = (d, t);
        meet = target + lead * t;
        if (t - previous).abs() <= 0.01 {
            break;
        }
        previous = t;
    }
    let (d, t) = last;
    if t <= 1e-6 {
        return None;
    }
    let gravity = Vec3::new(0.0, -g, 0.0);
    Some((d - gravity * (0.5 * t * t)) / t)
}

/// What a blast does once aimed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Solution {
    /// Fire along `direction` (unit) at `speed` (0 for a bullet ray, which has none).
    Fire {
        /// The barrel-clamped direction.
        direction: Vec3,
        /// The launch speed of a projectile; `None` for rays and physical bullets (their own
        /// speed is the blast's).
        speed: Option<f32>,
    },
    /// The solver found nothing: the original launches nothing.
    NoSolution,
}

/// What a blast aims at: a ray, a physical bullet or a projectile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Payload {
    /// A hit-scan ray bullet: points at the aim point.
    Ray,
    /// A physical bullet of the given speed.
    Bullet {
        /// `bf_fBulletVelocity` resolved.
        speed: f32,
    },
    /// A projectile that flies flat at its own speed (`PF_NONE`, `PF_SEEK_TARGET`).
    Flat {
        /// `bp_fFlyingSpeed`.
        speed: f32,
    },
    /// A projectile that falls (`PF_FALLING`), lobbed under gravity `g`.
    Lob {
        /// Gravity, metres per second squared.
        g: f32,
    },
}

/// Aim one blast (module docs, steps 1 to 5).
#[must_use]
pub fn solve(spec: &AimSpec, ratio: f32, payload: Payload, input: &AimInput) -> Solution {
    let aim = aim_point(spec, ratio, input);
    let lead = lead_velocity(spec, ratio, input.foe.as_ref());
    let clamp =
        |dir: Vec3| clamp_to_barrel(dir, input.forward, spec.decline_heading, spec.decline_pitch);
    match payload {
        Payload::Ray => Solution::Fire {
            direction: clamp(aim - input.origin),
            speed: None,
        },
        Payload::Bullet { speed } => match solve_propelled(input.origin, aim, lead, speed) {
            Some(v) => Solution::Fire {
                direction: clamp(v),
                speed: None,
            },
            None => Solution::NoSolution,
        },
        Payload::Flat { speed } => match solve_propelled(input.origin, aim, lead, speed) {
            Some(v) => Solution::Fire {
                direction: clamp(v),
                speed: Some(v.length()),
            },
            None => Solution::NoSolution,
        },
        Payload::Lob { g } => {
            let d = aim - input.origin;
            let dist = d.length();
            let base = if dist > 1e-6 {
                (d.y / dist).clamp(-1.0, 1.0).asin()
            } else {
                0.0
            };
            let extra = spec.throw_pitch(dist);
            let pitch = (base + extra).min(MAX_LOB_PITCH);
            match solve_free_fall(input.origin, pitch, aim, lead, g) {
                Some(v) => {
                    let mut speed = v.length();
                    if speed > 0.1 {
                        speed = speed
                            .max(spec.min_throw_velocity)
                            .min(spec.max_throw_velocity);
                    }
                    Solution::Fire {
                        direction: clamp(v),
                        speed: Some(speed),
                    }
                }
                None => Solution::NoSolution,
            }
        }
    }
}

/// The rotation that takes the forward axis (-Z) to `aim`: the frame a scattered ray's local
/// direction ([`crate::hitscan::pellet_local_direction`]) is turned by.
#[must_use]
pub fn frame_of(aim: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::NEG_Z, aim.try_normalize().unwrap_or(Vec3::NEG_Z))
}

#[cfg(test)]
#[path = "aim_tests.rs"]
mod tests;
