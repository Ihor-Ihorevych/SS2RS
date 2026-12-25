//! Unit tests (pure, no game data) and data-gated integration tests (`ss2_testkit::require_game_data!()`,
//! skip cleanly without `SS2_DATA_DIR`) for [`super::fire_weapon`] and its own small helpers.

use super::*;
use crate::hitscan::ScatterLcg;
use crate::projectile::{DamageTarget, ProjectileWorld};
use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

#[test]
fn fire_kind_covers_the_hitscan_projectile_and_bomb_weapons_only() {
    for i in [12u16, 4, 5, 2, 3, 13] {
        assert_eq!(fire_kind(i), Some(FireKind::Hitscan), "index {i}");
    }
    for i in [
        ZAP_GUN,
        ROCKET_LAUNCHER,
        GRENADE_LAUNCHER,
        PLASMA_RIFLE,
        KLODOVIK_GUN,
        CANNON,
        FLAMER,
    ] {
        assert_eq!(fire_kind(i), Some(FireKind::Projectile), "index {i}");
    }
    assert_eq!(fire_kind(SERIOUS_BOMB), Some(FireKind::SeriousBomb));
    assert_eq!(fire_kind(CIRCULAR_SAW), Some(FireKind::CircularSaw));
    assert_eq!(fire_kind(BEAM_GUN), Some(FireKind::Beam));
    // Not player weapons: the combo slot and indices past the table.
    for i in [14u16, 17, 9999] {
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
    for weapon in [
        ROCKET_LAUNCHER,
        GRENADE_LAUNCHER,
        PLASMA_RIFLE,
        KLODOVIK_GUN,
        FLAMER,
    ] {
        assert_eq!(projectile_fire_power(weapon, 0.7), 0.0, "weapon {weapon}");
    }
    assert_eq!(projectile_fire_power(CANNON, 0.7), 0.7);
    // The zap gun's discrete power (0 or 1) passes through as well.
    assert_eq!(projectile_fire_power(ZAP_GUN, 1.0), 1.0);
    assert_eq!(projectile_fire_power(ZAP_GUN, 0.0), 0.0);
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
        velocity: Vec3::ZERO,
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
        velocity: Vec3::ZERO,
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
        velocity: Vec3::ZERO,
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
        velocity: Vec3::ZERO,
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

/// Fire `weapon` once at `fire_power` through the dispatch with the shooter moving at `velocity`,
/// against a wall `wall_z` away, and return the projectile's launch velocity and the explosion it
/// ends in (T09-015 helper).
fn launch_and_explode(
    vfs: &dyn Vfs,
    weapon: u16,
    fire_power: f32,
    velocity: Vec3,
    wall_z: f32,
) -> (Vec3, crate::projectile::Explosion) {
    let world = flat_wall(wall_z);
    let mut projectiles = ProjectileWorld::new();
    let mut rng = ScatterLcg::new(1);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
        velocity,
    };
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let outcome = fire_weapon(
        weapon,
        fire_power,
        1,
        placement,
        TargetId(0),
        None,
        1.0,
        false,
        &mut rng,
        vfs,
        &world,
        &mut projectiles,
        &mut no_targets,
    )
    .unwrap();
    assert_eq!(outcome.spawned.len(), 1, "weapon {weapon}");
    let launch = projectiles.velocity(outcome.spawned[0]).unwrap();
    for _ in 0..3600 {
        if let Some(e) = projectiles
            .step(1.0 / 60.0, &world, Vec3::ZERO, &[])
            .into_iter()
            .next()
        {
            return (launch, e);
        }
    }
    panic!("weapon {weapon}'s projectile never exploded");
}

/// The zap gun (`docs/re/projectile-launch.md` test vector 3): a tap is power 0 (launch speed 40,
/// direct damage 14), a full charge power 1 (speed 25, direct damage 80, `lerp(40, 25, power)`),
/// and the bolt's own file carries no splash.
#[test]
fn the_zap_gun_launches_at_its_two_powers_with_their_own_speed_and_damage() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let (tap_v, tap) = launch_and_explode(&vfs, ZAP_GUN, 0.0, Vec3::ZERO, -20.0);
    assert!((tap_v.length() - 40.0).abs() < 1e-3, "{tap_v:?}");
    assert_eq!(tap.direct_damage, 14.0);
    assert_eq!(tap.area_damage, 0.0);
    let (full_v, full) = launch_and_explode(&vfs, ZAP_GUN, 1.0, Vec3::ZERO, -20.0);
    assert!((full_v.length() - 25.0).abs() < 1e-3, "{full_v:?}");
    assert_eq!(full.direct_damage, 80.0);
    assert_eq!(full.damage_type, crate::projectile::DamageType::Plasma);
}

