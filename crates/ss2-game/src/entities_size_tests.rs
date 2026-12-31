//! T09-147: everything about a puppet's size agrees: the matrix it is drawn with, its hull, eye,
//! attack origins, hit volume, blast points and corpse.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::ballistics::{ignore_collider, ray_hit};
use ss2_physics::query::{PhysMaterialId, QueryWorld, Shape};
use ss2_physics::spatial::TriMesh;
use ss2_physics::visibility::{Perception, SightParams};
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::hull::{Hull, Primitive};
use crate::model_attach::Placement;
use crate::projectile::{DamageTarget, blast_reaches};
use crate::puppet_body::PuppetBody;

/// The parameter file's stretch and the placed puppet's: together 3.
const FILE_STRETCH: f32 = 2.0;
const PLACED_STRETCH: f32 = 1.5;
const AT: Vec3 = Vec3::new(1.0, 2.0, 3.0);

fn puppet(id: u32, stretch: f32) -> Record {
    Record {
        placement: Some(Transform::from_translation(AT.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_fStretch",
        RecordValue::Float(stretch.into()),
    )
}

fn body() -> PuppetBody {
    PuppetBody {
        health_bar: Default::default(),
        stretch: FILE_STRETCH,
        view_origin: Vec3::new(0.0, 1.5, 0.0),
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::new(0.0, 1.2, 0.0),
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: None,
        max_health: None,
        healing: None,
        kick: None,
    }
}

/// A world with one puppet of `placed` stretch, equipped as the file resolution equips it: the
/// model's hull is the barbarian-sized stand-in.
fn world(placed: f32, file: PuppetBody) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet(1, placed)]);
    let id = report.entities[0].1.unwrap();
    let resolved = ResolvedPuppet {
        turn_rate: None,
        gun_accel: None,
        gun_limits: None,
        kill_score: 0,
        sniper_multiplier: 1.0,
        enemy_size: 1,
        attack: EnemyAttackProfile::fallback(&AiProfile::default()),
        keep_breath: None,
        speed_range: None,
        brain: None,
        behavior_failed: false,
        motion: None,
        clips: None,
        death: None,
        corpse: Default::default(),
        hull: Some(Hull::STAND_IN),
        body: Some(file),
        solids: Default::default(),
        mass: None,
        loadout: None,
    };
    resolved.apply(
        world.puppet_mut(id).unwrap(),
        0.0,
        crate::difficulty::Milli::ONE,
    );
    (world, id)
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn the_model_the_hull_the_eye_and_the_hit_volume_scale_together() {
    let (world, id) = world(PLACED_STRETCH, body());
    let p = world.puppet(id).unwrap();
    let s = FILE_STRETCH * PLACED_STRETCH;
    assert!((p.puppet_stretch() - s).abs() < 1e-6);
    // The drawn model: a model as tall as its hull is drawn from the feet to the hull's top.
    let drawn = p.world_from_model();
    assert!(close(drawn.transform_point3(Vec3::ZERO), AT));
    assert!(close(
        drawn.transform_point3(Vec3::Y * Hull::STAND_IN.top),
        AT + Vec3::Y * p.hull.top
    ));
    assert!((p.hull.top - Hull::STAND_IN.top * s).abs() < 1e-5);
    assert!((p.hull.radius - Hull::STAND_IN.radius * s).abs() < 1e-5);
    // The placement itself is not scaled.
    let (scale, ..) = p.model_transform.to_scale_rotation_translation();
    assert!(close(scale, Vec3::ONE));
    // The eye and the shoot target.
    assert!(close(p.eye_point(1.0), AT + Vec3::Y * 1.5 * s));
    assert!(close(p.shoot_target(), AT + Vec3::Y * 1.2 * s));
    assert!(close(p.aim_point(), p.shoot_target()));
    // An attack origin (a model-space attachment slot) goes out with the model.
    let barrel = Placement::new(Vec3::new(0.5, 1.0, -1.0), Quat::IDENTITY);
    assert!(close(
        barrel.transformed(&p.world_from_model()).position,
        AT + Vec3::new(0.5, 1.0, -1.0) * s
    ));
    // Without a model's part list the hit volume is the hull.
    let [(centre, shape)] = p.hit_volumes()[..] else {
        panic!("one volume");
    };
    let Shape::Capsule {
        half_height,
        radius,
    } = shape
    else {
        panic!("an upright body: {shape:?}");
    };
    assert!((centre.y + half_height + radius - (AT.y + p.hull.top)).abs() < 1e-4);
    assert!((centre.y - half_height - radius - (AT.y + p.hull.bottom)).abs() < 1e-4);
    assert!((radius - p.hull.radius).abs() < 1e-6);
    assert!(close(p.blast_points()[2], AT + Vec3::Y * p.hull.top));
}

