use super::*;
use crate::enemy_attacks::ShootBlast;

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
    assert_eq!((gun.blasts.len(), gun.passes.len()), (2, 1));
    assert_eq!(gun.passes[0].animation, "Fire");
    assert!(gun.blasts.iter().all(|b| b.bullets.is_some()));
    // T09-230: its 0.37 s `Fire` clip, scaled to the 0.2 s period, fires both barrels each pass
    // (`Blast01` at the start, `Blast02` at 0.167 s of the clip): ten bullets a second.
    let pass = &gun.passes[0];
    assert!((pass.period - 0.2).abs() < 1e-6);
    let events: Vec<(usize, f32)> = pass.events.iter().map(|e| (e.blast, e.at)).collect();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!((events[0].0, events[1].0), (0, 1));
    assert!(events[0].1.abs() < 1e-6 && (events[1].1 - 0.0909).abs() < 1e-3);
    // T09-233: the clip loops while the gun shoots, at the speed that fits the period, and
    // `Unprepare` (the rattle dying away) plays when it stops.
    assert!(
        pass.looping && (pass.speed - 0.3667 / 0.2).abs() < 0.01,
        "{}",
        pass.speed
    );
    assert_eq!(gun.reload, "Unprepare");
    // The ride icons of the vehicle element.
    assert!(turret.icon.is_some_and(|p| {
        p.to_ascii_lowercase()
            .ends_with("hud/turret_machinegun.tex")
    }));
    assert!(
        dino.icon
            .is_some_and(|p| p.to_ascii_lowercase().ends_with("hud/vehicles_raptor.tex"))
    );
}

/// T09-225, data-gated: the hover fighter leans 15 degrees at 60 degrees a second, and the
/// turrets name the bone their gun tilts about.
#[test]
fn the_hover_fighter_leans_and_the_turrets_name_their_gun_pivot() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let hover = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/hoverfighter.ep",
    )
    .unwrap();
    let RideKind::Ground(mobility) = hover.kind else {
        panic!("{:?}", hover.kind);
    };
    let lean = mobility.lean.expect("a hovercraft leans");
    assert!((lean.max - 15f32.to_radians()).abs() < 1e-5);
    assert!((lean.speed - 60f32.to_radians()).abs() < 1e-5);
    assert!((lean.accel - 1000f32.to_radians()).abs() < 1e-4);
    assert!(hover.gun_pivot.is_none());
    // T09-243: its spring, its jump and its side jets.
    let suspension = mobility.hover.expect("a hovercraft floats on a spring");
    assert!((suspension.spring - 50.0).abs() < 1e-4);
    assert!(suspension.damping > 0.0 && suspension.damping < 0.3);
    assert!((suspension.min_jump_period - 0.5).abs() < 1e-5);
    assert!((suspension.jump_slope_cos - 70f32.to_radians().cos()).abs() < 1e-5);
    assert!(suspension.jump.1 >= 10.0 && suspension.jump.0 <= suspension.jump.1);
    let ball = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/rollingball_player.ep",
    )
    .unwrap();
    assert!(matches!(ball.kind, RideKind::Ground(m) if m.lean.is_none() && m.hover.is_none()));
    // The machine gun's gun bone sits 1.06 m above its base, the cannon's up-down joint 0.74 m.
    let pivot = |file: &str| {
        read_ride(
            &vfs,
            &format!("Content/SeriousSam2/Databases/Puppets/Turrets/{file}"),
        )
        .unwrap()
        .gun_pivot
        .unwrap_or_else(|| panic!("{file} has a gun bone"))
    };
    assert!((pivot("Turret_MachineGun.ep").y - 1.0578).abs() < 1e-3);
    assert!((pivot("Turret_Cannon.ep").y - 0.74).abs() < 0.02);
}

fn turret_gun(events: Vec<RideShot>) -> RideGun {
    RideGun {
        blasts: vec![
            ShootBlast::new("Blast01", None, None),
            ShootBlast::new("Blast02", None, None),
        ],
        barrels: vec![Vec3::X, Vec3::NEG_X],
        passes: vec![GunPass {
            animation: "Fire".into(),
            period: 0.2,
            speed: 0.367 / 0.2,
            looping: true,
            events,
        }],
        reload: "Unprepare".into(),
        wait_after: 0.0,
    }
}

