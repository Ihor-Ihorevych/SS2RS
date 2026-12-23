//! The level of detail of a model, chosen **by distance, as the original does** (roadmap T04-024b).
//!
//! What the install's meshes carry (`docs/re/bmf.md`): one to four levels of detail in a `.bmf`, each with a *switch
//! distance* in metres (the Kleer: 10, 30, 70 and 150; the tank: 30, 60, 100 and 200). What the engine does with
//! them (read as behaviour, not copied): it takes the distance from the eye to the model's box (its origin for a mesh without a [`crate::model_cull::MeshCull`]), **divides it by the
//! model's largest stretch** (a model stretched to twice its size is judged at half the distance), multiplies it by
//! the view's zoom factor (`tan(horizontal fov / 2)`: a zoomed-in view judges models nearer, so finer) and by its `ren_fLODBias` setting (1 unless the player changed it), and draws the **first
//! level whose switch distance is above that number**; beyond the last switch distance it draws the last level. There
//! is no impostor, no blending between two levels and no hysteresis: a level changes at once. (Past the mesh's cull
//! distance the engine draws nothing and fades the mesh out over its last metres: that is [`crate::model_cull`].)
//!
//! This module is that rule, over plain numbers: [`DistanceLods`] is a model's list of switch distances and
//! [`lod_distance`] is the number it is compared with. It is the **only** model level policy the engine uses; the
//! screen-coverage policy of [`crate::lod`] is a different design the original does not have.
//!
//! The quality setting [`crate::quality::QualitySettings::lod_bias`] is a plain number of "doublings": each +1 judges
//! every model at twice its distance (the original's multiplier is 2 to the bias; 0 is the original's own distances,
//! the Ultra preset's -0.5 keeps finer levels about 40 % farther).

use std::sync::Arc;

use crate::lod::LodError;

/// How many levels a model can have (the level index is a byte).
pub const MAX_LEVELS: usize = 255;

/// The switch distances of one model: level `k` is drawn while the (scaled, see [`lod_distance`]) distance is below
/// `limits()[k]`; the last level is drawn beyond that as well.
///
/// Cheap to clone (the list is shared).
#[derive(Clone, Debug, PartialEq)]
pub struct DistanceLods {
    limits: Arc<[f32]>,
}

impl DistanceLods {
    /// The levels of a model with these switch distances, finest level first.
    ///
    /// # Errors
    /// [`LodError`] for no level, more than [`MAX_LEVELS`], a value that is not finite or is negative, or a list that
    /// goes down (the original's files are ascending).
    pub fn new(limits: Vec<f32>) -> Result<Self, LodError> {
        if limits.is_empty() {
            return Err(LodError("a model has at least one level"));
        }
        if limits.len() > MAX_LEVELS {
            return Err(LodError("too many levels"));
        }
        if !limits.iter().all(|l| l.is_finite() && *l >= 0.0) {
            return Err(LodError(
                "a switch distance must be finite and not negative",
            ));
        }
        if limits.windows(2).any(|w| w[1] < w[0]) {
            return Err(LodError("switch distances must not go down"));
        }
        Ok(Self {
            limits: limits.into(),
        })
    }

    /// The number of levels.
    pub fn levels(&self) -> usize {
        self.limits.len()
    }

    /// The switch distances, finest level first.
    pub fn limits(&self) -> &[f32] {
        &self.limits
    }

    /// The level drawn at `distance` (already scaled by [`lod_distance`]): the first whose switch distance is above
    /// it, else the last. A NaN distance draws the finest level.
    pub fn select(&self, distance: f32) -> u8 {
        if distance.is_nan() {
            return 0;
        }
        let last = self.limits.len() - 1;
        let level = self
            .limits
            .iter()
            .position(|&limit| distance < limit)
            .unwrap_or(last);
        level as u8
    }
}

/// One mesh as a level of a model: which level it is and the model's switch distances. A renderer given this for a
/// mesh draws the mesh only where [`DistanceLods::select`] picks its `level`.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLod {
    /// The model's switch distances.
    pub lods: DistanceLods,
    /// Which level this mesh is: 0 is the finest.
    pub level: u8,
}

impl MeshLod {
    /// The level `level` of a model with `lods`.
    ///
    /// # Errors
    /// [`LodError`] when the model has no such level.
    pub fn new(lods: DistanceLods, level: u8) -> Result<Self, LodError> {
        if usize::from(level) >= lods.levels() {
            return Err(LodError("the model has no such level"));
        }
        Ok(Self { lods, level })
    }

    /// Whether this mesh is drawn at the (scaled) `distance`.
    pub fn is_drawn_at(&self, distance: f32) -> bool {
        self.lods.select(distance) == self.level
    }
}

/// The multiplier on every distance for a quality `lod_bias`: 2 to the bias, so +1 doubles the distances (coarser
/// sooner), -1 halves them. 0 is the original's own.
pub fn distance_factor(lod_bias: f32) -> f32 {
    lod_bias.clamp(-4.0, 4.0).exp2()
}

