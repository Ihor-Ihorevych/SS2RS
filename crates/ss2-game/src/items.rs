//! Pickups: ammo, health, armour, power-ups and keys (roadmap T09-016), on top of T09-001's
//! inert `SBaseItemEntity` leaves (`crate::entities::GameplayWorld`) and T09-006/T09-036's own
//! receivers ([`crate::player::PlayerVitals`], [`crate::weapon_switch::PlayerWeapons`]).
//!
//! **Scope.** `docs/re/item-classes.md` section 5 (the pickup protocol), `item-classes-vitals.md`
//! (health, armour, treasure, life, repair, power-ups) and `item-classes-ammo-weapons.md` plus
//! `weapon-pickups.md` (ammunition and weapon pickups): [`effect_for_class`] turns a spawned
//! item's own leaf class name into the [`ItemEffect`] its constructor would have set (module docs
//! of `crate::entities`: "size classes carry a constant", not a record member — the amount, kind,
//! weapon index and power-up index are this module's own hard-coded restatement of the specs'
//! tables, the same convention `crate::weapon_data::WEAPON_FIXED` already uses for a weapon's own
//! fixed facts). [`try_apply`] is the pickup test and effect in one (`IsNeeded` then `OnPicked`,
//! `item-classes.md` section 5 rules 1 and 3): `None` means the item is left in the world exactly
//! as `IsNeeded` false does; `Some(score)` means it was granted and the item is gone for good.
//!
//! **Single player only** (the task's own priority slice): `item-classes.md` section 5 rule 4
//! says a taken item never respawns by itself outside a deathmatch, so there is no `Unhide`/
//! respawn timer here at all — [`crate::entities::GameplayWorld::collect_pickups`] destroys the
//! entity outright, the same deferred-destroy path `sync_deaths` already uses for a dead puppet.
//! The deathmatch half rule (health/armour below half the maximum without
//! `en_bFillsAboveHalf`), the co-op "stays" options and per-player hiding are out of scope for the
//! same reason (no deathmatch/co-op session exists in this codebase yet) — [`ItemEffect::Health`]/
//! [`ItemEffect::Armor`] still carry `fills_above_half` for whichever follow-up adds it, but
//! nothing reads it today.
//!
//! **Rule 1 of the pickup protocol** ("the touching hull must belong to a player puppet that is
//! alive"): [`crate::entities::GameplayWorld::collect_pickups`] refuses every pickup while
//! [`crate::player::PlayerVitals::is_alive`] is false, matching this exactly (**high**: a direct
//! reading, not an inference).
//!
//! **Touch** ([`touches_item`]): the original's touch is a contact between the item's hull and
//! the player's. An item's hull is the one of its model's default mechanism: for every class
//! item (health, armour, ammunition, weapons, treasure, power-ups, the extra life) a ball 2 m
//! across whose centre is **1 m above the item's origin** ([`STANDARD_ITEM_HULL`]; high, checked
//! by `tests/item_pickups.rs`), while a generic story item shows the model its record names,
//! whose hull may be a narrower capsule (a key, a coin) or something else:
//! [`crate::entities::GameplayWorld::resolve_item_hulls`] reads it from the file, and an item
//! whose model was not read keeps the standard ball. The player's hull is a capsule on its feet
//! ([`crate::player_hull`]). So an item lying on the floor is taken by walking within 1.5 m of
//! it, and one in the air up to the player's own height above the floor. An item with gravity
//! (`en_bNoGravity` 0) falls to the floor from where it was placed or made, and a spawner's
//! launcher throws it ([`crate::free_body`]); the hull goes with it.
//!
//! **Score** ([`try_apply`]'s own return): `item-classes.md` section 5 rule 7's table (ammunition
//! 5, power-up 50, weapon pickup 100, extra life 1,000, health/armour/treasure their own amount,
//! the generic item/key 0) — kept as a plain running total on [`PlayerPickups`] (its own
//! `score()`/`lives()`, unchanged), *and*, as of T09-050, also credited through
//! `crate::rules::SinglePlayerCampaign::add_score` by `crate::play::PlaySession::
//! collect_pickups` — the session's real score, which is what actually crosses the
//! extra-life-every-10,000-points threshold (`item-classes-vitals.md` section 4); an
//! [`ItemEffect::Life`] pickup *also* grants a life directly there
//! (`SinglePlayerCampaign::grant_life`), on top of its own fixed score. The "serious score"
//! multiplier (`ggp_slSeriousScoreMultiplier`, T09-049, `crate::power_ups` module docs) now scales
//! every score credit [`crate::play::PlaySession`] adds through `SinglePlayerCampaign::add_score`
//! while [`crate::items::PowerUpIndex::Score`] is active — this module's own [`try_apply`] still
//! returns the *unscaled* amount; the multiplying happens at the one place that actually calls
//! `add_score`.
//!
//! **The repair item** (T09-321, `CRepairItemEntity`, [`ItemEffect::Repair`]) mends what the player rides, which only
//! `crate::entities::GameplayWorld` knows: [`repairs`] is its rule, and [`try_apply`] refuses it. Power-up **effects** and **timing** (`item-classes-vitals.md` section
//! 5) are now `crate::power_ups` (T09-049): this module still only remembers that a power-up was
//! taken at least once ([`PlayerPickups::has_powerup`]); [`crate::play::PlaySession`] is what
//! starts its actual timer and applies its effect. Keys ([`ItemEffect::Key`],
//! `CGenericItemEntity`) are likewise only counted — what a key unlocks is level-script
//! territory, still open.

