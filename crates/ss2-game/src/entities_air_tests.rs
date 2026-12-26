//! Healing and flight (T09-020b).

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use crate::entities::Alignment;
use crate::macros::MacroValue;
use crate::puppet_body::{Healing, PuppetBody};

#[test]
fn a_flight_to_a_marker_arrives_and_a_pass_goes_on() {
    let mut vigour = Vigour::default();
    let goal = Vec3::new(0.0, 10.0, 10.0);
    let mut at = Vec3::ZERO;
    for _ in 0..400 {
        at = fly(&mut vigour, at, goal, false, 5.0, (10.0, 10.0), 0.05);
    }
    assert!(at.distance(goal) < 0.01, "arrived: {at}");
    vigour.stop_flying();
    // From rest the speed builds up at the acceleration, up to the nominal speed.
    let far = Vec3::new(0.0, 0.0, 1000.0);
    let mut at = Vec3::ZERO;
    for _ in 0..10 {
        at = fly(&mut vigour, at, far, true, 60.0, (300.0, 500.0), 0.01);
    }
    assert!((at.z - 1.65).abs() < 0.2, "300 m/s^2 for 0.1 s: {at}");
    for _ in 0..90 {
        at = fly(&mut vigour, at, far, true, 60.0, (300.0, 500.0), 0.01);
    }
    assert!((vigour.velocity.length() - 60.0).abs() < 0.1);
}

/// `behavior-mover-steering.md` section 1.3: ZumZum's graph puts it 11 m over a foe 30 m away.
#[test]
fn the_goal_of_a_flier_is_over_its_foe() {
    let graph = ss2_format_cb::Graph::Constant(11.0);
    assert_eq!(wanted_height(Some(&graph), None, 30.0), Some(11.0));
    let high = ss2_format_cb::Graph::Constant(15.0);
    assert_eq!(wanted_height(Some(&graph), Some(&high), 30.0), Some(13.0));
    assert_eq!(wanted_height(None, Some(&high), 30.0), None);
    let from = Vec3::new(0.0, 5.0, 0.0);
    let goal = adjust_altitude(from, Vec3::new(0.0, 5.0, 30.0), 2.0, 11.0, 6.0);
    assert_eq!(goal, Vec3::new(0.0, 13.0, 6.0));
    // Straight over the point it is left alone.
    let under = Vec3::new(0.0, -5.0, 0.0);
    assert_eq!(adjust_altitude(from, under, 2.0, 11.0, 6.0), under);
}

#[test]
fn a_standing_breakable_stops_a_flier_and_a_kick_throws_off() {
    let hull = Hull {
        radius: 5.0,
        bottom: -3.0,
        top: 4.0,
        reach: 5.0,
    };
    let cage = [(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 4.0, 2.0))];
    let from = Vec3::new(0.0, 3.0, 7.5);
    let to = Vec3::new(0.0, 3.0, 6.0);
    assert_eq!(keep_out(from, to, &hull, &cage), from);
    assert_eq!(keep_out(from, to, &hull, &[]), to);
    let kick = Kick {
        damage: 50.0,
        min_damage: 50.0,
        env_multiplier: 10.0,
        period: 1.0,
        period_non_puppets: 1.0,
        impulse: 4000.0,
        launch_pitch: 15.0,
        launch_heading: 15.0,
        trampling: true,
        kick_all: false,
        explodes: false,
        kicked_multiplier: 1.0,
        min_speed_ratio: 0.0,
        max_speed_ratio: 0.0,
    };
    let push = launch(Vec3::new(0.0, 3.0, 0.0), Vec3::new(2.0, 0.0, 0.0), &kick);
    assert!(push.x > 35.0 && push.y > 9.0 && push.z == 0.0, "{push}");
}

/// Under its start health a puppet heals to the end health, unless a script forbids it.
#[test]
fn a_puppet_heals_to_its_end_health_while_allowed() {
    let mut world = GameplayWorld::new();
    let record = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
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
        healing: Some(Healing {
            start: 60.0,
            end: 80.0,
            per_second: 10.0,
        }),
        kick: None,
    });
    puppet.health = 40.0;
    let allow = |world: &mut GameplayWorld, on: bool| {
        world.action_for_test(
            MacroValue::Entity(id),
            "macAllowRecharging",
            &[MacroValue::Bool(on)],
        );
    };
    let run = |world: &mut GameplayWorld, ticks: u32| {
        for _ in 0..ticks {
            world.step_vigour(0.25);
        }
        world.puppet(id).unwrap().health
    };
    allow(&mut world, false);
    assert_eq!(run(&mut world, 8), 40.0);
    allow(&mut world, true);
    let some = run(&mut world, 9);
    assert!((some - 60.0).abs() <= 2.0, "10 a second for 2 s: {some}");
    let full = run(&mut world, 40);
    assert!((80.0..=81.0).contains(&full), "stops at the end: {full}");
    assert!(!world.puppet(id).unwrap().vigour.healing());
}

