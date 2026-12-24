//! The animation commands of static models, characters and cameras on a hand-built world
//! (T09-080): the latent rules through real scripts, the lengths from the model's clips, the
//! camera's state and event.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::wld_macro::{
    BoolExpr, MacroBlock, MacroFunction, MacroProgram, MacroStatement, MacroVariant, ObjExpr,
};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;

const MODEL: &str = "content/test/door.mdl";
const PARAMS: &str = "content/test/puppet.ep";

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

fn static_model(id: u32) -> Record {
    plain(id, "CStaticModelEntity").member(
        "CStaticModelProperties",
        "1",
        RecordValue::File(MODEL.into()),
    )
}

fn puppet(id: u32) -> Record {
    plain(id, "SLeggedCharacterEntity")
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
        .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(PARAMS.into()),
        )
}

fn camera(id: u32) -> Record {
    plain(id, "SCameraEntity").member("SCameraProperties", "1", RecordValue::Text("Camera".into()))
}

fn clips(list: &[(&str, f32)]) -> Arc<ModelClips> {
    Arc::new(ModelClips::with_clips(
        list.iter().map(|(n, s)| ((*n).to_string(), *s)),
    ))
}

fn spawn(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|&(_, e)| e.unwrap()).collect();
    (world, ids)
}

fn text(s: &str) -> MacroVariant {
    MacroVariant::Str(s.into())
}

fn call(var: &str, name: &str, args: Vec<MacroVariant>, is_async: bool) -> MacroStatement {
    MacroStatement::Action {
        object: ObjExpr::Var(var.into()),
        name: name.into(),
        args,
        is_async,
    }
}

fn done(event: &str) -> MacroStatement {
    MacroStatement::SendEvent {
        object: ObjExpr::This,
        event: event.into(),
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

fn run(world: &mut GameplayWorld, entity: EntityId, statements: Vec<MacroStatement>) {
    let mut vars = BTreeMap::new();
    vars.insert("m".to_string(), MacroValue::Entity(entity));
    world.add_macro_instance(entity, program(statements), "Main", vars);
}

fn ticks(world: &mut GameplayWorld, n: usize) {
    for _ in 0..n {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    }
}

fn count(world: &GameplayWorld, event: &str) -> usize {
    world.named_event_counts().get(event).copied().unwrap_or(0)
}

fn act(world: &mut GameplayWorld, target: EntityId, name: &str, args: &[MacroValue]) {
    let outcome = world.action_for_test(MacroValue::Entity(target), name, args);
    assert!(
        !matches!(outcome, ActionOutcome::Unsupported),
        "{name} was not routed"
    );
}

fn s(v: &str) -> MacroValue {
    MacroValue::Str(v.into())
}

// ---- static models -------------------------------------------------------------------------

#[test]
fn static_auto_animation_starts_once_at_boot_and_ignores_unknown_clips() {
    let auto = |id, clip: &str| {
        static_model(id).member(
            "CStaticModelProperties",
            "8",
            RecordValue::Text(clip.into()),
        )
    };
    let (mut world, ids) = spawn(&[auto(1, "Hum"), auto(2, "Missing"), static_model(3)]);
    for id in &ids {
        world.set_static_model_clips(*id, clips(&[("Hum", 2.0)]));
    }
    assert!(world.macro_animations(ids[0]).is_empty());

    ticks(&mut world, 2);
    let [animation] = world.macro_animations(ids[0]) else {
        panic!("the authored clip should start exactly once");
    };
    assert_eq!(animation.clip, "Hum");
    assert_eq!(animation.mode, MacroAnimMode::Loop);
    assert_eq!(animation.seconds, Some(2.0));
    assert_eq!(animation.started_tick, 0);
    assert!(world.macro_animations(ids[1]).is_empty());
    assert!(world.macro_animations(ids[2]).is_empty());

    act(&mut world, ids[0], "StopAnim", &[s("Hum")]);
    ticks(&mut world, 2);
    assert!(world.macro_animations(ids[0]).is_empty());
}

#[test]
fn a_model_that_starts_by_itself_is_among_the_animated_ones() {
    let auto = static_model(1).member(
        "CStaticModelProperties",
        "8",
        RecordValue::Text("Hum".into()),
    );
    let (world, _) = spawn(&[auto]);
    assert_eq!(
        world
            .animated_static_models()
            .into_iter()
            .collect::<Vec<_>>(),
        [MODEL]
    );
    let (world, _) = spawn(&[static_model(1)]);
    assert!(world.animated_static_models().is_empty());
}

/// The wait is the clip's length minus the offset minus the engine's own 0.2 s trim.
#[test]
fn a_static_models_play_anim_wait_lasts_the_clip_less_the_trim() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Done"),
        ],
    );
    // 2.0 - 0.2 = 1.8 s = 108 ticks.
    ticks(&mut world, 100);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Done"), 1);
    let playing = world.macro_animations(ids[0]);
    assert_eq!(playing.len(), 1);
    assert_eq!(
        (playing[0].clip.as_str(), playing[0].mode),
        ("Open", MacroAnimMode::Once)
    );
    assert_eq!(world.animation_report().known, 1);
}

