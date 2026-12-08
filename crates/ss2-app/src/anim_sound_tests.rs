use ss2_audio_api::NullAudio;
use ss2_core::math::Vec3;

use super::*;

#[test]
fn each_event_is_passed_once_per_pass() {
    assert_eq!(passed(None, 0.0, false), (-LATE, 0.0));
    assert_eq!(passed(Some(0.2), 0.3, false), (0.2, 0.3));
    assert_eq!(passed(Some(0.9), 0.05, true), (0.9, 0.05), "wrapped");
    assert_eq!(passed(Some(0.5), 0.48, true), (0.5, 0.5), "slid back");
    assert_eq!(passed(Some(0.5), 0.0, false), (-LATE, 0.0), "restarted");
}

const GRUNT: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/SciFi_Grunt.ep";

/// The retail files (data-gated): a soldier of the first level that starts an animation with a
/// sound event is heard, once.
#[test]
fn a_retail_soldier_s_animation_is_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    anims.table(&mut audio, &vfs, GRUNT);
    let table = anims.tables[GRUNT]
        .as_ref()
        .expect("the soldier has sounds");
    let (clip, delay) = table
        .clips
        .iter()
        .find(|(name, _)| name.contains("fire"))
        .map(|(name, events)| (name.clone(), events[0].0))
        .expect("a firing animation with a sound");
    let id = EntityId::new(1, 0);
    let frame = |anims: &mut AnimAudio, audio: &mut NullAudio, phase| {
        let now = Playing {
            id,
            ep_path: GRUNT,
            clip: &clip,
            phase,
            looped: false,
            position: Vec3::ZERO,
            evil: true,
        };
        anims.hear(audio, &vfs, Vec3::ZERO, &|_| None, std::iter::once(now));
    };
    frame(&mut anims, &mut audio, delay);
    assert_eq!(anims.playing(&audio), 1);
    frame(&mut anims, &mut audio, delay + 0.05);
    assert_eq!(anims.playing(&audio), 1);
}

/// The retail files (data-gated): a switch of the first level that a script plays is heard as it
/// moves and as it closes, and a soldier's foot comes down on the ground.
#[test]
fn a_retail_switch_and_footstep_are_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    let switch = "Content/SeriousSam2/Models/Levels/01_Mdigbo/Objects/Switch/Switch.mdl";
    anims.static_table(&mut audio, &vfs, switch);
    let table = anims.static_tables[switch].as_ref().expect("it has sounds");
    let events = &table.clips["switch"];
    assert_eq!(events.len(), 2, "{events:?}");
    assert!((events[1].0 - 2.0).abs() < 0.05, "{events:?}");

    anims.table(&mut audio, &vfs, GRUNT);
    let grunt = anims.tables[GRUNT].as_ref().unwrap();
    assert!(
        grunt
            .clips
            .values()
            .flatten()
            .any(|(_, c)| *c == AnimCue::Step),
        "the soldier's walk has footsteps"
    );
    let ranges = grunt.ranges.ranges(true);
    assert_eq!((ranges.step.hot_spot, ranges.step.fall_off), (1.0, 25.0));
}
