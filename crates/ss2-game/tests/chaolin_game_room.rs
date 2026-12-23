//! Data-gated (skips without `SS2_DATA_DIR`): T09-640, whether a player can get to the tanks and
//! masters on the galleries of the game room of `3_3_chaolin_chambers` (chapter 6).
//!
//! The room's pads (`Game_Room_Bouncer`, on the tops of the columns at y 17.6) throw straight
//! up at 37 m/s (the cap of the pads) and give the player five seconds of full steering in the
//! air. The galleries stand at y 22.47 on the static collision. A walker thrown from a pad,
//! steered towards a gallery, must come down on it.

use ss2_core::math::{Vec2, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const GALLERY_Y: f32 = 22.467;

#[test]
fn a_player_thrown_by_a_pad_of_the_game_room_comes_down_on_a_gallery() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("3_3_chaolin_chambers"))
        .expect("the level exists");
    let bytes = vfs.read(&level.wld).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();

    // The galleries the fights are on: the floor under the tanks' and masters' own spawn points.
    let gallery = [
        Vec3::new(37.9, 25.0, 6.8),
        Vec3::new(29.9, 25.0, 25.6),
        Vec3::new(-6.0, 25.0, -24.8),
        Vec3::new(38.4, 25.0, 54.4),
    ];
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    for p in gallery {
        let hit = physics
            .raycast(&Ray::new(p, Vec3::NEG_Y).unwrap(), 25.0, &filter)
            .expect("a floor under a spawn point");
        assert!(
            (hit.point.y - GALLERY_Y).abs() < 0.1,
            "{p:?}: floor at {}",
            hit.point.y
        );
    }

    let pads: Vec<_> = world
        .bouncers()
        .filter(|(id, _)| world.entity_name(*id) == Some("Game_Room_Bouncer"))
        .map(|(id, b)| (id, b.clone()))
        .collect();
    assert_eq!(pads.len(), 11, "the room's pads");
    let cfg = WalkConfig::default();
    let gravity = Vec3::new(0.0, -30.0, 0.0);
    let (mut flights, mut landed_on_gallery, mut peak) = (0, 0, 0.0_f32);
    for (id, pad) in &pads {
        let placement = world.bouncer_placement(*id).unwrap();
        let direction = world.bounce_direction(*id).unwrap();
        let top = (placement * pad.offset).transform_point3(Vec3::ZERO);
        let throw = pad.exit_velocity(direction, Vec3::ZERO);
        // Steer at every 10 degrees; a flight is one that lands on a floor within six seconds.
        for step in 0..36 {
            let yaw = step as f32 * 10.0_f32.to_radians();
            let mut walker = Walker::new(Vec3::new(top.x, top.y - 0.5, top.z));
            walker.launch(throw, pad.thrown_air_control());
            let mut high = walker.position.y;
            for _ in 0..(6 * 60) {
                let input = WalkInput {
                    wish: Vec2::new(0.0, 1.0),
                    yaw,
                    ..WalkInput::default()
                };
                walker.step(&physics, &cfg, gravity, &input, 1.0 / 60.0);
                high = high.max(walker.position.y);
                if walker.grounded {
                    break;
                }
            }
            flights += 1;
            peak = peak.max(high);
            let far = (walker.position.x - top.x).hypot(walker.position.z - top.z) > 8.0;
            if walker.grounded && (walker.position.y - GALLERY_Y).abs() < 0.3 && far {
                landed_on_gallery += 1;
            }
        }
    }
    eprintln!(
        "{flights} steered flights from {} pads: highest point {peak:.1}, {landed_on_gallery} landed on a gallery",
        pads.len()
    );
    // The arc clears the galleries by far (37 m/s up against 30 m/s2 of gravity).
    assert!(peak > GALLERY_Y + 10.0, "highest point {peak}");
    assert!(landed_on_gallery > 0, "no flight came down on a gallery");
}
