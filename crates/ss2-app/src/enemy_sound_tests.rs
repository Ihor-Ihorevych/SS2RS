use ss2_audio_api::NullAudio;

use super::*;

fn alt() -> Alternative {
    Alternative {
        path: "Sounds/Npc/War01.wav".to_owned(),
        weight: 1,
        volume: 0.8,
        pitch: 1.0,
        variation: 0.0,
        looped: false,
    }
}

fn ranges_of(audio: &NullAudio, voice: VoiceId) -> (f32, f32) {
    let (_, params) = audio.voice(voice).expect("the voice plays");
    let spatial = params.spatial.expect("a placed voice");
    (spatial.min_distance, spatial.max_distance)
}

/// An evil puppet is heard to 150 metres and any other to 50 (the global puppet sound ranges); its parameter file's own ranges win (T06-045).
#[test]
fn a_voice_is_heard_over_the_puppet_s_own_range() {
    let none = PuppetSoundOverrides::default();
    assert_eq!(voice_range(&none, true), (10.0, 150.0));
    assert_eq!(voice_range(&none, false), (10.0, 50.0));
    let own = PuppetSoundOverrides {
        puppet: [Some(4.0), Some(80.0)],
        ..PuppetSoundOverrides::default()
    };
    assert_eq!(voice_range(&own, true), (4.0, 80.0));
    assert_eq!(voice_range(&own, false), (4.0, 80.0));
    // A file that sets a fall-off inside the hot spot still gives a span the mixer accepts.
    let odd = PuppetSoundOverrides {
        puppet: [Some(20.0), Some(5.0)],
        ..PuppetSoundOverrides::default()
    };
    let (hot_spot, fall_off) = voice_range(&odd, true);
    assert!(hot_spot > 0.0 && fall_off > hot_spot);
}

/// The range reaches the voice the mixer plays.
#[test]
fn the_range_is_the_voice_s_distance_span() {
    let mut audio = NullAudio::new();
    let mut enemies = EnemyAudio::new();
    let sound = audio.resources().sound("Sounds/Npc/War01.wav");
    let id = EntityId::from_u64(7);
    assert!(enemies.speak(
        &mut audio,
        id,
        sound,
        &alt(),
        Vec3::new(1.0, 2.0, 3.0),
        (10.0, 50.0)
    ));
    let voice = enemies.speaking[&id];
    assert_eq!(ranges_of(&audio, voice), (10.0, 50.0));
}

/// A puppet has one voice: its next cry cuts the one still playing; another puppet's cry is not cut (T06-046).
#[test]
fn a_new_cry_cuts_the_same_puppet_s_voice_only() {
    let mut audio = NullAudio::new();
    let mut enemies = EnemyAudio::new();
    let sound = audio.resources().sound("Sounds/Npc/War01.wav");
    let (a, b) = (EntityId::from_u64(1), EntityId::from_u64(2));
    let at = Vec3::ZERO;
    enemies.speak(&mut audio, a, sound, &alt(), at, (10.0, 150.0));
    let first = enemies.speaking[&a];
    enemies.speak(&mut audio, b, sound, &alt(), at, (10.0, 150.0));
    let other = enemies.speaking[&b];
    assert!(audio.is_playing(first) && audio.is_playing(other));
    enemies.speak(&mut audio, a, sound, &alt(), at, (10.0, 150.0));
    let second = enemies.speaking[&a];
    assert!(!audio.is_playing(first), "the first cry was cut");
    assert!(audio.is_playing(second) && audio.is_playing(other));
    assert_eq!(enemies.playing(&audio), 2);
}

/// A request that names no puppet (a test's, or a level script's) is never cut and cuts nothing.
#[test]
fn a_cry_of_no_puppet_is_not_cut() {
    let mut audio = NullAudio::new();
    let mut enemies = EnemyAudio::new();
    let sound = audio.resources().sound("Sounds/Npc/War01.wav");
    let nobody = EntityId::NULL;
    enemies.speak(&mut audio, nobody, sound, &alt(), Vec3::ZERO, (10.0, 150.0));
    enemies.speak(&mut audio, nobody, sound, &alt(), Vec3::ZERO, (10.0, 150.0));
    assert_eq!(enemies.playing(&audio), 2);
    assert!(enemies.speaking.is_empty());
}
