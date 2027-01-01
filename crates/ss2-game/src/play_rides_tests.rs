use std::sync::Arc;

use ss2_core::math::{Vec2, Vec3};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::super::{PlayInput, PlaySession};
use crate::damage::{Damage, Dealer};
use crate::projectile::DamageType;
use crate::rides::{Mobility, RideCamera, RideKind, RideProfile, Seat};

const RIDE: &str = "Content/Test/Hover.ep";
const DT: f32 = 1.0 / 60.0;

/// The test room with a hovercraft 3 m ahead of the player.
fn session() -> (PlaySession, ss2_sim::EntityId) {
    session_with(session_profile())
}

fn session_profile() -> RideProfile {
    RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 10.0,
            backward: 6.0,
            side: 6.0,
            accel: 30.0,
            decel: 15.0,
            jump: 5.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: None,
            hover: None,
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("HoverFighterCamera"),
        camera_origin: 1.2,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

fn seat() -> Seat {
    Seat {
        name: "Seat".into(),
        flags: 0,
        at: Vec3::Y,
        enter: None,
        ..Seat::default()
    }
}

/// The test room with the ride `profile` describes 3 m ahead of the player.
fn session_with(profile: RideProfile) -> (PlaySession, ss2_sim::EntityId) {
    session_of(profile, "SLeggedCharacterEntity")
}

/// [`session_with`], the ride placed as an entity of `class`.
fn session_of(profile: RideProfile, class: &str) -> (PlaySession, ss2_sim::EntityId) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.gameplay.set_ride_profile(RIDE, profile);
    let at = s.feet() + Vec3::new(0.0, 0.0, -3.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(1, class)
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(50))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(50))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    let ride = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    (s, ride)
}

fn press_use(s: &mut PlaySession) {
    let input = PlayInput {
        use_object: true,
        ..PlayInput::default()
    };
    s.update(&input, DT);
}

#[test]
fn the_use_key_gets_in_the_keys_drive_and_the_use_key_gets_out() {
    let (mut s, ride) = session();
    s.spawn_protection = 3.0;
    assert!(s.spawn_protected());
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    // T09-816: the boot's protection does not shield a rider.
    assert!(!s.spawn_protected());
    let from = s.gameplay.puppet(ride).unwrap().position;
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&forward, DT);
    }
    let to = s.gameplay.puppet(ride).unwrap().position;
    assert!(from.z - to.z > 2.0, "{from} {to}");
    assert!((s.feet() - to).length() < 0.1, "the player goes with it");
    // The picture is taken from behind the seat.
    assert!(s.ride_view().position.z > s.camera().position.z + 1.0);
    press_use(&mut s);
    assert_eq!(s.riding(), None);
    assert!((s.feet() - to).length() < 4.0);
}

/// T09-927: out of a craft that stands against a wall the player gets off on the side he can stand on; he was put behind the
/// wall. Away from walls he gets off where the seat says.
#[test]
fn nobody_gets_off_through_a_wall() {
    // The room's wall is at z = -10, and the seat's side of the craft is turned to it.
    for (z, through) in [(-9.0, true), (-3.0, false)] {
        let (mut s, ride) = session();
        let at = s.gameplay.puppet(ride).unwrap().position;
        let turned = Some(-std::f32::consts::FRAC_PI_2);
        (s.gameplay).place_upright(ride, Vec3::new(0.0, at.y, z), turned);
        let me = s.me();
        assert!(s.gameplay.board(me, ride, 0));
        assert!(s.take_the_wheel(ride));
        let seat_s = s.gameplay.exit_point(ride, 0).unwrap();
        assert_eq!(seat_s.z < -10.0, through, "{seat_s}");
        s.dismount();
        let feet = s.feet();
        if through {
            assert!(feet.z > -9.0, "{feet}");
        } else {
            assert!((feet - seat_s).length() < 1e-3, "{feet} {seat_s}");
        }
    }
}

/// T09-224: a door behind the ride pulls its camera in at once, and with the way clear again the
/// camera goes back out by a third of its distance a second (the rule of the view behind the
/// player on foot), not in one jump.
#[test]
fn the_ride_camera_eases_back_out_after_a_wall_pulled_it_in() {
    use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
    use ss2_physics::spatial::Layers;
    let (mut s, _) = session();
    press_use(&mut s);
    s.update(&PlayInput::default(), DT);
    let clear = s.ride_view().position;
    let (target, _) = s.ride_rig().unwrap();
    let whole = clear.distance(target);
    assert!(whole > 1.0, "{whole}");
    // A door a third of the way out.
    let at = target + (clear - target) / 3.0;
    s.physics.set_dynamic(vec![DynamicCollider {
        id: ColliderId(900_002),
        layers: Layers(Layers::BODY.0 | Layers::PLATFORM.0),
        shape: Shape::Box {
            half_extents: Vec3::new(50.0, 50.0, 0.2),
        },
        position: Vec3::new(at.x, at.y, at.z),
        material: PhysMaterialId(0),
    }]);
    s.step_third_person(DT);
    let pulled = s.ride_view().position.distance(target);
    assert!(pulled < whole * 0.4, "{pulled} of {whole}");
    // The door goes: the camera creeps out, a third of the distance a second.
    s.physics.set_dynamic(Vec::new());
    for _ in 0..30 {
        s.step_third_person(DT);
    }
    let eased = s.ride_view().position.distance(target);
    assert!(
        (eased - pulled - whole / 6.0).abs() < whole * 0.03,
        "{pulled} {eased} {whole}"
    );
    for _ in 0..180 {
        s.step_third_person(DT);
    }
    assert!((s.ride_view().position.distance(target) - whole).abs() < 1e-2);
}

#[test]
fn the_ride_takes_the_hits_and_throws_the_player_out_when_it_is_destroyed() {
    let (mut s, ride) = session();
    press_use(&mut s);
    let health = s.health();
    let hit = Damage {
        amount: 30.0,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::Z,
        point: s.feet(),
    };
    s.apply_damage_to_player(hit);
    assert_eq!(s.health(), health);
    assert_eq!(s.gameplay.puppet(ride).unwrap().health, 20.0);
    s.apply_damage_to_player(hit);
    assert_eq!(s.riding(), None);
    assert_eq!(s.health(), health);
}

/// A session on a ride whose seat takes its rider along when it dies (`SF_RIDER_DIES_WITH_RIDE`,
/// the player's helicopter), the player seated.
fn session_on_a_deadly_seat() -> (PlaySession, ss2_sim::EntityId) {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![Seat {
            flags: crate::rides::SEAT_RIDER_DIES,
            ..seat()
        }],
        ..session_profile()
    });
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    (s, ride)
}

/// T09-837: the seat takes him even though getting off a ride gives a moment of grace.
#[test]
fn a_rider_dies_with_the_ride_that_a_hit_on_him_destroys() {
    let (mut s, _) = session_on_a_deadly_seat();
    let hit = Damage {
        amount: 1000.0,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::Z,
        point: s.feet(),
    };
    s.apply_damage_to_player(hit);
    assert_eq!(s.riding(), None);
    assert_eq!(s.deaths, 1);
}

/// T09-837: and when the craft itself is shot down, not him.
#[test]
fn a_rider_dies_with_the_ride_that_dies_under_him() {
    let (mut s, ride) = session_on_a_deadly_seat();
    s.gameplay.damage_ride(
        ride,
        crate::projectile::DamageHit {
            impulse: None,
            amount: 1000.0,
            damage_type: DamageType::Bullet,
            dealer: crate::projectile::NO_DEALER,
            direction: Vec3::Z,
            point: s.feet(),
        },
    );
    for _ in 0..3 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), None);
    assert_eq!(s.deaths, 1);
}

/// T09-837: in the game the dead craft is off the roster before the rider is looked at.
#[test]
fn a_rider_dies_with_a_ride_that_leaves_the_roster_dead() {
    let (mut s, ride) = session_on_a_deadly_seat();
    s.gameplay.damage_ride(
        ride,
        crate::projectile::DamageHit {
            impulse: None,
            amount: 1000.0,
            damage_type: DamageType::Bullet,
            dealer: crate::projectile::NO_DEALER,
            direction: Vec3::Z,
            point: s.feet(),
        },
    );
    let _ = s.gameplay.sync_deaths();
    assert!(s.gameplay.puppet_voice_place(ride).is_none());
    for _ in 0..3 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), None);
    assert_eq!(s.deaths, 1);
}

#[test]
fn a_script_can_seat_the_player_and_throw_it_out() {
    let (mut s, ride) = session();
    s.update(&PlayInput::default(), DT);
    let player = crate::entities::player_entity_id(0);
    assert!(s.gameplay.board(player, ride, 0));
    s.update(&PlayInput::default(), DT);
    assert!(s.drive.is_some());
    s.gameplay.leave_ride(player);
    s.update(&PlayInput::default(), DT);
    assert!(s.drive.is_none());
    let beside = s.gameplay.exit_point(ride, 0).unwrap();
    assert!((s.feet() - beside).length() < 0.5, "{}", s.feet());
}

/// T09-220, the owner's report: on the dinosaur of `1_1_jungle` the player was flung aside at
/// great speed. The ride walks by its own brain, the player stands in its middle, and the crowd
/// pushed the ride out of him a quarter of the overlap a tick, always the same way, with the
/// player carried along. A ride a player sits in is his: nothing of its own moves it.
#[test]
fn a_walking_ride_with_a_brain_stays_put_under_the_player() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Other,
        camera: RideCamera::named("Dino_S_Camera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    // A walking character with a brain, as the level's dinosaurs are.
    s.gameplay.puppet_mut(ride).unwrap().passive = false;
    s.gameplay.puppet_mut(ride).unwrap().hull.radius = 1.5;
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let from = s.gameplay.puppet(ride).unwrap().position;
    let feet = s.feet();
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    let to = s.gameplay.puppet(ride).unwrap().position;
    assert!(
        (to - from).length() < 0.05,
        "the ride went from {from} to {to}"
    );
    assert!(
        (s.feet() - feet).length() < 0.05,
        "the player went from {feet} to {}",
        s.feet()
    );
}

/// A ridden walker driven by the keys goes at its own speed and no faster, and stops when they
/// are let go.
#[test]
fn a_driven_walker_goes_at_its_speed_and_stops() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 12.0,
            backward: 12.0,
            side: 0.0,
            accel: 200.0,
            decel: 200.0,
            jump: 10.0,
            turn: 360f32.to_radians(),
            turn_accel: None,
            lean: None,
            hover: None,
            turns_to_walk: true,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("Dino_S_Camera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    s.gameplay.puppet_mut(ride).unwrap().passive = false;
    press_use(&mut s);
    let start = s.gameplay.puppet(ride).unwrap().position;
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    let mut last = start;
    for _ in 0..20 {
        s.update(&forward, DT);
        let at = s.gameplay.puppet(ride).unwrap().position;
        let step = Vec3::new(at.x - last.x, 0.0, at.z - last.z).length();
        assert!(step <= 12.0 * DT + 1e-3, "{step} m in a tick");
        last = at;
    }
    assert!((last - start).length() > 1.0, "it walked: {start} {last}");
    // T09-882: a co-op host's frame part way into the next tick is drawn on along the way the ride was going: at 12 m/s a hundredth
    // of a second is a tenth of a metre, and no view of a ride stands for the frames between two ticks.
    s.set_view_ahead(0.0);
    let eye = s.rendered_camera(16.0 / 9.0).position;
    s.set_view_ahead(0.01);
    let on = s.rendered_camera(16.0 / 9.0).position;
    s.set_view_ahead(0.0);
    let way = (on - eye).length();
    assert!(way > 0.06 && way < 0.13, "{way}");
    // A walker that cannot strafe turns to where a sideways key points and walks there.
    let still = PlayInput::default();
    for _ in 0..10 {
        s.update(&still, DT);
    }
    let from = s.gameplay.puppet(ride).unwrap().position;
    let left = PlayInput {
        movement: -Vec3::X,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&left, DT);
    }
    let puppet = s.gameplay.puppet(ride).unwrap();
    // The player looks along -Z: his left is -X.
    let went = puppet.position - from;
    assert!(went.x < -2.0 && went.z.abs() < 0.5, "{went}");
    let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
    let facing = rotation * Vec3::NEG_Z;
    assert!(facing.x < -0.99, "faces where it goes: {facing}");
}

#[test]
fn a_walker_s_body_faces_where_the_keys_point_and_backs_up() {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
    let at = |x: f32, z: f32| super::walk_offset(Vec3::new(x, 0.0, z), true);
    assert_eq!(at(0.0, 0.0), 0.0);
    assert_eq!(at(0.0, 1.0), 0.0);
    assert!((at(-1.0, 0.0) - FRAC_PI_2).abs() < 1e-5, "left");
    assert!((at(1.0, 1.0) + FRAC_PI_4).abs() < 1e-5, "ahead and right");
    assert!(at(0.0, -1.0).abs() < 1e-5, "backs up facing ahead");
    assert!(
        (at(1.0, -1.0) - FRAC_PI_4).abs() < 1e-5,
        "backs to the right"
    );
    // One that cannot walk backwards turns round.
    let turned = super::walk_offset(-Vec3::Z, false);
    assert!((turned.abs() - std::f32::consts::PI).abs() < 1e-5);
}

