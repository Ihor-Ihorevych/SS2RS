//! Level-flow commands on a hand-built world (T09-073): latent mover animations through a real
//! script, the objective/beacon/secret/effect/sound/message commands, determinism.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::wld_macro::{
    BoolExpr, MacroBlock, MacroFunction, MacroProgram, MacroStatement, ObjExpr,
};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::entities::player_entity_id;

fn plain(id: u32, class: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, class)
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text(format!("E{id}")),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn mover(id: u32) -> Record {
    plain(id, "SAnimatedMoverEntity").member(
        "SAnimatedMoverProperties",
        "1",
        RecordValue::Text("AnimatedMover".into()),
    )
}

fn spawn(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|&(_, e)| e.unwrap()).collect();
    (world, ids)
}

fn act(world: &mut GameplayWorld, target: EntityId, name: &str, args: &[MacroValue]) {
    let outcome = world.action_for_test(MacroValue::Entity(target), name, args);
    assert!(
        !matches!(outcome, ActionOutcome::Unsupported),
        "{name} was not routed"
    );
}

fn action(var: &str, name: &str, is_async: bool) -> MacroStatement {
    MacroStatement::Action {
        object: ObjExpr::Var(var.into()),
        name: name.into(),
        args: vec![],
        is_async,
    }
}

fn done() -> MacroStatement {
    MacroStatement::SendEvent {
        object: ObjExpr::This,
        event: "Done".into(),
    }
}

fn program(statements: Vec<MacroStatement>) -> Arc<MacroProgram> {
    Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock { id: 0, statements },
            handlers: vec![],
        }],
    })
}

fn run_script(world: &mut GameplayWorld, mover: EntityId, statements: Vec<MacroStatement>) {
    let mut vars = BTreeMap::new();
    vars.insert("m".to_string(), MacroValue::Entity(mover));
    world.add_macro_instance(mover, program(statements), "Main", vars);
}

fn ticks(world: &mut GameplayWorld, n: usize) {
    for _ in 0..n {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    }
}

fn done_count(world: &GameplayWorld) -> usize {
    world.named_event_counts().get("Done").copied().unwrap_or(0)
}

/// `PlayAnimWait` suspends the script for the animation's length (no resolved envelope: the
/// 3 s placeholder, 180 ticks) and only then runs the next statement.
#[test]
fn play_anim_wait_suspends_the_script_for_the_animation_length() {
    let (mut world, ids) = spawn(&[mover(1)]);
    run_script(
        &mut world,
        ids[0],
        vec![action("m", "PlayAnimWait", false), done()],
    );
    ticks(&mut world, 170);
    assert_eq!(done_count(&world), 0, "still waiting 2.8 s in");
    ticks(&mut world, 20);
    assert_eq!(done_count(&world), 1, "resumed once the 3 s are over");
    assert_eq!(
        world.mover(ids[0]).unwrap().state,
        crate::mechanisms::MoverState::Moving,
        "a one-shot clip leaves the mover moving until Stop"
    );
}

/// `PlayAnim` does not wait; `PlayAnimWait` as an async action does not hold its caller either.
#[test]
fn play_anim_and_async_play_anim_wait_do_not_suspend() {
    for (name, is_async) in [
        ("PlayAnim", false),
        ("PlayAnimWait", true),
        ("PlayAnimLoop", false),
    ] {
        let (mut world, ids) = spawn(&[mover(1)]);
        run_script(
            &mut world,
            ids[0],
            vec![action("m", name, is_async), done()],
        );
        ticks(&mut world, 2);
        assert_eq!(done_count(&world), 1, "{name} async={is_async}");
    }
}

/// An entity has one pending think: a later `PlayAnim` replaces the finish of a pending
/// `PlayAnimWait`, so the waiting script is not woken by the timer.
#[test]
fn a_later_play_anim_replaces_the_pending_finish_of_a_wait() {
    let (mut world, ids) = spawn(&[mover(1)]);
    run_script(
        &mut world,
        ids[0],
        vec![action("m", "PlayAnimWait", false), done()],
    );
    ticks(&mut world, 30);
    act(&mut world, ids[0], "PlayAnim", &[]);
    ticks(&mut world, 400);
    assert_eq!(done_count(&world), 0, "the replaced finish never fires");
}

