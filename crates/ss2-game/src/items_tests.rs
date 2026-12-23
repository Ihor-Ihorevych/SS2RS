use super::*;
use crate::player_hull::PlayerHull;
use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons};
use ss2_vfs::MemoryVfs;

fn vitals(health: f32, armor: f32) -> PlayerVitals {
    PlayerVitals::spawn(health, armor)
}

// ---- health and armour (`item-classes-vitals.md` section 2-3) -------------------------------

#[test]
fn health_items_heal_by_their_own_class_amount() {
    for (name, amount) in [
        ("SHealthItemXSEntity", 5.0),
        ("SHealthItemSEntity", 10.0),
        ("SHealthItemMEntity", 25.0),
        ("SHealthItemLEntity", 50.0),
        ("SHealthItemXLEntity", 100.0),
    ] {
        let effect = effect_for_class(name).unwrap();
        let mut v = vitals(50.0, 0.0);
        let mut pickups = PlayerPickups::new();
        let picked = try_apply(effect, &mut v, &mut pickups, None).unwrap();
        assert_eq!(v.health(), 50.0 + amount, "{name}");
        assert_eq!(
            picked.score, amount as u32,
            "{name}'s score is its own amount"
        );
    }
}

#[test]
fn armor_items_add_by_their_own_class_amount() {
    for (name, amount) in [
        ("SArmorItemXSEntity", 5.0_f32),
        ("SArmorItemSEntity", 10.0),
        ("SArmorItemMEntity", 25.0),
        ("SArmorItemLEntity", 50.0),
        ("SArmorItemXLEntity", 100.0),
        ("CArmorItemXXLEntity", 200.0),
    ] {
        let effect = effect_for_class(name).unwrap();
        let mut v = vitals(100.0, 0.0);
        let mut pickups = PlayerPickups::new();
        let picked = try_apply(effect, &mut v, &mut pickups, None).unwrap();
        assert_eq!(v.armor(), amount.min(MAX_ARMOR), "{name}");
        assert_eq!(picked.score, amount as u32, "{name}");
    }
}

#[test]
fn health_and_armor_are_refused_at_the_cap_and_the_item_stays() {
    let mut v = vitals(MAX_HEALTH, MAX_ARMOR);
    let mut pickups = PlayerPickups::new();
    let health = effect_for_class("SHealthItemLEntity").unwrap();
    let armor = effect_for_class("SArmorItemLEntity").unwrap();
    assert_eq!(
        try_apply(health, &mut v, &mut pickups, None),
        None,
        "already at the health cap"
    );
    assert_eq!(
        try_apply(armor, &mut v, &mut pickups, None),
        None,
        "already at the armor cap"
    );
    assert_eq!((v.health(), v.armor()), (MAX_HEALTH, MAX_ARMOR));
    assert_eq!(pickups.score(), 0, "a refused pickup adds no score");
}

#[test]
fn single_player_s_own_test_vectors_from_item_classes_vitals_md() {
    // "the same pickup at health 30 gives 55 (no half rule); at 95 gives 100 (clamp); at 100
    // IsNeeded is false and the player does not take it" — using a health M (25) pickup.
    let m = effect_for_class("SHealthItemMEntity").unwrap();
    let mut pickups = PlayerPickups::new();

    let mut v = vitals(30.0, 0.0);
    try_apply(m, &mut v, &mut pickups, None).unwrap();
    assert_eq!(v.health(), 55.0);

    // This slice's own ceiling is 200 (`crate::player` module docs' own `MAX_HEALTH`, not the
    // spec page's illustrative 100), so 95 + 25 is not clamped.
    let mut v = vitals(95.0, 0.0);
    try_apply(m, &mut v, &mut pickups, None).unwrap();
    assert_eq!(v.health(), 120.0);

    let mut v = vitals(MAX_HEALTH, 0.0);
    assert_eq!(
        try_apply(m, &mut v, &mut pickups, None),
        None,
        "not needed at the cap"
    );
}

// ---- treasure, life, power-ups, keys (`item-classes-vitals.md` sections 4-5) -----------------

