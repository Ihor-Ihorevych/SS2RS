//! Weapon data, loaded from the install's own `.ep` files and model, into [`crate::weapon_state`]'s
//! [`WeaponTimingParams`] (roadmap T09-034, split (b) of the original `XL` T09-005). This module
//! does the data half T09-033's own module docs left open: it never drives the state machine
//! itself, and it fires nothing into the world (hitscan/projectiles are T09-035) and offers no
//! switching UI (T09-036) — [`load_weapon`] only turns one weapon index's files into the numbers
//! [`crate::weapon_state::WeaponMachine::step`] needs, plus an [`AmmoSource`] backed by a real
//! [`Inventory`].
//!
//! **Where each number comes from, by source:**
//! - **The `.ep` files, by position** (`docs/re/weapon-classes.md` section 4.0's member-order
//!   rule, section 4.1's table): `fires_to_reload` (position 3), `charging_time` (4),
//!   `spin_down_time` (19), `double_fire_delay` (17),
//!   `charging_auto_fire_time` (5), `min_recoil_duration` (6), `max_recoil_duration` (7),
//!   `reload_duration_override` (8) and `spin_up_time` (18) of `SBaseWeaponParams`, the same base
//!   class every one of the 17 weapon files derives from — read the same way
//!   `ss2-app`'s `viewmodel.rs` (T04-049) already reads the first-person model path at position 0
//!   and the rendering file's placement, so both crates share [`WEAPON_STEMS`], [`weapon_paths`]
//!   and [`nth_member`] rather than each keeping their own copy (there is no cycle: `ss2-game`
//!   depends on `ss2-format-ep`/`ss2-vfs` directly, same as `ss2-app` does, and `ss2-app` already
//!   depends on `ss2-game`). Verified against every number in `docs/re/weapon-runtime-behaviour.md`
//!   section 2's table for the Colt, the auto shotgun, the double shotgun, the minigun and the
//!   rocket launcher (single player and deathmatch), read straight from the retail install while
//!   writing this module.
//! - **The weapon model's own animations**, where the model loads (`bwp_pmcModel`, position 0):
//!   `activate_duration` is the "Activate" animation's length (bring-up played forward, put-down
//!   played backward — one animation, `docs/re/weapon-timing.md` section 4); `boring_anim_duration`
//!   is the first animation whose name starts "Boring" (several weapons have more than one, e.g.
//!   the double shotgun's `Boring01`/`Boring02`; any one of the retail install's own duplicates
//!   is equally valid, since nothing here reads which one the original actually alternates
//!   between — a documented simplification), or `None` when there is none; `reload_anim_duration`
//!   is the "Reload" animation's length, or `0.0` when there is none (harmless: only a weapon
//!   with a positive `fires_to_reload` — the Colt alone, in the retail data — ever waits on it);
//!   `recoil_anim_duration` is the first animation whose name starts "Fire" (`GetRecoilAnim`'s
//!   fallback for a weapon whose `min_recoil_duration` is at most 0, `docs/re/weapon-timing.md`
//!   section 2 — only the sniper's single-player file needs this in the retail data, and no
//!   literal animation-name string is given by any prerequisite spec page, so this module reads
//!   the retail install's own naming directly, the same kind of data read `tools/re/
//!   weapon_runtime_verify.py` already does for the `.ep` files, and documents the convention
//!   here rather than guessing it from a decompiled string table). None of the 17 weapons' models
//!   name these animations any other way in the retail install (checked for all five weapons this
//!   module's own tests cover, plus every other player weapon by the "every player weapon loads"
//!   test below).
//! - **Hard-coded, because the data does not carry them:** the charging flag (`WCF_CHARGE`: zap
//!   gun, grenade launcher, cannon), the spin-up flag (circular saw, minigun) and the
//!   discrete-power flag (zap gun only) are the weapon *entity* class's own default-constructor
//!   flags, not a `.ep` member (`docs/re/weapon-timing.md`'s own "Data" paragraph: "hard-coded
//!   from the binary's default-constructor reading, since they are not in the data" — the same
//!   convention `tools/re/weapon_timing_verify.py` already uses); `scalable_recoil` is `false` for
//!   every retail weapon (no weapon needs the branch: the three charging weapons' own
//!   `min_recoil_duration` is always positive in the retail data). Ammunition **kind, per-shot
//!   cost and cap** are the binary's own ammunition tables, not stored in any weapon file either
//!   (`docs/re/weapon-runtime-behaviour.md` section 2: "cited, not re-derived"; `cap` is the same
//!   for every session, scaling only with the enemy multiplier at run time, which this module does
//!   not model) — `WEAPON_FIXED` below is that table, restated from the same section.
//!
//! **Not loaded here:** damage, damage type and scatter (T09-035, the shot itself); the
//! projectile-weapon launch-velocity pair (`bwp_fLaunchVelocityMin`/`Max`, also T09-035); spin
//! speed (view); anything about the Serious Bomb beyond its shared base-class timings
//! (`docs/re/weapon-classes.md` section 4.3's open T01-120 items); the saw's cut is
//! [`crate::circular_saw`], the beam's tick [`crate::beam_gun`] (only its two periods are read
//! here).

