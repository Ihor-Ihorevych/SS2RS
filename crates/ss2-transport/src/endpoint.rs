//! The two objects the app uses for co-op: [`HostEndpoint`] and [`ClientEndpoint`].
//!
//! They run `ss2_net::session` (handshake, timeouts, leave) and the co-op [`wire`] messages over
//! any [`Transport`]. The game's data stays opaque bytes. Slot 0 is the host's own player and is
//! never a remote peer; clients get slots 1 and up.
//!
//! Time is an argument (`now_us`, one monotonic clock per endpoint); nothing here reads a clock.

use std::collections::BTreeMap;

use ss2_net::events::{EventConfig, EventCursor, EventEntry, EventLog, EventPacket, EventReceiver};
use ss2_net::inputstream::{
    InputBuffer, InputConfig, InputFrame, InputPacket, InputSender, InputTake,
};
use ss2_net::protocol::Handshake;
use ss2_net::session::{
    self, ClientConfig as SessionClientConfig, ClientEvent as SessionClientEvent, DisconnectReason,
    Message, Outgoing, PeerId, ServerConfig, ServerEvent, SessionClient, SessionServer,
};
use ss2_net::timesync::{ClockSync, SyncConfig};

use crate::wire::{
    self, FIRST_WIRE_TAG, FRAGMENT_PAYLOAD, MAX_EVENT_BYTES, MAX_FRAGMENTS, MAX_INPUT_BYTES,
    NO_BASELINE, Wire, WireEvent,
};
use crate::{MAX_DATAGRAM, Transport};

/// How far behind the host's tick an input may arrive and still be handed out in order.
const MAX_CATCH_UP_TICKS: u32 = 120;
/// Snapshots being reassembled at once; older partial ones are dropped.
const MAX_PARTIAL_SNAPSHOTS: usize = 4;

fn send_wire<T: Transport>(t: &mut T, to: PeerId, w: &Wire) {
    let _ = t.send(to, &wire::encode(w));
}

fn send_session<T: Transport>(t: &mut T, to: PeerId, m: &Message) {
    let _ = t.send(to, &session::encode(m));
}

/// What a host needs to know.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// This build's protocol version and schema hash.
    pub handshake: Handshake,
    /// How many players at most, the host's own seat (slot 0) included.
    pub max_players: u8,
    /// The session password; `None` for an open session.
    pub password: Option<Vec<u8>>,
    /// The simulation tick rate, told to clients.
    pub tick_hz: u32,
    /// The hash of the mods; a client must match it.
    pub mod_hash: u64,
    /// A client silent for longer than this (microseconds) is dropped.
    pub idle_timeout_us: u64,
}

impl HostConfig {
    /// Four players, no password, 60 Hz, a 10 s idle timeout.
    pub fn new(handshake: Handshake) -> Self {
        Self {
            handshake,
            max_players: 4,
            password: None,
            tick_hz: 60,
            mod_hash: 0,
            idle_timeout_us: 10_000_000,
        }
    }
}

/// What happened on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    /// A client was admitted to `slot` (1 or more).
    Joined {
        /// The seat.
        slot: u8,
        /// The player's name.
        name: String,
    },
    /// A client left, was kicked or went silent.
    Left {
        /// The seat that is free again.
        slot: u8,
    },
    /// The input of `slot` for `tick`, handed out once, in tick order. A late or missing input is not reported.
    Input {
        /// The seat.
        slot: u8,
        /// The tick it is for.
        tick: u32,
        /// The game's bytes.
        bytes: Vec<u8>,
    },
}

struct HostClient {
    slot: u8,
    cursor: EventCursor,
    inputs: Option<InputBuffer<Vec<u8>>>,
    next_tick: u32,
}

/// The host side: sessions, inputs in, snapshots and reliable events out.
pub struct HostEndpoint<T: Transport> {
    transport: T,
    server: SessionServer,
    clients: BTreeMap<PeerId, HostClient>,
    log: EventLog<Vec<u8>>,
    tick: u32,
    pending: Vec<HostEvent>,
}

