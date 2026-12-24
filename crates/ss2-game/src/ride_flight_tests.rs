use super::*;
use ss2_physics::query::Shape;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const DT: f32 = 1.0 / 60.0;
const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);

/// The player's helicopter as `PlayerHelicopter.ep` has it (`docs/re/vehicles.md`).
fn helicopter() -> Flight {
    Flight {
        turns_in_place: true,
        controls: Controls {
            move_lr: action::RIGHT,
            move_fb: action::FRONT,
            move_ud: action::UP,
            look_lr: action::HEADING,
            look_fb: action::NONE,
        },
        front: Axis {
            top: 30.0,
            accel: 40.0,
            decel: 40.0,
        },
        up: Axis {
            top: 30.0,
            accel: 40.0,
            decel: 40.0,
        },
        right: Axis {
            top: 30.0,
            accel: 40.0,
            decel: 40.0,
        },
        heading: Spin {
            speed: 80f32.to_radians(),
            accel: 2000f32.to_radians(),
        },
        pitch: Spin {
            speed: 20f32.to_radians(),
            accel: 500f32.to_radians(),
        },
        bank: Spin {
            speed: 20f32.to_radians(),
            accel: 500f32.to_radians(),
        },
        lean_pitch: Some(LeanRule {
            max: 25.0,
            drag: 2.0,
        }),
        lean_bank: Some(LeanRule {
            max: 40.0,
            drag: 0.5,
        }),
    }
}

fn fly(flight: &Flight, state: &mut FlightState, input: Vec3, look: f32, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        flight.step(state, input, look, GRAVITY, DT);
    }
}

#[test]
fn the_keys_fly_it_along_its_level_front_its_right_and_up_at_the_axes_rates() {
    let flight = helicopter();
    let mut state = FlightState::default();
    // Forward: 40 m/s² up to 30 m/s, along -Z (heading 0).
    fly(&flight, &mut state, Vec3::Z, 0.0, 0.5);
    assert!((state.velocity.z + 20.0).abs() < 0.1, "{}", state.velocity);
    fly(&flight, &mut state, Vec3::Z, 0.0, 1.0);
    assert!((state.velocity.z + 30.0).abs() < 1e-3, "{}", state.velocity);
    // Let go: it brakes at 40 m/s² to a hover.
    fly(&flight, &mut state, Vec3::ZERO, 0.0, 0.5);
    assert!((state.velocity.z + 10.0).abs() < 0.1, "{}", state.velocity);
    fly(&flight, &mut state, Vec3::ZERO, 0.0, 1.0);
    assert!(state.velocity.length() < 1e-3);
    // Up and right.
    fly(&flight, &mut state, Vec3::new(1.0, 1.0, 0.0), 0.0, 1.0);
    assert!((state.velocity - Vec3::new(30.0, 30.0, 0.0)).length() < 1e-3);
}

#[test]
fn the_heading_follows_the_look_no_faster_than_its_turning_speed() {
    let flight = helicopter();
    let mut state = FlightState::default();
    let look = 120f32.to_radians();
    fly(&flight, &mut state, Vec3::ZERO, look, 0.5);
    assert!(
        state.yaw > 30f32.to_radians() && state.yaw <= 40.01f32.to_radians(),
        "{}",
        state.yaw.to_degrees()
    );
    fly(&flight, &mut state, Vec3::ZERO, look, 2.0);
    assert!((state.yaw - look).abs() < 1e-3);
    // Forward is now its own front.
    fly(&flight, &mut state, Vec3::Z, look, 2.0);
    let along = state.velocity.normalize();
    assert!((along - front_of(look)).length() < 1e-3, "{along}");
}

#[test]
fn the_side_keys_turn_an_aircraft_whose_file_says_so_and_reverse_backwards() {
    let flight = Flight {
        controls: Controls::default(),
        ..helicopter()
    };
    let mut state = FlightState::default();
    fly(&flight, &mut state, Vec3::X, 0.0, 1.0);
    assert!(
        state.yaw > std::f32::consts::PI,
        "turned right: {}",
        state.yaw
    );
    assert!(state.velocity.length() < 1e-3, "no strafe");
    let mut back = FlightState::default();
    fly(&flight, &mut back, Vec3::new(1.0, 0.0, -1.0), 0.0, 0.5);
    assert!(
        back.yaw > 0.0 && back.yaw < 1.0,
        "turned left: {}",
        back.yaw
    );
}

