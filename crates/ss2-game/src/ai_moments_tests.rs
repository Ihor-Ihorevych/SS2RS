use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_cb::{
    Action, ActionKind as CbAction, ActionList, CharacterBehavior, Moment as CbMoment,
    MomentHandler as CbHandler, Term, TermKind as CbTerm,
};
use ss2_physics::query::QueryWorld;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::ai::{AiProfile, AttackKind};
use crate::behavior::CompiledBehavior;
use crate::behavior::tests::{action, sample_behavior};
use crate::brain::PuppetBrain;
use crate::enemy_attacks::{AttackTables, EnemyAttackProfile, MeleeAttack};
use crate::entities::GameplayWorld;
use crate::projectile::{DamageHit, DamageType, TargetId};

// ---- helpers -------------------------------------------------------------------------------------

fn list(moment: CbMoment, actions: Vec<Action>) -> ActionList {
    ActionList { moment, actions }
}

fn say(id: &str) -> CbAction {
    CbAction::PlaySound {
        id: id.into(),
        volume: 1.0,
        pitch: 1.0,
        pitch_random: 0.0,
    }
}

fn animation(id: &str) -> CbAction {
    CbAction::Animation {
        id: id.into(),
        move_during: false,
    }
}

/// The sample behaviour with a quiet behaviour-wide `Action` ("do nothing") and `extra` lists
/// added to the behaviour-wide handler.
fn behavior_with(extra: Vec<ActionList>) -> CharacterBehavior {
    let mut cb = sample_behavior();
    let mut lists = vec![list(
        CbMoment::Action,
        vec![action(CbAction::NoAction, 1.0)],
    )];
    lists.extend(extra);
    cb.handler = CbHandler { lists };
    cb
}

fn puppet_record(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn world_running(cb: &CharacterBehavior) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7)]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    });
    puppet.brain = Some(PuppetBrain {
        def: Arc::new(CompiledBehavior::compile(cb).unwrap()),
        attacks: AttackTables::default(),
    });
    (world, id)
}

fn tick(world: &mut GameplayWorld, players: &[Vec3], seconds: f32) {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    for _ in 0..(seconds * 60.0).round() as usize {
        let _ = world.think_ai(&physics, players, &profile, 1.0 / 60.0);
    }
}

/// Tick until the puppet takes its first foe, which comes after its reaction delay (T09-096), and
/// answer how long that took.
fn tick_until_foe(world: &mut GameplayWorld, id: EntityId, players: &[Vec3]) -> f32 {
    let mut waited = 0.0;
    while world.puppet(id).unwrap().blackboard.foe.is_none() {
        assert!(waited < 2.0, "no foe after {waited} s");
        tick(world, players, 1.0 / 60.0);
        waited += 1.0 / 60.0;
    }
    waited
}

const FOE: Vec3 = Vec3::new(30.0, 0.0, 0.0);

