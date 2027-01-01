use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::QueryWorld;
use ss2_physics::spatial::{Layers, TriMesh};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::fluids::Fluid;
use crate::free_body::Surface;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::prop_hulls::bounds_of;
use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, TemplateHull};

const BOX: &str = "Models/Box.mdl";
const HEAVY: &str = "Models/Heavy.mdl";
const DT: f32 = 1.0 / 60.0;

fn prop(id: u32, at: [f32; 3], model: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SPropEntity")
    }
    .member("SPropEntity", "200", RecordValue::File(model.into()))
}

fn cube(mass: f32) -> PropMechanism {
    PropMechanism {
        hulls: vec![TemplateHull {
            kind: HullKind::Box {
                half: Vec3::splat(0.5),
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            part: String::new(),
            body: true,
            hinged: false,
        }],
        hinge: None,
        slider: None,
        mass,
    }
}

/// Props made from `records` (1 m boxes of 100 kg, `HEAVY` ones of 600 kg) over a floor at y = 0.
fn world(records: &[Record]) -> (GameplayWorld, QueryWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let report = world.spawn_records(records);
    let ids: Vec<EntityId> = report.entities.iter().filter_map(|&(_, e)| e).collect();
    for (path, m) in [(BOX, cube(100.0)), (HEAVY, cube(600.0))] {
        world
            .prop_mechanisms
            .insert((path.into(), DEFAULT_MECHANISM.into()), Ok(m));
    }
    for id in world.props.keys().copied().collect::<Vec<_>>() {
        let mut p = world.props.remove(&id).unwrap();
        world.fit_prop(&mut p);
        world.props.insert(id, p);
    }
    let floor = TriMesh::new(
        &[
            Vec3::new(-100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, 100.0),
            Vec3::new(-100.0, 0.0, 100.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(floor, vec![Default::default(); 2])
        .unwrap();
    (world, physics, ids)
}

fn run(world: &mut GameplayWorld, physics: &mut QueryWorld, seconds: f32) {
    for _ in 0..(seconds / DT) as u32 {
        physics.set_dynamic(world.colliders());
        world.step_props(physics, DT);
    }
}

fn at(world: &GameplayWorld, id: EntityId) -> Vec3 {
    world.prop(id).unwrap().position
}

fn shot(direction: Vec3) -> DamageHit {
    DamageHit {
        impulse: None,
        amount: 10.0,
        damage_type: DamageType::Bullet,
        dealer: TargetId(1),
        direction,
        point: Vec3::ZERO,
    }
}

#[test]
fn a_shot_knocks_a_crate_along_the_floor() {
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
    let crate_ = ids[0];
    run(&mut world, &mut physics, 0.5);
    assert_eq!(
        at(&world, crate_),
        Vec3::new(0.0, 0.5, 0.0),
        "asleep until hit"
    );
    for _ in 0..4 {
        world
            .props
            .get_mut(&crate_)
            .unwrap()
            .receive_damage(shot(Vec3::X));
    }
    run(&mut world, &mut physics, 2.0);
    let now = at(&world, crate_);
    assert!(now.x > 0.2, "pushed along the shot: {now}");
    assert!((now.y - 0.5).abs() < 0.05, "back on the floor: {now}");
    assert!(now.z.abs() < 1e-3);
}

#[test]
fn a_tick_notes_what_each_props_collider_is_made_of() {
    let (mut world, physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
    let ice = crate::free_body::Surface {
        friction: 0.173,
        bounce: 0.548,
        ..Default::default()
    };
    world.model_surfaces.insert(BOX.into(), ice);
    world.step_items(&physics, DT);
    let collider = DamageTarget::collider_id(&world.props[&ids[0]]);
    let met = world
        .surfaces
        .met(Some(collider), ss2_physics::query::PhysMaterialId(0));
    assert_eq!(met, ice);
}

#[test]
fn the_floors_friction_decides_whether_he_can_push_a_prop() {
    let (mut world, mut physics, ids) = world(&[prop(2, [0.0, 0.5, 0.0], HEAVY)]);
    // 600 kg under 30 m/s2 against his 7,500 N: it moves under a coefficient of 0.41.
    let floor = TriMesh::new(
        &[
            Vec3::new(-100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, -100.0),
            Vec3::new(100.0, 0.0, 100.0),
            Vec3::new(-100.0, 0.0, 100.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    physics
        .set_static(floor, vec![ss2_physics::query::PhysMaterialId(1); 2])
        .unwrap();
    physics.set_dynamic(world.colliders());
    for (friction, moves) in [(0.983, false), (0.173, true)] {
        world.surfaces = crate::free_body::SurfaceTable::new(vec![crate::free_body::Surface {
            friction,
            bounce: 0.5,
            ..Default::default()
        }]);
        world.push_prop(ids[0], Vec3::X, 7.5, DT, &physics);
        let woken = world.props[&ids[0]].loose.is_some_and(|b| b.is_awake());
        assert_eq!(woken, moves, "floor friction {friction}");
    }
}

#[test]
fn walking_into_a_crate_pushes_it_and_a_heavy_one_stays() {
    let (mut world, mut physics, ids) = world(&[
        prop(1, [0.0, 0.5, 0.0], BOX),
        prop(2, [0.0, 0.5, 10.0], HEAVY),
    ]);
    for _ in 0..60 {
        for &id in &ids {
            world.push_prop(id, Vec3::X, 7.5, DT, &physics);
        }
        physics.set_dynamic(world.colliders());
        world.step_props(&physics, DT);
    }
    let light = at(&world, ids[0]);
    assert!(light.x > 1.0, "a 100 kg crate goes: {light}");
    let heavy = at(&world, ids[1]);
    assert!(
        heavy.x.abs() < 0.01,
        "a 400 kg one holds against his drive: {heavy}"
    );
    // The walker stands on both and is stopped by them.
    let layers: Vec<Layers> = world.colliders().iter().map(|c| c.layers).collect();
    assert!(
        layers.iter().all(|l| l.0 & Layers::PLATFORM.0 != 0),
        "{layers:?}"
    );
}

/// T09-939: an enemy of 100 kg that accelerates with 40 goes for a player behind a box of `model`: where the box is after 4 s, and
/// where the enemy.
fn walked_into(model: &str) -> (Vec3, Vec3) {
    let beast = Record {
        placement: Some(Transform::from_translation([-4.0, 0.0, 0.0])),
        ..Record::new(2, "SPuppetEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], model), beast]);
    // A passage 1.6 m wide: no way round the box.
    let (mut points, mut faces) = (Vec::new(), Vec::new());
    let mut quad = |corners: [[f32; 3]; 4]| {
        let first = points.len() as u32;
        points.extend(corners.map(Vec3::from_array));
        faces.extend([0, 2, 1, 0, 3, 2].map(|i| first + i));
    };
    let far = 30.0;
    quad([
        [-far, 0.0, -far],
        [far, 0.0, -far],
        [far, 0.0, far],
        [-far, 0.0, far],
    ]);
    quad([
        [-far, 0.0, -0.8],
        [-far, 4.0, -0.8],
        [far, 4.0, -0.8],
        [far, 0.0, -0.8],
    ]);
    quad([
        [far, 0.0, 0.8],
        [far, 4.0, 0.8],
        [-far, 4.0, 0.8],
        [-far, 0.0, 0.8],
    ]);
    let triangles = faces.len() / 3;
    physics
        .set_static(
            TriMesh::new(&points, &faces).unwrap(),
            vec![Default::default(); triangles],
        )
        .unwrap();
    let puppet = world.puppet_mut(ids[1]).unwrap();
    puppet.legged = true;
    puppet.motion = Some(crate::motion::tests::walker());
    puppet.hull = crate::hull::Hull {
        radius: 0.4,
        top: 1.8,
        ..Default::default()
    };
    let profile = crate::ai::AiProfile::default();
    for _ in 0..240 {
        physics.set_dynamic(world.colliders());
        world.think_ai(&physics, &[Vec3::new(20.0, 1.7, 0.0)], &profile, DT);
        world.step_props(&physics, DT);
    }
    (at(&world, ids[0]), world.puppet(ids[1]).unwrap().position)
}

#[test]
fn an_enemy_pushes_a_light_crate_out_of_its_way_and_a_heavy_one_stops_it() {
    let (crate_at, enemy) = walked_into(BOX);
    assert!(crate_at.x > 0.2, "{crate_at} by {enemy}");
    let (crate_at, enemy) = walked_into(HEAVY);
    assert!(crate_at.x.abs() < 0.1, "{crate_at} by {enemy}");
}

#[test]
fn the_crate_on_a_crate_that_breaks_falls() {
    let (mut world, mut physics, ids) =
        world(&[prop(1, [0.0, 0.5, 0.0], BOX), prop(2, [0.0, 1.5, 0.0], BOX)]);
    run(&mut world, &mut physics, 0.5);
    assert_eq!(at(&world, ids[1]).y, 1.5);
    assert!(world.break_prop(ids[0], true));
    world.process_prop_breaks();
    run(&mut world, &mut physics, 1.5);
    let top = at(&world, ids[1]);
    assert!((top.y - 0.5).abs() < 0.05, "fell to the floor: {top}");
}

#[test]
fn a_crate_the_level_put_in_water_floats_up() {
    // On the bed of a pool 2 m deep.
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
    world.insert_fluid(
        EntityId::new(9_000, 0),
        Fluid {
            min: Vec3::new(-100.0, -3.0, -100.0),
            max: Vec3::new(100.0, 2.0, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    // A material half as heavy as water (T09-798).
    let wood = Surface {
        density: 500.0,
        ..Surface::DEFAULT
    };
    world.model_surfaces.insert(BOX.into(), wood);
    world.wake_props_in_water();
    let splashes: Vec<usize> = (0..720)
        .map(|_| {
            physics.set_dynamic(world.colliders());
            world.step_props(&physics, DT).len()
        })
        .collect();
    // It floats half under.
    let y = at(&world, ids[0]).y;
    assert!((y - 2.0).abs() < 0.1, "floats at {y}");
    // It was in the water from the start (it may splash coming back down after it bobbed out).
    let first: usize = splashes[..30].iter().sum();
    assert_eq!(first, 0, "{splashes:?}");
}

#[test]
fn a_prop_on_a_joint_is_not_pushed() {
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
    world.prop_joints.push(super::super::props_glue::PropJoint {
        a: Some(ids[0]),
        b: None,
        anchor: Vec3::ZERO,
        motor: false,
        entity: None,
        break_force: -1.0,
        host: None,
        pullable: false,
        hinge: None,
    });
    world
        .props
        .get_mut(&ids[0])
        .unwrap()
        .receive_damage(shot(Vec3::X));
    world.push_prop(ids[0], Vec3::X, 7.5, DT, &physics);
    run(&mut world, &mut physics, 1.0);
    assert_eq!(at(&world, ids[0]), Vec3::new(0.0, 0.5, 0.0));
}

/// A joint of the level that ties prop `a` to the world at `anchor`, breaking past `break_force`,
/// hanging on `host`'s model.
fn tie(world: &mut GameplayWorld, a: EntityId, break_force: f32, host: Option<EntityId>) {
    world.prop_joints.push(super::super::props_glue::PropJoint {
        a: Some(a),
        b: None,
        anchor: Vec3::new(0.0, 5.0, 0.0),
        motor: false,
        entity: None,
        break_force,
        host,
        pullable: false,
        hinge: None,
    });
}

/// T09-229: the ball on the palm of `1_1_jungle` hangs on a ball joint that breaks at 10,000; a
/// bullet takes it off and it falls, one that holds 1e7 keeps its prop.
#[test]
fn a_shot_breaks_a_weak_joint_and_the_prop_falls() {
    let (mut world, mut physics, ids) =
        world(&[prop(1, [0.0, 5.0, 0.0], BOX), prop(2, [5.0, 5.0, 0.0], BOX)]);
    let (ball, held) = (ids[0], ids[1]);
    tie(&mut world, ball, 10_000.0, None);
    tie(&mut world, held, 1.0e7, None);
    run(&mut world, &mut physics, 0.5);
    assert_eq!(at(&world, ball), Vec3::new(0.0, 5.0, 0.0), "it hangs");
    for id in [ball, held] {
        world
            .props
            .get_mut(&id)
            .unwrap()
            .receive_damage(shot(Vec3::X));
    }
    run(&mut world, &mut physics, 2.0);
    let now = at(&world, ball);
    assert!((now.y - 0.5).abs() < 0.05, "fell to the floor: {now}");
    assert!(now.x > 0.1, "knocked along the shot: {now}");
    assert_eq!(
        at(&world, held),
        Vec3::new(5.0, 5.0, 0.0),
        "too strong to break"
    );
    assert_eq!(world.prop_joints.len(), 1);
}

/// T09-229: a joint that hangs on a static model goes when the model breaks, and its prop falls.
#[test]
fn a_prop_falls_when_the_model_its_joint_hangs_on_breaks() {
    let palm = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(9, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(9));
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 5.0, 0.0], BOX), palm]);
    let (ball, palm) = (ids[0], ids[1]);
    world.register_static_breakables(vec![crate::entities::StaticSetup::vanishing(9)]);
    tie(&mut world, ball, -1.0, Some(palm));
    run(&mut world, &mut physics, 0.5);
    assert_eq!(at(&world, ball), Vec3::new(0.0, 5.0, 0.0));
    assert!(world.break_static(palm, false));
    world.settle_scenery();
    assert!(world.prop_joints.is_empty());
    run(&mut world, &mut physics, 2.0);
    let now = at(&world, ball);
    assert!((now.y - 0.5).abs() < 0.05, "fell to the floor: {now}");
}

/// T09-229, data-gated: the ball of `1_1_jungle`'s football secret hangs on the palm by the
/// field (`mdigbo_palm_14`) by a joint that breaks at 10,000, and is a free, takeable prop once
/// that joint is gone.
#[test]
fn the_ball_of_1_1_hangs_on_its_palm_by_a_breakable_joint() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = ss2_vfs::levels::discover_levels(&vfs)
        .unwrap()
        .iter()
        .find(|l| l.wld.as_str().to_ascii_lowercase().contains("1_1_jungle"))
        .and_then(|l| vfs.read(&l.wld).ok())
        .expect("1_1_jungle");
    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).unwrap();
    world.resolve_props(&vfs);
    let ball = world
        .props
        .values()
        .find(|p| (p.position - Vec3::new(-18.45, 3.88, -118.72)).length() < 0.1)
        .map(|p| p.entity)
        .expect("the ball on the palm");
    let joints: Vec<_> = world
        .prop_joints
        .iter()
        .filter(|j| j.ties(ball))
        .copied()
        .collect();
    assert_eq!(joints.len(), 1, "{joints:?}");
    assert_eq!(joints[0].break_force, 10_000.0);
    let host = joints[0].host.expect("it hangs on the palm");
    assert!(world.prop(host).is_none(), "the palm is a static model");
    let prop = world.prop(ball).unwrap();
    assert!(prop.take && prop.mass > 0.0, "{}", prop.mass);
    world.prop_joints.retain(|j| !j.ties(ball));
    assert!(world.prop_is_free(world.prop(ball).unwrap()));
}

/// T09-535: a joint entity of the level with no ends that a script `Link`s to a prop holds the
/// prop where it stands, out of the player's reach, until he pulls it off (the match of
/// `2_5_land_of_giants`); the joint then gives way (its `Broken` event goes through `raise_spawner_event`, as a hit's does) and
/// `take_prop` has the prop in hand.
#[test]
fn a_linked_prop_is_held_until_the_player_pulls_it_off() {
    use crate::macros::{ActionOutcome, MacroValue};

    let joint_record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(7, "CTestJointEntity")
    };
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 5.0, 0.0], BOX), joint_record]);
    let (match_prop, joint) = (ids[0], ids[1]);
    // The joint of the level has no ends yet and is told where to hold and what breaks it.
    world.external_joints.insert(
        joint,
        super::super::props_glue::ExternalJoint {
            anchor: Vec3::new(0.0, 5.0, 0.0),
            break_force: 10.0,
        },
    );
    let link = |world: &mut GameplayWorld, name: &str| {
        world.external_joint_action(
            &[joint],
            name,
            &[MacroValue::Null, MacroValue::Entity(match_prop)],
        )
    };
    // Another entity's `Link` is not ours to take.
    assert_eq!(
        world.external_joint_action(&[match_prop], "Link", &[]),
        None
    );

    world.props.get_mut(&match_prop).unwrap().take = true;
    assert_eq!(link(&mut world, "Link"), Some(ActionOutcome::Done));
    run(&mut world, &mut physics, 0.5);
    assert_eq!(at(&world, match_prop), Vec3::new(0.0, 5.0, 0.0), "held");
    // The player can reach for it; letting go with `Unlink` frees it without a `Broken`.
    let view = Vec3::new(0.0, 5.0, 3.0);
    assert_eq!(
        world
            .takeable_prop(view, Vec3::NEG_Z, 5.0)
            .map(|(_, id)| id),
        Some(match_prop)
    );
    assert_eq!(link(&mut world, "Unlink"), Some(ActionOutcome::Done));
    assert!(world.prop_joints.is_empty());
    run(&mut world, &mut physics, 2.0);
    assert!(at(&world, match_prop).y < 1.0, "fell");

    // Tie it again and pull it off.
    world.props.get_mut(&match_prop).unwrap().position = Vec3::new(0.0, 5.0, 0.0);
    assert_eq!(link(&mut world, "Link"), Some(ActionOutcome::Done));
    assert_eq!(world.prop_joints.len(), 1);
    world.set_event_log(true);
    assert!(world.take_prop(match_prop));
    assert!(world.prop_joints.is_empty(), "the joint gave way");
    // T09-924: in this order, or the match's script takes it for fallen and destroys it in the hand.
    let told = world.take_event_log();
    let at = |name: &str, id| told.iter().position(|e| *e == (name.to_string(), Some(id)));
    let (taken, broken) = (at("BeenTaken", match_prop), at("Broken", joint));
    assert!(taken.is_some() && taken < broken, "{told:?}");
    assert_eq!(world.carried_prop(), Some(match_prop));
}

/// T09-549: the can game of `5_6_skyislands` puts its cans to sleep and wakes them: a sleeping
/// prop stays where it is, `WakeUp` lets it fall, and with the physics off it never moves.
#[test]
fn a_prop_is_put_to_sleep_woken_and_has_its_physics_switched_off() {
    use crate::macros::ActionOutcome;

    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 4.0, 0.0], BOX)]);
    let can = ids[0];
    let act = |world: &mut GameplayWorld, name: &str| world.prop_action(&[can], name, &[]);
    assert_eq!(act(&mut world, "GoToSleep"), Some(ActionOutcome::Done));
    run(&mut world, &mut physics, 1.0);
    assert_eq!(at(&world, can), Vec3::new(0.0, 4.0, 0.0), "asleep");

    assert_eq!(act(&mut world, "WakeUp"), Some(ActionOutcome::Done));
    run(&mut world, &mut physics, 2.0);
    assert!(
        at(&world, can).y < 1.0,
        "awake and fell: {}",
        at(&world, can)
    );

    // Off: it is lifted back and stays, wake or no wake.
    world
        .props
        .get_mut(&can)
        .unwrap()
        .shift(Vec3::new(0.0, 4.0, 0.0));
    assert_eq!(act(&mut world, "DisablePhysics"), Some(ActionOutcome::Done));
    act(&mut world, "WakeUp");
    run(&mut world, &mut physics, 1.0);
    assert!(at(&world, can).y > 3.0, "fixed: {}", at(&world, can));
    act(&mut world, "EnablePhysics");
    act(&mut world, "WakeUp");
    run(&mut world, &mut physics, 2.0);
    assert!(at(&world, can).y < 1.0, "free again");

    // Another entity's call is not ours.
    assert_eq!(world.prop_action(&[], "WakeUp", &[]), None);
}

