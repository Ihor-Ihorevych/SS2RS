//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T04-013 — the particle effect entities of the retail levels name
//! a `.pfx` file the effect reader takes (`GameplayWorld::particle_effects`), and so do the spawners' spawn effects
//! (`GameplayWorld::spawn_effect_particle_files`). Prints the counts with `--nocapture`.

use std::collections::BTreeSet;

use ss2_game::entities::GameplayWorld;
use ss2_vfs::levels::discover_levels;
use ss2_vfs::{Vfs, VfsPath};

#[test]
fn the_effect_entities_of_the_levels_name_readable_effect_files() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut levels, mut entities, mut auto) = (0usize, 0usize, 0usize);
    let mut files = BTreeSet::new();
    let mut spawn_files = BTreeSet::new();
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        levels += 1;
        world.resolve_spawn_effects(&vfs);
        for f in world.spawn_effect_particle_files() {
            spawn_files.insert(f.to_ascii_lowercase());
        }
        for s in world.particle_effects() {
            entities += 1;
            auto += usize::from(s.auto_start);
            files.insert(s.effect.to_ascii_lowercase());
            assert!(world.effect_state(s.entity).is_some());
        }
    }
    let mut unreadable = Vec::new();
    for f in files.iter().chain(&spawn_files) {
        let ok = VfsPath::new(f)
            .ok()
            .and_then(|p| vfs.read(&p).ok())
            .is_some_and(|b| ss2_format_fx::pfx::Effect::from_bytes(&b).is_ok());
        if !ok {
            unreadable.push(f.clone());
        }
    }
    println!(
        "{levels} levels: {entities} effect entities name a .pfx ({auto} auto-start), {} distinct files; spawn effects name {} files {:?}; {} unreadable {:?}",
        files.len(),
        spawn_files.len(),
        spawn_files,
        unreadable.len(),
        unreadable.iter().take(5).collect::<Vec<_>>()
    );
    assert!(entities > 2000, "{entities}");
    assert!(unreadable.is_empty());
    assert!(spawn_files.len() >= 5, "{spawn_files:?}");
}
