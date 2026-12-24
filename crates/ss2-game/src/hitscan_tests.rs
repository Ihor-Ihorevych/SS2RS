//! Unit tests for [`super::fire_hitscan`] and [`super::pellet_local_direction`], against
//! `docs/re/hitscan-shot.md`'s own worked test vectors (section "Test vectors"), a synthetic
//! world and a fixed [`ScatterLcg`] seed.

use super::*;
use ss2_core::math::Vec3;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

/// A single quad wall at `z = -10`, facing the camera (normal `+Z`), 20 by 20 metres.
fn wall_world() -> QueryWorld {
    let v = [
        Vec3::new(-10.0, -10.0, -10.0),
        Vec3::new(10.0, -10.0, -10.0),
        Vec3::new(10.0, 10.0, -10.0),
        Vec3::new(-10.0, 10.0, -10.0),
    ];
    let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap();
    let count = mesh.triangle_count();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(0); count]).unwrap();
    w
}

const COLT: ScatterClass = ScatterClass {
    pellets: 1,
    damage: 10.0,
    damage_type: DamageType::Bullet,
    scatter_distance: 10.0,
    radius_min: 0.0,
    radius_max: 0.0,
    pattern: &[],
    stretch: (1.0, 1.0),
    range: 100.0,
    ray_radius: 0.0,
};

const AUTO_SHOTGUN: ScatterClass = ScatterClass {
    pellets: 7,
    damage: 12.0,
    damage_type: DamageType::Slug,
    scatter_distance: 100.0,
    radius_min: 0.0,
    radius_max: 0.5,
    pattern: &[
        (-0.06, 0.02),
        (0.00, 0.02),
        (0.06, 0.02),
        (-0.08, -0.02),
        (-0.02, -0.02),
        (0.02, -0.02),
        (0.08, -0.02),
    ],
    stretch: (0.5, 0.5),
    range: 200.0,
    ray_radius: 0.0,
};

#[test]
fn an_exact_shot_with_no_scatter_and_no_pattern_always_points_straight_ahead() {
    // Test vector 3: Colt single player, D = 10, both radii 0: the direction is the aim exactly
    // for every u1, u2.
    for (u1, u2) in [(0.0, 0.0), (0.5, 0.5), (0.999, 0.25), (1.0, 0.9)] {
        let dir = pellet_local_direction(&[], (1.0, 1.0), 10.0, 0.0, 0.0, u1, u2, 0);
        assert!((dir - Vec3::NEG_Z).length() < 1e-5, "{dir:?}");
    }
}

#[test]
fn the_uzi_s_scatter_ring_matches_the_worked_example() {
    // Test vector 2: D = 100, Rmin = 0.1, Rmax = 2; u1 = u2 = 0.25 gives offset (0, 0.0105), i.e.
    // about 0.6 degrees above the aim.
    let dir = pellet_local_direction(&[], (1.0, 1.0), 100.0, 0.1, 2.0, 0.25, 0.25, 0);
    // Un-normalised local offset is (0, 0.0105, -1); normalised y is close to 0.0105.
    assert!((dir.y - 0.0105).abs() < 2e-4, "{dir:?}");
    assert!(dir.x.abs() < 1e-6, "{dir:?}");
    // u1 = 0 gives the minimum ring radius (0.001, i.e. atan(0.001) ~= 0.057 degrees).
    let min = pellet_local_direction(&[], (1.0, 1.0), 100.0, 0.1, 2.0, 0.0, 0.25, 0);
    assert!(min.y.abs() < 1.1e-3, "{min:?}");
    // u1 -> 1 approaches the maximum ring radius (0.02).
    let max = pellet_local_direction(&[], (1.0, 1.0), 100.0, 0.1, 2.0, 0.999, 0.25, 0);
    assert!((max.y - 0.02).abs() < 1e-3, "{max:?}");
}

#[test]
fn the_auto_shotgun_s_fan_matches_the_worked_pellet() {
    // Test vector 4: pellet 3, entry (-0.08, -0.02), stretch (0.5, 0.5): pattern point
    // (-0.04, -0.01); with u1 = u2 = 0 the ring adds nothing, so the local offset is exactly
    // (-0.04, -0.01, -1), normalised.
    let dir = pellet_local_direction(
        AUTO_SHOTGUN.pattern,
        AUTO_SHOTGUN.stretch,
        AUTO_SHOTGUN.scatter_distance,
        AUTO_SHOTGUN.radius_min,
        AUTO_SHOTGUN.radius_max,
        0.0,
        0.0,
        3,
    );
    let want = Vec3::new(-0.04, -0.01, -1.0).normalize();
    assert!((dir - want).length() < 1e-5, "{dir:?}");
    // Pellet 7 (one past the table's 7 entries) repeats entry 0.
    let repeat = pellet_local_direction(
        AUTO_SHOTGUN.pattern,
        AUTO_SHOTGUN.stretch,
        AUTO_SHOTGUN.scatter_distance,
        AUTO_SHOTGUN.radius_min,
        AUTO_SHOTGUN.radius_max,
        0.0,
        0.0,
        7,
    );
    let entry0 = pellet_local_direction(
        AUTO_SHOTGUN.pattern,
        AUTO_SHOTGUN.stretch,
        AUTO_SHOTGUN.scatter_distance,
        AUTO_SHOTGUN.radius_min,
        AUTO_SHOTGUN.radius_max,
        0.0,
        0.0,
        0,
    );
    assert_eq!(repeat, entry0);
}

