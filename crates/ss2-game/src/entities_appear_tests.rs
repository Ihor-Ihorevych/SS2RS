//! `Disappear`/`Appear` (T09-081).

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::macros::MacroValue;

fn puppet(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([1.0, 2.0, 3.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn model(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn act(world: &mut GameplayWorld, target: EntityId, name: &str) -> ActionOutcome {
    world.action_for_test(MacroValue::Entity(target), name, &[])
}

/// A puppet that disappears is not drawn, hit, a physics collider, targeted or counted, and
/// still is the same living puppet when it appears again.
#[test]
fn a_disappeared_puppet_is_not_drawn_hit_or_targeted_until_it_appears() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet(1), puppet(2)]);
    let (a, b) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    assert_eq!(world.puppet_count(), 2);
    assert!(matches!(
        act(&mut world, a, "Disappear"),
        ActionOutcome::Done
    ));
    assert!(world.is_hidden(a));
    assert_eq!(world.puppet_count(), 1);
    assert_eq!(world.alive_puppets().count(), 1, "not drawn");
    assert_eq!(world.colliders().len(), 1, "no collider: a shot passes");
    assert_eq!(world.damage_target_refs().len(), 1, "not hit");
    assert!(world.puppet(a).is_none(), "not found by the other systems");
    assert!(world.puppet(b).is_some());
    // The puppet is still in the roster, alive in its own right: it is not a death.
    assert_eq!(world.sync_deaths(), 0);
    assert!(matches!(
        act(&mut world, a, "Disappear"),
        ActionOutcome::Done
    ));
    assert!(world.is_hidden(a), "a second Disappear only logs");
    assert!(matches!(act(&mut world, a, "Appear"), ActionOutcome::Done));
    assert!(!world.is_hidden(a));
    assert_eq!(world.puppet_count(), 2);
    assert_eq!(world.colliders().len(), 2);
    assert!(matches!(act(&mut world, b, "Appear"), ActionOutcome::Done));
    assert_eq!(
        world.puppet_count(),
        2,
        "Appear on a visible puppet does nothing"
    );
}

fn puppet_with_params(id: u32) -> Record {
    puppet(id).member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File("content/test/puppet.ep".into()),
    )
}

fn clips(list: &[(&str, f32)]) -> std::sync::Arc<crate::model_clips::ModelClips> {
    std::sync::Arc::new(crate::model_clips::ModelClips::with_clips(
        list.iter().map(|(n, s)| ((*n).to_string(), *s)),
    ))
}

/// T09-093: a puppet whose model has a disappear animation plays it and vanishes when it ends;
/// a nonzero argument, or a model without the clip, vanishes at once; `Appear` cancels the wait.
#[test]
fn a_puppet_plays_its_disappear_animation_before_it_vanishes() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_with_params(1), puppet_with_params(2), puppet(3)]);
    let ids: Vec<EntityId> = report.entities.iter().map(|&(_, e)| e.unwrap()).collect();
    world.set_puppet_model_clips("content/test/puppet.ep", clips(&[("Disappear", 1.5)]), 0.2);
    // No argument: the animation plays first.
    act(&mut world, ids[0], "Disappear");
    assert!(!world.is_hidden(ids[0]), "still there while the clip plays");
    assert_eq!(
        world.macro_animations(ids[0]).len(),
        1,
        "the clip is playing"
    );
    world.vanish_due(1.0);
    assert!(!world.is_hidden(ids[0]));
    world.vanish_due(1.6);
    assert!(world.is_hidden(ids[0]), "gone when the clip is over");
    // A nonzero argument vanishes at once.
    world.action_for_test(
        MacroValue::Entity(ids[1]),
        "Disappear",
        &[MacroValue::Int(3)],
    );
    assert!(world.is_hidden(ids[1]));
    // A model without a clip vanishes at once.
    act(&mut world, ids[2], "Disappear");
    assert!(world.is_hidden(ids[2]));
    // Appear in the middle of the clip keeps the puppet.
    act(&mut world, ids[0], "Appear");
    act(&mut world, ids[0], "Disappear");
    act(&mut world, ids[0], "Appear");
    world.vanish_due(100.0);
    assert!(!world.is_hidden(ids[0]));
}