use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

use crate::beam_gun::{BEAM_GUN, load_beam_params};
use crate::circular_saw::{CIRCULAR_SAW, CUT_PERIOD};
use crate::weapon_state::{AmmoSource, BeamTiming, WeaponTimingParams};

/// `WeaponIndex` to the stem of its two `.ep` files (`EntityParams/<stem>Weapon.ep`,
/// `EntityParams/<stem>WeaponRendering.ep`, and, for this module, `EntityParams/
/// <stem>Weapon_dm.ep` for the deathmatch file; `docs/re/weapon-pickups.md` section 1). Index 14
/// (combo weapons) and -1 have no files and are left out, as the circular saw's blades are (no
/// weapon index of their own). Shared with `ss2-app`'s `viewmodel.rs` (T04-049), which reads the
/// same two single-player files for the model path and the static placement.
pub const WEAPON_STEMS: &[(u16, &str)] = &[
    (0, "CircularSaw"),
    (1, "ZapGun"),
    (2, "AutoShotgun"),
    (3, "DoubleShotgun"),
    (4, "Uzi"),
    (5, "MiniGun"),
    (6, "RocketLauncher"),
    (7, "GrenadeLauncher"),
    (8, "PlasmaRifle"),
    (9, "KlodovikGun"),
    (10, "Cannon"),
    (11, "SeriousBomb"),
    (12, "Colt"),
    (13, "Sniper"),
    (15, "BeamGun"),
    (16, "Flamer"),
];

/// The index of the weapon called `name` (its files' own stem, such as `RocketLauncher`), in any
/// letter case.
#[must_use]
pub fn weapon_named(name: &str) -> Option<u16> {
    WEAPON_STEMS
        .iter()
        .find(|(_, stem)| stem.eq_ignore_ascii_case(name))
        .map(|(index, _)| *index)
}

/// The Serious Bomb's `WeaponIndex` ([`WeaponData::fuse_duration`]).
pub const SERIOUS_BOMB_INDEX: u16 = 11;

/// Every player weapon index `load_weapon` can load (the 16 entries of [`WEAPON_STEMS`]; index 14,
/// combo weapons, has no weapon entity class at all, `docs/re/weapon-classes.md` section 6.2's own
/// closing line).
pub fn player_weapon_indices() -> impl Iterator<Item = u16> {
    WEAPON_STEMS.iter().map(|(i, _)| *i)
}

/// The database path of weapon `index`'s own single-player parameters file and of its rendering
/// parameters file; `None` for an index with no files. Shared with `ss2-app`'s `viewmodel.rs`.
pub fn weapon_paths(index: u16) -> Option<(VfsPath, VfsPath)> {
    let (_, stem) = WEAPON_STEMS.iter().find(|(i, _)| *i == index)?;
    let base = "Content/SeriousSam2/Databases/EntityParams";
    Some((
        VfsPath::new(&format!("{base}/{stem}Weapon.ep")).ok()?,
        VfsPath::new(&format!("{base}/{stem}WeaponRendering.ep")).ok()?,
    ))
}

/// The database path of weapon `index`'s own parameters file, single-player or (`deathmatch`)
/// deathmatch; `None` for an index with no files. `pub(crate)` so
/// [`crate::projectile_data`] can read the same weapon file for its own
/// `bwp_pgppProjectileParams` member, rather than duplicating the path-building logic.
pub(crate) fn weapon_params_path(index: u16, deathmatch: bool) -> Option<VfsPath> {
    let (_, stem) = WEAPON_STEMS.iter().find(|(i, _)| *i == index)?;
    let suffix = if deathmatch { "_dm" } else { "" };
    VfsPath::new(&format!(
        "Content/SeriousSam2/Databases/EntityParams/{stem}Weapon{suffix}.ep"
    ))
    .ok()
}

