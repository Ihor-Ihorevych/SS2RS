//! The weapons of the other players of a hosted session (T08-041).
//!
//! The session keeps only the last [`NetInput`] of a seat; the weapon data cache and the VFS that a
//! [`PlayerWeapons`] needs live in the app. So the app owns one [`PlayerWeapons`] per non-local
//! seat here, steps it from the seat's input every frame, and fires its shots through the session
//! *as that seat* (`PlaySession::as_seat`), so that bullets, projectiles and damage happen on the
//! host from the seat's own eye and view. The local player's own path (viewmodel, sounds, muzzle
//! flashes) is not shared: a seat has none of those, only the shot itself.
//!
//! The weapon key, the hand grenade and the Serious Bomb's fuse are honoured (T08-043); the shots that
//! were fired are listed for the app, which plays their sound. Stand-ins: no muzzle flashes for other
//! players, no dual-wield choice for them.

use std::collections::BTreeMap;

use ss2_game::chapter_start;
use ss2_game::coop::{NetInput, PlayerSlot, held, pressed};
use ss2_game::play::PlaySession;
use ss2_game::play::coop_replication::{self, NetEvent};
use ss2_game::weapon_data::WeaponDataCache;
use ss2_game::weapon_state::WeaponEvent;
use ss2_game::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons, SwitchRequest};
use ss2_vfs::Vfs;

/// The weapon a seat starts with when its level names none (the Colt).
const DEFAULT_WEAPON: u16 = 12;

/// One inventory per non-local seat.
#[derive(Default)]
pub struct SeatWeapons {
    by_slot: BTreeMap<PlayerSlot, PlayerWeapons>,
    /// The weapon code and `pressed` bits each seat sent last frame (the keys act on their rising edge).
    seen: BTreeMap<PlayerSlot, (u8, u16)>,
    /// The shots of this frame: who, which weapon, how many.
    fired: Vec<(PlayerSlot, u16, u32)>,
    /// The seats whose Serious Bomb went off in this frame (T08-048).
    bombed: Vec<PlayerSlot>,
}

/// The weapon switch a seat's input asks for: the number key `weapon` (`0` for none).
#[must_use]
pub fn switch_of(input: &NetInput) -> Option<SwitchRequest> {
    crate::coop_keys::request_of(input.weapon)
}

/// Whether the fire key counts: held, alive and with free hands.
#[must_use]
pub fn fire_held_of(input: &NetInput, alive: bool, riding: bool, hands_busy: bool) -> bool {
    input.buttons & held::FIRE != 0 && alive && !riding && !hands_busy
}

impl SeatWeapons {
    /// Step every seated player but the local one by `dt`.
    pub fn step(
        &mut self,
        session: &mut PlaySession,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        dt: f32,
    ) {
        let local = session.local_player();
        let seated = session.seated();
        self.by_slot.retain(|slot, _| seated.contains(slot));
        self.seen.retain(|slot, _| seated.contains(slot));
        for slot in seated.into_iter().filter(|s| *s != local) {
            self.step_seat(session, slot, cache, vfs, dt);
        }
    }

    /// The shots the seats fired in the last [`Self::step`] (who, which weapon, how many); taken once.
    pub fn take_fired(&mut self) -> Vec<(PlayerSlot, u16, u32)> {
        std::mem::take(&mut self.fired)
    }

    /// The seats whose Serious Bomb went off in the last [`Self::step`]; taken once.
    pub fn take_bombed(&mut self) -> Vec<PlayerSlot> {
        std::mem::take(&mut self.bombed)
    }

