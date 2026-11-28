//! Data-gated: loads the four player weapons' own projectiles from the real install
//! (`ss2_testkit::require_game_data!()`, skips cleanly without `SS2_DATA_DIR`) and checks them
//! against `docs/re/projectile-launch.md` section 5's and
//! `docs/re/weapon-runtime-behaviour.md` section 9's own worked numbers.

use super::*;
use crate::projectile::DamageType;

/// Weapon indices of the roadmap line's four weapons (`crate::weapon_data::WEAPON_STEMS`).
const ROCKET_LAUNCHER: u16 = 6;
const GRENADE_LAUNCHER: u16 = 7;
const PLASMA_RIFLE: u16 = 8;
const CANNON: u16 = 10;

#[test]
fn every_one_of_the_four_weapons_own_projectile_loads_single_player() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    for index in [ROCKET_LAUNCHER, GRENADE_LAUNCHER, PLASMA_RIFLE, CANNON] {
        let class = load_projectile_for_weapon(&vfs, index, false)
            .unwrap_or_else(|e| panic!("weapon {index}: {e}"));
        assert!(
            class.life_time.is_finite() && class.life_time > 0.0,
            "weapon {index}"
        );
        assert!(class.direct_damage.at_zero >= 0.0, "weapon {index}");
        assert!(class.area_damage.at_zero >= 0.0, "weapon {index}");
    }
}

/// `docs/re/projectile-launch.md` section 5 / `docs/re/weapon-runtime-behaviour.md` section 9 test
/// vector 4: direct 50, area (splash) 80, hot spot 4.0, fall-off 10.0, type `DMT_IMPACT` (8).
#[test]
fn the_rocket_launcher_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, ROCKET_LAUNCHER, false).unwrap();
    assert!((class.direct_damage.at_zero - 50.0).abs() < 1e-3);
    assert!((class.area_damage.at_zero - 80.0).abs() < 1e-3);
    assert!((class.damage_hotspot.at_zero - 4.0).abs() < 1e-3);
    assert!((class.damage_falloff.at_zero - 10.0).abs() < 1e-3);
    assert_eq!(class.damage_type, DamageType::Impact);
    assert!(
        (class.flying_speed - 60.0).abs() < 1e-3,
        "{}",
        class.flying_speed
    );
}

/// `docs/re/projectile-launch.md` section 5: the grenade's file carries direct 35, area 100, hot
/// spot 4.0, fall-off 8.0, type `DMT_IMPACT` — fire power 0, since the grenade launcher's own
/// launch always passes 0 (`projectile-launch.md` section 1).
#[test]
fn the_grenade_launcher_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, GRENADE_LAUNCHER, false).unwrap();
    assert!((class.direct_damage.at_zero - 35.0).abs() < 1e-3);
    assert!((class.area_damage.at_zero - 100.0).abs() < 1e-3);
    assert!((class.damage_hotspot.at_zero - 4.0).abs() < 1e-3);
    assert!((class.damage_falloff.at_zero - 8.0).abs() < 1e-3);
    assert_eq!(class.damage_type, DamageType::Impact);
    // The grenade bounces instead of exploding on the first touch
    // (docs/re/projectile-classes.md section 5.1).
    assert!(!class.explodes_on_first_touch);
}

/// `docs/re/projectile-launch.md` section 5: the cannon's file scales 600 (power 0) to 700 (power
/// 1), area 100, hot spot 2.0, fall-off 8.0, type `DMT_IMPACT`.
#[test]
fn the_cannon_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, CANNON, false).unwrap();
    assert!((class.direct_damage.at_zero - 600.0).abs() < 1e-3);
    assert!((class.direct_damage.at_one - 700.0).abs() < 1e-3);
    assert!((class.area_damage.at_zero - 100.0).abs() < 1e-3);
    assert!((class.damage_hotspot.at_zero - 2.0).abs() < 1e-3);
    assert!((class.damage_falloff.at_zero - 8.0).abs() < 1e-3);
    assert_eq!(class.damage_type, DamageType::Impact);
}

/// `docs/re/projectile-launch.md` section 5: the plasma rifle's file carries direct 35, area 0,
/// hot spot/fall-off 0/0, type `DMT_PLASMA` (18).
#[test]
fn the_plasma_rifle_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, PLASMA_RIFLE, false).unwrap();
    assert!((class.direct_damage.at_zero - 35.0).abs() < 1e-3);
    assert_eq!(class.area_damage.at_zero, 0.0);
    assert_eq!(class.damage_type, DamageType::Plasma);
}

/// A loaded class drives a real [`crate::projectile::ProjectileWorld`] flight, exercising the
/// whole chain this module exists for: `.ep` -> [`crate::projectile::ProjectileClass`] ->
/// [`crate::projectile::ProjectileSpawn`] -> [`crate::projectile::ProjectileWorld::step`].
#[test]
fn a_loaded_rocket_flies_and_explodes_in_a_real_world() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, ROCKET_LAUNCHER, false).unwrap();

    use crate::projectile::{ProjectileSpawn, ProjectileWorld, TargetId};
    use ss2_core::math::Vec3;
    use ss2_physics::query::{PhysMaterialId, QueryWorld};
    use ss2_physics::spatial::TriMesh;

    let v = [
        Vec3::new(-100.0, -100.0, -30.0),
        Vec3::new(100.0, -100.0, -30.0),
        Vec3::new(100.0, 100.0, -30.0),
        Vec3::new(-100.0, 100.0, -30.0),
    ];
    let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
    let count = mesh.triangle_count();
    let mut qw = QueryWorld::new();
    qw.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();

    let mut world = ProjectileWorld::new();
    world.spawn(ProjectileSpawn {
        class,
        position: Vec3::ZERO,
        direction: Vec3::new(0.0, 0.0, -1.0),
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(0),
        damage_multiplier: 1.0,
        homing_target: None,
        bounce_factor: 0.0,
        max_bounces: 0,
    });

    let dt = 1.0 / 60.0;
    let mut explosions = Vec::new();
    for _ in 0..600 {
        let e = world.step(dt, &qw, Vec3::ZERO, &[]);
        if !e.is_empty() {
            explosions = e;
            break;
        }
    }
    assert_eq!(
        explosions.len(),
        1,
        "the rocket reaches the wall and explodes"
    );
    assert!((explosions[0].direct_damage - 50.0).abs() < 1e-3);
}