/// A machine gun turret: its `Fire` clip loops while it shoots.
fn gun_turret() -> RideProfile {
    use crate::enemy_attacks::ShootBlast;
    use crate::enemy_bullets::{BulletKind, BulletShot};
    let bullets = BulletShot {
        count: 1,
        damage: 25.0,
        damage_type: DamageType::Bullet,
        kind: BulletKind::RayStaticTrail,
        velocity: 80.0,
        reach: 160.0,
    };
    RideProfile {
        seats: vec![seat()],
        kind: RideKind::Turret {
            turn_rate: 300f32.to_radians(),
            accel: f32::INFINITY,
            decel: f32::INFINITY,
        },
        camera: RideCamera::named("TurretsCamera"),
        camera_origin: 0.0,
        gun: Some(crate::rides::RideGun {
            blasts: vec![ShootBlast::new("Blast01", None, Some(bullets))],
            barrels: vec![Vec3::new(0.0, 1.0, -1.0)],
            passes: vec![crate::rides::GunPass {
                animation: "Fire".into(),
                period: 0.2,
                speed: 0.367 / 0.2,
                looping: true,
                events: Vec::new(),
            }],
            reload: "Unprepare".into(),
            wait_after: 0.0,
        }),
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

/// The fire key in a turret shoots its gun: the bullets meet the room's wall and show it, and the
/// turret plays its shooting clip.
#[test]
fn the_fire_key_shoots_a_turret_gun_and_shows_it() {
    use crate::combat_fx::CombatFx;
    let (mut s, ride) = session_with(gun_turret());
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let _ = s.take_combat_fx();
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&fire, DT);
    }
    let impacts = s
        .take_combat_fx()
        .into_iter()
        .filter(|fx| matches!(fx, CombatFx::Impact(_)))
        .count();
    assert!(impacts >= 2, "{impacts} impacts in half a second");
    // T09-233: the machine gun turret's `Fire` clip loops from the first shot, sped up to its
    // period (its picture and its looping sound with it), and is not started again each shot.
    let fire_clip = |s: &PlaySession| {
        s.gameplay
            .macro_animations(ride)
            .iter()
            .find(|a| a.clip == "Fire")
            .cloned()
    };
    let playing = fire_clip(&s).expect("the turret plays its shooting clip");
    assert_eq!(playing.mode, crate::entities::MacroAnimMode::Loop);
    assert!(
        (playing.speed - 0.367 / 0.2).abs() < 1e-4,
        "{}",
        playing.speed
    );
    for _ in 0..20 {
        s.update(&fire, DT);
    }
    assert_eq!(
        fire_clip(&s).map(|a| a.started_tick),
        Some(playing.started_tick),
        "started once"
    );
    // Let go: the loop ends once the last shot's period is over, and the clip for the end of
    // the shooting plays.
    s.update(&PlayInput::default(), DT);
    assert!(fire_clip(&s).is_some(), "the last shot plays out");
    for _ in 0..15 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(fire_clip(&s).is_none(), "the loop ends");
    let clips = s.gameplay.macro_animations(ride);
    assert_eq!(clips.last().map(|a| a.clip.as_str()), Some("Unprepare"));
}

/// T09-230: the ride camera hangs over the ride's eyes (`GetViewOrigin`), not its feet.
#[test]
fn the_ride_camera_hangs_over_the_ride_s_eyes() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Turret {
            turn_rate: 300f32.to_radians(),
            accel: f32::INFINITY,
            decel: f32::INFINITY,
        },
        camera: RideCamera::named("TurretsCamera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let puppet = s.gameplay.puppet(ride).unwrap();
    let eye = puppet.eye_point(s.ai_profile.eye_height);
    assert!(eye.y > puppet.position.y + 0.5);
    // Looking level, a wall can pull it in but not down.
    let view = s.ride_view();
    assert!((view.position.y - (eye.y + 2.066)).abs() < 1e-3, "{view:?}");
}

/// The ride camera hangs over the ride by its graph and is pulled back along the whole look, so
/// it rises as the player looks down (the original's third-person placement).
#[test]
fn the_ride_camera_rises_as_the_player_looks_down() {
    let camera = RideCamera::named("TurretsCamera");
    let level = Vec3::NEG_Z;
    let (target, at) = camera.place(Vec3::ZERO, 0.0, level, 0.0);
    assert!((target.y - 2.066).abs() < 1e-4);
    assert!((at - Vec3::new(0.0, 2.066, 4.68)).length() < 1e-4, "{at}");
    let down = (-20f32).to_radians();
    let forward = Vec3::new(0.0, down.sin(), -down.cos());
    let (_, low) = camera.place(Vec3::ZERO, 0.0, forward, down);
    assert!(
        (low.y - (2.066 + 4.68 * 20f32.to_radians().sin())).abs() < 1e-3,
        "{low}"
    );
    // Looking up raises the point it hangs from (2.3 m at 30 degrees).
    assert!((camera.above_at(30f32.to_radians()) - 2.3).abs() < 1e-4);
    assert!((camera.above_at(15f32.to_radians()) - 2.183).abs() < 1e-3);
}

/// T09-169: the use key plays the seat's entering sequence (the rider moved from the enter point
/// onto the seat over the clip), the ride is not driven meanwhile, he then loops the sitting clip
/// (the moving one while it goes), and getting off plays the exiting sequence before he stands.
#[test]
fn getting_on_and_off_plays_the_seat_s_sequences() {
    use crate::rides::RideAnim;
    let step = |reversed| RideAnim {
        rider: "Ride".into(),
        ride: String::new(),
        lerp: true,
        reversed,
    };
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![Seat {
            sitting: "Dino_Ride".into(),
            moving: "Dino_Run".into(),
            entering: vec![step(false)],
            exiting: vec![step(true)],
            ..seat()
        }],
        kind: RideKind::Ground(Mobility {
            forward: 10.0,
            backward: 6.0,
            side: 6.0,
            accel: 30.0,
            decel: 15.0,
            jump: 5.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: None,
            hover: None,
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("Dino_S_Camera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    s.rider_clips = Some(Arc::new(crate::model_clips::ModelClips::with_clips([(
        "Ride".to_string(),
        0.5,
    )])));
    s.gameplay.set_event_log(true);
    let said = |s: &PlaySession| {
        ["StartedRiding", "NewRider", "AllRidersSittingInRide"]
            .map(|name| s.gameplay.named_event_counts().get(name).copied())
    };
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    assert_eq!(said(&s), [None; 3], "T09-838: not before he sits");
    let pose = s.rider_pose().unwrap();
    assert_eq!((pose.clip.as_deref(), pose.looping), (Some("Ride"), false));
    assert!(pose.on < 0.1, "{}", pose.on);
    let from = s.gameplay.puppet(ride).unwrap().position;
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..12 {
        s.update(&forward, DT);
    }
    let pose = s.rider_pose().unwrap();
    assert!((pose.on - 0.43).abs() < 0.05, "{}", pose.on);
    assert!((pose.at - 0.217).abs() < 0.02, "{}", pose.at);
    let to = s.gameplay.puppet(ride).unwrap().position;
    assert!((to - from).length() < 0.05, "not driven while getting on");
    // The use key does nothing meanwhile.
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    for _ in 0..20 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(said(&s), [Some(1); 3], "he sits");
    let pose = s.rider_pose().unwrap();
    assert_eq!(
        (pose.clip.as_deref(), pose.looping, pose.on),
        (Some("Dino_Ride"), true, 1.0)
    );
    for _ in 0..20 {
        s.update(&forward, DT);
    }
    assert_eq!(s.rider_pose().unwrap().clip.as_deref(), Some("Dino_Run"));
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride), "still on while getting off");
    let pose = s.rider_pose().unwrap();
    assert!(pose.on > 0.9 && !pose.looping);
    assert!(pose.at > 0.45, "the clip plays backwards: {}", pose.at);
    for _ in 0..40 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), None);
    assert!(s.rider_pose().is_none());

    // T09-838: a script's `ExitAllRidersFromRide` plays the same exit.
    assert!(s.enter_ride(ride, 0));
    s.update(&PlayInput::default(), DT);
    let told = s
        .gameplay
        .ride_action(&[ride], "ExitAllRidersFromRide", &[]);
    assert!(told.is_some());
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.riding(), Some(ride), "climbing off");
    assert!(!s.rider_pose().unwrap().looping);
    for _ in 0..40 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), None);
}

/// T09-169: the player's turret gun speeds up and slows down at its acceleration.
#[test]
fn the_player_s_turret_speeds_up_as_it_turns() {
    let accel = 400f32.to_radians();
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Turret {
            turn_rate: 300f32.to_radians(),
            accel,
            decel: accel,
        },
        camera: RideCamera::named("TurretsCamera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let yaw = |s: &PlaySession| {
        let (_, r, _) = s
            .gameplay
            .puppet(ride)
            .unwrap()
            .model_transform
            .to_scale_rotation_translation();
        crate::turret::yaw_of(r)
    };
    let before = yaw(&s);
    // Look a quarter turn aside at once.
    let look = PlayInput {
        look: ss2_core::math::Vec2::new(-600.0, 0.0),
        ..PlayInput::default()
    };
    s.update(&look, DT);
    let first = crate::turret::turn_step(before, yaw(&s), f32::INFINITY).abs();
    assert!(
        first < 300f32.to_radians() * DT * 0.5,
        "it starts slowly: {first}"
    );
    let mut last = first;
    for _ in 0..10 {
        s.update(&PlayInput::default(), DT);
        let now = crate::turret::turn_step(before, yaw(&s), f32::INFINITY).abs();
        assert!(now >= last);
        last = now;
    }
    assert!(last > 3.0 * first);
}

