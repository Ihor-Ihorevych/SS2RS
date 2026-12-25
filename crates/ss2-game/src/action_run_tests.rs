use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_cb::{
    ActionKind as CbAction, CharacterBehavior, LocalMoveAction, Moment as CbMoment, Term,
    TermKind as CbTerm,
};
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::ai::{AiProfile, AttackKind};
use crate::behavior::CompiledBehavior;
use crate::behavior::tests::{action, handler, sample_behavior};
use crate::enemy_attacks::{AttackTables, MeleeAttack};
use crate::entities::GameplayWorld;

// ---- helpers -------------------------------------------------------------------------------------

fn tables() -> AttackTables {
    AttackTables {
        melee: vec![(
            "Slash".into(),
            MeleeAttack {
                range: 3.0,
                damage: 15.0,
            },
        )],
        shoot: Vec::new(),
        ..AttackTables::default()
    }
}

fn brain_of(cb: &CharacterBehavior) -> PuppetBrain {
    PuppetBrain {
        def: Arc::new(CompiledBehavior::compile(cb).unwrap()),
        attacks: tables(),
    }
}

/// A behaviour whose behaviour-wide `Action` handler holds just `kind`, and the table index of it.
fn brain_with(kind: CbAction) -> (PuppetBrain, u32) {
    let mut cb = sample_behavior();
    cb.handler = handler(CbMoment::Action, vec![action(kind, 1.0)]);
    let brain = brain_of(&cb);
    // The behaviour-wide handler is compiled first: its action is table entry 0.
    (brain, 0)
}

fn list_of(members: Vec<ss2_format_cb::Action>) -> CbAction {
    CbAction::List {
        name: "test".into(),
        actions: members,
    }
}

fn animation(id: &str) -> CbAction {
    CbAction::Animation {
        id: id.into(),
        move_during: false,
    }
}

fn ctx() -> ExecContext {
    ExecContext {
        horizontal_distance: Some(2.0),
        reach_distance: Some(2.0),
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
        foe_distance: Some(2.0),
        turn_time: 0.0,
        look_speed: 0.0,
        aiming: Default::default(),
        foe_angle_deg: Some(0.0),
        model: ss2_core::math::Mat4::IDENTITY,
        foe_body: None,
        puppet_rnd: 0.5,
        ..ExecContext::default()
    }
}

fn runner() -> ActionRunner {
    ActionRunner::for_key(42)
}

fn start(r: &mut ActionRunner, brain: &PuppetBrain, i: u32, c: &ExecContext) -> Option<Executed> {
    r.start(brain, i, c, &Situation::default())
}

/// Tick `r` for `seconds` in 1/60 s steps.
fn run_for(r: &mut ActionRunner, brain: &PuppetBrain, c: &ExecContext, seconds: f32) -> Vec<Tick> {
    let mut c = *c;
    let mut out = Vec::new();
    for _ in 0..(seconds * 60.0).round() as usize {
        c.now += 1.0 / 60.0;
        out.push(r.tick(Some(brain), &c, 1.0 / 60.0));
    }
    out
}

// ---- the abilities mask -------------------------------------------------------------------------

#[test]
fn the_moving_abilities_change_is_or_add_and_not_remove() {
    // `behavior-action-classes.md` test vectors: 7 with add 0 / remove 40 stays 7, 1 with add 2 /
    // remove 1 becomes 2, and the stored 40 takes strafing and backing off away.
    let m = AbilityMask::default().changed(0, 40);
    assert_eq!(m.apply(7), 7);
    assert_eq!(m.apply(1 | 8 | 32), 1);
    let m = AbilityMask::default().changed(2, 1);
    assert_eq!(m.apply(1), 2);
    // Two actions in a row equal applying them one after the other.
    let both = AbilityMask::default().changed(2, 1).changed(32, 2);
    for a in [0u32, 1, 3, 7, 63] {
        let step = (a | 2) & !1;
        let step = (step | 32) & !2;
        assert_eq!(both.apply(a), step, "abilities {a}");
    }
}

// ---- instant actions ----------------------------------------------------------------------------

