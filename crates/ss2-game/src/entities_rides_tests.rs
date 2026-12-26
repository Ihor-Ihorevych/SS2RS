use ss2_core::math::Vec3;
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::entities::player_entity_id;
use crate::rides::{RideCamera, RideKind, Seat};

const RIDE: &str = "Content/Test/Ride.ep";
const DT: f32 = 0.05;

fn profile(flags: u32) -> RideProfile {
    RideProfile {
        seats: vec![Seat {
            name: "Seat".into(),
            flags,
            at: Vec3::Y,
            enter: Some(Vec3::new(-2.0, 0.0, 0.0)),
            ..Seat::default()
        }],
        kind: RideKind::Other,
        camera: RideCamera::named(""),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

fn ride_record(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, -3.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(500))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(500))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    )
}

fn world_with(flags: u32, record: Record) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_ride_profile(RIDE, profile(flags));
    let report = world.spawn_records(&[record]);
    world.set_event_log(true);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    (world, report.entities[0].1.expect("spawned"))
}

#[test]
fn a_boarded_ride_says_so_once_and_is_no_longer_in_the_way() {
    let (mut world, ride) = world_with(0, ride_record(1));
    let player = player_entity_id(0);
    let physics = QueryWorld::new();
    assert_eq!(world.colliders().len(), 1);
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), Some((ride, 0)));
    assert!(world.board(player, ride, 0));
    assert!(!world.board(player, ride, 0), "already riding");
    world.think_rides(&physics, DT);
    world.think_rides(&physics, DT);
    let counts = world.named_event_counts();
    for name in ["StartedRiding", "NewRider", "AllRidersSittingInRide"] {
        assert_eq!(counts.get(name), Some(&1), "{name}");
    }
    assert!(world.colliders().is_empty());
    assert!(world.damage_targets_mut().is_empty());
    assert_eq!(world.rider_on_seat(ride, "Seat"), Some(player));

    let at = world.leave_ride(player).expect("it was riding");
    assert!((at - Vec3::new(-2.0, 0.0, -3.0)).length() < 1e-4, "{at}");
    assert_eq!(world.named_event_counts().get("RiderLost"), Some(&1));
    assert_eq!(world.colliders().len(), 1);
}

#[test]
fn a_seat_closed_to_players_is_not_offered() {
    let (world, ride) = world_with(SEAT_NO_PLAYER, ride_record(1));
    assert_eq!(world.open_seat(ride), None);
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), None);
}

#[test]
fn a_puppet_placed_with_a_rider_gets_it_and_a_script_throws_it_off() {
    let mut world = GameplayWorld::new();
    world.set_ride_profile(RIDE, profile(0));
    let list = Record::new(7, "CCharacterMounts").member(
        "CCharacterMounts",
        "cm_acmMounts",
        RecordValue::List(vec![RecordValue::Ref(Some(8))]),
    );
    let mount = Record::new(8, "CCharacterMount").member(
        "CCharacterMount",
        "cm_pppPuppetParams",
        RecordValue::File("Content/Test/NPCs/Rider.ep".into()),
    );
    world.set_mount_objects(&[(7, list), (8, mount)].into_iter().collect());
    let record = ride_record(1).member(
        "SPuppetEntity",
        "en_hcpInstanceMounts",
        RecordValue::Ref(Some(7)),
    );
    let ride = world.spawn_records(&[record]).entities[0].1.unwrap();
    world.set_event_log(true);
    // T03-109: it is a kind of the level before it is made, so its files are read while the level loads.
    let rider = "Content/Test/NPCs/Rider.ep";
    assert!(
        world
            .puppet_kinds()
            .iter()
            .any(|(params, _)| params == rider)
    );
    world.think_rides(&QueryWorld::new(), DT);
    let rider = world.rider_on_seat(ride, "Seat").expect("mounted");
    assert_eq!(world.ride_of(rider), Some((ride, 0)));
    assert_eq!(world.open_seat(ride), None, "taken");
    assert_eq!(
        world.named_event_counts().get("AllRidersSittingInRide"),
        Some(&1)
    );
    assert_eq!(
        world.ride_call(
            &MacroValue::Entity(ride),
            "GetRiderOnSeat",
            &[MacroValue::Str("Seat".into())]
        ),
        Some(MacroValue::Entity(rider))
    );
    assert!(
        world
            .ride_action(&[ride], "ExitAllRidersFromRide", &[])
            .is_some()
    );
    assert_eq!(world.open_seat(ride), Some(0));
}

