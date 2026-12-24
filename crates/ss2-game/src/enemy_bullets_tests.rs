//! Unit tests for [`super`]: the bullet numbers, the barrel clamp, the scatter bounds, the reach,
//! what stops a ray, and who takes the hit.

use super::*;
use crate::hitscan::ScatterLcg;
use ss2_physics::query::{DynamicCollider, PhysMaterialId, QueryWorld, Shape};
use ss2_physics::spatial::{Layers, TriMesh};

const FIRE: BulletShot = BulletShot {
    count: 6,
    damage: 5.0,
    damage_type: DamageType::Bullet,
    kind: BulletKind::RayStaticTrail,
    velocity: DEFAULT_BULLET_VELOCITY,
    reach: 160.0,
};

const NO_SCATTER: ScatterRing = ScatterRing {
    distance: 10.0,
    min: 0.0,
    max: 0.0,
};

const OWNER: TargetId = TargetId(7);
const OWNER_COLLIDER: ColliderId = ColliderId(7);

/// A wall at `z = -wall_z`, 200 by 200 metres, facing +Z.
fn wall_world(wall_z: f32) -> QueryWorld {
    let v = [
        Vec3::new(-100.0, -100.0, -wall_z),
        Vec3::new(100.0, -100.0, -wall_z),
        Vec3::new(100.0, 100.0, -wall_z),
        Vec3::new(-100.0, 100.0, -wall_z),
    ];
    let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap();
    let count = mesh.triangle_count();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
    w
}

fn player_at(z: f32) -> PlayerBody {
    PlayerBody {
        feet: Vec3::new(0.0, -1.7, z),
        radius: 0.4,
        height: 2.1,
    }
}

fn ctx<'a>(world: &'a QueryWorld, player: Option<PlayerBody>) -> RayContext<'a> {
    RayContext {
        world,
        owner: OWNER,
        owner_collider: Some(OWNER_COLLIDER),
        player,
        bodies: world,
        skip: &[],
    }
}

struct Dummy {
    id: TargetId,
    collider: ColliderId,
    received: Vec<DamageHit>,
}

impl DamageTarget for Dummy {
    fn target_id(&self) -> TargetId {
        self.id
    }
    fn collider_id(&self) -> ColliderId {
        self.collider
    }
    fn position(&self) -> Vec3 {
        Vec3::ZERO
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        self.received.push(hit);
        false
    }
}

fn no_targets() -> [&'static mut dyn DamageTarget; 0] {
    []
}

// ---- the data ---------------------------------------------------------------------------------

fn params_with(bullets: i64, kind: i64, velocity: f64, reach: f64) -> ParamObject {
    use ss2_format_ep::ParamMember;
    let member = |owner: &str, name: &str, value: ParamValue| ParamMember {
        owner: owner.into(),
        name: name.into(),
        value,
    };
    let fireing = ParamObject {
        class: "CBulletFireing".into(),
        members: vec![
            member("CBulletFireing", "bf_ctBullets", ParamValue::Int(bullets)),
            member(
                "CBulletFireing",
                "bf_dtDamageType",
                ParamValue::Enum {
                    type_name: "EDamageType".into(),
                    value: 19,
                },
            ),
            member("CBulletFireing", "bf_btBulletType", ParamValue::Int(kind)),
            member("CBulletFireing", "bf_slBulletDamage", ParamValue::Int(10)),
            member(
                "CBulletFireing",
                "bf_fBulletVelocity",
                ParamValue::Float(velocity),
            ),
            member(
                "CBulletFireing",
                "bf_fBulletReach",
                ParamValue::Float(reach),
            ),
        ],
    };
    ParamObject {
        class: "CSingleBlast".into(),
        members: vec![
            member(
                "CSingleBlast",
                "sb_bfcBulletFireing",
                ParamValue::Object(Box::new(fireing)),
            ),
            member(
                "CSingleBlast",
                "sb_fBarrelShootoutDeclineH",
                ParamValue::Float(20.0),
            ),
            member(
                "CSingleBlast",
                "sb_fBarrelShootoutDeclineP",
                ParamValue::Float(90.0),
            ),
            member(
                "CSingleBlast",
                "sb_fScatteringDistance",
                ParamValue::Float(25.0),
            ),
            member(
                "CSingleBlast",
                "sb_fMinScatteringRange",
                ParamValue::Float(1.0),
            ),
            member(
                "CSingleBlast",
                "sb_fMaxScatteringRange",
                ParamValue::Float(3.0),
            ),
        ],
    }
}

