//! T08-152: a co-op guest's own hit must never take an enemy away from the guest while the host's enemy lives on.
//!
//! The guest fires its weapons at once (the prediction of T08-067); the pellets of the shot damage the guest's copies of
//! the enemies like any other target. A copy that the guest's own shot brought to zero was settled as dead and taken out
//! of the world, for good: the host's records of that enemy found nothing to apply to. The enemy was then invisible on
//! the guest, yet it shot, could be hit and dropped its loot.

use super::tests::{pair, puppet, run, session};
use super::*;
use crate::projectile::{DamageHit, DamageTarget as _, DamageType};

/// A hit that kills any puppet of the test room.
fn killing_hit(p: &crate::entities::PuppetRuntime) -> DamageHit {
    DamageHit {
        amount: 1.0e6,
        damage_type: DamageType::Bullet,
        dealer: crate::play::PLAYER_TARGET,
        direction: Vec3::NEG_Z,
        impulse: None,
        point: p.shoot_target(),
    }
}

/// Sends the host's world to the replica as the next snapshot.
fn send(host: &PlaySession, replica: &mut PlaySession, tick: u32) {
    let bytes = encode_snapshot(host, PlayerSlot(1));
    apply_snapshot(replica, tick, 0, &bytes);
}

/// The ids of the puppets of `s`, sorted.
fn ids(s: &PlaySession) -> Vec<EntityId> {
    let mut all: Vec<_> = s.gameplay().alive_puppets().map(|p| p.entity).collect();
    all.sort();
    all
}

/// The replica's shot kills its copy, the host's enemy lives: the next snapshots must show it again.
#[test]
fn an_enemy_the_guest_shot_dead_but_the_host_did_not_is_still_there() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    let before = ids(&replica);
    assert_eq!(before.len(), 3);
    let victim = before[0];

    // What the app does for the guest's shot: the pellets damage, the dead are settled.
    let hit = killing_hit(replica.gameplay().puppet(victim).unwrap());
    let died = replica
        .gameplay_mut()
        .puppet_mut(victim)
        .unwrap()
        .receive_damage(hit);
    assert!(died, "the local hit is deadly");
    replica.gameplay_mut().sync_deaths();

    // The host never saw that shot (a miss there, another roll of the pellets): its enemy goes on.
    for tick in 6..20 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
    }
    assert_eq!(ids(&host).len(), 3, "the host's enemy lives on");
    assert_eq!(ids(&replica), before, "and so does the guest's copy of it");
    let copy = replica.gameplay().puppet(victim).unwrap();
    assert!(copy.alive && copy.health > 0.0, "{}", copy.health);
    assert!(!copy.hidden);
}

/// It stays there at once, not only after the next snapshot, and it is not settled as dead (no body, no cry, no
/// burst, no death spawner) on a machine that has not seen the death.
#[test]
fn a_local_kill_on_the_guest_settles_nothing() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    let victim = ids(&replica)[1];
    let health = replica.gameplay().puppet(victim).unwrap().health;
    let hit = killing_hit(replica.gameplay().puppet(victim).unwrap());
    replica
        .gameplay_mut()
        .puppet_mut(victim)
        .unwrap()
        .receive_damage(hit);
    let settled = replica.gameplay_mut().sync_deaths();
    assert_eq!(settled, 0, "nothing is taken out");
    assert_eq!(replica.gameplay().corpses().count(), 0, "no body");
    let copy = replica.gameplay().puppet(victim).unwrap();
    assert!(copy.alive, "it is alive here until the host says it is not");
    assert_eq!(copy.health, health, "with the health the host told");
}

/// The host's own death of an enemy still takes the copy away, once, as before.
#[test]
fn a_death_the_host_tells_still_takes_the_copy_away() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    let victim = ids(&replica)[2];
    let hit = killing_hit(host.gameplay().puppet(victim).unwrap());
    host.gameplay_mut()
        .puppet_mut(victim)
        .unwrap()
        .receive_damage(hit);
    host.gameplay_mut().sync_deaths();
    for tick in 6..10 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
    }
    assert!(replica.gameplay().puppet(victim).is_none());
    assert_eq!(replica.gameplay().puppet_count(), 2);
}

