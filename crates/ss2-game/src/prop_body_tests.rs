use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::Shape;

use super::*;

fn hull(kind: HullKind, rotation: Quat) -> PlacedHull {
    PlacedHull {
        kind,
        position: Vec3::new(1.0, 2.5, 0.0),
        rotation,
        body: true,
        hinged: false,
    }
}

const BARREL: HullKind = HullKind::Cylinder {
    half_length: 1.0,
    radius: 0.5,
};

fn lying() -> Quat {
    Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
}

#[test]
fn every_hull_is_a_part_and_a_cylinder_is_a_shape_that_probes() {
    let origin = Vec3::new(1.0, 2.0, 0.0);
    let one = parts(&[hull(BARREL, Quat::IDENTITY)], origin);
    assert_eq!(one[0].middle, Vec3::new(0.0, 0.5, 0.0));
    assert!(matches!(one[0].shape, Shape::TurnedBox { .. }), "{one:?}");
    let on_its_side = parts(&[hull(BARREL, lying())], origin);
    assert!(
        matches!(on_its_side[0].shape, Shape::TurnedCapsule { .. }),
        "{on_its_side:?}"
    );
    let ball = hull(HullKind::Sphere { radius: 0.5 }, Quat::IDENTITY);
    assert_eq!(parts(&[ball, ball], origin).len(), 2);
    assert!(parts(&[ball; MAX_PARTS + 1], origin).is_empty());
    // A trunk moves as the ball, and does not roll.
    let trunk = HullKind::Cylinder {
        half_length: 5.0,
        radius: 0.5,
    };
    assert!(parts(&[hull(trunk, lying())], origin).is_empty());
    assert_eq!(rolling_axis(&[hull(trunk, lying())]), None);
}

#[test]
fn only_a_long_round_hull_that_lies_rolls_and_about_its_own_axis() {
    let axis = rolling_axis(&[hull(BARREL, lying())]).unwrap();
    assert!(axis.x.abs() > 0.999, "{axis}");
    assert_eq!(rolling_axis(&[hull(BARREL, Quat::IDENTITY)]), None);
    let crate_box = HullKind::Box { half: Vec3::ONE };
    assert_eq!(rolling_axis(&[hull(crate_box, lying())]), None);
}

#[test]
fn a_thing_comes_to_lie_on_its_own_side() {
    // A barrel 30 degrees from level lies down and keeps its roll about the axis.
    let tilted = lying() * Quat::from_rotation_y(0.7);
    let tipped = Quat::from_rotation_z(-0.5) * tilted;
    let flat = rest_rotation(&[hull(BARREL, tipped)], tipped);
    assert!((flat * Vec3::Y).y.abs() < 1e-4, "{}", flat * Vec3::Y);
    assert!(flat.angle_between(tipped) < 0.6);
    // One near upright stands.
    let near = Quat::from_rotation_z(0.2);
    let up = rest_rotation(&[hull(BARREL, near)], near);
    assert!((up * Vec3::Y).y > 0.999);
    // A box lies on a face of its own, however the model turns it.
    let turned = Quat::from_rotation_z(0.6);
    let rotation = Quat::from_rotation_z(0.2);
    let crate_box = hull(HullKind::Box { half: Vec3::ONE }, rotation * turned);
    let rest = rest_rotation(&[crate_box], rotation);
    let most = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|a| (rest * turned * a).y.abs())
        .into_iter()
        .fold(0.0, f32::max);
    assert!(most > 0.999, "{most}");
    assert!(
        (rest * Vec3::Y).y < 0.999,
        "the model's own axes are not the box's"
    );
}
