//! Data-gated tests (`ss2_testkit::require_game_data!()`, skip cleanly without `SS2_DATA_DIR`) plus
//! a few pure unit tests of [`Inventory`].

use super::*;
use crate::weapon_state::recoil_duration;

#[test]
fn an_empty_inventory_cannot_fire_a_kind_it_needs_until_filled() {
    let mut inv = Inventory::new();
    inv.set_cap(AmmoKind::Shells, 200);
    assert_eq!(inv.count(AmmoKind::Shells), 0);
    {
        let mut ammo = InventoryAmmo {
            inventory: &mut inv,
            kind: Some(AmmoKind::Shells),
            cost: 1,
        };
        assert!(!ammo.can_fire());
        assert!(!ammo.consume_shot());
    }
    inv.add(AmmoKind::Shells, 5);
    assert_eq!(inv.count(AmmoKind::Shells), 5);
    {
        let mut ammo = InventoryAmmo {
            inventory: &mut inv,
            kind: Some(AmmoKind::Shells),
            cost: 2,
        };
        assert!(ammo.can_fire());
        assert!(ammo.consume_shot());
        assert!(ammo.consume_shot());
    }
    assert_eq!(inv.count(AmmoKind::Shells), 1);
}

#[test]
fn a_kind_of_none_always_fires_and_spends_nothing() {
    let mut inv = Inventory::new();
    let mut ammo = InventoryAmmo {
        inventory: &mut inv,
        kind: None,
        cost: 0,
    };
    assert!(ammo.can_fire());
    assert!(ammo.consume_shot());
    assert!(ammo.consume_shot());
}

#[test]
fn adding_ammunition_clamps_at_the_cap() {
    let mut inv = Inventory::new();
    inv.set_cap(AmmoKind::Rockets, 50);
    inv.add(AmmoKind::Rockets, 1000);
    assert_eq!(inv.count(AmmoKind::Rockets), 50);
}

#[test]
fn lowering_the_cap_clamps_the_current_count_down() {
    let mut inv = Inventory::new();
    inv.set_cap(AmmoKind::Bullets, 1000);
    inv.add(AmmoKind::Bullets, 500);
    inv.set_cap(AmmoKind::Bullets, 100);
    assert_eq!(inv.count(AmmoKind::Bullets), 100);
}

#[test]
fn configure_inventory_sets_the_weapon_s_own_cap_and_is_a_no_op_for_no_ammo_kind() {
    let data = WeaponData {
        timing: WeaponTimingParams::default(),
        ammo_kind: Some(AmmoKind::Rockets),
        ammo_cap: 50,
        ammo_cost: 1,
        fuse_duration: None,
        double_fire_delay: 0.0,
    };
    let mut inv = Inventory::new();
    data.configure_inventory(&mut inv);
    assert_eq!(inv.cap(AmmoKind::Rockets), 50);

    let colt = WeaponData {
        timing: WeaponTimingParams::default(),
        ammo_kind: None,
        ammo_cap: 0,
        ammo_cost: 0,
        fuse_duration: None,
        double_fire_delay: 0.0,
    };
    let mut inv2 = Inventory::new();
    colt.configure_inventory(&mut inv2);
    // No kind to touch; every cap stays 0.
    for kind in AmmoKind::ALL {
        assert_eq!(inv2.cap(kind), 0);
    }
}

#[test]
fn the_shared_cap_table_matches_every_weapon_s_own_cap() {
    // `ammo_cap` (T09-016) restates `docs/re/players-session-classes.md` section 7.3's table;
    // every `WEAPON_FIXED` entry that names a kind must agree with it (the two sources describe
    // the same numbers, `docs/re/item-classes-ammo-weapons.md`'s own cross-check).
    for fixed in WEAPON_FIXED {
        if let Some(kind) = fixed.ammo {
            assert_eq!(
                ammo_cap(kind),
                fixed.cap,
                "weapon index {} ({:?})",
                fixed.index,
                kind
            );
        }
    }
    // `AmmoKind::HandGrenades` has no weapon at all (module docs): only the shared table carries
    // its cap.
    assert_eq!(ammo_cap(AmmoKind::HandGrenades), 30);
}

#[test]
fn weapon_params_path_names_the_single_player_and_deathmatch_files() {
    assert_eq!(
        weapon_params_path(12, false).unwrap().as_str(),
        "content/serioussam2/databases/entityparams/coltweapon.ep"
    );
    assert_eq!(
        weapon_params_path(12, true).unwrap().as_str(),
        "content/serioussam2/databases/entityparams/coltweapon_dm.ep"
    );
    assert!(
        weapon_params_path(14, false).is_none(),
        "combo weapons: no files"
    );
}

/// Mounts the real install, or prints a skip line and returns `None` (the same pattern
/// `ss2_testkit::require_game_data!()` uses, spelled out here so every test in this file that
/// needs it can bail the same way without the macro's own early `return` tripping up a helper
/// function).
fn mounted_install() -> Option<Box<dyn Vfs>> {
    let dir = match std::env::var_os("SS2_DATA_DIR") {
        Some(d) if !d.is_empty() => std::path::PathBuf::from(d),
        _ => {
            eprintln!("SKIPPED (no SS2_DATA_DIR): weapon_data test");
            return None;
        }
    };
    Some(Box::new(
        ss2_vfs::mount_install(&dir).expect("the real install mounts"),
    ))
}