/// T09-233, the owner's report: the turret could not be got into again after getting out of it.
/// Out of it the player stands at its enter point, beside the gun, and the gun stands above the
/// turret's low hull; the use key asked the view to meet that hull. The original's player brain
/// asks every ride for its best free seat when the view rests on nothing usable (8 m, a cone
/// about the view: `TryFindBestRideAndSeat`), so the gun itself does.
#[test]
fn the_player_gets_back_into_a_turret_while_looking_at_its_gun() {
    let accel = 400f32.to_radians();
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![Seat {
            at: Vec3::new(0.0, 1.43, 0.15),
            enter: Some(Vec3::new(-1.75, 0.13, 0.0)),
            ..seat()
        }],
        kind: RideKind::Turret {
            turn_rate: 300f32.to_radians(),
            accel,
            decel: accel,
        },
        camera: RideCamera::named("TurretsCamera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    let hull = &mut s.gameplay.puppet_mut(ride).unwrap().hull;
    (hull.radius, hull.bottom, hull.top) = (0.5, 0.0, 0.57);
    for _ in 0..2 {
        assert!(s.enter_ride(ride, 0));
        press_use(&mut s);
        for _ in 0..10 {
            s.update(&PlayInput::default(), DT);
        }
        assert_eq!(s.riding(), None, "out of it");
        // The muzzle of the gun, a metre ahead of the seat and above the hull.
        let muzzle = s
            .gameplay
            .ride_point(ride, Vec3::new(0.0, 1.7, -1.0))
            .unwrap();
        s.look_at(muzzle);
        assert_eq!(s.ride_to_enter(), Some(ride), "the prompt shows");
        press_use(&mut s);
        assert_eq!(s.riding(), Some(ride), "back in");
        press_use(&mut s);
        for _ in 0..10 {
            s.update(&PlayInput::default(), DT);
        }
    }
}

/// The bank of a ride: how far its right side is up, radians.
fn bank_of(s: &PlaySession, ride: ss2_sim::EntityId) -> f32 {
    let (_, rotation, _) = s
        .gameplay
        .puppet(ride)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    (rotation * Vec3::X).y.asin()
}

const LEAN: crate::rides::Lean = crate::rides::Lean {
    max: 15f32.to_radians(),
    speed: 60f32.to_radians(),
    accel: 1000f32.to_radians(),
};

/// A hovercraft that leans into its turns by [`LEAN`].
fn banking_craft() -> RideProfile {
    RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 20.0,
            backward: 12.0,
            side: 12.0,
            accel: 30.0,
            decel: 15.0,
            jump: 10.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: Some(LEAN),
            hover: None,
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("HoverFighterCamera"),
        camera_origin: 1.2,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

/// T09-225: a hovercraft banks into its turns, as far as its record's lean and at its banking
/// speed, and rights itself when it goes straight and when the player gets off.
#[test]
fn a_hovercraft_banks_into_its_turns_and_rights_itself() {
    let (mut s, ride) = session_with(banking_craft());
    press_use(&mut s);
    assert!(bank_of(&s, ride).abs() < 1e-3, "level at first");
    // Looking to the left (the mouse moving left turns the view): it turns left, right side up.
    let left = PlayInput {
        look: ss2_core::math::Vec2::new(-400.0, 0.0),
        ..PlayInput::default()
    };
    let yaw = |s: &PlaySession| {
        crate::turret::yaw_of(
            s.gameplay
                .puppet(ride)
                .unwrap()
                .model_transform
                .to_scale_rotation_translation()
                .1,
        )
    };
    let before = yaw(&s);
    s.update(&left, DT);
    let first = bank_of(&s, ride);
    for _ in 0..4 {
        s.update(&PlayInput::default(), DT);
    }
    let turning = bank_of(&s, ride);
    assert!(yaw(&s) != before, "it turned");
    assert!(first.abs() < LEAN.max * 0.5, "banking takes time: {first}");
    assert!(
        turning.abs() > first.abs() && turning.abs() <= LEAN.max + 1e-4,
        "{first} {turning}"
    );
    let into_the_turn = turning.signum();
    // Straight again: it comes level.
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(bank_of(&s, ride).abs() < 1e-2, "{}", bank_of(&s, ride));
    // The other way round, the other way banked.
    let right = PlayInput {
        look: ss2_core::math::Vec2::new(400.0, 0.0),
        ..PlayInput::default()
    };
    s.update(&right, DT);
    for _ in 0..4 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(bank_of(&s, ride).signum(), -into_the_turn);
    // Getting off levels it at once.
    s.dismount();
    assert!(bank_of(&s, ride).abs() < 1e-4);
}

/// T09-796: a hovercraft with a joint leans about its mass centre, which stays over the body
/// that carries it, and getting off and on again does not move it.
#[test]
fn a_hovercraft_with_a_joint_leans_about_its_mass_centre() {
    let joint = crate::hover_joint::Joint {
        at: Vec3::new(0.0, 0.66, -0.77),
        rays: [-1.25, 1.25].map(|offset| crate::hover_joint::Ray {
            offset,
            length: 1.0,
        }),
        max_tilt: 60f32.to_radians(),
        front: Vec3::Z,
        inertia: None,
        centre: Some(Vec3::new(0.0, 0.92, -0.75)),
    };
    let lean = crate::rides::Lean {
        max: 15f32.to_radians(),
        speed: 60f32.to_radians(),
        accel: 1000f32.to_radians(),
    };
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 20.0,
            backward: 12.0,
            side: 12.0,
            accel: 30.0,
            decel: 15.0,
            jump: 10.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: Some(lean),
            hover: Some(crate::hover::Hover {
                spring: 50.0,
                joint: Some(joint),
                ..crate::hover::Hover::default()
            }),
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("HoverFighterCamera"),
        camera_origin: 1.2,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    press_use(&mut s);
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    // A step to the left (the right side up).
    let left = PlayInput {
        movement: Vec3::new(-1.0, 0.0, 0.0),
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&left, DT);
    }
    let bank = bank_of(&s, ride);
    assert!((bank - lean.max).abs() < 0.02, "{bank}");
    let transform = s.gameplay.puppet(ride).unwrap().model_transform;
    let centre = transform.transform_point3(joint.pivot());
    let drive = s.drive.as_ref().unwrap();
    let held = drive.body.position
        + Vec3::Y * (s.gameplay.ride_lift(ride) + drive.hover.offset)
        + ss2_core::math::Quat::from_rotation_y(drive.yaw) * joint.pivot();
    assert!((centre - held).length() < 1e-3, "{centre} {held}");
    for _ in 0..90 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(bank_of(&s, ride).abs() < 1e-2, "upright again");
    // Standing, the look alone does not lean it; with a key held it leans into the turn.
    let look = ss2_core::math::Vec2::new(-400.0, 0.0);
    let turn = |s: &mut PlaySession, movement: Vec3| {
        let input = PlayInput {
            look,
            movement,
            ..PlayInput::default()
        };
        let mut most = 0.0f32;
        for _ in 0..8 {
            s.update(&input, DT);
            most = most.max(bank_of(s, ride));
        }
        for _ in 0..120 {
            s.update(&PlayInput::default(), DT);
        }
        most
    };
    assert!(turn(&mut s, Vec3::ZERO) < 1e-3);
    // Forward is -z.
    let leaned = turn(&mut s, Vec3::new(0.0, 0.0, -1.0));
    assert!(leaned > 0.01, "{leaned}");
    // The hit shape stays over the body that carries it while the model leans.
    for _ in 0..30 {
        s.update(&left, DT);
    }
    let body = s.drive.as_ref().unwrap().body.position;
    let off = s.hit_hull().feet - body;
    assert!(Vec2::new(off.x, off.z).length() < 1e-4, "{off}");
    for _ in 0..180 {
        s.update(&PlayInput::default(), DT);
    }
    // Left pitched and got back into: it has not crept along.
    let drive = s.drive.as_mut().unwrap();
    drive.hover.pitch = 0.3;
    drive.hover.follow_pitch(&joint, drive.yaw);
    drive.body.grounded = true;
    let was = drive.body.position;
    s.dismount();
    let (_, parked, _) = s
        .gameplay
        .puppet(ride)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    assert!((parked * Vec3::Y).y < 0.99, "parked pitched: {parked}");
    assert!(s.enter_ride(ride, 0));
    let now = s.drive.as_ref().unwrap().body.position;
    let off = now - was;
    assert!(Vec2::new(off.x, off.z).length() < 1e-3, "{was} {now}");
}

/// T09-225: a turret's gun tilts to the way the player looks, speeding up at its record's
/// acceleration and no further than the range of its camera.
#[test]
fn a_turret_gun_tilts_to_the_look_at_its_acceleration() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Turret {
            turn_rate: 300f32.to_radians(),
            accel: 400f32.to_radians(),
            decel: 400f32.to_radians(),
        },
        camera: RideCamera::named("TurretsCamera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: Some(Vec3::Y),
        gun_limits: None,
        shooting: false,
    });
    press_use(&mut s);
    let pitch = |s: &PlaySession| s.gameplay.puppet(ride).unwrap().gun.pitch;
    assert_eq!(pitch(&s), 0.0);
    // Look up (the mouse moving up gives a negative `y`).
    let up = PlayInput {
        look: ss2_core::math::Vec2::new(0.0, -300.0),
        ..PlayInput::default()
    };
    s.update(&up, DT);
    let first = pitch(&s);
    assert!(first > 0.0 && first < 0.01, "it starts slowly: {first}");
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    let held = pitch(&s);
    assert!(
        (held - s.camera().forward().y.asin()).abs() < 1e-3,
        "it ends on the look: {held} {}",
        s.camera().forward().y.asin()
    );
    assert!(
        held <= crate::turret::PITCH_RANGE.1 + 1e-6 && held > 0.1,
        "{held}"
    );
}

/// An aircraft as the player's helicopter flies (T09-168), with `gun` as its primary attack.
fn aircraft(gun: Option<crate::rides::RideGun>) -> RideProfile {
    use crate::ride_flight::{Axis, Controls, Flight, LeanRule, Spin, action};
    let axis = Axis {
        top: 30.0,
        accel: 40.0,
        decel: 40.0,
    };
    let spin = Spin {
        speed: 80f32.to_radians(),
        accel: 2000f32.to_radians(),
    };
    RideProfile {
        seats: vec![seat()],
        kind: RideKind::Air(Flight {
            turns_in_place: true,
            controls: Controls {
                move_lr: action::RIGHT,
                move_fb: action::FRONT,
                move_ud: action::UP,
                look_lr: action::HEADING,
                look_fb: action::NONE,
            },
            front: axis,
            up: axis,
            right: axis,
            heading: spin,
            pitch: spin,
            bank: spin,
            lean_pitch: Some(LeanRule {
                max: 25.0,
                drag: 2.0,
            }),
            lean_bank: None,
        }),
        camera: RideCamera::named("HelicopterCamera"),
        camera_origin: 0.0,
        gun,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

/// T09-168: in an aircraft the keys fly it forwards and up, it leans as it speeds up, the room's
/// wall stops it, the up key does nothing above the height a script gave it, and it stays in the
/// air when he gets out.
#[test]
fn the_keys_fly_an_aircraft_and_the_level_stops_it() {
    let (mut s, ride) = session_of(aircraft(None), "SAircraftCharacterEntity");
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let start = s.gameplay.puppet(ride).unwrap().position;
    let climb = PlayInput {
        movement: Vec3::new(0.0, 1.0, 1.0),
        ..PlayInput::default()
    };
    for _ in 0..15 {
        s.update(&climb, DT);
    }
    let at = s.gameplay.puppet(ride).unwrap().position;
    assert!(at.y - start.y > 1.0, "it climbs: {start} {at}");
    assert!(start.z - at.z > 1.0, "it flies forwards: {start} {at}");
    assert!((s.feet() - at).length() < 0.1, "the player goes with it");
    let (_, rotation, _) = s
        .gameplay
        .puppet(ride)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    assert!(
        (rotation * Vec3::NEG_Z).y < -0.01,
        "it noses down as it speeds up"
    );
    // Level flight into the room's wall (3 m tall, at z = -10): it stops short of it.
    let level = PlayInput {
        movement: Vec3::new(0.0, -0.2, 1.0),
        ..PlayInput::default()
    };
    for _ in 0..120 {
        s.update(&level, DT);
    }
    let at = s.gameplay.puppet(ride).unwrap().position;
    assert!(at.z > -10.0 && at.z < -8.5, "{at}");
    // A script's height limit: the up key does nothing above it.
    s.gameplay.puppet_mut(ride).unwrap().script.max_altitude = Some(at.y - 0.5);
    let up = PlayInput {
        movement: Vec3::Y,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&up, DT);
    }
    let high = s.gameplay.puppet(ride).unwrap().position;
    assert!(high.y <= at.y + 0.3, "{at} {high}");
    press_use(&mut s);
    assert_eq!(s.riding(), None);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    let left = s.gameplay.puppet(ride).unwrap().position;
    assert!((left.y - high.y).abs() < 0.5, "it stays up: {high} {left}");
}

/// T09-168: a script's shot count (`macSetPrimaryAmmo`) runs out, and then the fire key starts
/// no shot; the secondary fire key starts nothing on a ride without a secondary attack.
#[test]
fn a_ride_gun_stops_when_its_shots_run_out() {
    use crate::combat_fx::CombatFx;
    use crate::enemy_attacks::ShootBlast;
    use crate::enemy_bullets::{BulletKind, BulletShot};
    let bullets = BulletShot {
        count: 1,
        damage: 10.0,
        damage_type: DamageType::Bullet,
        kind: BulletKind::RayStaticTrail,
        velocity: 80.0,
        reach: 160.0,
    };
    let gun = crate::rides::RideGun {
        blasts: vec![ShootBlast::new("Blast01", None, Some(bullets))],
        barrels: vec![Vec3::new(0.0, 1.0, -1.0)],
        passes: vec![crate::rides::GunPass {
            animation: String::new(),
            period: 0.1,
            speed: 1.0,
            looping: false,
            events: Vec::new(),
        }],
        reload: String::new(),
        wait_after: 0.0,
    };
    let (mut s, ride) = session_of(aircraft(Some(gun)), "SAircraftCharacterEntity");
    press_use(&mut s);
    s.gameplay.puppet_mut(ride).unwrap().script.ammo[0] = Some(3);
    let _ = s.take_combat_fx();
    let secondary = PlayInput {
        alt_fire: true,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&secondary, DT);
    }
    assert_eq!(s.gameplay.ride_ammo(ride, 0), Some(3));
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    for _ in 0..60 {
        s.update(&fire, DT);
    }
    let impacts = s
        .take_combat_fx()
        .into_iter()
        .filter(|fx| matches!(fx, CombatFx::Impact(_)))
        .count();
    assert_eq!(s.gameplay.ride_ammo(ride, 0), Some(0));
    assert!((1..=3).contains(&impacts), "{impacts} impacts");
    // T09-246: the held key clicked once on the empty gun; a new press clicks again; the key of a gun the
    // ride does not have does not.
    let clicks = |s: &mut crate::play::PlaySession| {
        s.gameplay
            .take_world_sounds()
            .into_iter()
            .filter(|e| matches!(e, crate::world_sounds::WorldSound::Click { .. }))
            .count()
    };
    assert_eq!(clicks(&mut s), 1);
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    for _ in 0..10 {
        s.update(&fire, DT);
    }
    assert_eq!(clicks(&mut s), 1);
    for _ in 0..10 {
        s.update(&secondary, DT);
    }
    assert_eq!(clicks(&mut s), 0);
}

/// T09-855: a rider who lies dead in his seat does not go on firing the ride's gun.
#[test]
fn a_dead_rider_does_not_fire_the_rides_gun() {
    // An open seat: what hits the rider hurts him and not the craft.
    let profile = RideProfile {
        seats: vec![Seat {
            flags: crate::rides::SEAT_PLAYER_DAMAGED,
            ..seat()
        }],
        ..aircraft(Some(one_ray_gun()))
    };
    let (mut s, ride) = session_of(profile, "SAircraftCharacterEntity");
    s.respawn_on_fire = true;
    press_use(&mut s);
    s.gameplay.puppet_mut(ride).unwrap().script.ammo[0] = Some(3);
    s.apply_damage_to_player(Damage {
        amount: 100_000.0,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
    assert!(!s.vitals.is_alive());
    assert_eq!(s.riding(), Some(ride));
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&fire, DT);
    }
    assert_eq!(s.gameplay.ride_ammo(ride, 0), Some(3));
}

#[test]
fn only_a_legged_mount_jumps_by_itself() {
    let walk = ss2_physics::controller::WalkConfig::PROVISIONAL;
    let mobility = Mobility {
        forward: 15.0,
        backward: 15.0,
        side: 15.0,
        accel: 15.0,
        decel: 15.0,
        jump: 20.0,
        turn: crate::rides::VEHICLE_TURN,
        turn_accel: None,
        lean: None,
        hover: None,
        turns_to_walk: false,
        ball_jump: None,
        seat_follows_keys: false,
        footing: None,
    };
    let ball = super::ground_config(&walk, mobility, 1.44, false);
    assert!(!ball.auto_jump);
    assert!((ball.step_height - 1.44).abs() < 1e-6 && (ball.jump_speed - 20.0).abs() < 1e-6);
    assert!(super::ground_config(&walk, mobility, 1.44, true).auto_jump);
}

