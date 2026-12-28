use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamMember, ParamObject, ParamValue};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::entities::rides_glue::rolled;
use crate::hull::Hull;
use crate::puppet_body::{Kick, PuppetBody};

/// The rolling ball's kick (`RollingBall_Player.ep`).
fn ball_kick() -> Kick {
    Kick {
        damage: 700.0,
        min_damage: 700.0,
        env_multiplier: 2.0,
        period: 0.1,
        period_non_puppets: 0.1,
        impulse: 2000.0,
        launch_pitch: 15.0,
        launch_heading: 20.0,
        trampling: true,
        kick_all: false,
        explodes: false,
        kicked_multiplier: 1.0,
        min_speed_ratio: 0.01,
        max_speed_ratio: 1.0,
    }
}

/// Its sphere: 2.88 across, its origin in its middle.
const BALL: Hull = Hull {
    radius: 1.44,
    bottom: -1.44,
    top: 1.44,
    reach: 1.44,
};

/// The ball's top speed (`rbpp_fMaxLinearVelocity`).
const TOP: f32 = 15.0;

fn record(id: u32, class: &str, at: Vec3, health: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, class)
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
}

/// The ball standing at the origin (its middle 1.44 m up) and an evil walker with `health` 2 m
/// ahead of it along -Z: touching.
fn ball_and_foe(health: i64) -> (GameplayWorld, EntityId, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        record(1, "SRollingBallCharacterEntity", Vec3::Y * 1.44, 500),
        record(
            2,
            "SLeggedCharacterEntity",
            Vec3::new(0.0, 0.0, -1.9),
            health,
        ),
    ]);
    let ball = report.entities[0].1.unwrap();
    let foe = report.entities[1].1.unwrap();
    let puppet = world.puppets.get_mut(&ball).unwrap();
    puppet.hull = BALL;
    puppet.body = Some(PuppetBody {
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
        kick: Some(ball_kick()),
    });
    world.puppets.get_mut(&foe).unwrap().alignment = Alignment::Evil;
    (world, ball, foe)
}

fn roll_at(world: &mut GameplayWorld, ball: EntityId, speed: f32) -> RideKicks {
    let v = Vec3::new(0.0, 0.0, -speed);
    world.kick_from_ride(ball, [v, v], TOP, crate::play::PLAYER_TARGET)
}

#[test]
fn the_rolling_ball_kills_the_foe_it_rolls_into() {
    let (mut world, ball, foe) = ball_and_foe(100);
    let target = world.puppet(foe).unwrap().target_id();
    let kicks = roll_at(&mut world, ball, 10.0);
    assert_eq!(kicks.kicked, 1);
    assert_eq!(kicks.killed, vec![target]);
    assert!(!world.puppets[&foe].alive);
}

#[test]
fn a_tough_foe_takes_the_kick_s_damage_once_in_its_period_and_is_thrown() {
    let (mut world, ball, foe) = ball_and_foe(5000);
    assert_eq!(roll_at(&mut world, ball, 10.0).kicked, 1);
    // 700 to 700: below 701 at a third of the top speed.
    assert_eq!(world.puppet(foe).unwrap().health, 4300.0);
    assert!(world.flights.contains_key(&foe), "thrown off");
    // Within its tenth of a second it kicks nobody.
    assert_eq!(roll_at(&mut world, ball, 10.0).kicked, 0);
    world.step_vigour(0.1);
    // It was knocked back; the ball catches up with it.
    world.puppets.get_mut(&foe).unwrap().position = Vec3::new(0.0, 0.0, -1.9);
    assert_eq!(roll_at(&mut world, ball, 15.0).kicked, 1);
    // At its top speed the draw reaches the top of the range.
    assert_eq!(world.puppet(foe).unwrap().health, 4300.0 - 701.0);
}

#[test]
fn the_ball_spares_a_friend_a_foe_out_of_reach_and_one_it_rolls_away_from() {
    let (mut world, ball, foe) = ball_and_foe(100);
    world.puppets.get_mut(&foe).unwrap().alignment = Alignment::Good;
    assert_eq!(roll_at(&mut world, ball, 10.0).kicked, 0);
    let (mut world, ball, foe) = ball_and_foe(100);
    assert_eq!(roll_at(&mut world, ball, -10.0).kicked, 0, "rolling away");
    assert_eq!(roll_at(&mut world, ball, 0.0).kicked, 0, "standing");
    world.puppets.get_mut(&foe).unwrap().position = Vec3::new(0.0, 0.0, -3.0);
    assert_eq!(roll_at(&mut world, ball, 10.0).kicked, 0, "out of reach");
    assert!(world.puppet(foe).unwrap().alive);
}

#[test]
fn a_ball_without_a_kick_hurts_nobody() {
    let (mut world, ball, foe) = ball_and_foe(100);
    world.puppets.get_mut(&ball).unwrap().body = None;
    assert_eq!(roll_at(&mut world, ball, 10.0).kicked, 0);
    assert!(world.puppet(foe).unwrap().alive);
}