use ss2_core::math::{Mat4, Vec3};

use crate::hull::Hull;
use crate::player::{MAX_ARMOR, MAX_HEALTH, PlayerVitals};
use crate::player_hull::PlayerHull;
use crate::weapon_data::{AmmoKind, ammo_cap};
use crate::weapon_switch::PlayerWeapons;

/// The pickup hull of every class item's model (module docs): a ball of radius 1 m round the
/// point 1 m above the origin, as the box [`Hull`] states it.
pub const STANDARD_ITEM_HULL: Hull = Hull {
    radius: 1.0,
    bottom: 0.0,
    top: 2.0,
    reach: 1.0,
};

/// **Stand-in.** The radius of the ball a thrown item's body flies as until it comes to rest,
/// metres; its bottom is the pickup hull's. The original's thrown item is a body with the full
/// pickup ball on it in a rigid-body solver; here, where a contact takes away what runs into the
/// surface and a friction as large again ([`crate::free_body`]), that ball, made at the hand
/// of a Simba standing in a guard hut of `1_2`, caught the hut's posts and the lintel over its
/// door and dropped on the hut's floor. In flight the item is about as large as its model; once
/// it lies still it has its whole pickup ball again (T09-234: not at its first touch of a floor,
/// which on a guard tower's platform is as it leaves the hand, and the whole ball then lodged
/// under the tower's eaves). The player's pickup always uses the whole ball.
pub const THROWN_FLIGHT_RADIUS: f32 = 0.25;

/// How many times [`touches_item`] narrows down the point of a long hull nearest to the player
/// (each takes a third off).
const NEAREST_STEPS: usize = 32;

/// The serious bomb's weapon index.
const SERIOUS_BOMB: u16 = 11;

/// `item-classes.md` section 5 rule 7: an ammunition pickup's own score.
const AMMO_SCORE: u32 = 5;
/// Rule 7: an ammunition pack's own score.
const PACK_SCORE: u32 = 30;
/// Rule 7: a power-up's own score.
const POWERUP_SCORE: u32 = 50;
/// Rule 7: a weapon pickup's own score.
const WEAPON_SCORE: u32 = 100;
/// Rule 7: the extra life's own score.
const LIFE_SCORE: u32 = 1_000;