/// The healing thresholds shrink with the enemies' health on an easier difficulty, and a script
/// that forbids recharging ends the healing under way.
#[test]
fn healing_thresholds_follow_the_difficulty_and_forbidding_it_ends_it() {
    let mut world = GameplayWorld::new();
    world.set_spawn_effective(
        Effective::new(
            DifficultyTable::PC.get(Difficulty::Tourist),
            &CoopScaling::NONE,
            1,
        )
        .unwrap(),
    );
    let record = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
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
        max_health: Some(100.0),
        healing: Some(Healing {
            start: 99.0,
            end: 100.0,
            per_second: 10.0,
        }),
        kick: None,
    });
    // Tourist halves the health and, with it, the two thresholds (49 and 50).
    puppet.health = 49.0;
    puppet.max_health = 50.0;
    world.step_vigour(0.25);
    assert!(!world.puppet(id).unwrap().vigour.healing(), "not under 49");
    world.puppets.get_mut(&id).unwrap().health = 40.0;
    world.step_vigour(0.25);
    assert!(world.puppet(id).unwrap().vigour.healing());
    world.action_for_test(
        MacroValue::Entity(id),
        "macAllowRecharging",
        &[MacroValue::Bool(false)],
    );
    world.step_vigour(0.25);
    assert!(!world.puppet(id).unwrap().vigour.healing());
}

/// The rhino's record (`rhino.ep`).
fn rhino_kick() -> Kick {
    Kick {
        damage: 20.0,
        min_damage: 20.0,
        env_multiplier: 1.0,
        period: 1.0,
        period_non_puppets: 1.0,
        impulse: 2500.0,
        launch_pitch: 20.0,
        launch_heading: 30.0,
        trampling: false,
        kick_all: false,
        explodes: false,
        kicked_multiplier: 1.0,
        min_speed_ratio: 0.25,
        max_speed_ratio: 1.0,
    }
}

#[test]
fn a_kick_needs_its_minimum_speed_and_hurts_more_the_faster() {
    let rhino = rhino_kick();
    assert!(!rhino.kicks_at(0.2) && rhino.kicks_at(0.25) && rhino.kicks_at(1.0));
    // 20 to 20: the whole range is one number below 21, the top of it is 21.
    assert_eq!(rhino.damage_at(0.25), 20.0);
    assert_eq!(rhino.damage_at(0.6), 20.0);
    assert_eq!(rhino.damage_at(1.0), 21.0);
    let bull = Kick {
        damage: 30.0,
        min_damage: 5.0,
        ..rhino
    };
    assert_eq!(bull.damage_at(0.25), 5.0);
    assert_eq!(
        bull.damage_at(0.625),
        5.0 + (0.375_f32 / 0.75 * 26.0).floor()
    );
    assert_eq!(bull.damage_at(2.0), 31.0);
}

#[test]
fn a_kick_swings_out_to_the_side_the_victim_is_on_and_rises() {
    let rhino = rhino_kick();
    // It faces -Z. A victim dead ahead goes off to its right, one on its left to its left.
    let ahead = rhino.push(Vec3::NEG_Z, Vec3::NEG_Z, 100.0);
    assert!(ahead.x > 0.0 && ahead.y > 0.0 && ahead.z < 0.0, "{ahead}");
    let left = rhino.push(Vec3::NEG_X, Vec3::NEG_Z, 100.0);
    assert!(left.x < 0.0 && left.z > 0.0, "{left}");
    // An impulse of 2500 on 100 kg, 20 degrees up, 30 degrees out.
    let speed = 25.0;
    assert!((ahead.length() - speed).abs() < 1e-3);
    assert!((ahead.y - speed * 20f32.to_radians().sin()).abs() < 1e-3);
    let across = ahead.x.hypot(ahead.z);
    assert!(
        (ahead.x / across - 30f32.to_radians().sin()).abs() < 1e-3,
        "{ahead}"
    );
}

/// A rhino and a player 0.85 m apart (touching) on the flat, the rhino facing -Z towards him; returns the
/// world and the rhino's id.
fn rhino_at_the_player(alignment: Alignment) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let record = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
    puppet.alignment = alignment;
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
        kick: Some(rhino_kick()),
    });
    world.sync_player(0, Vec3::new(0.0, 0.0, -0.85), true, 100.0);
    (world, id)
}

fn charge(world: &mut GameplayWorld, id: EntityId, speed: f32) {
    let step = Vec3::new(0.0, 0.0, -speed / 60.0);
    world
        .puppets
        .get_mut(&id)
        .unwrap()
        .vigour
        .note_charge(step, 1.0 / 60.0, 10.0);
}

#[test]
fn a_rhino_running_into_the_player_hurts_and_throws_him_once_a_second() {
    let (mut world, id) = rhino_at_the_player(Alignment::Evil);
    charge(&mut world, id, 10.0);
    world.step_vigour(1.0 / 60.0);
    assert_eq!(world.take_script_player_damage(), vec![21.0]);
    let push = world.take_player_push();
    assert!(push.y > 0.5 && push.z < -3.0, "{push}");
    // The next steps are inside its period.
    for _ in 0..30 {
        charge(&mut world, id, 10.0);
        world.step_vigour(1.0 / 60.0);
    }
    assert!(world.take_script_player_damage().is_empty());
    // A second after the first, it runs at him again.
    for _ in 0..40 {
        world.step_vigour(1.0 / 60.0);
    }
    charge(&mut world, id, 5.0);
    world.step_vigour(1.0 / 60.0);
    assert_eq!(world.take_script_player_damage(), vec![20.0]);
}