/// T09-942: on a guest's screen too, who dies burning burns on as a body.
#[test]
fn a_guest_sees_the_body_burn_on() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    let victim = ids(&host)[2];
    let puppet = host.gameplay().puppet(victim).unwrap();
    let (target, hit) = (puppet.target_id(), killing_hit(puppet));
    host.flames.ignite(target, Vec3::Y);
    send(&host, &mut replica, 5);
    let burns = |s: &PlaySession| s.burning_puppets().iter().any(|b| b.entity == victim);
    assert!(burns(&replica), "alive and burning");
    host.gameplay_mut()
        .puppet_mut(victim)
        .unwrap()
        .receive_damage(hit);
    host.gameplay_mut().sync_deaths();
    for tick in 6..10 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
        replica.gameplay_mut().replica_advance(1.0 / 60.0);
    }
    assert!(replica.gameplay().puppet(victim).is_none());
    assert!(burns(&host) && burns(&replica), "its body burns");
    host.gameplay_mut().tick_corpses(60.0);
    run(&mut host, 1);
    send(&host, &mut replica, 10);
    replica.gameplay_mut().replica_advance(1.0 / 60.0);
    assert!(!burns(&host) && !burns(&replica), "gone");
}

/// T08-194: and so does one a spawner made, which has another number on the guest than on the host.
#[test]
fn a_guest_sees_the_body_of_a_spawned_enemy_burn_on() {
    use ss2_sim::{Record, RecordValue, Transform};
    let float = |name: &'static str| ("SSpawnerEntity", name, RecordValue::Float(0.0));
    let mut spawner = Record {
        placement: Some(Transform::from_translation([6.0, 0.0, -9.0])),
        ..Record::new(300, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(300))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(100))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(301)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3));
    for (class, name, value) in ["3", "4", "5", "23"].map(float) {
        spawner = spawner.member(class, name, value);
    }
    let level = [spawner, puppet(301, [9.0, 0.0, -9.0])];
    let (mut host, mut replica) = (session(), session());
    host.gameplay_mut().spawn_records(&level);
    replica.gameplay_mut().spawn_records(&level);
    replica.become_replica(PlayerSlot(1));
    let by = host.gameplay().spawner_ids().next().unwrap();
    let spawn = |host: &mut PlaySession| {
        let before = ids(host);
        assert!(host.gameplay_mut().trigger_spawner_spawn_one(by).is_some());
        run(host, 2);
        let new = ids(host).into_iter().find(|id| !before.contains(id));
        new.expect("one more")
    };
    let kill = |host: &mut PlaySession, id| {
        let hit = killing_hit(host.gameplay().puppet(id).unwrap());
        let puppet = host.gameplay_mut().puppet_mut(id).unwrap();
        puppet.receive_damage(hit);
        host.gameplay_mut().sync_deaths();
    };
    // The first comes and goes without the guest, so that the two count differently from here on.
    let unseen = spawn(&mut host);
    kill(&mut host, unseen);
    host.gameplay_mut().tick_corpses(60.0);
    let victim = spawn(&mut host);
    let target = host.gameplay().puppet(victim).unwrap().target_id();
    host.flames.ignite(target, Vec3::Y);
    send(&host, &mut replica, 5);
    let local = replica.gameplay().replica_local_id(victim.to_u64());
    assert_ne!(local, victim, "another number here");
    let burning = |s: &PlaySession| -> Vec<_> {
        let all = s.burning_puppets();
        all.iter().map(|b| b.entity).collect()
    };
    assert_eq!(burning(&replica), [local], "alive and burning");
    kill(&mut host, victim);
    for tick in 6..10 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
        replica.gameplay_mut().replica_advance(1.0 / 60.0);
    }
    assert!(replica.gameplay().puppet(local).is_none());
    assert_eq!(burning(&host), [victim]);
    assert_eq!(burning(&replica), [victim], "its body burns");
    host.gameplay_mut().tick_corpses(60.0);
    run(&mut host, 1);
    send(&host, &mut replica, 10);
    replica.gameplay_mut().replica_advance(1.0 / 60.0);
    assert!(burning(&replica).is_empty(), "gone");
}

/// What a script's `Disappear` and `Appear` do to the roster the draws are made from: a puppet that shows itself again must
/// be drawn again (the draws are made again only when the roster changes).
#[test]
fn a_puppet_that_appears_or_hides_changes_the_roster_of_the_draws() {
    let (mut host, _) = pair();
    run(&mut host, 2);
    let id = ids(&host)[0];
    let target = crate::macros::MacroValue::Entity(id);
    let serial = host.gameplay().roster_serial();
    host.gameplay_mut()
        .action_for_test(target.clone(), "Disappear", &[]);
    assert!(host.gameplay().alive_puppets().all(|p| p.entity != id));
    let hidden = host.gameplay().roster_serial();
    assert!(hidden > serial, "it leaves the draws");
    host.gameplay_mut()
        .action_for_test(target.clone(), "Appear", &[]);
    assert!(host.gameplay().alive_puppets().any(|p| p.entity == id));
    assert!(
        host.gameplay().roster_serial() > hidden,
        "it is drawn again"
    );
}