#[test]
fn emotion_and_shield_are_set_and_reset_at_their_auto_off_time() {
    let (brain, i) = brain_with(CbAction::Emotion {
        emotion: 0,
        auto_off_time: 2.0,
    });
    let mut r = runner();
    assert_eq!(start(&mut r, &brain, i, &ctx()), Some(Executed::Handled));
    assert_eq!(r.status.emotion, 0);
    assert!(!r.is_busy(), "an instant action");
    run_for(&mut r, &brain, &ctx(), 1.5);
    assert_eq!(r.status.emotion, 0, "still frightened at 1.5 s");
    let later = ExecContext { now: 11.5, ..ctx() };
    run_for(&mut r, &brain, &later, 1.0);
    assert_eq!(r.status.emotion, EMOTION_NORMAL, "back to normal after 2 s");

    let (brain, i) = brain_with(CbAction::ShieldStatus {
        status: 1,
        auto_off_time: -1.0,
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    run_for(&mut r, &brain, &ctx(), 30.0);
    assert_eq!(r.status.shield, 1, "-1 means it never goes off");
}

#[test]
fn emotion_and_shield_refuse_a_puppet_that_is_not_legged() {
    for kind in [
        CbAction::Emotion {
            emotion: 1,
            auto_off_time: -1.0,
        },
        CbAction::ShieldStatus {
            status: 1,
            auto_off_time: -1.0,
        },
    ] {
        let (brain, i) = brain_with(kind);
        let mut r = runner();
        let c = ExecContext {
            legged: false,
            ..ctx()
        };
        assert_eq!(start(&mut r, &brain, i, &c), None);
        assert_eq!(r.status, PuppetStatus::default());
    }
}

#[test]
fn crouch_stop_moving_and_the_abilities_change_act_at_once() {
    let (brain, i) = brain_with(CbAction::Crouch);
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(r.status.desired_tempo, Some([0.0, -1.0, 0.0]));

    let (brain, i) = brain_with(CbAction::StopMoving);
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    let t = r.tick(Some(&brain), &ctx(), 1.0 / 60.0);
    assert_eq!(t.movement, Movement::Halt, "the tick after stands still");
    let t = r.tick(Some(&brain), &ctx(), 1.0 / 60.0);
    assert_eq!(t.movement, Movement::Free, "only that tick");

    let (brain, i) = brain_with(CbAction::ChangeMovingAbilities {
        to_add: 0,
        to_remove: 40,
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(r.status.abilities.apply(0b111_111), 0b010_111);
}

#[test]
fn a_tactic_is_dropped_and_taken_up_again() {
    let (mut world, id) = world_doing(CbAction::NoAction, 0.0);
    let puppet = world.puppet_mut(id).unwrap();
    puppet.patrol.default_tactic = Some(id);
    puppet.patrol.desired_tactic = Some(id);
    puppet.blackboard.set_tactic(1.0);
    for (kind, wanted) in [
        (CbAction::StopUsingTactic, None),
        (CbAction::ReuseTactic, Some(id)),
    ] {
        let (brain, i) = brain_with(kind);
        assert!(start(&mut puppet.actions, &brain, i, &ctx()).is_some());
        assert!(!puppet.actions.is_busy());
        let _ = apply_effects(puppet, &[], 2.0);
        assert_eq!(puppet.patrol.desired_tactic, wanted);
        // The first ends the tactic's mover: the band chooses one again.
        assert_ne!(
            puppet.blackboard.mover_reason,
            crate::ai::MoverReason::Tactic
        );
    }
}

#[test]
fn a_throw_of_the_picked_tool_asks_the_world_for_it() {
    let (brain, i) = brain_with(CbAction::ThrowPickedTool {
        id: "ThrowItem".into(),
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert!(!r.is_busy());
    assert_eq!(r.status, PuppetStatus::default());
    assert_eq!(
        r.take_effects(),
        vec![WorldEffect::ThrowPicked("ThrowItem".into())]
    );
}

#[test]
fn play_sound_raises_a_scheme_request_and_an_empty_id_says_nothing() {
    let (brain, i) = brain_with(CbAction::PlaySound {
        id: "Sight".into(),
        volume: 1.0,
        pitch: 1.0,
        pitch_random: 0.0,
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    r.stamp_sounds(
        EntityId::from_u64(5),
        Vec3::new(1.0, 2.0, 3.0),
        Some("content/test/kleer.ep"),
    );
    let sounds = r.take_sounds();
    assert_eq!(sounds.len(), 1);
    assert_eq!(sounds[0].scheme_id, "Sight");
    assert_eq!(sounds[0].position, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(
        sounds[0].params_path.as_deref(),
        Some("content/test/kleer.ep")
    );
    assert!(r.take_sounds().is_empty(), "drained");

    let (brain, i) = brain_with(CbAction::PlaySound {
        id: String::new(),
        volume: 1.0,
        pitch: 1.0,
        pitch_random: 0.0,
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert!(r.take_sounds().is_empty());
}

#[test]
fn foe_control_actions_raise_their_effects() {
    let (brain, i) = brain_with(CbAction::LoseFoe);
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(r.take_effects(), [WorldEffect::LoseFoe]);

    let (brain, i) = brain_with(CbAction::ForcePlayerFoe {
        hostility: 6,
        auto_off_time: -1.0,
    });
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(
        r.take_effects(),
        [WorldEffect::ForceFoe {
            player: 0,
            hostility: 6,
            auto_off: -1.0
        }]
    );
    let none = ExecContext {
        closest_player: None,
        ..ctx()
    };
    assert_eq!(
        start(&mut r, &brain, i, &none),
        None,
        "no player: the action fails"
    );

    let (brain, i) = brain_with(CbAction::PlayerAssigning {
        allow_player: false,
        allow_non_player: true,
    });
    let mut r = runner();
    assert!(r.foe.allow_player);
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert!(!r.foe.allow_player, "players are no foes now");
    assert!(r.foe.allow_non_player);
}

#[test]
fn run_over_and_leap_without_their_record_are_refused() {
    for kind in [
        CbAction::RunOverFoe {
            id: "RunOverFoe".into(),
            time_min: 1.0,
            time_max: 1.0,
            run_through_distance: 5.0,
        },
        CbAction::LeapOntoFoe { id: "Jump".into() },
    ] {
        let (brain, i) = brain_with(kind);
        assert!(handles(brain.def.action(i).unwrap()));
        assert_eq!(
            brain::execute_in(&brain, i, &ctx(), &mut runner(), &Situation::default()),
            None
        );
    }
}

#[test]
fn a_leap_with_its_record_takes_off_towards_the_foe() {
    let (mut brain, i) = brain_with(CbAction::LeapOntoFoe { id: "Jump".into() });
    brain.attacks.leaps.push((
        "Jump".into(),
        crate::charge::LeapRecord {
            animation: "empty".into(),
            forward: 1.5,
            up: 0.5,
            damage: 20.0,
            damage_type: crate::projectile::DamageType::Punch,
            kick_impulse: 0.0,
            launch_heading: 0.0,
            launch_pitch: 0.0,
            run_away: 1.0,
            wait_after: 0.0,
            rotate: false,
            after_animation: String::new(),
            after_probability: 0.0,
        },
    ));
    let c = ExecContext {
        foe_point: Some(Vec3::new(0.0, 0.0, -6.0)),
        ..ctx()
    };
    let mut r = runner();
    assert!(brain::execute_in(&brain, i, &c, &mut r, &Situation::default()).is_some());
    let tick = r.tick(Some(&brain), &c, 0.1);
    assert!(
        matches!(tick.movement, Movement::Leap { up: Some(up), .. } if up > 0.0),
        "{tick:?}"
    );
    assert!(tick.blocking);
}

// ---- latent behaviours --------------------------------------------------------------------------

/// A model with the clips `Wound1` (0.5 s) and `Wound2` (1.5 s) and a scheme that maps `Wound` to
/// both (weights 1 and 3); a term the model lacks is `Gone`.
fn wound_table() -> SharedClips {
    use crate::model_clips::{ClipAlternative, ClipTable};
    let alt = |weight, clip: &str, seconds| ClipAlternative {
        weight,
        clip: clip.into(),
        seconds,
        blasts: Vec::new(),
    };
    Arc::new(ClipTable::from_resolved([
        (
            "Wound".to_string(),
            vec![alt(1, "Wound1", Some(0.5)), alt(3, "Wound2", Some(1.5))],
        ),
        ("Gone".to_string(), vec![alt(1, "Gone", None)]),
    ]))
}

#[test]
fn a_scripted_animation_lasts_its_real_length_and_plays_the_drawn_clip() {
    let (brain, i) = brain_with(animation("Wound"));
    let mut seen = std::collections::BTreeMap::new();
    for key in 0..40_u64 {
        let mut r = ActionRunner::for_key(key);
        r.set_clips(Some(wound_table()));
        assert!(start(&mut r, &brain, i, &ctx()).is_some());
        let clip = r.animation().unwrap().to_string();
        let expected = if clip == "Wound1" { 0.5 } else { 1.5 };
        let ticks = run_for(&mut r, &brain, &ctx(), 2.0);
        let blocked = ticks.iter().take_while(|t| t.blocking).count();
        let frames = expected * 60.0;
        assert!(
            (blocked as f32 - frames).abs() <= 2.0,
            "{clip}: {blocked} blocked ticks, expected about {frames}"
        );
        *seen.entry(clip).or_insert(0) += 1;
    }
    // Weights 1 : 3 over 40 puppets: both clips come up, the heavier one more often.
    assert!(
        seen["Wound1"] > 0 && seen["Wound2"] > seen["Wound1"],
        "{seen:?}"
    );
}

#[test]
fn a_clip_the_model_lacks_or_an_id_it_did_not_resolve_is_refused() {
    for id in ["Gone", "Never resolved"] {
        let (brain, i) = brain_with(animation(id));
        let mut r = runner();
        r.set_clips(Some(wound_table()));
        assert_eq!(start(&mut r, &brain, i, &ctx()), None, "{id}");
        assert!(!r.is_busy());
    }
}

#[test]
fn an_animation_blocks_thinking_and_stops_the_puppet_for_its_length() {
    let (brain, i) = brain_with(animation("Sight"));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert!(r.is_busy());
    assert_eq!(r.animation(), Some("Sight"));
    let ticks = run_for(&mut r, &brain, &ctx(), 2.0);
    let blocked = ticks.iter().take_while(|t| t.blocking).count();
    assert!(
        (58..=60).contains(&blocked),
        "{blocked} blocked ticks for a {ANIMATION_STAND_IN_SECONDS} s clip"
    );
    assert!(
        ticks
            .iter()
            .take(blocked)
            .all(|t| t.movement == Movement::Halt)
    );
    assert_eq!(ticks.iter().filter(|t| t.finished).count(), 1);
    assert!(!r.is_busy());
    assert_eq!(r.animation(), None);
}

#[test]
fn a_wait_lasts_a_drawn_time_and_moves_only_when_asked_to() {
    for (move_during, expect) in [(false, Movement::Halt), (true, Movement::Free)] {
        let (brain, i) = brain_with(CbAction::Wait {
            move_during,
            min_period: 0.5,
            max_period: 1.5,
        });
        let mut lengths = Vec::new();
        for key in 0..8 {
            let mut r = ActionRunner::for_key(key);
            assert!(start(&mut r, &brain, i, &ctx()).is_some());
            let ticks = run_for(&mut r, &brain, &ctx(), 2.0);
            let blocked = ticks.iter().take_while(|t| t.blocking).count();
            assert!(
                ticks.iter().take(blocked).all(|t| t.movement == expect),
                "move_during {move_during}"
            );
            lengths.push(blocked as f32 / 60.0);
        }
        assert!(
            lengths.iter().all(|&l| (0.45..=1.55).contains(&l)),
            "{lengths:?}"
        );
        assert!(
            lengths.iter().any(|&l| (l - lengths[0]).abs() > 0.05),
            "the draw differs between puppets: {lengths:?}"
        );
    }
}

#[test]
fn a_list_runs_its_members_in_order_and_waits_for_the_latent_ones() {
    // [change state (instant), animation (latent), emotion (instant, after the wait)].
    let members = vec![
        action(
            CbAction::ChangeState {
                state: "Shooter".into(),
            },
            1.0,
        ),
        action(animation("Happy_Jump"), 1.0),
        action(
            CbAction::Emotion {
                emotion: 3,
                auto_off_time: -1.0,
            },
            1.0,
        ),
    ];
    let (brain, i) = brain_with(list_of(members));
    let mut r = runner();
    assert_eq!(start(&mut r, &brain, i, &ctx()), Some(Executed::Handled));
    // The first member ran at once, the animation is playing, the emotion is still to come.
    assert_eq!(r.take_started(), [Executed::ChangeState(1)]);
    assert!(r.is_busy());
    assert_eq!(r.animation(), Some("Happy_Jump"));
    assert_eq!(r.status.emotion, EMOTION_NORMAL);
    let ticks = run_for(&mut r, &brain, &ctx(), 0.5);
    assert!(ticks.iter().all(|t| t.blocking && !t.finished));
    assert_eq!(r.status.emotion, EMOTION_NORMAL);
    let ticks = run_for(&mut r, &brain, &ctx(), 0.7);
    assert!(ticks.iter().any(|t| t.finished), "the list ended");
    assert_eq!(r.status.emotion, 3, "the member after the animation ran");
    assert!(!r.is_busy());
}

#[test]
fn a_list_skips_a_member_whose_term_fails_and_one_that_is_refused() {
    let foe_is_player = |not_true| Term {
        not_true,
        kind: CbTerm::FoeIsPlayer,
    };
    let mut skipped = action(CbAction::LoseFoe, 1.0);
    skipped.term = Some(foe_is_player(false)); // the situation has no foe: fails
    let mut taken = action(CbAction::Die, 1.0);
    taken.term = Some(foe_is_player(true)); // negated: holds
    let members = vec![
        skipped,
        // Refused for a puppet that is not legged: the walk goes on.
        action(
            CbAction::Emotion {
                emotion: 0,
                auto_off_time: -1.0,
            },
            1.0,
        ),
        action(CbAction::Crouch, 1.0),
        taken,
    ];
    let (brain, i) = brain_with(list_of(members));
    let mut r = runner();
    let c = ExecContext {
        legged: false,
        ..ctx()
    };
    assert!(start(&mut r, &brain, i, &c).is_some());
    assert_eq!(r.take_effects(), [WorldEffect::Die], "no LoseFoe");
    assert_eq!(r.status.emotion, EMOTION_NORMAL, "the emotion was refused");
    assert_eq!(r.status.desired_tempo, Some([0.0, -1.0, 0.0]));
    assert!(!r.is_busy(), "every member was instant");
}

#[test]
fn a_melee_member_swings_and_keeps_the_list_waiting_until_the_swing_ends() {
    let members = vec![
        action(CbAction::Melee { id: "Slash".into() }, 1.0),
        action(CbAction::Crouch, 1.0),
    ];
    let (brain, i) = brain_with(list_of(members));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    // Nothing hurts when the swing starts (T09-087): the blow is the animation's.
    assert!(r.take_started().is_empty());
    assert!(r.status.desired_tempo.is_none(), "not yet");
    // The stand-in swing (no clips): `melee_busy` seconds, the blow in the middle.
    let ticks = run_for(&mut r, &brain, &ctx(), 0.45);
    assert!(ticks.iter().all(|t| t.movement == Movement::Halt));
    assert!(r.take_started().is_empty(), "before the blow");
    run_for(&mut r, &brain, &ctx(), 0.1);
    assert!(matches!(r.take_started()[..], [Executed::Melee { damage, .. }] if damage == 15.0));
    assert!(r.status.desired_tempo.is_none(), "the swing goes on");
    let ticks = run_for(&mut r, &brain, &ctx(), 0.6);
    assert!(ticks.iter().any(|t| t.finished));
    // A list member's swing is no cue to change foes: only a lone attack is.
    assert!(ticks.iter().all(|t| !t.attack_ended));
    assert!(r.status.desired_tempo.is_some());
    // A foe out of reach when the blow lands: it misses, the swing is not refused.
    let far = ExecContext {
        foe_distance: Some(30.0),
        ..ctx()
    };
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &far).is_some());
    run_for(&mut r, &brain, &far, 1.2);
    assert!(r.take_started().is_empty(), "missed");
    assert!(r.status.desired_tempo.is_some(), "the list went on");
    assert!(!r.is_busy());
    // A foe that cannot be seen: refused at the start, the list goes on at once.
    let hidden = ExecContext {
        foe_visible: false,
        ..ctx()
    };
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &hidden).is_some());
    assert!(r.status.desired_tempo.is_some());
    assert!(!r.is_busy());
}

fn local_move(heading: f32, forward: f32, wait_after: f32) -> LocalMoveAction {
    LocalMoveAction {
        heading,
        forward_velocity_ratio: forward,
        up_velocity_ratio: 0.0,
        velocity_ratio_clamp: 1.0,
        force_pose: true,
        pose: 6,
        disable_strafing: false,
        look_ahead: false,
        wait_before_move: 0.0,
        auto_off_time: 1.0,
        wait_after_move: wait_after,
    }
}

/// The distance a local move covers and how long it keeps the brain waiting.
fn walked(r: &mut ActionRunner, brain: &PuppetBrain, c: &ExecContext) -> (Vec3, f32) {
    let ticks = run_for(r, brain, c, 2.0);
    let mut total = Vec3::ZERO;
    let mut length = 0.0;
    for t in &ticks {
        if let Movement::Step { by, .. } = t.movement {
            total += by;
        }
        if t.blocking || t.finished {
            length += 1.0 / 60.0;
        }
    }
    (total, length)
}

#[test]
fn a_local_move_is_the_specs_worked_step() {
    // `behavior-generic-puppet.md` test vector: facing -Z, foe at (0, 0, -10), heading 90,
    // forward 0.75, nominal speed 4, step 1.0 s: the direction is (-1, 0, 0), the speed
    // multiplier 0.75, and the puppet covers 3 m of the 4 m goal distance in the step time.
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(local_move(90.0, 0.75, 0.2))));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(r.status.forced_pose, Some(6), "the roll pose is forced");
    let (by, length) = walked(&mut r, &brain, &ctx());
    assert!(
        (by.x + 3.0).abs() < 0.06 && by.y == 0.0 && by.z.abs() < 1e-4,
        "{by:?}"
    );
    assert!(
        (1.15..=1.3).contains(&length),
        "1.0 s step + 0.2 s wait: {length}"
    );
    assert_eq!(r.status.forced_pose, None, "the pose is released");

    // Backwards: the same step the other way.
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(local_move(90.0, -0.75, 0.0))));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    let (by, _) = walked(&mut r, &brain, &ctx());
    assert!((by.x - 3.0).abs() < 0.06, "{by:?}");

    // A forward ratio of 1.5 is clamped to 1.0: 4 m in the step time, straight at the foe.
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(local_move(0.0, 1.5, 0.0))));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    let (by, _) = walked(&mut r, &brain, &ctx());
    assert!((by.z + 4.0).abs() < 0.07 && by.x.abs() < 1e-3, "{by:?}");
}

#[test]
fn a_local_move_without_a_foe_uses_the_facing_and_needs_the_area_mover() {
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(local_move(0.0, 1.0, 0.0))));
    let mut r = runner();
    let c = ExecContext {
        foe_direction: None,
        forward: Vec3::X,
        ..ctx()
    };
    // Facing +X: heading atan2(-1, 0) is -90 degrees in the spec's convention, and the step
    // goes the way the puppet faces.
    assert!(start(&mut r, &brain, i, &c).is_some());
    let (by, _) = walked(&mut r, &brain, &c);
    assert!((by.x - 4.0).abs() < 0.07 && by.z.abs() < 1e-3, "{by:?}");

    // A forced, tactic or navigation mover cannot be interrupted.
    let refusing = ExecContext {
        mover_is_area: false,
        ..ctx()
    };
    assert_eq!(start(&mut runner(), &brain, i, &refusing), None);
}

