//! The sounds a puppet makes by being there (roadmap T06-034): the engines of dropships, fighters
//! and bombers, the rolling of a roller ball, the yell of a charging Neanderthal. They are three
//! events of the model's sound scheme, by the rules of the original's `CPuppetEntity`:
//!
//! * `Alive` starts when the puppet appears, heard as far as its puppet sounds;
//! * `NotMoving` and `Moving` take turns on a second source, heard as far as its moving sounds: a
//!   puppet counts as moving above [`MOVING_RATIO`] of its own speed, the moving sound is as loud
//!   as that fraction, and each change of the two draws a sound again (an empty slot of the scheme
//!   is silence: most charges of a Neanderthal are quiet).
//!
//! A puppet that is under water loops the scheme's `Diving` on a third source, until it comes up (T09-410).
//!
//! The fraction is the puppet's own (T06-037, `ss2_game::entities::PuppetRuntime::moving_sound_ratio`):
//! the speed its mover asks of it, and a roller ball's own rule. A loop out of earshot is not
//! given a voice.
//!
//! Presentation only.

use std::collections::BTreeMap;
use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, SoundId, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_game::combat_fx_data::{PuppetSoundOverrides, SoundRange, puppet_sound_overrides};
use ss2_game::entities::{Alignment, GameplayWorld};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::SoundRng;
use crate::puppet_render::resolve_model_path;
use crate::weapon_loops::pick;
use crate::world_sound::{Choices, SchemeBook, placed};

const ALIVE: &str = "Alive";
const MOVING: &str = "Moving";
const NOT_MOVING: &str = "NotMoving";
const DIVING: &str = "Diving";
/// The fraction of its own speed above which a puppet is moving.
const MOVING_RATIO: f32 = 0.01;
/// The most puppet loops with a voice at once. **Chosen.**
const MAX_LOOPS: usize = 24;
/// The speed of a puppet whose files name none, metres a second. **Chosen.**
const SOME_SPEED: f32 = 5.0;
const CUT: Duration = Duration::from_millis(15);

/// A puppet that is there this frame.
pub(crate) struct Body<'a> {
    pub id: EntityId,
    /// Its parameter file.
    pub params: &'a str,
    pub position: Vec3,
    pub evil: bool,
    /// The fraction of its own speed it moves at, 0 to 1.
    pub ratio: f32,
    /// It is under water ([`ss2_game::fluids::Breath::is_under`]).
    pub diving: bool,
}

/// What the puppets of one parameter file sound like.
struct Kind {
    model: String,
    ranges: PuppetSoundOverrides,
    /// The scheme has a moving or a not-moving sound.
    moves: bool,
}

/// One sound source of one puppet.
#[derive(Default)]
struct Channel {
    /// What it plays; `None` when silent.
    sound: Option<(SoundId, PlayParams)>,
    voice: Option<VoiceId>,
}

impl Channel {
    fn stop(&mut self, audio: &mut dyn Audio) {
        if let Some(voice) = self.voice.take() {
            audio.stop(voice, CUT);
        }
        self.sound = None;
    }

    /// Start, move or stop the voice. `gain` scales the sound's own volume.
    fn run(
        &mut self,
        audio: &mut dyn Audio,
        position: Vec3,
        ears: Vec3,
        range: SoundRange,
        gain: f32,
        loops: &mut usize,
    ) {
        let Some((sound, params)) = self.sound else {
            return;
        };
        let heard = position.distance(ears) <= range.fall_off;
        let volume = (params.volume * gain).clamp(0.0, 1.0);
        match self.voice {
            Some(voice) if !heard => {
                audio.stop(voice, CUT);
                self.voice = None;
            }
            Some(voice) if audio.is_playing(voice) => {
                *loops += usize::from(params.looped);
                let update = VoiceUpdate {
                    position: Some(position).filter(|p| p.is_finite()),
                    volume: Some(volume),
                    ..VoiceUpdate::default()
                };
                // A voice the mixer dropped is not an error worth a line.
                let _ = audio.update_voice(voice, &update);
            }
            _ if heard && (!params.looped || *loops < MAX_LOOPS) => {
                let play = placed(params.with_volume(volume), position, range);
                self.voice = audio
                    .play(sound, &play)
                    .map_err(|why| tracing::debug!("puppet sound not played: {why}"))
                    .ok();
                *loops += usize::from(params.looped && self.voice.is_some());
                // A sound that does not loop is played once.
                if !params.looped {
                    (self.sound, self.voice) = (None, None);
                }
            }
            _ => self.voice = None,
        }
    }
}

struct Source {
    alive: Channel,
    motion: Channel,
    moving: bool,
    dive: Channel,
    diving: bool,
}

/// The sources of the puppets of the level being played.
pub(crate) struct PuppetLoops {
    book: SchemeBook,
    /// By parameter file; `None` for a puppet that makes none of these sounds.
    kinds: BTreeMap<String, Option<Kind>>,
    sources: BTreeMap<EntityId, Source>,
    rng: SoundRng,
}