#[test]
fn a_ball_rolled_a_quarter_round_has_its_top_ahead() {
    let quarter = std::f32::consts::FRAC_PI_2 * 1.44;
    let turn = rolled(Quat::IDENTITY, Vec3::new(quarter, 0.3, 0.0), 1.44);
    let top = turn * Vec3::Y;
    assert!((top - Vec3::X).length() < 1e-4, "{top}");
    // Its axis is across the way it rolls: a point on the axis stays.
    assert!((turn * Vec3::Z - Vec3::Z).length() < 1e-4);
    // A jump (a teleport) and standing still do not roll it.
    assert_eq!(rolled(turn, Vec3::X * 50.0, 1.44), turn);
    assert_eq!(rolled(turn, Vec3::Y * 2.0, 1.44), turn);
}

#[test]
fn the_rolling_ball_s_shell_turns_as_it_goes_and_nothing_else_has_one() {
    let (mut world, ball, foe) = ball_and_foe(100);
    let physics = QueryWorld::default();
    world.think_rides(&physics, 0.05);
    assert_eq!(world.ball_turn(ball), Some(Quat::IDENTITY));
    assert_eq!(world.ball_turn(foe), None);
    let at = world.puppet(ball).unwrap().position;
    world.place_upright(ball, at + Vec3::Z * 1.44, Some(1.0));
    world.think_rides(&physics, 0.05);
    let turn = world.ball_turn(ball).unwrap();
    // One radian about +X: rolling towards +Z brings the top forwards; the heading the ride
    // was given does not turn the shell.
    let top = turn * Vec3::Y;
    assert!(
        (top - Vec3::new(0.0, 1f32.cos(), 1f32.sin())).length() < 1e-4,
        "{top}"
    );
}

/// An enemy's ball (`RollingBall.ep`): 15 a kick, twice a second.
fn enemy_ball_kick() -> Kick {
    Kick {
        damage: 15.0,
        min_damage: 15.0,
        env_multiplier: 10.0,
        period: 0.5,
        period_non_puppets: 1.0,
        trampling: false,
        explodes: false,
        kicked_multiplier: 0.1,
        ..ball_kick()
    }
}

/// `RollingBall.ep` as it is: a rolling ball's record with its top speed and acceleration, and
/// no seat, so it is no ride.
fn enemy_ball_params() -> EntityParams {
    let member = |owner: &str, name: &str, value: ParamValue| ParamMember {
        owner: owner.into(),
        name: name.into(),
        value,
    };
    let class = "SRollingBallPuppetParams";
    let no_seats = ParamValue::Object(Box::new(ParamObject {
        class: "CScriptObjectContainer".into(),
        members: vec![member(
            "CScriptObjectContainer",
            "1",
            ParamValue::List(Vec::new()),
        )],
    }));
    EntityParams {
        class_chain: vec![class.into(), "SPuppetParams".into(), "CEntityParams".into()],
        root: ParamObject {
            class: class.into(),
            members: vec![
                member("SPuppetParams", "4", no_seats),
                member(class, "rbpp_fMaxLinearVelocity", ParamValue::Float(15.0)),
                member(class, "rbpp_fLinearAccel", ParamValue::Float(7.0)),
            ],
        },
    }
}

#[test]
fn a_ball_nobody_drives_rolling_into_the_player_kicks_him() {
    const EP: &str = "Content/Test/RollingBall.ep";
    let mut world = GameplayWorld::new();
    world.note_ball_params(EP, &enemy_ball_params());
    let ball = world
        .spawn_records(&[
            record(1, "SRollingBallCharacterEntity", Vec3::Y * 1.44, 325).member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(EP.into()),
            ),
        ])
        .entities[0]
        .1
        .unwrap();
    assert!(world.ride_profile(ball).is_none(), "nobody can sit in it");
    let puppet = world.puppets.get_mut(&ball).unwrap();
    puppet.hull = BALL;
    puppet.alignment = Alignment::Evil;
    puppet.body = Some(PuppetBody {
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
        kick: Some(enemy_ball_kick()),
    });
    world.sync_player(0, Vec3::new(0.0, 0.0, -1.84), true, 100.0);
    let physics = QueryWorld::default();
    let dt = 1.0 / 60.0;
    world.think_rides(&physics, dt);
    world.step_vigour(dt);
    assert!(world.take_script_player_damage().is_empty(), "standing");
    // Half its top speed towards him.
    let at = world.puppets[&ball].position;
    world.place_upright(ball, at - Vec3::Z * (15.0 * 0.5 * dt), None);
    world.think_rides(&physics, dt);
    world.step_vigour(dt);
    assert_eq!(world.take_script_player_damage(), vec![15.0]);
    assert!(world.take_player_push().z < 0.0, "thrown off, away from it");
}

