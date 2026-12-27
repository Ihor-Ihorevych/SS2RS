//! What a door sounds like (roadmap T06-030): as in the original's `SetState`, `Moving` of the
//! door model's sound scheme loops while it opens or closes, and `Close` plays as it comes to
//! rest, from where the door stands. A model without these is silent.
//!
//! The clip that opens the door has sound events of its own in a few models (T06-069; the spiked door of the canyon has no
//! other sounds). They are heard as the clip passes them, forwards as the door opens and backwards as it shuts, each only in
//! the direction its flags leave it; one that loops ends with the move.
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
use crate::model_sounds::{AnimCue, AnimSound, anim_sounds};
use crate::world_sound::{SchemeBook, Voices, choose, placed};

const MOVING_EVENT: &str = "Moving";
const CLOSE_EVENT: &str = "Close";
/// The clip that opens a door which names none.
const OPEN_CLIP: &str = "Open";
/// The global parameters' door sound range (hot spot, fall-off), metres.
const DOOR_RANGE: SoundRange = SoundRange {
    hot_spot: 1.0,
    fall_off: 50.0,
};
/// The most doors heard coming to rest at once. **Chosen.**
const STOPS: usize = 16;
/// How long the moving loop takes to stop.
const STOP: Duration = Duration::from_millis(100);

/// One door as it is now.
struct DoorNow<'a> {
    id: EntityId,
    moving: bool,
    /// How open it is, 0 to 1.
    openness: f32,
    model: &'a str,
    /// The clip that opens it.
    clip: &'a str,
    position: Vec3,
}

/// The doors' sounds of the level being played.
pub(crate) struct DoorAudio {
    book: SchemeBook,
    /// The doors on the move, with their loop.
    moving: BTreeMap<EntityId, Option<VoiceId>>,
    stops: Voices,
    /// The sound events of the clips of the doors' models.
    clips: BTreeMap<String, Vec<AnimSound>>,
    /// How open each door was when it was last heard.
    heard: BTreeMap<EntityId, f32>,
    clip_voices: Voices,
    /// The looping sound the clip of a door on the move has started.
    clip_loops: BTreeMap<EntityId, VoiceId>,
    rng: SoundRng,
}

impl DoorAudio {
    /// Another game in the same level (T02-049): what was read is kept, no door moves.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            clips: self.clips,
            ..Self::new()
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            book: SchemeBook::default(),
            moving: BTreeMap::new(),
            stops: Voices::new(STOPS),
            clips: BTreeMap::new(),
            heard: BTreeMap::new(),
            clip_voices: Voices::new(STOPS),
            clip_loops: BTreeMap::new(),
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
            self.read_clips(audio, vfs, model);
        }
    }

    /// Read the sound events of the clips of `model`, once, and ask the bank for what they play.
    fn read_clips(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, model: &str) {
        if self.clips.contains_key(model) {
            return;
        }
        let events = anim_sounds(vfs, model).unwrap_or_else(|why| {
            tracing::warn!("no animation sounds: {why}");
            Vec::new()
        });
        for event in &events {
            if let AnimCue::Scheme(name) | AnimCue::Voice(name) = &event.cue {
                self.book.choices(audio, vfs, model, name);
            }
        }
        self.clips.insert(model.to_owned(), events);
    }

    /// Once a frame: what the doors that started or stopped sound like.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        for (id, door) in gameplay.doors() {
            let Some(placement) = gameplay.door_placement(id) else {
                continue;
            };
            if let Some(model) = placement.model_path.as_deref() {
                let now = DoorNow {
                    id,
                    moving: door.state.moving(),
                    openness: door.openness(),
                    model,
                    clip: placement.open_anim.as_deref().unwrap_or(OPEN_CLIP),
                    position: placement.position,
                };
                self.clip(audio, vfs, &now);
                self.door(audio, vfs, id, now.moving, model, now.position);
            }
        }
    }

    /// The sound events the clip of a door has passed since it was last heard.
    fn clip(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, door: &DoorNow<'_>) {
        let before = self.heard.insert(door.id, door.openness);
        let before = before.unwrap_or(door.openness);
        // A door that is put somewhere has not moved there.
        let moves = door.moving || self.moving.contains_key(&door.id);
        if moves && before != door.openness {
            self.read_clips(audio, vfs, door.model);
            let events: Vec<String> = self.clips[door.model]
                .iter()
                .filter(|e| e.clip.eq_ignore_ascii_case(door.clip))
                .filter(|e| passes(e, before, door.openness))
                .filter_map(|e| match &e.cue {
                    AnimCue::Scheme(name) | AnimCue::Voice(name) => Some(name.clone()),
                    AnimCue::Step(_) => None,
                })
                .collect();
            for event in events {
                let drawn = self
                    .book
                    .draw_source(audio, vfs, door.model, &event, &mut self.rng);
                let Some((sound, params)) = drawn else {
                    continue;
                };
                let params = placed(params, door.position, DOOR_RANGE);
                if !params.looped {
                    self.clip_voices.play(audio, sound, &params);
                    continue;
                }
                self.end_clip_loop(audio, door.id);
                match audio.play(sound, &params) {
                    Ok(voice) => {
                        self.clip_loops.insert(door.id, voice);
                    }
                    Err(why) => tracing::warn!("door sound not played: {why}"),
                }
            }
        }
        if !door.moving {
            self.end_clip_loop(audio, door.id);
        }
    }

    fn end_clip_loop(&mut self, audio: &mut dyn Audio, id: EntityId) {
        if let Some(voice) = self.clip_loops.remove(&id) {
            audio.stop(voice, STOP);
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

/// Whether a door that went from `from` to `to` (0 shut, 1 open) has passed `event` of its clip in a direction it is heard in.
fn passes(event: &AnimSound, from: f32, to: f32) -> bool {
    let at = if event.length > 0.0 {
        (event.delay / event.length).min(1.0)
    } else {
        0.0
    };
    if to > from {
        // The first frame counts as passed when the door leaves it, any other as it comes to it.
        event.forwards && at <= to && (at > from || (at <= 0.0 && from <= 0.0))
    } else {
        event.backwards && at >= to && (at < from || (at >= 1.0 && from >= 1.0))
    }
}

#[cfg(test)]
#[path = "door_sound_tests.rs"]
mod tests;
