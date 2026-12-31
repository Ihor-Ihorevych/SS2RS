//! T09-052: a co-op pickup that stays is hidden for its taker only, on the host and on every client.

use super::tests::{item_record, pair, run};
use super::*;
use crate::coop::CoopHost as _;
use crate::items::{self, ItemEffect, PowerUpIndex};
use crate::player::PlayerVitals;

const DT: f32 = 1.0 / 60.0;

const A: PlayerSlot = PlayerSlot(1);
const B: PlayerSlot = PlayerSlot(2);

/// A host with seats A and B, a client of each, one health pack lying where A stands. Returns the
/// host, A's client, B's client and where the pack lies.
fn team() -> (PlaySession, PlaySession, PlaySession, Vec3) {
    let (mut host, mut client_a) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(A, "A"));
    assert!(host.seat_player(B, "B"));
    host.step_seats(&[], DT);
    let (_, mut client_b) = pair();
    client_b.become_replica(B);
    let at = host.as_player(A, |s| s.feet()).unwrap();
    let pack = item_record(9, [at.x, at.y + 0.5, at.z]);
    for s in [&mut host, &mut client_a, &mut client_b] {
        s.gameplay_mut().spawn_records(std::slice::from_ref(&pack));
    }
    host.as_player(B, |s| s.teleport(at));
    (host, client_a, client_b, Vec3::new(at.x, at.y + 0.5, at.z))
}

fn send(host: &PlaySession, client: &mut PlaySession, tick: u32, slot: PlayerSlot) {
    let bytes = encode_snapshot(host, slot);
    apply_snapshot(client, tick, 0, &bytes);
}

/// Whether the pack at `at` is listed for this screen's seat.
fn sees(s: &PlaySession, at: Vec3) -> bool {
    s.gameplay()
        .alive_items()
        .any(|i| (i.position - at).length() < 0.6)
}

#[test]
fn the_mask_logic_is_per_seat() {
    assert_eq!(items::seat_bit(0), 1);
    assert_eq!(items::seat_bit(7), 128);
    assert_eq!(items::seat_bit(8), 0, "no seat 8");
    assert!(items::taken_by(0b101, 2) && !items::taken_by(0b101, 1));
    assert!(!items::taken_by(0xFF, 9));
}

#[test]
fn which_pickups_stay_follows_the_three_options_and_the_record() {
    use crate::coop_rules::CoopRules;
    let on = CoopRules::ORIGINAL;
    let off = CoopRules {
        weapons_stay: false,
        ammo_stays: false,
        health_armor_stay: false,
        ..on
    };
    let health = items::effect_for_class("SHealthItemMEntity").unwrap();
    assert!(items::stays_for_others(&health, Some(&on)));
    assert!(!items::stays_for_others(&health, Some(&off)));
    assert!(!items::stays_for_others(&health, None), "one seat: removed");
    assert!(items::stays_for_others(
        &ItemEffect::PowerUp(PowerUpIndex::Speed),
        Some(&on)
    ));
    assert!(!items::stays_for_others(
        &ItemEffect::PowerUp(PowerUpIndex::Damage),
        Some(&on)
    ));
    assert!(!items::stays_for_others(&ItemEffect::Life, Some(&on)));
    assert!(!items::stays_for_others(
        &ItemEffect::Treasure { score: 100 },
        Some(&on)
    ));
}

#[test]
fn seat_a_takes_a_health_pack_and_seat_b_still_can() {
    let (mut host, mut client_a, mut client_b, at) = team();
    let take = |host: &mut PlaySession, slot| {
        host.as_player(slot, |s| {
            s.vitals = PlayerVitals::spawn(50.0, 0.0);
            let n = s.collect_pickups(None).len();
            (n, s.vitals.health())
        })
        .unwrap()
    };
    assert!(sees(&client_a, at) || client_a.gameplay().item_count() > 2);
    let (n, health) = take(&mut host, A);
    assert_eq!((n, health > 50.0), (1, true));
    assert_eq!(
        host.gameplay().item_count(),
        3,
        "the pack stays in the world"
    );
    assert_eq!(take(&mut host, A).0, 0, "A cannot take it twice");
    send(&host, &mut client_a, 10, A);
    send(&host, &mut client_b, 10, B);
    assert!(!sees(&client_a, at), "A's client hides it");
    assert!(sees(&client_b, at), "B's client still shows it");
    let (n, health) = take(&mut host, B);
    assert_eq!((n, health > 50.0), (1, true), "B takes it once as well");
    send(&host, &mut client_b, 11, B);
    assert!(!sees(&client_b, at));
    assert_eq!(take(&mut host, B).0, 0);
}