#[test]
fn a_blast_record_gives_count_damage_type_and_reach() {
    let shot = BulletShot::from_blast(&params_with(6, 1, -1.0, 800.0)).unwrap();
    assert_eq!(shot.count, 6);
    assert_eq!(shot.damage, 10.0);
    assert_eq!(shot.damage_type, DamageType::Bullet);
    assert_eq!(shot.kind, BulletKind::RayStaticTrail);
    assert_eq!(shot.reach, 800.0);
}

#[test]
fn a_velocity_or_reach_not_above_zero_is_the_global_default() {
    let shot = BulletShot::from_blast(&params_with(2, 0, -1.0, -1.0)).unwrap();
    assert_eq!(shot.kind, BulletKind::Physical);
    assert!(!shot.kind.is_ray());
    assert_eq!(shot.velocity, DEFAULT_BULLET_VELOCITY);
    assert_eq!(shot.reach, DEFAULT_BULLET_REACH);
    let given = BulletShot::from_blast(&params_with(2, 0, 120.0, 300.0)).unwrap();
    assert_eq!((given.velocity, given.reach), (120.0, 300.0));
}

#[test]
fn a_blast_with_billions_of_bullets_fires_a_thousand() {
    let shot = BulletShot::from_blast(&params_with(4_000_000_000, 1, -1.0, 800.0)).unwrap();
    assert_eq!(shot.count, MOST_BULLETS);
    let shot = BulletShot::from_blast(&params_with(i64::MAX, 1, -1.0, 800.0)).unwrap();
    assert_eq!(shot.count, MOST_BULLETS);
}

#[test]
fn a_blast_with_no_bullets_fires_none() {
    assert!(BulletShot::from_blast(&params_with(0, 1, -1.0, -1.0)).is_none());
}

#[test]
fn the_damage_of_a_bullet_is_a_whole_number() {
    let shot = BulletShot {
        damage: 7.9,
        ..FIRE
    };
    assert_eq!(shot.damage_dealt(), 7.0);
}

// ---- the barrel clamp -------------------------------------------------------------------------

#[test]
fn an_aim_inside_the_decline_is_untouched() {
    let aim = direction_of(0.3, 0.1);
    let out = clamp_to_barrel(aim, Vec3::NEG_Z, 45.0, 45.0);
    assert!((out - aim).length() < 1e-5, "{out:?}");
}

#[test]
fn a_foe_behind_the_puppet_is_fired_at_only_45_degrees_round() {
    // The foe is straight behind (+Z); the barrel stops 45 degrees off the front.
    let out = clamp_to_barrel(Vec3::Z, Vec3::NEG_Z, 45.0, 45.0);
    let (heading, pitch) = heading_pitch(out);
    assert!(
        (heading.abs() - 45f32.to_radians()).abs() < 1e-4,
        "{heading}"
    );
    assert!(pitch.abs() < 1e-4);
}

#[test]
fn the_pitch_is_clamped_on_its_own() {
    // 60 degrees up from a level puppet with a 20 degree pitch decline: heading kept, pitch 20.
    let aim = direction_of(0.5, 60f32.to_radians());
    let out = clamp_to_barrel(aim, Vec3::NEG_Z, 90.0, 20.0);
    let (heading, pitch) = heading_pitch(out);
    assert!((heading - 0.5).abs() < 1e-4);
    assert!((pitch - 20f32.to_radians()).abs() < 1e-4);
}