/// T09-230: held down, the fire button starts a shot each period and each shot fires every
/// blast its clip names, at its time: the turret's two barrels, ten bullets a second.
#[test]
fn a_held_fire_button_fires_every_blast_of_each_pass() {
    let shot = |at, blast: usize| RideShot {
        at,
        blast,
        barrel: Vec3::Y * blast as f32,
    };
    let gun = turret_gun(vec![shot(0.0, 0), shot(0.0909, 1)]);
    let mut clock = GunClock::default();
    let dt = 1.0 / 60.0;
    let (mut started, mut fired) = (0, Vec::new());
    for _ in 0..60 {
        let (start, due) = clock.step(&gun, true, dt);
        started += usize::from(start.is_some());
        fired.extend(due.iter().map(|d| d.blast));
    }
    assert_eq!(started, 5);
    assert_eq!(fired, [0, 1, 0, 1, 0, 1, 0, 1, 0, 1]);
    // Let go: the shot under way plays out, no new one starts.
    let mut clock = GunClock::default();
    assert_eq!(clock.step(&gun, true, dt).1.len(), 1);
    let rest: usize = (0..30).map(|_| clock.step(&gun, false, dt).1.len()).sum();
    assert_eq!(rest, 1);
}

/// T09-247: a series that ends is followed by the attack's wait: the helicopter's rockets start
/// again half a second after the button was let go and the shot under way had its period.
#[test]
fn the_next_series_waits_after_the_last_one() {
    let gun = turret_gun(Vec::new());
    let mut clock = GunClock::default();
    let dt = 1.0 / 60.0;
    assert!(clock.step(&gun, true, dt).0.is_some());
    assert!(!clock.ended(true, 0.5));
    // Let go and press again at once: the series still ends first.
    assert!(clock.step(&gun, false, dt).0.is_none());
    assert!(
        !clock.ended(false, 0.5),
        "the shot under way has its period"
    );
    let mut ticks = 2;
    let mut ended = 0;
    loop {
        if clock.step(&gun, true, dt).0.is_some() {
            break;
        }
        ended += u32::from(clock.ended(true, 0.5));
        ticks += 1;
        assert!(ticks < 200);
    }
    assert_eq!(ended, 1);
    let seconds = ticks as f32 * dt;
    assert!((seconds - 0.7).abs() < 0.05, "{seconds}");
}

/// Without the clip's events a shot fires one blast at its start, the blasts in turn.
#[test]
fn a_gun_without_clip_events_fires_its_blasts_in_turn() {
    let gun = turret_gun(Vec::new());
    let mut clock = GunClock::default();
    let fired: Vec<usize> = (0..36)
        .flat_map(|_| clock.step(&gun, true, 1.0 / 60.0).1)
        .map(|d| d.blast)
        .collect();
    assert_eq!(fired, [0, 1, 0]);
}

/// T09-168, data-gated: the player's helicopter and the air fighter are flown as their files
/// say; the helicopter's rockets are its primary fire and its machine gun its secondary, and its
/// seat neither lets him out nor outlives it; the flying cars of Sirius have no seat.
#[test]
fn the_players_aircraft_fly_and_shoot_as_their_files_say() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let heli = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/BossVehicles/PlayerHelicopter.ep",
    )
    .unwrap();
    let RideKind::Air(flight) = heli.kind else {
        panic!("{:?}", heli.kind);
    };
    use crate::ride_flight::action;
    assert_eq!(
        (
            flight.controls.move_lr,
            flight.controls.move_fb,
            flight.controls.move_ud,
            flight.controls.look_lr
        ),
        (action::RIGHT, action::FRONT, action::UP, action::HEADING)
    );
    assert_eq!(
        (flight.front.top, flight.up.top, flight.right.top),
        (30.0, 30.0, 30.0)
    );
    assert_eq!((flight.front.accel, flight.front.decel), (40.0, 40.0));
    assert!((flight.heading.speed - 80f32.to_radians()).abs() < 1e-5);
    assert_eq!(
        flight.lean_pitch.map(|l| (l.max, l.drag)),
        Some((25.0, 2.0))
    );
    assert_eq!(flight.lean_bank.map(|l| (l.max, l.drag)), Some((40.0, 0.5)));
    assert_eq!(heli.camera, RideCamera::named("HelicopterCamera"));
    assert_eq!(heli.seats[0].flags, SEAT_RIDER_DIES | SEAT_NO_EXIT);
    let rockets = heli.gun.as_ref().unwrap();
    assert_eq!(rockets.passes.len(), 2);
    assert!(rockets.blasts.iter().all(|b| b.projectile.is_some()));
    // T09-247: the rockets hold their next series back; T09-240: the file shoots.
    assert!(
        (rockets.wait_after - 0.5).abs() < 1e-6,
        "{}",
        rockets.wait_after
    );
    assert!(heli.shooting);
    for name in [
        "BossVehicles/PlayerHelicopter.ep",
        "Vehicles/AirFighter_Rockets.ep",
    ] {
        let path = format!("Content/SeriousSam2/Databases/Puppets/{name}");
        let bytes = vfs.read(&ss2_vfs::VfsPath::new(&path).unwrap()).unwrap();
        let params = ss2_format_ep::EntityParams::from_bytes(&bytes).unwrap();
        let kicker = params
            .root
            .members
            .iter()
            .filter_map(|m| m.value.as_object())
            .find_map(|o| {
                o.find("ka_bIsKicker")
                    .and_then(ss2_format_ep::ParamValue::as_f64)
            });
        assert_eq!(kicker, Some(1.0), "{name}");
    }
    let machine_gun = heli.secondary.as_ref().unwrap();
    assert!(machine_gun.blasts.iter().all(|b| b.bullets.is_some()));
    assert!((machine_gun.passes[0].period - 0.1).abs() < 1e-6);

    let fighter = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/AirFighter_Rockets.ep",
    )
    .unwrap();
    let RideKind::Air(flight) = fighter.kind else {
        panic!("{:?}", fighter.kind);
    };
    assert_eq!((flight.front.top, flight.up.top), (15.0, 5.0));
    assert_eq!(flight.lean_pitch, None);
    assert!(fighter.gun.is_some() && fighter.secondary.is_none());
    assert_eq!(fighter.seats[0].flags, 0);
    assert!(
        read_ride(
            &vfs,
            "Content/SeriousSam2/Databases/Puppets/Vehicles/Sirius_Car05_Blue.ep"
        )
        .is_none()
    );
}