/// `PowerUpIndex` (`item-classes-vitals.md` section 5): which power-up a `CPowerUpItemEntity`
/// child grants. `Strength` is kept for completeness even though no world places one
/// (`CStrengthItemEntity` is "not saved": [`effect_for_class`] never actually returns it from real
/// data, the same way `crate::entities`'s own `CPowerUpItemEntity` leaf never spawns from a
/// retail `.wld`).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PowerUpIndex {
    /// 0, never placed.
    Strength,
    /// 1.
    Speed,
    /// 2.
    Jump,
    /// 3.
    Damage,
    /// 4.
    Score,
    /// 5.
    Invulnerability,
    /// 6.
    Invisibility,
}

/// How many [`PowerUpIndex`] variants exist, for [`PlayerPickups`]'s fixed-size array.
pub(crate) const POWERUP_COUNT: usize = 7;

impl PowerUpIndex {
    /// Every variant, in `PowerUpIndex` order (`players-session-classes.md` section 7.1's own
    /// table) — `pub(crate)` so `crate::power_ups` (T09-049) can enumerate them for the HUD and
    /// for a timer array the same size as [`PlayerPickups::powerups_owned`].
    pub(crate) const ALL: [PowerUpIndex; POWERUP_COUNT] = [
        PowerUpIndex::Strength,
        PowerUpIndex::Speed,
        PowerUpIndex::Jump,
        PowerUpIndex::Damage,
        PowerUpIndex::Score,
        PowerUpIndex::Invulnerability,
        PowerUpIndex::Invisibility,
    ];

    /// This index's own array slot (`pub(crate)`, T09-049: shared with
    /// [`crate::power_ups::PowerUpTimers`], which keys its own end-time array the same way).
    pub(crate) fn slot(self) -> usize {
        Self::ALL
            .iter()
            .position(|&p| p == self)
            .expect("exhaustive")
    }
}

/// What a touched item's own leaf class would do (module docs): the class constructor's constant
/// facts, restated — never a record member for the size/ammo/weapon/power-up families (`size
/// classes carry a constant`, `crate::entities` module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ItemEffect {
    /// A health item: heals by `amount` (`item-classes-vitals.md` section 2's own table).
    Health {
        /// `en_slHealAmmount`.
        amount: f32,
        /// `en_bFillsAboveHalf` (module docs: read, not yet acted on — no deathmatch exists).
        fills_above_half: bool,
    },
    /// An armour item: adds `amount` (section 2's own table).
    Armor {
        /// `en_slShieldAmmount`.
        amount: f32,
        /// `en_bFillsAboveHalf`.
        fills_above_half: bool,
    },
    /// A treasure item: score only, no vitals effect (section 4).
    Treasure {
        /// `en_slMoney`.
        score: u32,
    },
    /// The extra life (section 4): one more life, plus a fixed score of 1,000.
    Life,
    /// A power-up (section 5): remembered on [`PlayerPickups`], timing/effects T09-049.
    PowerUp(PowerUpIndex),
    /// The generic story item/key (`item-classes.md` section 7): counted only, T09-049.
    Key,
    /// An ammunition item (`item-classes-ammo-weapons.md` section 2): grants `amount` of `kind`,
    /// capped at [`ammo_cap`].
    Ammo {
        /// The ammunition kind.
        kind: AmmoKind,
        /// `GetPickupAmount`'s own constant.
        amount: u32,
    },
    /// A weapon pickup (`weapon-pickups.md` sections 3-4): grants the weapon, then `ammo_amount`
    /// of `ammo_kind` (`None` for a weapon with no ammunition kind — none of the classes this
    /// module recognises today has one, but the shape allows it).
    Weapon {
        /// `WeaponIndex`.
        index: u16,
        /// The ammunition the pickup also grants, if any.
        ammo_kind: Option<AmmoKind>,
        /// `en_slAmmoQuantity`.
        ammo_amount: u32,
    },
    /// An ammunition pack (`item-classes-ammo-weapons.md` section 3): grants every entry of the
    /// list its record holds.
    AmmoPack {
        /// The quantity of each ammunition kind, by the data's `ai_aiAmmoIndex`.
        amounts: [u32; AMMO_INDICES],
    },
    /// The repair item (section 4): health for what the player rides. Last, so that what was saved before it still reads.
    Repair {
        /// `ep_slRepairAmount`, the record's own (`crate::entities` fills it in).
        amount: f32,
    },
    /// The combo weapons item (`weapon-pickups.md` section 5, T09-217): two weapons, each with its
    /// ammunition. No world places it, so the contents are the class's own defaults.
    ComboWeapons {
        /// The left and the right hand's `WeaponIndex`.
        weapons: [u16; 2],
        /// The ammunition of each.
        kinds: [AmmoKind; 2],
        /// How much of it the item gives.
        amounts: [u32; 2],
    },
}

