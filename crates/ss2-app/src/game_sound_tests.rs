use ss2_audio_api::{AudioCall, Bus, NullAudio, PlayParams};

use super::*;

const ENTITY: EntityId = EntityId::new(1, 0);
const OTHER: EntityId = EntityId::new(2, 0);

fn setup(entity: EntityId, flags: u32, autoplay: bool) -> StaticSoundSetup {
    StaticSoundSetup {
        entity,
        sound: "Sounds/Ambient/Wind01.wav".into(),
        flags,
        autoplay,
        delay: 2.0,
        volume: 0.5,
        pitch: 1.0,
        pitch_random: 0.0,
        hot_spot: 10.0,
        fall_off: 100.0,
        position: Vec3::new(5.0, 1.0, -3.0),
        cone: None,
        of_effect: false,
    }
}

/// A sound entity that is 4 s long, as the bank would report it.
fn four_seconds(_: SoundId) -> Option<f32> {
    Some(4.0)
}

fn step(sounds: &mut LevelSounds, audio: &mut NullAudio, commands: &[StaticSoundCommand], dt: f32) {
    sounds.update(audio, commands, &four_seconds, dt);
}

#[test]
fn the_random_pitch_is_the_originals_and_symmetric_in_ratio() {
    assert_eq!(vary_pitch(1.5, 0.0, 0.9), 1.5, "no variation: the pitch");
    assert!((vary_pitch(1.0, 0.2, 0.5) - 1.0).abs() < 1e-6, "the middle");
    // The two ends are a ratio and its inverse: an octave down is as likely as an octave up.
    let (low, high) = (vary_pitch(1.0, 0.25, 0.0), vary_pitch(1.0, 0.25, 1.0));
    assert!((low - 0.8).abs() < 1e-6 && (high - 1.25).abs() < 1e-6);
    assert!((low * high - 1.0).abs() < 1e-6);
    let mut rng = SoundRng::new(7);
    for _ in 0..1_000 {
        let u = rng.next_f32();
        assert!((0.0..1.0).contains(&u));
    }
}

#[test]
fn an_autoplay_loop_starts_within_its_delay_and_is_placed() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, true)]);
    assert_eq!(sounds.len(), 1);
    assert_eq!(
        audio.playing_count(),
        0,
        "not at once: a random time in [0, delay)"
    );
    for _ in 0..10 {
        step(&mut sounds, &mut audio, &[], 0.25);
    }
    // 2.5 s later, past the 2 s delay: it plays.
    assert_eq!(audio.playing_count(), 1);
    assert_eq!(sounds.playing(&audio), 1);
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!("{:?}", audio.calls())
    };
    let (_, params) = audio.voice(voice).unwrap();
    assert!(params.looped, "flags 7: bit 0 is looping");
    assert_eq!(params.volume, 0.5);
    assert_eq!(params.priority, Priority::LOW);
    let spatial = params.spatial.expect("placed");
    assert_eq!(spatial.position, Vec3::new(5.0, 1.0, -3.0));
    assert_eq!((spatial.min_distance, spatial.max_distance), (10.0, 100.0));
}

#[test]
fn an_autoplay_sound_without_the_loop_flag_plays_once() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 6, true)]);
    step(&mut sounds, &mut audio, &[], 2.5);
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!()
    };
    assert!(!audio.voice(voice).unwrap().1.looped);
}

#[test]
fn a_sound_entity_that_is_not_autoplay_waits_for_its_script() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    step(&mut sounds, &mut audio, &[], 10.0);
    assert_eq!(audio.playing_count(), 0);
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::PlayOnce(ENTITY)],
        0.0,
    );
    assert_eq!(audio.playing_count(), 1);
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!()
    };
    // PlayOnce plays once whatever the flags say, and with the normal priority.
    let params = audio.voice(voice).unwrap().1;
    assert!(!params.looped);
    assert_eq!(params.priority, Priority::NORMAL);
}

#[test]
fn play_once_again_replaces_the_sound_and_stop_stops_it() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 2, false)]);
    let once = [StaticSoundCommand::PlayOnce(ENTITY)];
    step(&mut sounds, &mut audio, &once, 0.1);
    step(&mut sounds, &mut audio, &once, 0.1);
    assert_eq!(
        audio.playing_count(),
        1,
        "one sound source: the new play replaces the old"
    );
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::Stop(ENTITY)],
        0.1,
    );
    assert_eq!(audio.playing_count(), 0);
    // A command for an entity that has no sound is ignored.
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::PlayLooping(OTHER)],
        0.1,
    );
    assert_eq!(audio.playing_count(), 0);
}