/// T09-347: the puppet vanishes at the disappear event of its clip, not at the clip's end, and
/// `Appear` shows it at once and plays the appear clip.
#[test]
fn a_puppet_vanishes_at_the_event_of_its_disappear_clip() {
    use crate::model_clips::{BlastEvent, BlastKind, Clip, ModelClips};
    let mut disappear = Clip::plain("Disappear", 2.0);
    disappear.blasts.push(BlastEvent {
        first_pass_only: false,
        kind: BlastKind::PuppetDisappear,
        id: String::new(),
        seconds: 0.5,
        period: 0.0,
        places: Vec::new(),
    });
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_with_params(1)]);
    let id = report.entities[0].1.unwrap();
    world.set_puppet_model_clips(
        "content/test/puppet.ep",
        std::sync::Arc::new(ModelClips::with_full_clips([
            disappear,
            Clip::plain("Appear", 1.0),
        ])),
        0.2,
    );
    act(&mut world, id, "Disappear");
    world.vanish_due(0.4);
    assert!(!world.is_hidden(id));
    world.vanish_due(0.6);
    assert!(
        world.is_hidden(id),
        "gone at the event, before the clip ends"
    );
    act(&mut world, id, "Appear");
    assert!(!world.is_hidden(id));
    assert_eq!(world.macro_animations(id).len(), 1, "the appear clip plays");
}

/// T09-347: a puppet that plays its disappear animation does not think.
#[test]
fn a_puppet_does_not_think_while_its_disappear_animation_plays() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_with_params(1)]);
    let id = report.entities[0].1.unwrap();
    world.set_puppet_model_clips(
        "content/test/puppet.ep",
        clips(&[("Disappear", 100.0)]),
        0.2,
    );
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let player = [Vec3::new(1.0, 2.0, 12.0)];
    let start = world.puppet(id).unwrap().position;
    act(&mut world, id, "Disappear");
    for _ in 0..120 {
        let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
    }
    assert_eq!(world.puppet(id).unwrap().position, start, "it stood still");
}

/// A hidden puppet takes no part in the step loop: it does not move or attack.
#[test]
fn a_disappeared_puppet_does_not_think() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet(1)]);
    let id = report.entities[0].1.unwrap();
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let player = [Vec3::new(1.0, 2.0, 12.0)];
    let start = world.puppet(id).unwrap().position;
    act(&mut world, id, "Disappear");
    for _ in 0..120 {
        let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
    }
    act(&mut world, id, "Appear");
    assert_eq!(world.puppet(id).unwrap().position, start, "it stood still");
    for _ in 0..120 {
        let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
    }
    assert_ne!(
        world.puppet(id).unwrap().position,
        start,
        "back in the loop: it walks to the player"
    );
}

#[test]
fn a_disappeared_static_model_is_hidden_and_appears_again() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[model(1), model(2)]);
    let (a, b) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    assert!(!world.is_hidden(a));
    assert!(matches!(
        act(&mut world, a, "Disappear"),
        ActionOutcome::Done
    ));
    assert!(world.is_hidden(a) && !world.is_hidden(b));
    assert!(matches!(act(&mut world, a, "Appear"), ActionOutcome::Done));
    assert!(!world.is_hidden(a));
}

/// T09-027a: `macDestroyOnePhase` takes a static model whose break leaves nothing out of the
/// world; a model not known to break that way stays and the action is not claimed.
#[test]
fn a_destroyed_static_model_with_no_substitute_is_gone() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[model(1), model(2)]);
    let (a, b) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    world.register_static_breakables(vec![crate::entities::StaticSetup::vanishing(1)]);
    assert!(matches!(
        act(&mut world, a, "macDestroyOnePhase"),
        ActionOutcome::Done
    ));
    assert!(matches!(
        act(&mut world, b, "macDestroyOnePhase"),
        ActionOutcome::Unsupported
    ));
    assert!(world.is_hidden(a) && !world.is_hidden(b));
}

#[test]
fn another_class_is_still_not_handled() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SMissionObjectiveEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))]);
    let id = report.entities[0].1.unwrap();
    assert!(matches!(
        act(&mut world, id, "Disappear"),
        ActionOutcome::Unsupported
    ));
}

/// Data-gated: the placements the campaign's scripts hide are found from the programs; each is
/// a static model entity of its own world.
#[test]
fn the_retail_scripts_name_the_static_models_they_hide() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let mut total = 0;
    let mut levels_with = 0;
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let serials = macro_hidden_serials(&bytes, &records, Some(&vfs));
        // T02-045: the load reads them from the world decoded once; both ways find the same.
        let parsed = ss2_sim::wld_records::ParsedWld::parse(&bytes).unwrap();
        let macros = ss2_sim::wld_macro::macro_world_in(&parsed);
        assert_eq!(
            serials,
            super::macro_hidden_serials_in(&macros, &records, Some(&vfs)),
            "{:?}",
            level.wld
        );
        let known: std::collections::BTreeSet<u32> = records
            .iter()
            .filter(|r| r.class == STATIC_MODEL_CLASS)
            .filter_map(serial_of)
            .collect();
        assert!(serials.is_subset(&known), "{:?}", level.wld);
        total += serials.len();
        levels_with += usize::from(!serials.is_empty());
    }
    eprintln!("T09-081: {total} static models hidden by scripts in {levels_with} levels");
    assert!(total > 0, "some script hides a static model");
}
