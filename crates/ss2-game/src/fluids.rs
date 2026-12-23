//! Water (roadmap T07-018): the level's fluid boxes, and what being under water does to the
//! player's breath (`docs/re/puppet-legged-diving.md`).
//!
//! **The water** of a level is its `CFluidEntity`s: each holds a `CFluidHull` (`CFluidEntity.1`),
//! a box (`CFluidHull.3`) in the entity's own placement, with a density (`CFluidHull.1`). The visible surface is
//! a separate model drawn with the water shader; the box is what a body is in.
//! [`Fluid::column_at`] is the part of a box over one point, which the walker
//! ([`ss2_physics::controller`], module docs "Water") turns into its fraction under water and its
//! swim and dive poses.
//!
//! **Breath** ([`Breath`]) is the legged puppet's dive clock, as `puppet-legged-diving.md` section
//! 2 reads it: a dive starts when more than [`DIVE_RATIO`] of the body goes under and ends when
//! less is; under water, bubbles every 3 s of the dive, a warning every 2 s once two thirds of the
//! breath are used, and once the breath period is over, drowning damage of a tenth of the nominal
//! health every second. Surfacing plays one of three inhale sounds by how much of the breath was
//! used. The player's breath period is 60 s (`PlayerPuppet.ep`); a puppet's is its own file's
//! (T09-410, `GameplayWorld::step_puppet_breath`).
//!
//! **What touches water** (T07-063, from the data and the decompiled original, medium). The visible
//! water surfaces of `1_1_jungle` and `1_2_approachingvillage` are models **without a collision hull**, and the original's
//! rays test a fluid's box only while a switch is on that nothing but its navigation-mesh builder
//! turns on. So pellets, beams and projectiles go straight through the surface, without a splash or a
//! sound, and hit or burst on what lies under it; `ss2_physics` does the same, as a fluid is not in
//! the collision world. A water surface that **is** solid (some swamps and pools of later levels)
//! is an ordinary surface of the water material and splashes like one (`crate::combat_fx`). Going
//! in has no particle effect either: the dive's sounds only. The player's wading steps and its
//! bubbles are the water's particles (`crate::combat_fx::CombatFx`); a puppet's steps splash the same way
//! ([`step_in`], T07-065), and a flamer's flame goes out on touching a fluid (`crate::play`).
//!
//! **Props in water** (T07-064, from the decompiled original, medium). A prop that touches a fluid
//! throws up its splash effect (`en_pfxSplash`, `propsplash.pfx` for all 1,726 placed props):
//! once, then again only after a quarter of a second without touching ([`splash_due`]), at the
//! height of the surface over the prop's box ([`PropSplash`]), as big as the prop ([`splash_stretch`]).
//! A prop that is free to move floats or sinks with the physics: this engine lifts it by
//! Archimedes' rule ([`lift_in`]) and slows it by a drag of its own ([`WATER_DRAG`], a stand-in).
//!
//! **Thrown and fired bodies** (T07-067, from the decompiled original, medium). The solver's fluid
//! force acts only on a body whose gravity is on. It lifts it by the fluid's weight under the
//! volume that is in, times the body's mass over its volume over its **material's** density, so as
//! a multiple of the body's own weight the lift is the fluid's density over the material's, times
//! the fraction under; and it multiplies the body's velocity and spin by `exp(-k * step)`, `k`
//! being the fluid's second number ([`Fluid::damping`]), however little of the body is in.
//! Projectiles that fall do this ([`ball_in`], [`lift_in`], [`damping_over`]); props, debris and
//! corpses still use the stand-ins above.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::controller::{DIVE_RATIO, FluidColumn};

/// `pbp_fKeepBreathPeriod` of the player's parameter file, seconds.
pub const PLAYER_BREATH_SECONDS: f32 = 60.0;
/// Bubbles rise every this many seconds of a dive.
const BUBBLE_PERIOD: f32 = 3.0;
/// Once more than this fraction of the breath is used, the warning plays.
const WARNING_FRACTION: f32 = 0.6666;
/// The warning plays every this many seconds of a dive.
const WARNING_PERIOD: f32 = 2.0;
/// Drowning hurts every this many seconds after the breath is used up.
const DROWNING_PERIOD: f32 = 1.0;
/// A surfacing after less than this fraction of the breath inhales easily, after less than
/// [`HARD_INHALE`] medium, else hard.
const EASY_INHALE: f32 = 0.2;
const HARD_INHALE: f32 = 0.8;
/// A wading step makes the water's splash while this much of the body is in it or less, and
/// more than [`WADE_FROM`].
pub const WADE_UP_TO: f32 = 0.6;
/// Under this much in the water, a step is a step on the ground.
pub const WADE_FROM: f32 = 0.01;

