//! What a walking body knows of the water it is in (roadmap T07-018): the column of fluid under
//! and over its feet, and how much of its body that column covers.
//!
//! A level's water is a **box of fluid** (`CFluidEntity` and its `CFluidHull`: a box with a
//! density, `docs/re/environment.md` "Water"); the visible surface is a separate model drawn with
//! the water shader. The original reports to a legged puppet, every step, the **fraction of its
//! body inside the fluid** and the fluid's density (`OnFluidTouched`,
//! `docs/re/puppet-legged-diving.md` section 1); everything else (the swim and dive poses,
//! buoyancy, breath) is decided from those two numbers. [`FluidColumn`] is the part of one such
//! box over the body's feet, which is all a body standing upright needs: [`submerged_ratio`]
//! measures the fraction of an upright capsule below the column's surface.
//!
//! Sim-safe: plain arithmetic.

use std::f32::consts::PI;

/// The fluid over one point: the height of its surface and its bottom, and its density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FluidColumn {
    /// The height of the fluid's surface (the top of its box) above that point.
    pub surface: f32,
    /// The height of the bottom of its box.
    pub bottom: f32,
    /// The fluid's density (`CFluidHull.1`: 1000 for every pool and river of the campaign's
    /// first chapter; 500 in the boss arena of the third, 980 once).
    pub density: f32,
}

impl FluidColumn {
    /// The fraction of an upright capsule of `radius`, `height` tall with its lowest point at
    /// `feet`, that is inside this column of fluid: 0 out of it, 1 all under it.
    #[must_use]
    pub fn ratio(&self, feet: f32, radius: f32, height: f32) -> f32 {
        let top = self.surface - feet;
        let bottom = self.bottom - feet;
        (submerged_ratio(top, radius, height) - submerged_ratio(bottom, radius, height))
            .clamp(0.0, 1.0)
    }

    /// The fraction of a body that fills the height from `low` to `low + height` that is inside
    /// this column of fluid (T07-064: a prop, whose volume is taken as spread evenly over its
    /// height): 0 out of it, 1 all under it.
    #[must_use]
    pub fn height_ratio(&self, low: f32, height: f32) -> f32 {
        if !(low.is_finite() && height.is_finite()) || height <= 0.0 {
            return 0.0;
        }
        let wet = self.surface.min(low + height) - self.bottom.max(low);
        (wet / height).clamp(0.0, 1.0)
    }
}

/// The fraction of the volume of an upright capsule (radius `radius`, `height` tall, standing on
/// its lowest point) below a level `depth` above that point: 0 for a `depth` at or under the
/// lowest point, 1 at or over the top. A capsule shorter than its own diameter counts as a sphere
/// of its radius.
#[must_use]
pub fn submerged_ratio(depth: f32, radius: f32, height: f32) -> f32 {
    if !(depth.is_finite() && radius.is_finite() && height.is_finite()) || radius <= 0.0 {
        return 0.0;
    }
    let h = height.max(2.0 * radius);
    let d = depth.clamp(0.0, h);
    let r = radius;
    let cylinder = h - 2.0 * r;
    // A cap of a sphere of radius `r`, `t` high.
    let cap = |t: f32| PI * t * t * (3.0 * r - t) / 3.0;
    let hemisphere = 2.0 / 3.0 * PI * r * r * r;
    let total = PI * r * r * cylinder + 2.0 * hemisphere;
    let lower = cap(d.min(r));
    let middle = PI * r * r * (d - r).clamp(0.0, cylinder);
    let upper = if d > h - r {
        hemisphere - cap((h - d).clamp(0.0, r))
    } else {
        0.0
    };
    ((lower + middle + upper) / total).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ratio_runs_from_nothing_to_all_and_is_a_half_at_the_middle() {
        let (r, h) = (0.5, 2.2);
        assert_eq!(submerged_ratio(-1.0, r, h), 0.0);
        assert_eq!(submerged_ratio(0.0, r, h), 0.0);
        assert!((submerged_ratio(1.1, r, h) - 0.5).abs() < 1e-5);
        assert!((submerged_ratio(2.2, r, h) - 1.0).abs() < 1e-6);
        assert_eq!(submerged_ratio(9.0, r, h), 1.0);
        let mut last = 0.0;
        for i in 0..=220 {
            let v = submerged_ratio(i as f32 * 0.01, r, h);
            assert!(v >= last - 1e-6, "monotonic at {i}");
            last = v;
        }
    }

    #[test]
    fn a_column_counts_only_what_lies_between_its_bottom_and_its_surface() {
        let pool = FluidColumn {
            surface: 1.0,
            bottom: -5.0,
            density: 1000.0,
        };
        // Feet 0.1 m under the surface of a deep pool: a little of the body.
        assert!(pool.ratio(0.9, 0.5, 2.2) < 0.05);
        // Floating with the surface at the middle of the body.
        assert!((pool.ratio(-0.1, 0.5, 2.2) - 0.5).abs() < 1e-5);
        // All under, and all over.
        assert_eq!(pool.ratio(-3.0, 0.5, 2.2), 1.0);
        assert_eq!(pool.ratio(1.5, 0.5, 2.2), 0.0);
        // A body under the bottom of the box is not in it.
        assert_eq!(pool.ratio(-9.0, 0.5, 2.2), 0.0);
    }

    #[test]
    fn a_column_counts_the_height_of_a_body_under_its_surface() {
        let pool = FluidColumn {
            surface: 1.0,
            bottom: -5.0,
            density: 1000.0,
        };
        assert!((pool.height_ratio(0.0, 4.0) - 0.25).abs() < 1e-6);
        assert_eq!(pool.height_ratio(-3.0, 2.0), 1.0);
        assert_eq!(pool.height_ratio(1.5, 1.0), 0.0);
        assert_eq!(pool.height_ratio(-9.0, 2.0), 0.0);
        assert_eq!(pool.height_ratio(0.0, 0.0), 0.0);
    }

    #[test]
    fn nonsense_is_no_water() {
        assert_eq!(submerged_ratio(f32::NAN, 0.5, 2.2), 0.0);
        assert_eq!(submerged_ratio(1.0, 0.0, 2.2), 0.0);
    }
}
