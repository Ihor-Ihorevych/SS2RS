//! The static collision world of a level (RFC 0013).
//!
//! Every collidable instance's [`CollisionData`] (its model's, or that of its own hulls,
//! [`LevelScene::own_hulls`]), moved into world space by its transform, goes into one triangle mesh with one physics material. Collidable
//! animated placements ([`LevelScene::skinned_instances`]) add their model's collision in the bind
//! pose: the collision does not follow the animation. Mirrored placements need no special care:
//! the queries treat triangles as two-sided, but for those of shots
//! ([`front_only`](ss2_physics::query::QueryFilter::front_only)), which pass a model's one-sided faces from behind.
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

use std::collections::BTreeMap;
use std::ops::Range;

use ss2_core::math::{Mat4, Vec3};
use ss2_core::{Error, Result};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::{TriMesh, Triangle};

use crate::scene::{CollisionData, LevelScene, PlacementRef};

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

/// One placement of the static world: its model's collision, where it is, and the breakable phase it
/// is.
struct Placed<'a> {
    what: String,
    name: &'a str,
    collision: &'a CollisionData,
    matrix: Mat4,
    /// `(breakable, phase)` when it is one of [`LevelScene::breakables`].
    phase: Option<(usize, usize)>,
    /// The serial of the entity it belongs to.
    entity: Option<u32>,
}

impl Placed<'_> {
    /// The triangles the mesh keeps (it drops those with no area): the local index and the corners.
    fn triangles(&self) -> impl Iterator<Item = (usize, [u32; 3])> + '_ {
        let corners = |i: u32| {
            let at = self.collision.positions.get(i as usize);
            self.matrix
                .transform_point3(at.copied().unwrap_or(Vec3::ZERO))
        };
        self.collision
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(move |(_, [a, b, c])| {
                !Triangle::new(corners(*a), corners(*b), corners(*c)).is_degenerate()
            })
            .map(|(t, corners)| (t, *corners))
    }
}

/// What goes into the static world, in order: the static placements, the animated ones, then the
/// later phases of the breakable ones.
fn placed(scene: &LevelScene) -> Result<Vec<Placed<'_>>> {
    let bad = |detail: String| Error::invalid("collision", detail);
    let mut first_phase: BTreeMap<(bool, usize), usize> = BTreeMap::new();
    for (b, breakable) in scene.breakables.iter().enumerate() {
        let key = match breakable.placement {
            PlacementRef::Static(i) => (false, i),
            PlacementRef::Animated(i) => (true, i),
        };
        first_phase.insert(key, b);
    }
    let mut out: Vec<Placed<'_>> = Vec::new();
    for (i, inst) in scene.instances.iter().enumerate() {
        if !inst.collidable {
            continue;
        }
        let model = scene
            .models
            .get(inst.model as usize)
            .ok_or_else(|| bad(format!("instance {i} names a missing model {}", inst.model)))?;
        if let Some(c) = scene.static_collision(inst) {
            out.push(Placed {
                what: format!("model {}", inst.model),
                name: &model.name,
                collision: c,
                matrix: inst.transform.matrix(),
                phase: first_phase.get(&(false, i)).map(|&b| (b, 0)),
                entity: inst.entity,
            });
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
        if let Some(c) = scene.animated_collision(inst) {
            out.push(Placed {
                what: format!("skinned model {}", inst.model),
                name: &model.name,
                collision: c,
                matrix: inst.transform.matrix(),
                phase: first_phase.get(&(true, i)).map(|&b| (b, 0)),
                entity: inst.entity,
            });
        }
    }
    for (b, breakable) in scene.breakables.iter().enumerate() {
        let Some((transform, true, entity)) = scene.placement(breakable.placement) else {
            continue;
        };
        for (k, &m) in breakable.phases.iter().enumerate() {
            let model = scene
                .models
                .get(m as usize)
                .ok_or_else(|| bad(format!("breakable {b} names a missing model {m}")))?;
            if let Some(c) = &model.collision {
                out.push(Placed {
                    what: format!("model {m}"),
                    name: &model.name,
                    collision: c,
                    matrix: transform.matrix(),
                    phase: Some((b, k + 1)),
                    entity,
                });
            }
        }
    }
    for p in &out {
        let n = p.collision.positions.len();
        if let Some(x) = p.collision.indices.iter().find(|x| **x as usize >= n) {
            return Err(bad(format!(
                "{} ({}) index {x} of {n} positions",
                p.what, p.name
            )));
        }
    }
    Ok(out)
}

