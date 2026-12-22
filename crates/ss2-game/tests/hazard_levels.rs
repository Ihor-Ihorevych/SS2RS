//! Data-gated (skips without `SS2_DATA_DIR`): the killers and freezing zones of the retail worlds
//! are read, and they test the player in their levels (roadmap T09-142,
//! `docs/re/trigger-area-rules.md` sections 3 and 4).

use ss2_core::math::{Mat4, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_game::player_hull::PlayerHull;
use ss2_game::triggers::Toucher;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

#[test]
fn the_killers_and_freezing_zones_of_the_retail_worlds_are_read_and_touch_the_player() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let (mut records_killers, mut killers, mut periodic, mut abyss, mut moving) = (0, 0, 0, 0, 0);
    let (mut zones, mut shelters, mut starts_hit) = (0, 0, Vec::new());
    for info in &levels {
        let bytes = vfs.read(&info.wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        records_killers += records
            .iter()
            .filter(|r| r.class == "SKillerEntity")
            .count();
        moving += records
            .iter()
            .filter(|r| r.class == "SKillerEntity" && r.parent.is_some())
            .count();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let user = EntityId::new(1, 0);
        for (_, killer, placement) in world.killers() {
            killers += 1;
            periodic += usize::from(killer.is_periodic());
            abyss += usize::from(killer.abyss);
            // A player in the middle of the volume touches it.
            let centre = placement.transform_point3(Vec3::ZERO);
            let hull = PlayerHull::standing(centre - Vec3::Y);
            assert!(
                killer.touches(placement, &Toucher::player(user, &hull)),
                "{}: {killer:?}",
                info.id
            );
            assert_ne!(placement, Mat4::IDENTITY, "{}", info.id);
        }
        zones += world.freezing_zones().len();
        shelters += world.freezing_zones().iter().filter(|z| z.healing).count();
        // No level starts its player in a killer.
        for start in world.player_starts() {
            let hull = PlayerHull::standing(start.position);
            for (_, killer, placement) in world.killers() {
                if killer.touches(placement, &Toucher::player(user, &hull)) {
                    starts_hit.push(format!("{} at {:.1?}", info.id, start.position));
                }
            }
        }
    }
    println!(
        "{killers} of {records_killers} killers read ({periodic} periodic, {abyss} abyss, {moving} carried); {zones} freezing zones ({shelters} shelters); chapter starts inside a killer: {starts_hit:?}"
    );
    assert_eq!(killers, records_killers);
    assert_eq!((killers, periodic, abyss), (104, 15, 13));
    assert_eq!((zones, shelters), (23, 21));
}

/// The pit in the hall of `1_6_inside_temple` (T09-711): the script throws the player back three
/// times, and after that only the killer on the pit's floor ends the fall.
#[test]
fn the_killer_of_the_pit_of_1_6_stands_on_the_floor_under_the_trap() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let info = levels.iter().find(|l| l.id == "1_6_inside_temple").unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
    let trap = world
        .trigger_areas()
        .find(|(id, _)| world.entity_name(*id) == Some("DetectorArea034"))
        .map(|(_, area)| area.position)
        .expect("the trap's detector");
    let touches = |feet: Vec3| {
        let toucher = Toucher::player(EntityId::new(1, 0), &PlayerHull::standing(feet));
        world
            .killers()
            .any(|(_, killer, placement)| killer.touches(placement, &toucher))
    };
    assert!(touches(trap - Vec3::Y * 6.0), "the floor of the pit kills");
    // The player falls through the detector first: it has to throw back before anything kills.
    assert!(
        !touches(trap + Vec3::Y * 7.0),
        "the top of the trap does not"
    );
}