/// Data-gated: every player weapon ([`player_weapon_indices`]) loads, single player and
/// deathmatch, with sane, finite numbers (every duration finite and at least 0, the Colt the only
/// one with `fires_to_reload` above 0).
#[test]
fn every_player_weapon_loads_single_player_and_deathmatch() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    for index in player_weapon_indices() {
        for deathmatch in [false, true] {
            let data = load_weapon(vfs.as_ref(), index, deathmatch)
                .unwrap_or_else(|e| panic!("weapon {index} (deathmatch={deathmatch}): {e}"));
            let t = data.timing;
            assert!(t.activate_duration.is_finite() && t.activate_duration >= 0.0);
            assert!(t.min_recoil_duration.is_finite());
            assert!(t.max_recoil_duration.is_finite());
            assert!(t.recoil_anim_duration.is_finite() && t.recoil_anim_duration >= 0.0);
            assert!(t.reload_anim_duration.is_finite() && t.reload_anim_duration >= 0.0);
            if index == 12 {
                assert_eq!(t.fires_to_reload, 6, "the Colt's own 6-shot magazine");
            } else {
                assert_eq!(
                    t.fires_to_reload, 0,
                    "weapon {index}: only the Colt reloads"
                );
            }
        }
    }
}

/// Data-gated: the Colt's own numbers (`docs/re/weapon-runtime-behaviour.md` section 9 test
/// vector 1) — no ammunition kind at all, the 6-shot magazine, and a 0.5 s fire period at fire
/// power 0 (`lerp(0.5, 0, 0)`).
#[test]
fn the_colt_matches_the_runtime_behaviour_table() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let data = load_weapon(vfs.as_ref(), 12, false).unwrap();
    assert_eq!(data.ammo_kind, None);
    assert_eq!(data.ammo_cost, 0);
    assert_eq!(data.ammo_cap, 0);
    assert_eq!(data.timing.fires_to_reload, 6);
    assert!((recoil_duration(&data.timing, 0.0) - 0.5).abs() < 1e-4);
    // The second Colt starts a quarter of a second behind (T09-037).
    assert!((data.double_fire_delay - 0.25).abs() < 1e-4);
    let uzi = load_weapon(vfs.as_ref(), 4, false).unwrap();
    assert!((uzi.double_fire_delay - 0.08).abs() < 1e-4);

    let dm = load_weapon(vfs.as_ref(), 12, true).unwrap();
    assert_eq!(dm.timing.fires_to_reload, 6);
    assert!((recoil_duration(&dm.timing, 0.0) - 0.5).abs() < 1e-4);
}

/// Data-gated: the auto shotgun (`docs/re/weapon-runtime-behaviour.md` section 9 test vector 2) —
/// 1 shell per shot, cap 200, fire period 1.0 s single player / 0.819 s deathmatch.
#[test]
fn the_auto_shotgun_matches_the_runtime_behaviour_table() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let sp = load_weapon(vfs.as_ref(), 2, false).unwrap();
    assert_eq!(sp.ammo_kind, Some(AmmoKind::Shells));
    assert_eq!(sp.ammo_cost, 1);
    assert_eq!(sp.ammo_cap, 200);
    assert_eq!(sp.timing.fires_to_reload, 0);
    assert!((recoil_duration(&sp.timing, 0.0) - 1.0).abs() < 1e-4);

    let dm = load_weapon(vfs.as_ref(), 2, true).unwrap();
    assert!((recoil_duration(&dm.timing, 0.0) - 0.819).abs() < 1e-3);
}

/// Data-gated: the double shotgun — 2 shells per shot, cap 200, fire period 1.3 s single player /
/// 1.078 s deathmatch.
#[test]
fn the_double_shotgun_matches_the_runtime_behaviour_table() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let sp = load_weapon(vfs.as_ref(), 3, false).unwrap();
    assert_eq!(sp.ammo_kind, Some(AmmoKind::Shells));
    assert_eq!(sp.ammo_cost, 2);
    assert_eq!(sp.ammo_cap, 200);
    assert!((recoil_duration(&sp.timing, 0.0) - 1.3).abs() < 1e-4);

    let dm = load_weapon(vfs.as_ref(), 3, true).unwrap();
    assert!((recoil_duration(&dm.timing, 0.0) - 1.078).abs() < 1e-3);
}

/// Data-gated: the minigun (`docs/re/weapon-runtime-behaviour.md` section 9 test vector 3) — 1
/// bullet per shot, cap 1000, spin-up flag set, 0.5 s spin-up time, fire period 0.035 s single
/// player / 0.1 s deathmatch once fully spun up.
#[test]
fn the_minigun_matches_the_runtime_behaviour_table() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let sp = load_weapon(vfs.as_ref(), 5, false).unwrap();
    assert_eq!(sp.ammo_kind, Some(AmmoKind::Bullets));
    assert_eq!(sp.ammo_cost, 1);
    assert_eq!(sp.ammo_cap, 1000);
    assert!(sp.timing.spin_up_flag);
    assert!((sp.timing.spin_up_time - 0.5).abs() < 1e-4);
    assert!((recoil_duration(&sp.timing, 0.0) - 0.035).abs() < 1e-4);

    let dm = load_weapon(vfs.as_ref(), 5, true).unwrap();
    assert!((recoil_duration(&dm.timing, 0.0) - 0.1).abs() < 1e-4);
}