/// What a repair item gives when its record does not say (`ep_slRepairAmount`; the data's own say 250).
pub const REPAIR_AMOUNT: f32 = 100.0;

/// What a repair item of `amount` leaves of a ride's `health`, and what the pickup is worth; `None` for a whole ride
/// or a destroyed one (`item-classes-vitals.md` section 4, T09-321).
#[must_use]
pub fn repairs(amount: f32, health: f32, max: f32) -> Option<(f32, PickedUp)> {
    (health > 0.0 && health < max).then(|| {
        let mended = (health + amount.max(0.0)).min(max);
        let picked = PickedUp {
            effect: ItemEffect::Repair { amount },
            score: amount.max(0.0).round() as u32,
            full: mended >= max,
        };
        (mended, picked)
    })
}

/// How many values `ai_aiAmmoIndex` has.
pub const AMMO_INDICES: usize = 12;

/// The ammunition kind of a data `ai_aiAmmoIndex`; `None` for the blades and what is none.
#[must_use]
pub fn ammo_of_index(index: usize) -> Option<AmmoKind> {
    use AmmoKind::{
        Bullets, CannonBalls, Grenades, HandGrenades, Klodovik, Napalm, Plasma, Rockets,
        SeriousBombs, Shells, SniperBullets,
    };
    [
        Bullets,
        CannonBalls,
        Grenades,
        HandGrenades,
        Klodovik,
        Plasma,
        Rockets,
        SeriousBombs,
        Shells,
        SniperBullets,
        Napalm,
    ]
    .get(index.checked_sub(1)?)
    .copied()
}