#[test]
fn a_puppet_without_a_body_record_keeps_the_stand_in_eye_at_its_placed_stretch() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet(1, 4.0)]);
    let p = world.puppet(report.entities[0].1.unwrap()).unwrap();
    assert!((p.puppet_stretch() - 4.0).abs() < 1e-6);
    assert!(close(p.eye_point(1.0), AT + Vec3::Y * 4.0));
    assert!(close(p.shoot_target(), AT));
}

#[test]
fn a_wide_low_body_is_a_box_of_its_own_height() {
    let (mut world, id) = world(1.0, body());
    let p = world.puppet_mut(id).unwrap();
    p.hull = Hull {
        radius: 1.34,
        bottom: 0.0,
        top: 1.99,
        reach: 1.34,
    };
    let (centre, shape) = p.hit_volumes()[0];
    let Shape::Box { half_extents } = shape else {
        panic!("{shape:?}");
    };
    assert!((centre.y + half_extents.y - (AT.y + 1.99)).abs() < 1e-5);
    assert!((half_extents.x - 1.34).abs() < 1e-6);
}

/// A mechanism's parts are what a shot meets: each stretched and turned with the puppet, a lying
/// capsule as a turned one (T09-151).
#[test]
fn the_parts_of_a_mechanism_scale_and_turn_with_the_puppet() {
    let (mut world, id) = world(PLACED_STRETCH, body());
    let s = FILE_STRETCH * PLACED_STRETCH;
    let part = |kind, centre: Vec3, axis_y: Vec3, size| Primitive {
        kind,
        centre,
        axes: [Vec3::X, axis_y, Vec3::X.cross(axis_y)],
        size,
        part: 0,
    };
    let p = world.puppet_mut(id).unwrap();
    p.solids = vec![
        // A base plate, and a barrel lying forward above it.
        part(1, Vec3::new(0.0, 0.25, 0.0), Vec3::Y, [2.0, 0.5, 2.0]),
        part(2, Vec3::new(0.0, 2.0, -1.0), Vec3::NEG_Z, [0.5, 2.5, 0.0]),
    ]
    .into();
    let volumes = p.hit_volumes();
    let (centre, shape) = volumes[0];
    assert!(close(centre, AT + Vec3::Y * 0.25 * s));
    assert_eq!(
        shape,
        Shape::Box {
            half_extents: Vec3::new(1.0, 0.25, 1.0) * s
        }
    );
    // The barrel: one lying capsule.
    assert_eq!(volumes.len(), 2);
    let (centre, shape) = volumes[1];
    assert!(close(centre, AT + Vec3::new(0.0, 2.0, -1.0) * s));
    let Shape::TurnedCapsule {
        half_height,
        radius,
        rotation,
    } = shape
    else {
        panic!("a lying barrel: {shape:?}");
    };
    assert!((half_height - s).abs() < 1e-4 && (radius - 0.25 * s).abs() < 1e-4);
    assert!(close(rotation * Vec3::Y, Vec3::NEG_Z));
    // As an obstacle it is still a row of spheres from one end to the other.
    let rows = p.upright_volumes();
    assert!(rows.len() > 3);
    assert!(close(rows[1].0, AT + Vec3::new(0.0, 2.0, 0.0) * s));
    assert!(close(
        rows[rows.len() - 1].0,
        AT + Vec3::new(0.0, 2.0, -2.0) * s
    ));
    let (low, high) = p.hit_extent();
    assert!(
        low.abs() < 1e-4 && (high - 2.25 * s).abs() < 1e-4,
        "{low} {high}"
    );
    // A shot at the barrel hits, one over it misses, one between the plate and the barrel misses.
    assert!(shot_hits(&world, id, 2.0 * s));
    assert!(!shot_hits(&world, id, 2.25 * s + 0.1));
    assert!(!shot_hits(&world, id, 1.0 * s));
    assert_eq!(world.colliders().len(), volumes.len());
}

