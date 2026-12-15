use ss2_audio_api::NullAudio;
use ss2_core::math::Mat4;

use super::*;

fn puppet(slot: u32) -> BurningPuppet {
    BurningPuppet {
        entity: EntityId::new(slot, 0),
        params_path: None,
        transform: Mat4::from_translation(Vec3::new(slot as f32, 0.0, 0.0)),
        stretch: 1.0,
        flames: 2,
    }
}

/// The retail install (data-gated): a loop follows each burning puppet, and stops with its fire.
#[test]
fn a_burning_puppet_has_a_loop_until_the_fire_ends() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut burning = BurningAudio::default();
    burning.sync(&mut audio, &vfs, &[puppet(1), puppet(2)]);
    assert_eq!(burning.loops(), 2);
    let voice = burning.voices[&EntityId::new(1, 0)];
    assert!(audio.voice(voice).unwrap().1.looped);
    // The same fire again starts nothing new.
    burning.sync(&mut audio, &vfs, &[puppet(1), puppet(2)]);
    assert_eq!(audio.playing_count(), 2);
    burning.sync(&mut audio, &vfs, &[puppet(2)]);
    assert_eq!(burning.loops(), 1);
    assert!(!audio.is_playing(voice));
    burning.sync(&mut audio, &vfs, &[]);
    assert_eq!(burning.loops(), 0);
}