/// The AI moves a ball without keeping it out of anyone: it is stopped against the player, goes
/// on kicking him while it presses on, and never gets into him.
#[test]
fn a_ball_stops_against_the_player_and_goes_on_kicking_him() {
    const EP: &str = "Content/Test/RollingBall.ep";
    let mut world = GameplayWorld::new();
    world.note_ball_params(EP, &enemy_ball_params());
    let ball = world
        .spawn_records(&[
            record(1, "SRollingBallCharacterEntity", Vec3::Y * 1.44, 325).member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(EP.into()),
            ),
        ])
        .entities[0]
        .1
        .unwrap();
    let puppet = world.puppets.get_mut(&ball).unwrap();
    puppet.hull = BALL;
    puppet.alignment = Alignment::Evil;
    puppet.body = Some(PuppetBody {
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
        kick: Some(enemy_ball_kick()),
    });
    let feet = Vec3::new(0.0, 0.0, -8.0);
    let player = world.sync_player(0, feet, true, 100.0);
    let physics = QueryWorld::default();
    let dt = 1.0 / 60.0;
    let mut hits = 0;
    // Two seconds of being driven at him, as the chasing AI does.
    for _ in 0..120 {
        let at = world.puppets[&ball].position;
        world.place_upright(ball, at - Vec3::Z * (8.5 * dt), None);
        world.think_rides(&physics, dt);
        world.step_vigour(dt);
        hits += world.take_script_player_damage().len();
    }
    let hull = world.player_hull(player).unwrap();
    let solid = crate::entities::solid_glue::solid_of(&world.puppets[&ball]).unwrap();
    let gap = solid.contact(hull.feet, hull.height).unwrap().gap;
    assert!(gap.abs() < 1e-3, "against him: {gap}");
    // It reaches him after about 0.7 s and kicks every half second from then on.
    assert_eq!(hits, 3);
}

/// A ball 100 kg heavy at the origin that rolls at `speed` towards -Z, where a walker of 100 kg stands 4 m
/// off, after `seconds`; `hold`: what stands there does not walk.
fn roll_into(speed: f32, seconds: f32, hold: bool) -> (GameplayWorld, EntityId, EntityId) {
    const EP: &str = "Content/Test/RollingBall.ep";
    let (mut world, ball, other) = ball_and_foe(100_000);
    world.note_ball_params(EP, &enemy_ball_params());
    let puppet = world.puppets.get_mut(&ball).unwrap();
    puppet.params_path = Some(EP.into());
    puppet.mass = Some(100.0);
    puppet.body = None;
    puppet.vigour.note_ball(70, 0.25, 15.0);
    let velocity = Vec3::NEG_Z * speed;
    puppet.vigour.set_velocity(velocity);
    let puppet = world.puppets.get_mut(&other).unwrap();
    puppet.mass = Some(100.0);
    puppet.legged = !hold;
    world.place_upright(other, Vec3::NEG_Z * 4.0, None);
    let (physics, dt) = (QueryWorld::default(), 1.0 / 60.0);
    world.think_rides(&physics, dt);
    for _ in 0..(seconds / dt) as usize {
        let puppet = &world.puppets[&ball];
        let to = puppet.position + puppet.vigour.velocity() * dt;
        world.place_upright(ball, to, None);
        world.step_flights(&physics, dt);
        world.think_rides(&physics, dt);
    }
    (world, ball, other)
}

#[test]
fn a_ball_throws_a_walker_out_of_its_way_and_loses_speed_by_it() {
    let (world, ball, other) = roll_into(10.0, 0.5, false);
    let thrown = world.flight_velocity(other).expect("thrown");
    // The bounce of two default surfaces is 0.3: 0.65 of the speed goes over to an equal mass.
    assert!((thrown.z + 6.5).abs() < 0.05, "{thrown}");
    let left = world.puppets[&ball].vigour.velocity();
    assert!((left.z + 3.5).abs() < 0.05, "{left}");
}

#[test]
fn a_ball_comes_off_what_does_not_walk() {
    let (world, ball, other) = roll_into(10.0, 0.5, true);
    assert_eq!(world.puppets[&other].position, Vec3::NEG_Z * 4.0);
    assert!(world.flight_velocity(other).is_none());
    let ball = &world.puppets[&ball];
    let left = ball.vigour.velocity();
    assert!((left.z - 3.0).abs() < 0.05, "{left}");
    // It never got nearer than the two hulls touch.
    let apart = 4.0 + ball.position.z - BALL.radius - world.puppets[&other].hull.radius;
    assert!(apart > -1e-3, "{apart}");
}

#[test]
fn who_sits_in_the_ball_does_not_stop_it() {
    let (mut world, ball, rider) = roll_into(10.0, 0.0, false);
    world.place_upright(rider, Vec3::NEG_Z * 0.5, None);
    let at = Vec3::new(0.0, 1.44, -0.1);
    let moved = Vec3::NEG_Z * 0.1;
    assert_eq!(world.stopped_at_puppets(ball, moved, at, 1.44).1.len(), 1);
    world.rides.set_player(rider, Some((ball, 0)));
    let (to, met) = world.stopped_at_puppets(ball, moved, at, 1.44);
    assert_eq!((to, met.len()), (at, 0));
}

