use ss2_core::math::Vec3;
use ss2_game::combat_fx::{BulletTrail, CombatFx};

use super::{Tracers, ribbon};

fn trail(length: f32, moving: bool) -> BulletTrail {
    BulletTrail {
        start: Vec3::ZERO,
        direction: Vec3::NEG_Z,
        length,
        moving,
    }
}

#[test]
fn a_static_trail_is_as_long_as_the_shot_and_fades_from_its_near_end() {
    let t = trail(25.0, false);
    let now = ribbon(&t, 0.0);
    // Three pieces of the texture: 10, 10 and 5 metres.
    assert_eq!(now.len(), 18);
    assert!(now.iter().all(|v| v.color[3] == 255));
    assert!(now.iter().any(|v| (v.position[2] + 25.0).abs() < 1e-4));
    let later = ribbon(&t, 0.15);
    let alpha_at = |z: f32| {
        later
            .iter()
            .find(|v| (v.position[2] - z).abs() < 1e-4)
            .expect("a corner")
            .color[3]
    };
    assert!(alpha_at(0.0) < alpha_at(-25.0));
    assert!(ribbon(&t, 0.25).is_empty());
}

#[test]
fn a_moving_trail_flies_the_shot_s_way_and_then_is_gone() {
    let t = trail(60.0, true);
    let after = ribbon(&t, 1.0);
    assert_eq!(after.len(), 6);
    let zs = after.iter().map(|v| v.position[2]);
    assert!((zs.clone().fold(f32::MIN, f32::max) + 30.0).abs() < 1e-4);
    assert!((zs.fold(f32::MAX, f32::min) + 40.0).abs() < 1e-4);
    assert!(ribbon(&t, 2.0).is_empty());
}

/// T03-104: the level goes back to the chapter's start: no trail is in flight, their textures are still there.
#[test]
fn a_chapter_begun_again_has_no_trails_and_reads_no_texture_again() {
    let mut tracers = Tracers {
        textures: super::TEXTURES
            .map(|t| (t.to_ascii_lowercase(), None))
            .into(),
        ..Tracers::default()
    };
    tracers.take(&[CombatFx::Trail(trail(300.0, false))], 1.0);
    tracers.forget();
    assert!(tracers.triangles(1.1).iter().all(Vec::is_empty));
    assert_eq!(tracers.textures.len(), 2);
}

#[test]
fn trails_are_kept_only_while_they_live() {
    let mut tracers = Tracers::default();
    tracers.take(
        &[
            CombatFx::Trail(trail(300.0, false)),
            CombatFx::Trail(trail(15.0, true)),
        ],
        1.0,
    );
    let [still, flying] = tracers.triangles(1.1);
    assert!(!still.is_empty() && !flying.is_empty());
    let [still, flying] = tracers.triangles(1.4);
    assert!(still.is_empty() && !flying.is_empty());
    let [_, flying] = tracers.triangles(1.6);
    assert!(flying.is_empty());
}
