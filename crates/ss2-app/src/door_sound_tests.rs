use ss2_audio_api::NullAudio;

use super::*;
use crate::model_sounds::Alternative;

/// A door of the first level.
const DOOR: &str = "Content/SeriousSam2/Models/Levels/01_Mdigbo/Architecture/Door_10/Door.mdl";

/// The retail files (data-gated): a door on the move loops, and thuds as it stops.
#[test]
fn a_retail_door_is_heard_moving_and_stopping() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut doors = DoorAudio::new();
    let id = EntityId::new(1, 0);
    doors.door(&mut audio, &vfs, id, true, DOOR, Vec3::ZERO);
    let voice = doors.moving[&id].expect("the loop plays");
    assert!(audio.voice(voice).unwrap().1.looped);
    doors.door(&mut audio, &vfs, id, true, DOOR, Vec3::ZERO);
    assert_eq!(audio.playing_count(), 1);
    doors.door(&mut audio, &vfs, id, false, DOOR, Vec3::ZERO);
    assert!(!audio.is_playing(voice));
    assert_eq!(doors.stops.playing(&audio), 1);
}

/// T06-069: the events of the clip that opens a door, as the spiked door of the canyon has them: a grinding that loops as it
/// starts and a thud as it ends, once for each direction.
#[test]
fn the_clip_of_a_door_is_heard_both_ways() {
    let event = |name: &str, delay: f32, forwards: bool| AnimSound {
        clip: "Open".into(),
        delay,
        cue: AnimCue::Scheme(name.into()),
        first_pass_only: false,
        forwards,
        backwards: !forwards,
        length: 3.0,
    };
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut doors = DoorAudio::new();
    let model = "Models/Spikes.mdl";
    doors.clips.insert(
        model.into(),
        vec![
            event("Closed", 0.0, false),
            event("Move", 0.0, true),
            event("Move", 3.0, false),
            event("Closed", 3.0, true),
        ],
    );
    for (name, looped) in [("Move", true), ("Closed", false)] {
        let plays = Alternative {
            path: format!("Sounds/{name}.wav"),
            weight: 1,
            volume: 1.0,
            pitch: 1.0,
            variation: 0.0,
            looped,
            front_blend: false,
        };
        doors.book.teach(&mut audio, model, name, &[plays]);
    }
    let mut heard = Vec::new();
    let steps = [
        (false, 0.0),
        (true, 0.1),
        (true, 0.6),
        (false, 1.0),
        (true, 0.9),
        (true, 0.2),
        (false, 0.0),
        // A chapter starts again: the door is open at once.
        (false, 1.0),
    ];
    for (moving, openness) in steps {
        let now = DoorNow {
            id: EntityId::new(1, 0),
            moving,
            openness,
            model,
            clip: "open",
            position: Vec3::ZERO,
        };
        doors.clip(&mut audio, &vfs, &now);
        doors.moving.remove(&now.id);
        if moving {
            doors.moving.insert(now.id, None);
        }
        heard.push((doors.clip_loops.len(), doors.clip_voices.playing(&audio)));
    }
    assert_eq!(
        heard,
        [
            (0, 0),
            (1, 0),
            (1, 0),
            (0, 1),
            (1, 1),
            (1, 1),
            (0, 2),
            (0, 2)
        ]
    );
}
