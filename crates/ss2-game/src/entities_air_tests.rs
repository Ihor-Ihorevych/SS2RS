//! Healing and flight (T09-020b).

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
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

/// Owner's report: the boss flew onto the player and killed him in two kicks.
#[test]
fn an_attack_run_holds_off_the_foe() {
    let feet = Vec3::new(0.0, 2.0, 0.0);
    let mut vigour = Vigour::default();
    let mut at = Vec3::new(0.0, 30.0, 150.0);
    for _ in 0..1440 {
        let (goal, pass) = attack_goal(at, feet, 11.0, 30.0, 6.0);
        at = fly(
            &mut vigour,
            at,
            goal,
            pass,
            60.0,
            (300.0, 500.0),
            1.0 / 144.0,
        );
        assert!(at.z > 24.0, "never onto the foe: {at}");
    }
    assert!((24.0..=30.5).contains(&at.z), "held at the stand-off: {at}");
    assert!((at.y - 13.0).abs() < 0.5, "over the foe: {at}");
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
        env_multiplier: 10.0,
        period: 1.0,
        period_non_puppets: 1.0,
        impulse: 4000.0,
        launch_pitch: 15.0,
    };
    let push = launch(Vec3::new(0.0, 3.0, 0.0), Vec3::new(2.0, 0.0, 0.0), &kick);
    assert!(push.x > 7.0 && push.y > 1.5 && push.z == 0.0, "{push}");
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
        stretch: 1.0,
        view_origin: Vec3::ZERO,
        shoot_target: Vec3::ZERO,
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