#[test]
fn a_local_move_that_takes_strafing_away_gives_it_back() {
    let mut m = local_move(0.0, 1.0, 0.0);
    m.disable_strafing = true;
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(m)));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    assert_eq!(r.status.abilities.apply(0b111_111), 0b010_111);
    run_for(&mut r, &brain, &ctx(), 2.0);
    assert_eq!(r.status.abilities.apply(0b111_111), 0b111_111);
}

#[test]
fn a_local_move_gives_strafing_back_before_its_wait() {
    let mut m = local_move(0.0, 1.0, 1.0);
    m.disable_strafing = true;
    let (brain, i) = brain_with(CbAction::LocalMove(Box::new(m)));
    let mut r = runner();
    assert!(start(&mut r, &brain, i, &ctx()).is_some());
    run_for(&mut r, &brain, &ctx(), 1.5);
    assert!(r.is_busy(), "still waiting");
    assert_eq!(r.status.abilities.apply(0b111_111), 0b111_111);
    assert_eq!(r.status.forced_pose, None);
}

// ---- through think_ai ---------------------------------------------------------------------------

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
    .member(
        "SPuppetEntity",
        "en_pcbCharacterBehavior",
        RecordValue::File("content/test/kleer.cb".into()),
    )
    .member(
        "SPuppetEntity",
        "en_idDefaultState",
        RecordValue::Text("Default".into()),
    )
}

