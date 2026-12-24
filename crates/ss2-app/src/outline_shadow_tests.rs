use super::*;

fn medium() -> Style {
    style(ShadowQuality::Medium).unwrap()
}

/// A character two metres tall standing at the origin.
fn person() -> Vec<Vec3> {
    vec![
        Vec3::new(-0.3, 0.0, 0.0),
        Vec3::new(0.3, 1.0, 0.2),
        Vec3::new(0.0, 2.0, 0.0),
    ]
}

const FLOOR: [Vec3; 3] = [
    Vec3::new(-50.0, 0.0, -50.0),
    Vec3::new(0.0, 0.0, 80.0),
    Vec3::new(50.0, 0.0, -50.0),
];

fn laid(view: &View, surfaces: &[[Vec3; 3]], tile: (u32, u32)) -> Vec<ParticleVertex> {
    let mut out = Vec::new();
    project(view, surfaces, [1.0; 3], tile, Vec3::Y, false, &mut out);
    out
}

#[test]
fn the_low_settings_keep_the_disc_and_the_better_ones_have_an_outline() {
    assert_eq!(style(ShadowQuality::Off), None);
    assert_eq!(style(ShadowQuality::Low), None);
    assert!(style(ShadowQuality::High).unwrap().side > medium().side);
}

#[test]
fn the_light_is_leaned_to_the_vertical_by_the_slant() {
    let towards = Vec3::new(0.8, 0.6, 0.0);
    assert!(leaned(towards, 1.0).unwrap().distance(towards) < 1e-5);
    assert!(leaned(towards, 0.0).unwrap().distance(Vec3::Y) < 1e-5);
    let half = leaned(towards, 0.5).unwrap();
    assert!(half.x > 0.0 && half.y > towards.y);
    assert_eq!(leaned(-towards, 0.0), Some(Vec3::NEG_Y), "light from below");
}

#[test]
fn every_bone_is_inside_the_picture() {
    let view = View::new(&person(), Vec3::new(0.6, 0.8, 0.0), &medium()).unwrap();
    for p in person() {
        let clip = view.view_projection().project_point3(p);
        assert!(clip.x.abs() < 1.0 && clip.y.abs() < 1.0, "{clip}");
        assert!((clip.z - 0.5).abs() < 1e-5);
    }
    assert!(View::new(&[Vec3::ZERO], Vec3::Y, &medium()).is_none());
}

#[test]
fn the_shadow_lies_on_the_floor_away_from_the_light_where_the_picture_says() {
    let view = View::new(&person(), Vec3::new(0.6, 0.8, 0.0), &medium()).unwrap();
    let vertices = laid(&view, &[FLOOR], (5, 4));
    assert!(!vertices.is_empty() && vertices.len().is_multiple_of(3));
    let mut middle = 0.0;
    for v in &vertices {
        assert!(
            v.position[1] > 0.0 && v.position[1] < 0.05,
            "just off the floor"
        );
        // Tile 5 of 4 by 4: second column, second row.
        assert!(
            v.uv.iter().all(|c| (0.2499..=0.5001).contains(c)),
            "{:?}",
            v.uv
        );
        // The world point and the picture agree: the light sees both at one place.
        let clip = view
            .view_projection()
            .project_point3(Vec3::from(v.position));
        let u = (clip.x * 0.5 + 0.5) / 4.0 + 0.25;
        let w = (0.5 - clip.y * 0.5) / 4.0 + 0.25;
        assert!((u - v.uv[0]).abs() < 5e-3 && (w - v.uv[1]).abs() < 5e-3);
        middle += v.position[0] / vertices.len() as f32;
    }
    assert!(
        middle < -0.2,
        "the light is at +x, the shadow goes to -x: {middle}"
    );
}

#[test]
fn it_fades_below_the_character_and_ends_at_its_reach() {
    let view = View::new(&person(), Vec3::Y, &medium()).unwrap();
    let at = |y: f32| {
        let floor = FLOOR.map(|p| p + Vec3::Y * y);
        laid(&view, &[floor], (0, 1))
            .first()
            .map_or(0, |v| v.color[0])
    };
    let (standing, jumping, high) = (at(0.0), at(-1.2), at(-10.0));
    assert!(standing > jumping && jumping > 0, "{standing} {jumping}");
    assert_eq!(high, 0);
}

#[test]
fn a_wall_along_the_light_takes_none_and_winding_does_not_matter() {
    let view = View::new(&person(), Vec3::Y, &medium()).unwrap();
    let wall = [
        Vec3::new(0.0, -5.0, -5.0),
        Vec3::new(0.0, 5.0, -5.0),
        Vec3::new(0.0, 0.0, 5.0),
    ];
    assert!(laid(&view, &[wall], (0, 1)).is_empty());
    let turned = [FLOOR[0], FLOOR[2], FLOOR[1]];
    assert_eq!(
        laid(&view, &[FLOOR], (0, 1)).is_empty(),
        laid(&view, &[turned], (0, 1)).is_empty()
    );
}

/// The triangles `surfaces` leaves out would have taken none of the shadow, so the picture is the same to the bit.
#[test]
fn a_triangle_out_of_reach_would_have_taken_no_shadow() {
    let view = View::new(&person(), Vec3::new(0.5, 1.0, 0.2), &medium()).unwrap();
    let mut state = 7u32;
    let mut roll = |span: f32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((state >> 8) as f32 / (1 << 24) as f32 - 0.5) * span
    };
    let all: Vec<[Vec3; 3]> = (0..2000)
        .map(|_| {
            let at = Vec3::new(roll(12.0), roll(12.0), roll(12.0));
            [(); 3].map(|()| at + Vec3::new(roll(3.0), roll(3.0), roll(3.0)))
        })
        .collect();
    let near: Vec<_> = all.iter().copied().filter(|t| view.can_reach(t)).collect();
    assert!(
        !near.is_empty() && near.len() < all.len() / 2,
        "{}",
        near.len()
    );
    let whole = laid(&view, &all, (0, 1));
    assert!(!whole.is_empty());
    assert_eq!(laid(&view, &near, (0, 1)), whole);
}