/// The same on a guest, where the host's word is the only thing that shows or hides a puppet.
#[test]
fn a_puppet_the_host_shows_or_hides_changes_the_guests_roster_too() {
    let (mut host, mut replica) = pair();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    let id = ids(&replica)[0];
    let target = crate::macros::MacroValue::Entity(id);
    for (tick, action, shown) in [(6, "Disappear", false), (7, "Appear", true)] {
        let before = replica.gameplay().roster_serial();
        host.gameplay_mut()
            .action_for_test(target.clone(), action, &[]);
        run(&mut host, 1);
        send(&host, &mut replica, tick);
        assert_eq!(
            replica.gameplay().alive_puppets().any(|p| p.entity == id),
            shown
        );
        assert!(replica.gameplay().roster_serial() > before, "{action}");
    }
}

/// T08-155: a room of the host and its guest with a box that breaks into another one and a static model that breaks.
fn pair_with_breakables() -> (PlaySession, PlaySession, EntityId, EntityId) {
    let (mut host, mut replica) = pair();
    let mut made = Vec::new();
    for s in [&mut host, &mut replica] {
        let world = s.gameplay_mut();
        let half = Vec3::splat(0.5);
        let crate_id = world.test_add_box_prop(100, Vec3::new(4.0, 0.5, 4.0), half, 100.0);
        world.test_give_substitute(crate_id, Vec3::ZERO, half * 0.5);
        world.test_give_range_damage(
            crate_id,
            crate::props::RangeDamage {
                damage: 1.0,
                falloff: 1.0,
                hot_spot: 0.5,
                impulse: 0.0,
                up_ratio: 0.0,
            },
        );
        let model = ss2_sim::Record {
            placement: Some(ss2_sim::Transform::from_translation([0.0, 1.5, -10.0])),
            ..ss2_sim::Record::new(101, "CStaticModelEntity")
        }
        .member("CEntity", "1", ss2_sim::RecordValue::Int(101));
        let wall = world.spawn_records(&[model]).entities[0].1.unwrap();
        let mut setup = crate::entities::StaticSetup::vanishing(101);
        setup.phases[0].custom = Some(crate::props::Custom {
            health: 10,
            ..world.test_custom(crate_id)
        });
        assert_eq!(world.register_static_breakables(vec![setup]), 1);
        made.push((crate_id, wall));
    }
    assert_eq!(made[0], made[1], "the level's own ids are the same on both");
    (host, replica, made[0].0, made[0].1)
}

/// Hits the props and the scenery of `s` that are at `ids`, hard, as a pellet does, and settles it as the app does.
fn shoot(s: &mut PlaySession, ids: &[EntityId]) {
    let colliders: Vec<_> = ids
        .iter()
        .map(|&id| s.gameplay().test_collider_of(id).unwrap())
        .collect();
    for t in s.gameplay_mut().damage_targets_mut() {
        if colliders.contains(&t.collider_id()) {
            t.receive_damage(DamageHit {
                amount: 1.0e4,
                damage_type: DamageType::Bullet,
                dealer: crate::play::PLAYER_TARGET,
                direction: Vec3::NEG_Z,
                impulse: None,
                point: Vec3::ZERO,
            });
        }
    }
    s.gameplay_mut().sync_deaths();
}

/// How far a prop and a static model are broken.
fn broken(s: &PlaySession, prop: EntityId, wall: EntityId) -> (u8, usize) {
    (
        s.gameplay().test_substituted(prop),
        s.gameplay().static_breakable(wall).unwrap().phase(),
    )
}

/// T08-155: the guest's own shot broke a crate and a wall for good on the guest, while the host's stood: the guest walked
/// into what was not there, and was set back.
#[test]
fn what_only_the_guests_own_shot_broke_stands_on_the_guest_too() {
    let (mut host, mut replica, prop, wall) = pair_with_breakables();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    shoot(&mut replica, &[prop, wall]);
    assert_eq!(broken(&replica, prop, wall), (0, 0), "at once");
    for tick in 6..12 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
    }
    assert_eq!(broken(&host, prop, wall), (0, 0), "the host's stand");
    assert_eq!(broken(&replica, prop, wall), (0, 0), "and the guest's");
}

/// T08-155: the host's word still breaks both, by one phase, also right after the guest's own shot at them.
#[test]
fn what_the_host_breaks_breaks_on_the_guest_once() {
    let (mut host, mut replica, prop, wall) = pair_with_breakables();
    run(&mut host, 5);
    send(&host, &mut replica, 5);
    shoot(&mut replica, &[prop, wall]);
    shoot(&mut host, &[prop, wall]);
    assert_eq!(broken(&host, prop, wall), (1, 1), "the harness breaks them");
    for tick in 6..12 {
        run(&mut host, 1);
        send(&host, &mut replica, tick);
    }
    assert_eq!(broken(&replica, prop, wall), (1, 1));
}
