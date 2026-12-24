//! Tests of the puppet's patrol and tactic state (roadmap T09-046) against `brain-movement.md`
//! sections 3 and 5.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;
use ss2_sim::record::{Record, RecordValue};

use super::*;
use crate::markers::tests::{chain, e};
use crate::tactics::{InitialDirection, MoverSpec, OnLastMarker, OrderedParams, TacticMoverKind};

fn state() -> PatrolState {
    PatrolState::new(5)
}

fn walk_all(patrol: &mut PatrolState, markers: &Markers) -> (Vec<PatrolGoal>, Vec<&'static str>) {
    let mut goals = Vec::new();
    let mut events = Vec::new();
    for _ in 0..20 {
        let Some(goal) = patrol.patrol_goal(markers) else {
            break;
        };
        goals.push(goal);
        events.extend(patrol.patrol_goal_reached(markers).events);
        if !patrol.is_patrolling() {
            break;
        }
    }
    (goals, events)
}

/// `brain-movement.md` test vector: markers A -> B -> C (C has no next), rotate flag 1: goal point A
/// (pass through, no rotation), B (pass through), C (stop, rotate to C's orientation); events
/// `MarkerReached` at A, B, C and `LastPatrolMarkerReached` at C; after C the patrol ends.
#[test]
fn a_patrol_orders_a_goal_per_marker_and_ends_after_the_last_with_the_events() {
    let mut markers = chain(&[1, 2, 3]);
    let mut c = *markers.get(e(3)).unwrap();
    c.rotation = Quat::from_rotation_y(1.0);
    markers.insert(e(3), c);
    let mut patrol = state();
    assert!(patrol.start_patrol(Some(e(1)), true, false, false, &markers));
    assert!(patrol.is_patrolling());
    let (goals, events) = walk_all(&mut patrol, &markers);
    assert_eq!(goals.len(), 3);
    assert!(goals[0].pass_through && !goals[0].rotate);
    assert!(goals[1].pass_through && !goals[1].rotate);
    assert!(!goals[2].pass_through, "the last one stops");
    assert!(goals[2].rotate, "and turns, as the patrol asked");
    assert_eq!(goals[2].rotation, Quat::from_rotation_y(1.0));
    assert_eq!(
        events,
        [
            "MarkerReached",
            "MarkerReached",
            "MarkerReached",
            "LastPatrolMarkerReached"
        ]
    );
    assert!(
        !patrol.is_patrolling(),
        "after the last marker the patrol ends"
    );
    assert_eq!(patrol.markers.last_reached, Some(e(3)));
    assert_eq!(patrol.markers.current, None);
}

#[test]
fn a_patrol_does_not_turn_on_the_last_marker_unless_asked() {
    let markers = chain(&[1, 2]);
    let mut patrol = state();
    patrol.start_patrol(Some(e(1)), false, false, false, &markers);
    let (goals, _) = walk_all(&mut patrol, &markers);
    assert!(!goals[1].rotate);
}

#[test]
fn a_foe_refuses_a_patrol_and_ends_one_that_runs() {
    let markers = chain(&[1, 2, 3]);
    let mut patrol = state();
    assert!(
        !patrol.start_patrol(Some(e(1)), false, true, false, &markers),
        "the brain has a foe"
    );
    assert!(!patrol.start_patrol(None, false, false, false, &markers));
    assert!(
        !patrol.start_patrol(Some(e(99)), false, false, false, &markers),
        "not a marker"
    );
    assert!(patrol.start_patrol(Some(e(1)), false, false, false, &markers));
    patrol.foe_assigned();
    assert!(!patrol.is_patrolling());
}

#[test]
fn a_script_patrol_wakes_its_latent_call_when_the_state_is_left_and_an_engine_one_does_not() {
    let markers = chain(&[1, 2]);
    let mut script = state();
    script.start_patrol(Some(e(1)), false, false, true, &markers);
    assert!(!script.take_latent_end(), "still patrolling");
    let _ = walk_all(&mut script, &markers);
    assert!(script.take_latent_end(), "the patrol ended");
    assert!(!script.take_latent_end(), "once");

    let mut stopped = state();
    stopped.start_patrol(Some(e(1)), false, false, true, &markers);
    stopped.stop_patrol();
    assert!(stopped.take_latent_end(), "a stop leaves the state too");

    let mut engine = state();
    engine.start_patrol(Some(e(1)), false, false, false, &markers);
    engine.stop_patrol();
    assert!(!engine.take_latent_end());
}

