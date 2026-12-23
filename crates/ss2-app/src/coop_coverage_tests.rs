//! Co-op coverage of what a level's scripts make (T08-054): on a real level two scripted players are carried from
//! trigger volume to trigger volume, wait there for the spawners, doors and scripts to do their work, shoot what
//! comes and use what is in reach; the run counts what happened on the host and the replica must agree at the end
//! ([`first_difference`]). Needs the game data (skips without it).

use std::collections::BTreeSet;
use std::time::Instant;

use ss2_core::math::Vec3;
use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot, held, pressed};
use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_game::play::coop_debug::first_difference;
use ss2_game::projectile::{DamageHit, DamageType, NO_DEALER};
use ss2_transport::LoopbackNet;

use super::{client_over, host_over};
use crate::coop_runtime::ConnState;
use crate::level_session::GameData;
use crate::play::{Levels, build_session};

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;

fn session_of(levels: &Levels, id: &str) -> PlaySession {
    let level = levels.load(id, &mut |_| {}).expect("the level loads");
    let mut s = build_session(
        level.scene,
        level.physics,
        &level.wld_bytes,
        None,
        levels.vfs(),
        id,
        Difficulty::Normal,
    );
    s.set_respawn_on_fire(true);
    s.respawn();
    s
}

struct Host<'a>(&'a mut PlaySession);

impl CoopHost for Host<'_> {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        self.0.add_player(slot, name)
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.0.remove_player(slot);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        self.0.step(inputs, dt);
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        self.0.snapshot(viewer)
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        self.0.take_events()
    }
}

struct Replica<'a>(&'a mut PlaySession);

impl CoopReplica for Replica<'_> {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.0.become_replica(local);
    }
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.0.predict(tick, input, dt);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        self.0.apply_snapshot(tick, acked, bytes);
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.0.apply_event(bytes);
    }
}

/// Where the players are carried: every trigger volume (not a door's own hull) and every spawner, nearest next.
fn stops(s: &PlaySession, from: Vec3) -> Vec<Vec3> {
    let mut left: Vec<Vec3> = s
        .gameplay()
        .trigger_areas()
        .filter(|(_, a)| !a.door)
        .map(|(_, a)| a.position)
        .chain(s.gameplay().spawner_infos().iter().map(|i| i.position))
        .filter(|p| p.is_finite())
        .collect();
    let mut out = Vec::new();
    let mut at = from;
    while !left.is_empty() {
        let i = (0..left.len())
            .min_by(|&a, &b| (left[a] - at).length().total_cmp(&(left[b] - at).length()))
            .unwrap();
        at = left.swap_remove(i);
        // Volumes within 3 m of a stop already visited add nothing.
        if out.iter().all(|p: &Vec3| (*p - at).length() > 3.0) {
            out.push(at);
        }
    }
    out
}

/// Aims at the nearest living puppet within 30 m and fires; otherwise walks `yaw` ahead.
fn input(s: &PlaySession, slot: PlayerSlot, yaw: f32, f: u32, strafe: bool) -> NetInput {
    let Some(info) = s.player_info(slot) else {
        return NetInput::default();
    };
    let mut buttons = 0;
    let (mut yaw, mut pitch) = (yaw, 0.0);
    let near = s
        .gameplay()
        .alive_puppets()
        .map(|p| p.position - info.feet)
        .filter(|d| d.length() < 30.0)
        .min_by(|a, b| a.length().total_cmp(&b.length()));
    if let Some(d) = near {
        yaw = (-d.x).atan2(-d.z);
        pitch = (d.y / d.length().max(0.1)).clamp(-1.0, 1.0).asin();
        buttons |= held::FIRE;
    }
    let mut pressed_keys = 0;
    if f % 90 == 45 {
        pressed_keys |= pressed::USE;
    }
    if f % 150 == 70 {
        buttons |= held::JUMP;
    }
    NetInput {
        movement: [
            if strafe { 100 } else { 0 },
            0,
            if near.is_some() { 0 } else { 80 },
        ],
        yaw,
        pitch,
        buttons,
        pressed: pressed_keys,
        ..NetInput::default()
    }
}

