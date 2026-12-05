//! The sounds of the weapons that no animation event names (T09-015g): the circular saw's engine
//! and cutting, whose six files the saw's own parameter file names, and what the touched surface
//! sounds like ([`ContactAudio`]: the material's sound scheme has the same event names as its
//! effects, and the saw's `ChainSaw` is placed at the contact with the saw range of the global
//! material sound ranges).
//!
//! **The rules** (read in the decompiled `CCircularSawWeaponEntity`: `SetEngineState`,
//! `SetCuttingState` and who calls them). The saw has two sound sources, one for the engine and
//! one for the cutting, and each plays one sound at a time. The engine plays its start as the saw
//! begins to come up, its loop once it is up and its stop as it begins to go down; it is silent
//! when the saw is gone. The cutting plays its start as the trigger is pressed, its loop from the
//! first cut on and its stop when the trigger is let go. Like the other sounds of the player's own
//! weapon they are not placed.
//!
//! What happened is told by the weapon machine's own events ([`InventoryEvent`]); nothing here is
//! part of the simulation.

use std::collections::BTreeMap;
use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, Spatial, VoiceId};
use ss2_core::math::Vec3;
use ss2_format_mat::PhysicalMaterial;
use ss2_game::circular_saw::{CIRCULAR_SAW, load_saw_params};
use ss2_game::combat_fx::Surface;
use ss2_game::combat_fx_data;
use ss2_game::weapon_contact::WeaponContact;
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::InventoryEvent;
use ss2_physics::query::PhysMaterialId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::{SoundRng, vary_pitch};
use crate::model_sounds::{Alternative, event_alternatives};

/// `msr_fSawHotSpot` and `msr_fSawFallOff` of the global parameters' material sound ranges
/// (`docs/re/helper-classes-params.md`): full volume to the first, silent past the second.
const CONTACT_RANGE: (f32, f32) = (1.0, 35.0);
/// The most contact sounds at once. **Chosen:** the original gives every contact its own effect
/// entity, up to twenty a second.
const CONTACT_VOICES: usize = 8;

/// How long a sound that is cut off by the next one on its source fades out.
const CUT: Duration = Duration::from_millis(15);

/// What one of the saw's two sources is asked to play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SawSound {
    /// Nothing.
    #[default]
    Silent,
    /// The start, once.
    Start,
    /// The loop.
    Loop,
    /// The stop, once.
    Stop,
}

/// What both sources are at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SawSoundState {
    pub engine: SawSound,
    pub cutting: SawSound,
}

impl SawSoundState {
    /// The state after `event` (module docs).
    pub(crate) fn after(mut self, event: &InventoryEvent) -> Self {
        match *event {
            InventoryEvent::SwitchBroughtUp { from, to } => {
                if to != CIRCULAR_SAW {
                    return Self::default();
                }
                // The very first weapon of a session is up at once; any other switch is followed
                // by the bring-up's own state change.
                if from.is_none() {
                    self.engine = SawSound::Loop;
                }
            }
            InventoryEvent::Weapon { weapon, event } if weapon == CIRCULAR_SAW => match event {
                WeaponEvent::StateChanged { from, to } => match to {
                    WeaponState::BringingUp => self.engine = SawSound::Start,
                    WeaponState::PuttingDown => {
                        self.engine = SawSound::Stop;
                        self.cutting = SawSound::Silent;
                    }
                    WeaponState::SpinFiring => {
                        if !matches!(self.cutting, SawSound::Start | SawSound::Loop) {
                            self.cutting = SawSound::Start;
                        }
                    }
                    // Spin-firing ends in idle only by letting the trigger go.
                    WeaponState::Idle if from == WeaponState::SpinFiring => {
                        self.cutting = SawSound::Stop;
                    }
                    _ => {}
                },
                WeaponEvent::BroughtUp => self.engine = SawSound::Loop,
                WeaponEvent::Fired { .. } => self.cutting = SawSound::Loop,
                WeaponEvent::PutDown => return Self::default(),
                WeaponEvent::Reloaded | WeaponEvent::FuseBurned => {}
            },
            InventoryEvent::Weapon { .. } => {}
        }
        self
    }
}

/// The six files, resolved in the bank: engine then cutting, each start, loop, stop.
type SawIds = [[Option<SoundId>; 3]; 2];

/// The saw's two sources.
#[derive(Default)]
pub(crate) struct SawAudio {
    state: SawSoundState,
    voices: [Option<VoiceId>; 2],
    /// `None` until read; `Some(None)` when the saw's file cannot be read.
    sounds: Option<Option<SawIds>>,
}