/// A joint record with the ends the editor gave it (T09-548): `Link` and `Unlink` are taken
/// whatever the record says.
fn joint_with_ends(id: u32, a: Option<u32>, b: Option<u32>) -> Record {
    let end = |to: Option<u32>| RecordValue::Ref(to);
    Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(id, "CTestJointEntity")
    }
    .member("CTestJointEntity", "3", end(a))
    .member("CTestJointEntity", "5", end(b))
}

/// T09-548: the arm of the bridge of `5_1_village` hangs on a joint whose record names it; the
/// script's `Unlink` lets it go and the editor's ends of `5_6_skyislands` give way to what a
/// `Link` ties, so both calls are taken (they were not for a joint with ends).
#[test]
fn a_joint_the_record_gave_ends_is_linked_and_unlinked_by_a_script() {
    use crate::macros::{ActionOutcome, MacroValue};

    let (mut world, _physics, ids) = world(&[
        prop(1, [0.0, 5.0, 0.0], BOX),
        prop(2, [4.0, 5.0, 0.0], BOX),
        joint_with_ends(7, None, Some(1)),
    ]);
    let (arm, other, joint) = (ids[0], ids[1], ids[2]);
    assert!(world.external_joints.contains_key(&joint));
    assert_eq!(world.prop_joints.iter().filter(|j| j.ties(arm)).count(), 1);

    let act = |world: &mut GameplayWorld, name: &str, args: &[MacroValue]| {
        world.external_joint_action(&[joint], name, args)
    };
    assert_eq!(act(&mut world, "Unlink", &[]), Some(ActionOutcome::Done));
    assert!(world.prop_joints.is_empty(), "the arm is let go");
    // Tied again, now to the other prop, and the arm stays free.
    let args = [MacroValue::Null, MacroValue::Entity(other)];
    assert_eq!(act(&mut world, "Link", &args), Some(ActionOutcome::Done));
    assert_eq!(world.prop_joints.len(), 1);
    assert!(world.prop_joints[0].ties(other) && !world.prop_joints[0].ties(arm));
}

