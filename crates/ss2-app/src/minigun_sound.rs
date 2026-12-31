//! The minigun's sounds, which its parameter file names and no animation does (roadmap T06-030),
//! by the rules of the original's `SetSpinType`, `SetFireType` and `PlayClickSound`
//! (`docs/re/weapon-timing.md`, rule 6): the barrel's source plays the spin-up as the trigger is
//! pressed, the spin loop from the first bullet and the spin-down on release; the muzzle's source
//! loops the fire sound while bullets leave; the trigger clicks on press and on release. Not
//! placed, like the other sounds of the player's own weapon.
//!
//! The original's muzzle source also has a looped dry-fire click that nothing was found to ask for,
//! and an empty minigun is switched away from at once: it is not played.
//!
//! Presentation only: it follows the weapon machine's events.

use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, Priority, SoundId, Spatial, VoiceId};
use ss2_core::math::Vec3;
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::InventoryEvent;
use ss2_vfs::Vfs;

use crate::weapon_loops::carry_voices;

pub(crate) const MINIGUN: u16 = 5;
const CUT: Duration = Duration::from_millis(15);

/// The five files, in the order of the parameter file's members 1 to 5.
const FIRE: usize = 0;
const CLICK: usize = 1;
const SPIN: usize = 2;
const SPIN_UP: usize = 3;
const SPIN_DOWN: usize = 4;

/// The three sources.
const BARREL: usize = 0;
const MUZZLE: usize = 1;
const TRIGGER: usize = 2;

/// The minigun's sound sources.
#[derive(Default)]
pub(crate) struct MinigunAudio {
    /// The trigger is held.
    firing: bool,
    /// The loops run: a bullet has left since the trigger was pressed.
    looping: bool,
    voices: [Option<VoiceId>; 3],
    /// T08-175: where the player who holds it is; `None` for the own one, which is not placed.
    place: Option<Vec3>,
    /// `None` until read.
    sounds: Option<[Option<SoundId>; 5]>,
}

impl MinigunAudio {
    /// Another game in the same level (T02-049): what was read is kept, the barrels stand.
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

    /// Read the minigun's sounds and ask the bank for them.
    pub(crate) fn prepare(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs) {
        if self.sounds.is_some() {
            return;
        }
        let params = weapon_paths(MINIGUN)
            .ok_or_else(|| "no parameter file".to_owned())
            .and_then(|(path, _)| {
                let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
                EntityParams::from_bytes(&bytes).map_err(|e| e.to_string())
            });
        let ids = match params {
            Ok(params) => std::array::from_fn(|i| {
                nth_member(&params.root, "SMiniGunWeaponParams", i + 1)
                    .and_then(ParamValue::as_file)
                    .map(|path| audio.resources().sound(path))
            }),
            Err(why) => {
                tracing::warn!("no minigun sounds: {why}");
                [None; 5]
            }
        };
        self.sounds = Some(ids);
    }

    /// Something happened to the player's weapons.
    pub(crate) fn observe(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        match *event {
            InventoryEvent::SwitchBroughtUp { to, .. } if to != MINIGUN => self.silence(audio),
            InventoryEvent::Weapon {
                weapon: MINIGUN,
                event,
            } => match event {
                WeaponEvent::StateChanged {
                    to: WeaponState::SpinFiring,
                    ..
                } => {
                    if !self.firing {
                        self.firing = true;
                        self.prepare(audio, vfs);
                        self.play(audio, BARREL, SPIN_UP, false);
                        self.play(audio, TRIGGER, CLICK, false);
                    }
                }
                WeaponEvent::Fired { .. } => {
                    if self.firing && !self.looping {
                        self.looping = true;
                        self.play(audio, BARREL, SPIN, true);
                        self.play(audio, MUZZLE, FIRE, true);
                    }
                }
                WeaponEvent::StateChanged {
                    to: WeaponState::PuttingDown,
                    ..
                }
                | WeaponEvent::PutDown => self.silence(audio),
                WeaponEvent::StateChanged {
                    from: WeaponState::SpinFiring,
                    ..
                } => {
                    (self.firing, self.looping) = (false, false);
                    self.stop(audio, MUZZLE);
                    self.play(audio, BARREL, SPIN_DOWN, false);
                    self.play(audio, TRIGGER, CLICK, false);
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub(crate) fn silence(&mut self, audio: &mut dyn Audio) {
        (self.firing, self.looping) = (false, false);
        for source in [BARREL, MUZZLE, TRIGGER] {
            self.stop(audio, source);
        }
    }

    fn stop(&mut self, audio: &mut dyn Audio, source: usize) {
        if let Some(old) = self.voices[source].take() {
            audio.stop(old, CUT);
        }
    }

    fn play(&mut self, audio: &mut dyn Audio, source: usize, what: usize, looped: bool) {
        self.stop(audio, source);
        let Some(sound) = self.sounds.and_then(|s| s[what]) else {
            return;
        };
        let mut params = PlayParams::sfx().with_priority(Priority::CRITICAL);
        params.looped = looped;
        params.spatial = self.place.map(Spatial::at);
        match audio.play(sound, &params) {
            Ok(voice) => self.voices[source] = Some(voice),
            Err(why) => tracing::warn!("minigun sound not played: {why}"),
        }
    }
}

#[cfg(test)]
#[path = "minigun_sound_tests.rs"]
mod tests;