/// T09-872: a craft made with its pilot on the seat. An enemy pilot is hurt by the player's shots like any enemy, and once he is killed the
/// seat is the player's; a friendly one takes nothing from the player and keeps the seat.
#[test]
fn the_seat_of_a_killed_enemy_pilot_is_open_to_the_player_and_a_friend_keeps_his() {
    use crate::projectile::{DamageHit, DamageTarget, DamageType};
    for (folder, dies) in [("Enemies", true), ("NPCs", false)] {
        let mut world = GameplayWorld::new();
        world.set_ride_profile(RIDE, profile(0));
        let list = Record::new(7, "CCharacterMounts").member(
            "CCharacterMounts",
            "cm_acmMounts",
            RecordValue::List(vec![RecordValue::Ref(Some(8))]),
        );
        let mount = Record::new(8, "CCharacterMount").member(
            "CCharacterMount",
            "cm_pppPuppetParams",
            RecordValue::File(format!("Content/Test/{folder}/Rider.ep")),
        );
        world.set_mount_objects(&[(7, list), (8, mount)].into_iter().collect());
        let record = ride_record(1).member(
            "SPuppetEntity",
            "en_hcpInstanceMounts",
            RecordValue::Ref(Some(7)),
        );
        let ride = world.spawn_records(&[record]).entities[0].1.unwrap();
        world.think_rides(&QueryWorld::new(), DT);
        let pilot = world.rider_on_seat(ride, "Seat").expect("mounted");
        assert_eq!(world.open_seat(ride), None, "the pilot sits");
        let target = world
            .puppet(pilot)
            .map(DamageTarget::target_id)
            .expect("a puppet");
        let mut met = 0;
        for body in world.damage_targets_mut() {
            if body.target_id() == target {
                met += 1;
                let point = body.position();
                body.receive_damage(DamageHit {
                    impulse: None,
                    amount: 1000.0,
                    damage_type: DamageType::Piercing,
                    dealer: crate::play::PLAYER_TARGET,
                    direction: Vec3::NEG_Z,
                    point,
                });
            }
        }
        assert_eq!(met, 1, "a rider is a target of its own");
        world.think_rides(&QueryWorld::new(), DT);
        world.sync_deaths();
        assert_eq!(world.puppet(pilot).is_none(), dies, "{folder}");
        assert_eq!(world.open_seat(ride), dies.then_some(0), "{folder}");
    }
}

fn walker_record(id: u32, at: [f32; 3]) -> Record {
    let mut record = ride_record(id);
    record.placement = Some(Transform::from_translation(at));
    record.member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File("Content/Test/NPCs/Walker.ep".into()),
    )
}

#[test]
fn a_ride_a_script_disabled_is_not_offered_until_enabled() {
    let (mut world, ride) = world_with(0, ride_record(1));
    assert!(world.open_seat(ride).is_some());
    world.action_for_test(MacroValue::Entity(ride), "DisableUsage", &[]);
    assert_eq!(world.open_seat(ride), None);
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), None);
    world.action_for_test(MacroValue::Entity(ride), "EnableUsage", &[]);
    assert_eq!(world.open_seat(ride), Some(0));
}

#[test]
fn a_character_told_to_enter_a_ride_walks_to_it_first() {
    let (mut world, ride) = world_with(0, ride_record(1));
    let rider = world
        .spawn_records(&[walker_record(2, [20.0, 0.0, -3.0])])
        .entities[0]
        .1
        .expect("spawned");
    let physics = QueryWorld::new();
    world.ride_action(
        &[rider],
        "EnterRide",
        &[MacroValue::Entity(ride), MacroValue::Str("Seat".into())],
    );
    assert_eq!(world.ride_of(rider), None, "not at once");
    world.think_rides(&physics, DT);
    let moved = world.puppet(rider).expect("puppet").position;
    assert!(moved.x < 20.0 && moved.x > 19.0, "{moved}");
    assert_eq!(world.ride_of(rider), None);
    for _ in 0..400 {
        world.think_rides(&physics, DT);
    }
    assert_eq!(world.ride_of(rider), Some((ride, 0)), "sat down on arrival");
}