#[test]
fn the_offset_shortens_the_wait() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            MacroStatement::Action {
                object: ObjExpr::Var("m".into()),
                name: "PlayAnimWait".into(),
                args: vec![
                    text("Open"),
                    MacroVariant::Float(0.2),
                    MacroVariant::Float(1.0),
                ],
                is_async: false,
            },
            done("Done"),
        ],
    );
    // 2.0 - 1.0 - 0.2 = 0.8 s = 48 ticks.
    ticks(&mut world, 44);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 10);
    assert_eq!(count(&world, "Done"), 1);
}

/// A clip no longer than the trim (or one the model lacks) begins no latent slot: the script goes
/// on at once and the wait is counted.
#[test]
fn a_wait_too_short_to_schedule_does_not_suspend() {
    for clip in ["Blink", "Nothing"] {
        let (mut world, ids) = spawn(&[static_model(1)]);
        world.set_static_model_clips(ids[0], clips(&[("Blink", 0.1)]));
        run(
            &mut world,
            ids[0],
            vec![
                call("m", "PlayAnimWait", vec![text(clip)], false),
                done("Done"),
            ],
        );
        ticks(&mut world, 3);
        assert_eq!(count(&world, "Done"), 1, "{clip}");
        assert_eq!(world.animation_report().instant_waits, 1, "{clip}");
    }
}

/// A model whose clips were never resolved waits the movers' 3 s placeholder.
#[test]
fn an_unresolved_model_waits_the_placeholder() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 160);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 30);
    assert_eq!(count(&world, "Done"), 1);
    assert_eq!(world.animation_report().unresolved, 1);
}

/// The plain plays do not wait and leave the entity's pending think alone: a wait started before
/// still ends on time; a second wait replaces it and ends the first waiter at once.
#[test]
fn plain_plays_leave_the_pending_wait_alone_and_a_second_wait_replaces_it() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0), ("Idle", 5.0)]));
    // Waiter one, then (from the other instance) a plain play at 0.5 s.
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("First"),
        ],
    );
    ticks(&mut world, 30);
    act(&mut world, ids[0], "PlayAnim", &[s("Idle")]);
    act(&mut world, ids[0], "PlayAnimLoop", &[s("Idle")]);
    act(&mut world, ids[0], "PlayAnimStay", &[s("Open")]);
    ticks(&mut world, 60);
    assert_eq!(count(&world, "First"), 0, "1.5 s in: 0.3 s to go");
    ticks(&mut world, 25);
    assert_eq!(
        count(&world, "First"),
        1,
        "the plain plays did not cancel the wait"
    );
    // The clips are kept in order, a replay of the same clip replaces it.
    let names: Vec<_> = world
        .macro_animations(ids[0])
        .iter()
        .map(|a| (a.clip.clone(), a.mode))
        .collect();
    assert_eq!(
        names,
        [
            ("Idle".to_string(), MacroAnimMode::Loop),
            ("Open".to_string(), MacroAnimMode::Stay)
        ]
    );
}

