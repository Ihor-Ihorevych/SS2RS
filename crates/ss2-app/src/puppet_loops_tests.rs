use ss2_audio_api::NullAudio;

use super::*;

const DROPSHIP: &str = "Content/SeriousSam2/Databases/Puppets/Vehicles/Dropship_Mental.ep";
const NEANDERTHAL: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/Neanderthal.ep";

fn body(params: &str, x: f32, ratio: f32) -> Body<'_> {
    Body {
        id: EntityId::new(1, 0),
        params,
        position: Vec3::new(x, 0.0, 0.0),
        evil: true,
        ratio,
        diving: false,
    }
}

/// The retail files (data-gated): a dropship talks and idles its engine where it hangs, flies with
/// the engine loud, is not given voices out of earshot and falls silent when it is gone.
#[test]
fn a_retail_dropship_is_heard_while_it_is_there() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut loops = PuppetLoops::new();
    let id = EntityId::new(1, 0);

    loops.frame(
        &mut audio,
        &vfs,
        Vec3::ZERO,
        [body(DROPSHIP, 0.0, 0.0)].into_iter(),
    );
    let (alive, still) = loops.voices(id);
    assert!(
        alive.is_some() && still.is_some(),
        "the radio and the engine"
    );
    assert_eq!(audio.playing_count(), 2);

    loops.frame(
        &mut audio,
        &vfs,
        Vec3::ZERO,
        [body(DROPSHIP, 10.0, 1.0)].into_iter(),
    );
    let (same, moving) = loops.voices(id);
    assert_eq!(same, alive, "the radio goes on");
    assert!(moving.is_some() && moving != still, "the flying engine");
    assert_eq!(audio.playing_count(), 2);

    let away = Vec3::new(10_000.0, 0.0, 0.0);
    loops.frame(
        &mut audio,
        &vfs,
        away,
        [body(DROPSHIP, 10.0, 1.0)].into_iter(),
    );
    assert_eq!(loops.voices(id), (None, None));
    assert_eq!(audio.playing_count(), 0);

    loops.frame(
        &mut audio,
        &vfs,
        Vec3::ZERO,
        [body(DROPSHIP, 10.0, 1.0)].into_iter(),
    );
    assert_eq!(audio.playing_count(), 2, "heard again on the way back");
    loops.frame(&mut audio, &vfs, Vec3::ZERO, std::iter::empty());
    assert_eq!(audio.playing_count(), 0);
}

/// The retail files (data-gated): a Neanderthal's charge yells some times and not others.
#[test]
fn a_retail_charge_is_sometimes_silent() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut loops = PuppetLoops::new();
    let id = EntityId::new(1, 0);
    let (mut yells, mut quiet, mut x) = (0, 0, 0.0);
    for i in 0..40 {
        // Every other second it runs, the others it stands.
        if i % 2 == 1 {
            x += 10.0;
        }
        let ears = Vec3::new(x, 0.0, 0.0);
        loops.frame(
            &mut audio,
            &vfs,
            ears,
            [body(NEANDERTHAL, x, f32::from(u8::from(i % 2 == 1)))].into_iter(),
        );
        if i % 2 == 1 {
            if loops.voices(id).1.is_some() {
                yells += 1;
            } else {
                quiet += 1;
            }
        } else {
            assert_eq!(loops.voices(id).1, None, "it stands quietly");
        }
    }
    assert!(yells > 0 && quiet > 0, "{yells} yells, {quiet} quiet");
}

/// The retail files (data-gated): a puppet's dive sound starts when it goes under and stops when it comes up. Of
/// the puppets' models only the player character's has one.
#[test]
fn a_retail_puppet_s_dive_sound_lasts_while_it_is_under() {
    const PLAYER: &str = "Content/SeriousSam2/Databases/Puppets/Player/Player.ep";
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut loops = PuppetLoops::new();
    let id = EntityId::new(1, 0);
    let under = |diving| Body {
        diving,
        ..body(PLAYER, 0.0, 0.0)
    };
    loops.frame(&mut audio, &vfs, Vec3::ZERO, [under(true)].into_iter());
    assert!(loops.dive_voice(id).is_some());
    loops.frame(&mut audio, &vfs, Vec3::ZERO, [under(false)].into_iter());
    assert_eq!(loops.dive_voice(id), None);
}