/// A hover fighter by the numbers of its parameter file, on a plain spring.
fn jet_craft() -> RideProfile {
    let hover = crate::hover::Hover {
        spring: 50.0,
        damping: 0.1,
        min_jump_period: 0.5,
        jump_slope_cos: 70f32.to_radians().cos(),
        jump: (5.0, 10.0),
        side: (50.0, 50.0),
        joint: None,
    };
    RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 20.0,
            backward: 12.0,
            side: 12.0,
            accel: 30.0,
            decel: 15.0,
            jump: 10.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: None,
            hover: Some(hover),
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named("HoverFighterCamera"),
        camera_origin: 1.2,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

/// T09-243: a hovercraft jumps off the ground at its own speed, and on landing its model dips
/// and bobs on the spring about the body instead of stopping dead.
#[test]
fn a_hovercraft_jumps_and_bobs_on_its_spring() {
    let (mut s, ride) = session_with(jet_craft());
    press_use(&mut s);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    let rest = s.gameplay.puppet(ride).unwrap().position.y;
    let jump = PlayInput {
        jump: true,
        ..PlayInput::default()
    };
    s.update(&jump, DT);
    let (mut top, mut dip, mut lift) = (rest, 0.0f32, 0.0f32);
    for _ in 0..90 {
        s.update(&PlayInput::default(), DT);
        let y = s.gameplay.puppet(ride).unwrap().position.y;
        top = top.max(y);
        let drive = s.drive.as_ref().unwrap();
        dip = dip.min(drive.hover.offset);
        lift = lift.max(drive.hover.offset);
    }
    assert!(top > rest + 0.25, "it left the ground: {rest} {top}");
    assert!(
        dip < -0.05 && lift > 0.01,
        "it dipped and bobbed: {dip} {lift}"
    );
    // It comes to rest on its spring, and getting off puts it back on the floor, level.
    for _ in 0..240 {
        s.update(&PlayInput::default(), DT);
    }
    let drive = s.drive.as_ref().unwrap();
    assert!(drive.hover.offset.abs() < 0.03, "{}", drive.hover.offset);
    s.dismount();
    assert!(bank_of(&s, ride).abs() < 1e-4);
}

/// T09-849: a standing rolling ball jumps at its least jump speed, a rolling one higher, and not
/// again within half a second.
#[test]
fn a_rolling_ball_jumps_higher_the_faster_it_rolls() {
    let mut profile = session_profile();
    let RideKind::Ground(mobility) = &mut profile.kind else {
        unreachable!()
    };
    mobility.jump = 20.0;
    mobility.ball_jump = Some(crate::hover::BallJump {
        jump: (10.0, 20.0),
        slope_cos: 60f32.to_radians().cos(),
    });
    let (mut s, _) = session_with(profile);
    press_use(&mut s);
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    let jump = PlayInput {
        jump: true,
        ..PlayInput::default()
    };
    s.update(&jump, DT);
    let standing = s.drive.as_ref().unwrap().body.velocity.y;
    assert!((standing - 10.0).abs() < 1.0, "{standing}");
    for _ in 0..180 {
        s.update(&PlayInput::default(), DT);
    }
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..60 {
        s.update(&forward, DT);
    }
    s.update(
        &PlayInput {
            jump: true,
            ..forward
        },
        DT,
    );
    let rolling = s.drive.as_ref().unwrap().body.velocity.y;
    assert!(rolling > 17.0, "{rolling}");
}

/// A ridden walker with the numbers of the small dinosaur (T09-495): 12 m/s, 360 degrees a second
/// walking, `standing` degrees a second standing, a 90 degree look cone, free to walk at any
/// angle; it may back up and may not strafe.
fn dino_like(
    standing: f32,
    allowed_angle: f32,
    abilities: u32,
) -> (PlaySession, ss2_sim::EntityId) {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![seat()],
        kind: RideKind::Ground(Mobility {
            forward: 12.0,
            backward: 12.0,
            side: 0.0,
            accel: 200.0,
            decel: 200.0,
            jump: 10.0,
            turn: 360f32.to_radians(),
            turn_accel: None,
            lean: None,
            hover: None,
            turns_to_walk: true,
            ball_jump: None,
            seat_follows_keys: false,
            footing: Some(crate::rides::Footing {
                standing_turn: standing.to_radians(),
                look_cone: 90f32.to_radians(),
                allowed_angle,
                abilities,
            }),
        }),
        camera: RideCamera::named("Dino_S_Camera"),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    });
    s.gameplay.puppet_mut(ride).unwrap().passive = false;
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    (s, ride)
}

/// The heading of the ride's body.
fn body_yaw(s: &PlaySession, ride: ss2_sim::EntityId) -> f32 {
    crate::turret::yaw_of(
        s.gameplay
            .puppet(ride)
            .unwrap()
            .model_transform
            .to_scale_rotation_translation()
            .1,
    )
}

/// The angle from the body to the view, radians, positive to the left.
fn view_from_body(s: &PlaySession, ride: ss2_sim::EntityId) -> f32 {
    crate::facing::wrap(s.camera.yaw() - body_yaw(s, ride))
}

/// T09-495: a walker standing still keeps its body while the look stays inside its cone, and
/// turns it at its standing rate (half the walking one) once the look leaves the cone.
#[test]
fn a_standing_walker_follows_the_look_only_outside_its_cone_at_its_standing_rate() {
    let (mut s, ride) = dino_like(180.0, 180.0, 37);
    let start = body_yaw(&s, ride);
    // The look strays a little: the body stays.
    let aside = PlayInput {
        look: ss2_core::math::Vec2::new(-300.0, 0.0),
        ..PlayInput::default()
    };
    s.update(&aside, DT);
    let strayed = view_from_body(&s, ride);
    assert!(
        strayed.abs() > 20f32.to_radians() && strayed.abs() < 85f32.to_radians(),
        "inside the cone: {strayed}"
    );
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(
        crate::facing::wrap(body_yaw(&s, ride) - start).abs() < 1e-3,
        "the body stood"
    );
    // The look leaves the cone: the body turns after it, at 180 degrees a second at the most.
    let beyond = PlayInput {
        look: ss2_core::math::Vec2::new(-400.0, 0.0),
        ..PlayInput::default()
    };
    s.update(&beyond, DT);
    assert!(view_from_body(&s, ride).abs() > 95f32.to_radians());
    let mut fastest: f32 = 0.0;
    let mut last = body_yaw(&s, ride);
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
        let now = body_yaw(&s, ride);
        fastest = fastest.max(crate::facing::wrap(now - last).abs());
        last = now;
    }
    assert!(
        fastest <= 180f32.to_radians() * DT + 1e-3 && fastest > 100f32.to_radians() * DT,
        "{} degrees a second",
        fastest.to_degrees() / DT
    );
    assert!(view_from_body(&s, ride).abs() < 1e-2, "it ends on the look");
}

/// T09-495: walking, the body turns at the walking rate to the keys' way, and backing up keeps the
/// body on the look.
#[test]
fn a_walking_walker_turns_at_its_walking_rate_and_backs_up_on_the_look() {
    let (mut s, ride) = dino_like(180.0, 180.0, 37);
    let start = body_yaw(&s, ride);
    // Backing up: the body stays where it faces and the ride goes the other way.
    let back = PlayInput {
        movement: -Vec3::Z,
        ..PlayInput::default()
    };
    let from = s.gameplay.puppet(ride).unwrap().position;
    for _ in 0..30 {
        s.update(&back, DT);
    }
    let to = s.gameplay.puppet(ride).unwrap().position;
    assert!(to.z - from.z > 2.0, "it backed up: {from} {to}");
    assert!(crate::facing::wrap(body_yaw(&s, ride) - start).abs() < 1e-3);
    // A sideways key: it turns to that way at 360 degrees a second at most, and walks at once.
    let left = PlayInput {
        movement: -Vec3::X,
        ..PlayInput::default()
    };
    let mut fastest: f32 = 0.0;
    let mut last = body_yaw(&s, ride);
    let before = s.gameplay.puppet(ride).unwrap().position;
    for _ in 0..30 {
        s.update(&left, DT);
        let now = body_yaw(&s, ride);
        fastest = fastest.max(crate::facing::wrap(now - last).abs());
        last = now;
    }
    assert!(
        fastest <= 360f32.to_radians() * DT + 1e-3 && fastest > 200f32.to_radians() * DT,
        "{} degrees a second",
        fastest.to_degrees() / DT
    );
    let went = s.gameplay.puppet(ride).unwrap().position - before;
    assert!(went.x < -2.0, "it walks to the left: {went}");
    let faces = crate::facing::direction_of(body_yaw(&s, ride));
    assert!(faces.x < -0.99, "and faces the way it goes: {faces}");
}

/// T09-495: a walker that may thrust only inside a narrow angle stands and turns first (the rule
/// of every walking puppet), and walks once its body is inside the angle.
#[test]
fn a_walker_with_a_narrow_angle_turns_before_it_walks() {
    // Walks only (no strafing, no backing up), 30 degrees allowed, turning 90 degrees a second.
    let (mut s, ride) = dino_like(90.0, 30.0, 1);
    let left = PlayInput {
        movement: -Vec3::X,
        ..PlayInput::default()
    };
    let from = s.gameplay.puppet(ride).unwrap().position;
    for _ in 0..30 {
        s.update(&left, DT);
    }
    let early = s.gameplay.puppet(ride).unwrap().position;
    assert!(
        Vec3::new(early.x - from.x, 0.0, early.z - from.z).length() < 0.2,
        "it stood and turned: {from} {early}"
    );
    for _ in 0..90 {
        s.update(&left, DT);
    }
    let late = s.gameplay.puppet(ride).unwrap().position;
    assert!(late.x < early.x - 2.0, "then it walked: {early} {late}");
}

/// T09-270: a craft that hovers high over its ground contact is what the enemy's blasts and shots meet,
/// not the walker's capsule down on the ground (the rider of the Pyramid fight never felt a fireball).
#[test]
fn a_rider_is_met_where_his_ride_hovers() {
    let (mut s, ride) = session();
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let ground = s.player_hull();
    assert_eq!(s.hit_hull().feet.x, ground.feet.x);
    // The craft floats a dozen metres over the walker's contact.
    s.gameplay.puppet_mut(ride).unwrap().position += Vec3::Y * 12.0;
    let craft = s.gameplay.puppet(ride).unwrap().position;
    let hull = s.hit_hull();
    let points = hull.blast_points();
    assert!(
        points.iter().any(|p| (p.y - craft.y).abs() < 3.0),
        "{points:?} for a craft at {craft}"
    );
    assert!(ground.blast_points().iter().all(|p| p.y < craft.y - 8.0));
    // Out of the ride it is the walker's own.
    press_use(&mut s);
    assert_eq!(s.hit_hull(), s.player_hull());
}

/// T09-872: a camera scene that begins while he sits in a ride leaves him seated; nothing hurts him or the ride while it
/// plays; when it ends the ride is his again and he gets out as before.
#[test]
fn a_camera_scene_leaves_the_rider_seated_and_unhurt() {
    let (mut s, ride) = session();
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let camera = Record::new(900, "SCameraEntity")
        .member("CEntityProperties", "4", RecordValue::Text("Cam900".into()))
        .member("CEntity", "1", RecordValue::Int(900))
        .member(
            "SCameraProperties",
            "1",
            RecordValue::Text("Default".into()),
        );
    let cam = s.gameplay.spawn_records(&[camera]).entities[0].1.unwrap();
    s.gameplay.set_camera_animations(
        cam,
        vec![ss2_format_ans::Animation {
            name: "Default".into(),
            first_frame: 0,
            last_frame: 300,
            seconds_per_frame: 1.0 / 30.0,
            fps: 30.0,
            translations: Vec::new(),
            rotations: Vec::new(),
            scalars: Vec::new(),
            events: Vec::new(),
        }],
    );
    assert!(s.gameplay.play_camera(cam, "Default"));
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.gameplay.current_camera().is_some(), "the scene plays");
    let (health, ride_health) = (s.health(), s.gameplay.puppet(ride).unwrap().health);
    s.apply_damage_to_player(Damage {
        amount: 50.0,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::Z,
        point: s.feet(),
    });
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), Some(ride), "still seated");
    assert_eq!(s.health(), health, "unhurt");
    assert_eq!(s.gameplay.puppet(ride).unwrap().health, ride_health);
    s.gameplay.camera_user_break(cam);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.gameplay.current_camera().is_none());
    assert_eq!(s.riding(), Some(ride));
    press_use(&mut s);
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.riding(), None, "he gets out as before");
    assert!(!s.weapons_put_down());
}

/// Hand the host's world to the replica, both having ticked once.
fn tell(host: &mut PlaySession, client: &mut PlaySession, tick: u32) {
    use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
    let slot = crate::coop::PlayerSlot(1);
    apply_snapshot(client, tick, tick, &encode_snapshot(host, slot));
}