/// The value at position `pos` among the members `owner` declares, base class first
/// (`docs/re/weapon-classes.md` section 4.0's member-order rule: a member with no real name in the
/// data is still at the position its binary declaration gives it, so position, not name, is how
/// this module — and `ss2-app`'s `viewmodel.rs` — reads one). Shared with `ss2-app`.
pub fn nth_member<'a>(obj: &'a ParamObject, owner: &str, pos: usize) -> Option<&'a ParamValue> {
    obj.members
        .iter()
        .filter(|m| m.owner == owner)
        .nth(pos)
        .map(|m| &m.value)
}

/// One ammunition kind a weapon can use (`docs/re/weapon-runtime-behaviour.md` section 2's
/// "Ammo" column). The Colt and the circular saw need none at all (`WEAPON_FIXED`'s `None`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AmmoKind {
    /// Uzi, minigun (and the Colt's own bullet, which needs no ammunition kind at all — not this).
    Bullets,
    /// Auto shotgun, double shotgun.
    Shells,
    /// Rocket launcher.
    Rockets,
    /// Grenade launcher.
    Grenades,
    /// Plasma rifle, beam gun.
    Plasma,
    /// Klodovik gun.
    Klodovik,
    /// Cannon.
    CannonBalls,
    /// Serious Bomb.
    SeriousBombs,
    /// Sniper.
    SniperBullets,
    /// Flamer.
    Napalm,
    /// The hand grenade (`AI_HAND_GRENADES`, `docs/re/players-session-classes.md` section 7.3):
    /// thrown by the player puppet directly, not fired by any weapon (`projectile-launch.md`
    /// section 7) — so no `WeaponFixed` entry ever names it, but a pickup still grants it
    /// (T09-016, `docs/re/item-classes-ammo-weapons.md`'s `CHandGrenadesItemEntity`).
    HandGrenades,
}

/// How many [`AmmoKind`] variants exist, for a fixed-size [`Inventory`] (no `HashMap`: the set is
/// small and known at compile time).
pub const AMMO_KIND_COUNT: usize = 11;

impl AmmoKind {
    /// Every kind, for a caller that must enumerate them all (T09-025b carry-over; the existing
    /// cap-table tests of this module).
    pub const ALL: [AmmoKind; AMMO_KIND_COUNT] = [
        AmmoKind::Bullets,
        AmmoKind::Shells,
        AmmoKind::Rockets,
        AmmoKind::Grenades,
        AmmoKind::Plasma,
        AmmoKind::Klodovik,
        AmmoKind::CannonBalls,
        AmmoKind::SeriousBombs,
        AmmoKind::SniperBullets,
        AmmoKind::Napalm,
        AmmoKind::HandGrenades,
    ];

    pub(crate) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|k| *k == self)
            .expect("exhaustive")
    }

    /// The kind named `name` (its own [`Debug`] spelling, e.g. `"Bullets"`), the reverse of
    /// `format!("{kind:?}")` — T09-025b's carry-over key for `campaign::carry::PlayerCarry`'s
    /// ammo map, which this crate does not know the meaning of, so the caller must round-trip
    /// through a stable text key rather than an index of its own choosing.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| format!("{k:?}") == name)
    }
}

/// A player's ammunition, one count and one cap per [`AmmoKind`] (`docs/re/weapon-runtime-
/// behaviour.md` section 2). The session's rules change what a count may hold and what a shot costs
/// (T09-774, [`Self::set_session_rules`]). No `HashMap`: a fixed array indexed by `AmmoKind`'s own
/// position in its enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Inventory {
    counts: [u32; AMMO_KIND_COUNT],
    caps: [u32; AMMO_KIND_COUNT],
    /// The enemy multiplier: every cap and every amount received counts this many times (0 is 1).
    #[serde(skip)]
    scale: u32,
    /// The "infinite ammunition" rule: no weapon needs or spends any.
    #[serde(skip)]
    infinite: bool,
}

impl Default for Inventory {
    fn default() -> Self {
        Self::new()
    }
}