#[test]
fn stop_looping_lets_the_loop_that_is_playing_finish() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::PlayLooping(ENTITY)],
        0.0,
    );
    // 1 s into a 4 s loop: it ends 3 s from now.
    step(&mut sounds, &mut audio, &[], 1.0);
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::StopLooping(ENTITY)],
        0.0,
    );
    step(&mut sounds, &mut audio, &[], 2.5);
    assert_eq!(audio.playing_count(), 1, "still in its loop at 3.5 s");
    step(&mut sounds, &mut audio, &[], 0.6);
    assert_eq!(audio.playing_count(), 0, "the loop ended at 4 s");
    // Nothing is playing: StopLooping is a no-op, and a later PlayLooping plays again.
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::StopLooping(ENTITY)],
        0.0,
    );
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::PlayLooping(ENTITY)],
        0.0,
    );
    assert_eq!(audio.playing_count(), 1);
}

#[test]
fn stop_looping_with_an_unknown_length_stops_at_once() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    let unknown = |_: SoundId| None;
    sounds.update(
        &mut audio,
        &[StaticSoundCommand::PlayLooping(ENTITY)],
        &unknown,
        0.0,
    );
    sounds.update(
        &mut audio,
        &[StaticSoundCommand::StopLooping(ENTITY)],
        &unknown,
        0.1,
    );
    assert_eq!(audio.playing_count(), 0);
}

#[test]
fn every_range_the_levels_have_makes_valid_play_params() {
    // Hot spot past the fall-off, no hot spot, no fall-off, huge numbers: all of them must be playable (the retail data has the first two).
    for (hot, fall) in [
        (5.0, 5.0),
        (10.0, 5.0),
        (0.0, 50.0),
        (30.0, 0.0),
        (0.0, 0.0),
        (1.0, 100_001.0),
    ] {
        let mut s = setup(ENTITY, 3, true);
        (s.hot_spot, s.fall_off) = (hot, fall);
        let mut audio = NullAudio::new();
        let mut sounds = LevelSounds::register(&mut audio, &[s]);
        step(
            &mut sounds,
            &mut audio,
            &[StaticSoundCommand::PlayLooping(ENTITY)],
            0.0,
        );
        assert_eq!(audio.playing_count(), 1, "hot {hot} fall {fall}");
        let AudioCall::Play { voice, .. } = audio.calls()[0] else {
            panic!()
        };
        let params = audio.voice(voice).unwrap().1;
        assert_eq!(
            params.spatial.is_some(),
            hot > 0.0 || fall > 0.0,
            "hot {hot} fall {fall}"
        );
        // T06-066: a fall-off at or below the hot spot is a hard edge at the hot spot.
        if let Some(s) = params.spatial.filter(|_| fall <= hot) {
            assert!((s.min_distance - hot).abs() < 1e-4, "hot {hot} fall {fall}");
            assert!(s.max_distance > hot && s.max_distance <= hot * 1.02);
        }
    }
}

/// The weapon: sounds are put on four sources in turn, and the fifth cuts the first off.
#[test]
fn the_weapon_has_four_sound_sources() {
    let mut audio = NullAudio::new();
    let shot = audio
        .resources()
        .sound("Sounds/Weapons/Colt/Colt_Fire05.wav");
    let mut weapons = WeaponAudio::new();
    weapons.weapons.insert(
        (12, WeaponClip::Fire),
        vec![ResolvedCue {
            delay: 0.0,
            length: 1.0,
            alternatives: vec![(
                shot,
                Alternative {
                    path: "x".into(),
                    weight: 1,
                    volume: 1.0,
                    pitch: 1.0,
                    variation: 0.05,
                    looped: false,
                    front_blend: false,
                },
            )],
        }],
    );
    let vfs = ss2_vfs::MemoryVfs::new();
    for _ in 0..4 {
        weapons.fired(&mut audio, &vfs, 12, 1);
    }
    assert_eq!(weapons.playing(&audio), 4);
    weapons.fired(&mut audio, &vfs, 12, 1);
    assert_eq!(
        weapons.playing(&audio),
        4,
        "the fifth shot took the first's source and cut it off"
    );
    // Several shots in one frame make as many sounds, and no more than there are sources.
    weapons.fired(&mut audio, &vfs, 12, 9);
    assert_eq!(weapons.playing(&audio), 4);
}

