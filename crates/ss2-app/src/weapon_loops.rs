//! The sounds of the weapons that no animation event names (T09-015g, T09-015h): the circular
//! saw's engine and cutting, whose six files the saw's own parameter file names; the beam gun's
//! start, loop and stop, three events of its view model's sound scheme that its file and the code
//! name ([`BeamAudio`]); the sound of a weapon being charged ([`ChargeAudio`]); and what the touched surface sounds like ([`ContactAudio`]: the
//! material's sound scheme has the same event names as its effects, and `ChainSaw` and `BeamHit`
//! are placed at the contact with the saw range of the global material sound ranges).
//!
//! **The beam's rules** (`CBeamGunWeaponEntity`'s `FireStart`, `FireStop` and `OnStep`): as the
//! beam comes on the start sound plays and the loop starts on a source of its own in the same
//! step (the original computes the start sound's length for the loop but only tests that the time
//! is set; read in the machine code); letting the trigger go stops the loop and plays the stop
//! sound; putting the gun away stops the loop without it.
//!
//! **The charge's rules** (the weapon entity's change of state): as a charge begins the
//! `Charging` event of the view model's sound scheme plays once on a source of its own, and it is
//! stopped as soon as the weapon is no longer charging (the shot, or the weapon put away). The
//! zap gun's file is as long as its charge and the wait before it fires by itself.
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

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, Spatial, VoiceId, VoiceUpdate};
use ss2_core::math::Vec3;
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_mat::{PhysicalMaterial, SchemeRef, SoundScheme};
use ss2_game::beam_gun::{BEAM_GUN, load_beam_params};
use ss2_game::circular_saw::{CIRCULAR_SAW, load_saw_params};
use ss2_game::combat_fx::Surface;
use ss2_game::combat_fx_data;
use ss2_game::weapon_contact::WeaponContact;
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::InventoryEvent;
use ss2_physics::query::PhysMaterialId;
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::SoundRng;
use crate::model_sounds::{Alternative, event_alternatives, model_scheme};
use crate::world_sound::Voices;

/// `msr_fSawHotSpot` and `msr_fSawFallOff` of the global parameters' material sound ranges
/// (`docs/re/helper-classes-params.md`): full volume to the first, silent past the second.
const CONTACT_RANGE: (f32, f32) = (1.0, 35.0);
/// The most contact sounds at once. **Chosen:** the original gives every contact its own effect
/// entity, up to twenty a second. The mixer chooses which of them are heard, by loudness (T06-069; it was 8, taken in turn:
/// the steps of a horde far away cut those of the enemy beside the player).
const CONTACT_VOICES: usize = 32;

/// How long a sound that is cut off by the next one on its source fades out.
const CUT: Duration = Duration::from_millis(15);

/// The voices of another player's weapon go where he is (T08-175).
pub(crate) fn carry_voices(audio: &mut dyn Audio, voices: &[Option<VoiceId>], place: Vec3) {
    let update = VoiceUpdate {
        position: Some(place),
        ..VoiceUpdate::default()
    };
    for voice in voices.iter().flatten() {
        // One that has ended, or that the mixer dropped, is no error worth a line.
        let _ = audio.update_voice(*voice, &update);
    }
}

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
                WeaponEvent::Reloaded
                | WeaponEvent::FuseBurned
                | WeaponEvent::BeamStarted
                | WeaponEvent::BeamStopped { .. } => {}
            },
            InventoryEvent::Weapon { .. } | InventoryEvent::Left { .. } => {}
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
    /// Its holder lies dead: the engine is not heard (T06-092).
    dead: bool,
    /// T08-175: where the player who holds it is; `None` for the own one, which is not placed.
    place: Option<Vec3>,
    /// `None` until read; `Some(None)` when the saw's file cannot be read.
    sounds: Option<Option<SawIds>>,
}

