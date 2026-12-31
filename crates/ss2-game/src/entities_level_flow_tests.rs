//! Level-flow commands on a hand-built world (T09-073): latent mover animations through a real
//! script, the objective/beacon/secret/effect/sound/message commands, determinism.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::wld_macro::{
    BoolExpr, MacroBlock, MacroFunction, MacroProgram, MacroStatement, ObjExpr,
};
use ss2_sim::{EntityId, Record, RecordMember, RecordValue, Transform};

use super::*;
use crate::entities::player_entity_id;
use crate::way_markers::WayMarkerKind;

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

/// T10-008: the text an objective lists on Netricsa's page is the added text of its record, whether it is a plain
/// text or a translated string.
#[test]
fn objectives_carry_their_listed_text() {
    let translated = plain(1, "SMissionObjectiveEntity").member(
        "SMissionObjectiveEntity",
        "en_strObjAdded",
        RecordValue::Struct(vec![
            RecordMember {
                owner: "CTransString".to_string(),
                name: "1".to_string(),
                value: RecordValue::Text("TTRS:key".to_string()),
            },
            RecordMember {
                owner: "CTransString".to_string(),
                name: "2".to_string(),
                value: RecordValue::Text("Find the village".to_string()),
            },
        ]),
    );
    let plain_text = plain(2, "SMissionObjectiveEntity").member(
        "SMissionObjectiveEntity",
        "en_strObjAdded",
        RecordValue::Text("Open the gate".to_string()),
    );
    let (world, ids) = spawn(&[translated, plain_text, plain(3, "SMissionObjectiveEntity")]);
    assert_eq!(world.objective_text(ids[0]), "Find the village");
    assert_eq!(world.objective_text(ids[1]), "Open the gate");
    assert_eq!(world.objective_text(ids[2]), "");
}

/// T09-082: an objective with spoken text announces its activation, one without stays silent; an ending
/// announces only with its notify flag, after the jingle's wait.
#[test]
fn objectives_announce_what_their_records_say() {
    let text = |t: &str| RecordValue::Text(t.to_string());
    let loud = plain(1, "SMissionObjectiveEntity")
        .member(
            "SMissionObjectiveEntity",
            "en_strObjAddedToSay",
            text("New objective"),
        )
        .member(
            "SMissionObjectiveEntity",
            "en_fObjAddedStay",
            RecordValue::Float(2.0),
        )
        .member(
            "SMissionObjectiveEntity",
            "en_strObjAccomplishedToSay",
            text("Done"),
        )
        .member(
            "SMissionObjectiveEntity",
            "en_bNotifyObjAccomplished",
            RecordValue::Int(1),
        )
        .member(
            "SMissionObjectiveEntity",
            "en_strObjFailedToSay",
            text("Lost"),
        );
    let (mut world, ids) = spawn(&[loud, plain(2, "SMissionObjectiveEntity")]);
    act(&mut world, ids[1], "Activate", &[]);
    act(&mut world, ids[1], "MarkDone", &[]);
    assert!(world.take_script_messages().is_empty(), "silent objective");
    act(&mut world, ids[0], "Activate", &[]);
    let lines = world.take_script_messages();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (lines[0].text.as_str(), lines[0].stay),
        ("New objective", 2.0)
    );
    assert_eq!(lines[0].speaker, Speaker::Netricsa);
    // The notify flag is on for the accomplished text only.
    act(&mut world, ids[0], "MarkFailed", &[]);
    assert!(world.take_script_messages().is_empty());
    act(&mut world, ids[0], "MarkDone", &[]);
    assert_eq!(world.take_script_messages()[0].text, "Done");
}

/// T09-082 (data-gated): no objective of the first two campaign levels announces anything: the activation's spoken
/// text is empty and both notify flags are off, as `secrets-objectives-beacons.md` says of the whole retail data.
#[test]
fn the_retail_objectives_are_silent() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for id in ["1_1_jungle", "1_2_approachingvillage"] {
        let level = levels.iter().find(|l| l.id == id).expect(id);
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        assert!(!world.flow.objective_notices.is_empty(), "{id}");
        for notice in world.flow.objective_notices.values() {
            assert!(notice.activated.say.is_empty(), "{id}: {notice:?}");
            assert!(
                !notice.accomplished.notify && !notice.failed.notify,
                "{id}: {notice:?}"
            );
        }
    }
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

/// T09-092: the current beacon and only it is marked, and an objective only when the level shows it on the scanner
/// and while it is open.
#[test]
fn way_markers_are_the_current_beacon_and_open_scanner_objectives() {
    let mut shown = plain(2, "SMissionObjectiveEntity");
    shown.members.push(RecordMember {
        owner: "SMissionObjectiveEntity".to_string(),
        name: "en_bVisibleOnScanner".to_string(),
        value: RecordValue::Int(1),
    });
    let (mut world, ids) = spawn(&[
        plain(1, "SNavigationalBeaconEntity"),
        shown,
        plain(3, "SMissionObjectiveEntity"),
    ]);
    assert!(world.way_markers().is_empty());
    act(&mut world, ids[0], "SetCurrentBeacon", &[]);
    act(&mut world, ids[1], "Activate", &[]);
    act(&mut world, ids[2], "Activate", &[]);
    let kinds: Vec<_> = world.way_markers().iter().map(|m| m.kind).collect();
    assert_eq!(kinds, vec![WayMarkerKind::Beacon, WayMarkerKind::Objective]);
    act(&mut world, ids[1], "MarkDone", &[]);
    assert_eq!(world.way_markers().len(), 1);
}

