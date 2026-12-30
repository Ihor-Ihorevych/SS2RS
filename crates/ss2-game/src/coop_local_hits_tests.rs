//! T08-152: a co-op guest's own hit must never take an enemy away from the guest while the host's enemy lives on.
//!
//! The guest fires its weapons at once (the prediction of T08-067); the pellets of the shot damage the guest's copies of
//! the enemies like any other target. A copy that the guest's own shot brought to zero was settled as dead and taken out
//! of the world, for good: the host's records of that enemy found nothing to apply to. The enemy was then invisible on
//! the guest, yet it shot, could be hit and dropped its loot.

use super::tests::{pair, run};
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