#[test]
fn the_auto_shotgun_fires_seven_pellets_spread_within_its_own_cone() {
    let world = wall_world();
    let mut rng = ScatterLcg::new(42);
    let mut targets: [&mut dyn DamageTarget; 0] = [];
    let hits = fire_hitscan(
        &AUTO_SHOTGUN,
        Vec3::new(0.0, 0.0, 10.0),
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng,
        &world,
        &world,
        &mut targets,
    );
    assert_eq!(hits.len(), 7, "one per pellet");
    for (i, h) in hits.iter().enumerate() {
        assert_eq!(h.pellet, i as u32);
        // Every pellet still points mostly forward (within the shotgun's own small cone) and
        // hits the wall 20 m away.
        assert!(h.direction.z < -0.9, "{h:?}");
        assert!((h.distance - 20.0).abs() < 0.5, "{h:?}");
        // The maximum ring radius at this distance is Rmax / D = 0.5 / 100 = 0.005, plus the
        // pattern's own fan (at most 0.04 + a touch of stretch) in x/y relative to the unit
        // forward vector — well inside half a metre either way at this range.
        assert!(h.point.x.abs() < 1.0 && h.point.y.abs() < 1.0, "{h:?}");
    }
    // Two different pellets took two different scatter offsets (not all identical).
    assert!(hits[0].point != hits[1].point || hits[0].direction != hits[1].direction);
}

/// A target standing right in front of the ray. `dies` (T09-003) configures what
/// [`DamageTarget::receive_damage`] reports back, for the kill-credit tests below.
struct Dummy {
    id: TargetId,
    collider: ColliderId,
    position: Vec3,
    received: Vec<(f32, DamageType, TargetId, Vec3)>,
    dies: bool,
}
impl DamageTarget for Dummy {
    fn target_id(&self) -> TargetId {
        self.id
    }
    fn collider_id(&self) -> ColliderId {
        self.collider
    }
    fn position(&self) -> Vec3 {
        self.position
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        self.received
            .push((hit.amount, hit.damage_type, hit.dealer, hit.direction));
        self.dies
    }
}

#[test]
fn the_colt_hits_a_wall_at_the_right_point_and_deals_no_damage_with_no_target() {
    let world = wall_world();
    let mut rng = ScatterLcg::new(1);
    let origin = Vec3::new(2.0, 3.0, 5.0);
    let mut targets: [&mut dyn DamageTarget; 0] = [];
    let hits = fire_hitscan(
        &COLT,
        origin,
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng,
        &world,
        &world,
        &mut targets,
    );
    assert_eq!(hits.len(), 1);
    let h = hits[0];
    assert_eq!(h.direction, Vec3::NEG_Z, "no scatter, no pattern");
    assert!(
        (h.point - Vec3::new(2.0, 3.0, -10.0)).length() < 1e-4,
        "{h:?}"
    );
    assert!((h.distance - 15.0).abs() < 1e-4);
    assert_eq!(h.target, None);
}

#[test]
fn a_hitscan_pellet_damages_the_target_it_hits_truncated_toward_zero() {
    use ss2_physics::query::DynamicCollider;
    use ss2_physics::spatial::Layers;

    let mut world = QueryWorld::new();
    let target_collider = ColliderId(5);
    world.set_dynamic(vec![DynamicCollider {
        id: target_collider,
        layers: Layers::ALL,
        shape: ss2_physics::query::Shape::Sphere { radius: 1.0 },
        position: Vec3::new(0.0, 0.0, -5.0),
        material: PhysMaterialId(0),
    }]);
    let mut dummy = Dummy {
        id: TargetId(1),
        collider: target_collider,
        position: Vec3::new(0.0, 0.0, -5.0),
        received: Vec::new(),
        dies: false,
    };
    let mut rng = ScatterLcg::new(7);
    // damage 10.5, multiplier 2.5 -> 26.25, truncated toward zero -> 26.
    let class = ScatterClass {
        damage: 10.5,
        ..COLT
    };
    let mut targets: [&mut dyn DamageTarget; 1] = [&mut dummy];
    let hits = fire_hitscan(
        &class,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(0),
        None,
        2.5,
        &mut rng,
        &world,
        &world,
        &mut targets,
    );
    assert_eq!(hits[0].target, Some(TargetId(1)));
    assert_eq!(
        dummy.received,
        vec![(26.0, DamageType::Bullet, TargetId(0), Vec3::NEG_Z)]
    );
    assert!(!hits[0].killed, "the dummy answered false");
}

