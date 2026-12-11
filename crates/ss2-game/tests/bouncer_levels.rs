//! Data-gated (skips without `SS2_DATA_DIR`): the bouncers of the retail worlds are read, each
//! with a volume a player standing in it touches, and the launch direction of each is a unit
//! vector (roadmap T09-166, `docs/re/bouncer-motor-joint-rules.md` section 1).

use ss2_core::math::Vec3;
use ss2_game::entities::GameplayWorld;
use ss2_game::player_hull::PlayerHull;
use ss2_game::triggers::Toucher;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

#[test]
fn the_bouncers_of_the_retail_worlds_are_read_and_throw_the_player_that_stands_in_them() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let (mut placed, mut read, mut waiting) = (0, 0, 0);
    let user = EntityId::new(1, 0);
    for info in &levels {
        let bytes = vfs.read(&info.wld).unwrap();
        placed += ss2_sim::wld_records::world_records(&bytes)
            .unwrap()
            .iter()
            .filter(|r| r.class == "CBouncerEntity")
            .count();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let pads: Vec<_> = world.bouncers().map(|(id, b)| (id, b.clone())).collect();
        for (id, bouncer) in pads {
            read += 1;
            waiting += usize::from(!bouncer.active);
            let direction = world.bounce_direction(id).expect("a placement");
            assert!(
                (direction.length() - 1.0).abs() < 0.01,
                "{}: {direction}",
                info.id
            );
            assert!(
                bouncer.speed > 0.0 && bouncer.speed.is_finite(),
                "{}",
                info.id
            );
            // A player in the middle of the volume touches it (a pad that waits for its script
            // has no hull yet).
            let placement = world.bouncer_placement(id).expect("a placement");
            let centre = (placement * bouncer.offset).transform_point3(Vec3::ZERO);
            let hull = PlayerHull::standing(centre - Vec3::Y);
            let mut awake = bouncer.clone();
            awake.active = true;
            assert!(
                awake.touches(placement, &Toucher::player(user, &hull)),
                "{}: {bouncer:?}",
                info.id
            );
        }
    }
    println!("{read} of {placed} bouncers read, {waiting} wait for a script");
    assert_eq!((placed, read), (71, 71));
    assert_eq!(waiting, 11);
}
