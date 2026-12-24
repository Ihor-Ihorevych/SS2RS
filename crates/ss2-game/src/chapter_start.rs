//! What a level start gives the player (T09-202): the first chapter's health, armour, weapons,
//! ammunition and held weapon (`docs/re/chapter-restore-players.md` section 2).
//!
//! There is no list of weapons per level anywhere else: every `CChapterInfoEntity` of a `.wld`
//! carries them, and a level starts at the chapter the world info names. The result is a
//! [`PlayerCarry`], the shape the carry-over already has.
//!
//! * **A level started on its own** (a new game, `--level`, "Restart Level"; boot types 0, 5 and
//!   9): the saw, the zap gun and the Colt, plus the chapter's weapons; each ammunition of an owned
//!   weapon at the chapter's ratio of its cap, hand grenades too; then the chapter's own list, which
//!   **sets** its kinds (also to 0).
//! * **A level reached from the one before** (boot type 10): the same, computed with the carried
//!   weapons included, and then the larger of that and what the player had, for health, armour and
//!   every ammunition. A chapter that loses weapons drops the carried weapons (not their
//!   ammunition, except the Serious Bombs).
//! * **The weapon in hand**: the chapter's preferred one if owned, else the one carried in, else the
//!   first of [`FAVOURITE_WEAPONS`] that can fire.
//!
//! **A death and "Continue Playing"** (boot types 2 and 4, [`ChapterStart::reboot`], T09-203) give
//! the current chapter's health, armour and ammunition anew, whatever was left before.
//!
//! Not here: weapons of earlier chapters at a level start (they add nothing at its first chapter,
//! and the app starts no level elsewhere), weapon items placed in earlier chapters, the enemy
//! multiplier (1 in single player) and the deathmatch start.

use ss2_sim::{MemberKey, Record, RecordValue};
use ss2_vfs::Vfs;

use crate::campaign::PlayerCarry;
use crate::items::ammo_of_index;
use crate::player;
use crate::weapon_data::{AmmoKind, WeaponDataCache, ammo_cap, weapon_ammo};
use crate::weapon_switch::{
    AutoChangeWeapon, OwnedWeapons, PlayerWeapons, STRENGTH_ORDER, starting_weapons,
};

/// The order a player who holds nothing looks for a weapon in (the game's own table): plasma
/// rifle, minigun, Uzi, double shotgun, auto shotgun, rocket launcher, grenade launcher, cannon,
/// zap gun, Colt.
pub const FAVOURITE_WEAPONS: [u16; 10] = [8, 5, 4, 3, 2, 6, 7, 10, 1, 12];

/// The weapon indices are below this.
const WEAPON_COUNT: u16 = 17;

/// A boot that rebuilds a player who is already in the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PlayerBoot {
    /// A death with a life left.
    Respawn,
    /// "Continue Playing" after the last life.
    Continue,
    /// "Restart Chapter" of the in-game menu (T09-241): the player as the chapter began.
    Restart,
}

/// What one chapter gives.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ChapterStart {
    /// `en_slHealth`.
    pub health: u32,
    /// `en_slArmor`.
    pub armor: u32,
    /// `en_ulWeaponsAddedToPlayer`, a bit per weapon index.
    pub weapons: u32,
    /// `en_fAmmoRatio`: the share of each cap an owned weapon's ammunition is raised to.
    pub ammo_ratio: f32,
    /// `en_bLoseWeapons`.
    pub lose_weapons: bool,
    /// `en_wiPreferredWeapon`.
    pub preferred_weapon: Option<u16>,
    /// `en_hcaiCustomAmmoItemsAddedToPlayer`: counts the chapter sets, in the file's order.
    pub ammo: Vec<(AmmoKind, u32)>,
    /// The session's enemy multiplier, by which every ammunition cap is that many times larger
    /// (T09-809, [`Self::for_enemies`]); not of the chapter's record. 0 is 1.
    #[serde(default)]
    pub enemies: u32,
}

impl Default for ChapterStart {
    /// A level without a chapter: the default inventory.
    fn default() -> Self {
        Self {
            health: player::NOMINAL_HEALTH as u32,
            armor: player::DEFAULT_START_ARMOR as u32,
            weapons: 0,
            ammo_ratio: 0.0,
            lose_weapons: false,
            preferred_weapon: None,
            ammo: Vec::new(),
            enemies: 1,
        }
    }
}

