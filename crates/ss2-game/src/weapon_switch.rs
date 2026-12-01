//! Weapon switching and inventory order (roadmap T09-036, split (d) of the original `XL` T09-005).
//! Builds on T09-033's [`crate::weapon_state::WeaponMachine`] and T09-034's
//! [`crate::weapon_data`]: [`PlayerWeapons`] is the player's own owned-weapon set, current weapon
//! and pending switch, driving exactly one `WeaponMachine` at a time through a real put-down then
//! bring-up, and feeding it the owner-level boring clock T09-033's own module docs left open.
//!
//! Source: `docs/re/weapon-pickups.md` sections 2-3 (the starting weapons, the strength order,
//! receiving a weapon and the auto-change setting) and `docs/re/weapon-runtime-behaviour.md`
//! section 8 (switching order: the strength order is answered there, the next/previous/favourite/
//! strongest *cycle* is explicitly left to **T01-114**, still unread at the time of writing). Both
//! pages' own confidence notes apply (medium, inherited; nothing was run on the original here
//! either).
//!
//! ## What is spec'd, and what is this task's own provisional rule
//!
//! - **The strength order** ([`STRENGTH_ORDER`]/[`strength_rank`]) and **the auto-change setting**
//!   ([`AutoChangeWeapon`], used by [`PlayerWeapons::receive_weapon`]) are read straight from
//!   `docs/re/weapon-pickups.md` section 2-3 — not provisional.
//! - **The starting weapons** ([`starting_weapons`]): the circular saw, the zap gun and the Colt,
//!   without the saw in deathmatch (`docs/re/weapon-pickups.md` section 2) — not provisional.
//! - **The next/previous cycle** ([`SwitchRequest::Next`]/[`SwitchRequest::Previous`]) and
//!   **"best weapon"** ([`SwitchRequest::Best`], also this task's own rule for auto-switching out
//!   of an empty weapon) are **genuinely open** (`docs/re/weapon-runtime-behaviour.md` section 8
//!   point 2: `FindNextWeaponThatCanBeUsed`/`FindPreviousWeaponThatCanBeUsed`/
//!   `FindFavoriteWeaponThatCanBeUsed`/`GetStrongestWeaponThatCanBeUsed` are named but unread,
//!   explicitly **T01-114**, and "nothing here says it follows the strength order"). This module
//!   picks **clearly labelled provisional rules**, not a re-derivation of the original:
//!   - **Next/previous** walk the owned set in plain ascending/descending `WeaponIndex` order,
//!     wrapping around — deliberately *not* the strength order (there is no evidence either way,
//!     and ascending index order is at least predictable for a player watching the number keys).
//!   - **Best** (and the empty-weapon auto-switch, section 8 point 3: the base weapon entity's own
//!     `GetPreferredNextWeapon` hook is unused by any of the 17 weapons, so "whatever happens when
//!     a weapon runs dry goes through the broader weapon-selection rules" of this same open point)
//!     is the strongest owned weapon ([`STRENGTH_ORDER`]) whose ammunition can still afford one
//!     shot ([`crate::weapon_data::Inventory::can_use`]).
//!
//! The Serious Bomb's fuse state is entered by [`PlayerWeapons::step`] through
//! [`crate::weapon_state::WeaponMachine::begin_fuse`] once the bomb's shot has been paid (T09-015).
//!
//! ## What this does **not** model yet
//!
//! Dual wielding and combo weapons (T09-037); weapon
//! pickups actually granting ownership/ammunition in the world (a future task — this module only
//! exposes [`PlayerWeapons::receive_weapon`] for whenever that lands); the chapter-restore "which
//! weapon does a returning player hold" rule (`docs/re/chapter-restore-players.md`, also T01-114).

use crate::weapon_data::{Inventory, WeaponDataCache};
use crate::weapon_state::{WeaponEvent, WeaponMachine, WeaponState};
use ss2_vfs::Vfs;