#[test]
fn a_second_wait_ends_the_first_waiter_at_once_and_takes_over_the_think() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Long", 4.0), ("Short", 1.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Long")], false),
            done("First"),
        ],
    );
    run(
        &mut world,
        ids[0],
        vec![
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(0.2))),
            call("m", "PlayAnimWait", vec![text("Short")], false),
            done("Second"),
        ],
    );
    ticks(&mut world, 10);
    assert_eq!(count(&world, "First"), 0, "still waiting at 0.17 s");
    ticks(&mut world, 5);
    assert_eq!(
        count(&world, "First"),
        1,
        "BeginLatent ended the first waiter"
    );
    assert_eq!(count(&world, "Second"), 0);
    // 1.0 - 0.2 = 0.8 s = 48 ticks after the second call.
    ticks(&mut world, 55);
    assert_eq!(count(&world, "Second"), 1);
    // The long wait's think was replaced: nothing fires at 3.8 s.
    ticks(&mut world, 200);
    assert_eq!(count(&world, "First"), 1);
}

#[test]
fn stop_anim_and_stop_all_anims_remove_clips_without_touching_the_think() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("A", 2.0), ("B", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("A")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 5);
    act(&mut world, ids[0], "PlayAnimLoop", &[s("B")]);
    assert_eq!(world.macro_animations(ids[0]).len(), 2);
    act(&mut world, ids[0], "StopAnim", &[s("a")]);
    assert_eq!(
        world.macro_animations(ids[0]).len(),
        1,
        "names compare ignoring case"
    );
    act(&mut world, ids[0], "StopAllAnims", &[]);
    assert!(world.macro_animations(ids[0]).is_empty());
    ticks(&mut world, 110);
    assert_eq!(count(&world, "Done"), 1, "the wait still ended");
}

#[test]
fn n_loops_end_their_clip_after_n_lengths() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Spin", 1.0)]));
    act(
        &mut world,
        ids[0],
        "PlayAnimNLoops",
        &[s("Spin"), MacroValue::Float(3.0)],
    );
    let playing = world.macro_animations(ids[0]);
    assert_eq!(
        (playing[0].mode, playing[0].loops),
        (MacroAnimMode::Loop, Some(3.0))
    );
    ticks(&mut world, 170);
    assert_eq!(world.macro_animations(ids[0]).len(), 1, "2.8 s in");
    ticks(&mut world, 20);
    assert!(
        world.macro_animations(ids[0]).is_empty(),
        "removed after 3 s"
    );
}

#[test]
fn an_async_wait_does_not_hold_its_caller() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], true),
            done("Done"),
        ],
    );
    ticks(&mut world, 3);
    assert_eq!(count(&world, "Done"), 1);
}

/// An earlier waiter and its think are left alone by a wait that has nothing to wait for.
#[test]
fn a_too_short_wait_leaves_an_earlier_waiter_waiting() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("First"),
        ],
    );
    ticks(&mut world, 30);
    act(&mut world, ids[0], "PlayAnimWait", &[s("Nothing")]);
    ticks(&mut world, 2);
    assert_eq!(count(&world, "First"), 0, "not ended by the empty wait");
    ticks(&mut world, 85);
    assert_eq!(count(&world, "First"), 1, "ended by its own think");
}

#[test]
fn a_script_waits_for_all_the_loops_of_play_anim_n_loops() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Spin", 1.0)]));
    let loops = |n: f64| MacroStatement::Action {
        object: ObjExpr::Var("m".into()),
        name: "PlayAnimNLoops".into(),
        args: vec![text("Spin"), MacroVariant::Float(n)],
        is_async: false,
    };
    run(&mut world, ids[0], vec![loops(3.0), done("Done")]);
    ticks(&mut world, 170);
    assert_eq!(count(&world, "Done"), 0, "2.8 s in");
    ticks(&mut world, 20);
    assert_eq!(count(&world, "Done"), 1);
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Spin", 1.0)]));
    run(&mut world, ids[0], vec![loops(-1.0), done("Forever")]);
    ticks(&mut world, 5);
    assert_eq!(count(&world, "Forever"), 1, "-1 is no count: no wait");
}

fn run_group(world: &mut GameplayWorld, members: &[EntityId], statements: Vec<MacroStatement>) {
    let mut vars = BTreeMap::new();
    vars.insert("m".to_string(), MacroValue::Entities(members.to_vec()));
    world.add_macro_instance(members[0], program(statements), "Main", vars);
}