/// T09-151: a turned box and a tipped cylinder are met where they are, not by the upright box
/// round them.
#[test]
fn turned_hulls_are_met_as_they_are() {
    let (mut world, id) = world(1.0, body());
    let p = world.puppet_mut(id).unwrap();
    let s = p.puppet_stretch();
    let slope = std::f32::consts::FRAC_PI_4;
    let turn = Quat::from_rotation_z(slope);
    let axes = [turn * Vec3::X, turn * Vec3::Y, Vec3::Z];
    let part = |kind, size| Primitive {
        kind,
        centre: Vec3::Y,
        axes,
        size,
        part: 7,
    };
    // A plank at 45 degrees, and a drum.
    for (kind, size) in [(1, [3.0, 0.2, 0.2]), (3, [0.4, 3.0, 0.0])] {
        p.solids = vec![part(kind, size)].into();
        let [(centre, shape)] = p.hit_volumes()[..] else {
            panic!("one volume");
        };
        assert!(
            matches!(shape, Shape::TurnedBox { .. } | Shape::Cylinder { .. }),
            "{shape:?}"
        );
        let along = if kind == 1 { axes[0] } else { axes[1] };
        let across = if kind == 1 { axes[1] } else { axes[0] };
        assert_eq!(p.part_at(centre + along * 1.3 * s), Some(7));
        // Inside the upright box round it, well off the thing itself.
        assert_eq!(p.part_at(centre + across * 0.8 * s), None);
    }
}

/// T09-151: a blast measures to the ends and the middle of each hull's longest side.
#[test]
fn a_blast_measures_to_the_nearest_point_of_any_hull() {
    let (mut world, id) = world(1.0, body());
    let p = world.puppet_mut(id).unwrap();
    let s = p.puppet_stretch();
    let part = |centre, size| Primitive {
        kind: 1,
        centre,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size,
        part: 0,
    };
    // A body, and an arm reaching six units to the side.
    p.solids = vec![
        part(Vec3::Y, [1.0, 2.0, 1.0]),
        part(Vec3::new(3.0, 1.0, 0.0), [6.0, 0.5, 0.5]),
    ]
    .into();
    let centre = AT + Vec3::new(7.0, 1.0, 0.0) * s;
    let points = p.blast_points_at(centre);
    // The arm's end, much nearer than the vertical axis 7 units off.
    let end = AT + Vec3::new(6.0, 1.0, 0.0) * s;
    assert_eq!(points.len(), 6);
    assert!(points.iter().any(|p| close(*p, end)), "{points:?}");
    assert!(points.iter().all(|p| p.distance(centre) >= s - 1e-4));
    // A kick still goes by the vertical axis.
    assert!((p.kick_point_at(centre).x - AT.x).abs() < 1e-4);
}

/// T09-151: every point of every hull is tried, so a boss behind a wall but for one far part
/// is still hurt through that part.
#[test]
fn a_blast_reaches_a_far_hull_when_the_near_ones_are_behind_a_wall() {
    let (mut world, id) = world(1.0, body());
    let p = world.puppet_mut(id).unwrap();
    let s = p.puppet_stretch();
    let ball = |x: f32, y: f32| Primitive {
        kind: 0,
        centre: Vec3::new(x, y, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.2, 0.2, 0.2],
        part: 0,
    };
    // Three small hulls low and near, one high up and farther off.
    p.solids = vec![
        ball(0.0, 0.5),
        ball(0.0, 0.7),
        ball(0.0, 0.9),
        ball(0.0, 6.0),
    ]
    .into();
    let centre = AT + Vec3::new(4.0, 0.5, 0.0) * s;
    // A wall between them, up to the height of 1.5 units.
    let x = AT.x + 2.0 * s;
    let (low, high) = (AT.y - 5.0, AT.y + 1.5 * s);
    let corners = [
        Vec3::new(x, low, AT.z - 9.0),
        Vec3::new(x, high, AT.z - 9.0),
        Vec3::new(x, high, AT.z + 9.0),
        Vec3::new(x, low, AT.z + 9.0),
    ];
    let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(mesh, vec![PhysMaterialId::default(); 2])
        .unwrap();
    let far = AT + Vec3::Y * 6.0 * s;
    let seen: Vec<Vec3> = p
        .blast_points_at(centre)
        .into_iter()
        .filter(|&point| blast_reaches(&physics, centre, point, None))
        .collect();
    assert!(!seen.is_empty(), "the far hull is in view");
    assert!(seen.iter().all(|point| point.distance(far) < 0.2 * s));
}