fn hit(world: &mut GameplayWorld, amount: f32) {
    let mut targets = world.damage_targets_mut();
    targets[0].receive_damage(DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::from_raw(19),
        dealer: TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn sounds(world: &mut GameplayWorld) -> Vec<String> {
    world
        .drain_sound_requests()
        .into_iter()
        .map(|s| s.scheme_id)
        .collect()
}

fn term(kind: CbTerm) -> Term {
    Term {
        not_true: false,
        kind,
    }
}

// ---- the log -------------------------------------------------------------------------------------

#[test]
fn the_last_damage_record_follows_the_burst_rule() {
    let mut log = MomentLog::default();
    log.record_hit(30, 70);
    log.record_hit(30, 40);
    assert_eq!(log.pending_hits(), 2);
    let hits = std::mem::take(&mut log.hits);
    log.apply_hit(hits[0], 1.0);
    log.apply_hit(hits[1], 1.2);
    // `behavior-validity-terms.md` test vector: 30 at t = 0 and 30 at t = 0.2 add up to 60.
    let r = log.health_record(40, 100, 1.2);
    assert_eq!((r.last_damage, r.accumulated), (30, 60));
    assert!(r.hit_this_instant);
    // A step later the same record is no longer "at this instant", the burst still counts.
    let r = log.health_record(40, 100, 1.3);
    assert!(!r.hit_this_instant);
    assert_eq!(r.accumulated, 60);
    // More than 0.25 s after the last hit the burst is over.
    assert_eq!(log.health_record(40, 100, 1.5).accumulated, 0);
    // The next hit starts a new burst.
    log.apply_hit(
        PendingHit {
            amount: 5,
            health_after: 35,
        },
        1.6,
    );
    assert_eq!(log.health_record(35, 100, 1.6).accumulated, 5);
}

#[test]
fn a_hit_that_took_nothing_is_not_kept_and_the_queue_is_bounded() {
    let mut log = MomentLog::default();
    log.record_hit(0, 50);
    log.record_hit(-3, 50);
    assert_eq!(log.pending_hits(), 0);
    for _ in 0..40 {
        log.record_hit(1, 50);
    }
    assert_eq!(log.pending_hits(), MAX_PENDING_HITS);
    log.discard_hits();
    assert_eq!(log.pending_hits(), 0);
}

// ---- the situation record ------------------------------------------------------------------------

fn env_for<'a>(exec: &'a ExecContext, players: &'a [Vec3]) -> MomentEnv<'a> {
    MomentEnv {
        now: 5.0,
        dt: 1.0 / 60.0,
        horizontal_distance: Some(10.0),
        melee_busy: 1.0,
        puppet_rnd: 0.5,
        think_multiplier: 1.0,
        exec,
        players,
        foe_position: players.first().copied(),
        candidate_seen: true,
        war: WarRing::default(),
    }
}

#[test]
fn the_foe_angle_is_measured_from_the_puppet_s_own_facing() {
    let (mut world, id) = world_running(&behavior_with(Vec::new()));
    let exec = ExecContext::default();
    let players = [Vec3::new(0.0, 0.0, -10.0)];
    {
        let puppet = world.puppet_mut(id).unwrap();
        puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    }
    let puppet = world.puppet(id).unwrap();
    let s = build_situation(puppet, None, -1.0, &env_for(&exec, &players));
    let (h, p) = s.foe_angle.unwrap();
    assert!(h.abs() < 1e-3 && p.abs() < 1e-3, "straight ahead: {h} {p}");
    // The foe to the puppet's left (the world's -X side when it faces -Z): positive heading.
    let s = build_situation(
        puppet,
        None,
        -1.0,
        &env_for(&exec, &[Vec3::new(-10.0, 0.0, 0.0)]),
    );
    assert!((s.foe_angle.unwrap().0 - 90.0).abs() < 1e-3);
    // Turn the puppet a quarter turn left: the same foe is now straight ahead.
    let quarter = ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let turned = world.puppet_mut(id).unwrap();
    turned.model_transform = ss2_core::math::Mat4::from_rotation_translation(quarter, Vec3::ZERO);
    let puppet = world.puppet(id).unwrap();
    let s = build_situation(
        puppet,
        None,
        -1.0,
        &env_for(&exec, &[Vec3::new(-10.0, 0.0, 0.0)]),
    );
    let (h, _) = s.foe_angle.unwrap();
    assert!(h.abs() < 1e-3, "straight ahead after the turn: {h}");
}

#[test]
fn the_ratios_follow_the_foe_and_the_distance_to_the_closest_player_is_filled() {
    let (mut world, id) = world_running(&behavior_with(Vec::new()));
    let exec = ExecContext::default();
    let players = [Vec3::new(0.0, 4.0, 3.0), Vec3::new(50.0, 0.0, 0.0)];
    let puppet = world.puppet(id).unwrap();
    let s = build_situation(puppet, None, 0.3, &env_for(&exec, &players));
    assert_eq!((s.area_ratio, s.distance_ratio), (-1.0, -1.0), "no foe");
    assert_eq!(s.foe_angle, None);
    assert_eq!(s.closest_player_distance, Some(5.0));
    world.puppet_mut(id).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(1));
    let puppet = world.puppet(id).unwrap();
    let s = build_situation(puppet, None, 0.3, &env_for(&exec, &players));
    assert_eq!(
        (s.area_ratio, s.distance_ratio),
        (0.0, 0.0),
        "a foe, no band"
    );
    assert!(s.has_foe && s.foe_is_player && s.foe_angle.is_some());
    let s = build_situation(puppet, None, 0.3, &env_for(&exec, &[]));
    assert_eq!(s.closest_player_distance, None, "no player at all");
}

// ---- the moments ---------------------------------------------------------------------------------

#[test]
fn born_and_the_first_begin_state_are_raised_once_at_the_first_tick() {
    let mut cb = behavior_with(vec![list(CbMoment::Born, vec![action(say("Born"), 1.0)])]);
    cb.states[0].handler = CbHandler {
        lists: vec![list(CbMoment::BeginState, vec![action(say("Begin"), 1.0)])],
    };
    let (mut world, id) = world_running(&cb);
    assert!(!world.puppet(id).unwrap().moments.is_booted());
    tick(&mut world, &[], 0.1);
    assert_eq!(sounds(&mut world), ["Begin", "Born"], "no foe needed");
    tick(&mut world, &[], 0.5);
    assert!(sounds(&mut world).is_empty(), "only once");
    assert!(world.puppet(id).unwrap().moments.is_booted());
}

#[test]
fn foe_assigned_is_raised_for_each_new_foe_and_the_first_one_thinks_at_once() {
    let cb = behavior_with(vec![list(
        CbMoment::FoeAssigned,
        vec![action(say("Sight"), 1.0)],
    )]);
    let (mut world, id) = world_running(&cb);
    tick(&mut world, &[], 0.1);
    assert!(sounds(&mut world).is_empty(), "no foe, no moment");
    // The foe manager sleeps a second when nobody was there to fight; then the player is seen,
    // and is no foe yet: the reaction delay (0.5 s, the behaviour gives none) comes first, and
    // the sight reaction with the foe.
    tick(&mut world, &[FOE], 0.8);
    assert!(sounds(&mut world).is_empty(), "still asleep");
    tick(&mut world, &[FOE], 0.3);
    assert!(sounds(&mut world).is_empty(), "still reacting");
    tick(&mut world, &[FOE], 0.4);
    assert_eq!(sounds(&mut world), ["Sight"]);
    tick(&mut world, &[FOE], 1.0);
    assert!(sounds(&mut world).is_empty(), "the same foe is not new");
    // Losing the foe and getting one again raises it again.
    world.puppet_mut(id).unwrap().blackboard.forget();
    tick(&mut world, &[], 1.0 / 60.0);
    assert!(sounds(&mut world).is_empty(), "nothing to assign");
    tick_until_foe(&mut world, id, &[FOE]);
    assert_eq!(sounds(&mut world), ["Sight"]);
}

#[test]
fn the_first_foe_s_think_at_once_waits_for_the_sight_behaviour_to_end() {
    let mut cb = behavior_with(vec![list(
        CbMoment::FoeAssigned,
        vec![action(
            CbAction::Wait {
                move_during: false,
                min_period: 0.5,
                max_period: 0.5,
            },
            1.0,
        )],
    )]);
    cb.states[0].land[1].handler = CbHandler {
        lists: vec![list(CbMoment::Action, vec![action(say("Act"), 1.0)])],
    };
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    // The wait, and not the 3 seconds of the `Middle` band after it.
    tick(&mut world, &[FOE], 0.8);
    assert_eq!(sounds(&mut world), ["Act"]);
}

#[test]
fn a_moment_that_starts_an_action_restarts_the_think_timer() {
    let cb = behavior_with(vec![list(
        CbMoment::FoeAssigned,
        vec![action(say("Sight"), 1.0)],
    )]);
    let (mut world, id) = world_running(&cb);
    let exec = ExecContext::default();
    let players = [FOE];
    let env = MomentEnv {
        horizontal_distance: Some(30.0),
        puppet_rnd: 0.5,
        think_multiplier: 1.0,
        ..env_for(&exec, &players)
    };
    let puppet = world.puppet_mut(id).unwrap();
    puppet.ai.attack_cooldown = 9.0;
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    raise_events(puppet, &env);
    // The first foe of its life: the next think point is immediate.
    assert_eq!(puppet.ai.attack_cooldown, 0.0);
    // A later foe: the reset leaves one think period of the `Middle` band (3 s) behind.
    puppet.blackboard.foe = None;
    raise_events(puppet, &env);
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    raise_events(puppet, &env);
    assert!((puppet.ai.attack_cooldown - 3.0).abs() < 1e-4);
    // A moment that starts nothing leaves the timer alone.
    puppet.ai.attack_cooldown = 1.5;
    puppet.blackboard.foe = None;
    raise_events(puppet, &env);
    assert_eq!(puppet.ai.attack_cooldown, 1.5);
}

#[test]
fn a_hit_raises_damage_with_the_health_as_the_hit_left_it() {
    // "Dropped below 50": the hit that takes 100 to 40 holds, one that takes it to 90 does not.
    let mut wound = action(animation("Wound"), 1.0);
    wound.term = Some(term(CbTerm::Health {
        observation: 2,
        value: 50,
        accumulative: false,
    }));
    let cb = behavior_with(vec![list(CbMoment::Damage, vec![wound])]);
    let (mut world, id) = world_running(&cb);
    tick(&mut world, &[FOE], 0.1);
    hit(&mut world, 10.0);
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().actions.animation(), None);
    hit(&mut world, 50.0);
    assert_eq!(world.puppet(id).unwrap().moments.pending_hits(), 1);
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert_eq!(
        world.puppet(id).unwrap().actions.animation(),
        Some("Wound"),
        "100 -> 90 -> 40"
    );
    assert_eq!(world.puppet(id).unwrap().moments.pending_hits(), 0);
}