/// A world with one puppet running the sample behaviour whose `Slash` band (a foe at 2 m) and
/// `Middle` band (a foe at 30 m) both do `kind` at every think point.
fn world_doing(kind: CbAction, chase_speed: f32) -> (GameplayWorld, EntityId) {
    let mut cb = sample_behavior();
    cb.states[0].land[0].handler = handler(CbMoment::Action, vec![action(kind.clone(), 1.0)]);
    cb.states[0].land[1].handler = handler(CbMoment::Action, vec![action(kind, 1.0)]);
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7)]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.attack = Some(crate::enemy_attacks::EnemyAttackProfile {
        chase_speed,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    });
    puppet.brain = Some(brain_of(&cb));
    (world, id)
}

fn step(world: &mut GameplayWorld, foe: Vec3, seconds: f32) -> Vec<AttackKind> {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut out = Vec::new();
    for _ in 0..(seconds * 60.0).round() as usize {
        out.extend(
            world
                .think_ai(&physics, &[foe], &profile, 1.0 / 60.0)
                .into_iter()
                .map(|a| a.kind),
        );
    }
    out
}

#[test]
fn an_animation_holds_a_puppet_still_and_silent_until_it_ends() {
    // A walking puppet at 30 m whose think point starts an animation: it stops for the clip's
    // length (no step, no new think point), then walks on.
    let (mut world, id) = world_doing(animation("Threat"), 4.0);
    let foe = Vec3::new(30.0, 0.0, 0.0);
    world.wait_out_reaction_delay(&QueryWorld::new(), &[foe], &AiProfile::default());
    step(&mut world, foe, 0.1);
    let at_start = world.puppet(id).unwrap().position.x;
    assert!(world.puppet(id).unwrap().actions.is_busy());
    assert_eq!(
        world.puppet(id).unwrap().actions.animation(),
        Some("Threat")
    );
    assert_eq!(
        world.puppet(id).unwrap().anim,
        crate::puppet_anim::AnimIntent::Scripted
    );
    step(&mut world, foe, 0.8);
    assert_eq!(
        world.puppet(id).unwrap().position.x,
        at_start,
        "it stands still during the animation"
    );
    step(&mut world, foe, 1.0);
    let after = world.puppet(id).unwrap().position.x;
    assert!(
        after > at_start + 0.5,
        "it walks again: {at_start} -> {after}"
    );
}