#[test]
fn it_noses_down_as_it_speeds_up_and_banks_into_a_turn() {
    let flight = helicopter();
    let mut state = FlightState::default();
    fly(&flight, &mut state, Vec3::Z, 0.0, 0.5);
    assert!(
        state.pitch < -5f32.to_radians(),
        "{}",
        state.pitch.to_degrees()
    );
    // The original's arithmetic: the tilt of gravity and the speeding up (plus the drag) times the
    // lean over 90 degrees, at most 25 degrees for a right angle.
    let rule = flight.lean_pitch.unwrap();
    let wanted = rule.wanted(Vec3::NEG_Z, 40.0, GRAVITY);
    assert!(
        (wanted.to_degrees() + (40f32 / 30.0).atan().to_degrees() * 25.0 / 90.0).abs() < 1e-3,
        "{}",
        wanted.to_degrees()
    );
    // At full speed, turning left banks it left (right side up), as the speed along the turned
    // right axis falls away.
    fly(&flight, &mut state, Vec3::Z, 0.0, 2.0);
    let mut turning = state;
    fly(&flight, &mut turning, Vec3::Z, 60f32.to_radians(), 0.4);
    assert!(
        turning.bank > 2f32.to_radians(),
        "{}",
        turning.bank.to_degrees()
    );
    let mut other = state;
    fly(&flight, &mut other, Vec3::Z, -60f32.to_radians(), 0.4);
    assert!(
        other.bank < -2f32.to_radians(),
        "{}",
        other.bank.to_degrees()
    );
    // Hovering again, it levels out.
    let heading = turning.yaw;
    fly(&flight, &mut turning, Vec3::ZERO, heading, 4.0);
    assert!(turning.pitch.abs() < 1e-3 && turning.bank.abs() < 1e-3);
}

/// A floor at height 0 and a wall at z = -10, 100 m across.
fn room() -> QueryWorld {
    let corners = [
        Vec3::new(-50.0, 0.0, -50.0),
        Vec3::new(-50.0, 0.0, 50.0),
        Vec3::new(50.0, 0.0, 50.0),
        Vec3::new(50.0, 0.0, -50.0),
        Vec3::new(-50.0, -50.0, -10.0),
        Vec3::new(-50.0, 50.0, -10.0),
        Vec3::new(50.0, 50.0, -10.0),
        Vec3::new(50.0, -50.0, -10.0),
    ];
    let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6]).unwrap();
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, vec![PhysMaterialId::default(); 4])
        .unwrap();
    world
}

const BALL: [(Vec3, Shape); 1] = [(Vec3::ZERO, Shape::Sphere { radius: 2.0 })];

/// T09-247: each of an aircraft's hulls is swept, so a nose ahead of its middle meets the wall
/// first, and a turned hull is swept as the box round it.
#[test]
fn a_craft_of_several_hulls_stops_where_any_of_them_meets_the_level() {
    let world = room();
    let filter = QueryFilter::default();
    let nose = Shape::TurnedBox {
        half_extents: Vec3::new(0.5, 0.5, 1.0),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
    };
    let parts = [BALL[0], (Vec3::new(0.0, 0.0, -4.0), nose)];
    let mut at = Vec3::new(0.0, 5.0, 0.0);
    let mut velocity = Vec3::new(0.0, 0.0, -30.0);
    for _ in 0..60 {
        at = fly_through(&world, at, &parts, &mut velocity, DT, &filter);
    }
    // The box lies across the way: 0.5 deep, 4 ahead of the middle.
    assert!(at.z > -5.51 && at.z < -5.3, "{at}");
}