#[test]
fn a_walk_to_a_ride_that_dies_ends_without_a_seat() {
    let (mut world, ride) = world_with(0, ride_record(1));
    let rider = world
        .spawn_records(&[walker_record(2, [20.0, 0.0, -3.0])])
        .entities[0]
        .1
        .expect("spawned");
    let physics = QueryWorld::new();
    world.ride_action(&[rider], "EnterRide", &[MacroValue::Entity(ride)]);
    world.puppet_mut(ride).unwrap().alive = false;
    world.think_rides(&physics, DT);
    world.think_rides(&physics, DT);
    assert_eq!(world.ride_of(rider), None);
    assert!(!world.puppet(rider).unwrap().fixed_mount);
}

fn kill_ride(world: &mut GameplayWorld, ride: EntityId) {
    world.puppet_mut(ride).unwrap().alive = false;
    world.think_rides(&QueryWorld::new(), DT);
}

#[test]
fn a_rider_dies_with_its_ride_by_the_seat_flag_and_falls_out_otherwise() {
    for (flags, dies) in [(SEAT_RIDER_DIES, true), (0, false)] {
        let (mut world, ride) = world_with(flags, ride_record(1));
        let rider = world
            .spawn_records(&[walker_record(2, [0.0, 0.0, -3.0])])
            .entities[0]
            .1
            .expect("spawned");
        assert!(world.board(rider, ride, 0));
        kill_ride(&mut world, ride);
        assert_eq!(world.ride_of(rider), None);
        assert_eq!(world.puppet(rider).is_some(), !dies, "flags {flags}");
    }
}

#[test]
fn a_seat_that_shields_non_players_makes_its_rider_invulnerable_while_seated() {
    let (mut world, ride) = world_with(SEAT_NON_PLAYER_INVULNERABLE, ride_record(1));
    let rider = world
        .spawn_records(&[walker_record(2, [0.0, 0.0, -3.0])])
        .entities[0]
        .1
        .expect("spawned");
    assert!(world.board(rider, ride, 0));
    assert!(world.puppet(rider).unwrap().invulnerable);
    world.leave_ride(rider);
    assert!(!world.puppet(rider).unwrap().invulnerable);
}

/// T09-771: a character whose seat was taken while it walked, or that was told to leave on the
/// way, is not left standing for good.
#[test]
fn a_walk_that_ends_without_a_seat_lets_the_character_go_again() {
    let (mut world, ride) = world_with(0, ride_record(1));
    let ids: Vec<EntityId> = world
        .spawn_records(&[
            walker_record(2, [20.0, 0.0, -3.0]),
            walker_record(3, [30.0, 0.0, -3.0]),
        ])
        .entities
        .iter()
        .map(|e| e.1.expect("spawned"))
        .collect();
    let physics = QueryWorld::new();
    world.ride_action(&ids, "EnterRide", &[MacroValue::Entity(ride)]);
    for _ in 0..500 {
        world.think_rides(&physics, DT);
    }
    assert_eq!(world.ride_of(ids[0]), Some((ride, 0)));
    assert_eq!(world.ride_of(ids[1]), None);
    assert!(!world.puppet(ids[1]).unwrap().fixed_mount, "free to move");

    world.leave_ride(ids[0]);
    world.ride_action(&ids[1..], "EnterRide", &[MacroValue::Entity(ride)]);
    world.think_rides(&physics, DT);
    world.leave_ride(ids[1]);
    assert!(!world.puppet(ids[1]).unwrap().fixed_mount, "called back");
    for _ in 0..500 {
        world.think_rides(&physics, DT);
    }
    assert_eq!(world.ride_of(ids[1]), None);
}

