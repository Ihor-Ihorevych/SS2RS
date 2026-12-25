use ss2_format_ans::{AnimEvent, Animation, EventParam, EventValue};
use ss2_game::combat_fx_data::Weighted;
use ss2_testkit::require_game_data;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use ss2_game::shaker::ShakingParams;

use super::{
    AliveCue, AliveSet, EffectFiles, EntityId, Mat4, ParticleSystem, Playing, PuppetEffectsView,
    PuppetModel, SlotAt, Table, Vec3, cues_of, table_of,
};

#[test]
fn census_of_the_enemies_effect_events() {
    let dir = require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut folders = vec![VfsPath::new("Content/SeriousSam2/Models").unwrap()];
    let mut with = 0;
    while let Some(folder) = folders.pop() {
        for entry in vfs.list(&folder).unwrap_or_default() {
            let Ok(path) = folder.join(&entry.name) else {
                continue;
            };
            if entry.kind == EntryKind::Dir {
                folders.push(path);
                continue;
            }
            let lower = path.as_str().to_ascii_lowercase();
            if path.extension() != Some("mdl") || !lower.contains("enem") {
                continue;
            }
            let model = PuppetModel::read(&vfs, path.as_str());
            let Ok(table) = model.and_then(|model| table_of(&vfs, &model)) else {
                continue;
            };
            if table.is_empty() {
                continue;
            }
            with += 1;
            let slots: std::collections::BTreeMap<&str, &Option<SlotAt>> = table
                .values()
                .flatten()
                .filter(|c| c.shake.is_none())
                .map(|c| (c.slot.as_str(), &c.at))
                .collect();
            // The spawner's `Body` is the one name no model of theirs has.
            assert!(
                slots
                    .iter()
                    .all(|(slot, at)| at.is_some() || *slot == "Body"),
                "{path}: {slots:?}"
            );
        }
    }
    assert!(with > 0);
}

#[test]
fn an_effect_event_becomes_a_cue_at_its_time_and_slot() {
    let name = |v: &str| EventValue::Name(v.to_owned());
    let event = |class: &str| AnimEvent {
        frame: 13.0,
        class: class.to_owned(),
        flags: 0,
        only_in_first_loop: false,
        params: vec![
            EventParam {
                owner: "CSamEffectAnimEvent".to_owned(),
                name: "seae_idEffect".to_owned(),
                value: name("Fire"),
            },
            EventParam {
                owner: "CSamEffectAnimEvent".to_owned(),
                name: "seae_idLocationAttachment".to_owned(),
                value: name("Barrel01"),
            },
        ],
    };
    let animation = Animation {
        name: "Body_Gun_Fire".to_owned(),
        first_frame: 10,
        last_frame: 20,
        seconds_per_frame: 0.1,
        fps: 10.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: vec![event("CSamEffectAnimEvent"), event("SPuppetSoundAnimEvent")],
    };
    let cues = cues_of(&animation, |effect| {
        vec![Weighted {
            effect: format!("{effect}.pfx"),
            weight: 1,
            scale: 1.0,
        }]
    });
    assert_eq!(cues.len(), 1);
    assert!((cues[0].delay - 0.3).abs() < 1e-5);
    assert_eq!(cues[0].slot, "Barrel01");
    assert_eq!(cues[0].effects[0].effect, "Fire.pfx");
    assert!(cues[0].attached);
}

/// An animation of one second with one event of `params` at 0.3 s.
fn animation_with(class: &str, params: Vec<EventParam>) -> Animation {
    Animation {
        name: "Walk".to_owned(),
        first_frame: 10,
        last_frame: 20,
        seconds_per_frame: 0.1,
        fps: 10.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: vec![AnimEvent {
            frame: 13.0,
            class: class.to_owned(),
            flags: 0,
            only_in_first_loop: false,
            params,
        }],
    }
}