/// Whether a shot straight at the puppet's axis, `height` above its feet, meets it.
fn shot_hits(world: &GameplayWorld, id: EntityId, height: f32) -> bool {
    let mut physics = QueryWorld::new();
    physics.set_dynamic(world.colliders());
    let from = AT + Vec3::new(0.0, height, 40.0);
    let collider = world.puppet(id).unwrap().collider_id();
    ray_hit(&physics, from, Vec3::NEG_Z, 80.0, &ignore_collider(None))
        .is_some_and(|h| h.collider == Some(collider))
}

#[test]
fn a_shot_at_a_big_enemys_head_hits_and_one_above_it_misses() {
    let (big, id) = world(PLACED_STRETCH, body());
    let top = big.puppet(id).unwrap().hull.top;
    assert!(top > 6.0, "three times 2.1 m: {top}");
    assert!(shot_hits(&big, id, 0.3), "the legs");
    assert!(shot_hits(&big, id, top - 0.25), "the head");
    assert!(!shot_hits(&big, id, top + 0.1), "over the head");
    // The same shot at the head's height passes over a puppet of stretch 1.
    let (small, id) = world(
        1.0,
        PuppetBody {
            health_bar: Default::default(),
            stretch: 1.0,
            ..body()
        },
    );
    assert!(!shot_hits(&small, id, top - 0.25));
    assert!(shot_hits(&small, id, 1.8));
}

#[test]
fn a_big_puppets_eyes_see_over_a_wall_a_small_ones_do_not() {
    // A wall 3 m high across the line to a player's eye 20 m away.
    let z = AT.z - 5.0;
    let y = AT.y;
    let corners = [
        Vec3::new(-50.0, y, z),
        Vec3::new(50.0, y, z),
        Vec3::new(50.0, y + 3.0, z),
        Vec3::new(-50.0, y + 3.0, z),
    ];
    let mut physics = QueryWorld::new();
    physics
        .set_static(
            TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap(),
            vec![PhysMaterialId(0); 2],
        )
        .unwrap();
    let player = AT + Vec3::new(0.0, 1.95, -20.0);
    let sees = |placed: f32| {
        let (world, id) = world(placed, body());
        let p = world.puppet(id).unwrap();
        let look = crate::senses::Looker {
            senses: &p.senses,
            ranges: crate::senses::Ranges::UNLIMITED,
            position: p.position,
            eye: p.eye_point(1.0),
            forward: Vec3::NEG_Z,
            own_collider: p.collider_id(),
        };
        let base = Perception {
            min_cos: -1.0,
            sight: SightParams::default(),
        };
        crate::senses::can_see(&look, &base, &physics, player)
    };
    assert!(!sees(0.5), "eyes 1.5 m up");
    assert!(sees(PLACED_STRETCH * 2.0), "eyes 9 m up");
}

#[test]
fn a_blast_at_a_big_puppets_head_reaches_it() {
    let (mut world, id) = world(PLACED_STRETCH, body());
    let top = world.puppet(id).unwrap().hull.top;
    let before = world.puppet(id).unwrap().health;
    let explosion = crate::projectile::Explosion {
        push: None,
        position: AT + Vec3::new(0.0, top + 1.0, 0.0),
        owner: crate::play::PLAYER_TARGET,
        damage_type: DamageType::Explosion,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 50.0,
        damage_hotspot: 2.0,
        damage_falloff: 2.0,
        direct_damage_owner_multiplier: 1.0,
        range_damage_owner_multiplier: 1.0,
        shooter: 0,
    };
    let mut targets = world.damage_targets_mut();
    crate::projectile::apply_explosion(
        &explosion,
        &ss2_physics::query::QueryWorld::new(),
        &mut targets,
    );
    drop(targets);
    assert!(
        world.puppet(id).is_none_or(|p| p.health < before),
        "a metre over its head, {top} m above its placement"
    );
}

