use super::*;
use crate::weapon_data::{AmmoKind, WeaponData, WeaponDataCache};
use crate::weapon_state::{WeaponEvent, WeaponState, WeaponTimingParams};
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
        double_fire_delay: 0.0,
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
fn starting_weapons_are_the_saw_zap_gun_and_colt_without_the_zap_gun_in_deathmatch() {
    let sp = starting_weapons(false);
    assert!(sp.contains(0) && sp.contains(1) && sp.contains(12));
    assert_eq!(sp.iter().count(), 3);

    let dm = starting_weapons(true);
    assert!(!dm.contains(1), "no zap gun in deathmatch");
    assert!(dm.contains(0) && dm.contains(12));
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
fn next_and_previous_walk_the_strength_order_over_weapons_that_can_fire() {
    let d = data(0.0, 0.05, None, 0, 0);
    let rockets = data(0.0, 0.05, Some(AmmoKind::Rockets), 1, 50);
    let mut cache = cache_with(&[(0, d), (1, d), (6, rockets), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(6);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 0, &mut cache, &vfs);
    let press = |pw: &mut PlayerWeapons, cache: &mut WeaponDataCache, req| {
        let got = pw.request_switch(req, cache, &vfs);
        for _ in 0..5 {
            pw.step(0.01, false, cache, &vfs);
        }
        got
    };

    // Saw, Colt, zap gun, wrapping past the rocket launcher, which has no rocket.
    for want in [12, 1, 0] {
        assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Next), Ok(want));
    }
    for want in [1, 12, 0] {
        assert_eq!(
            press(&mut pw, &mut cache, SwitchRequest::Previous),
            Ok(want)
        );
    }
    pw.ammo_mut().set_cap(AmmoKind::Rockets, 50);
    pw.ammo_mut().add(AmmoKind::Rockets, 1);
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Previous), Ok(6));
}

#[test]
fn toggle_last_weapon_goes_back_and_forth_between_the_two_last_chosen() {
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
    let press = |pw: &mut PlayerWeapons, cache: &mut WeaponDataCache, req| {
        let got = pw.request_switch(req, cache, &vfs);
        for _ in 0..5 {
            pw.step(0.01, false, cache, &vfs);
        }
        got
    };

    // Nothing was chosen before the first weapon.
    assert_eq!(
        press(&mut pw, &mut cache, SwitchRequest::Last),
        Err(SwitchDenied::NotOwned)
    );
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Slot(2)), Ok(1));
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Last), Ok(0));
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Last), Ok(1));
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Last), Ok(0));
    // Another choice makes the weapon just left the new "last".
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Next), Ok(12));
    assert_eq!(press(&mut pw, &mut cache, SwitchRequest::Last), Ok(0));
}

#[test]
fn the_last_weapon_is_skipped_when_it_cannot_fire() {
    let d = data(0.0, 0.05, None, 0, 0);
    let rockets = data(0.0, 0.05, Some(AmmoKind::Rockets), 1, 50);
    let mut cache = cache_with(&[(0, d), (1, d), (6, rockets), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(6);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 6, &mut cache, &vfs);
    pw.ammo_mut().set_cap(AmmoKind::Rockets, 50);
    pw.ammo_mut().add(AmmoKind::Rockets, 1);
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(1), &mut cache, &vfs),
        Ok(0)
    );
    for _ in 0..5 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    // The rockets are gone while the saw is held.
    pw.ammo_mut().take(AmmoKind::Rockets, 1);
    assert_eq!(
        pw.request_switch(SwitchRequest::Last, &mut cache, &vfs),
        Err(SwitchDenied::NotOwned)
    );
}

#[test]
fn a_number_key_belongs_to_its_own_weapons_and_toggles_a_shared_pair() {
    let d = data(0.0, 0.05, None, 0, 0);
    let shells = data(0.0, 0.05, Some(AmmoKind::Shells), 2, 200);
    let single = data(0.0, 0.05, Some(AmmoKind::Shells), 1, 200);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d), (3, shells), (2, single)]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(2);
    owned.insert(3);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 0, &mut cache, &vfs);
    pw.ammo_mut().set_cap(AmmoKind::Shells, 200);
    let ask = |pw: &mut PlayerWeapons, cache: &mut WeaponDataCache, n| {
        pw.request_switch(SwitchRequest::Slot(n), cache, &vfs)
    };

    // Key 2: the zap gun first, then the Colt and back.
    assert_eq!(ask(&mut pw, &mut cache, 2), Ok(1));
    assert_eq!(ask(&mut pw, &mut cache, 2), Ok(12));
    assert_eq!(ask(&mut pw, &mut cache, 2), Ok(1));
    // Key 3 with no shells: neither shotgun, and the weapon stays.
    assert_eq!(ask(&mut pw, &mut cache, 3), Err(SwitchDenied::Empty));
    assert_eq!(pw.heading(), Some(1));
    // One shell: the double shotgun needs two, so the key takes the auto shotgun.
    pw.ammo_mut().add(AmmoKind::Shells, 1);
    assert_eq!(ask(&mut pw, &mut cache, 3), Ok(2));
    assert_eq!(ask(&mut pw, &mut cache, 3), Ok(2), "nothing to toggle to");
    pw.ammo_mut().add(AmmoKind::Shells, 9);
    assert_eq!(ask(&mut pw, &mut cache, 3), Ok(3));
    // Nothing owned on the key, and no tenth slot.
    assert_eq!(ask(&mut pw, &mut cache, 4), Err(SwitchDenied::NotOwned));
    assert_eq!(ask(&mut pw, &mut cache, 0), Err(SwitchDenied::NotOwned));
}

