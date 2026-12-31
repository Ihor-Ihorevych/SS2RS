//! The minigun, the circular saw and the beam gun of the other players (T08-175).
//!
//! No animation names the sounds of these three ([`crate::minigun_sound`], [`crate::weapon_loops`]), so a shot told of
//! another player, which plays what his gun's "Fire" animation names, was silent for them. Here each other player has
//! the three sources of the own weapon, placed where he is, and they are told what the own weapon's machine would tell them:
//! his trigger is held (a host sees his keys; a guest hears of it five times a second), and which weapon he holds.
//!
//! Stand-in: a guest hears the end of a burst when the word of the trigger has stayed away for [`WORD_LASTS`].

use std::collections::BTreeMap;

use ss2_audio_api::Audio;
use ss2_core::math::Vec3;
use ss2_game::beam_gun::BEAM_GUN;
use ss2_game::circular_saw::CIRCULAR_SAW;
use ss2_game::coop::PlayerSlot;
use ss2_game::play::PlaySession;
use ss2_game::weapon_state::{WeaponEvent, WeaponState};
use ss2_game::weapon_switch::InventoryEvent;
use ss2_vfs::Vfs;

use crate::minigun_sound::{MINIGUN, MinigunAudio};
use crate::weapon_loops::{BeamAudio, SawAudio};

/// How long a guest takes a trigger for held after the last word of it, seconds (one comes every 0.2 s).
const WORD_LASTS: f32 = 0.35;
/// The same on a host, which looks at the keys in every frame.
const KEY_LASTS: f32 = 0.05;
/// How long the saw's engine starts before it runs, seconds. **Chosen:** near the time the saw takes to come up.
const SAW_STARTS: f32 = 0.5;

/// Whether a trigger held on `weapon` is one long sound, and not shots.
pub(crate) fn is_held(weapon: u16) -> bool {
    [MINIGUN, CIRCULAR_SAW, BEAM_GUN].contains(&weapon)
}

/// One other player's.
#[derive(Default)]
struct OtherGun {
    minigun: MinigunAudio,
    saw: SawAudio,
    beam: BeamAudio,
    /// The weapon in his hand.
    held: Option<u16>,
    /// Seconds since he took it.
    since_taken: f32,
    /// The trigger: seconds since it went down and since the last word of it, and whether the shots have begun.
    trigger: Option<(f32, f32, bool)>,
}

impl OtherGun {
    fn tell(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, event: &InventoryEvent) {
        self.minigun.observe(audio, vfs, event);
        self.saw.observe(audio, vfs, event);
        self.beam.observe(audio, vfs, event);
    }

    fn weapon(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16, event: WeaponEvent) {
        self.tell(audio, vfs, &InventoryEvent::Weapon { weapon, event });
    }

    /// He is at `place` with `held` in his hand, `dt` seconds later. The shots begin `spin_up` seconds after the trigger,
    /// and a trigger nobody spoke of for `lasts` seconds is up.
    fn frame(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        (place, held): (Vec3, Option<u16>),
        (spin_up, lasts): (f32, f32),
        dt: f32,
    ) {
        self.minigun.carried_to(audio, place);
        self.saw.carried_to(audio, place);
        self.beam.carried_to(audio, place);
        if held != self.held {
            self.trigger = None;
            let from = self.held;
            if let Some(old) = from.filter(|w| is_held(*w)) {
                self.weapon(audio, vfs, old, WeaponEvent::PutDown);
            }
            (self.held, self.since_taken) = (held, 0.0);
            if held == Some(CIRCULAR_SAW) {
                let up = WeaponEvent::StateChanged {
                    from: WeaponState::Idle,
                    to: WeaponState::BringingUp,
                };
                self.weapon(audio, vfs, CIRCULAR_SAW, up);
            }
        }
        let before = self.since_taken;
        self.since_taken += dt;
        if held == Some(CIRCULAR_SAW) && before < SAW_STARTS && self.since_taken >= SAW_STARTS {
            self.weapon(audio, vfs, CIRCULAR_SAW, WeaponEvent::BroughtUp);
        }
        let (Some(weapon), Some((down, word, shoots))) = (held, self.trigger) else {
            return;
        };
        // As it was before this frame, however long that is.
        let up = word > lasts;
        let (down, word) = (down + dt, word + dt);
        if up {
            self.trigger = None;
            let up = WeaponEvent::StateChanged {
                from: WeaponState::SpinFiring,
                to: WeaponState::Idle,
            };
            self.weapon(audio, vfs, weapon, up);
            if shoots {
                let off = WeaponEvent::BeamStopped { released: true };
                self.weapon(audio, vfs, weapon, off);
            }
            return;
        }
        let begins = !shoots && down >= spin_up;
        self.trigger = Some((down, word, shoots || begins));
        if begins {
            self.weapon(audio, vfs, weapon, WeaponEvent::BeamStarted);
            let shot = WeaponEvent::Fired {
                count: 1,
                fire_power: 1.0,
            };
            self.weapon(audio, vfs, weapon, shot);
        }
    }

    /// His trigger is down on `weapon`.
    fn trigger(&mut self, audio: &mut dyn Audio, vfs: &dyn Vfs, weapon: u16) {
        if self.held != Some(weapon) {
            return;
        }
        if let Some((_, word, _)) = &mut self.trigger {
            *word = 0.0;
            return;
        }
        self.trigger = Some((0.0, 0.0, false));
        let down = WeaponEvent::StateChanged {
            from: WeaponState::Idle,
            to: WeaponState::SpinFiring,
        };
        self.weapon(audio, vfs, weapon, down);
    }
}

/// Those of all the other players.
#[derive(Default)]
pub(crate) struct OtherGuns(BTreeMap<PlayerSlot, OtherGun>);

impl OtherGuns {
    /// The trigger of the player in `slot` is down on `weapon`.
    pub(crate) fn trigger(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        slot: PlayerSlot,
        weapon: u16,
    ) {
        if is_held(weapon)
            && let Some(gun) = self.0.get_mut(&slot)
        {
            gun.trigger(audio, vfs, weapon);
        }
    }

    /// A frame of `dt` seconds; `spin_up` is how long a weapon's trigger is down before its first shot.
    pub(crate) fn frame(
        &mut self,
        audio: &mut dyn Audio,
        vfs: &dyn Vfs,
        session: &PlaySession,
        spin_up: &mut dyn FnMut(u16) -> f32,
        dt: f32,
    ) {
        let local = session.local_player();
        let lasts = if session.is_replica() {
            WORD_LASTS
        } else {
            KEY_LASTS
        };
        let mut others = session.seated();
        others.retain(|slot| *slot != local);
        for slot in &others {
            let Some(info) = session.player_info(*slot) else {
                continue;
            };
            let gun = self.0.entry(*slot).or_default();
            let held = (info.held_weapon).filter(|w| info.alive && is_held(*w));
            let wait = held.map_or(0.0, &mut *spin_up);
            let place = info.feet + Vec3::Y * 1.6;
            gun.frame(audio, vfs, (place, held), (wait, lasts), dt);
        }
        self.0.retain(|slot, gun| {
            let here = others.contains(slot);
            if !here {
                gun.frame(audio, vfs, (Vec3::ZERO, None), (0.0, 0.0), 0.0);
            }
            here
        });
    }
}

#[cfg(test)]
#[path = "other_guns_tests.rs"]
mod tests;
