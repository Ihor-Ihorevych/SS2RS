//! Data-gated (skips without `SS2_DATA_DIR`): every `SShakerEffectEntity` of the retail worlds is
//! read, waits for its script, and shakes a view standing at it once started, then dies down
//! (roadmap T09-255, `ss2_game::shaker`).

use ss2_core::math::Vec3;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

#[test]
fn the_shakers_of_the_retail_worlds_are_read_and_shake_the_view_at_them() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut placed, mut read) = (0, 0);
    for info in discover_levels(&vfs).unwrap() {
        let bytes = vfs.read(&info.wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        let here = records
            .iter()
            .filter(|r| r.class == "SShakerEffectEntity")
            .count();
        placed += here;
        if here == 0 {
            continue;
        }
        let mut base = GameplayWorld::new();
        base.spawn_level(&bytes).unwrap();
        let ids: Vec<_> = base.shaker_ids().collect();
        read += ids.len();
        for id in ids {
            // Each on its own, in a world nobody else shook.
            let mut world = base.clone();
            let place = world.entity_position(id).expect("a placement");
            let params = world.shaker(id).unwrap().params;
            world.think_triggers(0.1, Vec3::ZERO);
            assert!(
                world.view_shake(place).is_still(),
                "{}: shakes before its script",
                info.id
            );
            assert!(world.start_shaking(id));
            // Somewhere in the first second the view moves (a shaker with no amplitude at all
            // would be a shaker made for nothing).
            let mut moved = false;
            for _ in 0..40 {
                world.think_triggers(0.025, Vec3::ZERO);
                moved |= !world.view_shake(place).is_still();
            }
            assert!(moved, "{}: {params:?} never moves the view", info.id);
            // Past the fall-off it does not reach.
            let far = place + Vec3::new(params.fall_off + 1.0, 0.0, 0.0);
            assert!(world.view_shake(far).is_still(), "{}", info.id);
        }
    }
    println!("{read} of {placed} shakers read");
    assert_eq!(read, placed);
    assert!(placed >= 12, "{placed}");
}
