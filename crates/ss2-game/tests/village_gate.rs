//! Data-gated (skips without `SS2_DATA_DIR`), roadmap T09-260: the barrier mover of `1_3_village`
//! (`Barrier_Mover.PlayAnim("Default")`, run when the first fight starts). Its clip is one
//! frame long (a lift of about 33 m in 1/30 s, no events), the barrier field the data parents to
//! it follows at once, and the field then stops nothing below the lifted hull's lower edge: the
//! gate opens for the fight.

use ss2_core::math::Vec3;
use ss2_game::entities::{BarrierMover, GameplayWorld};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_vfs::Vfs;

/// The barrier mover and the barrier field parented to it (record ids of the world).
const MOVER: u32 = 203;
const FIELD: u32 = 150;

#[test]
fn the_village_gate_barrier_lifts_in_one_frame_and_opens_the_way() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let wld = levels
        .iter()
        .map(|l| &l.wld)
        .find(|w| w.as_str().contains("1_3_village"))
        .expect("1_3_village");
    let bytes = vfs.read(wld).unwrap();
    let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
    let sets = ss2_sim::wld_records::mover_anim_sets(&bytes).unwrap();
    let mut world = GameplayWorld::new();
    let report = world.spawn_level(&bytes).unwrap();
    let id_of = |rid: u32| {
        records
            .iter()
            .zip(report.entities.iter())
            .find(|(r, _)| r.id == rid)
            .and_then(|(_, e)| e.1)
            .expect("spawned")
    };
    let (mover, field) = (id_of(MOVER), id_of(FIELD));

    let clip = sets[&MOVER]
        .animations
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("Default"))
        .expect("the clip the script plays");
    assert_eq!((clip.first_frame, clip.last_frame), (0, 1));
    assert!(clip.events.is_empty());

    // Lowest height (whole metres) a horizontal ray through the field's column meets.
    let lowest_blocked = |world: &GameplayWorld| {
        let set = world.barrier_set();
        let space = QueryWorld::new();
        let walled = set.around(&space, BarrierMover::Player);
        let at = world.entity_position(field).unwrap();
        (-60..60).find(|&y| {
            [Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z]
                .into_iter()
                .any(|dir| {
                    let ray = Ray {
                        origin: Vec3::new(at.x, y as f32, at.z) - dir * 40.0,
                        dir,
                    };
                    walled
                        .raycast(&ray, 80.0, &QueryFilter::default())
                        .is_some()
                })
        })
    };

    let before_y = world.entity_position(field).unwrap().y;
    let before = lowest_blocked(&world).expect("the field blocks before the fight");
    world.mover_play_named(mover, Some("Default"), false);
    for _ in 0..3 {
        world.think_mechanisms(1.0 / 30.0);
    }
    let lifted = world.entity_position(field).unwrap().y - before_y;
    assert!((lifted - 33.49).abs() < 0.05, "lifted {lifted}");
    let after = lowest_blocked(&world).expect("the lifted field still blocks higher up");
    assert!(after > before + 30, "before {before}, after {after}");
    // It holds its last frame: more time does not move it again.
    for _ in 0..60 {
        world.think_mechanisms(1.0 / 30.0);
    }
    assert!((world.entity_position(field).unwrap().y - before_y - lifted).abs() < 1e-4);
}
