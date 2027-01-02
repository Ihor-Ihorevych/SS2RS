//! Reliable events from the server to the clients (roadmap T08-012): explosions, pickups, chat,
//! sounds, anything that must happen once and cannot be reconstructed from a snapshot.
//!
//! The server appends each event to an [`EventLog`] with a sequence number. For each client it sends an event at once and
//! again in the next round or two ([`Repeat::copies`]), so a lost packet is mostly repaired with no resend round trip, and
//! after that only when its acknowledgement should have been back ([`Repeat::pause_us`], T08-141). The client
//! ([`EventReceiver`]) drops the copies it has already seen, hands the events to the game exactly
//! once and **in order**, and reports how far it got ([`EventReceiver::ack_seq`]).
//!
//! One packet holds only so many events, and a busy fight makes more of them in a round trip than fit: a round is as many
//! packets as it takes ([`EventLog::due_packet`]), and every event has its own time to be repeated, however many wait before it.
//!
//! Two limits keep it honest. An event that is **too old to matter** (an explosion effect from
//! ten seconds ago) is dropped from the log, and the packet says where the log now starts so a
//! client does not wait forever for it. A client that **joins late** starts after the events
//! already in the log ([`EventLog::join_cursor`]): it gets the world from a full snapshot, not
//! the replay of every sound that was ever played.
//!
//! Generic over the event type; clock-free and deterministic like the rest of the crate.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

/// The most out-of-order events a receiver buffers, whatever a server sends.
const MAX_PENDING: u64 = 4_096;
/// The most events a packet may say were lost. A larger jump is a broken number, which would end delivery for good.
const MAX_SKIP: u64 = 1 << 32;

/// The least time from the first copy of an event to the second; to the third it is four times that, 70 ms in all: a radio
/// line is dead for some tens of milliseconds at a time, and what one such gap takes, not all copies may be in (T08-166).
const COPY_GAP_US: u64 = 14_000;

/// How many calls of [`EventCursor::next_round`] without a new acknowledgement make what was sent count as lost.
const LOST_AFTER: u32 = 30;

/// The limits of the event stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventConfig {
    /// The most events the log keeps; the oldest are forgotten first.
    pub max_events: usize,
    /// The most events in one packet (the oldest unacknowledged ones go first, so order holds).
    pub max_events_per_packet: usize,
    /// An event older than this many ticks is dropped from the log by [`EventLog::prune`].
    pub max_age_ticks: u64,
}

impl Default for EventConfig {
    fn default() -> Self {
        Self {
            max_events: 2_048,
            max_events_per_packet: 16,
            max_age_ticks: 600,
        }
    }
}

/// One event with its sequence number and the tick it happened on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventEntry<E> {
    /// The sequence number, increasing by one per event from 1.
    pub seq: u64,
    /// The simulation tick of the event.
    pub tick: u64,
    /// The event itself.
    pub event: E,
}

/// What the server sends: the events the client has not acknowledged, and where the log starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventPacket<E> {
    /// The oldest sequence number the server still has. A client that is waiting for an older
    /// one gives up on it.
    pub oldest_seq: u64,
    /// The events, oldest first.
    pub events: Vec<EventEntry<E>>,
}

/// How an event is repeated on a client's line until the client has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeat {
    /// How often it goes out in the first rounds, whatever comes back: the second time one round after the first, the third
    /// time two rounds after the second.
    pub copies: u32,
    /// How long after the last of these it is overdue and all that begins again: a little more than the acknowledgement
    /// needs to come back.
    pub pause_us: u64,
}

impl Default for Repeat {
    fn default() -> Self {
        Self {
            copies: 3,
            pause_us: 250_000,
        }
    }
}

/// How often an event was sent to a client since it was last overdue, and when last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sent {
    copies: u32,
    round: u64,
    at_us: u64,
    /// It was overdue once.
    again: bool,
}

/// How far one client has acknowledged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventCursor {
    acked: u64,
    /// What was sent and is not acknowledged.
    sent: BTreeMap<u64, Sent>,
    /// The rounds since the last new acknowledgement.
    waited: u32,
    /// The present round, its time, and how events are repeated in it.
    round: u64,
    now_us: u64,
    repeat: Repeat,
}

impl EventCursor {
    /// A cursor that has acknowledged nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// The client has every event up to and including `seq` (an acknowledgement never goes back).
    pub fn ack(&mut self, seq: u64) {
        if seq > self.acked {
            self.acked = seq;
            self.waited = 0;
            self.sent = self.sent.split_off(&seq.saturating_add(1));
        }
    }