/// Every member of a group begins its own wait; the caller goes on with the last one's, and
/// whoever waited on any member is ended.
#[test]
fn a_group_waits_for_its_last_member_and_ends_every_earlier_waiter() {
    let (mut world, ids) = spawn(&[static_model(1), static_model(2)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 8.0)]));
    world.set_static_model_clips(ids[1], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Early"),
        ],
    );
    run_group(
        &mut world,
        &ids,
        vec![
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(0.2))),
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Group"),
        ],
    );
    ticks(&mut world, 10);
    assert_eq!(count(&world, "Early"), 0, "still waiting at 0.17 s");
    ticks(&mut world, 5);
    assert_eq!(count(&world, "Early"), 1, "the first member's waiter ended");
    ticks(&mut world, 100);
    assert_eq!(count(&world, "Group"), 0, "1.7 s in");
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Group"), 1, "the second member's 1.8 s");
}

/// A group of a mover and a static model: each runs the command by its own class.
#[test]
fn a_group_of_mixed_classes_plays_and_waits() {
    let mover = plain(2, "SAnimatedMoverEntity").member(
        "SAnimatedMoverProperties",
        "1",
        RecordValue::Text("AnimatedMover".into()),
    );
    let (mut world, ids) = spawn(&[static_model(1), mover]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run_group(
        &mut world,
        &[ids[1], ids[0]],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 3);
    assert_eq!(world.macro_animations(ids[0]).len(), 1);
    assert_eq!(
        world.mover(ids[1]).unwrap().state,
        crate::mechanisms::MoverState::Moving
    );
    ticks(&mut world, 100);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Done"), 1);
}

/// The wait's think outlives its entity: a script does not hang on a destroyed target.
#[test]
fn a_wait_on_a_target_destroyed_meanwhile_still_ends() {
    let (mut world, ids) = spawn(&[static_model(1)]);
    world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Open")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 10);
    world.model.destroy(ids[0]).unwrap();
    world.model.flush_destroyed();
    assert!(world.is_gone(ids[0]));
    ticks(&mut world, 110);
    assert_eq!(count(&world, "Done"), 1);
}

// ---- characters ----------------------------------------------------------------------------

#[test]
fn a_characters_wait_is_the_clip_less_its_lerp_time_and_one_clip_plays_at_a_time() {
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Sit", 3.0), ("Wave", 1.0)]), 0.5);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Sit")], false),
            done("Done"),
        ],
    );
    // 3.0 - 0.5 = 2.5 s = 150 ticks.
    ticks(&mut world, 140);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Done"), 1);
    act(&mut world, ids[0], "PlayAnimLoop", &[s("Wave")]);
    let layer = world.macro_animations(ids[0]);
    assert_eq!(layer.len(), 1, "the macro layer holds one clip");
    assert_eq!(
        (layer[0].clip.as_str(), layer[0].mode),
        ("Wave", MacroAnimMode::Loop)
    );
    act(&mut world, ids[0], "StopAnim", &[]);
    assert!(world.macro_animations(ids[0]).is_empty());
}

#[test]
fn a_clip_not_longer_than_the_lerp_time_does_not_wait_and_a_negative_lerp_is_the_default() {
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Blink", 0.4)]), 0.5);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Blink")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 3);
    assert_eq!(count(&world, "Done"), 1);
    // A negative lerp time means "none given": 0.2 s, so 0.4 s waits 0.2 s = 12 ticks.
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Blink", 0.4)]), -1.0);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Blink")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 8);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 8);
    assert_eq!(count(&world, "Done"), 1);
}

#[test]
fn a_gone_character_ignores_the_commands() {
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Sit", 3.0)]), 0.2);
    world.puppets.get_mut(&ids[0]).unwrap().alive = false;
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Sit")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 3);
    assert_eq!(count(&world, "Done"), 1, "no wait for a gone character");
    assert!(world.macro_animations(ids[0]).is_empty());
}

// ---- cameras -------------------------------------------------------------------------------