#[test]
fn a_hit_during_a_running_animation_does_not_start_another_reaction() {
    // The `Action` moment of the band starts a long animation; a hit during it is not reacted to.
    let mut cb = behavior_with(vec![list(
        CbMoment::Damage,
        vec![action(say("Wound"), 1.0)],
    )]);
    cb.states[0].land[1].handler = CbHandler {
        lists: vec![list(
            CbMoment::Action,
            vec![action(animation("Threat"), 1.0)],
        )],
    };
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    assert!(world.puppet(id).unwrap().actions.is_busy());
    hit(&mut world, 5.0);
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert!(sounds(&mut world).is_empty(), "heard by nobody");
    assert_eq!(world.puppet(id).unwrap().moments.pending_hits(), 0);
}

#[test]
fn change_state_switches_at_the_next_move_with_end_and_begin_state() {
    let mut cb = behavior_with(Vec::new());
    cb.states[0].handler = CbHandler {
        lists: vec![list(CbMoment::EndState, vec![action(say("End"), 1.0)])],
    };
    cb.states[1].handler = CbHandler {
        lists: vec![list(CbMoment::BeginState, vec![action(say("Begin"), 1.0)])],
    };
    cb.states[0].land[1].handler = CbHandler {
        lists: vec![list(
            CbMoment::Action,
            vec![action(
                CbAction::ChangeState {
                    state: "Shooter".into(),
                },
                1.0,
            )],
        )],
    };
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    // The action asked for the state; the switch waits for the next move update.
    assert_eq!(world.puppet(id).unwrap().blackboard.state, 0);
    assert_eq!(world.puppet(id).unwrap().moments.desired_state(), Some(1));
    assert!(sounds(&mut world).is_empty());
    // The next tick, not the 3 seconds of the `Middle` band away.
    tick(&mut world, &[FOE], 1.0 / 60.0);
    let puppet = world.puppet(id).unwrap();
    assert_eq!(puppet.blackboard.state, 1);
    assert_eq!(puppet.moments.desired_state(), None);
    assert_eq!(sounds(&mut world), ["End", "Begin"]);
}