#[test]
fn the_list_comes_up_with_a_change_and_goes_two_seconds_later() {
    let d = data(0.1, 0.05, None, 0, 0);
    let shells = data(0.1, 0.05, Some(AmmoKind::Shells), 1, 200);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d), (2, shells)]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(2);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 0, &mut cache, &vfs);
    pw.step(0.01, false, &mut cache, &vfs);
    assert_eq!(
        pw.selection(&mut cache, &vfs),
        None,
        "not on the first weapon"
    );

    pw.request_switch(SwitchRequest::Slot(2), &mut cache, &vfs)
        .expect("the zap gun");
    pw.step(0.01, false, &mut cache, &vfs);
    let list = pw.selection(&mut cache, &vfs).expect("up at once");
    assert_eq!(list.selected, 1, "the new weapon, while the old goes down");
    assert_eq!(list.pressed, Some(2));
    let slot = |n: usize| list.slots[n - 1].map(|e| e.map(|w| (w.weapon, w.usable, w.ammo)));
    assert_eq!(slot(1), [Some((0, true, None)), None]);
    assert_eq!(slot(2), [Some((1, true, None)), Some((12, true, None))]);
    assert_eq!(slot(3), [Some((2, false, Some(0.0))), None]);
    assert_eq!(slot(4), [None, None]);

    for _ in 0..190 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    assert!(pw.selection(&mut cache, &vfs).is_some());
    for _ in 0..20 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    assert_eq!(pw.selection(&mut cache, &vfs), None);
    assert_eq!(pw.pressed_slot, None);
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

    // Two notches before the first put-down ends: saw -> Colt -> zap gun, not the Colt twice.
    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(12)
    );
    run(&mut pw, &mut cache, 0.1);
    assert_eq!(pw.current(), Some(0), "still putting the saw down");
    assert_eq!(
        pw.request_switch(SwitchRequest::Next, &mut cache, &vfs),
        Ok(1)
    );
    run(&mut pw, &mut cache, 3.0);
    assert_eq!(pw.current(), Some(1), "both notches counted");

    // Asking for the held weapon again mid-switch turns back instead of being ignored.
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(1), &mut cache, &vfs),
        Ok(0)
    );
    run(&mut pw, &mut cache, 0.1);
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(2), &mut cache, &vfs),
        Ok(1)
    );
    run(&mut pw, &mut cache, 3.0);
    assert_eq!(pw.current(), Some(1), "ends on the last weapon asked for");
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

/// T10-151: a weapon the rules take away leaves the hand too.
#[test]
fn a_lost_weapon_gives_way_to_the_strongest_left() {
    let d = data(0.0, 0.0, None, 0, 0);
    let mut cache = cache_with(&[(12, d), (6, d), (11, d)]);
    let vfs = MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(12);
    owned.insert(6);
    let auto = AutoChangeWeapon::Off;
    let mut pw = PlayerWeapons::new(owned, auto, 11, &mut cache, &vfs);
    pw.lose_weapon(11);
    assert!(!pw.owned().contains(11));
    for _ in 0..5 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    assert_eq!(pw.current(), Some(6));
    pw.lose_weapon(12);
    assert!(!pw.is_switching(), "one that is not in the hand");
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

/// T09-894: a co-op guest who picks up a weapon he owns has it come to his hand by his rule; one he is not said to own is
/// left to the host's word, and one he heads for already changes nothing.
#[test]
fn a_weapon_picked_up_again_comes_to_a_guests_hand() {
    let d = data(0.0, 0.0, None, 0, 0);
    let vfs = MemoryVfs::new();
    let mut cache = cache_with(&[(0, d), (6, d), (12, d)]);
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(0);
    owned.insert(6);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::On, 0, &mut cache, &vfs);
    pw.receive_again(12);
    assert!(!pw.is_switching() && !pw.owned().contains(12));
    pw.receive_again(0);
    assert!(!pw.is_switching(), "in his hand already");
    pw.receive_again(6);
    assert!(pw.is_switching());
    pw.set_auto_change(AutoChangeWeapon::Off);
    for _ in 0..5 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    pw.receive_again(0);
    assert!(!pw.is_switching());
    assert_eq!(pw.current(), Some(6));
}

