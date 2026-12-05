//! The static collision world of a level (RFC 0013).
//!
//! Every collidable instance's [`CollisionData`], moved into world
//! space by its transform, goes into one triangle mesh with one physics material. Collidable
//! animated placements ([`LevelScene::skinned_instances`]) add their model's collision in the bind
//! pose: the collision does not follow the animation. Mirrored placements need no special care:
//! the queries treat triangles as two-sided.
//!
//! ```
//! use ss2_core::math::Vec3;
//! use ss2_physics::geometry::Ray;
//! use ss2_physics::query::{QueryFilter, SpatialQuery};
//! use ss2_world::{collision::build_static, scene::LevelScene};
//!
//! let world = build_static(&LevelScene::test_room()).unwrap();
//! let down = Ray::new(Vec3::new(0.0, 5.0, 6.0), Vec3::NEG_Y).unwrap();
//! let hit = world.raycast(&down, 100.0, &QueryFilter::default()).unwrap();
//! assert!(hit.point.y.abs() < 1e-4); // the floor's top
//! ```

use ss2_core::math::{Mat4, Vec3};
use ss2_core::{Error, Result};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

use crate::scene::{CollisionData, LevelScene};

/// The physical materials (`.mat` paths) the collision of `scene`'s models names, each once (compared without
/// regard to case), in model order. A static triangle of [`build_static`]'s world has the material id 1 plus its
/// material's place here, or 0 for none; the list does not depend on which instances are placed, so it stays right
/// after [`LevelScene::detach_entities`].
#[must_use]
pub fn physical_materials(scene: &LevelScene) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let collisions = scene
        .models
        .iter()
        .filter_map(|m| m.collision.as_ref())
        .chain(
            scene
                .skinned_models
                .iter()
                .filter_map(|m| m.collision.as_ref()),
        );
    for c in collisions {
        for path in &c.surfaces.materials {
            if !out.iter().any(|m| m.eq_ignore_ascii_case(path)) {
                out.push(path.clone());
            }
        }
    }
    out
}

