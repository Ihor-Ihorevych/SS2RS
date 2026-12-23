//! Data-gated test of the static models a script asks to tell of a hit (T09-261).

use std::sync::Arc;

use crate::play::{PLAYER_TARGET, PlayInput, PlaySession};
use crate::projectile::{DamageHit, DamageType, TargetId, met};
use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const DT: f32 = 1.0 / 60.0;

/// The level and the serial of a model its script asks to tell of a hit from the start.
const ASKED: [(&str, u32); 2] = [("1_4_approachingcity", 1160), ("4_1_wasteland", 1358)];

#[test]
fn a_shot_at_a_model_that_cannot_break_reaches_its_script() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    std::thread::scope(|scope| {
        for (id, serial) in ASKED {
            let (vfs, levels) = (&vfs, &levels);
            scope.spawn(move || {
                let info = levels.iter().find(|l| l.id == id).unwrap();
                let options = LoadOptions {
                    max_texture_size: 4,
                    ..LoadOptions::default()
                };
                let scene = load_level(vfs, &info.wld, &options, &mut |_| {}).unwrap();
                let physics = build_static(&scene).unwrap();
                let mut session = PlaySession::new(Arc::new(scene), physics);
                let report = session
                    .spawn_gameplay_entities(&vfs.read(&info.wld).unwrap())
                    .unwrap();
                session.resolve_macro_files(vfs);
                session.respawn();
                for _ in 0..30 {
                    session.update(&PlayInput::default(), DT);
                }
                let model = report
                    .entities
                    .iter()
                    .find_map(|&(s, entity)| (s == serial).then_some(entity?))
                    .expect("the model is in the level");
                let target = TargetId(model.to_u64() + 1);
                let gameplay = session.gameplay();
                assert!(gameplay.static_breakable(model).is_none(), "{id}");
                let targets = gameplay.damage_target_refs();
                let asked = targets
                    .iter()
                    .find(|t| t.target_id() == target)
                    .unwrap_or_else(|| panic!("{id}: nothing to hit"));
                let at = asked.position();
                let sides = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::Z, Vec3::NEG_Z];
                let reached = sides.iter().any(|&side| {
                    session
                        .physics
                        .raycast(
                            &Ray {
                                origin: at + side * 2.0,
                                dir: -side,
                            },
                            4.0,
                            &QueryFilter::default(),
                        )
                        .is_some_and(|hit| met(*asked, &hit))
                });
                assert!(reached, "{id}: no shot from two metres meets it");
                drop(targets);

                session.gameplay_mut().set_event_log(true);
                for t in session.gameplay_mut().damage_targets_mut() {
                    if t.target_id() == target {
                        t.receive_damage(DamageHit {
                            impulse: None,
                            amount: 10.0,
                            damage_type: DamageType::Piercing,
                            dealer: PLAYER_TARGET,
                            direction: Vec3::X,
                            point: at,
                        });
                    }
                }
                for _ in 0..3 {
                    session.update(&PlayInput::default(), DT);
                }
                let log = session.gameplay_mut().take_event_log();
                assert!(
                    log.iter()
                        .any(|(name, of)| name == "Damaged" && *of == Some(model)),
                    "{id}: {log:?}"
                );
            });
        }
    });
}