/// T09-020f: a state asked for while a generic action runs switches as soon as the action ends,
/// not a think period later.
#[test]
fn a_state_asked_for_during_an_action_switches_when_the_action_ends() {
    let mut cb = behavior_with(Vec::new());
    cb.states[0].land[1].handler = CbHandler {
        lists: vec![list(
            CbMoment::Action,
            vec![action(animation("Threat"), 1.0)],
        )],
    };
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    assert!(world.puppet(id).unwrap().actions.is_busy());
    let puppet = world.puppet_mut(id).unwrap();
    puppet.moments.request_state(1);
    puppet.ai.attack_cooldown = 9.0;
    let mut waited = 0.0;
    while world.puppet(id).unwrap().actions.is_busy() {
        assert_eq!(
            world.puppet(id).unwrap().blackboard.state,
            0,
            "not while busy"
        );
        assert!(waited < 8.0, "the animation never ended");
        tick(&mut world, &[FOE], 1.0 / 60.0);
        waited += 1.0 / 60.0;
    }
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().blackboard.state, 1);
    assert_eq!(world.puppet(id).unwrap().moments.desired_state(), None);
}

#[test]
fn a_picked_tool_raises_tool_picked_and_has_tool_holds_while_it_is_held() {
    // The civilians' behaviour: `ToolPicked` goes to `Shooter` (their `ThrowItem`) only with the
    // generic entity tool in hand.
    let has = |id: &str| Term {
        not_true: false,
        kind: CbTerm::HasTool(id.into()),
    };
    let to_shooter = || CbAction::ChangeState {
        state: "Shooter".into(),
    };
    let mut gated = action(to_shooter(), 1.0);
    gated.term = Some(has("GenericEntity"));
    let mut wrong_tool = action(to_shooter(), 1.0);
    wrong_tool.term = Some(has("GenericItem"));
    for (name, list_actions, expected) in [
        ("with the tool", vec![gated], Some(1)),
        ("another tool", vec![wrong_tool], None),
    ] {
        let cb = behavior_with(vec![list(CbMoment::ToolPicked, list_actions)]);
        let (mut world, id) = world_running(&cb);
        tick(&mut world, &[FOE], 0.5);
        // Nothing is picked: the moment is not raised.
        assert_eq!(world.puppet(id).unwrap().moments.desired_state(), None);
        world.puppet_mut(id).unwrap().moments.note_tool_picked();
        tick(&mut world, &[FOE], 0.1);
        assert_eq!(
            world.puppet(id).unwrap().blackboard.state,
            expected.unwrap_or(0),
            "{name}"
        );
    }
    // Once the tool is gone `HasTool` is false again, and the moment is not raised late.
    let mut gated = action(to_shooter(), 1.0);
    gated.term = Some(has("GenericEntity"));
    let cb = behavior_with(vec![list(CbMoment::ToolPicked, vec![gated])]);
    let (mut world, id) = world_running(&cb);
    let moments = &mut world.puppet_mut(id).unwrap().moments;
    moments.note_tool_picked();
    moments.note_picked_tool_gone();
    tick(&mut world, &[FOE], 0.1);
    assert_eq!(world.puppet(id).unwrap().moments.desired_state(), None);
}