/// T09-321 (`CRepairItemEntity`): the item asks for the player's ride, mends that and not the player, and stays where
/// it is for a walker and for a whole ride.
#[test]
fn a_repair_item_mends_what_the_player_rides() {
    use crate::items::PlayerPickups;
    use crate::player_hull::PlayerHull;

    let (mut world, ride) = world_with(0, ride_record(1));
    let item = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(2, "CRepairItemEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member(
        "CRepairItemEntity",
        "en_slRepairAmount",
        RecordValue::Int(250),
    );
    world.spawn_records(&[item]);
    assert_eq!(world.item_count(), 1);
    let player = player_entity_id(0);
    let mut vitals = crate::player::PlayerVitals::spawn(50.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut take = |world: &mut GameplayWorld| {
        world
            .collect_pickups(
                &PlayerHull::standing(Vec3::ZERO),
                &mut vitals,
                &mut pickups,
                None,
            )
            .len()
    };
    assert_eq!(take(&mut world), 0, "on foot");
    assert!(world.board(player, ride, 0));
    assert_eq!(take(&mut world), 0, "the ride is whole");
    world.puppets.get_mut(&ride).expect("a ride").health = 100.0;
    assert_eq!(take(&mut world), 1);
    assert_eq!(world.puppets[&ride].health, 350.0);
    assert_eq!(world.item_count(), 0);
    assert_eq!((vitals.health(), pickups.score()), (50.0, 250));
}

/// T09-245: a seat on the gun's part tilts with the gun about its pivot; one that is not, or a
/// level gun, stays where the model has it.
#[test]
fn a_seat_on_the_gun_tilts_with_it() {
    use ss2_core::math::Vec3;
    let (mut world, ride) = world_with(0, ride_record(1));
    let mut turret = profile(0);
    turret.gun_pivot = Some(Vec3::new(0.0, 1.0, 0.0));
    turret.seats[0].at = Vec3::new(0.0, 1.0, 1.0);
    turret.seats[0].on_gun = true;
    world.set_ride_profile(RIDE, turret.clone());
    let level = world.seat_point(ride, 0).unwrap();
    // Not a turret the world knows: no tilt yet.
    assert!((level - world.ride_point(ride, Vec3::new(0.0, 1.0, 1.0)).unwrap()).length() < 1e-4);
    // A turret (`gun_pitch` shows only what has a turret's turn rate).
    world.puppet_mut(ride).unwrap().turn_rate = Some(1.0);
    world.set_ride_gun_pitch(ride, 20f32.to_radians());
    let tilted = world.seat_point(ride, 0).unwrap();
    // Tilted up about the pivot at (0, 1, 0): the seat one metre behind it (toward +Z) comes
    // down, as a rear end of a gun does that is raised in front.
    assert!(
        tilted.y < level.y - 0.2 && tilted.z < level.z - 0.01,
        "{level} {tilted}"
    );
    turret.seats[0].on_gun = false;
    world.set_ride_profile(RIDE, turret);
    assert!((world.seat_point(ride, 0).unwrap() - level).length() < 1e-4);
}

/// T08-116: a ride's rider is made by the host's think; a replica runs none, so it makes the
/// rider itself when the host reports it, seats it as the host has it, and does not make it twice.
#[test]
fn a_replica_makes_the_rider_the_host_reports() {
    let rider_file = "Content/Test/NPCs/Rider.ep";
    let setup = |world: &mut GameplayWorld| {
        world.set_ride_profile(RIDE, profile(0));
        let list = Record::new(7, "CCharacterMounts").member(
            "CCharacterMounts",
            "cm_acmMounts",
            RecordValue::List(vec![RecordValue::Ref(Some(8))]),
        );
        let mount = Record::new(8, "CCharacterMount").member(
            "CCharacterMount",
            "cm_pppPuppetParams",
            RecordValue::File(rider_file.into()),
        );
        world.set_mount_objects(&[(7, list), (8, mount)].into_iter().collect());
        let record = ride_record(1).member(
            "SPuppetEntity",
            "en_hcpInstanceMounts",
            RecordValue::Ref(Some(7)),
        );
        world.spawn_records(&[record]).entities[0].1.unwrap()
    };
    let mut host = GameplayWorld::new();
    let ride = setup(&mut host);
    host.think_rides(&QueryWorld::new(), DT);
    let rider = host
        .rider_on_seat(ride, "Seat")
        .expect("the host mounts it");
    let told = host.replica_capture();
    let sent = told.puppets.iter().find(|p| p.id == rider).expect("sent");
    assert_eq!(sent.spawner, ride, "a rider says which ride it sits in");

    let mut client = GameplayWorld::new();
    client.set_replica_mode(true);
    let client_ride = setup(&mut client);
    assert_eq!(client_ride, ride, "the level numbers the ride the same");
    assert_eq!(client.replica_apply(&told), 0, "everything is placed");
    let local = client.replica_local_id(rider.to_u64());
    assert!(client.puppet(local).is_some(), "the rider is there");
    assert_ne!(local, ride);
    assert_eq!(
        client.ride_of(local),
        Some((ride, 0)),
        "and sits in the ride"
    );
    let count = client.puppet_count();
    assert_eq!(client.replica_apply(&told), 0);
    assert_eq!(client.puppet_count(), count, "told again, made once");
    assert_eq!(client.replica_local_id(rider.to_u64()), local);
}

/// T08-116: a rider whose seat does not take it along falls off when its ride dies and fights on, on foot. A guest
/// who saw it seated has it off the ride, and one who joins after that has it too: for a ride the level placed and for
/// one a spawner made.
#[test]
fn a_replica_has_the_rider_that_fell_off_its_ride() {
    const RIDER: &str = "Content/Test/NPCs/Rider.ep";
    let record = |id: u32| {
        ride_record(id).member(
            "SPuppetEntity",
            "en_hcpInstanceMounts",
            RecordValue::Ref(Some(7)),
        )
    };
    let spawner = Record {
        placement: Some(Transform::from_translation([5.0, 0.0, 0.0])),
        ..Record::new(100, "SSpawnerEntity")
    }
    .member("CEntity", "1", RecordValue::Int(100))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(1))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(200)));
    let setup = |world: &mut GameplayWorld, spawned: bool| {
        world.set_ride_profile(RIDE, profile(0));
        let list = Record::new(7, "CCharacterMounts").member(
            "CCharacterMounts",
            "cm_acmMounts",
            RecordValue::List(vec![RecordValue::Ref(Some(8))]),
        );
        let mount = Record::new(8, "CCharacterMount").member(
            "CCharacterMount",
            "cm_pppPuppetParams",
            RecordValue::File(RIDER.into()),
        );
        world.set_mount_objects(&[(7, list), (8, mount)].into_iter().collect());
        let records = if spawned {
            vec![spawner.clone(), record(200)]
        } else {
            vec![record(1)]
        };
        world.spawn_records(&records).entities[0].1.unwrap()
    };
    for spawned in [false, true] {
        let mut host = GameplayWorld::new();
        let first = setup(&mut host, spawned);
        let ride = if spawned {
            host.trigger_spawner_spawn_one(first)
                .expect("the spawner makes the ride")
        } else {
            first
        };
        host.think_rides(&QueryWorld::new(), DT);
        let rider = host.rider_on_seat(ride, "Seat").expect("mounted");
        let mut guest = GameplayWorld::new();
        guest.set_replica_mode(true);
        setup(&mut guest, spawned);
        assert_eq!(guest.replica_apply(&host.replica_capture()), 0);
        let seated = guest.replica_local_id(rider.to_u64());
        assert!(guest.ride_of(seated).is_some(), "spawned {spawned}");

        kill_ride(&mut host, ride);
        let _ = host.sync_deaths();
        assert!(host.puppet(rider).is_some() && host.puppet(ride).is_none());
        assert_eq!(host.ride_of(rider), None);
        let told = host.replica_capture();
        let sent = told.puppets.iter().find(|p| p.id == rider).expect("sent");
        assert_eq!(sent.spawner, first, "spawned {spawned}");

        assert_eq!(guest.replica_apply(&told), 0);
        assert_eq!(guest.replica_local_id(rider.to_u64()), seated);
        assert!(guest.puppet(seated).is_some());
        assert_eq!(guest.ride_of(seated), None, "off it, spawned {spawned}");

        let mut late = GameplayWorld::new();
        late.set_replica_mode(true);
        setup(&mut late, spawned);
        for _ in 0..2 {
            assert_eq!(late.replica_apply(&told), 0, "spawned {spawned}");
            let local = late.replica_local_id(rider.to_u64());
            let there = late.puppet(local).expect("the late one has it");
            assert_eq!(there.params_path.as_deref(), Some(RIDER));
            assert_eq!(late.ride_of(local), None, "spawned {spawned}");
            assert_eq!(late.puppet_count(), told.puppets.len(), "nobody twice");
        }
    }
}

