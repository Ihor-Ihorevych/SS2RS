//! Tests of `crate::camera_shot` (T09-107).

use super::*;
use ss2_format_ans::{Key, RotationTrack, ScalarTrack, TranslationTrack};

fn key<T>(frame: i32, value: T) -> Key<T> {
    Key { frame, value }
}

/// A one-second clip (30 frames, 0..30) with the given tracks.
fn clip(
    translations: Vec<TranslationTrack>,
    rotations: Vec<RotationTrack>,
    scalars: Vec<ScalarTrack>,
) -> Animation {
    Animation {
        name: "Default".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations,
        rotations,
        scalars,
        events: Vec::new(),
    }
}

fn moves(target: &str, from: [f32; 3], to: [f32; 3]) -> TranslationTrack {
    TranslationTrack {
        target: target.into(),
        target_id: 0,
        inverse_bone_length: 0.0,
        keys: vec![key(0, from), key(30, to)],
    }
}

fn turns(target: &str, from: [f32; 4], to: [f32; 4]) -> RotationTrack {
    RotationTrack {
        target: target.into(),
        target_id: 0,
        keys: vec![key(0, from), key(30, to)],
    }
}

fn scalar(target: &str, from: f32, to: f32) -> ScalarTrack {
    ScalarTrack {
        target: target.into(),
        target_id: 0,
        keys: vec![key(0, from), key(30, to)],
    }
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1.0e-3)
}

/// `q` applied to the -Z axis (where a camera looks).
fn forward(q: [f32; 4]) -> [f32; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    // Rotate v = (0, 0, -1): v + w t + u x t with t = 2 (u x v), u = (x, y, z).
    let v = [0.0, 0.0, -1.0];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = [x, y, z];
    let t = cross(u, v);
    let t = [2.0 * t[0], 2.0 * t[1], 2.0 * t[2]];
    let c = cross(u, t);
    [
        v[0] + w * t[0] + c[0],
        v[1] + w * t[1] + c[1],
        v[2] + w * t[2] + c[2],
    ]
}

#[test]
fn an_absolute_path_is_the_world_placement_at_each_moment_and_holds_its_last_frame() {
    let anim = clip(
        vec![moves("Camera", [0.0, 2.0, 0.0], [10.0, 2.0, 0.0])],
        Vec::new(),
        Vec::new(),
    );
    let defaults = CameraDefaults::default();
    assert!(close(
        sample_camera(&anim, 0.0, &defaults).position,
        [0.0, 2.0, 0.0]
    ));
    assert!(close(
        sample_camera(&anim, 0.5, &defaults).position,
        [5.0, 2.0, 0.0]
    ));
    assert!(close(
        sample_camera(&anim, 1.0, &defaults).position,
        [10.0, 2.0, 0.0]
    ));
    // After the end the last frame holds.
    assert!(close(
        sample_camera(&anim, 9.0, &defaults).position,
        [10.0, 2.0, 0.0]
    ));
    // No rotation track: the camera keeps its own rotation.
    assert_eq!(
        sample_camera(&anim, 0.5, &defaults).rotation,
        defaults.placement.rotation
    );
}

#[test]
fn a_relative_path_is_composed_onto_the_cameras_own_placement() {
    // The camera stands at (100, 0, 0) turned a quarter turn about Y; the path moves 4 along -Z.
    let half = std::f32::consts::FRAC_PI_4;
    let rotation = [0.0, half.sin(), 0.0, half.cos()];
    let defaults = CameraDefaults {
        placement: Transform::new(rotation, [100.0, 0.0, 0.0]),
        relative: true,
        ..CameraDefaults::default()
    };
    let anim = clip(
        vec![moves("Camera", [0.0, 0.0, 0.0], [0.0, 0.0, -4.0])],
        Vec::new(),
        Vec::new(),
    );
    let shot = sample_camera(&anim, 1.0, &defaults);
    // A quarter turn about +Y takes -Z to -X: the camera ends 4 to the -X side of its placement.
    assert!(
        close(shot.position, [96.0, 0.0, 0.0]),
        "{:?}",
        shot.position
    );
}

#[test]
fn missing_tracks_fall_back_to_the_cameras_defaults() {
    let defaults = CameraDefaults {
        placement: Transform::from_translation([1.0, 2.0, 3.0]),
        fov: 60.0,
        aspect: 2.0,
        ..CameraDefaults::default()
    };
    let shot = sample_camera(&clip(Vec::new(), Vec::new(), Vec::new()), 0.3, &defaults);
    assert_eq!(shot.position, [1.0, 2.0, 3.0]);
    assert_eq!(shot.fov_degrees, 60.0);
    assert_eq!(shot.aspect, 2.0);
    assert_eq!(shot.fade, 1.0);
}