#[test]
fn a_camera_plays_its_clip_then_goes_idle_raises_the_event_and_resumes_the_script() {
    let (mut world, ids) = spawn(&[camera(1)]);
    world.set_camera_clips(ids[0], vec![("Camera".into(), 2.0), ("Other".into(), 1.0)]);
    run(
        &mut world,
        ids[0],
        vec![call("m", "PlayAnimWait", vec![], false), done("Resumed")],
    );
    ticks(&mut world, 2);
    assert_eq!(world.camera_state(ids[0]), Some(CameraState::Playing));
    ticks(&mut world, 110);
    assert_eq!(count(&world, "Resumed"), 0, "1.9 s in");
    assert_eq!(count(&world, "AnimationFinished"), 0);
    ticks(&mut world, 15);
    assert_eq!(world.camera_state(ids[0]), Some(CameraState::Idle));
    assert_eq!(count(&world, "Resumed"), 1);
    assert_eq!(count(&world, "AnimationFinished"), 1);
}

#[test]
fn a_camera_named_clip_and_stop() {
    let (mut world, ids) = spawn(&[camera(1)]);
    world.set_camera_clips(ids[0], vec![("Camera".into(), 2.0), ("Other".into(), 10.0)]);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Other")], false),
            done("Resumed"),
        ],
    );
    ticks(&mut world, 60);
    assert_eq!(world.camera_state(ids[0]), Some(CameraState::Playing));
    act(&mut world, ids[0], "Stop", &[]);
    ticks(&mut world, 3);
    assert_eq!(world.camera_state(ids[0]), Some(CameraState::Idle));
    assert_eq!(count(&world, "Resumed"), 1, "Stop ends the latent slot");
    assert_eq!(count(&world, "AnimationFinished"), 1);
    // Stop on an idle camera does nothing.
    act(&mut world, ids[0], "Stop", &[]);
    ticks(&mut world, 3);
    assert_eq!(count(&world, "AnimationFinished"), 1);
}

/// A level with a character, a marker 20 m ahead of it, and `statements` run on it.
fn patroller(statements: Vec<MacroStatement>) -> (GameplayWorld, EntityId) {
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Doors_Opening", 2.5)]), 0.5);
    world.insert_marker(
        EntityId::new(1001, 0),
        crate::markers::PathMarker {
            position: Vec3::new(0.0, 0.0, -20.0),
            rotation: ss2_core::math::Quat::IDENTITY,
            next: None,
            back: None,
            number: 1,
        },
    );
    run(&mut world, ids[0], statements);
    (world, ids[0])
}

/// T09-863: the dropships of `1_1_jungle` and `1_4_approachingcity` stop their patrol and open
/// their doors in the same step. The patrol's end belongs to the wait it began, not to the doors':
/// the troops come when the doors are open.
#[test]
fn a_patrol_stopped_for_a_clip_does_not_end_the_wait_for_the_clip() {
    let (mut world, _) = patroller(vec![
        call("m", "PatrolMarkers", vec![], true),
        MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(0.5))),
        call("m", "StopPatrolingMarkers", vec![], false),
        call("m", "PlayAnimWait", vec![text("Doors_Opening")], false),
        done("Open"),
    ]);
    // 0.5 s, then 2.5 - 0.5 = 2 s of doors: 150 ticks.
    ticks(&mut world, 140);
    assert_eq!(count(&world, "Open"), 0, "the doors are still opening");
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Open"), 1);
}

/// T09-863: a patrol that is taken up again in the step it was stopped holds its script.
#[test]
fn a_patrol_stopped_and_ordered_again_in_one_step_holds_its_script() {
    let (mut world, id) = patroller(vec![
        call("m", "PatrolMarkers", vec![], true),
        call("m", "StopPatrolingMarkers", vec![], false),
        call("m", "ContinuePatrolingMarkers", vec![], false),
        done("Arrived"),
    ]);
    ticks(&mut world, 30);
    assert_eq!(count(&world, "Arrived"), 0, "it is still on its way");
    act(&mut world, id, "StopPatrolingMarkers", &[]);
    ticks(&mut world, 3);
    assert_eq!(count(&world, "Arrived"), 1);
}