/// T08-125: after the team died and the host made the world again, a client still knows whose screen it is: what he takes
/// from then on goes from it, and what a teammate takes stays.
#[test]
fn in_a_world_made_again_a_taken_pack_goes_from_the_takers_screen() {
    let (mut host, mut client_a, mut client_b, at) = team();
    // The copies of the level the three make their worlds from again have the pack too; they are from before anybody
    // had a seat.
    for s in [&mut host, &mut client_a, &mut client_b] {
        let mut level = s.gameplay().clone();
        level.set_local_slot(0);
        s.level_boot = Some(Box::new(level));
    }
    send(&host, &mut client_a, 10, A);
    send(&host, &mut client_b, 10, B);
    host.gameplay = host.level_boot.as_deref().unwrap().clone();
    host.world_epoch = host.world_epoch.wrapping_add(1);
    host.coop_views_resync_all();
    let taken = host.as_player(A, |s| {
        s.vitals = PlayerVitals::spawn(50.0, 0.0);
        s.collect_pickups(None).len()
    });
    assert_eq!(taken, Some(1));
    send(&host, &mut client_a, 11, A);
    send(&host, &mut client_b, 11, B);
    assert_eq!(client_a.replica_progress().1, 2, "he follows the new world");
    assert!(!sees(&client_a, at), "A took it");
    assert!(sees(&client_b, at), "B did not");
}

/// T08-125: an item that was gone before a client came is not on his screen, though the first snapshot made for him was
/// lost: it is whole again until he confirms one, for only a whole one tells him what was gone before.
#[test]
fn a_client_whose_first_snapshot_was_lost_sees_no_item_that_was_gone() {
    let (mut host, _, mut client, at) = team();
    take_for_all(&mut host);
    assert!(!sees(&host, at) && sees(&client, at));
    let snapshot = |tick: u32, acked: &[u32]| {
        host.coop_set_client_ack(B.0, tick, acked);
        encode_snapshot_budgeted(&host, B)
    };
    let _lost = snapshot(10, &[]);
    for tick in [12, 14] {
        let bytes = snapshot(tick, &[]);
        apply_snapshot(&mut client, tick, 0, &bytes);
    }
    assert!(!sees(&client, at));
    // Once he has confirmed one they are partial.
    assert_ne!(snapshot(16, &[12, 14])[3], 0);
}

/// T10-151: with the host's option off the first one to take an item takes it from everybody.
#[test]
fn with_the_option_off_the_first_taker_takes_it_for_all() {
    let (mut host, .., at) = team();
    take_for_all(&mut host);
    assert!(!sees(&host, at), "gone for B too");
}

/// A takes the pack where the host's option says that it is gone for everybody then.
fn take_for_all(host: &mut PlaySession) {
    let rules = host.game_mode_mut().rules_mut();
    let toggles = crate::rules::GameRuleToggles {
        health_armor_stay: false,
        ..*rules.toggles()
    };
    rules.set_toggles(toggles);
    let taken = host.as_player(A, |s| {
        s.vitals = PlayerVitals::spawn(50.0, 0.0);
        s.collect_pickups(None).len()
    });
    assert_eq!(taken, Some(1));
}

