use super::*;
use crate::items::{STANDARD_ITEM_HULL, touches_item};
use crate::player_hull::PlayerHull;
use ss2_core::math::{Mat4, Quat};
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
            SurfaceTable::default().for_body(Surface::DEFAULT),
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
    let gentle = floor(0.0, 0.4);
    let start = Vec3::new(0.0, 4.0, 0.0);
    let mut body = FreeBody::new(start, false);
    let rest = run(&mut body, &gentle, start, false, 3.0);
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
    // (It lands with a bounce and a slide, and comes to rest on the slope.)
    assert!(rest.x.abs() < 1.5, "{rest}");
    // The ball touches the slope beside its lowest point, so the origin stands a little over
    // the surface under it: radius / cos - radius.
    let over = rest.y - 0.4 * rest.x;
    assert!((over - (1.16_f32.sqrt() - 1.0)).abs() < 0.02, "{rest}");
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
    // It meets the wall after a second, 5 m on (the ball is 1 m across to its middle).
    let at_wall = run(&mut body, &wall, start, true, 1.02);
    assert!(
        (at_wall.x - 5.0).abs() < 0.1 && at_wall.y.abs() < 1e-3,
        "{at_wall}"
    );
    // And comes back at the bounce's share of its speed (T09-143).
    let back = run(&mut body, &wall, at_wall, true, 1.0);
    assert!(back.x < at_wall.x - 0.5 && back.y.abs() < 1e-3, "{back}");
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

/// A level floor at 0 with a box collider on it or over it.
fn floor_with_box(centre: Vec3, half_extents: Vec3) -> QueryWorld {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(7),
        layers: Layers::BODY,
        shape: Shape::Box { half_extents },
        position: centre,
        material: PhysMaterialId::default(),
    }]);
    world
}

#[test]
fn an_item_made_inside_a_crate_or_a_slab_lies_on_it() {
    // A crate 1.5 m high on the floor, and a thin slab 5 m up with the item sunk into it.
    for (centre, half, start, top) in [
        (0.75, Vec3::splat(0.75), Vec3::ZERO, 1.5),
        (5.0, Vec3::new(2.0, 0.14, 2.0), Vec3::Y * 4.9, 5.14),
    ] {
        let world = floor_with_box(Vec3::Y * centre, half);
        let mut body = FreeBody::new(start, false).settling();
        let at = run(&mut body, &world, start, false, 2.0);
        assert!((at.y - top).abs() < 0.03, "{at}");
        assert_eq!((at.x, at.z), (0.0, 0.0));
        assert_eq!(body.motion(), Motion::Resting { on_moving: true });
    }
}

#[test]
fn an_item_only_its_pickup_ball_reaches_from_drops_beside_the_crate() {
    let world = floor_with_box(Vec3::Y * 0.75, Vec3::splat(0.75));
    // Beside the crate, over the floor and on it.
    for start in [Vec3::new(1.0, 0.6, 0.0), Vec3::new(1.0, 0.0, 0.0)] {
        let mut body = FreeBody::new(start, false).settling();
        let at = run(&mut body, &world, start, false, 2.0);
        assert!((at - Vec3::X).length() < 0.02, "{at}");
    }
}

#[test]
fn an_item_too_deep_in_a_hull_to_get_out_stays() {
    let world = floor_with_box(Vec3::Y * 10.0, Vec3::splat(8.0));
    let start = Vec3::new(0.0, 9.0, 0.0);
    let mut body = FreeBody::new(start, false).settling();
    assert_eq!(run(&mut body, &world, start, false, 2.0), start);
    assert_eq!(body.motion(), Motion::Held(ColliderId(7)));
}

