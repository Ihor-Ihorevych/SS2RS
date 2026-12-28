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
    // T06-068: what hangs on it (a flare) has gone up with it.
    let moved = rig.world.hung_on_static(SERIAL).expect("still there");
    assert!(
        moved.abs_diff_eq(Mat4::from_translation(Vec3::Y * 2.0), 1e-3),
        "{moved:?}"
    );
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
fn the_walker_standing_on_the_lift_is_carried_up_with_it() {
    let mut rig = rig(true);
    let cfg = WalkConfig::PROVISIONAL;
    let gravity = rig.scene.gravity;
    let mut walker = Walker::new(Vec3::new(0.0, 1.5, 0.0));
    for _ in 0..90 {
        walker.step(
            &rig.physics,
            &cfg,
            gravity,
            &WalkInput::default(),
            1.0 / 60.0,
        );
    }
    assert!(walker.grounded && (walker.position.y - 0.4).abs() < 0.02);
    // The part the feet are on.
    let mut riding = rig
        .world
        .rider_on(walker.ground_collider())
        .expect("the platform is a mover's part");
    // The lift goes up; every tick the walker is carried the way the play session does it, and
    // after the lift has reached its top the walker is on top of it, not left at the bottom.
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..180 {
        rig.world.think_mechanisms(1.0 / 60.0);
        rig.physics.set_dynamic(rig.world.colliders());
        let (to, now) = rig
            .world
            .carry_rider(riding, walker.position)
            .expect("the part is still there");
        walker.ride(&rig.physics, &cfg, to - walker.position);
        riding = now;
        walker.step(
            &rig.physics,
            &cfg,
            gravity,
            &WalkInput::default(),
            1.0 / 60.0,
        );
        assert!(walker.grounded, "left the lift at {}", walker.position);
    }
    assert!(
        (walker.position.y - 4.4).abs() < 0.05,
        "{}",
        walker.position
    );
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

/// A platform that only tells of hits, or breaks, is still a platform to ride: its boxes are hit as
/// the entity itself.
#[test]
fn a_platform_that_tells_of_hits_still_carries_the_walker() {
    let mut rig = rig(true);
    let id = rig.world.flow.static_serial[&SERIAL];
    let around = ss2_render_api::Aabb::new(Vec3::ZERO, Vec3::ONE);
    rig.world
        .register_static_breakables(vec![crate::entities::StaticSetup {
            stretch: 1.0,
            serial: SERIAL,
            phases: vec![crate::props::PhaseData {
                model: rig.world.mover_parts.parts[0].model.clone(),
                custom: None,
                breaks: true,
            }],
            bounds: vec![around],
            triangles: Vec::new(),
            scene_index: None,
        }]);
    rig.physics.set_dynamic(rig.world.colliders());
    let ground = rig.world.static_collider(id).unwrap();
    assert!(rig.world.colliders().iter().any(|c| c.id == ground));
    assert_eq!(rig.world.rider_on(Some(ground)).map(|r| r.part), Some(0));
    let riding = rig
        .world
        .riding_at(&rig.physics, Some(Vec3::new(0.0, 0.4, 0.0)), None, None);
    assert_eq!(riding.map(|r| r.part), Some(0));
}

// ---- T07-061: what stands on a part rides with it ------------------------------------------------

/// Make the platform of `rig` one that breaks or tells of hits: its boxes then carry the entity's
/// collider.
fn make_the_platform_breakable(rig: &mut Rig) {
    rig.world
        .register_static_breakables(vec![crate::entities::StaticSetup {
            stretch: 1.0,
            serial: SERIAL,
            phases: vec![crate::props::PhaseData {
                model: rig.world.mover_parts.parts[0].model.clone(),
                custom: None,
                breaks: true,
            }],
            bounds: vec![ss2_render_api::Aabb::new(Vec3::ZERO, Vec3::ONE)],
            triangles: Vec::new(),
            scene_index: None,
        }]);
    rig.physics.set_dynamic(rig.world.colliders());
}

/// T07-101: a world that is given only what has moved holds what one that is given all of it holds, whatever became of
/// the parts in between.
#[test]
fn a_world_that_keeps_what_stands_still_holds_the_same_colliders() {
    let mut rig = rig_with(vec![item_at(20, Vec3::new(0.5, 1.0, 0.5))]).0;
    let mut kept = QueryWorld::new();
    let mut same = |world: &GameplayWorld, when: &str| -> Vec<Vec3> {
        world.place_colliders(&mut kept);
        let mut whole = QueryWorld::new();
        whole.set_dynamic(world.colliders());
        let sorted = |w: &QueryWorld| {
            let mut all: Vec<_> = w.moving().iter().copied().collect();
            all.sort_by_key(|c| c.id);
            all
        };
        assert_eq!(sorted(&kept), sorted(&whole), "{when}");
        sorted(&kept).iter().map(|c| c.position).collect()
    };
    let at_rest = same(&rig.world, "at rest");
    assert!(!at_rest.is_empty());
    rig.world.mover_play(rig.mover, 1.0);
    for step in 0..20 {
        rig.world.think_mechanisms(0.06);
        let now = same(&rig.world, "on its way");
        assert_ne!(now, at_rest, "{step}");
    }
    let up = same(&rig.world, "at the top");
    assert_eq!(same(&rig.world, "and again"), up);
    make_the_platform_breakable(&mut rig);
    same(&rig.world, "hit as its entity");
    // A saved game brings parts of its own.
    let bytes = rmp_serde::to_vec_named(&rig.world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(&rig.world);
    loaded.mover_parts.parts[0].boxes = Arc::from([Aabb::new(Vec3::ZERO, Vec3::ONE)]);
    let theirs = same(&loaded, "of a saved game");
    assert_ne!(theirs, up);
    assert_eq!(same(&rig.world, "back in this one"), up);
    // And so does another level.
    let mut scene = scene();
    scene.instances.last_mut().unwrap().transform.scale *= 2.0;
    scene.detach_entities(&mover_child_serials(&records()));
    rig.world.register_mover_parts(&scene);
    assert_ne!(same(&rig.world, "registered anew"), up);
    let entity = rig.world.mover_parts.parts[0].entity.unwrap();
    rig.world.flow.hidden.insert(entity);
    assert!(same(&rig.world, "gone").len() < up.len());
}

/// T09-855: a character rides a platform that breaks or tells of hits, as the player does.
#[test]
fn a_puppet_rides_up_on_a_platform_that_breaks() {
    let (mut rig, spawned) = rig_with(vec![puppet_at(10, Vec3::new(1.0, 1.5, -1.0))]);
    let id = spawned[0];
    make_the_platform_breakable(&mut rig);
    for _ in 0..60 {
        tick(&mut rig);
    }
    let landed = rig.world.puppet(id).unwrap();
    assert_eq!(landed.ground.platform(), Some(0), "{:?}", landed.position);
    let from = landed.position.y;
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..120 {
        tick(&mut rig);
    }
    let after = rig.world.puppet(id).unwrap().position.y;
    assert!(after > from + 1.0, "{from} -> {after}");
}

const DT: f32 = 1.0 / 60.0;

/// A puppet that only stands (nobody to chase).
fn puppet_at(id: u32, at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn item_at(id: u32, at: Vec3) -> Record {
    let class = "SHealthItemMEntity";
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// [`rig`] (detached) with `extra` spawned together with the mover and its parts.
fn rig_with(extra: Vec<Record>) -> (Rig, Vec<EntityId>) {
    let mut scene = scene();
    scene.detach_entities(&mover_child_serials(&records()));
    let mut physics = build_static(&scene).unwrap();
    let mut world = GameplayWorld::new();
    let mut all = records();
    let first = all.len();
    all.extend(extra);
    let report = world.spawn_records(&all);
    let mover = report.entities[0].1.unwrap();
    let spawned = report.entities[first..]
        .iter()
        .map(|(_, id)| id.unwrap())
        .collect();
    world.set_mover_envelope(mover, lift_animation());
    world.register_mover_parts(&scene);
    physics.set_dynamic(world.colliders());
    let rig = Rig {
        scene,
        world,
        physics,
        mover,
    };
    (rig, spawned)
}

/// One game tick in `PlaySession::update`'s order: the mechanisms, the moving colliders, the items,
/// the puppets.
fn tick(rig: &mut Rig) {
    rig.world.think_mechanisms(DT);
    rig.physics.set_dynamic(rig.world.colliders());
    rig.world.step_items(&rig.physics, DT);
    let far = [Vec3::new(500.0, 0.0, 500.0)];
    rig.world
        .think_ai(&rig.physics, &far, &crate::ai::AiProfile::default(), DT);
}

fn item_position(world: &GameplayWorld, id: EntityId) -> Vec3 {
    world
        .alive_items()
        .find(|i| i.entity == id)
        .map(|i| i.position)
        .unwrap()
}

#[test]
fn a_parts_collider_is_known_as_that_part_and_nothing_else_is() {
    let rig = rig(true);
    let colliders = rig.world.colliders();
    assert!(
        colliders
            .iter()
            .all(|c| mover_part_of_collider(c.id) == Some(0))
    );
    assert_eq!(mover_part_of_collider(ColliderId(rig.mover.to_u64())), None);
    assert_eq!(mover_part_of_collider(ColliderId(0)), None);
}

#[test]
fn a_puppet_on_the_platform_stands_on_it_and_rides_up_with_it() {
    let (mut rig, spawned) = rig_with(vec![puppet_at(10, Vec3::new(1.0, 1.5, -1.0))]);
    let id = spawned[0];
    for _ in 0..60 {
        tick(&mut rig);
    }
    // It landed on the platform's top, not on the floor under it.
    let landed = rig.world.puppet(id).unwrap();
    assert!(
        (landed.position - Vec3::new(1.0, 0.4, -1.0)).length() < 1e-3,
        "{:?}",
        landed.position
    );
    assert_eq!(landed.ground.platform(), Some(0));
    // Half a second into the one-second, 4 m lift: 2 m up with it, where it stood on it, and its model
    // with it.
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..30 {
        tick(&mut rig);
    }
    let top = rig.world.mover_part_matrix(0).w_axis.y + 0.2;
    let riding = rig.world.puppet(id).unwrap();
    assert!((top - 2.4).abs() < 0.1, "{top}");
    assert!(
        (riding.position - Vec3::new(1.0, top, -1.0)).length() < 1e-3,
        "{:?} on {top}",
        riding.position
    );
    assert_eq!(riding.model_transform.w_axis.truncate(), riding.position);
    // To the top and staying there.
    for _ in 0..60 {
        tick(&mut rig);
    }
    let up = rig.world.puppet(id).unwrap().position;
    assert!((up - Vec3::new(1.0, 4.4, -1.0)).length() < 1e-3, "{up:?}");
}

#[test]
fn a_puppet_beside_the_platform_does_not_ride() {
    let (mut rig, spawned) = rig_with(vec![puppet_at(10, Vec3::new(6.0, 1.0, -7.0))]);
    let id = spawned[0];
    for _ in 0..60 {
        tick(&mut rig);
    }
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..90 {
        tick(&mut rig);
    }
    let p = rig.world.puppet(id).unwrap();
    assert_eq!(p.ground.platform(), None);
    assert!(
        (p.position - Vec3::new(6.0, 0.0, -7.0)).length() < 1e-3,
        "{:?}",
        p.position
    );
}

#[test]
fn an_item_on_the_platform_rides_up_with_it_and_is_picked_where_it_is() {
    let (mut rig, spawned) = rig_with(vec![item_at(10, Vec3::new(-1.0, 1.5, 1.0))]);
    let id = spawned[0];
    for _ in 0..90 {
        tick(&mut rig);
    }
    let rest = item_position(&rig.world, id);
    assert!(
        (rest.y - 0.4).abs() < 0.05 && rest.x == -1.0 && rest.z == 1.0,
        "{rest:?}"
    );
    let revision = rig.world.items_revision();
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..120 {
        tick(&mut rig);
    }
    let up = item_position(&rig.world, id);
    assert!(
        (up - (rest + Vec3::Y * 4.0)).length() < 0.05,
        "{up:?} from {rest:?}"
    );
    assert!(rig.world.items_revision() > revision);
    // What a pickup and the draw read is where it is.
    assert!(rig.world.item_positions().any(|p| p == up));
    let drawn = rig
        .world
        .alive_items()
        .find(|i| i.entity == id)
        .unwrap()
        .model_transform
        .w_axis
        .truncate();
    assert!((drawn - up).length() < 1e-4, "{drawn:?} {up:?}");
}

#[test]
fn riding_is_deterministic() {
    let run = || {
        let (mut rig, spawned) = rig_with(vec![
            puppet_at(10, Vec3::new(1.0, 1.5, -1.0)),
            item_at(11, Vec3::new(-1.0, 1.5, 1.0)),
        ]);
        rig.world.mover_play_loop(rig.mover, 1.0);
        let mut seen = Vec::new();
        for _ in 0..150 {
            tick(&mut rig);
            seen.push((
                rig.world.puppet(spawned[0]).unwrap().position,
                item_position(&rig.world, spawned[1]),
            ));
        }
        seen
    };
    assert_eq!(run(), run());
}

/// [`lift_animation`] turned into a one-second slide 3 m along +x.
fn slide_animation() -> Animation {
    let mut anim = lift_animation();
    anim.translations[0].keys[1].value = [3.0, 0.0, 0.0];
    anim
}

#[test]
fn a_platform_that_slides_carries_a_puppet_and_an_item_sideways() {
    let (mut rig, spawned) = rig_with(vec![
        puppet_at(10, Vec3::new(1.0, 1.5, -1.0)),
        item_at(11, Vec3::new(-1.0, 1.5, 1.0)),
    ]);
    rig.world.set_mover_envelope(rig.mover, slide_animation());
    for _ in 0..90 {
        tick(&mut rig);
    }
    let item_rest = item_position(&rig.world, spawned[1]);
    rig.world.mover_play(rig.mover, 1.0);
    for _ in 0..90 {
        tick(&mut rig);
    }
    // Both went 3 m with it (the item, at x = -1, would be off the moved platform and on the floor
    // if it were left where it lay).
    let puppet = rig.world.puppet(spawned[0]).unwrap().position;
    assert!(
        (puppet - Vec3::new(4.0, 0.4, -1.0)).length() < 1e-3,
        "{puppet:?}"
    );
    let item = item_position(&rig.world, spawned[1]);
    assert!(
        (item - (item_rest + Vec3::X * 3.0)).length() < 0.05,
        "{item:?} from {item_rest:?}"
    );
}

/// T09-248: a loose prop lying on a platform goes with it, sideways and up; one that nobody has
/// taken or hit has no body of its own and stays where the level put it.
#[test]
fn a_platform_carries_the_loose_prop_that_lies_on_it() {
    use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, TemplateHull};
    const STONE: &str = "Models/Stone.mdl";
    for (animation, by) in [
        (slide_animation(), Vec3::X * 3.0),
        (lift_animation(), Vec3::Y * 4.0),
    ] {
        let stone = |id, x: f32, z: f32| {
            Record {
                placement: Some(Transform::from_translation([x, 1.0, z])),
                ..Record::new(id, "SPropEntity")
            }
            .member("SPropEntity", "200", RecordValue::File(STONE.into()))
        };
        let (mut rig, ids) = rig_with(vec![stone(10, -1.0, 0.0), stone(11, 1.0, 1.5)]);
        let mechanism = PropMechanism {
            hulls: vec![TemplateHull {
                kind: HullKind::Box {
                    half: Vec3::splat(0.2),
                },
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                part: String::new(),
                body: true,
                hinged: false,
            }],
            hinge: None,
            slider: None,
            mass: 20.0,
        };
        rig.world
            .prop_mechanisms
            .insert((STONE.into(), DEFAULT_MECHANISM.into()), Ok(mechanism));
        for &id in &ids {
            let mut prop = rig.world.props.remove(&id).unwrap();
            rig.world.fit_prop(&mut prop);
            rig.world.props.insert(id, prop);
        }
        // Only the first has been in somebody's hands.
        let at = rig.world.prop(ids[0]).unwrap().position;
        rig.world.props.get_mut(&ids[0]).unwrap().loose = Some(
            crate::free_body::FreeBody::new(at, false)
                .with_own_collider(ColliderId(ids[0].to_u64())),
        );
        rig.world.set_mover_envelope(rig.mover, animation);
        let run = |rig: &mut Rig| {
            for _ in 0..90 {
                tick(rig);
                rig.world.step_props(&rig.physics, DT);
            }
        };
        run(&mut rig);
        let rest = rig.world.prop(ids[0]).unwrap().position;
        assert!((rest.y - 0.6).abs() < 0.03, "on the platform: {rest:?}");
        rig.world.mover_play(rig.mover, 1.0);
        run(&mut rig);
        let now = rig.world.prop(ids[0]).unwrap().position;
        assert!(now.distance(rest + by) < 0.05, "{now:?} from {rest:?}");
        let other = rig.world.prop(ids[1]).unwrap().position;
        assert_eq!(other, Vec3::new(1.0, 1.0, 1.5));
    }
}

/// T09-641: a detector area the data parents to a mover goes up with it (the bird platform of
/// `5_6_skyislands`' last arena carries the area that takes the player off), and one parented to
/// nothing stays.
#[test]
fn a_detector_area_that_a_mover_carries_goes_up_with_it() {
    let mut records = records();
    for (id, parent) in [(10, Some(2)), (11, None)] {
        records.push(Record {
            parent,
            placement: Some(Transform::from_translation([0.0, 1.0, 0.0])),
            ..Record::new(id, "CDetectorAreaEntity")
        });
    }
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let mover = report.entities[0].1.unwrap();
    world.set_mover_envelope(mover, lift_animation());
    let areas: Vec<_> = report
        .entities
        .iter()
        .filter_map(|(_, e)| e.filter(|e| world.trigger_areas().any(|(a, _)| a == *e)))
        .collect();
    assert_eq!(areas.len(), 2);
    let y = |world: &GameplayWorld, id| {
        world
            .trigger_areas()
            .find(|(a, _)| *a == id)
            .unwrap()
            .1
            .position
            .y
    };
    let before = (y(&world, areas[0]), y(&world, areas[1]));
    world.mover_play(mover, 1.0);
    for _ in 0..180 {
        world.think_mechanisms(1.0 / 60.0);
        world.think_triggers(1.0 / 60.0, Vec3::new(50.0, 0.0, 50.0));
    }
    let after = (y(&world, areas[0]), y(&world, areas[1]));
    assert!(
        (after.0 - before.0 - 4.0).abs() < 0.05,
        "{before:?} {after:?}"
    );
    assert!((after.1 - before.1).abs() < 1e-4, "{before:?} {after:?}");
}

/// Whether a ray going down over `(x, z)` meets the collider `(shape, position)`, and how high.
fn top_of(shape: Shape, position: Vec3, x: f32, z: f32) -> Option<f32> {
    let mut world = QueryWorld::default();
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(1),
        layers: Layers::PLATFORM,
        shape,
        position,
        material: PhysMaterialId::default(),
    }]);
    top_below(&world, x, z).map(|(y, _)| y)
}