/// T09-003: a pellet that hits a target reporting back `true` from `receive_damage` sets the
/// returned `HitscanHit::killed`, so a caller (`crate::weapon_fire::fire_weapon`) can build kill
/// credit from it.
#[test]
fn a_fatal_pellet_sets_the_hitscan_hit_s_own_killed_flag() {
    use ss2_physics::query::DynamicCollider;
    use ss2_physics::spatial::Layers;

    let mut world = QueryWorld::new();
    let target_collider = ColliderId(5);
    world.set_dynamic(vec![DynamicCollider {
        id: target_collider,
        layers: Layers::ALL,
        shape: ss2_physics::query::Shape::Sphere { radius: 1.0 },
        position: Vec3::new(0.0, 0.0, -5.0),
        material: PhysMaterialId(0),
    }]);
    let mut dummy = Dummy {
        id: TargetId(1),
        collider: target_collider,
        position: Vec3::new(0.0, 0.0, -5.0),
        received: Vec::new(),
        dies: true,
    };
    let mut rng = ScatterLcg::new(7);
    let mut targets: [&mut dyn DamageTarget; 1] = [&mut dummy];
    let hits = fire_hitscan(
        &COLT,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(42),
        None,
        1.0,
        &mut rng,
        &world,
        &world,
        &mut targets,
    );
    assert_eq!(hits[0].target, Some(TargetId(1)));
    assert!(hits[0].killed);
    assert_eq!(dummy.received[0].2, TargetId(42), "the shooter's own id");
}

#[test]
fn the_excluded_collider_is_never_hit() {
    use ss2_physics::query::DynamicCollider;
    use ss2_physics::spatial::Layers;

    let shooter = ColliderId(9);
    // The shooter's own collider sits between the origin and the wall.
    let mut combined = wall_world();
    combined.set_dynamic(vec![DynamicCollider {
        id: shooter,
        layers: Layers::ALL,
        shape: ss2_physics::query::Shape::Sphere { radius: 0.3 },
        position: Vec3::new(0.0, 0.0, -1.0),
        material: PhysMaterialId(0),
    }]);
    let mut rng = ScatterLcg::new(3);
    let mut targets: [&mut dyn DamageTarget; 0] = [];
    let hits = fire_hitscan(
        &COLT,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(0),
        Some(shooter),
        1.0,
        &mut rng,
        &combined,
        &combined,
        &mut targets,
    );
    // Excluded: the ray passes through the shooter's own body and still hits the wall behind it.
    assert!((hits[0].distance - 10.0).abs() < 1e-4, "{:?}", hits[0]);
}

#[test]
fn firing_the_same_shot_twice_with_the_same_seed_gives_the_same_result() {
    let world = wall_world();
    let mut targets_a: [&mut dyn DamageTarget; 0] = [];
    let mut rng_a = ScatterLcg::new(123);
    let a = fire_hitscan(
        &AUTO_SHOTGUN,
        Vec3::new(1.0, 0.0, 5.0),
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng_a,
        &world,
        &world,
        &mut targets_a,
    );
    let mut targets_b: [&mut dyn DamageTarget; 0] = [];
    let mut rng_b = ScatterLcg::new(123);
    let b = fire_hitscan(
        &AUTO_SHOTGUN,
        Vec3::new(1.0, 0.0, 5.0),
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng_b,
        &world,
        &world,
        &mut targets_b,
    );
    assert_eq!(a, b);
}

#[test]
fn a_miss_reaches_the_full_range() {
    // An empty world: nothing is hit, so the pellet travels the full range.
    let world = QueryWorld::new();
    let mut rng = ScatterLcg::new(2);
    let mut targets: [&mut dyn DamageTarget; 0] = [];
    let hits = fire_hitscan(
        &COLT,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut rng,
        &world,
        &world,
        &mut targets,
    );
    assert_eq!(hits[0].target, None);
    assert!((hits[0].distance - COLT.range).abs() < 1e-4);
    assert!((hits[0].point - Vec3::new(0.0, 0.0, -COLT.range)).length() < 1e-4);
}

#[test]
fn the_scatter_lcg_gives_a_well_spread_uniform_sequence() {
    let mut rng = ScatterLcg::new(99);
    let mut xs = Vec::new();
    for _ in 0..2000 {
        let (u1, u2) = rng.next_pair();
        assert!(
            (0.0..1.0).contains(&u1) && (0.0..1.0).contains(&u2),
            "{u1} {u2}"
        );
        xs.push(u1);
    }
    let mean: f32 = xs.iter().sum::<f32>() / xs.len() as f32;
    assert!((mean - 0.5).abs() < 0.05, "mean {mean}");
}