#[test]
fn a_weapon_sound_with_a_delay_plays_when_its_time_comes() {
    let mut audio = NullAudio::new();
    let shot = audio.resources().sound("Sounds/Weapons/Reload.wav");
    let mut weapons = WeaponAudio::new();
    weapons.weapons.insert(
        (3, WeaponClip::Fire),
        vec![ResolvedCue {
            delay: 0.2,
            length: 1.0,
            alternatives: vec![(
                shot,
                Alternative {
                    path: "x".into(),
                    weight: 0,
                    volume: 0.8,
                    pitch: 1.0,
                    variation: 0.0,
                    looped: false,
                    front_blend: false,
                },
            )],
        }],
    );
    let vfs = ss2_vfs::MemoryVfs::new();
    weapons.fired(&mut audio, &vfs, 3, 1);
    assert_eq!(weapons.playing(&audio), 0);
    weapons.update(&mut audio, 0.1, true);
    assert_eq!(weapons.playing(&audio), 0);
    weapons.update(&mut audio, 0.15, true);
    assert_eq!(
        weapons.playing(&audio),
        1,
        "a zero total weight still plays the first"
    );
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!()
    };
    let params = audio.voice(voice).unwrap().1;
    assert_eq!(params.volume, 0.8);
    assert!(
        params.spatial.is_none(),
        "the player's own weapon is not placed"
    );
}

/// A weapon being put down drops what its Fire animation still had to play; entering Reload plays
/// that animation's sounds.
#[test]
fn reloading_is_heard_and_putting_down_drops_the_rest() {
    let mut audio = NullAudio::new();
    let sound = audio.resources().sound("Sounds/Weapons/Reload.wav");
    let cue = |delay| ResolvedCue {
        delay,
        length: 1.0,
        alternatives: vec![(
            sound,
            Alternative {
                path: "x".into(),
                weight: 1,
                volume: 1.0,
                pitch: 1.0,
                variation: 0.0,
                looped: false,
                front_blend: false,
            },
        )],
    };
    let mut weapons = WeaponAudio::new();
    weapons
        .weapons
        .insert((12, WeaponClip::Fire), vec![cue(0.5)]);
    weapons
        .weapons
        .insert((12, WeaponClip::Reload), vec![cue(0.0)]);
    let vfs = ss2_vfs::MemoryVfs::new();
    let to = |state| InventoryEvent::Weapon {
        weapon: 12,
        event: WeaponEvent::StateChanged {
            from: WeaponState::Idle,
            to: state,
        },
    };
    weapons.observe(&mut audio, &vfs, &to(WeaponState::Reload));
    assert_eq!(weapons.playing(&audio), 1);
    weapons.fired(&mut audio, &vfs, 12, 1);
    weapons.observe(&mut audio, &vfs, &to(WeaponState::PuttingDown));
    weapons.update(&mut audio, 1.0, true);
    assert_eq!(weapons.playing(&audio), 1, "the delayed one was dropped");
}

/// The other weapon animations of the real install (data-gated).
#[test]
fn the_real_weapons_name_their_reload_sounds() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let files = |weapon, which| {
        weapon_cues(&vfs, weapon, which)
            .iter()
            .flat_map(|c| c.alternatives.iter())
            .map(|a| a.path.rsplit('/').next().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    // The Colt's reload; the double shotgun unloads and loads within its shot.
    assert_eq!(files(12, WeaponClip::Reload), ["Colt_Reload03.wav"]);
    let double = files(3, WeaponClip::Fire);
    assert!(
        double.contains(&"DoubleShotgun_Unload.wav".to_owned()),
        "{double:?}"
    );
    assert!(
        double.contains(&"DoubleShotgun_Load.wav".to_owned()),
        "{double:?}"
    );
    // The Serious Bomb's effects name their files.
    let bomb = files(11, WeaponClip::Fire);
    assert!(
        bomb.contains(&"SeriousNuke_Lighter.wav".to_owned()),
        "{bomb:?}"
    );
}

/// T09-015m: the zoom sound starts once when the zoom is at its end, plays no second time while it stays there, and is
/// cut when the zoom goes.
#[test]
fn the_zoom_sound_starts_at_the_end_of_the_ramp_and_stops_with_the_zoom() {
    let mut audio = NullAudio::new();
    let sound = audio.resources().sound("Sounds/Weapons/Sniper/Zoom.wav");
    let mut weapons = WeaponAudio::new();
    weapons.zoom.sounds = Some(vec![(
        sound,
        Alternative {
            path: "x".into(),
            weight: 1,
            volume: 1.0,
            pitch: 1.0,
            variation: 0.0,
            looped: true,
            front_blend: false,
        },
    )]);
    let vfs = ss2_vfs::MemoryVfs::new();
    weapons.sniper_zoom(&mut audio, &vfs, false);
    assert_eq!(weapons.zoom.voice, None, "still ramping: no sound");
    weapons.sniper_zoom(&mut audio, &vfs, true);
    let voice = weapons.zoom.voice.expect("the end of the ramp");
    // T06-069: the scheme loops it (0.3 s) for as long as the zoom is held.
    assert!(audio.voice(voice).unwrap().1.looped);
    let plays = audio.calls().len();
    weapons.sniper_zoom(&mut audio, &vfs, true);
    assert_eq!(audio.calls().len(), plays, "once, not every step");
    weapons.sniper_zoom(&mut audio, &vfs, false);
    assert_eq!(weapons.zoom.voice, None, "cut with the zoom");
    weapons.sniper_zoom(&mut audio, &vfs, true);
    assert!(weapons.zoom.voice.is_some(), "and again at the next zoom");
}

/// T03-109: the zoom sound is asked for with the rifle's others, not in the frame the first zoom is at its end.
#[test]
fn the_first_zoom_reads_no_sound() {
    let vfs = crate::frame_reads::Watched(std::sync::Arc::new(ss2_vfs::MemoryVfs::new()));
    let mut audio = NullAudio::new();
    let mut weapons = WeaponAudio::new();
    weapons.prepare(&mut audio, &vfs, ss2_game::sniper_zoom::SNIPER);
    crate::frame_reads::arm(true);
    weapons.sniper_zoom(&mut audio, &vfs, true);
    assert_eq!(crate::frame_reads::take().count, 0);
}

/// T09-015m (data-gated): the sniper's "Zoom" event of its model scheme is the zoom sound the original starts at the end of the ramp.
#[test]
fn the_sniper_rifle_has_a_zoom_sound() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let zoom = crate::model_sounds::weapon_scheme_sound(&vfs, 13, "Zoom");
    assert!(
        zoom.iter()
            .any(|a| a.path.to_ascii_lowercase().ends_with("sniper_zoom01.wav")),
        "{zoom:?}"
    );
    assert!(crate::model_sounds::weapon_scheme_sound(&vfs, 13, "NoSuchEvent").is_empty());
}