impl<T: Transport> HostEndpoint<T> {
    /// A host with nobody connected.
    pub fn new(transport: T, cfg: HostConfig) -> Self {
        let mut sc = ServerConfig::new(cfg.handshake);
        sc.max_players = cfg.max_players.saturating_sub(1);
        sc.password = cfg.password;
        sc.tick_hz = cfg.tick_hz;
        sc.mod_hash = cfg.mod_hash;
        sc.idle_timeout_us = cfg.idle_timeout_us;
        Self {
            transport,
            server: SessionServer::new(sc),
            clients: BTreeMap::new(),
            log: EventLog::new(EventConfig::default()),
            tick: 0,
            pending: Vec::new(),
        }
    }

    /// The transport (for its local address and the like).
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Tells the endpoint the next tick the host will simulate. [`poll`](Self::poll) hands out
    /// inputs up to this tick. [`send_snapshot`](Self::send_snapshot) raises it to `tick + 1` if it is lower.
    pub fn set_tick(&mut self, next_tick: u32) {
        self.tick = next_tick;
    }

    /// How many clients are connected.
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// The tick up to which the host has every input of `slot`, for `send_snapshot`.
    pub fn input_ack(&self, slot: u8) -> Option<u32> {
        let c = self.clients.values().find(|c| c.slot == slot)?;
        c.inputs
            .as_ref()?
            .ack_tick()
            .map(|t| u32::try_from(t).unwrap_or(u32::MAX))
    }

    fn send_outgoing(&mut self, out: Vec<Outgoing>) {
        for o in out {
            send_session(&mut self.transport, o.to, &o.message);
        }
    }

    fn drain_server_events(&mut self) {
        for ev in self.server.take_events() {
            match ev {
                ServerEvent::Joined { peer, slot, name } => {
                    self.clients.insert(
                        peer,
                        HostClient {
                            slot: slot + 1,
                            cursor: self.log.join_cursor(),
                            inputs: None,
                            next_tick: 0,
                        },
                    );
                    self.pending.push(HostEvent::Joined {
                        slot: slot + 1,
                        name,
                    });
                }
                ServerEvent::Left { peer, slot, .. } => {
                    self.clients.remove(&peer);
                    self.transport.forget(peer);
                    self.pending.push(HostEvent::Left { slot: slot + 1 });
                }
            }
        }
    }

    fn on_datagram(&mut self, peer: PeerId, bytes: &[u8], now_us: u64) {
        let Some(&tag) = bytes.first() else { return };
        if tag < FIRST_WIRE_TAG {
            match session::decode(bytes) {
                Ok(msg) => {
                    let out = self.server.handle(peer, msg, now_us);
                    self.send_outgoing(out);
                    self.drain_server_events();
                }
                Err(_) => {
                    if !self.clients.contains_key(&peer) {
                        self.transport.forget(peer);
                    }
                }
            }
            return;
        }
        if !self.clients.contains_key(&peer) {
            self.transport.forget(peer);
            return;
        }
        let Ok(msg) = wire::decode(bytes) else { return };
        self.server.heard_from(peer, now_us);
        match msg {
            Wire::Input { frames } => {
                let Some(c) = self.clients.get_mut(&peer) else {
                    return;
                };
                let Some(first) = frames.iter().map(|f| f.0).min() else {
                    return;
                };
                let buf = c.inputs.get_or_insert_with(|| {
                    c.next_tick = first;
                    InputBuffer::new(InputConfig::default(), u64::from(first))
                });
                let packet = InputPacket {
                    frames: frames
                        .into_iter()
                        .filter(|(_, b)| b.len() <= MAX_INPUT_BYTES)
                        .map(|(tick, input)| InputFrame {
                            tick: u64::from(tick),
                            input,
                        })
                        .collect(),
                };
                buf.receive(&packet);
            }
            Wire::EventAck { seq } => {
                if let Some(c) = self.clients.get_mut(&peer) {
                    c.cursor.ack(seq);
                }
            }
            Wire::Ping { client_us } => send_wire(
                &mut self.transport,
                peer,
                &Wire::Pong {
                    client_us,
                    server_us: now_us,
                },
            ),
            _ => {}
        }
    }

