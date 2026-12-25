//! What a door sounds like (roadmap T06-030): as in the original's `SetState`, `Moving` of the
//! door model's sound scheme loops while it opens or closes, and `Close` plays as it comes to
//! rest, from where the door stands. A model without these is silent.
//!
//! Presentation only: it watches the doors' states.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ss2_audio_api::{Audio, VoiceId};
use ss2_core::math::Vec3;
use ss2_game::combat_fx_data::SoundRange;
use ss2_game::entities::GameplayWorld;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::game_sound::SoundRng;
use crate::world_sound::{SchemeBook, Voices, choose, placed};

const MOVING_EVENT: &str = "Moving";
const CLOSE_EVENT: &str = "Close";
/// The global parameters' door sound range (hot spot, fall-off), metres.
const DOOR_RANGE: SoundRange = SoundRange {
    hot_spot: 1.0,
    fall_off: 50.0,
};
/// How long the moving loop takes to stop.
const STOP: Duration = Duration::from_millis(100);

/// The doors' sounds of the level being played.
pub(crate) struct DoorAudio {
    book: SchemeBook,
    /// The doors on the move, with their loop.
    moving: BTreeMap<EntityId, Option<VoiceId>>,
    stops: Voices,
    rng: SoundRng,
}

impl DoorAudio {
    /// Another game in the same level (T02-049): what was read is kept, no door moves.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            ..Self::new()
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            book: SchemeBook::default(),
            moving: BTreeMap::new(),
            stops: Voices::new(4),
            rng: SoundRng::new(0xD00_0030),
        }
    }

    /// Ask the bank for what the level's doors sound like.
    pub(crate) fn prepare(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
    ) {
        let models: BTreeSet<&str> = gameplay
            .doors()
            .filter_map(|(id, _)| gameplay.door_placement(id)?.model_path.as_deref())
            .collect();
        for model in models {
            for event in [MOVING_EVENT, CLOSE_EVENT] {
                self.book.choices(audio, vfs, model, event);
            }
        }
    }

    /// Once a frame: what the doors that started or stopped sound like.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        for (id, door) in gameplay.doors() {
            let Some(placement) = gameplay.door_placement(id) else {
                continue;
            };
            if let Some(model) = placement.model_path.as_deref() {
                self.door(
                    audio,
                    vfs,
                    id,
                    door.state.moving(),
                    model,
                    placement.position,
                );
            }
        }
    }

    fn door(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        id: EntityId,
        moving: bool,
        model: &str,
        position: Vec3,
    ) {
        if moving == self.moving.contains_key(&id) {
            return;
        }
        if moving {
            let choices = self.book.choices(audio, vfs, model, MOVING_EVENT);
            let voice = choose(choices, &mut self.rng).and_then(|(sound, mut params)| {
                params.looped = true;
                audio
                    .play(sound, &placed(params, position, DOOR_RANGE))
                    .map_err(|why| tracing::warn!("door sound not played: {why}"))
                    .ok()
            });
            self.moving.insert(id, voice);
        } else {
            if let Some(Some(voice)) = self.moving.remove(&id) {
                audio.stop(voice, STOP);
            }
            let choices = self.book.choices(audio, vfs, model, CLOSE_EVENT);
            if let Some((sound, params)) = choose(choices, &mut self.rng) {
                self.stops
                    .play(audio, sound, &placed(params, position, DOOR_RANGE));
            }
        }
    }
}

#[cfg(test)]
#[path = "door_sound_tests.rs"]
mod tests;