#[test]
fn a_list_of_an_animation_and_a_blow_swings_after_the_animation() {
    let members = vec![
        action(animation("Threat"), 1.0),
        action(CbAction::Melee { id: "Slash".into() }, 1.0),
    ];
    let (mut world, _) = world_doing(list_of(members), 0.0);
    let foe = Vec3::new(2.0, 0.0, 0.0);
    let early = step(&mut world, foe, 0.9);
    assert!(early.is_empty(), "still in the animation: {early:?}");
    // The swing starts when the animation ends and its blow lands in the middle of it.
    let swinging = step(&mut world, foe, 0.3);
    assert!(
        swinging.is_empty(),
        "the swing began, no blow yet: {swinging:?}"
    );
    let later = step(&mut world, foe, 0.5);
    assert_eq!(later, [AttackKind::Melee { damage: 15.0 }]);
}

#[test]
fn die_kills_the_puppet_and_a_dead_puppet_leaves_the_roster() {
    let (mut world, id) = world_doing(CbAction::Die, 0.0);
    step(&mut world, Vec3::new(2.0, 0.0, 0.0), 0.1);
    assert!(world.puppet(id).is_none(), "no longer alive");
    assert_eq!(world.alive_puppets().count(), 0);
    world.sync_deaths();
    assert_eq!(world.corpses().count(), 1, "it leaves a corpse");
}