#[test]
fn a_turned_bridge_collides_where_it_is_drawn_and_not_beside_itself() {
    // A plank 10 m long, 1 m wide and flat, an eighth of a turn about the vertical.
    let plank = Aabb::new(Vec3::new(-5.0, 0.0, -0.5), Vec3::new(5.0, 0.0, 0.5));
    let matrix = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        Vec3::Y * 2.0,
    );
    let (shape, at) = placed_box(&plank, matrix, turn_of(matrix));
    let end = matrix.transform_point3(Vec3::X * 4.5);
    let beside = matrix.transform_point3(Vec3::Z * 1.5);
    // The floor stays at the height the mesh has it.
    assert!((top_of(shape, at, end.x, end.z).unwrap() - 2.0).abs() < 1e-3);
    assert_eq!(top_of(shape, at, beside.x, beside.z), None);
}

#[test]
fn a_tilted_mirrored_and_scaled_box_keeps_its_size() {
    let cube = Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5));
    let matrix = Mat4::from_scale_rotation_translation(
        Vec3::new(-6.0, 1.0, 2.0),
        Quat::from_rotation_z(0.5),
        Vec3::Y * 5.0,
    );
    let (shape, at) = placed_box(&cube, matrix, turn_of(matrix));
    let Shape::TurnedBox { half_extents, .. } = shape else {
        panic!("{shape:?}");
    };
    assert!(half_extents.abs_diff_eq(Vec3::new(3.0, 0.5, 1.0), 1e-4));
    assert!(at.abs_diff_eq(Vec3::Y * 5.0, 1e-4));
    // The slope's surface: half a metre along its normal, met by a ray going down.
    let y = top_of(shape, at, 0.0, 0.0).unwrap();
    assert!((y - (5.0 + 0.5 / 0.5_f32.cos())).abs() < 1e-3, "{y}");
}

