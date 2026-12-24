//! Data-gated (skips without `SS2_DATA_DIR`): what the static models' own primitive hulls (T09-139) change in every
//! level's static collision, against the models' collision meshes: triangles, boxes, size, and whether the
//! navigation meshes and the starts still have their floor and the ways between neighbouring nodes stay open. Run with `--release -- --nocapture` for the table.

use std::time::Instant;

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, Shape, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_world::collision::{build_static, entity_triangles};
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;
use ss2_world::scene::{CollisionData, LevelScene};
use ss2_world::solid_boxes::solid_boxes;

/// The floor within a metre of `at`, its height.
fn floor(world: &QueryWorld, at: Vec3) -> Option<f32> {
    let ray = Ray::new(at + Vec3::Y, Vec3::NEG_Y)?;
    let hit = world.raycast(&ray, 2.0, &QueryFilter::default())?;
    Some(hit.point.y)
}

/// Whether a walker's middle, a ball of 0.4 m a metre up, passes straight from `a` to `b`.
fn passes(world: &QueryWorld, a: Vec3, b: Vec3) -> bool {
    let ball = Shape::Sphere { radius: 0.4 };
    let hit = world.shapecast(&ball, a + Vec3::Y, b - a, &QueryFilter::default());
    hit.unwrap().is_none()
}

/// Triangles, boxes (of the placements with hulls of their own) and KiB of the static collision.
fn size(scene: &LevelScene, apart: &[(u32, &CollisionData)]) -> (usize, usize, usize) {
    let owned = entity_triangles(scene).unwrap();
    let triangles: usize = owned.iter().map(|(_, r)| r.len()).sum();
    let boxes = apart.iter().map(|(_, c)| solid_boxes(c, 8, 64).len()).sum();
    let bytes: usize = apart
        .iter()
        .map(|(_, c)| c.positions.len() * 12 + c.indices.len() * 4)
        .sum();
    (triangles, boxes, bytes / 1024)
}

#[test]
fn the_models_own_hulls_leave_the_floors_of_the_levels() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let (mut placements, mut checked) = (0, 0);
    let mut lost = Vec::new();
    let (mut ways, mut opened, mut shut) = (0, 0, Vec::new());
    let (mut before_time, mut after_time) = (0.0, 0.0);
    for level in &levels {
        let Ok(mut scene) = load_level(&vfs, &level.wld, &options, &mut |_| {}) else {
            continue;
        };
        if scene.own_hulls.is_empty() {
            continue;
        }
        placements += scene.own_hulls.len();
        let own = std::mem::take(&mut scene.own_hulls);
        let meshes: Vec<(u32, CollisionData)> = own
            .keys()
            .filter_map(|&serial| {
                let fixed = scene.instances.iter().find(|i| i.entity == Some(serial));
                let mesh = match fixed {
                    Some(i) => scene.static_collision(i),
                    None => scene
                        .skinned_instances
                        .iter()
                        .find(|i| i.entity == Some(serial))
                        .and_then(|i| scene.animated_collision(i)),
                };
                Some((serial, mesh?.clone()))
            })
            .collect();
        let started = Instant::now();
        let before = build_static(&scene).unwrap();
        before_time += started.elapsed().as_secs_f64();
        let was = size(
            &scene,
            &meshes.iter().map(|(s, c)| (*s, c)).collect::<Vec<_>>(),
        );
        scene.own_hulls = own;
        let started = Instant::now();
        let after = build_static(&scene).unwrap();
        after_time += started.elapsed().as_secs_f64();
        let now = size(
            &scene,
            &scene
                .own_hulls
                .iter()
                .map(|(s, own)| (*s, &own.collision))
                .collect::<Vec<_>>(),
        );
        let mut spots = vec![scene.start().position];
        let mut links = Vec::new();
        let bytes = vfs.read(&level.wld).unwrap();
        if let Ok(Some(graph)) = NavGraph::from_wld_bytes(&bytes) {
            let nodes = &graph.mesh().nodes;
            spots.extend(nodes.iter().map(|n| n.center()));
            for (i, node) in nodes.iter().enumerate() {
                let to = node.links.iter().map(|l| l.target as usize);
                links.extend(
                    to.filter(|&j| j > i)
                        .map(|j| (node.center(), nodes[j].center())),
                );
            }
        }
        let (mut gone, mut moved) = (0, 0);
        for &at in &spots {
            let Some(was) = floor(&before, at) else {
                continue;
            };
            checked += 1;
            match floor(&after, at) {
                None => {
                    gone += 1;
                    lost.push(format!("{}: {at}", level.id));
                }
                Some(now) if (now - was).abs() > 0.3 => {
                    moved += 1;
                    eprintln!("  moved: {}: {at}: {was} -> {now}", level.id);
                }
                Some(_) => {}
            }
        }
        let (mut closes, mut opens) = (0, 0);
        for &(a, b) in &links {
            match (passes(&before, a, b), passes(&after, a, b)) {
                (true, false) => {
                    closes += 1;
                    shut.push(format!("{}: {a} -> {b}", level.id));
                }
                (false, true) => opens += 1,
                _ => {}
            }
        }
        ways += links.len();
        opened += opens;
        eprintln!(
            "{:<28} {:>3} placements: triangles {} -> {}, boxes {} -> {}, KiB {} -> {}; floors gone {gone}, moved {moved}; ways shut {closes}, opened {opens}",
            level.id,
            scene.own_hulls.len(),
            was.0,
            now.0,
            was.1,
            now.1,
            was.2,
            now.2,
        );
    }
    eprintln!(
        "{placements} placements, {checked} floors checked, {} gone; collision built in {before_time:.2} s -> {after_time:.2} s",
        lost.len()
    );
    for l in lost.iter().take(60) {
        eprintln!("  gone: {l}");
    }
    eprintln!(
        "{ways} ways between neighbouring nodes: {} shut, {opened} opened",
        shut.len()
    );
    for w in shut.iter().take(200) {
        eprintln!("  shut: {w}");
    }
    assert!(placements > 200, "{placements}");
    assert!(lost.len() * 1000 < checked, "{} of {checked}", lost.len());
    // What is shut are the edges of statues and furniture, and shut doors.
    assert!(shut.len() * 500 < ways, "{} of {ways}", shut.len());
}