/// T09-548: a prop `Link`ed to an animated mover (a balloon on its platform, `5_6_skyislands`)
/// goes where the mover goes, with the prop tied to it (the barrel under the balloon), and stays
/// where it is once the joint lets it go.
#[test]
fn a_prop_linked_to_a_mover_goes_where_the_mover_goes() {
    use crate::macros::MacroValue;

    let mover_record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(8, "SAnimatedMoverEntity")
    };
    let (mut world, _physics, ids) = world(&[
        prop(1, [0.0, 5.0, 0.0], BOX),
        prop(2, [0.0, 3.0, 0.0], BOX),
        joint_with_ends(7, None, None),
        joint_with_ends(9, None, None),
        mover_record,
    ]);
    let (balloon, barrel, balloon_joint, barrel_joint, mover) =
        (ids[0], ids[1], ids[2], ids[3], ids[4]);
    assert!(world.movers.contains_key(&mover), "the mover is registered");
    world.external_joint_action(
        &[balloon_joint],
        "Link",
        &[MacroValue::Entity(mover), MacroValue::Entity(balloon)],
    );
    world.external_joint_action(
        &[barrel_joint],
        "Link",
        &[MacroValue::Entity(barrel), MacroValue::Entity(balloon)],
    );
    assert_eq!(world.tethers.len(), 1, "only the balloon is on the mover");

    // The mover has not moved: nothing does.
    world.carry_tethered();
    assert_eq!(at(&world, balloon), Vec3::new(0.0, 5.0, 0.0));
    // It flies 10 m on and 2 m up: the balloon follows, and so does the barrel under it.
    let moved = Transform::from_translation([10.0, 7.0, 0.0]);
    world.model.set_world_transform(mover, moved).unwrap();
    world.carry_tethered();
    assert_eq!(at(&world, balloon), Vec3::new(10.0, 7.0, 0.0));
    assert_eq!(at(&world, barrel), Vec3::new(10.0, 5.0, 0.0));
    // The next tick it has not moved again: they stay.
    world.carry_tethered();
    assert_eq!(at(&world, balloon), Vec3::new(10.0, 7.0, 0.0));

    // `Unlink` ends the carrying.
    world.external_joint_action(&[balloon_joint], "Unlink", &[]);
    assert!(world.tethers.is_empty());
    world
        .model
        .set_world_transform(mover, Transform::from_translation([20.0, 7.0, 0.0]))
        .unwrap();
    world.carry_tethered();
    assert_eq!(at(&world, balloon), Vec3::new(10.0, 7.0, 0.0));
}