#[test]
fn a_rhino_that_stands_or_runs_away_or_is_on_his_side_hurts_nobody() {
    let (mut world, id) = rhino_at_the_player(Alignment::Evil);
    // Standing, and under a quarter of its speed.
    world.step_vigour(1.0 / 60.0);
    charge(&mut world, id, 2.0);
    world.step_vigour(1.0 / 60.0);
    // Running the other way.
    charge(&mut world, id, -10.0);
    world.step_vigour(1.0 / 60.0);
    assert!(world.take_script_player_damage().is_empty());
    // A character of the player's side does not kick him.
    let (mut friend, id) = rhino_at_the_player(Alignment::Good);
    charge(&mut friend, id, 10.0);
    friend.step_vigour(1.0 / 60.0);
    assert!(friend.take_script_player_damage().is_empty());
    // Out of reach.
    let (mut far, id) = rhino_at_the_player(Alignment::Evil);
    far.sync_player(0, Vec3::new(0.0, 0.0, -4.0), true, 100.0);
    charge(&mut far, id, 10.0);
    far.step_vigour(1.0 / 60.0);
    assert!(far.take_script_player_damage().is_empty());
}

#[test]
fn a_ball_is_pushed_only_by_a_burst_of_enough_damage_and_its_motor_then_rests() {
    let impulse = Vec3::new(200.0, 0.0, 0.0);
    let mut plain = Vigour::default();
    assert!(!plain.is_ball());
    assert!(!plain.push(impulse, 1000, 100.0));

    let mut ball = Vigour::default();
    ball.note_ball(70, 0.25, 6.0);
    assert!(!ball.push(impulse, 69, 100.0));
    assert_eq!(ball.velocity(), Vec3::ZERO);
    assert!(!ball.motor_resting(0.0));

    assert!(ball.push(impulse, 70, 100.0));
    assert!(
        (ball.velocity().x - 2.0).abs() < 1e-4,
        "{}",
        ball.velocity()
    );
    assert!(ball.motor_resting(0.1));
    assert!(ball.motor_resting(0.1));
    assert!(ball.motor_resting(0.1));
    assert!(!ball.motor_resting(0.1), "rested for 0.25 s");
}

/// T06-037: the share of its own speed a puppet moves at: none at rest, all from the nominal
/// speed up, a ball as loud as it gets at half its top speed.
#[test]
fn the_moving_sound_ratio_follows_the_speed_asked() {
    assert_eq!(moving_ratio(0.0, 5.0), 0.0);
    assert_eq!(moving_ratio(-1.0, 5.0), 0.0);
    assert_eq!(moving_ratio(f32::NAN, 5.0), 0.0);
    assert!((moving_ratio(2.0, 8.0) - 0.25).abs() < 1e-6);
    assert_eq!(moving_ratio(8.0, 8.0), 1.0);
    assert_eq!(moving_ratio(20.0, 8.0), 1.0);
    // No nominal speed to go by: any motion is the whole of it.
    assert_eq!(moving_ratio(1.0, 0.0), 1.0);
    assert!((ball_moving_ratio(2.0, 8.0) - 0.5).abs() < 1e-6);
    assert_eq!(ball_moving_ratio(4.0, 8.0), 1.0);
    assert_eq!(ball_moving_ratio(0.0, 8.0), 0.0);
}

/// The speed a mover asked counts, not the ground gained; a ball and a flier go by their own
/// velocity.
#[test]
fn the_sound_speed_is_the_movers_not_the_places() {
    let mut vigour = Vigour::default();
    vigour.note_wish(3.0);
    assert_eq!(vigour.sound_speed(false), 3.0);
    vigour.set_velocity(Vec3::new(0.0, 0.0, 7.0));
    assert_eq!(
        vigour.sound_speed(false),
        3.0,
        "a walker's velocity is not used"
    );
    assert_eq!(vigour.sound_speed(true), 7.0, "a flier's is");
    vigour.note_ball(70, 0.25, 10.0);
    assert_eq!(vigour.sound_speed(false), 7.0, "a ball's is");
    assert_eq!(vigour.ball_top(), 10.0);
}

