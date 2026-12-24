//! Data-gated (skips without `SS2_DATA_DIR`): T09-642 and T09-760, the surface a zombie lands on under the
//! hatches of the Statue room of `5_4_town_sewers` (chapter 7).
//!
//! Under each hatch the hall floor (y -15.57) has a mound of the level's own static collision, a
//! dome about 3 m across whose faces lean 55 degrees (a normal's y of 0.57) or 73 degrees (0.29)
//! and whose top is flat (y -13.5 to -13.9, -11.4 at the highest). A body dropped on it from above
//! used to rest on it 0.3 to 2 m over the floor, with no mesh node under it, on 24 and 27 of 169
//! drop points (T09-642), where the player's walker rests on 1 and 2. A living puppet's body has no
//! friction and its motor holds it only up to the slope its brake balances (about 53 degrees for
//! the usual record, T09-760): the puppets' ground now slides it down a face steeper than that, so
//! a body dropped on the mound ends on the hall floor, as the walker nearly always does.

use ss2_core::math::Vec3;
use ss2_game::ground::{DEFAULT_GRAVITY, Ground, GroundEnv, Limits};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const HALL_FLOOR: f32 = -15.565;
const DT: f32 = 1.0 / 30.0;

#[test]
fn bodies_dropped_on_the_mounds_under_the_statue_room_hatches_slide_down_to_the_floor() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("5_4_town_sewers"))
        .expect("the level exists");
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let limits = Limits::default();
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
        eprintln!(
            "hatch ({hx}, {hz}): {} puppet and {walker_perches} walker rests on the mound",
            puppet_perches.len()
        );
        assert!(
            puppet_perches.len() <= 2,
            "{} puppet bodies rest on the mound: {puppet_perches:?}",
            puppet_perches.len()
        );
    }
}
