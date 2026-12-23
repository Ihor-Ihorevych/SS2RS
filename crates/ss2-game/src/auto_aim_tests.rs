use ss2_core::math::{Quat, Vec3};

use super::*;

fn candidate(key: u32, point: Vec3, half: f32) -> Candidate<u32> {
    Candidate {
        key,
        point,
        origin: point,
        rotation: Quat::IDENTITY,
        min: Vec3::splat(-half),
        max: Vec3::splat(half),
    }
}

#[test]
fn the_retail_angle_falls_from_five_degrees_to_a_quarter_over_a_hundred_metres() {
    let angle = AutoAimAngle::retail();
    assert!((angle.degrees(0.0) - 5.0).abs() < 1e-5);
    assert!((angle.degrees(10.0) - 4.525).abs() < 1e-4);
    assert!((angle.degrees(100.0) - 0.25).abs() < 1e-5);
    assert!((angle.degrees(500.0) - 0.25).abs() < 1e-5, "held beyond");
}

#[test]
fn a_holder_without_a_graph_is_its_value() {
    let angle = AutoAimAngle {
        value: 3.0,
        graph: None,
    };
    assert_eq!(angle.degrees(0.0), 3.0);
    assert_eq!(angle.degrees(80.0), 3.0);
}

#[test]
fn the_margin_is_the_tangent_of_the_angle_times_the_factor_times_the_distance() {
    let angle = AutoAimAngle::retail();
    // 10 m: 4.525 degrees; Normal (1.0) and Tourist (1.25) and Serious (0.8).
    let at = |factor: f32| angle.margin(10.0, factor);
    assert!((at(1.0) - 4.525_f32.to_radians().tan() * 10.0).abs() < 1e-4);
    assert!((at(1.25) - (4.525_f32 * 1.25).to_radians().tan() * 10.0).abs() < 1e-4);
    assert!(at(0.8) < at(1.0) && at(1.0) < at(1.25));
    // Nothing wider than the tangent can take.
    assert!(angle.margin(10.0, 1000.0).is_finite());
    assert_eq!(angle.margin(0.0, 1.0), 0.0);
}

#[test]
fn every_weapon_but_the_sniper_and_the_bomb_supports_auto_aim() {
    for index in crate::weapon_data::player_weapon_indices() {
        let expected =
            index != crate::sniper_zoom::SNIPER && index != crate::weapon_data::SERIOUS_BOMB_INDEX;
        assert_eq!(weapon_supports(index), expected, "weapon {index}");
    }
    // Either hand is enough.
    assert!(hands_support(Some(crate::sniper_zoom::SNIPER), Some(12)));
    assert!(hands_support(Some(12), None));
    assert!(!hands_support(Some(crate::sniper_zoom::SNIPER), None));
    assert!(!hands_support(None, None));
}

#[test]
fn a_ray_that_misses_by_less_than_the_margin_still_reaches_the_candidate() {
    let angle = AutoAimAngle::retail();
    let from = Vec3::ZERO;
    // A 1 m box 20 m ahead, its middle 1.2 m to the right of the ray: 0.7 m outside its edge.
    let target = candidate(1, Vec3::new(1.2, 0.0, -20.0), 0.5);
    let ahead = Vec3::NEG_Z;
    // Margin at 20 m: tan(4.05 x factor) x 20 = 1.42 m at 1.0.
    assert_eq!(in_reach(&[target], from, ahead, &angle, 1.0).len(), 1);
    // Serious (0.8): tan(3.24 degrees) x 20 = 1.13 m: still within 0.7 m.
    assert_eq!(in_reach(&[target], from, ahead, &angle, 0.8).len(), 1);
    // Further out, 2.6 m to the right (2.1 m outside the edge): only a margin of 2.1 m would do.
    let far = candidate(2, Vec3::new(2.6, 0.0, -20.0), 0.5);
    assert!(in_reach(&[far], from, ahead, &angle, 1.25).is_empty());
    // And a candidate behind the eye is never reached.
    let behind = candidate(3, Vec3::new(0.0, 0.0, 10.0), 0.5);
    assert!(in_reach(&[behind], from, ahead, &angle, 1.25).is_empty());
}

#[test]
fn the_easier_levels_reach_further_than_the_harder_ones() {
    let angle = AutoAimAngle::retail();
    let target = candidate(1, Vec3::new(1.9, 0.0, -20.0), 0.5);
    let reaches = |factor| !in_reach(&[target], Vec3::ZERO, Vec3::NEG_Z, &angle, factor).is_empty();
    assert!(reaches(1.25), "Tourist");
    assert!(!reaches(0.8), "Serious");
}

#[test]
fn the_candidates_come_nearest_first() {
    let angle = AutoAimAngle::retail();
    let near = candidate(1, Vec3::new(0.0, 0.0, -5.0), 0.4);
    let far = candidate(2, Vec3::new(0.0, 0.0, -30.0), 0.4);
    let reached = in_reach(&[far, near], Vec3::ZERO, Vec3::NEG_Z, &angle, 1.0);
    let keys: Vec<u32> = reached.iter().map(|c| c.key).collect();
    assert_eq!(keys, [1, 2]);
}

#[test]
fn the_eye_inside_a_box_reaches_it() {
    let angle = AutoAimAngle::retail();
    let around = candidate(1, Vec3::new(0.0, 0.0, 0.0), 2.0);
    assert_eq!(
        in_reach(&[around], Vec3::ZERO, Vec3::NEG_Z, &angle, 1.0).len(),
        1
    );
}

#[test]
fn a_bent_shot_points_from_its_start_at_the_target_with_no_roll() {
    let from = Vec3::new(1.0, 2.0, 3.0);
    let to = from + Vec3::new(4.0, 3.0, -12.0);
    let q = look_at(from, to, Quat::IDENTITY);
    let forward = q * Vec3::NEG_Z;
    assert!((forward - (to - from).normalize()).length() < 1e-5);
    // No roll: the right-hand axis stays horizontal.
    assert!((q * Vec3::X).y.abs() < 1e-5);
    // Straight up keeps the heading it had.
    let keep = Quat::from_rotation_y(0.7);
    let up = look_at(from, from + Vec3::Y * 5.0, keep);
    assert!((up * Vec3::NEG_Z - Vec3::Y).length() < 1e-5);
    assert!(((up * Vec3::NEG_Z.cross(Vec3::Y)).y).abs() < 1e-5);
    // Nowhere to look: the orientation it had.
    assert_eq!(look_at(from, from, keep), keep);
}

#[test]
fn the_real_install_has_the_retail_curve() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let angle = AutoAimAngle::read(&vfs).unwrap();
    for d in [0.0, 3.0, 10.0, 50.0, 100.0, 400.0] {
        assert!(
            (angle.degrees(d) - AutoAimAngle::retail().degrees(d)).abs() < 1e-4,
            "at {d}"
        );
    }
    // A mod's file that is not there leaves the retail curve.
    let empty = ss2_vfs::MemoryVfs::new();
    assert!(AutoAimAngle::read(&empty).is_err());
    assert_eq!(AutoAimAngle::read_or_retail(&empty), AutoAimAngle::retail());
}