/// T09-208: an aircraft that is not a boss is a flier for what stops one (the standing breakable
/// things), though it does not fly free like a boss.
#[test]
fn an_aircraft_that_is_not_a_boss_meets_the_standing_breakables() {
    use crate::motion::tests::{walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let flyer = Motion {
        abilities: MA_FLY,
        ..walker()
    };
    let (world, id) = world_with(Vec::new(), Vec::new(), 1, Some(flyer));
    let puppet = world.puppet(id).unwrap();
    assert!(puppet.flies() && !puppet.flies_free());
    let (world, id) = world_with(Vec::new(), Vec::new(), 1, Some(walker()));
    assert!(!world.puppet(id).unwrap().flies());
}

/// T09-789: a flier held by a box goes on along its side with the speed it has that way, so it
/// comes round the box; it used to stop dead and creep.
#[test]
fn a_flier_slides_along_what_holds_it() {
    let hull = Hull {
        radius: 5.0,
        bottom: -3.0,
        top: 4.0,
        reach: 5.0,
    };
    let tree = [(Vec3::new(-6.0, 0.0, -6.0), Vec3::new(6.0, 40.0, 6.0))];
    let from = Vec3::new(8.0, 20.0, 11.2);
    let to = from + Vec3::new(-0.3, -0.2, -0.3);
    let kept = keep_out(from, to, &hull, &tree);
    assert_eq!(
        kept,
        Vec3::new(to.x, to.y, from.z),
        "only the way in is lost"
    );

    let mut vigour = Vigour {
        velocity: Vec3::new(-18.0, -12.0, -18.0),
        ..Vigour::default()
    };
    vigour.hold_flight(to, kept);
    assert_eq!(vigour.velocity, Vec3::new(-18.0, -12.0, 0.0));

    // Past the tree, flown step by step towards a point behind it.
    let goal = Vec3::new(-30.0, 10.0, -10.0);
    let (mut at, dt) = (from, 1.0 / 60.0);
    for _ in 0..600 {
        let wanted = fly(&mut vigour, at, goal, true, 22.5, (40.0, 40.0), dt);
        let kept = keep_out(at, wanted, &hull, &tree);
        if kept != wanted {
            vigour.hold_flight(wanted, kept);
        }
        at = kept;
        if at.distance(goal) < 2.0 {
            return;
        }
    }
    panic!("still at {at}, 10 s later");
}

/// The helicopter's record (`Helicopter.ep`): 500 a kick from a tenth of its speed, once a second.
fn helicopter_kick() -> Kick {
    Kick {
        damage: 500.0,
        min_damage: 500.0,
        env_multiplier: 1.0,
        period: 1.0,
        period_non_puppets: 1.0,
        impulse: 2000.0,
        launch_pitch: 20.0,
        launch_heading: 30.0,
        trampling: false,
        kick_all: false,
        explodes: false,
        kicked_multiplier: 1.0,
        min_speed_ratio: 0.1,
        max_speed_ratio: 1.0,
    }
}

/// An evil aircraft that is not a boss, 0.85 m from a player on the flat in -Z.
fn aircraft_at_the_player(kick: Kick) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let record = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SAircraftCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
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
        kick: Some(kick),
    });
    assert!(!puppet.flies_free(), "not a boss");
    world.sync_player(0, Vec3::new(0.0, 0.0, -0.85), true, 100.0);
    (world, id)
}

/// T09-514: a helicopter that is not a boss kicks the player it flies into, by the same rule as
/// any kicker: from a tenth of its speed on, once in its period.
#[test]
fn an_aircraft_that_flies_into_the_player_kicks_him() {
    let (mut world, id) = aircraft_at_the_player(helicopter_kick());
    // Hovering: no speed towards him.
    charge(&mut world, id, 0.0);
    world.step_vigour(1.0 / 60.0);
    assert!(world.take_script_player_damage().is_empty());
    // Flying away.
    charge(&mut world, id, -3.0);
    world.step_vigour(1.0 / 60.0);
    assert!(world.take_script_player_damage().is_empty());
    // Under a tenth of its (10 m/s) speed.
    charge(&mut world, id, 0.5);
    world.step_vigour(1.0 / 60.0);
    assert!(world.take_script_player_damage().is_empty());
    // At him.
    charge(&mut world, id, 6.0);
    world.step_vigour(1.0 / 60.0);
    assert_eq!(world.take_script_player_damage(), vec![500.0]);
    let push = world.take_player_push();
    assert!(push.y > 0.5 && push.z < -3.0, "{push}");
    // Not again within the period.
    charge(&mut world, id, 6.0);
    world.step_vigour(1.0 / 60.0);
    assert!(world.take_script_player_damage().is_empty());
}

/// A fighter's record (`Fighter01_Mental.ep`): any speed, no period.
#[test]
fn a_fighter_kicks_at_any_speed_every_step() {
    let kick = Kick {
        damage: 1000.0,
        min_damage: 1000.0,
        impulse: 3000.0,
        period: 0.0,
        min_speed_ratio: -1.0,
        ..helicopter_kick()
    };
    let (mut world, id) = aircraft_at_the_player(kick);
    for _ in 0..3 {
        charge(&mut world, id, 0.0);
        world.step_vigour(1.0 / 60.0);
        assert_eq!(world.take_script_player_damage().len(), 1);
    }
    // One of the player's side hurts nobody.
    let (mut friend, fid) = aircraft_at_the_player(kick);
    friend.puppets.get_mut(&fid).unwrap().alignment = Alignment::Good;
    charge(&mut friend, fid, 5.0);
    friend.step_vigour(1.0 / 60.0);
    assert!(friend.take_script_player_damage().is_empty());
}