#[test]
fn a_corpse_is_as_big_as_the_puppet_was() {
    let (mut world, id) = world(PLACED_STRETCH, body());
    let drawn: Mat4 = world.puppet(id).unwrap().world_from_model();
    world.puppet_mut(id).unwrap().alive = false;
    world.sync_deaths();
    let corpse = world.corpses().next().unwrap();
    assert!((corpse.stretch - FILE_STRETCH * PLACED_STRETCH).abs() < 1e-6);
    assert!(corpse.world_from_model().abs_diff_eq(drawn, 1e-5));
}

#[test]
fn an_enemy_gets_its_nominal_health_times_the_difficulty_cut_to_a_whole_number() {
    use crate::difficulty::{Difficulty, DifficultyTable, Milli};
    use crate::entities::enemy_nominal_health;
    let tourist = DifficultyTable::PC.get(Difficulty::Tourist).enemy_health();
    assert_eq!(enemy_nominal_health(75.0, tourist), 37.0);
    assert_eq!(enemy_nominal_health(100.0, tourist), 50.0);
    assert_eq!(enemy_nominal_health(1.0, tourist), 0.0);
    let normal = DifficultyTable::PC.get(Difficulty::Normal).enemy_health();
    assert_eq!(enemy_nominal_health(75.0, normal), 75.0);
    assert_eq!(
        enemy_nominal_health(100.0, Milli::from_thousandths(899)),
        89.0
    );
    assert_eq!(enemy_nominal_health(0.0, tourist), 0.0);
}

/// A two-bone skeleton: a root at the origin and `Head` one metre above it.
fn two_bones() -> ss2_render_api::skinning::SkeletonData {
    use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
    SkeletonData::new(vec![
        SkeletonBone::at_rest(0, None, BoneTransform::IDENTITY, Mat4::IDENTITY),
        SkeletonBone::at_rest(
            1,
            Some(0),
            BoneTransform::new(Quat::IDENTITY, Vec3::Y),
            Mat4::from_translation(-Vec3::Y),
        ),
    ])
    .unwrap()
    .with_bone_names(["Root", "Head"])
    .unwrap()
}

#[test]
fn a_part_the_drawn_pose_has_moved_is_found_by_its_bone() {
    use crate::puppet_body::drawn_parts;
    use ss2_render_api::skinning::BoneTransform;
    let skeleton = two_bones();
    let head = crate::hull::part_id("head");
    let rest = skeleton.model_transforms(&skeleton.rest_pose()).unwrap();
    // At rest nothing is moved.
    assert!(drawn_parts(&skeleton, &rest, &[head]).is_empty());
    // The head lifted by 3 m moves its part by 3 m; the root has no hull and is left out.
    let mut pose = skeleton.rest_pose();
    pose[1] = BoneTransform::new(Quat::IDENTITY, Vec3::Y * 4.0);
    let posed = skeleton.model_transforms(&pose).unwrap();
    let moved = drawn_parts(&skeleton, &posed, &[head, crate::hull::part_id("root")]);
    let [head_part] = moved[..] else {
        panic!("only the head moved: {moved:?}");
    };
    assert_eq!(head_part.part, head);
    assert!(close(
        head_part.moved.transform_point3(Vec3::new(0.0, 1.0, 0.0)),
        Vec3::new(0.0, 4.0, 0.0)
    ));
    // A bone no hull hangs on is not listed.
    assert!(drawn_parts(&skeleton, &posed, &[]).is_empty());
}

