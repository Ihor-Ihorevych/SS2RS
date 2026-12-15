//! The sounds an enemy's behaviour makes (roadmap T09-079): a `.cb` `CBAPlaySound` action names an event of the puppet's **model sound
//! scheme** (`Sight`, `War`, `Wound`, `Taunt`), and the app plays one of that event's weighted alternatives at the puppet.
//!
//! The game queues a [`SoundRequest`] (`ss2_game::entities::GameplayWorld::drain_sound_requests`) with the puppet's place and its parameter file;
//! [`EnemyAudio::say`] resolves the file's model, looks the event up in the model's scheme (`crate::model_sounds`, the same lookup the player's
//! weapons use, base schemes followed), picks an alternative by weight and plays it with the alternative's volume and pitch, the pitch randomly
//! varied. The scheme sound takes nothing from the action itself (`ss2_game::action_run`: the explicit-sound branch is null in all 47 stored actions).
//!
//! **Labelled stand-ins**: the voice is placed with a hot spot and fall-off of [`HOT_SPOT`] and [`FALL_OFF`] metres (the scheme's own fall-off is
//! not read; the mixer's curve is linear, T06-003), and at most [`MAX_VOICES`] enemy voices play at once, the rest are dropped. Footsteps, the
//! sounds of animation events and the rest of the enemy audio are T06-016.

use std::collections::BTreeMap;

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, Spatial, VoiceId};
use ss2_core::math::Vec3;
use ss2_format_mat::{SchemeRef, SoundScheme};
use ss2_game::action_run::SoundRequest;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::{SoundRng, vary_pitch};
use crate::model_sounds::{Alternative, event_alternatives, event_silence, model_scheme};
use crate::puppet_render::resolve_model_path;

/// The scheme events a `.cb` behaviour plays (`bacs_idSoundInScheme`), the death cry and the panic a level script asks of
/// the villagers; loaded ahead for the puppets of a level.
pub(crate) const SCHEME_EVENTS: [&str; 6] = ["Sight", "War", "Wound", "Taunt", "Death", "Panic"];
/// Full volume within this distance of the puppet, metres.
pub(crate) const HOT_SPOT: f32 = 10.0;
/// Silent beyond this distance, metres.
pub(crate) const FALL_OFF: f32 = 120.0;
/// How many enemy voices may play at once.
pub(crate) const MAX_VOICES: usize = 16;

/// A scheme's alternatives for one event, with their sounds asked of the bank.
type Resolved = Vec<(SoundId, Alternative)>;

/// The enemy sounds of the level being played.
pub(crate) struct EnemyAudio {
    /// The model's scheme by parameter file (lower case); `None` when the file has no model or the model no scheme.
    schemes: BTreeMap<String, Option<SchemeRef<SoundScheme>>>,
    /// The resolved alternatives by (parameter file, event).
    events: BTreeMap<(String, String), Resolved>,
    voices: Vec<VoiceId>,
    rng: SoundRng,
    /// The roster serial `prepare` last saw (`GameplayWorld::roster_serial`), so a puppet that joins later is prepared too.
    roster: Option<u64>,
}

impl EnemyAudio {
    pub(crate) fn new() -> Self {
        Self {
            schemes: BTreeMap::new(),
            events: BTreeMap::new(),
            voices: Vec::new(),
            rng: SoundRng::new(0x000E_4E31_u32),
            roster: None,
        }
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
        let paths: Vec<String> = gameplay
            .alive_puppets()
            .filter(|p| p.brain.is_some())
            .filter_map(|p| p.params_path.clone())
            .collect();
        for path in paths {
            self.prepare_kind(audio, vfs, &path);
        }
    }

    /// As [`Self::prepare`] for the one kind of puppet with the parameter file `params`.
    pub(crate) fn prepare_kind(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, params: &str) {
        for event in SCHEME_EVENTS {
            self.resolve(audio, vfs, params, event);
        }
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
                .or_insert_with(|| scheme_of(vfs, params));
            let resolved = scheme.as_ref().map_or_else(Vec::new, |scheme| {
                event_alternatives(vfs, scheme, event)
                    .into_iter()
                    .map(|alt| (audio.resources().sound(&alt.path), alt))
                    .collect()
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
        let alternatives = self.resolve(audio, vfs, params, &request.scheme_id).clone();
        let total: u32 = alternatives.iter().map(|(_, a)| a.weight).sum();
        // The empty slots of the event say how often it is silent (a tank taunts 3 times in 10).
        let silent = self
            .schemes
            .get(&params.to_ascii_lowercase())
            .and_then(Option::as_ref)
            .map_or(0, |scheme| event_silence(vfs, scheme, &request.scheme_id));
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
        let (volume, base_pitch, variation) = (alt.volume, alt.pitch, alt.variation);
        let u = self.rng.next_f32();
        let mut params = PlayParams::sfx()
            .with_volume(volume)
            .with_pitch(vary_pitch(base_pitch, variation, u).clamp(0.1, 4.0))
            .with_priority(Priority::NORMAL);
        if request.position.is_finite() {
            params.spatial = Some(Spatial {
                position: request.position,
                velocity: Vec3::ZERO,
                min_distance: HOT_SPOT,
                max_distance: FALL_OFF,
            });
        }
        match audio.play(sound, &params) {
            Ok(voice) => {
                self.voices.push(voice);
                true
            }
            Err(why) => {
                tracing::warn!(event = %request.scheme_id, "enemy sound not played: {why}");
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