#[test]
fn a_part_along_the_axes_or_sheared_keeps_a_plain_box() {
    assert!(turn_of(Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)).is_none());
    let sheared = Mat4::from_scale(Vec3::new(4.0, 1.0, 1.0)) * Mat4::from_rotation_y(0.7);
    assert!(turn_of(sheared).is_none());
}

/// T09-139: a set-apart placement with hulls of its own collides with them, not with its model's mesh.
#[test]
fn a_carried_placement_collides_with_its_own_hulls() {
    let mut scene = scene();
    let platform = *scene.instances.last().unwrap();
    let mut own = scene.static_collision(&platform).unwrap().clone();
    for p in &mut own.positions {
        p.y *= 2.0;
    }
    let own = ss2_world::scene::OwnHulls {
        animated: false,
        model: platform.model,
        collision: own,
    };
    scene.own_hulls.insert(SERIAL, own);
    // What the entity turns into is of another model: these hulls are not its.
    let mut later = platform;
    later.model = u32::try_from(scene.models.len()).unwrap();
    let phase = scene.models[platform.model as usize].clone();
    scene.models.push(phase);
    let of_later = scene.static_collision(&later);
    assert_eq!(
        of_later,
        scene.models[later.model as usize].collision.as_ref()
    );
    let serials = mover_child_serials(&records());
    assert_eq!(scene.detach_entities(&serials), 1);
    let mut physics = build_static(&scene).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_records(&records());
    world.register_mover_parts(&scene);
    physics.set_dynamic(world.colliders());
    let (y, moving) = top_below(&physics, 0.0, 0.0).unwrap();
    assert!(moving && (y - 0.6).abs() < 1e-3, "{y}");
}