/// Data-gated: the rocket launcher (`docs/re/weapon-runtime-behaviour.md` section 9 test vector
/// 4) — 1 rocket per shot, cap 50, fire period 0.6 s single player / 0.665 s deathmatch.
#[test]
fn the_rocket_launcher_matches_the_runtime_behaviour_table() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let sp = load_weapon(vfs.as_ref(), 6, false).unwrap();
    assert_eq!(sp.ammo_kind, Some(AmmoKind::Rockets));
    assert_eq!(sp.ammo_cost, 1);
    assert_eq!(sp.ammo_cap, 50);
    assert!((recoil_duration(&sp.timing, 0.0) - 0.6).abs() < 1e-4);

    let dm = load_weapon(vfs.as_ref(), 6, true).unwrap();
    assert!((recoil_duration(&dm.timing, 0.0) - 0.665).abs() < 1e-3);
}

/// Data-gated: a freshly loaded weapon's data drives a real [`weapon_state::WeaponMachine`] for
/// one shot (the Colt), exercising the whole chain this module exists for: `.ep` + model ->
/// [`WeaponData`] -> [`InventoryAmmo`] -> [`weapon_state::WeaponMachine::step`].
#[test]
fn a_loaded_weapon_drives_a_real_machine_for_one_shot() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let data = load_weapon(vfs.as_ref(), 12, false).unwrap();
    let mut inventory = Inventory::new();
    data.configure_inventory(&mut inventory);
    let mut machine = crate::weapon_state::WeaponMachine::new();
    let mut ammo = data.ammo_source(&mut inventory);
    let events = machine.step(0.016, true, &data.timing, &mut ammo);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, crate::weapon_state::WeaponEvent::Fired { count: 1, .. })),
        "{events:?}"
    );
    assert_eq!(machine.state(), crate::weapon_state::WeaponState::Recoil);
}

#[test]
fn a_reload_that_cannot_read_a_weapon_keeps_what_it_had() {
    let data = WeaponData {
        timing: WeaponTimingParams::default(),
        ammo_kind: Some(AmmoKind::Rockets),
        ammo_cap: 50,
        ammo_cost: 1,
        fuse_duration: None,
        double_fire_delay: 0.0,
    };
    let mut cache = WeaponDataCache::new(false);
    cache.insert(1, data);
    let empty = ss2_vfs::MemoryVfs::new();
    cache.reload(&empty);
    assert_eq!(cache.get(&empty, 1).map(|d| d.ammo_cap), Some(50));
    assert!(!cache.is_loaded(2), "a weapon nobody asked for is not read");
}

/// Data-gated (T02-011b): a reload reads a cached weapon from the files again.
#[test]
fn a_reload_reads_a_cached_weapon_again() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let mut cache = WeaponDataCache::new(false);
    let mut stale = load_weapon(vfs.as_ref(), 1, false).expect("the weapon loads");
    let cap = stale.ammo_cap;
    stale.ammo_cap = cap + 12_345;
    cache.insert(1, stale);
    cache.reload(vfs.as_ref());
    assert_eq!(cache.get(vfs.as_ref(), 1).map(|d| d.ammo_cap), Some(cap));
}

/// T09-859: the clips read without the model are those of the built model, but for what moves the shapes of its meshes
/// (T04-166).
#[test]
fn the_clips_read_alone_are_those_of_the_built_model() {
    let Some(vfs) = mounted_install() else {
        return;
    };
    let (mut alone, mut whole) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for index in player_weapon_indices() {
        let params = weapon_params_path(index, false).unwrap();
        let params = EntityParams::from_bytes(&vfs.read(&params).unwrap()).unwrap();
        let model = nth_member(&params.root, "SBaseWeaponParams", 0)
            .and_then(ParamValue::as_file)
            .unwrap();
        let model = VfsPath::new(model).unwrap();
        let began = std::time::Instant::now();
        let clips = ss2_world::load::load_model_animations(&*vfs, &model).unwrap();
        alone += began.elapsed();
        let began = std::time::Instant::now();
        let built =
            ss2_world::load::load_standalone_model(&*vfs, &model, &Default::default()).unwrap();
        whole += began.elapsed();
        assert!(!clips.is_empty());
        let built = built.skinned.unwrap();
        let bones = built.skeleton.bones().len();
        let mut whole_clips = built.animations;
        for clip in &mut whole_clips {
            clip.tracks.retain(|t| (t.bone as usize) < bones);
        }
        assert_eq!(clips, whole_clips, "weapon {index}");
    }
    println!("all weapons: the clips alone {alone:?}, the whole models {whole:?}");
}