/// A Serious Bomb that lies at `at`.
fn bomb_at(at: Vec3) -> ss2_sim::Record {
    use ss2_sim::{Record, RecordValue};
    let class = "SSeriousBombItemEntity";
    Record {
        placement: item_record(10, [at.x, at.y, at.z]).placement,
        ..Record::new(10, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(10))
}

/// T09-925: a Serious Bomb (they lie in the secrets) is there for every player once, as the other weapons are.
#[test]
fn a_serious_bomb_is_there_for_every_player() {
    use crate::weapon_data::{AmmoKind, WeaponDataCache};
    use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons, PlayerWeapons};
    let no_weapons = |_| {
        let vfs = ss2_vfs::MemoryVfs::from_files([]).unwrap();
        let mut cache = WeaponDataCache::new(false);
        PlayerWeapons::new(
            OwnedWeapons::EMPTY,
            AutoChangeWeapon::Off,
            999,
            &mut cache,
            &vfs,
        )
    };
    let (mut host, mut client_a, mut client_b, at) = team();
    for s in [&mut host, &mut client_a, &mut client_b] {
        s.gameplay_mut().spawn_records(&[bomb_at(at)]);
    }
    let mut hands: [PlayerWeapons; 2] = std::array::from_fn(no_weapons);
    let mut take = |host: &mut PlaySession, slot: PlayerSlot| {
        let hands = &mut hands[usize::from(slot.0) - 1];
        host.as_player(slot, |s| s.collect_pickups(Some(hands)));
        hands.ammo().count(AmmoKind::SeriousBombs)
    };
    let lies = |s: &PlaySession| {
        s.gameplay()
            .alive_items()
            .any(|i| i.effect().is_serious_bomb())
    };
    assert_eq!(take(&mut host, A), 1);
    assert_eq!(take(&mut host, A), 1, "once each");
    send(&host, &mut client_a, 10, A);
    send(&host, &mut client_b, 10, B);
    assert!(!lies(&client_a), "A has it");
    assert!(lies(&client_b), "and B still finds it");
    assert_eq!(take(&mut host, B), 1);
    send(&host, &mut client_b, 11, B);
    assert!(!lies(&client_b));
}

/// T10-151: disabled Serious Bombs are hidden on every machine, nobody can take one, and one that is owned is lost.
#[test]
fn disabled_serious_bombs_are_gone_for_everybody() {
    let (mut host, mut client_a, _, at) = team();
    let bomb = bomb_at(at);
    for s in [&mut host, &mut client_a] {
        s.gameplay_mut().spawn_records(std::slice::from_ref(&bomb));
    }
    // The host stands clear of the health pack.
    host.teleport(at + Vec3::new(5.0, 0.0, 0.0));
    // All that differs between the calls is whether the bomb is listed.
    let listed = |s: &PlaySession| s.gameplay().alive_items().count();
    let all = (listed(&host), listed(&client_a));
    let disable = |host: &mut PlaySession, on| {
        let rules = host.game_mode_mut().rules_mut();
        let toggles = crate::rules::GameRuleToggles {
            disable_serious_bombs: on,
            ..*rules.toggles()
        };
        rules.set_toggles(toggles);
        // The rules reach the world with the next look for pickups.
        host.collect_pickups(None);
    };
    disable(&mut host, true);
    send(&host, &mut client_a, 10, A);
    assert_eq!((listed(&host), listed(&client_a)), (all.0 - 1, all.1 - 1));
    disable(&mut host, false);
    send(&host, &mut client_a, 11, A);
    assert_eq!((listed(&host), listed(&client_a)), all, "and back");
}

#[test]
fn a_one_seat_pickup_is_removed_as_before() {
    let (mut host, _) = pair();
    run(&mut host, 2);
    let at = host.feet();
    host.gameplay_mut()
        .spawn_records(&[item_record(9, [at.x, at.y + 0.5, at.z])]);
    host.vitals = PlayerVitals::spawn(50.0, 0.0);
    let before = host.gameplay().item_count();
    assert_eq!(host.collect_pickups(None).len(), 1);
    assert_eq!(host.gameplay().item_count(), before - 1);
}