/// T09-855: the platform goes from under a puppet that stands still: it falls at once.
#[test]
fn a_puppet_whose_platform_goes_falls_although_it_stands_still() {
    let (mut rig, spawned) = rig_with(vec![puppet_at(10, Vec3::new(1.0, 1.5, -1.0))]);
    let id = spawned[0];
    for _ in 0..60 {
        tick(&mut rig);
    }
    assert_eq!(rig.world.puppet(id).unwrap().ground.platform(), Some(0));
    // Another phase of its destruction: the part is not there any more.
    rig.world.mover_parts.parts[0].phase = 1;
    for _ in 0..60 {
        tick(&mut rig);
    }
    let y = rig.world.puppet(id).unwrap().position.y;
    assert!(y.abs() < 1e-3, "on the floor: {y}");
}

/// [`rig_with`] a puppet that stands on the platform, or at `at`, killed there.
fn rig_with_a_corpse(at: Vec3) -> Rig {
    let (mut rig, _) = rig_with(vec![puppet_at(10, at)]);
    for _ in 0..60 {
        tick(&mut rig);
    }
    let hit = crate::projectile::DamageHit {
        impulse: None,
        amount: 300.0,
        damage_type: crate::projectile::DamageType::Punch,
        dealer: crate::play::PLAYER_TARGET,
        direction: Vec3::ZERO,
        point: at,
    };
    rig.world.damage_targets_mut()[0].receive_damage(hit);
    rig.world.sync_deaths();
    assert_eq!(rig.world.corpses().count(), 1);
    lie(&mut rig, 180);
    rig
}

