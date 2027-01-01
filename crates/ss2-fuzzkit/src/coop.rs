//! Co-op against a peer that does not play fair (T12-032): what a stranger can send to a host, and a host to a client.
//!
//! An input is a script of steps, each a kind byte, an argument byte, a length (two bytes, little endian) and that many
//! bytes. The steps drive the real endpoints and the real game, with time as a number of the script, so a run repeats
//! exactly. [`Step::write`] makes the seeds.

use std::sync::Arc;

use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot};
use ss2_game::play::coop_replication::events::NetEvent;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message, PeerId};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_transport::wire::{self, MAX_EVENT_BYTES, MAX_INPUT_BYTES, MAX_SAY_BYTES, Wire, WireEvent};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, LoopbackNet,
    LoopbackTransport, MAX_DATAGRAM, Transport,
};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::MAX_INPUT;
use crate::seeds::Seed;

/// The most steps of one input.
const MAX_STEPS: usize = 256;
/// The length of a tick.
const DT: f32 = 1.0 / 60.0;
const TICK_US: u64 = 16_667;

/// One step of a script.
struct Step<'a> {
    kind: u8,
    arg: u8,
    body: &'a [u8],
}

impl Step<'_> {
    /// The bytes [`steps`] reads this step from.
    fn write(kind: u8, arg: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind, arg];
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
        out
    }
}

/// The steps of `data`; the last one takes what is left when it asks for more.
fn steps(data: &[u8]) -> impl Iterator<Item = Step<'_>> {
    let mut rest = &data[..data.len().min(MAX_INPUT)];
    std::iter::from_fn(move || {
        let (&[kind, arg, a, b], tail) = rest.split_first_chunk::<4>()?;
        let n = usize::from(u16::from_le_bytes([a, b])).min(tail.len());
        let (body, tail) = tail.split_at(n);
        rest = tail;
        Some(Step { kind, arg, body })
    })
    .take(MAX_STEPS)
}

fn seed(name: &str, steps: &[Vec<u8>]) -> Seed {
    Seed {
        name: name.to_owned(),
        bytes: steps.concat(),
    }
}

// ---- one datagram -----------------------------------------------------------------------------------------------------

/// `ss2-transport`: one co-op datagram. Read or refused; what reads says nothing the bytes do not: written again it is
/// no longer, and reads as the same message.
pub fn coop_wire(data: &[u8]) {
    let data = &data[..data.len().min(MAX_DATAGRAM)];
    if let Ok(message) = wire::decode(data) {
        let again = wire::encode(&message);
        assert!(again.len() <= data.len(), "longer than what was read");
        assert_eq!(wire::decode(&again), Ok(message));
    }
}

/// One datagram of every kind.
fn every_datagram() -> Vec<(&'static str, Wire)> {
    vec![
        (
            "input",
            Wire::Input {
                frames: vec![(3, vec![0; 22]), (4, vec![1; 22])],
            },
        ),
        ("input_ack", Wire::InputAck { tick: 9 }),
        (
            "events",
            Wire::Events {
                oldest_seq: 1,
                events: vec![
                    WireEvent {
                        seq: 1,
                        tick: 2,
                        bytes: NetEvent::Message("hello".into()).encode(),
                    },
                    WireEvent {
                        seq: 2,
                        tick: 2,
                        bytes: vec![0; 3],
                    },
                ],
            },
        ),
        ("event_ack", Wire::EventAck { seq: 2 }),
        (
            "snapshot",
            Wire::Snapshot {
                tick: 40,
                acked_input_tick: 3,
                baseline_tick: wire::NO_BASELINE,
                index: 0,
                count: 1,
                moved: false,
                data: vec![7; 40],
            },
        ),
        (
            "snapshot_part",
            Wire::Snapshot {
                tick: 42,
                acked_input_tick: 3,
                baseline_tick: 40,
                index: 1,
                count: 3,
                moved: false,
                data: vec![7; 10],
            },
        ),
        ("ping", Wire::Ping { client_us: 1000 }),
        (
            "pong",
            Wire::Pong {
                client_us: 1000,
                server_us: 2000,
            },
        ),
        (
            "snapshot_ack",
            Wire::SnapshotAck {
                tick: 1,
                recent: 0b11,
            },
        ),
        ("unknown", Wire::Unknown),
        ("ready", Wire::Ready { stamp: 1 }),
        (
            "say",
            Wire::Say {
                seq: 1,
                bytes: b"hi".to_vec(),
            },
        ),
        ("say_ack", Wire::SayAck { seq: 1 }),
    ]
}