/// T09-291: the radar points to the current beacon (by direction only when its record says so) and to the scanner's
/// objectives while open or failed, not when done.
#[test]
fn radar_points_are_the_beacon_and_open_or_failed_scanner_objectives() {
    use crate::radar::RadarKind;
    let shown = |id| {
        plain(id, "SMissionObjectiveEntity").member(
            "SMissionObjectiveEntity",
            "en_bVisibleOnScanner",
            RecordValue::Int(1),
        )
    };
    let (mut world, ids) = spawn(&[
        plain(1, "SNavigationalBeaconEntity").member(
            "SNavigationalBeaconEntity",
            "en_bDirectionOnly",
            RecordValue::Int(1),
        ),
        shown(2),
        shown(3),
        plain(4, "SMissionObjectiveEntity"),
    ]);
    assert!(world.radar_points().is_empty());
    act(&mut world, ids[0], "SetCurrentBeacon", &[]);
    for &id in &ids[1..] {
        act(&mut world, id, "Activate", &[]);
    }
    let got = |world: &GameplayWorld| -> Vec<_> {
        world
            .radar_points()
            .iter()
            .map(|p| (p.kind, p.direction_only))
            .collect()
    };
    assert_eq!(
        got(&world),
        vec![
            (RadarKind::Beacon, true),
            (RadarKind::Objective, false),
            (RadarKind::Objective, false)
        ]
    );
    act(&mut world, ids[1], "MarkDone", &[]);
    act(&mut world, ids[2], "MarkFailed", &[]);
    assert_eq!(
        got(&world),
        vec![
            (RadarKind::Beacon, true),
            (RadarKind::FailedObjective, false)
        ]
    );
}

/// T09-292: an effect's own sound plays by itself when the effect auto starts, else it goes with `Start` and
/// `Terminate`.
#[test]
fn an_effects_sound_goes_with_the_effect() {
    let effect = |id: u32, auto: i64, flags: i64| {
        let part = |name: &str, value| RecordMember {
            owner: "CParticleEffectSound".to_string(),
            name: name.to_string(),
            value,
        };
        plain(id, "CEffectEntity")
            .member("CEffectEntity", "en_bAutoStart", RecordValue::Int(auto))
            .member(
                "CEffectProperties",
                "10",
                RecordValue::Struct(vec![
                    part("pes_pbsSound", RecordValue::File("fire.wav".into())),
                    part("pes_fFallOff", RecordValue::Float(8.0)),
                    part("pes_ulFlags", RecordValue::Int(flags)),
                ]),
            )
    };
    let (mut world, ids) = spawn(&[effect(1, 1, 3), effect(2, 0, 3), effect(3, 0, 2)]);
    let sounds = world.static_sounds();
    assert_eq!(sounds.len(), 3);
    assert!(sounds[0].autoplay && sounds[0].loops() && !sounds[1].autoplay);
    assert_eq!(sounds[0].fall_off, 8.0);
    act(&mut world, ids[0], "Start", &[]);
    assert!(world.take_static_sound_commands().is_empty());
    act(&mut world, ids[1], "Start", &[]);
    act(&mut world, ids[2], "Start", &[]);
    act(&mut world, ids[1], "Terminate", &[]);
    assert_eq!(
        world.take_static_sound_commands(),
        vec![
            StaticSoundCommand::PlayLooping(ids[1]),
            StaticSoundCommand::PlayOnce(ids[2]),
            StaticSoundCommand::Stop(ids[1]),
        ]
    );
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
fn a_found_secret_tells_its_finder_once() {
    let text = RecordValue::Struct(vec![
        RecordMember::new("CTransString", "1", RecordValue::Text("KEY".into())),
        RecordMember::new("CTransString", "2", RecordValue::Text("A secret!".into())),
    ]);
    let secret = plain(1, "CSecretEntity")
        .member("CSecretEntity", "en_strMessage", text)
        .member("CSecretEntity", "en_fMessageStay", RecordValue::Float(3.0))
        .member("CSecretEntity", "en_bPlayHappyMusic", RecordValue::Int(1))
        .member(
            "CSecretEntity",
            "en_pbsSpeechSound",
            RecordValue::File("Sounds/netricsa.ogg".into()),
        )
        .member(
            "CSecretEntity",
            "en_pbsHappyMusic",
            RecordValue::File("Sounds/found.wav".into()),
        );
    let (mut world, ids) = spawn(&[secret]);
    act(&mut world, ids[0], "MarkFulfilled", &[]);
    act(&mut world, ids[0], "MarkFulfilled", &[]);
    let said = world.take_script_messages();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].speaker, Speaker::Netricsa);
    assert_eq!(said[0].text, "A secret!");
    assert_eq!(said[0].stay, 3.0);
    assert_eq!(said[0].sound.as_deref(), Some("Sounds/netricsa.ogg"));
    assert_eq!(said[0].jingle.as_deref(), Some("Sounds/found.wav"));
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
    assert_eq!(world.effect_starts(ids[0]), 1);
    act(&mut world, ids[0], "Start", &[]);
    assert_eq!(
        world.effect_starts(ids[0]),
        2,
        "a running effect starts again"
    );
    act(&mut world, ids[0], "Stop", &[]);
    assert_eq!(world.effect_state(ids[0]), Some(EffectState::Stopped));
    act(&mut world, ids[1], "Start", &[]);
    assert_eq!(
        world.effect_state(ids[1]),
        Some(EffectState::Started),
        "auto start refuses (it started at boot)"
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
    // The accepted commands, in order, for the audio layer; the autoplay sound's refused one is not among them.
    use StaticSoundCommand::{PlayLooping, PlayOnce, Stop, StopLooping};
    let s = ids[2];
    assert_eq!(
        world.take_static_sound_commands(),
        [
            PlayLooping(s),
            StopLooping(s),
            PlayOnce(s),
            StopLooping(s),
            Stop(s)
        ]
    );
    assert!(world.take_static_sound_commands().is_empty(), "taken");
}

