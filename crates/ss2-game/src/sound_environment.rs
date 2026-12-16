//! Sound environments (roadmap T09-426): the boxes of `CEnvSFXEntity` that tell the audio which reverb preset the listener is in.
//!
//! The original gives each such entity a box around its placement (the properties' three edge lengths, half on each side of the centre) and
//! a preset number (`SfxEnvironment`, 0 to 19). Once per update of its sound list it takes the listener's position in each box's own frame,
//! looks at the boxes **smallest volume first** and uses the preset of the first one that holds the listener; in no box the preset is 0,
//! which is no effect. The preset only changes the sound the audio plays (`ss2_audio::reverb_for_environment`); nothing in the simulation
//! reads it. The regions live in the level-flow state, which a save carries (`#[serde(default)]`: an older save has none and the level's
//! spawn fills them).

use ss2_core::math::Vec3;
use ss2_sim::Transform;

/// One `CEnvSFXEntity` as placed.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundEnvironmentBox {
    /// `SfxEnvironment`: 0 is no effect.
    pub preset: u8,
    /// Where the box is and how it is turned.
    pub placement: Transform,
    /// Half the box's edge lengths along its own axes.
    pub half_size: [f32; 3],
}

impl SoundEnvironmentBox {
    /// The box's volume (the order the boxes are tried in).
    #[must_use]
    pub fn volume(&self) -> f32 {
        8.0 * self.half_size[0] * self.half_size[1] * self.half_size[2]
    }

    /// Whether `point` (in the world) is inside the box, its faces included.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        let local = self.placement.inverse().apply([point.x, point.y, point.z]);
        local
            .iter()
            .zip(self.half_size)
            .all(|(c, half)| c.abs() <= half)
    }
}

/// The preset in effect for a listener at `point`: that of the smallest box that holds it (the first placed of equal ones), 0 in none.
#[must_use]
pub fn environment_at(boxes: &[SoundEnvironmentBox], point: Vec3) -> u8 {
    boxes
        .iter()
        .filter(|b| b.contains(point))
        .min_by(|a, b| a.volume().total_cmp(&b.volume()))
        .map_or(0, |b| b.preset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(preset: u8, centre: [f32; 3], half: f32) -> SoundEnvironmentBox {
        SoundEnvironmentBox {
            preset,
            placement: Transform::from_translation(centre),
            half_size: [half; 3],
        }
    }

    #[test]
    fn the_smallest_box_around_the_listener_wins() {
        let boxes = [at(10, [0.0; 3], 50.0), at(3, [0.0; 3], 5.0)];
        assert_eq!(environment_at(&boxes, Vec3::new(1.0, 1.0, 1.0)), 3);
        assert_eq!(environment_at(&boxes, Vec3::new(20.0, 0.0, 0.0)), 10);
        assert_eq!(environment_at(&boxes, Vec3::new(60.0, 0.0, 0.0)), 0);
        assert_eq!(environment_at(&[], Vec3::ZERO), 0);
    }

    #[test]
    fn a_turned_box_is_tested_in_its_own_frame() {
        // Long in x (10 each side), thin in z (1 each side), turned a quarter turn about y: it now reaches 10 along z.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let b = SoundEnvironmentBox {
            preset: 4,
            placement: Transform::new([0.0, s, 0.0, s], [100.0, 0.0, 0.0]),
            half_size: [10.0, 5.0, 1.0],
        };
        assert!(b.contains(Vec3::new(100.5, 0.0, 9.0)));
        assert!(!b.contains(Vec3::new(109.0, 0.0, 0.0)));
        assert!(b.contains(Vec3::new(100.0, 5.0, 0.0)), "a face counts");
    }
}