    /// The log has nothing before `oldest` any more, so nothing of it is sent again (T08-205: a client that stays and
    /// confirms nothing was remembered every event). The last one stays: something is still unanswered.
    fn forget_before(&mut self, oldest: u64) {
        while self.sent.len() > 1
            && let Some(first) = self.sent.first_entry()
            && *first.key() < oldest
        {
            first.remove();
        }
    }

    /// The event `seq` was sent in this round.
    pub fn note_sent(&mut self, seq: u64) {
        if seq <= self.acked {
            return;
        }
        let (round, at_us) = (self.round, self.now_us);
        match self.sent.entry(seq) {
            Entry::Vacant(e) => {
                e.insert(Sent {
                    copies: 1,
                    round,
                    at_us,
                    again: false,
                });
            }
            Entry::Occupied(mut e) => {
                let s = e.get_mut();
                s.again |= s.copies >= self.repeat.copies;
                s.copies = if s.copies < self.repeat.copies {
                    s.copies + 1
                } else {
                    1
                };
                (s.round, s.at_us) = (round, at_us);
            }
        }
    }

    /// Call once for every round of packets, with its time and the way events are repeated on this line. A client that confirms nothing of what it was sent for thirty
    /// rounds has lost its link for a while: it gets only the oldest packet, now and then, until it answers, and then
    /// everything after that again.
    pub fn next_round(&mut self, now_us: u64, repeat: Repeat) {
        self.round += 1;
        self.now_us = now_us;
        self.repeat = repeat;
        self.waited = if self.sent.is_empty() {
            0
        } else {
            self.waited.saturating_add(1)
        };
    }

    fn is_silent(&self) -> bool {
        self.waited >= LOST_AFTER
    }

    /// Whether the event `seq` is to go out in this round.
    fn is_due(&self, seq: u64) -> bool {
        self.sent.get(&seq).is_none_or(|s| {
            if s.copies < self.repeat.copies {
                let copies = u64::from(s.copies);
                self.round - s.round >= copies
                    && self.now_us.saturating_sub(s.at_us) >= copies * copies * COPY_GAP_US
            } else {
                self.round > s.round && self.now_us.saturating_sub(s.at_us) >= self.repeat.pause_us
            }
        })
    }

    /// The oldest event without an acknowledgement that was overdue and sent again: how long the acknowledgement of this one and
    /// of those after it takes says nothing of the line.
    pub fn first_sent_again(&self) -> Option<u64> {
        self.sent.iter().find(|(_, s)| s.again).map(|(seq, _)| *seq)
    }

    /// The highest acknowledged sequence number.
    pub fn acked(&self) -> u64 {
        self.acked
    }
}

/// The server's record of recent events, shared by all clients (each has its own [`EventCursor`]).
#[derive(Clone, Debug)]
pub struct EventLog<E> {
    config: EventConfig,
    entries: BTreeMap<u64, EventEntry<E>>,
    next_seq: u64,
}

impl<E: Clone> EventLog<E> {
    /// An empty log.
    pub fn new(config: EventConfig) -> Self {
        Self {
            config,
            entries: BTreeMap::new(),
            next_seq: 1,
        }
    }

