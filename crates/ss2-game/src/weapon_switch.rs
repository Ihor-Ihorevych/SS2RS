//! Weapon switching and inventory order (roadmap T09-036, split (d) of the original `XL` T09-005).
//! Builds on T09-033's [`crate::weapon_state::WeaponMachine`] and T09-034's
//! [`crate::weapon_data`]: [`PlayerWeapons`] is the player's own owned-weapon set, current weapon
//! and pending switch, driving exactly one `WeaponMachine` at a time through a real put-down then
//! bring-up, and telling each hand's weapon of the other's shots (the owner is bored, not a weapon).
//!
//! Source: `docs/re/weapon-pickups.md` sections 2-3 (the starting weapons, the strength order,
//! receiving a weapon and the auto-change setting). Both pages' own confidence notes apply (medium,
//! inherited; nothing was run on the original here either).
//!
//! ## The selection rules (T09-185)
//!
//! - **A number key** ([`SwitchRequest::Slot`]) belongs to fixed weapons
//!   ([`crate::weapon_slots::WEAPON_SLOTS`]). It takes the slot's first weapon, or the second one when
//!   the first is already chosen or cannot fire; with neither able to fire it does nothing.
//! - **Next and previous** walk [`STRENGTH_ORDER`] upwards and downwards from the chosen weapon,
//!   wrapping, over the weapons that can fire.
//! - [`SwitchRequest::Last`] ("toggle last weapon") takes the weapon chosen before the present one, if it can fire.
//!   Every accepted request, a pickup's automatic change and the change out of an empty weapon remember the weapon
//!   chosen until then, so the key goes back and forth between two weapons.
//! - A key, next or previous is ignored while the held weapon cannot be changed (a burning fuse).
//! - [`PlayerWeapons::selection`] is the on-screen list: up for [`LIST_STAY_SECONDS`] from the start
//!   of a change.
//!
//! **Out of an empty weapon** (T09-774), and for [`SwitchRequest::Best`]: the first owned weapon of
//! [`FAVOURITE_ORDER`] that can fire, else the strongest one that can. A left hand with a weapon of its own does the
//! same (T09-923), without the Serious Bomb.
//!
//! The Serious Bomb's fuse state is entered by [`PlayerWeapons::step`] through
//! [`crate::weapon_state::WeaponMachine::begin_fuse`] once the bomb's shot has been paid (T09-015).
//!
//! ## Two weapons (T09-037)
//!
//! - The Uzi and the Colt ([`is_doubled`]) are held **one in each hand** whenever they are chosen:
//!   no key or pickup is needed. Each hand has its own [`WeaponMachine`]; both draw from the same
//!   ammunition. [`InventoryEvent::Left`] is the left hand's machine.
//! - Two equal weapons share the trigger and alternate, the right first, the other starting
//!   `bwp_fDoubleWeaponFireDelay` later (`CanFireFromWeaponNow`).
//! - With the session's combo weapons on ([`PlayerWeapons::set_combo_weapons`], off by default)
//!   the player may switch combo wielding on ([`PlayerWeapons::toggle_dual_wielding`]), choose the
//!   left hand's weapon while holding a key ([`PlayerWeapons::hold_choose_left`]) and fire each
//!   hand with its own button ([`PlayerWeapons::set_alt_trigger`]).
//!
//! ## What this does **not** model yet
//!
//! The radial weapon menu (the retail game never opens it: holding
//! next or previous for a quarter of a second calls an empty function, so there is nothing to port) and the chapter-restore
//! "which weapon does a returning player hold" rule (`docs/re/chapter-restore-players.md`, also
//! T01-114).

use crate::play::coop_replication::InventoryNet;
use crate::weapon_data::{
    AMMO_KIND_COUNT, AmmoKind, Inventory, SERIOUS_BOMB_INDEX, WeaponDataCache,
};
use crate::weapon_slots::{SLOT_COUNT, SlotWeapon, WeaponSelection, slot_weapons};
use crate::weapon_state::{ChargeClock, WeaponEvent, WeaponMachine, WeaponState};
use ss2_vfs::Vfs;

/// Seconds the weapon list stays on screen after a change began (`hwlhep_fStayTime`).
pub const LIST_STAY_SECONDS: f64 = 2.0;

/// The circular saw, which can always fire.
const SAW: u16 = 0;

/// The Uzi.
const UZI: u16 = 4;
/// The Colt.
const COLT: u16 = 12;

/// Whether `index` is held in both hands whenever it is chosen: the Uzi and the Colt
/// (`docs/re/weapon-pickups.md` section 2, `samGetDefaultDoubleWeaponFlags`).
#[must_use]
pub fn is_doubled(index: u16) -> bool {
    matches!(index, UZI | COLT)
}

/// Which hand a weapon is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    /// The hand every weapon is held in.
    Right,
    /// The second hand of a doubled or combo weapon.
    Left,
}

/// The second weapon.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
struct LeftHand {
    weapon: u16,
    machine: WeaponMachine,
}

/// The fixed strength order (`docs/re/weapon-pickups.md` section 2, `samGetWeaponStrengthIndex`),
/// weakest first, by `WeaponIndex`. Index 14 (combo weapons) is in the table (rank 15) even though
/// it has no weapon entity or data of its own (`crate::weapon_data::WEAPON_STEMS` leaves it out);
/// [`strength_rank`] still answers it, matching the original's own table, but nothing in this
/// module ever offers it as a switch target (no [`crate::weapon_data::load_weapon`] result exists
/// for it to check usability against).
pub const STRENGTH_ORDER: [u16; 17] = [0, 12, 1, 2, 3, 4, 5, 6, 7, 8, 15, 13, 9, 10, 11, 14, 16];