/// `Stop` schedules nothing and clears nothing: the wait still ends on time.
#[test]
fn stop_does_not_cancel_a_pending_wait() {
    let (mut world, ids) = spawn(&[mover(1)]);
    run_script(
        &mut world,
        ids[0],
        vec![action("m", "PlayAnimWait", false), done()],
    );
    ticks(&mut world, 30);
    act(&mut world, ids[0], "Stop", &[]);
    assert_eq!(
        world.mover(ids[0]).unwrap().state,
        crate::mechanisms::MoverState::Idle
    );
    ticks(&mut world, 170);
    assert_eq!(done_count(&world), 1);
}

/// A second `PlayAnimWait` on the same mover ends the first caller's wait at once.
#[test]
fn a_second_wait_on_the_same_mover_wakes_the_first_waiter() {
    let (mut world, ids) = spawn(&[mover(1)]);
    run_script(
        &mut world,
        ids[0],
        vec![action("m", "PlayAnimWait", false), done()],
    );
    let mut vars = BTreeMap::new();
    vars.insert("m".to_string(), MacroValue::Entity(ids[0]));
    world.add_macro_instance(
        ids[0],
        program(vec![
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(1.0))),
            action("m", "PlayAnimWait", false),
        ]),
        "Main",
        vars,
    );
    ticks(&mut world, 50);
    assert_eq!(done_count(&world), 0);
    ticks(&mut world, 20); // the second script begins its wait at 1 s
    assert_eq!(
        done_count(&world),
        1,
        "woken by the second BeginLatent, not by time"
    );
}

/// `secrets-objectives-beacons.md` test vector 2 (slots) and the three state commands.
#[test]
fn objective_slots_follow_the_spec_vector() {
    let (mut world, ids) = spawn(&[
        plain(1, "SMissionObjectiveEntity"),
        plain(2, "SMissionObjectiveEntity"),
        plain(3, "SMissionObjectiveEntity"),
    ]);
    let (a, b, c) = (ids[0], ids[1], ids[2]);
    assert_eq!(world.objective(a).unwrap().slot, -1);
    act(&mut world, a, "Activate", &[]);
    act(&mut world, b, "Activate", &[]);
    assert_eq!(
        (
            world.objective(a).unwrap().slot,
            world.objective(b).unwrap().slot
        ),
        (0, 1)
    );
    act(&mut world, a, "MarkDone", &[]);
    let oa = world.objective(a).unwrap();
    assert_eq!(
        (oa.state, oa.slot),
        (ObjectiveState::Accomplished, 0),
        "slot kept"
    );
    act(&mut world, c, "MarkDone", &[]);
    let oc = world.objective(c).unwrap();
    assert_eq!((oc.state, oc.slot), (ObjectiveState::Accomplished, 2));
    act(&mut world, a, "Activate", &[]);
    let oa = world.objective(a).unwrap();
    assert_eq!((oa.state, oa.slot), (ObjectiveState::Activated, 3));
    let order: Vec<i32> = world
        .listed_objectives()
        .iter()
        .map(|(_, o)| o.slot)
        .collect();
    assert_eq!(order, vec![3, 2, 1], "newest slot first");
}

#[test]
fn beacons_add_and_set_current() {
    let (mut world, ids) = spawn(&[
        plain(1, "SNavigationalBeaconEntity"),
        plain(2, "SNavigationalBeaconEntity"),
        plain(3, "SNavigationalBeaconEntity"),
    ]);
    act(&mut world, ids[0], "AddBeacon", &[]);
    act(&mut world, ids[1], "AddBeacon", &[]);
    assert_eq!(world.active_beacons().count(), 2);
    act(&mut world, ids[2], "SetCurrentBeacon", &[]);
    assert_eq!(world.active_beacons().collect::<Vec<_>>(), vec![ids[2]]);
}

#[test]
fn a_secret_counts_once() {
    let (mut world, ids) = spawn(&[plain(1, "CSecretEntity"), plain(2, "CSecretEntity")]);
    assert_eq!(world.secrets_total(), 2);
    act(&mut world, ids[0], "MarkFulfilled", &[]);
    act(&mut world, ids[0], "MarkFulfilled", &[]);
    assert_eq!(world.secrets_found(), 1);
    act(&mut world, ids[1], "MarkFulfilled", &[]);
    assert_eq!(world.secrets_found(), 2);
}