#[test]
fn a_prop_or_puppet_made_inside_a_prop_stays_until_the_prop_is_gone() {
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

/// A static world of one floor whose triangles all have material id 1.
fn floor_of_material(slope: f32) -> QueryWorld {
    let at = |x: f32, z: f32| Vec3::new(x, slope * x, z);
    let corners = [
        at(-50.0, -50.0),
        at(-50.0, 50.0),
        at(50.0, 50.0),
        at(50.0, -50.0),
    ];
    let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = QueryWorld::new();
    world.set_static(mesh, vec![PhysMaterialId(1); 2]).unwrap();
    world
}

const ICE: Surface = Surface {
    friction: 0.173,
    bounce: 0.548,
    density: 1000.0,
};
const GRASS: Surface = Surface {
    friction: 0.983,
    bounce: 0.448,
    density: 1000.0,
};
const RUBBER: Surface = Surface {
    friction: 0.847,
    bounce: 0.99,
    density: 1000.0,
};

/// [`run`] on a world whose material 1 is `surface`, the item's own being the default.
fn run_on(
    surface: Surface,
    body: &mut FreeBody,
    world: &QueryWorld,
    mut at: Vec3,
    seconds: f32,
) -> Vec3 {
    let table = SurfaceTable::new(vec![surface]);
    let mut time = 0.0;
    while time < seconds {
        at = body.step(
            world,
            &STANDARD_ITEM_HULL,
            MIDDLE,
            at,
            GRAVITY,
            false,
            DT,
            table.for_body(Surface::DEFAULT),
        );
        time += DT;
    }
    at
}

#[test]
fn a_moving_collider_is_met_with_its_own_surface() {
    // A slab under the item, turned to 28 degrees: between what ice and what grass hold.
    let ramp = || {
        let mut world = QueryWorld::new();
        world.set_dynamic(vec![DynamicCollider {
            id: ColliderId(7),
            layers: Layers::BODY,
            shape: Shape::TurnedBox {
                half_extents: Vec3::new(40.0, 0.5, 40.0),
                rotation: Quat::from_rotation_z(0.5),
            },
            position: Vec3::new(0.0, -2.0, 0.0),
            material: PhysMaterialId::default(),
        }]);
        world
    };
    let after = |surface: Surface| {
        let mut table = SurfaceTable::default();
        table.note_collider(ColliderId(7), || Some(surface));
        let world = ramp();
        let mut body = FreeBody::new(Vec3::Y, false);
        let mut at = Vec3::Y;
        for _ in 0..180 {
            at = body.step(
                &world,
                &STANDARD_ITEM_HULL,
                MIDDLE,
                at,
                GRAVITY,
                false,
                DT,
                table.for_body(Surface::DEFAULT),
            );
        }
        (at, body.motion())
    };
    let (held, motion) = after(GRASS);
    assert_eq!(motion, Motion::Resting { on_moving: true });
    assert!(held.x.abs() < 1.5, "{held}");
    let (slid, _) = after(ICE);
    assert!(slid.x < -5.0, "it slid down the slab: {slid}");
}

#[test]
fn a_movers_part_is_met_with_the_surface_of_that_part() {
    let mut table = SurfaceTable::default();
    table.set_parts(vec![GRASS, ICE]);
    // The second part's first box: the parts' colliders start at 2^62, 256 to a part.
    let collider = ColliderId((1 << 62) + 256);
    assert_eq!(mover_part_of_collider(collider), Some(1));
    assert_eq!(table.met(Some(collider), PhysMaterialId(0)), ICE);
    assert_eq!(
        table.met(Some(ColliderId(3)), PhysMaterialId(0)),
        Surface::DEFAULT
    );
}

#[test]
fn the_table_gives_each_material_id_its_surface_and_the_default_to_the_rest() {
    let table = SurfaceTable::new(vec![ICE, GRASS]);
    assert_eq!(table.get(PhysMaterialId(1)), ICE);
    assert_eq!(table.get(PhysMaterialId(2)), GRASS);
    assert_eq!(table.get(PhysMaterialId(0)), Surface::DEFAULT);
    assert_eq!(table.get(PhysMaterialId(3)), Surface::DEFAULT);
    // A contact's numbers are the products of the two surfaces'.
    let (mu, e) = table.for_body(GRASS).between(PhysMaterialId(1));
    assert!((mu - 0.983 * 0.173).abs() < 1e-6 && (e - 0.448 * 0.548).abs() < 1e-6);
    let (mu, e) = SurfaceTable::default()
        .for_body(Surface::DEFAULT)
        .between(PhysMaterialId(0));
    assert!((mu - 0.5).abs() < 1e-3 && (e - 0.3).abs() < 1e-3);
}

#[test]
fn a_thrown_item_slides_further_on_ice_than_on_grass() {
    let throw = |surface: Surface| {
        let world = floor_of_material(0.0);
        let start = Vec3::new(0.0, 0.0, 0.0);
        let mut body = FreeBody::new(start, false);
        body.launch(Vec3::new(8.0, 4.0, 0.0), false);
        let rest = run_on(surface, &mut body, &world, start, 6.0);
        assert_eq!(body.motion(), Motion::Resting { on_moving: false });
        rest.x
    };
    let (ice, grass) = (throw(ICE), throw(GRASS));
    assert!(ice > grass + 3.0, "ice {ice} grass {grass}");
}

#[test]
fn a_slope_holds_an_item_on_grass_that_lets_it_slide_on_ice() {
    // 28 degrees: over what the default surface and the ice hold, under what grass holds.
    let slope = 0.55;
    let start = Vec3::new(0.0, 1.0, 0.0);
    let mut on_grass = FreeBody::new(start, false);
    let grass = run_on(GRASS, &mut on_grass, &floor_of_material(slope), start, 4.0);
    assert_eq!(on_grass.motion(), Motion::Resting { on_moving: false });
    assert!(grass.x.abs() < 1.5, "{grass}");
    let mut on_ice = FreeBody::new(start, false);
    let ice = run_on(ICE, &mut on_ice, &floor_of_material(slope), start, 3.0);
    assert!(ice.x < -5.0, "it slid down the slope: {ice}");
}

#[test]
fn a_dropped_item_bounces_by_the_surfaces_restitution_and_then_rests() {
    let rise_after_landing = |surface: Surface| {
        let world = floor_of_material(0.0);
        let start = Vec3::new(0.0, 6.0, 0.0);
        let mut body = FreeBody::new(start, false);
        let mut at = start;
        let mut landed = false;
        let mut highest = 0.0_f32;
        for _ in 0..300 {
            at = run_on(surface, &mut body, &world, at, DT);
            if landed {
                highest = highest.max(at.y);
            } else if body.velocity().y > 0.0 {
                landed = true;
                highest = at.y;
            }
        }
        assert_eq!(body.motion(), Motion::Resting { on_moving: false });
        assert!(at.y.abs() < 0.05, "{at}");
        highest
    };
    let rubber = rise_after_landing(RUBBER);
    let default = rise_after_landing(Surface::DEFAULT);
    let grass = rise_after_landing(GRASS);
    // The restitution is the product of the two numbers: the rebound's height goes with its square.
    assert!(rubber > 1.0, "rubber {rubber}");
    assert!(rubber > default * 2.0, "rubber {rubber} default {default}");
    assert!(default > grass, "default {default} grass {grass}");
    assert!(grass > 0.0, "grass {grass}");
}

#[test]
fn a_surface_with_no_bounce_does_not_bounce() {
    let world = floor_of_material(0.0);
    let start = Vec3::new(0.0, 6.0, 0.0);
    let dead = Surface {
        friction: 0.7,
        bounce: 0.0,
        density: 1000.0,
    };
    let mut body = FreeBody::new(start, false);
    let mut at = start;
    let mut up = false;
    for _ in 0..300 {
        at = run_on(dead, &mut body, &world, at, DT);
        up |= body.velocity().y > 0.0;
    }
    assert!(!up);
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
}

#[test]
fn a_slope_is_held_when_its_tangent_is_within_the_friction() {
    let tilted = |slope: f32| Vec3::new(-slope, 1.0, 0.0).normalize();
    assert!(holds(tilted(0.0), 0.0));
    assert!(holds(tilted(0.4), 0.5));
    assert!(!holds(tilted(0.6), 0.5));
    assert!(!holds(Vec3::NEG_Y, 10.0));
    assert!(!holds(Vec3::X, 10.0));
}

#[test]
fn the_shipped_materials_give_their_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let dir = "Content/SeriousSam2/Databases/Materials";
    let table = SurfaceTable::read(
        &vfs,
        &[
            format!("{dir}/Ice.mat"),
            format!("{dir}/Grass.mat"),
            format!("{dir}/NoSuchMaterial.mat"),
        ],
    );
    assert_eq!(table.len(), 3);
    let ice = table.get(PhysMaterialId(1));
    assert!((ice.friction - 0.173).abs() < 1e-3, "{ice:?}");
    assert!((ice.bounce - 0.548).abs() < 1e-3, "{ice:?}");
    let grass = table.get(PhysMaterialId(2));
    assert!((grass.friction - 0.983).abs() < 1e-3, "{grass:?}");
    assert!((grass.bounce - 0.448).abs() < 1e-3, "{grass:?}");
    // A file that is not there is the default surface.
    assert_eq!(table.get(PhysMaterialId(3)), Surface::DEFAULT);
}