/// A wall across the way at x = `at`, facing -x.
fn wall_across(at: f32) -> ss2_physics::query::QueryWorld {
    let corners = [
        Vec3::new(at, -50.0, -50.0),
        Vec3::new(at, -50.0, 50.0),
        Vec3::new(at, 50.0, 50.0),
        Vec3::new(at, 50.0, -50.0),
    ];
    let mesh = ss2_physics::spatial::TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let materials = vec![ss2_physics::query::PhysMaterialId(0); mesh.triangle_count()];
    let mut world = ss2_physics::query::QueryWorld::new();
    world.set_static(mesh, materials).unwrap();
    world
}

/// T09-740: the level stops an aircraft, which goes on along the wall.
#[test]
fn an_aircraft_stops_at_a_wall_and_slides_along_it() {
    let hull = Hull {
        radius: 3.0,
        bottom: -1.0,
        top: 3.0,
        reach: 3.0,
    };
    let physics = wall_across(10.0);
    let from = Vec3::new(7.0, 5.0, 0.0);
    // The ball of its hull is 2 m in radius: half the height, less than the width.
    let (at, wall, _) = meet_level(&physics, from, from + Vec3::new(3.0, 0.0, 1.0), &hull);
    assert!((at.x - 8.0).abs() < 0.05, "stopped at the wall: {at}");
    assert!((at.z - 1.0).abs() < 1e-3, "and went on along it: {at}");
    let wall = wall.unwrap();
    assert!(wall.normal.distance(Vec3::NEG_X) < 1e-3 && wall.triangle.is_some());
    let mut vigour = Vigour {
        velocity: Vec3::new(30.0, 0.0, 10.0),
        ..Vigour::default()
    };
    vigour.slide_flight(wall.normal);
    assert!(vigour.velocity.distance(Vec3::new(0.0, 0.0, 10.0)) < 1e-3);

    // Nothing in the way.
    let clear = from + Vec3::new(0.5, 1.0, 0.0);
    assert_eq!(
        meet_level(&physics, from, clear, &hull),
        (clear, None, None)
    );
    // It is in the wall already: it can go away from it, but its middle cannot pass it.
    let stuck = Vec3::new(9.0, 5.0, 0.0);
    let away = stuck + Vec3::new(-0.5, 0.0, 0.5);
    assert_eq!(meet_level(&physics, stuck, away, &hull), (away, None, None));
    let (at, wall, _) = meet_level(&physics, stuck, stuck + Vec3::X * 3.0, &hull);
    assert!((9.5..10.0).contains(&at.x) && wall.is_some(), "{at}");
}

/// T09-740: a fighter that explodes when it cannot kick dies on a model whose record says
/// "Disable destruction"; on any other wall, and without the flag, it only stops.
#[test]
fn a_fighter_dies_on_what_never_breaks_and_on_nothing_else() {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let flown = |explodes: bool, never_breaks: bool| {
        let flyer = Motion {
            abilities: MA_FLY,
            ..walker()
        };
        let bands = vec![cb_band("Far", 500.0, 1.0, 1.0)];
        let (mut world, id) = world_with(Vec::new(), bands, 1, Some(flyer));
        let record = Record {
            placement: Some(Transform::from_translation([0.0; 3])),
            ..Record::new(40, "CStaticModelEntity")
        }
        .member("CEntity", "1", RecordValue::Int(40))
        .member(
            "CStaticModelProperties",
            "ep_bDisableDestruction",
            RecordValue::Int(i64::from(never_breaks)),
        );
        world.spawn_records(&[record]);
        world.register_static_owners(&[(40, 0..2), (41, 2..9)]);
        assert_eq!(world.scenery.never_breaks(1), never_breaks);
        assert!(!world.scenery.never_breaks(2), "nobody's");
        let puppet = world.puppet_mut(id).unwrap();
        puppet.body = Some(PuppetBody {
            health_bar: Default::default(),
            kick: Some(Kick {
                explodes,
                ..helicopter_kick()
            }),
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
        });
        let physics = wall_across(10.0);
        let profile = crate::ai::AiProfile::default();
        let foe = [Vec3::new(90.0, 0.0, 0.0)];
        // It has seen its foe before the wall is between them.
        world.wait_out_reaction_delay(&ss2_physics::query::QueryWorld::new(), &foe, &profile);
        for _ in 0..240 {
            world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        }
        // The dead are taken out of the world.
        let Some(puppet) = world.puppet(id).filter(|p| p.alive) else {
            return false;
        };
        let x = puppet.position.x;
        assert!((5.0..10.0).contains(&x), "it is at the wall: {x}");
        true
    };
    assert!(!flown(true, true));
    assert!(flown(true, false));
    assert!(flown(false, true));
}

