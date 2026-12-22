//! The camera shaker (`SShakerEffectEntity`, roadmap T09-255): a point in the world that shakes the
//! view of everyone near it for a while after a script says `StartShaking`. Pure numbers; the
//! entity glue is `entities_shakers.rs` and the camera that wears it is
//! [`crate::play::PlaySession::rendered_camera`].
//!
//! **What shakes.** The shaker is a *view* effect: it adds three small oscillations to the view
//! of whoever looks: a sideways-vertical one (`sp_fYIntensity`, metres, along the view's up axis,
//! at `sp_fYFreq` cycles a second), a depth one (`sp_fZIntensity`, along the view direction, at
//! `sp_fZFreq`) and a bank (`sp_fBIntensity`, **degrees** of roll, at `sp_fBFreq`). Each is a sine
//! of the seconds since `StartShaking`, times its intensity, times the strength below. The
//! frequencies are cycles a second; some retail ones (1000 to 6000) are far above the frame rate,
//! so they read as noise, which is how the thunder and the earthquakes were meant to look.
//!
//! **Strength.** `distance` is how far the eye is from the shaker's place. Up to `sp_fHotSpot` the
//! strength is 1; from there it falls in a straight line to 0 at `sp_fFallOff`. Then time: the
//! strength is held for `sp_fConstIntensityPeriod` seconds, after which it decays as
//! `exp(-(t - period) * sp_fDamping)`. A shaker that was never started, or was stopped, is
//! silent. Several shakers add up (the original applies them to the view one after the other,
//! which for shakes this small comes to the same).
//!
//! **Destruction shakers** (`CDFXShaker` of a model's destruction configuration, T09-201): the same
//! numbers, started by a break instead of by a script, at the place the model broke; they are
//! one-shot and dropped once they have died down ([`Shaker::is_over`]).

use std::ops::{Add, AddAssign};

/// The ten numbers of a shaker (`CShakingParams`), with the defaults of its constructor.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ShakingParams {
    /// Metres from the shaker out to which the shake is at full strength.
    pub hot_spot: f32,
    /// Metres from the shaker beyond which there is no shake.
    pub fall_off: f32,
    /// How fast the shake dies, per second (strength `exp(-damping * t)`).
    pub damping: f32,
    /// Metres of shake along the view's up axis.
    pub y_intensity: f32,
    /// Metres of shake along the view direction.
    pub z_intensity: f32,
    /// Degrees of roll.
    pub b_intensity: f32,
    /// Cycles a second of the up shake.
    pub y_freq: f32,
    /// Cycles a second of the depth shake.
    pub z_freq: f32,
    /// Cycles a second of the roll.
    pub b_freq: f32,
    /// Seconds the strength is held before it starts to decay.
    pub const_period: f32,
}

impl Default for ShakingParams {
    fn default() -> Self {
        Self {
            hot_spot: 10.0,
            fall_off: 50.0,
            damping: 1.0,
            y_intensity: 0.01,
            z_intensity: 0.01,
            b_intensity: 1.0,
            y_freq: 9.0,
            z_freq: 8.0,
            b_freq: 10.0,
            const_period: 0.0,
        }
    }
}

impl From<&ss2_format_mdl::DestructionShaker> for ShakingParams {
    fn from(s: &ss2_format_mdl::DestructionShaker) -> Self {
        Self {
            hot_spot: s.hot_spot,
            fall_off: s.fall_off,
            damping: s.damping,
            y_intensity: s.y_intensity,
            z_intensity: s.z_intensity,
            b_intensity: s.b_intensity,
            y_freq: s.y_freq,
            z_freq: s.z_freq,
            b_freq: s.b_freq,
            const_period: s.const_period,
        }
    }
}

/// What the shakers do to a view this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewShake {
    /// Metres along the view's up axis.
    pub up: f32,
    /// Metres along the view direction.
    pub forward: f32,
    /// Radians of roll.
    pub roll: f32,
}

impl ViewShake {
    /// Whether nothing shakes.
    #[must_use]
    pub fn is_still(&self) -> bool {
        self.up == 0.0 && self.forward == 0.0 && self.roll == 0.0
    }

    /// The same shake `strength` times as strong (the "Reduce motion" option, T10-107).
    #[must_use]
    pub fn scaled(self, strength: f32) -> Self {
        Self {
            up: self.up * strength,
            forward: self.forward * strength,
            roll: self.roll * strength,
        }
    }
}

impl Add for ViewShake {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            up: self.up + other.up,
            forward: self.forward + other.forward,
            roll: self.roll + other.roll,
        }
    }
}

impl AddAssign for ViewShake {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

/// One shaker: its numbers and when it was last started.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Shaker {
    /// The numbers.
    pub params: ShakingParams,
    /// The simulation clock at `StartShaking`; `None` before it and after `StopShaking`.
    started: Option<f64>,
}

impl Shaker {
    /// A shaker with `params`, not shaking.
    #[must_use]
    pub fn new(params: ShakingParams) -> Self {
        Self {
            params,
            started: None,
        }
    }

    /// `StartShaking` at `now` (again while it shakes: the shake begins afresh).
    pub fn start(&mut self, now: f64) {
        self.started = Some(now);
    }

    /// `StopShaking`.
    pub fn stop(&mut self) {
        self.started = None;
    }

    /// The simulation clock of the last start.
    #[must_use]
    pub fn started_at(&self) -> Option<f64> {
        self.started
    }

    /// How strong the shake is at `now` for an eye `distance` metres away: 0 to 1.
    #[must_use]
    pub fn strength(&self, now: f64, distance: f32) -> f32 {
        let Some(started) = self.started else {
            return 0.0;
        };
        let p = &self.params;
        let near = if distance <= p.hot_spot {
            1.0
        } else if distance < p.fall_off {
            (p.fall_off - distance) / (p.fall_off - p.hot_spot)
        } else {
            0.0
        };
        let t = now - started;
        if t < 0.0 {
            return 0.0;
        }
        let held = f64::from(p.const_period);
        let decay = if t > held {
            (-(t - held) * f64::from(p.damping)).exp()
        } else {
            1.0
        };
        let strength = f64::from(near) * decay;
        if strength.is_finite() {
            strength as f32
        } else {
            0.0
        }
    }

    /// Whether a started shaker has died down for good at `now` (its strength under a thousandth of its start, or
    /// never started): the break shakers are dropped then.
    #[must_use]
    pub fn is_over(&self, now: f64) -> bool {
        let Some(started) = self.started else {
            return true;
        };
        let t = now - started - f64::from(self.params.const_period);
        t > 0.0 && (t * f64::from(self.params.damping)) > 7.0
    }

    /// What the shaker does to a view `distance` metres from it at `now`.
    #[must_use]
    pub fn view_shake(&self, now: f64, distance: f32) -> ViewShake {
        let strength = f64::from(self.strength(now, distance));
        let Some(started) = self.started.filter(|_| strength > 0.0) else {
            return ViewShake::default();
        };
        let t = now - started;
        let p = &self.params;
        let wave = |freq: f32| (t * f64::from(freq) * std::f64::consts::TAU).sin();
        ViewShake {
            up: (wave(p.y_freq) * f64::from(p.y_intensity) * strength) as f32,
            forward: (wave(p.z_freq) * f64::from(p.z_intensity) * strength) as f32,
            roll: (wave(p.b_freq) * f64::from(p.b_intensity).to_radians() * strength) as f32,
        }
    }
}

#[cfg(test)]
#[path = "shaker_tests.rs"]
mod tests;