impl PuppetLoops {
    /// Another game in the same level (T02-049): what was read is kept, nothing sounds.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            book: self.book,
            kinds: self.kinds,
            ..Self::new()
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            book: SchemeBook::default(),
            kinds: BTreeMap::new(),
            sources: BTreeMap::new(),
            rng: SoundRng::new(0xB0D_0034),
        }
    }

    /// Read what the puppets of the parameter file `params` sound like and ask the bank for it, so
    /// it is there when they appear.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        if self.kinds.contains_key(params) {
            return;
        }
        let kind = VfsPath::new(params)
            .ok()
            .and_then(|p| resolve_model_path(vfs, &p))
            .and_then(|model| {
                let mut has = |event| !self.book.choices(audio, vfs, &model, event).is_empty();
                let (alive, moving, still) = (has(ALIVE), has(MOVING), has(NOT_MOVING));
                let diving = has(DIVING);
                (alive || moving || still || diving).then(|| Kind {
                    ranges: puppet_sound_overrides(vfs, params),
                    moves: moving || still,
                    model,
                })
            });
        self.kinds.insert(params.to_owned(), kind);
    }

    /// One frame, heard from `ears`, with the puppets of `gameplay`.
    pub(crate) fn world(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        ears: Vec3,
        gameplay: &GameplayWorld,
    ) {
        let bodies = gameplay.alive_puppets().filter_map(|p| {
            Some(Body {
                id: p.entity,
                params: p.params_path.as_deref()?,
                position: p.position,
                evil: p.alignment == Alignment::Evil,
                ratio: p.moving_sound_ratio(SOME_SPEED),
                diving: p.breath.is_under(),
            })
        });
        self.frame(audio, vfs, ears, bodies);
    }

    /// One frame, heard from `ears`: the puppets that are there.
    pub(crate) fn frame<'a>(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        ears: Vec3,
        bodies: impl Iterator<Item = Body<'a>>,
    ) {
        let mut gone = std::mem::take(&mut self.sources);
        let mut loops = 0;
        for body in bodies {
            self.prepare(audio, vfs, body.params);
            let Some(Some(kind)) = self.kinds.get(body.params) else {
                continue;
            };
            let ranges = kind.ranges.ranges(body.evil);
            let mut source = match gone.remove(&body.id) {
                Some(source) => source,
                None => {
                    let alive = Channel {
                        sound: draw(
                            &mut self.book,
                            audio,
                            vfs,
                            &kind.model,
                            ALIVE,
                            &mut self.rng,
                        ),
                        voice: None,
                    };
                    let motion = Channel {
                        sound: draw(
                            &mut self.book,
                            audio,
                            vfs,
                            &kind.model,
                            NOT_MOVING,
                            &mut self.rng,
                        ),
                        voice: None,
                    };
                    Source {
                        alive,
                        motion,
                        moving: false,
                        dive: Channel::default(),
                        diving: false,
                    }
                }
            };
            let ratio = body.ratio.clamp(0.0, 1.0);
            let moving = ratio > MOVING_RATIO;
            if kind.moves && moving != source.moving {
                source.moving = moving;
                source.motion.stop(audio);
                let event = if moving { MOVING } else { NOT_MOVING };
                source.motion.sound = draw(
                    &mut self.book,
                    audio,
                    vfs,
                    &kind.model,
                    event,
                    &mut self.rng,
                );
            }
            if body.diving != source.diving {
                source.diving = body.diving;
                source.dive.stop(audio);
                if body.diving {
                    source.dive.sound = draw(
                        &mut self.book,
                        audio,
                        vfs,
                        &kind.model,
                        DIVING,
                        &mut self.rng,
                    );
                }
            }
            let gain = if source.moving { ratio } else { 1.0 };
            source
                .alive
                .run(audio, body.position, ears, ranges.puppet, 1.0, &mut loops);
            source
                .motion
                .run(audio, body.position, ears, ranges.moving, gain, &mut loops);
            source
                .dive
                .run(audio, body.position, ears, ranges.puppet, 1.0, &mut loops);
            self.sources.insert(body.id, source);
        }
        for source in gone.values_mut() {
            source.alive.stop(audio);
            source.motion.stop(audio);
            source.dive.stop(audio);
        }
    }

    /// The voice of puppet `id`'s dive.
    #[cfg(test)]
    pub(crate) fn dive_voice(&self, id: EntityId) -> Option<VoiceId> {
        self.sources.get(&id).and_then(|s| s.dive.voice)
    }

    /// What the voices of puppet `id` are: its alive source and its moving source.
    #[cfg(test)]
    pub(crate) fn voices(&self, id: EntityId) -> (Option<VoiceId>, Option<VoiceId>) {
        self.sources
            .get(&id)
            .map_or((None, None), |s| (s.alive.voice, s.motion.voice))
    }
}

/// One of `event`'s sounds by weight, or silence by the weight of its empty slots.
fn draw(
    book: &mut SchemeBook,
    audio: &mut dyn Audio,
    vfs: &dyn Vfs,
    model: &str,
    event: &str,
    rng: &mut SoundRng,
) -> Option<(SoundId, PlayParams)> {
    let silent = book.silence(vfs, model, event);
    let choices: &Choices = book.choices(audio, vfs, model, event);
    let roll = rng.next_f32();
    let u = rng.next_f32();
    let voiced: u32 = choices.iter().map(|(_, a)| a.weight).sum();
    let at = roll * (voiced + silent) as f32;
    if at >= voiced as f32 {
        return None;
    }
    let (sound, alt) = pick(choices, at / voiced as f32)?;
    let mut params = alt.params(u);
    params.looped = alt.looped;
    Some((*sound, params))
}

#[cfg(test)]
#[path = "puppet_loops_tests.rs"]
mod tests;