impl Inventory {
    /// Empty, with every cap 0 (call [`set_cap`](Self::set_cap) — or
    /// [`WeaponData::configure_inventory`] — before giving this weapon's ammunition).
    pub fn new() -> Self {
        Self {
            counts: [0; AMMO_KIND_COUNT],
            caps: [0; AMMO_KIND_COUNT],
            scale: 1,
            infinite: false,
        }
    }

    /// What the session's rules say (`docs/re/players-session-classes.md` section 7.3): with
    /// `enemy_multiplier` times the enemies, the caps and the amounts received are that many times
    /// larger (`sgp_iEnemyMultiplier`), and with `infinite` (`sgp_bInfiniteAmmo`) no weapon needs or
    /// spends ammunition. Not saved: a session says it again. A count over a lowered cap stays until
    /// the next cap is set.
    pub fn set_session_rules(&mut self, enemy_multiplier: i32, infinite: bool) {
        self.scale = enemy_multiplier.max(1).unsigned_abs();
        self.infinite = infinite;
    }

    /// How much of `kind` a player can carry under these rules, set up or not.
    #[must_use]
    pub fn most(&self, kind: AmmoKind) -> u32 {
        self.scaled(ammo_cap(kind))
    }

    fn scaled(&self, amount: u32) -> u32 {
        amount.saturating_mul(self.scale.max(1))
    }

    /// This kind's current count.
    pub fn count(&self, kind: AmmoKind) -> u32 {
        self.counts[kind.index()]
    }

    /// This kind's cap.
    pub fn cap(&self, kind: AmmoKind) -> u32 {
        self.scaled(self.caps[kind.index()])
    }

    /// Set this kind's cap (`docs/re/weapon-pickups.md` section 3's "cap"); clamps the current
    /// count down to it if the new cap is lower.
    pub fn set_cap(&mut self, kind: AmmoKind, cap: u32) {
        self.caps[kind.index()] = cap;
        let cap = self.scaled(cap);
        let c = &mut self.counts[kind.index()];
        if *c > cap {
            *c = cap;
        }
    }

    /// The inventory a level starts with: this kind's cap and its count, which may be over it
    /// (T09-809); the next [`set_cap`](Self::set_cap) holds it.
    pub fn load(&mut self, kind: AmmoKind, cap: u32, count: u32) {
        self.caps[kind.index()] = cap;
        self.counts[kind.index()] = count;
    }

    /// Set this kind's count to `count` exactly, raising the cap to fit it (T08-045: a co-op client
    /// takes the host seat's count as it is).
    pub fn set_count(&mut self, kind: AmmoKind, count: u32) {
        let i = kind.index();
        self.caps[i] = self.caps[i].max(count.div_ceil(self.scale.max(1)));
        self.counts[i] = count;
    }

    /// Add `amount`, clamped at the cap (a pickup, `docs/re/weapon-pickups.md`'s
    /// `GetPickedUpAmmo`/`OnPicked`; not re-derived here, only the arithmetic it would use).
    pub fn add(&mut self, kind: AmmoKind, amount: u32) {
        let cap = self.cap(kind);
        let amount = self.scaled(amount);
        let c = &mut self.counts[kind.index()];
        *c = c.saturating_add(amount).min(cap);
    }

    /// Spend `amount` of `kind` if there is that much; whether it was spent.
    pub fn take(&mut self, kind: AmmoKind, amount: u32) -> bool {
        self.spend(Some(kind), amount)
    }

    /// Whether `data`'s own ammunition (kind and per-shot cost) is affordable right now — the
    /// question [`AmmoSource::can_fire`] asks internally, exposed here so a caller comparing
    /// several weapons that are not the one actually current (T09-036's best-weapon rule) can ask
    /// it without building an [`InventoryAmmo`] for a weapon it is not making current.
    pub fn can_use(&self, data: &WeaponData) -> bool {
        self.infinite || self.can_afford(data.ammo_kind, data.ammo_cost)
    }

    fn can_afford(&self, kind: Option<AmmoKind>, cost: u32) -> bool {
        match kind {
            None => true,
            Some(k) => self.counts[k.index()] >= cost,
        }
    }

    fn spend(&mut self, kind: Option<AmmoKind>, cost: u32) -> bool {
        if !self.can_afford(kind, cost) {
            return false;
        }
        if let Some(k) = kind {
            self.counts[k.index()] -= cost;
        }
        true
    }
}