/// T09-248: friction brings a body up to the speed of what it lies on, and no faster.
#[test]
fn a_support_takes_a_body_along_only_as_hard_as_the_friction_holds() {
    const GRAVITY: f32 = 30.0;
    let dt = 1.0 / 60.0;
    let ride = |grip: f32| {
        let mut body = FreeBody::new(Vec3::ZERO, false);
        body.grip = grip;
        // The support starts at 3 m/s at once, and rises as it goes.
        let mut went = Vec3::ZERO;
        for _ in 0..60 {
            went += body.carry(Vec3::new(3.0, 1.0, 0.0) * dt, GRAVITY, dt);
        }
        (body, went)
    };
    // Up with it in any case; v / (mu g) seconds of sliding leave it v^2 / (2 mu g) behind.
    let (_, held) = ride(1.0);
    assert!((held.y - 1.0).abs() < 1e-3);
    assert!((held.x - (3.0 - 0.15)).abs() < 0.04, "{held:?}");
    let (slick, slid) = ride(0.05);
    assert!((slid.x - 0.75).abs() < 0.04, "{slid:?}");
    // The support stops: the body goes on until the same friction has stopped it.
    let mut slick = slick;
    let after: Vec3 = (0..120).map(|_| slick.carry(Vec3::ZERO, GRAVITY, dt)).sum();
    assert!((after.x - 0.75).abs() < 0.04, "{after:?}");
    assert_eq!(slick.carry(Vec3::ZERO, GRAVITY, dt), Vec3::ZERO);
    // Without a level pull or a time there is nothing to carry it by.
    assert_eq!(slick.carry(Vec3::X, GRAVITY, 0.0), Vec3::ZERO);
}

