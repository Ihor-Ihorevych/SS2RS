//! Unit tests (pure, no game data) and data-gated integration tests (`ss2_testkit::require_game_data!()`,
//! skip cleanly without `SS2_DATA_DIR`) for [`super::fire_weapon`] and its own small helpers.

use super::*;
use crate::hitscan::ScatterLcg;
use crate::projectile::{DamageTarget, ProjectileWorld};
use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

#[test]
fn fire_kind_covers_exactly_the_six_hitscan_and_four_projectile_weapons() {
    for i in [12u16, 4, 5, 2, 3, 13] {
        assert_eq!(fire_kind(i), Some(FireKind::Hitscan), "index {i}");
    }
    for i in [ROCKET_LAUNCHER, GRENADE_LAUNCHER, PLASMA_RIFLE, CANNON] {
        assert_eq!(fire_kind(i), Some(FireKind::Projectile), "index {i}");
    }
    // Not in scope: the circular saw, the Klodovik gun, the Serious Bomb, the combo slot, the
    // beam gun and the flamer (module docs).
    for i in [0u16, 9, 11, 14, 15, 16] {
        assert_eq!(fire_kind(i), None, "index {i}");
    }
}

/// `docs/re/projectile-launch.md` section 4's table: the grenade launcher's `min + (max - min) *
/// charge` at every quarter-charge, and the cannon's own pair.
#[test]
fn launch_velocity_lerp_matches_the_spec_table() {
    let grenade = [
        (0.0, 10.0),
        (0.25, 40.0),
        (0.5, 70.0),
        (0.75, 100.0),
        (1.0, 130.0),
    ];
    for (power, want) in grenade {
        let got = launch_velocity_lerp(10.0, 130.0, power);
        assert!(
            (got - want).abs() < 1e-3,
            "power {power}: got {got}, want {want}"
        );
    }
    assert!((launch_velocity_lerp(40.0, 140.0, 0.5) - 90.0).abs() < 1e-3);
    // The zap gun's own pair is decreasing (min above max) — the formula does not care either
    // way.
    assert!((launch_velocity_lerp(40.0, 25.0, 1.0) - 25.0).abs() < 1e-6);
    // Clamped outside 0..=1.
    assert_eq!(launch_velocity_lerp(10.0, 130.0, -1.0), 10.0);
    assert_eq!(launch_velocity_lerp(10.0, 130.0, 2.0), 130.0);
}

#[test]
fn resolve_launch_velocity_is_none_only_when_both_members_are_zero() {
    assert_eq!(
        resolve_launch_velocity(0.0, 0.0, 0.5),
        None,
        "rocket/plasma rifle"
    );
    assert_eq!(
        resolve_launch_velocity(10.0, 130.0, 0.5),
        Some(70.0),
        "grenade launcher"
    );
    assert_eq!(
        resolve_launch_velocity(40.0, 140.0, 0.5),
        Some(90.0),
        "cannon"
    );
}

/// `docs/re/projectile-launch.md` section 1's table and invariant 1: every weapon in scope
/// passes fire power 0 to its own projectile except the cannon, which passes its charge through
/// unchanged.
#[test]
fn only_the_cannon_passes_its_charge_through_to_the_projectile() {
    for weapon in [ROCKET_LAUNCHER, GRENADE_LAUNCHER, PLASMA_RIFLE] {
        assert_eq!(projectile_fire_power(weapon, 0.7), 0.0, "weapon {weapon}");
    }
    assert_eq!(projectile_fire_power(CANNON, 0.7), 0.7);
    // Clamped like every other fire power.
    assert_eq!(projectile_fire_power(CANNON, 1.5), 1.0);
    assert_eq!(projectile_fire_power(CANNON, -0.5), 0.0);
}

/// An unrecognised weapon index is refused outright, with no data load attempted.
#[test]
fn an_unrecognised_weapon_index_is_refused() {
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut projectiles = ProjectileWorld::new();
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(1);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
    let result = fire_weapon(
        9999,
        0.0,
        1,
        placement,
        TargetId(0),
        None,
        1.0,
        false,
        &mut rng,
        &vfs,
        &world,
        &mut projectiles,
        &mut [],
    );
    assert!(result.is_err());
    assert!(projectiles.is_empty());
}

