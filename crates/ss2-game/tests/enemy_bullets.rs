//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-112 — every shooting blast of every
//! puppet parameter file that fires bullets, with the numbers the original's shooter would use
//! (count, damage, type, reach, velocity, the barrel clamp and the scatter ring), read from the
//! enemy's own records. Prints the list (run with `--nocapture`).

use std::collections::BTreeSet;

use ss2_game::enemy_attacks::resolve_tables;
use ss2_game::enemy_bullets::{BulletKind, DEFAULT_BULLET_REACH, DEFAULT_BULLET_VELOCITY};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

fn ep_files(vfs: &dyn Vfs, dir: &str, out: &mut BTreeSet<String>) {
    let Ok(entries) = vfs.list(&VfsPath::new(dir).unwrap()) else {
        return;
    };
    for e in entries {
        let path = format!("{dir}/{}", e.name);
        match e.kind {
            EntryKind::Dir => ep_files(vfs, &path, out),
            EntryKind::File if e.name.ends_with(".ep") => {
                out.insert(path);
            }
            EntryKind::File => {}
        }
    }
}

#[test]
fn every_bullet_blast_of_every_enemy_resolves_with_the_records_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut files = BTreeSet::new();
    ep_files(&vfs, "content/seriousSam2/databases/puppets", &mut files);
    assert!(files.len() > 100, "the puppet parameter files were found");

    println!(
        "{:<34} {:<14} {:>5} {:>6} {:>7} {:>7} {:>8} {:>5} {:>5} {:>14}",
        "enemy",
        "blast",
        "count",
        "damage",
        "type",
        "reach",
        "velocity",
        "declH",
        "declP",
        "scatter D/min/max"
    );
    let (mut blasts, mut physical, mut default_reach) = (0, 0, 0);
    let mut enemies = BTreeSet::new();
    for path in &files {
        let Ok(tables) = resolve_tables(&vfs, path) else {
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        for (process, series) in &tables.series {
            for blast in &series.blasts {
                let Some(shot) = blast.bullets else { continue };
                blasts += 1;
                enemies.insert(name.to_string());
                physical += usize::from(shot.kind == BulletKind::Physical);
                default_reach += usize::from(shot.reach == DEFAULT_BULLET_REACH);
                println!(
                    "{name:<34} {:<14} {:>5} {:>6} {:>7} {:>7} {:>8} {:>5} {:>5} {:>6}/{}/{}",
                    format!("{process}:{}", blast.id),
                    shot.count,
                    shot.damage,
                    format!("{:?}", shot.kind)
                        .chars()
                        .take(7)
                        .collect::<String>(),
                    shot.reach,
                    shot.velocity,
                    blast.aim.decline_heading,
                    blast.aim.decline_pitch,
                    blast.aim.scatter.distance,
                    blast.aim.scatter.min,
                    blast.aim.scatter.max,
                );
                assert!(shot.count > 0 && shot.count <= 6, "{name}: count");
                assert!(shot.damage > 0.0, "{name}: damage");
                assert!(shot.reach > 0.0, "{name}: reach");
                assert!(shot.velocity > 0.0, "{name}: velocity");
                assert_eq!(
                    blast.projectile, None,
                    "{name}: never both (spec invariant 1)"
                );
                assert_eq!(
                    shot.velocity, DEFAULT_BULLET_VELOCITY,
                    "{name}: velocity is -1"
                );
            }
        }
    }
    println!(
        "\n{blasts} blasts with bullets in {} files, {physical} physical, {default_reach} on the default reach",
        enemies.len()
    );
    assert_eq!(
        blasts, 22,
        "puppet-attacks.md section 1: 22 blasts with bullets"
    );
    assert_eq!(physical, 1, "only the helicopter's bullets are physical");
}