/// A prop that touched water splashes again only after this long without touching it, seconds.
pub const SPLASH_GAP: f32 = 0.25;
/// A prop's splash is this much bigger than its effect's own per metre of the diagonal of its
/// hulls' box (the original's effect size is `1 + 0.1 * (diagonal / 2)`).
const SPLASH_PER_METRE: f32 = 0.05;
/// The drag of water on a free body, per second (**stand-in**: not the original's [`Fluid::damping`]).
pub const WATER_DRAG: f32 = 4.0;
/// The drag coefficient of a free body that goes through water fast ([`quadratic_drag`], **stand-in**).
const WATER_DRAG_COEFFICIENT: f32 = 1.0;

/// What one prop's splash looks like (T07-064).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropSplash {
    /// Over the middle of the prop's box, at the height of the surface: the bottom of the box plus its height times
    /// the fraction under.
    pub point: Vec3,
    /// How much bigger than the effect's own size ([`splash_stretch`]).
    pub stretch: f32,
    /// How much of the prop is under, 0 to 1 (the original adds it to the effect's power, which the
    /// particle system here does not read: **stand-in**).
    pub ratio: f32,
}

/// The effect size of a prop whose hulls' box has the diagonal `diagonal` metres.
#[must_use]
pub fn splash_stretch(diagonal: f32) -> f32 {
    1.0 + diagonal.max(0.0) * SPLASH_PER_METRE
}

/// One tick of a prop's contact with water: `idle` is the seconds since it last touched any
/// (it is kept up to date here); whether a splash is due now. A prop splashes the first time it
/// touches and again after [`SPLASH_GAP`] seconds out of the water.
pub fn splash_due(idle: &mut f32, touching: bool, dt: f32) -> bool {
    if touching {
        let due = *idle > SPLASH_GAP;
        *idle = 0.0;
        due
    } else {
        *idle = (*idle + dt.max(0.0)).min(1.0e6);
        false
    }
}

/// How hard water lifts a body, as a multiple of its weight: the fluid's density over the body's,
/// times the fraction `ratio` of the body under (a body of no known density is not lifted).
#[must_use]
pub fn lift_in(fluid_density: f32, ratio: f32, body_density: f32) -> f32 {
    if body_density > 0.0 && body_density.is_finite() && fluid_density > 0.0 && ratio > 0.0 {
        fluid_density * ratio.min(1.0) / body_density
    } else {
        0.0
    }
}

/// How hard a body of `body_density` and `length` metres across, `ratio` of it under water of `fluid_density`, is
/// slowed per metre of its speed: half the fluid's weight over the body's, per metre of the body
/// (**stand-in**: a stone thrown into a pond stops in the first handful of centimetres, a light box much
/// sooner than a heavy one).
#[must_use]
pub fn quadratic_drag(fluid_density: f32, ratio: f32, body_density: f32, length: f32) -> f32 {
    if body_density > 0.0 && body_density.is_finite() && length > 0.0 && ratio > 0.0 {
        0.5 * WATER_DRAG_COEFFICIENT * fluid_density * ratio.min(1.0) / (body_density * length)
    } else {
        0.0
    }
}

/// How a body stands in water (T07-065): the height of the surface and the fraction of the body under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wading {
    /// The height of the water's surface over the body.
    pub surface: f32,
    /// The fraction of the body under it, 0 to 1 ([`FluidColumn::ratio`]).
    pub ratio: f32,
}

/// What a step taken in `water` is: the shallow water's splash while up to [`WADE_UP_TO`] of the body is in it
/// (and more than [`WADE_FROM`]), nothing deeper, the ground's step otherwise.
#[must_use]
pub fn step_in(water: Option<Wading>) -> StepIn {
    match water {
        Some(w) if w.ratio > WADE_UP_TO => StepIn::Silent,
        Some(w) if w.ratio > WADE_FROM => StepIn::Splash(w.surface),
        _ => StepIn::Ground,
    }
}