/// The cues of the real weapons (data-gated): the sound is the one the model's Fire animation names in the model's scheme.
#[test]
fn the_real_weapons_name_their_fire_sounds() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let cues = |weapon| weapon_cues(&vfs, weapon, WeaponClip::Fire);

    // The shotgun's Fire animation has two sound events: the shot at its first frame, and the pump (the scheme's "Reload") a few frames later.
    let shotgun = cues(2);
    assert_eq!(
        shotgun.iter().map(|c| c.event.as_str()).collect::<Vec<_>>(),
        ["Fire", "Reload"],
        "{shotgun:?}"
    );
    assert_eq!(
        shotgun[0].delay, 0.0,
        "frame 1 of an animation that starts at frame 1"
    );
    assert!(
        (shotgun[1].delay - 7.0 / 30.0).abs() < 1e-4,
        "7 frames at 30 per second: {}",
        shotgun[1].delay
    );
    assert_eq!(shotgun[0].alternatives.len(), 1);
    assert!(
        shotgun[0].alternatives[0]
            .path
            .ends_with("Sounds/Weapons/AutoShotgun/AutoShotgun_Fire05.wav"),
        "{shotgun:?}"
    );
    assert!(
        shotgun[1].alternatives[0]
            .path
            .ends_with("Sounds/Weapons/AutoShotgun/AutoShotgun_Reload02.wav")
    );
    assert_eq!(shotgun[0].alternatives[0].volume, 1.0);
    assert!((shotgun[0].alternatives[0].variation - 0.05).abs() < 1e-6);

    // The Colt has two alternatives of equal weight.
    let colt = cues(12);
    assert_eq!(colt.len(), 1, "{colt:?}");
    let mut paths: Vec<_> = colt[0]
        .alternatives
        .iter()
        .map(|a| a.path.rsplit('/').next().unwrap().to_owned())
        .collect();
    paths.sort();
    assert_eq!(paths, ["Colt_Fire05.wav", "Colt_Fire06.wav"]);
    assert!(colt[0].alternatives.iter().all(|a| a.weight == 1));

    // The rocket launcher's fire animation names "Fire" too.
    assert!(
        cues(6).iter().any(|c| c
            .alternatives
            .iter()
            .any(|a| a.path.contains("RocketLauncher_Fire"))),
        "{:?}",
        cues(6)
    );

    // The weapons that have a fire sound this way, and those whose sounds the weapon file names instead (the minigun and the saw).
    let with_sound: Vec<u16> = (0..17).filter(|w| !cues(*w).is_empty()).collect();
    eprintln!("weapons with a Fire cue: {with_sound:?}");
    // Not the saw (0) and the minigun (5), which name theirs in the weapon file; the beam gun (15) and the flamer (16) play theirs
    // from code (their start and stop states) or not at all.
    assert_eq!(with_sound, [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13]);
    for weapon in with_sound {
        for cue in cues(weapon) {
            for alt in &cue.alternatives {
                assert!(
                    vfs.read(&ss2_vfs::VfsPath::new(&alt.path).unwrap()).is_ok(),
                    "weapon {weapon}: {} is not in the install",
                    alt.path
                );
            }
        }
    }
}

