//! What a cutscene camera sees at one moment of its animation (roadmap T09-107): the position,
//! rotation, field of view, aspect ratio and fade of `CCameraEntity::EvalFrame`.
//!
//! Read from the game module's `CCameraEntity` (`EvalFrame`, `RenderView`) and
//! `docs/re/mechanism-classes-triggers.md` section 8 (the decompiled tree was consulted, nothing
//! copied). The animation is sampled by `ss2_format_ans` (linear translations, shortest-arc
//! rotations, the last frame held after the end).
//!
//! * The channels are the animation tracks named `Camera` (position and rotation),
//!   `Camera.FOV`, `Camera.Aspect` and `Camera.Fade`; when a track is missing the camera's own
//!   default is used: its placement in the level, the properties' field of view and aspect
//!   (90 degrees and 16:9 in nearly every camera), and a fade of 1 (no fade).
//! * **Relative path** (`SCameraProperties.3`): the sampled placement is composed onto the
//!   camera's own placement (`placement x sampled`); without it the sampled placement is the
//!   world placement.
//! * **Target** (`SCameraProperties.6`, 3 cameras of 76): the path's rotation is turned by the
//!   heading and pitch that look from the `Camera` track's position at the `Target` track's, both
//!   as the tracks give them (before the placement is composed on). Without a `Target` track
//!   (2 of the 3) the target is the origin of the tracks' space. Within [`LOOK_MIN_SQUARED`]
//!   there is no turn; past [`LOOK_VERTICAL`] straight up or down the heading is 0.
//! * **Master** (`SCameraProperties.5`, 0 in all 76 cameras) and the parent's placement and
//!   orientation (`.11`, 0 in all) are not modelled.
//! * The **field of view** is a *factor* times [`FOV_FACTOR_DEGREES`]: `Camera.FOV` is a factor
//!   (the default `en_fDefaultFOVFactor` is 1 in 73 cameras, whose `ep_fDefaultFOV` is 90, and
//!   2/3 and 8/9 in the three whose default is 60 and 80), and `RenderView` multiplies it by a
//!   global constant before building a horizontal-field-of-view frustum clamped to 1..179
//!   degrees. The constant's value is not in the decompiled text (only its address); 90 is the
//!   value those defaults imply. The field of view is horizontal.

use ss2_format_ans::{Animation, LoopMode};
use ss2_sim::Transform;

/// The track name of the camera's own placement.
const CAMERA: &str = "Camera";
/// The track name of the look-at target.
const TARGET: &str = "Target";
/// The scalar tracks.
const FOV: &str = "Camera.FOV";
const ASPECT: &str = "Camera.Aspect";
const FADE: &str = "Camera.Fade";

/// The squared distance to the target up to which a camera does not turn to it.
pub const LOOK_MIN_SQUARED: f32 = 1.0e-5;
/// The vertical part of the direction to the target past which its heading is not taken.
pub const LOOK_VERTICAL: f32 = 0.99;

/// What a field-of-view factor is multiplied by, degrees (module docs: implied by the data).
pub const FOV_FACTOR_DEGREES: f32 = 90.0;

/// The smallest and largest field of view `RenderView` uses, degrees.
pub const FOV_RANGE_DEGREES: (f32, f32) = (1.0, 179.0);

/// A camera's data that does not change while it plays.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CameraDefaults {
    /// The camera's own placement in the world (`en_qvDefault` with its parents).
    pub placement: Transform,
    /// `SCameraProperties.3`: the path is relative to the placement.
    pub relative: bool,
    /// `SCameraProperties.6`: look at the `Target` track.
    pub use_target: bool,
    /// `SCameraProperties.4`: the field of view without a `Camera.FOV` track, degrees (the
    /// factor of that track is this over [`FOV_FACTOR_DEGREES`]).
    pub fov: f32,
    /// `SCameraProperties.7`: the aspect ratio without a `Camera.Aspect` track.
    pub aspect: f32,
}

impl Default for CameraDefaults {
    fn default() -> Self {
        Self {
            placement: Transform::IDENTITY,
            relative: false,
            use_target: false,
            fov: 90.0,
            aspect: 16.0 / 9.0,
        }
    }
}