/// T09-548: a puppet `Link`ed to a mover (the Elvian prisoners on the bird platform of
/// `5_6_skyislands`) is carried by it, keeping its heading.
#[test]
fn a_puppet_linked_to_a_mover_is_carried_by_it() {
    use crate::macros::MacroValue;

    let puppet_record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(3, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(3))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(30))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(30));
    let mover_record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(8, "SAnimatedMoverEntity")
    };
    let (mut world, _physics, ids) =
        world(&[puppet_record, joint_with_ends(7, None, None), mover_record]);
    let (puppet, joint, mover) = (ids[0], ids[1], ids[2]);
    world.external_joint_action(
        &[joint],
        "Link",
        &[MacroValue::Entity(mover), MacroValue::Entity(puppet)],
    );
    assert!(world.tethers.contains_key(&puppet));
    world
        .model
        .set_world_transform(mover, Transform::from_translation([0.0, 5.0, -30.0]))
        .unwrap();
    world.carry_tethered();
    let there = world.puppet(puppet).unwrap().position;
    assert!(
        (there - Vec3::new(0.0, 5.0, -30.0)).length() < 1.0e-3,
        "{there}"
    );
}

/// T09-552: `WorldInfo.macGetAllEntitiesOfClass(Str("CStaticModelEntity"))` answers every entity
/// of the class (or of a class below it) and `macDestroyOnePhase` of such a list skips what has
/// no phase to lose instead of refusing the whole list (the boss arenas of `3_5` and `5_7`).
#[test]
fn every_entity_of_a_class_is_listed_and_a_mixed_list_is_broken_where_it_can_be() {
    use crate::macros::{ActionOutcome, MacroValue};

    let puppet = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(3, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(3));
    let (mut world, _physics, ids) = world(&[
        prop(1, [0.0, 5.0, 0.0], BOX),
        prop(2, [3.0, 5.0, 0.0], BOX),
        puppet,
    ]);
    let (a, b, character) = (ids[0], ids[1], ids[2]);
    let mut props = world.entities_of_class("SPropEntity");
    props.sort();
    assert_eq!(props, vec![a, b]);
    assert!(world.entities_of_class("SNoSuchEntity").is_empty());
    assert!(
        world
            .entities_of_class("SLeggedCharacterEntity")
            .contains(&character)
    );

    // The list holds a puppet: it is taken, the props in it break as they would alone.
    assert_eq!(
        world.prop_action(
            &[a, b, character],
            "macDestroyOnePhase",
            &[MacroValue::Bool(true)]
        ),
        Some(ActionOutcome::Done)
    );
    // A single target that does not break is still not this handler's.
    assert_eq!(
        world.prop_action(
            &[character],
            "macDestroyOnePhase",
            &[MacroValue::Bool(true)]
        ),
        None
    );
}