/// T08-091: a second player's ride on his own machine.
#[test]
fn a_co_op_client_sits_in_the_ride_the_host_put_him_in() {
    use crate::coop::{CoopReplica, NetInput, PlayerSlot};
    let seat = PlayerSlot(1);
    let (mut host, ride) = session();
    let (mut client, own) = session();
    client.become_replica(seat);
    host.seat_player(seat, "Second");
    host.as_seat(seat, |s| assert!(s.enter_ride(ride, 0)));
    host.gameplay.replica_ride_ammo(ride, [Some(6), None]);
    tell(&mut host, &mut client, 1);
    assert_eq!(client.riding(), Some(own), "he knows that he rides");
    assert!(client.rider_pose().is_some(), "and is drawn on the seat");
    assert_eq!(client.gameplay.ride_ammo(own, 0), Some(6));
    assert_eq!(client.gameplay.ride_ammo(own, 1), None);
    // The host drives it with his keys; he goes with it and walks nowhere himself.
    let keys = NetInput {
        movement: [0, 0, 127],
        ..NetInput::default()
    };
    for tick in 2..40 {
        client.predict(tick, &keys, DT);
        let play = super::super::seats::play_input_of(&keys);
        host.as_seat(seat, |s| {
            s.step_ride(&play, DT);
        });
        tell(&mut host, &mut client, tick);
    }
    let there = host.gameplay.puppet(ride).unwrap().position;
    let here = client.gameplay.puppet(own).unwrap().position;
    assert!((there - here).length() < 0.1, "{there} {here}");
    assert!((client.feet() - here).length() < 1.5, "he is in it");
    assert!(
        client
            .ride_view()
            .position
            .distance(client.camera().position)
            > 1.0
    );
    // Out again: he stands where the host says, and walks.
    host.as_seat(seat, |s| s.dismount());
    tell(&mut host, &mut client, 40);
    assert_eq!(client.riding(), None);
    assert!(client.rider_pose().is_none());
    let out = host.player_info(seat).unwrap().feet;
    assert!((client.feet() - out).length() < 0.05);
    let from = client.feet();
    for tick in 41..60 {
        client.predict(tick, &keys, DT);
    }
    assert!((client.feet() - from).length() > 0.3, "his own feet again");
}

/// T08-091: the others see him on the seat, not standing in the vehicle.
#[test]
fn a_co_op_client_sees_the_host_s_player_in_his_ride() {
    use crate::coop::{CoopReplica, PlayerSlot};
    let (mut host, ride) = session();
    let (mut client, own) = session();
    client.become_replica(PlayerSlot(1));
    host.seat_player(PlayerSlot(1), "Second");
    assert!(host.enter_ride(ride, 0));
    tell(&mut host, &mut client, 1);
    assert_eq!(client.riding(), None, "it is not his ride");
    assert!(client.seat_rides(PlayerSlot(0)));
    let pose = client.as_seat(PlayerSlot(0), |s| s.rider_pose()).flatten();
    assert_eq!(pose.map(|p| (p.ride, p.seat)), Some((own, 0)));
    assert_eq!(client.ride_to_enter(), None, "the seat is taken");
}

/// T08-091: a second player with a prop in his hands holds no weapon on his own screen either.
#[test]
fn a_co_op_client_knows_that_his_hands_are_full() {
    use crate::coop::{CoopReplica, PlayerSlot};
    let seat = PlayerSlot(1);
    let ((mut host, _), (mut client, _)) = (session(), session());
    client.become_replica(seat);
    host.seat_player(seat, "Second");
    tell(&mut host, &mut client, 1);
    assert!(!client.hands_busy());
    host.as_seat(seat, |s| s.fire_taken = true);
    tell(&mut host, &mut client, 2);
    assert!(client.hands_busy());
    let other = client.as_seat(PlayerSlot(0), |s| s.hands_busy());
    assert_eq!(other, Some(false), "only his");
    host.as_seat(seat, |s| s.fire_taken = false);
    tell(&mut host, &mut client, 3);
    assert!(!client.hands_busy());
}

/// T09-247: an aircraft that kicks, flown into an enemy, hurts it: with what its hulls reach,
/// here also a nose far ahead of the upright capsule.
#[test]
fn a_flown_kicker_kicks_what_it_flies_into() {
    for nose in [None, Some(Vec3::new(0.0, 1.0, -2.0))] {
        flies_into_an_enemy(nose, 5000.0);
    }
}

/// T09-885: an enemy's shot at a rider goes for the ride, at the height its own file names.
#[test]
fn a_rider_is_shot_at_where_his_ride_is_aimed_at() {
    let mut s = flies_into_an_enemy(None, 5000.0);
    let ride = s.riding().unwrap();
    let mut aimed = |up: f32| {
        let puppet = s.gameplay.puppet_mut(ride).unwrap();
        puppet.body.as_mut().unwrap().shoot_target = Vec3::Y * up;
        let at = puppet.position;
        s.shoot_target() - at
    };
    assert!(
        (aimed(0.7) - Vec3::Y * 0.7).length() < 0.01,
        "{}",
        aimed(0.7)
    );
    // Never off what a shot at him meets.
    let low = aimed(-50.0);
    let hull = s.hit_hull();
    assert!((low.y - (hull.feet.y - s.gameplay.puppet(ride).unwrap().position.y)).abs() < 0.01);
}

/// T09-887: a guided shot hunts the ride and is led by how fast that goes; an aimed one is not led at a rider.
#[test]
fn a_guided_shot_at_a_rider_is_led_by_his_ride() {
    let (mut s, _) = craft_at_full_speed();
    assert!((s.hunted_velocity().length() - 20.0).abs() < 0.2);
    assert_eq!(s.player_velocity(), Vec3::ZERO);
    s.dismount();
    assert_eq!(s.hunted_velocity(), s.player_velocity());
}

/// T09-855: what a ride kills is its rider's on the team's board.
#[test]
fn a_kill_by_a_ride_is_the_riders() {
    let s = flies_into_an_enemy(None, 50.0);
    let stats = s.player_stats(crate::coop::PlayerSlot(0)).unwrap();
    assert_eq!(stats.kills, 1);
}

fn flies_into_an_enemy(nose: Option<Vec3>, health: f32) -> PlaySession {
    use crate::puppet_body::{Kick, PuppetBody};
    let (mut s, ride) = session_of(aircraft(None), "SAircraftCharacterEntity");
    s.gameplay.puppet_mut(ride).unwrap().body = Some(PuppetBody {
        health_bar: Default::default(),
        stretch: 1.0,
        view_origin: Vec3::ZERO,
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::ZERO,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: None,
        max_health: None,
        healing: None,
        kick: Some(Kick {
            damage: 100.0,
            min_damage: 100.0,
            env_multiplier: 1.0,
            period: 1.0,
            period_non_puppets: 1.0,
            impulse: 0.0,
            launch_pitch: 0.0,
            launch_heading: 0.0,
            trampling: false,
            kick_all: true,
            explodes: false,
            kicked_multiplier: 1.0,
            min_speed_ratio: 0.01,
            max_speed_ratio: 1.0,
        }),
    });
    if let Some(centre) = nose {
        s.gameplay.puppet_mut(ride).unwrap().solids = vec![crate::hull::Primitive {
            kind: 1,
            centre,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [0.5, 0.5, 0.5],
            part: 1,
        }]
        .into();
    }
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let at = s.gameplay.puppet(ride).unwrap().position + Vec3::new(0.0, 0.0, -5.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(2, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member(
        "SPuppetEntity",
        "en_slHealth",
        RecordValue::Int(health as i64),
    )
    .member(
        "SPuppetEntity",
        "en_slHealthMax",
        RecordValue::Int(health as i64),
    );
    let victim = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.puppet_mut(victim).unwrap().alignment = crate::entities::Alignment::Evil;
    let ahead = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..60 {
        s.update(&ahead, DT);
    }
    assert!(s.gameplay.puppet(victim).is_none_or(|p| p.health < health));
    s
}

/// One ray bullet a tenth of a second, from a gun ahead of the ride's middle.
fn one_ray_gun() -> crate::rides::RideGun {
    use crate::enemy_attacks::ShootBlast;
    use crate::enemy_bullets::{BulletKind, BulletShot};
    let bullets = BulletShot {
        count: 1,
        damage: 10.0,
        damage_type: DamageType::Bullet,
        kind: BulletKind::RayStaticTrail,
        velocity: 80.0,
        reach: 160.0,
    };
    crate::rides::RideGun {
        blasts: vec![ShootBlast::new("Blast01", None, Some(bullets))],
        barrels: vec![Vec3::new(0.0, 1.0, -1.0)],
        passes: vec![crate::rides::GunPass {
            animation: String::new(),
            period: 0.1,
            speed: 1.0,
            looping: false,
            events: Vec::new(),
        }],
        reload: String::new(),
        wait_after: 0.0,
    }
}

/// T09-240: a rider's auto-aim is what the ride's file gives him (a shooting attack), or what his
/// hands give on a seat that lets him fire his own weapon; the ride's own shots go to the target.
#[test]
fn a_rider_s_auto_aim_bends_the_ride_s_own_shots() {
    let ride_with = |shooting: bool, flags: u32| {
        let mut profile = aircraft(Some(one_ray_gun()));
        profile.shooting = shooting;
        profile.seats[0].flags = flags;
        let (mut s, ride) = session_of(profile, "SAircraftCharacterEntity");
        press_use(&mut s);
        assert_eq!(s.riding(), Some(ride));
        // (A shoot target on the floor itself would be hidden by it.)
        let at = Vec3::new(0.0, s.gameplay.puppet(ride).unwrap().position.y + 0.5, -6.0);
        let record = Record {
            placement: Some(Transform::from_translation(at.to_array())),
            ..Record::new(2, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(2))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1000))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1000));
        let foe = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
        s.gameplay.puppet_mut(foe).unwrap().alignment = crate::entities::Alignment::Evil;
        s.physics.set_dynamic(s.gameplay.colliders());
        // Look a little beside the foe along the ride camera, which moves as the view turns.
        for _ in 0..8 {
            let way = at + Vec3::new(1.5, 1.0, 0.0) - s.ride_view().position;
            let eye = s.camera().position;
            s.look_at(eye + way);
        }
        (s, foe)
    };
    // Unbent, the shot passes beside the foe the view looks past.
    let (mut s, foe) = ride_with(true, 0);
    s.set_auto_aiming(false);
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    s.update(&fire, DT);
    assert_eq!(s.gameplay.puppet(foe).unwrap().health, 1000.0);
    let (mut s, foe) = ride_with(true, 0);
    assert_eq!(s.auto_aimed().map(|a| a.entity), Some(foe));
    s.update(&fire, DT);
    assert!(s.gameplay.puppet(foe).unwrap().health < 1000.0);
    // A file with no shooting attack gives none, whatever he holds.
    let (mut s, _) = ride_with(false, 0);
    s.set_auto_aim_hands(true);
    assert_eq!(s.auto_aimed(), None);
    // A seat that lets him fire his own weapon goes by the hands.
    let (mut s, foe) = ride_with(true, crate::rides::SEAT_OWN_WEAPON);
    assert_eq!(s.auto_aimed(), None);
    s.set_auto_aim_hands(true);
    assert_eq!(s.auto_aimed().map(|a| a.entity), Some(foe));
}

/// T08-010b: a remote player's shots from a ride's gun meet the enemy where he saw it, as those from his hands do.
#[test]
fn a_remote_rider_s_gun_hits_the_enemy_where_he_saw_it() {
    let shoot = |view: Option<usize>| {
        let mut profile = aircraft(Some(one_ray_gun()));
        profile.shooting = true;
        let (mut s, ride) = session_of(profile, "SAircraftCharacterEntity");
        press_use(&mut s);
        assert_eq!(s.riding(), Some(ride));
        assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
        let at = Vec3::new(0.0, s.gameplay.puppet(ride).unwrap().position.y + 0.5, -6.0);
        let record = Record {
            placement: Some(Transform::from_translation(at.to_array())),
            ..Record::new(2, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(2))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1000))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1000));
        let foe = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
        s.gameplay.puppet_mut(foe).unwrap().alignment = crate::entities::Alignment::Evil;
        s.physics.set_dynamic(s.gameplay.colliders());
        for _ in 0..8 {
            let way = at + Vec3::Y * 0.5 - s.ride_view().position;
            let eye = s.camera().position;
            s.look_at(eye + way);
        }
        let mut ticks = Vec::new();
        for i in 0..10 {
            // It stands for three ticks and is off to the side after them.
            let aside = if i < 3 { 0.0 } else { 8.0 };
            s.gameplay.puppet_mut(foe).unwrap().position = at + Vec3::X * aside;
            s.physics.set_dynamic(s.gameplay.colliders());
            s.record_lag_tick();
            ticks.push(s.net_tick());
        }
        let slot = s.active.index();
        let seat = s.seat_info[slot].as_mut().unwrap();
        seat.last_input.view_tick = view.map_or(0, |i| ticks[i]);
        let fire = PlayInput {
            fire: true,
            ..PlayInput::default()
        };
        s.update(&fire, DT);
        s.gameplay.puppet(foe).unwrap().health
    };
    assert_eq!(shoot(None), 1000.0, "judged now it is gone");
    assert!(shoot(Some(1)) < 1000.0, "he had it before his gun");
}

