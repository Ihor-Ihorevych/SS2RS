//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-087 — which enemies of the retail levels
//! explode when they die, and with what numbers (`pdp_*` of their parameter files).
//!
//! Prints the table (run with `--nocapture`): every enemy that explodes with a damage above 0, its
//! damage, hot spot, fall-off and threshold, and the counts of the others.

use std::collections::BTreeSet;

use ss2_game::enemy_attacks::resolve_death;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

#[test]
fn the_enemies_that_explode_when_they_die_and_what_their_explosions_do() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    let mut files: BTreeSet<String> = BTreeSet::new();
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        for (params, _) in world.puppet_kinds() {
            files.insert(params.to_ascii_lowercase());
        }
    }

    let (mut explode, mut hurt, mut visual_only, mut threshold) = (0, 0, 0, 0);
    println!(
        "{:<40} {:>7} {:>8} {:>8} {:>10}",
        "enemy", "damage", "hotspot", "falloff", "threshold"
    );
    for path in &files {
        let Some(d) = resolve_death(&vfs, path) else {
            continue;
        };
        explode += 1;
        threshold += i32::from(d.threshold > 0);
        if d.damage > 0.0 {
            hurt += 1;
            let name = path.rsplit('/').next().unwrap_or(path);
            println!(
                "{name:<40} {:>7.1} {:>8.1} {:>8.1} {:>10}{}",
                d.damage,
                d.hotspot,
                d.falloff,
                d.threshold,
                if d.ignore_bullets {
                    "  (bullets do not count)"
                } else {
                    ""
                }
            );
            assert!(
                d.hotspot <= d.falloff,
                "{name}: hot spot beyond the fall-off"
            );
        } else {
            visual_only += 1;
        }
    }
    println!(
        "\n{} enemy files in the levels: {explode} explode, {hurt} with damage above 0, {visual_only} only visually, {threshold} with a threshold",
        files.len()
    );
    assert!(explode >= 20);
    assert!(hurt >= 1);
    assert!(files.iter().any(|f| f.ends_with("/kamikaze.ep")));
    let kamikaze = files.iter().find(|f| f.ends_with("/kamikaze.ep")).unwrap();
    assert!(resolve_death(&vfs, kamikaze).is_some_and(|d| d.damage > 0.0));
}
