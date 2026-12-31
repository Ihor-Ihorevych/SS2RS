//! T08-112: a co-op client in a long fight: many waves of enemies made, killed and gone, and what a client holds after
//! them compared with what it held after the first. Runs a host with one remote seat and a replica on the test room,
//! through the real snapshots (acknowledged, so that they are partial) and events, with real time passing.

use std::sync::Arc;

use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot};
use crate::play::PlaySession;
use crate::play::coop_replication::{apply_event, apply_snapshot, encode_snapshot_budgeted};

const DT: f32 = 1.0 / 60.0;

fn room() -> PlaySession {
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

fn spawner(id: u32, owner: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([6.0, 0.0, -9.0])),
        ..Record::new(id, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(100_000))
    .member("SSpawnerEntity", "3", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "4", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "5", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "23", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3))
}

fn treasure(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "STreasureItemSEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("STreasureItemSEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn level() -> Vec<Record> {
    vec![
        spawner(300, 301),
        puppet(301, [9.0, 0.0, -9.0]),
        spawner(302, 303),
        treasure(303, [-6.0, 0.5, -9.0]),
    ]
}

struct Rig {
    host: PlaySession,
    replica: PlaySession,
    tick: u32,
    acked: Vec<u32>,
}

impl Rig {
    fn new() -> Self {
        let (mut host, mut replica) = (room(), room());
        host.gameplay_mut().spawn_records(&level());
        replica.gameplay_mut().spawn_records(&level());
        replica.become_replica(PlayerSlot(1));
        assert!(host.add_player(PlayerSlot(1), "Ann"));
        Self {
            host,
            replica,
            tick: 0,
            acked: Vec::new(),
        }
    }

    /// One host tick; every second tick a snapshot, always confirmed, and the events.
    fn tick(&mut self) {
        self.host.step(&[], DT);
        self.tick += 1;
        self.replica.predict(self.tick, &NetInput::default(), DT);
        if self.tick.is_multiple_of(2) {
            self.exchange();
        }
    }

    fn exchange(&mut self) {
        self.host.coop_set_client_ack(1, self.tick, &self.acked);
        let bytes = encode_snapshot_budgeted(&self.host, PlayerSlot(1));
        for e in self.host.take_events() {
            apply_event(&mut self.replica, &e);
        }
        apply_snapshot(&mut self.replica, self.tick, 0, &bytes);
        self.acked.push(self.tick);
        if self.acked.len() > 60 {
            self.acked.remove(0);
        }
    }

    /// `n` snapshots of a host whose world stands.
    fn stands(&mut self, n: u32) {
        for _ in 0..n {
            self.tick += 2;
            self.exchange();
        }
    }

    fn seconds(&mut self, s: f32) {
        for _ in 0..(s * 60.0) as u32 {
            self.tick();
        }
    }

    fn spawn(&mut self, n: usize) {
        let id = self
            .host
            .gameplay()
            .spawner_ids()
            .next()
            .expect("a spawner");
        for _ in 0..n {
            assert!(
                self.host
                    .gameplay_mut()
                    .trigger_spawner_spawn_one(id)
                    .is_some()
            );
        }
    }

    /// The treasure spawner makes `n` items and the remote seat walks over each.
    fn treasures(&mut self, n: usize) {
        let id = self
            .host
            .gameplay()
            .spawner_ids()
            .nth(1)
            .expect("the second spawner");
        for _ in 0..n {
            assert!(
                self.host
                    .gameplay_mut()
                    .trigger_spawner_spawn_one(id)
                    .is_some()
            );
        }
        self.seconds(0.5);
        let at: Vec<_> = self
            .host
            .gameplay()
            .replica_capture()
            .items
            .iter()
            .map(|i| i.position)
            .collect();
        for p in at {
            self.host
                .as_seat(PlayerSlot(1), |s| s.teleport(p))
                .expect("seated");
            self.seconds(0.1);
        }
    }

    fn kill_all(&mut self) {
        let g = self.host.gameplay_mut();
        let alive: Vec<EntityId> = g.alive_puppets().map(|p| p.entity).collect();
        for id in alive {
            if let Some(p) = g.puppet_mut(id) {
                p.health = 0.0;
                p.alive = false;
            }
        }
        g.sync_deaths();
    }
}

/// What a game holds in the lists that are keyed by entity.
fn census(s: &PlaySession) -> Vec<(&'static str, usize)> {
    let g = s.gameplay();
    vec![
        ("puppets", g.puppets.len()),
        ("items", g.items.len()),
        ("props", g.props.len()),
        ("corpses", g.corpses.len()),
        ("replica_ids", g.replica_ids.len()),
        ("replica_made", g.replica_made.len()),
        ("replica_unmade", g.replica_unmade.len()),
        ("replica_burning", g.replica_burning.len()),
        ("replica_looks", g.replica_looks.len()),
        ("replica_told", g.replica_told.len()),
        ("replica_said_missed", g.replica_said_missed.len()),
        ("spawned_by", g.spawned_by.len()),
        ("last_spawned", g.last_spawned.len()),
        ("picked_items", g.picked_items.len()),
        ("picked_by", g.picked_by.len()),
        ("record_entities", g.record_entities.len()),
        ("entity_of_record", g.entity_of_record.len()),
        ("names", g.names.len()),
        ("custom_data", g.custom_data.len()),
        ("spawn_sources", g.spawn_sources.len()),
        ("death_spawned", g.death_spawned.len()),
        ("model_breaks", g.model_breaks.len()),
        ("death_bursts", g.death_bursts.len()),
        ("corpse_sinks", g.corpse_sinks.len()),
        ("death_velocities", g.death_velocities.len()),
        ("flights", g.flights.len()),
        ("air_wishes", g.air_wishes.len()),
        ("launch_velocities", g.launch_velocities.len()),
        ("gone_without_procedure", g.gone_without_procedure.len()),
        ("spawn_one_count", g.spawn_one_count.len()),
        ("killers", g.killers.len()),
        ("material_last", g.material_last.len()),
        ("material_slow", g.material_slow.len()),
        ("refused_items", g.refused_items.len()),
        ("tactics", g.tactics.len()),
        ("threat_sounds", g.threat_sounds.len()),
        ("players", g.players.len()),
        ("player_hulls", g.player_hulls.len()),
        ("tools_flung", g.tools.flung.len()),
    ]
}

#[test]
fn a_client_holds_no_more_after_ten_waves_than_after_one() {
    let mut rig = Rig::new();
    rig.seconds(1.0);
    let mut first = None;
    for wave in 0..10 {
        rig.spawn(12);
        rig.treasures(4);
        rig.seconds(1.0);
        rig.kill_all();
        rig.seconds(1.5);
        if wave == 0 {
            first = Some(census(&rig.replica));
        }
    }
    let last = census(&rig.replica);
    let mut grew = Vec::new();
    for ((name, a), (_, b)) in first.unwrap().iter().zip(&last) {
        if b > a {
            grew.push(format!("{name}: {a} -> {b}"));
        }
    }
    // Time passed, and there were enemies, bodies and pickups to leave something behind.
    assert!(rig.host.stats().time > 25.0, "{}", rig.host.stats().time);
    let held = |name: &str| last.iter().find(|(n, _)| *n == name).map(|(_, n)| *n);
    assert!(held("corpses") > Some(0), "bodies lay on the client");
    assert!(held("picked_items") > Some(0), "pickups were taken");
    assert!(grew.is_empty(), "the client's lists grew: {grew:?}");
}

/// T08-152: a copy of a host puppet that a spawner made, and that is gone here whatever took it, is made again by the next
/// record of the host that names it, and the first miss of any copy is said in the log once (the counter of what is said
/// is empty again when the copy is back).
#[test]
fn a_copy_that_is_gone_here_is_made_again_from_the_hosts_next_record() {
    let mut rig = Rig::new();
    rig.seconds(0.5);
    rig.spawn(1);
    rig.seconds(1.0);
    let host_id = rig.host.gameplay().alive_puppets().last().unwrap().entity;
    let copy = rig.replica.gameplay().replica_local_id(host_id.to_u64());
    assert!(rig.replica.gameplay().puppets.contains_key(&copy));
    // It is made, not placed: tied to the host's id.
    assert!(
        rig.replica
            .gameplay()
            .replica_ids
            .contains_key(&host_id.to_u64())
    );
    // Whatever took it.
    rig.replica.gameplay_mut().puppets.remove(&copy);
    // The host's puppet moves, so that its record is sent again.
    for i in 0..20 {
        let g = rig.host.gameplay_mut();
        g.puppet_mut(host_id).unwrap().position.x += 0.1 * (i % 2) as f32;
        rig.tick();
    }
    let g = rig.replica.gameplay();
    let again = g.replica_local_id(host_id.to_u64());
    assert!(g.puppets.contains_key(&again), "the copy is made again");
    assert!(g.replica_said_missed.is_empty());
}

/// T08-169: the host names everybody he has in every snapshot. Who is not here although he is named is made again, also when
/// he stands still and the host has nothing new to say of him; who is here and is not named goes.
#[test]
fn the_hosts_list_brings_back_who_is_missing_and_takes_who_is_left_over() {
    let mut rig = Rig::new();
    rig.seconds(0.5);
    rig.spawn(1);
    rig.seconds(1.0);
    let host_id = rig.host.gameplay().alive_puppets().last().unwrap().entity;
    // Until he stands.
    let at = |s: &PlaySession, id: EntityId| s.gameplay().puppets[&id].position;
    for _ in 0..60 {
        let before = at(&rig.host, host_id);
        rig.seconds(0.5);
        if before == at(&rig.host, host_id) {
            break;
        }
    }
    let copy = rig.replica.gameplay().replica_local_id(host_id.to_u64());
    let count = |s: &PlaySession| s.gameplay().puppets.len();
    let all = count(&rig.replica);
    assert_eq!(all, count(&rig.host));
    // One is gone here whatever took it, and the host's world stands: he has nothing new to say.
    assert!(rig.replica.gameplay_mut().puppets.remove(&copy).is_some());
    rig.stands(1);
    let g = rig.replica.gameplay();
    let again = g.replica_local_id(host_id.to_u64());
    assert!(g.puppets.contains_key(&again), "he is back");
    let (here, there) = (at(&rig.replica, again), at(&rig.host, host_id));
    assert!(here.distance(there) < 0.05, "{here} {there}");
    assert_eq!(count(&rig.replica), all);
    // One stands here whom the host does not have: he never said that he is gone.
    (rig.replica.gameplay_mut()).spawn_records(&[puppet(900, [-9.0, 0.0, 9.0])]);
    rig.stands(5);
    assert_eq!(count(&rig.replica), all + 1);
    rig.stands(1);
    assert_eq!(count(&rig.replica), all, "he is gone");
    assert!(rig.replica.gameplay().puppets.contains_key(&again));
    // Somebody appears, and the snapshot that says so is lost.
    rig.spawn(1);
    rig.tick += 2;
    rig.host.coop_set_client_ack(1, rig.tick, &rig.acked);
    let _ = encode_snapshot_budgeted(&rig.host, PlayerSlot(1));
    rig.stands(1);
    assert_eq!(count(&rig.replica), all + 1, "he is here with the next");
}

/// T08-170: who stops is drawn where he stopped. The host has nothing more to say of one who stands, and a guest took the
/// silence for a late snapshot: he was carried on for 150 ms, stood there, and jumped back when he moved again. Also when the
/// snapshot with the last of his way is lost.
#[test]
fn who_stops_is_drawn_where_he_stopped_and_not_past_it() {
    for lost in [false, true] {
        let mut rig = Rig::new();
        rig.seconds(0.5);
        rig.spawn(1);
        rig.seconds(1.0);
        let id = rig.host.gameplay().alive_puppets().last().unwrap().entity;
        let start = rig.host.gameplay().puppets[&id].position;
        // The host's world stands but for him: 6 m/s for 20 snapshots, then he stands.
        const STEP: f32 = 0.2;
        const LAST: u32 = 20;
        let end = start.x + STEP * LAST as f32;
        let mut drawn = Vec::new();
        for n in 1..=60_u32 {
            let p = rig.host.gameplay_mut().puppet_mut(id).unwrap();
            let x = start.x + STEP * n.min(LAST) as f32;
            p.model_transform.w_axis.x += x - p.position.x;
            p.position.x = x;
            rig.tick += 2;
            if lost && n == LAST {
                rig.host.coop_set_client_ack(1, rig.tick, &rig.acked);
                let _ = encode_snapshot_budgeted(&rig.host, PlayerSlot(1));
            } else {
                rig.exchange();
            }
            // As the app: a little behind the newest.
            let at = crate::play::coop_predict::tick_time_us(rig.tick.saturating_sub(4));
            rig.replica.set_render_time_us(at);
            let g = rig.replica.gameplay();
            drawn.push(g.puppets[&g.replica_local_id(id.to_u64())].position.x);
        }
        let most = drawn.iter().copied().fold(f32::MIN, f32::max);
        assert!(most < end + 0.01, "{lost}: {} m past his place", most - end);
        for (n, x) in drawn.iter().enumerate().skip(LAST as usize + 3) {
            assert!((x - end).abs() < 0.01, "{lost}: {} m off at {n}", x - end);
        }
        let jump = drawn[5..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(jump < STEP * 1.6, "{lost}: a step of {jump} m");
    }
}

/// T08-174: an enemy's rise is told in the tick it appears, before the snapshot that has it: it waits for it, and is as
/// far as if it had not. What never comes is forgotten.
#[test]
fn a_clip_told_before_its_character_waits_for_it() {
    use crate::play::coop_replication::NetEvent;
    let mut rig = Rig::new();
    rig.seconds(0.5);
    rig.spawn(1);
    let enemy = |p: &&crate::entities::PuppetRuntime| p.entity.to_u64() != 0;
    let known: Vec<_> = (rig.replica.gameplay().alive_puppets())
        .map(|p| p.entity)
        .collect();
    let g = rig.host.gameplay();
    let newest = g.alive_puppets().filter(enemy).map(|p| p.entity).max();
    let mut told = g.net_clips(newest.expect("an enemy"));
    told.clips = vec![crate::entities::NetClip {
        clip: "Rise".into(),
        mode: crate::entities::MacroAnimMode::Once,
        start: 7,
        age: 0.0,
        offset: 0.0,
        seconds: Some(2.0),
        speed: 1.0,
    }];
    let mut never = told.clone();
    never.entity = EntityId::new(77_777, 3).to_u64();
    let event = NetEvent::ScriptClips(vec![told, never]).encode();
    apply_event(&mut rig.replica, &event);
    let before = rig.replica.gameplay().macro_clock_seconds();
    rig.seconds(0.2);
    let g = rig.replica.gameplay();
    let copy = (g.alive_puppets().map(|p| p.entity)).find(|id| !known.contains(id));
    let playing = g.macro_animations(copy.expect("the enemy is here"));
    assert_eq!(playing.len(), 1);
    let began = crate::entities::GameplayWorld::macro_tick_seconds(playing[0].started_tick);
    assert!((began - before).abs() < 0.02, "{began} {before}");
    assert_eq!(g.anims.replica_waiting.len(), 1);
    rig.seconds(4.0);
    assert_eq!(rig.replica.gameplay().anims.replica_waiting.len(), 0);
}
