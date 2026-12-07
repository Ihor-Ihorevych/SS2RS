//! The number keys' weapon slots and what the on-screen weapon list shows (T09-185).
//!
//! Source: `docs/re/hud-classes-special.md` section 1 and `hud-classes.md` test vector 5 (the nine slots and the
//! "first row wins" rule), plus the behaviour of the original's list for what the pages leave open: an entry is
//! greyed, and passed over by the keys, when the weapon cannot fire (owned but out of ammunition).
//!
//! The tenth slot (combo weapons) exists only in a combo-weapons mode the retail data does not use, so number
//! key `0` has no weapon.

use crate::weapon_switch::OwnedWeapons;

/// The number of weapon slots, bound to the keys `1` to `9`.
pub const SLOT_COUNT: usize = 9;

/// The `WeaponIndex` pair of each slot, key `1` first: the weapon the key asks for and, where the key is
/// shared, the other one.
///
/// | Key | First | Second |
/// |---|---|---|
/// | 1 | circular saw | |
/// | 2 | zap gun | Colt |
/// | 3 | double shotgun | auto shotgun |
/// | 4 | minigun | Uzi |
/// | 5 | rocket launcher | grenade launcher |
/// | 6 | plasma rifle | beam gun |
/// | 7 | sniper | Klodovik gun |
/// | 8 | cannon | flamer |
/// | 9 | Serious bomb | |
pub const WEAPON_SLOTS: [(u16, Option<u16>); SLOT_COUNT] = [
    (0, None),
    (1, Some(12)),
    (3, Some(2)),
    (5, Some(4)),
    (6, Some(7)),
    (8, Some(15)),
    (13, Some(9)),
    (10, Some(16)),
    (11, None),
];

/// What slot number `slot` (`1` to `9`) holds for a player owning `owned`: only owned weapons, and a lone
/// second weapon moves up to the first place. Both are `None` for any other number.
#[must_use]
pub fn slot_weapons(owned: OwnedWeapons, slot: u8) -> [Option<u16>; 2] {
    let Some(&(first, second)) = usize::from(slot)
        .checked_sub(1)
        .and_then(|i| WEAPON_SLOTS.get(i))
    else {
        return [None, None];
    };
    let first = Some(first).filter(|&w| owned.contains(w));
    let second = second.filter(|&w| owned.contains(w));
    match first {
        Some(_) => [first, second],
        None => [second, None],
    }
}

/// One weapon of the on-screen list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotWeapon {
    /// Its `WeaponIndex`.
    pub weapon: u16,
    /// Whether it can fire now; `false` draws it grey.
    pub usable: bool,
    /// Its ammunition as a share of the most that can be carried, `None` for a weapon without ammunition.
    pub ammo: Option<f32>,
}

/// What the on-screen weapon list shows (`PlayerWeapons::selection`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponSelection {
    /// Per number key `1` to `9`, its owned weapons, top row first.
    pub slots: [[Option<SlotWeapon>; 2]; SLOT_COUNT],
    /// The `WeaponIndex` chosen (the one being brought up while a switch runs).
    pub selected: u16,
    /// The number key last pressed while the list is up, `1` to `9`.
    pub pressed: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owning(weapons: &[u16]) -> OwnedWeapons {
        let mut owned = OwnedWeapons::EMPTY;
        for &w in weapons {
            owned.insert(w);
        }
        owned
    }

    #[test]
    fn a_slot_shows_owned_weapons_and_a_lone_second_one_moves_up() {
        assert_eq!(slot_weapons(owning(&[1, 12]), 2), [Some(1), Some(12)]);
        assert_eq!(slot_weapons(owning(&[12]), 2), [Some(12), None]);
        assert_eq!(slot_weapons(owning(&[1]), 2), [Some(1), None]);
        assert_eq!(slot_weapons(owning(&[2]), 3), [Some(2), None]);
        assert_eq!(slot_weapons(owning(&[12]), 1), [None, None]);
        assert_eq!(slot_weapons(owning(&[0]), 0), [None, None]);
        assert_eq!(slot_weapons(owning(&[0]), 10), [None, None]);
    }

    #[test]
    fn every_weapon_but_the_combo_entry_has_exactly_one_slot() {
        let mut all: Vec<u16> = WEAPON_SLOTS
            .iter()
            .flat_map(|&(a, b)| [Some(a), b])
            .flatten()
            .collect();
        all.sort_unstable();
        let want: Vec<u16> = (0..=16).filter(|&w| w != 14).collect();
        assert_eq!(all, want);
    }
}