/// The fixed strength order (`docs/re/weapon-pickups.md` section 2, `samGetWeaponStrengthIndex`),
/// weakest first, by `WeaponIndex`. Index 14 (combo weapons) is in the table (rank 15) even though
/// it has no weapon entity or data of its own (`crate::weapon_data::WEAPON_STEMS` leaves it out);
/// [`strength_rank`] still answers it, matching the original's own table, but nothing in this
/// module ever offers it as a switch target (no [`crate::weapon_data::load_weapon`] result exists
/// for it to check usability against).
pub const STRENGTH_ORDER: [u16; 17] = [0, 12, 1, 2, 3, 4, 5, 6, 7, 8, 15, 13, 9, 10, 11, 14, 16];

/// This weapon's rank in [`STRENGTH_ORDER`] (0 = weakest), or `None` for an index not in the table
/// (there is none among 0 to 16: invariant 3 of `docs/re/weapon-pickups.md`, a permutation of all
/// 17 — `None` only guards a caller passing an out-of-range index).
#[must_use]
pub fn strength_rank(index: u16) -> Option<u8> {
    STRENGTH_ORDER
        .iter()
        .position(|&w| w == index)
        .map(|p| p as u8)
}

/// The circular saw (0), the zap gun (1) and the Colt (12) — without the saw in `deathmatch`
/// (`docs/re/weapon-pickups.md` section 2, `samGetDefaultWeapons`).
#[must_use]
pub fn starting_weapons(deathmatch: bool) -> OwnedWeapons {
    let mut owned = OwnedWeapons::EMPTY;
    if !deathmatch {
        owned.insert(0);
    }
    owned.insert(1);
    owned.insert(12);
    owned
}

/// A player's owned-weapon set: a bit per `WeaponIndex` (0 to 16 fit comfortably; no `HashSet`,
/// matching `crate::weapon_data::Inventory`'s own fixed-size convention).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnedWeapons(u32);

impl OwnedWeapons {
    /// No weapons at all.
    pub const EMPTY: Self = Self(0);

    /// Whether `index` is owned (always `false` for an index of 32 or more, which never fits a
    /// `WeaponIndex` anyway).
    #[must_use]
    pub fn contains(&self, index: u16) -> bool {
        index < 32 && (self.0 >> index) & 1 == 1
    }

    /// Mark `index` owned (a no-op past index 31).
    pub fn insert(&mut self, index: u16) {
        if index < 32 {
            self.0 |= 1 << index;
        }
    }

    /// Whether no weapon at all is owned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// Owned indices, ascending.
    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..32u16).filter(move |&i| self.contains(i))
    }
}

/// `en_acwAutoChangeWeapon` (`docs/re/weapon-pickups.md` section 3): what
/// [`PlayerWeapons::receive_weapon`] does after a weapon is received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoChangeWeapon {
    /// Never switch on a pickup.
    Off,
    /// Always switch to the received weapon.
    On,
    /// Switch only when the received weapon outranks the current one in [`STRENGTH_ORDER`], or
    /// there is no current weapon (`docs/re/weapon-pickups.md`: "or there is no weapon in the
    /// right hand"). The default and the only one this module picks on its own.
    #[default]
    OnlyIfStronger,
}

/// Why [`PlayerWeapons::request_switch`] could not even resolve a target (it never fails merely
/// because a switch is already under way — a later request simply replaces the one still pending,
/// `module docs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchDenied {
    /// [`SwitchRequest::Index`] named a weapon [`PlayerWeapons::owned`] does not contain.
    NotOwned,
    /// [`SwitchRequest::Next`]/[`Previous`](SwitchRequest::Previous)/[`Best`](SwitchRequest::Best)
    /// found nothing: no weapon is owned yet, or (`Best` only) none of the owned weapons can
    /// currently afford a shot.
    Empty,
}

