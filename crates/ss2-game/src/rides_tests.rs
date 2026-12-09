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
    assert!(RideCamera::named("HoverFighterCamera").behind_at(0.0) < 5.5);
}

#[test]
fn a_graph_is_joined_by_lines_and_flat_past_its_ends() {
    let camera = RideCamera::named("HelicopterCamera");
    assert!((camera.behind_at((-30f32).to_radians()) - 23.0493).abs() < 1e-4);
    assert!((camera.behind_at(90f32.to_radians()) - 22.2993).abs() < 1e-4);
    let middle = camera.behind_at(41.0381f32.to_radians());
    assert!(
        (middle - (23.0493 + 22.2993) / 2.0).abs() < 1e-3,
        "{middle}"
    );
}

/// T09-220, data-gated: the dinosaurs of `1_1_jungle` are driven as walkers at their land
/// record's speed with their own cameras, and the machine gun turret shoots with its `Fire` clip.
#[test]
fn the_dinosaurs_walk_and_the_turret_shoots_as_their_files_say() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let dino = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/Dino_S.ep",
    )
    .unwrap();
    let RideKind::Ground(walk) = dino.kind else {
        panic!("{:?}", dino.kind);
    };
    assert_eq!((walk.forward, walk.backward, walk.side), (12.0, 12.0, 0.0));
    assert_eq!((walk.accel, walk.jump), (200.0, 10.0));
    assert!((walk.turn - 360f32.to_radians()).abs() < 1e-4);
    assert_eq!(dino.camera, RideCamera::named("Dino_S_Camera"));
    // T09-169: how the rider sits, gets on and gets off.
    let seat = &dino.seats[0];
    assert_eq!(
        (seat.attachment.as_str(), seat.sitting.as_str()),
        ("Seat", "Dino_Ride")
    );
    assert_eq!(seat.entering.len(), 1);
    assert_eq!(seat.entering[0].rider, "Ride");
    assert!(seat.entering[0].lerp && !seat.entering[0].reversed);
    assert!(seat.exiting[0].reversed);
    assert!(
        dino.gun
            .as_ref()
            .is_some_and(|g| g.blasts[0].projectile.is_some())
    );
    let big = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/Dino_M.ep",
    )
    .unwrap();
    assert!(matches!(big.kind, RideKind::Ground(m) if m.forward == 16.0));
    assert_eq!(big.camera, RideCamera::named("Dino_M_Camera"));
    let turret = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Turrets/Turret_MachineGun.ep",
    )
    .unwrap();
    let RideKind::Turret { accel, decel, .. } = turret.kind else {
        panic!("{:?}", turret.kind);
    };
    assert!((accel - 400f32.to_radians()).abs() < 1e-4 && accel == decel);
    assert_eq!(turret.seats[0].sitting, "Turret_Seat");
    assert_eq!(turret.camera, RideCamera::named("TurretsCamera"));
    let gun = turret.gun.unwrap();
    assert_eq!((gun.blasts.len(), gun.animation.as_str()), (2, "Fire"));
    assert!(gun.blasts.iter().all(|b| b.bullets.is_some()));
}
