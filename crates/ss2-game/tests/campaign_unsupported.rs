//! Data-gated (skips without `SS2_DATA_DIR`): the script commands the runtime could not perform
//! over the whole retail campaign (roadmap T09-046; the number T09-080 reports as "run-time
//! unsupported"). Every level is spawned, its scripts booted and run for 60 s of script time with
//! the player far away; the commands no handler took are summed by name. Run with `--nocapture`.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const FAR: Vec3 = Vec3::new(1.0e6, 1.0e6, 1.0e6);

#[test]
fn the_campaigns_run_time_unsupported_script_commands() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0;
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        world.resolve_macro_files(&vfs);
        world.sync_player(0, FAR, true, 100.0);
        for _ in 0..3600 {
            world.think_triggers(1.0 / 60.0, FAR);
        }
        for (name, n) in world.macros().unsupported() {
            *by_name.entry(name.clone()).or_insert(0) += n;
            total += n;
        }
    }
    let tactic: usize = by_name
        .iter()
        .filter(|(k, _)| ["Tactic", "Patrol", "Marker"].iter().any(|w| k.contains(w)))
        .map(|(_, n)| n)
        .sum();
    eprintln!(
        "run-time unsupported script commands over the campaign: {total} ({tactic} of them tactic, patrol or marker commands)"
    );
    let mut sorted: Vec<_> = by_name.iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (name, n) in sorted.iter().take(40) {
        eprintln!("  {n:>5}  {name}");
    }
}
