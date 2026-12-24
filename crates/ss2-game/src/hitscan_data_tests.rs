//! Data-gated: loads the six hitscan weapons from the real install
//! (`ss2_testkit::require_game_data!()`, skips cleanly without `SS2_DATA_DIR`) and checks them
//! against `docs/re/hitscan-shot.md` section 1's own table.

use super::*;
use crate::projectile::DamageType;

const COLT: u16 = 12;
const UZI: u16 = 4;
const MINIGUN: u16 = 5;
const AUTO_SHOTGUN: u16 = 2;
const DOUBLE_SHOTGUN: u16 = 3;
const SNIPER: u16 = 13;

#[test]
fn every_hitscan_weapon_loads_single_player_and_deathmatch() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    for index in [COLT, UZI, MINIGUN, AUTO_SHOTGUN, DOUBLE_SHOTGUN, SNIPER] {
        for deathmatch in [false, true] {
            let class = load_hitscan_for_weapon(&vfs, index, deathmatch)
                .unwrap_or_else(|e| panic!("weapon {index} (dm {deathmatch}): {e}"));
            assert!(class.pellets >= 1, "weapon {index}");
            assert!(class.damage > 0.0, "weapon {index}");
            assert!(class.scatter_distance > 0.0, "weapon {index}");
        }
    }
}

/// `docs/re/hitscan-shot.md` section 1's table: the Colt, single player — 1 pellet, damage 10,
/// `DMT_BULLET` (19), scatter distance 10, both radii 0, range 100.
#[test]
fn the_colt_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, COLT, false).unwrap();
    assert_eq!(sp.pellets, 1);
    assert!((sp.damage - 10.0).abs() < 1e-3);
    assert_eq!(sp.damage_type, DamageType::Bullet);
    assert!((sp.scatter_distance - 10.0).abs() < 1e-3);
    assert_eq!(sp.radius_min, 0.0);
    assert_eq!(sp.radius_max, 0.0);
    assert!((sp.range - 100.0).abs() < 1e-3);
    let dm = load_hitscan_for_weapon(&vfs, COLT, true).unwrap();
    assert!((dm.damage - 15.0).abs() < 1e-3, "{}", dm.damage);
}

/// Section 1: the auto shotgun, single player — 7 pellets, damage 12, `DMT_SLUG` (21), scatter
/// distance 100, radius 0 to 0.5, range 200; deathmatch damage 10, radius max 3.
#[test]
fn the_auto_shotgun_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, AUTO_SHOTGUN, false).unwrap();
    assert_eq!(sp.pellets, 7);
    assert!((sp.damage - 12.0).abs() < 1e-3);
    assert_eq!(sp.damage_type, DamageType::Slug);
    assert!((sp.scatter_distance - 100.0).abs() < 1e-3);
    assert!((sp.radius_max - 0.5).abs() < 1e-3);
    assert!((sp.range - 200.0).abs() < 1e-3);
    assert_eq!(sp.pattern.len(), 7);
    let dm = load_hitscan_for_weapon(&vfs, AUTO_SHOTGUN, true).unwrap();
    assert!((dm.damage - 10.0).abs() < 1e-3, "{}", dm.damage);
    assert!((dm.radius_max - 3.0).abs() < 1e-3, "{}", dm.radius_max);
}

/// Section 1: the double shotgun, single player — 14 pellets, damage 12, scatter radius 0 to 1;
/// deathmatch damage 7, radius max 4.5.
#[test]
fn the_double_shotgun_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, DOUBLE_SHOTGUN, false).unwrap();
    assert_eq!(sp.pellets, 14);
    assert!((sp.damage - 12.0).abs() < 1e-3);
    assert!((sp.radius_max - 1.0).abs() < 1e-3);
    assert_eq!(sp.pattern.len(), 14);
    let dm = load_hitscan_for_weapon(&vfs, DOUBLE_SHOTGUN, true).unwrap();
    assert!((dm.damage - 7.0).abs() < 1e-3, "{}", dm.damage);
    assert!((dm.radius_max - 4.5).abs() < 1e-3, "{}", dm.radius_max);
}