#[test]
fn continuing_a_patrol_needs_a_marker_and_has_no_foe_test() {
    let markers = chain(&[1, 2, 3]);
    let mut patrol = state();
    assert!(!patrol.continue_patrol(&markers), "no current marker");
    patrol.markers.current = Some(e(2));
    assert!(patrol.continue_patrol(&markers));
    assert!(patrol.is_patrolling());
    assert_eq!(
        patrol.patrol_goal(&markers).unwrap().point,
        markers.position(e(2)).unwrap()
    );
}

#[test]
fn auto_patrol_starts_once_on_the_puppets_own_marker_and_turns_on_the_last() {
    let markers = chain(&[1, 2, 3]);
    let mut patrol = state();
    patrol.auto_patrol = true;
    assert!(patrol.boot(&markers, Vec3::new(21.0, 0.0, 0.0), false, 0.0, 0.0));
    assert_eq!(patrol.markers.current, Some(e(3)), "the closest marker");
    assert!(
        patrol.rotate_on_last,
        "an auto patrol rotates on the last marker"
    );
    assert!(!patrol.boot(&markers, Vec3::ZERO, false, 0.0, 0.0), "once");

    let mut named = state();
    named.auto_patrol = true;
    named.auto_marker_number = Some(1002);
    assert!(named.boot(&markers, Vec3::new(21.0, 0.0, 0.0), false, 0.0, 0.0));
    assert_eq!(
        named.markers.current,
        Some(e(2)),
        "the marker its own id names"
    );

    let mut without = state();
    assert!(
        !without.boot(&markers, Vec3::ZERO, false, 0.0, 0.0),
        "no flag, no patrol"
    );
    assert!(without.booted);

    let mut with_foe = state();
    with_foe.auto_patrol = true;
    assert!(
        !with_foe.boot(&markers, Vec3::ZERO, true, 0.0, 0.0),
        "a foe stops it at once"
    );
}

#[test]
fn the_patrol_speed_applies_only_while_the_brain_patrols() {
    let markers = chain(&[1, 2]);
    let mut patrol = state();
    patrol.patrol_speed = 0.35;
    assert_eq!(patrol.speed_multiplier(), 1.0);
    patrol.start_patrol(Some(e(1)), false, false, false, &markers);
    assert_eq!(patrol.speed_multiplier(), 0.35);
    patrol.stop_patrol();
    assert_eq!(patrol.speed_multiplier(), 1.0);
}

// ---- tactics -------------------------------------------------------------------------------------

fn tactic(marker: Option<EntityId>, next: Option<EntityId>, with_mover: bool) -> TacticDef {
    TacticDef {
        mover: with_mover.then_some(MoverSpec {
            kind: TacticMoverKind::Ordered(OrderedParams {
                initial: InitialDirection::Forward,
                change_period: -1.0,
                wait_min: 0.0,
                wait_max: 0.0,
                on_last: OnLastMarker::StopUsingTactic,
            }),
            speed_multiplier: 1.0,
            look_at_foe: false,
        }),
        auto_off_time: -1.0,
        auto_off_distance: -1.0,
        stop_when_has_foe: false,
        next,
        marker,
    }
}

#[test]
fn taking_a_pending_tactic_sets_its_marker_and_mover() {
    let markers = chain(&[1, 2, 3]);
    let defs = |id: EntityId| (id == e(50)).then(|| tactic(Some(e(2)), None, true));
    let mut patrol = state();
    patrol.set_tactic(Some(e(50)));
    let taken = patrol.take_pending(&defs, &markers, 3.0, Vec3::ZERO);
    assert_eq!(taken, Some((e(50), true)));
    assert_eq!(patrol.current_tactic, Some(e(50)));
    assert_eq!(patrol.desired_tactic, None, "the desired member is emptied");
    assert_eq!(
        patrol.markers.current,
        Some(e(2)),
        "the tactic's own marker"
    );
    assert!(patrol.run.is_some());
    assert_eq!(
        patrol.take_pending(&defs, &markers, 3.0, Vec3::ZERO),
        None,
        "nothing pending now"
    );
}