/// The world as a load puts it back: written out, read in, and given the level's own data again.
fn after_a_save(world: &GameplayWorld) -> GameplayWorld {
    let bytes = rmp_serde::to_vec_named(world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(world);
    loaded
}

/// T09-566: a prop a script tied with `Link` (the match of `2_5_land_of_giants`) is still held
/// after a quick save and a load, and the player can still pull it off.
#[test]
fn a_linked_prop_is_still_held_after_a_load() {
    use crate::macros::{ActionOutcome, MacroValue};

    let (mut world, mut physics, ids) = world(&[
        prop(1, [0.0, 5.0, 0.0], BOX),
        Record {
            placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
            ..Record::new(7, "CTestJointEntity")
        },
    ]);
    let (held, joint) = (ids[0], ids[1]);
    world.external_joints.insert(
        joint,
        super::super::props_glue::ExternalJoint {
            anchor: Vec3::new(0.0, 5.0, 0.0),
            break_force: 10.0,
        },
    );
    world.props.get_mut(&held).unwrap().take = true;
    let args = [MacroValue::Null, MacroValue::Entity(held)];
    assert_eq!(
        world.external_joint_action(&[joint], "Link", &args),
        Some(ActionOutcome::Done)
    );
    run(&mut world, &mut physics, 0.25);

    let mut loaded = after_a_save(&world);
    assert_eq!(loaded.prop_joints.len(), 1, "the joint is saved");
    assert!(loaded.external_joints.contains_key(&joint));
    run(&mut loaded, &mut physics, 1.0);
    assert_eq!(
        at(&loaded, held),
        Vec3::new(0.0, 5.0, 0.0),
        "it still hangs"
    );
    // Pulled off, it gives way and the hands have it; a later `Unlink` finds the joint.
    assert!(loaded.take_prop(held));
    assert!(loaded.prop_joints.is_empty());
    assert_eq!(loaded.carried_prop(), Some(held));
}

/// T09-566: a can that was put to sleep, or whose physics a script switched off, is still so after
/// a load (it did not fall, and `EnablePhysics` still lets it).
#[test]
fn a_sleeping_prop_and_one_with_its_physics_off_stay_so_after_a_load() {
    let (mut world, mut physics, ids) =
        world(&[prop(1, [0.0, 4.0, 0.0], BOX), prop(2, [5.0, 4.0, 0.0], BOX)]);
    let (asleep, fixed) = (ids[0], ids[1]);
    world.prop_action(&[asleep], "GoToSleep", &[]);
    world.prop_action(&[fixed], "DisablePhysics", &[]);
    run(&mut world, &mut physics, 0.25);

    let mut loaded = after_a_save(&world);
    run(&mut loaded, &mut physics, 1.0);
    assert_eq!(at(&loaded, asleep), Vec3::new(0.0, 4.0, 0.0), "asleep");
    assert_eq!(at(&loaded, fixed), Vec3::new(5.0, 4.0, 0.0), "physics off");
    loaded.prop_action(&[asleep], "WakeUp", &[]);
    loaded.prop_action(&[fixed], "EnablePhysics", &[]);
    loaded.prop_action(&[fixed], "WakeUp", &[]);
    run(&mut loaded, &mut physics, 2.0);
    assert!(at(&loaded, asleep).y < 1.0, "woken, it falls");
    assert!(at(&loaded, fixed).y < 1.0, "enabled, it falls");
}

/// T09-566: what a script `Link`ed to a mover (a balloon, a barrel under it, a prisoner) is still
/// carried by the mover after a load.
#[test]
fn what_is_linked_to_a_mover_is_still_carried_after_a_load() {
    use crate::macros::MacroValue;

    let puppet_record = Record {
        placement: Some(Transform::from_translation([3.0, 5.0, 0.0])),
        ..Record::new(3, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(3))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(30))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(30));
    let mover_record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, 0.0])),
        ..Record::new(8, "SAnimatedMoverEntity")
    };
    let (mut world, _physics, ids) = world(&[
        prop(1, [0.0, 5.0, 0.0], BOX),
        prop(2, [0.0, 3.0, 0.0], BOX),
        puppet_record,
        joint_with_ends(7, None, None),
        joint_with_ends(9, None, None),
        joint_with_ends(10, None, None),
        mover_record,
    ]);
    let (balloon, barrel, prisoner, balloon_joint, barrel_joint, prisoner_joint, mover) =
        (ids[0], ids[1], ids[2], ids[3], ids[4], ids[5], ids[6]);
    for (joint, a, b) in [
        (balloon_joint, mover, balloon),
        (barrel_joint, barrel, balloon),
        (prisoner_joint, mover, prisoner),
    ] {
        world.external_joint_action(
            &[joint],
            "Link",
            &[MacroValue::Entity(a), MacroValue::Entity(b)],
        );
    }
    assert_eq!(world.tethers.len(), 2);

    let mut loaded = after_a_save(&world);
    assert_eq!(loaded.tethers.len(), 2, "the mover's hold is saved");
    assert_eq!(loaded.prop_joints.len(), world.prop_joints.len());
    loaded
        .model
        .set_world_transform(mover, Transform::from_translation([10.0, 7.0, 0.0]))
        .unwrap();
    loaded.carry_tethered();
    assert_eq!(at(&loaded, balloon), Vec3::new(10.0, 7.0, 0.0));
    assert_eq!(at(&loaded, barrel), Vec3::new(10.0, 5.0, 0.0));
    let there = loaded.puppet(prisoner).unwrap().position;
    assert!(
        (there - Vec3::new(13.0, 7.0, 0.0)).length() < 1.0e-3,
        "the prisoner went with the mover: {there}"
    );
}