impl SawAudio {
    /// Read the saw's sounds and ask the bank for them, so they are there by the first press.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        if self.sounds.is_some() {
            return;
        }
        let ids = match load_saw_params(vfs, false) {
            Ok(params) => {
                let files = params.sounds;
                let mut ask =
                    |file: Option<String>| file.map(|path| audio.resources().sound(&path));
                Some([
                    [
                        ask(files.engine_start),
                        ask(files.engine_loop),
                        ask(files.engine_stop),
                    ],
                    [
                        ask(files.cutting_start),
                        ask(files.cutting_loop),
                        ask(files.cutting_stop),
                    ],
                ])
            }
            Err(why) => {
                tracing::warn!("no circular saw sounds: {why}");
                None
            }
        };
        self.sounds = Some(ids);
    }

    /// Something happened to the player's weapons: change what the sources play when the rules
    /// say so.
    pub(crate) fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        let next = self.state.after(event);
        if next == self.state {
            return;
        }
        self.prepare(audio, vfs);
        let changes = [
            (self.state.engine, next.engine),
            (self.state.cutting, next.cutting),
        ];
        self.state = next;
        for (source, (was, is)) in changes.into_iter().enumerate() {
            if was != is {
                self.play(audio, source, is);
            }
        }
    }

    fn play(&mut self, audio: &mut dyn Audio, source: usize, what: SawSound) {
        if let Some(old) = self.voices[source].take() {
            audio.stop(old, CUT);
        }
        let step = match what {
            SawSound::Silent => return,
            SawSound::Start => 0,
            SawSound::Loop => 1,
            SawSound::Stop => 2,
        };
        let Some(Some(ids)) = &self.sounds else {
            return;
        };
        let Some(sound) = ids[source][step] else {
            return;
        };
        let mut params = PlayParams::sfx().with_priority(Priority::HIGH);
        params.looped = what == SawSound::Loop;
        match audio.play(sound, &params) {
            Ok(voice) => self.voices[source] = Some(voice),
            Err(why) => tracing::warn!("circular saw sound not played: {why}"),
        }
    }

    /// What the sources are at, and which of them has a voice playing (engine, cutting).
    #[cfg(test)]
    pub(crate) fn status(&self, audio: &dyn Audio) -> (SawSoundState, [bool; 2]) {
        (
            self.state,
            self.voices.map(|v| v.is_some_and(|v| audio.is_playing(v))),
        )
    }
}

/// What one event of one material plays.
type Choices = Vec<(SoundId, Alternative)>;

/// The sounds of what the weapons touch in the level being played.
pub(crate) struct ContactAudio {
    /// The level's physical materials (`ss2_world::collision::physical_materials`).
    materials: Vec<String>,
    /// What each material (lower-case path) plays for an event.
    choices: BTreeMap<(String, &'static str), Choices>,
    /// Each puppet kind's own material.
    puppets: BTreeMap<String, Option<String>>,
    voices: [Option<VoiceId>; CONTACT_VOICES],
    next: usize,
    rng: SoundRng,
}

impl ContactAudio {
    /// For a level whose static materials are `materials`.
    pub(crate) fn new(materials: Vec<String>) -> Self {
        Self {
            materials,
            choices: BTreeMap::new(),
            puppets: BTreeMap::new(),
            voices: [None; CONTACT_VOICES],
            next: 0,
            rng: SoundRng::new(0x5A11_5A11),
        }
    }

    fn material_of(&mut self, vfs: &dyn Vfs, surface: &Surface) -> Option<String> {
        match surface {
            Surface::World(PhysMaterialId(id)) => usize::from(*id)
                .checked_sub(1)
                .and_then(|i| self.materials.get(i))
                .cloned(),
            Surface::Puppet(params) => self
                .puppets
                .entry(params.clone())
                .or_insert_with(|| {
                    combat_fx_data::puppet_effects(vfs, params)
                        .map_err(|e| tracing::warn!("no contact sound: {e}"))
                        .ok()
                        .and_then(|p| p.surface)
                })
                .clone(),
        }
    }

    fn choices(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        material: &str,
        event: &'static str,
    ) -> &Choices {
        self.choices
            .entry((material.to_ascii_lowercase(), event))
            .or_insert_with(|| {
                let read = VfsPath::new(material)
                    .and_then(|p| vfs.read(&p))
                    .and_then(|b| PhysicalMaterial::from_bytes(&b));
                match read {
                    Ok(m) => event_alternatives(vfs, &m.sound_scheme, event)
                        .into_iter()
                        .map(|a| (audio.resources().sound(&a.path), a))
                        .collect(),
                    Err(e) => {
                        tracing::warn!("no contact sound: {material}: {e}");
                        Vec::new()
                    }
                }
            })
    }

    /// Ask the bank for what the level's own materials play for `event`, so it is there by the
    /// first contact.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &'static str) {
        for material in self.materials.clone() {
            self.choices(audio, vfs, &material, event);
        }
    }

    /// Play what the material of `contact`'s surface has for its event, there (nothing when it
    /// has nothing).
    pub(crate) fn play(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, contact: &WeaponContact) {
        let Some(material) = self.material_of(vfs, &contact.impact.surface) else {
            return;
        };
        let roll = self.rng.next_f32();
        let u = self.rng.next_f32();
        let choices = self.choices(audio, vfs, &material, contact.event);
        let total: u32 = choices.iter().map(|(_, a)| a.weight).sum();
        let mut left = roll * total as f32;
        let Some((sound, chosen)) = choices.iter().find(|(_, a)| {
            left -= a.weight as f32;
            left < 0.0
        }) else {
            return;
        };
        let (sound, params) = (*sound, contact_params(chosen, contact.impact.point, u));
        let slot = self.next;
        self.next = (slot + 1) % CONTACT_VOICES;
        if let Some(old) = self.voices[slot].take() {
            audio.stop(old, CUT);
        }
        match audio.play(sound, &params) {
            Ok(voice) => self.voices[slot] = Some(voice),
            Err(why) => tracing::warn!("contact sound not played: {why}"),
        }
    }

    /// How many contact sounds are playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.voices
            .iter()
            .flatten()
            .filter(|v| audio.is_playing(**v))
            .count()
    }
}

fn contact_params(chosen: &Alternative, point: Vec3, u: f32) -> PlayParams {
    let mut params = PlayParams::sfx()
        .with_volume(chosen.volume)
        .with_pitch(vary_pitch(chosen.pitch, chosen.variation, u).clamp(0.1, 4.0))
        .with_priority(Priority::NORMAL);
    if point.is_finite() {
        params.spatial = Some(Spatial {
            position: point,
            velocity: Vec3::ZERO,
            min_distance: CONTACT_RANGE.0,
            max_distance: CONTACT_RANGE.1,
        });
    }
    params
}

#[cfg(test)]
#[path = "weapon_loops_tests.rs"]
mod tests;