fn shake_params(hot_spot: f32) -> Vec<EventParam> {
    let param = |owner: &str, name: &str, value| EventParam {
        owner: owner.to_owned(),
        name: name.to_owned(),
        value,
    };
    let number = |name: &str, v: f32| param("CShakingParams", name, EventValue::Float(v));
    vec![
        param(
            "CSamShakeEffectAnimEvent",
            "sseae_idLocationAttachment",
            EventValue::Name("Foot".to_owned()),
        ),
        param(
            "CSamShakeEffectAnimEvent",
            "sseae_spShakingParams",
            EventValue::Struct(vec![
                number("sp_fHotSpot", hot_spot),
                number("sp_fFallOff", 40.0),
                number("sp_fYIntensity", 0.2),
            ]),
        ),
    ]
}

#[test]
fn a_shake_event_becomes_a_shake_cue_with_its_numbers() {
    let cues = |hot_spot| {
        let animation = animation_with("CSamShakeEffectAnimEvent", shake_params(hot_spot));
        cues_of(&animation, |_| panic!("a shake plays no effect"))
    };
    let found = cues(12.0);
    assert_eq!(found.len(), 1);
    assert!((found[0].delay - 0.3).abs() < 1e-5);
    assert_eq!(found[0].slot, "Foot");
    let expected = ShakingParams {
        hot_spot: 12.0,
        fall_off: 40.0,
        y_intensity: 0.2,
        ..ShakingParams::default()
    };
    assert_eq!(found[0].shake, Some(expected));
    assert!(cues(f32::NAN).is_empty(), "a broken number starts nothing");
}

#[test]
fn a_step_shakes_from_the_foot_once_and_from_the_puppet_when_there_is_no_foot() {
    let animation = animation_with("CSamShakeEffectAnimEvent", shake_params(12.0));
    let vfs = ss2_vfs::MemoryVfs::new();
    for (has_foot, expected) in [
        (true, Vec3::new(1.0, 2.0, 3.0)),
        (false, Vec3::new(7.0, 0.0, 0.0)),
    ] {
        let mut cues = cues_of(&animation, |_| Vec::new());
        if has_foot {
            cues[0].at = Some(SlotAt {
                attachment: None,
                local: Mat4::IDENTITY,
            });
        }
        let mut view = PuppetEffectsView::default();
        view.tables.insert(
            "spider.ep".to_owned(),
            Table::from([("walk".to_owned(), cues)]),
        );
        let (mut system, mut files) = (
            ParticleSystem::new(ss2_particles::SystemConfig::default()),
            EffectFiles::default(),
        );
        let mut at = |phase| {
            let playing = Playing {
                id: EntityId::new(1, 0),
                ep_path: "spider.ep",
                clip: "Walk",
                phase,
                looped: true,
                pass: 0,
                position: Vec3::new(7.0, 0.0, 0.0),
                evil: true,
                alive: true,
                wading: None,
            };
            let place = |_, _: &SlotAt| Some(Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)));
            let playing = std::iter::once(playing);
            view.follow(playing, &place, Vec3::ZERO, &mut system, &mut files, &vfs)
        };
        assert!(at(0.1).is_empty());
        let shakes = at(0.35);
        assert_eq!(shakes.len(), 1);
        assert_eq!(shakes[0].0, expected);
        assert!(at(0.5).is_empty(), "once a pass");
        assert!(at(0.1).is_empty(), "the walk wrapped round");
        assert_eq!(at(0.4).len(), 1, "and steps again");
    }
}