/// The seeds of `coop_wire`: a datagram of every kind.
pub fn coop_wire_seeds() -> Vec<Seed> {
    every_datagram()
        .into_iter()
        .map(|(name, message)| Seed {
            name: name.to_owned(),
            bytes: wire::encode(&message),
        })
        .collect()
}

// ---- the endpoints ----------------------------------------------------------------------------------------------------

fn handshake() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

fn client(net: LoopbackTransport, host: PeerId, name: &str) -> ClientEndpoint<LoopbackTransport> {
    let mut cfg = ClientConfig::new(handshake(), name);
    // The endpoint would make a random one.
    cfg.token = vec![name.len() as u8; 16];
    ClientEndpoint::connect(net, host, cfg, 0)
}

/// The session messages a peer can send.
fn session_messages() -> Vec<Vec<u8>> {
    let hello = |name: &str, token: u8| Message::Hello {
        handshake: handshake(),
        mod_hash: 0,
        name: name.to_owned(),
        password: Vec::new(),
        token: vec![token; 16],
    };
    [
        hello("Stranger", 9),
        // The honest player's name, with another token and in another case.
        hello("HONEST", 1),
        Message::Keepalive(1),
        Message::Disconnect(session::DisconnectReason::Quit),
        Message::Refused(session::RefuseReason::ServerFull),
        Message::Welcome {
            handshake: handshake(),
            mod_hash: 0,
            slot: 1,
            tick_hz: 60,
            server_tick: 5,
        },
    ]
    .iter()
    .map(session::encode)
    .collect()
}

/// A host with an honest player in seat 1 and a hostile one in seat 2, and two strangers.
struct HostRig {
    host: HostEndpoint<LoopbackTransport>,
    honest: ClientEndpoint<LoopbackTransport>,
    /// The hostile player's own address, then the strangers'.
    hostile: [LoopbackTransport; 3],
    now: u64,
    tick: u32,
    /// Events the honest player got.
    heard: usize,
}

impl HostRig {
    fn new() -> Self {
        let net = LoopbackNet::new();
        let node = net.node();
        let server = node.peer_id();
        let host = HostEndpoint::new(node, HostConfig::new(handshake()));
        let honest = client(net.node(), server, "Honest");
        let mut rig = Self {
            host,
            honest,
            hostile: [net.node(), net.node(), net.node()],
            now: 0,
            tick: 0,
            heard: 0,
        };
        rig.turn(1000);
        rig.send(0, &session_messages()[0]);
        rig.turn(1000);
        assert_eq!(rig.host.client_count(), 2, "both are in");
        rig
    }

    /// Sends one datagram to the host from a hostile address.
    fn send(&mut self, who: usize, bytes: &[u8]) {
        let bytes = &bytes[..bytes.len().min(MAX_DATAGRAM)];
        self.hostile[who % 3]
            .send(PeerId(0), bytes)
            .expect("the host is there");
    }

    /// Time passes and everybody honest does his turn.
    fn turn(&mut self, us: u64) {
        self.now += us;
        self.host.set_tick(self.tick);
        for event in self.host.poll(self.now) {
            match event {
                HostEvent::Input { slot, tick, bytes } => {
                    assert!((1..=3).contains(&slot) && tick <= self.tick);
                    assert!(bytes.len() <= MAX_INPUT_BYTES);
                }
                HostEvent::LateInput { slot, bytes, .. } => {
                    assert!((1..=3).contains(&slot) && bytes.len() <= MAX_INPUT_BYTES);
                }
                HostEvent::Said { slot, bytes } => {
                    assert!((1..=3).contains(&slot) && bytes.len() <= MAX_SAY_BYTES);
                }
                HostEvent::Joined { slot, .. }
                | HostEvent::Rejoined { slot }
                | HostEvent::Left { slot }
                | HostEvent::Ready { slot, .. } => assert!((1..=3).contains(&slot)),
            }
        }
        self.host.flush(self.now);
        for event in self.honest.poll(self.now) {
            match event {
                ClientEvent::Connected { slot } => assert_eq!(slot, 1),
                ClientEvent::Event { .. } => self.heard += 1,
                ClientEvent::Snapshot { .. } => {}
                other => panic!("what others send cost the honest player his place: {other:?}"),
            }
        }
        self.honest.flush(self.now);
        for node in &mut self.hostile {
            while node.recv().is_some() {}
        }
        for (what, n) in self.host.sizes() {
            assert!(n <= 4096, "{n} {what}");
        }
        assert!(self.host.client_count() <= 3);
    }

