//! Data-gated (skips without `SS2_DATA_DIR`): every free prop of some retail levels is woken and
//! left to lie (T09-814). It counts what fell through the level and what did not settle.

use std::collections::BTreeMap;

use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_game::prop_hulls::{HullKind, PlacedHull, bounds_of};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const DT: f32 = 1.0 / 60.0;
const SECONDS: usize = 12;

fn class(hulls: &[PlacedHull]) -> String {
    let [h] = hulls else {
        return "several".into();
    };
    match h.kind {
        HullKind::Sphere { .. } => "ball".into(),
        HullKind::Box { half } => {
            if half.max_element() > 4.0 * half.min_element() {
                "long box".into()
            } else {
                "box".into()
            }
        }
        HullKind::Capsule { .. } => "capsule".into(),
        HullKind::Cylinder { .. } => "cylinder".into(),
    }
}

#[test]
fn the_woken_props_of_some_levels_settle_and_stay_in_the_level() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    // By class of hulls: woken, gone more than 3 m down, still awake at the end.
    let mut table: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for want in ["1_1_jungle", "2_3_branchester", "3_2_chifang_city", "7_1"] {
        let info = levels
            .iter()
            .find(|l| l.id.to_ascii_lowercase().starts_with(want))
            .unwrap_or_else(|| panic!("no level {want}"));
        let scene = load_level(&vfs, &info.wld, &options, &mut |_| {}).unwrap();
        let mut physics = build_static(&scene).unwrap();
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.set_gravity(scene.gravity);
        world.spawn_level(&bytes).unwrap();
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        let paths = ss2_world::collision::physical_materials(&scene);
        world.set_surfaces(&vfs, &paths);
        world.register_mover_parts(&scene);
        physics.set_dynamic(world.colliders());
        let woken: Vec<_> = world
            .wake_free_props()
            .into_iter()
            .filter_map(|id| {
                let p = world.prop(id)?;
                Some((id, class(p.hulls()), bounds_of(p.hulls())?.center()))
            })
            .collect();
        for _ in 0..SECONDS * 60 {
            world.step_props(&physics, DT);
            physics.set_dynamic(world.colliders());
        }
        let mut here = [woken.len(), 0, 0];
        for (id, class, from) in woken {
            let row = table.entry(class.clone()).or_default();
            row[0] += 1;
            let Some(p) = world.prop(id) else { continue };
            let Some(to) = bounds_of(p.hulls()).map(|b| b.center()) else {
                continue;
            };
            if from.y - to.y > 3.0 {
                row[1] += 1;
                here[1] += 1;
                println!(
                    "down {} {class} {:?} {from:.1} to {to:.1}",
                    info.id, p.model_path
                );
            }
            if world.prop_is_awake(id) {
                row[2] += 1;
                here[2] += 1;
            }
        }
        println!("{}: woken, down, awake {here:?}", info.id);
    }
    println!("{table:#?}");
    let down: usize = table.values().map(|row| row[1]).sum();
    let awake: usize = table.values().map(|row| row[2]).sum();
    assert_eq!(down, 0, "props left their level");
    // As many as with every prop swept as the ball.
    assert!(awake <= 14, "{awake} did not settle");
}