#[test]
fn the_clamp_is_relative_to_where_the_puppet_looks() {
    // The puppet looks along +X (heading -90 degrees); a foe 90 degrees to its left is out of a
    // 45 degree decline, and the barrel ends 45 degrees off the puppet's front, on that side.
    let forward = direction_of(-std::f32::consts::FRAC_PI_2, 0.0);
    let aim = direction_of(0.0, 0.0);
    let out = clamp_to_barrel(aim, forward, 45.0, 45.0);
    let (heading, _) = heading_pitch(out);
    assert!(
        (heading - (-std::f32::consts::FRAC_PI_2 + 45f32.to_radians())).abs() < 1e-4,
        "{heading}"
    );
}

#[test]
fn the_heading_difference_wraps_the_short_way() {
    // Puppet heading 170 degrees, aim heading -170: 20 degrees apart, not 340.
    let forward = direction_of(170f32.to_radians(), 0.0);
    let aim = direction_of(-170f32.to_radians(), 0.0);
    let out = clamp_to_barrel(aim, forward, 45.0, 45.0);
    assert!((out - aim).length() < 1e-4, "{out:?}");
}

// ---- physical bullets -------------------------------------------------------------------------

#[test]
fn a_physical_bullet_flies_at_the_bullet_velocity_for_the_reach_and_hits_for_its_damage() {
    let shot = BulletShot {
        kind: BulletKind::Physical,
        count: 2,
        damage: 12.0,
        ..FIRE
    };
    let class = physical_bullet_class(&shot);
    assert_eq!(class.flying_speed, 80.0);
    assert!((class.life_time - 2.0).abs() < 1e-5, "reach 160 at 80 m/s");
    assert!(!class.falls_under_gravity && !class.homing);
    assert_eq!(class.direct_damage.lerp(0.0), 12.0);
    assert_eq!(class.area_damage.lerp(0.0), 0.0);
    assert_eq!(class.damage_type, DamageType::Bullet);
}

// ---- ray bullets ------------------------------------------------------------------------------

#[test]
fn a_ray_bullet_with_no_scatter_flies_straight_for_its_reach_and_meets_nothing() {
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, None),
        &mut rng,
        &mut no_targets(),
    );
    assert_eq!(rays.len(), 6, "one ray per bullet");
    for r in &rays {
        assert_eq!(r.end, RayEnd::Nothing);
        assert!((r.direction - Vec3::NEG_Z).length() < 1e-5);
        assert!((r.distance - 160.0).abs() < 1e-3);
        assert!((r.point - Vec3::new(0.0, 0.0, -160.0)).length() < 1e-2);
    }
}

#[test]
fn level_geometry_stops_a_ray_before_the_player_behind_it() {
    let world = wall_world(10.0);
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, Some(player_at(-20.0))),
        &mut rng,
        &mut no_targets(),
    );
    for r in &rays {
        assert_eq!(r.end, RayEnd::World, "the wall is nearer than the player");
        assert!((r.distance - 10.0).abs() < 1e-3);
    }
}

#[test]
fn a_ray_that_reaches_the_player_deals_the_damage_of_one_bullet_each() {
    let world = wall_world(50.0);
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, Some(player_at(-20.0))),
        &mut rng,
        &mut no_targets(),
    );
    assert_eq!(rays.len(), 6);
    for r in &rays {
        let RayEnd::Player(hit) = r.end else {
            panic!("expected a player hit: {r:?}");
        };
        assert_eq!(hit.amount, 5.0);
        assert_eq!(hit.damage_type, DamageType::Bullet);
        assert_eq!(hit.dealer, OWNER);
        assert!((hit.direction - Vec3::NEG_Z).length() < 1e-5);
        assert!(r.distance < 20.0 && r.distance > 19.0, "{}", r.distance);
    }
}

#[test]
fn a_ray_shorter_than_the_distance_to_the_player_misses() {
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(1);
    let short = BulletShot {
        reach: 15.0,
        ..FIRE
    };
    let rays = fire_rays(
        &short,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, Some(player_at(-20.0))),
        &mut rng,
        &mut no_targets(),
    );
    assert!(rays.iter().all(|r| r.end == RayEnd::Nothing));
}