/// The static sounds as the level placed them, for the audio layer (members as the `.wld` stores them,
/// `docs/re/worldcontent-sound-media.md` section 1).
#[test]
fn static_sounds_carry_their_placement_and_numbers() {
    let entity = "SStaticSoundEntity";
    let sound = plain(7, entity)
        .member(
            entity,
            "3",
            RecordValue::File("Sounds/Ambient/Wind01.wav".into()),
        )
        .member(entity, "4", RecordValue::Int(7))
        .member(entity, "5", RecordValue::Int(1))
        .member(entity, "20", RecordValue::Float(1.25))
        .member(entity, "21", RecordValue::Float(0.05))
        .member(entity, "22", RecordValue::Float(2.0))
        .member(entity, "23", RecordValue::Float(150.0))
        .member(entity, "17", RecordValue::Float(2.0))
        .member("SStaticSoundProperties", "5", RecordValue::Float(30.0));
    let mut placed = sound.clone();
    placed.id = 8;
    placed.placement = Some(Transform::from_translation([1.0, 2.0, 3.0]));
    let (world, ids) = spawn(&[sound, placed]);
    let sounds = world.static_sounds();
    assert_eq!(sounds.len(), 2);
    let a = &sounds[1];
    assert_eq!(a.entity, ids[1]);
    assert_eq!(a.sound, "Sounds/Ambient/Wind01.wav");
    assert!(a.loops() && a.autoplay);
    assert_eq!(
        (a.pitch, a.delay, a.fall_off, a.hot_spot),
        (1.25, 2.0, 150.0, 30.0)
    );
    assert_eq!(
        a.volume, 1.0,
        "the volume is clamped to 0..1 like the original's creation"
    );
    assert!((a.pitch_random - 0.05).abs() < 1e-6);
    assert_eq!(a.position, Vec3::new(1.0, 2.0, 3.0));
    // A static sound with no sound file is not listed.
    let (world, _) = spawn(&[plain(1, entity)]);
    assert!(world.static_sounds().is_empty());
}

#[test]
fn a_portal_leads_to_its_chapters_start_by_seat_while_it_is_active() {
    let mut chapter = plain(1, "CChapterInfoEntity");
    chapter.placement = Some(Transform::from_translation([10.0, 0.0, 20.0]));
    let portal =
        plain(2, "CPortalEntity").member("SBaseProperties", "1", RecordValue::Ref(Some(1)));
    let (mut world, ids) = spawn(&[chapter, portal]);
    let at = |world: &GameplayWorld, feet, slot| {
        world
            .portal_destination(&crate::player_hull::PlayerHull::standing(feet), slot)
            .map(|p| p.position)
    };
    assert_eq!(at(&world, Vec3::ZERO, 0), None, "not switched on");
    act(&mut world, ids[1], "Activate", &[]);
    assert!(world.portal_active(ids[1]));
    assert_eq!(at(&world, Vec3::ZERO, 0), Some(Vec3::new(9.0, 0.0, 20.0)));
    assert_eq!(at(&world, Vec3::ZERO, 3), Some(Vec3::new(11.0, 0.0, 21.0)));
    assert_eq!(at(&world, Vec3::ZERO, 16), Some(Vec3::new(10.0, 0.0, 20.0)));
    assert_eq!(at(&world, Vec3::ZERO, 40), Some(Vec3::new(12.0, 0.0, 22.0)));
    assert_eq!(at(&world, Vec3::new(4.0, 0.0, 0.0), 0), None, "not touched");
    assert_eq!(world.portal_models().len(), 1);
    // T08-085: for a team it comes up out of the ground in the time of its animation.
    assert_eq!(
        world.portal_open(ids[1]),
        Some(0.0),
        "T08-125: a level starts with every portal in the ground"
    );
    world.set_portal_anim_len(ids[1], 2.0);
    world.step_portal_looks(0.5);
    assert_eq!(world.portal_open(ids[1]), Some(0.25));
    // A player who joins now sees it as it is.
    let mut late = world.clone();
    act(&mut late, ids[1], "Deactivate", &[]);
    late.step_portal_looks(9.0);
    assert_eq!(late.portal_open(ids[1]), Some(0.0));
    late.replica_apply(&world.replica_capture());
    assert!(late.portal_active(ids[1]));
    assert_eq!(late.portal_open(ids[1]), Some(0.25));
    world.step_portal_looks(9.0);
    assert_eq!(world.portal_open(ids[1]), Some(1.0));
    act(&mut world, ids[1], "Deactivate", &[]);
    assert_eq!(at(&world, Vec3::ZERO, 0), None);
    world.step_portal_looks(1.5);
    assert_eq!(world.portal_open(ids[1]), Some(0.25), "and goes down again");
}

#[test]
fn usage_is_a_flag() {
    let (mut world, ids) = spawn(&[plain(1, "SDoorEntity")]);
    assert!(!world.usage_enabled(ids[0]));
    act(&mut world, ids[0], "EnableUsage", &[]);
    assert!(world.usage_enabled(ids[0]));
    act(&mut world, ids[0], "DisableUsage", &[]);
    assert!(!world.usage_enabled(ids[0]));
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

/// T06-069: `SayPuppet(character, sound, text, seconds)` (the shaman of the temple level): the character comes first,
/// and one that is not there says and writes nothing.
#[test]
fn a_characters_line_names_who_says_it() {
    let mut world = GameplayWorld::new();
    let p = player_entity_id(0);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    let shaman = EntityId::from_u64(77);
    let said = |who| {
        [
            who,
            MacroValue::Str("Sounds/bye.ogg".into()),
            MacroValue::Str("Bye, bye.".into()),
            MacroValue::Float(0.5),
        ]
    };
    act(&mut world, p, "SayPuppet", &said(MacroValue::Null));
    assert!(world.take_script_messages().is_empty());
    act(
        &mut world,
        p,
        "SayPuppet",
        &said(MacroValue::Entity(shaman)),
    );
    let lines = world.take_script_messages();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].speaker, Speaker::Puppet);
    assert_eq!(lines[0].puppet, Some(shaman));
    assert_eq!(lines[0].sound.as_deref(), Some("Sounds/bye.ogg"));
    assert_eq!((lines[0].text.as_str(), lines[0].stay), ("Bye, bye.", 0.5));
}

