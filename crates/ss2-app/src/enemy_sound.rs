//! The sounds an enemy's behaviour makes (roadmap T09-079): a `.cb` `CBAPlaySound` action names an event of the puppet's **model sound
//! scheme** (`Sight`, `War`, `Wound`, `Taunt`), and the app plays one of that event's weighted alternatives at the puppet.
//!
//! The game queues a [`SoundRequest`] (`ss2_game::entities::GameplayWorld::drain_sound_requests`) with the puppet's place and its parameter file;
//! [`EnemyAudio::say`] resolves the file's model, looks the event up in the model's scheme (`crate::model_sounds`, the same lookup the player's
//! weapons use, base schemes followed), picks an alternative by weight and plays it with the alternative's volume and pitch, the pitch randomly
//! varied. The scheme sound takes nothing from the action itself (`ss2_game::action_run`: the explicit-sound branch is null in all 47 stored actions).
//!
//! **Range and voice slot** (T06-045, T06-046): the voice is heard over the puppet's own sound range, as in the original (the parameter file's
//! hot spot and fall-off for puppet sounds, else the global 10 and 150 metres of an evil puppet and 10 and 50 of any other), and a puppet has one
//! voice: a new cry of the same puppet cuts the one still playing.
//!
//! **One voice that moves** (T09-258): what a script makes a character say (`PlaySound`, [`WorldSound::Voice`]) comes from the same source as its
//! cries, so either cuts the other. The voice moves with the puppet ([`EnemyAudio::follow`]) and stops when the puppet dies or is taken away; the
//! death cry plays to its end.
//!
//! **The sounds of its animations** (T06-090): an animation's sound event that names the puppet's voice (a roar, a grunt, the
//! shot of a gun turret) comes from that same source: it cuts the cry before it, and the next cry cuts it
//! ([`EnemyAudio::spoke`]).
//!
//! **Labelled stand-ins**: at most [`MAX_VOICES`] voices cry at once, the rest are dropped (a script's line never is; the mixer chooses which are
//! heard, by loudness); a death cry stays where
//! the puppet died once its body is gone from the game. Footsteps, the sounds of animation events and the rest of the enemy audio are T06-016.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ss2_audio_api::{Audio, Priority, SoundId, Spatial, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_format_mat::{SchemeRef, SoundScheme};
use ss2_game::action_run::SoundRequest;
use ss2_game::combat_fx_data::{PuppetSoundOverrides, puppet_sound_overrides};
use ss2_game::entities::{Alignment, GameplayWorld};
use ss2_game::world_sounds::{DEATH_EVENT, WorldSound};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::SoundRng;
use crate::model_sounds::{Alternative, event_alternatives, event_silence, model_scheme, whole};
use crate::puppet_render::resolve_model_path;

/// The scheme events a `.cb` behaviour plays (`bacs_idSoundInScheme`), the death cry, the groan of who is knocked out and what
/// level scripts ask of the villagers; loaded ahead for the puppets of a level.
pub(crate) const SCHEME_EVENTS: [&str; 9] = [
    "Sight", "War", "Wound", "Taunt", "Death", "KnockOut", "Panic", "Call", "happy",
];
/// How many enemy voices may play at once: a bound, not a choice of who is heard (T06-069; it was 16, and in a big fight the
/// cries of the enemies beside the player were the ones dropped). **Chosen.**
pub(crate) const MAX_VOICES: usize = 64;
/// How fast a puppet's voice fades out when it starts a new one.
const CUT_FADE: Duration = Duration::from_millis(30);

/// What a scheme has for one event.
#[derive(Clone, Default)]
struct Resolved {
    /// Its alternatives, with their sounds asked of the bank.
    alternatives: Vec<(SoundId, Alternative)>,
    /// The weight of its empty slots: how often it says nothing.
    silent: u32,
}

/// What one puppet is saying.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Speaking {
    voice: VoiceId,
    /// Its death cry, which outlives it.
    dying: bool,
    /// It was seen alive since: a voice that comes over the network before its puppet does is not cut for that.
    met: bool,
}