#[test]
fn effects_and_static_sounds_switch_unless_autostarted() {
    let (mut world, ids) = spawn(&[
        plain(1, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
        plain(2, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1)),
        plain(3, "SStaticSoundEntity").member("SStaticSoundEntity", "5", RecordValue::Int(0)),
        plain(4, "SStaticSoundEntity").member("SStaticSoundEntity", "5", RecordValue::Int(1)),
    ]);
    act(&mut world, ids[0], "Start", &[]);
    assert_eq!(world.effect_state(ids[0]), Some(EffectState::Started));
    act(&mut world, ids[0], "Stop", &[]);
    assert_eq!(world.effect_state(ids[0]), Some(EffectState::Stopped));
    act(&mut world, ids[1], "Start", &[]);
    assert_eq!(
        world.effect_state(ids[1]),
        Some(EffectState::Idle),
        "auto start refuses"
    );

    act(&mut world, ids[2], "PlayLooping", &[]);
    assert_eq!(
        world.static_sound_mode(ids[2]),
        Some(StaticSoundMode::Looping)
    );
    act(&mut world, ids[2], "StopLooping", &[]);
    assert_eq!(
        world.static_sound_mode(ids[2]),
        Some(StaticSoundMode::Stopped)
    );
    act(&mut world, ids[2], "PlayOnce", &[]);
    assert_eq!(world.static_sound_mode(ids[2]), Some(StaticSoundMode::Once));
    act(&mut world, ids[2], "StopLooping", &[]);
    assert_eq!(world.static_sound_mode(ids[2]), Some(StaticSoundMode::Once));
    act(&mut world, ids[2], "Stop", &[]);
    assert_eq!(
        world.static_sound_mode(ids[2]),
        Some(StaticSoundMode::Stopped)
    );
    act(&mut world, ids[3], "PlayOnce", &[]);
    assert_eq!(
        world.static_sound_mode(ids[3]),
        Some(StaticSoundMode::Stopped)
    );
}

#[test]
fn portals_do_nothing_in_single_player_and_usage_is_a_flag() {
    let (mut world, ids) = spawn(&[plain(1, "CPortalEntity"), plain(2, "SDoorEntity")]);
    act(&mut world, ids[0], "Activate", &[]);
    assert!(!world.usage_enabled(ids[1]));
    act(&mut world, ids[1], "EnableUsage", &[]);
    assert!(world.usage_enabled(ids[1]));
    act(&mut world, ids[1], "DisableUsage", &[]);
    assert!(!world.usage_enabled(ids[1]));
}

#[test]
fn netricsa_lines_and_icon_go_to_the_player() {
    let mut world = GameplayWorld::new();
    let p = player_entity_id(0);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    let args = [
        MacroValue::Str("Sounds/voice.wav".into()),
        MacroValue::Str("Hello".into()),
        MacroValue::Float(4.0),
    ];
    act(&mut world, p, "ShowNetricsaIcon", &[]);
    assert!(world.netricsa_icon_shown(p));
    act(&mut world, p, "SayNetricsa", &args);
    act(&mut world, p, "HideNetricsaIcon", &[]);
    assert!(!world.netricsa_icon_shown(p));
    let msgs = world.take_script_messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].speaker, Speaker::Netricsa);
    assert_eq!(msgs[0].text, "Hello");
    assert_eq!(msgs[0].stay, 4.0);
    assert_eq!(msgs[0].sound.as_deref(), Some("Sounds/voice.wav"));
    assert!(world.take_script_messages().is_empty());
}

#[test]
fn latent_timing_is_deterministic() {
    let run = || {
        let (mut world, ids) = spawn(&[mover(1)]);
        run_script(
            &mut world,
            ids[0],
            vec![action("m", "PlayAnimWait", false), done()],
        );
        let mut at = None;
        for t in 0..300 {
            ticks(&mut world, 1);
            if at.is_none() && done_count(&world) > 0 {
                at = Some(t);
            }
        }
        at
    };
    assert_eq!(run(), run());
    assert!(run().is_some());
}