/// T09-120: the driver aims the ride's shot, but no further from where the ride faces than the
/// blast's barrel decline.
#[test]
fn a_ridden_gun_does_not_turn_further_than_its_barrel_declines() {
    use crate::combat_fx::CombatFx;
    let shot = |turn: f32| {
        let (mut s, ride) = session_of(aircraft(Some(one_ray_gun())), "SAircraftCharacterEntity");
        press_use(&mut s);
        assert_eq!(s.riding(), Some(ride));
        let eye = s.camera().position;
        let way = ss2_core::math::Quat::from_rotation_y(turn.to_radians()) * s.camera().forward();
        s.look_at(eye + way * 10.0);
        let _ = s.take_combat_fx();
        let fire = PlayInput {
            fire: true,
            ..PlayInput::default()
        };
        s.update(&fire, DT);
        s.take_combat_fx()
            .into_iter()
            .find_map(|fx| match fx {
                CombatFx::Impact(i) => Some(i.direction),
                _ => None,
            })
            .expect("the room stops the bullet")
    };
    let ahead = shot(0.0);
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize();
    let aside = shot(110.0);
    let angle = flat(ahead).angle_between(flat(aside)).to_degrees();
    assert!((35.0..=55.0).contains(&angle), "{angle}");
}

/// T09-120: a ride's projectile flies as its class says: a falling one is lobbed onto what the
/// driver looks at, and one that adds its shooter's velocity leaves faster from a moving craft.
#[test]
fn a_ride_s_projectiles_are_lobbed_and_take_the_craft_s_speed() {
    use crate::enemy_attacks::ShootBlast;
    let gun = |falls: bool, adds: bool| {
        let mut gun = one_ray_gun();
        let mut class =
            crate::enemy_bullets::physical_bullet_class(&gun.blasts[0].bullets.unwrap());
        class.falls_under_gravity = falls;
        class.add_shooter_velocity = adds;
        class.flying_speed = 40.0;
        gun.blasts = vec![ShootBlast::new("Blast01", Some(class), None)];
        gun
    };
    // How far the one projectile gets in its second step, after `fly` steps of flying forward.
    let step = |falls: bool, adds: bool, fly: u32| {
        let (mut s, ride) =
            session_of(aircraft(Some(gun(falls, adds))), "SAircraftCharacterEntity");
        press_use(&mut s);
        assert_eq!(s.riding(), Some(ride));
        let ahead = PlayInput {
            movement: Vec3::Z,
            ..PlayInput::default()
        };
        for _ in 0..fly {
            s.update(&ahead, DT);
        }
        let fire = PlayInput {
            fire: true,
            ..ahead
        };
        s.update(&fire, DT);
        let first = s.projectiles.positions().next().expect("it left");
        s.update(&ahead, DT);
        let second = s.projectiles.positions().next().expect("it flies");
        second - first
    };
    let flat = step(false, false, 0);
    let lobbed = step(true, false, 0);
    assert!(lobbed.y > flat.y + 0.1, "{flat} {lobbed}");
    let plain = step(false, false, 15);
    let added = step(false, true, 15);
    assert!(added.length() > plain.length() + 0.1, "{plain} {added}");
}

/// T09-821: only a seat with `SF_RIDER_CAN_SHOOT_OWN_WEAPON` leaves its rider his weapons.
#[test]
fn a_seat_may_leave_its_rider_his_own_weapons() {
    use crate::coop::PlayerSlot;
    for (flags, down) in [(0, true), (crate::rides::SEAT_OWN_WEAPON, false)] {
        let (mut s, ride) = session_with(RideProfile {
            seats: vec![Seat { flags, ..seat() }],
            kind: RideKind::Other,
            ..aircraft(None)
        });
        assert!(!s.weapons_put_down());
        assert!(s.enter_ride(ride, 0));
        assert_eq!(s.weapons_put_down(), down, "flags {flags}");
        assert_eq!(s.seat_weapons_put_down(PlayerSlot(0)), down);
        assert!(!s.seat_weapons_put_down(PlayerSlot(1)));
    }
}

/// T09-838: a hovercraft's turn speeds up at `hpp_fAngAccelH` instead of starting at its full rate.
#[test]
fn a_hovercraft_s_turn_speeds_up() {
    let mut profile = session_profile();
    if let RideKind::Ground(mobility) = &mut profile.kind {
        mobility.turn_accel = Some(500f32.to_radians());
    }
    let (mut s, ride) = session_with(profile);
    press_use(&mut s);
    let start = body_yaw(&s, ride);
    s.look_at(s.camera().position + Vec3::X * 10.0);
    for _ in 0..3 {
        s.update(&PlayInput::default(), DT);
    }
    let turned = crate::facing::wrap(body_yaw(&s, ride) - start).abs();
    // Three ticks from rest: about 500 / 2 * 0.1 * 0.1 degrees, not 150 * 0.1.
    assert!(turned > 0.0 && turned < 7f32.to_radians(), "{turned}");
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    let turned = crate::facing::wrap(body_yaw(&s, ride) - start).abs();
    assert!(
        (turned - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
        "{turned}"
    );
}

/// T09-838: the seat of a rolling ball turns to the way the keys point, not to the look, and
/// finishes that turn with them let go.
#[test]
fn a_rolling_ball_s_seat_turns_to_the_keys() {
    let mut profile = session_profile();
    if let RideKind::Ground(mobility) = &mut profile.kind {
        mobility.seat_follows_keys = true;
    }
    let (mut s, ride) = session_with(profile);
    press_use(&mut s);
    let start = body_yaw(&s, ride);
    let turned = |s: &PlaySession| crate::facing::wrap(body_yaw(s, ride) - start);
    s.look_at(s.camera().position + Vec3::X * 10.0);
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(turned(&s).abs() < 1e-3, "the look alone: {}", turned(&s));
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    s.update(&forward, DT);
    for _ in 0..60 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(
        (turned(&s).abs() - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
        "{}",
        turned(&s)
    );
}

/// T09-855: a teammate's banked craft stays where the reset world has it after "Restart Chapter".
#[test]
fn restarting_the_chapter_does_not_move_a_teammates_ride_to_where_he_drove_it() {
    use crate::coop::PlayerSlot;
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.gameplay.set_ride_profile(RIDE, session_profile());
    let start = s.feet();
    let placed = |id, class: &str, at: Vec3| Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, class)
    };
    let records = [
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        placed(10, "CChapterInfoEntity", start),
        placed(
            20,
            "SLeggedCharacterEntity",
            start + Vec3::new(0.0, 0.0, -3.0),
        )
        .member("CEntity", "1", RecordValue::Int(1))
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(RIDE.into()),
        )
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(50))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(50))
        .member(
            "SPuppetProperties",
            "ep_pcbCharacterBehavior",
            RecordValue::Ref(None),
        ),
    ];
    let ride = s.gameplay.spawn_records(&records).entities[2].1.unwrap();
    assert!(s.seat_player(PlayerSlot(1), "Second"));
    s.update(&PlayInput::default(), DT);
    let placed_as = s.gameplay.puppet(ride).unwrap().model_transform;
    s.as_seat(PlayerSlot(1), |s| {
        assert!(s.enter_ride(ride, 0));
        let drive = s.drive.as_mut().unwrap();
        drive.bank = 0.3;
        drive.yaw += 1.5;
        drive.body.position += Vec3::new(8.0, 0.0, 0.0);
    });
    assert!(s.restart_chapter());
    let seated = s.gameplay.ride_of(crate::entities::player_entity_id(1));
    assert!(seated.is_none(), "{seated:?}");
    let now = s.gameplay.puppet(ride).unwrap().model_transform;
    assert!(now.abs_diff_eq(placed_as, 1e-2), "{now} from {placed_as}");
}

/// T09-855: a teammate with a prop in his hands does not take the others' use key.
#[test]
fn what_a_teammate_carries_does_not_stop_the_use_key() {
    use crate::coop::PlayerSlot;
    let (mut s, ride) = session();
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    let record = Record {
        placement: Some(Transform::from_translation([30.0, 1.0, 30.0])),
        ..Record::new(9, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        RecordValue::File("Models/Box.mdl".into()),
    );
    let prop = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.set_carrier_slot(1);
    assert!(s.gameplay.take_prop(prop));
    assert_eq!(s.use_object(), Some(ride));
    assert_eq!(s.riding(), Some(ride));
    assert_eq!(s.gameplay.carried_prop(), Some(prop), "still in his hands");
}

/// T09-855 (T09-270): an enemy's bullets meet a rider where his craft hovers, not on the ground.
#[test]
fn a_bullet_meets_a_rider_where_his_ride_hovers() {
    use super::super::EnemyShot;
    use crate::aim::ShotAim;
    use crate::enemy_bullets::{BulletKind, BulletShot};
    let (mut s, ride) = session();
    press_use(&mut s);
    s.gameplay.puppet_mut(ride).unwrap().position += Vec3::Y * 12.0;
    let craft = s.gameplay.puppet(ride).unwrap().position;
    let eye = craft + Vec3::Y;
    s.camera.set_position(eye);
    let at = eye + Vec3::new(0.0, -1.6, -12.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(2, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let shooter = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.puppet_mut(shooter).unwrap().model_transform *=
        ss2_core::math::Mat4::from_rotation_y(std::f32::consts::PI);
    let health = s.gameplay.puppet(ride).unwrap().health;
    let shot = BulletShot {
        count: 1,
        damage: 10.0,
        damage_type: DamageType::Bullet,
        kind: BulletKind::RayStaticTrail,
        velocity: 80.0,
        reach: 160.0,
    };
    s.fire_enemy_shot(shooter, EnemyShot::Bullets(shot), ShotAim::STAND_IN);
    assert!(s.gameplay.puppet(ride).unwrap().health < health);
}

/// T09-855: in a team a rider who dies with no life left leaves his seat to the others.
#[test]
fn a_rider_of_a_team_with_no_life_left_gives_up_his_seat() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![Seat {
            flags: crate::rides::SEAT_PLAYER_DAMAGED,
            ..seat()
        }],
        ..session_profile()
    });
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    s.set_respawn_on_fire(true);
    s.game_mode.set_lives_state(0, false);
    s.spawn_protection = 0.0;
    s.hurt_by_world(1.0e6);
    assert!(s.out_of_lives_in_team());
    assert_eq!(s.riding(), None);
    assert_eq!(s.gameplay.ride_of(s.me()), None);
    assert!(s.gameplay.puppet(ride).is_some());
}

/// T09-855: in a team a rider who dies leaves his seat at once, and comes back at the chapter.
#[test]
fn a_dead_rider_of_a_team_frees_his_seat() {
    let (mut s, ride) = session_with(RideProfile {
        seats: vec![Seat {
            flags: crate::rides::SEAT_PLAYER_DAMAGED,
            ..seat()
        }],
        ..session_profile()
    });
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    s.set_respawn_on_fire(true);
    s.spawn_protection = 0.0;
    s.hurt_by_world(1.0e6);
    assert!(s.waiting_to_respawn());
    assert_eq!(s.gameplay.ride_of(s.me()), None);
    assert!(s.respawn_at_chapter);
}

/// T09-855: a game saved in the moment of grace after a ride still has it when loaded.
#[test]
fn a_game_saved_just_out_of_a_ride_keeps_its_moment_of_grace() {
    let (mut s, _) = session();
    press_use(&mut s);
    press_use(&mut s);
    assert_eq!(s.riding(), None);
    assert!(s.spawn_protected());
    let (mut loaded, _) = session();
    loaded.load_state(&s.save_state().unwrap()).unwrap();
    let health = loaded.health();
    loaded.hurt_by_world(10.0);
    assert_eq!(loaded.health(), health);
}

/// T08-114: a player who leaves the game while he drives gets out as with the key: the craft is not left on its side, a
/// gun that loops ends, the seat is free for another.
#[test]
fn a_player_who_leaves_in_a_ride_leaves_it_as_if_he_had_got_out() {
    use crate::coop::{NetInput, PlayerSlot, held};
    let (seat, other) = (PlayerSlot(1), PlayerSlot(2));
    let driven = |profile: RideProfile, input: NetInput| {
        let (mut host, ride) = session_with(profile);
        host.seat_player(seat, "Second");
        host.seat_player(other, "Third");
        host.as_seat(seat, |s| assert!(s.enter_ride(ride, 0)));
        host.step_seats(&[(seat, NetInput::default())], DT);
        for _ in 0..6 {
            host.step_seats(&[(seat, input)], DT);
        }
        (host, ride)
    };
    let free = |host: &mut PlaySession, ride| {
        assert_eq!(host.gameplay.riders_of(ride), []);
        assert!(host.as_seat(other, |s| s.enter_ride(ride, 0)).unwrap());
    };

    let turning = NetInput {
        yaw: 1.5,
        ..NetInput::default()
    };
    let (mut host, ride) = driven(banking_craft(), turning);
    assert!(bank_of(&host, ride).abs() > 0.02, "it leans");
    host.unseat_player(seat);
    assert!(
        bank_of(&host, ride).abs() < 1e-4,
        "{}",
        bank_of(&host, ride)
    );
    free(&mut host, ride);

    let firing = NetInput {
        buttons: held::FIRE,
        ..NetInput::default()
    };
    let (mut host, ride) = driven(gun_turret(), firing);
    let fires = |host: &PlaySession| {
        let clips = host.gameplay.macro_animations(ride);
        clips.iter().any(|a| a.clip == "Fire")
    };
    assert!(fires(&host), "it shoots");
    host.unseat_player(seat);
    assert!(!fires(&host), "nobody shoots");
    free(&mut host, ride);
}