/// A switch request (module docs: by slot/number key, next, previous or "best").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchRequest {
    /// A specific `WeaponIndex`.
    Index(u16),
    /// The `n`th owned weapon (1-based) in ascending `WeaponIndex` order: what a number key asks
    /// for (provisional, module docs). With the starting weapons, 1 is the saw, 2 the zap gun and
    /// 3 the Colt; a `WeaponIndex` itself could never be reached from the keys 1 to 9 (the Colt is
    /// index 12).
    Slot(u8),
    /// The next owned weapon, ascending `WeaponIndex`, wrapping (provisional, module docs).
    Next,
    /// The previous owned weapon, descending `WeaponIndex`, wrapping (provisional, module docs).
    Previous,
    /// The strongest owned weapon that can still afford a shot (provisional, module docs).
    Best,
}

/// What happened this [`PlayerWeapons::step`] (or the one-shot work of
/// [`PlayerWeapons::receive_weapon`]/construction).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InventoryEvent {
    /// A step of the held weapon's own machine; `weapon` says which `WeaponIndex` produced it —
    /// the one being put down, or the one just brought up, never both confused since only one
    /// machine ever exists at a time.
    Weapon {
        /// Which weapon's machine this is.
        weapon: u16,
        /// The event itself (`crate::weapon_state::WeaponEvent`).
        event: WeaponEvent,
    },
    /// The new weapon's bring-up began. `from` is `None` only for the very first weapon a session
    /// ever equips (module docs: no put-down, and no bring-up delay either — there is nothing to
    /// watch yet, so it simply appears already idle).
    SwitchBroughtUp {
        /// The weapon just put away, if any.
        from: Option<u16>,
        /// The weapon now bringing up (or already up, for the very first one).
        to: u16,
    },
}

/// The player's weapon inventory: which weapons are [`owned`](Self::owned), which one is
/// [`current`](Self::current), the switch still [`pending`](Self::is_switching) if any, and the
/// ammunition every weapon's own [`crate::weapon_state::AmmoSource`] draws from. Exactly one
/// [`WeaponMachine`] exists at a time — switching puts the old one down and only then creates a
/// fresh one for the new weapon (module docs: this *is* "creating/deleting a weapon entity on
/// bring-up/put-down", there being no separate entity here to create or delete beyond the
/// machine itself and the app's own view-model upload).
#[derive(Debug)]
pub struct PlayerWeapons {
    owned: OwnedWeapons,
    auto_change: AutoChangeWeapon,
    current: Option<u16>,
    machine: Option<WeaponMachine>,
    /// Set once a put-down has actually started, cleared once the new weapon's bring-up has
    /// started (the moment the old machine reports [`WeaponMachine::is_deleted`]).
    pending_to: Option<u16>,
    /// A switch asked for but not yet acted on (waiting for `can_be_changed`, e.g. a burning
    /// fuse, T09-035) or not yet even requested (nothing held: the very first [`step`](Self::step)
    /// call performs it).
    desired: Option<u16>,
    /// The owner's own clock (`docs/re/weapon-timing.md` section 8's "owner", module docs):
    /// advances only by [`step`](Self::step)'s own `dt`, independent of any one `WeaponMachine`'s
    /// `now` (which restarts at `0.0` every time a fresh machine is created).
    clock: f64,
    /// When, on `clock`'s own timeline, any weapon this player has held last fired — the seed
    /// [`WeaponMachine::seed_boring_clock`] gets every time a new machine is created.
    last_any_fire: Option<f64>,
    ammo: Inventory,
}