fn lie(rig: &mut Rig, ticks: u32) {
    for _ in 0..ticks {
        tick(rig);
        rig.world.step_corpses(&rig.physics, DT);
    }
}

fn corpse_of(rig: &Rig) -> (Vec3, Vec3) {
    let c = rig.world.corpses().next().unwrap();
    (c.position, c.model_transform.w_axis.truncate())
}

/// T09-860: a body at rest on a lift goes up with it, and falls when the lift is gone.
#[test]
fn a_corpse_on_a_lift_goes_with_it_and_falls_when_it_is_gone() {
    let mut rig = rig_with_a_corpse(Vec3::new(1.0, 0.4, -1.0));
    let (from, model) = corpse_of(&rig);
    assert!((from.y - 0.4).abs() < 1e-2, "on the platform: {from}");
    rig.world.mover_play(rig.mover, 1.0);
    lie(&mut rig, 90);
    let (at, model_at) = corpse_of(&rig);
    assert!((at.y - 4.4).abs() < 0.05, "4 m up with it: {at}");
    assert!(
        (model_at - model - (at - from)).length() < 1e-3,
        "and drawn there"
    );
    // Another phase of its destruction: the part is not there any more.
    rig.world.mover_parts.parts[0].phase = 1;
    lie(&mut rig, 180);
    let (down, _) = corpse_of(&rig);
    assert!(down.y.abs() < 0.05, "on the floor: {down}");
}