/// T09-855: `SBADie` is a lethal hit, which the level's registered boss ignores.
#[test]
fn die_does_not_kill_the_level_s_boss() {
    let (mut world, id) = world_doing(CbAction::Die, 0.0);
    world.puppet_mut(id).unwrap().script.boss = true;
    step(&mut world, Vec3::new(2.0, 0.0, 0.0), 0.1);
    assert!(world.puppet(id).is_some_and(|p| p.alive));
}

#[test]
fn lose_foe_makes_the_puppet_forget_and_wait_before_looking_again() {
    // The band thinks at every tick, so each time the puppet perceives the player again it loses
    // the foe again at once: what shows is when it perceives it (`last_seen_at`).
    let (mut world, id) = world_doing(CbAction::LoseFoe, 0.0);
    let foe = Vec3::new(2.0, 0.0, 0.0);
    step(&mut world, foe, 1.0 / 60.0);
    let first = world.puppet(id).unwrap().blackboard.last_seen_at;
    assert_eq!(world.puppet(id).unwrap().blackboard.foe, None);
    step(&mut world, foe, 0.4);
    let held_back = world.puppet(id).unwrap().blackboard.last_seen_at;
    assert_eq!(
        held_back, first,
        "nothing is perceived for the search delay"
    );
    step(&mut world, foe, 0.4);
    let again = world.puppet(id).unwrap().blackboard.last_seen_at;
    assert!(again > first + 0.4, "perceived again after it: {again}");
}

#[test]
fn a_forced_foe_displaces_another_only_with_a_higher_hostility() {
    let (mut world, id) = world_doing(CbAction::NoAction, 0.0);
    let players = [Vec3::new(500.0, 0.0, 0.0), Vec3::new(600.0, 0.0, 0.0)];
    let puppet = world.puppet_mut(id).unwrap();
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    puppet.foes.rank = crate::foe::Rank::Damaged;
    for (hostility, held) in [(0, 0), (9, 1)] {
        puppet.actions.effects.push(WorldEffect::ForceFoe {
            player: 1,
            hostility,
            auto_off: -1.0,
        });
        let _ = apply_effects(puppet, &players, 5.0);
        assert_eq!(puppet.blackboard.foe, Some(crate::foe::Foe::Player(held)));
    }
}

/// A wall across the whole world at `z`.
fn wall_at(z: f32) -> QueryWorld {
    let v = [
        Vec3::new(-50.0, -50.0, z),
        Vec3::new(50.0, -50.0, z),
        Vec3::new(50.0, 50.0, z),
        Vec3::new(-50.0, 50.0, z),
    ];
    let mut w = QueryWorld::new();
    w.set_static(
        ss2_physics::spatial::TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
        vec![ss2_physics::query::PhysMaterialId(0); 2],
    )
    .unwrap();
    w
}

#[test]
fn a_brain_thinks_about_a_foe_it_does_not_see_from_where_the_foe_is() {
    let mut cb = sample_behavior();
    let die = handler(CbMoment::Action, vec![action(CbAction::Die, 1.0)]);
    let idle = handler(CbMoment::Action, vec![action(CbAction::NoAction, 1.0)]);
    cb.states[0].land[0].handler = idle;
    cb.states[0].land[1].handler = die;
    let (mut world, id) = world_doing(CbAction::NoAction, 0.0);
    let puppet = world.puppet_mut(id).unwrap();
    puppet.brain = Some(brain_of(&cb));
    // The foe is behind a wall, 10 m away (`Middle`); it was last seen close by (`Slash`).
    let foe = Vec3::new(0.0, 1.0, -10.0);
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    puppet.blackboard.foe_last_seen = Vec3::new(0.0, 1.0, -0.5);
    let wall = wall_at(-1.0);
    let profile = AiProfile::default();
    for _ in 0..2 {
        let _ = world.think_ai(&wall, &[foe], &profile, 1.0 / 60.0);
    }
    assert!(world.puppet(id).is_none_or(|p| !p.alive));
}