/// T09-891: the player's option holds for the next weapon he takes, in a game that was made with another.
#[test]
fn the_rule_of_the_change_follows_the_player_s_option() {
    let d = data(0.0, 0.0, None, 0, 0);
    let vfs = MemoryVfs::new();
    let mut cache = cache_with(&[(0, d), (6, d), (12, d)]);
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(6);
    let rule = AutoChangeWeapon::OnlyIfStronger;
    let mut pw = PlayerWeapons::new(owned, rule, 6, &mut cache, &vfs);
    pw.receive_weapon(12);
    assert!(!pw.is_switching(), "the Colt is weaker than the launcher");
    pw.set_auto_change(AutoChangeWeapon::On);
    pw.receive_weapon(0);
    assert!(pw.is_switching(), "any weapon comes to hand");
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

// Two weapons (T09-037).

/// The Colt's numbers: a shot every 0.5 s from one gun, the other 0.25 s behind.
fn colt() -> WeaponData {
    WeaponData {
        double_fire_delay: 0.25,
        ..data(0.2, 0.5, None, 0, 0)
    }
}

/// A weapon with its Colt pair, the zap gun (index 1) and the double shotgun (index 3).
fn pair() -> (PlayerWeapons, WeaponDataCache, MemoryVfs) {
    let mut cache = cache_with(&[
        (12, colt()),
        (1, data(0.2, 0.5, None, 0, 0)),
        (3, data(0.2, 1.0, None, 0, 0)),
    ]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(3);
    let pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    (pw, cache, vfs)
}

const TICK: f32 = 0.0125;

/// Step `ticks` times; the shots as (tick, hand).
fn shots(
    pw: &mut PlayerWeapons,
    cache: &mut WeaponDataCache,
    ticks: u32,
    held: bool,
) -> Vec<(u32, Hand)> {
    let vfs = MemoryVfs::new();
    let mut out = Vec::new();
    for tick in 0..ticks {
        for event in pw.step(TICK, held, cache, &vfs) {
            match event {
                InventoryEvent::Weapon {
                    event: WeaponEvent::Fired { .. },
                    ..
                } => out.push((tick, Hand::Right)),
                InventoryEvent::Left {
                    event: WeaponEvent::Fired { .. },
                    ..
                } => out.push((tick, Hand::Left)),
                _ => {}
            }
        }
    }
    out
}

#[test]
fn the_colt_comes_in_a_pair_and_the_zap_gun_does_not() {
    let (mut pw, mut cache, vfs) = pair();
    assert_eq!(pw.left_weapon(), Some(12), "the first weapon: both at once");
    assert_eq!(pw.left_machine().unwrap().state(), WeaponState::Idle);
    pw.request_switch(SwitchRequest::Index(1), &mut cache, &vfs)
        .unwrap();
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!(pw.current(), Some(1));
    assert_eq!(pw.left_weapon(), None);
    pw.request_switch(SwitchRequest::Index(12), &mut cache, &vfs)
        .unwrap();
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!(pw.left_weapon(), Some(12));
}

#[test]
fn two_colts_take_turns_the_right_one_first() {
    let (mut pw, mut cache, _) = pair();
    // 1.5 s: a shot every 20 ticks, in turn.
    let fired = shots(&mut pw, &mut cache, 120, true);
    assert_eq!(fired.len(), 6, "{fired:?}");
    for (i, (tick, hand)) in fired.iter().enumerate() {
        let want = if i % 2 == 0 { Hand::Right } else { Hand::Left };
        assert_eq!(*hand, want, "{fired:?}");
        assert!(tick.abs_diff(20 * i as u32) <= 2, "{fired:?}");
    }
}

#[test]
fn the_combo_keys_do_nothing_without_the_option() {
    let (mut pw, mut cache, vfs) = pair();
    assert!(!pw.toggle_dual_wielding());
    pw.hold_choose_left(true);
    pw.request_switch(SwitchRequest::Index(3), &mut cache, &vfs)
        .unwrap();
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!(pw.current(), Some(3), "the right hand took it");
    assert_eq!(pw.left_weapon(), None);
}

#[test]
fn combo_weapons_choose_the_left_hand_and_fire_it_on_its_own_button() {
    let (mut pw, mut cache, vfs) = pair();
    pw.set_combo_weapons(true);
    pw.hold_choose_left(true);
    assert!(pw.fires_separately());
    pw.request_switch(SwitchRequest::Index(3), &mut cache, &vfs)
        .unwrap();
    pw.hold_choose_left(false);
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!((pw.current(), pw.left_weapon()), (Some(12), Some(3)));

    let right_only = shots(&mut pw, &mut cache, 4, true);
    assert_eq!(right_only, [(0, Hand::Right)]);
    shots(&mut pw, &mut cache, 100, false);
    pw.set_alt_trigger(true);
    let left_only = shots(&mut pw, &mut cache, 4, false);
    assert_eq!(left_only, [(0, Hand::Left)]);

    pw.set_alt_trigger(false);
    shots(&mut pw, &mut cache, 100, false);
    assert!(pw.toggle_dual_wielding(), "off again");
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!(pw.left_weapon(), Some(12), "back to the pair");
}

/// T09-192: the Serious Bomb never goes to the left hand, so its key is not in the list while that hand is chosen.
#[test]
fn the_weapon_list_leaves_out_the_serious_bomb_while_the_left_hand_is_chosen() {
    let mut cache = cache_with(&[
        (12, colt()),
        (1, data(0.2, 0.5, None, 0, 0)),
        (11, data(0.2, 0.5, None, 0, 0)),
    ]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(11);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    pw.set_combo_weapons(true);
    let listed = |pw: &PlayerWeapons, cache: &mut WeaponDataCache| {
        let list = pw.selection(cache, &vfs).expect("the list is up");
        list.slots
            .iter()
            .flatten()
            .flatten()
            .map(|w| w.weapon)
            .collect::<Vec<_>>()
    };
    shots(&mut pw, &mut cache, 100, false);
    pw.hold_choose_left(true);
    let list = listed(&pw, &mut cache);
    assert!(!list.contains(&11), "{list:?}");
    assert!(list.contains(&12) && list.contains(&1), "{list:?}");
    pw.hold_choose_left(false);
    // Not choosing the left hand: a switch brings the list up with the bomb's key.
    pw.request_switch(SwitchRequest::Index(1), &mut cache, &vfs)
        .unwrap();
    pw.step(0.01, false, &mut cache, &vfs);
    assert!(listed(&pw, &mut cache).contains(&11));
}

#[test]
fn a_number_key_that_changes_nothing_still_brings_the_list_up() {
    let d = data(0.1, 0.05, None, 0, 0);
    let mut cache = cache_with(&[(0, d), (1, d), (12, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(
        starting_weapons(false),
        AutoChangeWeapon::Off,
        0,
        &mut cache,
        &vfs,
    );
    pw.step(0.01, false, &mut cache, &vfs);
    assert_eq!(pw.selection(&mut cache, &vfs), None);

    // The key of the saw, which is in hand.
    assert_eq!(
        pw.request_switch(SwitchRequest::Slot(1), &mut cache, &vfs),
        Ok(0)
    );
    pw.step(0.01, false, &mut cache, &vfs);
    let list = pw.selection(&mut cache, &vfs).expect("up with no change");
    assert_eq!((list.selected, list.pressed), (0, Some(1)));

    for _ in 0..210 {
        pw.step(0.01, false, &mut cache, &vfs);
    }
    assert_eq!(pw.selection(&mut cache, &vfs), None);

    // A key with no weapon owned on it.
    assert!(
        pw.request_switch(SwitchRequest::Slot(8), &mut cache, &vfs)
            .is_err()
    );
    pw.step(0.01, false, &mut cache, &vfs);
    let list = pw
        .selection(&mut cache, &vfs)
        .expect("up with nothing owned");
    assert_eq!((list.selected, list.pressed), (0, Some(8)));
}

// ---- a co-op client's inventory (T08-045) ----

fn client_with_host_weapons() -> (PlayerWeapons, WeaponDataCache, MemoryVfs) {
    let mut cache = cache_with(&[
        (12, data(0.0, 0.05, None, 0, 0)),
        (1, data(0.0, 0.05, None, 0, 0)),
        (3, data(0.0, 0.05, None, 0, 0)),
    ]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(3);
    let pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    (pw, cache, vfs)
}

#[test]
fn a_client_cannot_select_a_weapon_the_host_seat_lacks() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    // The host seat owns only the Colt and the zap gun.
    let mut host = OwnedWeapons::EMPTY;
    host.insert(12);
    host.insert(1);
    let net = InventoryNet {
        owned: host.bits(),
        ..InventoryNet::default()
    };
    assert!(client.owned().contains(3));
    client.apply_replicated(&net, Some(12), true, &mut cache, &vfs);
    assert!(!client.owned().contains(3));
    assert_eq!(
        client.request_switch(SwitchRequest::Index(3), &mut cache, &vfs),
        Err(SwitchDenied::NotOwned)
    );
    assert_eq!(
        client.request_switch(SwitchRequest::Index(1), &mut cache, &vfs),
        Ok(1)
    );
}

#[test]
fn the_replica_overwrites_a_drifted_ammo_count_but_not_while_firing() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    client.ammo_mut().set_count(AmmoKind::Bullets, 90);
    let mut net = client.inventory_net();
    net.ammo[AmmoKind::Bullets.index()] = 40;
    client.apply_replicated(&net, None, false, &mut cache, &vfs);
    assert_eq!(client.ammo().count(AmmoKind::Bullets), 90, "firing: kept");
    client.apply_replicated(&net, None, true, &mut cache, &vfs);
    assert_eq!(client.ammo().count(AmmoKind::Bullets), 40);
    assert_eq!(client.inventory_net().ammo, net.ammo);
}

/// T09-038: bullets picked up with the fire key down reach the gun at once, and shots the host has not counted yet
/// are not given back.
#[test]
fn ammunition_picked_up_while_firing_reaches_the_client() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    let bullets = |c: &PlayerWeapons| c.ammo().count(AmmoKind::Bullets);
    let mut net = client.inventory_net();
    let mut hear = |c: &mut PlayerWeapons, count: u16, quiet: bool| {
        net.ammo[AmmoKind::Bullets.index()] = count;
        c.apply_replicated(&net, None, quiet, &mut cache, &vfs);
    };
    hear(&mut client, 10, true);
    // Seven shots here, of which the host has counted four.
    client.ammo_mut().set_count(AmmoKind::Bullets, 3);
    hear(&mut client, 6, false);
    assert_eq!(bullets(&client), 3, "its own shots are not given back");
    hear(&mut client, 56, false);
    assert_eq!(bullets(&client), 53, "50 picked up");
    hear(&mut client, 56, false);
    assert_eq!(bullets(&client), 53, "and only once");
    // A gun that ran dry fires again.
    client.ammo_mut().set_count(AmmoKind::Bullets, 0);
    hear(&mut client, 2, false);
    hear(&mut client, 22, false);
    assert_eq!(bullets(&client), 20);
    hear(&mut client, 21, true);
    assert_eq!(bullets(&client), 21, "the fire key is up: the host's count");
}

#[test]
fn a_held_weapon_the_host_seat_lost_is_put_down_for_its_weapon() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    let mut host = OwnedWeapons::EMPTY;
    host.insert(1);
    let net = InventoryNet {
        owned: host.bits(),
        ..InventoryNet::default()
    };
    client.apply_replicated(&net, Some(1), true, &mut cache, &vfs);
    assert!(client.is_switching());
    client.step(0.1, false, &mut cache, &vfs);
    client.step(0.1, false, &mut cache, &vfs);
    assert_eq!(client.current(), Some(1));
}

#[test]
fn an_empty_weapon_changes_to_a_favourite_and_never_to_the_bomb() {
    // Rockets and the Serious Bomb usable: the rocket launcher, though the bomb ranks higher.
    assert_eq!(empty_choice(|i| i == 6 || i == 11 || i == 1), Some(6));
    // Favourites go in their own order, not by strength.
    assert_eq!(empty_choice(|i| i == 10 || i == 4), Some(4));
    assert_eq!(
        empty_choice(|i| i == SERIOUS_BOMB_INDEX || i == 12),
        Some(12)
    );
    // Only when no favourite can fire is the strongest taken.
    assert_eq!(empty_choice(|i| i == 0 || i == 13), Some(13));
    assert_eq!(empty_choice(|_| false), None);
}

/// T08-092: whatever the client does in the ticks between two inputs, the host's copy ends with what he chose.
#[test]
fn the_host_s_copy_follows_what_the_client_chose_for_each_hand() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    let (mut host, _, _) = client_with_host_weapons();
    host.follow(client.chosen(), client.chosen_left());
    assert_eq!(host.chosen(), client.chosen());
    // Two notches of the wheel within one input.
    let before = client.chosen();
    for _ in 0..2 {
        client
            .request_switch(SwitchRequest::Next, &mut cache, &vfs)
            .unwrap();
    }
    assert_ne!(client.chosen(), before);
    let run = |w: &mut PlayerWeapons, cache: &mut WeaponDataCache| {
        for _ in 0..40 {
            w.step(0.05, false, cache, &vfs);
        }
    };
    host.follow(client.chosen(), client.chosen_left());
    run(&mut client, &mut cache);
    run(&mut host, &mut cache);
    assert_eq!(host.current(), client.current());
    // A weapon the seat does not own is not taken.
    host.follow(Some(31), None);
    assert_eq!(host.chosen(), client.current());
    // Two guns, each on its own button.
    client.set_combo_weapons(true);
    assert!(client.toggle_dual_wielding());
    host.follow(client.chosen(), client.chosen_left());
    run(&mut client, &mut cache);
    run(&mut host, &mut cache);
    assert!(host.fires_separately());
    assert_eq!(host.left_weapon(), client.left_weapon());
    assert!(host.left_weapon().is_some());
    client.toggle_dual_wielding();
    host.follow(client.chosen(), client.chosen_left());
    assert!(!host.fires_separately());
}

/// T08-092: a client takes a stronger weapon it picked up into its hand, as a player alone does.
#[test]
fn a_client_s_new_weapon_comes_to_its_hand() {
    let (mut client, mut cache, vfs) = client_with_host_weapons();
    client.auto_change = AutoChangeWeapon::OnlyIfStronger;
    let all = client.inventory_net();
    let strongest = client
        .owned()
        .iter()
        .max_by_key(|&w| strength_rank(w))
        .unwrap();
    let mut few = client.owned();
    few.remove(strongest);
    let less = InventoryNet {
        owned: few.bits(),
        ..all
    };
    client.apply_replicated(&less, None, true, &mut cache, &vfs);
    assert_ne!(client.chosen(), Some(strongest));
    client.apply_replicated(&all, None, true, &mut cache, &vfs);
    assert_eq!(client.chosen(), Some(strongest));
}

#[test]
fn neither_combo_key_moves_the_switch_while_it_is_barred() {
    let (mut pw, _, _) = pair();
    pw.set_combo_weapons(true);
    pw.bar_dual_wielding(true);
    assert!(!pw.toggle_dual_wielding());
    pw.hold_choose_left(true);
    assert!(!pw.fires_separately());
    pw.hold_choose_left(false);
    pw.bar_dual_wielding(false);
    pw.hold_choose_left(true);
    assert!(pw.fires_separately());
}

/// A quick load in a ride is the save as it was: the bar of this frame comes back with it.
#[test]
fn the_bar_on_the_combo_switch_is_saved() {
    let (mut pw, _, _) = pair();
    pw.bar_dual_wielding(true);
    let saved = rmp_serde::to_vec_named(&pw).unwrap();
    let back: PlayerWeapons = rmp_serde::from_slice(&saved).unwrap();
    assert_eq!(format!("{back:?}"), format!("{pw:?}"));
}

#[test]
fn the_scope_ends_as_the_sniper_is_put_down() {
    let d = data(0.5, 1.0, None, 0, 0);
    let mut cache = cache_with(&[(12, d), (13, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        13,
        &mut cache,
        &vfs,
    );
    pw.give_weapon(12);
    assert!(pw.may_zoom());
    pw.request_switch(SwitchRequest::Index(12), &mut cache, &vfs)
        .unwrap();
    pw.step(0.1, false, &mut cache, &vfs);
    assert_eq!(pw.current(), Some(13), "still in the hand, going down");
    assert!(!pw.may_zoom());
}

#[test]
fn a_ride_takes_the_charge_away_and_the_weapon_comes_up_again_after_it() {
    let mut d = data(0.5, 0.2, None, 0, 0);
    d.timing.charging_flag = true;
    d.timing.charging_time = 1.0;
    let mut cache = cache_with(&[(10, d)]);
    let vfs = MemoryVfs::new();
    let mut pw = PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        10,
        &mut cache,
        &vfs,
    );
    pw.step(0.3, true, &mut cache, &vfs);
    let state = |pw: &PlayerWeapons| pw.machine().unwrap().state();
    assert_eq!(state(&pw), WeaponState::Charging);
    pw.set_riding(true, &mut cache, &vfs);
    // Twenty seconds in the ride: nothing fires, nothing gets bored.
    for _ in 0..200 {
        assert_eq!(pw.step(0.1, true, &mut cache, &vfs), Vec::new());
    }
    pw.set_riding(false, &mut cache, &vfs);
    assert_eq!(state(&pw), WeaponState::BringingUp);
}

/// T09-929: letting the trigger go fires a charge, dying does not.
#[test]
fn a_dead_player_s_charge_does_not_go_off() {
    let mut d = data(0.0, 0.2, None, 0, 0);
    d.timing.charging_flag = true;
    d.timing.charging_time = 1.0;
    let mut cache = cache_with(&[(10, d)]);
    let vfs = MemoryVfs::new();
    let none = OwnedWeapons::EMPTY;
    let mut fired = |dies: bool| {
        let mut pw = PlayerWeapons::new(none, AutoChangeWeapon::Off, 10, &mut cache, &vfs);
        pw.step(0.3, true, &mut cache, &vfs);
        pw.step(0.3, true, &mut cache, &vfs);
        assert_eq!(pw.machine().unwrap().state(), WeaponState::Charging);
        let mut events = if dies { pw.drop_charges() } else { Vec::new() };
        for _ in 0..20 {
            events.extend(pw.step(0.1, false, &mut cache, &vfs));
        }
        let shot = |e: &&InventoryEvent| {
            let InventoryEvent::Weapon { event, .. } = e else {
                return false;
            };
            matches!(event, WeaponEvent::Fired { .. })
        };
        events.iter().filter(shot).count()
    };
    assert_eq!(fired(false), 1);
    assert_eq!(fired(true), 0);
}

/// T09-929: a Serious Bomb thrown just before a ride is boarded goes off all the same, also after a short ride.
#[test]
fn a_burning_fuse_outlasts_getting_into_a_ride() {
    let mut bomb = data(0.0, 0.3, None, 0, 0);
    bomb.fuse_duration = Some(2.0);
    let mut cache = cache_with(&[(11, bomb), (12, data(0.0, 0.3, None, 0, 0))]);
    let vfs = MemoryVfs::new();
    let none = OwnedWeapons::EMPTY;
    for ride in [5.0_f32, 0.5] {
        let mut pw = PlayerWeapons::new(none, AutoChangeWeapon::Off, 11, &mut cache, &vfs);
        pw.give_weapon(12);
        pw.step(0.1, false, &mut cache, &vfs);
        pw.step(0.1, true, &mut cache, &vfs);
        let state = |pw: &PlayerWeapons| pw.machine().unwrap().state();
        assert_eq!(state(&pw), WeaponState::WaitFuseToBurn);
        pw.request_switch(SwitchRequest::Index(12), &mut cache, &vfs)
            .unwrap();
        let mut burnt = Vec::new();
        for tick in 0..60 {
            let now = tick as f32 * 0.1;
            let mut events = pw.set_riding(now < ride, &mut cache, &vfs);
            events.extend(pw.step(0.1, now < ride, &mut cache, &vfs));
            let out = InventoryEvent::Weapon {
                weapon: 11,
                event: WeaponEvent::FuseBurned,
            };
            burnt.extend(events.contains(&out).then_some(now));
        }
        assert_eq!(burnt.len(), 1, "{burnt:?}");
        assert!((1.7..2.2).contains(&burnt[0]), "{burnt:?}");
        assert_eq!(pw.current(), Some(12), "then the weapon he asked for");
    }
}

/// T09-929: of two weapons taken one right after the other, the stronger one stays.
#[test]
fn only_if_stronger_looks_at_the_weapon_on_its_way_up() {
    let ranked = |i: usize| STRENGTH_ORDER[i];
    let (weak, mid, strong) = (ranked(0), ranked(1), ranked(2));
    let d = || data(0.5, 1.0, None, 0, 0);
    let mut cache = cache_with(&[(weak, d()), (mid, d()), (strong, d())]);
    let vfs = MemoryVfs::new();
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(weak);
    let rule = AutoChangeWeapon::OnlyIfStronger;
    let mut pw = PlayerWeapons::new(owned, rule, weak, &mut cache, &vfs);
    pw.receive_weapon(strong);
    pw.receive_weapon(mid);
    pw.step(0.1, false, &mut cache, &vfs);
    pw.receive_weapon(mid);
    for _ in 0..20 {
        pw.step(0.1, false, &mut cache, &vfs);
    }
    assert_eq!(pw.current(), Some(strong));
}

/// T09-892: who throws a hand grenade is not bored: the clip waits its five seconds from then on.
#[test]
fn a_thrown_grenade_keeps_the_bored_clip_away() {
    let mut d = data(0.2, 0.2, None, 0, 0);
    d.timing.boring_anim_duration = Some(1.0);
    let mut cache = cache_with(&[(12, d)]);
    let vfs = MemoryVfs::new();
    let none = OwnedWeapons::EMPTY;
    let mut pw = PlayerWeapons::new(none, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    let mut wait = |pw: &mut PlayerWeapons, seconds: usize| {
        for _ in 0..seconds * 10 {
            pw.step(0.1, false, &mut cache, &vfs);
        }
        pw.machine().unwrap().state()
    };
    assert_eq!(wait(&mut pw, 4), WeaponState::Idle);
    pw.mark_busy();
    assert_eq!(wait(&mut pw, 4), WeaponState::Idle);
    assert_eq!(wait(&mut pw, 2), WeaponState::Boring);
}

/// T09-855: a ride taken while the left hand's beam runs stops that beam too.
#[test]
fn a_ride_stops_the_beam_of_the_left_hand() {
    let mut beam = data(0.2, 0.5, None, 0, 0);
    beam.timing.spin_up_flag = true;
    beam.timing.spin_up_time = 0.05;
    beam.timing.beam = Some(crate::weapon_state::BeamTiming {
        damage_period: 0.05,
        drain_period: 0.1,
    });
    let mut cache = cache_with(&[(12, colt()), (3, beam)]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(3);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    pw.set_combo_weapons(true);
    pw.hold_choose_left(true);
    pw.request_switch(SwitchRequest::Index(3), &mut cache, &vfs)
        .unwrap();
    pw.hold_choose_left(false);
    shots(&mut pw, &mut cache, 100, false);
    pw.set_alt_trigger(true);
    shots(&mut pw, &mut cache, 20, false);
    let events = pw.set_riding(true, &mut cache, &vfs);
    assert!(
        events.iter().any(|e| matches!(
            e,
            InventoryEvent::Left {
                event: WeaponEvent::BeamStopped { .. },
                ..
            }
        )),
        "{events:?}"
    );
}

/// T09-855: saved with a charge held, with a fuse lit or on its last round, the weapons read back
/// do what the unsaved ones do, shot for shot and switch for switch.
#[test]
fn a_charge_a_fuse_and_a_last_round_go_on_after_a_save() {
    let mut charged = data(0.1, 0.3, Some(AmmoKind::CannonBalls), 1, 30);
    charged.timing.charging_flag = true;
    charged.timing.charging_time = 1.0;
    charged.timing.charging_auto_fire_time = 1.0;
    let mut bomb = data(0.1, 0.3, Some(AmmoKind::SeriousBombs), 1, 3);
    bomb.fuse_duration = Some(2.0);
    let gun = data(0.1, 0.3, Some(AmmoKind::Bullets), 1, 500);
    let saw = data(0.1, 0.3, None, 0, 0);
    let vfs = MemoryVfs::new();
    for (weapon, held, kind) in [
        (8, charged, AmmoKind::CannonBalls),
        (
            crate::weapon_data::SERIOUS_BOMB_INDEX,
            bomb,
            AmmoKind::SeriousBombs,
        ),
        (6, gun, AmmoKind::Bullets),
    ] {
        let mut cache = cache_with(&[(0, saw), (weapon, held)]);
        let mut owned = OwnedWeapons::EMPTY;
        owned.insert(0);
        owned.insert(weapon);
        let mut on = PlayerWeapons::new(owned, AutoChangeWeapon::On, weapon, &mut cache, &vfs);
        on.ammo_mut().set_cap(kind, held.ammo_cap);
        on.ammo_mut().add(kind, 1);
        for _ in 0..30 {
            on.step(1.0 / 60.0, true, &mut cache, &vfs);
        }
        let bytes = rmp_serde::to_vec_named(&on).expect("encodes");
        let mut loaded: PlayerWeapons = rmp_serde::from_slice(&bytes).expect("decodes");
        for tick in 0..240 {
            let trigger = tick < 20;
            let a = on.step(1.0 / 60.0, trigger, &mut cache, &vfs);
            let b = loaded.step(1.0 / 60.0, trigger, &mut cache, &vfs);
            assert_eq!(a, b, "weapon {weapon}, tick {tick}");
        }
        assert_eq!(loaded.current(), on.current(), "weapon {weapon}");
        assert_eq!(loaded.ammo(), on.ammo(), "weapon {weapon}");
        assert_eq!(
            on.ammo().count(kind),
            0,
            "weapon {weapon}: its last round left"
        );
    }
}

/// T09-923: a left hand whose own weapon has run dry takes the next one that can fire, as the right hand does, and its key can
/// choose for it; the Serious Bomb never comes to it.
#[test]
fn a_left_hand_that_runs_dry_takes_another_weapon() {
    let mut cache = cache_with(&[
        (12, colt()),
        (1, data(0.2, 0.5, None, 0, 0)),
        (3, data(0.2, 0.5, Some(AmmoKind::Shells), 1, 100)),
        (11, data(0.2, 0.5, None, 0, 0)),
    ]);
    let vfs = MemoryVfs::new();
    let mut owned = starting_weapons(false);
    owned.insert(3);
    owned.insert(11);
    let mut pw = PlayerWeapons::new(owned, AutoChangeWeapon::Off, 12, &mut cache, &vfs);
    pw.set_combo_weapons(true);
    pw.ammo_mut().set_count(AmmoKind::Shells, 1);
    pw.hold_choose_left(true);
    pw.request_switch(SwitchRequest::Index(3), &mut cache, &vfs)
        .unwrap();
    pw.hold_choose_left(false);
    shots(&mut pw, &mut cache, 100, false);
    assert_eq!((pw.current(), pw.left_weapon()), (Some(12), Some(3)));

    pw.set_alt_trigger(true);
    assert_eq!(
        shots(&mut pw, &mut cache, 4, false),
        [(0, Hand::Left)],
        "the last shell"
    );
    pw.set_alt_trigger(false);
    shots(&mut pw, &mut cache, 200, false);
    assert_eq!(
        (pw.current(), pw.left_weapon()),
        (Some(12), Some(1)),
        "the first favourite that can fire; the right hand keeps its own"
    );

    // An empty weapon with nothing to take its place: the key still chooses.
    let mut few = OwnedWeapons::EMPTY;
    few.insert(3);
    let mut cache = cache_with(&[(3, data(0.2, 0.5, Some(AmmoKind::Shells), 1, 100))]);
    let mut pw = PlayerWeapons::new(few, AutoChangeWeapon::Off, 3, &mut cache, &vfs);
    pw.set_combo_weapons(true);
    pw.ammo_mut().set_count(AmmoKind::Shells, 1);
    shots(&mut pw, &mut cache, 10, false);
    assert!(pw.toggle_dual_wielding());
    shots(&mut pw, &mut cache, 100, false);
    pw.ammo_mut().set_count(AmmoKind::Shells, 0);
    shots(&mut pw, &mut cache, 10, false);
    assert_eq!(pw.left_machine().unwrap().state(), WeaponState::CantFire);
    pw.hold_choose_left(true);
    assert!(pw.choosing_left());
}