    /// Append an event that happened on `tick`; returns its sequence number.
    pub fn emit(&mut self, tick: u64, event: E) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.entries.insert(seq, EventEntry { seq, tick, event });
        while self.entries.len() > self.config.max_events.max(1) {
            self.entries.pop_first();
        }
        seq
    }

    /// Drop the events older than `max_age_ticks` at tick `now_tick`.
    pub fn prune(&mut self, now_tick: u64) {
        let age = self.config.max_age_ticks;
        self.entries
            .retain(|_, e| e.tick.saturating_add(age) >= now_tick);
    }

    /// An empty log whose first event gets the number `first` (at least 1). A receiver takes any up to 2^32: it is
    /// told where the log starts. A number nobody can guess makes an acknowledgement a proof of receipt.
    pub fn starting_at(config: EventConfig, first: u64) -> Self {
        Self {
            next_seq: first.max(1),
            ..Self::new(config)
        }
    }

    /// The sequence number of the latest event, the one before the first if there was none.
    pub fn latest_seq(&self) -> u64 {
        self.next_seq - 1
    }

    /// How many events are kept.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no event is kept.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The oldest sequence number still available (the next one to come if the log is empty).
    fn oldest_seq(&self) -> u64 {
        self.entries.keys().next().copied().unwrap_or(self.next_seq)
    }

    /// Drops from `cursor` what it remembers of events that are not kept any more. Call after [`prune`](Self::prune).
    pub fn prune_cursor(&self, cursor: &mut EventCursor) {
        cursor.forget_before(self.oldest_seq());
    }

    /// The packet for a client: every event after its acknowledgement, oldest first, at most
    /// `max_events_per_packet`. Asking again repeats them: that is the redundancy.
    pub fn packet(&self, cursor: &EventCursor) -> EventPacket<E> {
        self.packet_of(cursor, usize::MAX, |_| true)
    }

    /// The next packet of this round ([`EventCursor::next_round`]): what the client was never sent, and what is to be
    /// repeated by now; empty when there is nothing (more). Say what of it was sent ([`EventCursor::note_sent`]) and ask
    /// again. A client that has fallen silent is sent no more than the oldest packet.
    pub fn due_packet(&self, cursor: &EventCursor) -> EventPacket<E> {
        let of = if cursor.is_silent() {
            self.config.max_events_per_packet.max(1)
        } else {
            usize::MAX
        };
        self.packet_of(cursor, of, |seq| cursor.is_due(seq))
    }

    /// A packet of those of the `of` oldest unacknowledged events that `wanted` picks.
    fn packet_of(
        &self,
        cursor: &EventCursor,
        of: usize,
        wanted: impl Fn(u64) -> bool,
    ) -> EventPacket<E> {
        let events = self
            .entries
            .range(cursor.acked.saturating_add(1)..)
            .take(of)
            .filter(|(seq, _)| wanted(**seq))
            .take(self.config.max_events_per_packet.max(1))
            .map(|(_, e)| e.clone())
            .collect();
        EventPacket {
            // A client that joined late has "acknowledged" what came before it: it must not wait for those (T08-049).
            oldest_seq: self.oldest_seq().max(cursor.acked.saturating_add(1)),
            events,
        }
    }

    /// The cursor for a client that joins now: it has "acknowledged" everything so far, so it
    /// only receives events that happen after it joined.
    pub fn join_cursor(&self) -> EventCursor {
        EventCursor {
            acked: self.latest_seq(),
            ..EventCursor::default()
        }
    }
}

/// The client's end: drops duplicates, delivers in order, reports progress.
#[derive(Clone, Debug)]
pub struct EventReceiver<E> {
    delivered_through: u64,
    pending: BTreeMap<u64, EventEntry<E>>,
    duplicates: u64,
    skipped: u64,
}

impl<E: Clone> EventReceiver<E> {
    /// A receiver that starts after `cursor` (a late joiner's cursor from
    /// [`EventLog::join_cursor`], or [`EventCursor::new`] for one that starts at the beginning).
    pub fn new(cursor: EventCursor) -> Self {
        Self {
            delivered_through: cursor.acked,
            pending: BTreeMap::new(),
            duplicates: 0,
            skipped: 0,
        }
    }

    /// Take a packet; returns the events that can now be handed to the game, each exactly once
    /// and in sequence order. Events behind a gap wait for it to be filled, unless the server
    /// says it no longer has the missing ones.
    pub fn receive(&mut self, packet: &EventPacket<E>) -> Vec<EventEntry<E>> {
        // A hostile server may send any number: nothing here may overflow.
        if packet.oldest_seq > self.delivered_through.saturating_add(MAX_SKIP) {
            return Vec::new();
        }
        if packet.oldest_seq > self.delivered_through.saturating_add(1) {
            self.skipped = self
                .skipped
                .saturating_add(packet.oldest_seq - self.delivered_through - 1);
            self.delivered_through = packet.oldest_seq - 1;
            self.pending = self.pending.split_off(&packet.oldest_seq);
        }
        for entry in &packet.events {
            if entry.seq <= self.delivered_through || self.pending.contains_key(&entry.seq) {
                self.duplicates = self.duplicates.saturating_add(1);
            } else if entry.seq - self.delivered_through <= MAX_PENDING {
                self.pending.insert(entry.seq, entry.clone());
            }
        }
        let mut out = Vec::new();
        while let Some(next) = self.delivered_through.checked_add(1)
            && let Some(entry) = self.pending.remove(&next)
        {
            self.delivered_through = next;
            out.push(entry);
        }
        out
    }

    /// The sequence number up to which every event has been delivered (or given up on): send it
    /// back to the server.
    pub fn ack_seq(&self) -> u64 {
        self.delivered_through
    }

