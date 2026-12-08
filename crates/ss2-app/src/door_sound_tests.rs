use ss2_audio_api::NullAudio;

use super::*;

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