impl PlayerWeapons {
    /// A fresh inventory: `owned` (typically [`starting_weapons`]) and `auto_change`, holding
    /// `start` already (module docs: the very first weapon appears at once, no put-down and no
    /// bring-up delay) once its data is in `cache` — `start` is inserted into `owned` if it was
    /// not already there. Logs and leaves nothing held (as if `start`'s files could not be found)
    /// when `cache.get` cannot load it from `vfs`.
    #[must_use]
    pub fn new(
        mut owned: OwnedWeapons,
        auto_change: AutoChangeWeapon,
        start: u16,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Self {
        owned.insert(start);
        let mut this = Self {
            owned,
            auto_change,
            current: None,
            machine: None,
            pending_to: None,
            desired: None,
            clock: 0.0,
            last_any_fire: None,
            ammo: Inventory::new(),
        };
        let mut discarded = Vec::new();
        this.equip(start, cache, vfs, &mut discarded);
        this
    }

    /// The owned-weapon set.
    #[must_use]
    pub fn owned(&self) -> OwnedWeapons {
        self.owned
    }

    /// The weapon currently held (switching to, mid put-down/bring-up, or idle/firing); `None`
    /// only when construction itself could not load `start`'s data.
    #[must_use]
    pub fn current(&self) -> Option<u16> {
        self.current
    }

    /// The held weapon's own machine, to read [`WeaponMachine::state`] from for display; `None`
    /// exactly when [`current`](Self::current) is `None`.
    #[must_use]
    pub fn machine(&self) -> Option<&WeaponMachine> {
        self.machine.as_ref()
    }

    /// Whether a switch is under way (a put-down in flight, or one merely requested and still
    /// waiting on [`WeaponMachine::can_be_changed`]).
    #[must_use]
    pub fn is_switching(&self) -> bool {
        self.pending_to.is_some() || self.desired.is_some()
    }

    /// The ammunition this inventory's weapons draw from and a pickup would refill.
    #[must_use]
    pub fn ammo(&self) -> &Inventory {
        &self.ammo
    }

    /// The ammunition, mutably (a future pickup entity grants it through here).
    pub fn ammo_mut(&mut self) -> &mut Inventory {
        &mut self.ammo
    }

    /// `CPlayerInventory::ReceiveWeapon` plus `AutoChangeWeapon` (`docs/re/weapon-pickups.md`
    /// section 3): marks `index` owned, then requests a switch to it when `auto_change` says so
    /// (`On` always; `OnlyIfStronger` when [`current`](Self::current) is `None` or outranked by
    /// `index` in [`STRENGTH_ORDER`]; `Off` never) — "only the right hand is compared", which this
    /// module models as the single `current` weapon, dual wielding being T09-037. Granting the
    /// pickup's own ammunition is the caller's job, through [`ammo_mut`](Self::ammo_mut)
    /// (`docs/re/weapon-pickups.md` section 3's separate `ReceiveAmmo` call).
    pub fn receive_weapon(&mut self, index: u16) {
        self.owned.insert(index);
        let switch = match self.auto_change {
            AutoChangeWeapon::Off => false,
            AutoChangeWeapon::On => true,
            AutoChangeWeapon::OnlyIfStronger => match self.current.and_then(strength_rank) {
                None => true,
                Some(current_rank) => strength_rank(index).is_some_and(|r| r > current_rank),
            },
        };
        if switch {
            self.desired = Some(index);
        }
    }

    /// Ask to switch, resolving `req` against [`owned`](Self::owned) (and, for
    /// [`SwitchRequest::Best`], `cache`/`vfs`/[`ammo`](Self::ammo)) right away. Returns the
    /// resolved target on success — the switch itself is not necessarily instant: it only
    /// actually starts once [`step`](Self::step) finds the held weapon
    /// [`WeaponMachine::can_be_changed`] (immediately, almost always; later, if a fuse is
    /// burning). A request for the weapon already [`current`](Self::current) resolves `Ok` but
    /// changes nothing.
    ///
    /// # Errors
    /// [`SwitchDenied::NotOwned`] for an unowned [`SwitchRequest::Index`];
    /// [`SwitchDenied::Empty`] when `Next`/`Previous`/`Best` has nothing to offer.
    pub fn request_switch(
        &mut self,
        req: SwitchRequest,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Result<u16, SwitchDenied> {
        let to = self.resolve(req, cache, vfs)?;
        // Compare with where the inventory is already headed, not with the weapon still in hand
        // while a put-down runs: asking for the held weapon again mid-switch must turn back, and
        // asking for the in-flight target again changes nothing.
        if Some(to) != self.heading() {
            self.desired = Some(to);
        }
        Ok(to)
    }

    /// The weapon the inventory will end up holding once every request so far is carried out:
    /// the newest request, else the weapon being switched to, else the one held.
    fn heading(&self) -> Option<u16> {
        self.desired.or(self.pending_to).or(self.current)
    }

    fn resolve(
        &self,
        req: SwitchRequest,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Result<u16, SwitchDenied> {
        match req {
            SwitchRequest::Index(i) => {
                if self.owned.contains(i) {
                    Ok(i)
                } else {
                    Err(SwitchDenied::NotOwned)
                }
            }
            SwitchRequest::Slot(n) => usize::from(n)
                .checked_sub(1)
                .and_then(|i| self.owned.iter().nth(i))
                .ok_or(SwitchDenied::NotOwned),
            // Relative to where the inventory is headed, so two wheel notches during one put-down
            // step two weapons rather than asking for the same one twice.
            SwitchRequest::Next => {
                next_owned(self.owned, self.heading().unwrap_or(0)).ok_or(SwitchDenied::Empty)
            }
            SwitchRequest::Previous => {
                previous_owned(self.owned, self.heading().unwrap_or(0)).ok_or(SwitchDenied::Empty)
            }
            SwitchRequest::Best => {
                best_usable(self.owned, cache, vfs, &self.ammo).ok_or(SwitchDenied::Empty)
            }
        }
    }

    /// Advance by `dt` seconds: resolves a finished put-down into the new weapon's bring-up,
    /// starts a pending switch's put-down once the held weapon allows it, steps the held weapon's
    /// own machine, and (module docs: the provisional empty-weapon rule) requests a switch to the
    /// best still-usable owned weapon once the held one reports
    /// [`WeaponState::CantFire`]. A non-finite, zero or
    /// negative `dt` does nothing and returns nothing, matching [`WeaponMachine::step`]'s own
    /// guard.
    pub fn step(
        &mut self,
        dt: f32,
        trigger_held: bool,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Vec<InventoryEvent> {
        let mut out = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return out;
        }
        self.clock += f64::from(dt);

        if self.machine.is_none() {
            // Nothing held yet (construction could not load it): retry every tick a switch is
            // asked for, with no put-down to wait for. `desired` only clears on success, so a
            // request made while the data could not be read survives to be retried.
            if let Some(to) = self.desired
                && self.equip(to, cache, vfs, &mut out)
            {
                self.desired = None;
            }
            return out;
        }

        // A put-down finished last tick: bring the desired weapon up now. `pending_to` only
        // clears on success, for the same reason.
        if let Some(to) = self.pending_to
            && self.machine.as_ref().is_some_and(WeaponMachine::is_deleted)
            && self.equip(to, cache, vfs, &mut out)
        {
            self.pending_to = None;
        }

        // A fresh request, nothing already in flight: start the put-down if the held weapon
        // allows it right now (otherwise it stays `desired` and this is retried next tick —
        // e.g. the Serious Bomb's fuse, T09-035, once it is ever reachable from here).
        if self.pending_to.is_none()
            && let Some(to) = self.desired
        {
            if Some(to) == self.current {
                self.desired = None;
            } else if let Some(current) = self.current
                && let Some(machine) = self.machine.as_mut()
                && machine.can_be_changed()
                && let Some(data) = cache.get(vfs, current)
            {
                let timing = data.timing;
                let events = machine.begin_put_down(&timing, false);
                for event in events {
                    out.push(InventoryEvent::Weapon {
                        weapon: current,
                        event,
                    });
                }
                self.pending_to = Some(to);
                self.desired = None;
            }
        }

        // Step the held weapon (put-down, bring-up, or ordinary idle/firing) with this tick.
        if let Some(current) = self.current
            && let Some(machine) = self.machine.as_mut()
            && let Some(data) = cache.get(vfs, current)
        {
            let timing = data.timing;
            let fuse = data.fuse_duration;
            let mut ammo = data.ammo_source(&mut self.ammo);
            let events = machine.step(dt, trigger_held, &timing, &mut ammo);
            for event in events {
                let fired = matches!(event, WeaponEvent::Fired { .. });
                if fired {
                    self.last_any_fire = Some(self.clock);
                }
                out.push(InventoryEvent::Weapon {
                    weapon: current,
                    event,
                });
                // The Serious Bomb's shot starts a fuse instead of a recoil (`CSeriousBombWeaponEntity`'s
                // `OnFire`, `docs/re/weapon-timing.md` section 5): the weapon cannot be switched
                // away from until `WeaponEvent::FuseBurned`.
                if fired && let Some(duration) = fuse {
                    for fuse_event in machine.begin_fuse(duration) {
                        out.push(InventoryEvent::Weapon {
                            weapon: current,
                            event: fuse_event,
                        });
                    }
                }
            }
        }

        // Out of ammo: the provisional empty-weapon rule (module docs).
        if self.desired.is_none()
            && self.pending_to.is_none()
            && self.machine.as_ref().map(WeaponMachine::state) == Some(WeaponState::CantFire)
            && let Some(best) = best_usable(self.owned, cache, vfs, &self.ammo)
            && Some(best) != self.current
        {
            self.desired = Some(best);
        }

        out
    }

    /// Replace the held machine with a fresh one for `to`: seeds its boring clock from
    /// [`last_any_fire`](Self::last_any_fire), brings it up (immediately, with no delay, when
    /// nothing was held before — module docs), and configures `ammo`'s cap for its own kind
    /// ([`crate::weapon_data::WeaponData::configure_inventory`]). Returns `false` and changes
    /// nothing (logged by [`WeaponDataCache::get`]) when `to`'s data cannot be loaded — callers
    /// leave whatever they were waiting on (`desired`/`pending_to`) set, so a later retry (once
    /// the install is readable) still works; this function never touches either field itself.
    fn equip(
        &mut self,
        to: u16,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        out: &mut Vec<InventoryEvent>,
    ) -> bool {
        let Some(data) = cache.get(vfs, to) else {
            return false;
        };
        let timing = data.timing;
        data.configure_inventory(&mut self.ammo);
        let immediate = self.current.is_none();
        let mut machine = WeaponMachine::new();
        machine.seed_boring_clock(self.last_any_fire.map(|t| (self.clock - t) as f32));
        let from = self.current;
        let events = machine.begin_bring_up(&timing, immediate);
        self.machine = Some(machine);
        self.current = Some(to);
        out.push(InventoryEvent::SwitchBroughtUp { from, to });
        for event in events {
            out.push(InventoryEvent::Weapon { weapon: to, event });
        }
        true
    }
}

/// The smallest owned index greater than `after`, or (wrapping) the smallest owned index at all;
/// `None` when nothing is owned.
fn next_owned(owned: OwnedWeapons, after: u16) -> Option<u16> {
    owned
        .iter()
        .find(|&i| i > after)
        .or_else(|| owned.iter().next())
}

/// The largest owned index less than `before`, or (wrapping) the largest owned index at all;
/// `None` when nothing is owned.
fn previous_owned(owned: OwnedWeapons, before: u16) -> Option<u16> {
    owned
        .iter()
        .filter(|&i| i < before)
        .max()
        .or_else(|| owned.iter().max())
}

/// The strongest ([`STRENGTH_ORDER`], highest rank first) owned weapon whose data loads from
/// `vfs` through `cache` and whose ammunition can still afford a shot
/// ([`Inventory::can_use`]); `None` when nothing owned qualifies (every owned weapon is out of
/// ammunition, or none of it loads).
fn best_usable(
    owned: OwnedWeapons,
    cache: &mut WeaponDataCache,
    vfs: &dyn Vfs,
    ammo: &Inventory,
) -> Option<u16> {
    STRENGTH_ORDER
        .iter()
        .rev()
        .copied()
        .find(|&i| owned.contains(i) && cache.get(vfs, i).is_some_and(|d| ammo.can_use(d)))
}

#[cfg(test)]
#[path = "weapon_switch_tests.rs"]
mod tests;