/// An [`AmmoSource`] backed by a real [`Inventory`]: one weapon's own kind and per-shot cost,
/// borrowing the player's shared inventory (several weapons draw from the same pool, e.g. the
/// plasma rifle and the beam gun both spend [`AmmoKind::Plasma`]). Built by
/// [`WeaponData::ammo_source`].
pub struct InventoryAmmo<'a> {
    inventory: &'a mut Inventory,
    kind: Option<AmmoKind>,
    cost: u32,
}

impl AmmoSource for InventoryAmmo<'_> {
    fn can_fire(&self) -> bool {
        self.inventory.infinite || self.inventory.can_afford(self.kind, self.cost)
    }

    fn consume_shot(&mut self) -> bool {
        self.inventory.infinite || self.inventory.spend(self.kind, self.cost)
    }
}

/// One weapon's fixed, hard-coded facts: the flags no `.ep` member carries (module docs) and its
/// ammunition kind/cost/cap (`docs/re/weapon-runtime-behaviour.md` section 2's table, restated).
struct WeaponFixed {
    index: u16,
    charging: bool,
    spin_up: bool,
    discrete_power: bool,
    ammo: Option<AmmoKind>,
    cost: u32,
    cap: u32,
}

/// `docs/re/weapon-runtime-behaviour.md` section 2's table, restated: ammunition kind, per-shot
/// cost and cap, plus the charging/spin-up/discrete-power flags `docs/re/weapon-timing.md`'s own
/// "Data" paragraph says are hard-coded from the binary's default constructor, not read from the
/// `.ep` files. Cost and cap are the same for single player and deathmatch (section 2: "the
/// binary's own ammunition tables ... the same for every session").
const WEAPON_FIXED: &[WeaponFixed] = &[
    WeaponFixed {
        index: 0, // circular saw
        charging: false,
        spin_up: true,
        discrete_power: false,
        ammo: None,
        cost: 0,
        cap: 0,
    },
    WeaponFixed {
        index: 1, // zap gun
        charging: true,
        spin_up: false,
        discrete_power: true,
        ammo: None,
        cost: 0,
        cap: 0,
    },
    WeaponFixed {
        index: 2, // auto shotgun
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Shells),
        cost: 1,
        cap: 200,
    },
    WeaponFixed {
        index: 3, // double shotgun
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Shells),
        cost: 2,
        cap: 200,
    },
    WeaponFixed {
        index: 4, // Uzi
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Bullets),
        cost: 1,
        cap: 1000,
    },
    WeaponFixed {
        index: 5, // minigun
        charging: false,
        spin_up: true,
        discrete_power: false,
        ammo: Some(AmmoKind::Bullets),
        cost: 1,
        cap: 1000,
    },
    WeaponFixed {
        index: 6, // rocket launcher
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Rockets),
        cost: 1,
        cap: 50,
    },
    WeaponFixed {
        index: 7, // grenade launcher
        charging: true,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Grenades),
        cost: 1,
        cap: 50,
    },
    WeaponFixed {
        index: 8, // plasma rifle
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Plasma),
        cost: 1,
        cap: 500,
    },
    WeaponFixed {
        index: 9, // Klodovik gun
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Klodovik),
        cost: 1,
        cap: 12,
    },
    WeaponFixed {
        index: 10, // cannon
        charging: true,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::CannonBalls),
        cost: 1,
        cap: 30,
    },
    WeaponFixed {
        index: 11, // Serious Bomb
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::SeriousBombs),
        cost: 1,
        cap: 3,
    },
    WeaponFixed {
        index: 12, // Colt
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: None,
        cost: 0,
        cap: 0,
    },
    WeaponFixed {
        index: 13, // sniper
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::SniperBullets),
        cost: 1,
        cap: 50,
    },
    WeaponFixed {
        index: 15, // beam gun
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Plasma),
        cost: 1,
        cap: 500,
    },
    WeaponFixed {
        index: 16, // flamer
        charging: false,
        spin_up: false,
        discrete_power: false,
        ammo: Some(AmmoKind::Napalm),
        cost: 1,
        cap: 500,
    },
];

/// The ammunition weapon `index` fires and how much of it one shot takes; `None` for a weapon that
/// needs none.
#[must_use]
pub fn weapon_ammo(index: u16) -> Option<(AmmoKind, u32)> {
    let fixed = WEAPON_FIXED.iter().find(|w| w.index == index)?;
    Some((fixed.ammo?, fixed.cost))
}