/// T09-538: `ClearConversation` of a player (the Netricsa tips of `3_1_chifang_suburbs` cut each
/// other off with it) reaches the HUD and the voices in order with the lines around it.
#[test]
fn clearing_the_conversation_is_heard_between_the_lines() {
    let mut world = GameplayWorld::new();
    let p = player_entity_id(0);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    let say = |text: &str| {
        [
            MacroValue::Null,
            MacroValue::Str(text.into()),
            MacroValue::Float(2.0),
        ]
    };
    act(&mut world, p, "SayNetricsa", &say("first"));
    act(&mut world, p, "ClearConversation", &[]);
    act(&mut world, p, "SayNetricsa", &say("second"));
    let msgs = world.take_script_messages();
    let order: Vec<(bool, &str)> = msgs.iter().map(|m| (m.clear, m.text.as_str())).collect();
    assert_eq!(order, [(false, "first"), (true, ""), (false, "second")]);
    assert_eq!(msgs[1].player, p);
    assert!(
        world.unsupported_actions_by_class().is_empty(),
        "the command is taken"
    );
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

// ---- T09-081: effects, static sounds -------------------------------------------------------

fn sound(id: u32, autoplay: bool) -> Record {
    plain(id, "SStaticSoundEntity").member(
        "SStaticSoundEntity",
        "5",
        RecordValue::Int(autoplay.into()),
    )
}

/// The effect's emitting commands (`CParticleEffectEntity`): refused with auto start, otherwise they
/// flip the emitting flag; `Terminate` enters state 2.
#[test]
fn effect_emitting_and_terminate() {
    let (mut world, ids) = spawn(&[
        plain(1, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
        plain(2, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1)),
    ]);
    assert_eq!(world.effect_state(ids[0]), Some(EffectState::Idle));
    assert_eq!(world.effect_emitting(ids[0]), Some(false));
    assert_eq!(
        world.effect_state(ids[1]),
        Some(EffectState::Started),
        "an auto start effect starts at boot"
    );
    assert_eq!(world.effect_emitting(ids[1]), Some(true));

    act(&mut world, ids[0], "EnableEmitting", &[]);
    assert_eq!(world.effect_emitting(ids[0]), Some(true));
    assert_eq!(
        world.effect_state(ids[0]),
        Some(EffectState::Idle),
        "emitting is not a state change"
    );
    act(&mut world, ids[0], "DisableEmitting", &[]);
    assert_eq!(world.effect_emitting(ids[0]), Some(false));
    act(&mut world, ids[0], "Start", &[]);
    assert_eq!(world.effect_emitting(ids[0]), Some(true));
    act(&mut world, ids[0], "Terminate", &[]);
    assert_eq!(world.effect_state(ids[0]), Some(EffectState::Terminating));
    assert_eq!(world.effect_emitting(ids[0]), Some(false));

    for name in ["DisableEmitting", "Terminate", "Stop"] {
        act(&mut world, ids[1], name, &[]);
        assert_eq!(
            world.effect_state(ids[1]),
            Some(EffectState::Started),
            "{name}: auto start refuses"
        );
        assert_eq!(world.effect_emitting(ids[1]), Some(true), "{name}");
    }
}

/// `PlayOnceWait` suspends the script for the sound's length (4 s), then runs the next statement;
/// the entity is back to state 0 and the command carries the fades clamped to the length.
#[test]
fn play_once_wait_suspends_the_script_for_the_sounds_length() {
    let (mut world, ids) = spawn(&[sound(1, false)]);
    world.set_static_sound_length(ids[0], 4.0);
    let mut vars = BTreeMap::new();
    vars.insert("s".to_string(), MacroValue::Entity(ids[0]));
    let wait = MacroStatement::Action {
        object: ObjExpr::Var("s".into()),
        name: "PlayOnceWait".into(),
        args: vec![
            ss2_sim::wld_macro::MacroVariant::Float(1.0),
            ss2_sim::wld_macro::MacroVariant::Float(9.0),
        ],
        is_async: false,
    };
    world.add_macro_instance(ids[0], program(vec![wait, done()]), "Main", vars);
    ticks(&mut world, 1);
    assert_eq!(
        world.static_sound_mode(ids[0]),
        Some(StaticSoundMode::OnceWait)
    );
    assert_eq!(
        world.take_static_sound_commands(),
        [StaticSoundCommand::PlayOnceWait(ids[0], 1.0, 4.0)],
        "the fade-out is cut to the sound's length"
    );
    ticks(&mut world, 235);
    assert_eq!(done_count(&world), 0, "still waiting 3.9 s in");
    ticks(&mut world, 10);
    assert_eq!(done_count(&world), 1, "resumed at the sound's end");
    assert_eq!(
        world.static_sound_mode(ids[0]),
        Some(StaticSoundMode::Stopped)
    );
}

/// Async `PlayOnceWait` does not hold its caller; with auto play on it is refused and does not wait;
/// a sound whose length is unknown ends at once.
#[test]
fn play_once_wait_async_refused_or_unknown_length_does_not_hold_the_script() {
    for (autoplay, is_async, length) in [
        (false, true, Some(4.0)),
        (true, false, Some(4.0)),
        (false, false, None),
    ] {
        let (mut world, ids) = spawn(&[sound(1, autoplay)]);
        if let Some(length) = length {
            world.set_static_sound_length(ids[0], length);
        }
        let mut vars = BTreeMap::new();
        vars.insert("s".to_string(), MacroValue::Entity(ids[0]));
        world.add_macro_instance(
            ids[0],
            program(vec![action("s", "PlayOnceWait", is_async), done()]),
            "Main",
            vars,
        );
        ticks(&mut world, 3);
        assert_eq!(
            done_count(&world),
            1,
            "autoplay {autoplay} async {is_async} length {length:?}"
        );
        if autoplay {
            assert!(world.take_static_sound_commands().is_empty());
        }
    }
}

/// `PlayOnce` ends by itself after the sound's length; a later play replaces the earlier end (one
/// pending think per entity).
#[test]
fn play_once_ends_after_the_sounds_length_and_a_later_play_replaces_the_end() {
    let (mut world, ids) = spawn(&[sound(1, false)]);
    world.set_static_sound_length(ids[0], 2.0);
    act(&mut world, ids[0], "PlayOnce", &[]);
    ticks(&mut world, 100);
    assert_eq!(world.static_sound_mode(ids[0]), Some(StaticSoundMode::Once));
    ticks(&mut world, 25);
    assert_eq!(
        world.static_sound_mode(ids[0]),
        Some(StaticSoundMode::Stopped),
        "2 s later"
    );
    // A second PlayOnce half way through restarts the countdown.
    act(&mut world, ids[0], "PlayOnce", &[]);
    ticks(&mut world, 60);
    act(&mut world, ids[0], "PlayOnce", &[]);
    ticks(&mut world, 90);
    assert_eq!(
        world.static_sound_mode(ids[0]),
        Some(StaticSoundMode::Once),
        "the first end was replaced: 2.5 s after the first play it still plays"
    );
    ticks(&mut world, 40);
    assert_eq!(
        world.static_sound_mode(ids[0]),
        Some(StaticSoundMode::Stopped)
    );
}

#[test]
fn particle_effect_entities_name_their_file_and_stretch() {
    let (world, ids) = spawn(&[
        plain(1, "CEffectEntity")
            .member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1))
            .member(
                "CEffectProperties",
                "1",
                RecordValue::File("Content/Effects/Fire.pfx".into()),
            )
            .member("CEffectProperties", "2", RecordValue::Float(2.5)),
        // No file (an embedded or missing effect): not listed.
        plain(2, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
    ]);
    let setups = world.particle_effects();
    assert_eq!(setups.len(), 1);
    assert_eq!(
        setups[0],
        ParticleEffectSetup {
            entity: ids[0],
            effect: "Content/Effects/Fire.pfx".into(),
            stretch: 2.5,
            auto_start: true,
            serial: Some(1),
        }
    );
}