#[test]
fn a_living_puppet_keeps_its_alive_effects_until_it_dies_or_is_gone() {
    use std::sync::Arc;

    use crate::combat_particles::tests::effect;
    use ss2_game::combat_fx_data::AliveLook;

    let vfs = ss2_vfs::MemoryVfs::new();
    let mut files = EffectFiles::default();
    files.insert(
        "trail.pfx".to_owned(),
        Some(Arc::new(effect(1, 5.0, 40.0, 1.0))),
    );
    let mut view = PuppetEffectsView::default();
    view.tables.insert("ship.ep".to_owned(), Table::new());
    view.alive.insert(
        "ship.ep".to_owned(),
        AliveSet {
            look: AliveLook {
                stretch: 3.0,
                power: 1.0,
            },
            cues: vec![AliveCue {
                at: SlotAt {
                    attachment: None,
                    local: Mat4::IDENTITY,
                },
                effects: vec![Weighted {
                    weight: 1,
                    effect: "trail.pfx".to_owned(),
                    scale: 1.0,
                }],
                own_stretch: true,
            }],
        },
    );
    let mut system = ParticleSystem::new(ss2_particles::SystemConfig::default());
    let place = |_, _: &SlotAt| Some(Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)));
    let frame = |view: &mut PuppetEffectsView,
                 system: &mut ParticleSystem,
                 files: &mut EffectFiles,
                 alive: bool,
                 at: f32| {
        let playing = Playing {
            id: EntityId::new(1, 0),
            ep_path: "ship.ep",
            clip: "Fly",
            phase: 0.0,
            looped: true,
            pass: 0,
            position: Vec3::new(at, 0.0, 0.0),
            evil: true,
            alive,
            wading: None,
        };
        view.follow(
            std::iter::once(playing),
            &place,
            Vec3::ZERO,
            system,
            files,
            &vfs,
        );
        system.update(0.1, Vec3::ZERO);
    };
    frame(&mut view, &mut system, &mut files, true, 10.0);
    assert_eq!(system.len(), 1, "it starts with the puppet");
    frame(&mut view, &mut system, &mut files, true, 10.0);
    assert_eq!(system.len(), 1, "once");
    frame(&mut view, &mut system, &mut files, false, 10.0);
    assert!(view.living.is_empty(), "a body keeps none");
    for _ in 0..40 {
        system.update(0.1, Vec3::ZERO);
    }
    assert_eq!(
        system.len(),
        0,
        "it ends and is removed when its particles are gone"
    );
    // Out of sight it is not started.
    frame(&mut view, &mut system, &mut files, true, 5000.0);
    assert!(view.living.is_empty());
}

#[test]
fn a_first_pass_cue_of_a_looping_clip_starts_in_its_first_round_only() {
    let mut animation = animation_with("CSamShakeEffectAnimEvent", shake_params(10.0));
    let cue = |animation: &Animation| cues_of(animation, |_| Vec::new()).remove(0);
    let every = cue(&animation);
    animation.events[0].flags = 1;
    let once = cue(&animation);
    assert!(once.due(0.2, 0.4, 0) && !once.due(0.2, 0.4, 1));
    assert!(every.due(0.2, 0.4, 1));
    // The loop wrapped in this span: what lies after `from` is still the round before's.
    assert!(once.due(0.25, 0.1, 1));
    assert!(!once.due(0.25, 0.1, 2));
}

#[test]
fn puppets_with_no_alive_effects_leave_the_places_to_those_that_have_them() {
    use super::MAX_ALIVE;
    use std::sync::Arc;

    use crate::combat_particles::tests::effect;

    let vfs = ss2_vfs::MemoryVfs::new();
    let mut files = EffectFiles::default();
    files.insert(
        "trail.pfx".to_owned(),
        Some(Arc::new(effect(1, 5.0, 40.0, 1.0))),
    );
    let mut view = PuppetEffectsView::default();
    for ep in ["plain.ep", "ship.ep"] {
        view.tables.insert(ep.to_owned(), Table::new());
        view.alive.insert(ep.to_owned(), AliveSet::default());
    }
    view.alive.get_mut("ship.ep").unwrap().cues.push(AliveCue {
        at: SlotAt {
            attachment: None,
            local: Mat4::IDENTITY,
        },
        effects: vec![Weighted {
            weight: 1,
            effect: "trail.pfx".to_owned(),
            scale: 1.0,
        }],
        own_stretch: false,
    });
    let mut system = ParticleSystem::new(ss2_particles::SystemConfig::default());
    let place = |_, _: &SlotAt| Some(Mat4::IDENTITY);
    let last = u32::try_from(MAX_ALIVE).unwrap() + 1;
    let playing = (1..=last).map(|n| Playing {
        id: EntityId::new(n, 0),
        ep_path: if n == last { "ship.ep" } else { "plain.ep" },
        clip: "Fly",
        phase: 0.0,
        looped: true,
        pass: 0,
        position: Vec3::X,
        evil: true,
        alive: true,
        wading: None,
    });
    view.follow(playing, &place, Vec3::ZERO, &mut system, &mut files, &vfs);
    assert_eq!(system.len(), 1);
}
