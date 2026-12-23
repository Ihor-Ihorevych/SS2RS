use super::*;

#[test]
fn a_wound_cries_by_its_size_and_not_twice_in_a_row() {
    let mut voice = PlayerVoice::default();
    assert_eq!(voice.wounded(4.0, false), Some("WoundWeak"));
    assert_eq!(voice.wounded(40.0, false), None, "too soon");
    voice.tick(1.6);
    assert_eq!(voice.wounded(5.0, false), Some("WoundMedium"));
    voice.tick(1.6);
    assert_eq!(voice.wounded(25.0, false), Some("WoundStrong"));
}

#[test]
fn under_water_every_wound_cries_the_same() {
    let mut voice = PlayerVoice::default();
    assert_eq!(voice.wounded(40.0, true), Some("WoundWater"));
}

const GROUND: VoiceStep = VoiceStep {
    grounded: true,
    swimming: false,
    crouched: false,
    jump: None,
};
const AIR: VoiceStep = VoiceStep {
    grounded: false,
    ..GROUND
};

/// A voice old enough to land.
fn grown() -> PlayerVoice {
    let mut voice = PlayerVoice::default();
    voice.tick(1.0);
    voice
}

fn jump(voice: &mut PlayerVoice, jump: Jump) -> Option<&'static str> {
    voice.moved(VoiceStep {
        jump: Some(jump),
        ..AIR
    })
}

/// In the air for `seconds`, then `down`.
fn fall(voice: &mut PlayerVoice, seconds: f32, down: VoiceStep) -> Option<&'static str> {
    assert_eq!(voice.moved(AIR), None);
    voice.tick(seconds);
    voice.moved(down)
}

#[test]
fn a_jump_and_its_landing_are_heard_once() {
    let mut voice = grown();
    assert_eq!(jump(&mut voice, Jump::Loud), Some("Jump"));
    assert_eq!(fall(&mut voice, 0.5, GROUND), Some("Land"));
    assert_eq!(voice.moved(GROUND), None);
}

#[test]
fn any_drop_without_a_jump_is_a_landing() {
    assert_eq!(fall(&mut grown(), 0.05, GROUND), Some("Land"));
}

#[test]
fn coming_down_soon_after_a_jump_is_silent_even_a_quiet_one() {
    for kind in [Jump::Loud, Jump::Quiet] {
        let mut voice = grown();
        jump(&mut voice, kind);
        assert_eq!(fall(&mut voice, 0.3, GROUND), None, "{kind:?}");
    }
    assert_eq!(jump(&mut grown(), Jump::Quiet), None);
}

#[test]
fn a_newly_born_or_crouched_player_lands_silently() {
    assert_eq!(fall(&mut PlayerVoice::default(), 0.3, GROUND), None);
    let crouched = VoiceStep {
        crouched: true,
        ..GROUND
    };
    let mut voice = grown();
    assert_eq!(fall(&mut voice, 1.0, crouched), None);
    assert_eq!(voice.moved(GROUND), None, "and standing up is no landing");
}

#[test]
fn leaving_the_water_is_no_fall() {
    let mut voice = grown();
    voice.moved(VoiceStep {
        swimming: true,
        ..AIR
    });
    voice.tick(0.3);
    assert_eq!(fall(&mut voice, 0.05, GROUND), None);
    voice.tick(0.3);
    assert_eq!(fall(&mut voice, 0.05, GROUND), Some("Land"));
}

/// T09-246: the empty click plays where the shooter stands, from the file of the global game parameters (the retail
/// one until it is read, and for a mod that ships none).
#[test]
fn the_empty_click_is_the_global_parameters_sound() {
    let mut sounds = WorldSounds::default();
    sounds.click_empty(Vec3::new(1.0, 2.0, 3.0));
    sounds.set_no_ammo_click("Mod/Click.wav".to_owned());
    sounds.click_empty(Vec3::ZERO);
    let heard = sounds.take();
    assert_eq!(
        heard[0],
        WorldSound::Click {
            sound: NO_AMMO_CLICK.to_owned(),
            position: Vec3::new(1.0, 2.0, 3.0)
        }
    );
    assert!(matches!(&heard[1], WorldSound::Click { sound, .. } if sound == "Mod/Click.wav"));
    let empty = ss2_vfs::MemoryVfs::new();
    assert_eq!(read_no_ammo_click(&empty), NO_AMMO_CLICK);
    // The install names the same file.
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    assert!(read_no_ammo_click(&vfs).eq_ignore_ascii_case(NO_AMMO_CLICK));
}

/// A save from before T06-048 holds other members under this voice.
#[test]
fn a_voice_saved_before_still_loads() {
    #[derive(serde::Serialize)]
    struct Old {
        wound_wait: f32,
        land_wait: f32,
        airborne: f32,
    }
    let bytes = rmp_serde::to_vec_named(&Old {
        wound_wait: 1.0,
        land_wait: 0.2,
        airborne: 0.3,
    })
    .unwrap();
    let mut voice: PlayerVoice = rmp_serde::from_slice(&bytes).expect("an old save loads");
    assert_eq!(
        voice.wounded(1.0, false),
        None,
        "the cry of pain still waits"
    );
}