// ---- which clip a mover plays (T07-060) -------------------------------------------------------

/// A mover clip named `name` moving the `AnimatedMover` bone from the origin to `to` over
/// `frames` frames at `fps`.
fn mover_clip(name: &str, to: [f32; 3], frames: i32, fps: f32) -> ss2_format_ans::Animation {
    use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};
    Animation {
        name: name.into(),
        first_frame: 0,
        last_frame: frames,
        seconds_per_frame: 1.0 / fps,
        fps,
        translations: vec![TranslationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            inverse_bone_length: 0.0,
            keys: vec![
                ss2_format_ans::Key {
                    frame: 0,
                    value: [0.0; 3],
                },
                Key {
                    frame: frames,
                    value: to,
                },
            ],
        }],
        rotations: vec![RotationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            keys: vec![Key {
                frame: 0,
                value: [0.0, 0.0, 0.0, 1.0],
            }],
        }],
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

fn str_arg(s: &str) -> MacroValue {
    MacroValue::Str(s.into())
}

fn action_with(var: &str, name: &str, clip: &str) -> MacroStatement {
    MacroStatement::Action {
        object: ObjExpr::Var(var.into()),
        name: name.into(),
        args: vec![ss2_sim::wld_macro::MacroVariant::Str(clip.into())],
        is_async: false,
    }
}

/// A mover with a `Down` and an `Up` clip, both 1 s at 30 fps.
fn two_clip_mover() -> (GameplayWorld, EntityId) {
    let (mut world, ids) = spawn(&[mover(1)]);
    world.set_mover_clips(
        ids[0],
        vec![
            mover_clip("Down", [0.0, -4.0, 0.0], 30, 30.0),
            mover_clip("Up", [0.0, 4.0, 0.0], 30, 30.0),
        ],
    );
    (world, ids[0])
}

#[test]
fn play_anim_plays_the_clip_the_script_names() {
    let (mut world, m) = two_clip_mover();
    act(&mut world, m, "PlayAnim", &[str_arg("Up")]);
    assert_eq!(world.mover_clip(m).map(|a| a.name.as_str()), Some("Up"));
    world.think_mechanisms(0.5);
    let y = world.mover_position(m).unwrap().y;
    assert!((y - 2.0).abs() < 1e-3, "half way up, got {y}");
    // The second clip, not the set's first: down from the start of `Down`.
    act(&mut world, m, "PlayAnim", &[str_arg("down")]);
    assert_eq!(world.mover_clip(m).map(|a| a.name.as_str()), Some("Down"));
    world.think_mechanisms(2.0);
    let y = world.mover_position(m).unwrap().y;
    assert!((y + 4.0).abs() < 1e-3, "held at the bottom, got {y}");
}

/// No id: the mover's `ep_idAnimation` (`AnimatedMover`, which names no clip) — nothing plays,
/// the mover stays at its default placement, and `PlayAnimWait` of a missing clip waits 0 s.
#[test]
fn an_id_the_mover_does_not_have_plays_nothing() {
    let (mut world, m) = two_clip_mover();
    let start = world.mover_position(m).unwrap();
    act(&mut world, m, "PlayAnimLoop", &[]);
    assert!(world.mover_clip(m).is_none());
    world.think_mechanisms(0.5);
    assert_eq!(world.mover_position(m).unwrap(), start);
    run_script(
        &mut world,
        m,
        vec![action_with("m", "PlayAnimWait", "Sideways"), done()],
    );
    ticks(&mut world, 3);
    assert_eq!(done_count(&world), 1, "a missing clip's wait is 0");
}

/// `PlayAnimWait(id)` waits `(last - first + 1) / fps` of the clip it names: `Up` here is
/// 0..30 at 30 fps, 31/30 s, while the set's first clip is 0..300.
#[test]
fn play_anim_wait_waits_for_the_named_clip() {
    let (mut world, ids) = spawn(&[mover(1)]);
    let m = ids[0];
    world.set_mover_clips(
        m,
        vec![
            mover_clip("Long", [0.0, -4.0, 0.0], 300, 30.0),
            mover_clip("Up", [0.0, 4.0, 0.0], 30, 30.0),
        ],
    );
    run_script(
        &mut world,
        m,
        vec![action_with("m", "PlayAnimWait", "Up"), done()],
    );
    ticks(&mut world, 60);
    assert_eq!(done_count(&world), 0, "still waiting 1 s in");
    ticks(&mut world, 6);
    assert_eq!(done_count(&world), 1, "resumed after 31/30 s");
}