    /// A tick of the game: a snapshot of `len` bytes for everyone, the honest player's input.
    fn game_tick(&mut self, len: usize) {
        self.tick += 1;
        let bytes: Vec<u8> = (0..len).map(|i| (i as u32 ^ self.tick) as u8).collect();
        for slot in 1..=3 {
            let acked = self.host.input_ack(slot).unwrap_or(0);
            self.host.send_snapshot(slot, self.tick, acked, &bytes);
        }
        self.honest.send_input(self.tick, &[1; 22]);
        self.turn(TICK_US);
    }
}

/// `ss2-transport`: a host with an honest player and one who sends anything, and strangers who do. Nothing panics, no
/// table grows without bound, only seats that exist are named, and the honest player keeps his seat and hears the next
/// event.
pub fn coop_host(data: &[u8]) {
    let mut rig = HostRig::new();
    let known = session_messages();
    for step in steps(data) {
        let who = usize::from(step.arg);
        match step.kind % 8 {
            0..=2 => {
                rig.send(who, step.body);
                rig.turn(100);
            }
            // A whole message of the session, which has no first byte of its own to find.
            3 => {
                let mut bytes = known[who / 3 % known.len()].clone();
                damage(&mut bytes, step.body);
                rig.send(who, &bytes);
                rig.turn(100);
            }
            4 => {
                for _ in 0..4 {
                    rig.turn(u64::from(step.arg) * 1000);
                }
            }
            5 => rig.game_tick(who * 64),
            6 => rig.host.send_event(step.body),
            _ => match step.arg % 4 {
                0 | 1 => rig.host.kick(2 + step.arg % 2, "enough"),
                2 => rig.host.reset_snapshot_baselines(),
                _ => {
                    rig.honest.say(step.body);
                }
            },
        }
    }
    let before = rig.heard;
    rig.host.send_event(b"after all that");
    for _ in 0..60 {
        rig.game_tick(100);
    }
    assert!(rig.honest.is_connected(), "the honest player is in");
    assert!(rig.heard > before, "and hears what happens");
}

/// Puts pairs of `edits` (where, what) over `bytes`: a message that is nearly right goes further than noise.
fn damage(bytes: &mut [u8], edits: &[u8]) {
    for edit in edits.as_chunks::<3>().0 {
        let at = usize::from(u16::from_le_bytes([edit[0], edit[1]]));
        if !bytes.is_empty() {
            let at = at % bytes.len();
            bytes[at] = edit[2];
        }
    }
}

/// The seeds of `coop_host`: every datagram from the hostile player and from a stranger, and a game with a kick.
pub fn coop_host_seeds() -> Vec<Seed> {
    let from = |who: u8| {
        every_datagram()
            .iter()
            .map(|(_, m)| Step::write(0, who, &wire::encode(m)))
            .collect::<Vec<_>>()
    };
    let mut game = vec![Step::write(5, 3, &[]), Step::write(6, 0, b"an event")];
    game.extend(from(0));
    game.extend([
        Step::write(5, 3, &[]),
        Step::write(4, 250, &[]),
        Step::write(7, 0, &[]),
        Step::write(0, 0, &wire::encode(&Wire::Ping { client_us: 1 })),
        Step::write(3, 1, &[]),
        Step::write(3, 4, &[]),
        Step::write(3, 2, &[60, 0, 3]),
        Step::write(7, 3, b"hello"),
        Step::write(7, 2, &[]),
        Step::write(5, 40, &[]),
    ]);
    vec![
        seed("hostile_player", &from(0)),
        seed("stranger", &from(1)),
        seed("game", &game),
    ]
}