/// A level of one flat floor at `y`.
fn floor_at(y: f32) -> QueryWorld {
    let vertices = [
        Vec3::new(-50.0, y, -50.0),
        Vec3::new(-50.0, y, 50.0),
        Vec3::new(50.0, y, 50.0),
        Vec3::new(50.0, y, -50.0),
    ];
    let mesh = TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = QueryWorld::new();
    world.set_static(mesh, vec![PhysMaterialId(0); 2]).unwrap();
    world
}

#[test]
fn a_ball_nobody_sits_in_drops_to_the_floor_and_lies_on_it() {
    let (mut world, ball, _) = ball_and_foe(100);
    let physics = floor_at(0.0);
    let at = |world: &GameplayWorld| world.puppet(ball).unwrap().position;
    world.place_upright(ball, Vec3::new(0.0, 6.0, 0.0), None);
    world.think_rides(&physics, 0.05);
    assert!(
        at(&world).y < 6.0 && at(&world).y > 1.44,
        "falling: {}",
        at(&world)
    );
    for _ in 0..40 {
        world.think_rides(&physics, 0.05);
    }
    assert!((at(&world).y - 1.44).abs() < 1e-4, "lying: {}", at(&world));
    // Rolled up a rise: it is lifted onto it.
    world.think_rides(&floor_at(0.5), 0.05);
    assert!((at(&world).y - 1.94).abs() < 1e-4, "lifted: {}", at(&world));
    // With no floor under it, it stays.
    world.think_rides(&QueryWorld::new(), 0.05);
    assert!(
        (at(&world).y - 1.94).abs() < 1e-4,
        "no floor: {}",
        at(&world)
    );
}

/// The player's ball (`RollingBall_Player.ep` has a seat) is put above its floor too: in
/// `1_4_approachingcity` it is placed a metre over it.
#[test]
fn a_ball_that_can_be_sat_in_lies_on_the_floor_until_the_player_drives_it() {
    use crate::rides::{RideCamera, RideKind, RideProfile, Seat};
    const EP: &str = "Content/Test/RollingBall_Player.ep";
    let mut world = GameplayWorld::new();
    world.set_ride_profile(
        EP,
        RideProfile {
            seats: vec![Seat {
                name: "Seat".into(),
                attachment: "Seat".into(),
                flags: 0,
                at: Vec3::ZERO,
                enter: None,
                enter_yaw: 0.0,
                sitting: String::new(),
                moving: String::new(),
                entering: Vec::new(),
                exiting: Vec::new(),
                on_gun: false,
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
        },
    );
    let ball = world
        .spawn_records(&[
            record(1, "SRollingBallCharacterEntity", Vec3::Y * 2.44, 500).member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(EP.into()),
            ),
        ])
        .entities[0]
        .1
        .unwrap();
    world.puppets.get_mut(&ball).unwrap().hull = BALL;
    let physics = floor_at(0.0);
    let at = |world: &GameplayWorld| world.puppet(ball).unwrap().position;
    for _ in 0..40 {
        world.think_rides(&physics, 0.05);
    }
    assert!((at(&world).y - 1.44).abs() < 1e-4, "lying: {}", at(&world));
    // With the player in it, its driving places it.
    let rider = world.sync_player(0, Vec3::ZERO, true, 100.0);
    assert!(world.board(rider, ball, 0));
    world.place_upright(ball, Vec3::new(0.0, 6.0, 0.0), None);
    world.think_rides(&physics, 0.05);
    assert!((at(&world).y - 6.0).abs() < 1e-4, "driven: {}", at(&world));
}

/// The ball above the foe, its underside a hand sunk into the foe's head (T09-244).
fn ball_over_foe(health: i64, trampling: bool) -> (GameplayWorld, EntityId, EntityId) {
    let (mut world, ball, foe) = ball_and_foe(health);
    let top = world.puppets[&foe].position.y + world.puppets[&foe].hull.top;
    world.puppets.get_mut(&foe).unwrap().position = Vec3::ZERO;
    let kicker = world.puppets.get_mut(&ball).unwrap();
    kicker.position = Vec3::new(0.0, top + 1.44 - 0.1, 0.0);
    if let Some(body) = kicker.body.as_mut()
        && let Some(kick) = body.kick.as_mut()
    {
        kick.trampling = trampling;
    }
    (world, ball, foe)
}

fn fall_on(world: &mut GameplayWorld, ball: EntityId, speed: f32) -> RideKicks {
    let v = Vec3::new(0.0, -speed, 0.0);
    world.kick_from_ride(ball, [v, v], TOP, crate::play::PLAYER_TARGET)
}

#[test]
fn a_ball_that_lands_on_a_foe_tramples_it() {
    let (mut world, ball, foe) = ball_over_foe(100, true);
    let target = world.puppet(foe).unwrap().target_id();
    let kicks = fall_on(&mut world, ball, 8.0);
    assert_eq!(kicks.kicked, 1);
    assert_eq!(kicks.killed, vec![target]);
}

#[test]
fn a_ball_that_may_not_trample_or_that_does_not_fall_spares_the_foe_under_it() {
    let (mut world, ball, foe) = ball_over_foe(100, false);
    assert_eq!(fall_on(&mut world, ball, 8.0).kicked, 0);
    assert!(world.puppet(foe).unwrap().alive);
    let (mut world, ball, _) = ball_over_foe(100, true);
    assert_eq!(fall_on(&mut world, ball, 0.0).kicked, 0, "at rest on it");
    assert_eq!(fall_on(&mut world, ball, -8.0).kicked, 0, "rising off it");
}

/// The tank's record in short (T09-204): a kick of 50, 4000 of impulse, from a quarter of its
/// speed, once a second.
fn walker_kick() -> Kick {
    Kick {
        damage: 50.0,
        min_damage: 50.0,
        env_multiplier: 10.0,
        period: 1.0,
        period_non_puppets: 1.0,
        impulse: 4000.0,
        trampling: false,
        explodes: false,
        kicked_multiplier: 1.0,
        min_speed_ratio: 0.25,
        max_speed_ratio: 1.0,
        ..ball_kick()
    }
}

fn kicking_body(kick: Kick) -> PuppetBody {
    PuppetBody {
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
        kick: Some(kick),
    }
}

/// An evil walker with `kick` at the origin and a character of `health` 1.2 m ahead of it along
/// -Z, touching.
fn walker_and_victim(kick: Kick, health: i64) -> (GameplayWorld, EntityId, EntityId) {
    let mut world = GameplayWorld::new();
    let (evil, good) = (1, 0);
    let report = world.spawn_records(&[
        record(1, "SLeggedCharacterEntity", Vec3::ZERO, 500).member(
            "SPuppetEntity",
            "en_baAlignment",
            RecordValue::Int(evil),
        ),
        record(
            2,
            "SLeggedCharacterEntity",
            Vec3::new(0.0, 0.0, -1.2),
            health,
        )
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(good)),
    ]);
    let walker = report.entities[0].1.unwrap();
    let victim = report.entities[1].1.unwrap();
    let puppet = world.puppets.get_mut(&walker).unwrap();
    assert_eq!(puppet.alignment, Alignment::Evil);
    puppet.hull = Hull {
        radius: 0.6,
        bottom: 0.0,
        top: 1.8,
        reach: 0.6,
    };
    puppet.body = Some(kicking_body(kick));
    assert_eq!(world.puppets[&victim].alignment, Alignment::Good);
    (world, walker, victim)
}