    /// Receives everything that arrived, runs the session and its timeouts, and returns what happened.
    pub fn poll(&mut self, now_us: u64) -> Vec<HostEvent> {
        while let Some((peer, bytes)) = self.transport.recv() {
            self.on_datagram(peer, &bytes, now_us);
        }
        let out = self.server.tick(now_us, u64::from(self.tick));
        self.send_outgoing(out);
        self.drain_server_events();
        let mut events = std::mem::take(&mut self.pending);
        let upto = self.tick;
        for c in self.clients.values_mut() {
            let Some(buf) = c.inputs.as_mut() else {
                continue;
            };
            c.next_tick = c.next_tick.max(upto.saturating_sub(MAX_CATCH_UP_TICKS));
            while c.next_tick <= upto && c.next_tick != u32::MAX {
                let t = c.next_tick;
                if let InputTake::Received(bytes) = buf.take(u64::from(t)) {
                    events.push(HostEvent::Input {
                        slot: c.slot,
                        tick: t,
                        bytes,
                    });
                }
                c.next_tick += 1;
            }
        }
        events
    }

    /// Sends the snapshot of `tick` to the client in `slot`, split over datagrams. `acked_input_tick`
    /// (see [`input_ack`](Self::input_ack)) tells the client which of its inputs the host has.
    /// A blob that would need more than 1024 fragments is dropped.
    pub fn send_snapshot(&mut self, slot: u8, tick: u32, acked_input_tick: u32, bytes: &[u8]) {
        self.send_snapshot_delta(slot, tick, acked_input_tick, NO_BASELINE, bytes);
    }

    /// As [`send_snapshot`](Self::send_snapshot), for a blob that is a delta against `baseline_tick`
    /// (the endpoint only carries the number; T08-039 does the deltas).
    pub fn send_snapshot_delta(
        &mut self,
        slot: u8,
        tick: u32,
        acked_input_tick: u32,
        baseline_tick: u32,
        bytes: &[u8],
    ) {
        self.tick = self.tick.max(tick.saturating_add(1));
        let Some((&peer, _)) = self.clients.iter().find(|(_, c)| c.slot == slot) else {
            return;
        };
        let count = bytes.len().div_ceil(FRAGMENT_PAYLOAD).max(1);
        if count > MAX_FRAGMENTS {
            return;
        }
        let count16 = u16::try_from(count).unwrap_or(u16::MAX);
        for i in 0..count {
            let lo = i * FRAGMENT_PAYLOAD;
            let hi = (lo + FRAGMENT_PAYLOAD).min(bytes.len());
            send_wire(
                &mut self.transport,
                peer,
                &Wire::Snapshot {
                    tick,
                    acked_input_tick,
                    baseline_tick,
                    index: u16::try_from(i).unwrap_or(u16::MAX),
                    count: count16,
                    data: bytes[lo.min(hi)..hi].to_vec(),
                },
            );
        }
    }

    /// Queues a reliable, ordered event for every client (delivered by [`flush`](Self::flush) and repeated until
    /// acknowledged). Events over 900 bytes are dropped.
    pub fn send_event(&mut self, bytes: &[u8]) {
        if bytes.len() <= MAX_EVENT_BYTES {
            self.log.emit(u64::from(self.tick), bytes.to_vec());
        }
    }

    /// Removes the client in `slot` and tells it why. [`HostEvent::Left`] follows from the next poll.
    pub fn kick(&mut self, slot: u8, reason: &str) {
        let Some(session_slot) = slot.checked_sub(1) else {
            return;
        };
        let out = self.server.kick(session_slot, reason);
        self.send_outgoing(out);
        self.drain_server_events();
    }

