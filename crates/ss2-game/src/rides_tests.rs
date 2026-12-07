use super::*;

#[test]
fn a_seat_scores_by_nearness_and_aim_within_a_narrowing_cone() {
    let ahead = |d: f32| seat_score(Vec3::ZERO, Vec3::NEG_Z, Vec3::NEG_Z * d);
    // Straight at it: 1 for the aim plus what is left of the reach.
    assert!((ahead(4.0).unwrap() - 1.5).abs() < 1e-5);
    assert!(ahead(2.0) > ahead(6.0));
    assert_eq!(ahead(8.1), None, "out of reach");
    // 60 degrees off the aim is inside the cone near the seat and outside it far away.
    let off = Vec3::new(60f32.to_radians().sin(), 0.0, -60f32.to_radians().cos());
    assert!(seat_score(Vec3::ZERO, Vec3::NEG_Z, off).is_some());
    assert_eq!(seat_score(Vec3::ZERO, Vec3::NEG_Z, off * 5.0), None);
}

#[test]
fn an_unknown_camera_name_is_the_common_ride_camera() {
    assert_eq!(
        RideCamera::named("NoSuchCamera"),
        RideCamera::named("3rdPersonRideCamera")
    );
    assert!(RideCamera::named("HoverFighterCamera").behind < 5.5);
}
