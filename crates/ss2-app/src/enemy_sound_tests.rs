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
        front_blend: false,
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
    let voice = enemies.speaking[&id].voice;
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
    let first = enemies.speaking[&a].voice;
    enemies.speak(&mut audio, b, sound, &alt(), at, (10.0, 150.0));
    let other = enemies.speaking[&b].voice;
    assert!(audio.is_playing(first) && audio.is_playing(other));
    enemies.speak(&mut audio, a, sound, &alt(), at, (10.0, 150.0));
    let second = enemies.speaking[&a].voice;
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

/// T06-091: the cry of the boss and of a character a script gave a health bar (a big one) is ranked above the ordinary ones, so that
/// the sound count option does not drop it behind footsteps for good.
#[test]
fn the_cries_of_a_boss_and_of_a_big_enemy_rank_above_the_ordinary_ones() {
    let mut audio = NullAudio::new();
    let mut enemies = EnemyAudio::new();
    let sound = audio.resources().sound("Sounds/Npc/War01.wav");
    let (small, big) = (EntityId::from_u64(1), EntityId::from_u64(2));
    enemies.big.insert(big);
    enemies.speak(&mut audio, small, sound, &alt(), Vec3::ZERO, (10.0, 50.0));
    enemies.speak(&mut audio, big, sound, &alt(), Vec3::ZERO, (10.0, 50.0));
    let priority = |entity: EntityId| {
        let voice = enemies.speaking[&entity].voice;
        audio.voice(voice).expect("plays").1.priority
    };
    assert_eq!(priority(small), Priority::NORMAL);
    assert_eq!(priority(big), Priority::HIGH);
    assert!(priority(big) > priority(small));
    // A level with nobody big marks nobody.
    enemies.mark_big(&GameplayWorld::new());
    assert!(enemies.big.is_empty());
}

fn place_of(audio: &NullAudio, voice: VoiceId) -> Vec3 {
    let (_, params) = audio.voice(voice).expect("the voice plays");
    params.spatial.expect("a placed voice").position
}

/// T09-258: a voice moves with its puppet and stops with its life; a death cry plays on.
#[test]
fn a_voice_moves_with_its_puppet_and_ends_with_it() {
    let mut audio = NullAudio::new();
    let mut enemies = EnemyAudio::new();
    let sound = audio.resources().sound("Sounds/Npc/War01.wav");
    let id = EntityId::from_u64(7);
    let range = (10.0, 50.0);
    enemies.speak(&mut audio, id, sound, &alt(), Vec3::ZERO, range);
    let first = enemies.speaking[&id].voice;
    // Not here yet (its snapshot comes later): the line goes on.
    enemies.follow(&mut audio, &|_| None);
    assert!(audio.is_playing(first));
    enemies.follow(&mut audio, &|_| Some((Vec3::X, true)));
    assert_eq!(place_of(&audio, first), Vec3::X);
    enemies.follow(&mut audio, &|_| Some((Vec3::X, false)));
    assert!(!audio.is_playing(first), "the dead say nothing");
    assert!(enemies.speaking.is_empty());

    enemies.speak(&mut audio, id, sound, &alt(), Vec3::ZERO, range);
    let cry = enemies.speaking.get_mut(&id).unwrap();
    (cry.dying, cry.met) = (true, true);
    let cry = cry.voice;
    enemies.follow(&mut audio, &|_| None);
    assert!(audio.is_playing(cry));
}

/// T09-255, T09-258: a script's line is heard at the volume and pitch the script gave, from the one voice of its
/// character: its next line or cry cuts it, another character's does not.
#[test]
fn a_script_s_line_is_the_character_s_own_voice() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let world = GameplayWorld::new();
    let mut enemies = EnemyAudio::new();
    let (a, b) = (EntityId::from_u64(1), EntityId::from_u64(2));
    let line = |entity| WorldSound::Voice {
        entity,
        sound: "Content/Sounds/Yoohoo.wav".to_owned(),
        position: Vec3::new(1.0, 0.0, 2.0),
        volume: 0.5,
        pitch: 1.25,
        variation: 0.0,
    };
    enemies.lines(&mut audio, &vfs, &world, &[line(a), line(b)]);
    assert_eq!(audio.playing_count(), 2);
    let first = enemies.speaking[&a].voice;
    let (_, params) = audio.voice(first).unwrap();
    assert_eq!((params.volume, params.pitch), (0.5, 1.25));
    assert_eq!(place_of(&audio, first), Vec3::new(1.0, 0.0, 2.0));
    enemies.lines(&mut audio, &vfs, &world, &[line(a)]);
    assert!(!audio.is_playing(first));
    assert_eq!(audio.playing_count(), 2);
}