/// The enemy sounds of the level being played.
pub(crate) struct EnemyAudio {
    /// The model's scheme by parameter file (lower case); `None` when the file has no model or the model no scheme.
    schemes: BTreeMap<String, Option<SchemeRef<SoundScheme>>>,
    /// The resolved alternatives by (parameter file, event).
    events: BTreeMap<(String, String), Resolved>,
    voices: Vec<VoiceId>,
    /// The voice each puppet is still saying (one source per puppet).
    speaking: BTreeMap<EntityId, Speaking>,
    /// Whether each puppet seen so far is evil (the global ranges differ).
    evil: BTreeMap<EntityId, bool>,
    /// The boss the level registered and the characters a script gave a health bar (`macMarkAsMiniBoss`): their cries rank
    /// [`Priority::HIGH`] (T06-091), refreshed by [`Self::mark_big`] every frame.
    big: BTreeSet<EntityId>,
    /// The sound ranges a parameter file sets, by file (lower case).
    ranges: BTreeMap<String, PuppetSoundOverrides>,
    rng: SoundRng,
    /// The roster serial `prepare` last saw (`GameplayWorld::roster_serial`), so a puppet that joins later is prepared too.
    roster: Option<u64>,
}

impl EnemyAudio {
    /// Another game in the same level (T02-049): what was read is kept, nobody speaks.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            schemes: self.schemes,
            events: self.events,
            ranges: self.ranges,
            ..Self::new()
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            schemes: BTreeMap::new(),
            events: BTreeMap::new(),
            voices: Vec::new(),
            speaking: BTreeMap::new(),
            evil: BTreeMap::new(),
            big: BTreeSet::new(),
            ranges: BTreeMap::new(),
            rng: SoundRng::new(0x000E_4E31_u32),
            roster: None,
        }
    }

    /// Note who is a boss or a big enemy now: the registered boss, and every living puppet a script marked as a mini-boss. Their cries
    /// are ranked [`Priority::HIGH`], so that the sound count option, which drops the lowest ranked sounds for good, does not take
    /// the cry of a boss behind footsteps (T06-091).
    pub(crate) fn mark_big(&mut self, gameplay: &GameplayWorld) {
        self.big.clear();
        self.big.extend(gameplay.boss().map(|(id, _)| id));
        self.big.extend(
            gameplay
                .alive_puppets()
                .filter(|p| p.script.mini_boss)
                .map(|p| p.entity),
        );
    }

    /// [`Self::prepare`] when the level's puppets changed since the last call (a spawner made one): a new kind of enemy is asked for ahead too.
    pub(crate) fn sync(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, gameplay: &GameplayWorld) {
        if self.roster != Some(gameplay.roster_serial()) {
            self.prepare(audio, vfs, gameplay);
        }
    }

    /// Ask the bank for the scheme sounds of every puppet the level has, so they are loaded by the time one speaks.
    pub(crate) fn prepare(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
    ) {
        self.roster = Some(gameplay.roster_serial());
        for p in gameplay.alive_puppets() {
            self.evil.insert(p.entity, p.alignment == Alignment::Evil);
        }
        let paths: Vec<String> = gameplay
            .alive_puppets()
            .filter(|p| p.brain.is_some())
            .filter_map(|p| p.model_params().map(str::to_owned))
            .collect();
        for path in paths {
            self.prepare_kind(audio, vfs, &path);
            ss2_platform::system_ui::answer_input();
        }
    }

    /// As [`Self::prepare`] for the one kind of puppet with the parameter file `params`.
    pub(crate) fn prepare_kind(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        for event in SCHEME_EVENTS {
            self.resolve(audio, vfs, params, event);
        }
        self.ranges_of(vfs, params);
    }

    /// The alternatives of `event` in the model scheme of the puppet with parameter file `params` (cached).
    fn resolve(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        params: &str,
        event: &str,
    ) -> &Resolved {
        let key = (params.to_ascii_lowercase(), event.to_owned());
        if !self.events.contains_key(&key) {
            let scheme = self
                .schemes
                .entry(key.0.clone())
                // T03-109: with its file and those of its bases, for an event nobody foresaw (a first dive) is looked for in play.
                .or_insert_with(|| Some(whole(vfs, scheme_of(vfs, params)?, 0)));
            let resolved = scheme
                .as_ref()
                .map_or_else(Resolved::default, |scheme| Resolved {
                    alternatives: event_alternatives(vfs, scheme, event)
                        .into_iter()
                        .map(|alt| (audio.resources().sound(&alt.path), alt))
                        .collect(),
                    silent: event_silence(vfs, scheme, event),
                });
            self.events.insert(key.clone(), resolved);
        }
        &self.events[&key]
    }

    /// One puppet said `request`: play one of the scheme event's alternatives at its place. Returns whether a voice started.
    pub(crate) fn say(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        request: &SoundRequest,
    ) -> bool {
        let Some(params) = request.params_path.as_deref() else {
            return false;
        };
        self.voices.retain(|v| audio.is_playing(*v));
        if self.voices.len() >= MAX_VOICES {
            return false;
        }
        let Resolved {
            alternatives,
            // The empty slots of the event say how often it is silent (a tank taunts 3 times in 10).
            silent,
        } = self.resolve(audio, vfs, params, &request.scheme_id).clone();
        let total: u32 = alternatives.iter().map(|(_, a)| a.weight).sum();
        let mut roll = self.rng.next_f32() * (total + silent) as f32;
        if roll >= total as f32 {
            return false;
        }
        let mut chosen = None;
        for (sound, alt) in &alternatives {
            chosen = Some((*sound, alt));
            if roll < alt.weight as f32 {
                break;
            }
            roll -= alt.weight as f32;
        }
        let Some((sound, alt)) = chosen else {
            return false;
        };
        // An unknown speaker (a puppet that spawned this frame) counts as evil: most are.
        let evil = self.evil.get(&request.entity).copied().unwrap_or(true);
        let range = voice_range(&self.ranges_of(vfs, params), evil);
        let started = self.speak(audio, request.entity, sound, alt, request.position, range);
        if let Some(now) = self.speaking.get_mut(&request.entity).filter(|_| started) {
            now.dying = request.scheme_id == DEATH_EVENT;
        }
        started
    }

    /// The lines scripts gave characters among `events` (`PlaySound`, T09-255), each from its character's one voice.
    pub(crate) fn lines(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        gameplay: &GameplayWorld,
        events: &[WorldSound],
    ) {
        for event in events {
            let WorldSound::Voice {
                entity,
                sound,
                position,
                volume,
                pitch,
                variation,
            } = event
            else {
                continue;
            };
            let puppet = gameplay.puppet(*entity);
            let own = puppet
                .and_then(|p| p.model_params())
                .map_or_else(PuppetSoundOverrides::default, |p| self.ranges_of(vfs, p));
            let evil = puppet.is_some_and(|p| p.alignment == Alignment::Evil);
            let line = Alternative {
                path: sound.clone(),
                weight: 1,
                volume: volume.clamp(0.0, 1.0),
                pitch: *pitch,
                variation: *variation,
                looped: false,
                front_blend: false,
            };
            let sound = audio.resources().sound(sound);
            self.speak(
                audio,
                *entity,
                sound,
                &line,
                *position,
                voice_range(&own, evil),
            );
        }
    }

    /// Move every voice to where its puppet is now, and stop those of the puppets that are dead or gone. `place` is
    /// [`GameplayWorld::puppet_voice_place`].
    pub(crate) fn follow(
        &mut self,
        audio: &mut dyn Audio,
        place: &dyn Fn(EntityId) -> Option<(Vec3, bool)>,
    ) {
        self.speaking.retain(|&entity, now| {
            if !audio.is_playing(now.voice) {
                return false;
            }
            let at = place(entity);
            let alive = at.is_some_and(|(_, alive)| alive);
            now.met |= alive;
            if !alive && now.met && !now.dying {
                audio.stop(now.voice, CUT_FADE);
                return false;
            }
            if let Some((position, _)) = at.filter(|(p, _)| p.is_finite()) {
                let update = VoiceUpdate {
                    position: Some(position),
                    ..VoiceUpdate::default()
                };
                if let Err(why) = audio.update_voice(now.voice, &update) {
                    tracing::debug!("a voice did not move: {why}");
                }
            }
            true
        });
    }

    /// The animation of `entity` started `voice` on the source of its cries (T06-090): what it was saying is cut, and the
    /// voice is moved, ended and cut as a cry is.
    pub(crate) fn spoke(&mut self, audio: &mut dyn Audio, entity: EntityId, voice: VoiceId) {
        let now = Speaking {
            voice,
            dying: false,
            met: false,
        };
        if let Some(old) = self.speaking.insert(entity, now) {
            audio.stop(old.voice, CUT_FADE);
        }
    }

    /// The sound ranges the parameter file `params` sets (cached).
    fn ranges_of(&mut self, vfs: &dyn Vfs, params: &str) -> PuppetSoundOverrides {
        *self
            .ranges
            .entry(params.to_ascii_lowercase())
            .or_insert_with(|| puppet_sound_overrides(vfs, params))
    }

    /// Play `alt` as `entity`'s voice at `position`, heard over `range` (hot spot, fall-off): the voice the puppet
    /// is still saying is cut first, as the original's single voice source replaces its playing sound.
    fn speak(
        &mut self,
        audio: &mut dyn Audio,
        entity: EntityId,
        sound: SoundId,
        alt: &Alternative,
        position: Vec3,
        range: (f32, f32),
    ) -> bool {
        let u = self.rng.next_f32();
        let priority = if self.big.contains(&entity) {
            Priority::HIGH
        } else {
            Priority::NORMAL
        };
        let mut params = alt.params(u).with_priority(priority);
        if position.is_finite() {
            params.spatial = Some(Spatial {
                position,
                velocity: Vec3::ZERO,
                min_distance: range.0,
                max_distance: range.1,
                front_blend: false,
            });
        }
        if entity != EntityId::NULL
            && let Some(old) = self.speaking.remove(&entity)
        {
            audio.stop(old.voice, CUT_FADE);
        }
        match audio.play(sound, &params) {
            Ok(voice) => {
                self.voices.push(voice);
                if entity != EntityId::NULL {
                    let now = Speaking {
                        voice,
                        dying: false,
                        met: false,
                    };
                    self.speaking.insert(entity, now);
                }
                true
            }
            Err(why) => {
                tracing::warn!("enemy sound not played: {why}");
                false
            }
        }
    }

    /// How many enemy voices are playing now.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.voices.iter().filter(|v| audio.is_playing(**v)).count()
    }
}

/// How far a puppet's voice is heard: its hot spot and fall-off in metres, from what its parameter file sets
/// and the global ranges of an evil puppet or any other (`SPuppetEffectParams`; the original's voice source is
/// initialised with them). Kept a valid span (`fall-off` beyond the hot spot, both above zero).
pub(crate) fn voice_range(overrides: &PuppetSoundOverrides, evil: bool) -> (f32, f32) {
    let range = overrides.ranges(evil).puppet;
    let hot_spot = range.hot_spot.max(0.1);
    (hot_spot, range.fall_off.max(hot_spot + 0.1))
}

/// The model sound scheme of the puppet with parameter file `params`.
pub(crate) fn scheme_of(vfs: &dyn Vfs, params: &str) -> Option<SchemeRef<SoundScheme>> {
    let params = VfsPath::new(params).ok()?;
    let model = VfsPath::new(&resolve_model_path(vfs, &params)?).ok()?;
    let bytes = vfs.read(&model).ok()?;
    match model_scheme(&bytes) {
        Ok(scheme) => Some(scheme),
        Err(why) => {
            tracing::warn!("enemy sound scheme of {model}: {why}");
            None
        }
    }
}

#[cfg(test)]
#[path = "enemy_sound_tests.rs"]
mod tests;