/// What the camera shows (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraShot {
    /// World position.
    pub position: [f32; 3],
    /// World orientation, a unit quaternion `[x, y, z, w]` (identity looks down -Z, +Y up).
    pub rotation: [f32; 4],
    /// Horizontal field of view, degrees, within [`FOV_RANGE_DEGREES`].
    pub fov_degrees: f32,
    /// Width over height of the picture (bars fill the rest of the screen).
    pub aspect: f32,
    /// 1 shows the picture as it is; below 1 fades to black, above 1 to white
    /// (`RenderView`'s overlay: the alpha is the distance from 1, up to 1).
    pub fade: f32,
}

/// The shot `elapsed` seconds into `anim`.
#[must_use]
pub fn sample_camera(anim: &Animation, elapsed: f32, defaults: &CameraDefaults) -> CameraShot {
    let pose = anim.sample(f64::from(elapsed.max(0.0)), LoopMode::Once);
    let place = |t: Option<[f32; 3]>, r: Option<[f32; 4]>| -> Transform {
        let default = defaults.placement;
        let sampled = Transform::new(
            r.unwrap_or(Transform::IDENTITY.rotation),
            t.unwrap_or(Transform::IDENTITY.translation),
        );
        if defaults.relative {
            default.mul(&sampled)
        } else if t.is_none() && r.is_none() {
            default
        } else {
            Transform::new(
                r.unwrap_or(default.rotation),
                t.unwrap_or(default.translation),
            )
        }
    };
    let translation = anim
        .translation_index(CAMERA)
        .and_then(|i| pose.translations.get(i).copied());
    let mut rotation = anim
        .rotation_index(CAMERA)
        .and_then(|i| pose.rotations.get(i).copied());
    if defaults.use_target {
        // What a missing path track stands for, in the tracks' space.
        let fallback = if defaults.relative {
            Transform::IDENTITY
        } else {
            defaults.placement
        };
        let target = anim
            .translation_index(TARGET)
            .and_then(|i| pose.translations.get(i).copied())
            .unwrap_or_default();
        if let Some(look) = look_at(translation.unwrap_or(fallback.translation), target) {
            let turned = Transform::new(
                rotation.unwrap_or(fallback.rotation),
                Transform::IDENTITY.translation,
            )
            .mul(&Transform::new(look, Transform::IDENTITY.translation));
            rotation = Some(turned.rotation);
        }
    }
    let camera = place(translation, rotation);
    let scalar = |name: &str, default: f32| {
        anim.scalar_index(name)
            .and_then(|i| pose.scalars.get(i).copied())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    CameraShot {
        position: camera.translation,
        rotation: camera.rotation,
        fov_degrees: (scalar(FOV, defaults.fov / FOV_FACTOR_DEGREES) * FOV_FACTOR_DEGREES)
            .clamp(FOV_RANGE_DEGREES.0, FOV_RANGE_DEGREES.1),
        aspect: scalar(ASPECT, defaults.aspect).max(0.01),
        fade: scalar(FADE, 1.0),
    }
}

/// The rotation that looks from `from` at `to` with +Y up (identity looks down -Z), `None` when
/// they are within [`LOOK_MIN_SQUARED`].
#[must_use]
pub fn look_at(from: [f32; 3], to: [f32; 3]) -> Option<[f32; 4]> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let squared = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if !(squared.is_finite() && squared > LOOK_MIN_SQUARED) {
        return None;
    }
    let up = (d[1] / squared.sqrt()).clamp(-1.0, 1.0);
    let yaw = if up.abs() > LOOK_VERTICAL {
        0.0
    } else {
        (-d[0]).atan2(-d[2])
    };
    let pitch = up.asin();
    // yaw about +Y, then pitch about the turned X axis.
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    // q = qy * qx, with qy = (0, sy, 0, cy) and qx = (sp, 0, 0, cp).
    Some([cy * sp, sy * cp, -sy * sp, cy * cp])
}

#[cfg(test)]
#[path = "camera_shot_tests.rs"]
mod tests;
