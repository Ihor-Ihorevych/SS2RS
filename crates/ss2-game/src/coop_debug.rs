//! A desync detector for co-op (T08-046): compares a host session with a replica session field by field and names the
//! first thing that differs, within what a snapshot can carry (positions to 1/64 m, angles to 16 bits).
//!
//! For tests and the debug tools; nothing in the game loop calls it. Compare only once the stream has settled (the
//! replica is always a little behind a moving host).

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::EntityId;

use super::PlaySession;
use super::coop_replication::POSITION_UNIT;
use crate::entities::replica::{BodyNet, PuppetNet};

/// How far a position that went through a snapshot may be from the original.
const POS_TOL: f32 = POSITION_UNIT * 0.51;
/// Angles are sent in 16 bits of a turn: 1e-4 rad with some room.
const ANGLE_TOL: f32 = 2.0e-4;
/// How far the live local player (predicted) or a drawn remote player may be from the host's.
const LIVE_TOL: f32 = 0.1;
/// Matrix elements: scale goes in 1/2048, rotation in 1/32767.
const MATRIX_TOL: f32 = 0.02;

fn near(a: Vec3, b: Vec3, tol: f32) -> bool {
    (a - b).abs().max_element() <= tol
}

fn angle_near(a: f32, b: f32) -> bool {
    let d = (a - b).rem_euclid(std::f32::consts::TAU);
    d.min(std::f32::consts::TAU - d) <= ANGLE_TOL
}

fn matrix_near(a: &Mat4, b: &Mat4) -> bool {
    a.to_cols_array()
        .iter()
        .zip(b.to_cols_array())
        .all(|(x, y)| (x - y).abs() <= MATRIX_TOL)
}

/// The first field in which `replica` disagrees with `host`, as text with both values; `None` when they agree.
///
/// Compared: every seated player (position, view, vitals, weapon, inventory, as sent and as live on the replica),
/// the kill and score counters, the puppets (position, matrix, health, alive, hidden, animation), the items and
/// props, the breakable phases, the doors and movers, the corpses and the level's progress.
#[must_use]
pub fn first_difference(host: &PlaySession, replica: &PlaySession) -> Option<String> {
    players(host, replica)
        .or_else(|| counters(host, replica))
        .or_else(|| world(host, replica))
}

fn players(host: &PlaySession, replica: &PlaySession) -> Option<String> {
    let seats = host.seated();
    let sent = replica.replica_players();
    if sent.len() != seats.len() {
        return Some(format!(
            "players sent: host seats {seats:?}, replica was told of {}",
            sent.len()
        ));
    }
    for slot in seats {
        let h = host.player_info(slot)?;
        let Some(s) = sent.iter().find(|p| p.slot == slot) else {
            return Some(format!("player {}: not in the replica's list", slot.0));
        };
        let who = format!("player {}", slot.0);
        if h.alive != s.alive {
            return Some(format!("{who} alive: host {} replica {}", h.alive, s.alive));
        }
        if h.health != s.health {
            return Some(format!(
                "{who} health: host {} replica {}",
                h.health, s.health
            ));
        }
        if h.armor != s.armor {
            return Some(format!("{who} armor: host {} replica {}", h.armor, s.armor));
        }
        if !near(h.feet, s.feet, POS_TOL) {
            return Some(format!(
                "{who} feet: host {:?} replica {:?}",
                h.feet, s.feet
            ));
        }
        if !angle_near(h.yaw, s.yaw) || !angle_near(h.pitch, s.pitch) {
            return Some(format!(
                "{who} view: host ({}, {}) replica ({}, {})",
                h.yaw, h.pitch, s.yaw, s.pitch
            ));
        }
        if h.held_weapon != s.weapon {
            return Some(format!(
                "{who} weapon: host {:?} replica {:?}",
                h.held_weapon, s.weapon
            ));
        }
        if h.grounded != s.grounded || h.crouched != s.crouched {
            return Some(format!(
                "{who} stance: host grounded {} crouched {} replica grounded {} crouched {}",
                h.grounded, h.crouched, s.grounded, s.crouched
            ));
        }
        if h.inventory != s.inventory {
            return Some(format!(
                "{who} inventory: host {:?} replica {:?}",
                h.inventory, s.inventory
            ));
        }
        // The replica's own seat as the game reads it.
        let Some(live) = replica.player_info(slot) else {
            return Some(format!("{who}: not seated on the replica"));
        };
        if live.alive != h.alive || live.health != h.health || live.armor != h.armor {
            return Some(format!(
                "{who} live vitals: host alive {} health {} armor {} replica alive {} health {} armor {}",
                h.alive, h.health, h.armor, live.alive, live.health, live.armor
            ));
        }
        if !near(live.feet, h.feet, LIVE_TOL) {
            return Some(format!(
                "{who} live feet: host {:?} replica {:?}",
                h.feet, live.feet
            ));
        }
        if live.held_weapon != h.held_weapon {
            return Some(format!(
                "{who} live weapon: host {:?} replica {:?}",
                h.held_weapon, live.held_weapon
            ));
        }
    }
    None
}

