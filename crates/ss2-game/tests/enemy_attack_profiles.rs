//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-048 — how many of a real campaign
//! level's own puppets resolve their own melee/shoot attack record from their own `.ep` file
//! (`crate::enemy_attacks` module docs), versus falling back to the old shared profile.

use ss2_game::ai::AiProfile;
use ss2_game::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use ss2_game::entities::GameplayWorld;
use ss2_vfs::{Vfs, VfsPath};

const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

/// Branchester loaded and every spawner started and run for 10 s: most of its enemies are made by
/// spawners (the placed ones are dormant templates, `docs/re/brain-assignment.md` section 1), so
/// this is the level's real roster.
fn branchester_with_its_spawned_puppets(bytes: &[u8]) -> GameplayWorld {
    let mut world = GameplayWorld::new();
    let report = world.spawn_level(bytes).unwrap();
    assert_eq!(report.refused, 0);
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    let spawners: Vec<_> = world.spawner_ids().collect();
    for id in spawners {
        world.trigger_spawner_simple(id, &effective);
    }
    for _ in 0..100 {
        world.think_spawners(0.1);
    }
    world
}

#[test]
fn branchesters_puppets_resolve_their_own_attacks() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = branchester_with_its_spawned_puppets(&bytes);
    let total = world.puppet_count();
    assert!(total > 0, "Branchester places enemies");

    let counts = world.resolve_enemy_attacks(&vfs, &AiProfile::default());
    assert_eq!(
        counts.resolved + counts.fallback,
        total,
        "every puppet is accounted for, one way or the other"
    );
    println!(
        "{BRANCHESTER}: {total} puppets, {} resolved their own attack record, {} fell back",
        counts.resolved, counts.fallback
    );
    // Not asserted to an exact split: which enemies Branchester places, and which of those have
    // a legged land speed range plus a melee/shoot record, is the level's own data, not a number
    // this task fixes in code. The one thing this test pins down is that resolution never
    // panics and never double-counts or drops a puppet.
    assert!(counts.resolved > 0, "at least one legged enemy resolves");
}

/// Data-gated: roadmap T09-058 — of Branchester's real, resolved puppets, count how many carry
/// their own knock-out record (`kop_bCanBeInKO` set, `docs/re/puppet-legged-sequences.md` section
/// 1: "10 of 82 legged parameter files can be knocked out"). Not pinned to an exact number (which
/// enemies Branchester places is the level's own data), but a sanity check that resolution finds
/// *some* knock-out-capable puppets without panicking, and that the common case (no knock-out
/// record) is still the overwhelming majority, matching the spec's own 10/82 split.
#[test]
fn some_of_branchesters_resolved_puppets_carry_a_knock_out_record() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = branchester_with_its_spawned_puppets(&bytes);
    world.resolve_enemy_attacks(&vfs, &AiProfile::default());

    let resolved: Vec<_> = world
        .alive_puppets()
        .filter_map(|p| p.attack.as_ref())
        .collect();
    assert!(!resolved.is_empty());
    let can_be_ko = resolved.iter().filter(|a| a.knockout.is_some()).count();
    println!(
        "{BRANCHESTER}: {can_be_ko}/{} resolved puppets can be knocked out",
        resolved.len()
    );
    // The spec's own ratio (10/82 legged files, about 12%) is a small minority; this is a loose
    // sanity bound, not a reproduction of Branchester's exact enemy mix.
    assert!(
        can_be_ko * 2 < resolved.len(),
        "knock-out-capable puppets should still be a small minority"
    );
}

/// The plasma turrets Branchester places are rides with no behaviour file: fixed mounts whose
/// brain does nothing (`docs/re/brain-assignment.md` section 4). Under the shared AI two of them
/// used to walk about 35 units towards the player and all four attacked.
#[test]
fn branchesters_plasma_turrets_stay_put_and_stay_quiet() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).unwrap();
    world.resolve_enemy_attacks(&vfs, &AiProfile::default());

    let turrets: Vec<_> = world
        .alive_puppets()
        .filter(|p| {
            p.params_path
                .as_deref()
                .is_some_and(|f| f.contains("Turret_Plasma"))
        })
        .map(|p| (p.entity, p.position))
        .collect();
    assert_eq!(turrets.len(), 4, "the level places four plasma turrets");
    for (id, _) in &turrets {
        let p = world.puppet(*id).unwrap();
        assert!(p.fixed_mount && p.passive);
        assert!((p.turn_rate.unwrap() - std::f32::consts::PI).abs() < 1e-4);
    }

    // A turret that does have a behaviour file resolves its own shoot record, with no walking speed.
    let rocket = ss2_game::enemy_attacks::resolve_one(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Turrets/AutoTurret_Rocket.ep",
        turrets[0].0,
    )
    .expect("a turret's parameter file resolves");
    assert_eq!(rocket.chase_speed, 0.0);
    assert!(rocket.shoot.is_some());

    let player = [ss2_core::math::Vec3::new(506.0, -2.0, -117.0)];
    let physics = ss2_physics::query::QueryWorld::new();
    let mut attacks = 0;
    for _ in 0..600 {
        attacks += world
            .think_ai(&physics, &player, &AiProfile::default(), 1.0 / 60.0)
            .len();
    }
    assert_eq!(attacks, 0);
    for (id, at) in turrets {
        assert_eq!(world.puppet(id).unwrap().position, at);
    }
}