#[test]
fn the_ray_is_thick_for_the_player_by_half_a_metre() {
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(1);
    // The player's capsule is 0.4 m round; a ray 0.8 m to the side is inside 0.4 + 0.5, 1.0 m is out.
    for (offset, hit) in [(0.8, true), (1.0, false)] {
        let rays = fire_rays(
            &BulletShot { count: 1, ..FIRE },
            NO_SCATTER,
            Vec3::new(offset, -0.5, 0.0),
            Vec3::NEG_Z,
            None,
            &ctx(&world, Some(player_at(-20.0))),
            &mut rng,
            &mut no_targets(),
        );
        assert_eq!(
            matches!(rays[0].end, RayEnd::Player(_)),
            hit,
            "offset {offset}"
        );
    }
}

#[test]
fn another_puppet_in_the_way_takes_the_hit_as_the_owners() {
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(9),
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: 1.0 },
        position: Vec3::new(0.0, 0.0, -8.0),
        material: PhysMaterialId(0),
    }]);
    let mut other = Dummy {
        id: TargetId(9),
        collider: ColliderId(9),
        received: Vec::new(),
    };
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, Some(player_at(-20.0))),
        &mut rng,
        &mut [&mut other as &mut dyn DamageTarget],
    );
    assert!(rays.iter().all(|r| matches!(
        r.end,
        RayEnd::Puppet {
            target: TargetId(9),
            ..
        }
    )));
    assert_eq!(other.received.len(), 6);
    assert!(
        other
            .received
            .iter()
            .all(|h| h.dealer == OWNER && h.amount == 5.0 && h.damage_type == DamageType::Bullet)
    );
}

#[test]
fn a_shooter_never_hits_itself() {
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![DynamicCollider {
        id: OWNER_COLLIDER,
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: 2.0 },
        position: Vec3::ZERO,
        material: PhysMaterialId(0),
    }]);
    let mut me = Dummy {
        id: OWNER,
        collider: OWNER_COLLIDER,
        received: Vec::new(),
    };
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        None,
        &ctx(&world, None),
        &mut rng,
        &mut [&mut me as &mut dyn DamageTarget],
    );
    assert!(me.received.is_empty());
    assert!(rays.iter().all(|r| r.end == RayEnd::Nothing));
}

#[test]
fn the_scatter_stays_inside_the_ring_and_is_the_same_for_the_same_seed() {
    // D 10, radii 1..3: every ray is between atan(0.1) and atan(0.3) off the aim.
    let shot = BulletShot { count: 200, ..FIRE };
    let ring = ScatterRing {
        distance: 10.0,
        min: 1.0,
        max: 3.0,
    };
    let world = QueryWorld::new();
    let run = |seed| {
        let mut rng = ScatterLcg::new(seed);
        fire_rays(
            &shot,
            ring,
            Vec3::ZERO,
            Vec3::NEG_Z,
            None,
            &ctx(&world, None),
            &mut rng,
            &mut no_targets(),
        )
    };
    let a = run(3);
    let (lo, hi) = (0.1f32.atan(), 0.3f32.atan());
    for r in &a {
        let off = r.direction.dot(Vec3::NEG_Z).clamp(-1.0, 1.0).acos();
        assert!(off >= lo - 1e-3 && off <= hi + 1e-3, "{off}");
    }
    assert!(
        a.iter().any(|r| r.direction.x.abs() > 0.02),
        "it does spread"
    );
    assert_eq!(a, run(3), "deterministic");
    assert_ne!(a, run(4));
}

#[test]
fn a_ray_follows_the_aim_it_is_given() {
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(1);
    let aim = Vec3::new(1.0, 0.5, -2.0).normalize();
    let rays = fire_rays(
        &BulletShot { count: 1, ..FIRE },
        NO_SCATTER,
        Vec3::ZERO,
        aim,
        None,
        &ctx(&world, None),
        &mut rng,
        &mut no_targets(),
    );
    assert!((rays[0].direction - aim).length() < 1e-5);
}