/// The walker's step of this tick: `speed` metres a second along -Z, its nominal speed 10.
fn walk(world: &mut GameplayWorld, walker: EntityId, speed: f32) {
    let dt = 1.0 / 60.0;
    world.puppets.get_mut(&walker).unwrap().vigour.note_charge(
        Vec3::new(0.0, 0.0, -speed * dt),
        dt,
        10.0,
    );
    world.step_vigour(dt);
}

/// T09-204: what an evil walking kicker runs into besides the player takes its kick too: a
/// character of the other side, hurt and thrown, once in the period.
#[test]
fn a_walker_that_runs_into_a_character_of_the_other_side_kicks_him() {
    let (mut world, walker, victim) = walker_and_victim(walker_kick(), 500);
    walk(&mut world, walker, 1.0);
    assert_eq!(world.puppet(victim).unwrap().health, 500.0, "too slow");
    assert_eq!(world.puppets[&victim].touched_by, None);
    walk(&mut world, walker, 6.0);
    // T09-750: his foe manager learns who ran into him.
    let kicker = world.puppets[&walker].target_id();
    assert_eq!(world.puppets[&victim].touched_by, Some(kicker));
    // 50 to 50, below 51 at 0.6 of the nominal speed.
    assert_eq!(world.puppet(victim).unwrap().health, 450.0);
    assert!(world.flights.contains_key(&victim), "thrown off");
    walk(&mut world, walker, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 450.0, "once a period");
}

#[test]
fn a_walker_spares_its_own_side_unless_it_kicks_everybody_and_a_kicker_takes_a_share() {
    let (mut world, walker, victim) = walker_and_victim(walker_kick(), 500);
    world.puppets.get_mut(&victim).unwrap().alignment = Alignment::Evil;
    walk(&mut world, walker, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 500.0);
    // With `ka_bKickAllPuppets` it kicks its own side too: an evil victim takes an evil
    // dealer's hit six times over (`gpp_bEnemiesCanFightEachother`).
    let all = Kick {
        kick_all: true,
        ..walker_kick()
    };
    let (mut world, walker, victim) = walker_and_victim(all, 500);
    world.puppets.get_mut(&victim).unwrap().alignment = Alignment::Evil;
    walk(&mut world, walker, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 500.0 - 6.0 * 50.0);
    // A victim that is a kicker itself takes the share its record says.
    let (mut world, walker, victim) = walker_and_victim(walker_kick(), 500);
    world.puppets.get_mut(&victim).unwrap().body = Some(kicking_body(Kick {
        explodes: false,
        kicked_multiplier: 0.1,
        ..walker_kick()
    }));
    walk(&mut world, walker, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 495.0);
}

