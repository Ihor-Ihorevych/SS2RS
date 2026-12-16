use ss2_audio_api::NullAudio;

use super::*;

#[test]
fn a_speaker_s_next_line_cuts_the_one_before_and_others_talk_on() {
    let mut audio = NullAudio::new();
    let mut speech = SpeechAudio::default();
    speech.say(&mut audio, Speaker::Netricsa, "Sounds/one.ogg");
    speech.say(&mut audio, Speaker::Player, "Sounds/two.ogg");
    assert_eq!(speech.talking(&audio), 2);
    speech.say(&mut audio, Speaker::Netricsa, "Sounds/three.ogg");
    speech.frame(&mut audio, 0.1);
    assert_eq!(speech.talking(&audio), 2);
    assert_eq!(audio.playing_count(), 2);
}

/// T09-538: a cleared conversation silences Netricsa and the player, and a puppet goes on.
#[test]
fn clearing_the_conversation_silences_netricsa_and_the_player_only() {
    let mut audio = NullAudio::new();
    let mut speech = SpeechAudio::default();
    speech.say(&mut audio, Speaker::Netricsa, "Sounds/one.ogg");
    speech.say(&mut audio, Speaker::Player, "Sounds/two.ogg");
    speech.say(&mut audio, Speaker::Puppet, "Sounds/three.ogg");
    assert_eq!(speech.talking(&audio), 3);
    speech.clear(&mut audio);
    speech.frame(&mut audio, 0.1);
    assert_eq!(speech.talking(&audio), 1);
}

/// The retail files (data-gated): a line of the first level's Netricsa is read, decoded and
/// talking, though nothing had asked for the file before.
#[test]
fn a_retail_line_starts_once_its_file_is_read() {
    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let device = ss2_audio::NullDevice::realtime(48_000);
    let engine =
        ss2_audio::AudioEngine::start_null(ss2_audio::EngineConfig::default(), &device).unwrap();
    let mut audio = crate::audio_out::game_audio(engine, Some(game.shared_vfs()));
    let mut speech = SpeechAudio::default();
    speech.say(
        &mut audio,
        Speaker::Netricsa,
        "Content/SeriousSam2/Sounds/Netricsa/NS_Secret_Cave_Found.ogg",
    );
    for _ in 0..300 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        speech.frame(&mut audio, 0.01);
        if speech.talking(&audio) == 1 {
            return;
        }
    }
    panic!("the line never started");
}