/// Section 1: the Uzi, single player — 1 pellet, damage 10, `DMT_BULLET`, scatter distance 100,
/// radius 0.1 to 2, range 300; deathmatch damage 13, distance 500, radius 0 to 15, range 500.
#[test]
fn the_uzi_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, UZI, false).unwrap();
    assert_eq!(sp.pellets, 1);
    assert!((sp.damage - 10.0).abs() < 1e-3);
    assert!((sp.scatter_distance - 100.0).abs() < 1e-3);
    assert!((sp.radius_min - 0.1).abs() < 1e-3);
    assert!((sp.radius_max - 2.0).abs() < 1e-3);
    assert!((sp.range - 300.0).abs() < 1e-3);
    let dm = load_hitscan_for_weapon(&vfs, UZI, true).unwrap();
    assert!((dm.damage - 13.0).abs() < 1e-3, "{}", dm.damage);
    assert!((dm.scatter_distance - 500.0).abs() < 1e-3);
    assert!((dm.radius_max - 15.0).abs() < 1e-3);
}

/// Section 1: the minigun, single player — 1 pellet, damage 10, scatter distance 200, radius 0
/// to 1, range 300; deathmatch damage 12, radius max 22.5.
#[test]
fn the_minigun_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, MINIGUN, false).unwrap();
    assert_eq!(sp.pellets, 1);
    assert!((sp.damage - 10.0).abs() < 1e-3);
    assert!((sp.scatter_distance - 200.0).abs() < 1e-3);
    assert!((sp.radius_max - 1.0).abs() < 1e-3);
    let dm = load_hitscan_for_weapon(&vfs, MINIGUN, true).unwrap();
    assert!((dm.damage - 12.0).abs() < 1e-3, "{}", dm.damage);
    assert!((dm.radius_max - 22.5).abs() < 1e-3);
}

/// Section 1: the sniper, single player — 1 pellet, damage 75 (the unzoomed value), `DMT_SNIPER_BULLET`
/// (20), scatter distance 10, both radii 0, range 400; deathmatch damage 25, range 1500.
#[test]
fn the_sniper_matches_the_spec_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let sp = load_hitscan_for_weapon(&vfs, SNIPER, false).unwrap();
    assert_eq!(sp.pellets, 1);
    assert!((sp.damage - 75.0).abs() < 1e-3, "{}", sp.damage);
    assert_eq!(sp.damage_type, DamageType::SniperBullet);
    assert_eq!(sp.radius_min, 0.0);
    assert_eq!(sp.radius_max, 0.0);
    assert!((sp.range - 400.0).abs() < 1e-3);
    let dm = load_hitscan_for_weapon(&vfs, SNIPER, true).unwrap();
    assert!((dm.damage - 25.0).abs() < 1e-3, "{}", dm.damage);
    assert!((dm.range - 1500.0).abs() < 1e-3);
}

/// A loaded class drives a real [`crate::hitscan::fire_hitscan`] call, exercising the whole chain
/// this module exists for: `.ep` -> [`crate::hitscan::ScatterClass`] -> cast pellets.
#[test]
fn a_loaded_auto_shotgun_fires_its_own_pellet_count() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_hitscan_for_weapon(&vfs, AUTO_SHOTGUN, false).unwrap();

    use crate::hitscan::{ScatterLcg, fire_hitscan};
    use crate::projectile::{DamageTarget, TargetId};
    use ss2_core::math::{Quat, Vec3};
    use ss2_physics::query::{PhysMaterialId, QueryWorld};
    use ss2_physics::spatial::TriMesh;

    let v = [
        Vec3::new(-50.0, -50.0, -30.0),
        Vec3::new(50.0, -50.0, -30.0),
        Vec3::new(50.0, 50.0, -30.0),
        Vec3::new(-50.0, 50.0, -30.0),
    ];
    let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap();
    let count = mesh.triangle_count();
    let mut qw = QueryWorld::new();
    qw.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();

    let mut rng = ScatterLcg::new(11);
    let mut targets: [&mut dyn DamageTarget; 0] = [];
    let hits = fire_hitscan(
        &class,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng,
        &qw,
        &qw,
        &mut targets,
    );
    assert_eq!(hits.len(), class.pellets as usize);
}

#[test]
fn a_pellet_count_out_of_a_file_is_held_between_zero_and_a_thousand() {
    assert_eq!(pellets_from(8.0), 8);
    assert_eq!(pellets_from(-3.0), 0);
    assert_eq!(pellets_from(f64::NAN), 0);
    assert_eq!(pellets_from(4.0e9), MOST_PELLETS);
    assert_eq!(pellets_from(f64::INFINITY), MOST_PELLETS);
}
