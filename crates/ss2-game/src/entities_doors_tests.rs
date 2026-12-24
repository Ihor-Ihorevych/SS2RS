use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::query::ColliderId;
use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
use ss2_sim::EntityId;
use ss2_world::scene::{AnimKey, BoneTrack, SkeletalAnimation};

use super::DoorBody;
use crate::entities::GameplayWorld;
use crate::mechanisms::DoorRuntime;
use crate::prop_hulls::{HullKind, TemplateHull};

/// A door of one leaf whose clip `Open` slides it 4 m along +X in one second.
fn sliding_door(world: &mut GameplayWorld, locked: bool, detector: bool) -> EntityId {
    let id = EntityId::from_u64(7);
    let mut body = DoorBody {
        stretch: Vec3::ONE,
        hulls: Vec::new(),
        template: vec![TemplateHull {
            kind: HullKind::Box { half: Vec3::ONE },
            position: Vec3::new(0.0, 1.0, 0.0),
            rotation: Quat::IDENTITY,
            part: "Leaf".to_string(),
            body: true,
            hinged: false,
        }],
        at: Vec3::ZERO,
        turn: Quat::IDENTITY,
        rig: None,
        posed: None,
        detector,
        reach: Default::default(),
        model_box: None,
    };
    body.pose();
    world.door_bodies.insert(id, body);
    world.doors.insert(id, DoorRuntime::new(locked, 1.0, false));
    world.set_door_collision(true);
    let skeleton = SkeletonData::new(vec![SkeletonBone {
        id: 0,
        parent: None,
        rest: BoneTransform::IDENTITY,
        inverse_bind: Mat4::IDENTITY,
    }])
    .unwrap()
    .with_bone_names(["Leaf"])
    .unwrap();
    let key = |time: f32, x: f32| AnimKey {
        time,
        value: [x, 0.0, 0.0],
    };
    let open = SkeletalAnimation {
        name: "Open".into(),
        duration: 1.0,
        tracks: vec![BoneTrack {
            bone: 0,
            translations: vec![key(0.0, 0.0), key(1.0, 4.0)],
            rotations: Vec::new(),
        }],
    };
    world.set_door_rig(id, &skeleton, &open);
    id
}

fn leaf_x(world: &GameplayWorld, id: EntityId) -> Vec<f32> {
    world
        .colliders()
        .iter()
        .filter(|c| c.id == ColliderId(id.to_u64()))
        .map(|c| c.position.x)
        .collect()
}

/// T09-177: the doorway closes as the leaf slides, not at once.
#[test]
fn a_door_s_hull_slides_with_its_openness() {
    let mut world = GameplayWorld::new();
    let id = sliding_door(&mut world, false, true);
    assert_eq!(leaf_x(&world, id), [0.0]);
    world.door_open(id);
    world.think_mechanisms(1.0);
    assert_eq!(
        leaf_x(&world, id),
        [4.0],
        "open: in its pocket, still solid"
    );
    world.doors.get_mut(&id).unwrap().do_closing();
    world.think_mechanisms(0.25);
    assert_eq!(leaf_x(&world, id), [3.0], "closing: the gap is still there");
}

#[test]
fn only_a_shut_door_no_touch_opens_says_it_is_locked() {
    for (locked, detector, says) in [
        (true, true, true),
        (false, false, true),
        (false, true, false),
    ] {
        let mut world = GameplayWorld::new();
        let id = sliding_door(&mut world, locked, detector);
        let hit = ColliderId(id.to_u64());
        assert_eq!(world.locked_door(hit), says, "{locked} {detector}");
        world.door_open(id);
        world.think_mechanisms(0.5);
        assert!(!world.locked_door(hit), "not while it moves or is open");
    }
}

/// T07-069: a body on the leaf of a sliding door goes with it; one on any other collider is not a
/// door's rider.
#[test]
fn a_walker_on_a_sliding_leaf_is_carried_by_it() {
    let mut world = GameplayWorld::new();
    let id = sliding_door(&mut world, false, true);
    let feet = Vec3::new(0.5, 2.0, 0.0);
    let riding = world
        .door_rider_on(Some(ColliderId(id.to_u64())), feet)
        .expect("the leaf is a door's hull");
    assert_eq!(world.door_rider_on(Some(ColliderId(99)), feet), None);
    assert_eq!(world.door_rider_on(None, feet), None);
    // Shut, nothing moves.
    let (to, riding) = world.carry_door_rider(riding, feet).unwrap();
    assert_eq!(to, feet);
    // A quarter of the way open: the leaf slid 1 m (4 m in a second), and so did the feet.
    world.door_open(id);
    world.think_mechanisms(0.25);
    let (to, riding) = world.carry_door_rider(riding, feet).unwrap();
    assert!((to.x - 1.5).abs() < 0.01 && to.y == 2.0, "{to}");
    // The same call again from the new place carries nothing more.
    let (again, _) = world.carry_door_rider(riding, to).unwrap();
    assert!((again - to).length() < 1e-4, "{again}");
}

/// T09-806: over every level, how many doors get the box of their model, and which of them
/// detect on one side only. Run by name with `--nocapture`.
#[test]
fn door_boxes_over_the_levels() {
    use ss2_vfs::Vfs as _;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut models = std::collections::BTreeMap::new();
    let [mut doors, mut boxed, mut ball, mut none] = [0_usize; 4];
    for level in &ss2_vfs::levels::discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        world.spawn_records(&records);
        let ids: Vec<EntityId> = world.doors.keys().copied().collect();
        for id in ids {
            doors += 1;
            let path = world.door_placement(id).and_then(|p| p.model_path.clone());
            let bounds = path.and_then(|path| {
                *models.entry(path.clone()).or_insert_with(|| {
                    let model = ss2_world::load::load_standalone_model(
                        &vfs,
                        &ss2_vfs::VfsPath::new(&path).ok()?,
                        &ss2_world::load::LoadOptions::default(),
                    )
                    .ok()?;
                    let animated = model.skinned.as_ref();
                    match animated.filter(|s| !s.animations.is_empty()) {
                        Some(skinned) => skinned.bounds(),
                        None => model
                            .model
                            .parts
                            .iter()
                            .filter_map(|p| p.mesh.bounds())
                            .reduce(|a, b| {
                                ss2_render_api::Aabb::new(a.min.min(b.min), a.max.max(b.max))
                            }),
                    }
                })
            });
            if let Some(b) = bounds {
                world.set_door_model_bounds(id, b.min, b.max);
            }
            let reach = world.door_bodies[&id].reach();
            let Some(area) = world.triggers.area(id) else {
                none += 1;
                if !reach.none() {
                    println!("{} {id:?}: sides set but the box has no depth", level.id);
                }
                continue;
            };
            let crate::triggers::AreaShape::Box {
                half_extents,
                rotation,
            } = area.shape
            else {
                ball += 1;
                println!("{} {id:?}: no model box, keeps the ball", level.id);
                continue;
            };
            boxed += 1;
            if reach.one_sided() {
                let door = world.door_placement(id).unwrap().position;
                let start = world.player_starts().first().map(|s| {
                    let l = rotation.inverse() * (s.position - door);
                    (l.z, l.length())
                });
                println!(
                    "{} {id:?}: {} only, locked {}, players only {}, size {:?}, at {door:?}, \
                     first start (z in door axes, distance) {start:?}",
                    level.id,
                    reach.side(),
                    world.doors[&id].locked,
                    world.doors[&id].players_only,
                    half_extents * 2.0,
                );
            }
        }
    }
    println!("doors {doors}: box {boxed}, ball {ball}, no hull {none}");
    assert!(boxed > 0);
}