#[test]
fn a_shot_meets_a_bone_driven_part_where_the_clip_drew_it() {
    let head = crate::hull::part_id("Head");
    let sphere = Primitive {
        kind: 0,
        centre: Vec3::new(0.0, 1.0, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.5, 0.0, 0.0],
        part: head,
    };
    let lifted = crate::model_clips::MovedPart {
        part: head,
        moved: Mat4::from_translation(Vec3::Y * 3.0),
    };
    let s = FILE_STRETCH * PLACED_STRETCH;
    for (follows, expected) in [(true, 4.0), (false, 1.0)] {
        let (mut world, id) = world(
            PLACED_STRETCH,
            PuppetBody {
                health_bar: Default::default(),
                bones_move_hulls: follows,
                ..body()
            },
        );
        world.puppet_mut(id).unwrap().solids = vec![sphere].into();
        assert_eq!(
            world.puppet(id).unwrap().bone_driven_parts().len(),
            usize::from(follows)
        );
        if follows {
            world.puppet_mut(id).unwrap().drawn_parts = vec![lifted];
        }
        let p = world.puppet(id).unwrap();
        let [(centre, _)] = p.hit_volumes()[..] else {
            panic!("one volume");
        };
        assert!(
            close(centre, AT + Vec3::Y * expected * s),
            "{follows}: {centre}"
        );
        // The drawn pose changes what is hit: the head stands 4 m up now.
        assert_eq!(shot_hits(&world, id, 4.0 * s), follows);
    }
}

/// T09-450: the simulation poses a bone-driven puppet from its own clips: no drawn model, the
/// macro clock and the puppet's script clip are all it needs.
#[test]
fn a_bone_driven_puppet_takes_its_pose_from_its_own_clip_in_the_simulation() {
    use crate::bone_pose::tests::rig;
    let arm = crate::hull::part_id("Arm");
    let sphere = Primitive {
        kind: 0,
        centre: Vec3::new(0.0, 2.0, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.5, 0.0, 0.0],
        part: arm,
    };
    let s = FILE_STRETCH * PLACED_STRETCH;
    let lift = |follows: bool| {
        let (mut world, id) = world(
            PLACED_STRETCH,
            PuppetBody {
                health_bar: Default::default(),
                bones_move_hulls: follows,
                ..body()
            },
        );
        let puppet = world.puppet_mut(id).unwrap();
        puppet.solids = vec![sphere].into();
        puppet.params_path = Some("Lizard.ep".to_string());
        world.anims.puppet_clips.insert(
            "Lizard.ep".to_string(),
            (
                Arc::new(crate::model_clips::ModelClips::default().with_bone_rig(rig())),
                0.2,
            ),
        );
        // At rest nothing has moved.
        world.follow_bones(0.1);
        assert!(world.puppet(id).unwrap().drawn_parts.is_empty());
        // A script plays the clip; a second of the macro clock later the arm is raised.
        world.play_gun_clip(id, "Raise", 2.0, 1.0, false);
        world.anims.clock = u64::from(TRIGGER_TICK_HZ);
        world.follow_bones(0.1);
        let p = world.puppet(id).unwrap();
        let [(centre, _)] = p.hit_volumes()[..] else {
            panic!("one volume");
        };
        (p.drawn_parts.len(), centre)
    };
    let (n, centre) = lift(true);
    assert_eq!(n, 1);
    // The sphere at (0, 2, 0) is swung about the arm's pivot a metre up: to (-1, 1, 0).
    assert!(
        close(centre, AT + Vec3::new(-1.0, 1.0, 0.0) * s),
        "{centre}"
    );
    // A puppet whose hulls do not follow its bones stays at rest.
    let (n, centre) = lift(false);
    assert_eq!(n, 0);
    assert!(close(centre, AT + Vec3::new(0.0, 2.0, 0.0) * s), "{centre}");
}