/// A moving box collider.
fn slab(position: Vec3, half_extents: Vec3) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(9),
        layers: Layers::BODY,
        shape: Shape::Box { half_extents },
        position,
        material: PhysMaterialId::default(),
    }
}

/// T09-814: the ball a prop with a box of `half` moved as, and the box's own hull.
fn box_prop(half: Vec3) -> (Hull, Vec3, Whole) {
    let radius = half.min_element();
    let ball = Hull {
        radius,
        bottom: 0.0,
        top: radius * 2.0,
        reach: radius,
    };
    let whole = Whole {
        shape: Shape::Box { half_extents: half },
        middle: Vec3::Y * half.y,
    };
    (ball, Vec3::Y * radius, whole)
}

/// `seconds` of a prop of `half` from `at`, and every place it was in.
fn run_box(
    body: &mut FreeBody,
    world: &QueryWorld,
    half: Vec3,
    mut at: Vec3,
    seconds: f32,
) -> Vec<Vec3> {
    let (ball, middle, whole) = box_prop(half);
    (0..(seconds / DT) as usize)
        .map(|_| {
            at = body.step_whole(
                world,
                Some(whole),
                &ball,
                middle,
                at,
                GRAVITY,
                false,
                DT,
                SurfaceTable::default().for_body(Surface::DEFAULT),
                &|_| Wet::DRY,
            );
            at
        })
        .collect()
}