impl SawAudio {
    /// Another game in the same level (T02-049): what was read is kept, the saw is not up.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            sounds: self.sounds,
            ..Self::default()
        }
    }

    /// It is another player's, who is at `place` now (T08-175).
    pub(crate) fn carried_to(&mut self, audio: &mut dyn Audio, place: Vec3) {
        self.place = Some(place);
        carry_voices(audio, &self.voices, place);
    }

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

    /// Stop the cutting a held trigger keeps; the engine of the saw in hand idles on.
    pub(crate) fn hush(&mut self, audio: &mut dyn Audio) {
        if self.state.cutting != SawSound::Silent {
            self.state.cutting = SawSound::Silent;
            self.play(audio, 1, SawSound::Silent);
        }
    }

    /// The engine stops with its holder's life, and runs again if he gets up with the same saw (T06-092).
    pub(crate) fn holder_lives(&mut self, audio: &mut dyn Audio, lives: bool) {
        if !lives {
            self.hush(audio);
            if let Some(voice) = self.voices[0].take() {
                audio.stop(voice, CUT);
            }
        } else if self.dead && self.state.engine == SawSound::Loop && self.voices[0].is_none() {
            self.play(audio, 0, SawSound::Loop);
        }
        self.dead = !lives;
    }

    /// The weapons are replaced with no events (a new boot): the engine stops too.
    pub(crate) fn forget(&mut self, audio: &mut dyn Audio) {
        self.hush(audio);
        if self.state.engine != SawSound::Silent {
            self.state.engine = SawSound::Silent;
            self.play(audio, 0, SawSound::Silent);
        }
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
        params.spatial = self.place.map(Spatial::at);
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

/// The beam gun's three events: start, loop, stop.
type BeamChoices = [Vec<(SoundId, Alternative)>; 3];

/// The beam gun's two sources: its loop's own, and the one the start and the stop play on.
pub(crate) struct BeamAudio {
    /// `None` until read.
    sounds: Option<BeamChoices>,
    once: Option<VoiceId>,
    looped: Option<VoiceId>,
    /// T08-175: where the player who holds it is; `None` for the own one, which is not placed.
    place: Option<Vec3>,
    rng: SoundRng,
}

impl Default for BeamAudio {
    fn default() -> Self {
        Self {
            sounds: None,
            once: None,
            looped: None,
            place: None,
            rng: SoundRng::new(0xBEA4_0015),
        }
    }
}

/// The sound scheme of weapon `index`'s view model.
fn view_model_scheme(vfs: &dyn Vfs, index: u16) -> Result<SchemeRef<SoundScheme>, String> {
    let (path, _) = weapon_paths(index).ok_or("no parameter files")?;
    let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
    let params = EntityParams::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let model = nth_member(&params.root, "SBaseWeaponParams", 0)
        .and_then(ParamValue::as_file)
        .ok_or("no first-person model")?;
    let model = VfsPath::new(model).map_err(|e| e.to_string())?;
    let bytes = vfs.read(&model).map_err(|e| format!("{model}: {e}"))?;
    model_scheme(&bytes).map_err(|e| format!("{model}: {e}"))
}

/// The alternatives of the beam gun's start, loop and stop events in its view model's scheme.
fn beam_choices(audio: &mut dyn Audio, vfs: &dyn Vfs) -> Result<BeamChoices, String> {
    let beam = load_beam_params(vfs, false)?;
    let scheme = view_model_scheme(vfs, BEAM_GUN)?;
    Ok(
        [beam.start_event, beam.loop_event, beam.stop_event].map(|event| {
            event_alternatives(vfs, &scheme, &event)
                .into_iter()
                .map(|a| (audio.resources().sound(&a.path), a))
                .collect()
        }),
    )
}

impl BeamAudio {
    /// Another game in the same level (T02-049): what was read is kept, the beam is off.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            sounds: self.sounds,
            ..Self::default()
        }
    }

    /// It is another player's, who is at `place` now (T08-175).
    pub(crate) fn carried_to(&mut self, audio: &mut dyn Audio, place: Vec3) {
        self.place = Some(place);
        carry_voices(audio, &[self.once, self.looped], place);
    }

    /// Read the gun's sounds and ask the bank for them.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        if self.sounds.is_none() {
            self.sounds = Some(beam_choices(audio, vfs).unwrap_or_else(|why| {
                tracing::warn!("no beam gun sounds: {why}");
                BeamChoices::default()
            }));
        }
    }

    /// Something happened to the player's weapons (module docs).
    pub(crate) fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        match *event {
            InventoryEvent::Weapon {
                weapon: BEAM_GUN,
                event: WeaponEvent::BeamStarted,
            } => {
                self.prepare(audio, vfs);
                self.play(audio, 0);
                self.play(audio, 1);
            }
            InventoryEvent::Weapon {
                weapon: BEAM_GUN,
                event: WeaponEvent::BeamStopped { released },
            } => {
                self.silence_loop(audio);
                if released {
                    self.play(audio, 2);
                }
            }
            InventoryEvent::Weapon {
                weapon: BEAM_GUN,
                event: WeaponEvent::PutDown,
            } => self.silence_loop(audio),
            InventoryEvent::SwitchBroughtUp { to, .. } if to != BEAM_GUN => {
                self.silence_loop(audio);
            }
            _ => {}
        }
    }

    pub(crate) fn silence_loop(&mut self, audio: &mut dyn Audio) {
        if let Some(old) = self.looped.take() {
            audio.stop(old, CUT);
        }
    }

    /// Play event `which` (0 start, 1 loop, 2 stop) on its source.
    fn play(&mut self, audio: &mut dyn Audio, which: usize) {
        let roll = self.rng.next_f32();
        let u = self.rng.next_f32();
        let Some(sounds) = &self.sounds else { return };
        let Some((sound, chosen)) = pick(&sounds[which], roll) else {
            return;
        };
        let mut params = chosen.params(u).with_priority(Priority::HIGH);
        params.looped = which == 1;
        params.spatial = self.place.map(Spatial::at);
        let sound = *sound;
        let source = if which == 1 {
            &mut self.looped
        } else {
            &mut self.once
        };
        if let Some(old) = source.take() {
            audio.stop(old, CUT);
        }
        match audio.play(sound, &params) {
            Ok(voice) => *source = Some(voice),
            Err(why) => tracing::warn!("beam gun sound not played: {why}"),
        }
    }

    /// Which sources have a voice playing: the start or stop one, the loop.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> [bool; 2] {
        [self.once, self.looped].map(|v| v.is_some_and(|v| audio.is_playing(v)))
    }
}