/// A kicker nobody runs into hurts nobody: a puppet beside it is left alone while it stands.
#[test]
fn a_kicker_that_stands_or_runs_away_kicks_nobody() {
    let (mut world, walker, victim) = walker_and_victim(walker_kick(), 500);
    walk(&mut world, walker, 0.0);
    walk(&mut world, walker, -6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 500.0);
}

const CRATE: &str = "Models/Crate.mdl";

/// The walker of [`walker_and_victim`] with a crate of `health` 1.2 m ahead of it, and nobody else.
fn walker_and_crate(health: i32) -> (GameplayWorld, EntityId, EntityId) {
    use crate::prop_hulls::{DEFAULT_MECHANISM, HullKind, PropMechanism, TemplateHull};
    use crate::props::{Custom, ModelDestruction, Substitute};
    let (mut world, walker, victim) = walker_and_victim(walker_kick(), 500);
    // The victim is out of the way: nobody to kick but the crate, 1.2 m ahead.
    world.puppets.get_mut(&victim).unwrap().position = Vec3::new(30.0, 0.0, 0.0);
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, -1.2])),
        ..Record::new(9, "SPropEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1009))
    .member("SPropEntity", "200", RecordValue::File(CRATE.into()))
    .member("SPropEntity", "en_fStretch", RecordValue::Float(1.0))
    .member("SPropEntity", "50", RecordValue::Ref(None))
    .member("SPropEntity", "52", RecordValue::Int(0));
    let crate_id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let data = ModelDestruction {
        breakable: true,
        min: Vec3::new(-0.5, 0.0, -0.5),
        max: Vec3::new(0.5, 1.0, 0.5),
        custom: Some(Custom {
            range: None,
            health,
            body_type: 0,
        }),
        substitute: Substitute::None,
    };
    world.prop_models.insert(CRATE.into(), Some(data.clone()));
    world.prop_mechanisms.insert(
        (CRATE.into(), DEFAULT_MECHANISM.into()),
        Ok(PropMechanism {
            hulls: vec![TemplateHull {
                kind: HullKind::Box {
                    half: (data.max - data.min) * 0.5,
                },
                position: (data.max + data.min) * 0.5,
                rotation: Quat::IDENTITY,
                part: "Main".to_string(),
                body: true,
                hinged: false,
            }],
            hinge: None,
            ..PropMechanism::default()
        }),
    );
    let mut prop = world.props.remove(&crate_id).unwrap();
    world.fit_prop(&mut prop);
    world.props.insert(crate_id, prop);
    (world, walker, crate_id)
}

/// T09-204: a crate in the way of a kicker is kicked too, once in the period for things that are
/// not characters, by the environment's multiple of the damage.
#[test]
fn a_walker_that_runs_into_a_crate_breaks_it_with_its_environment_damage() {
    let (mut world, walker, _) = walker_and_crate(400);
    walk(&mut world, walker, 1.0);
    assert_eq!(world.sync_deaths(), 0, "too slow");
    // 50 times the environment's 10: 500 of the crate's 400.
    walk(&mut world, walker, 6.0);
    assert_eq!(world.sync_deaths(), 1, "broken");
    assert_eq!(world.prop_count(), 0);
}

/// T09-124: a crate that takes the kick and holds is thrown off along the kick, by its impulse.
#[test]
fn a_kicked_crate_that_holds_is_pushed_away_from_the_kicker() {
    let (mut world, walker, crate_id) = walker_and_crate(1_000_000);
    walk(&mut world, walker, 1.0);
    assert_eq!(world.props[&crate_id].push, Vec3::ZERO, "too slow");
    walk(&mut world, walker, 6.0);
    let push = world.props[&crate_id].push;
    assert!(push.z < -100.0, "away from the walker, along -Z: {push:?}");
    assert!(push.y > 0.0, "and raised by the launch angle: {push:?}");
}

#[test]
fn a_co_op_player_sees_the_ball_roll() {
    let (mut world, ball, _) = ball_and_foe(100);
    world.replica_roll_balls();
    let at = world.puppet(ball).unwrap().position;
    world.replica_set_puppet_position(ball, at + Vec3::Z * 1.44);
    world.replica_roll_balls();
    let top = world.ball_turn(ball).unwrap() * Vec3::Y;
    assert!((top - Vec3::new(0.0, 1f32.cos(), 1f32.sin())).length() < 1e-4);
}