/// `ss2-transport`: a client whose host sends anything, and a stranger who does. Nothing panics, and what a game is
/// handed stays within what the wire allows.
pub fn coop_client(data: &[u8]) {
    let net = LoopbackNet::new();
    let node = net.node();
    let server = node.peer_id();
    let mut host = HostEndpoint::new(node, HostConfig::new(handshake()));
    let mut player = client(net.node(), server, "Honest");
    let mut stranger = net.node();
    let mut now = 0;
    // Let in by a real host, with a snapshot and an event, so that there is something to spoil.
    for tick in 1..=4 {
        now += TICK_US;
        host.poll(now);
        if tick == 2 {
            host.send_event(b"welcome");
        }
        host.send_snapshot(1, tick, 0, &[tick as u8; 200]);
        host.flush(now);
        player.poll(now);
        player.flush(now);
    }
    assert!(player.is_connected());
    // From here on the script is the host.
    let mut host = net.node_again(server);
    let me = PeerId(1);
    let known = session_messages();
    let turn = |player: &mut ClientEndpoint<LoopbackTransport>, now: u64| {
        for event in player.poll(now) {
            match event {
                ClientEvent::Snapshot { bytes, .. } => {
                    assert!(bytes.len() <= ss2_transport::delta::MAX_BLOB);
                }
                ClientEvent::Event { bytes, .. } => assert!(bytes.len() <= MAX_EVENT_BYTES),
                _ => {}
            }
        }
        player.flush(now);
    };
    let mut tick = 4;
    for step in steps(data) {
        let datagram = &step.body[..step.body.len().min(MAX_DATAGRAM)];
        match step.kind % 8 {
            0..=2 => host.send(me, datagram).expect("the player is there"),
            3 => {
                let mut bytes = known[usize::from(step.arg) % known.len()].clone();
                damage(&mut bytes, step.body);
                host.send(me, &bytes).expect("the player is there");
            }
            4 => now += u64::from(step.arg) * 50_000,
            5 => {
                tick += u32::from(step.arg);
                player.send_input(tick, &[1; 22]);
            }
            6 => stranger.send(me, datagram).expect("the player is there"),
            _ => match step.arg % 3 {
                0 => drop(player.say(step.body)),
                1 => player.set_ready(Some(u32::from(step.arg))),
                _ => player.set_ready(None),
            },
        }
        now += 1000;
        turn(&mut player, now);
        while host.recv().is_some() {}
        while stranger.recv().is_some() {}
        let _ = (player.stats(), player.server_time_us(now), player.rtt_us());
    }
    player.disconnect();
    turn(&mut player, now + 1000);
}

/// The seeds of `coop_client`: every datagram from the host, snapshots that build on each other, and a lost line.
pub fn coop_client_seeds() -> Vec<Seed> {
    let every: Vec<Vec<u8>> = every_datagram()
        .iter()
        .map(|(_, m)| Step::write(0, 0, &wire::encode(m)))
        .collect();
    let mut stream = vec![Step::write(7, 1, &[]), Step::write(7, 0, b"hello")];
    let mut last = vec![4u8; 200];
    for tick in 5..12u32 {
        let mut next = last.clone();
        next[tick as usize] = tick as u8;
        let data = ss2_transport::delta::encode_delta(&last, &next);
        stream.push(Step::write(
            0,
            0,
            &wire::encode(&Wire::Snapshot {
                tick,
                acked_input_tick: 1,
                baseline_tick: tick - 1,
                index: 0,
                count: 1,
                moved: false,
                data,
            }),
        ));
        stream.push(Step::write(5, 1, &[]));
        last = next;
    }
    let lost = [
        Step::write(4, 250, &[]),
        Step::write(3, 5, &[]),
        Step::write(
            0,
            0,
            &wire::encode(&Wire::Pong {
                client_us: 12_600_000,
                server_us: 5,
            }),
        ),
        Step::write(0, 0, &wire::encode(&Wire::Unknown)),
        Step::write(4, 40, &[]),
        Step::write(3, 5, &[]),
        Step::write(3, 3, &[]),
    ];
    vec![
        seed("every_datagram", &every),
        seed("stream", &stream),
        seed("lost_line", &lost),
    ]
}

// ---- the game ---------------------------------------------------------------------------------------------------------

