use super::*;
use crate::items::{STANDARD_ITEM_HULL, touches_item};
use crate::player_hull::PlayerHull;
use ss2_core::math::Mat4;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const DT: f32 = 1.0 / 60.0;
const GRAVITY: f32 = 30.0;
const MIDDLE: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// A static world of one quadrilateral, given as its corners.
fn quad(corners: [Vec3; 4]) -> QueryWorld {
    let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, vec![PhysMaterialId::default(); 2])
        .unwrap();
    world
}

/// A floor 100 m across at height `y` whose height rises by `slope` metres per metre of x.
fn floor(y: f32, slope: f32) -> QueryWorld {
    let at = |x: f32, z: f32| Vec3::new(x, y + slope * x, z);
    quad([
        at(-50.0, -50.0),
        at(-50.0, 50.0),
        at(50.0, 50.0),
        at(50.0, -50.0),
    ])
}

fn run(
    body: &mut FreeBody,
    world: &QueryWorld,
    mut at: Vec3,
    no_gravity: bool,
    seconds: f32,
) -> Vec3 {
    let mut time = 0.0;
    while time < seconds {
        at = body.step(
            world,
            &STANDARD_ITEM_HULL,
            MIDDLE,
            at,
            GRAVITY,
            no_gravity,
            DT,
        );
        time += DT;
    }
    at
}

#[test]
fn an_item_with_gravity_falls_to_the_floor_and_is_picked_up_there() {
    let world = floor(0.0, 0.0);
    let start = Vec3::new(1.0, 8.0, 2.0);
    let standing = PlayerHull::standing(Vec3::new(1.0, 0.0, 2.0));
    let matrix = Mat4::from_translation;
    assert!(!touches_item(matrix(start), &STANDARD_ITEM_HULL, &standing));
    let mut body = FreeBody::new(start, false);
    // Half way: in the air, falling.
    let half = run(&mut body, &world, start, false, 0.4);
    assert!(
        (half.y - (8.0 - 0.5 * GRAVITY * 0.4 * 0.4)).abs() < 0.3,
        "{half}"
    );
    assert_eq!(body.motion(), Motion::Moving);
    let rest = run(&mut body, &world, half, false, 2.0);
    assert!(rest.y.abs() < 0.02, "{rest}");
    assert!(
        (rest.x - 1.0).abs() < 1e-3 && (rest.z - 2.0).abs() < 1e-3,
        "{rest}"
    );
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
    assert!(!body.is_awake());
    assert!(touches_item(matrix(rest), &STANDARD_ITEM_HULL, &standing));
}

#[test]
fn an_item_without_gravity_stays_where_it_is() {
    let world = floor(0.0, 0.0);
    let start = Vec3::new(0.0, 5.0, 0.0);
    let mut body = FreeBody::new(start, true);
    assert!(!body.is_awake());
    assert_eq!(run(&mut body, &world, start, true, 2.0), start);
}

#[test]
fn an_item_with_nothing_under_it_keeps_its_place() {
    let world = floor(0.0, 0.0);
    let start = Vec3::new(500.0, 5.0, 0.0);
    let mut body = FreeBody::new(start, false);
    assert_eq!(run(&mut body, &world, start, false, 1.0), start);
    assert_eq!(body.motion(), Motion::Still);
}

#[test]
fn an_item_placed_on_or_a_little_into_the_floor_stays_on_it() {
    let world = floor(0.0, 0.0);
    for height in [0.0, -0.3, 0.004] {
        let start = Vec3::new(0.0, height, 0.0);
        let mut body = FreeBody::new(start, false);
        let rest = run(&mut body, &world, start, false, 1.0);
        assert!((-0.01..0.06).contains(&rest.y), "{height}: {rest}");
        assert_eq!(
            body.motion(),
            Motion::Resting { on_moving: false },
            "{height}"
        );
    }
}

#[test]
fn a_gentle_slope_holds_an_item_and_a_steep_one_lets_it_slide() {
    let gentle = floor(0.0, 0.5);
    let start = Vec3::new(0.0, 4.0, 0.0);
    let mut body = FreeBody::new(start, false);
    let rest = run(&mut body, &gentle, start, false, 3.0);
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
    assert!(rest.x.abs() < 0.1, "{rest}");
    // The ball touches the slope beside its lowest point, so the origin stands a little over
    // the surface under it: radius / cos - radius.
    let over = rest.y - 0.5 * rest.x;
    assert!((over - (1.25_f32.sqrt() - 1.0)).abs() < 0.02, "{rest}");
    let steep = floor(0.0, 1.7);
    let mut body = FreeBody::new(start, false);
    let slid = run(&mut body, &steep, start, false, 2.0);
    assert!(slid.x < -3.0, "it slid down the slope: {slid}");
}