/// This kind's own cap (single player, enemy multiplier 1 — `docs/re/players-session-classes.md`
/// section 7.3's own table, restated so `crate::items` (T09-016) can cap an ammunition or weapon
/// pickup without needing the receiving weapon to already be equipped, which is when
/// [`WeaponData::configure_inventory`] would otherwise set [`Inventory`]'s own cap for the kind.
/// Every kind `WEAPON_FIXED` names agrees with this table (checked by
/// `the_shared_cap_table_matches_every_weapon_s_own_cap` below); [`AmmoKind::HandGrenades`] is the
/// one kind no weapon uses at all, so only this table carries its cap (30).
#[must_use]
pub fn ammo_cap(kind: AmmoKind) -> u32 {
    match kind {
        AmmoKind::Bullets => 1000,
        AmmoKind::Shells => 200,
        AmmoKind::Rockets => 50,
        AmmoKind::Grenades => 50,
        AmmoKind::HandGrenades => 30,
        AmmoKind::Plasma => 500,
        AmmoKind::Klodovik => 12,
        AmmoKind::CannonBalls => 30,
        AmmoKind::SeriousBombs => 3,
        AmmoKind::SniperBullets => 50,
        AmmoKind::Napalm => 500,
    }
}

/// One weapon's fully loaded data: [`crate::weapon_state`]'s own timing numbers, plus the ammunition this
/// module's data adds (kind, per-shot cost, cap — magazine size is
/// `timing.fires_to_reload`, already part of [`WeaponTimingParams`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponData {
    /// Fed straight to [`crate::weapon_state::WeaponMachine::step`] and the other `begin_*` calls.
    pub timing: WeaponTimingParams,
    /// `None` for the Colt and the circular saw, which need no ammunition kind at all.
    pub ammo_kind: Option<AmmoKind>,
    /// Ammunition spent per shot (0 when `ammo_kind` is `None`).
    pub ammo_cap: u32,
    /// Ammunition spent per shot (0 when `ammo_kind` is `None`).
    pub ammo_cost: u32,
    /// How long the Serious Bomb's fuse burns: the length of the model's `Fire` animation
    /// (`docs/re/weapon-timing.md` section 1: the fuse state's duration is a fixed animation's
    /// length; the retail bomb model's `Fire` is 2.033 s). `None` for every other weapon.
    pub fuse_duration: Option<f32>,
    /// `bwp_fDoubleWeaponFireDelay` (position 17): how long after one of two equal weapons has
    /// fired the other may start.
    pub double_fire_delay: f32,
}

impl WeaponData {
    /// Raise `inventory`'s cap for this weapon's own ammunition kind to [`ammo_cap`](Self::ammo_cap)
    /// (a no-op for a weapon that needs no ammunition kind). Call once per kind a player can carry
    /// — calling it again with the same cap is harmless.
    pub fn configure_inventory(&self, inventory: &mut Inventory) {
        if let Some(kind) = self.ammo_kind {
            inventory.set_cap(kind, self.ammo_cap);
        }
    }

    /// Build this weapon's own [`AmmoSource`], borrowing `inventory` (shared across every weapon a
    /// player owns, so two weapons of the same ammunition kind — the plasma rifle and the beam gun
    /// — draw from the one pool).
    pub fn ammo_source<'a>(&self, inventory: &'a mut Inventory) -> InventoryAmmo<'a> {
        InventoryAmmo {
            inventory,
            kind: self.ammo_kind,
            cost: self.ammo_cost,
        }
    }
}

/// The animation whose name is exactly `name`, case-insensitively (module docs: "Activate",
/// "Reload" — the retail install's own naming, not a literal spec'd string; `GetActivateAnim`/
/// `GetReloadAnim`'s own fixed identifiers).
fn anim_duration_exact(
    animations: &[ss2_world::scene::SkeletalAnimation],
    name: &str,
) -> Option<f32> {
    animations
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name))
        .map(|a| a.duration)
}

/// The first animation whose name starts with `prefix`, case-insensitively (module docs: "Boring"
/// may have several numbered variants, "Fire" is the recoil-animation fallback's own family).
fn anim_duration_prefix(
    animations: &[ss2_world::scene::SkeletalAnimation],
    prefix: &str,
) -> Option<f32> {
    animations
        .iter()
        .find(|a| {
            a.name
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
        })
        .map(|a| a.duration)
}