#[test]
fn play_once_wait_fades_the_volume_in_and_out_over_the_sounds_length() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    // The sound is 4 s long (`four_seconds`), the entity's own volume 0.5, fades 1 s each.
    step(
        &mut sounds,
        &mut audio,
        &[StaticSoundCommand::PlayOnceWait(ENTITY, 1.0, 1.0)],
        0.0,
    );
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!("{:?}", audio.calls())
    };
    assert!(
        !audio.voice(voice).unwrap().1.looped,
        "once, whatever the flags"
    );
    let volume = |audio: &NullAudio| audio.voice(voice).unwrap().1.volume;
    step(&mut sounds, &mut audio, &[], 0.5);
    assert!(
        (volume(&audio) - 0.25).abs() < 1e-5,
        "half way into the fade-in"
    );
    step(&mut sounds, &mut audio, &[], 1.5);
    assert!(
        (volume(&audio) - 0.5).abs() < 1e-5,
        "full volume in the middle"
    );
    step(&mut sounds, &mut audio, &[], 1.5);
    assert!(
        (volume(&audio) - 0.25).abs() < 1e-5,
        "half way into the fade-out"
    );
}

/// Data-gated: the lengths of a real level's sound entities are read from the sound files' headers and handed to the simulation.
#[test]
fn the_sound_entities_of_a_real_level_get_their_lengths() {
    use std::sync::Arc;

    use ss2_physics::query::QueryWorld;
    use ss2_vfs::Vfs;
    use ss2_world::scene::LevelScene;

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let level = levels
        .iter()
        .find(|l| l.id.to_lowercase().contains("1_1_jungle"))
        .or(levels.first())
        .unwrap();
    let mut session = PlaySession::new(Arc::new(LevelScene::test_room()), QueryWorld::new());
    session
        .spawn_gameplay_entities(&vfs.read(&level.wld).unwrap())
        .unwrap();
    let entities = session.gameplay().static_sounds().len();
    let given = resolve_sound_lengths(&mut session, &vfs);
    assert!(entities > 0, "the level places sound entities");
    assert!(given * 10 >= entities * 9, "{given} of {entities}");
    let first = session.gameplay().static_sounds()[0].entity;
    let length = session.gameplay().static_sound_length(first).unwrap();
    assert!(length > 0.0 && length < 3600.0, "{length}");
}

/// T09-192: the saw, the beam and a charge in the left hand sound on sources of their own, beside the right hand's
/// (data-gated).
#[test]
fn the_left_hand_s_loops_are_heard_beside_the_right_hand_s() {
    use ss2_game::beam_gun::BEAM_GUN;
    use ss2_game::circular_saw::CIRCULAR_SAW;
    use ss2_game::weapon_state::{WeaponEvent, WeaponState};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut right = SawAudio::default();
    let mut left = LeftHandAudio::default();
    let weapon = |weapon, event| InventoryEvent::Weapon { weapon, event };
    let up = weapon(CIRCULAR_SAW, WeaponEvent::BroughtUp);
    right.observe(&mut audio, &vfs, &up);
    assert_eq!(audio.playing_count(), 1, "the right saw's engine");
    left.observe(&mut audio, &vfs, &up);
    assert_eq!(audio.playing_count(), 2, "the left saw's engine too");
    // The right saw goes away; the left one's engine stays.
    right.observe(
        &mut audio,
        &vfs,
        &weapon(CIRCULAR_SAW, WeaponEvent::PutDown),
    );
    assert_eq!(audio.playing_count(), 1);
    left.observe(
        &mut audio,
        &vfs,
        &weapon(CIRCULAR_SAW, WeaponEvent::PutDown),
    );
    assert_eq!(audio.playing_count(), 0);
    // A beam gun and a charge in the left hand.
    left.observe(
        &mut audio,
        &vfs,
        &weapon(BEAM_GUN, WeaponEvent::BeamStarted),
    );
    assert!(left.beam.playing(&audio)[1], "the beam's loop");
    left.observe(
        &mut audio,
        &vfs,
        &weapon(BEAM_GUN, WeaponEvent::BeamStopped { released: false }),
    );
    assert!(!left.beam.playing(&audio)[1]);
    left.observe(
        &mut audio,
        &vfs,
        &weapon(
            1,
            WeaponEvent::StateChanged {
                from: WeaponState::Idle,
                to: WeaponState::Charging,
            },
        ),
    );
    assert!(left.charge.playing(&audio));
}

