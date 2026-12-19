//! The beam model on the retail data (data gated): its triangles are stretched to the beam's length, turn with the
//! loop and scroll their texture.

use ss2_game::beam_gun::{BEAM_GUN, load_beam_params};

use super::*;

/// The retail beam model; `None` without game data.
fn retail() -> Option<BeamModel> {
    let dir = ss2_testkit::game_data_dir().ok()?;
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = load_beam_params(&vfs, false).unwrap().model.unwrap();
    assert_eq!(BEAM_GUN, 15);
    Some(BeamModel::load(&vfs, &path).unwrap())
}

fn farthest(draws: &[BeamDraw]) -> f32 {
    draws
        .iter()
        .flat_map(|d| &d.vertices)
        .map(|v| -v.position[2])
        .fold(f32::MIN, f32::max)
}

#[test]
fn the_beam_is_as_long_as_it_is_told() {
    let Some(model) = retail() else { return };
    for length in [5.0, 40.0] {
        let draws = model.draws(Mat4::IDENTITY, length, 0.0);
        assert_eq!(draws.len(), 2, "the orange and the blue surface");
        let far = farthest(&draws);
        assert!(
            (far - length).abs() < 0.05 * length,
            "{far} for a beam of {length}"
        );
        assert!(
            draws
                .iter()
                .all(|d| d.vertices.len() % 3 == 0 && !d.vertices.is_empty())
        );
    }
}

#[test]
fn the_beam_is_placed_where_the_slot_is() {
    let Some(model) = retail() else { return };
    let at = Vec3::new(0.2, -0.1, -0.5);
    let moved = model.draws(Mat4::from_translation(at), 10.0, 0.0);
    let still = model.draws(Mat4::IDENTITY, 10.0, 0.0);
    let (a, b) = (&moved[0].vertices[0], &still[0].vertices[0]);
    for axis in 0..3 {
        assert!((a.position[axis] - b.position[axis] - at[axis]).abs() < 1e-4);
    }
}

#[test]
fn the_loop_turns_the_tube_and_scrolls_its_texture() {
    let Some(model) = retail() else { return };
    let early = model.draws(Mat4::IDENTITY, 10.0, 0.0);
    let later = model.draws(Mat4::IDENTITY, 10.0, 0.05);
    let moved = |a: &[BeamDraw], b: &[BeamDraw], f: fn(&ParticleVertex) -> [f32; 3]| {
        a.iter()
            .zip(b)
            .flat_map(|(a, b)| a.vertices.iter().zip(&b.vertices))
            .any(|(a, b)| f(a).iter().zip(f(b)).any(|(x, y)| (x - y).abs() > 1e-3))
    };
    assert!(moved(&early, &later, |v| v.position), "the tube turns");
    assert!(
        moved(&early, &later, |v| [v.uv[0], v.uv[1], 0.0]),
        "the texture moves"
    );
    // The loop wraps: one pass later it is where it was.
    let again = model.draws(Mat4::IDENTITY, 10.0, 0.22);
    assert!(!moved(&early, &again, |v| v.position));
}
