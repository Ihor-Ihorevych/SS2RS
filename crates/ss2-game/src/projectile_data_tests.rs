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
    // The ball bounces, with its model's own material.
    assert!(!class.explodes_on_first_touch);
    assert!(
        (class.body.friction - 0.648).abs() < 1e-3,
        "{:?}",
        class.body
    );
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

const ZAP_GUN: u16 = 1;
const KLODOVIK_GUN: u16 = 9;
const FLAMER: u16 = 16;

/// T09-015: the zap gun's bolt (`docs/re/weapons.md`: speed 75 unused because the weapon passes a
/// launch velocity, direct damage 14 at power 0 and 80 at power 1, no splash), read as a homing
/// projectile with the seeking numbers of its own file.
#[test]
fn the_zap_gun_s_own_projectile_is_a_homing_bolt() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, ZAP_GUN, false).unwrap();
    assert_eq!(class.direct_damage.at_zero, 14.0);
    assert_eq!(class.direct_damage.at_one, 80.0);
    assert_eq!(class.area_damage, Pair::flat(0.0));
    assert_eq!(class.damage_type, DamageType::Plasma);
    assert!(class.homing && !class.falls_under_gravity);
    assert_eq!(class.life_time, 5.0);
    assert_eq!(class.seek.cone_deg, 10.0);
    assert_eq!(class.seek.max_distance, 75.0);
    assert_eq!(class.seek.frequency, 0.1);
    assert_eq!(class.seek.prediction_ratio, 0.8);
    assert_eq!(class.seeking_angular_velocity_deg, 45.0);
    assert!(!class.add_shooter_velocity);
    assert_eq!(
        load_launch_velocity(&vfs, ZAP_GUN, false).unwrap(),
        (40.0, 25.0)
    );
}

/// T09-015: the Klodovik gun's projectile: direct 600, area 100 with a 8 + 16 hot spot and
/// fall-off, homing in a 45 degree cone out to 60 metres, carries the shooter's velocity.
#[test]
fn the_klodovik_gun_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, KLODOVIK_GUN, false).unwrap();
    assert_eq!(class.direct_damage.at_zero, 600.0);
    assert_eq!(class.area_damage.at_zero, 100.0);
    assert_eq!(class.damage_hotspot.at_zero, 8.0);
    assert_eq!(class.damage_falloff.at_zero, 16.0);
    assert_eq!(class.damage_type, DamageType::Impact);
    assert_eq!(class.flying_speed, 25.0);
    assert_eq!(class.life_time, 6.0);
    assert!(class.homing && class.add_shooter_velocity);
    assert_eq!(class.seek.cone_deg, 45.0);
    assert_eq!(class.seek.max_distance, 60.0);
    assert_eq!(class.seeking_angular_velocity_deg, 75.0);
    assert!(!class.explodes_on_first_touch || class.life_time > 0.0);
    assert_eq!(
        load_launch_velocity(&vfs, KLODOVIK_GUN, false).unwrap(),
        (0.0, 0.0)
    );
}

/// T09-015: the flamer's flame (`docs/re/projectile-launch.md` section 8: one `Flamer.ep` per
/// shot, 30 m/s plus the owner's velocity, direct damage 6, life 1 s, heat damage).
#[test]
fn the_flamer_s_own_projectile_matches_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, FLAMER, false).unwrap();
    assert_eq!(class.direct_damage.at_zero, 6.0);
    assert_eq!(class.area_damage, Pair::flat(0.0));
    assert_eq!(class.damage_type, DamageType::Heat);
    assert_eq!(class.flying_speed, 30.0);
    assert_eq!(class.life_time, 1.0);
    assert!(class.add_shooter_velocity && !class.homing);
}

/// T09-015: the plasma rifle's ray homes too (cone 10 degrees, 40 metres, 40 degrees a second).
#[test]
fn the_plasma_rifle_s_ray_homes_in_a_narrow_cone() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let class = load_projectile_for_weapon(&vfs, PLASMA_RIFLE, false).unwrap();
    assert!(class.homing);
    assert_eq!(class.seek.cone_deg, 10.0);
    assert_eq!(class.seek.max_distance, 40.0);
    assert_eq!(class.seeking_angular_velocity_deg, 40.0);
    assert_eq!(class.seek.frequency, 0.2);
}

/// T09-157: the bombs of the fighters and the helicopter are the only horizontal launches; a rocket
/// is not.
#[test]
fn only_the_bombs_launch_horizontally() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let bomb = VfsPath::new(
        "Content/SeriousSam2/Databases/GenericProjectiles/Common_Projetctiles/Bomb_Helicopter.ep",
    )
    .unwrap();
    assert!(
        load_projectile_class(&vfs, &bomb)
            .unwrap()
            .horizontal_launch
    );
    let rocket = load_projectile_for_weapon(&vfs, ROCKET_LAUNCHER, false).unwrap();
    assert!(!rocket.horizontal_launch);
}

/// T07-067: a falling class knows the density of its body's material, also when it bursts on its
/// first touch: the cannon ball is iron, the launcher's grenade has no material at all.
#[test]
fn a_falling_projectile_knows_its_material_s_density() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    for (index, density) in [
        (CANNON, 7800.0),
        (GRENADE_LAUNCHER, Surface::DEFAULT.density),
    ] {
        let class = load_projectile_for_weapon(&vfs, index, false).unwrap();
        assert!(class.falls_under_gravity, "weapon {index}");
        assert_eq!(class.body.density, density, "weapon {index}");
    }
}

/// T09-814: the flight hulls of the install's own projectiles.
#[test]
fn the_projectiles_fly_as_the_hulls_of_their_models() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let hull = |weapon, power| {
        let class = load_projectile_for_weapon(&vfs, weapon, false).unwrap();
        eprintln!("weapon {weapon}: {:?}", class.shot_down.hull);
        class.shot_down.hull.at(power)
    };
    // Rocket launcher, grenade launcher (a capsule along the flight), plasma, cannon.
    // (The rocket is made 0.75 times as big at fire power 0.)
    assert!((hull(6, 0.0).radius - 0.34).abs() < 0.01);
    let grenade = hull(7, 0.0);
    assert!((grenade.radius - 0.167).abs() < 0.01 && grenade.half_height == 0.0);
    let _ = hull(8, 0.0);
    assert!((hull(10, 0.0).radius - 0.94).abs() < 0.01);
    for stem in ["SpawnCapsule", "SpawnEgg", "SpawnComet"] {
        let path = format!(
            "Content/SeriousSam2/Databases/GenericProjectiles/Spawning_Projectiles/{stem}.ep"
        );
        let class = load_projectile_class(&vfs, &VfsPath::new(&path).unwrap()).unwrap();
        eprintln!("{stem}: {:?}", class.shot_down.hull);
        assert_eq!(class.shot_down.hull.half_height > 0.0, stem != "SpawnComet");
    }
}
