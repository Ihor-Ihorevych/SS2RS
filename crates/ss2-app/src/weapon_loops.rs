//! The sounds of the weapons that no animation event names (T09-015g): the circular saw's engine
//! and cutting, whose six files the saw's own parameter file names.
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

use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, VoiceId};
use ss2_game::circular_saw::{CIRCULAR_SAW, load_saw_params};
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::InventoryEvent;
use ss2_vfs::Vfs;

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

#[cfg(test)]
#[path = "weapon_loops_tests.rs"]
mod tests;