/// T09-870: a flier whose foe is behind a tower goes round it, by the feelers a walker has: the
/// jet-pack enemies of `2_4_woodstock` hung at the trunk of a tree for good.
#[test]
fn a_flier_goes_round_a_tower_that_is_in_its_way() {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let flyer = Motion {
        abilities: MA_FLY,
        ..walker()
    };
    let (x0, x1, z0, z1) = (10.0, 16.0, -5.0, 6.0);
    let corners = [(x0, z0), (x1, z0), (x1, z1), (x0, z1)];
    let mut vertices = Vec::new();
    for (x, z) in corners {
        vertices.extend([Vec3::new(x, -50.0, z), Vec3::new(x, 50.0, z)]);
    }
    let mut indices = Vec::new();
    for side in 0..4 {
        let (a, b) = (side * 2, (side * 2 + 2) % 8);
        indices.extend([a, a + 1, b + 1, a, b + 1, b]);
    }
    let mesh = ss2_physics::spatial::TriMesh::new(&vertices, &indices).unwrap();
    let materials = vec![ss2_physics::query::PhysMaterialId(0); mesh.triangle_count()];
    let mut physics = ss2_physics::query::QueryWorld::new();
    physics.set_static(mesh, materials).unwrap();
    let fly = |feelers: bool| {
        let bands = vec![cb_band("Far", 500.0, 1.0, 1.0)];
        let (mut world, id) = world_with(Vec::new(), bands, 1, Some(flyer));
        world.puppet_mut(id).unwrap().steer_switches = crate::steer::Switches {
            feelers,
            deblocking: feelers,
        };
        let profile = crate::ai::AiProfile::default();
        let foe = [Vec3::new(60.0, 0.0, 0.0)];
        world.wait_out_reaction_delay(&ss2_physics::query::QueryWorld::new(), &foe, &profile);
        for _ in 0..1200 {
            world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        }
        world.puppet(id).unwrap().position
    };
    let round = fly(true);
    assert!(round.x > x1 + 5.0, "it is past the tower: {round}");
    // Its record may switch them off: it stays at the wall.
    let stays = fly(false);
    assert!(stays.x < x0, "{stays}");
}

/// An aircraft that brakes and speeds up by 5 m/s every second, with a brain and no foe yet.
fn launched_aircraft() -> (GameplayWorld, EntityId) {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{Model, Motion};
    let mut flyer = Motion {
        model: Model::Aircraft,
        ..walker()
    };
    if let Some(air) = flyer.environments[1].as_mut() {
        air.acceleration = 5.0;
        air.deceleration = 5.0;
    }
    let bands = vec![cb_band("Far", 500.0, 1.0, 1.0)];
    world_with(Vec::new(), bands, 1, Some(flyer))
}

/// T09-250: a thrown flier with nothing to fly to goes on along its launch and brakes to rest.
#[test]
fn a_launched_flier_with_nothing_to_fly_to_coasts_to_rest() {
    let (mut world, id) = launched_aircraft();
    world.launch_flier(id, Vec3::new(0.0, 0.0, -10.0));
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    for _ in 0..600 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let puppet = world.puppet(id).unwrap();
    // 10 m/s braked at 5 m/s2 goes 10 m.
    assert!(
        (puppet.position.z + 10.0).abs() < 0.3,
        "{}",
        puppet.position
    );
    assert_eq!(puppet.vigour.velocity(), Vec3::ZERO);
}

/// T09-250: one with a foe steers from the velocity it was thrown with.
#[test]
fn a_launched_flier_turns_to_its_foe_from_its_launch_velocity() {
    let (mut world, id) = launched_aircraft();
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let foe = [Vec3::new(90.0, 0.0, 0.0)];
    world.wait_out_reaction_delay(&physics, &foe, &profile);
    world.launch_flier(id, Vec3::new(0.0, 0.0, 10.0));
    for _ in 0..60 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let puppet = world.puppet(id).unwrap();
    assert!(puppet.position.z > 4.0, "{}", puppet.position);
}

#[test]
fn an_aircraft_stays_slowed_for_a_while_after_a_goal_it_could_not_turn_to() {
    use crate::air_flight::{Aim, Drive, Motors};
    let axis = crate::ride_flight::Axis {
        top: 25.0,
        accel: 30.0,
        decel: 30.0,
    };
    let motors = Motors::of_axes(axis, axis, axis);
    let towards = |point: Vec3| Drive {
        to: Some(Aim {
            point,
            pass: true,
            speed: 25.0,
        }),
        yaw: 0.0,
        strafes: false,
        thrust: (1.0, 1.0),
        slowing: false,
    };
    let mut vigour = Vigour::default();
    let ahead = towards(Vec3::new(0.0, 0.0, -1000.0));
    let mut at = Vec3::ZERO;
    for _ in 0..60 {
        at = vigour.fly_motors(&motors, at, &ahead, 10.0, None, 1.0 / 60.0);
    }
    let fast = vigour.velocity().length();
    let beside = towards(at + Vec3::new(8.0, 0.0, 0.0));
    at = vigour.fly_motors(&motors, at, &beside, 10.0, None, 1.0 / 60.0);
    // The goal is ahead again, and it goes on braking for a while.
    for _ in 0..30 {
        at = vigour.fly_motors(&motors, at, &ahead, 10.0, None, 1.0 / 60.0);
    }
    let slowed = vigour.velocity().length();
    assert!(slowed < fast - 10.0, "{fast} {slowed}");
    for _ in 0..60 {
        at = vigour.fly_motors(&motors, at, &ahead, 10.0, None, 1.0 / 60.0);
    }
    assert!(vigour.velocity().length() > slowed + 10.0);
}

