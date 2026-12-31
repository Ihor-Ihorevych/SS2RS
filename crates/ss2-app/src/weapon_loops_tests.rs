use ss2_audio_api::NullAudio;

use super::*;

fn saw(event: WeaponEvent) -> InventoryEvent {
    InventoryEvent::Weapon {
        weapon: CIRCULAR_SAW,
        event,
    }
}

fn state(from: WeaponState, to: WeaponState) -> InventoryEvent {
    saw(WeaponEvent::StateChanged { from, to })
}

fn fired() -> InventoryEvent {
    saw(WeaponEvent::Fired {
        count: 1,
        fire_power: 0.0,
    })
}

#[test]
fn the_engine_follows_the_saw_up_and_down() {
    use SawSound::{Loop, Silent, Start, Stop};
    let up = InventoryEvent::SwitchBroughtUp {
        from: Some(12),
        to: CIRCULAR_SAW,
    };
    let mut s = SawSoundState::default().after(&up);
    assert_eq!(s.engine, Silent, "the bring-up's state change starts it");
    for (event, engine) in [
        (state(WeaponState::Idle, WeaponState::BringingUp), Start),
        (saw(WeaponEvent::BroughtUp), Loop),
        (state(WeaponState::Idle, WeaponState::Boring), Loop),
        (state(WeaponState::Idle, WeaponState::PuttingDown), Stop),
        (saw(WeaponEvent::PutDown), Silent),
    ] {
        s = s.after(&event);
        assert_eq!(s.engine, engine, "after {event:?}");
    }
    let first = InventoryEvent::SwitchBroughtUp {
        from: None,
        to: CIRCULAR_SAW,
    };
    assert_eq!(SawSoundState::default().after(&first).engine, Loop);
}

#[test]
fn the_cutting_starts_with_the_press_loops_from_the_first_cut_and_stops_on_release() {
    use SawSound::{Loop, Silent, Start, Stop};
    let mut s = SawSoundState::default();
    for (event, cutting) in [
        (state(WeaponState::Idle, WeaponState::SpinFiring), Start),
        (fired(), Loop),
        (fired(), Loop),
        (state(WeaponState::SpinFiring, WeaponState::Idle), Stop),
        // Pressed again and let go before a single cut.
        (state(WeaponState::Idle, WeaponState::SpinFiring), Start),
        (state(WeaponState::SpinFiring, WeaponState::Idle), Stop),
        // Put away while cutting: silent, no stop sound.
        (state(WeaponState::Idle, WeaponState::SpinFiring), Start),
        (fired(), Loop),
        (
            state(WeaponState::SpinFiring, WeaponState::PuttingDown),
            Silent,
        ),
    ] {
        s = s.after(&event);
        assert_eq!(s.cutting, cutting, "after {event:?}");
    }
}

#[test]
fn other_weapons_say_nothing_to_the_saw() {
    let other = InventoryEvent::Weapon {
        weapon: 5,
        event: WeaponEvent::StateChanged {
            from: WeaponState::Idle,
            to: WeaponState::SpinFiring,
        },
    };
    assert_eq!(
        SawSoundState::default().after(&other),
        SawSoundState::default()
    );
    let held = SawSoundState {
        engine: SawSound::Loop,
        cutting: SawSound::Loop,
    };
    let switched = InventoryEvent::SwitchBroughtUp {
        from: Some(CIRCULAR_SAW),
        to: 5,
    };
    assert_eq!(held.after(&switched), SawSoundState::default());
}

/// The sources on the retail files (data-gated): each state change replaces what its source
/// plays, the loops loop.
/// T09-853: a frame without the player's weapons ends the cutting loop and leaves the engine.
#[test]
fn hushing_the_saw_ends_the_cutting_and_keeps_the_engine() {
    let mut audio = NullAudio::new();
    let mut sources = SawAudio::default();
    sources.state.engine = SawSound::Loop;
    sources.state.cutting = SawSound::Loop;
    sources.hush(&mut audio);
    assert_eq!(sources.state.engine, SawSound::Loop);
    assert_eq!(sources.state.cutting, SawSound::Silent);
}

/// T06-092: a dead player's saw is silent, and runs again when he gets up with it.
#[test]
fn the_saw_s_engine_rests_while_its_holder_lies_dead() {
    let mut audio = NullAudio::new();
    let id = audio.resources().sound("saw.wav");
    let mut sources = SawAudio {
        sounds: Some(Some([[Some(id); 3]; 2])),
        ..SawAudio::default()
    };
    sources.state.engine = SawSound::Loop;
    sources.play(&mut audio, 0, SawSound::Loop);
    let engine = |s: &SawAudio, a: &NullAudio| s.status(a).1[0];
    sources.holder_lives(&mut audio, true);
    assert!(engine(&sources, &audio));
    sources.holder_lives(&mut audio, false);
    sources.holder_lives(&mut audio, false);
    assert!(!engine(&sources, &audio));
    sources.holder_lives(&mut audio, true);
    assert!(engine(&sources, &audio));
    // Given other weapons at the respawn, it stays silent.
    sources.holder_lives(&mut audio, false);
    sources.forget(&mut audio);
    sources.holder_lives(&mut audio, true);
    assert!(!engine(&sources, &audio));
}