/// What an empty weapon changes to, first choice first (the original's favourite weapons): plasma
/// rifle, minigun, uzis, double and auto shotgun, rocket and grenade launcher, cannon, zap gun, Colt.
/// The Serious Bomb, the Klodovik gun, the sniper, the beam gun and the saw are not among them, so
/// running dry never arms the bomb.
pub const FAVOURITE_ORDER: [u16; 10] = [8, 5, 4, 3, 2, 6, 7, 10, 1, 12];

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

/// The circular saw (0), the zap gun (1) and the Colt (12) — without the zap gun in `deathmatch`
/// (`docs/re/weapon-pickups.md` section 2, `samGetDefaultWeapons`).
#[must_use]
pub fn starting_weapons(deathmatch: bool) -> OwnedWeapons {
    let mut owned = OwnedWeapons::EMPTY;
    if !deathmatch {
        owned.insert(1);
    }
    owned.insert(0);
    owned.insert(12);
    owned
}

/// A player's owned-weapon set: a bit per `WeaponIndex` (0 to 16 fit comfortably; no `HashSet`,
/// matching `crate::weapon_data::Inventory`'s own fixed-size convention).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

    /// Mark `index` not owned.
    pub fn remove(&mut self, index: u16) {
        if index < 32 {
            self.0 &= !(1 << index);
        }
    }

    /// Whether no weapon at all is owned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// The set as bits, one per weapon index (T08-045: what a co-op host sends).
    #[must_use]
    pub const fn bits(&self) -> u32 {
        self.0
    }

    /// The set of `bits` ([`Self::bits`]).
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Owned indices, ascending.
    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..32u16).filter(move |&i| self.contains(i))
    }
}

/// `en_acwAutoChangeWeapon` (`docs/re/weapon-pickups.md` section 3): what
/// [`PlayerWeapons::receive_weapon`] does after a weapon is received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AutoChangeWeapon {
    /// Never switch on a pickup.
    Off,
    /// Always switch to the received weapon.
    On,
    /// Switch only when the received weapon outranks the current one in [`STRENGTH_ORDER`], or
    /// there is no current weapon (`docs/re/weapon-pickups.md`: "or there is no weapon in the
    /// right hand"). The default of this type; the player's own option (T09-891) starts at [`On`](Self::On).
    #[default]
    OnlyIfStronger,
}

impl AutoChangeWeapon {
    /// The words of the option "Auto weapon change", in the order of the original's box.
    pub const WORDS: [(&str, Self); 3] = [
        ("on", Self::On),
        ("off", Self::Off),
        ("only if stronger", Self::OnlyIfStronger),
    ];

    /// The option's word for this rule.
    #[must_use]
    pub fn word(self) -> &'static str {
        Self::WORDS
            .iter()
            .find(|w| w.1 == self)
            .map_or("on", |w| w.0)
    }

    /// The rule of the option's word `word`.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::WORDS.iter().find(|w| w.0 == word).map(|w| w.1)
    }
}

/// Why [`PlayerWeapons::request_switch`] could not even resolve a target (it never fails merely
/// because a switch is already under way — a later request simply replaces the one still pending,
/// `module docs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchDenied {
    /// [`SwitchRequest::Index`] named a weapon [`PlayerWeapons::owned`] does not contain, or
    /// [`SwitchRequest::Slot`] a slot with no owned weapon.
    NotOwned,
    /// Nothing asked for can fire ([`SwitchRequest::Slot`], `Next`, `Previous`, `Best`).
    Empty,
    /// The held weapon cannot be changed now (a burning fuse): a key, `Next` and `Previous` are
    /// dropped, not remembered.
    Busy,
}