#[test]
fn a_forced_foe_is_set_without_sight_and_given_up_at_its_auto_off_time() {
    let (mut world, id) = world_doing(CbAction::NoAction, 0.0);
    let players = [Vec3::new(500.0, 0.0, 0.0), Vec3::new(600.0, 0.0, 0.0)];
    let puppet = world.puppet_mut(id).unwrap();
    puppet.actions.effects.push(WorldEffect::ForceFoe {
        player: 1,
        hostility: 6,
        auto_off: 2.0,
    });
    let events = apply_effects(puppet, &players, 5.0);
    assert!(events.is_empty());
    assert_eq!(puppet.blackboard.foe, Some(crate::foe::Foe::Player(1)));
    assert_eq!(puppet.blackboard.foe_last_seen, players[1]);
    assert_eq!(puppet.actions.foe.forced_until, Some(7.0));
    // Two seconds later the tick gives it up again.
    let c = ExecContext { now: 7.1, ..ctx() };
    puppet.actions.tick(None, &c, 1.0 / 60.0);
    let _ = apply_effects(puppet, &players, 7.1);
    assert_eq!(puppet.blackboard.foe, None);
}

#[test]
fn play_sound_reaches_the_world_queue_with_the_puppet_s_place() {
    let (mut world, id) = world_doing(
        CbAction::PlaySound {
            id: "Sight".into(),
            volume: 1.0,
            pitch: 1.0,
            pitch_random: 0.0,
        },
        0.0,
    );
    world.puppet_mut(id).unwrap().position = Vec3::new(1.0, 0.0, 2.0);
    step(&mut world, Vec3::new(3.0, 0.0, 2.0), 1.0 / 60.0);
    let sounds = world.drain_sound_requests();
    assert_eq!(sounds.len(), 1, "one think point in the first tick");
    assert_eq!(sounds[0].scheme_id, "Sight");
    assert_eq!(sounds[0].entity, id);
    assert_eq!(sounds[0].position, Vec3::new(1.0, 0.0, 2.0));
    assert!(world.drain_sound_requests().is_empty());
}

#[test]
fn a_macro_event_member_sends_the_named_event_from_the_puppet() {
    let (mut world, id) = world_doing(
        CbAction::ThrowMacroEvent {
            event: "Behavior_ToolThrown".into(),
        },
        0.0,
    );
    step(&mut world, Vec3::new(2.0, 0.0, 0.0), 1.0 / 60.0);
    world.think_triggers(1.0 / 60.0, Vec3::ZERO);
    assert_eq!(
        world.named_event_counts().get("Behavior_ToolThrown"),
        Some(&1),
        "{:?}",
        world.named_event_counts()
    );
    let _ = id;
}

#[test]
fn the_same_world_runs_the_same_way_twice() {
    let members = vec![
        action(
            CbAction::Wait {
                move_during: true,
                min_period: 0.5,
                max_period: 1.5,
            },
            1.0,
        ),
        action(CbAction::Melee { id: "Slash".into() }, 1.0),
    ];
    let run = || {
        let (mut world, id) = world_doing(list_of(members.clone()), 3.0);
        let events = step(&mut world, Vec3::new(2.5, 0.0, 0.0), 12.0);
        (events, world.puppet(id).unwrap().position)
    };
    let (a, pa) = run();
    let (b, pb) = run();
    assert_eq!(a, b);
    assert_eq!(pa, pb);
    assert!(!a.is_empty());
}

// ---- the real install ---------------------------------------------------------------------------

/// Data-gated: every `SBAList` of every real `.cb` starts, runs its members and ends within a
/// bounded time (no list waits for ever), for a puppet that can see its foe and one that cannot.
#[test]
fn every_real_list_runs_to_its_end() {
    use ss2_vfs::{EntryKind, Vfs, VfsPath};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut stack = vec![VfsPath::root()];
    let mut paths = Vec::new();
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("cb") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut lists = 0;
    let mut longest = 0.0f32;
    for path in &paths {
        let def = crate::behavior::load(&vfs, path.as_str()).unwrap();
        let brain = PuppetBrain {
            def: Arc::new(def),
            attacks: tables(),
        };
        for i in 0..brain.def.action_count() as u32 {
            if !matches!(brain.def.action(i), Some(CbAction::List { .. })) {
                continue;
            }
            lists += 1;
            for sees in [true, false] {
                let c = ExecContext {
                    reach_distance: sees.then_some(2.0),
                    ..ctx()
                };
                let mut r = runner();
                assert!(start(&mut r, &brain, i, &c).is_some(), "{path} list {i}");
                let ticks = run_for(&mut r, &brain, &c, 60.0);
                let busy = ticks.iter().take_while(|t| t.blocking).count() as f32 / 60.0;
                longest = longest.max(busy);
                assert!(!r.is_busy(), "{path} list {i} did not end in 60 s");
            }
        }
    }
    eprintln!("{lists} real lists ran to their end, the longest took {longest:.2} s");
    assert!(lists >= 40, "{lists} lists");
}