/// T09-863: `1_4_approachingcity`'s third dropship flies on while its doors close: the end of the
/// flight does not end the wait for the doors.
#[test]
fn the_end_of_a_patrol_does_not_end_the_wait_for_a_clip_begun_after_it() {
    let (mut world, id) = patroller(vec![
        call("m", "PatrolMarkers", vec![], true),
        call("m", "PlayAnimWait", vec![text("Doors_Opening")], false),
        done("Closed"),
    ]);
    ticks(&mut world, 30);
    act(&mut world, id, "StopPatrolingMarkers", &[]);
    ticks(&mut world, 60);
    assert_eq!(count(&world, "Closed"), 0);
    ticks(&mut world, 35);
    assert_eq!(count(&world, "Closed"), 1);
}

/// T09-863: the other way round: the end of a clip does not end the wait for a patrol.
#[test]
fn the_end_of_a_clip_does_not_end_the_wait_for_a_patrol_ordered_after_it() {
    let (mut world, id) = patroller(vec![
        call("m", "PlayAnimWait", vec![text("Doors_Opening")], true),
        call("m", "PatrolMarkers", vec![], false),
        done("Arrived"),
    ]);
    ticks(&mut world, 180);
    assert_eq!(count(&world, "Arrived"), 0);
    act(&mut world, id, "StopPatrolingMarkers", &[]);
    ticks(&mut world, 3);
    assert_eq!(count(&world, "Arrived"), 1);
}

/// T09-863: a character made to disappear on its way never arrives, and its script goes on.
#[test]
fn a_patrol_of_a_character_that_disappears_does_not_hold_its_script_for_ever() {
    let (mut world, id) = patroller(vec![
        call("m", "PatrolMarkers", vec![], false),
        done("WentOn"),
    ]);
    ticks(&mut world, 30);
    assert_eq!(count(&world, "WentOn"), 0);
    act(&mut world, id, "Disappear", &[]);
    ticks(&mut world, 3);
    assert_eq!(count(&world, "WentOn"), 1);
}

/// T09-863: a camera stopped and started again in one step is waited for.
#[test]
fn a_camera_started_again_as_it_is_stopped_is_waited_for() {
    let (mut world, ids) = spawn(&[camera(1)]);
    world.set_camera_clips(ids[0], vec![("Camera".into(), 2.0), ("Other".into(), 3.0)]);
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![], true),
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(0.5))),
            call("m", "Stop", vec![], false),
            call("m", "PlayAnimWait", vec![text("Other")], false),
            done("Shown"),
        ],
    );
    ticks(&mut world, 200);
    assert_eq!(
        count(&world, "Shown"),
        0,
        "0.5 s and 3 s of the second clip"
    );
    ticks(&mut world, 20);
    assert_eq!(count(&world, "Shown"), 1);
}

#[test]
fn the_user_break_flag_is_kept() {
    let (mut world, ids) = spawn(&[camera(1)]);
    assert!(world.camera_user_break_enabled(ids[0]));
    act(&mut world, ids[0], "DisableUserBreak", &[]);
    assert!(!world.camera_user_break_enabled(ids[0]));
    act(&mut world, ids[0], "EnableUserBreak", &[]);
    assert!(world.camera_user_break_enabled(ids[0]));
}

// ---- determinism and routing ---------------------------------------------------------------

#[test]
fn the_same_script_runs_the_same_way_twice() {
    let play = || {
        let (mut world, ids) = spawn(&[static_model(1), camera(2)]);
        world.set_static_model_clips(ids[0], clips(&[("Open", 2.0)]));
        world.set_camera_clips(ids[1], vec![("Camera".into(), 1.0)]);
        run(
            &mut world,
            ids[0],
            vec![
                call("m", "PlayAnimWait", vec![text("Open")], false),
                done("S"),
            ],
        );
        run(
            &mut world,
            ids[1],
            vec![call("m", "PlayAnimWait", vec![], false), done("C")],
        );
        let mut log = Vec::new();
        for _ in 0..200 {
            ticks(&mut world, 1);
            log.push((
                count(&world, "S"),
                count(&world, "C"),
                count(&world, "AnimationFinished"),
            ));
        }
        log
    };
    assert_eq!(play(), play());
}

