//! Tests of the blob shadows (T05-100).

use super::*;

/// A person-sized box standing on the origin.
fn person() -> Caster {
    Caster {
        transform: Mat4::IDENTITY,
        bounds: Aabb::new(Vec3::new(-0.4, 0.0, -0.4), Vec3::new(0.4, 1.8, 0.4)),
    }
}

/// A camera 5 units in front of the origin, 1.7 up, looking down -Z.
fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.0, 1.7, 5.0),
        ..Camera::default()
    }
}

const ASPECT: f32 = 16.0 / 9.0;

/// The sun straight above, at a given colour.
fn sun(colour: f32) -> Light {
    Light {
        towards: Vec3::Y,
        colour: [colour; 3],
    }
}

/// A flat floor at height `y`.
fn floor(y: f32) -> impl Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)> {
    move |origin, direction, reach| {
        if direction.y >= -1e-6 {
            return None;
        }
        let t = (y - origin.y) / direction.y;
        (0.0..=reach).contains(&t).then_some((t, Vec3::Y))
    }
}

#[test]
fn a_person_in_the_sun_gets_a_disc_on_the_floor_as_wide_as_the_box() {
    let shadow = blob(&person(), sun(0.8), &floor(0.0), &camera(), ASPECT).unwrap();
    // Straight above, at the box's centre, as wide as its mean width, a little off the floor.
    for c in shadow.corners {
        assert!((c.y - LIFT).abs() < 1e-5, "{c:?}");
    }
    let centre = shadow.corners.iter().copied().sum::<Vec3>() / 4.0;
    assert!(centre.x.abs() < 1e-4 && centre.z.abs() < 1e-4, "{centre:?}");
    let side = (shadow.corners[0] - shadow.corners[1]).length();
    assert!((side - 0.8).abs() < 1e-4, "{side}");
    // The ray started at the box's top (1.8 up): 0.75 of the strength; 0.8 of light: 153 of 255.
    assert_eq!(shadow.colour, [153; 3]);
}

#[test]
fn the_shadow_follows_the_direction_of_the_light() {
    let leaning = Light {
        towards: Vec3::new(1.0, 1.0, 0.0).normalize(),
        colour: [0.8; 3],
    };
    let shadow = blob(&person(), leaning, &floor(0.0), &camera(), ASPECT).unwrap();
    let centre = shadow.corners.iter().copied().sum::<Vec3>() / 4.0;
    // The light is to +X and above: the shadow lies to -X, as far as the ray went down (1.8).
    assert!((centre.x + 1.8).abs() < 1e-3, "{centre:?}");
}

#[test]
fn a_thing_above_the_ground_casts_a_fainter_shadow_and_none_beyond_four_heights() {
    let mut last = 255;
    for lift in [0.0, 1.0, 3.0, 5.0] {
        let mut caster = person();
        caster.transform = Mat4::from_translation(Vec3::Y * lift);
        let shadow = blob(&caster, sun(1.0), &floor(0.0), &camera(), ASPECT).unwrap();
        assert!(
            shadow.colour[0] < last,
            "{lift}: {last} then {:?}",
            shadow.colour
        );
        last = shadow.colour[0];
    }
    let mut caster = person();
    caster.transform = Mat4::from_translation(Vec3::Y * 8.0);
    assert!(blob(&caster, sun(1.0), &floor(0.0), &camera(), ASPECT).is_none());
}

#[test]
fn a_thing_sunk_into_the_ground_fades_towards_the_surface() {
    // Origin 1.0 above a floor, under 0.75 of the 1.8 height: 1.0 / 1.35 of the strength.
    let mut caster = person();
    caster.transform = Mat4::from_translation(Vec3::Y * -0.8);
    let shadow = blob(&caster, sun(1.0), &floor(0.0), &camera(), ASPECT).unwrap();
    assert_eq!(shadow.colour[0], (1.0f32 / 1.35 * 255.0).round() as u8);
}

#[test]
fn a_surface_that_faces_sideways_or_a_dark_place_gets_none() {
    let wall = |_: Vec3, _: Vec3, _: f32| Some((1.0, Vec3::X));
    assert!(blob(&person(), sun(0.8), &wall, &camera(), ASPECT).is_none());
    assert!(blob(&person(), sun(0.0), &floor(0.0), &camera(), ASPECT).is_none());
    // Nothing under it.
    let nothing = |_: Vec3, _: Vec3, _: f32| None;
    assert!(blob(&person(), sun(0.8), &nothing, &camera(), ASPECT).is_none());
}

#[test]
fn a_small_far_thing_has_none_and_one_between_the_two_sizes_a_fading_one() {
    let near = |distance: f32| Camera {
        position: Vec3::new(0.0, 1.7, distance),
        ..Camera::default()
    };
    // Share of the screen's width: 0.5 * 2.13 / (d * tan 30 * 16/9): 0.1 at about 10.4, 0.05 at about 20.7.
    let strong = blob(&person(), sun(1.0), &floor(0.0), &near(5.0), ASPECT).unwrap();
    let fading = blob(&person(), sun(1.0), &floor(0.0), &near(15.0), ASPECT).unwrap();
    assert!(fading.colour[0] > 0 && fading.colour[0] < strong.colour[0]);
    assert!(blob(&person(), sun(1.0), &floor(0.0), &near(25.0), ASPECT).is_none());
    // Behind the camera: nothing.
    assert!(blob(&person(), sun(1.0), &floor(0.0), &near(-5.0), ASPECT).is_none());
}