/// T08-150: a replica's puppet is posed from its clips as the host's is: its hulls (what a walking player is stopped by) follow
/// the bones there too, or a player standing against such a character was corrected at every snapshot, the host and the
/// guest having the body at two places.
#[test]
fn a_replicas_bone_driven_puppet_takes_its_pose_from_its_clip_too() {
    use crate::bone_pose::tests::rig;
    let arm = crate::hull::part_id("Arm");
    let sphere = Primitive {
        kind: 0,
        centre: Vec3::new(0.0, 2.0, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.5, 0.0, 0.0],
        part: arm,
    };
    let s = FILE_STRETCH * PLACED_STRETCH;
    let (mut world, id) = world(
        PLACED_STRETCH,
        PuppetBody {
            health_bar: Default::default(),
            bones_move_hulls: true,
            ..body()
        },
    );
    let puppet = world.puppet_mut(id).unwrap();
    puppet.solids = vec![sphere].into();
    puppet.params_path = Some("Lizard.ep".to_string());
    world.anims.puppet_clips.insert(
        "Lizard.ep".to_string(),
        (
            Arc::new(crate::model_clips::ModelClips::default().with_bone_rig(rig())),
            0.2,
        ),
    );
    world.set_replica_mode(true);
    world.play_gun_clip(id, "Raise", 2.0, 1.0, false);
    world.anims.clock = u64::from(TRIGGER_TICK_HZ);
    world.replica_advance(0.0);
    let p = world.puppet(id).unwrap();
    assert_eq!(p.drawn_parts.len(), 1);
    let [(centre, _)] = p.hit_volumes()[..] else {
        panic!("one volume");
    };
    assert!(
        close(centre, AT + Vec3::new(-1.0, 1.0, 0.0) * s),
        "{centre}"
    );
}

/// T08-151: and from the clip of the blow it is at, which the host tells: the host's hulls are posed by it, so a player who
/// was hit stood against a body that was not there on his own machine.
#[test]
fn a_replicas_bone_driven_puppet_takes_its_pose_from_a_blow_the_host_told_of() {
    use crate::bone_pose::tests::rig;
    let sphere = Primitive {
        kind: 0,
        centre: Vec3::new(0.0, 2.0, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.5, 0.0, 0.0],
        part: crate::hull::part_id("Arm"),
    };
    let make = || {
        let (mut world, id) = world(
            PLACED_STRETCH,
            PuppetBody {
                health_bar: Default::default(),
                bones_move_hulls: true,
                ..body()
            },
        );
        let puppet = world.puppet_mut(id).unwrap();
        puppet.solids = vec![sphere].into();
        puppet.params_path = Some("Lizard.ep".to_string());
        let clips = crate::model_clips::ModelClips::default().with_bone_rig(rig());
        (world.anims.puppet_clips).insert("Lizard.ep".to_string(), (Arc::new(clips), 0.2));
        (world, id)
    };
    let centre = |w: &GameplayWorld, id| w.puppet(id).unwrap().hit_volumes()[0].0;
    let (mut host, id) = make();
    let (mut guest, _) = make();
    guest.set_replica_mode(true);
    let blow = replica_deeds::Deed {
        at: AT,
        clip: "Raise".into(),
        play: crate::action_run::ClipPlay::default(),
        seconds: 0.0,
    };
    host.deeds_follow(&[(id, blow)]);
    for _ in 0..41 {
        host.follow_bones(1.0 / 40.0);
    }
    let rest = centre(&guest, id);
    assert!((centre(&host, id) - rest).length() > 0.5, "the arm is up");
    guest.replica_apply(&host.replica_capture());
    guest.replica_advance(0.0);
    assert!(
        close(centre(&guest, id), centre(&host, id)),
        "{} against {}",
        centre(&guest, id),
        centre(&host, id)
    );
    // The blow is over on the host.
    host.deeds_follow(&[]);
    guest.replica_apply(&host.replica_capture());
    guest.replica_advance(0.0);
    assert!(close(centre(&guest, id), rest));
}