/// Build the static collision world of `scene`.
///
/// # Errors
/// [`Error::Invalid`] if the collision data is broken (run [`LevelScene::validate`] first) or
/// has more vertices than a `u32` index can reach.
pub fn build_static(scene: &LevelScene) -> Result<QueryWorld> {
    let bad = |detail: String| Error::invalid("collision", detail);
    let mut positions: Vec<Vec3> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    // (what, model name, collision, model to world) of every collidable placement.
    let mut placed: Vec<(String, &str, &CollisionData, Mat4)> = Vec::new();
    for (i, inst) in scene.instances.iter().enumerate() {
        if !inst.collidable {
            continue;
        }
        let model = scene
            .models
            .get(inst.model as usize)
            .ok_or_else(|| bad(format!("instance {i} names a missing model {}", inst.model)))?;
        if let Some(c) = &model.collision {
            let what = format!("model {}", inst.model);
            placed.push((what, &model.name, c, inst.transform.matrix()));
        }
    }
    for (i, inst) in scene.skinned_instances.iter().enumerate() {
        if !inst.collidable {
            continue;
        }
        let model = scene
            .skinned_models
            .get(inst.model as usize)
            .ok_or_else(|| {
                bad(format!(
                    "skinned instance {i} names a missing model {}",
                    inst.model
                ))
            })?;
        if let Some(c) = &model.collision {
            let what = format!("skinned model {}", inst.model);
            placed.push((what, &model.name, c, inst.transform.matrix()));
        }
    }
    for &(ref what, name, c, m) in &placed {
        let base = u32::try_from(positions.len())
            .map_err(|_| bad("more vertices than a u32 index reaches".to_string()))?;
        if let Some(x) = c.indices.iter().find(|x| **x as usize >= c.positions.len()) {
            return Err(bad(format!(
                "{what} ({name}) index {x} of {} positions",
                c.positions.len()
            )));
        }
        positions.extend(c.positions.iter().map(|p| m.transform_point3(*p)));
        indices.extend(c.indices.iter().map(|x| base + x));
    }
    let mesh = TriMesh::new(&positions, &indices).map_err(|e| bad(e.to_string()))?;
    // The physical material of each triangle: 1 plus its place in `physical_materials`, 0 for none.
    let table = physical_materials(scene);
    let mut materials = Vec::with_capacity(mesh.triangle_count());
    for (_, _, c, _) in &placed {
        let ids: Vec<PhysMaterialId> = c
            .surfaces
            .materials
            .iter()
            .map(|path| {
                let at = table.iter().position(|m| m.eq_ignore_ascii_case(path));
                PhysMaterialId(at.and_then(|i| u16::try_from(i + 1).ok()).unwrap_or(0))
            })
            .collect();
        materials.extend((0..c.indices.len() / 3).map(|t| {
            let local = c.surfaces.triangles.get(t).copied().unwrap_or(0);
            usize::from(local)
                .checked_sub(1)
                .and_then(|i| ids.get(i).copied())
                .unwrap_or_default()
        }));
    }
    materials.resize(mesh.triangle_count(), PhysMaterialId(0));
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, materials)
        .map_err(|e| bad(e.to_string()))?;
    Ok(world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_physics::geometry::Ray;
    use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};

    #[test]
    fn a_static_triangle_carries_its_physical_material() {
        let mut room = LevelScene::test_room();
        let collision = room.models[0].collision.as_mut().unwrap();
        let triangles = collision.indices.len() / 3;
        collision.surfaces.materials = vec!["Content/Test/Stone.mat".into()];
        collision.surfaces.triangles = vec![1; triangles];
        assert_eq!(physical_materials(&room), ["Content/Test/Stone.mat"]);
        let world = build_static(&room).unwrap();
        let down = Ray::new(Vec3::new(0.0, 5.0, 6.0), Vec3::NEG_Y).unwrap();
        let hit = world
            .raycast(&down, 100.0, &QueryFilter::default())
            .unwrap();
        assert_eq!(hit.material, PhysMaterialId(1));
        // A triangle without one stays 0.
        room.models[0]
            .collision
            .as_mut()
            .unwrap()
            .surfaces
            .triangles = vec![0; triangles];
        let world = build_static(&room).unwrap();
        let hit = world
            .raycast(&down, 100.0, &QueryFilter::default())
            .unwrap();
        assert_eq!(hit.material, PhysMaterialId(0));
    }

    fn down_from(x: f32, z: f32, world: &QueryWorld) -> Option<f32> {
        let ray = Ray::new(Vec3::new(x, 10.0, z), Vec3::NEG_Y).unwrap();
        world
            .raycast(&ray, 100.0, &QueryFilter::default())
            .map(|h| h.point.y)
    }

    #[test]
    fn the_test_room_collides_where_it_is_drawn() {
        let world = build_static(&LevelScene::test_room()).unwrap();
        let close = |a: Option<f32>, b: f32| (a.unwrap() - b).abs() < 1e-4;
        assert!(close(down_from(0.0, 6.0, &world), 0.0), "floor");
        assert!(close(down_from(3.0, -3.0, &world), 0.4), "low step");
        assert!(close(down_from(-3.0, -3.0, &world), 1.0), "high step");
        let on_ramp = down_from(7.0, 4.0, &world).unwrap();
        assert!(on_ramp > 0.4 && on_ramp < 2.2, "ramp at {on_ramp}");
        // The mirrored pillar stands at (-6, _, 5), 2 m tall.
        assert!(close(down_from(-6.0, 5.0, &world), 2.0), "mirrored pillar");
        // A sphere rolled at a wall stops in front of it.
        let hit = world
            .shapecast(
                &Shape::Sphere { radius: 0.5 },
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, -20.0),
                &QueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        assert!(
            (hit.distance - (10.0 - 0.1 - 0.5)).abs() < 1e-3,
            "{}",
            hit.distance
        );
        assert_eq!(hit.material, PhysMaterialId(0));
    }

    #[test]
    fn detached_instances_are_not_in_the_static_world() {
        let mut room = LevelScene::test_room();
        room.instances[5].entity = Some(7); // the low step
        let before = build_static(&room).unwrap();
        assert!((down_from(3.0, -3.0, &before).unwrap() - 0.4).abs() < 1e-4);
        room.detach_entities(&std::iter::once(7).collect());
        let after = build_static(&room).unwrap();
        assert!(
            down_from(3.0, -3.0, &after).unwrap().abs() < 1e-4,
            "falls to the floor"
        );
    }

    #[test]
    fn instances_that_do_not_collide_are_left_out() {
        let mut room = LevelScene::test_room();
        room.instances[5].collidable = false; // the low step
        let world = build_static(&room).unwrap();
        assert!(
            (down_from(3.0, -3.0, &world).unwrap()).abs() < 1e-4,
            "falls to the floor"
        );
        // A model without collision data adds nothing either.
        let mut room = LevelScene::test_room();
        room.models[0].collision = None;
        let world = build_static(&room).unwrap();
        assert_eq!(down_from(0.0, 6.0, &world), None);
    }

    #[test]
    fn an_animated_placement_collides_in_its_bind_pose() {
        let room = LevelScene::test_room_animated();
        let world = build_static(&room).unwrap();
        // The test bar stands 2 m tall at (0, _, 2).
        assert!((down_from(0.0, 2.0, &world).unwrap() - 2.0).abs() < 1e-4);
        let mut room = LevelScene::test_room_animated();
        room.skinned_instances[0].collidable = false;
        let world = build_static(&room).unwrap();
        assert!(
            down_from(0.0, 2.0, &world).unwrap().abs() < 1e-4,
            "the floor"
        );
        room.skinned_instances[0].model = 7;
        assert!(build_static(&room).is_ok(), "not collidable: not looked at");
        room.skinned_instances[0].collidable = true;
        assert!(build_static(&room).is_err());
    }

    #[test]
    fn an_empty_level_builds_an_empty_world() {
        let mut room = LevelScene::test_room();
        room.instances.clear();
        let world = build_static(&room).unwrap();
        assert_eq!(down_from(0.0, 0.0, &world), None);
    }

    #[test]
    fn broken_collision_is_an_error() {
        let mut room = LevelScene::test_room();
        room.models[0]
            .collision
            .as_mut()
            .unwrap()
            .indices
            .push(9999);
        assert!(build_static(&room).is_err());
        let mut room = LevelScene::test_room();
        room.instances[0].model = 42;
        assert!(build_static(&room).is_err());
    }
}