/// The triangles of [`build_static`]'s world that are each of [`LevelScene::breakables`], by phase:
/// the placement's own first, then each later phase's; an empty range for a phase that collides with
/// nothing.
///
/// # Errors
/// As [`build_static`].
pub fn breakable_triangles(scene: &LevelScene) -> Result<Vec<Vec<Range<u32>>>> {
    let mut out: Vec<Vec<Range<u32>>> = scene
        .breakables
        .iter()
        .map(|b| vec![0..0; b.phases.len() + 1])
        .collect();
    let mut first = 0u32;
    for p in placed(scene)? {
        let count = u32::try_from(p.triangles().count()).unwrap_or(u32::MAX);
        let end = first.saturating_add(count);
        if let Some((b, k)) = p.phase {
            out[b][k] = first..end;
        }
        first = end;
    }
    Ok(out)
}

/// Whose the triangles of [`build_static`]'s world are: the serial of the entity in the level file and its
/// triangles, in the order of the triangles. A placement of no entity is left out; one that breaks is there once
/// for each phase.
///
/// # Errors
/// As [`build_static`].
pub fn entity_triangles(scene: &LevelScene) -> Result<Vec<(u32, Range<u32>)>> {
    let mut out = Vec::new();
    let mut first = 0u32;
    for p in placed(scene)? {
        let count = u32::try_from(p.triangles().count()).unwrap_or(u32::MAX);
        let end = first.saturating_add(count);
        if let Some(serial) = p.entity
            && count > 0
        {
            out.push((serial, first..end));
        }
        first = end;
    }
    Ok(out)
}

/// Build the static collision world of `scene`. The later phases of [`LevelScene::breakables`] are
/// in it from the start and taken out ([`QueryWorld::set_static_solid`] puts them back,
/// [`breakable_triangles`] says which they are).
///
/// # Errors
/// [`Error::Invalid`] if the collision data is broken (run [`LevelScene::validate`] first) or
/// has more vertices than a `u32` index can reach.
pub fn build_static(scene: &LevelScene) -> Result<QueryWorld> {
    let bad = |detail: String| Error::invalid("collision", detail);
    let mut positions: Vec<Vec3> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    // The physical material of each triangle: 1 plus its place in `physical_materials`, 0 for none.
    let table = physical_materials(scene);
    let mut materials: Vec<PhysMaterialId> = Vec::new();
    let mut one_sided: Vec<bool> = Vec::new();
    let mut double_sided: Vec<bool> = Vec::new();
    let mut later: Vec<(Range<u32>, bool)> = Vec::new();
    for p in &placed(scene)? {
        let base = u32::try_from(positions.len())
            .map_err(|_| bad("more vertices than a u32 index reaches".to_string()))?;
        positions.extend(
            p.collision
                .positions
                .iter()
                .map(|v| p.matrix.transform_point3(*v)),
        );
        let ids: Vec<PhysMaterialId> = p
            .collision
            .surfaces
            .materials
            .iter()
            .map(|path| {
                let at = table.iter().position(|m| m.eq_ignore_ascii_case(path));
                PhysMaterialId(at.and_then(|i| u16::try_from(i + 1).ok()).unwrap_or(0))
            })
            .collect();
        let first = u32::try_from(materials.len()).unwrap_or(u32::MAX);
        // A mirrored placement turns the corners round, and with them the side a face is seen from.
        let mirrored = p.matrix.determinant() < 0.0;
        for (t, [a, b, c]) in p.triangles() {
            let corners = if mirrored { [a, c, b] } else { [a, b, c] };
            indices.extend(corners.map(|x| base + x));
            let surfaces = &p.collision.surfaces;
            one_sided.push(surfaces.one_sided.get(t).copied().unwrap_or(false));
            double_sided.push(surfaces.double_sided.get(t).copied().unwrap_or(false));
            let local = surfaces.triangles.get(t).copied().unwrap_or(0);
            materials.push(
                usize::from(local)
                    .checked_sub(1)
                    .and_then(|i| ids.get(i).copied())
                    .unwrap_or_default(),
            );
        }
        if p.phase.is_some_and(|(_, k)| k > 0) {
            let end = u32::try_from(materials.len()).unwrap_or(u32::MAX);
            later.push((first..end, false));
        }
    }
    let mut mesh = TriMesh::new(&positions, &indices).map_err(|e| bad(e.to_string()))?;
    mesh.set_one_sided(one_sided);
    mesh.set_double_sided(double_sided);
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, materials)
        .map_err(|e| bad(e.to_string()))?;
    world.set_static_solid(&later);
    Ok(world)
}