#[test]
fn drawn_pairs_come_out_in_order_and_repeat_the_last() {
    let mut src = crate::action_select::ActionRng::for_key(3);
    let mut copy = src;
    let mut pairs = DrawnPairs::draw(2, &mut src);
    use crate::action_select::UnitRng;
    let want = [
        (copy.next_unit(), copy.next_unit()),
        (copy.next_unit(), copy.next_unit()),
    ];
    assert_eq!(pairs.next_pair(), want[0]);
    assert_eq!(pairs.next_pair(), want[1]);
    assert_eq!(pairs.next_pair(), want[1]);
}

/// A sphere of one metre at `position` as collider and target 9.
fn neighbour(position: Vec3) -> (QueryWorld, Dummy) {
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(9),
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: 1.0 },
        position,
        material: PhysMaterialId(0),
    }]);
    let other = Dummy {
        id: TargetId(9),
        collider: ColliderId(9),
        received: Vec::new(),
    };
    (world, other)
}

fn one_ray(context: &RayContext<'_>, wall: Option<Struck>, other: &mut Dummy) -> RayShot {
    let mut rng = ScatterLcg::new(1);
    fire_rays(
        &BulletShot { count: 1, ..FIRE },
        NO_SCATTER,
        Vec3::ZERO,
        Vec3::NEG_Z,
        wall,
        context,
        &mut rng,
        &mut [other as &mut dyn DamageTarget],
    )[0]
}

#[test]
fn the_ray_is_thick_for_another_puppet_and_passes_the_owners_mount() {
    // The centre line passes 0.2 m outside the sphere: the thick part still meets it.
    let (world, mut other) = neighbour(Vec3::new(1.2, 0.0, -8.0));
    let ray = one_ray(&ctx(&world, None), None, &mut other);
    assert!(matches!(ray.end, RayEnd::Puppet { .. }), "{ray:?}");
    assert!(ray.hit.is_some());

    // The same body in the line, as the shooter's ride: passed.
    let (world, mut other) = neighbour(Vec3::new(0.0, 0.0, -8.0));
    let skip = [ColliderId(9)];
    let empty = QueryWorld::new();
    let context = RayContext {
        bodies: &empty,
        skip: &skip,
        ..ctx(&world, None)
    };
    assert_eq!(one_ray(&context, None, &mut other).end, RayEnd::Nothing);
    assert!(other.received.is_empty());
}

#[test]
fn a_muzzle_behind_a_wall_hits_the_wall() {
    let world = wall_world(1.0);
    let context = ctx(&world, Some(player_at(-20.0)));
    let eye = Vec3::ZERO;
    assert_eq!(muzzle_wall(&context, eye, Vec3::new(0.0, 0.0, -0.5)), None);
    let muzzle = Vec3::new(0.0, 0.0, -1.5);
    let wall = muzzle_wall(&context, eye, muzzle).expect("the wall is between");
    assert!((wall.point().z + 1.0).abs() < 1e-3);

    let (_, mut other) = neighbour(Vec3::ZERO);
    let mut rng = ScatterLcg::new(1);
    let rays = fire_rays(
        &FIRE,
        NO_SCATTER,
        muzzle,
        Vec3::NEG_Z,
        Some(wall),
        &context,
        &mut rng,
        &mut [&mut other as &mut dyn DamageTarget],
    );
    for r in &rays {
        assert_eq!(r.end, RayEnd::World, "not the player past the muzzle");
        assert_eq!(r.point, wall.point());
        assert_eq!(r.distance, 0.0, "no trail");
    }
}

#[test]
fn a_bullet_pushes_the_player_along_its_way_and_up() {
    let push = player_push(Vec3::NEG_Z);
    assert!(
        (push.length() - 2.5).abs() < 1e-4,
        "250 over 100 kg: {push}"
    );
    assert!((push.y / -push.z - 0.5).abs() < 1e-4, "{push}");
}