    /// Sends what is queued: unacknowledged events and input acknowledgements.
    pub fn flush(&mut self, _now_us: u64) {
        self.log.prune(u64::from(self.tick));
        for (peer, c) in &self.clients {
            let packet = self.log.packet(&c.cursor);
            if !packet.events.is_empty() {
                send_wire(&mut self.transport, *peer, &events_wire(packet));
            }
            if let Some(ack) = c.inputs.as_ref().and_then(|b| b.ack_tick()) {
                let tick = u32::try_from(ack).unwrap_or(u32::MAX);
                send_wire(&mut self.transport, *peer, &Wire::InputAck { tick });
            }
        }
    }

    /// Tells every client the host is stopping.
    pub fn shutdown(&mut self) {
        let out = self.server.shutdown();
        self.send_outgoing(out);
        self.drain_server_events();
    }
}

fn events_wire(packet: EventPacket<Vec<u8>>) -> Wire {
    let mut events: Vec<WireEvent> = Vec::new();
    let mut size = 32;
    for e in packet.events {
        size += e.event.len() + 16;
        if size > MAX_DATAGRAM && !events.is_empty() {
            break;
        }
        events.push(WireEvent {
            seq: e.seq,
            tick: u32::try_from(e.tick).unwrap_or(u32::MAX),
            bytes: e.event,
        });
    }
    Wire::Events {
        oldest_seq: packet.oldest_seq,
        events,
    }
}

/// What a client needs to know.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    /// This build's protocol version and schema hash.
    pub handshake: Handshake,
    /// The player's name.
    pub name: String,
    /// The session password, if the player was given one.
    pub password: Vec<u8>,
    /// The hash of the mods.
    pub mod_hash: u64,
    /// The host silent for longer than this (microseconds) ends the connection.
    pub idle_timeout_us: u64,
}

impl ClientConfig {
    /// No password, a 10 s idle timeout.
    pub fn new(handshake: Handshake, name: &str) -> Self {
        Self {
            handshake,
            name: name.to_owned(),
            password: Vec::new(),
            mod_hash: 0,
            idle_timeout_us: 10_000_000,
        }
    }
}

/// What happened on the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    /// The host admitted us to `slot` (1 or more).
    Connected {
        /// Our seat.
        slot: u8,
    },
    /// The host said no (or cannot talk to this build).
    Refused {
        /// A sentence for the player.
        reason: String,
    },
    /// A complete snapshot, newer than any before it.
    Snapshot {
        /// The host tick.
        tick: u32,
        /// The host has our inputs up to this tick.
        acked_input_tick: u32,
        /// The game's bytes (see [`ClientEndpoint::last_baseline_tick`] for deltas).
        bytes: Vec<u8>,
    },
    /// A reliable event, once, in order.
    Event {
        /// The game's bytes.
        bytes: Vec<u8>,
    },
    /// The connection ended.
    Disconnected {
        /// A sentence for the player.
        reason: String,
    },
}

struct Partial {
    acked_input_tick: u32,
    baseline_tick: u32,
    count: usize,
    got: usize,
    parts: Vec<Option<Vec<u8>>>,
}

/// The client side: inputs out, snapshots and events in, a clock synced to the host's.
pub struct ClientEndpoint<T: Transport> {
    transport: T,
    server: PeerId,
    session: SessionClient,
    connected: bool,
    sender: InputSender<Vec<u8>>,
    sent_input_since_flush: bool,
    receiver: EventReceiver<Vec<u8>>,
    clock: ClockSync,
    partial: BTreeMap<u32, Partial>,
    last_snapshot: Option<u32>,
    last_baseline: u32,
    pending: Vec<ClientEvent>,
}