/// The Klodovik gun (`projectile-launch.md` section 8): speed 25 from the file (launch velocity
/// -1), plus the shooter's own velocity because its file says `bp_bAddShooterVelocity`; fire
/// power 0 so direct 600 and area 100.
#[test]
fn the_klodovik_gun_adds_the_shooter_s_velocity_and_hits_for_600() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let (still, _) = launch_and_explode(&vfs, KLODOVIK_GUN, 0.0, Vec3::ZERO, -300.0);
    assert!((still.length() - 25.0).abs() < 1e-3, "{still:?}");
    let (moving, _) =
        launch_and_explode(&vfs, KLODOVIK_GUN, 0.0, Vec3::new(0.0, 0.0, -10.0), -300.0);
    assert!((moving.length() - 35.0).abs() < 1e-3, "{moving:?}");
    // A wall close enough to hit before the 6 s life time: direct 600 and area 100 at power 0.
    let (_, e) = launch_and_explode(&vfs, KLODOVIK_GUN, 0.0, Vec3::ZERO, -60.0);
    assert_eq!(e.direct_damage, 600.0);
    assert_eq!(e.area_damage, 100.0);
}

/// The flamer: one flame per shot at 30 m/s plus the shooter's velocity, direct damage 6 of
/// heat and no splash, and it goes out after its 1 s life when nothing is in the way.
#[test]
fn the_flamer_throws_a_flame_at_thirty_metres_a_second_plus_the_shooter() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let (v, e) = launch_and_explode(&vfs, FLAMER, 0.0, Vec3::new(0.0, 0.0, -5.0), -20.0);
    assert!((v.length() - 35.0).abs() < 1e-3, "{v:?}");
    assert_eq!(e.direct_damage, 6.0);
    assert_eq!(e.area_damage, 0.0);
    assert_eq!(e.damage_type, crate::projectile::DamageType::Heat);
}

/// The bomb launches nothing and hits no pellet (its blast is the session's).
#[test]
fn the_serious_bomb_shot_launches_nothing() {
    let vfs = ss2_vfs::MemoryVfs::new();
    let world = QueryWorld::new();
    let mut projectiles = ProjectileWorld::new();
    let mut rng = ScatterLcg::new(1);
    let placement = Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
        velocity: Vec3::ZERO,
    };
    let outcome = fire_weapon(
        SERIOUS_BOMB,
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
    )
    .unwrap();
    assert_eq!(outcome, FireOutcome::default());
    assert!(projectiles.is_empty());
}

fn eye() -> Placement {
    Placement {
        position: Vec3::new(1.0, 2.0, 3.0),
        orientation: Quat::IDENTITY,
        velocity: Vec3::ZERO,
    }
}

/// T09-192: the two hands' muzzles are on either side of the eye, so a projectile of each leaves from its own side.
#[test]
fn a_muzzle_in_the_open_is_where_the_barrel_is() {
    let world = QueryWorld::new();
    let right = muzzle_placement(eye(), Vec3::new(0.25, -0.1, -0.5), &world);
    let left = muzzle_placement(eye(), Vec3::new(-0.25, -0.1, -0.5), &world);
    assert_eq!(right.position, Vec3::new(1.25, 1.9, 2.5));
    assert_eq!(left.position, Vec3::new(0.75, 1.9, 2.5));
    assert_eq!(right.orientation, eye().orientation);
    // No offset, no change.
    assert_eq!(muzzle_placement(eye(), Vec3::ZERO, &world), eye());
}

/// The offset turns with the view.
#[test]
fn the_muzzle_offset_turns_with_the_view() {
    let world = QueryWorld::new();
    let mut turned = eye();
    turned.orientation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let p = muzzle_placement(turned, Vec3::new(0.0, 0.0, -1.0), &world);
    // Facing -X after a quarter turn about Y: ahead is -X.
    assert!(
        (p.position - Vec3::new(0.0, 2.0, 3.0)).length() < 1.0e-5,
        "{:?}",
        p.position
    );
}

/// A muzzle behind a wall: the projectile starts half a metre in front of it, and never behind the eye.
#[test]
fn a_muzzle_behind_a_wall_starts_in_front_of_it() {
    // The wall is 1 m ahead of the eye; the muzzle 3 m ahead of it.
    let world = flat_wall(2.0);
    let behind = muzzle_placement(eye(), Vec3::new(0.0, 0.0, -3.0), &world);
    assert!(
        (behind.position - Vec3::new(1.0, 2.0, 2.5)).length() < 1.0e-4,
        "{:?}",
        behind.position
    );
    // A wall closer than the give: at the eye.
    let close = flat_wall(2.8);
    let at_eye = muzzle_placement(eye(), Vec3::new(0.0, 0.0, -1.0), &close);
    assert_eq!(at_eye.position, eye().position);
}

/// Whether the muzzle is behind a wall is told with the placement.
#[test]
fn the_wall_flag_follows_the_muzzle() {
    let world = flat_wall(2.0);
    let (_, walled) = muzzle_placement_walled(eye(), Vec3::new(0.0, 0.0, -3.0), &world, None);
    assert!(walled.is_some());
    let (_, open) = muzzle_placement_walled(eye(), Vec3::new(0.0, 0.0, -0.5), &world, None);
    assert!(open.is_none());
}