#[test]
fn the_retail_saw_s_sources_play_one_sound_each() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut sources = SawAudio::default();
    for event in [
        state(WeaponState::Idle, WeaponState::BringingUp),
        saw(WeaponEvent::BroughtUp),
        state(WeaponState::Idle, WeaponState::SpinFiring),
        fired(),
        fired(),
    ] {
        sources.observe(&mut audio, &vfs, &event);
    }
    assert_eq!(audio.playing_count(), 2, "the engine and the cutting loop");
    let looped: Vec<bool> = sources
        .voices
        .iter()
        .map(|v| audio.voice(v.unwrap()).unwrap().1.looped)
        .collect();
    assert_eq!(looped, [true, true]);
    sources.observe(
        &mut audio,
        &vfs,
        &state(WeaponState::SpinFiring, WeaponState::Idle),
    );
    assert!(!audio.voice(sources.voices[1].unwrap()).unwrap().1.looped);
    sources.observe(&mut audio, &vfs, &saw(WeaponEvent::PutDown));
    assert_eq!(audio.playing_count(), 0);
}

fn beam(event: WeaponEvent) -> InventoryEvent {
    InventoryEvent::Weapon {
        weapon: BEAM_GUN,
        event,
    }
}

/// The beam gun's sources on the retail files (data-gated): the start and the loop together as
/// the beam comes on, the stop sound only for a released trigger, silence for a put-away gun.
#[test]
fn the_retail_beam_gun_s_sources_follow_the_beam() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut sources = BeamAudio::default();
    sources.observe(&mut audio, &vfs, &beam(WeaponEvent::BeamStarted));
    assert_eq!(sources.playing(&audio), [true, true]);
    let looped =
        |audio: &NullAudio, voice: Option<VoiceId>| audio.voice(voice.unwrap()).unwrap().1.looped;
    assert!(!looped(&audio, sources.once));
    assert!(looped(&audio, sources.looped));
    let start = sources.once;
    sources.observe(
        &mut audio,
        &vfs,
        &beam(WeaponEvent::BeamStopped { released: true }),
    );
    assert_eq!(sources.playing(&audio), [true, false], "the stop sound");
    assert_ne!(sources.once, start);

    sources.observe(&mut audio, &vfs, &beam(WeaponEvent::BeamStarted));
    let stop_count = audio.calls().len();
    sources.observe(
        &mut audio,
        &vfs,
        &beam(WeaponEvent::BeamStopped { released: false }),
    );
    assert!(!sources.playing(&audio)[1]);
    assert_eq!(
        audio.calls().len(),
        stop_count + 1,
        "only the loop is stopped"
    );
    for (choices, name) in sources.sounds.as_ref().unwrap().iter().zip([
        "BeamFire_Start.wav",
        "BeamFire_Loop.wav",
        "BeamFire_Stop.wav",
    ]) {
        assert_eq!(choices.len(), 1);
        assert!(choices[0].1.path.ends_with(name), "{}", choices[0].1.path);
    }
}

/// The charge's source on the retail files (data-gated): the zap gun's own file once as the
/// charge begins, cut off by the shot.
#[test]
fn the_retail_zap_gun_sounds_while_it_charges() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut source = ChargeAudio::default();
    let zap = |from, to| InventoryEvent::Weapon {
        weapon: 1,
        event: WeaponEvent::StateChanged { from, to },
    };
    source.observe(
        &mut audio,
        &vfs,
        &zap(WeaponState::Idle, WeaponState::Charging),
    );
    assert!(source.playing(&audio));
    assert!(!audio.voice(source.voice.unwrap()).unwrap().1.looped);
    let choices = &source.sounds[&1];
    assert_eq!(choices.len(), 1);
    assert!(
        choices[0].1.path.ends_with("ZapGun_Charge06.wav"),
        "{}",
        choices[0].1.path
    );
    source.observe(
        &mut audio,
        &vfs,
        &zap(WeaponState::Charging, WeaponState::Recoil),
    );
    assert!(!source.playing(&audio));
    source.prepare(&mut audio, &vfs);
    for (weapon, choices) in &source.sounds {
        let paths: Vec<_> = choices.iter().map(|(_, a)| a.path.as_str()).collect();
        println!("weapon {weapon}: {paths:?}");
    }
}