/// What a foot put down makes, by the water it is in ([`step_in`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepIn {
    /// The sound and the effect of the ground's material.
    Ground,
    /// The shallow water's splash at this height.
    Splash(f32),
    /// Too deep to step: nothing.
    Silent,
}

/// One box of fluid of a level.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Fluid {
    /// The box's lowest corner, in its entity's placement.
    pub min: Vec3,
    /// Its highest corner.
    pub max: Vec3,
    /// `CFluidHull.1`, kilograms per cubic metre.
    pub density: f32,
    /// `CFluidHull.2`, per second (0.85 or 1.25): how fast the fluid takes the speed of a body in
    /// it ([`damping_over`]).
    #[serde(default = "water_damping")]
    pub damping: f32,
}

/// The damping of the common water (`CFluidHull.2`), for a fluid saved without one.
fn water_damping() -> f32 {
    0.85
}

/// How a ball stands in a fluid (T07-067).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soak {
    /// [`Fluid::density`].
    pub density: f32,
    /// [`Fluid::damping`].
    pub damping: f32,
    /// The fraction of the ball's volume in the fluid, above 0 and up to 1.
    pub ratio: f32,
}

/// The fluid of `boxes` that a ball of `radius` at `centre` is in, the one with the highest
/// surface if several reach it.
#[must_use]
pub fn ball_in<'a>(
    boxes: impl IntoIterator<Item = (&'a Fluid, Mat4)>,
    centre: Vec3,
    radius: f32,
) -> Option<Soak> {
    if !(radius > 0.0 && radius.is_finite()) {
        return None;
    }
    let low = centre.y - radius;
    // The share of the ball's volume below the height `y`.
    let below = |y: f32| {
        let h = ((y - low) / radius).clamp(0.0, 2.0);
        h * h * (3.0 - h) * 0.25
    };
    boxes
        .into_iter()
        .filter_map(|(fluid, placement)| {
            let column = fluid.column_at(placement, centre)?;
            let ratio = below(column.surface) - below(column.bottom);
            (ratio > 0.0).then_some((
                column.surface,
                Soak {
                    density: column.density,
                    damping: fluid.damping,
                    ratio,
                },
            ))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, soak)| soak)
}

/// What is left of a body's speed after `dt` seconds in a fluid of `damping` ([`Fluid::damping`]).
#[must_use]
pub fn damping_over(damping: f32, dt: f32) -> f32 {
    let lost = damping * dt;
    if lost > 0.0 { (-lost).exp() } else { 1.0 }
}

impl Fluid {
    /// The fluid over `point`, for the entity placed at `placement`: the heights of the box's
    /// top and bottom there, when `point` is over or under the box (between its sides).
    #[must_use]
    pub fn column_at(&self, placement: Mat4, point: Vec3) -> Option<FluidColumn> {
        let to_world = placement;
        let local = to_world.inverse().transform_point3(point);
        let inside = |v: f32, lo: f32, hi: f32| v >= lo.min(hi) && v <= lo.max(hi);
        if !(inside(local.x, self.min.x, self.max.x) && inside(local.z, self.min.z, self.max.z)) {
            return None;
        }
        let at = |y: f32| to_world.transform_point3(Vec3::new(local.x, y, local.z)).y;
        let (a, b) = (at(self.min.y), at(self.max.y));
        Some(FluidColumn {
            surface: a.max(b),
            bottom: a.min(b),
            density: self.density,
        })
    }
}

/// Of `columns` (each fluid over a point), the one a body standing at `feet`, `height` tall, is
/// in: the highest surface among those whose box reaches the body.
#[must_use]
pub fn deepest(
    columns: impl IntoIterator<Item = FluidColumn>,
    feet: f32,
    height: f32,
) -> Option<FluidColumn> {
    columns
        .into_iter()
        .filter(|c| c.surface > feet && c.bottom < feet + height)
        .max_by(|a, b| a.surface.total_cmp(&b.surface))
}