#[test]
fn an_untaken_item_costs_no_bytes_and_a_delta_does_not_grow() {
    let (mut host, _, _, _) = team();
    host.step_seats(&[], DT);
    let a = encode_snapshot(&host, PlayerSlot(1));
    run(&mut host, 2);
    let b = encode_snapshot(&host, PlayerSlot(1));
    assert_eq!(a.len(), b.len());
    // Taking sets one byte on that item and nothing else.
    host.as_player(A, |s| s.vitals = PlayerVitals::spawn(50.0, 0.0));
    assert_eq!(
        host.as_player(A, |s| s.collect_pickups(None).len()),
        Some(1)
    );
    let c = encode_snapshot(&host, PlayerSlot(1));
    println!(
        "snapshot {} bytes untaken, {} with one mask byte",
        b.len(),
        c.len()
    );
    assert!(c.len() <= b.len() + 1);
}

/// T09-855: what one player took stays hidden for him when he comes back, not for another who
/// gets his slot.
#[test]
fn a_newcomer_in_a_freed_slot_sees_what_the_one_before_him_took() {
    let (mut host, .., at) = team();
    let take = |host: &mut PlaySession| {
        host.as_player(A, |s| {
            s.teleport(Vec3::new(at.x, at.y - 0.5, at.z));
            s.vitals = PlayerVitals::spawn(50.0, 0.0);
            s.collect_pickups(None).len()
        })
    };
    assert_eq!(take(&mut host), Some(1));
    host.unseat_player(A);
    assert!(host.seat_player(A, "A"), "he comes back");
    assert_eq!(take(&mut host), Some(0), "not a second time");
    host.unseat_player(A);
    assert!(host.seat_player(A, "Newcomer"));
    assert_eq!(take(&mut host), Some(1));
}

/// T09-855: a saved game remembers who the takes are of.
#[test]
fn a_loaded_game_gives_a_newcomer_the_pickups_of_the_one_who_is_gone() {
    let (mut host, .., at) = team();
    let take = |host: &mut PlaySession| {
        host.as_player(A, |s| {
            s.teleport(Vec3::new(at.x, at.y - 0.5, at.z));
            s.vitals = PlayerVitals::spawn(50.0, 0.0);
            s.collect_pickups(None).len()
        })
    };
    assert_eq!(take(&mut host), Some(1));
    let saved = host.save_state().unwrap();
    for (name, packs) in [("A", 0), ("Newcomer", 1)] {
        // He comes after the load, or sits there as it happens.
        for seated_first in [false, true] {
            let (mut next, ..) = team();
            next.unseat_player(A);
            if seated_first {
                assert!(next.seat_player(A, name));
            }
            next.load_state(&saved).unwrap();
            if !seated_first {
                assert!(next.seat_player(A, name));
            }
            assert_eq!(take(&mut next), Some(packs), "{name} {seated_first}");
        }
    }
}

/// A spawner and the health pack it copies.
fn pack_spawner() -> [ss2_sim::Record; 2] {
    use ss2_sim::{Record, RecordValue, Transform};
    let spawner = Record {
        placement: Some(Transform::from_translation([6.0, 0.0, -9.0])),
        ..Record::new(300, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(300))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(100_000))
    .member("SSpawnerEntity", "3", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "4", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "5", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "23", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(301)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3));
    [spawner, item_record(301, [-20.0, 0.5, -20.0])]
}

/// T08-116: a pack a spawner made and one seat took stays for the others, and a player who joins later still gets it.
#[test]
fn a_spawned_pack_that_stays_is_still_the_spawners_for_a_late_joiner() {
    let records = pack_spawner();
    let (mut host, _) = pair();
    let (_, mut late) = pair();
    run(&mut host, 2);
    assert!(host.seat_player(A, "A"));
    assert!(host.seat_player(B, "B"));
    host.step_seats(&[], DT);
    late.become_replica(B);
    for s in [&mut host, &mut late] {
        s.gameplay_mut().spawn_records(&records);
    }
    let id = host.gameplay().spawner_ids().next().expect("a spawner");
    let made = host.gameplay_mut().trigger_spawner_spawn_one(id);
    assert!(made.is_some(), "the spawner makes a pack");
    run(&mut host, 30);
    let at = host
        .gameplay()
        .replica_capture()
        .items
        .iter()
        .find(|i| !i.spawner.is_null())
        .map(|i| i.position)
        .expect("the spawned pack");
    let took = host.as_player(A, |s| {
        s.teleport(at);
        s.vitals = PlayerVitals::spawn(50.0, 0.0);
        s.collect_pickups(None).len()
    });
    assert_eq!(took, Some(1), "A takes it");
    let packs = host.gameplay().item_count();
    // The pack is still there for B, and the host still says whose copy it is.
    let capture = host.gameplay().replica_capture();
    let net = capture
        .items
        .iter()
        .find(|i| i.position == at)
        .expect("the pack stays");
    assert!(!net.spawner.is_null(), "a pick does not make it nobody's");
    send(&host, &mut late, 10, B);
    assert_eq!(
        late.gameplay().item_count(),
        packs,
        "a late joiner gets the pack too"
    );
}