/// The weapons that charge: the zap gun, the grenade launcher and the cannon.
const CHARGING_WEAPONS: [u16; 3] = [1, 7, 10];

/// The charge's source.
pub(crate) struct ChargeAudio {
    /// What each weapon asked of so far plays as it charges.
    sounds: BTreeMap<u16, Choices>,
    voice: Option<VoiceId>,
    rng: SoundRng,
}

impl Default for ChargeAudio {
    fn default() -> Self {
        Self {
            sounds: BTreeMap::new(),
            voice: None,
            rng: SoundRng::new(0xC4A6_0187),
        }
    }
}

impl ChargeAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing charges.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            sounds: self.sounds,
            ..Self::default()
        }
    }

    /// Ask the bank for the charge sounds, so they are there by the first press.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        for weapon in CHARGING_WEAPONS {
            self.choices(audio, vfs, weapon);
        }
    }

    fn choices(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16) -> &Choices {
        self.sounds
            .entry(weapon)
            .or_insert_with(|| match view_model_scheme(vfs, weapon) {
                Ok(scheme) => event_alternatives(vfs, &scheme, "Charging")
                    .into_iter()
                    .map(|a| (audio.resources().sound(&a.path), a))
                    .collect(),
                Err(why) => {
                    tracing::warn!(weapon, "no charge sound: {why}");
                    Vec::new()
                }
            })
    }

    /// Something happened to the player's weapons (module docs).
    pub(crate) fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        match *event {
            InventoryEvent::Weapon {
                weapon,
                event: WeaponEvent::StateChanged { from, to },
            } => {
                if from == WeaponState::Charging {
                    self.silence(audio);
                }
                if to == WeaponState::Charging {
                    self.play(audio, vfs, weapon);
                }
            }
            InventoryEvent::SwitchBroughtUp { .. } => self.silence(audio),
            InventoryEvent::Weapon { .. } | InventoryEvent::Left { .. } => {}
        }
    }

    pub(crate) fn silence(&mut self, audio: &mut dyn Audio) {
        if let Some(old) = self.voice.take() {
            audio.stop(old, CUT);
        }
    }

    fn play(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16) {
        self.silence(audio);
        let roll = self.rng.next_f32();
        let u = self.rng.next_f32();
        let Some((sound, chosen)) = pick(self.choices(audio, vfs, weapon), roll) else {
            return;
        };
        let (sound, params) = (*sound, chosen.params(u).with_priority(Priority::HIGH));
        match audio.play(sound, &params) {
            Ok(voice) => self.voice = Some(voice),
            Err(why) => tracing::warn!("charge sound not played: {why}"),
        }
    }

    /// Whether the source has a voice playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> bool {
        self.voice.is_some_and(|v| audio.is_playing(v))
    }
}

/// One of `choices` by weight, `roll` (0 to 1) choosing.
pub(crate) fn pick(
    choices: &[(SoundId, Alternative)],
    roll: f32,
) -> Option<&(SoundId, Alternative)> {
    let total: u32 = choices.iter().map(|(_, a)| a.weight).sum();
    let mut left = roll * total as f32;
    choices.iter().find(|(_, a)| {
        left -= a.weight as f32;
        left < 0.0
    })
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
    /// The material of each prop, door or mover-part model, by lower-case path (T07-009).
    models: BTreeMap<String, Option<String>>,
    /// Hot spot and fall-off of what is played, metres.
    range: (f32, f32),
    voices: Voices,
    rng: SoundRng,
}