/// The `(ai_aiAmmoIndex, ai_slQuantity)` pairs of an ammunition list read into a record.
pub(crate) fn ammo_entries(value: &RecordValue, out: &mut Vec<(usize, u32)>) {
    match value {
        RecordValue::List(entries) => entries.iter().for_each(|e| ammo_entries(e, out)),
        RecordValue::Struct(members) => {
            let number = |name: &str| {
                members.iter().find_map(|m| match &m.value {
                    RecordValue::Int(v) if m.name == name => u32::try_from(*v).ok(),
                    _ => None,
                })
            };
            match (number("ai_aiAmmoIndex"), number("ai_slQuantity")) {
                (Some(index), Some(quantity)) => out.push((index as usize, quantity)),
                _ => members.iter().for_each(|m| ammo_entries(&m.value, out)),
            }
        }
        _ => {}
    }
}

impl ChapterStart {
    /// Read a `CChapterInfoEntity`'s record. A member that is absent keeps the default.
    pub(crate) fn read(record: &Record) -> Self {
        let find = |name: &str| record.find(&MemberKey::named("CChapterInfoEntity", name));
        let int = |name: &str| match find(name) {
            Some(RecordValue::Int(v)) => Some(*v),
            _ => None,
        };
        let count = |name: &str| int(name).and_then(|v| u32::try_from(v).ok());
        let default = Self::default();
        let mut entries = Vec::new();
        if let Some(list) = find("en_hcaiCustomAmmoItemsAddedToPlayer") {
            ammo_entries(list, &mut entries);
        }
        Self {
            health: count("en_slHealth").unwrap_or(default.health),
            armor: count("en_slArmor").unwrap_or(default.armor),
            weapons: count("en_ulWeaponsAddedToPlayer").unwrap_or(0),
            // Members 9 and 10: the data has no names for the ratio and the lose-weapons flag.
            ammo_ratio: match find("9") {
                Some(RecordValue::Float(v)) => *v as f32,
                _ => 0.0,
            },
            lose_weapons: int("10").is_some_and(|v| v != 0),
            preferred_weapon: int("en_wiPreferredWeapon")
                .and_then(|v| u16::try_from(v).ok())
                .filter(|&w| w < WEAPON_COUNT),
            ammo: entries
                .into_iter()
                .filter_map(|(i, n)| Some((ammo_of_index(i)?, n)))
                .collect(),
            enemies: 1,
        }
    }

    /// The chapter as a session with `multiplier` times the enemies reads it.
    #[must_use]
    pub fn for_enemies(mut self, multiplier: i32) -> Self {
        self.enemies = multiplier.max(1).unsigned_abs();
        self
    }

    /// The chapter's own inventory for a player who also keeps the weapons `held`.
    fn inventory(&self, held: &[u16]) -> PlayerCarry {
        let defaults = starting_weapons(false);
        let owned: Vec<u16> = (0..WEAPON_COUNT)
            .filter(|&w| defaults.contains(w) || self.weapons >> w & 1 == 1 || held.contains(&w))
            .collect();
        let mut counts = [0u32; AmmoKind::ALL.len()];
        let slot = |kind| AmmoKind::ALL.iter().position(|&k| k == kind);
        let of_ratio = |kind| {
            let cap = ammo_cap(kind).saturating_mul(self.enemies.max(1));
            // Truncated, as the original converts it. A ratio above 1 goes past the cap, as there.
            (f64::from(cap) * f64::from(self.ammo_ratio)) as u32
        };
        let kinds = owned.iter().filter_map(|&w| Some(weapon_ammo(w)?.0));
        for kind in kinds.chain([AmmoKind::HandGrenades]) {
            if let Some(i) = slot(kind) {
                counts[i] = of_ratio(kind);
            }
        }
        for &(kind, count) in &self.ammo {
            if let Some(i) = slot(kind) {
                counts[i] = count;
            }
        }
        let mut out = PlayerCarry {
            health: self.health,
            armor: self.armor,
            preferred_weapon: self
                .preferred_weapon
                .filter(|w| owned.contains(w))
                .map(|w| w.to_string()),
            weapons: owned.iter().map(|w| (w.to_string(), 1)).collect(),
            ..PlayerCarry::default()
        };
        // Neither the ratio's nor the list's count is held to the cap (one value in the data is a
        // ratio of 50); taking up a weapon of the kind or picking it up then holds it.
        for (kind, count) in AmmoKind::ALL.into_iter().zip(counts) {
            if count > 0 {
                out.ammo.insert(format!("{kind:?}"), count);
            }
        }
        out
    }