#[test]
fn has_tool_sees_a_tool_the_puppet_holds_at_birth() {
    // T09-094: `CBAVTHasTool` asks the attached tools by id, the file's name; `Born` sees them.
    for (asked, expected) in [("NeanderthalClub", Some(1)), ("NeanderthalShield", None)] {
        let mut gated = action(
            CbAction::ChangeState {
                state: "Shooter".into(),
            },
            1.0,
        );
        gated.term = Some(Term {
            not_true: false,
            kind: CbTerm::HasTool(asked.into()),
        });
        let cb = behavior_with(vec![list(CbMoment::Born, vec![gated])]);
        let (mut world, id) = world_running(&cb);
        let club = crate::puppet_tools::test_spec("Tools/NeanderthalClub.ctl", "R_Hand");
        world
            .puppet_mut(id)
            .unwrap()
            .tools
            .take(club.into(), crate::puppet_tools::ToolState::Drawn);
        tick(&mut world, &[FOE], 0.1);
        assert_eq!(
            world.puppet(id).unwrap().blackboard.state,
            expected.unwrap_or(0),
            "{asked}"
        );
    }
}

#[test]
fn a_puppet_without_a_foe_raises_idle_every_one_to_two_seconds() {
    // T09-078: the brain with no foe thinks every 1 to 2 s and raises `Idle`.
    let cb = behavior_with(vec![list(CbMoment::Idle, vec![action(say("Idle"), 1.0)])]);
    let (mut world, _id) = world_running(&cb);
    tick(&mut world, &[], 5.0);
    let heard = sounds(&mut world);
    assert!(
        (3..=6).contains(&heard.len()),
        "every 1 to 2 s: {}",
        heard.len()
    );
}

#[test]
fn a_puppet_with_a_foe_raises_no_idle() {
    let cb = behavior_with(vec![list(CbMoment::Idle, vec![action(say("Idle"), 1.0)])]);
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    let _ = sounds(&mut world);
    tick(&mut world, &[FOE], 5.0);
    assert!(sounds(&mut world).is_empty(), "a foe: no Idle");
}

#[test]
fn the_idle_period_is_one_to_two_seconds_whatever_the_difficulty() {
    assert_eq!(super::idle_period(0.0), 1.0);
    assert_eq!(super::idle_period(1.0), 2.0);
    assert_eq!(super::idle_period(0.5), 1.5);
}

#[test]
fn the_players_death_raises_all_foes_died_and_loses_the_foe() {
    let cb = behavior_with(vec![list(
        CbMoment::AllFoesDied,
        vec![action(say("Won"), 1.0)],
    )]);
    let (mut world, id) = world_running(&cb);
    tick_until_foe(&mut world, id, &[FOE]);
    world.player_died();
    tick(&mut world, &[], 1.0 / 60.0);
    assert_eq!(sounds(&mut world), ["Won"]);
    assert_eq!(world.puppet(id).unwrap().blackboard.foe, None);
    // A puppet with no foe has nobody to see die.
    world.player_died();
    tick(&mut world, &[], 0.1);
    assert!(sounds(&mut world).is_empty());
}

#[test]
fn a_moment_from_an_event_can_fire_a_blow() {
    let cb = behavior_with(vec![list(
        CbMoment::Damage,
        vec![action(CbAction::Melee { id: "Slash".into() }, 1.0)],
    )]);
    let (mut world, id) = world_running(&cb);
    world
        .puppet_mut(id)
        .unwrap()
        .brain
        .as_mut()
        .unwrap()
        .attacks = AttackTables {
        melee: vec![(
            "Slash".into(),
            MeleeAttack {
                range: 3.0,
                damage: 15.0,
            },
        )],
        shoot: Vec::new(),
        ..AttackTables::default()
    };
    let near = Vec3::new(2.0, 0.0, 0.0);
    tick(&mut world, &[near], 0.1);
    hit(&mut world, 5.0);
    let physics = QueryWorld::new();
    // T09-087: the blow is the swing's, it lands when the (stand-in) swing is half over, not at
    // the moment that started it.
    let first = world.think_ai(&physics, &[near], &AiProfile::default(), 1.0 / 60.0);
    assert!(first.is_empty(), "{first:?}");
    let mut events = Vec::new();
    for _ in 0..90 {
        events.extend(world.think_ai(&physics, &[near], &AiProfile::default(), 1.0 / 60.0));
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e.kind, AttackKind::Melee { damage } if damage == 15.0)),
        "{events:?}"
    );
}