#[test]
fn a_thrown_item_follows_its_arc_and_lands() {
    let world = floor(0.0, 0.0);
    let start = Vec3::new(0.0, 0.0, 0.0);
    let velocity = Vec3::new(4.0, 15.0, 0.0);
    let mut body = FreeBody::new(start, false);
    body.launch(velocity, false);
    // The top of the arc: after v/g = 0.5 s, v^2 / 2g = 3.75 m up and 2 m on.
    let top = run(&mut body, &world, start, false, 0.5);
    assert!(
        (top.y - 3.75).abs() < 0.2 && (top.x - 2.0).abs() < 0.15,
        "{top}"
    );
    let rest = run(&mut body, &world, top, false, 3.0);
    assert!(rest.y.abs() < 0.02, "{rest}");
    // It lands after 1 s at x = 4; the landing's friction (as much as the 15 m/s it fell
    // with) stops its 4 m/s there.
    assert!((rest.x - 4.0).abs() < 0.3, "{rest}");
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
}

#[test]
fn a_thrown_item_without_gravity_flies_straight_until_it_meets_something() {
    let wall = quad([
        Vec3::new(6.0, -10.0, -10.0),
        Vec3::new(6.0, -10.0, 10.0),
        Vec3::new(6.0, 10.0, 10.0),
        Vec3::new(6.0, 10.0, -10.0),
    ]);
    let start = Vec3::ZERO;
    let mut body = FreeBody::new(start, true);
    body.launch(Vec3::new(5.0, 0.0, 0.0), false);
    let end = run(&mut body, &wall, start, true, 3.0);
    assert!((end.x - 5.0).abs() < 0.1 && end.y.abs() < 1e-3, "{end}");
}

#[test]
fn an_auto_fall_spawn_starts_on_the_ground_below_it() {
    let world = floor(0.0, 0.0);
    let start = Vec3::new(0.0, 12.0, 0.0);
    let mut body = FreeBody::new(start, true);
    body.launch(Vec3::ZERO, true);
    assert!(body.is_awake());
    let at = run(&mut body, &world, start, true, DT);
    assert!(at.y.abs() < 1e-3, "{at}");
}

#[test]
fn an_item_on_a_prop_falls_when_the_prop_is_gone() {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(1),
        layers: Layers::BODY,
        shape: Shape::Box {
            half_extents: Vec3::splat(1.0),
        },
        position: Vec3::new(0.0, 1.0, 0.0),
        material: PhysMaterialId::default(),
    }]);
    let start = Vec3::new(0.0, 5.0, 0.0);
    let mut body = FreeBody::new(start, false);
    let on_top = run(&mut body, &world, start, false, 2.0);
    assert!((on_top.y - 2.0).abs() < 0.03, "{on_top}");
    assert_eq!(body.motion(), Motion::Resting { on_moving: true });
    // It stays put while the crate is there.
    assert_eq!(run(&mut body, &world, on_top, false, 0.5), on_top);
    world.set_dynamic(Vec::new());
    let down = run(&mut body, &world, on_top, false, 2.0);
    assert!(down.y.abs() < 0.02, "{down}");
}

#[test]
fn a_puppet_is_no_floor_for_an_item() {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(1),
        layers: PUPPET_LAYER,
        shape: Shape::Sphere { radius: 1.0 },
        position: Vec3::new(0.0, 1.0, 0.0),
        material: PhysMaterialId::default(),
    }]);
    let start = Vec3::new(0.0, 5.0, 0.0);
    let mut body = FreeBody::new(start, false);
    let rest = run(&mut body, &world, start, false, 2.0);
    assert!(rest.y.abs() < 0.02, "{rest}");
}

#[test]
fn an_item_made_inside_a_prop_stays_until_the_prop_is_gone() {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(7),
        layers: Layers::BODY,
        shape: Shape::Box {
            half_extents: Vec3::splat(4.0),
        },
        position: Vec3::new(0.0, 10.0, 0.0),
        material: PhysMaterialId::default(),
    }]);
    let start = Vec3::new(0.0, 9.0, 0.0);
    let mut body = FreeBody::new(start, false);
    assert_eq!(run(&mut body, &world, start, false, 2.0), start);
    assert_eq!(body.motion(), Motion::Held(ColliderId(7)));
    world.set_dynamic(Vec::new());
    let down = run(&mut body, &world, start, false, 2.0);
    assert!(down.y.abs() < 0.02, "{down}");
}
