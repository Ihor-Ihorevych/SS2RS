//! Data-gated (skips without `SS2_DATA_DIR`): spawn a whole real campaign level's `.wld` records
//! through the game's own class registry (roadmap T09-001) and report the counts per class
//! family and the classes this slice leaves unknown. Run with `--nocapture` to see the table.

use ss2_game::entities::GameplayWorld;
use ss2_vfs::{Vfs, VfsPath};

const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

#[test]
fn a_whole_campaign_level_spawns_through_the_game_s_own_class_registry() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = GameplayWorld::new();
    let report = world.spawn_level(&bytes).unwrap();

    // The counts themselves are what `asset-export levels` prints (`ss2_game::census`).
    let counts = ss2_game::census::ClassCounts::from(&report);
    println!("{BRANCHESTER}: {} records", counts.records);
    for (class, n) in &counts.per_class {
        let unknown = if counts.unknown.contains_key(class) {
            "  (placeholder: not registered)"
        } else {
            ""
        };
        println!("  {n:6}  {class}{unknown}");
    }
    let known: usize = counts
        .per_class
        .iter()
        .filter(|(c, _)| !counts.unknown.contains_key(*c))
        .map(|(_, n)| n)
        .sum();
    println!(
        "  known: {known} records of {} registered classes; unknown: {} records of {} classes",
        counts.per_class.len() - counts.unknown.len(),
        counts.unknown.values().sum::<usize>(),
        counts.unknown.len()
    );
    println!(
        "  puppets spawned with a damage roster entry: {}",
        world.puppet_count()
    );

    assert_eq!(report.refused, 0);
    assert_eq!(
        known + report.unknown.values().sum::<usize>(),
        report.entities.len()
    );
    assert_eq!(
        report.members_unfit, 0,
        "every bound member has the property's type"
    );

    // The puppet family (`docs/re/wld-entities.md`): every one of the five concrete movement
    // classes this module registers is a puppet with a damage roster entry, none left unknown.
    let puppet_records: usize = [
        "SLeggedCharacterEntity",
        "SAircraftCharacterEntity",
        "STurretCharacterEntity",
        "SRollingBallCharacterEntity",
        "SHovercraftCharacterEntity",
    ]
    .iter()
    .filter_map(|c| report.per_class.get(*c))
    .sum();
    assert!(puppet_records > 0, "the level has placed characters");
    assert_eq!(
        world.puppet_count() + world.dormant_puppet_templates(),
        puppet_records,
        "every placed character of a class this module knows got a damage roster entry, except          the dormant spawner templates (`docs/re/brain-assignment.md` section 1)"
    );

    // The world info and static model families are always present/common and always known.
    assert_eq!(report.per_class.get("CWorldInfoEntity"), Some(&1));
    assert!(
        report
            .per_class
            .get("CStaticModelEntity")
            .is_some_and(|&n| n > 0)
    );
    assert!(
        !report.unknown.contains_key("CWorldInfoEntity")
            && !report.unknown.contains_key("CStaticModelEntity")
    );
}