/// A game in the procedural test room with three foes and two pickups.
fn game() -> PlaySession {
    let record = |id: u32, class: &str, kind: &str, at: [f32; 3]| {
        Record {
            placement: Some(Transform::from_translation(at)),
            ..Record::new(id, class)
        }
        .member("CEntityProperties", "4", RecordValue::Text(kind.into()))
        .member("CEntity", "1", RecordValue::Int(id.into()))
    };
    let foe = |id: u32, at: [f32; 3]| {
        ["en_slHealth", "en_slHealthMax"]
            .iter()
            .fold(
                record(id, "SLeggedCharacterEntity", "Target", at),
                |r, name| r.member("SPuppetEntity", name, RecordValue::Int(100)),
            )
            .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    };
    let item = |id: u32, at: [f32; 3]| record(id, "SHealthItemMEntity", "SHealthItemMEntity", at);
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).expect("the test room is solid");
    let mut session = PlaySession::new(room, physics);
    session.gameplay_mut().spawn_records(&[
        foe(1, [3.0, 0.0, -4.0]),
        foe(2, [-2.5, 0.0, -6.25]),
        foe(3, [1.0, 0.0, -9.0]),
        item(4, [2.0, 0.5, -2.0]),
        item(5, [-2.0, 0.5, -2.0]),
    ]);
    session
}

/// What a client's bytes say its player does, as the app reads them; `None` for one no honest client sends.
fn input(bytes: &[u8]) -> Option<NetInput> {
    let b = bytes.first_chunk::<22>()?;
    let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let input = NetInput {
        movement: [b[0] as i8, b[1] as i8, b[2] as i8],
        yaw: f(3),
        pitch: f(7),
        buttons: u16::from_le_bytes([b[11], b[12]]),
        pressed: u16::from_le_bytes([b[13], b[14]]),
        weapon: b[15],
        view_tick: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
        fire_seq: b[20],
        left_weapon: b[21],
    };
    input.is_sane().then_some(input)
}

/// The bytes [`input`] reads.
fn input_bytes(input: &NetInput) -> Vec<u8> {
    let mut out: Vec<u8> = input.movement.iter().map(|m| *m as u8).collect();
    out.extend_from_slice(&input.yaw.to_le_bytes());
    out.extend_from_slice(&input.pitch.to_le_bytes());
    out.extend_from_slice(&input.buttons.to_le_bytes());
    out.extend_from_slice(&input.pressed.to_le_bytes());
    out.push(input.weapon);
    out.extend_from_slice(&input.view_tick.to_le_bytes());
    out.extend_from_slice(&[input.fire_seq, input.left_weapon]);
    out
}

/// `ss2-game`: a client's game whose host sends anything. Snapshots and events are applied to a real game, which goes on
/// playing; an event that reads is written again to one that reads the same.
pub fn coop_replica(data: &[u8]) {
    let mut host = game();
    host.add_player(PlayerSlot(1), "Honest");
    let mut replica = game();
    replica.become_replica(PlayerSlot(1));
    let mut tick = 1;
    host.step(&[], DT);
    replica.apply_snapshot(tick, 0, &host.snapshot(PlayerSlot(1)));
    // Playing on costs much more than reading, so an input gets only so much of it.
    let mut played = 0;
    for step in steps(data) {
        tick += 1;
        match step.kind % 8 {
            0 => replica.apply_snapshot(tick, tick, step.body),
            // The host's own snapshot with a few bytes changed.
            1 | 2 => {
                let mut bytes = host.snapshot(PlayerSlot(1));
                if step.arg > 250 {
                    bytes.truncate(step.body.len());
                }
                damage(&mut bytes, step.body);
                replica.apply_snapshot(tick, u32::from(step.arg), &bytes);
            }
            3 | 4 => {
                let body = &step.body[..step.body.len().min(MAX_EVENT_BYTES)];
                if let Some(event) = NetEvent::decode(body) {
                    let again = event.encode();
                    let back = NetEvent::decode(&again).expect("what was written reads");
                    // Not the same bytes: a direction is made one long again as it is read, which can move its last step.
                    let third = back.encode();
                    let shape = |bytes: &[u8]| (bytes.len(), bytes.first().copied());
                    assert_eq!(shape(&third), shape(&again), "an event changes");
                }
                replica.apply_event(body);
            }
            5 => {
                if let Some(input) = input(step.body) {
                    replica.predict(tick, &input, DT);
                }
            }
            _ if played < 32 => {
                played += 1;
                host.step(&[], DT);
                for event in host.take_events() {
                    replica.apply_event(&event);
                }
                replica.update(&PlayInput::default(), DT);
            }
            _ => {}
        }
    }
    replica.update(&PlayInput::default(), DT);
}

