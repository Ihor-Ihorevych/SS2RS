//! What a level's placed models sound like by standing there (roadmap T06-069): the wind in a tree, a windmill, a fountain,
//! the hum of a force field, a lamp that flickers.
//!
//! As in the original, a static model plays `Alive` of its model's sound scheme from its own source when the level starts, as
//! far as its record says (`ep_fSoundHotSpot`, `ep_fSoundFallOff`), whether a script hides the model or not. When a phase of it
//! breaks the sound ends, and the model that takes its place starts its own; when nothing is left, or the entity is taken away,
//! there is silence. (What the break itself sounds like is `crate::world_sound`'s.)
//!
//! **Chosen:** these loops are of low priority. A palm grove is a hundred of them, and the mixer has room for the sounds of a
//! fight before theirs; the original has no priorities and lets loudness alone decide.
//!
//! Presentation only: it reads what the gameplay shows. A co-op guest has the same level and hears the same.

use std::collections::BTreeMap;
use std::time::Duration;

use ss2_audio_api::{Audio, Priority, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_game::combat_fx_data::SoundRange;
use ss2_game::entities::GameplayWorld;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::game_sound::SoundRng;
use crate::world_sound::{DESTRUCTION_EVENT, SchemeBook, placed};

const ALIVE_EVENT: &str = "Alive";
/// How long the sound of what breaks or goes takes to stop.
const CUT: Duration = Duration::from_millis(15);

/// A placed model as it is now.
struct Placed<'a> {
    /// The model it shows; `None` when nothing is left.
    model: Option<&'a str>,
    position: Vec3,
    range: SoundRange,
}

/// The source of one placed model.
#[derive(Default)]
struct Source {
    /// The model whose sound it plays.
    model: Option<String>,
    voice: Option<VoiceId>,
    position: Vec3,
}

/// The sources of the placed models of the level being played.
pub(crate) struct SceneryAudio {
    book: SchemeBook,
    /// Every placed model that sounds in one of its phases.
    sources: BTreeMap<EntityId, Source>,
    rng: SoundRng,
}

impl SceneryAudio {
    pub(crate) fn new() -> Self {
        Self {
            book: SchemeBook::default(),
            sources: BTreeMap::new(),
            rng: SoundRng::new(0x5CE_0069),
        }
    }

    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            ..Self::new()
        }
    }

    /// Find the placed models of the level that sound and ask the bank for it. Gives back the models whose scheme has a sound
    /// for their break ([`DESTRUCTION_EVENT`]), for who plays that.
    pub(crate) fn prepare(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
    ) -> Vec<String> {
        let mut breaking: BTreeMap<&str, bool> = BTreeMap::new();
        for (id, files) in gameplay.static_model_files() {
            let mut sounds = false;
            for model in files {
                sounds |= !self.book.choices(audio, vfs, model, ALIVE_EVENT).is_empty();
                breaking.entry(model).or_insert_with(|| {
                    ss2_platform::system_ui::answer_input();
                    self.book.has(vfs, model, DESTRUCTION_EVENT)
                });
            }
            if sounds {
                self.sources.insert(id, Source::default());
            }
        }
        breaking
            .into_iter()
            .filter(|(_, sounds)| *sounds)
            .map(|(model, _)| model.to_owned())
            .collect()
    }

    /// Once a frame: start what begins to sound, move what moves, stop what broke or went.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        for (&id, source) in &mut self.sources {
            let now = gameplay.static_model_now(id);
            let at = gameplay.model().world_transform(id).ok();
            let now = Placed {
                model: now,
                position: at.map_or(source.position, |t| Vec3::from_array(t.translation)),
                range: gameplay.static_model_sound(id).map_or(
                    SoundRange {
                        hot_spot: 0.0,
                        fall_off: 0.0,
                    },
                    |(_, range)| range,
                ),
            };
            source.follow(&mut self.book, audio, vfs, &mut self.rng, &now);
        }
    }
}

impl Source {
    fn follow(
        &mut self,
        book: &mut SchemeBook,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        rng: &mut SoundRng,
        now: &Placed<'_>,
    ) {
        if self.model.as_deref() != now.model {
            self.model = now.model.map(str::to_owned);
            if let Some(old) = self.voice.take() {
                audio.stop(old, CUT);
            }
            let drawn = now
                .model
                .and_then(|model| book.draw_source(audio, vfs, model, ALIVE_EVENT, rng));
            if let Some((sound, params)) = drawn {
                let params = placed(params.with_priority(Priority::LOW), now.position, now.range);
                self.voice = audio
                    .play(sound, &params)
                    .map_err(|why| tracing::warn!("a placed model's sound not played: {why}"))
                    .ok();
            }
        } else if self.position != now.position
            && now.position.is_finite()
            && let Some(voice) = self.voice
        {
            let update = VoiceUpdate {
                position: Some(now.position),
                ..VoiceUpdate::default()
            };
            // A voice the mixer dropped is not an error worth a line.
            let _ = audio.update_voice(voice, &update);
        }
        self.position = now.position;
    }
}

#[cfg(test)]
#[path = "scenery_sound_tests.rs"]
mod tests;
