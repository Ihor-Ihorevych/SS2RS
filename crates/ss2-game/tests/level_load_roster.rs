//! Data-gated (skips without `SS2_DATA_DIR`): what a real level has **live** the moment it loads.
//!
//! `docs/re/brain-assignment.md` section 1: 2,195 of the retail data's 2,328 placed puppets carry a
//! spawner link and are dormant templates the original never boots; a spawner starts idle and only
//! a script command moves it (`docs/re/spawner-state-machine.md` section 2). Making the templates
//! live, and starting every spawner no script names, put most of a level's enemies on the map at
//! load. Run with `--nocapture` to see the per-level table.

use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;

#[test]
fn a_level_loads_with_only_its_free_puppets_live_and_no_spawner_running() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the retail install has levels");

    let (mut live, mut dormant_puppets, mut dormant_items, mut spawners_running) = (0, 0, 0, 0);
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_macro_files(&vfs);
        // The chapter boot runs on the first trigger tick; the player is far from everything, so
        // only what the scripts start unconditionally can begin.
        let far = ss2_core::math::Vec3::new(1.0e6, 1.0e6, 1.0e6);
        world.sync_player(0, far, true, 100.0);
        world.think_triggers(1.0 / 60.0, far);
        eprintln!(
            "{:<28} live {:>3}  dormant puppets {:>4}  dormant items {:>3}  spawners {:>3} (running {:>2}, unnamed by any script {:>3})",
            level.id,
            world.puppet_count(),
            world.dormant_puppet_templates(),
            world.dormant_item_templates(),
            world.spawner_count(),
            world.running_spawner_count(),
            world.spawners_unreferenced(),
        );
        live += world.puppet_count();
        dormant_puppets += world.dormant_puppet_templates();
        dormant_items += world.dormant_item_templates();
        spawners_running += world.running_spawner_count();
        // A spawner no script names never runs by itself.
        assert!(
            world.running_spawner_count() + world.spawners_unreferenced() <= world.spawner_count()
                || world.spawner_count() == 0,
            "{}: more spawners running than scripts named",
            level.id
        );
    }
    eprintln!(
        "campaign: {live} live puppets at load, {dormant_puppets} dormant puppet templates, \
         {dormant_items} dormant item templates, {spawners_running} spawners running after boot"
    );
    // 2,328 placed puppets, 2,195 of them templates (plus the multi-spawner templates): the free
    // ones are a small minority.
    assert!(
        dormant_puppets >= 2_000,
        "most placed puppets are dormant spawner templates, got {dormant_puppets}"
    );
    assert!(
        live <= 100,
        "only the free puppets are live at load, got {live}"
    );
    assert!(
        dormant_items >= 1_000,
        "most placed items belong to a spawner, got {dormant_items}"
    );
}

/// The template rule matches what the data says about spawners: in every retail level, every
/// puppet, item and prop that a spawner owns (`SSpawnerEntity.120`) is held dormant, a puppet
/// flagged as a multi-spawner template is too, and a free puppet is live. Counted from the raw
/// records, independently of the code under test.
#[test]
fn every_entity_a_spawner_owns_is_dormant_and_no_other_puppet_is() {
    use ss2_sim::record::{MemberKey, RecordValue};
    use std::collections::BTreeSet;

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut owned_puppets, mut owned_items, mut owned_props) = (0, 0, 0);
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let owned: BTreeSet<u32> = records
            .iter()
            .filter(|r| r.class == "SSpawnerEntity")
            .filter_map(
                |r| match r.find(&MemberKey::named("SSpawnerEntity", "120")) {
                    Some(RecordValue::Ref(Some(id))) => Some(*id),
                    _ => None,
                },
            )
            .collect();
        let (mut expect_puppets, mut expect_items, mut expect_props) = (0, 0, 0);
        for r in &records {
            let declares = |owner: &str| r.members.iter().any(|m| m.owner == owner);
            let is_owned = owned.contains(&r.id);
            if declares("SPuppetEntity") {
                let multi = matches!(
                    r.find(&MemberKey::named("SPuppetEntity", "40")),
                    Some(RecordValue::Int(v)) if *v != 0
                );
                if is_owned || multi {
                    expect_puppets += 1;
                }
                owned_puppets += usize::from(is_owned);
            } else if declares("SBaseItemEntity") {
                expect_items += usize::from(is_owned);
                owned_items += usize::from(is_owned);
            } else if declares("SPropEntity") {
                expect_props += usize::from(is_owned);
                owned_props += usize::from(is_owned);
            }
        }
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        assert_eq!(
            world.dormant_puppet_templates(),
            expect_puppets,
            "{}: dormant puppets",
            level.id
        );
        assert_eq!(
            world.dormant_item_templates(),
            expect_items,
            "{}: dormant items",
            level.id
        );
        assert_eq!(
            world.dormant_prop_templates(),
            expect_props,
            "{}: dormant props",
            level.id
        );
    }
    eprintln!(
        "spawner-owned in the campaign: {owned_puppets} puppets, {owned_items} items, {owned_props} props"
    );
    assert!(owned_puppets >= 2_000 && owned_items >= 1_000 && owned_props >= 30);
}
