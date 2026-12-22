use ss2_format_ans::{AnimEvent, Animation, EventParam, EventValue};
use ss2_game::combat_fx_data::Weighted;
use ss2_testkit::require_game_data;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use ss2_game::shaker::ShakingParams;

use super::{
    EffectFiles, EntityId, Mat4, ParticleSystem, Playing, PuppetEffectsView, SlotAt, Table, Vec3,
    cues_of, table_of,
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
            let Ok(table) = table_of(&vfs, path.as_str()) else {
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
                position: Vec3::new(7.0, 0.0, 0.0),
                evil: true,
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