/// Load weapon `index`'s timing and ammunition data from `vfs`: its `.ep` parameters file
/// (`deathmatch` selects `<stem>Weapon_dm.ep` over `<stem>Weapon.ep`) for the numeric members of
/// module docs' first bullet, then its first-person model (named at position 0 of the same file)
/// for the animation-length durations of the second.
///
/// # Errors
/// When `index` has no files, either file cannot be read or parsed, a needed `.ep` member is
/// missing, the model cannot be loaded, or the model has no animated build (so no "Activate"
/// animation to read a bring-up/put-down duration from).
pub fn load_weapon(vfs: &dyn Vfs, index: u16, deathmatch: bool) -> Result<WeaponData, String> {
    let fixed = WEAPON_FIXED
        .iter()
        .find(|f| f.index == index)
        .ok_or_else(|| format!("weapon index {index} has no fixed data"))?;
    let params_path = weapon_params_path(index, deathmatch)
        .ok_or_else(|| format!("weapon index {index} has no parameter file"))?;
    let bytes = vfs
        .read(&params_path)
        .map_err(|e| format!("{}: {e}", params_path.as_str()))?;
    let params =
        EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", params_path.as_str()))?;
    const OWNER: &str = "SBaseWeaponParams";
    let num = |pos: usize| nth_member(&params.root, OWNER, pos).and_then(ParamValue::as_f64);
    let min_recoil_duration = num(6)
        .ok_or_else(|| format!("{}: no minimum recoil duration", params_path.as_str()))?
        as f32;
    let max_recoil_duration = num(7).unwrap_or(0.0) as f32;
    let fires_to_reload = num(3).unwrap_or(0.0).max(0.0) as u32;
    let charging_time = num(4).unwrap_or(0.0) as f32;
    let charging_auto_fire_time = num(5).unwrap_or(0.0) as f32;
    let reload_duration_override = num(8).unwrap_or(0.0) as f32;
    let spin_up_time = num(18).unwrap_or(0.0) as f32;
    let spin_down_time = num(19).unwrap_or(0.0) as f32;
    // The saw's recoil duration is its entity's own member, not the file's (both 0 there):
    // `crate::circular_saw::CUT_PERIOD`.
    let (min_recoil_duration, max_recoil_duration) = if index == CIRCULAR_SAW {
        (CUT_PERIOD, CUT_PERIOD)
    } else {
        (min_recoil_duration, max_recoil_duration)
    };

    let model_path_str = nth_member(&params.root, OWNER, 0)
        .and_then(ParamValue::as_file)
        .ok_or_else(|| format!("{}: no first-person model", params_path.as_str()))?;
    let model_path = VfsPath::new(model_path_str).map_err(|e| format!("{model_path_str}: {e}"))?;
    let built = load_standalone_model(vfs, &model_path, &LoadOptions::default())
        .map_err(|e| format!("{model_path_str}: {e}"))?;
    let skinned = built
        .skinned
        .ok_or_else(|| format!("{model_path_str}: no animated build ({:?})", built.skipped))?;

    let activate_duration = anim_duration_exact(&skinned.animations, "Activate")
        .ok_or_else(|| format!("{model_path_str}: no \"Activate\" animation"))?;
    let boring_anim_duration = anim_duration_prefix(&skinned.animations, "Boring");
    let reload_anim_duration = anim_duration_exact(&skinned.animations, "Reload").unwrap_or(0.0);
    let recoil_anim_duration = anim_duration_prefix(&skinned.animations, "Fire").unwrap_or(0.0);

    // The beam gun's two clocks (`SBeamGunWeaponParams` positions 1 and 4).
    let beam = if index == BEAM_GUN {
        let beam = load_beam_params(vfs, deathmatch)?;
        Some(BeamTiming {
            damage_period: beam.damage_period,
            drain_period: beam.drain_period,
        })
    } else {
        None
    };

    let timing = WeaponTimingParams {
        activate_duration,
        min_recoil_duration,
        max_recoil_duration,
        recoil_anim_duration,
        charging_flag: fixed.charging,
        scalable_recoil: false,
        charging_time,
        charging_auto_fire_time,
        // The beam gun waits for its part's full speed too, though the original reaches the
        // wait through its recoil state rather than the spin-up flag.
        spin_up_flag: fixed.spin_up || beam.is_some(),
        spin_up_time,
        spin_down_time,
        boring_anim_duration,
        fires_to_reload,
        reload_anim_duration,
        reload_duration_override,
        discrete_power: fixed.discrete_power,
        beam,
    };
    Ok(WeaponData {
        timing,
        ammo_kind: fixed.ammo,
        ammo_cap: fixed.cap,
        ammo_cost: fixed.cost,
        fuse_duration: (index == SERIOUS_BOMB_INDEX).then_some(recoil_anim_duration),
        double_fire_delay: num(17).unwrap_or(0.0) as f32,
    })
}

