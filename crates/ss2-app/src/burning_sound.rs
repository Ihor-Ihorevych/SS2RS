//! The sound of a burning puppet (roadmap T09-015l): as the original's flame entity is made it
//! starts the global parameters' burning sound on its puppet (`ffp_pbsFlameBurning`), and it stops
//! it when the entity is deleted, so one loop follows each burning puppet for as long as the fire
//! entity lives (which is longer than its last flame: `crate::flames`).
//!
//! **Stand-ins:** the sound is looped (the original starts it with a source flag that was not
//! followed) and heard as far as [`BURNING_RANGE`] (the original's source takes the global
//! sound ranges; not read).
//!
//! Presentation only: it watches what the session says burns.

use std::collections::BTreeMap;
use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, SoundId, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_game::combat_fx::BurningPuppet;
use ss2_game::combat_fx_data::{SoundRange, flame_sound};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::world_sound::placed;

/// How far a burning puppet is heard, metres. **Chosen.**
const BURNING_RANGE: SoundRange = SoundRange {
    hot_spot: 4.0,
    fall_off: 40.0,
};
/// The most burning loops at once. **Chosen.**
const MAX_LOOPS: usize = 32;
/// How long a loop takes to stop.
const STOP: Duration = Duration::from_millis(150);

/// One voice per burning puppet of the level.
#[derive(Default)]
pub(crate) struct BurningAudio {
    /// `None` until read; `Some(None)` when the file names no sound.
    sound: Option<Option<SoundId>>,
    voices: BTreeMap<EntityId, VoiceId>,
}

impl BurningAudio {
    /// Another game in the same level (T02-049): what was read is kept, nobody burns.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            sound: self.sound,
            ..Self::default()
        }
    }

    /// Read the sound's name and ask the bank for it, so it is there at the first fire.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        if self.sound.is_none() {
            self.sound = Some(flame_sound(vfs).map(|path| audio.resources().sound(&path)));
        }
    }

    /// Once a frame: start a loop on a puppet that caught fire, move the others with their
    /// puppets, stop what no longer burns.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, burning: &[BurningPuppet]) {
        if burning.is_empty() && self.voices.is_empty() {
            return;
        }
        self.prepare(audio, vfs);
        let gone: Vec<EntityId> = self
            .voices
            .keys()
            .copied()
            .filter(|id| !burning.iter().any(|b| b.entity == *id))
            .collect();
        for id in gone {
            if let Some(voice) = self.voices.remove(&id) {
                audio.stop(voice, STOP);
            }
        }
        let Some(Some(sound)) = self.sound else {
            return;
        };
        for puppet in burning {
            let position: Vec3 = puppet.transform.w_axis.truncate();
            match self.voices.get(&puppet.entity).copied() {
                Some(voice) if audio.is_playing(voice) => {
                    let update = VoiceUpdate {
                        position: Some(position).filter(|p| p.is_finite()),
                        ..VoiceUpdate::default()
                    };
                    // A voice the mixer dropped is not an error worth a line.
                    let _ = audio.update_voice(voice, &update);
                }
                Some(_) => {
                    self.voices.remove(&puppet.entity);
                }
                None if self.voices.len() < MAX_LOOPS => {
                    let mut params = PlayParams::sfx();
                    params.looped = true;
                    match audio.play(sound, &placed(params, position, BURNING_RANGE)) {
                        Ok(voice) => {
                            self.voices.insert(puppet.entity, voice);
                        }
                        Err(why) => tracing::debug!("burning sound not played: {why}"),
                    }
                }
                None => {}
            }
        }
    }

    /// How many puppets have a loop.
    #[cfg(test)]
    pub(crate) fn loops(&self) -> usize {
        self.voices.len()
    }
}

#[cfg(test)]
#[path = "burning_sound_tests.rs"]
mod tests;