/// T09-855: the clipped goal of a flier tied to a place is its mover's goal, not a script's marker:
/// it still climbs to its altitude over the foe.
#[test]
fn a_flier_tied_to_a_place_still_takes_its_altitude() {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let flyer = Motion {
        abilities: MA_FLY,
        ..walker()
    };
    let band = || vec![cb_band("Far", 500.0, 1.0, 1.0)];
    let (mut world, id) = world_with(band(), band(), 1, Some(flyer));
    let puppet = world.puppets.get_mut(&id).unwrap();
    puppet.position = Vec3::new(0.0, 2.0, 0.0);
    puppet.senses.allowed_moving_range = 20.0;
    let brain = puppet.brain.as_mut().unwrap();
    std::sync::Arc::make_mut(&mut brain.def).altitude_min =
        Some(ss2_format_cb::Graph::Constant(10.0));
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let foe = [Vec3::new(30.0, 0.0, 0.0)];
    world.wait_out_reaction_delay(&physics, &foe, &profile);
    for _ in 0..240 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let at = world.puppet(id).unwrap().position;
    assert!(at.x > 1.0, "it goes at the foe: {at}");
    assert!(at.y > 8.0, "over him: {at}");
}

/// T09-870: a flier that is made just over a deck, with its foe far away and far below, flies off the deck (in
/// `2_4_woodstock` six of them lay on one and pressed down on it).
#[test]
fn a_flier_made_over_a_deck_flies_off_it_to_a_foe_far_below() {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let flyer = Motion {
        abilities: MA_FLY,
        ..walker()
    };
    let half = 8.0;
    let deck = [(-half, -half), (-half, half), (half, half), (half, -half)];
    let vertices = deck.map(|(x, z)| Vec3::new(x, 0.0, z));
    let mesh = ss2_physics::spatial::TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap();
    let materials = vec![ss2_physics::query::PhysMaterialId(0); mesh.triangle_count()];
    let mut physics = ss2_physics::query::QueryWorld::new();
    physics.set_static(mesh, materials).unwrap();

    let band = || vec![cb_band("Far", 500.0, 1.0, 1.0)];
    let (mut world, id) = world_with(band(), band(), 1, Some(flyer));
    let puppet = world.puppets.get_mut(&id).unwrap();
    puppet.position = Vec3::new(0.0, 1.0, 0.0);
    let brain = puppet.brain.as_mut().unwrap();
    std::sync::Arc::make_mut(&mut brain.def).altitude_min =
        Some(ss2_format_cb::Graph::Constant(1.0));
    let profile = crate::ai::AiProfile::default();
    let foe = [Vec3::new(60.0, -20.0, 0.0)];
    world.wait_out_reaction_delay(&ss2_physics::query::QueryWorld::new(), &foe, &profile);
    let mut lowest_over_deck = f32::MAX;
    for _ in 0..480 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let at = world.puppet(id).unwrap().position;
        if at.x < half - 1.0 {
            lowest_over_deck = lowest_over_deck.min(at.y);
        }
    }
    // The ball that stands for its body rests on the deck: its middle, not its feet.
    assert!(
        lowest_over_deck > -1.0,
        "the deck holds it: {lowest_over_deck}"
    );
    let at = world.puppet(id).unwrap().position;
    assert!(
        at.x > half + 5.0 && at.y < -5.0,
        "it is off the deck and on its way: {at}"
    );
}

/// T09-870: what a flier touches beside it or behind it is not in its way.
#[test]
fn a_flier_feels_only_what_it_touches_ahead() {
    // A steep roof that rises to -x: 60 degrees, its outer side towards +x.
    let slope = |x: f32, z: f32| Vec3::new(x, -x * 3.0_f32.sqrt(), z);
    let vertices = [
        slope(-10.0, -20.0),
        slope(-10.0, 20.0),
        slope(10.0, 20.0),
        slope(10.0, -20.0),
    ];
    let mesh = ss2_physics::spatial::TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).unwrap();
    let materials = vec![ss2_physics::query::PhysMaterialId(0); mesh.triangle_count()];
    let mut physics = ss2_physics::query::QueryWorld::new();
    physics.set_static(mesh, materials).unwrap();
    let hull = Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 1.0,
        reach: 0.5,
    };
    let from = Vec3::new(1.2, 0.0, 0.0);
    // It sinks onto the roof while it flies away from it: held, but nothing is in its way.
    let (_, wall, touch) = meet_level(&physics, from, from + Vec3::new(0.5, -5.0, 0.0), &hull);
    assert!(wall.is_some());
    assert_eq!(touch, None);
    // It flies at the roof.
    let (_, wall, touch) = meet_level(&physics, from, from - Vec3::X * 5.0, &hull);
    assert!(wall.is_some());
    assert!(touch.is_some_and(|t| t.x < from.x), "{touch:?}");
}

