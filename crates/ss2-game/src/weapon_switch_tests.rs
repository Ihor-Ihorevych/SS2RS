use super::*;
use crate::weapon_data::{AmmoKind, WeaponData, WeaponDataCache};
use crate::weapon_state::{WeaponEvent, WeaponTimingParams};
use ss2_vfs::MemoryVfs;

/// A minimal [`WeaponData`] with just the numbers a test needs; every other member is zero/`false`
/// (no charging, no spin-up, no reload), matching every player weapon but the three that do.
fn data(
    activate: f32,
    recoil: f32,
    ammo_kind: Option<AmmoKind>,
    cost: u32,
    cap: u32,
) -> WeaponData {
    WeaponData {
        timing: WeaponTimingParams {
            activate_duration: activate,
            min_recoil_duration: recoil,
            max_recoil_duration: recoil,
            recoil_anim_duration: 0.0,
            charging_flag: false,
            scalable_recoil: false,
            charging_time: 0.0,
            charging_auto_fire_time: 0.0,
            spin_up_flag: false,
            spin_up_time: 0.0,
            spin_down_time: 0.0,
            boring_anim_duration: None,
            fires_to_reload: 0,
            reload_anim_duration: 0.0,
            reload_duration_override: 0.0,
            discrete_power: false,
            beam: None,
        },
        ammo_kind,
        ammo_cap: cap,
        ammo_cost: cost,
        fuse_duration: None,
    }
}

fn cache_with(entries: &[(u16, WeaponData)]) -> WeaponDataCache {
    let mut cache = WeaponDataCache::new(false);
    for &(index, d) in entries {
        cache.insert(index, d);
    }
    cache
}

#[test]
fn starting_weapons_are_the_saw_zap_gun_and_colt_without_the_saw_in_deathmatch() {
    let sp = starting_weapons(false);
    assert!(sp.contains(0) && sp.contains(1) && sp.contains(12));
    assert_eq!(sp.iter().count(), 3);

    let dm = starting_weapons(true);
    assert!(!dm.contains(0), "no saw in deathmatch");
    assert!(dm.contains(1) && dm.contains(12));
    assert_eq!(dm.iter().count(), 2);
}

#[test]
fn strength_rank_matches_the_documented_order() {
    assert_eq!(strength_rank(0), Some(0), "the saw is weakest");
    assert_eq!(strength_rank(12), Some(1), "the Colt");
    assert_eq!(strength_rank(16), Some(16), "the flamer is strongest");
    assert_eq!(strength_rank(99), None);
    // A permutation of 0..=16 (`docs/re/weapon-pickups.md` invariant 3).
    let mut ranks: Vec<u8> = (0..=16u16).filter_map(strength_rank).collect();
    ranks.sort_unstable();
    assert_eq!(ranks, (0..=16u8).collect::<Vec<_>>());
}

#[test]
fn switch_timing_equals_put_down_plus_bring_up() {
    let old = data(0.2, 0.05, None, 0, 0);
    let new = data(0.3, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(0, old), (1, new)]);
    let vfs = MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(0);
    owned.insert(1);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 0, &mut cache, &vfs);

    pw.request_switch(SwitchRequest::Index(1), &mut cache, &vfs)
        .expect("weapon 1 is owned");

    let dt = 0.01f32;
    let mut elapsed = 0.0f32;
    let mut brought_up_at = None;
    for _ in 0..200 {
        let events = pw.step(dt, false, &mut cache, &vfs);
        elapsed += dt;
        if events.iter().any(|e| {
            matches!(
                e,
                InventoryEvent::Weapon {
                    weapon: 1,
                    event: WeaponEvent::BroughtUp
                }
            )
        }) {
            brought_up_at = Some(elapsed);
            break;
        }
    }
    let brought_up_at = brought_up_at.expect("weapon 1 is eventually brought up");
    assert!(
        (brought_up_at - 0.5).abs() < 2.0 * dt,
        "put-down (0.2) + bring-up (0.3) = 0.5s, got {brought_up_at}"
    );
    assert_eq!(pw.current(), Some(1));
}

#[test]
fn next_and_previous_cycle_through_owned_weapons_by_index_ascending() {
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(0);
    owned.insert(1);
    owned.insert(12);
    let d = data(0.0, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 0, &mut cache, &vfs);

    let settle = |pw: &mut PlayerWeapons, cache: &mut WeaponDataCache| {
        for _ in 0..5 {
            pw.step(0.01, false, cache, &vfs);
        }
    };

    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(1)
    );
    settle(&mut pw, &mut cache);
    assert_eq!(pw.current(), Some(1));

    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(12)
    );
    settle(&mut pw, &mut cache);
    assert_eq!(pw.current(), Some(12));

    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(0),
        "wraps back to the smallest owned index"
    );
    settle(&mut pw, &mut cache);
    assert_eq!(pw.current(), Some(0));

    assert_eq!(
        pw.request_switch(SwitchRequest::Previous, &mut cache, &vfs),
        Ok(12),
        "wraps to the largest owned index"
    );
    settle(&mut pw, &mut cache);
    assert_eq!(pw.current(), Some(12));

    assert_eq!(
        pw.request_switch(SwitchRequest::Previous, &mut cache, &vfs),
        Ok(1)
    );
}