/// The number a model's switch distances are compared with: `distance` from the eye to the model's origin, times the
/// view's zoom factor `view_scale` (`tan(horizontal fov / 2)`: 1 for a view 90 degrees wide, less when zoomed in; 1
/// for an orthographic one), times the bias's [`distance_factor`], divided by the model's `stretch` (its largest scale factor; a zero or
/// non-finite one counts as 1).
pub fn lod_distance(distance: f32, view_scale: f32, lod_bias: f32, stretch: f32) -> f32 {
    let stretch = if stretch.is_finite() && stretch > 0.0 {
        stretch
    } else {
        1.0
    };
    distance * view_scale * distance_factor(lod_bias) / stretch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kleer() -> DistanceLods {
        DistanceLods::new(vec![10.0, 30.0, 70.0, 150.0]).unwrap()
    }

    #[test]
    fn the_first_level_whose_distance_is_above_is_chosen() {
        let l = kleer();
        assert_eq!(l.levels(), 4);
        assert_eq!(l.select(0.0), 0);
        assert_eq!(l.select(9.99), 0);
        // Exactly on a switch distance is the coarser level (the comparison is "below").
        assert_eq!(l.select(10.0), 1);
        assert_eq!(l.select(29.0), 1);
        assert_eq!(l.select(30.0), 2);
        assert_eq!(l.select(100.0), 3);
        assert_eq!(l.select(150.0), 3);
        // Beyond the last: the last.
        assert_eq!(l.select(10_000.0), 3);
        assert_eq!(l.select(f32::INFINITY), 3);
        assert_eq!(l.select(f32::NAN), 0);
    }

    #[test]
    fn a_single_level_model_is_always_level_zero() {
        let l = DistanceLods::new(vec![1000.0]).unwrap();
        assert_eq!(l.select(0.0), 0);
        assert_eq!(l.select(5000.0), 0);
    }

    #[test]
    fn moving_away_never_gives_a_finer_level() {
        let l = kleer();
        let mut previous = 0;
        for i in 0..40_000 {
            let level = l.select(i as f32 * 0.01);
            assert!(level >= previous, "{i}");
            previous = level;
        }
        assert_eq!(previous, 3);
    }

    #[test]
    fn bad_lists_are_refused() {
        assert!(DistanceLods::new(vec![]).is_err());
        assert!(DistanceLods::new(vec![10.0, 5.0]).is_err());
        assert!(DistanceLods::new(vec![f32::NAN]).is_err());
        assert!(DistanceLods::new(vec![f32::INFINITY]).is_err());
        assert!(DistanceLods::new(vec![-1.0]).is_err());
        assert!(DistanceLods::new(vec![1.0; MAX_LEVELS + 1]).is_err());
        assert!(DistanceLods::new(vec![1.0; MAX_LEVELS]).is_ok());
        // Equal neighbours are allowed (a level that is never chosen is the data's own doing).
        assert!(DistanceLods::new(vec![10.0, 10.0]).is_ok());
    }

    #[test]
    fn a_mesh_is_drawn_only_at_its_own_level() {
        let m = MeshLod::new(kleer(), 1).unwrap();
        assert!(!m.is_drawn_at(5.0));
        assert!(m.is_drawn_at(10.0));
        assert!(m.is_drawn_at(29.0));
        assert!(!m.is_drawn_at(30.0));
        assert!(MeshLod::new(kleer(), 4).is_err());
    }

    #[test]
    fn the_bias_doubles_or_halves_the_distance() {
        assert_eq!(distance_factor(0.0), 1.0);
        assert_eq!(distance_factor(1.0), 2.0);
        assert_eq!(distance_factor(-1.0), 0.5);
        assert!((distance_factor(-0.5) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        // A bias of 2 (the Low preset): the first level lasts a quarter as far.
        let l = kleer();
        assert_eq!(l.select(lod_distance(2.4, 1.0, 2.0, 1.0)), 0);
        assert_eq!(l.select(lod_distance(2.6, 1.0, 2.0, 1.0)), 1);
        // Nonsense does not escape the table.
        assert!(distance_factor(f32::MAX).is_finite());
    }

    #[test]
    fn stretch_and_zoom_scale_the_distance() {
        // A model twice as big is judged at half the distance; a zoomed view (a narrower fov) at a shorter one.
        assert_eq!(lod_distance(20.0, 1.0, 0.0, 2.0), 10.0);
        assert_eq!(lod_distance(20.0, 0.5, 0.0, 1.0), 10.0);
        assert_eq!(lod_distance(20.0, 1.0, 0.0, 0.0), 20.0);
        assert_eq!(lod_distance(20.0, 1.0, 0.0, f32::NAN), 20.0);
    }

    /// The cost of choosing for many things (T04-024b asked for the figure): this is a few float operations each.
    #[test]
    fn choosing_for_ten_thousand_things_is_cheap() {
        let l = kleer();
        let started = std::time::Instant::now();
        let mut counts = [0u32; 4];
        for i in 0..10_000u32 {
            let distance = lod_distance(i as f32 * 0.02, 1.0, 0.0, 1.0);
            counts[usize::from(l.select(distance))] += 1;
        }
        let spent = started.elapsed();
        assert_eq!(counts.iter().sum::<u32>(), 10_000);
        assert!(counts.iter().all(|&c| c > 0));
        // Debug builds included, by a wide margin: the real figure is microseconds.
        assert!(spent < std::time::Duration::from_millis(250), "{spent:?}");
    }
}