#[test]
fn a_sound_entity_that_a_mover_carries_is_heard_from_where_it_is_now() {
    // T09-692: the loop plays from the placement the level gave it, then follows the entity; a
    // sound that has not moved is left alone.
    let mut audio = NullAudio::new();
    let mut sounds =
        LevelSounds::register(&mut audio, &[setup(ENTITY, 7, true), setup(OTHER, 7, true)]);
    for _ in 0..10 {
        step(&mut sounds, &mut audio, &[], 0.25);
    }
    assert_eq!(audio.playing_count(), 2);
    let at = |entity: EntityId| (entity == ENTITY).then(|| Vec3::new(5.0, 21.0, -3.0));
    sounds.follow(&mut audio, &at);
    let position_of = |audio: &NullAudio, entity_index: usize| {
        let AudioCall::Play { voice, .. } = audio.calls()[entity_index] else {
            panic!("{:?}", audio.calls())
        };
        audio.voice(voice).unwrap().1.spatial.unwrap().position
    };
    let positions: Vec<Vec3> = (0..2).map(|i| position_of(&audio, i)).collect();
    assert!(
        positions.contains(&Vec3::new(5.0, 21.0, -3.0)),
        "the carried one is 20 m up: {positions:?}"
    );
    assert!(
        positions.contains(&Vec3::new(5.0, 1.0, -3.0)),
        "the other stays: {positions:?}"
    );
    // A sound that starts later starts at the new place.
    let mut later = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    later.follow(&mut audio, &at);
    step(
        &mut later,
        &mut audio,
        &[StaticSoundCommand::PlayLooping(ENTITY)],
        0.0,
    );
    let last = audio.calls().len() - 1;
    assert_eq!(position_of(&audio, last), Vec3::new(5.0, 21.0, -3.0));
}

#[test]
fn the_chosen_output_device_reaches_the_engine() {
    let device = ss2_audio::NullDevice::manual(48_000);
    device.set_devices(&["Headset"]);
    let engine =
        ss2_audio::AudioEngine::start_null(ss2_audio::EngineConfig::default(), &device).unwrap();
    let mut app = AppAudio::new(Some(crate::audio_out::game_audio(engine, None)));
    assert_eq!(app.output_devices(), ["Headset"]);
    app.set_output_device(Some("Headset".to_owned()));
    app.sync(&Settings::default(), true, false);
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let open = |app: &AppAudio| match app.audio().map(GameAudio::status).map(|s| s.device) {
        Some(ss2_audio::DeviceState::Open { name, .. }) => name,
        _ => String::new(),
    };
    while open(&app) != "Headset" {
        assert!(std::time::Instant::now() < end, "still on {:?}", open(&app));
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The parameters the one voice plays with.
fn played(flags: u32) -> PlayParams {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, flags, false)]);
    let once = [StaticSoundCommand::PlayOnce(ENTITY)];
    step(&mut sounds, &mut audio, &once, 0.0);
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!("{:?}", audio.calls())
    };
    *audio.voice(voice).unwrap().1
}

/// T06-066: `SndFlags` 2 places a sound, 4 centres it inside the hot spot, 8 puts it on the music slider.
#[test]
fn the_flags_of_a_sound_entity_say_how_it_is_heard() {
    let flat = played(0);
    assert_eq!((flat.spatial, flat.bus), (None, Bus::Sfx));
    let plain = played(2).spatial.expect("placed");
    assert!(!plain.front_blend);
    assert!(played(6).spatial.expect("placed").front_blend);
    assert_eq!(played(10).bus, Bus::Music);
}