    /// How many repeated copies were dropped.
    pub fn duplicates(&self) -> u64 {
        self.duplicates
    }

    /// How many events were given up on because the server no longer had them.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netsim::{LinkConfig, NetSim};

    fn config() -> EventConfig {
        EventConfig::default()
    }

    fn seqs(packet: &EventPacket<u32>) -> Vec<u64> {
        packet.events.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn events_get_increasing_sequence_numbers_from_one() {
        let mut log = EventLog::<u32>::new(config());
        assert_eq!(log.emit(10, 100), 1);
        assert_eq!(log.emit(10, 101), 2);
        assert_eq!(log.emit(12, 102), 3);
        assert_eq!(log.latest_seq(), 3);
        assert_eq!(log.len(), 3);
    }

    #[test]
    fn a_client_that_confirms_nothing_is_not_remembered_for_ever() {
        let mut log = EventLog::<u32>::new(EventConfig {
            max_events: 50,
            ..config()
        });
        let mut cursor = log.join_cursor();
        for n in 0..5_000u64 {
            log.emit(n, 0);
            log.prune(n);
            log.prune_cursor(&mut cursor);
            cursor.next_round(n * 16_667, Repeat::default());
            for e in log.due_packet(&cursor).events {
                cursor.note_sent(e.seq);
            }
            assert!(cursor.sent.len() <= 51, "{n}: {}", cursor.sent.len());
        }
        assert!(
            cursor.is_silent(),
            "and he still counts as one who is silent"
        );
        cursor.ack(log.latest_seq());
        assert!(cursor.sent.is_empty());
    }

    #[test]
    fn everything_unacknowledged_is_repeated_oldest_first_until_acknowledged() {
        let mut log = EventLog::<u32>::new(config());
        let mut cursor = EventCursor::new();
        for i in 0..4 {
            log.emit(1, i);
        }
        assert_eq!(seqs(&log.packet(&cursor)), [1, 2, 3, 4]);
        assert_eq!(
            seqs(&log.packet(&cursor)),
            [1, 2, 3, 4],
            "asking again changes nothing: it is repeated"
        );
        cursor.ack(2);
        assert_eq!(seqs(&log.packet(&cursor)), [3, 4]);
        cursor.ack(4);
        assert!(log.packet(&cursor).events.is_empty());
    }

    #[test]
    fn an_acknowledgement_never_goes_backwards() {
        let mut cursor = EventCursor::new();
        cursor.ack(5);
        cursor.ack(3);
        assert_eq!(cursor.acked(), 5);
    }

    #[test]
    fn a_packet_is_limited_and_carries_the_oldest_events_first() {
        let mut log = EventLog::<u32>::new(EventConfig {
            max_events_per_packet: 3,
            ..config()
        });
        let cursor = EventCursor::new();
        for i in 0..10 {
            log.emit(1, i);
        }
        assert_eq!(
            seqs(&log.packet(&cursor)),
            [1, 2, 3],
            "the oldest first, so the order is kept"
        );
    }

    #[test]
    fn the_client_delivers_each_event_once_and_in_order() {
        let mut log = EventLog::<u32>::new(config());
        let mut client = EventReceiver::<u32>::new(EventCursor::new());
        for i in 0..5 {
            log.emit(1, i * 10);
        }
        let packet = log.packet(&EventCursor::new());
        let got = client.receive(&packet);
        assert_eq!(
            got.iter().map(|e| e.event).collect::<Vec<_>>(),
            [0, 10, 20, 30, 40]
        );
        assert_eq!(client.ack_seq(), 5);
        assert!(
            client.receive(&packet).is_empty(),
            "the same packet again delivers nothing"
        );
        assert_eq!(client.duplicates(), 5);
    }

    #[test]
    fn a_gap_holds_later_events_until_it_is_filled() {
        let mut client = EventReceiver::<u32>::new(EventCursor::new());
        let entry = |seq| EventEntry {
            seq,
            tick: 1,
            event: seq as u32,
        };
        let first = EventPacket {
            oldest_seq: 1,
            events: vec![entry(1), entry(3), entry(4)],
        };
        let got = client.receive(&first);
        assert_eq!(
            got.iter().map(|e| e.seq).collect::<Vec<_>>(),
            [1],
            "2 is missing, so 3 and 4 wait"
        );
        assert_eq!(client.ack_seq(), 1);
        let second = EventPacket {
            oldest_seq: 1,
            events: vec![entry(2), entry(3), entry(4)],
        };
        let got = client.receive(&second);
        assert_eq!(got.iter().map(|e| e.seq).collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(client.ack_seq(), 4);
    }

    #[test]
    fn an_event_the_server_has_dropped_is_skipped_not_waited_for() {
        let mut log = EventLog::<u32>::new(EventConfig {
            max_age_ticks: 100,
            ..config()
        });
        for i in 0..3 {
            log.emit(10, i); // seq 1..=3 at tick 10
        }
        log.emit(500, 99); // seq 4, much later
        log.prune(500);
        assert_eq!(log.len(), 1, "the old events were dropped");
        let mut client = EventReceiver::<u32>::new(EventCursor::new());
        let packet = log.packet(&EventCursor::new());
        assert_eq!(packet.oldest_seq, 4);
        let got = client.receive(&packet);
        assert_eq!(got.iter().map(|e| e.event).collect::<Vec<_>>(), [99]);
        assert_eq!(
            client.ack_seq(),
            4,
            "the client moved on over the lost ones"
        );
        assert_eq!(client.skipped(), 3);
    }

    #[test]
    fn a_late_joiner_does_not_wait_for_the_events_before_it() {
        let mut log = EventLog::<u32>::new(EventConfig::default());
        log.emit(1, 10);
        log.emit(1, 11);
        let mut client = EventReceiver::<u32>::new(EventCursor::new());
        let cursor = log.join_cursor();
        log.emit(2, 12);
        let got = client.receive(&log.packet(&cursor));
        assert_eq!(got.iter().map(|e| e.event).collect::<Vec<_>>(), [12]);
    }

    #[test]
    fn a_client_that_joins_late_gets_only_later_events() {
        let mut log = EventLog::<u32>::new(config());
        for i in 0..6 {
            log.emit(1, i);
        }
        let cursor = log.join_cursor();
        let mut client = EventReceiver::<u32>::new(cursor.clone());
        log.emit(2, 100);
        log.emit(2, 101);
        let got = client.receive(&log.packet(&cursor));
        assert_eq!(got.iter().map(|e| e.event).collect::<Vec<_>>(), [100, 101]);
        // Even if an old packet reaches the new client, the old events are ignored.
        let old = EventPacket {
            oldest_seq: 1,
            events: vec![EventEntry {
                seq: 2,
                tick: 1,
                event: 1_u32,
            }],
        };
        assert!(client.receive(&old).is_empty());
    }

    #[test]
    fn the_log_is_bounded() {
        let mut log = EventLog::<u32>::new(EventConfig {
            max_events: 10,
            ..config()
        });
        for i in 0..50 {
            log.emit(1, i);
        }
        assert_eq!(log.len(), 10);
        assert_eq!(log.latest_seq(), 50);
        assert_eq!(log.packet(&EventCursor::new()).oldest_seq, 41);
    }

    #[test]
    fn every_event_arrives_exactly_once_and_in_order_over_a_lossy_duplicating_link() {
        let link_config = LinkConfig {
            latency_us: 40_000,
            jitter_us: 30_000,
            loss_ppm: 250_000,
            duplicate_ppm: 100_000,
            reorder_ppm: 100_000,
            reorder_delay_us: 40_000,
            ..LinkConfig::default()
        };
        let mut down = NetSim::<EventPacket<u32>>::new(link_config.clone(), 7);
        let mut up = NetSim::<u64>::new(link_config, 8);
        let mut log = EventLog::<u32>::new(config());
        let mut cursor = EventCursor::new();
        let mut client = EventReceiver::<u32>::new(EventCursor::new());
        let mut delivered = Vec::new();
        let (mut sent_packets, mut carried) = (0_usize, 0_usize);
        for tick in 0..4_000_u64 {
            let now = tick * 16_667;
            if tick % 7 == 0 && tick < 3_500 {
                log.emit(tick, tick as u32);
            }
            let packet = log.packet(&cursor);
            if !packet.events.is_empty() {
                sent_packets += 1;
                carried += packet.events.len();
                down.send(now, packet, 200);
            }
            for (_, packet) in down.poll(now) {
                delivered.extend(client.receive(&packet));
                // The client acknowledges what it has, as a value that travels back and can be lost.
                up.send(now, client.ack_seq(), 16);
            }
            for (_, ack) in up.poll(now) {
                cursor.ack(ack);
            }
            log.prune(tick);
        }
        let expected: Vec<u32> = (0..3_500_u64)
            .filter(|t| t % 7 == 0)
            .map(|t| t as u32)
            .collect();
        assert_eq!(
            delivered.iter().map(|e| e.event).collect::<Vec<_>>(),
            expected,
            "all events, once, in order"
        );
        assert!(client.duplicates() > 0, "the redundant copies were dropped");
        assert!(
            carried / sent_packets < 8,
            "the repetition stays small: {} events per packet",
            carried / sent_packets
        );
    }

    #[test]
    fn a_hostile_server_cannot_overflow_the_receiver() {
        for &edge in &[0u64, 1, u64::MAX - 2, u64::MAX - 1, u64::MAX, 1 << 63] {
            let mut rx = EventReceiver::<u32>::new(EventCursor::new());
            for &oldest in &[edge, u64::MAX, 0, edge] {
                let packet = EventPacket {
                    oldest_seq: oldest,
                    events: [edge, u64::MAX, u64::MAX - 1, oldest]
                        .iter()
                        .map(|&seq| EventEntry {
                            seq,
                            tick: u64::MAX,
                            event: 1,
                        })
                        .collect(),
                };
                let _ = rx.receive(&packet);
                let _ = rx.ack_seq();
            }
            assert!(rx.pending.len() <= MAX_PENDING as usize);
        }
    }

    /// T08-094: one round of packets for a client, as the transport sends them, 16 ms after the one before.
    fn round(log: &EventLog<u32>, cursor: &mut EventCursor) -> Vec<EventPacket<u32>> {
        let repeat = Repeat {
            copies: 2,
            pause_us: 100_000,
        };
        cursor.next_round(cursor.now_us + 16_000, repeat);
        let mut out = Vec::new();
        loop {
            let packet = log.due_packet(cursor);
            if packet.events.is_empty() {
                return out;
            }
            for e in &packet.events {
                cursor.note_sent(e.seq);
            }
            out.push(packet);
        }
    }

    /// T08-141: an event goes out twice in a row, then only when its acknowledgement is overdue; and it is repeated however
    /// many wait before it.
    #[test]
    fn an_event_is_repeated_once_at_once_and_then_when_its_answer_is_overdue() {
        let mut log = EventLog::new(config());
        let mut cursor = EventCursor::new();
        log.emit(0, 1);
        let sent: Vec<usize> = (0..20).map(|_| round(&log, &mut cursor).len()).collect();
        assert_eq!(
            sent,
            [1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0]
        );
        cursor.ack(1);
        for i in 0..60 {
            log.emit(0, i);
        }
        let numbers = |packets: Vec<EventPacket<u32>>| -> Vec<u64> {
            packets.iter().flat_map(seqs).collect()
        };
        assert!(numbers(round(&log, &mut cursor)).into_iter().eq(2..=61));
        log.emit(0, 99);
        assert!(
            numbers(round(&log, &mut cursor)).into_iter().eq(2..=62),
            "all of them again, and the new one"
        );
        assert_eq!(numbers(round(&log, &mut cursor)), [62]);
        cursor.ack(30);
        assert!(round(&log, &mut cursor).is_empty());
    }

    #[test]
    fn new_events_go_out_at_once_and_a_silent_client_gets_no_flood() {
        let mut log = EventLog::new(EventConfig {
            max_events_per_packet: 4,
            ..EventConfig::default()
        });
        let mut cursor = EventCursor::new();
        let mut client = EventReceiver::new(EventCursor::new());
        for i in 1..=10 {
            log.emit(0, i);
        }
        assert_eq!(round(&log, &mut cursor).len(), 3, "all ten at once");
        for _ in 0..30 {
            round(&log, &mut cursor);
        }
        // Nothing of it is confirmed: the oldest packet alone is repeated, for ever.
        let sent: Vec<_> = (0..200).flat_map(|_| round(&log, &mut cursor)).collect();
        assert!((40..60).contains(&sent.len()), "{}", sent.len());
        assert!(sent.iter().all(|p| seqs(p) == [1, 2, 3, 4]));
        log.emit(0, 11);
        // The link is back: what was lost follows the first answer.
        let back = (0..8).find_map(|_| round(&log, &mut cursor).pop()).unwrap();
        let got = client.receive(&back);
        assert_eq!(got.len(), 4);
        cursor.ack(client.ack_seq());
        let mut rest = Vec::new();
        for packet in round(&log, &mut cursor) {
            rest.extend(client.receive(&packet).into_iter().map(|e| e.event));
        }
        assert_eq!(rest, [5, 6, 7, 8, 9, 10, 11]);
        cursor.ack(client.ack_seq());
        assert!(round(&log, &mut cursor).is_empty());
    }
}