/// T09-247: a part that has dipped into the floor still meets the wall.
#[test]
fn a_part_inside_the_floor_still_stops_at_the_wall() {
    let world = room();
    let filter = QueryFilter::default();
    let part = [(
        Vec3::ZERO,
        Shape::Box {
            half_extents: Vec3::splat(1.0),
        },
    )];
    let mut at = Vec3::new(0.0, 0.9, 0.0);
    let mut velocity = Vec3::new(0.0, 0.0, -30.0);
    for _ in 0..60 {
        at = fly_through(&world, at, &part, &mut velocity, DT, &filter);
    }
    // Held off the wall by the ball inside it, half its size.
    assert!(at.z > -9.51, "{at}");
}

#[test]
fn the_ball_stops_short_of_a_wall_and_slides_along_it() {
    let world = room();
    let filter = QueryFilter::default();
    let mut at = Vec3::new(0.0, 5.0, 0.0);
    let mut velocity = Vec3::new(10.0, 0.0, -30.0);
    for _ in 0..60 {
        at = fly_through(&world, at, &BALL, &mut velocity, DT, &filter);
    }
    assert!(at.z > -8.01 && at.z < -7.8, "{at}");
    assert!(at.x > 9.0, "it slides on: {at}");
    assert!(velocity.z.abs() < 1e-3, "{velocity}");
    // Down onto the floor: it stops on it.
    let mut down = Vec3::new(0.0, -30.0, 0.0);
    let mut low = Vec3::new(0.0, 5.0, 0.0);
    for _ in 0..60 {
        low = fly_through(&world, low, &BALL, &mut down, DT, &filter);
    }
    assert!(low.y > 1.9 && low.y < 2.1, "{low}");
}

#[test]
fn a_file_without_aircraft_numbers_is_no_flight() {
    let empty = ParamObject {
        class: "SHovercraftPuppetParams".into(),
        members: Vec::new(),
    };
    assert_eq!(Flight::read(&empty), None);
}

/// T09-814: a turned hull is swept as itself, so what only the box round it would touch is passed.
#[test]
fn a_turned_hull_passes_what_is_only_in_the_box_round_it() {
    let mut world = room();
    world.set_dynamic(vec![ss2_physics::query::DynamicCollider {
        id: ss2_physics::query::ColliderId(1),
        shape: Shape::Sphere { radius: 0.2 },
        // 1.2 beside the way of a bar flown along itself.
        position: Vec3::new(-6.22, 5.0, 7.92),
        material: PhysMaterialId::default(),
        layers: ss2_physics::spatial::Layers::ALL,
    }]);
    let bar = Shape::TurnedBox {
        half_extents: Vec3::new(0.2, 0.2, 2.0),
        rotation: Quat::from_rotation_y(-std::f32::consts::FRAC_PI_4),
    };
    let parts = [(Vec3::ZERO, bar)];
    let mut at = Vec3::new(0.0, 5.0, 0.0);
    let way = Vec3::new(-1.0, 0.0, 1.0).normalize();
    let mut velocity = way * 30.0;
    for _ in 0..30 {
        at = fly_through(
            &world,
            at,
            &parts,
            &mut velocity,
            DT,
            &QueryFilter::default(),
        );
    }
    assert!(at.distance(Vec3::Y * 5.0 + way * 15.0) < 0.01, "{at}");
}

/// T09-814: a turned hull dipped into the floor is neither held nor let through the wall, and a
/// cylinder is swept turned.
#[test]
fn a_turned_hull_inside_the_floor_still_stops_at_the_wall() {
    let world = room();
    for part in [
        Shape::TurnedBox {
            half_extents: Vec3::new(1.0, 0.3, 1.0),
            rotation: Quat::from_rotation_z(0.4),
        },
        Shape::Cylinder {
            half_height: 0.3,
            radius: 1.0,
            rotation: Quat::from_rotation_z(0.4),
        },
    ] {
        let parts = [(Vec3::ZERO, part)];
        let mut at = Vec3::new(0.0, 0.5, 0.0);
        let mut velocity = Vec3::new(5.0, 0.0, -30.0);
        for _ in 0..60 {
            at = fly_through(
                &world,
                at,
                &parts,
                &mut velocity,
                DT,
                &QueryFilter::default(),
            );
        }
        assert!(at.z > -9.9 && at.z < -8.5, "{part:?}: {at}");
        assert!(at.x > 3.0, "it slides on: {at}");
    }
}
