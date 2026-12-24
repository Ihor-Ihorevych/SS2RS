//! What scripts switch reaches the other world of the same level.

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::bouncers::Bouncer;
use crate::macros::{ActionOutcome, MacroValue};
use crate::shaker::{Shaker, ShakingParams};

fn placed(id: u32, class: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation([id as f32, 0.0, 0.0])),
        ..Record::new(id, class)
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// Nine barrier fields, a force field, a bouncer, a shaker, a static model and a character.
fn level() -> (GameplayWorld, Vec<EntityId>) {
    let mut records: Vec<_> = (1..=9)
        .map(|id| {
            placed(id, "SBarrierFieldEntity").member(
                "SBarrierFieldEntity",
                "en_bEnabled",
                RecordValue::Int(1),
            )
        })
        .collect();
    records.push(placed(10, "CForceFieldEntity").member(
        "CForceFieldEntity",
        "en_bEnabled",
        RecordValue::Int(1),
    ));
    records.push(placed(11, "CLocatorEntity"));
    records.push(placed(12, "CLocatorEntity"));
    records.push(placed(13, "CStaticModelEntity"));
    records.push(
        placed(14, "SLeggedCharacterEntity")
            .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
            .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100)),
    );
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let ids: Vec<_> = report.entities.iter().map(|&(_, e)| e.unwrap()).collect();
    let pad = Bouncer::new(1, [1.0; 3], Mat4::IDENTITY, Vec3::Y, 10.0);
    world.insert_bouncer(ids[10], pad);
    let params = ShakingParams {
        y_intensity: 1.0,
        y_freq: 3.0,
        fall_off: 100.0,
        damping: 1.0,
        ..ShakingParams::default()
    };
    world.insert_shaker(ids[11], Shaker::new(params));
    (world, ids)
}

fn act(world: &mut GameplayWorld, target: EntityId, name: &str) {
    let outcome = world.action_for_test(MacroValue::Entity(target), name, &[]);
    assert!(
        matches!(outcome, ActionOutcome::Done),
        "{name}: {outcome:?}"
    );
}

#[test]
fn a_client_follows_every_switch() {
    let (mut host, ids) = level();
    let (mut client, same) = level();
    assert_eq!(ids, same);
    act(&mut host, ids[0], "Disable");
    act(&mut host, ids[8], "Disable");
    act(&mut host, ids[9], "Disable");
    act(&mut host, ids[10], "Deactivate");
    act(&mut host, ids[12], "Disappear");
    host.flow.usage.insert(ids[12]);
    host.follow_boss(Some((ids[13], "KWONGO".into())));
    let puppet = host.puppet_mut(ids[13]).unwrap();
    puppet.script.mini_boss = true;
    puppet.invulnerable = true;

    client.switches_follow(&host.switches_net());
    let on: Vec<_> = ids[..9]
        .iter()
        .map(|id| client.barrier_enabled(*id).unwrap())
        .collect();
    assert_eq!(on, [false, true, true, true, true, true, true, true, false]);
    assert_eq!(client.force_field_enabled(ids[9]), Some(false));
    assert!(!client.bouncers[&ids[10]].active);
    assert!(client.is_hidden(ids[12]));
    assert!(client.usage_enabled(ids[12]));
    assert_eq!(client.boss(), Some((ids[13], "KWONGO")));
    assert!(client.boss_invulnerable());
    assert_eq!(client.mini_boss_bars().len(), 1);
    assert_eq!(client.switches_net(), host.switches_net());

    // And back again.
    act(&mut host, ids[0], "Enable");
    act(&mut host, ids[12], "Appear");
    host.follow_boss(None);
    client.switches_follow(&host.switches_net());
    assert_eq!(client.barrier_enabled(ids[0]), Some(true));
    assert!(!client.is_hidden(ids[12]));
    assert_eq!(client.boss(), None);
}

#[test]
fn a_shake_starts_once_on_the_client_dies_down_and_starts_again() {
    let (mut host, ids) = level();
    let (mut client, _) = level();
    let shakes = |w: &GameplayWorld| w.view_shake(Vec3::ZERO).up.abs() > 1.0e-6;
    for _ in 0..2 {
        act(&mut host, ids[11], "StartShaking");
        client.switches_follow(&host.switches_net());
        host.step_shakes(0.05);
        client.replica_advance(0.05);
        assert!(shakes(&host) && shakes(&client));
        // Told again, it does not begin anew.
        client.switches_follow(&host.switches_net());
        assert!(shakes(&client));
        for _ in 0..600 {
            host.step_shakes(0.1);
            client.replica_advance(0.1);
        }
        assert!(!shakes(&client));
        let old = host.switches_net();
        assert_eq!(old.shakes, [0], "nobody who joins now sees it");
        client.switches_follow(&old);
    }
}

#[test]
fn the_switches_of_another_level_change_nothing() {
    let (mut client, ids) = level();
    client.switches_follow(&SwitchesNet {
        on: vec![0; 5],
        shakes: vec![1; 7],
        ..SwitchesNet::default()
    });
    assert_eq!(client.barrier_enabled(ids[0]), Some(true));
    assert!(client.shaker(ids[11]).unwrap().started_at().is_none());
}
