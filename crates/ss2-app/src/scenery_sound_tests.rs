use ss2_audio_api::NullAudio;
use ss2_vfs::MemoryVfs;

use super::*;
use crate::model_sounds::Alternative;

const TREE: &str = "Models/Tree.mdl";
const STUMP: &str = "Models/Stump.mdl";
const FAR: SoundRange = SoundRange {
    hot_spot: 10.0,
    fall_off: 50.0,
};

fn sound(path: &str) -> Alternative {
    Alternative {
        path: path.to_owned(),
        weight: 1,
        volume: 0.5,
        pitch: 1.0,
        variation: 0.0,
        looped: true,
        front_blend: false,
    }
}

/// A placed model sounds from the start as its record says, goes on where it is moved to, and ends when it breaks: what takes
/// its place has its own sound, and when nothing is left there is none.
#[test]
fn a_placed_model_sounds_until_it_breaks() {
    let mut audio = NullAudio::new();
    let vfs = MemoryVfs::new();
    let mut book = SchemeBook::default();
    let mut rng = SoundRng::new(1);
    book.teach(&mut audio, TREE, ALIVE_EVENT, &[sound("wind.wav")]);
    book.teach(&mut audio, STUMP, ALIVE_EVENT, &[sound("creak.wav")]);
    let mut source = Source::default();
    let mut step = |audio: &mut NullAudio, model, x| {
        let now = Placed {
            model,
            position: Vec3::X * x,
            range: FAR,
        };
        source.follow(&mut book, audio, &vfs, &mut rng, &now);
        source.voice
    };

    let wind = step(&mut audio, Some(TREE), 1.0).expect("the wind");
    let (_, params) = audio.voice(wind).unwrap();
    assert!(params.looped);
    assert_eq!((params.volume, params.priority), (0.5, Priority::LOW));
    let at = params.spatial.unwrap();
    assert_eq!(
        (at.position, at.min_distance, at.max_distance),
        (Vec3::X, 10.0, 50.0)
    );

    assert_eq!(
        step(&mut audio, Some(TREE), 4.0),
        Some(wind),
        "the same one"
    );
    let moved = audio.voice(wind).unwrap().1.spatial.unwrap().position;
    assert_eq!(moved, Vec3::X * 4.0);

    let creak = step(&mut audio, Some(STUMP), 4.0).expect("the stump's own");
    assert!(!audio.is_playing(wind) && audio.is_playing(creak));

    assert_eq!(step(&mut audio, None, 4.0), None);
    assert_eq!(audio.playing_count(), 0);
}

/// T02-049: the same level begins again: what was read of its models is there, and every one of them starts anew.
#[test]
fn another_game_in_the_level_starts_every_sound_again() {
    let mut audio = NullAudio::new();
    let mut scenery = SceneryAudio::new();
    scenery
        .book
        .teach(&mut audio, TREE, ALIVE_EVENT, &[sound("wind.wav")]);
    let sounding = Source {
        model: Some(TREE.to_owned()),
        ..Source::default()
    };
    scenery.sources.insert(EntityId::from_u64(1), sounding);
    let mut scenery = scenery.begun_anew();
    assert!(scenery.sources.is_empty());
    let read = scenery
        .book
        .choices(&mut audio, &MemoryVfs::new(), TREE, ALIVE_EVENT);
    assert_eq!(read.len(), 1);
}