/// T09-566: a prop in the player's hands is still carried after a load, and the point he took it
/// by is kept: let go of it, it spins as the one that was not saved does.
#[test]
fn a_carried_prop_is_still_in_the_hands_after_a_load() {
    let (mut world, _physics, ids) = world(&[prop(1, [0.0, 1.0, 0.0], HEAVY)]);
    let heavy = ids[0];
    world.props.get_mut(&heavy).unwrap().take = true;
    let eye = Vec3::new(0.4, 1.4, 4.0);
    assert!(world.take_prop_from(heavy, eye, Vec3::NEG_Z));
    assert_ne!(
        world.prop(heavy).unwrap().grab,
        Vec3::ZERO,
        "taken off its middle"
    );

    let mut loaded = after_a_save(&world);
    assert_eq!(loaded.carried_prop(), Some(heavy));
    assert!(loaded.prop(heavy).unwrap().carried);
    assert_eq!(
        loaded.prop(heavy).unwrap().grab,
        world.prop(heavy).unwrap().grab
    );
    let throw = Vec3::new(0.0, 2.0, -9.0);
    assert!(world.release_prop(throw));
    assert!(loaded.release_prop(throw));
    assert_eq!(
        loaded.prop(heavy).unwrap().spin,
        world.prop(heavy).unwrap().spin
    );
}

/// T09-124: a crate shot near its top turns over and comes to lie on another side; one shot weakly
/// slides and stays as it stood.
#[test]
fn a_crate_hit_near_its_top_turns_over() {
    for (shots, turns) in [(8, true), (1, false)] {
        let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
        let level = DamageHit {
            impulse: Some(Vec3::X * 100.0 + Vec3::Y * 20.0),
            point: Vec3::new(-0.5, 0.95, 0.0),
            ..shot(Vec3::X)
        };
        for _ in 0..shots {
            world.props.get_mut(&ids[0]).unwrap().receive_damage(level);
        }
        let mut most = 0.0_f32;
        for _ in 0..180 {
            run(&mut world, &mut physics, DT);
            most = most.max(
                world
                    .prop(ids[0])
                    .unwrap()
                    .rotation
                    .angle_between(Quat::IDENTITY),
            );
        }
        assert_eq!(most > 0.6, turns, "{shots} shots turned it {most}");
        let crate_ = world.prop(ids[0]).unwrap();
        let sides = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| (crate_.rotation * a).y.abs());
        assert!(
            sides.iter().any(|s| *s > 0.999),
            "it lies on a side: {sides:?}"
        );
        assert!((at(&world, ids[0]).y - 0.5).abs() < 0.05);
    }
}

/// T09-124: a ball that is pushed rolls without slipping and stops as it is turned then.
#[test]
fn a_ball_rolls_as_far_as_it_goes() {
    let (mut world, mut physics, ids) = world(&[prop(1, [0.0, 0.5, 0.0], BOX)]);
    let ball = ids[0];
    let mechanism = world
        .prop_mechanisms
        .get_mut(&(BOX.into(), DEFAULT_MECHANISM.into()))
        .unwrap()
        .as_mut()
        .unwrap();
    mechanism.hulls[0].kind = HullKind::Sphere { radius: 0.5 };
    let mut fitted = world.props.remove(&ball).unwrap();
    world.fit_prop(&mut fitted);
    world.props.insert(ball, fitted);
    world
        .props
        .get_mut(&ball)
        .unwrap()
        .receive_damage(DamageHit {
            impulse: Some(Vec3::X * 200.0),
            point: Vec3::new(-0.5, 0.5, 0.0),
            ..shot(Vec3::X)
        });
    let mut rolled = 0.0;
    let mut last = Quat::IDENTITY;
    for _ in 0..600 {
        run(&mut world, &mut physics, DT);
        let now = world.prop(ball).unwrap().rotation;
        rolled += now.angle_between(last);
        last = now;
    }
    let went = at(&world, ball).x;
    assert!(
        went > 1.0,
        "a ball goes on, a box would have stopped: {went}"
    );
    assert!(
        (rolled - went / 0.5).abs() < 0.1 * rolled.max(0.1) + 0.05,
        "{rolled} over {went}"
    );
    run(&mut world, &mut physics, 0.5);
    assert_eq!(
        world.prop(ball).unwrap().rotation,
        last,
        "it stays as it stopped"
    );
}

