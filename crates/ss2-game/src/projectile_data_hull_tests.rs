//! T09-814: which shape of a projectile's mechanism stands for it in flight.

use super::*;
use crate::hull::Primitive;
use ss2_core::math::Vec3;

fn shape(kind: i64, size: [f32; 3], centre: Vec3, length: Vec3) -> Primitive {
    Primitive {
        kind,
        centre,
        axes: [Vec3::X, length, Vec3::Z],
        size,
        part: 0,
    }
}

#[test]
fn a_sphere_is_its_own_ball_and_no_smaller_than_the_probe() {
    let hull = flight_hull(&[shape(0, [1.88, 0.0, 0.0], Vec3::ZERO, Vec3::Y)]);
    assert!((hull.radius - 0.94).abs() < 1e-6 && hull.half_height == 0.0);
    let small = flight_hull(&[shape(0, [0.1, 0.1, 0.1], Vec3::ZERO, Vec3::Y)]);
    assert!((small.radius - crate::projectile::PROBE_RADIUS).abs() < 1e-6);
    assert_eq!(flight_hull(&[]), FlightHull::default());
}

#[test]
fn a_capsule_is_itself_only_across_the_flight() {
    let size = [0.5, 1.0, 0.5];
    let along = flight_hull(&[shape(2, size, Vec3::Z, Vec3::Z)]);
    assert!(along.half_height == 0.0 && along.centre == Vec3::ZERO);
    let across = flight_hull(&[shape(2, size, Vec3::Y, Vec3::Y)]);
    assert!((across.radius - 0.25).abs() < 1e-6 && (across.half_height - 0.25).abs() < 1e-6);
    assert_eq!(across.centre, Vec3::Y);
}

#[test]
fn a_ball_keeps_the_middle_the_model_gives_it() {
    let middle = Vec3::Y * 4.6;
    let rock = flight_hull(&[shape(1, [12.5, 9.2, 12.5], middle, Vec3::Y)]);
    assert!((rock.radius - 4.6).abs() < 1e-6);
    assert_eq!(rock.centre, middle);
}

#[test]
fn a_disc_is_the_ball_of_its_thickness_and_the_shape_at_the_origin_wins() {
    let disc = flight_hull(&[shape(3, [2.84, 0.3, 2.84], Vec3::ZERO, Vec3::Y)]);
    assert!((disc.radius - 0.15).abs() < 1e-6);
    let two = flight_hull(&[
        shape(0, [3.0; 3], Vec3::Z * -5.0, Vec3::Y),
        shape(0, [0.9; 3], Vec3::ZERO, Vec3::Y),
    ]);
    assert!((two.radius - 0.45).abs() < 1e-6);
}