/// The fluid over `feet` among `boxes` (each with its entity's placement) that a body `height` tall standing there is in
/// ([`deepest`]).
#[must_use]
pub fn column_over<'a>(
    boxes: impl IntoIterator<Item = (&'a Fluid, Mat4)>,
    feet: Vec3,
    height: f32,
) -> Option<FluidColumn> {
    deepest(
        boxes
            .into_iter()
            .filter_map(|(fluid, placement)| fluid.column_at(placement, feet)),
        feet.y,
        height,
    )
}

/// Which inhale sound a surfacing plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inhale {
    /// Less than a fifth of the breath used: `InhaleEasy`.
    Easy,
    /// Less than four fifths: `InhaleMedium`.
    Medium,
    /// More: `InhaleHard`.
    Hard,
}

impl Inhale {
    /// For `used`, the fraction of the breath used (0 to 1).
    #[must_use]
    pub fn of(used: f32) -> Self {
        if used < EASY_INHALE {
            Self::Easy
        } else if used < HARD_INHALE {
            Self::Medium
        } else {
            Self::Hard
        }
    }

    /// The sound scheme's event.
    #[must_use]
    pub const fn event(self) -> &'static str {
        match self {
            Self::Easy => "InhaleEasy",
            Self::Medium => "InhaleMedium",
            Self::Hard => "InhaleHard",
        }
    }
}

/// What one step of the breath brought.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BreathEvents {
    /// The body went under: `Diving` starts (looped) and `DiveIn` plays.
    pub dived: bool,
    /// It came up: `Diving` stops, `DiveOut` plays and this inhale.
    pub surfaced: Option<Inhale>,
    /// `UnderWaterBubbles`.
    pub bubbles: bool,
    /// The breath is running out: `Drown`.
    pub warning: bool,
    /// Drowning damage (`DMT_DROWNING`) of this many health points.
    pub drowning: Option<f32>,
}

/// The dive clock of one body (module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Breath {
    /// The fraction of the body in the water at the last step.
    last_ratio: f32,
    /// Seconds since the dive began, while under.
    dived: Option<f32>,
}

impl Breath {
    /// Whether the body is under water now.
    #[must_use]
    pub const fn is_under(&self) -> bool {
        self.dived.is_some()
    }

    /// How full the HUD's air bar is for a breath of `period` seconds (`CAirSimpleHudElement`,
    /// T10-043): `None` above water and for the first half of the breath; then from full down to
    /// empty as drowning starts, and empty from there on.
    #[must_use]
    pub fn air_bar(&self, period: f32) -> Option<f32> {
        let half = period / 2.0;
        let dived = self.dived.filter(|&d| half > 0.0 && d >= half)?;
        Some((1.0 - (dived - half) / half).clamp(0.0, 1.0))
    }

    /// One step of `dt` seconds with `ratio` of the body in the water, for a breath of `period`
    /// seconds and a body of `nominal_health`.
    pub fn step(&mut self, ratio: f32, dt: f32, period: f32, nominal_health: f32) -> BreathEvents {
        let mut out = BreathEvents::default();
        if !(dt.is_finite() && dt >= 0.0) || period < 0.0 {
            return out;
        }
        let ratio = if ratio.is_finite() { ratio } else { 0.0 };
        let used = |e: f32| {
            if period > 0.0 {
                (e / period).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        let was = self.last_ratio;
        self.last_ratio = ratio;
        if was < DIVE_RATIO && ratio > DIVE_RATIO {
            self.dived = Some(0.0);
            out.dived = true;
            return out;
        }
        let Some(before) = self.dived else {
            return out;
        };
        if ratio < DIVE_RATIO {
            self.dived = None;
            out.surfaced = Some(Inhale::of(used(before)));
            return out;
        }
        let now = before + dt;
        self.dived = Some(now);
        let crossed =
            |period: f32, from: f32, to: f32| (to / period).floor() > (from / period).floor();
        out.bubbles = crossed(BUBBLE_PERIOD, before, now);
        out.warning = used(now) > WARNING_FRACTION && crossed(WARNING_PERIOD, before, now);
        if now > period && crossed(DROWNING_PERIOD, (before - period).max(0.0), now - period) {
            let amount = (nominal_health / 10.0).trunc();
            if amount > 0.0 {
                out.drowning = Some(amount);
            }
        }
        out
    }

    /// Out of the water at once (a respawn): no sounds.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
#[path = "fluids_tests.rs"]
mod tests;
