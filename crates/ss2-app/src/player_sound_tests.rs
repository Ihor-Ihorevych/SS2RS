use ss2_audio_api::NullAudio;
use ss2_core::math::Vec3;
use ss2_physics::query::PhysMaterialId;

use super::*;

const STONE: &str = "Content/SeriousSam2/Databases/Materials/Stone.mat";
const SHELLS: &str = "Content/SeriousSam2/Models/Items/Ammo/Shells_Item.mdl";

/// The retail files (data-gated): every cry of the player, a pickup and a footstep are heard.
#[test]
fn the_retail_player_is_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut player = PlayerAudio::new(vec![STONE.to_owned()]);
    player.prepare(&mut audio, &vfs, [SHELLS.to_owned()]);
    for event in VOICE_EVENTS {
        let before = audio.playing_count();
        let mut own = PlayerAudio::new(Vec::new());
        own.world(&mut audio, &vfs, &[WorldSound::Player { event }]);
        // The retail voices have nothing for a wound under water: the original is silent there.
        let heard = usize::from(event != "WoundWater");
        assert_eq!(audio.playing_count(), before + heard, "{event}");
    }
    player.world(
        &mut audio,
        &vfs,
        &[
            WorldSound::PickedUp {
                model: SHELLS.to_owned(),
            },
            WorldSound::Step {
                material: PhysMaterialId(1),
                position: Vec3::ZERO,
            },
        ],
    );
    assert_eq!(player.playing(&audio), [0, 1, 1]);
    // T07-018: a wading step, and the diving loop on and off.
    player.world(
        &mut audio,
        &vfs,
        &[
            WorldSound::WaterStep {
                position: Vec3::ZERO,
            },
            WorldSound::PlayerDiving { on: true },
        ],
    );
    assert_eq!(player.playing(&audio), [0, 1, 2]);
    assert!(player.diving(&audio));
    player.world(&mut audio, &vfs, &[WorldSound::PlayerDiving { on: false }]);
    assert!(!player.diving(&audio));
}

#[test]
fn another_players_pickup_is_heard_only_near_and_quieter() {
    use crate::player_sound::{OTHER_PICKUP_NEAR, OTHER_PICKUP_VOLUME, other_pickup_volume};
    assert_eq!(other_pickup_volume(3.0), Some(OTHER_PICKUP_VOLUME));
    assert_eq!(other_pickup_volume(OTHER_PICKUP_NEAR + 1.0), None);
}

/// T09-783: a character without files of its own on this machine has Sam's voice, and a change of character is
/// looked up once.
#[test]
fn who_has_no_voice_of_its_own_speaks_as_sam() {
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut audio = NullAudio::new();
    let mut player = PlayerAudio::new(Vec::new());
    let other = Some(PlayerSlot(1));
    player.speak_as(&mut audio, &vfs, [(None, ""), (other, "yollanda")]);
    assert_eq!(player.voice_model(None), PLAYER_MODEL);
    assert_eq!(player.voice_model(other), PLAYER_MODEL);
    assert_eq!(player.speakers[&other].0, "yollanda");
    assert_eq!(player.voice_model(Some(PlayerSlot(2))), PLAYER_MODEL);
}

/// T06-069: a life more is heard, and one that came by score with a second sound.
#[test]
fn an_extra_life_is_heard() {
    let mut audio = ss2_audio_api::NullAudio::new();
    let mut player = PlayerAudio::new(Vec::new());
    player.extra_life(&mut audio, true);
    assert_eq!(audio.playing_count(), 0, "no file names them");
    let (life, score) = (
        audio.resources().sound("life.wav"),
        audio.resources().sound("score.wav"),
    );
    player.lives = [Some(life), Some(score)];
    player.extra_life(&mut audio, false);
    assert_eq!(audio.playing_count(), 1);
    player.extra_life(&mut audio, true);
    assert_eq!(audio.playing_count(), 3);
}