#[test]
fn a_bomber_held_at_its_turn_limit_widens_its_steering_circle() {
    let axis = crate::ride_flight::Axis {
        top: 15.0,
        accel: 1000.0,
        decel: 1000.0,
    };
    use crate::air_flight::Motors;
    let motors = Motors::of_axes(axis, axis, axis);
    // A goal ahead and 40 m aside: outside the circles of 10 m (half again as wide from a
    // standstill), inside those of the measure (15 m/s at 0.35 rad/s is over 40 m).
    let drive = crate::air_flight::Drive {
        to: Some(crate::air_flight::Aim {
            point: Vec3::new(40.0, 0.0, -1.0),
            pass: true,
            speed: 15.0,
        }),
        yaw: 0.0,
        strafes: false,
        thrust: (1.0, 1.0),
        slowing: false,
    };
    // The least speed after it has got going.
    let flown = |adjust| {
        let mut vigour = Vigour::default();
        let mut least = f32::MAX;
        for tick in 0..600 {
            let _ = vigour.fly_motors(&motors, Vec3::ZERO, &drive, 10.0, adjust, 1.0 / 60.0);
            if tick >= 60 {
                least = least.min(vigour.velocity().length());
            }
        }
        least
    };
    assert!(flown(None) > 14.0);
    assert!(flown(Some((0.785, 0.35 / 60.0))) < 14.0);
}

/// A flying boss (20 m/s, 20 m/s2, turning by a half circle a second) with one band in the air whose mover runs at the foe
/// and is asked every `period` seconds (`None`: as often as the distance says), and where it is after each step of a
/// foe that flies along z at `foe_speed`.
fn boss_after_a_flying_foe(period: Option<f32>, foe_speed: f32) -> Vec<(Vec3, Vec3)> {
    use crate::motion::tests::{cb_band, walker, world_with};
    use crate::motion::{MA_FLY, Motion};
    let mut flyer = Motion {
        abilities: MA_FLY,
        ..walker()
    };
    let air = flyer.environments[1].as_mut().expect("it flies");
    (air.acceleration, air.deceleration) = (20.0, 20.0);
    air.speed.min = 20.0;
    air.speed.max = 20.0;
    let mut band = cb_band("Far", 500.0, 1.0, 1.0);
    if let Some(mover) = band.mover.as_mut() {
        mover.look_at_foe = false;
        mover.moving_period_override = period.map(ss2_format_cb::Graph::Constant);
    }
    let (mut world, id) = world_with(Vec::new(), vec![band], 1, Some(flyer));
    world.puppet_mut(id).unwrap().script.boss = true;
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let start = Vec3::new(0.0, 0.0, -60.0);
    world.wait_out_reaction_delay(&physics, &[start], &profile);
    let dt = 1.0 / 60.0;
    (0..300)
        .map(|tick| {
            let foe = start + Vec3::X * (foe_speed * tick as f32 * dt);
            world.think_ai(&physics, &[foe], &profile, dt);
            (world.puppet(id).unwrap().position, foe)
        })
        .collect()
}

/// T09-877: the Transformer goes for where his foe was, for five seconds, and on past it; asked as often as the others he
/// came round after his foe in every tick and rammed whoever flew on.
#[test]
fn a_boss_whose_mover_is_seldom_asked_misses_a_foe_that_flies_on() {
    let nearest = |flight: &[(Vec3, Vec3)]| {
        flight
            .iter()
            .map(|(at, foe)| at.distance(*foe))
            .fold(f32::MAX, f32::min)
    };
    let held = boss_after_a_flying_foe(Some(5.0), 10.0);
    assert!(nearest(&held) > 15.0, "{}", nearest(&held));
    let (end, _) = held[held.len() - 1];
    assert!(
        end.z < -75.0 && end.x.abs() < 2.0,
        "through the goal and on: {end}"
    );
    let chasing = boss_after_a_flying_foe(None, 10.0);
    assert!(nearest(&chasing) < 5.0, "{}", nearest(&chasing));
    // One that stays where it is, is met all the same.
    let still = boss_after_a_flying_foe(Some(5.0), 0.0);
    assert!(nearest(&still) < 5.0, "{}", nearest(&still));
}

/// T09-877: one that stops flying brakes as its air record says.
#[test]
fn a_boss_that_stops_in_its_flight_brakes() {
    let mut vigour = Vigour::default();
    let dt = 1.0 / 60.0;
    let mut at = Vec3::ZERO;
    for _ in 0..120 {
        at = super::fly(
            &mut vigour,
            at,
            Vec3::X * 1000.0,
            true,
            20.0,
            (20.0, 20.0),
            dt,
        );
    }
    let from = at.x;
    for _ in 0..120 {
        at = vigour.brake_flight(at, 20.0, dt);
    }
    // 20 m/s at 20 m/s2: 10 m.
    assert!((at.x - from - 10.0).abs() < 0.3, "{}", at.x - from);
    assert_eq!(vigour.velocity(), Vec3::ZERO);
}