#[test]
fn the_same_events_run_the_same_way_twice() {
    let cb = behavior_with(vec![
        list(CbMoment::FoeAssigned, vec![action(say("Sight"), 1.0)]),
        list(
            CbMoment::Damage,
            vec![action(say("A"), 1.0), action(say("B"), 1.0)],
        ),
    ]);
    let run = || {
        let (mut world, id) = world_running(&cb);
        let mut out = Vec::new();
        for i in 0..40 {
            tick(&mut world, &[FOE], 0.1);
            if i % 3 == 0 {
                hit(&mut world, 2.0);
            }
            out.extend(sounds(&mut world));
        }
        (out, world.puppet(id).unwrap().ai.attack_cooldown)
    };
    assert_eq!(run(), run());
}

// ---- the real install ----------------------------------------------------------------------------

fn level_name(l: crate::action_select::HandlerLevel) -> &'static str {
    match l {
        crate::action_select::HandlerLevel::Instance => "instance",
        crate::action_select::HandlerLevel::Band => "band",
        crate::action_select::HandlerLevel::State => "state",
        crate::action_select::HandlerLevel::Behaviour => "behaviour",
    }
}

/// Whether the brain raises `moment` at `level` now (module docs table) and, for the "before"
/// column, whether T09-044 did (`Action` only).
fn raised_now(moment: Moment, level: crate::action_select::HandlerLevel) -> bool {
    use crate::action_select::HandlerLevel::{Band, Behaviour, State};
    match moment {
        Moment::Action => matches!(level, Band | State | Behaviour),
        Moment::BeginState
        | Moment::EndState
        | Moment::Born
        | Moment::AllFoesDied
        | Moment::StartRiding
        | Moment::StopRiding => matches!(level, State | Behaviour),
        Moment::FoeAssigned | Moment::Damage => matches!(level, State | Behaviour),
        _ => false,
    }
}