/// T06-066: a cone is heard from where the ears are, and follows them; with flag 4 it is not there inside the hot spot.
#[test]
fn a_cone_follows_the_listener() {
    let mut entity = setup(ENTITY, 2, false);
    entity.cone = Some(ss2_game::entities::SoundCone {
        forward: Vec3::NEG_Z,
        inner: 90.0,
        outer: 180.0,
        outside: 0.0,
    });
    let at = entity.position;
    let (ahead, behind) = (at - Vec3::Z * 50.0, at + Vec3::Z * 50.0);
    let volume = |flags: u32, ears: Vec3| {
        let mut audio = NullAudio::new();
        let mut entity = entity.clone();
        entity.flags = flags;
        let mut sounds = LevelSounds::register(&mut audio, &[entity]);
        sounds.hear(ahead);
        let looped = [StaticSoundCommand::PlayLooping(ENTITY)];
        step(&mut sounds, &mut audio, &looped, 0.0);
        sounds.hear(ears);
        step(&mut sounds, &mut audio, &[], 0.1);
        let AudioCall::Play { voice, .. } = audio.calls()[0] else {
            panic!("{:?}", audio.calls())
        };
        audio.voice(voice).unwrap().1.volume
    };
    assert_eq!(volume(2, ahead), 0.5);
    assert_eq!(volume(2, behind), 0.0);
    assert_eq!(volume(6, at + Vec3::Z * 5.0), 0.5, "inside the hot spot");
    assert_eq!(volume(6, behind), 0.0);
    // A fall-off at or below the hot spot: the hot spot still keeps the cone away.
    (entity.hot_spot, entity.fall_off) = (10.0, 5.0);
    let mut audio = NullAudio::new();
    entity.flags = 6;
    let mut sounds = LevelSounds::register(&mut audio, &[entity]);
    sounds.hear(at + Vec3::Z * 5.0);
    let looped = [StaticSoundCommand::PlayLooping(ENTITY)];
    step(&mut sounds, &mut audio, &looped, 0.0);
    step(&mut sounds, &mut audio, &[], 0.1);
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!("{:?}", audio.calls())
    };
    assert_eq!(audio.voice(voice).unwrap().1.volume, 0.5);
}

/// A lowered sound takes longer: its loop ends, and its waiting play fades out, by the time it takes at its pitch;
/// a plain `PlayOnce` is still stopped after the file's length.
#[test]
fn a_static_sounds_times_follow_its_pitch_as_the_originals_do() {
    let slow = |flags| {
        let mut s = setup(ENTITY, flags, false);
        s.pitch = 0.5;
        s
    };
    let command = |audio: &mut NullAudio, sounds: &mut LevelSounds, c: StaticSoundCommand| {
        step(sounds, audio, &[c], 0.0);
    };
    let wait = |audio: &mut NullAudio, sounds: &mut LevelSounds, dt: f32| {
        step(sounds, audio, &[], dt);
    };

    // A 4 s file at half pitch loops in 8 s and stops 0.05 s short of the end of its round.
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[slow(7)]);
    command(
        &mut audio,
        &mut sounds,
        StaticSoundCommand::PlayLooping(ENTITY),
    );
    wait(&mut audio, &mut sounds, 1.0);
    command(
        &mut audio,
        &mut sounds,
        StaticSoundCommand::StopLooping(ENTITY),
    );
    wait(&mut audio, &mut sounds, 6.9);
    assert_eq!(audio.playing_count(), 1, "still in its round at 7.9 s");
    wait(&mut audio, &mut sounds, 0.06);
    assert_eq!(audio.playing_count(), 0);

    // PlayOnceWait with a 2 s fade-out: full until 6 s, half at 7 s.
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[slow(7)]);
    command(
        &mut audio,
        &mut sounds,
        StaticSoundCommand::PlayOnceWait(ENTITY, 0.0, 2.0),
    );
    let AudioCall::Play { voice, .. } = audio.calls()[0] else {
        panic!("{:?}", audio.calls())
    };
    wait(&mut audio, &mut sounds, 7.0);
    assert!((audio.voice(voice).unwrap().1.volume - 0.25).abs() < 1e-5);

    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[slow(7)]);
    command(
        &mut audio,
        &mut sounds,
        StaticSoundCommand::PlayOnce(ENTITY),
    );
    wait(&mut audio, &mut sounds, 3.9);
    assert_eq!(audio.playing_count(), 1);
    wait(&mut audio, &mut sounds, 0.2);
    assert_eq!(audio.playing_count(), 0, "cut after the file's length");

    // An effect entity's own sound has no such end.
    let mut audio = NullAudio::new();
    let mut effect = slow(2);
    effect.of_effect = true;
    let mut sounds = LevelSounds::register(&mut audio, &[effect]);
    command(
        &mut audio,
        &mut sounds,
        StaticSoundCommand::PlayOnce(ENTITY),
    );
    wait(&mut audio, &mut sounds, 4.1);
    assert_eq!(audio.playing_count(), 1);
}