/// T09-250: a ball its spawner throws flies an arc, comes down on the floor and rolls on.
#[test]
fn a_ball_its_spawner_throws_flies_and_rolls_on_where_it_lands() {
    const EP: &str = "Content/Test/RollingBall.ep";
    let mut world = GameplayWorld::new();
    world.note_ball_params(EP, &enemy_ball_params());
    let ball = world
        .spawn_records(&[
            record(1, "SRollingBallCharacterEntity", Vec3::Y * 1.5, 325).member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(EP.into()),
            ),
        ])
        .entities[0]
        .1
        .unwrap();
    world.puppets.get_mut(&ball).unwrap().hull = BALL;
    world.launch_puppet(ball, Vec3::new(0.0, 12.0, -6.0), false);
    let physics = floor_at(0.0);
    let dt = 1.0 / 60.0;
    let mut top = 0.0_f32;
    let mut ticks = 0;
    while world.is_in_flight(ball) && ticks < 300 {
        world.step_flights(&physics, dt);
        world.think_rides(&physics, dt);
        top = top.max(world.puppets[&ball].position.y);
        ticks += 1;
    }
    let puppet = &world.puppets[&ball];
    assert!(ticks < 300 && top > 3.0, "{ticks} ticks, {top} m");
    assert!(puppet.position.z < -3.0, "{}", puppet.position);
    let v = puppet.vigour.velocity();
    assert!((v - Vec3::new(0.0, 0.0, -6.0)).length() < 0.5, "{v}");
}

/// The walker of [`walker_and_crate`] made a boss as wide as a house (its model hull is 10 m in
/// radius) with one part: a box 2 m a side at `part` from its origin.
fn boss_with_part(health: i32, part: Vec3) -> (GameplayWorld, EntityId, EntityId) {
    use crate::hull::Primitive;
    let (mut world, boss, crate_id) = walker_and_crate(health);
    let puppet = world.puppets.get_mut(&boss).unwrap();
    puppet.script.boss = true;
    puppet.hull = Hull {
        radius: 10.0,
        bottom: 0.0,
        top: 10.0,
        reach: 10.0,
    };
    puppet.solids = vec![Primitive {
        kind: 1,
        centre: part,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [2.0, 2.0, 2.0],
        part: 1,
    }]
    .into();
    assert!(puppet.walks_free());
    (world, boss, crate_id)
}

/// T09-262: a boss too wide for one capsule breaks what its part touches: a crate against the part
/// of it that walks into it.
#[test]
fn a_wide_boss_breaks_the_crate_its_part_walks_into() {
    // The part reaches to 0.2 m of the crate (which is 1.2 m ahead, 1 m wide).
    let (mut world, boss, _) = boss_with_part(400, Vec3::new(0.0, 1.0, -0.2));
    walk(&mut world, boss, 1.0);
    assert_eq!(world.sync_deaths(), 0, "too slow");
    walk(&mut world, boss, 6.0);
    assert_eq!(world.sync_deaths(), 1, "broken");
}

/// T09-262: the same crate inside the boss's 10 m capsule but far from every part of it is not
/// touched, as it was when the touch was measured to the capsule.
#[test]
fn a_wide_boss_spares_what_none_of_its_parts_touches() {
    let (mut world, boss, _) = boss_with_part(400, Vec3::new(8.0, 1.0, 0.0));
    walk(&mut world, boss, 6.0);
    walk(&mut world, boss, 6.0);
    assert_eq!(world.sync_deaths(), 0);
    assert_eq!(world.prop_count(), 1);
}

