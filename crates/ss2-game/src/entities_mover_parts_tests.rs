//! Tests of the placements a mover carries (roadmap T07-059): they leave the baked set, their matrix
//! and their collision follow the mover, the walker stands on them, and the whole is deterministic.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_render_api::Transform as PlacementTransform;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;

/// The serial the platform's entity carries in the world and its placement carries in the scene.
const SERIAL: u32 = 700;
/// Where the platform is baked: a 4 x 0.4 x 4 slab, top at y = 0.4.
const PLATFORM_AT: Vec3 = Vec3::new(0.0, 0.2, 0.0);

/// A one-second linear lift from the origin to `(0, 4, 0)`.
fn lift_animation() -> Animation {
    Animation {
        name: "Up".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: vec![TranslationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            inverse_bone_length: 0.0,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 0.0, 0.0],
                },
                Key {
                    frame: 30,
                    value: [0.0, 4.0, 0.0],
                },
            ],
        }],
        rotations: vec![RotationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 0.0, 0.0, 1.0],
                },
                Key {
                    frame: 30,
                    value: [0.0, 0.0, 0.0, 1.0],
                },
            ],
        }],
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

/// A mover at the origin, the platform's entity parented to it, a railing parented to the platform
/// (carried too), a wall and a prop parented to the wall (carried by nothing).
fn records() -> Vec<Record> {
    let mover = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SAnimatedMoverEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1));
    let platform = Record {
        parent: Some(1),
        placement: Some(Transform::from_translation(PLATFORM_AT.to_array())),
        ..Record::new(2, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(SERIAL.into()));
    let railing = Record {
        parent: Some(2),
        placement: Some(Transform::from_translation([0.0, 1.0, 0.0])),
        ..Record::new(3, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(701));
    let wall = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(4, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(702));
    let prop = Record {
        parent: Some(4),
        ..Record::new(5, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(703));
    vec![mover, platform, railing, wall, prop]
}

/// The test room with the platform added as a placement of its unit cube.
fn scene() -> LevelScene {
    let mut scene = LevelScene::test_room();
    let mut platform = scene.instances[5];
    platform.transform = PlacementTransform {
        translation: PLATFORM_AT,
        rotation: Quat::IDENTITY,
        scale: Vec3::new(4.0, 0.4, 4.0),
    };
    platform.collidable = true;
    platform.lightmap = None;
    platform.entity = Some(SERIAL);
    scene.instances.push(platform);
    scene
}

struct Rig {
    scene: LevelScene,
    world: GameplayWorld,
    physics: QueryWorld,
    mover: EntityId,
}

/// A rig with the platform detached and registered (`detach` false: left baked in the scene).
fn rig(detach: bool) -> Rig {
    let mut scene = scene();
    if detach {
        let serials = mover_child_serials(&records());
        assert_eq!(scene.detach_entities(&serials), 1);
    }
    let mut physics = build_static(&scene).unwrap();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records());
    let mover = report.entities[0].1.unwrap();
    world.set_mover_envelope(mover, lift_animation());
    world.register_mover_parts(&scene);
    physics.set_dynamic(world.colliders());
    Rig {
        scene,
        world,
        physics,
        mover,
    }
}

/// Where a ray from high above `(x, z)` first lands, and whether on a moving collider.
fn top_below(physics: &QueryWorld, x: f32, z: f32) -> Option<(f32, bool)> {
    let ray = Ray::new(Vec3::new(x, 30.0, z), Vec3::NEG_Y).unwrap();
    physics
        .raycast(&ray, 100.0, &QueryFilter::default())
        .map(|h| (h.point.y, h.collider.is_some()))
}

#[test]
fn the_serials_of_what_a_mover_carries_follow_the_parents_through_other_parents() {
    let serials = mover_child_serials(&records());
    assert_eq!(serials.into_iter().collect::<Vec<_>>(), vec![SERIAL, 701]);
}

#[test]
fn a_carried_placement_leaves_the_baked_set_and_the_static_collision() {
    let baked = rig(false);
    let moved = rig(true);
    assert_eq!(moved.scene.instances.len() + 1, baked.scene.instances.len());
    assert_eq!(moved.scene.movable.instances.len(), 1);
    assert!(
        moved
            .scene
            .instances
            .iter()
            .all(|i| i.entity != Some(SERIAL))
    );
    // Left baked, the platform is part of the static world (no collider, top at 0.4); detached it is
    // a moving collider on the same spot.
    let (y, moving) = top_below(&baked.physics, 0.0, 0.0).unwrap();
    assert!((y - 0.4).abs() < 1e-4 && !moving, "{y} {moving}");
    let (y, moving) = top_below(&moved.physics, 0.0, 0.0).unwrap();
    assert!((y - 0.4).abs() < 1e-4 && moving, "{y} {moving}");
    assert_eq!(moved.world.mover_part_count(), 1);
    assert_eq!(moved.world.mover_parts_carried(), 1);
    assert_eq!(moved.world.mover_carried_entities(), 2);
}

#[test]
fn a_carried_placement_draws_and_collides_at_the_moved_placement() {
    let mut rig = rig(true);
    let baked = rig.scene.movable.instances[0].transform.matrix();
    assert!(rig.world.mover_part_matrix(0).abs_diff_eq(baked, 1e-5));
    rig.world.mover_play(rig.mover, 1.0);
    rig.world.think_mechanisms(0.5);
    rig.physics.set_dynamic(rig.world.colliders());
    // Halfway up the 4 m lift: drawn 2 m higher ...
    let live = rig.world.mover_part_matrix(0);
    let lifted = Mat4::from_translation(Vec3::Y * 2.0) * baked;
    assert!(live.abs_diff_eq(lifted, 1e-3), "{live:?} vs {lifted:?}");
    // ... and the platform's top is where it is drawn, the floor beside it is where it was.
    let (y, moving) = top_below(&rig.physics, 0.0, 0.0).unwrap();
    assert!(moving && (y - 2.4).abs() < 1e-3, "{y}");
    assert_eq!(top_below(&rig.physics, 3.0, 3.0).map(|(y, _)| y), Some(0.0));
    // Past the end of the lift it stays at the top.
    rig.world.think_mechanisms(5.0);
    rig.physics.set_dynamic(rig.world.colliders());
    assert!((top_below(&rig.physics, 0.0, 0.0).unwrap().0 - 4.4).abs() < 1e-3);
}

#[test]
fn the_walker_stands_on_the_platform_wherever_it_is() {
    let mut rig = rig(true);
    let cfg = WalkConfig::PROVISIONAL;
    let gravity = rig.scene.gravity;
    let idle = WalkInput::default();
    let settle = |rig: &Rig, walker: &mut Walker| {
        for _ in 0..90 {
            walker.step(&rig.physics, &cfg, gravity, &idle, 1.0 / 60.0);
        }
    };
    // Dropped onto the platform at its rest placement, the walker stands on it, not on the floor.
    let mut walker = Walker::new(Vec3::new(0.0, 1.5, 0.0));
    settle(&rig, &mut walker);
    assert!(
        walker.grounded && (walker.position.y - 0.4).abs() < 0.02,
        "{:?}",
        walker.position
    );
    // The platform goes to the top of its lift; a walker dropped over it now lands 4 m higher (it
    // would fall to the floor if the platform's collision stayed where it was baked).
    rig.world.mover_play(rig.mover, 1.0);
    rig.world.think_mechanisms(2.0);
    rig.physics.set_dynamic(rig.world.colliders());
    let mut walker = Walker::new(Vec3::new(0.0, 6.0, 0.0));
    settle(&rig, &mut walker);
    assert!(
        walker.grounded && (walker.position.y - 4.4).abs() < 0.02,
        "{:?}",
        walker.position
    );
    // Beside the platform the floor is still the floor.
    let mut walker = Walker::new(Vec3::new(6.0, 6.0, -7.0));
    settle(&rig, &mut walker);
    assert!(walker.grounded && walker.position.y.abs() < 0.02);
}

#[test]
fn the_platform_is_on_the_platform_layer_only() {
    let rig = rig(true);
    let colliders = rig.world.colliders();
    assert!(!colliders.is_empty());
    assert!(colliders.iter().all(|c| c.layers == Layers::PLATFORM));
    // The platform is a closed slab: its boxes are its top and bottom, not a solid block (the real top and
    // bottom of the 0.4 m slab).
    assert!(colliders.len() < 20, "{}", colliders.len());
}

#[test]
fn carrying_is_deterministic() {
    let run = || {
        let mut rig = rig(true);
        rig.world.mover_play_loop(rig.mover, 1.0);
        let mut seen = Vec::new();
        for dt in [0.016, 0.3, 0.9, 1.4, 0.016] {
            rig.world.think_mechanisms(dt);
            seen.push((
                rig.world.mover_part_matrix(0),
                rig.world
                    .colliders()
                    .iter()
                    .map(|c| c.position)
                    .collect::<Vec<_>>(),
            ));
        }
        seen
    };
    assert_eq!(run(), run());
}

#[test]
fn a_part_nothing_carries_stays_where_it_was_baked() {
    let mut scene = scene();
    scene.instances.last_mut().unwrap().entity = Some(999);
    scene.detach_entities(&std::iter::once(999).collect());
    let mut world = GameplayWorld::new();
    world.spawn_records(&records());
    world.register_mover_parts(&scene);
    assert_eq!(world.mover_part_count(), 1);
    assert_eq!(world.mover_parts_carried(), 0);
    let baked = scene.movable.instances[0].transform.matrix();
    world.think_mechanisms(1.0);
    assert_eq!(world.mover_part_matrix(0), baked);
    // It still collides, where it stands.
    assert!(!world.colliders().is_empty());
}

#[test]
fn a_substitute_takes_the_broken_models_place() {
    let mut scene = scene();
    let mut model = *scene.instances.last().unwrap();
    model.entity = Some(7);
    *scene.instances.last_mut().unwrap() = model;
    let mut stands_in = scene.models[model.model as usize].clone();
    stands_in.name = "broken.mdl".into();
    scene.models.push(stands_in);
    scene.instances.push(ss2_world::scene::Instance {
        model: scene.models.len() as u32 - 1,
        ..model
    });
    scene.detach_entities(&std::iter::once(7).collect());
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(7))]);
    let id = report.entities[0].1.unwrap();
    world.register_mover_parts(&scene);
    let first = scene.models[model.model as usize].name.clone();
    let phase = |model: String| crate::props::PhaseData {
        model,
        custom: None,
        breaks: true,
    };
    let around = ss2_render_api::Aabb::new(Vec3::ZERO, Vec3::ONE);
    world.register_static_breakables(vec![crate::entities::StaticSetup {
        stretch: 1.0,
        serial: 7,
        phases: vec![phase(first), phase("broken.mdl".into())],
        bounds: vec![around, around],
        triangles: Vec::new(),
        scene_index: None,
    }]);
    let nothing = Mat4::from_scale(Vec3::ZERO);
    let baked = model.transform.matrix();
    assert_eq!(world.mover_part_matrix(0), baked);
    assert_eq!(world.mover_part_matrix(1), nothing);
    let boxes = world.colliders().len();

    world.action_for_test(
        crate::macros::MacroValue::Entity(id),
        "macDestroyOnePhase",
        &[],
    );
    assert_eq!(world.mover_part_matrix(0), nothing);
    assert_eq!(world.mover_part_matrix(1), baked);
    assert_eq!(world.colliders().len(), boxes, "one collides at a time");
}