impl<T: Transport> ClientEndpoint<T> {
    /// Starts joining the host at `server`; the hello goes out at once and is repeated until answered.
    pub fn connect(mut transport: T, server: PeerId, cfg: ClientConfig, now_us: u64) -> Self {
        let mut sc = SessionClientConfig::new(cfg.handshake, &cfg.name);
        sc.password = cfg.password;
        sc.mod_hash = cfg.mod_hash;
        sc.idle_timeout_us = cfg.idle_timeout_us;
        let mut session = SessionClient::new(sc);
        for m in session.start(now_us) {
            send_session(&mut transport, server, &m);
        }
        Self {
            transport,
            server,
            session,
            connected: false,
            sender: InputSender::new(InputConfig::default()),
            sent_input_since_flush: false,
            receiver: EventReceiver::new(EventCursor::new()),
            clock: ClockSync::new(SyncConfig::default()),
            partial: BTreeMap::new(),
            last_snapshot: None,
            last_baseline: NO_BASELINE,
            pending: Vec::new(),
        }
    }

    /// Whether the host has admitted us and the connection is up.
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// The baseline tick of the latest snapshot returned (`u32::MAX` if it was a full one).
    pub fn last_baseline_tick(&self) -> u32 {
        self.last_baseline
    }

    fn on_wire(&mut self, msg: Wire, now_us: u64) {
        match msg {
            Wire::InputAck { tick } => self.sender.ack(u64::from(tick)),
            Wire::Events { oldest_seq, events } => {
                let packet = EventPacket {
                    oldest_seq,
                    events: events
                        .into_iter()
                        .map(|e| EventEntry {
                            seq: e.seq,
                            tick: u64::from(e.tick),
                            event: e.bytes,
                        })
                        .collect(),
                };
                for e in self.receiver.receive(&packet) {
                    self.pending.push(ClientEvent::Event { bytes: e.event });
                }
            }
            Wire::Pong {
                client_us,
                server_us,
            } => {
                let _ = self.clock.on_pong(client_us, server_us, now_us);
            }
            Wire::Snapshot {
                tick,
                acked_input_tick,
                baseline_tick,
                index,
                count,
                data,
            } => self.on_fragment(tick, acked_input_tick, baseline_tick, index, count, data),
            _ => {}
        }
    }

    fn on_fragment(
        &mut self,
        tick: u32,
        acked_input_tick: u32,
        baseline_tick: u32,
        index: u16,
        count: u16,
        data: Vec<u8>,
    ) {
        if self.last_snapshot.is_some_and(|l| tick <= l) {
            return;
        }
        self.sender.ack(u64::from(acked_input_tick));
        let count = usize::from(count);
        let p = self.partial.entry(tick).or_insert_with(|| Partial {
            acked_input_tick,
            baseline_tick,
            count,
            got: 0,
            parts: vec![None; count],
        });
        if p.count != count || p.parts[usize::from(index)].is_some() {
            return;
        }
        p.parts[usize::from(index)] = Some(data);
        p.got += 1;
        if p.got == p.count {
            let p = self.partial.remove(&tick).expect("just seen");
            let bytes: Vec<u8> = p.parts.into_iter().flatten().flatten().collect();
            self.last_snapshot = Some(tick);
            self.last_baseline = p.baseline_tick;
            // A newer snapshot completed: older partial ones will never be used.
            self.partial = self.partial.split_off(&tick.saturating_add(1));
            self.pending.push(ClientEvent::Snapshot {
                tick,
                acked_input_tick: p.acked_input_tick,
                bytes,
            });
        } else {
            while self.partial.len() > MAX_PARTIAL_SNAPSHOTS {
                self.partial.pop_first();
            }
        }
    }

    /// Receives everything that arrived, runs the session and its timeouts, and returns what happened.
    pub fn poll(&mut self, now_us: u64) -> Vec<ClientEvent> {
        while let Some((peer, bytes)) = self.transport.recv() {
            if peer != self.server {
                continue;
            }
            let Some(&tag) = bytes.first() else { continue };
            self.session.heard_from_server(now_us);
            if tag < FIRST_WIRE_TAG {
                if let Ok(msg) = session::decode(&bytes) {
                    for m in self.session.handle(msg, now_us) {
                        send_session(&mut self.transport, self.server, &m);
                    }
                }
            } else if self.connected
                && let Ok(msg) = wire::decode(&bytes)
            {
                self.on_wire(msg, now_us);
            }
            self.drain_session_events();
        }
        for m in self.session.tick(now_us) {
            send_session(&mut self.transport, self.server, &m);
        }
        self.drain_session_events();
        std::mem::take(&mut self.pending)
    }