/// `OnTrigger` resumes the current clip, which after boot is none; the clip's own clock ran on
/// while the mover was stopped (T09-164), so the mover jumps to where the clip is now.
#[test]
fn a_trigger_resumes_the_current_clip_and_none_after_boot() {
    let (mut world, m) = two_clip_mover();
    let start = world.mover_position(m).unwrap();
    world.mover_on_trigger(m);
    world.think_mechanisms(0.5);
    assert_eq!(world.mover_position(m).unwrap(), start, "no clip yet");
    // `Up` looping: 0..30 at 30 fps, a pass of 31/30 s.
    act(&mut world, m, "PlayAnimLoop", &[str_arg("Up")]);
    world.think_mechanisms(0.5);
    act(&mut world, m, "Stop", &[]);
    world.think_mechanisms(0.25);
    let y = world.mover_position(m).unwrap().y;
    assert!((y - 2.0).abs() < 1e-3, "held where it stopped, got {y}");
    world.mover_on_trigger(m);
    world.think_mechanisms(0.0);
    let y = world.mover_position(m).unwrap().y;
    assert!((y - 3.0).abs() < 1e-3, "0.75 s into `Up`, got {y}");
}

// ---- events of mover clips (T09-164) ---------------------------------------------------------

/// A `CSamMacroEvent` named `name` at `frame`.
fn macro_event(name: &str, frame: f32) -> ss2_format_ans::AnimEvent {
    ss2_format_ans::AnimEvent {
        class: "CSamMacroEvent".into(),
        frame,
        flags: 0,
        only_in_first_loop: false,
        params: vec![ss2_format_ans::EventParam {
            owner: "CSamMacroEvent".into(),
            name: "sme_idEvent".into(),
            value: ss2_format_ans::EventValue::Name(name.into()),
        }],
    }
}

fn raised(world: &GameplayWorld, name: &str) -> usize {
    world.named_event_counts().get(name).copied().unwrap_or(0)
}

/// Mirrors `1_6`'s fuze: frames 0..4 at 3 fps, `Fuze_End` on frame 3 (1 s in). A script that
/// plays the clip and waits for the event goes on once the clip reaches it, not before.
#[test]
fn a_clip_s_macro_event_is_raised_on_the_mover_and_wakes_the_waiting_script() {
    let (mut world, ids) = spawn(&[mover(1)]);
    let m = ids[0];
    let mut fuze = mover_clip("Fuze", [0.0, 1.0, 0.0], 4, 3.0);
    fuze.events.push(macro_event("Fuze_End", 3.0));
    world.set_mover_clips(m, vec![fuze]);
    run_script(
        &mut world,
        m,
        vec![
            action_with("m", "PlayAnim", "Fuze"),
            MacroStatement::Wait(BoolExpr::Event {
                kind: ss2_sim::wld_macro::EventKind::Single,
                events: vec![(ObjExpr::Var("m".into()), "Fuze_End".into())],
            }),
            done(),
        ],
    );
    let step = |w: &mut GameplayWorld, n: usize| {
        for _ in 0..n {
            w.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
            w.think_mechanisms(1.0 / 60.0);
        }
    };
    step(&mut world, 50);
    assert_eq!(raised(&world, "Fuze_End"), 0, "not before 1 s");
    assert_eq!(done_count(&world), 0);
    step(&mut world, 20);
    assert_eq!(raised(&world, "Fuze_End"), 1, "raised once, at 1 s");
    assert_eq!(done_count(&world), 1, "the waiting script went on");
    step(&mut world, 120);
    assert_eq!(
        raised(&world, "Fuze_End"),
        1,
        "a one-shot clip raises it once"
    );
}

/// Mirrors `2_4`'s `Lift_Lowered` (frames 0..1 at 0.5 fps, the event on the last frame): an
/// event on the last frame fires as a one-shot clip reaches its end, and a stopped mover raises
/// nothing until it moves again.
#[test]
fn an_event_on_the_last_frame_fires_at_the_end_and_a_stopped_mover_raises_nothing() {
    let (mut world, ids) = spawn(&[mover(1)]);
    let m = ids[0];
    let mut lift = mover_clip("Default", [0.0, -1.0, 0.0], 1, 0.5);
    lift.events.push(macro_event("Lift_Lowered", 1.0));
    world.set_mover_clips(m, vec![lift]);
    let step = |w: &mut GameplayWorld, seconds: f32| {
        for _ in 0..(seconds * 30.0).round() as usize {
            w.think_mechanisms(1.0 / 30.0);
            w.think_triggers(1.0 / 30.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
        }
    };
    act(&mut world, m, "PlayAnim", &[str_arg("Default")]);
    step(&mut world, 1.0);
    act(&mut world, m, "Stop", &[]);
    step(&mut world, 3.0);
    assert_eq!(raised(&world, "Lift_Lowered"), 0, "stopped half way");
    world.mover_on_trigger(m);
    step(&mut world, 0.1);
    assert_eq!(
        raised(&world, "Lift_Lowered"),
        1,
        "resumed past its end: the event it passed fires"
    );
}

/// T10-008 (data-gated): every objective of the first two campaign levels carries the text its page lists, as plain
/// text with no lookup key left on it.
#[test]
fn the_retail_objectives_carry_their_text() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for id in ["1_1_jungle", "1_2_approachingvillage"] {
        let level = levels.iter().find(|l| l.id == id).expect(id);
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        let objectives = world.flow.objectives.len();
        assert!(objectives > 0, "{id} has objectives");
        assert_eq!(world.flow.objective_texts.len(), objectives, "{id}");
        for text in world.flow.objective_texts.values() {
            assert!(!text.starts_with("TTRS:") || text.contains('='), "{text}");
        }
        eprintln!(
            "{id}: {:?}",
            world.flow.objective_texts.values().collect::<Vec<_>>()
        );
    }
}

/// A `CEnvSFXEntity` record (T09-426): preset and the three edge lengths, placed at `at`.
fn environment_box(id: u32, preset: i64, size: [f64; 3], at: [f32; 3]) -> Record {
    let mut record = plain(id, "CEnvSFXEntity")
        .member("CEnvSFXProperties", "1", RecordValue::Int(preset))
        .member("CEnvSFXProperties", "2", RecordValue::Float(size[0]))
        .member("CEnvSFXProperties", "3", RecordValue::Float(size[1]))
        .member("CEnvSFXProperties", "4", RecordValue::Float(size[2]));
    record.placement = Some(Transform::from_translation(at));
    record
}