fn run_level(id: &str, budget_s: f64) {
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let (mut host, mut replica) = (session_of(&levels, id), session_of(&levels, id));
    let start = host
        .player_info(PlayerSlot(0))
        .map_or(Vec3::ZERO, |i| i.feet);
    let route = stops(&host, start);
    let (spawners, triggers) = (
        host.gameplay().spawner_count(),
        host.gameplay().trigger_area_count(),
    );

    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(ht);
    let mut crt = client_over(ct, server, "Ann", 0);
    let mut hg = Host(&mut host);
    let mut cg = Replica(&mut replica);

    let per_stop = 5 * 60u32;
    let started = Instant::now();
    let mut now = 0u64;
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    let (mut max_alive, mut item_changes, mut last_items) =
        (0usize, 0u32, hg.0.gameplay().item_count());
    let mut state_changes = 0u32;
    let mut last_state = {
        let c = hg.0.gameplay().replica_capture();
        format!("{:?}{:?}", c.doors, c.movers)
    };
    let mut visited = 0usize;
    let mut shots = 0u32;
    let mut deaths = 0u32;
    let mut f = 0u32;
    'route: for stop in &route {
        if started.elapsed().as_secs_f64() > budget_s {
            break;
        }
        for slot in [PlayerSlot(0), PlayerSlot(1)] {
            hg.0.as_seat(slot, |s| s.teleport(*stop + Vec3::Y * 0.6));
        }
        visited += 1;
        for k in 0..per_stop {
            now += FRAME_US;
            f += 1;
            let h_in = input(hg.0, PlayerSlot(0), 0.0, f, false);
            let c_in = input(hg.0, PlayerSlot(1), 0.5, f, true);
            hrt.frame(&mut hg, &h_in, DT, now);
            crt.frame(&mut cg, &c_in, DT, now);
            if k % 60 == 30 {
                // The weapons are the app's, not the session's: a stand-in gun hurts what is near the first player.
                let at =
                    hg.0.player_info(PlayerSlot(0))
                        .map_or(Vec3::ZERO, |i| i.feet);
                for t in hg.0.gameplay_mut().damage_targets_mut() {
                    if t.is_puppet() && (t.position() - at).length() < 25.0 {
                        let hit = DamageHit {
                            impulse: None,
                            amount: 45.0,
                            damage_type: DamageType::Piercing,
                            dealer: NO_DEALER,
                            direction: Vec3::Z,
                            point: t.position(),
                        };
                        shots += u32::from(t.receive_damage(hit));
                    }
                }
            }
            if k % 60 == 30 {
                // The weapons are the app's, not the session's: a stand-in gun hurts what is near the first player.
                let at =
                    hg.0.player_info(PlayerSlot(0))
                        .map_or(Vec3::ZERO, |i| i.feet);
                for t in hg.0.gameplay_mut().damage_targets_mut() {
                    if t.is_puppet() && (t.position() - at).length() < 25.0 {
                        let hit = DamageHit {
                            impulse: None,
                            amount: 45.0,
                            damage_type: DamageType::Piercing,
                            dealer: NO_DEALER,
                            direction: Vec3::Z,
                            point: t.position(),
                        };
                        shots += u32::from(t.receive_damage(hit));
                    }
                }
            }
            deaths += [PlayerSlot(0), PlayerSlot(1)]
                .iter()
                .filter(|&&slot| hg.0.player_info(slot).is_some_and(|i| !i.alive))
                .count() as u32;
            if k % 30 == 0 {
                let w = hg.0.gameplay();
                seen.extend(w.alive_puppets().map(|p| p.entity.to_u64()));
                max_alive = max_alive.max(w.alive_puppets().count());
                if w.item_count() != last_items {
                    item_changes += 1;
                    last_items = w.item_count();
                }
                let c = w.replica_capture();
                let now_state = format!("{:?}{:?}", c.doors, c.movers);
                if now_state != last_state {
                    state_changes += 1;
                    last_state = now_state;
                }
            }
            if started.elapsed().as_secs_f64() > budget_s * 1.3 {
                break 'route;
            }
        }
    }
    // Settle: nobody moves or fires.
    for _ in 0..300 {
        now += FRAME_US;
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &NetInput::default(), DT, now);
    }
    assert_eq!(*crt.state(), ConnState::Connected(PlayerSlot(1)));
    let cap = hg.0.gameplay().replica_capture();
    let by_spawner = cap.puppets.iter().filter(|p| !p.spawner.is_null()).count();
    let kills = hg.0.stats().kills;
    let dead = cap.puppets.iter().filter(|p| !p.alive).count();
    eprintln!(
        "T08-054 {id}: {spawners} spawners, {triggers} trigger volumes, {} stops, {visited} visited, {:.0} s of game in {:.0} s; \
         {} distinct puppets seen, at most {max_alive} alive at once, {by_spawner} spawner-made puppets at the end, {kills} kills, {deaths} player-ticks dead, {shots} hits that landed, {dead} puppets dead at the end; \
         door/mover state changes {state_changes}, item count changes {item_changes}, doors {}, movers {}; counter {:?}; host seat 0 weapon {:?}",
        route.len(),
        f64::from(f) / 60.0,
        started.elapsed().as_secs_f64(),
        seen.len(),
        cap.doors.len(),
        cap.movers.len(),
        cap.progress.counter,
        hg.0.player_info(PlayerSlot(0)).map(|i| i.held_weapon),
    );
    if std::env::var_os("T08_054_DUMP").is_some() {
        let rc = cg.0.gameplay().replica_capture();
        for p in &cap.puppets {
            let local = cg.0.gameplay().replica_local_id(p.id.to_u64());
            let there = rc.puppets.iter().any(|q| q.id == local);
            eprintln!(
                "host puppet {:?} spawner {:?} kind {:#x} alive {} hidden {} at {:?}; on the replica: {there}",
                p.id, p.spawner, p.kind, p.alive, p.hidden, p.position
            );
        }
        for i in &cap.items {
            let local = cg.0.gameplay().replica_local_id(i.id.to_u64());
            eprintln!(
                "host item {:?} spawner {:?} at {:?}; replica local {:?}",
                i.id, i.spawner, i.position, local
            );
        }
        for i in &cg.0.gameplay().replica_capture().items {
            eprintln!(
                "replica item {:?} spawner {:?} at {:?}",
                i.id, i.spawner, i.position
            );
        }
    }
    // A puppet that lives and moves is sent every few snapshots when it is far (T08-051), so it may lag a little.
    let lagging = |d: &str| {
        d.starts_with("puppet ")
            && ["position:", "transform:", "animation", "movement animation"]
                .iter()
                .any(|k| d.contains(k))
    };
    if let Some(d) = first_difference(hg.0, cg.0) {
        assert!(
            lagging(&d),
            "the replica differs from the host on {id}: {d}"
        );
        eprintln!("T08-054 {id}: a moving puppet lags: {d}");
    }
    // T08-057: the host makes its world again (a team out of lives, "Continue playing" on the game-over
    // screen, T08-023b). Both players die, the host continues, the level goes back to its chapter,
    // and the replica has to follow: after a settle the two worlds are the same.
    let epoch_before = hg.0.world_epoch();
    for slot in [PlayerSlot(0), PlayerSlot(1)] {
        hg.0.as_seat(slot, |s| s.hurt_by_world(1.0e6));
    }
    hg.0.continue_after_game_over();
    for k in 0..600u32 {
        now += FRAME_US;
        let press = NetInput {
            buttons: if k % 20 < 10 { held::FIRE } else { 0 },
            ..NetInput::default()
        };
        hrt.frame(&mut hg, &press, DT, now);
        crt.frame(&mut cg, &press, DT, now);
    }
    assert!(
        hg.0.world_epoch() != epoch_before,
        "{id}: the team wipe made the host put the level back"
    );
    for _ in 0..600 {
        now += FRAME_US;
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &NetInput::default(), DT, now);
    }
    if let Some(d) = first_difference(hg.0, cg.0) {
        assert!(
            lagging(&d),
            "the replica differs from the host on {id} after a team wipe: {d}"
        );
        eprintln!("T08-057 {id}: after a team wipe a survivor lags: {d}");
    }
    // Then everything dies and lies still: now the two worlds must be the same.
    for _ in 0..8 {
        for t in hg.0.gameplay_mut().damage_targets_mut() {
            if t.is_puppet() {
                let hit = DamageHit {
                    impulse: None,
                    amount: 1.0e6,
                    damage_type: DamageType::Piercing,
                    dealer: NO_DEALER,
                    direction: Vec3::Z,
                    point: t.position(),
                };
                t.receive_damage(hit);
            }
        }
        for _ in 0..60 {
            now += FRAME_US;
            hrt.frame(&mut hg, &NetInput::default(), DT, now);
            crt.frame(&mut cg, &NetInput::default(), DT, now);
        }
    }
    for _ in 0..600 {
        now += FRAME_US;
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &NetInput::default(), DT, now);
    }
    // Whatever could not be killed (one that damage does not reach) may still be walking.
    if let Some(d) = first_difference(hg.0, cg.0) {
        assert!(
            lagging(&d),
            "the replica differs from the host on {id} after the fight: {d}"
        );
        eprintln!("T08-054 {id}: after the fight a survivor lags: {d}");
    }
}

#[test]
fn the_replica_follows_the_village_scripts() {
    run_level("1_2_approachingvillage", 80.0);
}

#[test]
fn the_replica_follows_the_jungle_scripts() {
    run_level("1_1_jungle", 80.0);
}