#[test]
fn other_commands_and_classes_are_not_taken() {
    let (mut world, ids) = spawn(&[static_model(1), camera(2), puppet(3)]);
    // A command that none of the three classes has.
    for t in &ids {
        let outcome = world.action_for_test(MacroValue::Entity(*t), "PlayAnimBogus", &[]);
        assert_eq!(outcome, ActionOutcome::Unsupported);
    }
    // `Stop` is the camera's, not a static model's.
    assert_eq!(
        world.action_for_test(MacroValue::Entity(ids[0]), "Stop", &[]),
        ActionOutcome::Unsupported
    );
}

#[test]
fn play_anim_net_plays_like_play_anim_and_the_call_answers_the_length() {
    let (mut world, ids) = spawn(&[puppet(1)]);
    world.set_puppet_model_clips(PARAMS, clips(&[("Wave", 1.5)]), 0.2);
    act(&mut world, ids[0], "PlayAnimNet", &[s("Wave")]);
    let layer = world.macro_animations(ids[0]);
    assert_eq!(
        (layer[0].clip.as_str(), layer[0].mode, layer[0].seconds),
        ("Wave", MacroAnimMode::Once, Some(1.5))
    );
    let answer = world.call_macro_for_test(MacroValue::Entity(ids[0]), "PlayAnimNet", &[s("Wave")]);
    assert_eq!(answer, Some(MacroValue::Float(1.5)));
    let answer = world.call_macro_for_test(MacroValue::Entity(ids[0]), "PlayAnimNet", &[s("Nope")]);
    assert_eq!(
        answer,
        Some(MacroValue::Float(0.0)),
        "a clip the model lacks lasts 0 s"
    );
    act(&mut world, ids[0], "StopAnimNet", &[]);
    assert!(world.macro_animations(ids[0]).is_empty());
}

#[test]
fn a_scripted_melee_swing_holds_the_script_for_the_swings_clip() {
    use crate::enemy_attacks::{AttackTables, MeleeSwing};
    use crate::model_clips::{ClipAlternative, ClipTable};

    let (mut world, ids) = spawn(&[puppet(1)]);
    let swing = MeleeSwing {
        animation: "Hit".into(),
        blasts: Vec::new(),
    };
    let table = ClipTable::from_resolved([(
        "Hit".to_string(),
        vec![ClipAlternative {
            weight: 1,
            clip: "Smash".into(),
            seconds: Some(1.2),
            // T09-020f: the clip's macro event is sent (the Transformer's `WallHit`).
            blasts: vec![crate::model_clips::BlastEvent {
                first_pass_only: false,
                kind: crate::model_clips::BlastKind::Macro,
                id: "WallHit".into(),
                seconds: 0.5,
                period: 0.0,
                places: Vec::new(),
            }],
        }],
    )]);
    let p = world.puppet_mut(ids[0]).unwrap();
    p.brain = Some(crate::brain::PuppetBrain {
        def: Arc::new(
            crate::behavior::CompiledBehavior::compile(&crate::behavior::tests::sample_behavior())
                .unwrap(),
        ),
        attacks: AttackTables {
            swings: vec![("Melee".into(), swing)],
            ..AttackTables::default()
        },
    });
    p.actions.set_clips(Some(Arc::new(table)));
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "AttackMelee", vec![text("Melee")], false),
            done("Done"),
        ],
    );
    ticks(&mut world, 25);
    assert_eq!(count(&world, "WallHit"), 0);
    ticks(&mut world, 10);
    assert_eq!(
        count(&world, "WallHit"),
        1,
        "the clip's macro event at 0.5 s"
    );
    // 1.2 s less the 0.2 s blend: 60 ticks.
    ticks(&mut world, 20);
    assert_eq!(count(&world, "Done"), 0);
    assert_eq!(world.macro_animations(ids[0])[0].clip, "Smash");
    ticks(&mut world, 10);
    assert_eq!(count(&world, "Done"), 1);
}

#[test]
fn a_static_model_s_sounds_are_heard_as_far_as_its_record_says() {
    let near = static_model(2).member(
        "CStaticModelProperties",
        "ep_fSoundFallOff",
        RecordValue::Float(20.0),
    );
    let (world, ids) = spawn(&[static_model(1), near]);
    let range = |i: usize| {
        let (model, range) = world.static_model_sound(ids[i]).unwrap();
        assert_eq!(model, MODEL);
        (range.hot_spot, range.fall_off)
    };
    assert_eq!(range(0), (10.0, 50.0));
    assert_eq!(range(1), (10.0, 20.0));
}

