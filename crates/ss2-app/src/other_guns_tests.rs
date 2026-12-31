use ss2_audio_api::{AudioCall, NullAudio};

use super::*;

const DT: f32 = 1.0 / 60.0;

/// The retail files (data-gated): each of the three sounds from the trigger to its end, where the player is, and falls
/// silent when he puts the gun away.
#[test]
fn the_others_held_guns_are_heard_where_they_are() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let here = Vec3::new(3.0, 1.6, -4.0);
    for weapon in [MINIGUN, CIRCULAR_SAW, BEAM_GUN] {
        let mut audio = NullAudio::new();
        let mut gun = OtherGun::default();
        let looped = |audio: &NullAudio| {
            let started = audio.calls().iter().filter_map(|c| match c {
                AudioCall::Play { voice, .. } => audio.voice(*voice),
                _ => None,
            });
            let voices: Vec<_> = started.map(|(_, params)| *params).collect();
            let at = |p: &ss2_audio_api::PlayParams| p.spatial.map(|s| s.position);
            assert!(voices.iter().all(|p| at(p) == Some(here)), "{voices:?}");
            voices.iter().filter(|p| p.looped).count()
        };
        let mut run = |audio: &mut NullAudio, held: Option<u16>, fires: bool, seconds: f32| {
            for tick in 0..(seconds * 60.0) as u32 {
                gun.frame(audio, &vfs, (here, held), (0.3, WORD_LASTS), DT);
                // The word of a held trigger comes five times a second.
                if fires && tick % 12 == 0 {
                    gun.trigger(audio, &vfs, weapon);
                }
            }
        };
        run(&mut audio, Some(weapon), false, 1.0);
        let idle = looped(&audio);
        assert_eq!(
            idle,
            usize::from(weapon == CIRCULAR_SAW),
            "the saw's engine"
        );
        run(&mut audio, Some(weapon), true, 2.0);
        assert!(looped(&audio) > idle, "{weapon} fires");
        run(&mut audio, Some(weapon), false, 1.0);
        assert_eq!(looped(&audio), idle, "{weapon} stops");
        run(&mut audio, Some(weapon), true, 1.0);
        run(&mut audio, None, false, 0.1);
        assert_eq!(looped(&audio), 0, "{weapon} is put away");
    }
}

/// A shot of an ordinary gun is no business of theirs.
#[test]
fn only_three_guns_are_held() {
    assert!(is_held(MINIGUN) && is_held(CIRCULAR_SAW) && is_held(BEAM_GUN));
    assert!(!is_held(3));
}