#[test]
fn a_sound_environment_box_gives_its_preset_to_a_listener_inside() {
    let (world, _) = spawn(&[
        environment_box(1, 13, [100.0, 40.0, 100.0], [0.0, 0.0, 0.0]),
        environment_box(2, 3, [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]),
    ]);
    assert_eq!(world.sound_environments().len(), 2);
    assert_eq!(world.sound_environment_at(Vec3::new(1.0, 1.0, 1.0)), 3);
    assert_eq!(world.sound_environment_at(Vec3::new(30.0, 1.0, 0.0)), 13);
    // The edge lengths are whole edges: 40 high is 20 each way.
    assert_eq!(world.sound_environment_at(Vec3::new(30.0, 25.0, 0.0)), 0);
    assert_eq!(world.sound_environment_at(Vec3::new(80.0, 0.0, 0.0)), 0);
}

/// Data-gated: the retail levels place their environment boxes (1 in the village, 2 in the city), every preset is a defined one.
#[test]
fn the_retail_levels_place_their_sound_environments() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for (id, count) in [("1_3_village", 1), ("1_4_approachingcity", 2)] {
        let level = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id))
            .expect(id);
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        let boxes = world.sound_environments();
        assert_eq!(boxes.len(), count, "{id}");
        for b in boxes {
            assert!(b.preset < 20, "{id}: {b:?}");
            assert!(b.volume() > 0.0, "{id}: {b:?}");
            eprintln!("{id}: {b:?}");
        }
    }
}

#[test]
fn a_co_op_player_sees_the_effects_the_host_s_scripts_switch() {
    let effect = |n, auto| {
        plain(n, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(auto))
    };
    let (mut host, ids) = spawn(&[effect(1, 0), effect(2, 1), effect(3, 0)]);
    let mut client = host.clone();
    act(&mut host, ids[0], "Start", &[]);
    act(&mut host, ids[2], "Start", &[]);
    act(&mut host, ids[2], "Terminate", &[]);
    client.replica_apply(&host.replica_capture());
    for id in ids {
        assert_eq!(client.effect_state(id), host.effect_state(id));
        assert_eq!(client.effect_emitting(id), host.effect_emitting(id));
    }
    // One who comes in late is told the same.
    let before = client.effects_net();
    client.effects_follow(&[1]);
    assert_eq!(client.effects_net(), before, "another level's list");
}

/// T08-159: the second `Start` of an effect that runs plays it again for a guest too, and one that was started before the guest came is
/// not played for him as if it began now.
#[test]
fn a_co_op_player_sees_a_second_start_and_none_from_before_they_came() {
    let effect = |n, auto| {
        plain(n, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(auto))
    };
    let (mut host, ids) = spawn(&[effect(1, 0), effect(2, 1), effect(3, 0)]);
    let mut client = host.clone();
    act(&mut host, ids[0], "Start", &[]);
    client.replica_apply(&host.replica_capture());
    assert_eq!(client.effect_age(ids[0]), Some(f32::INFINITY), "long ago");
    assert_eq!(
        client.effect_age(ids[1]),
        host.effect_age(ids[1]),
        "both began with the level"
    );
    // Told the same again, it stays so.
    client.replica_apply(&host.replica_capture());
    assert_eq!(client.effect_age(ids[0]), Some(f32::INFINITY));

    let starts = client.effect_starts(ids[0]);
    act(&mut host, ids[0], "Start", &[]);
    act(&mut host, ids[2], "Start", &[]);
    client.replica_apply(&host.replica_capture());
    assert_ne!(client.effect_starts(ids[0]), starts, "started once more");
    for id in [ids[0], ids[2]] {
        assert_eq!(client.effect_state(id), Some(EffectState::Started));
        assert_eq!(client.effect_age(id), Some(0.0), "it began just now");
    }
    // The count comes round, and the state is told beside it.
    for _ in 0..40 {
        let starts = client.effect_starts(ids[0]);
        act(&mut host, ids[0], "Start", &[]);
        client.replica_apply(&host.replica_capture());
        assert_ne!(client.effect_starts(ids[0]), starts);
        assert_eq!(client.effect_state(ids[0]), Some(EffectState::Started));
        assert_eq!(client.effect_emitting(ids[0]), Some(true));
        assert_eq!(client.effect_emitting(ids[2]), Some(true));
    }
    // A host of an older version tells no count: the state is followed as it was.
    let old: Vec<u8> = host.effects_net().iter().map(|b| b & 7).collect();
    let mut client = spawn(&[effect(1, 0), effect(2, 1), effect(3, 0)]).0;
    client.effects_follow(&old);
    assert_eq!(client.effect_state(ids[0]), Some(EffectState::Started));
}

/// T08-085: the model's own detector is a doorway: only who walks into it is taken, and not while
/// the portal is still in the ground.
#[test]
fn a_portal_takes_who_walks_into_its_doorway_and_not_who_passes_it() {
    use crate::player_hull::PlayerHull;
    use crate::prop_hulls::{HullKind, TemplateHull};
    let mut chapter = plain(10, "CChapterInfoEntity");
    chapter.placement = Some(Transform::from_translation([50.0, 0.0, 0.0]));
    let portal =
        plain(11, "CPortalEntity").member("SBaseProperties", "1", RecordValue::Ref(Some(10)));
    let (mut world, ids) = spawn(&[chapter, portal]);
    let id = ids[1];
    world.set_portal_detector(
        id,
        vec![TemplateHull {
            kind: HullKind::Box {
                half: Vec3::new(1.1, 1.5, 0.5),
            },
            position: Vec3::Y * 1.5,
            rotation: ss2_core::math::Quat::IDENTITY,
            part: "Portal".to_string(),
            body: true,
            hinged: false,
        }],
    );
    world.set_portal_anim_len(id, 1.0);
    world.action_for_test(MacroValue::Entity(id), "Activate", &[]);
    let taken = |world: &GameplayWorld, x: f32, z: f32| {
        let player = PlayerHull::standing(Vec3::new(x, 0.0, z));
        world.portal_destination(&player, 0).is_some()
    };
    world.step_portal_looks(0.0);
    assert!(!taken(&world, 0.0, 0.0), "in the ground");
    world.step_portal_looks(2.0);
    assert!(taken(&world, 0.0, 0.0));
    assert!(taken(&world, 1.2, 0.3), "his shoulder touches it");
    assert!(!taken(&world, 0.0, 1.4), "in front of it");
    assert!(!taken(&world, 0.0, -1.4), "and behind");
}