/// The [`ItemEffect`] a spawned item's own leaf class name would have (module docs' own
/// restatement of the specs' per-class tables). `None` for a class this slice does not recognise
/// at all — `crate::entities::GameplayWorld` then never tracks that entity as a pickup.
#[must_use]
pub fn effect_for_class(name: &str) -> Option<ItemEffect> {
    use AmmoKind::{
        Bullets, CannonBalls, Grenades, HandGrenades, Klodovik, Napalm, Plasma, Rockets,
        SeriousBombs, Shells, SniperBullets,
    };
    use ItemEffect::{Ammo, Armor, Health, Key, Life, PowerUp, Treasure, Weapon};
    use PowerUpIndex::{Damage, Invisibility, Invulnerability, Jump, Score, Speed, Strength};

    Some(match name {
        // Health (`item-classes-vitals.md` section 2).
        "SHealthItemXSEntity" => Health {
            amount: 5.0,
            fills_above_half: true,
        },
        "SHealthItemSEntity" => Health {
            amount: 10.0,
            fills_above_half: false,
        },
        "SHealthItemMEntity" => Health {
            amount: 25.0,
            fills_above_half: false,
        },
        "SHealthItemLEntity" => Health {
            amount: 50.0,
            fills_above_half: false,
        },
        "SHealthItemXLEntity" => Health {
            amount: 100.0,
            fills_above_half: true,
        },
        // Armor.
        "SArmorItemXSEntity" => Armor {
            amount: 5.0,
            fills_above_half: true,
        },
        "SArmorItemSEntity" => Armor {
            amount: 10.0,
            fills_above_half: false,
        },
        "SArmorItemMEntity" => Armor {
            amount: 25.0,
            fills_above_half: false,
        },
        "SArmorItemLEntity" => Armor {
            amount: 50.0,
            fills_above_half: false,
        },
        "SArmorItemXLEntity" => Armor {
            amount: 100.0,
            fills_above_half: false,
        },
        "CArmorItemXXLEntity" => Armor {
            amount: 200.0,
            fills_above_half: true,
        },
        // Treasure.
        "STreasureItemSEntity" => Treasure { score: 100 },
        "STreasureItemMEntity" => Treasure { score: 1_000 },
        "STreasureItemLEntity" => Treasure { score: 5_000 },
        // Extra life.
        "SLifeItemEntity" => Life,
        // The generic story item/key (`item-classes.md` section 7).
        "CGenericItemEntity" => Key,
        // Power-ups (`item-classes-vitals.md` section 5).
        "CPowerUpItemEntity" => PowerUp(Strength),
        "CSpeedPowerUpItemEntity" => PowerUp(Speed),
        "CSeriousJumpItemEntity" => PowerUp(Jump),
        "CSeriousDamageItemEntity" => PowerUp(Damage),
        "CSeriousScoreItemEntity" => PowerUp(Score),
        "CInvulnerabilityPowerUpItemEntity" => PowerUp(Invulnerability),
        "CInvisibilityPowerUpItemEntity" => PowerUp(Invisibility),
        // Ammunition (`item-classes-ammo-weapons.md` section 2).
        "SShellsItemEntity" => Ammo {
            kind: Shells,
            amount: 20,
        },
        "SRocketsItemEntity" => Ammo {
            kind: Rockets,
            amount: 8,
        },
        "SGrenadesItemEntity" => Ammo {
            kind: Grenades,
            amount: 10,
        },
        "SHandGrenadesItemEntity" => Ammo {
            kind: HandGrenades,
            amount: 6,
        },
        "SSniperBulletsItemEntity" => Ammo {
            kind: SniperBullets,
            amount: 5,
        },
        "SPlasmaItemEntity" => Ammo {
            kind: Plasma,
            amount: 50,
        },
        "SKlodovikItemEntity" => Ammo {
            kind: Klodovik,
            amount: 1,
        },
        "SBulletsItemEntity" => Ammo {
            kind: Bullets,
            amount: 100,
        },
        "SCannonBallsItemEntity" => Ammo {
            kind: CannonBalls,
            amount: 4,
        },
        // Weapon pickups (`item-classes-ammo-weapons.md` section 4 / `weapon-pickups.md`).
        "SAutoShotgunItemEntity" => Weapon {
            index: 2,
            ammo_kind: Some(Shells),
            ammo_amount: 10,
        },
        "SDoubleShotgunItemEntity" => Weapon {
            index: 3,
            ammo_kind: Some(Shells),
            ammo_amount: 20,
        },
        "SUziItemEntity" => Weapon {
            index: 4,
            ammo_kind: Some(Bullets),
            ammo_amount: 100,
        },
        "SMiniGunItemEntity" => Weapon {
            index: 5,
            ammo_kind: Some(Bullets),
            ammo_amount: 200,
        },
        "SRocketLauncherItemEntity" => Weapon {
            index: 6,
            ammo_kind: Some(Rockets),
            ammo_amount: 8,
        },
        "SGrenadeLauncherItemEntity" => Weapon {
            index: 7,
            ammo_kind: Some(Grenades),
            ammo_amount: 10,
        },
        "SPlasmaRifleItemEntity" => Weapon {
            index: 8,
            ammo_kind: Some(Plasma),
            ammo_amount: 50,
        },
        "SKlodovikGunItemEntity" => Weapon {
            index: 9,
            ammo_kind: Some(Klodovik),
            ammo_amount: 1,
        },
        "SCannonItemEntity" => Weapon {
            index: 10,
            ammo_kind: Some(CannonBalls),
            ammo_amount: 4,
        },
        "SSeriousBombItemEntity" => Weapon {
            index: SERIOUS_BOMB,
            ammo_kind: Some(SeriousBombs),
            ammo_amount: 1,
        },
        "SSniperItemEntity" => Weapon {
            index: 13,
            ammo_kind: Some(SniperBullets),
            ammo_amount: 5,
        },
        "SBeamGunItemEntity" => Weapon {
            index: 15,
            ammo_kind: Some(Plasma),
            ammo_amount: 50,
        },
        // The flamer pickup and the napalm ammunition (`item-classes-ammo-weapons.md` sections 2
        // and 4): no world places them, a thrown tool makes them (T09-302).
        "CFlamerItemEntity" => Weapon {
            index: 16,
            ammo_kind: Some(Napalm),
            ammo_amount: 200,
        },
        "CNapalmItemEntity" => Ammo {
            kind: Napalm,
            amount: 50,
        },
        // The pack's contents are its record's (`crate::entities` fills them in).
        // Uzi and rocket launcher, what the class is made with.
        "CComboWeaponsItemEntity" => ItemEffect::ComboWeapons {
            weapons: [4, 6],
            kinds: [Bullets, Rockets],
            amounts: [100, 30],
        },
        "SAmmoPackItemEntity" => ItemEffect::AmmoPack {
            amounts: [0; AMMO_INDICES],
        },
        "CRepairItemEntity" => ItemEffect::Repair {
            amount: REPAIR_AMOUNT,
        },
        _ => return None,
    })
}