#[test]
fn an_ordered_attack_takes_the_place_of_the_running_one_and_makes_that_many_shots() {
    let (mut brain, wait) = brain_with(animation("Dance"));
    brain.attacks.shoot = vec![(
        "Bombs".into(),
        crate::enemy_attacks::ShootAttack {
            start_distance: 0.0,
            wait_before: 0.0,
            aim_time: 0.0,
            wait_after: 0.0,
            blast_count: 1,
            projectile: None,
            bullets: Some(crate::enemy_bullets::BulletShot {
                count: 1,
                damage: 5.0,
                damage_type: crate::projectile::DamageType::Bullet,
                kind: crate::enemy_bullets::BulletKind::RayStaticTrail,
                velocity: 80.0,
                reach: 160.0,
            }),
        },
    )];
    let c = ctx();
    let mut r = runner();
    start(&mut r, &brain, wait, &c);
    // An unknown name orders nothing.
    r.order_shot("Laser", 4);
    run_for(&mut r, &brain, &c, 0.1);
    assert_eq!(r.animation(), Some("Dance"));
    r.order_shot("Bombs", 3);
    let ticks = run_for(&mut r, &brain, &c, 10.0);
    // The puppet's own mover goes on steering it.
    assert!(ticks.iter().all(|t| t.movement == Movement::Free));
    // No behaviour ended with it, so no change of foe is drawn.
    assert!(ticks.iter().all(|t| !t.attack_ended));
    let shots = r
        .take_started()
        .iter()
        .filter(|e| matches!(e, Executed::Bullets { .. }))
        .count();
    assert_eq!(shots, 3);
    assert!(!r.is_busy());
}

#[test]
fn a_local_move_turns_with_the_pitch_to_the_foe() {
    // The foe 45 degrees up: straight ahead reaches only the flat part of the goal's distance,
    // a sideways step stays level and whole.
    let up = ExecContext {
        foe_point: Some(Vec3::new(0.0, 10.0, -10.0)),
        position: Vec3::ZERO,
        ..ctx()
    };
    for (heading, along) in [
        (
            0.0,
            Vec3::new(0.0, 0.0, -4.0 * std::f32::consts::FRAC_1_SQRT_2),
        ),
        (90.0, Vec3::new(-4.0, 0.0, 0.0)),
    ] {
        let (brain, i) = brain_with(CbAction::LocalMove(Box::new(local_move(heading, 1.0, 0.0))));
        let mut r = runner();
        assert!(start(&mut r, &brain, i, &up).is_some());
        let (by, _) = walked(&mut r, &brain, &up);
        assert!((by - along).length() < 0.07, "{heading}: {by:?}");
    }
}

#[test]
fn an_animation_that_may_move_stops_once_and_lets_the_mover_go_on() {
    for move_during in [false, true] {
        let (brain, i) = brain_with(CbAction::Animation {
            id: "Wave".to_owned(),
            move_during,
        });
        let mut r = runner();
        assert!(start(&mut r, &brain, i, &ctx()).is_some());
        let ticks = run_for(&mut r, &brain, &ctx(), 0.2);
        assert!(ticks.iter().all(|t| t.blocking));
        assert_eq!(ticks[0].movement, Movement::Halt);
        let then = if move_during {
            Movement::Free
        } else {
            Movement::Halt
        };
        assert!(
            ticks[1..].iter().all(|t| t.movement == then),
            "{move_during}"
        );
    }
}

/// T09-822: the count of shooting blasts is the puppet's, not the series': two one-shot series take
/// the two shoot animations in turn (a puppet with two guns).
#[test]
fn one_shot_series_take_the_shoot_animations_in_turn() {
    use crate::enemy_attacks::{ShootAnim, ShootAttack, ShootBlast, ShootSeries};
    use crate::model_clips::{BlastEvent, BlastKind, Clip, ClipTable, ModelClips};

    let anim = |id: &str| ShootAnim {
        id: id.into(),
        looping: false,
        period: 0.0,
        scale_speed: false,
        snap: false,
    };
    let (mut brain, _) = brain_with(animation("Dance"));
    brain.attacks.shoot = vec![(
        "Guns".into(),
        ShootAttack {
            start_distance: 0.0,
            wait_before: 0.0,
            aim_time: 0.0,
            wait_after: 0.0,
            blast_count: 1,
            projectile: None,
            bullets: None,
        },
    )];
    brain.attacks.series = vec![(
        "Guns".into(),
        ShootSeries {
            animations: vec![anim("Left"), anim("Right")],
            blasts: vec![ShootBlast::new("B", None, None)],
            ..ShootSeries::default()
        },
    )];
    let mut r = runner();
    let clip = |name: &str| Clip {
        name: name.into(),
        seconds: 0.5,
        blasts: vec![BlastEvent {
            first_pass_only: false,
            kind: BlastKind::Shoot,
            id: "B".into(),
            seconds: 0.1,
            period: 0.0,
            places: Vec::new(),
        }],
    };
    let model = ModelClips::with_full_clips(vec![clip("Left"), clip("Right")]);
    r.set_clips(Some(Arc::new(ClipTable::new(&model, []).with_plain(
        &model,
        ["Left", "Right"],
        0.2,
    ))));
    for expected in ["Left", "Right", "Left"] {
        r.order_shot("Guns", 1);
        run_for(&mut r, &brain, &ctx(), 0.05);
        assert_eq!(r.animation(), Some(expected));
        run_for(&mut r, &brain, &ctx(), 2.0);
        assert!(!r.is_busy());
    }
}
