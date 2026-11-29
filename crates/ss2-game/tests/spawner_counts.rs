//! Data-gated (skips without `SS2_DATA_DIR`): how many spawners (roadmap T09-018,
//! `docs/re/mechanism-classes-spawners.md`) a real campaign level has, and how many puppets/items
//! its own **Simple** procedure actually makes end to end (class registry -> trigger -> think,
//! same path `ss2-app`/`PlaySession` drives). Run with `--nocapture` to see the per-level table.

use ss2_game::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;

#[test]
fn spawners_per_level_and_their_simple_procedure_end_to_end() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the retail install has levels");

    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();

    let mut total_spawners = 0usize;
    let mut total_triggered = 0usize;
    let mut total_spawned = 0usize;
    let mut levels_with_spawners = 0usize;
    let mut levels_checked = 0usize;

    for level in &levels {
        let Ok(wld_bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&wld_bytes).is_err() {
            continue;
        }
        levels_checked += 1;
        let spawners = world.spawner_count();
        total_spawners += spawners;
        if spawners == 0 {
            continue;
        }
        levels_with_spawners += 1;

        let ids: Vec<_> = world.spawner_ids().collect();
        let mut triggered = 0;
        for id in ids {
            if world.trigger_spawner_simple(id, &effective) {
                triggered += 1;
            }
        }
        total_triggered += triggered;

        // Sample 30 sim seconds of every triggered spawner's own Simple procedure — **not**
        // "run to completion": a handful of real "misc"-limited spawners (`en_scltSpawneeCountLimitType`
        // 4, e.g. `2_5_land_of_giants` id 1005, `7_7_mental` id 915, both `dm_cockaleekie`'s own)
        // store a design total in the tens or hundreds of thousands at a fast single delay — a
        // genuine "spawn near-continuously for as long as the level runs" ambient effect, not a
        // bug in this reading (checked directly against the raw record): running one of those to
        // its own `en_ctTotal` would take hours of simulated time for no useful signal here.
        let mut spawned_here = 0;
        for _ in 0..300 {
            spawned_here += world.think_spawners(0.1).len();
            // A sample is enough once it is clearly non-trivial — a handful of "misc" ambient
            // spawners (module comment above) would otherwise spend this whole test minting
            // hundreds of thousands of entities for no further signal.
            if world.running_spawner_count() == 0 || spawned_here > 2000 {
                break;
            }
        }
        total_spawned += spawned_here;
        println!(
            "  {:40} spawners={spawners:4} triggered={triggered:4} spawned={spawned_here:5} \
             still running={}",
            level.id,
            world.running_spawner_count()
        );
    }

    println!(
        "{levels_checked} levels read ({levels_with_spawners} with at least one spawner): \
         {total_spawners} spawners, {total_triggered} triggered, {total_spawned} spawnees made"
    );
    assert!(levels_checked > 0);
    assert!(total_spawners > 0, "the campaign has spawners");
    assert!(levels_with_spawners > 0);
    // `trigger_spawner_simple` refuses a spawner whose (possibly difficulty-scaled) total comes
    // to `0`; the retail data stores `ep_ctTotal`/`en_ctTotal` >= 1 in all 3,783
    // (`mechanism-classes-spawners.md` invariant 3), so this should be everyone — checked loosely
    // (`>=` all but a couple) rather than with a hard equality, since one freak record elsewhere
    // in this same data is already documented as corrupted (`mechanism-classes-spawners.md` test
    // vector 4's own `0xCDCDCDCD` "uninitialised-heap" id).
    assert!(
        total_triggered >= total_spawners.saturating_sub(2),
        "the Simple procedure (this slice's only one) accepts nearly every recognised spawner \
         ({total_triggered} of {total_spawners})"
    );
    assert!(
        total_spawned > 0,
        "at least one level's spawners actually made a spawnee"
    );
}