/// T08-119: four players and a craft of two seats. Two sit down, the third and the fourth are offered none and stay on foot
/// (nothing is taken from the two who ride, and nobody boards a seat that is taken), and when one gets out the next one
/// takes his seat.
#[test]
fn four_players_and_two_seats_two_ride_and_the_others_wait_for_a_seat() {
    let mut world = GameplayWorld::new();
    let mut two = profile(0);
    two.seats.push(Seat {
        name: "Seat2".into(),
        at: Vec3::Y,
        enter: Some(Vec3::new(2.0, 0.0, 0.0)),
        ..Seat::default()
    });
    world.set_ride_profile(RIDE, two);
    let ride = world.spawn_records(&[ride_record(1)]).entities[0]
        .1
        .expect("spawned");
    world.set_event_log(true);
    let players: Vec<EntityId> = (0..4u32)
        .map(|n| {
            world.sync_player(n, Vec3::ZERO, true, 100.0);
            player_entity_id(n)
        })
        .collect();
    let physics = QueryWorld::new();
    for player in &players[..2] {
        let (found, seat) = world
            .ride_to_board(Vec3::Y, Vec3::NEG_Z)
            .expect("a seat is free");
        assert_eq!(found, ride);
        assert!(world.board(*player, found, seat));
    }
    assert_eq!(
        world.ride_to_board(Vec3::Y, Vec3::NEG_Z),
        None,
        "no third seat"
    );
    for seat in 0..2 {
        assert!(!world.board(players[2], ride, seat), "seat {seat} is taken");
        assert!(!world.board(players[3], ride, seat), "seat {seat} is taken");
    }
    world.think_rides(&physics, DT);
    world.think_rides(&physics, DT);
    assert_eq!(
        world.named_event_counts().get("AllRidersSittingInRide"),
        Some(&1)
    );
    assert_eq!(world.riders_of(ride).len(), 2);
    assert!(world.ride_of(players[2]).is_none() && world.ride_of(players[3]).is_none());
    // The first gets out; the third takes his seat, the fourth still has none.
    world.leave_ride(players[0]).expect("he was riding");
    let (found, seat) = world
        .ride_to_board(Vec3::Y, Vec3::NEG_Z)
        .expect("one is free");
    assert!(world.board(players[2], found, seat));
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), None);
    assert_eq!(world.riders_of(ride).len(), 2);
}