/// T09-871: what a shot meets of a bone-driven puppet is where its upper body is turned, as the picture and the
/// barrels have it: the part of the arm that hangs on the bent bone.
#[test]
fn a_bone_driven_puppet_is_met_where_its_upper_body_is_turned() {
    use crate::bone_pose::tests::rig;
    use crate::spine_look::{Look, LookLimits, LookParams, SpineBone};
    let arm = crate::hull::part_id("Arm");
    let sphere = Primitive {
        kind: 0,
        centre: Vec3::new(1.0, 2.0, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [0.5, 0.0, 0.0],
        part: arm,
    };
    let limits = LookLimits {
        max_heading: 2.0,
        max_pitch: 1.0,
        speed: 2.0,
    };
    let s = FILE_STRETCH * PLACED_STRETCH;
    let centre_after = |turn: Option<f32>| {
        let (mut world, id) = world(
            PLACED_STRETCH,
            PuppetBody {
                health_bar: Default::default(),
                bones_move_hulls: true,
                look: Some(limits),
                ..body()
            },
        );
        let puppet = world.puppet_mut(id).unwrap();
        puppet.solids = vec![sphere].into();
        puppet.params_path = Some("Neanderthal.ep".to_string());
        world.anims.puppet_clips.insert(
            "Neanderthal.ep".to_string(),
            (
                Arc::new(crate::model_clips::ModelClips::default().with_bone_rig(rig())),
                0.2,
            ),
        );
        world.anims.puppet_spines.insert(
            "Neanderthal.ep".to_string(),
            Arc::new(LookParams {
                limits,
                axes: [Vec3::X, Vec3::Y, Vec3::ZERO],
                bones: vec![SpineBone {
                    name: "Root".into(),
                    ratio: 1.0,
                }],
            }),
        );
        // It looks a quarter turn to the left of where its body faces, as fast as it may.
        if let Some(heading) = turn {
            let mut look = Look::ahead(0.0, 0.0);
            look.step(&limits, 0.0, Some((heading, 0.0)), 0.25);
            assert!((look.bend(&limits).0 - heading).abs() < 1e-4);
            world.puppet_mut(id).unwrap().look = Some(look);
        }
        world.follow_bones(0.1);
        let [(centre, _)] = world.puppet(id).unwrap().hit_volumes()[..] else {
            panic!("one volume");
        };
        centre
    };
    // Looking straight ahead it stands as it rests.
    assert!(close(centre_after(None), AT + Vec3::new(1.0, 2.0, 0.0) * s));
    // A half radian, turned at a half radian a quarter second: the arm swings about the bone.
    let at = centre_after(Some(0.5));
    let (sin, cos) = 0.5f32.sin_cos();
    let want = AT + Vec3::new(cos, 2.0, -sin) * s;
    assert!(close(at, want), "{at} against {want}");
}

/// T09-871: a swing a script orders lands from the arm as the upper body has it when the blow falls (the Transformer
/// of `6_5_bossarena`), not from the arm of the clip alone; one that cannot turn lands from the clip's.
#[test]
fn a_scripted_swing_lands_from_the_arm_turned_with_the_upper_body() {
    use super::boss::ScriptBlow;
    use crate::spine_look::{Joint, Look, LookLimits};
    let limits = LookLimits {
        max_heading: 2.0,
        max_pitch: 1.0,
        speed: 2.0,
    };
    let arm = Placement::new(Vec3::new(1.0, 2.0, 0.0), Quat::IDENTITY);
    // One spine bone at the middle of the body, which turns about the up axis.
    let joint = Joint {
        at: Placement::new(Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY),
        axes: [Vec3::X, Vec3::Y, Vec3::ZERO],
    };
    let origin_after = |bend: Option<f32>| {
        let (mut world, id) = world(
            PLACED_STRETCH,
            PuppetBody {
                look: Some(limits),
                ..body()
            },
        );
        let puppet = world.puppet_mut(id).unwrap();
        puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
        if let Some(heading) = bend {
            let mut look = Look::ahead(0.0, 0.0);
            look.step(&limits, 0.0, Some((heading, 0.0)), 0.25);
            puppet.look = Some(look);
        }
        world.owe_blow(
            0.0,
            ScriptBlow {
                attacker: id,
                damage: 10.0,
                blow: crate::enemy_attacks::Blow {
                    origin: Some(arm),
                    ..crate::enemy_attacks::Blow::STAND_IN
                },
            },
            vec![joint],
        );
        world.boss_advance(world.anims.clock + 1);
        let blows = world.take_script_blows();
        assert_eq!(blows.len(), 1);
        blows[0].blow.origin.unwrap().position
    };
    assert!(close(origin_after(None), arm.position));
    let (sin, cos) = 0.5f32.sin_cos();
    let turned = origin_after(Some(0.5));
    assert!(
        close(turned, Vec3::new(cos, 2.0, -sin)),
        "swung about the bone: {turned}"
    );
}