/// T09-271: a looping clip sends its events in every round, not in the first only.
#[test]
fn a_looping_clip_owes_its_events_every_round() {
    let one = vec![(0.5, "ArrowFired".to_string(), Vec::new())];
    let rounds = super::repeat_moments(one.clone(), 2.0);
    assert!(rounds.len() >= 50, "{}", rounds.len());
    assert!((rounds[1].0 - 2.5).abs() < 1e-4 && (rounds[2].0 - 4.5).abs() < 1e-4);
    // No period, no rounds to come; no events, nothing.
    assert_eq!(super::repeat_moments(one.clone(), 0.0), one);
    assert!(super::repeat_moments(Vec::new(), 2.0).is_empty());
    // A very short clip is capped.
    assert_eq!(super::repeat_moments(one, 0.01).len(), 400);
}

/// T09-843: an event flagged for the first pass of a loop is owed once.
#[test]
fn a_first_pass_event_of_a_looping_clip_is_owed_once() {
    let event = |id: &str, first_pass_only| crate::model_clips::BlastEvent {
        first_pass_only,
        kind: crate::model_clips::BlastKind::Macro,
        id: id.into(),
        seconds: 0.5,
        period: 0.0,
        places: Vec::new(),
    };
    let mut clips = crate::model_clips::ModelClips::with_clips([("Fire".to_string(), 2.0)]);
    clips.clips[0].blasts = vec![event("Once", true), event("Every", false)];
    let owed = super::looping_moments(&clips, "Fire", 1.0, 2.0);
    let count = |name: &str| owed.iter().filter(|m| m.1 == name).count();
    assert_eq!(count("Once"), 1);
    assert!(count("Every") > 1);
}

/// T09-108: a static model stored in the world (a reference to an object, no file) has its clips
/// from the level's own objects: a wait lasts the clip, not the placeholder.
#[test]
fn an_embedded_static_models_clips_come_with_the_level() {
    let embedded = |id, object| {
        plain(id, "CStaticModelEntity").member(
            "CStaticModelProperties",
            "1",
            RecordValue::Ref(Some(object)),
        )
    };
    let records = [embedded(1, 40), embedded(2, 41), embedded(3, 42)];
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let ids: Vec<_> = report.entities.iter().filter_map(|&(_, id)| id).collect();
    world.collect_embedded_anims(&records, &report, |object| {
        let push = ss2_format_ans::Animation {
            name: "Push".into(),
            first_frame: 0,
            // `dm_cockaleekie`'s own `Push` is 16 such frames; 100 make a wait to measure.
            last_frame: if object == 42 { 15 } else { 99 },
            seconds_per_frame: 0.01,
            fps: 100.0,
            translations: Vec::new(),
            rotations: Vec::new(),
            scalars: Vec::new(),
            events: Vec::new(),
        };
        // Object 41's set is outside the world: nothing is known about its clips.
        Some(vec![if object != 41 {
            ss2_format_mdl::AnimSetSource::Embedded(ss2_format_ans::AnimSet {
                name: "Animations".into(),
                animations: vec![push],
            })
        } else {
            ss2_format_mdl::AnimSetSource::External("set.ans".into())
        }])
    });
    run(
        &mut world,
        ids[0],
        vec![
            call("m", "PlayAnimWait", vec![text("Push")], false),
            done("Done"),
        ],
    );
    // 1.0 - 0.2 = 0.8 s = 48 ticks (the placeholder would be 2.8 s).
    ticks(&mut world, 40);
    assert_eq!(count(&world, "Done"), 0);
    ticks(&mut world, 15);
    assert_eq!(count(&world, "Done"), 1);
    assert_eq!(world.animation_report().known, 1);

    act(&mut world, ids[1], "PlayAnim", &[s("Push")]);
    assert_eq!(world.animation_report().unresolved, 1);

    // A clip shorter than the trim: nothing to wait for, the script goes straight on.
    let outcome = world.action_for_test(MacroValue::Entity(ids[2]), "PlayAnimWait", &[s("Push")]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert_eq!(world.animation_report().instant_waits, 1);
}