fn counters(host: &PlaySession, replica: &PlaySession) -> Option<String> {
    let (h, r) = (host.stats(), replica.stats());
    if h.kills != r.kills {
        return Some(format!("kills: host {} replica {}", h.kills, r.kills));
    }
    if h.score != r.score {
        return Some(format!("score: host {} replica {}", h.score, r.score));
    }
    None
}

fn world(host: &PlaySession, replica: &PlaySession) -> Option<String> {
    let h = host.gameplay().replica_capture();
    let r = replica.gameplay().replica_capture();
    if h.puppets.len() != r.puppets.len() {
        return Some(format!(
            "puppet count: host {} replica {}",
            h.puppets.len(),
            r.puppets.len()
        ));
    }
    for hp in &h.puppets {
        let id = replica.gameplay().replica_local_id(hp.id.to_u64());
        let Some(rp) = r.puppets.iter().find(|p| p.id == id) else {
            return Some(format!("puppet {:?}: missing on the replica", hp.id));
        };
        if let Some(d) = puppet_difference(hp, rp) {
            return Some(format!("puppet {:?} {d}", hp.id));
        }
    }
    for (name, hs, rs) in [("item", &h.items, &r.items), ("prop", &h.props, &r.props)] {
        if hs.len() != rs.len() {
            return Some(format!(
                "{name} count: host {} replica {}",
                hs.len(),
                rs.len()
            ));
        }
        for hb in hs {
            let id = replica.gameplay().replica_local_id(hb.id.to_u64());
            let Some(rb) = rs.iter().find(|b| b.id == id) else {
                return Some(format!("{name} {:?}: missing on the replica", hb.id));
            };
            if let Some(d) = body_difference(hb, rb) {
                return Some(format!("{name} {:?} {d}", hb.id));
            }
        }
    }
    if h.breakables != r.breakables {
        return Some(format!(
            "breakable phases: host {:?} replica {:?}",
            h.breakables, r.breakables
        ));
    }
    if let Some(d) = by_id_difference("door", &h.doors, &r.doors) {
        return Some(d);
    }
    if let Some(d) = by_id_difference("mover", &h.movers, &r.movers) {
        return Some(d);
    }
    if h.corpses != r.corpses {
        return Some(format!(
            "corpses: host {} replica {}",
            h.corpses.len(),
            r.corpses.len()
        ));
    }
    let (hp, rp) = (&h.progress, &r.progress);
    if hp.chapter != rp.chapter {
        return Some(format!(
            "chapter: host {:?} replica {:?}",
            hp.chapter, rp.chapter
        ));
    }
    if hp.counter != rp.counter {
        return Some(format!(
            "counter: host {:?} replica {:?}",
            hp.counter, rp.counter
        ));
    }
    if hp.level_exit != rp.level_exit {
        return Some(format!(
            "level exit: host {:?} replica {:?}",
            hp.level_exit, rp.level_exit
        ));
    }
    let timer_differs = match (hp.timer, rp.timer) {
        (None, None) => false,
        (Some(a), Some(b)) => (a.0 - b.0).abs() > 0.002 || (a.1 - b.1).abs() > 0.002,
        _ => true,
    };
    timer_differs.then(|| format!("timer: host {:?} replica {:?}", hp.timer, rp.timer))
}

fn by_id_difference<T: PartialEq + std::fmt::Debug>(
    name: &str,
    h: &[(EntityId, T)],
    r: &[(EntityId, T)],
) -> Option<String> {
    if h.len() != r.len() {
        return Some(format!(
            "{name} count: host {} replica {}",
            h.len(),
            r.len()
        ));
    }
    h.iter().zip(r).find_map(|((hid, hv), (rid, rv))| {
        (hid != rid || hv != rv)
            .then(|| format!("{name} {hid:?}: host {hv:?} replica {rid:?} {rv:?}"))
    })
}