/// The player's own record of pickups that are not health/armour/ammunition/weapons (module
/// docs): keys, which power-ups have been taken at least once, extra lives and the running
/// pickup score. A death takes it back to how it was when the chapter began
/// ([`crate::play::PlaySession`], T09-209).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerPickups {
    keys: u32,
    powerups_owned: [bool; POWERUP_COUNT],
    lives: u32,
    score: u32,
}

impl PlayerPickups {
    /// Nothing picked up yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many generic/key items have been taken.
    #[must_use]
    pub const fn keys(&self) -> u32 {
        self.keys
    }

    /// How many extra lives have been taken (`item-classes-vitals.md` section 4: this slice adds
    /// one life to this one tracked player only, not every one of "17 player slots" — there is
    /// only ever one here).
    #[must_use]
    pub const fn lives(&self) -> u32 {
        self.lives
    }

    /// Whether `index` has been taken at least once (no timing: T09-049).
    #[must_use]
    pub fn has_powerup(&self, index: PowerUpIndex) -> bool {
        self.powerups_owned[index.slot()]
    }

    /// The running pickup score (module docs: not the "serious score"/extra-life-threshold
    /// system, item-classes-vitals.md section 4, which stays open).
    #[must_use]
    pub const fn score(&self) -> u32 {
        self.score
    }

    /// Count the score of a pickup [`try_apply`] does not make itself (a repair).
    pub(crate) fn add_score(&mut self, score: u32) {
        self.score += score;
    }
}

/// What [`try_apply`] granted for one touched item, for a caller to log or show on the HUD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickedUp {
    /// The effect that was applied.
    pub effect: ItemEffect,
    /// The score it added (`item-classes.md` section 5 rule 7).
    pub score: u32,
    /// Whether the item would not be needed again: the player's health, armour or ammunition of its kind
    /// is now at its cap (T09-491). The original asks the item once more after the pickup, and its
    /// "picked up" line then says "full" instead of the amount (`CItemPickedHudElement::OnItemPicked`).
    pub full: bool,
}