/// The seeds of `coop_replica`: whole and damaged snapshots with the game going on, events, and the player's own moves.
pub fn coop_replica_seeds() -> Vec<Seed> {
    let at = |x: f32| glam::Vec3::new(x, 1.0, -3.0);
    let mut events: Vec<Vec<u8>> = [
        NetEvent::Message("hello".into()),
        NetEvent::Sound {
            name: "a.wav".into(),
            at: at(1.0),
        },
        NetEvent::Broke {
            model: "a.mdl".into(),
            at: at(2.0),
        },
        NetEvent::Difficulty(2),
    ]
    .iter()
    .map(|e| Step::write(3, 0, &e.encode()))
    .collect();
    // An impact whose directions come out a step different when they are written a second time (the first nightly run found it).
    let mut impact = vec![10, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3];
    impact.extend([0, 4, 0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 56]);
    events.push(Step::write(3, 0, &impact));
    let go = Step::write(6, 0, &[]);
    let mut snapshots = Vec::new();
    for at in [1u8, 4, 30, 60, 90, 120, 160, 200, 240] {
        snapshots.push(go.clone());
        snapshots.push(Step::write(1, 0, &[at, 0, 0xff]));
        snapshots.push(Step::write(1, 0, &[at, 1, 0x7f, at, 0, 0]));
        snapshots.push(Step::write(1, 0, &[]));
    }
    let walk = input_bytes(&NetInput {
        movement: [0, 0, 127],
        yaw: 1.0,
        ..NetInput::default()
    });
    let mut own = vec![go.clone()];
    own.extend((0..6).map(|_| Step::write(5, 0, &walk)));
    own.push(Step::write(1, 3, &[]));
    own.push(go);
    vec![
        seed("events", &events),
        seed("snapshots", &snapshots),
        seed("own_moves", &own),
    ]
}

/// `ss2-game`: a host's game with a client who sends any input the app lets through. The game goes on, and a snapshot of
/// it can be made and read.
pub fn coop_input(data: &[u8]) {
    let mut host = game();
    host.add_player(PlayerSlot(1), "Stranger");
    let mut tick = 0;
    for step in steps(data).take(48) {
        tick += 1;
        host.set_host_tick(tick);
        match step.kind % 8 {
            0..=5 => {
                let inputs: Vec<_> = input(step.body)
                    .map(|i| (PlayerSlot(1), i))
                    .into_iter()
                    .collect();
                host.step(&inputs, DT);
            }
            6 => host.say(PlayerSlot(1), &String::from_utf8_lossy(step.body)),
            _ => match step.arg % 4 {
                0 => host.remove_player(PlayerSlot(1)),
                1 => drop(host.add_player(PlayerSlot(1), "Stranger")),
                2 => host.let_go(PlayerSlot(1)),
                _ => host.resync_client(1),
            },
        }
        for event in host.take_events() {
            assert!(event.len() <= MAX_EVENT_BYTES);
            assert!(NetEvent::decode(&event).is_some(), "an event of ours reads");
        }
    }
    let mut replica = game();
    replica.become_replica(PlayerSlot(1));
    replica.apply_snapshot(1, 0, &host.snapshot(PlayerSlot(1)));
    assert_eq!(replica.replica_progress().2, 0, "a snapshot of ours reads");
}

/// The seeds of `coop_input`: a walk with shots and every weapon, and a player who comes, talks and goes.
pub fn coop_input_seeds() -> Vec<Seed> {
    let step = |i: u32, buttons: u16, pressed: u16| {
        Step::write(
            0,
            0,
            &input_bytes(&NetInput {
                movement: [0, 0, 127],
                yaw: i as f32 * 0.3,
                pitch: 0.1,
                buttons,
                pressed,
                weapon: i as u8,
                left_weapon: (i / 8) as u8,
                view_tick: i,
                fire_seq: i as u8,
            }),
        )
    };
    let walk: Vec<_> = (0..40).map(|i| step(i, 1 << (i % 8), 0)).collect();
    let keys: Vec<_> = (0..40).map(|i| step(i, 8, 1 << (i % 16))).collect();
    let guest = [
        Step::write(6, 0, b"hello all"),
        step(1, 8, 0),
        Step::write(7, 2, &[]),
        step(2, 8, 0),
        Step::write(7, 0, &[]),
        step(3, 8, 0),
        Step::write(7, 1, &[]),
        step(4, 8, 0),
        Step::write(7, 3, &[]),
    ];
    vec![
        seed("walk", &walk),
        seed("keys", &keys),
        seed("guest", &guest),
    ]
}