#[test]
fn number_key_slots_pick_the_nth_owned_weapon_so_the_colt_is_reachable() {
    let d = data(0.0, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(
        starting_weapons(false),
        AutoChangeWeapon::Off,
        0,
        &mut cache,
        &vfs,
    );

    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(3), &mut cache, &vfs),
        Ok(12),
        "the Colt"
    );
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(2), &mut cache, &vfs),
        Ok(1),
        "the zap gun"
    );
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(1), &mut cache, &vfs),
        Ok(0),
        "the saw"
    );
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(4), &mut cache, &vfs),
        Err(SwitchDenied::NotOwned),
        "only three weapons are owned"
    );
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(0), &mut cache, &vfs),
        Err(SwitchDenied::NotOwned)
    );
}

#[test]
fn wheel_notches_during_a_put_down_step_from_the_target_and_can_turn_back() {
    // A slow put-down, so every request below lands while the first switch is still in flight.
    let d = data(0.5, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(
        starting_weapons(false),
        AutoChangeWeapon::Off,
        0,
        &mut cache,
        &vfs,
    );
    let run = |pw: &mut PlayerWeapons, cache: &mut WeaponDataCache, seconds: f32| {
        for _ in 0..(seconds / 0.01) as usize {
            pw.step(0.01, false, cache, &vfs);
        }
    };

    // Two notches before the first put-down ends: saw -> zap gun -> Colt, not zap gun twice.
    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(1)
    );
    run(&mut pw, &mut cache, 0.1);
    assert_eq!(pw.current(), Some(0), "still putting the saw down");
    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(12)
    );
    run(&mut pw, &mut cache, 3.0);
    assert_eq!(pw.current(), Some(12), "both notches counted");

    // Asking for the held weapon again mid-switch turns back instead of being ignored.
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(1), &mut cache, &vfs),
        Ok(0)
    );
    run(&mut pw, &mut cache, 0.1);
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(3), &mut cache, &vfs),
        Ok(12)
    );
    run(&mut pw, &mut cache, 3.0);
    assert_eq!(pw.current(), Some(12), "ends on the last weapon asked for");
}

#[test]
fn cannot_switch_to_an_unowned_weapon() {
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(12);
    let d = data(0.0, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(12, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);

    assert_eq!(
        pw.request_switch(SwitchRequest::Index(4), &mut cache, &vfs),
        Err(SwitchDenied::NotOwned)
    );
    assert_eq!(pw.current(), Some(12), "the denied request changed nothing");
    assert!(!pw.is_switching());
}

#[test]
fn next_and_previous_are_empty_with_nothing_owned() {
    let owned = OwnedWeapons::EMPTY;
    let mut cache = WeaponDataCache::new(false);
    let vfs = MemoryVfs::new();
    // `start` (0) is inserted into `owned` by `new`, but no data is cached for it, so nothing is
    // ever actually held — exactly the "nothing owned that can be used" case `Empty` is for.
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 999, &mut cache, &vfs);
    assert_eq!(pw.current(), None);
    assert_eq!(
        pw.request_switch(SwitchRequest::Best, &mut cache, &vfs),
        Err(SwitchDenied::Empty)
    );
}

#[test]
fn auto_switches_to_the_best_owned_weapon_once_the_held_one_runs_dry() {
    let limited = data(0.0, 0.02, Some(AmmoKind::Shells), 1, 5);
    let unlimited = data(0.0, 0.02, None, 0, 0);
    let mut cache = cache_with(&[(2, limited), (12, unlimited)]);
    let vfs = MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(2);
    owned.insert(12);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 2, &mut cache, &vfs);
    pw.ammo_mut().add(AmmoKind::Shells, 1);

    for _ in 0..50 {
        pw.step(0.01, true, &mut cache, &vfs);
        if pw.current() == Some(12) {
            break;
        }
    }
    assert_eq!(
        pw.current(),
        Some(12),
        "weapon 2 fired its one shell and should hand off to the Colt (needs none)"
    );
}