    fn drain_session_events(&mut self) {
        for ev in self.session.take_events() {
            match ev {
                SessionClientEvent::Connected { slot, .. } => {
                    self.connected = true;
                    self.pending.push(ClientEvent::Connected { slot: slot + 1 });
                }
                SessionClientEvent::Refused(_) | SessionClientEvent::Incompatible(_) => {
                    self.pending.push(ClientEvent::Refused {
                        reason: self
                            .session
                            .refusal_text()
                            .unwrap_or_else(|| "refused".to_owned()),
                    });
                }
                SessionClientEvent::Disconnected(reason) => {
                    self.connected = false;
                    self.pending.push(ClientEvent::Disconnected {
                        reason: match reason {
                            DisconnectReason::Quit => "left".to_owned(),
                            DisconnectReason::Kicked(why) => format!("kicked: {why}"),
                            DisconnectReason::Banned => "banned".to_owned(),
                            DisconnectReason::ServerShutdown => "the host stopped".to_owned(),
                        },
                    });
                }
                SessionClientEvent::TimedOut => {
                    let was = self.connected;
                    self.connected = false;
                    self.pending.push(if was {
                        ClientEvent::Disconnected {
                            reason: "the host stopped answering".to_owned(),
                        }
                    } else {
                        ClientEvent::Refused {
                            reason: "no answer from the host".to_owned(),
                        }
                    });
                }
            }
        }
    }

    /// Sends the input for `tick` with the last few unacknowledged ones (redundancy). Ticks must
    /// increase; inputs over 256 bytes are dropped.
    pub fn send_input(&mut self, tick: u32, bytes: &[u8]) {
        if !self.connected || bytes.len() > MAX_INPUT_BYTES {
            return;
        }
        if self.sender.push(u64::from(tick), bytes.to_vec()) {
            self.send_input_packet();
            self.sent_input_since_flush = true;
        }
    }

    fn send_input_packet(&mut self) {
        if let Some(p) = self.sender.packet() {
            let frames = p
                .frames
                .into_iter()
                .map(|f| (u32::try_from(f.tick).unwrap_or(u32::MAX), f.input))
                .collect();
            send_wire(&mut self.transport, self.server, &Wire::Input { frames });
        }
    }

    /// The host's clock now, once synced.
    pub fn server_time_us(&self, now_us: u64) -> Option<u64> {
        self.clock.server_time_us(now_us)
    }

    /// The round-trip time, once measured.
    pub fn rtt_us(&self) -> Option<u64> {
        self.clock.rtt_us()
    }

    /// Leaves the session.
    pub fn disconnect(&mut self) {
        for m in self.session.disconnect() {
            send_session(&mut self.transport, self.server, &m);
        }
        self.drain_session_events();
    }

    /// Sends what is queued: the event acknowledgement, a time-sync ping when due, and (if
    /// `send_input` was not called since the last flush) the unacknowledged inputs again.
    pub fn flush(&mut self, now_us: u64) {
        if !self.connected {
            return;
        }
        let ack = self.receiver.ack_seq();
        if ack > 0 {
            send_wire(
                &mut self.transport,
                self.server,
                &Wire::EventAck { seq: ack },
            );
        }
        if self.clock.ping_due(now_us) {
            self.clock.note_ping_sent(now_us);
            send_wire(
                &mut self.transport,
                self.server,
                &Wire::Ping { client_us: now_us },
            );
        }
        if !self.sent_input_since_flush {
            self.send_input_packet();
        }
        self.sent_input_since_flush = false;
    }
}