#[test]
fn the_scalar_channels_give_the_field_of_view_aspect_and_fade() {
    let anim = clip(
        Vec::new(),
        Vec::new(),
        vec![
            scalar("Camera.FOV", 1.0, 0.5),
            scalar("Camera.Aspect", 1.0, 2.0),
            scalar("Camera.Fade", 1.0, 0.0),
        ],
    );
    let shot = sample_camera(&anim, 0.5, &CameraDefaults::default());
    // A factor of 1 to 0.5 is 90 to 45 degrees.
    assert!((shot.fov_degrees - 67.5).abs() < 1.0e-3);
    assert!((shot.aspect - 1.5).abs() < 1.0e-3);
    assert!((shot.fade - 0.5).abs() < 1.0e-3);
    // The field of view is kept inside what the renderer accepts.
    let wild = clip(
        Vec::new(),
        Vec::new(),
        vec![scalar("Camera.FOV", 50.0, 50.0)],
    );
    assert_eq!(
        sample_camera(&wild, 0.0, &CameraDefaults::default()).fov_degrees,
        179.0
    );
}

#[test]
fn a_camera_with_a_target_looks_at_it() {
    let anim = clip(
        vec![
            moves("Camera", [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            moves("Target", [0.0, 0.0, -5.0], [5.0, 0.0, 0.0]),
        ],
        Vec::new(),
        Vec::new(),
    );
    let defaults = CameraDefaults {
        use_target: true,
        ..CameraDefaults::default()
    };
    // At the start the target is straight ahead (-Z), at the end to the +X side.
    assert!(close(
        forward(sample_camera(&anim, 0.0, &defaults).rotation),
        [0.0, 0.0, -1.0]
    ));
    assert!(close(
        forward(sample_camera(&anim, 1.0, &defaults).rotation),
        [1.0, 0.0, 0.0]
    ));
    // Without the flag the track is ignored.
    let plain = CameraDefaults::default();
    assert_eq!(
        sample_camera(&anim, 1.0, &plain).rotation,
        plain.placement.rotation
    );
}

/// A relative camera with the target flag, its path at `from` turned a quarter to the left.
fn turned_to_target(from: [f32; 3], target: Option<[f32; 3]>) -> CameraShot {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let mut translations = vec![moves("Camera", from, from)];
    translations.extend(target.map(|t| moves("Target", t, t)));
    let anim = clip(
        translations,
        vec![turns(
            "Camera",
            [0.0, half, 0.0, half],
            [0.0, half, 0.0, half],
        )],
        Vec::new(),
    );
    let defaults = CameraDefaults {
        use_target: true,
        relative: true,
        ..CameraDefaults::default()
    };
    sample_camera(&anim, 0.0, &defaults)
}

#[test]
fn the_target_turns_the_path_s_rotation() {
    // The target is straight ahead of the track, so only the path's quarter turn (to -X) is left...
    let shot = turned_to_target([0.0; 3], Some([0.0, 0.0, -5.0]));
    assert!(close(forward(shot.rotation), [-1.0, 0.0, 0.0]));
    // ...and a target to the side adds its own quarter to it.
    let shot = turned_to_target([0.0; 3], Some([-5.0, 0.0, 0.0]));
    assert!(close(forward(shot.rotation), [0.0, 0.0, 1.0]));
}

#[test]
fn without_a_target_track_the_camera_turns_to_the_tracks_origin() {
    let shot = turned_to_target([0.0, 0.0, -5.0], None);
    // The origin is behind (+Z), and the path's quarter turn carries that to +X.
    assert!(close(forward(shot.rotation), [1.0, 0.0, 0.0]));
}

#[test]
fn look_at_points_up_and_down_and_refuses_a_zero_distance() {
    assert!(close(
        forward(look_at([0.0; 3], [0.0, 3.0, -3.0]).unwrap()),
        [
            0.0,
            std::f32::consts::FRAC_1_SQRT_2,
            -std::f32::consts::FRAC_1_SQRT_2
        ]
    ));
    assert!(close(
        forward(look_at([0.0; 3], [0.0, -4.0, 0.0]).unwrap()),
        [0.0, -1.0, 0.0]
    ));
    assert_eq!(look_at([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]), None);
    assert_eq!(look_at([0.0; 3], [0.0, 0.0, -0.003]), None);
}

#[test]
fn a_target_nearly_overhead_gives_no_heading() {
    // Past 0.99 of straight up the side the target is on is not looked at.
    let f = forward(look_at([0.0; 3], [1.0, 10.0, 0.0]).unwrap());
    assert!(f[0].abs() < 1.0e-4 && f[2] < 0.0, "{f:?}");
    let f = forward(look_at([0.0; 3], [3.0, 10.0, 0.0]).unwrap());
    assert!(f[0] > 0.2, "{f:?}");
}