#[test]
fn a_tactic_without_a_marker_gets_the_puppets_first_marker() {
    let markers = chain(&[1, 2, 3]);
    let defs = |_: EntityId| Some(tactic(None, None, true));
    let mut patrol = state();
    patrol.set_tactic(Some(e(50)));
    patrol.take_pending(&defs, &markers, 0.0, Vec3::new(19.0, 0.0, 0.0));
    assert_eq!(
        patrol.markers.current,
        Some(e(3)),
        "the closest to the puppet"
    );

    // A puppet that already has a current marker keeps it.
    let mut keeps = state();
    keeps.markers.current = Some(e(1));
    keeps.set_tactic(Some(e(50)));
    keeps.take_pending(&defs, &markers, 0.0, Vec3::new(19.0, 0.0, 0.0));
    assert_eq!(keeps.markers.current, Some(e(1)));
}

#[test]
fn a_tactic_with_no_mover_is_consumed_and_changes_nothing_else() {
    let markers = chain(&[1, 2]);
    let defs = |_: EntityId| Some(tactic(None, None, false));
    let mut patrol = state();
    patrol.set_tactic(Some(e(50)));
    assert_eq!(
        patrol.take_pending(&defs, &markers, 0.0, Vec3::ZERO),
        Some((e(50), false))
    );
    assert!(patrol.run.is_none());
    assert_eq!(patrol.desired_tactic, None);
}

#[test]
fn the_next_tactic_follows_when_one_ends_unless_one_is_pending() {
    let markers = chain(&[1, 2]);
    let defs = |id: EntityId| match id.index() {
        50 => Some(tactic(None, Some(e(51)), true)),
        _ => Some(tactic(None, None, true)),
    };
    let mut patrol = state();
    patrol.set_tactic(Some(e(50)));
    patrol.take_pending(&defs, &markers, 0.0, Vec3::ZERO);
    patrol.end_tactic(&defs);
    assert_eq!(
        patrol.desired_tactic,
        Some(e(51)),
        "the finished tactic's next"
    );
    assert_eq!(patrol.current_tactic, None);
    assert!(patrol.run.is_none());

    let mut pending = state();
    pending.set_tactic(Some(e(50)));
    pending.take_pending(&defs, &markers, 0.0, Vec3::ZERO);
    pending.set_tactic(Some(e(60))); // a script gave another one meanwhile
    pending.end_tactic(&defs);
    assert_eq!(
        pending.desired_tactic,
        Some(e(60)),
        "the pending one is kept"
    );
}

#[test]
fn stopping_and_reusing_a_tactic_act_on_the_desired_member() {
    let markers = chain(&[1, 2]);
    let defs = |_: EntityId| Some(tactic(None, None, true));
    let mut patrol = state();
    patrol.default_tactic = Some(e(7));
    patrol.reuse_tactic();
    assert_eq!(
        patrol.desired_tactic,
        Some(e(7)),
        "the default becomes the desired"
    );
    patrol.take_pending(&defs, &markers, 0.0, Vec3::ZERO);
    assert!(patrol.run.is_some());
    patrol.set_tactic(Some(e(8)));
    assert!(patrol.stop_using_tactic(), "the running mover is deleted");
    assert_eq!(patrol.desired_tactic, None, "the desired tactic is emptied");
    assert_eq!(patrol.current_tactic, Some(e(7)), "the current one is not");
    assert!(!patrol.stop_using_tactic(), "nothing left to delete");
}