/// The pickup test and effect in one (module docs): `None` leaves the item in the world exactly
/// as the original's `IsNeeded` false does (section 5 rule 1); `Some` grants the effect and adds
/// its own score to `pickups` — the caller (`crate::entities::GameplayWorld::collect_pickups`) is
/// then the one that actually removes the entity, once it knows every touched item's own outcome.
///
/// `weapons` is `None` exactly when the caller has no [`PlayerWeapons`] to grant an ammunition or
/// weapon pickup into yet (`crate::play::PlaySession` does not own one, module docs of
/// `crate::weapon_switch`): an [`ItemEffect::Ammo`]/[`ItemEffect::Weapon`] is then left untouched
/// for a later tick that does supply one, not refused — the two are different outcomes a caller
/// that only cares about "was it removed" cannot tell apart from the return value alone, but both
/// correctly leave the item right where it was.
#[must_use]
pub fn try_apply(
    effect: ItemEffect,
    vitals: &mut PlayerVitals,
    pickups: &mut PlayerPickups,
    weapons: Option<&mut PlayerWeapons>,
) -> Option<PickedUp> {
    let mut full = false;
    let score = match effect {
        ItemEffect::Health { amount, .. } => {
            if vitals.health() >= MAX_HEALTH {
                return None;
            }
            vitals.heal(amount);
            full = vitals.health() >= MAX_HEALTH;
            amount.max(0.0).round() as u32
        }
        ItemEffect::Armor { amount, .. } => {
            if vitals.armor() >= MAX_ARMOR {
                return None;
            }
            vitals.add_armor(amount);
            full = vitals.armor() >= MAX_ARMOR;
            amount.max(0.0).round() as u32
        }
        ItemEffect::Treasure { score } => score,
        ItemEffect::Repair { .. } => return None,
        ItemEffect::Life => {
            pickups.lives += 1;
            LIFE_SCORE
        }
        ItemEffect::PowerUp(index) => {
            pickups.powerups_owned[index.slot()] = true;
            POWERUP_SCORE
        }
        ItemEffect::Key => {
            pickups.keys += 1;
            0
        }
        ItemEffect::Ammo { kind, amount } => {
            let weapons = weapons?;
            let inventory = weapons.ammo_mut();
            let cap = ammo_cap(kind);
            inventory.set_cap(kind, cap);
            if inventory.count(kind) >= inventory.cap(kind) {
                return None;
            }
            inventory.add(kind, amount);
            full = inventory.count(kind) >= inventory.cap(kind);
            AMMO_SCORE
        }
        // Always needed (section 3).
        ItemEffect::AmmoPack { amounts } => {
            let inventory = weapons?.ammo_mut();
            for (index, &amount) in amounts.iter().enumerate() {
                if let Some(kind) = ammo_of_index(index).filter(|_| amount > 0) {
                    inventory.set_cap(kind, ammo_cap(kind));
                    inventory.add(kind, amount);
                }
            }
            PACK_SCORE
        }
        ItemEffect::Weapon {
            index,
            ammo_kind,
            ammo_amount,
        } => {
            let weapons = weapons?;
            // The serious bomb's `IsNeeded` asks only about its ammunition, owned or not.
            if index == SERIOUS_BOMB || weapons.owned().contains(index) {
                // `IsNeeded` once already owned: only while its own ammunition is below the cap
                // (`weapon-pickups.md` section 4); a weapon with no ammunition kind is then never
                // needed a second time.
                let kind = ammo_kind?;
                let cap = ammo_cap(kind);
                let inventory = weapons.ammo_mut();
                inventory.set_cap(kind, cap);
                if inventory.count(kind) >= inventory.cap(kind) {
                    return None;
                }
            }
            weapons.receive_weapon(index);
            if let Some(kind) = ammo_kind {
                let inventory = weapons.ammo_mut();
                inventory.set_cap(kind, ammo_cap(kind));
                inventory.add(kind, ammo_amount);
            }
            WEAPON_SCORE
        }
        // Always needed. Neither weapon is switched to, and no timed mode starts (the data's
        // setting lets the player choose).
        ItemEffect::ComboWeapons {
            weapons: given,
            kinds,
            amounts,
        } => {
            let weapons = weapons?;
            for ((index, kind), amount) in given.into_iter().zip(kinds).zip(amounts) {
                weapons.give_weapon(index);
                let inventory = weapons.ammo_mut();
                inventory.set_cap(kind, ammo_cap(kind));
                inventory.add(kind, amount);
            }
            WEAPON_SCORE
        }
    };
    pickups.score += score;
    Some(PickedUp {
        effect,
        score,
        full,
    })
}