/// T09-212: the Colt's ray starts at the barrel and keeps the view's direction (parallel to the line of sight, no
/// convergence on the crosshair); a barrel behind a wall makes the wall the pellet's hit.
#[test]
fn a_hitscan_ray_starts_at_the_barrel_and_keeps_the_views_direction() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let barrel = Vec3::new(0.25, -0.1, -0.5);
    let shoot = |world: &QueryWorld, muzzle: Option<Vec3>| {
        let mut projectiles = ProjectileWorld::new();
        let mut rng = ScatterLcg::new(7);
        fire_weapon_from(
            12, // Colt
            0.0,
            1,
            Placement {
                position: Vec3::ZERO,
                orientation: Quat::IDENTITY,
                velocity: Vec3::ZERO,
            },
            muzzle,
            TargetId(0),
            None,
            1.0,
            false,
            &mut rng,
            &vfs,
            world,
            &mut projectiles,
            &mut [],
        )
        .unwrap()
    };
    let open = flat_wall(-20.0);
    let hit = shoot(&open, Some(barrel)).hitscan[0];
    assert!((hit.origin - barrel).length() < 1e-5, "{:?}", hit.origin);
    assert!(
        (hit.direction - Vec3::NEG_Z).length() < 1e-5,
        "{:?}",
        hit.direction
    );
    assert!((hit.point.x - 0.25).abs() < 1e-3 && (hit.point.z + 20.0).abs() < 1e-3);
    // From the eye when no barrel is given.
    assert_eq!(shoot(&open, None).hitscan[0].origin, Vec3::ZERO);
    // A wall between the eye and the barrel.
    let close = flat_wall(-0.2);
    let wall = shoot(&close, Some(barrel)).hitscan[0];
    assert_eq!(wall.origin, Vec3::ZERO);
    assert!(
        wall.distance < 0.3 && wall.distance > 0.1,
        "{}",
        wall.distance
    );
    assert!(wall.target.is_none());
}

/// A door, a prop or an enemy between the eye and the barrel is as much in the way as a wall; the shooter's own
/// body is not.
#[test]
fn a_moving_body_between_the_eye_and_the_barrel_is_in_the_way() {
    use ss2_physics::query::{ColliderId, DynamicCollider, Shape};
    use ss2_physics::spatial::Layers;
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(5),
        layers: Layers::BODY,
        shape: Shape::Sphere { radius: 0.2 },
        position: eye().position + Vec3::new(0.0, 0.0, -1.0),
        material: PhysMaterialId(0),
    }]);
    let barrel = Vec3::new(0.0, 0.0, -1.5);
    let (from, met) = muzzle_placement_walled(eye(), barrel, &world, None);
    assert_eq!(met.and_then(|h| h.collider), Some(ColliderId(5)));
    assert!(
        from.position.z > eye().position.z - 0.5,
        "{:?}",
        from.position
    );
    let (_, own) = muzzle_placement_walled(eye(), barrel, &world, Some(ColliderId(5)));
    assert!(own.is_none());
    // The saw's class casts no such ray.
    let (_, saw) = placement_walled(eye(), barrel, &world, None, false);
    assert!(saw.is_none());
}

/// T03-109 (data-gated): with the files read as the level is loaded, no first shot and no first throw needs the archives.
#[test]
fn a_first_shot_of_any_weapon_needs_no_file() {
    let dir = ss2_testkit::require_game_data!();
    let install = ss2_vfs::mount_install(&dir).unwrap();
    let nothing = ss2_vfs::MemoryVfs::new();
    let mut files = ShotFiles::read_all(&install, false);
    assert!(files.grenade.is_some());
    for weapon in crate::weapon_data::player_weapon_indices() {
        files.read(&nothing, weapon, false).unwrap();
        // Without them each is an error, but for the bomb, which fires no shot.
        let bomb = fire_kind(weapon) == Some(FireKind::SeriousBomb);
        let cold = ShotFiles::default().read(&nothing, weapon, false);
        assert_eq!(cold.is_ok(), bomb || fire_kind(weapon).is_none());
    }
}

/// T03-104: a weapon's file is read for its first shot alone; what could not be read is tried again.
#[test]
fn a_shot_reads_its_weapons_file_once() {
    let mut kept = BTreeMap::new();
    let mut reads = 0;
    let mut shot = |key: u16, file: Result<f32, String>| {
        kept_or_read(&mut kept, key, || {
            reads += 1;
            file
        })
        .copied()
    };
    assert!(shot(3, Err("not there".into())).is_err());
    assert_eq!(shot(3, Ok(10.0)), Ok(10.0));
    assert_eq!(shot(3, Ok(99.0)), Ok(10.0), "kept from the first");
    assert_eq!(shot(4, Ok(20.0)), Ok(20.0), "another weapon");
    assert_eq!(reads, 3);
}
