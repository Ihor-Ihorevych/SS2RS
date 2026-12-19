//! Data-gated (skips without `SS2_DATA_DIR`): T09-642, the surface a zombie lands on under the
//! hatches of the Statue room of `5_4_town_sewers` (chapter 7).
//!
//! Under each hatch the hall floor (y -15.57) has a mound of the level's own static collision, a
//! dome about 3 m across whose faces lean 55 degrees (a normal's y of 0.57) or 73 degrees (0.29)
//! and whose top is flat (y -13.5 to -13.9, -11.4 at the highest). A body dropped on it from above
//! rests on it 0.3 to 2 m over the floor, with no mesh node under it. What the test shows: the
//! mound is real geometry and a body on it is in plain sight of more than a third of the places a
//! player can stand (so the zombie that stays there can be shot); and that the puppets' ground
//! keeps a body on far more of the mound than the player's walker does (24 and 27 of 169 drop
//! points against 1 and 2): a landing on a face steeper than the 60 degree slope is no floor for
//! the walker, which slides off, but is one for the puppet (roadmap T09-760).

use ss2_core::math::Vec3;
use ss2_game::ground::{DEFAULT_GRAVITY, Ground, GroundEnv, Limits};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const HALL_FLOOR: f32 = -15.565;
const DT: f32 = 1.0 / 30.0;

#[test]
fn bodies_dropped_on_the_mounds_under_the_statue_room_hatches_rest_on_them_and_can_be_shot() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("5_4_town_sewers"))
        .expect("the level exists");
    let options = LoadOptions {
        max_texture_size: 4,
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
    };
    let limits = Limits::default();
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let cfg = WalkConfig::default();
    let gravity = Vec3::new(0.0, -30.0, 0.0);
    for (hx, hz) in [(146.3_f32, -16.9_f32), (146.3, 49.6)] {
        let (mut puppet_perches, mut walker_perches) = (Vec::new(), 0);
        for i in 0..=12 {
            for j in 0..=12 {
                let (x, z) = (hx - 3.0 + i as f32 * 0.5, hz - 3.0 + j as f32 * 0.5);
                let mut at = Vec3::new(x, -8.0, z);
                let mut ground = Ground::default();
                for _ in 0..240 {
                    at = ground.resolve(&env, &limits, at, at, DT);
                }
                if at.y > HALL_FLOOR + 0.3 {
                    puppet_perches.push(at);
                }
                let mut walker = Walker::new(Vec3::new(x, -8.0, z));
                for _ in 0..(4 * 60) {
                    walker.step(&physics, &cfg, gravity, &WalkInput::default(), 1.0 / 60.0);
                }
                if walker.position.y > HALL_FLOOR + 0.3 {
                    walker_perches += 1;
                }
            }
        }
        // A player on the hall floor, 5, 8 and 12 m from the hatch all round: the share of the
        // places from which a body on the mound is in plain sight (static collision only).
        let (mut clear, mut total) = (0, 0);
        for body in &puppet_perches {
            let target = *body + Vec3::Y;
            for k in 0..36 {
                for radius in [5.0_f32, 8.0, 12.0] {
                    let a = k as f32 * 10.0_f32.to_radians();
                    let eye = Vec3::new(
                        hx + radius * a.cos(),
                        HALL_FLOOR + 1.7,
                        hz + radius * a.sin(),
                    );
                    // Only a place with hall floor under it.
                    let floor = Ray::new(eye, Vec3::NEG_Y).unwrap();
                    if physics.raycast(&floor, 2.5, &filter).is_none() {
                        continue;
                    }
                    let to = target - eye;
                    let dist = to.length();
                    let Some(ray) = Ray::new(eye, to / dist) else {
                        continue;
                    };
                    total += 1;
                    if physics
                        .raycast(&ray, dist, &filter)
                        .is_none_or(|h| h.distance > dist - 0.3)
                    {
                        clear += 1;
                    }
                }
            }
        }
        eprintln!(
            "hatch ({hx}, {hz}): {} puppet and {walker_perches} walker rests on the mound; plain sight from {clear} of {total} places",
            puppet_perches.len()
        );
        assert!(!puppet_perches.is_empty(), "no body rests on the mound");
        assert!(
            walker_perches > 0,
            "the player's walker does not rest on it"
        );
        assert!(clear * 3 > total, "plain sight from {clear} of {total}");
    }
}
