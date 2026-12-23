use super::*;

fn fall() -> LimpFall {
    let still = (Vec3::ZERO, Quat::IDENTITY);
    LimpFall {
        seconds_per_frame: 0.1,
        moved: vec![still, (Vec3::NEG_Y, Quat::IDENTITY)],
        ..LimpFall::held("Knockdown_Front", 0.8, (Vec3::ONE, Vec3::ZERO), still)
    }
}

#[test]
fn the_clip_moves_the_body_from_its_event_to_its_end() {
    let fall = fall();
    assert_eq!(fall.moved_at(0.0).0, Vec3::ZERO, "before the event");
    assert!((fall.moved_at(0.85).0.y + 0.5).abs() < 1e-3, "half way");
    assert!(
        (fall.moved_at(9.0).0.y + 1.0).abs() < 1e-6,
        "held at the end"
    );
    assert!((fall.ends() - 0.9).abs() < 1e-6);
}

#[test]
fn a_clip_is_found_by_its_name_whatever_its_case() {
    let body = LimpBody::of_falls(vec![fall()]);
    assert!(body.fall("knockdown_front").is_some());
    assert!(body.fall("Death").is_none());
}

#[test]
fn a_capsule_touches_with_its_two_ends() {
    let hull = PlacedHull {
        kind: HullKind::Capsule {
            half_length: 1.1,
            radius: 0.2,
        },
        position: Vec3::Y,
        rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        body: true,
        hinged: false,
    };
    let balls = balls_of(&hull, Vec3::Y);
    assert_eq!(balls.len(), 2);
    for (at, radius) in balls {
        assert!(
            (at.length() - 0.9).abs() < 1e-5 && at.y.abs() < 1e-5,
            "{at}"
        );
        assert_eq!(radius, 0.2);
    }
}