/// T09-124: what a prop's manipulation flags let the player do: only one that asks for the message
/// says that it can be taken, and "can be used" comes before "can be taken".
#[test]
fn a_prop_says_that_it_can_be_taken_only_when_its_flags_ask_for_it() {
    let read = |flags: i64| {
        let record = prop(1, [0.0, 0.5, 0.0], BOX).member(
            "SPropEntity",
            "en_ulCurrentObjectManipulationFlags",
            RecordValue::Int(flags),
        );
        let (world, _, ids) = world(&[record]);
        let p = world.prop(ids[0]).unwrap();
        (p.take, p.by_grip, p.says_take())
    };
    assert_eq!(read(0), (false, false, false));
    assert_eq!(read(2), (true, false, false));
    assert_eq!(read(3), (true, false, false));
    assert_eq!(read(6), (true, true, false));
    assert_eq!(read(10), (true, false, true));
    assert_eq!(read(11), (true, false, false));
}

#[test]
fn water_takes_the_turning_of_a_thrown_crate_as_well() {
    let turning = |water: bool| {
        let (mut world, _, ids) = world(&[prop(1, [0.0, 50.0, 0.0], BOX)]);
        if water {
            world.insert_fluid(
                EntityId::new(9_000, 0),
                Fluid {
                    min: Vec3::splat(-100.0),
                    max: Vec3::splat(100.0),
                    density: 1000.0,
                    damping: 0.85,
                },
            );
        }
        let velocity = Vec3::new(10.0, 0.0, 0.0);
        let p = world.props.get_mut(&ids[0]).unwrap();
        let mut body = crate::free_body::FreeBody::new(p.position, false);
        body.launch(velocity, false);
        (p.loose, p.tumbling, p.spin) = (Some(body), true, Vec3::X * 4.0);
        for _ in 0..60 {
            // In mid-air: only gravity has changed its speed.
            world.tumble_prop(
                ids[0],
                velocity - Vec3::NEG_Y * 30.0 * DT,
                DT,
                &QueryWorld::default(),
            );
        }
        world.props[&ids[0]].spin.x
    };
    assert_eq!(turning(false), 4.0);
    let wet = turning(true);
    assert!((wet - 4.0 * (-0.85_f32).exp()).abs() < 1e-3, "{wet}");
}

/// T09-814: one free prop of the hulls `hulls` (kind and place in the prop), turned by
/// `rotation`, its origin at `at`, woken as a thrown one.
fn shaped(
    hulls: &[(HullKind, Vec3)],
    at: Vec3,
    rotation: Quat,
) -> (GameplayWorld, QueryWorld, EntityId) {
    let (mut world, physics, ids) = world(&[prop(1, at.to_array(), BOX)]);
    let id = ids[0];
    let mechanism = PropMechanism {
        hulls: hulls
            .iter()
            .map(|&(kind, position)| TemplateHull {
                kind,
                position,
                ..cube(100.0).hulls[0].clone()
            })
            .collect(),
        ..cube(100.0)
    };
    let placed = mechanism
        .hulls
        .iter()
        .map(|h| h.place(at, rotation, 1.0))
        .collect();
    world
        .prop_mechanisms
        .insert((BOX.into(), DEFAULT_MECHANISM.into()), Ok(mechanism));
    world
        .props
        .get_mut(&id)
        .unwrap()
        .turn_to(rotation, at, placed);
    world.wake_free_props();
    world.props.get_mut(&id).unwrap().tumbling = true;
    (world, physics, id)
}

const LOG: HullKind = HullKind::Cylinder {
    half_length: 1.2,
    radius: 0.4,
};

fn foot(world: &GameplayWorld, id: EntityId) -> f32 {
    bounds_of(world.prop(id).unwrap().hulls()).unwrap().min.y
}

fn lies_still(world: &mut GameplayWorld, physics: &mut QueryWorld, id: EntityId) {
    let pose = world.prop(id).unwrap().model_transform;
    run(world, physics, 2.0);
    assert!(!world.prop_is_awake(id));
    assert_eq!(world.prop(id).unwrap().model_transform, pose);
}

#[test]
fn a_log_dropped_tilted_ends_on_its_side_and_stays() {
    let tilted = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2 - 0.5);
    let (mut world, mut physics, id) = shaped(&[(LOG, Vec3::ZERO)], Vec3::Y * 3.0, tilted);
    run(&mut world, &mut physics, 6.0);
    let hull = world.prop(id).unwrap().hulls()[0];
    assert!((hull.rotation * Vec3::Y).y.abs() < 0.02, "{hull:?}");
    assert!(foot(&world, id).abs() < 0.05, "{}", foot(&world, id));
    lies_still(&mut world, &mut physics, id);
}

#[test]
fn a_crate_dropped_on_a_corner_lies_on_a_face() {
    let crate_ = HullKind::Box {
        half: Vec3::splat(0.5),
    };
    let tilted = Quat::from_rotation_z(0.6) * Quat::from_rotation_x(0.3);
    let (mut world, mut physics, id) = shaped(&[(crate_, Vec3::ZERO)], Vec3::Y * 3.0, tilted);
    run(&mut world, &mut physics, 6.0);
    let turn = world.prop(id).unwrap().hulls()[0].rotation;
    let most = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|a| (turn * a).y.abs())
        .into_iter()
        .fold(0.0, f32::max);
    assert!(most > 0.999, "{most}");
    assert!(foot(&world, id).abs() < 0.05, "{}", foot(&world, id));
    lies_still(&mut world, &mut physics, id);
}

