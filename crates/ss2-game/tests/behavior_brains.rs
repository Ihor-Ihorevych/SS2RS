//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-063 — a real level's puppets run their
//! real `.cb` behaviour, both the ones placed at load and the copies spawners make later (the app
//! resolves once, right after the level loads, before any spawner has run).

use ss2_game::ai::AiProfile;
use ss2_game::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use ss2_game::entities::GameplayWorld;
use ss2_vfs::{Vfs, VfsPath};

const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

#[test]
fn branchesters_placed_and_spawned_puppets_run_their_own_behavior() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).unwrap();
    // As `ss2-app` does: resolve first, spawn later.
    let counts = world.resolve_enemy_attacks(&vfs, &AiProfile::default());
    let placed = world.puppet_count();
    eprintln!("placed {placed}: {counts:?}");
    assert_eq!(counts.behaviors_missing, 0, "every named .cb loads");
    let with_file = world
        .alive_puppets()
        .filter(|p| p.behavior_path.is_some())
        .count();
    assert_eq!(counts.behaviors, with_file);
    assert!(
        world
            .alive_puppets()
            .all(|p| p.behavior_path.is_none() == p.brain.is_none()),
        "a puppet runs a brain exactly when its record names a behaviour"
    );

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
    let total = world.puppet_count();
    let spawned = total - placed;
    let spawned_with_brain = world
        .alive_puppets()
        .filter(|p| p.brain.is_some())
        .count()
        - with_file;
    eprintln!("spawned {spawned}, of which {spawned_with_brain} run a brain");
    assert!(spawned > 0, "Branchester's spawners make enemies");
    assert!(
        spawned_with_brain >= spawned * 9 / 10,
        "the spawners' copies are equipped from the templates' resolution: {spawned_with_brain} of {spawned}"
    );
    assert!(
        world.alive_puppets().all(|p| p.attack.is_some() || p.brain.is_none()),
        "a copy that runs a brain also has its own attack profile"
    );
}