/// A crate, a plank and a tall post (the levels' props are swept as their box only when it is
/// compact: the shapes here try the sweep itself).
const PROPS: [Vec3; 3] = [
    Vec3::splat(0.5),
    Vec3::new(2.0, 0.1, 0.25),
    Vec3::new(0.2, 1.5, 0.2),
];

#[test]
fn a_prop_of_its_own_hull_comes_to_rest_and_neither_sinks_nor_jitters() {
    for world in [floor(0.0, 0.0), floor(0.0, 0.1)] {
        for half in PROPS {
            let start = Vec3::new(0.0, 3.0, 0.0);
            let mut body = FreeBody::new(start, false);
            let path = run_box(&mut body, &world, half, start, 4.0);
            let rest = *path.last().unwrap();
            assert_eq!(
                body.motion(),
                Motion::Resting { on_moving: false },
                "{half}"
            );
            // On a slope it stands on its uphill edge.
            let slope = world
                .raycast(
                    &Ray::new(Vec3::new(1.0, 9.0, 0.0), Vec3::NEG_Y).unwrap(),
                    20.0,
                    &QueryFilter::default(),
                )
                .unwrap()
                .point
                .y;
            let foot = slope * half.x;
            assert!(
                rest.y > foot - 0.02 && rest.y < foot + 0.03,
                "{half} {rest}"
            );
            assert!(path.iter().all(|p| p.y > foot - 0.02), "{half}");
            assert!(path[path.len() - 60..].iter().all(|p| *p == rest), "{half}");
        }
    }
}

#[test]
fn a_thrown_prop_meets_a_wall_with_its_end_and_slides_without_a_hop() {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![slab(
        Vec3::new(5.0, 2.0, 0.0),
        Vec3::new(0.5, 2.0, 5.0),
    )]);
    let half = PROPS[1];
    let mut body = FreeBody::new(Vec3::ZERO, false);
    body.kick(Vec3::X * 12.0);
    let path = run_box(&mut body, &world, half, Vec3::new(0.0, 0.01, 0.0), 3.0);
    let rest = *path.last().unwrap();
    // The wall's face is at 4.5 and the plank reaches 2 m ahead: the ball would have gone to 4.4.
    assert!(rest.x <= 2.5 + 0.02 && rest.x > 1.5, "{rest}");
    assert!(path.iter().all(|p| p.y > -0.02 && p.y < 0.05), "{path:?}");
    assert!(matches!(body.motion(), Motion::Resting { .. }));
}

#[test]
fn a_prop_stands_on_another_and_one_made_in_a_wall_moves_as_the_ball_did() {
    let mut world = floor(0.0, 0.0);
    world.set_dynamic(vec![slab(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5))]);
    let start = Vec3::new(0.0, 2.0, 0.0);
    let mut body = FreeBody::new(start, false);
    let rest = *run_box(&mut body, &world, PROPS[0], start, 3.0)
        .last()
        .unwrap();
    assert!((rest.y - 1.0).abs() < 0.03, "{rest}");
    assert_eq!(body.motion(), Motion::Resting { on_moving: true });
    // A plank made with its end in the crate: the ball is clear of it, so it falls and is not
    // held or shoved.
    let start = Vec3::new(-1.2, 0.5, 0.0);
    let mut body = FreeBody::new(start, false);
    let rest = *run_box(&mut body, &world, PROPS[1], start, 2.0)
        .last()
        .unwrap();
    assert!(
        (rest.x - start.x).abs() < 0.01 && rest.y.abs() < 0.03,
        "{rest}"
    );
    assert_eq!(body.motion(), Motion::Resting { on_moving: false });
}