/// T08-121: a craft is crowded only where another vehicle really overlaps it (1.5 m), whoever sits in it; a gun on its
/// post never is; and the mark a script's mount leaves is taken once, and runs out.
#[test]
fn a_craft_is_crowded_only_by_a_vehicle_that_overlaps_it() {
    use crate::macros::MacroValue;
    use crate::rides::Mobility;
    let mut world = GameplayWorld::new();
    let mut craft = profile(0);
    craft.kind = RideKind::Ground(Mobility {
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
    });
    world.set_ride_profile(RIDE, craft);
    let rides: Vec<EntityId> = (1..=2u32)
        .map(|id| {
            world.spawn_records(&[ride_record(id)]).entities[0]
                .1
                .expect("spawned")
        })
        .collect();
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    world.place_upright(rides[0], Vec3::new(10.0, 0.0, -3.0), None);
    for (apart, crowded) in [(4.0, false), (1.6, false), (1.4, true), (0.0, true)] {
        world.place_upright(rides[1], Vec3::new(10.0 + apart, 0.0, -3.0), None);
        assert_eq!(
            world.crowded_by_other_craft(rides[0]).is_some(),
            crowded,
            "{apart} m apart, nobody in either"
        );
    }
    // A gun on its post is where the level put it.
    world.set_ride_profile(RIDE, profile(0));
    assert!(world.crowded_by_other_craft(rides[0]).is_none());
    // Only a script's mount of a player leaves the mark, once.
    let player = player_entity_id(0);
    assert!(!world.take_fresh_mount(rides[0]));
    assert!(world.board(player, rides[0], 0));
    assert!(!world.take_fresh_mount(rides[0]), "the use key leaves none");
    world.leave_ride(player);
    let outcome = world.ride_action(&[player], "macMountRide", &[MacroValue::Entity(rides[0])]);
    assert!(outcome.is_some());
    assert!(world.take_fresh_mount(rides[0]));
    assert!(!world.take_fresh_mount(rides[0]), "taken once");
    world.leave_ride(player);
    world.ride_action(&[player], "macMountRide", &[MacroValue::Entity(rides[0])]);
    let physics = QueryWorld::new();
    for _ in 0..50 {
        world.think_rides(&physics, DT);
    }
    assert!(!world.take_fresh_mount(rides[0]), "it runs out in 2 s");
}
