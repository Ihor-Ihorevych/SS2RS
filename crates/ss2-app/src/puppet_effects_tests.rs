use ss2_format_ans::{AnimEvent, Animation, EventParam, EventValue};
use ss2_game::combat_fx_data::Weighted;
use ss2_testkit::require_game_data;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use super::{SlotAt, cues_of, table_of};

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