/// Put `world`, made by [`build_static`] from this `scene` and played in since, back to how it was made (T02-049):
/// all that breaks stands whole again and no moving collider is left. Play takes triangles out of the static world and
/// puts them back ([`QueryWorld::set_static_solid`]) and changes nothing else in it, so the tree over them, which is
/// what takes the time of a build, is the same.
///
/// # Errors
/// As [`build_static`].
pub fn as_built(scene: &LevelScene, world: &mut QueryWorld) -> Result<()> {
    let later = breakable_triangles(scene)?
        .into_iter()
        .flat_map(|phases| phases.into_iter().skip(1))
        .filter(|triangles| !triangles.is_empty())
        .map(|triangles| (triangles, false));
    let changes: Vec<(Range<u32>, bool)> =
        std::iter::once((0..u32::MAX, true)).chain(later).collect();
    world.set_static_solid(&changes);
    world.set_dynamic(Vec::new());
    Ok(())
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

    /// T07-062: the double-sided surfaces of a model reach the collision world: a flying sphere meets such a face from
    /// behind.
    #[test]
    fn a_double_sided_surface_stops_a_flying_sphere_from_behind() {
        let mut room = LevelScene::test_room();
        for c in room.models.iter_mut().filter_map(|m| m.collision.as_mut()) {
            c.surfaces.one_sided = vec![true; c.indices.len() / 3];
        }
        let shot = QueryFilter {
            front_only: true,
            ..QueryFilter::default()
        };
        // Up from inside the mirrored pillar, at the back of its top.
        let ball = Shape::Sphere { radius: 0.05 };
        let cast = |scene: &LevelScene| {
            build_static(scene)
                .unwrap()
                .shapecast(&ball, Vec3::new(-6.0, 1.0, 5.0), Vec3::Y * 3.0, &shot)
                .unwrap()
        };
        assert_eq!(cast(&room), None);
        for c in room.models.iter_mut().filter_map(|m| m.collision.as_mut()) {
            c.surfaces.double_sided = vec![true; c.indices.len() / 3];
        }
        assert!(cast(&room).is_some());
    }

    /// T07-094: a shot meets the front of a mirrored model's faces and passes them from behind, as it
    /// does those of any other model.
    #[test]
    fn a_shot_meets_a_mirrored_model_where_it_is_seen() {
        let mut room = LevelScene::test_room();
        for c in room.models.iter_mut().filter_map(|m| m.collision.as_mut()) {
            c.surfaces.one_sided = vec![true; c.indices.len() / 3];
        }
        let world = build_static(&room).unwrap();
        let shot = QueryFilter {
            front_only: true,
            ..QueryFilter::default()
        };
        let y = |from: f32, way: Vec3| {
            let ray = Ray::new(Vec3::new(-6.0, from, 5.0), way).unwrap();
            world.raycast(&ray, 100.0, &shot).map(|h| h.point.y)
        };
        // The mirrored pillar stands at (-6, _, 5), 2 m tall.
        assert!(
            (y(10.0, Vec3::NEG_Y).unwrap() - 2.0).abs() < 1e-4,
            "its top"
        );
        assert_eq!(y(1.0, Vec3::Y), None, "its top from inside");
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

    #[test]
    fn the_later_phase_of_a_breakable_waits_its_turn() {
        use crate::scene::{Breakable, PlacementRef};
        let mut room = LevelScene::test_room();
        // The low step (0.4 m) breaks into a model that stands twice as high.
        let mut taller = room.models[room.instances[5].model as usize].clone();
        for p in &mut taller.collision.as_mut().unwrap().positions {
            p.y *= 2.0;
        }
        room.models.push(taller);
        room.breakables = vec![Breakable {
            placement: PlacementRef::Static(5),
            phases: vec![room.models.len() as u32 - 1],
            moving: Vec::new(),
        }];
        let ranges = breakable_triangles(&room).unwrap();
        let mut world = build_static(&room).unwrap();
        let before = down_from(3.0, -3.0, &world).unwrap();
        assert!((before - 0.4).abs() < 1e-4, "{before}");
        // Broken: the first phase leaves and the second comes.
        world.set_static_solid(&[(ranges[0][0].clone(), false), (ranges[0][1].clone(), true)]);
        let after = down_from(3.0, -3.0, &world).unwrap();
        assert!((after - before).abs() > 0.1, "{after}");
        // Gone altogether: the floor.
        world.set_static_solid(&[(ranges[0][1].clone(), false)]);
        let gone = down_from(3.0, -3.0, &world).unwrap();
        assert!(gone.abs() < 1e-4, "{gone}");
    }

    /// T02-049: the collision world of a played level, whatever broke in it and stood about in it, answers as a new one.
    #[test]
    fn a_played_collision_world_is_put_back_as_it_was_built() {
        use crate::scene::{Breakable, PlacementRef};
        use ss2_physics::query::{ColliderId, DynamicCollider};
        use ss2_physics::spatial::Layers;
        let mut room = LevelScene::test_room();
        let mut taller = room.models[room.instances[5].model as usize].clone();
        for p in &mut taller.collision.as_mut().unwrap().positions {
            p.y *= 2.0;
        }
        room.models.push(taller);
        room.breakables = vec![Breakable {
            placement: PlacementRef::Static(5),
            phases: vec![room.models.len() as u32 - 1],
            moving: Vec::new(),
        }];
        let ranges = breakable_triangles(&room).unwrap();
        let mut world = build_static(&room).unwrap();
        // A grid of rays over the whole room.
        let heights = |world: &QueryWorld| -> Vec<Option<f32>> {
            (-40..=40)
                .flat_map(|x| (-40..=40).map(move |z| (x, z)))
                .map(|(x, z)| down_from(x as f32 * 0.25, z as f32 * 0.25, world))
                .collect()
        };
        let new = heights(&world);
        world.set_static_solid(&[(ranges[0][0].clone(), false), (ranges[0][1].clone(), true)]);
        world.set_dynamic(vec![DynamicCollider {
            id: ColliderId(1),
            layers: Layers::ALL,
            shape: Shape::Sphere { radius: 1.0 },
            position: Vec3::new(0.0, 1.0, 6.0),
            material: PhysMaterialId(0),
        }]);
        assert_ne!(heights(&world), new, "it was played in");
        as_built(&room, &mut world).unwrap();
        assert_eq!(heights(&world), new);
        // Twice is the same as once, and so is one nothing broke in.
        as_built(&room, &mut world).unwrap();
        assert_eq!(heights(&world), new);
    }
}