/// T08-116: the host says that something is gone which the client never had; the client numbers what it makes itself, so
/// that the host's number may be the one of another thing the client made. That one stays.
#[test]
fn a_gone_id_the_client_never_had_takes_nothing_else_with_it() {
    let records = pack_spawner();
    let (mut host, _) = pair();
    let (_, mut client) = pair();
    for s in [&mut host, &mut client] {
        s.gameplay_mut().spawn_records(&records);
    }
    let spawner = host.gameplay().spawner_ids().next().expect("a spawner");
    let first = host
        .gameplay_mut()
        .trigger_spawner_spawn_one(spawner)
        .expect("a first pack");
    let second = host
        .gameplay_mut()
        .trigger_spawner_spawn_one(spawner)
        .expect("a second pack");
    // The client hears of the second pack only; it numbers it as the first one is numbered on the host.
    let mut told = host.gameplay().replica_capture();
    told.items.retain(|b| b.id == second);
    told.puppets.clear();
    told.partial = true;
    assert_eq!(told.items.len(), 1);
    let before = client.gameplay().item_count();
    client.gameplay_mut().replica_apply(&told);
    assert_eq!(client.gameplay().item_count(), before + 1);
    let there = client.gameplay().replica_local_id(second.to_u64());
    assert_eq!(
        there.index(),
        first.index(),
        "the two worlds number the pack alike, which is what this is about"
    );
    assert!(
        client.gameplay().replica_local_id(first.to_u64()).is_null(),
        "the first pack has no counterpart here"
    );
    let gone = WorldNet {
        partial: true,
        destroyed: vec![first],
        ..WorldNet::default()
    };
    client.gameplay_mut().replica_apply(&gone);
    assert_eq!(
        client.gameplay().item_count(),
        before + 1,
        "the second pack is still there"
    );
}

/// T08-173: the taker hears it as his own, everybody else where he is; a guest's was heard by the host alone.
#[test]
fn what_a_guest_takes_is_heard_by_him_and_by_the_others() {
    use crate::world_sounds::WorldSound;
    let (mut host, mut client_a, mut client_b, at) = team();
    let mut pack = item_record(10, at.to_array());
    pack = pack.member(
        "SBaseItemEntity",
        "en_strBodyPath",
        ss2_sim::RecordValue::Text("i.mdl".into()),
    );
    host.gameplay_mut().spawn_records(&[pack]);
    for (client, slot) in [(&mut client_a, A), (&mut client_b, B)] {
        send(&host, client, 9, slot);
        client.gameplay_mut().take_world_sounds();
    }
    host.take_events();
    host.as_player(A, |s| {
        s.vitals = PlayerVitals::spawn(10.0, 0.0);
        s.collect_pickups(None)
    });
    host.step_seats(&[], DT);
    let told = host.take_events();
    let heard = |client: &mut PlaySession| {
        told.iter().for_each(|e| client.apply_event(e));
        let sounds = client.gameplay_mut().take_world_sounds();
        let picked = sounds.into_iter().filter_map(|s| match s {
            WorldSound::PickedUp { .. } => Some("mine"),
            WorldSound::OtherPickup { .. } => Some("another's"),
            _ => None,
        });
        picked.collect::<Vec<_>>()
    };
    assert_eq!(heard(&mut client_a), ["mine"]);
    assert_eq!(heard(&mut client_b), ["another's"]);
}