/// Data-gated: how many handler lists, and actions in them, of the 82 retail `.cb` files the
/// brain reaches now, against before T09-079 (the `Action` moment alone). Prints the table.
#[test]
fn every_real_moment_list_is_counted_as_reachable_or_not() {
    use crate::action_select::HandlerLevel;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let paths = crate::behavior::tests::all_cb_files(&vfs);
    assert_eq!(paths.len(), 82);
    // (moment, level) -> (lists, actions)
    let mut counts: BTreeMap<(String, &'static str), (usize, usize)> = BTreeMap::new();
    let mut tally =
        |moment: Moment,
         level: HandlerLevel,
         lists: &crate::action_select::MomentHandler<crate::enemy_attacks::AttackAction>| {
            for l in lists.lists.iter().filter(|l| l.moment == moment) {
                let e = counts
                    .entry((format!("{moment:?}"), level_name(level)))
                    .or_default();
                e.0 += 1;
                e.1 += l.actions.len();
            }
        };
    let moments = [
        Moment::Action,
        Moment::Idle,
        Moment::Damage,
        Moment::FoeAssigned,
        Moment::BeginState,
        Moment::EndState,
        Moment::Born,
        Moment::AllFoesDied,
        Moment::ToolPicked,
        Moment::StartRiding,
        Moment::StopRiding,
        Moment::Empty,
    ];
    for path in &paths {
        let def = crate::behavior::load(&vfs, path.as_str()).unwrap();
        for m in moments {
            tally(m, HandlerLevel::Behaviour, &def.handler);
            for s in &def.states {
                tally(m, HandlerLevel::State, &s.handler);
                for medium in ss2_format_cb::Medium::ALL {
                    for b in s.bands(medium) {
                        tally(m, HandlerLevel::Band, &b.handler);
                    }
                }
            }
        }
    }
    let (mut before, mut now, mut total) = ((0, 0), (0, 0), (0, 0));
    let mut table = String::new();
    for ((moment, level), (lists, actions)) in &counts {
        let m = moments
            .into_iter()
            .find(|m| format!("{m:?}") == *moment)
            .unwrap();
        let l = match *level {
            "band" => HandlerLevel::Band,
            "state" => HandlerLevel::State,
            _ => HandlerLevel::Behaviour,
        };
        let reach_before = m == Moment::Action;
        let reach_now = raised_now(m, l);
        table.push_str(&format!(
            "{moment:<12} {level:<10} lists {lists:>4} actions {actions:>4}  before {reach_before:<5} now {reach_now}\n"
        ));
        total = (total.0 + lists, total.1 + actions);
        if reach_before {
            before = (before.0 + lists, before.1 + actions);
        }
        if reach_now {
            now = (now.0 + lists, now.1 + actions);
        }
    }
    eprintln!(
        "{table}reachable handler lists (actions): before {} ({}), now {} ({}), of {} ({})",
        before.0, before.1, now.0, now.1, total.0, total.1
    );
    // `behavior-action-choice.md` section 3: 171 behaviour-wide, 61 state and 321 band lists; of
    // the event ones, `Idle` (T09-078), `ToolPicked` (raised by a character that picks an entity up,
    // T09-175, not by this census) stays unreached; the two riding moments are raised when a
    // puppet gets on or off a ride (T09-523).
    assert_eq!(before.0, 384);
    assert_eq!(now.0, 384 + 51 + 53 + 14 + 11 + 3 + 3 + 5 + 3 + 2 + 2);
    assert_eq!(counts[&("Damage".to_string(), "behaviour")].0, 51);
    assert_eq!(counts[&("FoeAssigned".to_string(), "behaviour")].0, 53);
}

/// Data-gated: every event moment is raised, many times and under several health records, on a
/// puppet of each of the 82 real behaviours, and the actions it starts are counted by class. Shows
/// that the real lists run (the wound animations, the sight sounds) and nothing panics or hangs.
#[test]
fn every_real_event_moment_runs_on_every_real_behavior() {
    use crate::action_select::HealthRecord;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let paths = crate::behavior::tests::all_cb_files(&vfs);
    let exec = ExecContext {
        horizontal_distance: Some(20.0),
        reach_distance: Some(20.0),
        melee_slack: 1.0,
        now: 10.0,
        closest_player: Some(0),
        mover_is_area: true,
        legged: true,
        forward: Vec3::NEG_Z,
        foe_direction: Some(Vec3::NEG_Z),
        nominal_speed: 4.0,
        melee_busy: 1.0,
        foe_visible: true,
        foe_distance: Some(20.0),
        turn_time: 0.0,
        look_speed: 0.0,
        aiming: Default::default(),
        foe_angle_deg: Some(0.0),
        model: ss2_core::math::Mat4::IDENTITY,
        foe_body: None,
        puppet_rnd: 0.5,
        ..ExecContext::default()
    };
    let players = [Vec3::new(0.0, 0.0, -20.0)];
    let env = MomentEnv {
        now: 10.0,
        dt: 1.0 / 60.0,
        horizontal_distance: Some(20.0),
        melee_busy: 1.0,
        puppet_rnd: 0.5,
        think_multiplier: 1.0,
        exec: &exec,
        players: &players,
        foe_position: players.first().copied(),
        candidate_seen: true,
        war: WarRing::default(),
    };
    let moments = [
        Moment::BeginState,
        Moment::EndState,
        Moment::Born,
        Moment::FoeAssigned,
        Moment::Damage,
        Moment::AllFoesDied,
    ];
    let mut started: BTreeMap<String, usize> = BTreeMap::new();
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut raised = 0;
    for path in &paths {
        let def = Arc::new(crate::behavior::load(&vfs, path.as_str()).unwrap());
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(7)]);
        let id = report.entities[0].1.unwrap();
        let state_count = def.states.len();
        for state in 0..state_count {
            for moment in moments {
                for health in [30, 60, 95] {
                    for draw in 0..12 {
                        let puppet = world.puppet_mut(id).unwrap();
                        puppet.brain = Some(PuppetBrain {
                            def: def.clone(),
                            attacks: AttackTables::default(),
                        });
                        puppet.blackboard = crate::ai::Blackboard::default();
                        puppet.blackboard.state = state as u16;
                        puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
                        puppet.blackboard.action_rng =
                            Some(crate::action_select::ActionRng::for_key(draw));
                        puppet.actions = crate::action_run::ActionRunner::for_key(draw);
                        let record = HealthRecord {
                            health,
                            nominal: 100,
                            last_damage: 10,
                            accumulated: 40,
                            hit_this_instant: true,
                        };
                        let ok = raise(puppet, moment, Some(record), &env);
                        raised += 1;
                        if ok {
                            *started.entry(format!("{moment:?}")).or_default() += 1;
                            if let Some(a) = puppet.actions.animation() {
                                *classes.entry(format!("animation {a}")).or_default() += 1;
                            }
                            *classes.entry(format!("sounds for {moment:?}")).or_default() +=
                                puppet.actions.take_sounds().len();
                        }
                    }
                }
            }
        }
    }
    eprintln!("{raised} moments raised; started by moment: {started:?}");
    let animations = classes
        .keys()
        .filter(|k| k.starts_with("animation"))
        .count();
    eprintln!("{classes:?}");
    eprintln!(
        "{animations} distinct animations started; sounds: {:?}",
        classes
            .iter()
            .filter(|(k, _)| k.starts_with("sounds"))
            .collect::<Vec<_>>()
    );
    for m in ["BeginState", "FoeAssigned", "Damage"] {
        assert!(
            started.get(m).copied().unwrap_or(0) > 0,
            "{m} never started anything"
        );
    }
    assert!(animations >= 3);
}