#[test]
fn treasure_scores_its_own_amount_and_has_no_vitals_effect() {
    for (name, score) in [
        ("STreasureItemSEntity", 100),
        ("STreasureItemMEntity", 1_000),
        ("STreasureItemLEntity", 5_000),
    ] {
        let effect = effect_for_class(name).unwrap();
        let mut v = vitals(100.0, 50.0);
        let mut pickups = PlayerPickups::new();
        let picked = try_apply(effect, &mut v, &mut pickups, None).unwrap();
        assert_eq!(picked.score, score, "{name}");
        assert_eq!(
            (v.health(), v.armor()),
            (100.0, 50.0),
            "{name}: no vitals effect"
        );
        assert_eq!(pickups.score(), score);
    }
}

#[test]
fn treasure_is_always_needed_even_at_full_health() {
    // Unlike health/armour, a treasure pickup has no `IsNeeded` override at all.
    let t = effect_for_class("STreasureItemSEntity").unwrap();
    let mut v = vitals(MAX_HEALTH, MAX_ARMOR);
    let mut pickups = PlayerPickups::new();
    assert!(try_apply(t, &mut v, &mut pickups, None).is_some());
}

#[test]
fn an_extra_life_adds_one_life_and_scores_1000() {
    let life = effect_for_class("SLifeItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let picked = try_apply(life, &mut v, &mut pickups, None).unwrap();
    assert_eq!(picked.score, 1_000);
    assert_eq!(pickups.lives(), 1);
    let _ = try_apply(life, &mut v, &mut pickups, None).unwrap();
    assert_eq!(pickups.lives(), 2, "always needed, like treasure");
}

#[test]
fn every_power_up_is_remembered_and_scores_50() {
    for (name, index) in [
        ("CPowerUpItemEntity", PowerUpIndex::Strength),
        ("CSpeedPowerUpItemEntity", PowerUpIndex::Speed),
        ("CSeriousJumpItemEntity", PowerUpIndex::Jump),
        ("CSeriousDamageItemEntity", PowerUpIndex::Damage),
        ("CSeriousScoreItemEntity", PowerUpIndex::Score),
        (
            "CInvulnerabilityPowerUpItemEntity",
            PowerUpIndex::Invulnerability,
        ),
        ("CInvisibilityPowerUpItemEntity", PowerUpIndex::Invisibility),
    ] {
        let effect = effect_for_class(name).unwrap();
        let mut v = vitals(100.0, 0.0);
        let mut pickups = PlayerPickups::new();
        assert!(!pickups.has_powerup(index), "{name}: not owned yet");
        let picked = try_apply(effect, &mut v, &mut pickups, None).unwrap();
        assert_eq!(picked.score, 50, "{name}");
        assert!(pickups.has_powerup(index), "{name}: now owned");
    }
}

#[test]
fn a_power_up_can_always_be_taken_again_even_while_already_owned() {
    let jump = effect_for_class("CSeriousJumpItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    try_apply(jump, &mut v, &mut pickups, None).unwrap();
    assert!(try_apply(jump, &mut v, &mut pickups, None).is_some());
    assert_eq!(pickups.score(), 100);
}

#[test]
fn the_generic_item_key_is_counted_and_scores_nothing() {
    let key = effect_for_class("CGenericItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let picked = try_apply(key, &mut v, &mut pickups, None).unwrap();
    assert_eq!(picked.score, 0);
    assert_eq!(pickups.keys(), 1);
    assert_eq!(pickups.score(), 0);
}

// ---- ammunition (`item-classes-ammo-weapons.md` section 2) -----------------------------------

fn empty_weapons() -> PlayerWeapons {
    let vfs = MemoryVfs::from_files([]).unwrap();
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    // Index 999: no weapon loads, so construction leaves nothing held — fine, this helper only
    // wants the `ammo_mut()` inventory, not a working held weapon.
    PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        999,
        &mut cache,
        &vfs,
    )
}

#[test]
fn ammo_items_grant_their_own_kind_and_amount_capped() {
    for (name, kind, amount) in [
        ("SShellsItemEntity", AmmoKind::Shells, 20),
        ("SRocketsItemEntity", AmmoKind::Rockets, 8),
        ("SGrenadesItemEntity", AmmoKind::Grenades, 10),
        ("SHandGrenadesItemEntity", AmmoKind::HandGrenades, 6),
        ("SSniperBulletsItemEntity", AmmoKind::SniperBullets, 5),
        ("SPlasmaItemEntity", AmmoKind::Plasma, 50),
        ("SKlodovikItemEntity", AmmoKind::Klodovik, 1),
    ] {
        let effect = effect_for_class(name).unwrap();
        let mut v = vitals(100.0, 0.0);
        let mut pickups = PlayerPickups::new();
        let mut weapons = empty_weapons();
        let picked = try_apply(effect, &mut v, &mut pickups, Some(&mut weapons)).unwrap();
        assert_eq!(weapons.ammo().count(kind), amount, "{name}");
        assert_eq!(picked.score, 5, "{name}: ammunition scores 5");
    }
}

#[test]
fn an_ammo_pickup_is_left_in_the_world_with_no_weapons_supplied() {
    let effect = effect_for_class("SRocketsItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    assert_eq!(try_apply(effect, &mut v, &mut pickups, None), None);
}

#[test]
fn ammo_is_refused_once_at_the_cap() {
    let effect = effect_for_class("SRocketsItemEntity").unwrap(); // cap 50
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    weapons
        .ammo_mut()
        .set_cap(AmmoKind::Rockets, ammo_cap(AmmoKind::Rockets));
    weapons.ammo_mut().add(AmmoKind::Rockets, 50);
    assert_eq!(
        try_apply(effect, &mut v, &mut pickups, Some(&mut weapons)),
        None,
        "49 rockets is needed, 50 (the cap) is not"
    );
    assert_eq!(weapons.ammo().count(AmmoKind::Rockets), 50);
}

// ---- the "full" form of the pickup line (T09-491) ---------------------------------------------

#[test]
fn a_pickup_that_fills_health_armour_or_ammunition_is_marked_full() {
    let mut pickups = PlayerPickups::new();
    // Health: 25 at 190 takes it to the cap of 200 (the cap is 200, not 100); 25 at 100 does not.
    let health = effect_for_class("SHealthItemMEntity").unwrap();
    let mut v = vitals(190.0, 0.0);
    assert!(try_apply(health, &mut v, &mut pickups, None).unwrap().full);
    let mut v = vitals(100.0, 0.0);
    assert!(!try_apply(health, &mut v, &mut pickups, None).unwrap().full);
    // Armour the same way, 50 at 160 against 50 at 100.
    let armor = effect_for_class("SArmorItemLEntity").unwrap();
    let mut v = vitals(100.0, 160.0);
    assert!(try_apply(armor, &mut v, &mut pickups, None).unwrap().full);
    let mut v = vitals(100.0, 100.0);
    assert!(!try_apply(armor, &mut v, &mut pickups, None).unwrap().full);
    // Ammunition: the pickup that brings the count to its cap.
    let rockets = effect_for_class("SRocketsItemEntity").unwrap(); // 8 of a cap of 50
    let mut weapons = empty_weapons();
    weapons
        .ammo_mut()
        .set_cap(AmmoKind::Rockets, ammo_cap(AmmoKind::Rockets));
    let mut v = vitals(100.0, 0.0);
    weapons.ammo_mut().add(AmmoKind::Rockets, 40);
    let first = try_apply(rockets, &mut v, &mut pickups, Some(&mut weapons)).unwrap();
    assert_eq!(weapons.ammo().count(AmmoKind::Rockets), 48);
    assert!(!first.full, "48 of 50 is not full");
    let second = try_apply(rockets, &mut v, &mut pickups, Some(&mut weapons)).unwrap();
    assert_eq!(weapons.ammo().count(AmmoKind::Rockets), 50);
    assert!(second.full, "the cap is reached");
}

#[test]
fn a_treasure_is_never_full() {
    let mut pickups = PlayerPickups::new();
    let mut v = vitals(200.0, 200.0);
    let treasure = effect_for_class("STreasureItemLEntity").unwrap();
    assert!(
        !try_apply(treasure, &mut v, &mut pickups, None)
            .unwrap()
            .full
    );
}

// ---- weapon pickups (`weapon-pickups.md` sections 3-4) ---------------------------------------

#[test]
fn a_weapon_pickup_grants_the_weapon_and_its_own_ammo() {
    let uzi = effect_for_class("SUziItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    assert!(!weapons.owned().contains(4));
    let picked = try_apply(uzi, &mut v, &mut pickups, Some(&mut weapons)).unwrap();
    assert!(weapons.owned().contains(4));
    assert_eq!(weapons.ammo().count(AmmoKind::Bullets), 100);
    assert_eq!(picked.score, 100);
}

#[test]
fn a_weapon_already_owned_is_needed_only_while_its_ammo_is_below_the_cap() {
    let uzi = effect_for_class("SUziItemEntity").unwrap(); // index 4, Bullets, cap 1000
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    weapons.receive_weapon(4);
    weapons
        .ammo_mut()
        .set_cap(AmmoKind::Bullets, ammo_cap(AmmoKind::Bullets));
    weapons.ammo_mut().add(AmmoKind::Bullets, 1000); // already at the cap
    assert_eq!(
        try_apply(uzi, &mut v, &mut pickups, Some(&mut weapons)),
        None,
        "owned, ammo already at the cap: not needed"
    );
    // Below the cap, then it is needed again.
    *weapons.ammo_mut() = {
        let mut inv = crate::weapon_data::Inventory::new();
        inv.set_cap(AmmoKind::Bullets, 1000);
        inv.add(AmmoKind::Bullets, 999);
        inv
    };
    assert!(try_apply(uzi, &mut v, &mut pickups, Some(&mut weapons)).is_some());
    assert_eq!(weapons.ammo().count(AmmoKind::Bullets), 1000);
}

#[test]
fn a_weapon_pickup_with_no_weapons_supplied_is_left_in_the_world() {
    let uzi = effect_for_class("SUziItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    assert_eq!(try_apply(uzi, &mut v, &mut pickups, None), None);
}

/// The cannon, the serious bomb, bullets and cannon balls (T09-165: `3_4_chans_palace` waits for
/// its cannon to be taken).
#[test]
fn the_cannon_the_bomb_and_their_ammunition_are_pickups() {
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    for name in [
        "SCannonItemEntity",
        "SCannonBallsItemEntity",
        "SBulletsItemEntity",
        "SSeriousBombItemEntity",
    ] {
        let effect = effect_for_class(name).unwrap();
        assert!(try_apply(effect, &mut v, &mut pickups, Some(&mut weapons)).is_some());
    }
    assert!(weapons.owned().contains(10) && weapons.owned().contains(11));
    assert_eq!(weapons.ammo().count(AmmoKind::CannonBalls), 8);
    assert_eq!(weapons.ammo().count(AmmoKind::Bullets), 100);
    assert_eq!(weapons.ammo().count(AmmoKind::SeriousBombs), 1);
}

/// T09-302: the flamer pickup (a thrown tool makes it) gives the flamer and its napalm, the napalm
/// pickup its 50.
#[test]
fn the_flamer_and_the_napalm_are_pickups() {
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    let flamer = effect_for_class("CFlamerItemEntity").unwrap();
    assert!(try_apply(flamer, &mut v, &mut pickups, Some(&mut weapons)).is_some());
    assert!(weapons.owned().contains(16));
    assert_eq!(weapons.ammo().count(AmmoKind::Napalm), 200);
    let napalm = effect_for_class("CNapalmItemEntity").unwrap();
    assert!(try_apply(napalm, &mut v, &mut pickups, Some(&mut weapons)).is_some());
    assert_eq!(weapons.ammo().count(AmmoKind::Napalm), 250);
}

#[test]
fn a_serious_bomb_is_not_needed_at_the_cap_even_by_a_player_without_the_weapon() {
    let bomb = effect_for_class("SSeriousBombItemEntity").unwrap();
    let mut v = vitals(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = empty_weapons();
    let cap = ammo_cap(AmmoKind::SeriousBombs);
    weapons.ammo_mut().set_cap(AmmoKind::SeriousBombs, cap);
    weapons.ammo_mut().add(AmmoKind::SeriousBombs, cap);
    assert_eq!(
        try_apply(bomb, &mut v, &mut pickups, Some(&mut weapons)),
        None
    );
    assert!(!weapons.owned().contains(11));
}

// ---- unrecognised classes ---------------------------------------------------------------------

#[test]
fn a_class_that_is_no_item_has_no_effect() {
    assert_eq!(effect_for_class("NotAClassAtAll"), None);
}

/// `item-classes-ammo-weapons.md` section 3: a pack gives every entry of its list.
#[test]
fn an_ammo_pack_gives_every_entry_of_its_list() {
    let mut amounts = [0; AMMO_INDICES];
    amounts[1] = 300; // bullets
    amounts[9] = 100; // shells
    let (mut vitals, mut pickups) = (vitals(100.0, 0.0), PlayerPickups::new());
    let mut weapons = empty_weapons();
    let picked = try_apply(
        ItemEffect::AmmoPack { amounts },
        &mut vitals,
        &mut pickups,
        Some(&mut weapons),
    )
    .expect("always needed");
    assert_eq!(picked.score, 30);
    assert_eq!(weapons.ammo_mut().count(AmmoKind::Bullets), 300);
    assert_eq!(weapons.ammo_mut().count(AmmoKind::Shells), 100);
    assert_eq!(weapons.ammo_mut().count(AmmoKind::Rockets), 0);
}

// ---- determinism ------------------------------------------------------------------------------

#[test]
fn applying_the_same_sequence_of_effects_is_deterministic() {
    let run = || {
        let mut v = vitals(50.0, 20.0);
        let mut pickups = PlayerPickups::new();
        let mut weapons = empty_weapons();
        let mut trace = Vec::new();
        for name in [
            "SHealthItemMEntity",
            "SArmorItemSEntity",
            "STreasureItemMEntity",
            "SRocketsItemEntity",
            "SUziItemEntity",
            "CSeriousJumpItemEntity",
            "CGenericItemEntity",
            "SLifeItemEntity",
        ] {
            let effect = effect_for_class(name).unwrap();
            let picked = try_apply(effect, &mut v, &mut pickups, Some(&mut weapons));
            trace.push(picked.map(|p| p.score));
        }
        (
            trace,
            v.health(),
            v.armor(),
            pickups.score(),
            pickups.keys(),
            pickups.lives(),
            weapons.ammo().count(AmmoKind::Rockets),
            weapons.owned().contains(4),
        )
    };
    assert_eq!(run(), run());
}

// ---- the touch ------------------------------------------------------------------------------

/// Whether `player` touches a class item placed by `item`.
fn touches(item: Mat4, player: &PlayerHull) -> bool {
    touches_item(item, &STANDARD_ITEM_HULL, player)
}

/// The placement of an item lying at `at`, upright.
fn lying_at(at: Vec3) -> Mat4 {
    Mat4::from_translation(at)
}

#[test]
fn an_item_on_the_floor_is_touched_by_a_player_walking_over_it() {
    let item = lying_at(Vec3::ZERO);
    assert_eq!(
        item_hull_axis(item, &STANDARD_ITEM_HULL),
        (Vec3::Y, Vec3::Y)
    );
    // Right on it, and up to the two radii beside it.
    assert!(touches(item, &PlayerHull::standing(Vec3::ZERO)));
    assert!(touches(
        item,
        &PlayerHull::standing(Vec3::new(1.44, 0.0, 0.0))
    ));
    assert!(!touches(
        item,
        &PlayerHull::standing(Vec3::new(1.46, 0.0, 0.0))
    ));
    // Crouched too.
    assert!(touches(item, &PlayerHull::posed(Vec3::ZERO, true)));
    assert!(!touches(
        item,
        &PlayerHull::standing(Vec3::new(f32::NAN, 0.0, 0.0))
    ));
}

#[test]
fn an_item_in_the_air_is_touched_up_to_the_player_s_own_height() {
    let at = |y: f32| lying_at(Vec3::new(0.0, y, 0.0));
    let standing = PlayerHull::standing(Vec3::ZERO);
    assert!(touches(at(1.97), &standing));
    assert!(!touches(at(1.99), &standing));
    // A crouched player is shorter.
    let crouched = PlayerHull::posed(Vec3::ZERO, true);
    assert!(touches(at(1.34), &crouched));
    assert!(!touches(at(1.36), &crouched));
    // Under the floor the player stands on: the item's hull reaches 2 m up from its origin.
    assert!(touches(at(-1.9), &standing));
    assert!(!touches(at(-2.1), &standing));
}

#[test]
fn the_hull_turns_with_the_item() {
    // Lying on its side, the ball is beside the origin, not above it.
    let item = Mat4::from_rotation_z(-std::f32::consts::FRAC_PI_2);
    let (centre, _) = item_hull_axis(item, &STANDARD_ITEM_HULL);
    assert!((centre - Vec3::X).length() < 1e-5);
}

#[test]
fn a_long_narrow_hull_is_touched_along_its_whole_length() {
    // A key's hull: 1 m across, 2 m long, on the floor.
    let key = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    let item = lying_at(Vec3::ZERO);
    let beside = |x: f32| PlayerHull::standing(Vec3::new(x, 0.0, 0.0));
    assert!(touches_item(item, &key, &beside(0.94)));
    assert!(!touches_item(item, &key, &beside(0.96)));
    // Lying flat along x, it reaches further that way.
    let flat = Mat4::from_rotation_z(-std::f32::consts::FRAC_PI_2);
    assert!(touches_item(flat, &key, &beside(2.3)));
    assert!(!touches_item(flat, &key, &beside(2.5)));
}

#[test]
fn more_enemies_mean_more_ammunition() {
    let mut inventory = crate::weapon_data::Inventory::new();
    inventory.set_session_rules(3, false);
    inventory.set_cap(AmmoKind::Rockets, 50);
    inventory.add(AmmoKind::Rockets, 8);
    assert_eq!(inventory.count(AmmoKind::Rockets), 24);
    inventory.add(AmmoKind::Rockets, 100);
    assert_eq!(inventory.count(AmmoKind::Rockets), 150);
    // "Not set" (-1) is one.
    inventory.set_session_rules(-1, false);
    inventory.set_cap(AmmoKind::Rockets, 50);
    assert_eq!(inventory.count(AmmoKind::Rockets), 50);
}

#[test]
fn a_repair_mends_a_hurt_ride_up_to_its_most_and_nothing_else() {
    let (health, picked) = repairs(250.0, 100.0, 500.0).expect("hurt");
    assert_eq!((health, picked.score, picked.full), (350.0, 250, false));
    let (health, picked) = repairs(250.0, 400.0, 500.0).expect("hurt");
    assert_eq!((health, picked.full), (500.0, true));
    assert_eq!(repairs(250.0, 500.0, 500.0), None, "whole");
    assert_eq!(repairs(250.0, 0.0, 500.0), None, "destroyed");
}

#[test]
fn the_combo_weapons_item_gives_both_weapons_and_their_ammunition() {
    // T09-217, `weapon-pickups.md` section 5: the class's own contents, no auto-change.
    let effect = effect_for_class("CComboWeaponsItemEntity").expect("a known item");
    let mut vitals = PlayerVitals::default();
    let mut pickups = PlayerPickups::default();
    let mut weapons = empty_weapons();
    let held = weapons.current();
    let picked = try_apply(effect, &mut vitals, &mut pickups, Some(&mut weapons)).expect("taken");
    assert_eq!(picked.score, WEAPON_SCORE);
    for (index, kind, amount) in [(4, AmmoKind::Bullets, 100), (6, AmmoKind::Rockets, 30)] {
        assert!(weapons.owned().contains(index));
        assert_eq!(weapons.ammo().count(kind), amount);
    }
    assert_eq!(weapons.current(), held);
    // It is needed again while both are owned.
    assert!(try_apply(effect, &mut vitals, &mut pickups, Some(&mut weapons)).is_some());
    assert_eq!(weapons.ammo().count(AmmoKind::Bullets), 200);
}