    /// What `boot` gives a player who is in this chapter: its health, armour and ammunition.
    /// `before` is what they held (weapons, and the one in hand as the preferred one), `earlier`
    /// a bit per weapon the chapters before this one add.
    ///
    /// A continue adds the chapter's and the earlier weapons and takes up the chapter's preferred
    /// one. A death keeps the weapons of `before` and the one in hand, which the session gives as
    /// what was held when the chapter began (T09-209, [`crate::play::PlaySession::boot_inventory`]).
    #[must_use]
    pub fn reboot(&self, boot: PlayerBoot, before: &PlayerCarry, earlier: u32) -> PlayerCarry {
        let held: Vec<u16> = before
            .weapons
            .keys()
            .filter_map(|k| k.parse().ok())
            .collect();
        let weapons = match boot {
            PlayerBoot::Respawn => 0,
            PlayerBoot::Continue | PlayerBoot::Restart => self.weapons | earlier,
        };
        let chapter = Self {
            weapons,
            ..self.clone()
        };
        let mut out = chapter.inventory(&held);
        let in_hand = before.preferred_weapon.clone();
        out.preferred_weapon = match boot {
            PlayerBoot::Respawn => in_hand.or(out.preferred_weapon),
            PlayerBoot::Continue | PlayerBoot::Restart => out.preferred_weapon.or(in_hand),
        };
        out
    }

    /// What the player starts a level at this chapter with. `carried` is what they left the level
    /// before with; `None` for a level started on its own.
    #[must_use]
    pub fn level_start(&self, carried: Option<&PlayerCarry>) -> PlayerCarry {
        let Some(carried) = carried else {
            return self.inventory(&[]);
        };
        let mut carried = carried.clone();
        if self.lose_weapons {
            carried.weapons.clear();
            carried.preferred_weapon = None;
        }
        let held: Vec<u16> = carried
            .weapons
            .keys()
            .filter_map(|k| k.parse().ok())
            .collect();
        // The chapter's own bombs are dropped at a level change: only those held stay, and none
        // when the weapons are lost.
        let bombs = format!("{:?}", AmmoKind::SeriousBombs);
        let mut floor = self.inventory(&held);
        floor.ammo.remove(&bombs);
        let mut out = carried.merged_with_floor(&floor);
        if self.lose_weapons {
            out.ammo.remove(&bombs);
        }
        out
    }
}

/// A player's weapons, ammunition and vitals as a [`PlayerCarry`]: a weapon's key is its index, an
/// ammunition's its [`AmmoKind`] name.
#[must_use]
pub fn carry_of(weapons: Option<&PlayerWeapons>, health: f32, armor: f32) -> PlayerCarry {
    let mut out = PlayerCarry {
        health: health.round() as u32,
        armor: armor.round() as u32,
        ..PlayerCarry::default()
    };
    if let Some(w) = weapons {
        for index in w.owned().iter() {
            out.weapons.insert(index.to_string(), 1);
        }
        for kind in AmmoKind::ALL {
            let count = w.ammo().count(kind);
            if count > 0 {
                out.ammo.insert(format!("{kind:?}"), count);
            }
        }
        out.preferred_weapon = w.current().map(|i| i.to_string());
    }
    out
}

fn ammo_in(start: &PlayerCarry, kind: AmmoKind) -> u32 {
    start.ammo.get(&format!("{kind:?}")).copied().unwrap_or(0)
}

/// The weapon in hand at a start: the preferred one, else the first favourite that can fire, else
/// the strongest that can.
#[must_use]
pub fn weapon_in_hand(start: &PlayerCarry) -> Option<u16> {
    if let Some(w) = start.preferred_weapon.as_ref().and_then(|w| w.parse().ok()) {
        return Some(w);
    }
    let usable = |&w: &u16| {
        start.weapons.contains_key(&w.to_string())
            && weapon_ammo(w).is_none_or(|(kind, cost)| ammo_in(start, kind) >= cost)
    };
    FAVOURITE_WEAPONS
        .into_iter()
        .find(usable)
        .or_else(|| STRENGTH_ORDER.into_iter().rev().find(usable))
}

/// The inventory of a player who starts with `start`, [`weapon_in_hand`] already up (`fallback`
/// when nothing in it can be held).
#[must_use]
pub fn armed(
    start: &PlayerCarry,
    fallback: u16,
    auto_change: AutoChangeWeapon,
    cache: &mut WeaponDataCache,
    vfs: &dyn Vfs,
) -> PlayerWeapons {
    let mut owned = OwnedWeapons::EMPTY;
    for index in start.weapons.keys().filter_map(|k| k.parse().ok()) {
        owned.insert(index);
    }
    let hand = weapon_in_hand(start).unwrap_or(fallback);
    let mut weapons = PlayerWeapons::new(owned, auto_change, hand, cache, vfs);
    // T09-855: every owned weapon is read now, at the level's entry: the weapon list asks for all of
    // them, and the first change of weapon would otherwise stop the game while they load.
    for index in weapons.owned().iter() {
        cache.get(vfs, index);
    }
    for kind in AmmoKind::ALL {
        // As it is: the session's rules, which set the caps, are told later.
        weapons
            .ammo_mut()
            .load(kind, ammo_cap(kind), ammo_in(start, kind));
    }
    weapons
}

#[cfg(test)]
#[path = "chapter_start_tests.rs"]
mod tests;