#[test]
fn the_world_counts_the_puppets_with_a_foe_once_per_second() {
    // A war-measure term holds once a second of history shows a puppet with a foe.
    let mut wound = action(say("Roar"), 1.0);
    wound.term = Some(term(CbTerm::WarMeasure {
        measure: 1,
        past_period: 1.0,
    }));
    let cb = behavior_with(vec![list(CbMoment::Damage, vec![wound])]);
    let (mut world, _) = world_running(&cb);
    tick(&mut world, &[FOE], 0.5);
    hit(&mut world, 2.0);
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert!(
        sounds(&mut world).is_empty(),
        "no second has been counted yet"
    );
    tick(&mut world, &[FOE], 1.0);
    hit(&mut world, 2.0);
    tick(&mut world, &[FOE], 1.0 / 60.0);
    assert_eq!(
        sounds(&mut world),
        ["Roar"],
        "one puppet had a foe at t = 1 s"
    );
}

/// T09-523: a puppet that gets on a ride hears `StartRiding` and one that gets off hears
/// `StopRiding` (the HellChick and the sci-fi commander change their state on them).
#[test]
fn getting_on_and_off_a_ride_raises_start_riding_and_stop_riding() {
    const RIDE: &str = "Content/Test/Ride.ep";
    let change = |state: &str| {
        vec![action(
            CbAction::ChangeState {
                state: state.into(),
            },
            1.0,
        )]
    };
    let cb = behavior_with(vec![
        list(CbMoment::StartRiding, change("Shooter")),
        list(CbMoment::StopRiding, change("Default")),
    ]);
    let (mut world, rider) = world_running(&cb);
    world.set_ride_profile(
        RIDE,
        crate::rides::RideProfile {
            seats: vec![crate::rides::Seat {
                name: "Seat".into(),
                ..crate::rides::Seat::default()
            }],
            kind: crate::rides::RideKind::Other,
            camera: crate::rides::RideCamera::named(""),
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
    let report = world.spawn_records(&[puppet_record(8).member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )]);
    let ride = report.entities[0].1.unwrap();
    // Walking: nothing is raised.
    tick(&mut world, &[FOE], 3.0);
    assert_eq!(world.puppet(rider).unwrap().blackboard.state, 0);
    assert_eq!(world.puppet(rider).unwrap().moments.desired_state(), None);
    // Getting on starts the state the behaviour names.
    assert!(world.board(rider, ride, 0));
    // (A puppet with no foe applies a state it asked for at its next think point.)
    tick(&mut world, &[FOE], 6.0);
    assert_eq!(world.puppet(rider).unwrap().blackboard.state, 1);
    // Getting off ends it; the moment is raised once, not on every tick.
    assert!(world.leave_ride(rider).is_some());
    tick(&mut world, &[FOE], 6.0);
    assert_eq!(world.puppet(rider).unwrap().blackboard.state, 0);
}

/// T09-523: a change that is undone before the brain heard it raises nothing.
#[test]
fn a_ride_change_undone_before_it_is_heard_raises_nothing() {
    let mut moments = MomentLog::default();
    moments.note_riding(true);
    moments.note_riding(false);
    assert_eq!(moments.ride_change, None);
    moments.note_riding(true);
    assert_eq!(moments.ride_change, Some(true));
}

#[test]
fn an_order_for_a_named_moment_leaves_a_puppet_without_a_handler_its_brain() {
    let (mut world, id) = world_running(&behavior_with(Vec::new()));
    let exec = ExecContext::default();
    let puppet = world.puppet_mut(id).unwrap();
    assert!(puppet.brain.is_some() && puppet.script.instance.is_none());
    puppet.script.forced_moment = Some("Missing".to_string());
    assert_eq!(raise_forced(puppet, &env_for(&exec, &[])), None);
    assert!(puppet.brain.is_some(), "the brain stays");
    assert!(puppet.script.forced_moment.is_none(), "the order is spent");
}