/// T10-109, data-gated: the seven bosses' own names (ZumZum's and Kwongo's, "Hugo" for the Transformer, the
/// placeholder `Cecil` for the Dragon, none for the Pyramid).
#[test]
fn the_bosses_own_names_are_read() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let name = |file: &str| {
        boss_name(
            &vfs,
            &format!("Content/SeriousSam2/Databases/Puppets/bosses/{file}.ep"),
        )
    };
    assert_eq!(name("kwongo").as_deref(), Some("ETRSB111F83C=Kwongo"));
    assert_eq!(
        name("princchan").as_deref(),
        Some("ETRSB1132023=Prince Chan")
    );
    assert_eq!(name("dragon").as_deref(), Some("ETRSB1125F4B=Cecil"));
    assert_eq!(name("pyramidslow"), None);
}

/// T09-245, data-gated: every ridable turret's gun tilts as far as its model's joint says (the
/// cannon -5 to 20 degrees, the machine gun -30 to 30, its CTF kind -5 to 30, the plasma -15 to 15)
/// and its seat hangs on the part the gun tilts.
#[test]
fn the_turrets_tilt_by_their_joints_and_carry_their_seats() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let degrees = |name: &str| {
        let path = format!("Content/SeriousSam2/Databases/Puppets/Turrets/{name}.ep");
        let ride = read_ride(&vfs, &path).unwrap();
        assert!(ride.seats[0].on_gun, "{name}");
        let (low, high) = ride.gun_limits.unwrap();
        (low.to_degrees().round(), high.to_degrees().round())
    };
    assert_eq!(degrees("Turret_Cannon"), (-5.0, 20.0));
    assert_eq!(degrees("Turret_MachineGun"), (-30.0, 30.0));
    assert_eq!(degrees("Turret_MachineGun_CTF"), (-5.0, 30.0));
    assert_eq!(degrees("Turret_Plasma"), (-15.0, 15.0));
    // The dinosaur has no gun joint.
    let dino = read_ride(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Vehicles/Dino_S.ep",
    )
    .unwrap();
    assert!(dino.gun_limits.is_none() && !dino.seats[0].on_gun);
}

/// T09-837: the seat of a rolling ball turns at the speed its file gives, not a hovercraft's.
#[test]
fn a_rolling_ball_s_seat_turns_at_its_own_speed() {
    let member = |name: &str, value: f32| ss2_format_ep::ParamMember {
        owner: "SRollingBallPuppetParams".into(),
        name: name.into(),
        value: ss2_format_ep::ParamValue::Float(value.into()),
    };
    let params = ss2_format_ep::EntityParams {
        class_chain: Vec::new(),
        root: ss2_format_ep::ParamObject {
            class: "SRollingBallPuppetParams".into(),
            members: vec![
                member("rbpp_fMaxLinearVelocity", 15.0),
                member("rbpp_fSeatRotationVelocity", 360.0),
            ],
        },
    };
    let turn = super::mobility(&params).unwrap().turn;
    assert!((turn - std::f32::consts::TAU).abs() < 1e-5, "{turn}");
}