/// T09-262: and the characters of the other side it touches are kicked, the others left.
#[test]
fn a_wide_boss_kicks_a_character_only_where_a_part_reaches() {
    let (mut world, boss, victim) = walker_and_victim(walker_kick(), 500);
    {
        use crate::hull::Primitive;
        let puppet = world.puppets.get_mut(&boss).unwrap();
        puppet.script.boss = true;
        puppet.hull = Hull {
            radius: 10.0,
            bottom: 0.0,
            top: 10.0,
            reach: 10.0,
        };
        puppet.solids = vec![Primitive {
            kind: 1,
            centre: Vec3::new(8.0, 1.0, 0.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [2.0, 2.0, 2.0],
            part: 1,
        }]
        .into();
    }
    walk(&mut world, boss, 6.0);
    assert_eq!(
        world.puppet(victim).unwrap().health,
        500.0,
        "no part is near him"
    );
    // A part that reaches him.
    world.puppets.get_mut(&boss).unwrap().solids = vec![crate::hull::Primitive {
        kind: 1,
        centre: Vec3::new(0.0, 1.0, -0.2),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [2.0, 2.0, 2.0],
        part: 1,
    }]
    .into();
    walk(&mut world, boss, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 450.0);
}

/// T09-877: an aircraft the wide boss flies past is touched where its own parts are. The player's helicopter has
/// a model hull 8.5 m in radius round a boom of a few metres; the Transformer's flyover kicked it dead (300 points
/// of the kind that kills it) from 8 m off, with nothing of either touching.
#[test]
fn a_wide_boss_kicks_an_aircraft_only_where_its_parts_touch() {
    use crate::hull::Primitive;
    use crate::motion::tests::walker;
    use crate::motion::{MA_FLY, Motion};
    let (mut world, boss, victim) = walker_and_victim(walker_kick(), 500);
    let part = |at: Vec3| {
        vec![Primitive {
            kind: 1,
            centre: at,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [2.0, 2.0, 2.0],
            part: 1,
        }]
        .into()
    };
    {
        let puppet = world.puppets.get_mut(&boss).unwrap();
        puppet.script.boss = true;
        puppet.hull = Hull {
            radius: 10.0,
            bottom: 0.0,
            top: 10.0,
            reach: 10.0,
        };
        puppet.solids = part(Vec3::new(0.0, 1.0, 5.0));
    }
    {
        let craft = world.puppets.get_mut(&victim).unwrap();
        craft.motion = Some(Motion {
            abilities: MA_FLY,
            ..walker()
        });
        assert!(craft.flies());
        craft.hull = Hull {
            radius: 8.5,
            bottom: -3.7,
            top: 1.3,
            reach: 12.0,
        };
        craft.solids = vec![Primitive {
            kind: 0,
            centre: Vec3::new(0.0, -1.0, 0.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [1.0, 1.0, 1.0],
            part: 1,
        }]
        .into();
    }
    walk(&mut world, boss, 6.0);
    assert_eq!(
        world.puppet(victim).unwrap().health,
        500.0,
        "its model hull reaches the boss's part, its body does not"
    );
    // A part that reaches its body.
    world.puppets.get_mut(&boss).unwrap().solids = part(Vec3::new(0.0, -1.0, -0.8));
    walk(&mut world, boss, 6.0);
    assert_eq!(world.puppet(victim).unwrap().health, 450.0);
}

/// Two rolling balls, each with a foe in front of it (the first tough, the second weak), a third foe nobody touches,
/// and a prop-free field: what a pass of kicks over both balls does.
fn two_balls(weak: i64) -> (GameplayWorld, [EntityId; 2], [EntityId; 3]) {
    let (mut world, first, tough) = ball_and_foe(5000);
    let report = world.spawn_records(&[
        record(
            3,
            "SRollingBallCharacterEntity",
            Vec3::new(30.0, 1.44, 0.0),
            500,
        ),
        record(
            4,
            "SLeggedCharacterEntity",
            Vec3::new(30.0, 0.0, -1.9),
            weak,
        ),
        record(5, "SLeggedCharacterEntity", Vec3::new(60.0, 0.0, 0.0), 100),
    ]);
    let second = report.entities[0].1.unwrap();
    let (weak, bystander) = (report.entities[1].1.unwrap(), report.entities[2].1.unwrap());
    let body = world.puppets[&first].body;
    let puppet = world.puppets.get_mut(&second).unwrap();
    puppet.hull = BALL;
    puppet.body = body;
    for foe in [weak, bystander] {
        world.puppets.get_mut(&foe).unwrap().alignment = Alignment::Evil;
    }
    (world, [first, second], [tough, weak, bystander])
}

/// T03-100: the kickers of a pass share what is worked out about who is there; what one kicks changes it for the
/// next. The pass gives what each kicker's own look at the world gives, in what is kicked, who dies and how the
/// bodies stand.
#[test]
fn a_pass_of_kicks_with_one_scan_is_the_pass_with_a_scan_each() {
    let v = Vec3::new(0.0, 0.0, -10.0);
    for weak in [100, 5000] {
        let (mut shared, balls, foes) = two_balls(weak);
        let (mut own, ..) = two_balls(weak);
        let mut scan = KickScan::default();
        for ball in balls {
            let a = shared.kick_around_in(
                &mut scan,
                ball,
                [v, v],
                TOP,
                crate::play::PLAYER_TARGET,
                Kicker::Puppet,
            );
            let b = own.kick_around(
                ball,
                [v, v],
                TOP,
                crate::play::PLAYER_TARGET,
                Kicker::Puppet,
            );
            assert_eq!(a, b);
        }
        for id in balls.into_iter().chain(foes) {
            let (a, b) = (shared.puppet(id), own.puppet(id));
            assert_eq!(
                a.map(|p| (p.alive, p.health.to_bits())),
                b.map(|p| (p.alive, p.health.to_bits()))
            );
            assert_eq!(a.map(|p| p.position), b.map(|p| p.position));
        }
        assert_eq!(
            shared.flights.keys().collect::<Vec<_>>(),
            own.flights.keys().collect::<Vec<_>>()
        );
        // Both kicks landed: the tough foe and the second ball's foe.
        assert_eq!(shared.puppet(foes[0]).unwrap().health, 5000.0 - 700.0);
    }
}