#[test]
fn a_puppet_record_gives_its_default_tactic_auto_patrol_and_speeds() {
    let record = Record::new(1, "SLeggedCharacterEntity")
        .member(
            "SPuppetProperties",
            "ep_henTacticEntity",
            RecordValue::Ref(Some(40)),
        )
        .member("SPuppetEntity", "1102", RecordValue::Int(1))
        .member("SPuppetEntity", "1101", RecordValue::Int(118))
        .member("SPuppetEntity", "901", RecordValue::Float(0.35))
        .member(
            "SPuppetEntity",
            "en_fPatrolRotateSpeedMultiplier",
            RecordValue::Float(2.0),
        );
    let mut patrol = state();
    patrol.read_record(&record, &|id| Some(e(id + 1000)));
    assert_eq!(patrol.default_tactic, Some(e(1040)));
    assert_eq!(
        patrol.desired_tactic,
        Some(e(1040)),
        "a puppet takes its default tactic at its first call (`ResetDynamicMembers`)"
    );
    assert!(patrol.auto_patrol);
    assert_eq!(patrol.auto_marker_number, Some(118));
    assert_eq!(patrol.patrol_speed, 0.35);
    assert_eq!(patrol.patrol_rotate_speed, 2.0);
    assert_eq!(patrol.patrol_thrust_angle, None, "no angle of its own");

    // -1 means no marker id; a negative speed is "not set".
    let record = Record::new(1, "SLeggedCharacterEntity")
        .member("SPuppetEntity", "1101", RecordValue::Int(4_294_967_295))
        .member("SPuppetEntity", "901", RecordValue::Float(-1.0))
        .member(
            "SPuppetEntity",
            "en_fPatrolThrustAddingAngle",
            RecordValue::Float(360.0),
        );
    let mut other = state();
    other.read_record(&record, &|id| Some(e(id)));
    assert_eq!(other.patrol_thrust_angle, Some(360.0));
    assert_eq!(other.auto_marker_number, None);
    assert_eq!(other.patrol_speed, 1.0);
    assert_eq!(other.default_tactic, None);
}

#[test]
fn an_auto_patrol_waits_for_the_body_to_stand_still() {
    let markers = chain(&[1, 2]);
    let mut patrol = state();
    patrol.auto_patrol = true;
    assert!(
        !patrol.boot(&markers, Vec3::ZERO, false, 3.0, 0.0),
        "moving"
    );
    assert!(
        !patrol.boot(&markers, Vec3::ZERO, false, 0.0, 0.05),
        "it looks again only 0.1 s later"
    );
    assert!(
        !patrol.boot(&markers, Vec3::ZERO, false, 0.01, 0.1),
        "0.01 is moving"
    );
    assert!(patrol.boot(&markers, Vec3::ZERO, false, 0.009, 0.25));
    assert!(patrol.is_patrolling());

    let mut disabled = state();
    disabled.auto_patrol = true;
    disabled.disable_stop_before_patrol = true;
    assert!(
        disabled.boot(&markers, Vec3::ZERO, false, 3.0, 0.0),
        "`macDisableStopBeforePatrol` starts it on the move"
    );
}

#[test]
fn a_puppet_record_gives_the_patrols_moving_ability_mask() {
    let record = Record::new(1, "SLeggedCharacterEntity").member(
        "SPuppetProperties",
        "ep_maPatrolMovingAbilities",
        RecordValue::Int(0xFFFF_FFFD),
    );
    let mut patrol = state();
    patrol.read_record(&record, &|_| None);
    assert_eq!(patrol.patrol_abilities, Some(0xFFFF_FFFD));
}

#[test]
fn an_auto_patrol_that_takes_over_a_scripts_patrol_ends_its_call() {
    let markers = chain(&[1, 2]);
    let mut patrol = state();
    patrol.auto_patrol = true;
    assert!(!patrol.boot(&markers, Vec3::ZERO, false, 3.0, 0.0));
    assert!(patrol.start_patrol(Some(e(1)), false, false, true, &markers));
    assert!(patrol.boot(&markers, Vec3::ZERO, false, 0.0, 0.1));
    assert!(patrol.take_latent_end());
}

#[test]
fn a_slow_walker_brakes_at_least_a_tenth_of_a_second_from_its_point() {
    // 5 m/s braking by 100 m/s^2: the braking way is 0.125 m, a tenth of a second is 0.5 m.
    assert!((braking_distance(5.0, 100.0) - 0.5).abs() < 1e-6);
    assert!((braking_distance(10.0, 20.0) - 2.5).abs() < 1e-6);
}

#[test]
fn a_walker_held_inside_a_tenth_of_a_second_of_its_stop_point_counts_as_there() {
    let markers = chain(&[1]);
    let mut patrol = state();
    assert!(patrol.start_patrol(Some(e(1)), false, false, false, &markers));
    assert!(!patrol.patrol_goal(&markers).unwrap().pass_through);
    // 0.4 m out at 5 m/s braking by 100: inside 0.5 m, outside the braking way of 0.125 m.
    assert!(!patrol.held_short(0.4, 5.0, 100.0));
    assert!(patrol.held_short(0.4, 0.0, 100.0));
}