impl ContactAudio {
    /// Another game in the same level (T02-049): what was read is kept, nothing touches anything.
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            choices: self.choices,
            puppets: self.puppets,
            models: self.models,
            ..Self::with_range(self.materials, self.range)
        }
    }

    /// For a level whose static materials are `materials`.
    pub(crate) fn new(materials: Vec<String>) -> Self {
        Self::with_range(materials, CONTACT_RANGE)
    }

    /// As [`Self::new`], heard within `range` (hot spot, fall-off).
    pub(crate) fn with_range(materials: Vec<String>, range: (f32, f32)) -> Self {
        Self {
            range,
            materials,
            choices: BTreeMap::new(),
            puppets: BTreeMap::new(),
            models: BTreeMap::new(),
            voices: Voices::new(CONTACT_VOICES),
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
            Surface::Model(model) => self
                .models
                .entry(model.to_ascii_lowercase())
                .or_insert_with(|| combat_fx_data::model_surface(vfs, model))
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

    /// The same for the material of the puppets of the parameter file `params` (T03-099).
    pub(crate) fn prepare_puppet(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        params: &str,
        events: &[&'static str],
    ) {
        if let Some(material) = self.material_of(vfs, &Surface::Puppet(params.to_owned())) {
            for event in events {
                self.choices(audio, vfs, &material, event);
            }
        }
    }

    /// The same for `material`, which the model at `model` is of: a prop's, a door's or a mover's part (T03-109).
    pub(crate) fn prepare_model(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        (model, material): (&str, Option<&str>),
        events: &[&'static str],
    ) {
        let material = material.map(str::to_owned);
        self.models
            .insert(model.to_ascii_lowercase(), material.clone());
        for event in events {
            if let Some(material) = &material {
                self.choices(audio, vfs, material, event);
            }
        }
    }

    /// The same for `material`, which the level need not have: the shallow water's.
    pub(crate) fn prepare_material(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        material: &str,
        event: &'static str,
    ) {
        self.choices(audio, vfs, material, event);
    }

    /// Play what the material of `contact`'s surface has for its event, there (nothing when it
    /// has nothing).
    pub(crate) fn play(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, contact: &WeaponContact) {
        self.play_within(audio, vfs, contact, self.range);
    }

    /// [`Self::play`], heard within `range` (hot spot, fall-off) instead.
    pub(crate) fn play_within(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        contact: &WeaponContact,
        range: (f32, f32),
    ) {
        let Some(material) = self.material_of(vfs, &contact.impact.surface) else {
            return;
        };
        self.play_material(
            audio,
            vfs,
            &material,
            contact.event,
            contact.impact.point,
            range,
        );
    }

    /// Play what `surface` has for `event` at `point`, `gain` times as loud (T09-299: a prop's
    /// landing).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play_at_volume(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        surface: &Surface,
        event: &'static str,
        point: Vec3,
        range: (f32, f32),
        gain: f32,
    ) {
        if let Some(material) = self.material_of(vfs, surface) {
            self.play_gained(audio, vfs, &material, event, point, range, gain);
        }
    }

    /// Play what the material file `material` has for `event` at `point`, heard within `range`
    /// (T07-018: a wading step plays the world's shallow water).
    pub(crate) fn play_material(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        material: &str,
        event: &'static str,
        point: Vec3,
        range: (f32, f32),
    ) {
        self.play_gained(audio, vfs, material, event, point, range, 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn play_gained(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        material: &str,
        event: &'static str,
        point: Vec3,
        range: (f32, f32),
        gain: f32,
    ) {
        let roll = self.rng.next_f32();
        let u = self.rng.next_f32();
        let choices = self.choices(audio, vfs, material, event);
        let Some((sound, chosen)) = pick(choices, roll) else {
            return;
        };
        let sound = *sound;
        let chosen = chosen.clone();
        let mut params = contact_params(&chosen, point, range, u);
        params.volume *= gain;
        self.voices.play(audio, sound, &params);
    }

    /// How many contact sounds are playing.
    #[cfg(test)]
    pub(crate) fn playing(&self, audio: &dyn Audio) -> usize {
        self.voices.playing(audio)
    }
}

fn contact_params(chosen: &Alternative, point: Vec3, range: (f32, f32), u: f32) -> PlayParams {
    let mut params = chosen.params(u).with_priority(Priority::NORMAL);
    if point.is_finite() {
        params.spatial = Some(Spatial {
            position: point,
            velocity: Vec3::ZERO,
            min_distance: range.0,
            max_distance: range.1,
            front_blend: false,
        });
    }
    params
}

#[cfg(test)]
#[path = "weapon_loops_tests.rs"]
mod tests;
