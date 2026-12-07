//! What a puppet's animations sound like (roadmap T06-030): an enemy's shot, swing, roar or fall
//! is a **sound event** of the animation it plays, naming an event of its model's sound scheme.
//! It plays as the drawn animation passes the event, from where the puppet is.
//!
//! The footstep events of puppets (`SAnimEventStep`) are not played. All of them are heard at the
//! puppet sound range, whichever of the puppet's sources the original uses.
//!
//! Presentation only: it follows what is drawn (`crate::puppet_render::playing`).

use std::collections::BTreeMap;

use ss2_audio_api::Audio;
use ss2_game::combat_fx_data::SoundRange;
use ss2_game::entities::GameplayWorld;
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::SoundRng;
use crate::model_sounds::anim_sounds;
use crate::puppet_render::{Playing, resolve_model_path};
use crate::world_sound::{SchemeBook, Voices, choose, placed};

/// The global parameters' puppet sound range (hot spot, fall-off), metres.
const PUPPET_RANGE: SoundRange = SoundRange {
    hot_spot: 10.0,
    fall_off: 150.0,
};
/// The most animation sounds at once. **Chosen.**
const VOICES: usize = 16;
/// How far into a newly started animation an event still counts, seconds.
const LATE: f32 = 0.1;

/// The sound events of one kind of puppet: by animation name (lower case), when and what.
struct Table {
    model: String,
    clips: BTreeMap<String, Vec<(f32, String)>>,
}

/// The animation sounds of the level being played.
pub(crate) struct AnimAudio {
    book: SchemeBook,
    /// By parameter file; `None` for one without a model that has any.
    tables: BTreeMap<String, Option<Table>>,
    /// Each puppet's animation and how far it was heard.
    heard: BTreeMap<EntityId, (String, f32)>,
    voices: Voices,
    rng: SoundRng,
    /// `GameplayWorld::roster_serial` last prepared for.
    roster: Option<u64>,
}

impl AnimAudio {
    pub(crate) fn new() -> Self {
        Self {
            book: SchemeBook::default(),
            tables: BTreeMap::new(),
            heard: BTreeMap::new(),
            voices: Voices::new(VOICES),
            rng: SoundRng::new(0xA71_0030),
            roster: None,
        }
    }

    /// Ask the bank for what the level's puppets' animations play, when they changed.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        if self.roster == Some(gameplay.roster_serial()) {
            return;
        }
        self.roster = Some(gameplay.roster_serial());
        for path in gameplay
            .alive_puppets()
            .filter_map(|p| p.params_path.as_deref())
        {
            self.table(audio, vfs, path);
        }
    }

    fn table(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        if self.tables.contains_key(params) {
            return;
        }
        let table = VfsPath::new(params)
            .ok()
            .and_then(|p| resolve_model_path(vfs, &p))
            .and_then(|model| {
                let events = anim_sounds(vfs, &model)
                    .map_err(|why| tracing::warn!("no animation sounds: {why}"))
                    .ok()?;
                let mut clips = BTreeMap::<String, Vec<(f32, String)>>::new();
                for e in events {
                    self.book.choices(audio, vfs, &model, &e.event);
                    clips
                        .entry(e.clip.to_ascii_lowercase())
                        .or_default()
                        .push((e.delay, e.event));
                }
                Some(Table { model, clips })
            });
        self.tables.insert(params.to_owned(), table);
    }

    /// Play the events the animations have passed since the last frame.
    pub(crate) fn hear<'a>(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        playing: impl Iterator<Item = Playing<'a>>,
    ) {
        let mut seen = BTreeMap::new();
        for now in playing {
            self.table(audio, vfs, now.ep_path);
            let before = self.heard.get(&now.id).filter(|(clip, _)| clip == now.clip);
            let (from, mark) = passed(before.map(|b| b.1), now.phase, now.looped);
            seen.insert(now.id, (now.clip.to_owned(), mark));
            let Some(Some(table)) = self.tables.get(now.ep_path) else {
                continue;
            };
            let Some(events) = table.clips.get(&now.clip.to_ascii_lowercase()) else {
                continue;
            };
            for (delay, event) in events {
                // `from > mark` means the loop wrapped.
                let hit = if from <= mark {
                    *delay > from && *delay <= mark
                } else {
                    *delay > from || *delay <= mark
                };
                if !hit {
                    continue;
                }
                let choices = self.book.choices(audio, vfs, &table.model, event);
                if let Some((sound, params)) = choose(choices, &mut self.rng) {
                    let params = placed(params, now.position, PUPPET_RANGE);
                    self.voices.play(audio, sound, &params);
                }
            }
        }
        self.heard = seen;
    }

    /// How many animation sounds are playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.voices.playing(audio)
    }
}

/// The span of an animation passed since the last frame, as `(after, up to and including)`;
/// `before` is how far the same animation was heard. An `after` beyond the end of the span means
/// the loop wrapped round.
fn passed(before: Option<f32>, phase: f32, looped: bool) -> (f32, f32) {
    match before {
        None => (phase - LATE, phase),
        Some(at) if phase >= at => (at, phase),
        // A loop whose phase slid back a little (a movement clip follows the puppet's speed).
        Some(at) if looped && at - phase < LATE => (at, at),
        Some(at) if looped => (at, phase),
        // The same animation started again.
        Some(_) => (phase - LATE, phase),
    }
}

#[cfg(test)]
#[path = "anim_sound_tests.rs"]
mod tests;