    fn step_seat(
        &mut self,
        session: &mut PlaySession,
        slot: PlayerSlot,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        dt: f32,
    ) {
        let Some(input) = session.last_input(slot) else {
            return;
        };
        // A death or a continue gives the seat its chapter's weapons again.
        let boot = session.as_seat(slot, |s| s.take_boot()).flatten();
        let weapons = match self.by_slot.entry(slot) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let start = session.gameplay().chapter_start().cloned();
                let mut start = start.unwrap_or_default().level_start(None);
                if start.preferred_weapon.is_none() {
                    start.preferred_weapon = Some(DEFAULT_WEAPON.to_string());
                }
                e.insert(chapter_start::armed(
                    &start,
                    DEFAULT_WEAPON,
                    AutoChangeWeapon::OnlyIfStronger,
                    cache,
                    vfs,
                ))
            }
        };
        if let Some(boot) = boot {
            let before = session
                .as_seat(slot, |s| {
                    chapter_start::carry_of(
                        Some(&*weapons),
                        s.vitals().health(),
                        s.vitals().armor(),
                    )
                })
                .unwrap_or_default();
            if let Some(start) = session.boot_inventory(boot, &before) {
                *weapons = chapter_start::armed(
                    &start,
                    DEFAULT_WEAPON,
                    AutoChangeWeapon::OnlyIfStronger,
                    cache,
                    vfs,
                );
            }
        }
        let (seen_weapon, seen_pressed) = self
            .seen
            .insert(slot, (input.weapon, input.pressed))
            .unwrap_or_default();
        if input.weapon != seen_weapon
            && let Some(req) = switch_of(&input)
        {
            let _ = weapons.request_switch(req, cache, vfs);
        }
        if crate::coop_keys::rising(seen_pressed, input.pressed, pressed::GRENADE) {
            // T08-066: the grenade is judged against the targets where the thrower saw them.
            // T08-070: it carries the sequence of the client's predicted grenade, for that one to be replaced.
            let thrown = session.with_rewound_world(input.view_tick, |world| {
                world.set_launch_shot(input.fire_seq);
                let thrown = world.as_seat(slot, |s| s.throw_hand_grenade(weapons.ammo_mut(), vfs));
                world.set_launch_shot(0);
                thrown
            });
            if let Some(Err(e)) = thrown {
                tracing::warn!(?slot, error = %e, "a seat's hand grenade could not be thrown");
            }
        }
        let (alive, riding, busy) = session
            .as_seat(slot, |s| {
                (s.vitals().is_alive(), s.riding().is_some(), s.hands_busy())
            })
            .unwrap_or_default();
        weapons.set_alt_trigger(input.buttons & held::ALT_FIRE != 0 && alive && !riding && !busy);
        session.sync_weapon_rules(weapons);
        let events = weapons.step(dt, fire_held_of(&input, alive, riding, busy), cache, vfs);
        for event in events {
            // The Serious Bomb's fuse ran out: everything that lives dies (the white-out is the local player's).
            if let InventoryEvent::Weapon {
                event: WeaponEvent::FuseBurned,
                ..
            } = event
            {
                let killed = session.as_seat(slot, |s| s.explode_serious_bomb());
                tracing::info!(?slot, ?killed, "a seat's Serious Bomb went off");
                self.bombed.push(slot);
                coop_replication::queue_event(session, &NetEvent::BombExploded { slot });
                continue;
            }
            let (weapon, count, fire_power) = match event {
                InventoryEvent::Weapon {
                    weapon,
                    event: WeaponEvent::Fired { count, fire_power },
                }
                | InventoryEvent::Left {
                    weapon,
                    event: WeaponEvent::Fired { count, fire_power },
                } => (weapon, count, fire_power),
                _ => continue,
            };
            self.fired.push((slot, weapon, count));
            // T08-043: the shot meets the targets where the shooter saw them.
            // T08-067: its missiles carry the shooter's fire sequence, for the client's own predicted one to match.
            let shot = session.with_rewound_world(input.view_tick, |world| {
                world.set_launch_shot(input.fire_seq);
                let shot = world.as_seat(slot, |s| {
                    s.fire_weapon_shot_from(weapon, fire_power, count, None, false, vfs, &mut [])
                });
                world.set_launch_shot(0);
                shot
            });
            if let Some(Err(e)) = shot {
                tracing::warn!(?slot, weapon, error = %e, "a seat's weapon could not fire");
            }
        }
        // Ammunition and weapons lying around are the seat's to pick up too.
        // T08-045: and the client of the seat is told what each one gave, for its HUD line.
        let picked = session
            .as_seat(slot, |s| s.collect_pickups(Some(&mut *weapons)))
            .unwrap_or_default();
        for p in picked {
            let event = NetEvent::ItemTaken {
                slot,
                effect: p.effect,
                full: p.full,
            };
            coop_replication::queue_event(session, &event);
        }
        session.set_held_weapon(slot, weapons.current());
        session.set_held_left_weapon(slot, weapons.left_weapon());
        // T08-045: the seat's weapons and ammunition are what its client shows.
        session.set_seat_inventory(slot, weapons.inventory_net());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weapon_key_asks_for_a_slot_and_zero_for_nothing() {
        assert_eq!(switch_of(&NetInput::default()), None);
        let input = NetInput {
            weapon: 3,
            ..Default::default()
        };
        assert_eq!(switch_of(&input), Some(SwitchRequest::Slot(3)));
    }

    #[test]
    fn only_a_living_free_handed_player_fires() {
        let input = NetInput {
            buttons: held::FIRE,
            ..Default::default()
        };
        assert!(fire_held_of(&input, true, false, false));
        assert!(!fire_held_of(&input, false, false, false));
        assert!(!fire_held_of(&input, true, true, false));
        assert!(!fire_held_of(&input, true, false, true));
        assert!(!fire_held_of(&NetInput::default(), true, false, false));
    }
}