/// How many weapon indices [`WeaponDataCache`] keeps a slot for: 0 to 16 inclusive
/// ([`WEAPON_STEMS`]'s own range, plus index 14 which never resolves but still gets a harmless
/// slot rather than a bounds check everywhere).
const WEAPON_SLOT_COUNT: usize = 17;

/// A per-session, lazy cache of [`WeaponData`] by weapon index (T09-036): [`load_weapon`] reads
/// the install's own `.ep` files and the weapon's model and its animations, too slow to repeat
/// every simulation tick, so a weapon already loaded (for this cache's own single-player/
/// deathmatch choice, fixed at construction — the same weapon entity never switches games mid
/// session) is kept and handed out by reference. Built for
/// [`crate::weapon_switch::PlayerWeapons`], which asks for the current and the candidate weapons'
/// data every tick it steps.
#[derive(Clone, Debug)]
pub struct WeaponDataCache {
    deathmatch: bool,
    loaded: [Option<WeaponData>; WEAPON_SLOT_COUNT],
}

impl WeaponDataCache {
    /// An empty cache for a single-player or (`deathmatch`) deathmatch session.
    pub fn new(deathmatch: bool) -> Self {
        Self {
            deathmatch,
            loaded: [None; WEAPON_SLOT_COUNT],
        }
    }

    fn slot(index: u16) -> Option<usize> {
        let i = usize::from(index);
        (i < WEAPON_SLOT_COUNT).then_some(i)
    }

    /// `index`'s data: already cached, or loaded from `vfs` now and kept for next time. `None`
    /// (logged) when `index` is out of range or `load_weapon` fails this time — a weapon whose
    /// files or model cannot be read is simply not offered, not a panic; nothing is cached on
    /// failure, so a later call (the install becoming readable, or a passing `vfs` that now has
    /// the file) is free to try again.
    pub fn get(&mut self, vfs: &dyn Vfs, index: u16) -> Option<&WeaponData> {
        let slot = Self::slot(index)?;
        if self.loaded[slot].is_none() {
            match load_weapon(vfs, index, self.deathmatch) {
                Ok(data) => self.loaded[slot] = Some(data),
                Err(e) => {
                    tracing::warn!(weapon = index, error = %e, "weapon data not loaded");
                    return None;
                }
            }
        }
        self.loaded[slot].as_ref()
    }

    /// Read every cached weapon from `vfs` again, its files having changed (T02-011b, developer mode). A weapon that
    /// cannot be read now keeps what it had.
    pub fn reload(&mut self, vfs: &dyn Vfs) {
        for (index, slot) in (0u16..).zip(&mut self.loaded) {
            if slot.is_some() {
                match load_weapon(vfs, index, self.deathmatch) {
                    Ok(data) => *slot = Some(data),
                    Err(e) => {
                        tracing::warn!(weapon = index, error = %e, "weapon data not reloaded")
                    }
                }
            }
        }
    }

    /// Seed `index`'s data directly, bypassing `vfs` entirely — for a test's own fixed
    /// [`WeaponData`], or a caller that already loaded it some other way. Overwrites whatever was
    /// cached for `index` before.
    pub fn insert(&mut self, index: u16, data: WeaponData) {
        if let Some(slot) = Self::slot(index) {
            self.loaded[slot] = Some(data);
        }
    }

    /// Whether `index` already has data cached, without touching `vfs`.
    pub fn is_loaded(&self, index: u16) -> bool {
        Self::slot(index).is_some_and(|slot| self.loaded[slot].is_some())
    }
}

#[cfg(test)]
#[path = "weapon_data_tests.rs"]
mod tests;