/// T09-860: a body at rest on the level itself keeps nothing.
#[test]
fn a_corpse_beside_the_lift_keeps_nothing_and_stays() {
    let mut rig = rig_with_a_corpse(Vec3::new(6.0, 0.0, -7.0));
    let (from, _) = corpse_of(&rig);
    assert!(rig.world.corpses[0].rest.is_none());
    rig.world.mover_play(rig.mover, 1.0);
    lie(&mut rig, 90);
    assert_eq!(corpse_of(&rig).0, from);
}

/// T07-100: the player of a session who jumps on a platform that goes sideways comes down where he stood on it. The
/// platform went on alone under a player in the air: he lost its speed as his feet left it.
#[test]
fn a_player_who_jumps_on_a_moving_platform_stays_on_it() {
    let mut rig = rig(true);
    let mut sideways = lift_animation();
    sideways.translations[0].keys[1].value = [6.0, 0.0, 0.0];
    rig.world.set_mover_envelope(rig.mover, sideways);
    let mut s = crate::play::PlaySession::new(std::sync::Arc::new(rig.scene), rig.physics);
    *s.gameplay_mut() = rig.world;
    s.teleport(Vec3::new(0.0, 0.5, 0.0));
    let idle = crate::play::PlayInput::default();
    let jump = crate::play::PlayInput {
        jump: true,
        ..crate::play::PlayInput::default()
    };
    for _ in 0..60 {
        s.update(&idle, 1.0 / 60.0);
    }
    assert_eq!(s.stands_on_part(), Some(0));
    s.gameplay_mut().mover_play(rig.mover, 1.0);
    for _ in 0..4 {
        s.update(&idle, 1.0 / 60.0);
    }
    s.update(&jump, 1.0 / 60.0);
    assert!(!s.grounded());
    for _ in 0..50 {
        s.update(&idle, 1.0 / 60.0);
    }
    assert!(s.grounded() && s.stands_on_part() == Some(0));
    let on_it = s.feet()
        - s.gameplay()
            .mover_part_matrix(0)
            .transform_point3(Vec3::ZERO);
    assert!(on_it.x.abs() < 0.1, "{on_it}");
}
