//! Data-gated (skips without `SS2_DATA_DIR`), roadmap T09-164: the mover clip events the scripts
//! of `1_6`, `2_4`, `3_3`, `5_4`, `5_6` and `6_3` wait for are in the movers' clips, and playing the clip
//! raises each of them on the mover.

use std::collections::BTreeSet;

use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;

/// The level (a piece of its world file's path) and the events its scripts wait for.
const WAITED: [(&str, &[&str]); 6] = [
    ("1_6_", &["Fuze_End"]),
    ("2_4_", &["Lift_Lowered", "Rised"]),
    ("3_3_", &["SpikesRise"]),
    ("5_4_", &["Fuze_End", "Portal_Zombie_01"]),
    ("5_6_", &["EndRide"]),
    // The elevator of the snow base: the script that plays its sounds waits for its stop.
    ("6_3_", &["ElevatorStop"]),
];

#[test]
fn the_waited_mover_events_are_raised_when_their_clip_plays() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for (level, names) in WAITED {
        let wld = levels
            .iter()
            .map(|l| &l.wld)
            .find(|w| w.as_str().contains(level))
            .unwrap_or_else(|| panic!("no level {level}"));
        let bytes = vfs.read(wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        let sets = ss2_sim::wld_records::mover_anim_sets(&bytes).unwrap();
        let mut world = GameplayWorld::new();
        let report = world.spawn_level(&bytes).unwrap();
        // Every mover clip that carries one of the waited events: (mover, clip, seconds).
        let mut plays = Vec::new();
        let mut found = BTreeSet::new();
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let (Some(id), Some(set)) = (id, sets.get(&record.id)) else {
                continue;
            };
            for clip in &set.animations {
                let carried: Vec<&str> = clip
                    .events
                    .iter()
                    .filter_map(ss2_game::mechanisms::macro_event_name)
                    .filter(|n| names.contains(n))
                    .collect();
                if !carried.is_empty() {
                    found.extend(carried);
                    let secs = ss2_game::mechanisms::mover_clip_seconds(clip, false);
                    plays.push((id, clip.name.clone(), secs));
                }
            }
        }
        for name in names {
            assert!(
                found.contains(name),
                "{level}: no mover clip carries {name}"
            );
        }
        // Play each such clip once (one at a time, from a fresh start) and collect what it raises.
        for (id, clip, secs) in plays {
            world.mover_play_named(id, Some(&clip), false);
            let steps = ((secs + 0.5) * 30.0).ceil() as usize;
            for _ in 0..steps {
                world.think_mechanisms(1.0 / 30.0);
            }
            world.mover_stop(id);
        }
        world.think_triggers(1.0 / 30.0, ss2_core::math::Vec3::new(1.0e6, 1.0e6, 1.0e6));
        for name in names {
            let n = world.named_event_counts().get(*name).copied().unwrap_or(0);
            eprintln!("T09-164: {level} {name} raised {n} time(s)");
            assert!(n > 0, "{level}: {name} was never raised");
        }
    }
}
