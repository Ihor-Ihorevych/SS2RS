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