/// A switch request (module docs: by number key, next, previous or "best").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchRequest {
    /// A specific `WeaponIndex`.
    Index(u16),
    /// Number key `1` to `9` ([`crate::weapon_slots::WEAPON_SLOTS`]).
    Slot(u8),
    /// The next stronger weapon that can fire, wrapping (mouse wheel up).
    Next,
    /// The next weaker weapon that can fire, wrapping (mouse wheel down).
    Previous,
    /// The weapon chosen before this one, if it can fire ("toggle last weapon", unbound in the original).
    Last,
    /// What an empty weapon would change to (module docs).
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
    /// The same for the weapon in the left hand (T09-037).
    Left {
        /// Which weapon's machine this is.
        weapon: u16,
        /// The event itself.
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
/// ammunition every weapon's own [`crate::weapon_state::AmmoSource`] draws from. Each hand has at
/// most one [`WeaponMachine`] — switching puts the old one down and only then creates a
/// fresh one for the new weapon (module docs: this *is* "creating/deleting a weapon entity on
/// bring-up/put-down", there being no separate entity here to create or delete beyond the
/// machine itself and the app's own view-model upload).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PlayerWeapons {
    #[serde(default)]
    owned: OwnedWeapons,
    #[serde(default)]
    auto_change: AutoChangeWeapon,
    #[serde(default)]
    current: Option<u16>,
    #[serde(default)]
    machine: Option<WeaponMachine>,
    /// Set once a put-down has actually started, cleared once the new weapon's bring-up has
    /// started (the moment the old machine reports [`WeaponMachine::is_deleted`]).
    #[serde(default)]
    pending_to: Option<u16>,
    /// A switch asked for but not yet acted on (waiting for `can_be_changed`, e.g. a burning
    /// fuse, T09-035) or not yet even requested (nothing held: the very first [`step`](Self::step)
    /// call performs it).
    #[serde(default)]
    desired: Option<u16>,
    /// The owner's own clock (`docs/re/weapon-timing.md` section 8's "owner", module docs):
    /// advances only by [`step`](Self::step)'s own `dt`, independent of any one `WeaponMachine`'s
    /// `now` (which restarts at `0.0` every time a fresh machine is created).
    #[serde(default)]
    clock: f64,
    #[serde(default)]
    ammo: Inventory,
    /// The player sits in a ride ([`set_riding`](Self::set_riding)).
    #[serde(default)]
    riding: bool,
    /// When, on `clock`, the last change of weapon began: what the on-screen list counts from.
    #[serde(default)]
    list_shown_at: Option<f64>,
    /// The number key last pressed, forgotten once the list is gone.
    #[serde(default)]
    pressed_slot: Option<u8>,
    /// The weapon chosen before the present one ("toggle last weapon"): taken whenever a request is accepted and
    /// the right hand's choice is about to change (or be asked for again).
    #[serde(default)]
    last_chosen: Option<u16>,
    /// The weapon in the left hand.
    #[serde(default)]
    left: Option<LeftHand>,
    /// When, on `clock`, the weapon now in each hand (right, left) last fired.
    #[serde(default)]
    last_shot: [Option<f64>; 2],
    /// The session's combo weapons option.
    #[serde(default)]
    combo: bool,
    /// The player's combo wielding switch.
    #[serde(default)]
    dual_switch: bool,
    /// The combo switch is refused now ([`Self::bar_dual_wielding`]).
    #[serde(default)]
    dual_barred: bool,
    /// The weapon wanted in the left hand while combo wielding.
    #[serde(default)]
    left_chosen: Option<u16>,
    /// The choose-left-weapon key is down, and whether it takes the number keys now.
    #[serde(default)]
    choose_held: bool,
    #[serde(default)]
    choosing_left: bool,
    /// The left hand's own fire button (combo wielding only).
    #[serde(default)]
    alt_trigger: bool,
    /// T09-038: the ammunition the co-op host last said this player has (a client's copy only).
    #[serde(skip)]
    host_ammo: Option<[u16; AMMO_KIND_COUNT]>,
    /// The reload key was pressed ([`Self::ask_reload`]).
    #[serde(skip)]
    reload_asked: bool,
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
            ammo: Inventory::new(),
            riding: false,
            list_shown_at: None,
            pressed_slot: None,
            last_chosen: None,
            left: None,
            last_shot: [None; 2],
            combo: false,
            dual_switch: false,
            dual_barred: false,
            left_chosen: None,
            choose_held: false,
            choosing_left: false,
            alt_trigger: false,
            reload_asked: false,
            host_ammo: None,
        };
        let mut discarded = Vec::new();
        this.equip(start, cache, vfs, &mut discarded);
        this.arrange_left(true, cache, vfs, &mut discarded);
        this
    }

    /// The weapon in the left hand, if there is one.
    #[must_use]
    pub fn left_weapon(&self) -> Option<u16> {
        self.left.as_ref().map(|l| l.weapon)
    }

    /// The left hand's machine.
    #[must_use]
    pub fn left_machine(&self) -> Option<&WeaponMachine> {
        self.left.as_ref().map(|l| &l.machine)
    }

    /// Set the session's combo weapons option (`sgp_bUseComboWeapons`).
    pub fn set_combo_weapons(&mut self, enabled: bool) {
        self.combo = enabled;
        if !enabled {
            self.dual_switch = false;
            self.choosing_left = false;
            self.left_chosen = None;
        }
    }

    /// Whether the session has the combo weapons option on ([`set_combo_weapons`](Self::set_combo_weapons)).
    #[must_use]
    pub fn combo_weapons(&self) -> bool {
        self.combo
    }

    /// What a weapon picked up does to the one in hand: the player's option (T09-891), said every frame. (A save keeps
    /// the rule it was made with until then.)
    pub fn set_auto_change(&mut self, rule: AutoChangeWeapon) {
        self.auto_change = rule;
    }

    /// The reload key (T09-892): at the next step each hand's weapon fills its magazine, if it has one that has been shot
    /// from ([`WeaponMachine::reload`]).
    pub fn ask_reload(&mut self) {
        self.reload_asked = true;
    }

    /// The player did something else with his hands than fire what is in them (he threw a hand grenade): the bored clip
    /// waits its five seconds anew.
    pub fn mark_busy(&mut self) {
        let left = self.left.as_mut().map(|l| &mut l.machine);
        for machine in self.machine.as_mut().into_iter().chain(left) {
            machine.mark_busy();
        }
    }

    /// Whether the two hands fire with their own buttons (combo wielding).
    #[must_use]
    pub fn fires_separately(&self) -> bool {
        self.combo && self.dual_switch
    }

    /// The left hand's own fire button, used while [`fires_separately`](Self::fires_separately).
    pub fn set_alt_trigger(&mut self, held: bool) {
        self.alt_trigger = held;
    }

    /// The player rides, has his hands full or looks through the sniper's scope: the combo
    /// switch does not move, by either of its keys (`ToggleDualWielding`). Said every frame.
    pub fn bar_dual_wielding(&mut self, barred: bool) {
        self.dual_barred = barred;
    }

    /// Switch combo wielding on or off (`ToggleDualWielding`); on, a hand that is empty gets a
    /// second copy of the weapon held. Ignored (`false`) without the combo weapons option, with
    /// the Serious Bomb in hand and while either weapon is busy.
    pub fn toggle_dual_wielding(&mut self) -> bool {
        let rest = |m: &WeaponMachine| matches!(m.state(), WeaponState::Idle | WeaponState::Boring);
        if !self.combo
            || self.dual_barred
            || self.current == Some(SERIOUS_BOMB_INDEX)
            || self.machine.as_ref().is_some_and(|m| !rest(m))
            || self.left.as_ref().is_some_and(|l| !rest(&l.machine))
        {
            return false;
        }
        self.dual_switch = !self.dual_switch;
        self.left_chosen = if self.dual_switch {
            self.left_weapon().or(self.current)
        } else {
            None
        };
        self.choosing_left &= self.dual_switch;
        true
    }

    /// The choose-left-weapon key: while it is held the number keys, next and previous choose the
    /// left hand's weapon. Pressing it switches combo wielding on first. Safe to call every frame.
    pub fn hold_choose_left(&mut self, held: bool) {
        if held == self.choose_held {
            return;
        }
        self.choose_held = held;
        if !held {
            self.choosing_left = false;
            return;
        }
        if !self.dual_switch {
            self.toggle_dual_wielding();
        }
        self.choosing_left = self.dual_switch
            && self.current != Some(SERIOUS_BOMB_INDEX)
            && self.left.as_ref().is_none_or(|l| {
                matches!(
                    l.machine.state(),
                    // T09-923: and an empty one, which is never at rest.
                    WeaponState::Idle
                        | WeaponState::Boring
                        | WeaponState::BringingUp
                        | WeaponState::CantFire
                )
            });
    }

    /// Whether the weapon in `hand` may start firing now (`CanFireFromWeaponNow`,
    /// `docs/re/weapon-view.md` section 5): always with combo wielding or two different weapons;
    /// two equal ones take turns, `delay` apart, the right hand first.
    fn may_fire(&self, hand: Hand, delay: f32) -> bool {
        if self.fires_separately() {
            return true;
        }
        let (Some(left), Some(right)) = (self.left.as_ref(), self.machine.as_ref()) else {
            return true;
        };
        if Some(left.weapon) != self.current {
            return true;
        }
        let [right_shot, left_shot] = self.last_shot;
        let (mine, theirs, partner) = match hand {
            Hand::Right => (right_shot, left_shot, &left.machine),
            Hand::Left => (left_shot, right_shot, right),
        };
        // The slack keeps a delay of whole ticks from slipping by one.
        let since =
            |at: Option<f64>| at.is_none_or(|at| self.clock - at >= f64::from(delay) - 1.0e-6);
        let later = if mine > theirs { mine } else { theirs };
        if partner.state() == WeaponState::Reload && since(later) {
            return true;
        }
        if mine > theirs {
            return false;
        }
        if hand == Hand::Left && mine.is_none() && theirs.is_none() {
            return false;
        }
        since(theirs)
    }

    /// The weapon the left hand should hold.
    fn left_target(&self) -> Option<u16> {
        let right = self.pending_to.or(self.current)?;
        if self.fires_separately() {
            self.left_chosen.filter(|_| right != SERIOUS_BOMB_INDEX)
        } else {
            is_doubled(right).then_some(right)
        }
    }

    /// Put the left weapon away when it is no longer wanted and bring up the one that is. `at_once`
    /// is the first weapon of a session, which just appears.
    fn arrange_left(
        &mut self,
        at_once: bool,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        out: &mut Vec<InventoryEvent>,
    ) {
        let target = self.left_target();
        if let Some(left) = self.left.as_mut() {
            let weapon = left.weapon;
            if left.machine.is_deleted() {
                self.left = None;
            } else if Some(weapon) != target
                && left.machine.state() != WeaponState::PuttingDown
                && let Some(data) = cache.get(vfs, weapon)
            {
                for event in left.machine.begin_put_down(&data.timing, false) {
                    out.push(InventoryEvent::Left { weapon, event });
                }
            }
        }
        if self.left.is_none()
            && let Some(weapon) = target
            && let Some(data) = cache.get(vfs, weapon)
        {
            data.configure_inventory(&mut self.ammo);
            let mut machine = WeaponMachine::new();
            for event in machine.begin_bring_up(&data.timing, at_once) {
                out.push(InventoryEvent::Left { weapon, event });
            }
            self.left = Some(LeftHand { weapon, machine });
            self.last_shot[1] = None;
        }
    }

    /// What a co-op host tells the player's client of this inventory (T08-045): the owned weapons and the
    /// ammunition. The power-ups are the session's and are filled in by it.
    #[must_use]
    pub fn inventory_net(&self) -> InventoryNet {
        let mut net = InventoryNet {
            owned: self.owned.bits(),
            ..InventoryNet::default()
        };
        for kind in AmmoKind::ALL {
            net.ammo[kind.index()] = self.ammo.count(kind).min(u32::from(u16::MAX)) as u16;
        }
        net
    }

    /// A co-op client's inventory takes what the host says (T08-045): the owned weapons always, the
    /// ammunition when `with_ammo` (not while the client is firing and its own count runs ahead of the
    /// snapshot). While it is firing, only what the host's count rose by since its last word is added, for that
    /// was picked up (T09-038); shots only lower it. A held weapon the host seat does not own is put down for `host_weapon` or the best one.
    /// An empty `net` (the host has not said yet) changes nothing.
    pub fn apply_replicated(
        &mut self,
        net: &InventoryNet,
        host_weapon: Option<u16>,
        with_ammo: bool,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) {
        if net.owned == 0 {
            return;
        }
        let before = std::mem::replace(&mut self.owned, OwnedWeapons::from_bits(net.owned));
        // T08-092: a weapon he just picked up comes to his hand by his own rule. (Several at once are a start.)
        let gained = net.owned & !before.bits();
        if gained.count_ones() == 1 && !before.is_empty() {
            self.receive_weapon(gained.trailing_zeros() as u16);
        }
        let said = self.host_ammo.replace(net.ammo);
        for kind in AmmoKind::ALL {
            let host = net.ammo[kind.index()];
            // T09-929: a client counts no hand grenade of its own, so the host's number always holds.
            if with_ammo || kind == AmmoKind::HandGrenades {
                self.ammo.set_count(kind, u32::from(host));
            } else if let Some(said) = said {
                let gained = u32::from(host.saturating_sub(said[kind.index()]));
                let own = self.ammo.count(kind);
                // Never more than the host has: its count is the later one to fall.
                let with_gain = (own + gained).min(u32::from(host));
                if with_gain > own {
                    self.ammo.set_count(kind, with_gain);
                }
            }
        }
        if self.heading().is_some_and(|w| !self.owned.contains(w)) {
            let req = host_weapon
                .filter(|w| self.owned.contains(*w))
                .map_or(SwitchRequest::Best, SwitchRequest::Index);
            let _ = self.request_switch(req, cache, vfs);
        }
    }

    /// The weapon the right hand holds or is on its way to (T08-092: what a client tells its host).
    #[must_use]
    pub fn chosen(&self) -> Option<u16> {
        self.desired.or(self.pending_to).or(self.current)
    }

    /// The weapon chosen for the left hand while the hands fire on their own.
    #[must_use]
    pub fn chosen_left(&self) -> Option<u16> {
        self.left_chosen.filter(|_| self.fires_separately())
    }

    /// A co-op host's copy of a client's weapons takes what the client chose for each hand (T08-092). A weapon the
    /// seat does not own is not taken.
    pub fn follow(&mut self, right: Option<u16>, left: Option<u16>) {
        if let Some(right) = right.filter(|w| self.owned.contains(*w))
            && self.chosen() != Some(right)
        {
            self.desired = Some(right);
        }
        self.combo = left.is_some();
        self.dual_switch = self.combo;
        self.left_chosen = left.filter(|w| self.owned.contains(*w) && *w != SERIOUS_BOMB_INDEX);
    }

    /// The player no longer has weapon `index` (T10-151). One in the hand, or on its way there, gives way to the
    /// strongest that is left.
    pub fn lose_weapon(&mut self, index: u16) {
        if !self.owned.contains(index) {
            return;
        }
        self.owned.remove(index);
        if self.desired.or(self.pending_to).or(self.current) == Some(index) {
            let left = (0..32).filter(|&w| self.owned.contains(w));
            self.desired = left.max_by_key(|&w| strength_rank(w));
        }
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

    /// [`WeaponMachine::charge_clock`] of the held weapon.
    #[must_use]
    pub fn charge_clock(&self, cache: &mut WeaponDataCache, vfs: &dyn Vfs) -> Option<ChargeClock> {
        let data = cache.get(vfs, self.current()?)?;
        self.machine()?.charge_clock(&data.timing)
    }

    /// [`WeaponMachine::spin_ratio`] of the held weapon, 0 without one.
    #[must_use]
    pub fn spin_ratio(&self, cache: &mut WeaponDataCache, vfs: &dyn Vfs) -> f32 {
        let data = self.current().and_then(|w| cache.get(vfs, w));
        match (self.machine(), data) {
            (Some(machine), Some(data)) => machine.spin_ratio(&data.timing),
            _ => 0.0,
        }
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

    /// Whether the scope of the weapon in hand may be up: it is the sniper rifle and it is not being put down
    /// (`CSniperWeaponEntity::PutDown` ends the zoom as the put-down starts).
    #[must_use]
    pub fn may_zoom(&self) -> bool {
        self.current == Some(crate::sniper_zoom::SNIPER) && self.pending_to.is_none()
    }

    /// Whether a ride has the weapons down ([`Self::set_riding`]).
    #[must_use]
    pub const fn put_down_for_ride(&self) -> bool {
        self.riding
    }

    /// The player lies dead (T09-929): what either hand was charging does not go off.
    pub fn drop_charges(&mut self) -> Vec<InventoryEvent> {
        let mut out = Vec::new();
        if let (Some(weapon), Some(machine)) = (self.current, self.machine.as_mut()) {
            let events = machine.drop_charge().into_iter();
            out.extend(events.map(|event| InventoryEvent::Weapon { weapon, event }));
        }
        if let Some(left) = self.left.as_mut() {
            let weapon = left.weapon;
            let events = left.machine.drop_charge().into_iter();
            out.extend(events.map(|event| InventoryEvent::Left { weapon, event }));
        }
        out
    }

    /// Whether a thrown Serious Bomb has not gone off yet.
    fn fuse_burns(&self) -> bool {
        let state = self.machine.as_ref().map(WeaponMachine::state);
        state == Some(WeaponState::WaitFuseToBurn)
    }

    /// Say every frame whether the player sits in a ride. Getting in puts both weapons down and getting out takes
    /// the same ones up again (`PutDownWeapons`): each time they are new weapons that come up, so no charge, spin
    /// or beam survives a ride. A burning fuse does (T09-929): the bomb is thrown and paid for, so it goes off in the
    /// ride. **Stand-in**: what the original does with it was not found.
    pub fn set_riding(
        &mut self,
        riding: bool,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Vec<InventoryEvent> {
        let mut out = Vec::new();
        if riding == self.riding {
            return out;
        }
        self.riding = riding;
        let Some(held) = self.current else {
            return out;
        };
        let to = self.desired.or(self.pending_to).unwrap_or(held);
        if riding {
            // Down they go, and stay down: [`Self::step`] does nothing more than burn a fuse until the ride is left.
            if !self.fuse_burns()
                && let Some(data) = cache.get(vfs, held)
                && let Some(machine) = self.machine.as_mut()
            {
                for event in machine.begin_put_down(&data.timing, true) {
                    out.push(InventoryEvent::Weapon {
                        weapon: held,
                        event,
                    });
                }
            }
            // T09-855: the left one goes down too, or a beam of it would stay drawn.
            if let Some(mut left) = self.left.take()
                && let Some(data) = cache.get(vfs, left.weapon)
            {
                for event in left.machine.begin_put_down(&data.timing, true) {
                    out.push(InventoryEvent::Left {
                        weapon: left.weapon,
                        event,
                    });
                }
            }
            (self.desired, self.pending_to) = (Some(to), None);
        } else {
            // With the fuse still burning, [`Self::step`] changes to the wanted weapon after it.
            if !self.fuse_burns() && self.equip(to, cache, vfs, &mut out) {
                self.desired = None;
            }
            self.arrange_left(false, cache, vfs, &mut out);
        }
        out
    }

    /// The fuse of a bomb thrown before the ride burns on; the empty hand goes down after it.
    fn burn_fuse(
        &mut self,
        dt: f32,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        out: &mut Vec<InventoryEvent>,
    ) {
        if self.fuse_burns()
            && let Some(weapon) = self.current
            && let Some(data) = cache.get(vfs, weapon)
            && let Some(machine) = self.machine.as_mut()
        {
            let timing = data.timing;
            let mut ammo = data.ammo_source(&mut self.ammo);
            let mut events = machine.step_gated(dt, false, false, &timing, &mut ammo);
            if machine.state() != WeaponState::WaitFuseToBurn {
                events.extend(machine.begin_put_down(&timing, true));
            }
            out.extend(
                events
                    .into_iter()
                    .map(|event| InventoryEvent::Weapon { weapon, event }),
            );
        }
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

    /// Mark `index` owned without switching to it (the combo weapons item, T09-217).
    pub fn give_weapon(&mut self, index: u16) {
        self.owned.insert(index);
    }

    /// `CPlayerInventory::ReceiveWeapon` plus `AutoChangeWeapon` (`docs/re/weapon-pickups.md`
    /// section 3): marks `index` owned, then requests a switch to it when `auto_change` says so
    /// (`On` always; `OnlyIfStronger` when the right hand has no weapon, or one outranked by
    /// `index` in [`STRENGTH_ORDER`]; `Off` never) — "only the right hand is compared", which this
    /// module models as the single `current` weapon, dual wielding being T09-037. Granting the
    /// pickup's own ammunition is the caller's job, through [`ammo_mut`](Self::ammo_mut)
    /// (`docs/re/weapon-pickups.md` section 3's separate `ReceiveAmmo` call).
    pub fn receive_weapon(&mut self, index: u16) {
        self.owned.insert(index);
        let switch = match self.auto_change {
            AutoChangeWeapon::Off => false,
            AutoChangeWeapon::On => true,
            // T09-929: against the one that is on its way up, or a weaker one taken right after it would win.
            AutoChangeWeapon::OnlyIfStronger => {
                let right = self.desired.or(self.pending_to).or(self.current);
                match right.and_then(strength_rank) {
                    None => true,
                    Some(rank) => strength_rank(index).is_some_and(|r| r > rank),
                }
            }
        };
        if switch {
            self.last_chosen = self.heading();
            self.desired = Some(index);
        }
    }

    /// A co-op guest picked up `index`, which he may own already (T09-894): then it comes to his hand by his own rule as in a
    /// game of his own. A new one is [`Self::apply_replicated`]'s, which may have done it by now.
    pub fn receive_again(&mut self, index: u16) {
        if self.owned.contains(index) && self.heading() != Some(index) {
            self.receive_weapon(index);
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
    /// [`SwitchDenied`]: the weapon or slot is not owned, nothing asked for can fire, or the held
    /// weapon cannot be changed.
    pub fn request_switch(
        &mut self,
        req: SwitchRequest,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Result<u16, SwitchDenied> {
        if self.choosing_left {
            return self.request_left(req, cache, vfs);
        }
        if let SwitchRequest::Slot(n) = req {
            self.number_pressed(n);
        }
        if matches!(
            req,
            SwitchRequest::Slot(_)
                | SwitchRequest::Next
                | SwitchRequest::Previous
                | SwitchRequest::Last
        ) && self.machine.as_ref().is_some_and(|m| !m.can_be_changed())
        {
            return Err(SwitchDenied::Busy);
        }
        let to = self.resolve(req, cache, vfs)?;
        // What was chosen until now is the "last" weapon, even when the request asks for it again (as in the
        // original, which remembers the chosen weapon at every accepted change).
        self.last_chosen = self.heading();
        // Compare with where the inventory is already headed, not with the weapon still in hand
        // while a put-down runs: asking for the held weapon again mid-switch must turn back, and
        // asking for the in-flight target again changes nothing.
        if Some(to) != self.heading() {
            self.desired = Some(to);
        }
        Ok(to)
    }

    /// [`request_switch`](Self::request_switch) while the left hand's weapon is being chosen.
    fn request_left(
        &mut self,
        req: SwitchRequest,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Result<u16, SwitchDenied> {
        if let SwitchRequest::Slot(n) = req {
            self.number_pressed(n);
        }
        let to = self.resolve(req, cache, vfs)?;
        // The Serious Bomb takes both hands.
        if to == SERIOUS_BOMB_INDEX {
            return Err(SwitchDenied::Busy);
        }
        self.left_chosen = Some(to);
        Ok(to)
    }

    /// A number key was pressed: the list comes up for its stay with that number marked, also when the key then
    /// changes nothing (the key of the weapon in hand, a key with no weapon owned, a weapon that cannot be put down).
    fn number_pressed(&mut self, n: u8) {
        if (1..=SLOT_COUNT).contains(&usize::from(n)) {
            self.pressed_slot = Some(n);
            self.list_shown_at = Some(self.clock);
        }
    }

    /// The weapon the chosen hand will end up holding once every request so far is carried out:
    /// for the right hand the newest request, else the weapon being switched to, else the one held.
    fn heading(&self) -> Option<u16> {
        if self.choosing_left {
            return self.left_chosen;
        }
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
            SwitchRequest::Slot(n) => {
                let [first, second] = slot_weapons(self.owned, n);
                let Some(first) = first else {
                    return Err(SwitchDenied::NotOwned);
                };
                let first_usable = self.usable(first, cache, vfs);
                // The second weapon of a shared key: when the first is already chosen (so the key
                // toggles) or cannot fire.
                if let Some(second) = second
                    && (!first_usable || self.heading() == Some(first))
                    && self.usable(second, cache, vfs)
                {
                    return Ok(second);
                }
                if first_usable {
                    Ok(first)
                } else {
                    Err(SwitchDenied::Empty)
                }
            }
            // Relative to where the inventory is headed, so two wheel notches during one put-down
            // step two weapons rather than asking for the same one twice.
            SwitchRequest::Next => self.cycle(true, cache, vfs),
            SwitchRequest::Previous => self.cycle(false, cache, vfs),
            SwitchRequest::Best => {
                best_usable(self.owned, cache, vfs, &self.ammo).ok_or(SwitchDenied::Empty)
            }
            SwitchRequest::Last => self
                .last_chosen
                .filter(|&w| self.usable(w, cache, vfs))
                .ok_or(SwitchDenied::NotOwned),
        }
    }

    /// Whether `index` is owned and has the ammunition for a shot (the saw always can).
    fn usable(&self, index: u16, cache: &mut WeaponDataCache, vfs: &dyn Vfs) -> bool {
        self.owned.contains(index)
            && (index == SAW || cache.get(vfs, index).is_some_and(|d| self.ammo.can_use(d)))
    }

    /// The nearest weapon that can fire above (`up`) or below the chosen one in
    /// [`STRENGTH_ORDER`], wrapping round to the chosen one itself.
    fn cycle(
        &self,
        up: bool,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
    ) -> Result<u16, SwitchDenied> {
        let count = STRENGTH_ORDER.len();
        let from = self
            .heading()
            .and_then(strength_rank)
            .map_or(if up { count - 1 } else { 0 }, usize::from);
        (1..=count)
            .map(|step| {
                let at = if up { from + step } else { from + count - step };
                STRENGTH_ORDER[at % count]
            })
            // The left hand never takes the Serious Bomb.
            .find(|&w| {
                !(self.choosing_left && w == SERIOUS_BOMB_INDEX) && self.usable(w, cache, vfs)
            })
            .ok_or(SwitchDenied::Empty)
    }

    /// Whether the left hand's weapon is being chosen (the key is held in a dual wield).
    #[must_use]
    pub fn choosing_left(&self) -> bool {
        self.choosing_left
    }

    /// Whether the weapon list is on screen.
    fn list_up(&self) -> bool {
        self.choosing_left
            || self
                .list_shown_at
                .is_some_and(|at| self.clock - at <= LIST_STAY_SECONDS)
    }

    /// What the on-screen weapon list shows now, or `None` while it is not up. It comes up when a
    /// number key is pressed or a change of weapon begins (the wheel, a pickup, running dry) and goes
    /// [`LIST_STAY_SECONDS`] later, with no fade.
    #[must_use]
    pub fn selection(&self, cache: &mut WeaponDataCache, vfs: &dyn Vfs) -> Option<WeaponSelection> {
        if !self.list_up() {
            return None;
        }
        let selected = self.heading()?;
        let mut slots = [[None; 2]; SLOT_COUNT];
        for (number, slot) in (1u8..).zip(&mut slots) {
            // The left hand never takes the Serious Bomb: while it is chosen, the bomb's key is not listed
            // (the key's other weapon, if it shares one, moves up).
            let [first, second] = slot_weapons(self.owned, number)
                .map(|w| w.filter(|&w| !(self.choosing_left && w == SERIOUS_BOMB_INDEX)));
            let listed = if first.is_some() {
                [first, second]
            } else {
                [second, None]
            };
            for (entry, weapon) in slot.iter_mut().zip(listed) {
                *entry = weapon.map(|weapon| {
                    let kind = cache.get(vfs, weapon).and_then(|d| d.ammo_kind);
                    SlotWeapon {
                        weapon,
                        usable: self.usable(weapon, cache, vfs),
                        ammo: kind.map(|k| {
                            (self.ammo.count(k) as f32 / self.ammo.most(k) as f32).clamp(0.0, 1.0)
                        }),
                    }
                });
            }
        }
        Some(WeaponSelection {
            slots,
            selected,
            pressed: self.pressed_slot,
        })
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
        let reload = std::mem::take(&mut self.reload_asked);
        if self.riding {
            self.burn_fuse(dt, cache, vfs, &mut out);
            return out;
        }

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
                self.list_shown_at = Some(self.clock);
            }
        }

        self.arrange_left(false, cache, vfs, &mut out);

        if !self.list_up() {
            self.pressed_slot = None;
        }

        // T09-892: the reload key, the right hand first.
        if reload {
            if let Some(weapon) = self.current
                && let Some(data) = cache.get(vfs, weapon)
                && let Some(machine) = self.machine.as_mut()
            {
                let events = machine.reload(&data.timing);
                out.extend(
                    events
                        .into_iter()
                        .map(|event| InventoryEvent::Weapon { weapon, event }),
                );
            }
            if let Some(left) = self.left.as_mut()
                && let Some(data) = cache.get(vfs, left.weapon)
            {
                let weapon = left.weapon;
                let events = left.machine.reload(&data.timing);
                out.extend(
                    events
                        .into_iter()
                        .map(|event| InventoryEvent::Left { weapon, event }),
                );
            }
        }

        // Step the held weapon (put-down, bring-up, or ordinary idle/firing) with this tick.
        if let Some(current) = self.current
            && let Some(data) = cache.get(vfs, current)
            && let may_start = self.may_fire(Hand::Right, data.double_fire_delay)
            && let Some(machine) = self.machine.as_mut()
        {
            let timing = data.timing;
            let fuse = data.fuse_duration;
            let mut ammo = data.ammo_source(&mut self.ammo);
            let events = machine.step_gated(dt, trigger_held, may_start, &timing, &mut ammo);
            for event in events {
                let fired = matches!(event, WeaponEvent::Fired { .. });
                if fired {
                    self.last_shot[0] = Some(self.clock);
                    // One owner for both hands: neither is bored after the other's shot.
                    if let Some(left) = self.left.as_mut() {
                        left.machine.mark_busy();
                    }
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

        // Then the left one, which shares the trigger unless the hands fire separately.
        let left_trigger = if self.fires_separately() {
            self.alt_trigger
        } else {
            trigger_held
        };
        if let Some(weapon) = self.left_weapon()
            && let Some(data) = cache.get(vfs, weapon)
            && let may_start = self.may_fire(Hand::Left, data.double_fire_delay)
            && let Some(left) = self.left.as_mut()
        {
            let timing = data.timing;
            let mut ammo = data.ammo_source(&mut self.ammo);
            for event in left
                .machine
                .step_gated(dt, left_trigger, may_start, &timing, &mut ammo)
            {
                if matches!(event, WeaponEvent::Fired { .. }) {
                    self.last_shot[1] = Some(self.clock);
                    if let Some(right) = self.machine.as_mut() {
                        right.mark_busy();
                    }
                }
                out.push(InventoryEvent::Left { weapon, event });
            }
        }

        // Out of ammo (module docs).
        if self.desired.is_none()
            && self.pending_to.is_none()
            && self.machine.as_ref().map(WeaponMachine::state) == Some(WeaponState::CantFire)
            && let Some(best) = best_usable(self.owned, cache, vfs, &self.ammo)
            && Some(best) != self.current
        {
            self.last_chosen = self.heading();
            self.desired = Some(best);
        }
        // T09-923: the left hand's own weapon likewise.
        if self.fires_separately()
            && let Some(left) = self.left.as_ref()
            && left.machine.state() == WeaponState::CantFire
            && self.left_chosen == Some(left.weapon)
        {
            let mut owned = self.owned;
            owned.remove(SERIOUS_BOMB_INDEX);
            if let Some(best) = best_usable(owned, cache, vfs, &self.ammo) {
                self.left_chosen = Some(best);
            }
        }

        out
    }

    /// Replace the held machine with a fresh one for `to` (which starts its five seconds before boredom), brings
    /// it up (immediately, with no delay, when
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
        let from = self.current;
        let events = machine.begin_bring_up(&timing, immediate);
        self.machine = Some(machine);
        self.current = Some(to);
        self.last_shot[0] = None;
        out.push(InventoryEvent::SwitchBroughtUp { from, to });
        for event in events {
            out.push(InventoryEvent::Weapon { weapon: to, event });
        }
        true
    }
}

/// The weapon to change to when the held one cannot fire: of the owned weapons whose data loads from
/// `vfs` through `cache` and whose ammunition affords a shot ([`Inventory::can_use`]), the first of
/// [`FAVOURITE_ORDER`], else the strongest; `None` when nothing owned qualifies.
fn best_usable(
    owned: OwnedWeapons,
    cache: &mut WeaponDataCache,
    vfs: &dyn Vfs,
    ammo: &Inventory,
) -> Option<u16> {
    empty_choice(|i| owned.contains(i) && cache.get(vfs, i).is_some_and(|d| ammo.can_use(d)))
}

/// The first of [`FAVOURITE_ORDER`] that is `usable`, else the strongest one that is.
fn empty_choice(mut usable: impl FnMut(u16) -> bool) -> Option<u16> {
    FAVOURITE_ORDER
        .into_iter()
        .find(|&i| usable(i))
        .or_else(|| STRENGTH_ORDER.into_iter().rev().find(|&i| usable(i)))
}

#[cfg(test)]
#[path = "weapon_switch_tests.rs"]
mod tests;