/// T06-069: while a cutscene looks from elsewhere, the reverb is that of the box its camera is in, as the sounds are heard from
/// there; it was that of the box the player stood in.
#[test]
fn the_reverb_is_that_of_where_the_ears_are() {
    use std::sync::Arc;

    use ss2_sim::{Record, RecordValue};

    let device = ss2_audio::NullDevice::manual(48_000);
    let engine =
        ss2_audio::AudioEngine::start_null(ss2_audio::EngineConfig::default(), &device).unwrap();
    let mut app = AppAudio::new(Some(crate::audio_out::game_audio(engine, None)));
    let room = Arc::new(ss2_world::scene::LevelScene::test_room());
    let mut session = PlaySession::new(room, ss2_physics::query::QueryWorld::new());
    let far = Vec3::new(500.0, 0.0, 0.0);
    let mut cave =
        Record::new(1, "CEnvSFXEntity").member("CEnvSFXProperties", "1", RecordValue::Int(8));
    for edge in ["2", "3", "4"] {
        cave = cave.member("CEnvSFXProperties", edge, RecordValue::Float(20.0));
    }
    cave.placement = Some(ss2_sim::Transform {
        translation: far.to_array(),
        ..ss2_sim::Transform::default()
    });
    session.gameplay_mut().spawn_records(&[cave]);
    let mut sounds = app.begin_level(&session, None, None, None);
    app.frame(&mut sounds, &mut session, None, None, 0.1, None);
    assert_eq!(
        (sounds.ears, app.environment),
        (session.camera().position, 0)
    );
    let shot = Camera {
        position: far,
        ..session.camera()
    };
    app.frame(&mut sounds, &mut session, None, None, 0.1, Some(&shot));
    assert_eq!((sounds.ears, app.environment), (far, 8));
}

/// A weapon whose animation `clip` has one sound, `delay` seconds into its one second.
fn weapon_with(audio: &mut NullAudio, clip: WeaponClip, delay: f32) -> WeaponAudio {
    let sound = audio.resources().sound("Sounds/Weapons/Load.wav");
    let plays = Alternative {
        path: "x".into(),
        weight: 1,
        volume: 1.0,
        pitch: 1.0,
        variation: 0.0,
        looped: false,
        front_blend: false,
    };
    let mut weapons = WeaponAudio::new();
    weapons
        .weapons
        .insert((9, WeaponClip::Fire), Vec::<ResolvedCue>::new());
    let cue = ResolvedCue {
        delay,
        length: 1.0,
        alternatives: vec![(sound, plays)],
    };
    weapons.weapons.insert((9, clip), vec![cue]);
    weapons
}

/// T06-069: what is in a weapon's idle animation is heard each time round, and no longer once the weapon does something else.
#[test]
fn a_held_weapon_is_heard_each_time_its_idle_animation_goes_round() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut weapons = weapon_with(&mut audio, WeaponClip::Idle, 0.25);
    let to = |state| InventoryEvent::Weapon {
        weapon: 9,
        event: WeaponEvent::StateChanged {
            from: WeaponState::BringingUp,
            to: state,
        },
    };
    weapons.observe(&mut audio, &vfs, &to(WeaponState::Idle));
    let mut heard = Vec::new();
    for _ in 0..5 {
        weapons.update(&mut audio, 0.5, true);
        heard.push(weapons.playing(&audio));
    }
    assert_eq!(heard, [1, 1, 2, 2, 3]);
    // T06-092: not in a dead player's hands.
    weapons.update(&mut audio, 1.0, false);
    assert_eq!(weapons.playing(&audio), 3);
    weapons.observe(&mut audio, &vfs, &to(WeaponState::Recoil));
    weapons.update(&mut audio, 5.0, true);
    assert_eq!(weapons.playing(&audio), 3);
}

/// T06-069: a shot's animation is stretched to the recoil (T09-480), and so are the sounds in it: the shells of a shotgun click
/// in when they are seen to.
#[test]
fn a_shots_later_sounds_come_with_its_stretched_animation() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut weapons = weapon_with(&mut audio, WeaponClip::Fire, 0.5);
    weapons.fired_from(&mut audio, &vfs, Hand::Right, 9, 1, 2.0);
    weapons.update(&mut audio, 0.9, true);
    assert_eq!(weapons.playing(&audio), 0);
    weapons.update(&mut audio, 0.2, true);
    assert_eq!(weapons.playing(&audio), 1);
}

/// T09-922: the sounds of a level keep their time after hours in it: with an `f32` clock the frames of a fast screen added up to 5 % too
/// much, and a loop was not stopped at the end of its round.
#[test]
fn the_clock_of_the_level_sounds_is_right_after_hours() {
    let mut audio = NullAudio::new();
    let mut sounds = LevelSounds::register(&mut audio, &[setup(ENTITY, 7, false)]);
    for (hours, rate) in [(1.0, 144.0), (2.0, 240.0), (4.0, 60.0)] {
        sounds.clock = hours * 3600.0;
        for _ in 0..(rate as u32) * 60 {
            step(&mut sounds, &mut audio, &[], 1.0 / rate);
        }
        let gone = sounds.clock - hours * 3600.0;
        assert!(
            (gone - 60.0).abs() < 0.01,
            "{gone} s for a minute at {rate}"
        );
    }
}