/// T08-114: a player whose line is dead gives the vehicle up while his seat is held, but is not dropped out of the air.
#[test]
fn a_silent_player_gives_up_his_vehicle_but_not_an_aircraft() {
    use crate::coop::{CoopHost, PlayerSlot};
    let seat = PlayerSlot(1);
    for (profile, stays) in [(gun_turret(), false), (aircraft(None), true)] {
        let (mut host, ride) = session_with(profile);
        host.seat_player(seat, "Second");
        host.as_seat(seat, |s| assert!(s.enter_ride(ride, 0)));
        CoopHost::let_go(&mut host, seat);
        CoopHost::let_go(&mut host, seat);
        assert_eq!(host.seat_rides(seat), stays);
        assert!(host.player_info(seat).unwrap().alive);
    }
}

/// T09-871: a character on a seat turns its upper body to its foe as far as its spine bends, the body stays with
/// the seat, and a puppet that stands as a fixed turret still has no look.
#[test]
fn a_rider_turns_its_upper_body_to_its_foe_and_not_its_seat() {
    let (mut s, ride) = session();
    let record = Record {
        placement: Some(Transform::from_translation(
            (s.feet() + Vec3::new(8.0, 0.0, -3.0)).to_array(),
        )),
        ..Record::new(2, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(50))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(50));
    let rider = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    let hull = s.hit_hull();
    s.gameplay.set_player_hull(0, hull);
    let limits = crate::spine_look::LookLimits {
        max_heading: 1.0,
        max_pitch: 0.5,
        speed: std::f32::consts::FRAC_PI_2,
    };
    let puppet = s.gameplay.puppet_mut(rider).unwrap();
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    puppet.body = Some(crate::puppet_body::PuppetBody {
        health_bar: Default::default(),
        stretch: 1.0,
        view_origin: Vec3::Y * 1.6,
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::Y,
        max_health: None,
        healing: None,
        kick: None,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: Some(limits),
    });
    assert!(s.gameplay.board(rider, ride, 0));
    assert!(
        s.gameplay.puppet(rider).unwrap().fixed_mount,
        "he is on a seat"
    );
    for tick in 1..=90 {
        s.gameplay.turn_looks(tick as f32 / 30.0);
    }
    let aiming = s.gameplay.puppet(rider).unwrap().aiming();
    // The foe stands off to his side: he turns as far as the spine goes, and the seat's body does not.
    assert!(aiming.bend.0.abs() > 0.5, "{aiming:?}");
    assert!(
        aiming.bend.0.abs() <= limits.max_heading + 1e-4,
        "{aiming:?}"
    );
    assert_eq!(aiming.model, 0.0, "{aiming:?}");
    // The same puppet fixed in place with no seat (a placed turret) has no look.
    s.gameplay.leave_ride(rider);
    s.gameplay.puppet_mut(rider).unwrap().fixed_mount = true;
    s.gameplay.turn_looks(4.0);
    assert_eq!(s.gameplay.puppet(rider).unwrap().look, None);
}

/// T08-121: a second hovercraft in the test room, `at` its place.
fn another_craft(s: &mut PlaySession, id: u32, at: Vec3) -> ss2_sim::EntityId {
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(50))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(50))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    s.gameplay.spawn_records(&[record]).entities[0]
        .1
        .expect("spawned")
}

/// T08-121: walls (a box each, the middle and half the size) in the way of the craft.
fn walls(s: &mut PlaySession, boxes: &[(Vec3, Vec3)]) {
    use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
    use ss2_physics::spatial::Layers;
    s.physics.set_dynamic(
        boxes
            .iter()
            .enumerate()
            .map(|(n, (at, half))| DynamicCollider {
                id: ColliderId(900_100 + n as u64),
                layers: Layers(Layers::BODY.0 | Layers::PLATFORM.0),
                shape: Shape::Box {
                    half_extents: *half,
                },
                position: *at,
                material: PhysMaterialId(0),
            })
            .collect(),
    );
}

/// The late craft the script puts the first player into, with a second player's craft standing `apart` metres to its
/// right (0: in it), the level's wall boxes set. Returns (late craft, the other player's craft).
fn late_and_other(
    s: &mut PlaySession,
    late: ss2_sim::EntityId,
    apart: f32,
) -> (ss2_sim::EntityId, ss2_sim::EntityId) {
    let here = s.gameplay.puppet(late).unwrap().position;
    let other = another_craft(s, 2, here + Vec3::new(apart, 0.0, 0.0));
    s.gameplay.sync_player(1, Vec3::ZERO, true, 100.0);
    assert!(
        s.gameplay
            .board(crate::entities::player_entity_id(1), other, 0)
    );
    (late, other)
}

/// The level's script puts the first player into `ride` (`macMountRide`) and the session takes the wheel (called
/// as the tick does, so that the walls set for the test stay: a tick sets the moving colliders again).
fn script_mounts(s: &mut PlaySession, ride: ss2_sim::EntityId) {
    use crate::macros::MacroValue;
    let player = crate::entities::player_entity_id(0);
    assert!(
        s.gameplay
            .ride_action(&[player], "macMountRide", &[MacroValue::Entity(ride)])
            .is_some()
    );
    assert!(s.take_the_wheel(ride));
    assert_eq!(s.riding(), Some(ride));
}

/// The late craft stands in the room's open middle (the ramp and the boxes are off to its sides), 7 m from the far wall.
fn in_the_clear(s: &mut PlaySession, late: ss2_sim::EntityId) {
    // The first tick seats the player in the world.
    s.update(&PlayInput::default(), DT);
    s.gameplay
        .place_upright(late, Vec3::new(0.0, 0.0, -7.0), None);
}

fn spot(s: &PlaySession, ride: ss2_sim::EntityId) -> Vec3 {
    s.gameplay.puppet(ride).unwrap().position
}

/// T08-121: craft parked side by side (3 m and 4 m apart, even 1 m) stay where they stand when a player takes one by
/// the use key: nothing looks at the world there, so a move could carry it through a wall or over an edge.
#[test]
fn the_use_key_never_moves_a_craft_that_stands_near_another() {
    for apart in [4.0, 3.0, 1.0, 0.0] {
        let (mut s, late) = session();
        let here = spot(&s, late);
        let (_, other) = late_and_other(&mut s, late, apart);
        let beside = spot(&s, other);
        press_use(&mut s);
        assert_eq!(s.riding(), Some(late), "{apart}");
        assert_eq!(spot(&s, late), here, "{apart} m apart");
        assert_eq!(spot(&s, other), beside, "{apart} m apart");
    }
}

/// T08-121: parked 3 m or 4 m apart, a script's mount does not move the craft either: they do not overlap.
#[test]
fn a_script_mount_leaves_craft_that_only_stand_near_each_other() {
    for apart in [4.0, 3.0, 2.0] {
        let (mut s, late) = session();
        in_the_clear(&mut s, late);
        let here = spot(&s, late);
        let (_, other) = late_and_other(&mut s, late, apart);
        let beside = spot(&s, other);
        script_mounts(&mut s, late);
        assert_eq!(spot(&s, late), here, "{apart} m apart");
        assert_eq!(spot(&s, other), beside, "{apart} m apart");
    }
}

/// T08-121: the Pyramid's case: the script puts the late player's fighter into the one born last. With the way clear it
/// goes 5 m to the left (its own left, the way the row grows).
#[test]
fn a_script_puts_a_fighter_into_another_and_it_goes_5_m_aside() {
    let (mut s, late) = session();
    in_the_clear(&mut s, late);
    let here = spot(&s, late);
    let (_, other) = late_and_other(&mut s, late, 0.0);
    script_mounts(&mut s, late);
    assert_eq!(spot(&s, late), here + Vec3::new(-5.0, 0.0, 0.0));
    assert_eq!(spot(&s, other), here, "the other stays");
    assert!(s.drive.is_some(), "and it is driven from where it is");
}

/// T08-121: a wall on the left (between, and in the place) sends it to the right.
#[test]
fn a_wall_on_its_left_sends_the_fighter_to_the_right() {
    let (mut s, late) = session();
    in_the_clear(&mut s, late);
    let here = spot(&s, late);
    late_and_other(&mut s, late, 0.0);
    walls(
        &mut s,
        &[(here + Vec3::new(-2.5, 1.0, 0.0), Vec3::new(0.2, 3.0, 4.0))],
    );
    script_mounts(&mut s, late);
    assert_eq!(spot(&s, late), here + Vec3::new(5.0, 0.0, 0.0));
    // A wall in the place itself (none between) does the same.
    let (mut s, late) = session();
    in_the_clear(&mut s, late);
    let here = spot(&s, late);
    late_and_other(&mut s, late, 0.0);
    walls(
        &mut s,
        &[(here + Vec3::new(-5.0, 1.0, 0.0), Vec3::new(1.5, 3.0, 1.5))],
    );
    script_mounts(&mut s, late);
    assert_eq!(spot(&s, late), here + Vec3::new(5.0, 0.0, 0.0));
}

/// T08-121: walls on both sides: no place is free, it stays where it is (in the other).
#[test]
fn walls_on_both_sides_leave_the_fighter_where_it_is() {
    let (mut s, late) = session();
    in_the_clear(&mut s, late);
    let here = spot(&s, late);
    late_and_other(&mut s, late, 0.0);
    walls(
        &mut s,
        &[
            (here + Vec3::new(-2.5, 1.0, 0.0), Vec3::new(0.2, 3.0, 4.0)),
            (here + Vec3::new(2.5, 1.0, 0.0), Vec3::new(0.2, 3.0, 4.0)),
        ],
    );
    script_mounts(&mut s, late);
    assert_eq!(spot(&s, late), here);
}

/// T08-121: another craft, whether anyone sits in it or not, counts: with one parked 5 m to its left the fighter goes
/// to the right.
#[test]
fn an_empty_craft_on_the_left_sends_the_fighter_to_the_right() {
    let (mut s, late) = session();
    in_the_clear(&mut s, late);
    let here = spot(&s, late);
    late_and_other(&mut s, late, 0.0);
    another_craft(&mut s, 3, here + Vec3::new(-5.0, 0.0, 0.0));
    script_mounts(&mut s, late);
    assert_eq!(spot(&s, late), here + Vec3::new(5.0, 0.0, 0.0));
}

/// T08-126: what a client's game knows of who sits in which seat of which ride, for the seats 0, 1 and 2, against
/// what the host's game says.
fn who_sits_where(s: &PlaySession) -> Vec<Option<(ss2_sim::EntityId, usize)>> {
    (0..3)
        .map(|slot| s.gameplay.ride_of(crate::entities::player_entity_id(slot)))
        .collect()
}

/// T08-126: the host's snapshot to the client of `slot`.
fn tell_slot(host: &mut PlaySession, client: &mut PlaySession, tick: u32, slot: u8) {
    use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
    let viewer = crate::coop::PlayerSlot(slot);
    apply_snapshot(client, tick, tick, &encode_snapshot(host, viewer));
}

/// T08-126: a rider who gets off and on again, or into another seat of the craft, is where the host says on every
/// screen: the host's own, a guest's own and what a guest sees of another guest and of the host.
#[test]
fn a_rider_who_gets_off_and_on_again_or_into_another_seat_is_followed_on_every_screen() {
    use crate::coop::{CoopReplica, PlayerSlot};
    let two = || RideProfile {
        seats: vec![
            seat(),
            Seat {
                name: "Back".into(),
                ..seat()
            },
        ],
        ..session_profile()
    };
    let (mut host, ride) = session_with(two());
    let (mut first, _) = session_with(two());
    let (mut second, _) = session_with(two());
    first.become_replica(PlayerSlot(1));
    second.become_replica(PlayerSlot(2));
    host.seat_player(PlayerSlot(1), "First");
    host.seat_player(PlayerSlot(2), "Second");
    let mut tick = 0;
    let mut step = |host: &mut PlaySession, first: &mut PlaySession, second: &mut PlaySession| {
        for _ in 0..3 {
            tick += 1;
            tell_slot(host, first, tick, 1);
            tell_slot(host, second, tick, 2);
        }
        let told = who_sits_where(host);
        assert_eq!(who_sits_where(first), told, "the first guest's screen");
        assert_eq!(who_sits_where(second), told, "the second guest's screen");
        told
    };
    // The host in seat 0, the first guest in seat 1.
    assert!(host.enter_ride(ride, 0));
    host.as_seat(PlayerSlot(1), |s| assert!(s.enter_ride(ride, 1)));
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!(
        (told[0], told[1], told[2]),
        (Some((ride, 0)), Some((ride, 1)), None)
    );
    // The first guest gets off and on again at once, between two snapshots, into the same seat.
    host.as_seat(PlayerSlot(1), |s| s.dismount());
    host.as_seat(PlayerSlot(1), |s| assert!(s.enter_ride(ride, 1)));
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!(told[1], Some((ride, 1)));
    // The host gets off; the first guest gets off and into the host's seat, the second one into his old one.
    host.dismount();
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!((told[0], told[1]), (None, Some((ride, 1))));
    host.as_seat(PlayerSlot(1), |s| s.dismount());
    host.as_seat(PlayerSlot(1), |s| assert!(s.enter_ride(ride, 0)));
    host.as_seat(PlayerSlot(2), |s| assert!(s.enter_ride(ride, 1)));
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!(
        (told[1], told[2]),
        (Some((ride, 0)), Some((ride, 1))),
        "another seat"
    );
    // Everybody off, then the second guest alone on again.
    for slot in [1, 2] {
        host.as_seat(PlayerSlot(slot), |s| s.dismount());
    }
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!((told[0], told[1], told[2]), (None, None, None));
    host.as_seat(PlayerSlot(2), |s| assert!(s.enter_ride(ride, 0)));
    let told = step(&mut host, &mut first, &mut second);
    assert_eq!(told[2], Some((ride, 0)));
}

