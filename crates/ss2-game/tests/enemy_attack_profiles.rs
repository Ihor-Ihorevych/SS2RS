//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-048 — how many of a real campaign
//! level's own puppets resolve their own melee/shoot attack record from their own `.ep` file
//! (`crate::enemy_attacks` module docs), versus falling back to the old shared profile.

use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::{Vfs, VfsPath};

const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

#[test]
fn branchesters_puppets_resolve_their_own_attacks() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = GameplayWorld::new();
    let report = world.spawn_level(&bytes).unwrap();
    assert_eq!(report.refused, 0);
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
