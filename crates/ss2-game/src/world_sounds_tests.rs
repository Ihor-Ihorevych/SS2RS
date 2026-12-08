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
