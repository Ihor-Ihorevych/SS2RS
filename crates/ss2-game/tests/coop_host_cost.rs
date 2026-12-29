//! T08-146: what a co-op host pays per tick to make the snapshots of its guests, over a made-up world of a level's size (no game
//! data). A timing probe, not a check: it is ignored, run it by hand, a release build for numbers worth comparing:
//!
//! `cargo test --release -p ss2-game --test coop_host_cost -- --ignored --nocapture --test-threads 1`
//!
//! It prints one line `cost coop_snapshots ...` with the mean and the worst time of one tick's snapshots for all viewers.

use std::sync::Arc;
use std::time::Instant;

use ss2_game::coop::PlayerSlot;
use ss2_game::play::PlaySession;
use ss2_game::play::coop_replication::encode_snapshots_budgeted;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("SHealthItemMEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A host with four guests, `puppets` puppets and `items` pickups spread over a ring 300 m wide round the players.
fn world(puppets: u32, items: u32) -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut host = PlaySession::new(room, physics);
    for slot in 1..=4 {
        assert!(host.seat_player(PlayerSlot(slot), &format!("Guest{slot}")));
    }
    let feet = host.player_info(PlayerSlot::HOST).unwrap().feet;
    let ring = |i: u32, n: u32| {
        let (r, a) = (5.0 + 295.0 * (i as f32 / n as f32), i as f32 * 0.7);
        [feet.x + r * a.cos(), feet.y, feet.z + r * a.sin()]
    };
    let mut records: Vec<Record> = (0..puppets)
        .map(|i| puppet(10_000 + i, ring(i, puppets)))
        .collect();
    records.extend((0..items).map(|i| item(40_000 + i, ring(i, items))));
    host.gameplay_mut().spawn_records(&records);
    host
}

#[test]
#[ignore = "a timing probe: run by hand, see the module docs"]
fn the_snapshots_of_a_level_sized_world_for_four_viewers() {
    let mut host = world(1_600, 800);
    let viewers = [PlayerSlot(1), PlayerSlot(2), PlayerSlot(3), PlayerSlot(4)];
    let mut ids: Vec<_> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    ids.sort_by_key(|id| id.to_u64());
    let entities = ids.len();
    let (warm, ticks) = (40u32, 200u32);
    let (mut total, mut worst, mut bytes) = (0u128, 0u128, 0usize);
    for tick in 1..=warm + ticks {
        // A twentieth of the puppets walk each tick, a different twentieth each time.
        for (k, id) in ids
            .iter()
            .enumerate()
            .filter(|(k, _)| k % 20 == (tick as usize) % 20)
        {
            host.gameplay_mut().puppet_mut(*id).unwrap().position.x +=
                0.05 * (1.0 + (k % 3) as f32);
        }
        for v in viewers {
            host.coop_set_client_ack(v.0, tick, &[tick.saturating_sub(1)]);
        }
        let at = Instant::now();
        let out = encode_snapshots_budgeted(&host, &viewers);
        let took = at.elapsed().as_nanos();
        if tick > warm {
            total += took;
            worst = worst.max(took);
            bytes += out.iter().map(Vec::len).sum::<usize>();
        }
    }
    let mean = total / u128::from(ticks);
    println!(
        "cost coop_snapshots entities={entities} viewers={} mean_us={} worst_us={} mean_bytes={}",
        viewers.len(),
        mean / 1000,
        worst / 1000,
        bytes / ticks as usize
    );
    assert!(mean > 0);
}