/// The two ends of the straight part of `hull` on an item placed by `model_transform`: the
/// hull is everything within its radius of the line between them (one point: a ball).
#[must_use]
pub fn item_hull_axis(model_transform: Mat4, hull: &Hull) -> (Vec3, Vec3) {
    let middle = (hull.bottom + hull.top) * 0.5;
    let half = ((hull.top - hull.bottom) * 0.5 - hull.radius).max(0.0);
    let at = |height: f32| model_transform.transform_point3(Vec3::Y * height);
    (at(middle - half), at(middle + half))
}

/// The bit of seat `slot` in an item's "taken" mask (T09-052): one bit per seat, up to
/// [`crate::coop::MAX_PLAYERS`] seats. A seat out of range has no bit (0).
#[must_use]
pub const fn seat_bit(slot: u32) -> u8 {
    if slot < 8 { 1 << slot } else { 0 }
}

/// Whether the item with the "taken" mask `taken` is hidden for seat `slot`.
#[must_use]
pub const fn taken_by(taken: u8, slot: u32) -> bool {
    taken & seat_bit(slot) != 0
}

impl ItemEffect {
    /// Whether this is the pickup of the Serious Bomb.
    #[must_use]
    pub fn is_serious_bomb(&self) -> bool {
        matches!(self, Self::Weapon { index, .. } if *index == SERIOUS_BOMB)
    }
}

/// Whether a co-op pickup of this effect stays for the other seats when one took it (T09-052,
/// `docs/re/item-classes.md` section 5 rules 4 and 5): `rules` is the session's, `None` for a
/// session of one seat (the item is then simply gone). Weapons, ammunition and health/armour
/// follow their three options; the classes whose record says "only the first player picks"
/// (treasure, the extra life, the story item, serious damage and jump, the serious bomb) always go
/// for everybody; the other power-ups stay (the record's flag is 0 for every placed one).
#[must_use]
pub fn stays_for_others(effect: &ItemEffect, rules: Option<&crate::coop_rules::CoopRules>) -> bool {
    use crate::coop_rules::PickupKind;
    let Some(rules) = rules else {
        return false;
    };
    match effect {
        ItemEffect::Health { .. } | ItemEffect::Armor { .. } => {
            rules.pickup_stays(PickupKind::HealthArmor)
        }
        ItemEffect::Ammo { .. } | ItemEffect::AmmoPack { .. } => {
            rules.pickup_stays(PickupKind::Ammo)
        }
        ItemEffect::Weapon { ammo_kind, .. } => {
            *ammo_kind != Some(AmmoKind::SeriousBombs) && rules.pickup_stays(PickupKind::Weapon)
        }
        ItemEffect::ComboWeapons { .. } => rules.pickup_stays(PickupKind::Weapon),
        ItemEffect::PowerUp(index) => !matches!(index, PowerUpIndex::Damage | PowerUpIndex::Jump),
        ItemEffect::Treasure { .. }
        | ItemEffect::Life
        | ItemEffect::Key
        | ItemEffect::Repair { .. } => false,
    }
}

/// Whether `player`'s hull touches the pickup hull of an item placed by `model_transform`
/// (module docs).
#[must_use]
pub fn touches_item(model_transform: Mat4, hull: &Hull, player: &PlayerHull) -> bool {
    let (a, b) = item_hull_axis(model_transform, hull);
    if !(a.is_finite() && b.is_finite()) {
        return false;
    }
    // The distance to the player's axis (a convex body) falls and then rises along the item's.
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    if a != b {
        for _ in 0..NEAREST_STEPS {
            let third = (high - low) / 3.0;
            let (first, second) = (low + third, high - third);
            if player.axis_distance(a.lerp(b, first)) <= player.axis_distance(a.lerp(b, second)) {
                high = second;
            } else {
                low = first;
            }
        }
    }
    player.touches_sphere(a.lerp(b, (low + high) * 0.5), hull.radius)
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