fn puppet_difference(h: &PuppetNet, r: &PuppetNet) -> Option<String> {
    // The replica makes a spawnee from the spawner's template: it must be the same kind of character.
    if h.kind != r.kind {
        return Some(format!("kind: host {:#x} replica {:#x}", h.kind, r.kind));
    }
    if h.alive != r.alive {
        return Some(format!("alive: host {} replica {}", h.alive, r.alive));
    }
    if h.health != r.health {
        return Some(format!("health: host {} replica {}", h.health, r.health));
    }
    if h.hidden != r.hidden {
        return Some(format!("hidden: host {} replica {}", h.hidden, r.hidden));
    }
    if !near(h.position, r.position, POS_TOL) {
        return Some(format!(
            "position: host {:?} replica {:?}",
            h.position, r.position
        ));
    }
    if !matrix_near(&h.transform, &r.transform) {
        return Some(format!(
            "transform: host {:?} replica {:?}",
            h.transform, r.transform
        ));
    }
    if h.intent != r.intent {
        return Some(format!(
            "animation intent: host {:?} replica {:?}",
            h.intent, r.intent
        ));
    }
    // The replica plays the clips on between two snapshots, so how far they have played is not compared.
    if h.locomotion.without_phase() != r.locomotion.without_phase() {
        return Some(format!(
            "movement animation: host {:?} replica {:?}",
            h.locomotion, r.locomotion
        ));
    }
    None
}

fn body_difference(h: &BodyNet, r: &BodyNet) -> Option<String> {
    if h.destroyed != r.destroyed {
        return Some(format!(
            "destroyed: host {} replica {}",
            h.destroyed, r.destroyed
        ));
    }
    if h.taken != r.taken {
        return Some(format!(
            "taken by seats: host {:#b} replica {:#b}",
            h.taken, r.taken
        ));
    }
    if !near(h.position, r.position, POS_TOL) {
        return Some(format!(
            "position: host {:?} replica {:?}",
            h.position, r.position
        ));
    }
    if !matrix_near(&h.transform, &r.transform) {
        return Some(format!(
            "transform: host {:?} replica {:?}",
            h.transform, r.transform
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ss2_sim::{Record, RecordValue, Transform};
    use ss2_world::collision::build_static;
    use ss2_world::scene::LevelScene;

    use super::*;
    use crate::coop::{CoopHost, CoopReplica, PlayerSlot};
    use crate::play::coop_replication::apply_snapshot;

    fn session() -> PlaySession {
        let room = Arc::new(LevelScene::test_room());
        let physics = build_static(&room).unwrap();
        PlaySession::new(room, physics)
    }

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

    /// A host with two seats and a replica that has just been handed its snapshot.
    fn synced() -> (PlaySession, PlaySession) {
        let records = [puppet(1, [3.0, 0.0, -4.0]), puppet(2, [-2.5, 0.0, -6.0])];
        let (mut host, mut replica) = (session(), session());
        host.gameplay_mut().spawn_records(&records);
        replica.gameplay_mut().spawn_records(&records);
        replica.become_replica(PlayerSlot(1));
        assert!(host.add_player(PlayerSlot(1), "Ann"));
        for _ in 0..10 {
            host.step(&[], 1.0 / 60.0);
        }
        let bytes = host.snapshot(PlayerSlot(1));
        apply_snapshot(&mut replica, 10, 0, &bytes);
        (host, replica)
    }

    #[test]
    fn a_replica_that_was_just_told_has_no_difference() {
        let (host, replica) = synced();
        assert_eq!(first_difference(&host, &replica), None);
    }

    #[test]
    fn the_first_difference_names_the_field_and_both_values() {
        let (host, mut replica) = synced();
        let id = replica.gameplay().alive_puppets().next().unwrap().entity;
        replica.gameplay_mut().puppet_mut(id).unwrap().health -= 7.0;
        // The replica's puppets are only compared as captured, so a change in the replica's world shows.
        let d = first_difference(&host, &replica).expect("a difference");
        assert!(d.contains("health") && d.contains("host 100"), "{d}");

        let (mut host, replica) = synced();
        host.gameplay_mut().puppet_mut(id).unwrap().position.x += 0.5;
        let d = first_difference(&host, &replica).expect("a difference");
        assert!(d.contains("position"), "{d}");

        let (mut host, replica) = synced();
        host.seat_player(PlayerSlot(2), "Bob");
        let d = first_difference(&host, &replica).expect("a difference");
        assert!(d.contains("players"), "{d}");
    }

    #[test]
    fn a_missing_puppet_is_named() {
        let (mut host, replica) = synced();
        let id = host.gameplay().alive_puppets().next().unwrap().entity;
        host.gameplay_mut().puppet_mut(id).unwrap().alive = false;
        host.gameplay_mut().sync_deaths();
        let d = first_difference(&host, &replica).expect("a difference");
        assert!(d.contains("puppet count"), "{d}");
    }
}