#[test]
fn a_thing_of_several_hulls_stands_on_its_legs_and_does_not_sink() {
    let leg = HullKind::Box {
        half: Vec3::new(0.05, 0.3, 0.05),
    };
    let seat = HullKind::Box {
        half: Vec3::new(0.4, 0.05, 0.4),
    };
    let chair = [
        (seat, Vec3::Y * 0.65),
        (leg, Vec3::new(0.35, 0.3, 0.35)),
        (leg, Vec3::new(-0.35, 0.3, 0.35)),
        (leg, Vec3::new(0.35, 0.3, -0.35)),
        (leg, Vec3::new(-0.35, 0.3, -0.35)),
    ];
    let (mut world, mut physics, id) = shaped(&chair, Vec3::Y, Quat::IDENTITY);
    run(&mut world, &mut physics, 6.0);
    assert!(foot(&world, id).abs() < 0.02, "{}", foot(&world, id));
    lies_still(&mut world, &mut physics, id);
}

#[test]
fn a_lying_barrel_rolls_across_its_axis_and_not_along_it() {
    let barrel = HullKind::Cylinder {
        half_length: 0.8,
        radius: 0.4,
    };
    let lying = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let went = |way: Vec3| {
        let (mut world, mut physics, id) = shaped(&[(barrel, Vec3::ZERO)], Vec3::Y * 0.405, lying);
        world.wake_prop(id).unwrap().kick(way * 4.0);
        run(&mut world, &mut physics, 6.0);
        let prop = world.prop(id).unwrap();
        let axis = prop.hulls()[0].rotation * Vec3::Y;
        assert!(axis.x.abs() > 0.99, "it turns about its axis only: {axis}");
        assert!(foot(&world, id).abs() < 0.05, "{}", foot(&world, id));
        (prop.position - Vec3::Y * 0.405).length()
    };
    let (across, along) = (went(Vec3::Z), went(Vec3::X));
    assert!(across > 4.0 * along, "{across} {along}");
}

#[test]
fn a_prop_does_not_turn_into_the_floor() {
    let pole = HullKind::Box {
        half: Vec3::new(2.0, 0.1, 0.1),
    };
    let (mut world, mut physics, id) = shaped(&[(pole, Vec3::ZERO)], Vec3::Y * 0.5, Quat::IDENTITY);
    world.props.get_mut(&id).unwrap().spin = Vec3::Z * 8.0;
    physics.set_dynamic(world.colliders());
    // In the air and falling: nothing has touched it since the last step.
    let body = world.props.get_mut(&id).unwrap().loose.as_mut().unwrap();
    body.set_velocity(Vec3::new(0.0, -3.0, 0.0));
    let before = Vec3::new(0.0, -3.0 + 30.0 * DT, 0.0);
    world.tumble_prop(id, before, 0.1, &physics);
    let prop = world.prop(id).unwrap();
    assert_eq!(prop.rotation, Quat::IDENTITY);
    assert_eq!(prop.spin, Vec3::ZERO);
}

#[test]
fn the_boxes_round_two_turned_props_may_overlap_without_a_kick() {
    let (mut world, mut physics, ids) = world(&[
        prop(1, [0.0, 0.5, 0.0], BOX),
        prop(2, [1.3, 0.5, -1.1], BOX),
    ]);
    // Two planks side by side on a slant, well apart, each in the box round the other.
    let slant = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_4);
    let plank = TemplateHull {
        kind: HullKind::Box {
            half: Vec3::new(2.0, 0.5, 0.2),
        },
        ..cube(100.0).hulls[0].clone()
    };
    for &id in &ids {
        let at = at(&world, id);
        let placed = vec![plank.place(at, slant, 1.0)];
        world.props.get_mut(&id).unwrap().turn_to(slant, at, placed);
    }
    let other = at(&world, ids[1]);
    let way = Vec3::new(1.0, 0.0, 1.0).normalize();
    world.wake_prop(ids[0]).unwrap().kick(way * 4.0);
    let mut fastest: f32 = 0.0;
    for _ in 0..30 {
        run(&mut world, &mut physics, DT);
        let body = world.props[&ids[0]].loose.unwrap();
        fastest = fastest.max(body.velocity().length());
    }
    assert!(fastest <= 4.0, "{fastest}");
    assert_eq!(at(&world, ids[1]), other);
}

/// T09-814: the ball at the bottom of the middle of a thing drops past a step its legs are on.
#[test]
fn a_thing_with_two_legs_on_a_step_does_not_sink_into_it() {
    let leg = HullKind::Box {
        half: Vec3::new(0.05, 0.3, 0.05),
    };
    let seat = HullKind::Box {
        half: Vec3::new(0.4, 0.05, 0.4),
    };
    let chair = [
        (seat, Vec3::Y * 0.65),
        (leg, Vec3::new(0.35, 0.3, 0.35)),
        (leg, Vec3::new(-0.35, 0.3, 0.35)),
        (leg, Vec3::new(0.35, 0.3, -0.35)),
        (leg, Vec3::new(-0.35, 0.3, -0.35)),
    ];
    let (mut world, mut physics, id) = shaped(&chair, Vec3::Y, Quat::IDENTITY);
    // A step 0.2 m high under the legs of one side only.
    let quad = |x0: f32, x1: f32, y: f32| {
        [
            Vec3::new(x0, y, -5.0),
            Vec3::new(x1, y, -5.0),
            Vec3::new(x1, y, 5.0),
            Vec3::new(x0, y, 5.0),
        ]
    };
    let corners = [quad(-5.0, 5.0, 0.0), quad(0.25, 1.0, 0.2)].concat();
    let ground = TriMesh::new(&corners, &[0, 2, 1, 0, 3, 2, 4, 6, 5, 4, 7, 6]).unwrap();
    physics
        .set_static(ground, vec![Default::default(); 4])
        .unwrap();
    run(&mut world, &mut physics, 6.0);
    assert!(
        (foot(&world, id) - 0.2).abs() < 0.02,
        "{}",
        foot(&world, id)
    );
    lies_still(&mut world, &mut physics, id);
}