#[test]
fn receive_weapon_auto_changes_only_when_stronger() {
    let d = data(0.0, 0.0, None, 0, 0);
    let mut cache = cache_with(&[(12, d), (6, d)]);
    let vfs = MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(12);
    let mut pw = PlayerWeapons::new(
        owned,
        AutoChangeWeapon::OnlyIfStronger,
        12,
        &mut cache,
        &vfs,
    );

    // The rocket launcher (6) outranks the Colt (12) in `STRENGTH_ORDER`.
    assert!(strength_rank(6) > strength_rank(12));
    pw.receive_weapon(6);
    assert!(pw.is_switching(), "stronger: should switch");
    for _ in 0..5 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    assert_eq!(pw.current(), Some(6));

    // The saw (0, weaker than the rocket launcher) should not switch back.
    pw.receive_weapon(0);
    assert!(!pw.is_switching(), "weaker: should not switch");
    assert_eq!(pw.current(), Some(6));
}

#[test]
fn auto_change_off_never_switches_and_on_always_does() {
    let d = data(0.0, 0.0, None, 0, 0);
    let vfs = MemoryVfs::new();

    let mut cache_off = cache_with(&[(12, d), (6, d)]);
    let mut owned_off = OwnedWeapons::EMPTY;
    owned_off.insert(12);
    let mut off = PlayerWeapons::new(owned_off, AutoChangeWeapon::Off, 12, &mut cache_off, &vfs);
    off.receive_weapon(6); // stronger, but `Off` never switches
    assert!(!off.is_switching());

    let mut cache_on = cache_with(&[(0, d), (6, d)]);
    let mut owned_on = OwnedWeapons::EMPTY;
    owned_on.insert(0);
    let mut on = PlayerWeapons::new(owned_on, AutoChangeWeapon::On, 0, &mut cache_on, &vfs);
    on.receive_weapon(6);
    assert!(on.is_switching(), "`On` always switches");
}

#[test]
fn stepping_is_deterministic() {
    fn run() -> (Option<u16>, Vec<InventoryEvent>) {
        let colt = data(0.05, 0.02, None, 0, 0);
        let saw = data(0.05, 0.02, None, 0, 0);
        let mut cache = cache_with(&[(0, saw), (12, colt)]);
        let vfs = MemoryVfs::new();
        let owned = starting_weapons(false);
        let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
        let mut events = Vec::new();
        for i in 0..40 {
            let held = i % 7 == 0;
            if i == 10 {
                pw.request_switch(SwitchRequest::Index(0), &mut cache, &vfs)
                    .unwrap();
            }
            events.extend(pw.step(0.01, held, &mut cache, &vfs));
        }
        (pw.current(), events)
    }
    assert_eq!(run(), run());
}

/// T09-015, data-gated: the Serious Bomb. One shot costs one bomb and starts a fuse the length of
/// the bomb model's `Fire` animation (2.033 s in the retail install); nothing else fires and the
/// weapon cannot be switched away from while it burns; when it runs out the machine reports
/// `FuseBurned` once and the held trigger can throw the next bomb.
#[test]
fn the_serious_bomb_burns_its_fuse_and_blocks_switching_until_it_is_out() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut cache = WeaponDataCache::new(false);
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(12);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 11, &mut cache, &vfs);
    assert_eq!(pw.current(), Some(11));
    pw.ammo_mut().add(AmmoKind::SeriousBombs, 2);

    let dt = 0.01f32;
    let mut elapsed = 0.0f32;
    let mut fired_at = None;
    let mut burned_at = None;
    let mut fired = 0;
    let mut fired_at_burn = None;
    for _ in 0..400 {
        let events = pw.step(dt, true, &mut cache, &vfs);
        elapsed += dt;
        for e in events {
            match e {
                InventoryEvent::Weapon {
                    weapon: 11,
                    event: WeaponEvent::Fired { count: 1, .. },
                } => {
                    fired += 1;
                    fired_at.get_or_insert(elapsed);
                }
                InventoryEvent::Weapon {
                    weapon: 11,
                    event: WeaponEvent::FuseBurned,
                } => {
                    burned_at.get_or_insert(elapsed);
                    fired_at_burn.get_or_insert(fired);
                }
                _ => {}
            }
        }
        if fired == 1 && burned_at.is_none() {
            // Mid-fuse: a request to switch is held back, and the second bomb is not thrown.
            let _ = pw.request_switch(SwitchRequest::Index(12), &mut cache, &vfs);
            assert_eq!(pw.current(), Some(11), "no switching while the fuse burns");
            assert_eq!(pw.ammo().count(AmmoKind::SeriousBombs), 1, "one bomb spent");
        }
        if burned_at.is_some() {
            break;
        }
    }
    let fired_at = fired_at.expect("the bomb is thrown at once");
    let burned_at = burned_at.expect("the fuse runs out");
    assert!(fired_at <= 2.0 * dt, "thrown on the first tick: {fired_at}");
    let fuse = burned_at - fired_at;
    assert!(
        (fuse - 2.033).abs() < 3.0 * dt,
        "the fuse is the Fire animation's 2.033 s, got {fuse}"
    );
    assert_eq!(
        fired_at_burn,
        Some(1),
        "exactly one bomb thrown during the fuse"
    );
}