/// T06-066: the cone of a static sound, from its properties record: full angles, the outside volume as it is.
#[test]
fn a_static_sound_with_a_cone_is_quieter_behind_it() {
    let entity = "SStaticSoundEntity";
    let properties = "SStaticSoundProperties";
    let placed = |id, inner: i64| {
        let mut record = plain(id, entity)
            .member(entity, "3", RecordValue::File("Sounds/Wind.wav".into()))
            .member(properties, "17", RecordValue::Int(inner))
            .member(properties, "18", RecordValue::Int(180))
            .member(properties, "9", RecordValue::Float(0.25));
        record.placement = Some(Transform::from_translation([0.0; 3]));
        record
    };
    let (world, _) = spawn(&[placed(1, 120), placed(2, 360)]);
    let cone = world.static_sounds()[0].cone.expect("a cone");
    assert_eq!(world.static_sounds()[1].cone, None, "360 is all around");
    assert_eq!(cone.forward, Vec3::NEG_Z);
    assert_eq!((cone.inner, cone.outer, cone.outside), (120.0, 180.0, 0.25));
    let at = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        cone.volume(Vec3::ZERO, Vec3::new(sin, 0.0, -cos) * 10.0, 1.0)
    };
    assert_eq!(at(0.0), 1.0);
    assert_eq!(at(59.0), 1.0, "half of the 120 degrees");
    assert_eq!(at(91.0), 0.25);
    assert_eq!(at(180.0), 0.25);
    // Between: by the cosine, from 0.5 at 60 degrees to 0 at 90.
    let between = 0.25 + 0.75 * 75.0_f32.to_radians().cos() / 0.5;
    assert!((at(75.0) - between).abs() < 1e-5);
}

/// A lowered sound takes longer, and `PlayOnceWait` waits for the time it takes at its pitch.
#[test]
fn play_once_wait_waits_longer_for_a_lowered_sound() {
    let entity = "SStaticSoundEntity";
    let lowered = sound(1, false)
        .member(entity, "3", RecordValue::File("Sounds/Wind.wav".into()))
        .member(entity, "20", RecordValue::Float(0.5));
    let (mut world, ids) = spawn(&[lowered]);
    world.set_static_sound_length(ids[0], 4.0);
    act(
        &mut world,
        ids[0],
        "PlayOnceWait",
        &[MacroValue::Float(0.0), MacroValue::Float(6.0)],
    );
    assert_eq!(
        world.take_static_sound_commands(),
        [StaticSoundCommand::PlayOnceWait(ids[0], 0.0, 6.0)],
        "6 s of fade fit in the 8 s it takes"
    );
}

/// T09-825: a secret marked with no finder belongs to the player closest to it.
#[test]
fn a_secret_with_no_finder_goes_to_the_closest_player() {
    let mut record = plain(1, "CSecretEntity");
    record.placement = Some(ss2_sim::Transform::from_translation([10.0, 0.0, 0.0]));
    let (mut world, ids) = spawn(&[record]);
    world.sync_player(0, ss2_core::math::Vec3::ZERO, true, 100.0);
    let near = world.sync_player(1, ss2_core::math::Vec3::new(9.0, 0.0, 0.0), true, 100.0);
    act(&mut world, ids[0], "MarkFulfilled", &[]);
    assert_eq!(world.take_script_messages()[0].player, near);
}

/// T09-931: after a reset to a chapter an effect that ran and is started at once plays again, for a guest too; the
/// click of an empty weapon stays the mod's.
#[test]
fn an_effect_plays_again_after_a_reset_to_a_chapter() {
    let (level, ids) = spawn(&[
        plain(1, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
        plain(2, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
    ]);
    let (mut host, mut client) = (level.clone(), level.clone());
    host.set_no_ammo_click("Mod/Click.wav".to_owned());
    for id in &ids {
        act(&mut host, *id, "Start", &[]);
    }
    client.replica_apply(&host.replica_capture());
    let shown = (host.effect_starts(ids[0]), client.effect_starts(ids[0]));

    host.replica_reset(&level);
    client.replica_reset(&level);
    act(&mut host, ids[0], "Start", &[]);
    client.replica_apply(&host.replica_capture());
    assert_ne!(host.effect_starts(ids[0]), shown.0);
    assert_ne!(client.effect_starts(ids[0]), shown.1);
    assert_eq!(client.effect_age(ids[0]), Some(0.0), "it began just now");
    for world in [&host, &client] {
        assert_eq!(world.effect_state(ids[0]), Some(EffectState::Started));
        assert_eq!(world.effect_state(ids[1]), Some(EffectState::Idle));
    }
    host.click_empty(Vec3::ZERO);
    assert!(host.take_world_sounds().iter().any(
        |s| matches!(s, crate::world_sounds::WorldSound::Click { sound, .. } if sound == "Mod/Click.wav")
    ));
}

#[test]
fn an_effects_age_counts_from_its_last_start_and_is_saved() {
    let (mut world, ids) = spawn(&[
        plain(1, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(0)),
        plain(2, "CEffectEntity").member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1)),
    ]);
    assert_eq!(world.effect_age(ids[0]), None, "never started");
    assert_eq!(world.effect_age(ids[1]), Some(0.0), "started at boot");
    let second = TRIGGER_TICK_HZ as u64;
    world.flow_advance(2 * second);
    act(&mut world, ids[0], "Start", &[]);
    world.flow_advance(5 * second);
    assert_eq!(world.effect_age(ids[0]), Some(3.0));
    assert_eq!(world.effect_age(ids[1]), Some(5.0));
    let saved = rmp_serde::to_vec_named(&world.flow).unwrap();
    world.flow = rmp_serde::from_slice(&saved).unwrap();
    assert_eq!(world.effect_age(ids[0]), Some(3.0));
}
