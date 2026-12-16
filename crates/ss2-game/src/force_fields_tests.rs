//! The force field rules (T09-346).

use super::*;

fn wind() -> ForceField {
    ForceField {
        lo: Vec3::new(-5.0, 0.0, -5.0),
        hi: Vec3::new(5.0, 20.0, 5.0),
        force: 4000.0,
        speed: 40.0,
        direction: Vec3::Y,
        drag: 0.5,
    }
}

#[test]
fn a_body_at_rest_is_pushed_with_the_full_force() {
    let push = wind().push(Vec3::Y, Vec3::ZERO);
    assert!(
        (push - Vec3::new(0.0, 4000.0, 0.0)).length() < 1e-3,
        "{push:?}"
    );
}

#[test]
fn the_push_fades_out_as_the_speed_is_reached() {
    let field = wind();
    let half = field.push(Vec3::Y, Vec3::new(0.0, 20.0, 0.0));
    assert!((half.y - 2000.0).abs() < 1e-3, "{half:?}");
    let full = field.push(Vec3::Y, Vec3::new(0.0, 40.0, 0.0));
    assert_eq!(full, Vec3::ZERO, "at the field's speed nothing pushes");
    let beyond = field.push(Vec3::Y, Vec3::new(0.0, 90.0, 0.0));
    assert_eq!(beyond, Vec3::ZERO);
}

#[test]
fn a_body_moving_against_the_field_gets_no_more_than_the_full_force() {
    let push = wind().push(Vec3::Y, Vec3::new(0.0, -30.0, 0.0));
    assert!((push.y - 4000.0).abs() < 1e-3, "{push:?}");
    // Sideways speed does not count along the direction.
    let sideways = wind().push(Vec3::Y, Vec3::new(30.0, 0.0, 0.0));
    assert!((sideways.y - 4000.0).abs() < 1e-3);
}

#[test]
fn drag_is_an_exponential_loss_per_second() {
    let field = wind();
    assert!((field.drag_factor(1.0) - (-0.5_f32).exp()).abs() < 1e-6);
    assert!((field.drag_factor(0.0) - 1.0).abs() < 1e-6);
    let none = ForceField {
        drag: -3.0,
        ..wind()
    };
    assert_eq!(none.drag_factor(1.0), 1.0, "never more than 1");
}

#[test]
fn a_step_accelerates_by_force_over_mass_then_drags() {
    let field = ForceField {
        drag: 0.0,
        ..wind()
    };
    let v = field.step_velocity(Vec3::Y, Vec3::ZERO, 100.0, 0.05);
    // 4000 N on 100 kg for 0.05 s.
    assert!((v.y - 2.0).abs() < 1e-4, "{v:?}");
    let dragged = wind().step_velocity(Vec3::Y, Vec3::new(0.0, 40.0, 0.0), 100.0, 0.1);
    assert!(
        (dragged.y - 40.0 * (-0.05_f32).exp()).abs() < 1e-3,
        "{dragged:?}"
    );
}

#[test]
fn a_flying_body_climbs_to_a_speed_a_little_under_the_field_speed() {
    let field = wind();
    let mut v = Vec3::ZERO;
    for _ in 0..2000 {
        v = field.step_velocity(Vec3::Y, v, 100.0, 0.02);
    }
    assert!(v.y > 20.0 && v.y < 40.0, "{v:?}");
}

#[test]
fn the_volume_turns_with_the_field() {
    let field = wind();
    let up = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
    let area = field.area(up).expect("a box");
    assert!((area.position - Vec3::new(100.0, 10.0, 0.0)).length() < 1e-4);
    let turned = Mat4::from_rotation_z(-std::f32::consts::FRAC_PI_2);
    let direction = field.world_direction(turned).expect("a direction");
    assert!((direction - Vec3::X).length() < 1e-5, "{direction:?}");
    let flat = ForceField {
        hi: field.lo,
        ..field
    };
    assert!(flat.area(up).is_none(), "a box with no volume is no field");
}

#[test]
fn a_field_with_no_direction_pushes_nowhere() {
    let field = ForceField {
        direction: Vec3::ZERO,
        ..wind()
    };
    assert!(field.world_direction(Mat4::IDENTITY).is_none());
}

#[test]
fn a_body_on_the_floor_slides_only_when_the_push_beats_its_weights_friction() {
    // The river: 2,000 N on 100 kg under the pull of 30 does not move a body on the floor.
    assert!(!beats_floor_friction(2_000.0, 100.0, 30.0, 0.0));
    // A light item does.
    assert!(beats_floor_friction(2_000.0, ITEM_MASS, 30.0, 0.0));
    // Water that carries the weight leaves it free.
    assert!(beats_floor_friction(2_000.0, 100.0, 30.0, 0.9));
}

#[test]
fn an_updraught_lifts_a_body_only_when_its_push_up_beats_gravity() {
    let push = Vec3::new(0.0, 3_000.0, 0.0);
    assert!(
        !lifts_off(push, 100.0, 30.0),
        "30 m/s^2 up is not more than the pull"
    );
    assert!(lifts_off(push, 80.0, 30.0));
    assert!(
        !lifts_off(Vec3::new(3_000.0, 0.0, 0.0), 10.0, 30.0),
        "sideways lifts nothing"
    );
}
