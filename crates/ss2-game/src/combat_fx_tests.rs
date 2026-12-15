use ss2_physics::query::QueryWorld;
use ss2_physics::spatial::TriMesh;

use super::*;

/// A floor at y = 0 made of material 3.
fn floor() -> QueryWorld {
    let v = [
        Vec3::new(-10.0, 0.0, -10.0),
        Vec3::new(10.0, 0.0, -10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(-10.0, 0.0, 10.0),
    ];
    let mesh = TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(3); 2]).unwrap();
    w
}

fn pellet(direction: Vec3, distance: f32) -> HitscanHit {
    let origin = Vec3::new(0.0, 2.0, 0.0);
    HitscanHit {
        pellet: 0,
        origin,
        direction,
        point: origin + direction * distance,
        distance,
        target: None,
        killed: false,
        thick: None,
    }
}

#[test]
fn a_pellet_that_meets_the_level_queues_its_surface_and_a_miss_queues_nothing() {
    let mut queue = FxQueue::default();
    let gameplay = GameplayWorld::new();
    hitscan_impacts(
        &[pellet(Vec3::NEG_Y, 2.0), pellet(Vec3::Y, 100.0)],
        &floor(),
        &gameplay,
        &mut queue,
    );
    let fx = queue.take();
    let [CombatFx::Impact(impact)] = fx.as_slice() else {
        panic!("one impact: {fx:?}");
    };
    assert_eq!(impact.surface, Surface::World(PhysMaterialId(3)));
    assert!(impact.point.y.abs() < 1e-3, "{:?}", impact.point);
    assert!((impact.normal - Vec3::Y).length() < 1e-3);
    assert_eq!(impact.direction, Vec3::NEG_Y);
    assert!(queue.is_empty());
}

#[test]
fn the_queue_keeps_the_newest_events() {
    let mut queue = FxQueue::default();
    for i in 0..MAX_QUEUED + 3 {
        queue.push(CombatFx::Impact(SurfaceImpact {
            surface: Surface::World(PhysMaterialId(0)),
            point: Vec3::splat(i as f32),
            normal: Vec3::Y,
            direction: Vec3::NEG_Y,
        }));
    }
    assert_eq!(queue.len(), MAX_QUEUED);
    let first = queue.take().remove(0);
    assert!(matches!(first, CombatFx::Impact(i) if i.point.x == 3.0));
}

#[test]
fn a_projectile_source_is_the_file_however_it_is_spelled() {
    let a = ProjectileSource::of("Content/A/Rocket.ep");
    assert_eq!(a, ProjectileSource::of("content\\a\\ROCKET.EP"));
    assert_ne!(a, ProjectileSource::of("Content/A/Grenade.ep"));
    assert_ne!(a, ProjectileSource::NONE);
}

#[test]
fn each_pellet_of_a_hitscan_weapon_leaves_its_weapon_s_trail() {
    let hit = crate::hitscan::HitscanHit {
        pellet: 0,
        origin: Vec3::Y,
        direction: Vec3::NEG_Z,
        point: Vec3::new(0.0, 1.0, -15.0),
        distance: 15.0,
        target: None,
        killed: false,
        thick: None,
    };
    let mut queue = FxQueue::default();
    hitscan_trails(12, &[hit], &mut queue);
    hitscan_trails(5, &[hit], &mut queue);
    hitscan_trails(6, &[hit], &mut queue);
    let moving: Vec<bool> = queue
        .take()
        .into_iter()
        .filter_map(|e| match e {
            CombatFx::Trail(t) => Some(t.moving),
            _ => None,
        })
        .collect();
    assert_eq!(moving, [false, true]);
}