#[test]
fn the_disc_lies_in_the_plane_of_a_slope() {
    let slope_normal = Vec3::new(0.0, 1.0, 1.0).normalize();
    let ground = move |_: Vec3, _: Vec3, _: f32| Some((1.8, slope_normal));
    let shadow = blob(&person(), sun(1.0), &ground, &camera(), ASPECT).unwrap();
    for pair in [(0, 1), (1, 2), (2, 3), (3, 0)] {
        let edge = shadow.corners[pair.0] - shadow.corners[pair.1];
        assert!(edge.dot(slope_normal).abs() < 1e-4);
    }
}

#[test]
fn the_stretch_of_the_matrix_scales_the_disc() {
    let mut caster = person();
    caster.transform = Mat4::from_scale(Vec3::splat(2.0));
    let shadow = blob(&caster, sun(1.0), &floor(0.0), &camera(), ASPECT).unwrap();
    let side = (shadow.corners[0] - shadow.corners[1]).length();
    assert!((side - 1.6).abs() < 1e-4, "{side}");
}

#[test]
fn a_target_that_blends_in_linear_values_gets_a_stronger_colour() {
    assert_eq!(vertex_byte(0, false), 0);
    assert_eq!(vertex_byte(0, true), 0);
    // Stored values: the colour is doubled by the pass, so half is given.
    assert!((127..=128).contains(&vertex_byte(255, false)));
    assert_eq!(vertex_byte(102, false), 51);
    // Linear: the darkening of half the light is a darker share than 0.5 of the linear value.
    assert!(vertex_byte(128, true) > vertex_byte(128, false) + 30);
    assert!((127..=128).contains(&vertex_byte(255, true)));
}

#[test]
fn the_six_vertices_make_two_triangles_of_the_disc_with_the_colour() {
    let shadow = blob(&person(), sun(0.8), &floor(0.0), &camera(), ASPECT).unwrap();
    let v = vertices(&shadow, false);
    assert_eq!(v[0].position, v[3].position);
    assert_eq!(v[2].position, v[4].position);
    assert_eq!(v[0].uv, [0.0, 0.0]);
    assert_eq!(v[2].uv, [1.0, 1.0]);
    assert!(
        v.iter()
            .all(|p| p.color == v[0].color && (76..=77).contains(&p.color[0]) && p.color[3] == 255)
    );
}

#[test]
fn the_disc_picture_is_full_in_the_middle_and_empty_at_the_rim() {
    let texture = disc_texture();
    texture.validate().unwrap();
    let at = |x: usize, y: usize| texture.mips[0][(y * 64 + x) * 4];
    assert_eq!(at(32, 32), 255);
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(63, 32), 0);
    // Smooth: it falls off between the core and the rim.
    let ramp: Vec<u8> = (32..64).map(|x| at(x, 32)).collect();
    assert!(ramp.windows(2).all(|w| w[0] >= w[1]), "{ramp:?}");
}

/// A floor at height 0 that steps up to `step` where x is above 0.1.
fn kerb(step: f32) -> impl Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)> {
    move |origin, direction, reach| {
        if direction.y >= -1e-6 {
            return None;
        }
        let y = if origin.x > 0.1 { step } else { 0.0 };
        let t = (y - origin.y) / direction.y;
        (0.0..=reach).contains(&t).then_some((t, Vec3::Y))
    }
}

#[test]
fn the_corners_of_a_disc_on_a_kerb_lie_on_the_ground_under_each() {
    let shadow = blob(&person(), sun(0.8), &kerb(0.15), &camera(), ASPECT).unwrap();
    for c in shadow.corners {
        let expected = if c.x > 0.1 { 0.15 } else { 0.0 } + LIFT;
        assert!(
            (c.y - expected).abs() < 1e-4,
            "{c:?} should be at {expected}"
        );
    }
}

#[test]
fn a_corner_over_an_edge_stays_in_the_plane_of_the_disc() {
    // The ground ends at x = 0.1: past it nothing is under the corners.
    let ledge = |origin: Vec3, direction: Vec3, reach: f32| {
        if origin.x > 0.1 {
            return None;
        }
        floor(0.0)(origin, direction, reach)
    };
    let shadow = blob(&person(), sun(0.8), &ledge, &camera(), ASPECT).unwrap();
    for c in shadow.corners {
        assert!((c.y - LIFT).abs() < 1e-4, "{c:?}");
    }
}

#[test]
fn a_corner_under_a_wall_is_not_pulled_onto_it() {
    // A wall faces sideways: its hit has a normal that is far from the disc's.
    let wall = |origin: Vec3, direction: Vec3, reach: f32| {
        if origin.x > 0.1 {
            return Some((0.1, Vec3::X));
        }
        floor(0.0)(origin, direction, reach)
    };
    let shadow = blob(&person(), sun(0.8), &wall, &camera(), ASPECT).unwrap();
    for c in shadow.corners {
        assert!((c.y - LIFT).abs() < 1e-4, "{c:?}");
    }
}
