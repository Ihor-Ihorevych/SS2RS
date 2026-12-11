use super::*;

#[test]
fn a_wound_cries_by_its_size_and_not_twice_in_a_row() {
    let mut voice = PlayerVoice::default();
    assert_eq!(voice.wounded(4.0), Some("WoundWeak"));
    assert_eq!(voice.wounded(40.0), None, "too soon");
    voice.tick(1.6);
    assert_eq!(voice.wounded(5.0), Some("WoundMedium"));
    voice.tick(1.6);
    assert_eq!(voice.wounded(25.0), Some("WoundStrong"));
}

#[test]
fn a_jump_and_a_real_landing_are_heard() {
    let mut voice = PlayerVoice::default();
    assert_eq!(voice.moved(false, true, 0.1), Some("Jump"));
    for _ in 0..5 {
        assert_eq!(voice.moved(false, false, 0.1), None);
    }
    assert_eq!(voice.moved(true, false, 0.1), Some("Land"));
    // A step off a kerb is not a landing.
    voice.tick(1.0);
    assert_eq!(voice.moved(false, false, 0.1), None);
    assert_eq!(voice.moved(true, false, 0.1), None);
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