/// A flat, open floor, 600 m wide.
fn wide_floor() -> ss2_physics::query::QueryWorld {
    let mut scene = LevelScene::test_room();
    scene.instances.truncate(1);
    scene.instances[0].transform.scale = Vec3::new(600.0, 0.2, 600.0);
    build_static(&scene).unwrap()
}

/// A session on a plain floor in a hover fighter that goes ahead at 20 m/s.
fn craft_at_full_speed() -> (PlaySession, ss2_sim::EntityId) {
    let (mut s, ride) = session_with(jet_craft());
    press_use(&mut s);
    s.physics = wide_floor();
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    let ahead = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..60 {
        s.update(&ahead, DT);
    }
    (s, ride)
}

/// How fast the craft goes along its own front.
fn along(s: &PlaySession) -> f32 {
    let drive = s.drive.as_ref().unwrap();
    drive
        .body
        .velocity
        .dot(ss2_core::math::Quat::from_rotation_y(drive.yaw) * Vec3::NEG_Z)
}

/// T09-895: with a rider at the controls the front motor brakes a hovercraft as hard as it speeds
/// it up (30 m/s2), not at the file's deceleration (15): from 20 m/s it is still after 20^2 / 60,
/// some 6.7 m, where it took 13.
#[test]
fn a_ridden_hovercraft_brakes_as_hard_as_it_speeds_up() {
    let (mut s, _) = craft_at_full_speed();
    assert!((along(&s) - 20.0).abs() < 0.1, "{}", along(&s));
    let from = s.drive.as_ref().unwrap().body.position;
    let mut ticks = 0;
    while along(&s) > 0.01 && ticks < 300 {
        s.update(&PlayInput::default(), DT);
        ticks += 1;
    }
    let way = (s.drive.as_ref().unwrap().body.position - from).length();
    assert!((way - 20.0 * 20.0 / 60.0).abs() < 0.8, "{way} m");
    assert!(
        (ticks as f32 * DT - 20.0 / 30.0).abs() < 0.1,
        "{ticks} ticks"
    );
}

/// T09-895: the key the other way brakes no harder and no softer, and the craft then backs away
/// at the same rate up to its speed backward (12 m/s).
#[test]
fn a_reversed_key_turns_a_hovercraft_round_at_the_same_rate() {
    let (mut s, _) = craft_at_full_speed();
    let back = PlayInput {
        movement: Vec3::NEG_Z,
        ..PlayInput::default()
    };
    let half = (0.5 / DT).round() as usize;
    for _ in 0..half {
        s.update(&back, DT);
    }
    let after = 20.0 - 30.0 * half as f32 * DT;
    assert!((along(&s) - after).abs() < 0.1, "{} {after}", along(&s));
    for _ in 0..60 {
        s.update(&back, DT);
    }
    assert!((along(&s) + 12.0).abs() < 0.1, "{}", along(&s));
}

/// T09-895: the keys are turned by the view, not by the hull that still follows it: with the view
/// a quarter to the right the forward key pushes a craft at rest to that side at once.
#[test]
fn a_hovercraft_goes_where_the_player_looks_while_it_turns() {
    let (mut s, _) = session_with(jet_craft());
    press_use(&mut s);
    s.physics = wide_floor();
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    s.look_at(s.camera().position + Vec3::X * 10.0);
    let ahead = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    s.update(&ahead, DT);
    let drive = s.drive.as_ref().unwrap();
    assert!(
        crate::facing::wrap(drive.yaw).abs() < 0.3,
        "the hull has hardly turned: {}",
        drive.yaw
    );
    let velocity = drive.body.velocity;
    // One tick of the side motor (50 m/s2); the front motor adds its own for what the hull has already turned.
    assert!(
        (velocity.x - 50.0 * DT).abs() < 0.1 && velocity.x > velocity.z.abs(),
        "it goes to the look: {velocity}"
    );
}

#[path = "play_ride_sound_tests.rs"]
mod sound;

#[path = "play_ride_boarding_tests.rs"]
mod boarding;

/// T08-167: a guest and his host on a line that takes `delay` ticks each way, the guest in the ride of `profile`.
struct Line {
    host: PlaySession,
    guest: PlaySession,
    ride: ss2_sim::EntityId,
    own: ss2_sim::EntityId,
    delay: usize,
    up: std::collections::VecDeque<(u32, crate::coop::NetInput)>,
    down: std::collections::VecDeque<(u32, u32, Vec<u8>)>,
    tick: u32,
    host_tick: u32,
}

impl Line {
    fn new(profile: RideProfile, delay: usize) -> Self {
        use crate::coop::{CoopReplica, PlayerSlot};
        let (mut host, ride) = session_with(profile.clone());
        let (mut guest, own) = session_with(profile);
        guest.become_replica(PlayerSlot(1));
        host.seat_player(PlayerSlot(1), "Second");
        host.as_seat(PlayerSlot(1), |s| assert!(s.enter_ride(ride, 0)));
        Self {
            host,
            guest,
            ride,
            own,
            delay,
            up: Default::default(),
            down: Default::default(),
            tick: 0,
            host_tick: 100,
        }
    }

    /// One tick of both; where the ride is on the guest's screen after it.
    fn step(&mut self, input: crate::coop::NetInput) -> Vec3 {
        use crate::coop::{CoopHost, CoopReplica, PlayerSlot};
        use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
        let seat = PlayerSlot(1);
        if self.down.len() > self.delay
            && let Some((tick, acked, bytes)) = self.down.pop_front()
        {
            apply_snapshot(&mut self.guest, tick, acked, &bytes);
        }
        self.tick += 1;
        self.guest.predict(self.tick, &input, DT);
        self.up.push_back((self.tick, input));
        self.host_tick += 1;
        let mut acked = 0;
        if self.up.len() > self.delay
            && let Some((tick, input)) = self.up.pop_front()
        {
            self.host.step(&[(seat, input)], DT);
            acked = tick;
        }
        self.down
            .push_back((self.host_tick, acked, encode_snapshot(&self.host, seat)));
        self.guest_ride()
    }

    fn guest_ride(&self) -> Vec3 {
        self.guest.gameplay.puppet(self.own).unwrap().position
    }

    fn host_ride(&self) -> Vec3 {
        self.host.gameplay.puppet(self.ride).unwrap().position
    }
}

fn held_keys(movement: [i8; 3], yaw: f32) -> crate::coop::NetInput {
    crate::coop::NetInput {
        movement,
        yaw,
        ..Default::default()
    }
}

/// T08-167: the guest's vehicle goes with his keys and not a round trip after them, and it goes where the host's goes.
#[test]
fn a_guest_s_ride_answers_his_keys_at_once_and_goes_where_the_host_s_goes() {
    for (name, profile) in [
        ("hovercraft", session_profile()),
        ("banking", banking_craft()),
        ("jets", jet_craft()),
        ("aircraft", aircraft(None)),
        ("turret", gun_turret()),
        ("ball", rolling_ball()),
        ("dinosaur", dinosaur()),
    ] {
        let mut line = Line::new(profile, 6);
        for _ in 0..30 {
            line.step(held_keys([0; 3], 0.0));
        }
        assert_eq!(line.guest.own_ride(), Some(line.own), "{name}");
        let from = line.guest_ride();
        let corrected = line.guest.prediction_stats().corrections;
        // Away from the wall ahead: back, to and fro, with a turn of the look.
        let mut guest = Vec::new();
        let mut host = Vec::new();
        for t in 0..90_u32 {
            let keys = if t < 40 { [0, 0, -127] } else { [90, 0, 60] };
            guest.push(line.step(held_keys(keys, t as f32 * 0.01)));
            host.push(line.host_ride());
            if t == 3 && name != "turret" {
                assert!(from.distance(guest[3]) > 0.01, "{name}: he is under way");
                assert!(from.distance(host[3]) < 0.02, "{name}: the host is not");
            }
        }
        // The same way, a trip apart.
        for (t, at) in host.iter().enumerate().skip(6) {
            let off = at.distance(guest[t - 6]);
            assert!(off < 0.06, "{name}: {off} m apart at {t}");
        }
        let stats = line.guest.prediction_stats();
        assert_eq!(stats.corrections, corrected, "{name}: {stats:?}");
    }
}

/// A rolling ball: its seat turns to the way the keys send it.
fn rolling_ball() -> RideProfile {
    let mut profile = session_profile();
    if let RideKind::Ground(mobility) = &mut profile.kind {
        mobility.jump = 20.0;
        mobility.seat_follows_keys = true;
        mobility.ball_jump = Some(crate::hover::BallJump {
            jump: (10.0, 20.0),
            slope_cos: 60f32.to_radians().cos(),
        });
    }
    profile
}

/// A ridden walker: it turns to where the keys send it.
fn dinosaur() -> RideProfile {
    let mut profile = session_profile();
    if let RideKind::Ground(mobility) = &mut profile.kind {
        mobility.side = 0.0;
        mobility.turns_to_walk = true;
        mobility.accel = 200.0;
        mobility.decel = 200.0;
    }
    profile
}

/// T08-167: what the guest cannot know (here a shove by the host's world) puts his ride right without a jump on his screen.
#[test]
fn a_ride_the_host_shoved_slides_to_its_place_on_the_guest_s_screen() {
    let mut line = Line::new(session_profile(), 6);
    for _ in 0..40 {
        line.step(held_keys([0; 3], 0.0));
    }
    line.host.as_seat(crate::coop::PlayerSlot(1), |s| {
        s.drive.as_mut().unwrap().body.position.x += 0.8;
    });
    let mut last = line.guest_ride();
    let mut most = 0.0_f32;
    for _ in 0..90 {
        let now = line.step(held_keys([0; 3], 0.0));
        most = most.max(now.distance(last));
        last = now;
    }
    assert!(most < 0.25, "it does not jump: {most}");
    assert!(last.distance(line.host_ride()) < 0.05);
    assert!(line.guest.prediction_stats().corrections > 0);
}

/// T08-167: a guest is not told how high a script lets an aircraft climb; he learns it and does not go on rising.
#[test]
fn a_guest_learns_how_high_his_aircraft_climbs() {
    let mut line = Line::new(aircraft(None), 6);
    let at = line.host_ride();
    let ride = line.ride;
    (line.host.gameplay.puppet_mut(ride).unwrap().script).max_altitude = Some(at.y + 0.6);
    for _ in 0..20 {
        line.step(held_keys([0; 3], 0.0));
    }
    let mut worst = 0.0_f32;
    for t in 0..120 {
        let guest = line.step(held_keys([0, 127, 0], 0.0));
        if t > 60 {
            worst = worst.max((guest.y - line.host_ride().y).abs());
        }
    }
    assert!(worst < 0.3, "{worst}");
}

/// T08-167: a ride whose player got off on the host is left on the guest's screen too, and he walks.
#[test]
fn a_guest_who_got_off_walks_again() {
    let mut line = Line::new(session_profile(), 4);
    for _ in 0..30 {
        line.step(held_keys([0, 0, -127], 0.0));
    }
    line.host
        .as_seat(crate::coop::PlayerSlot(1), |s| s.dismount());
    for _ in 0..12 {
        line.step(held_keys([0; 3], 0.0));
    }
    assert_eq!(line.guest.riding(), None);
    assert_eq!(line.guest.own_ride(), None);
    let from = line.guest.feet();
    for _ in 0..30 {
        line.step(held_keys([0, 0, 127], 0.0));
    }
    assert!(line.guest.feet().distance(from) > 0.3);
}

/// T09-932: what a player carries comes with him when he is moved at once, and is let go of when a script seats him.
#[test]
fn what_is_carried_follows_a_teleport_and_not_into_a_ride() {
    let (mut s, ride) = session();
    let ahead = s.feet() + Vec3::new(1.5, 1.5, 0.0);
    let id = s
        .gameplay
        .test_add_box_prop(100, ahead, Vec3::splat(0.2), 10.0);
    let slot = s.active_slot();
    s.gameplay.set_carrier_slot(slot);
    assert!(s.gameplay.take_prop(id));
    let at = |s: &PlaySession| s.gameplay.prop(id).unwrap().position;
    let (before, held) = (s.feet(), at(&s));
    s.teleport(before + Vec3::new(0.0, 0.0, 40.0));
    assert!((at(&s) - held).distance(s.feet() - before) < 1e-3);
    assert_eq!(s.gameplay.carried_by(slot), Some(id));

    assert!(s.gameplay.board(s.me(), ride, 0));
    s.update(&PlayInput::default(), DT);
    assert!(s.drive.is_some());
    assert_eq!(s.gameplay.carried_by(slot), None, "he has let go");
}