/// T09-212: a muzzle behind a wall: every pellet's hit is the wall point, nothing is damaged.
#[test]
fn a_wall_between_eye_and_muzzle_is_every_pellets_hit() {
    let eye = Vec3::new(1.0, 2.0, 3.0);
    let along = Vec3::NEG_Z;
    let hits = wall_hits(&AUTO_SHOTGUN, eye, along, 0.3);
    assert_eq!(hits.len(), 7);
    for (i, hit) in hits.iter().enumerate() {
        assert_eq!(hit.pellet as usize, i);
        assert_eq!(hit.origin, eye);
        assert_eq!(hit.point, Vec3::new(1.0, 2.0, 2.7));
        assert!((hit.distance - 0.3).abs() < 1e-6);
        assert!(hit.target.is_none() && !hit.killed);
    }
}

/// One Colt pellet from the origin down `-Z` past a body whose side is 0.3 m off the line, with
/// the ray radius `ray_radius` and, when `wall` is given, the quad with those corners (both ways
/// round) as the level.
fn graze(ray_radius: f32, wall: Option<[Vec3; 4]>) -> HitscanHit {
    use ss2_physics::query::{DynamicCollider, Shape};
    use ss2_physics::spatial::Layers;

    let mut world = wall_world();
    if let Some(v) = wall {
        let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2]).unwrap();
        let count = mesh.triangle_count();
        world
            .set_static(mesh, vec![PhysMaterialId(0); count])
            .unwrap();
    }
    let body = DynamicCollider {
        id: ColliderId(5),
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: 0.4 },
        position: Vec3::new(0.7, 0.0, -5.0),
        material: PhysMaterialId(0),
    };
    let mut bodies = QueryWorld::new();
    bodies.set_dynamic(vec![body]);
    let mut dummy = Dummy {
        id: TargetId(1),
        collider: ColliderId(5),
        position: body.position,
        received: Vec::new(),
        dies: false,
    };
    let mut targets: [&mut dyn DamageTarget; 1] = [&mut dummy];
    let class = ScatterClass { ray_radius, ..COLT };
    fire_hitscan(
        &class,
        Vec3::ZERO,
        Quat::IDENTITY,
        TargetId(0),
        None,
        1.0,
        &mut ScatterLcg::new(1),
        &world,
        &bodies,
        &mut targets,
    )[0]
}

#[test]
fn a_thick_ray_meets_a_body_beside_the_line_and_a_thin_one_passes_it() {
    let thick = graze(0.5, None);
    assert_eq!(thick.target, Some(TargetId(1)));
    assert!(thick.thick.is_some() && thick.distance < 5.0, "{thick:?}");
    assert_eq!(graze(0.0, None).target, None);
}

#[test]
fn a_thick_ray_does_not_reach_behind_a_wall() {
    // A wall beside the line, between it and the body.
    let beside = [
        Vec3::new(0.15, -5.0, -3.0),
        Vec3::new(0.15, -5.0, -7.0),
        Vec3::new(0.15, 5.0, -7.0),
        Vec3::new(0.15, 5.0, -3.0),
    ];
    assert_eq!(graze(0.5, Some(beside)).target, None);
    // A wall the line itself runs into, with the body just behind it.
    let across = [
        Vec3::new(-5.0, -5.0, -4.6),
        Vec3::new(5.0, -5.0, -4.6),
        Vec3::new(5.0, 5.0, -4.6),
        Vec3::new(-5.0, 5.0, -4.6),
    ];
    assert_eq!(graze(0.5, Some(across)).target, None);
}

#[test]
fn what_the_wall_test_meets_takes_every_pellet() {
    let collider = ColliderId(5);
    let mut dummy = Dummy {
        id: TargetId(1),
        collider,
        position: Vec3::new(0.0, 0.0, -0.3),
        received: Vec::new(),
        dies: true,
    };
    let met = Hit {
        collider: Some(collider),
        point: Vec3::new(0.0, 0.0, -0.3),
        normal: Vec3::Z,
        distance: 0.3,
        material: PhysMaterialId(0),
        triangle: None,
        started_overlapping: false,
    };
    let mut hits = wall_hits(&COLT, Vec3::ZERO, Vec3::NEG_Z, 0.3);
    let mut targets: [&mut dyn DamageTarget; 1] = [&mut dummy];
    strike_wall(&COLT, &mut hits, met, TargetId(0), 1.0, &mut targets);
    assert_eq!(hits[0].target, Some(TargetId(1)));
    assert!(hits[0].killed);
    assert_eq!(
        dummy.received,
        vec![(10.0, DamageType::Bullet, TargetId(0), Vec3::NEG_Z)]
    );
}