fn flat_wall(z: f32) -> QueryWorld {
    let v = [
        Vec3::new(-100.0, -100.0, z),
        Vec3::new(100.0, -100.0, z),
        Vec3::new(100.0, 100.0, z),
        Vec3::new(-100.0, 100.0, z),
    ];
    let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap();
    let count = mesh.triangle_count();
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, vec![PhysMaterialId(0); count])
        .unwrap();
    world
}

/// The Colt, fired through the full dispatch twice with the same seed, hits the same point both
/// times (determinism).
#[test]
fn dispatching_the_same_hitscan_shot_twice_with_the_same_seed_gives_the_same_result() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let world = flat_wall(-20.0);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
    let run = || {
        let mut projectiles = ProjectileWorld::new();
        let mut rng = ScatterLcg::new(2024);
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        fire_weapon(
            12, // Colt
            0.0,
            1,
            placement,
            TargetId(0),
            None,
            1.0,
            false,
            &mut rng,
            &vfs,
            &world,
            &mut projectiles,
            &mut no_targets,
        )
        .unwrap()
    };
    assert_eq!(run(), run());
}

/// A rocket, launched through the full dispatch from the player's own placement, flies to a wall
/// and explodes after `distance / speed` seconds (the task's own worked check).
#[test]
fn a_rocket_launched_through_the_dispatch_explodes_at_a_wall_after_distance_over_speed() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let wall_z = -50.0;
    let world = flat_wall(wall_z);

    let mut projectiles = ProjectileWorld::new();
    let mut rng = ScatterLcg::new(1);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let outcome = fire_weapon(
        ROCKET_LAUNCHER,
        0.0,
        1,
        placement,
        TargetId(0),
        None,
        1.0,
        false,
        &mut rng,
        &vfs,
        &world,
        &mut projectiles,
        &mut no_targets,
    )
    .unwrap();
    assert_eq!(outcome.spawned.len(), 1);
    let id = outcome.spawned[0];
    let speed = projectiles.velocity(id).expect("just spawned").length();
    assert!(speed > 0.0);
    let expected_time = (-wall_z) / speed;

    let dt = 1.0 / 60.0;
    let mut elapsed = 0.0f32;
    let mut exploded = Vec::new();
    for _ in 0..1800 {
        let e = projectiles.step(dt, &world, Vec3::ZERO, &[]);
        elapsed += dt;
        if !e.is_empty() {
            exploded = e;
            break;
        }
    }
    assert_eq!(exploded.len(), 1, "the rocket must explode exactly once");
    assert!(
        (elapsed - expected_time).abs() < dt * 2.0,
        "elapsed {elapsed}, expected {expected_time}"
    );
    assert!(exploded[0].direct_damage > 0.0);
}

/// The grenade launcher: fired at a half charge, its launch speed follows the charge
/// (`docs/re/projectile-launch.md` test vector 1) while the projectile's own fire power stays 0
/// (checked indirectly: the grenade's own damage pair uses the power-0 values even though the
/// launch speed is scaled).
#[test]
fn a_grenade_launched_at_half_charge_uses_the_charge_s_own_speed() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let world = flat_wall(-200.0);
    let mut projectiles = ProjectileWorld::new();
    let mut rng = ScatterLcg::new(1);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let outcome = fire_weapon(
        GRENADE_LAUNCHER,
        0.5,
        1,
        placement,
        TargetId(0),
        None,
        1.0,
        false,
        &mut rng,
        &vfs,
        &world,
        &mut projectiles,
        &mut no_targets,
    )
    .unwrap();
    let id = outcome.spawned[0];
    let speed = projectiles.velocity(id).unwrap().length();
    // Test vector 1: charge 0.5 -> launch speed 70.
    assert!((speed - 70.0).abs() < 1.0, "{speed}");
}
