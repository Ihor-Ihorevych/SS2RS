//! The two objects the app uses for co-op: [`HostEndpoint`] and [`ClientEndpoint`].
//!
//! They run `ss2_net::session` (handshake, timeouts, leave) and the co-op [`wire`] messages over
//! any [`Transport`]. The game's data stays opaque bytes. Slot 0 is the host's own player and is
//! never a remote peer; clients get slots 1 and up.
//!
//! Time is an argument (`now_us`, one monotonic clock per endpoint); nothing here reads a clock.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::IpAddr;

use ss2_net::events::{
    EventConfig, EventCursor, EventEntry, EventLog, EventPacket, EventReceiver, Repeat,
};
use ss2_net::inputstream::{
    InputBuffer, InputConfig, InputFrame, InputPacket, InputSender, InputTake,
};
use ss2_net::netstats::LinkMeter;
use ss2_net::protocol::Handshake;
use ss2_net::reconnect::{
    Backoff, BackoffPolicy, Claim, Outcome, Retry, SeatKeeper, SeatPolicy, Token,
};
use ss2_net::session::{
    self, ClientConfig as SessionClientConfig, ClientEvent as SessionClientEvent, DisconnectReason,
    Message, Outgoing, PeerId, RefuseReason, ServerConfig, ServerEvent, SessionClient,
    SessionServer,
};
use ss2_net::snapshots::{DelayConfig, InterpolationDelay};
use ss2_net::timesync::{ClockSync, SyncConfig};

use crate::counted::Counted;
use crate::delta::{apply_delta, apply_moved, encode_delta, encode_moved};
use crate::whole::{FIRST_FRAGMENTS, Step, Whole};
use crate::wire::{
    self, CAN_MOVED, CAN_TOGETHER, FIRST_WIRE_TAG, FRAGMENT_PAYLOAD, MAX_EVENT_BYTES,
    MAX_FRAGMENTS, MAX_INPUT_BYTES, NO_BASELINE, Wire, WireEvent,
};
use crate::{MAX_DATAGRAM, Transport};

/// The pause before a newcomer who has not answered is sent the first event again; each next one is twice as long.
const FIRST_PAUSE_US: u64 = 50_000;
/// How far behind the host's tick an input may arrive and still be handed out in order.
const MAX_CATCH_UP_TICKS: u32 = 120;
/// A client that plays sends something in every frame: one from whom nothing came for this long stands still.
const QUIET_US: u64 = 100_000;
/// A line that loses this many of a thousand packets is one that loses packets.
const LOSSY_PERMILLE: u32 = 10;
/// What a confirmation may take beyond one and a half round trips before it is overdue: the frames of the two machines.
const REPEAT_SLACK_US: u64 = 30_000;
/// How many snapshots in a row may be made against one that is not confirmed yet.
const MAX_ON_UNCONFIRMED: u8 = 2;
/// The most datagrams of events one client gets in one flush.
const MAX_EVENT_PACKETS: usize = 6;
/// Snapshots being reassembled at once; older partial ones are dropped.
const MAX_PARTIAL_SNAPSHOTS: usize = 4;
/// How many sent snapshots the host keeps per client as possible baselines, and how many rebuilt
/// ones the client keeps.
const SNAPSHOT_HISTORY: usize = 64;
/// A plain delta of this many bytes or fewer goes out as it is (T08-168): what moved is looked for only in a bigger one.
const SMALL_DELTA: usize = 300;
/// The most datagrams one `poll` reads; a flood waits for the next call, so a poll always ends.
const MAX_DATAGRAMS_PER_POLL: usize = 4096;
/// The most bytes of rebuilt snapshots a client keeps as baselines (a hostile host could otherwise
/// make 64 of them 1 MB each).
const MAX_BASELINE_BYTES: usize = 16 * 1024 * 1024;
/// The least time between two answers that name the host's mods (T13-006b), microseconds.
const MODS_GAP_US: u64 = 100_000;
/// Addresses of refused hellos whose ids the transport keeps (so a password lockout still holds for them).
/// The oldest is forgotten beyond this, so strangers cannot fill the transport's address table.
const MAX_REFUSED_TRACKED: usize = 256;
/// The same for those who were thrown out.
const MAX_KICKED_TRACKED: usize = 256;
/// The most rounds of one snapshot tick a client takes: a fragment claiming a tick at or above this is nonsense
/// (over a year of play at 60 Hz) and would make every later snapshot look old.
const MAX_SNAPSHOT_TICK: u32 = 1 << 31;
/// How many ticks a snapshot may be ahead of where the first snapshot of the connection and the time since then put
/// the host, for the same reason: a broken tick stops the stream for seconds at most, not for good. Measured from the
/// first one, so that broken ticks cannot push each other further.
const SNAPSHOT_TICK_SLACK: u64 = 600;
/// With no snapshot completed for this long, the next fragment is taken whatever tick it says: a broken number that
/// got through (a first one after a connect has nothing to be measured against) stops the stream only this long.
const SNAPSHOT_STALE_US: u64 = 5_000_000;
/// An input tick this far before the last one sent starts the stream of inputs over (see `send_input`): the host takes
/// none further ahead of its own tick than this (`InputConfig::max_ahead_ticks`), so those sent are lost anyway.
const INPUT_RESTART_TICKS: u32 = 30;
/// How far ahead of the host's tick the first input of a client may be; a client that starts further
/// off is ignored until it sends a sane tick (its stream would never be stepped).
const MAX_FIRST_INPUT_AHEAD: u32 = 600;
/// With no acknowledgement progress for this long the host stops trusting its baseline and sends full snapshots.
const STALL_US: u64 = 2_000_000;
/// With no usable baseline the same whole snapshot is sent again after this long, or after the time its confirmation needs to
/// come back when that is longer (the client merges the fragments it lacks), up to `MAX_FULL_RESENDS` times.
const FULL_RESEND_US: u64 = 80_000;
const MAX_FULL_RESENDS: u8 = 4;
/// The same for one that goes out in parts ([`Whole`]): what the client has of it is worth more than a newer one.
const MAX_WHOLE_RESENDS: u8 = 8;
/// The host confirms inputs in every snapshot. When none went out for this long it does so by itself, this often.
const INPUT_ACK_US: u64 = 100_000;
/// A client says what it has got, and its inputs again, at most this often, however many frames its screen shows in a second
/// (a little less than a tick, so that a client of 60 frames a second does so in every one).
const SAY_GAP_US: u64 = 14_000;
/// The confirmation of events is sent this often after some have come, and then only now and then.
const EVENT_ACKS: u8 = 3;
const EVENT_ACK_US: u64 = 250_000;
/// After those resends a fresh whole snapshot waits this long.
const FULL_CYCLE_US: u64 = 1_000_000;
/// A client that plays sends its input in every tick. Of one that was not heard for this long the link is gone (T08-135): until
/// something of it arrives it is sent one whole snapshot in `FULL_CYCLE_US` and what it owes an answer to every
/// `UNHEARD_PAUSE_US`, not many times what it gets while it answers.
const UNHEARD_US: u64 = 1_000_000;
const UNHEARD_PAUSE_US: u64 = 250_000;
/// How long one reconnect attempt waits for the host before the next backoff step.
const RECONNECT_ATTEMPT_US: u64 = 3_000_000;
/// The host answers a stranger's datagram with "unknown peer" at most this often per address.
const UNKNOWN_REPLY_EVERY_US: u64 = 250_000;
/// Addresses the host tracks for that rate limit; beyond this strangers get no reply.
const MAX_UNKNOWN_TRACKED: usize = 64;
/// A tracked stranger is forgotten after this long.
const UNKNOWN_TRACK_US: u64 = 2_000_000;
/// The connection of a client that was thrown out is remembered this long: its datagrams are answered with the goodbye
/// again (the one that was sent may be lost), not with the invitation to rejoin a stranger gets.
const KICK_TRACK_US: u64 = 60_000_000;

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
    /// Which mods these are, in the app's own bytes: told to a guest who is refused because his differ (T13-006b). Empty, or
    /// more than [`wire::MAX_MODS_BYTES`]: nothing is told.
    pub mods: Vec<u8>,
    /// A client silent for longer than this (microseconds) is dropped.
    pub idle_timeout_us: u64,
    /// How long the seat of a client that went silent is held for it to come back with its token
    /// (microseconds); [`HostEvent::Left`] is reported when the hold ends. 0 frees the seat at once.
    pub seat_hold_us: u64,
    /// The number of the first event. A client that acknowledges an event shows by its number that it receives what is sent
    /// to its address (T08-130), so nobody else should know it: [`HostConfig::new`] takes a random one below 2^31.
    pub first_event: u64,
}

impl HostConfig {
    /// Four players, no password, 60 Hz, a 10 s idle timeout, seats held 60 s, events counted from a random number.
    pub fn new(handshake: Handshake) -> Self {
        Self {
            handshake,
            max_players: 4,
            password: None,
            tick_hz: 60,
            mod_hash: 0,
            mods: Vec::new(),
            idle_timeout_us: 10_000_000,
            seat_hold_us: 60_000_000,
            first_event: 1 + (RandomState::new().build_hasher().finish() >> 33),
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
    /// A client that had gone silent came back with its token and has its seat again. The app should
    /// resend whatever state the client missed (its next snapshot is a full one).
    Rejoined {
        /// The seat.
        slot: u8,
    },
    /// A client left, was kicked, or stayed away past the seat hold.
    Left {
        /// The seat that is free again.
        slot: u8,
    },
    /// The client in `slot` says its game is built for the level start `stamp` and can take a snapshot (T08-013b,
    /// [`ClientEndpoint::set_ready`]). Reported each time it is heard (the client repeats it until its first
    /// snapshot arrives): the app acts on the first one and ignores the rest.
    Ready {
        /// The seat.
        slot: u8,
        /// The client's number of the level start.
        stamp: u32,
    },
    /// The client in `slot` said something (T10-014b, [`ClientEndpoint::say`]); each once, in order.
    Said {
        /// The seat.
        slot: u8,
        /// The app's bytes.
        bytes: Vec<u8>,
    },
    /// The input of `slot` for `tick`, handed out once, in tick order. A late or missing input is not reported here
    /// ([`HostEvent::LateInput`] tells of a late one).
    Input {
        /// The seat.
        slot: u8,
        /// The tick it is for.
        tick: u32,
        /// The game's bytes.
        bytes: Vec<u8>,
    },
    /// T08-147: an input of `slot` for `tick` that came after that tick was handed out, and was not handed out before: its
    /// packet was late. Once for each tick, never for a copy of one that was handed out, and only for the last
    /// [`InputConfig::late_input_ticks`] ticks. The app does what the input asked for once (a key press, a shot) and nothing
    /// else: the tick it moved in is gone.
    LateInput {
        /// The seat.
        slot: u8,
        /// The tick it was for.
        tick: u32,
        /// The game's bytes.
        bytes: Vec<u8>,
    },
}

/// What the host has sent and received, for an overlay and for tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostNetStats {
    /// Bytes sent in the last full second.
    pub bytes_out_per_sec: u64,
    /// Bytes received in the last full second.
    pub bytes_in_per_sec: u64,
    /// Bytes sent in all.
    pub bytes_out_total: u64,
    /// Bytes received in all.
    pub bytes_in_total: u64,
    /// Snapshots sent whole.
    pub full_snapshots: u64,
    /// Snapshots sent as deltas.
    pub delta_snapshots: u64,
    /// Those of them that say which pieces moved (T08-168).
    pub moved_snapshots: u64,
    /// What the snapshots sent would have cost whole, in bytes.
    pub snapshot_raw_bytes: u64,
    /// What they cost as sent (deltas or full), in bytes of payload.
    pub snapshot_payload_bytes: u64,
    /// Seats held for clients that went silent.
    pub held_seats: usize,
}

/// The snapshots sent to one client, and which of them it has confirmed.
struct SnapshotHistory {
    sent: VecDeque<(u32, Vec<u8>)>,
    acked: Option<u32>,
    /// T08-141: the last snapshot made against a confirmed one, and how many were made against it since.
    sure: Option<(u32, u8)>,
    /// The ticks of the snapshots the client confirmed lately, oldest first.
    acked_recent: VecDeque<u32>,
    last_full_us: Option<u64>,
    pending_full: Option<u32>,
    resends: u8,
    last_progress_us: u64,
    /// A big whole snapshot that goes out as fast as the line takes it (T08-188).
    whole: Option<Whole>,
    /// When inputs were last confirmed, in a snapshot or alone.
    input_ack_us: Option<u64>,
}

impl SnapshotHistory {
    fn new(now_us: u64) -> Self {
        Self {
            sent: VecDeque::new(),
            acked: None,
            sure: None,
            acked_recent: VecDeque::new(),
            last_full_us: None,
            pending_full: None,
            resends: 0,
            last_progress_us: now_us,
            whole: None,
            input_ack_us: None,
        }
    }
}

/// Whether a client lives where it says (T08-130). Anybody can send a hello under somebody else's address: until the client
/// confirms an event, whose number only its receiver can know, it is sent the first one alone, ever more seldom while nothing
/// is heard of it, and no snapshot. (A game announces its level to everyone who joins, so there always is an event.)
#[derive(Clone, Copy)]
struct Answer {
    /// It has confirmed an event since it (last) said hello.
    given: bool,
    /// It did once: the seat of a client that never answered is not held for it.
    ever: bool,
    /// When the first event was sent last, and how long to wait before it goes out again.
    sent_us: Option<u64>,
    pause_us: u64,
    /// How long after the event was sent last its confirmation came: at least a part of the round trip, before any snapshot tells
    /// it. Too short for somebody far away, who may get the first snapshot several times for it. Counted from the first time it
    /// was sent, the time would be too long on a line that loses packets, and the first snapshot there would come seconds late
    /// (`an_honest_newcomer_is_let_in_over_a_bad_line`).
    took_us: Option<u64>,
    /// When it was sent first, and how long after that its confirmation came: the round trip and, on a bad line, more.
    first_us: Option<u64>,
    at_most_us: Option<u64>,
}

impl Answer {
    fn awaited() -> Self {
        Self {
            given: false,
            ever: false,
            sent_us: None,
            pause_us: FIRST_PAUSE_US,
            took_us: None,
            first_us: None,
            at_most_us: None,
        }
    }

    /// Something came from its address: it may only now have learned that it is in, and be waiting for the event.
    fn heard(&mut self) {
        self.pause_us = FIRST_PAUSE_US;
    }

    fn give(&mut self, now_us: u64) {
        if !self.given {
            self.took_us = self.sent_us.map(|at| now_us.saturating_sub(at));
            self.at_most_us = self.first_us.map(|at| now_us.saturating_sub(at));
        }
        self.given = true;
        self.ever = true;
    }

    /// Whether the first event is to be sent (again) now.
    fn is_due(&mut self, now_us: u64) -> bool {
        let due = self
            .sent_us
            .is_none_or(|at| now_us.saturating_sub(at) >= self.pause_us);
        if due {
            if self.sent_us.is_some() {
                self.pause_us = self.pause_us.saturating_mul(2);
            }
            self.sent_us = Some(now_us);
            self.first_us.get_or_insert(now_us);
        }
        due
    }
}

/// T08-171: when one side told its word ([`Wire::Word`]) last. A new word goes out at once and for a second ten times in it,
/// for a datagram may be lost; one that stands, every second.
#[derive(Clone, Copy, Debug, Default)]
struct Told {
    word: Option<u32>,
    new_us: u64,
    sent_us: u64,
}

impl Told {
    fn is_due(&mut self, word: u32, now_us: u64) -> bool {
        const FRESH_US: u64 = 1_000_000;
        const OFTEN_US: u64 = 100_000;
        if self.word != Some(word) {
            self.word = Some(word);
            self.new_us = now_us;
        } else {
            let fresh = now_us.saturating_sub(self.new_us) < FRESH_US;
            let pause = if fresh { OFTEN_US } else { FRESH_US };
            if now_us.saturating_sub(self.sent_us) < pause {
                return false;
            }
        }
        self.sent_us = now_us;
        true
    }
}

struct HostClient {
    slot: u8,
    answer: Answer,
    cursor: EventCursor,
    inputs: Option<InputBuffer<Vec<u8>>>,
    next_tick: u32,
    snaps: SnapshotHistory,
    /// T08-062: round trip and loss as the host sees them.
    quality: crate::link_quality::LinkQuality,
    pace: crate::pace::Pace,
    /// T10-014b: the number of the last thing the client said.
    said: u32,
    /// T08-168: what the client understands ([`Wire::Can`]); 0 until it says so.
    can: u32,
    /// T08-171: the client's word; `None` of one that knows no words. And what it was told of ours.
    word: Option<u32>,
    told: Told,
    /// T08-114: when a hello of a client that was in the game already was last taken for a return.
    back_us: u64,
    /// T08-135: when something of it last arrived, and when the events were last repeated to it after that.
    heard_us: u64,
    repeated_us: u64,
}

impl HostClient {
    /// Whether nothing came from this client for so long that its link must be gone.
    fn is_unheard(&self, now_us: u64) -> bool {
        now_us.saturating_sub(self.heard_us) >= UNHEARD_US
    }

    /// Whether this client's line loses packets, or nobody knows yet.
    fn is_lossy(&self) -> bool {
        self.quality
            .loss_permille()
            .is_none_or(|loss| loss >= LOSSY_PERMILLE)
    }

    /// T08-141: how the events are repeated on this client's line: a third time at once when it loses packets, and after that
    /// when the confirmation is overdue. What is lost on a full line did not fit, and repeats fill it more (T08-142): there each
    /// goes out once until it is overdue.
    fn repeat(&self) -> Repeat {
        let usual = self.usual_repeat();
        let whole = self.snaps.whole.as_ref();
        whole.map_or(usual, |whole| whole.repeat(usual))
    }

    fn usual_repeat(&self) -> Repeat {
        if let Some(late_us) = self.pace.late_us() {
            return Repeat {
                copies: 1,
                pause_us: late_us * 3 / 2 + REPEAT_SLACK_US,
            };
        }
        let unknown = Repeat::default();
        Repeat {
            copies: if self.is_lossy() { unknown.copies } else { 2 },
            pause_us: self
                .quality
                .rtt_us()
                .map_or(unknown.pause_us, |rtt| rtt * 3 / 2 + REPEAT_SLACK_US),
        }
    }

    /// Whether nothing came from this client for some frames: his machine stands still, which says nothing of the line (over a
    /// full one his inputs still come).
    fn is_quiet(&self, now_us: u64) -> bool {
        now_us.saturating_sub(self.heard_us) >= QUIET_US
    }

    /// T08-142: whether the line takes another snapshot now. One that has confirmed nothing for long is sent whole ones, which
    /// have times of their own.
    fn has_room(&self, now_us: u64) -> bool {
        let s = &self.snaps;
        s.acked.is_none()
            || now_us.saturating_sub(s.last_progress_us) >= STALL_US
            || self.is_quiet(now_us)
            || self.pace.is_open(now_us)
    }

    /// Whether an event waits for its confirmation (`latest`: the last event's number) and this client has confirmed none.
    fn owes_answer(&self, latest: u64) -> bool {
        !self.answer.given && self.cursor.acked() < latest
    }
}

/// A client may be told of as back this often: a hello may also be an old one that was long on its way.
const BACK_AGAIN_US: u64 = 1_000_000;

fn token_of(bytes: &[u8]) -> Option<Token> {
    Token::try_from(bytes).ok()
}

/// How many wrong passwords from one address, whatever its ports, are looked at in [`GUESS_WINDOW_US`] (T08-184, chosen: more than a
/// household mistypes, and far too few to guess a word by trying).
const MAX_GUESSES: u32 = 10;
const GUESS_WINDOW_US: u64 = 60_000_000;
/// The most addresses that are remembered for it.
const MAX_GUESSERS: usize = 1024;

/// The wrong passwords by address (T08-184). The session counts them by [`PeerId`], which is an address and a port: who tries each
/// word from a new port was never stopped.
#[derive(Default)]
struct Guesses {
    /// How many, and since when.
    by: BTreeMap<IpAddr, (u32, u64)>,
    /// Those the app has not taken yet.
    fresh: u32,
}

impl Guesses {
    /// What one household is known by: the address, of a v6 one its network.
    fn home(addr: IpAddr) -> IpAddr {
        match addr {
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => v4.into(),
                None => (v6.to_bits() & (u128::MAX << 64)).to_be_bytes().into(),
            },
            v4 => v4,
        }
    }

    fn note(&mut self, from: Option<IpAddr>, now_us: u64) {
        self.fresh = self.fresh.saturating_add(1);
        let Some(home) = from.map(Self::home) else {
            return;
        };
        (self.by).retain(|_, (_, since)| now_us.saturating_sub(*since) < GUESS_WINDOW_US);
        if self.by.len() >= MAX_GUESSERS
            && !self.by.contains_key(&home)
            && let Some(oldest) = self.by.iter().min_by_key(|(_, g)| g.1).map(|(a, _)| *a)
        {
            self.by.remove(&oldest);
        }
        self.by.entry(home).or_insert((0, now_us)).0 += 1;
    }

    /// For how many milliseconds more nobody from there is let try.
    fn wait_ms(&self, from: Option<IpAddr>, now_us: u64) -> Option<u32> {
        let (count, since) = self.by.get(&Self::home(from?))?;
        let left = (since + GUESS_WINDOW_US).checked_sub(now_us)?;
        (*count >= MAX_GUESSES && left > 0)
            .then(|| u32::try_from(left.div_ceil(1000)).unwrap_or(u32::MAX))
    }
}

/// A client that was thrown out.
struct Kicked {
    goodbye: Message,
    /// When it was thrown out, and when it was last told.
    at_us: u64,
    told_us: u64,
}

/// The host side: sessions, inputs in, snapshots and reliable events out.
pub struct HostEndpoint<T: Transport> {
    transport: Counted<T>,
    server: SessionServer,
    clients: BTreeMap<PeerId, HostClient>,
    /// Clients that went silent, by slot, kept while their seat is held.
    held_clients: BTreeMap<u8, HostClient>,
    seats: SeatKeeper,
    /// The slot a hello being handled is resuming, and the token it carried.
    resume: Option<(PeerId, u8)>,
    hello_token: Option<(PeerId, Token)>,
    /// Strangers that were told "unknown peer", with the time of the last reply.
    strangers: BTreeMap<PeerId, u64>,
    /// Clients that were thrown out ([`KICK_TRACK_US`]).
    kicked: BTreeMap<PeerId, Kicked>,
    /// Peers whose hello was refused, oldest first ([`MAX_REFUSED_TRACKED`]).
    refused: VecDeque<PeerId>,
    /// Addresses refused because their mods differ from ours, not yet taken by [`HostEndpoint::take_mod_refusals`] (T13-041).
    mod_refusals: u32,
    guesses: Guesses,
    /// Which mods the host plays with ([`HostConfig::mods`]), and when a refused guest was last told.
    mods: Vec<u8>,
    mods_told_us: Option<u64>,
    log: EventLog<Vec<u8>>,
    tick: u32,
    pending: Vec<HostEvent>,
    stats: HostNetStats,
    /// T08-171: the app's word to the clients.
    word: u32,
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
        let policy = SeatPolicy {
            grace_us: cfg.seat_hold_us,
            max_held: if cfg.seat_hold_us == 0 {
                0
            } else {
                usize::from(sc.max_players)
            },
            ..SeatPolicy::default()
        };
        Self {
            transport: Counted::new(transport),
            server: SessionServer::new(sc),
            clients: BTreeMap::new(),
            held_clients: BTreeMap::new(),
            seats: SeatKeeper::new(policy),
            resume: None,
            hello_token: None,
            strangers: BTreeMap::new(),
            kicked: BTreeMap::new(),
            refused: VecDeque::new(),
            mod_refusals: 0,
            guesses: Guesses::default(),
            mods: cfg.mods,
            mods_told_us: None,
            log: EventLog::starting_at(EventConfig::default(), cfg.first_event),
            tick: 0,
            pending: Vec::new(),
            stats: HostNetStats::default(),
            word: 0,
        }
    }

    /// The transport (for its local address and the like).
    pub fn transport(&self) -> &T {
        &self.transport.inner
    }

    /// Traffic and snapshot counters.
    pub fn stats(&self) -> HostNetStats {
        let now = self.transport.now_us;
        HostNetStats {
            bytes_out_per_sec: self.transport.out.per_sec(now),
            bytes_in_per_sec: self.transport.inn.per_sec(now),
            bytes_out_total: self.transport.out.total(),
            bytes_in_total: self.transport.inn.total(),
            held_seats: self.seats.held_count(),
            ..self.stats
        }
    }

    /// Tells the endpoint the next tick the host will simulate. [`poll`](Self::poll) hands out
    /// inputs up to this tick. [`send_snapshot`](Self::send_snapshot) raises it to `tick + 1` if it is lower.
    pub fn set_tick(&mut self, next_tick: u32) {
        self.tick = next_tick;
    }

    /// Forgets what every client has confirmed (T08-049): the next snapshot of each is a whole one, never a delta against a
    /// baseline of the world that was before a level change.
    pub fn reset_snapshot_baselines(&mut self) {
        let now = self.transport.now_us;
        for c in self
            .clients
            .values_mut()
            .chain(self.held_clients.values_mut())
        {
            c.snaps = SnapshotHistory::new(now);
        }
    }

    /// Forgets what the client in `slot` confirmed (T08-013b): its next snapshot is a whole one. Used when its game
    /// became ready for the level.
    pub fn reset_snapshot_baseline(&mut self, slot: u8) {
        let now = self.transport.now_us;
        for c in self
            .clients
            .values_mut()
            .chain(self.held_clients.values_mut())
            .filter(|c| c.slot == slot)
        {
            c.snaps = SnapshotHistory::new(now);
        }
    }

    /// How many clients are connected.
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// The length of every table the host keeps about clients and strangers, by name, for a measurement of what only grows
    /// (T03-108, T08-029b): connected clients, held seats, strangers told "unknown", clients thrown out, refused peers, events in
    /// the log, the seat keeper's and the session's tables, the addresses the transport keeps, and what each connected client
    /// keeps of the snapshots it was sent.
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        let mut sizes = self.server.sizes();
        sizes.extend([
            ("clients", self.clients.len()),
            ("held clients", self.held_clients.len()),
            ("strangers", self.strangers.len()),
            ("kicked", self.kicked.len()),
            ("refused", self.refused.len()),
            ("password guessers", self.guesses.by.len()),
            ("event log", self.log.len()),
            ("pending events", self.pending.len()),
            ("seats seated", self.seats.active_count()),
            ("seats held", self.seats.held_count()),
            ("transport peers", self.transport.tracked_peers()),
            (
                "snapshots kept",
                self.clients.values().map(|c| c.snaps.sent.len()).sum(),
            ),
        ]);
        sizes
    }

    /// T08-062: the round trip and the loss of the link to the client in `slot`, as the host sees them (an estimate from
    /// the snapshot confirmations). `None` for a slot with no connected client.
    pub fn link_quality(&self, slot: u8) -> Option<&crate::link_quality::LinkQuality> {
        self.clients
            .values()
            .find(|c| c.slot == slot)
            .map(|c| &c.quality)
    }

    /// The newest snapshot tick the client in `slot` has confirmed (T08-056), `None` before the first.
    pub fn acked_snapshot_tick(&self, slot: u8) -> Option<u32> {
        self.clients.values().find(|c| c.slot == slot)?.snaps.acked
    }

    /// The ticks of the snapshots `slot` confirmed among the last 64 sent, oldest
    /// first (a snapshot that was lost is not among them even when a later one is). The game uses it to
    /// know exactly which of its entity records the client has.
    pub fn acked_snapshot_ticks(&self, slot: u8) -> Vec<u32> {
        self.clients
            .values()
            .find(|c| c.slot == slot)
            .map(|c| c.snaps.acked_recent.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The tick up to which the host has every input of `slot`, for `send_snapshot`.
    pub fn input_ack(&self, slot: u8) -> Option<u32> {
        let c = self.clients.values().find(|c| c.slot == slot)?;
        c.inputs
            .as_ref()?
            .ack_tick()
            .map(|t| u32::try_from(t).unwrap_or(u32::MAX))
    }

    /// The connected clients and the last word of each (T08-171); `None` for one whose version knows no words.
    pub fn words(&self) -> impl Iterator<Item = (u8, Option<u32>)> + '_ {
        self.clients.values().map(|c| (c.slot, c.word))
    }

    /// The host's word, told to every client that knows words, from now on (T08-171).
    pub fn set_word(&mut self, word: u32) {
        self.word = word;
    }

    /// How many addresses were refused since the last call because their mods are not the ones this host plays with (T13-041):
    /// each address once, however often its hello comes again. The app says it in its log so that whoever runs a server learns
    /// why a guest does not get in.
    pub fn take_mod_refusals(&mut self) -> u32 {
        std::mem::take(&mut self.mod_refusals)
    }

    /// How many wrong passwords were tried since the last call (T08-184), for the app's log.
    pub fn take_wrong_passwords(&mut self) -> u32 {
        std::mem::take(&mut self.guesses.fresh)
    }

    fn send_outgoing(&mut self, out: Vec<Outgoing>) {
        for o in out {
            send_session(&mut self.transport, o.to, &o.message);
        }
    }

    fn sync_reserved(&mut self) {
        let held: Vec<u8> = self
            .seats
            .held_slots()
            .into_iter()
            .map(|s| s.saturating_sub(1))
            .collect();
        self.server.set_reserved_slots(&held);
    }

    fn drain_server_events(&mut self) {
        let now = self.transport.now_us;
        for ev in self.server.take_events() {
            match ev {
                ServerEvent::Joined { peer, slot, name } => {
                    let slot = slot + 1;
                    if self.resume == Some((peer, slot)) {
                        self.resume = None;
                        if let Some(mut c) = self.held_clients.remove(&slot) {
                            c.snaps = SnapshotHistory::new(now);
                            c.pace = Default::default();
                            c.heard_us = now;
                            c.answer = Answer {
                                ever: true,
                                ..Answer::awaited()
                            };
                            self.clients.insert(peer, c);
                            self.pending.push(HostEvent::Rejoined { slot });
                            self.sync_reserved();
                            continue;
                        }
                    }
                    // T08-114: a seat held for somebody of this name, who started his game again: the one he left
                    // goes, and he comes in anew.
                    if self.seats.release(slot) {
                        self.held_clients.remove(&slot);
                        self.pending.push(HostEvent::Left { slot });
                    }
                    if let Some((_, token)) = self.hello_token.filter(|(p, _)| *p == peer) {
                        // T08-205: with the token of a held seat under another name: nobody can come back to that one
                        // any more, and the game would keep its player for ever.
                        if let Some(gone) = self.seats.player_joined(slot, &name, token) {
                            self.held_clients.remove(&gone);
                            self.pending.push(HostEvent::Left { slot: gone });
                        }
                    }
                    self.sync_reserved();
                    self.clients.insert(
                        peer,
                        HostClient {
                            slot,
                            answer: Answer::awaited(),
                            cursor: self.log.join_cursor(),
                            inputs: None,
                            next_tick: 0,
                            snaps: SnapshotHistory::new(now),
                            quality: Default::default(),
                            pace: Default::default(),
                            said: 0,
                            can: 0,
                            word: None,
                            told: Told::default(),
                            back_us: now,
                            heard_us: now,
                            repeated_us: now,
                        },
                    );
                    self.pending.push(HostEvent::Joined { slot, name });
                }
                ServerEvent::Left {
                    peer, slot, reason, ..
                } => {
                    let slot = slot + 1;
                    let client = self.clients.remove(&peer);
                    if !self.kicked.contains_key(&peer) {
                        self.transport.forget(peer);
                    }
                    let acked = client
                        .as_ref()
                        .and_then(|c| c.snaps.acked)
                        .map_or(0, u64::from);
                    let held = self.seats.player_left(slot, reason, now, acked) == Outcome::Held;
                    let latest = self.log.latest_seq();
                    if held
                        && let Some(c) = client.filter(|c| c.answer.ever || !c.owes_answer(latest))
                    {
                        self.held_clients.insert(slot, c);
                        self.sync_reserved();
                    } else {
                        self.seats.release(slot);
                        self.pending.push(HostEvent::Left { slot });
                    }
                }
            }
        }
    }

    fn on_hello(&mut self, peer: PeerId, msg: Message, now_us: u64) {
        if let Message::Hello { token, name, .. } = &msg
            && !self.clients.contains_key(&peer)
            && let Some(token) = token_of(token)
        {
            // T08-136: he is in the game, and his address is another one now (a phone that went from Wi-Fi to mobile data, a
            // router that gave him another port): the token says that it is he, so there is nothing to wait for.
            let seat = self.seats.seat_of(&token, name);
            let old = self.clients.iter().find(|(_, c)| Some(c.slot) == seat);
            if let Some(old) = old.map(|(peer, _)| *peer) {
                self.server.give_up(old);
                self.drain_server_events();
            } else if self.server.give_up_silent(name, now_us) {
                // T08-115: his line or his game broke a moment ago: his seat is held from now on, not only after the timeout.
                self.drain_server_events();
            }
            self.hello_token = Some((peer, token));
            // The token is 128 random bits: nobody guesses it, while wrong tries (a new player's hello while a
            // seat is held, or a stranger's) would lock the seat's owner out for good.
            self.seats.reset_lockout();
            if let Claim::Resume { slot, .. } = self.seats.claim(&token, name, now_us) {
                self.server.prefer_slot(peer, slot.saturating_sub(1));
                self.resume = Some((peer, slot));
            } else if let Some(slot) = self.seats.held_for(name) {
                self.server.prefer_slot(peer, slot.saturating_sub(1));
            }
        }
        // T08-114: he had given us up, though we heard him all the while (a line that was dead one way only): what was
        // told him since is lost, as if he had been away.
        if let Message::Hello { .. } = &msg
            && let Some(c) = self.clients.get_mut(&peer)
            && c.snaps.acked.is_some()
            && now_us.saturating_sub(c.back_us) >= BACK_AGAIN_US
        {
            c.back_us = now_us;
            self.pending.push(HostEvent::Rejoined { slot: c.slot });
        }
        // T08-184: too many wrong passwords from there. Whoever has a seat here (his token said so above) is not a guesser.
        if matches!(msg, Message::Hello { .. })
            && !self.clients.contains_key(&peer)
            && self.resume.is_none()
            && let Some(retry_after_ms) =
                (self.guesses).wait_ms(self.transport.origin(peer), now_us)
        {
            let wait = Message::Refused(RefuseReason::RateLimited { retry_after_ms });
            send_session(&mut self.transport, peer, &wait);
            self.hello_token = None;
            self.server.forget_preferred(peer);
            self.note_refused(peer);
            return;
        }
        let out = self.server.handle(peer, msg, now_us);
        if (out.iter()).any(|o| matches!(o.message, Message::Refused(RefuseReason::BadPassword))) {
            self.guesses.note(self.transport.origin(peer), now_us);
        }
        // T13-041: a guest with other mods, counted once for its address (its hello comes again and again until it gives up).
        let other_mods = out.iter().any(|o| {
            o.to == peer && matches!(o.message, Message::Refused(RefuseReason::ModMismatch))
        });
        if other_mods && !self.refused.contains(&peer) {
            self.mod_refusals = self.mod_refusals.saturating_add(1);
        }
        // T13-006b: which ones he would need, ahead of the refusal, which ends his asking. The answer is longer than the
        // question, and the address it goes to may be made up: ten a second for all together, no more.
        if other_mods
            && (1..=wire::MAX_MODS_BYTES).contains(&self.mods.len())
            && (self.mods_told_us).is_none_or(|at| now_us.saturating_sub(at) >= MODS_GAP_US)
        {
            self.mods_told_us = Some(now_us);
            let bytes = self.mods.clone();
            send_wire(&mut self.transport, peer, &Wire::Mods { bytes });
        }
        self.send_outgoing(out);
        self.drain_server_events();
        // A claimed seat whose hello was then refused (wrong password and the like) is held again.
        if let Some((p, slot)) = self.resume.take()
            && p == peer
        {
            self.seats
                .player_left(slot, ss2_net::session::LeaveReason::TimedOut, now_us, 0);
            self.sync_reserved();
        }
        self.hello_token = None;
        if !self.clients.contains_key(&peer) {
            self.note_refused(peer);
        }
    }

    /// Remembers a peer that was not admitted; beyond the cap the oldest one's address is forgotten.
    fn note_refused(&mut self, peer: PeerId) {
        if self.refused.contains(&peer) {
            return;
        }
        self.refused.push_back(peer);
        while self.refused.len() > MAX_REFUSED_TRACKED {
            if let Some(old) = self.refused.pop_front()
                && !self.clients.contains_key(&old)
            {
                self.transport.forget(old);
            }
        }
    }

    /// A datagram from an address with no connection (a client the host forgot or whose seat is held,
    /// after a stall): tells it to rejoin, with a one-byte reply, at most every
    /// [`UNKNOWN_REPLY_EVERY_US`] per address, and never to a datagram that is not larger than the reply.
    fn tell_unknown(&mut self, peer: PeerId, len: usize, now_us: u64) {
        let reply = wire::encode(&Wire::Unknown);
        let tracked = self.strangers.get(&peer).copied();
        match tracked {
            Some(last) if now_us.saturating_sub(last) < UNKNOWN_REPLY_EVERY_US => {}
            None if self.strangers.len() >= MAX_UNKNOWN_TRACKED => self.transport.forget(peer),
            _ => {
                if len > reply.len() {
                    let _ = self.transport.send(peer, &reply);
                }
                self.strangers.insert(peer, now_us);
            }
        }
    }

    /// Whether `peer` was thrown out; it is told again, at most every [`UNKNOWN_REPLY_EVERY_US`].
    fn tell_kicked(&mut self, peer: PeerId, now_us: u64) -> bool {
        let Some(k) = self.kicked.get_mut(&peer) else {
            return false;
        };
        if now_us.saturating_sub(k.told_us) >= UNKNOWN_REPLY_EVERY_US {
            k.told_us = now_us;
            send_session(&mut self.transport, peer, &k.goodbye);
        }
        true
    }

    fn on_datagram(&mut self, peer: PeerId, bytes: &[u8], now_us: u64) {
        if self.tell_kicked(peer, now_us) {
            return;
        }
        let Some(&tag) = bytes.first() else { return };
        if tag < FIRST_WIRE_TAG {
            match session::decode(bytes) {
                Ok(msg) => {
                    if !self.clients.contains_key(&peer) && !matches!(msg, Message::Hello { .. }) {
                        if matches!(msg, Message::Keepalive(_)) {
                            self.tell_unknown(peer, bytes.len(), now_us);
                        } else if !self.refused.contains(&peer) {
                            self.transport.forget(peer);
                        }
                        return;
                    }
                    self.strangers.remove(&peer);
                    self.on_hello(peer, msg, now_us);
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
            match wire::decode_all(bytes).first() {
                Some(Wire::Unknown) | None => self.transport.forget(peer),
                Some(_) => self.tell_unknown(peer, bytes.len(), now_us),
            }
            return;
        }
        let msgs = wire::decode_all(bytes);
        if msgs.is_empty() {
            return;
        }
        self.server.heard_from(peer, now_us);
        if let Some(c) = self.clients.get_mut(&peer) {
            c.answer.heard();
            if c.is_quiet(now_us) {
                c.pace.forget_sent();
            }
            c.heard_us = now_us;
        }
        for msg in msgs {
            self.on_wire(peer, msg, now_us);
        }
    }

    /// One message of a client who has a seat.
    fn on_wire(&mut self, peer: PeerId, msg: Wire, now_us: u64) {
        match msg {
            Wire::Input { frames } => {
                let Some(c) = self.clients.get_mut(&peer) else {
                    return;
                };
                let Some(first) = frames.iter().map(|f| f.0).min() else {
                    return;
                };
                if c.inputs.is_none() && first > self.tick.saturating_add(MAX_FIRST_INPUT_AHEAD) {
                    return;
                }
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
                    // A number past the last event is broken, or a guess: it would end the client's events for good.
                    if seq > c.cursor.acked() && seq <= self.log.latest_seq() {
                        c.answer.give(now_us);
                        c.cursor.ack(seq);
                    }
                }
            }
            Wire::SnapshotAck { tick, recent } => {
                if let Some(c) = self.clients.get_mut(&peer) {
                    if tick <= self.tick {
                        c.quality.note_ack(tick, recent, now_us);
                        c.pace.note_ack(tick, now_us);
                    }
                    let s = &mut c.snaps;
                    if s.acked.is_none_or(|a| tick > a) && s.sent.iter().any(|(t, _)| *t == tick) {
                        s.acked = Some(tick);
                        s.acked_recent.push_back(tick);
                        while s.acked_recent.len() > SNAPSHOT_HISTORY {
                            s.acked_recent.pop_front();
                        }
                        s.pending_full = None;
                        s.whole = s.whole.take().filter(|w| w.tick > tick);
                        s.last_progress_us = now_us;
                        while s.sent.front().is_some_and(|(t, _)| *t < tick) {
                            s.sent.pop_front();
                        }
                    }
                }
            }
            Wire::Can { bits } => {
                if let Some(c) = self.clients.get_mut(&peer) {
                    c.can = bits;
                }
                // T08-143: he is told what he may use, as often as he says it (an answer may be lost). One who does not know the
                // bit knows no answer either.
                if bits & CAN_TOGETHER != 0 {
                    let bits = CAN_TOGETHER;
                    send_wire(&mut self.transport, peer, &Wire::Can { bits });
                }
            }
            Wire::Word { word } => {
                if let Some(c) = self.clients.get_mut(&peer) {
                    c.word = Some(word);
                }
            }
            Wire::Ready { stamp } => {
                if let Some(c) = self.clients.get(&peer) {
                    self.pending.push(HostEvent::Ready {
                        slot: c.slot,
                        stamp,
                    });
                }
            }
            Wire::Say { seq, bytes } => {
                if let Some(c) = self.clients.get_mut(&peer) {
                    if seq > c.said {
                        c.said = seq;
                        self.pending.push(HostEvent::Said {
                            slot: c.slot,
                            bytes,
                        });
                    }
                    send_wire(&mut self.transport, peer, &Wire::SayAck { seq });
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

    fn expire_strangers(&mut self, now_us: u64) {
        let transport = &mut self.transport;
        self.kicked.retain(|peer, k| {
            let keep = now_us.saturating_sub(k.at_us) < KICK_TRACK_US;
            if !keep {
                transport.forget(*peer);
            }
            keep
        });
        let old: Vec<PeerId> = self
            .strangers
            .iter()
            .filter(|&(_, &t)| now_us.saturating_sub(t) >= UNKNOWN_TRACK_US)
            .map(|(p, _)| *p)
            .collect();
        for p in old {
            self.strangers.remove(&p);
            if !self.clients.contains_key(&p) {
                self.transport.forget(p);
            }
        }
    }

    /// Receives everything that arrived, runs the session and its timeouts, and returns what happened.
    pub fn poll(&mut self, now_us: u64) -> Vec<HostEvent> {
        self.transport.advance(now_us);
        for _ in 0..MAX_DATAGRAMS_PER_POLL {
            let Some((peer, bytes)) = self.transport.recv() else {
                break;
            };
            self.on_datagram(peer, &bytes, now_us);
        }
        let out = self.server.tick(now_us, u64::from(self.tick));
        self.send_outgoing(out);
        self.drain_server_events();
        self.expire_strangers(now_us);
        let gone = self.seats.expire(now_us);
        if !gone.is_empty() {
            for slot in gone {
                self.held_clients.remove(&slot);
                self.pending.push(HostEvent::Left { slot });
            }
            self.sync_reserved();
        }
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
            for frame in buf.take_late() {
                events.push(HostEvent::LateInput {
                    slot: c.slot,
                    tick: u32::try_from(frame.tick).unwrap_or(u32::MAX),
                    bytes: frame.input,
                });
            }
        }
        events
    }

    /// The address the client in `slot` comes from, when the transport knows it (T08-177).
    pub fn origin(&self, slot: u8) -> Option<std::net::IpAddr> {
        let (peer, _) = self.clients.iter().find(|(_, c)| c.slot == slot)?;
        self.transport.origin(*peer)
    }

    /// Whether [`send_snapshot`](Self::send_snapshot) would send the client in `slot` anything now. A line that carries less than
    /// it is given gets fewer snapshots (T08-142, [`crate::pace`]): there is no need to make one that is not sent.
    #[must_use]
    pub fn takes_snapshot(&self, slot: u8) -> bool {
        let now = self.transport.now_us;
        self.clients
            .values()
            .find(|c| c.slot == slot)
            .is_none_or(|c| c.has_room(now))
    }

    /// Sends the snapshot of `tick` to the client in `slot`, split over datagrams. `acked_input_tick`
    /// (see [`input_ack`](Self::input_ack)) tells the client which of its inputs the host has.
    ///
    /// The blob is sent as a delta (XOR and zero-run coding, [`crate::delta`]) against the newest snapshot
    /// the client has confirmed, when that is smaller; otherwise whole. With no usable baseline (a new
    /// client, a lost one, no confirmation for 2 s) a whole snapshot goes out and is repeated (same tick, the client merges the
    /// fragments it lacks) up to 4 times 80 ms apart, a big one as its line takes it; the calls in between send nothing new. A client that was not heard for a
    /// second is sent one whole snapshot a second and no repeats (T08-135). A blob that would need more than 1024 fragments is dropped.
    /// Nothing is sent to a client that has not confirmed the first event sent to it yet (T08-130), nor to one whose line is full
    /// ([`takes_snapshot`](Self::takes_snapshot)).
    pub fn send_snapshot(&mut self, slot: u8, tick: u32, acked_input_tick: u32, bytes: &[u8]) {
        self.tick = self.tick.max(tick.saturating_add(1));
        let now = self.transport.now_us;
        let Some((&peer, c)) = self.clients.iter_mut().find(|(_, c)| c.slot == slot) else {
            return;
        };
        if c.owes_answer(self.log.latest_seq()) {
            return;
        }
        if !c.has_room(now) {
            return;
        }
        let unheard = c.is_unheard(now);
        let lossy = c.is_lossy();
        let can_moved = c.can & CAN_MOVED != 0;
        let round_trip = c.quality.rtt_us().or(c.answer.took_us);
        let s = &mut c.snaps;
        if s.whole.is_some() {
            // The last whole snapshot is still on its way; nothing newer is started until the client has it.
            return;
        }
        let resend_us = round_trip.map_or(FULL_RESEND_US, |rtt| {
            (rtt * 3 / 2 + REPEAT_SLACK_US).clamp(FULL_RESEND_US, FULL_CYCLE_US)
        });
        let stalled = unheard || now.saturating_sub(s.last_progress_us) >= STALL_US;
        let base = if stalled {
            None
        } else {
            s.acked.and_then(|a| s.sent.iter().find(|(t, _)| *t == a))
        };
        if base.is_none()
            && let (Some(ft), Some(last)) = (s.pending_full, s.last_full_us)
        {
            let since = now.saturating_sub(last);
            if s.resends < MAX_FULL_RESENDS && !unheard {
                if since >= resend_us
                    && let Some((_, old)) = s.sent.iter().find(|(t, _)| *t == ft)
                {
                    s.resends += 1;
                    s.last_full_us = Some(now);
                    let old = old.clone();
                    send_fragments(
                        &mut self.transport,
                        peer,
                        ft,
                        acked_input_tick,
                        Coded::WHOLE,
                        &old,
                    );
                } else if since >= resend_us {
                    s.pending_full = None;
                }
                return;
            }
            if since < FULL_CYCLE_US {
                return;
            }
        }
        let mut payload = None;
        let mut sure = None;
        // The smaller of the two codings, for a client that knows both.
        let code = |base: &[u8]| {
            let plain = encode_delta(base, bytes);
            if can_moved && plain.len() > SMALL_DELTA {
                let moved = encode_moved(base, bytes);
                if moved.len() < plain.len() {
                    return (moved, true);
                }
            }
            (plain, false)
        };
        if let Some((bt, bb)) = base {
            let (mut d, mut moved) = code(bb);
            let mut on = *bt;
            sure = Some((tick, 0));
            // On a long line the confirmed one is several snapshots old and much has changed since; for a client that takes
            // plain deltas only, all that comes after somebody new in the bytes has moved too. So one or two in a row are made
            // against a newer one that itself needs only what is confirmed, if that saves a datagram. When it is lost, so are
            // they: not on a line that loses packets.
            if !lossy
                && d.len() > FRAGMENT_PAYLOAD
                && let Some((near, used)) = s.sure
                && near > *bt
                && used < MAX_ON_UNCONFIRMED
                && let Some((_, nb)) = s.sent.iter().find(|(t, _)| *t == near)
            {
                let (e, e_moved) = code(nb);
                if e.len().div_ceil(FRAGMENT_PAYLOAD) < d.len().div_ceil(FRAGMENT_PAYLOAD) {
                    (d, moved, on) = (e, e_moved, near);
                    sure = Some((near, used + 1));
                }
            }
            if d.len() < bytes.len() {
                payload = Some((
                    d,
                    Coded {
                        baseline: on,
                        moved,
                    },
                ));
            }
        }
        s.sure = sure;
        let (payload, coded) = payload.unwrap_or_else(|| (bytes.to_vec(), Coded::WHOLE));
        if payload.len().div_ceil(FRAGMENT_PAYLOAD).max(1) > MAX_FRAGMENTS {
            return;
        }
        if coded == Coded::WHOLE {
            s.last_full_us = Some(now);
            s.pending_full = Some(tick);
            s.resends = 0;
            self.stats.full_snapshots += 1;
        } else {
            self.stats.delta_snapshots += 1;
            self.stats.moved_snapshots += u64::from(coded.moved);
        }
        self.stats.snapshot_raw_bytes += bytes.len() as u64;
        self.stats.snapshot_payload_bytes += payload.len() as u64;
        s.sent.push_back((tick, bytes.to_vec()));
        while s.sent.len() > SNAPSHOT_HISTORY {
            s.sent.pop_front();
        }
        c.quality.note_sent(tick, now);
        let count = payload.len().div_ceil(FRAGMENT_PAYLOAD);
        if coded == Coded::WHOLE && count > FIRST_FRAGMENTS {
            c.snaps.whole = Some(Whole::new(
                tick,
                acked_input_tick,
                payload,
                count,
                // Taken for shorter than it is, every confirmation would seem late.
                c.quality.rtt_us().or(c.answer.at_most_us),
                self.log.latest_seq(),
            ));
            pump_whole(&mut self.transport, peer, c, &mut self.log, self.tick, now);
        } else if coded == Coded::WHOLE {
            send_fragments(
                &mut self.transport,
                peer,
                tick,
                acked_input_tick,
                coded,
                &payload,
            );
        } else {
            c.snaps.input_ack_us = Some(now);
            // (A whole one goes out over a while and is repeated: how long its confirmation takes says nothing of the line.)
            c.pace.note_sent(tick, now);
            send_fragments(
                &mut self.transport,
                peer,
                tick,
                acked_input_tick,
                coded,
                &payload,
            );
        }
    }

    /// As [`send_snapshot`](Self::send_snapshot) but sends `bytes` exactly as given, for a blob the
    /// caller has already made a delta of against `baseline_tick` (no history is kept for it).
    pub fn send_snapshot_delta(
        &mut self,
        slot: u8,
        tick: u32,
        acked_input_tick: u32,
        baseline_tick: u32,
        bytes: &[u8],
    ) {
        self.tick = self.tick.max(tick.saturating_add(1));
        let now = self.transport.now_us;
        let Some((&peer, c)) = self.clients.iter_mut().find(|(_, c)| c.slot == slot) else {
            return;
        };
        if c.owes_answer(self.log.latest_seq()) {
            return;
        }
        if bytes.len().div_ceil(FRAGMENT_PAYLOAD).max(1) > MAX_FRAGMENTS {
            return;
        }
        c.quality.note_sent(tick, now);
        send_fragments(
            &mut self.transport,
            peer,
            tick,
            acked_input_tick,
            Coded {
                baseline: baseline_tick,
                moved: false,
            },
            bytes,
        );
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
        let now = self.transport.now_us;
        for o in &out {
            let kicked = Kicked {
                goodbye: o.message.clone(),
                at_us: now,
                told_us: now,
            };
            self.kicked.insert(o.to, kicked);
        }
        // T08-205: one who is kept out and comes again and again from new ports must not fill the table of addresses.
        while self.kicked.len() > MAX_KICKED_TRACKED
            && let Some(oldest) = (self.kicked.iter().min_by_key(|(_, k)| k.at_us)).map(|(p, _)| *p)
        {
            self.kicked.remove(&oldest);
            self.transport.forget(oldest);
        }
        self.send_outgoing(out);
        self.drain_server_events();
    }

    /// Sends what is queued: unacknowledged events and input acknowledgements.
    pub fn flush(&mut self, now_us: u64) {
        self.transport.advance(now_us);
        self.log.prune(u64::from(self.tick));
        for (peer, c) in &mut self.clients {
            self.log.prune_cursor(&mut c.cursor);
            if c.owes_answer(self.log.latest_seq()) {
                if c.answer.is_due(now_us) {
                    // Without an event when the log has forgotten them all: where it starts now is confirmed just the same.
                    let mut packet = self.log.packet(&c.cursor);
                    packet.events.truncate(1);
                    send_events(&mut self.transport, *peer, &mut c.cursor, packet);
                }
                continue;
            }
            if c.word.is_some() && c.told.is_due(self.word, now_us) {
                send_wire(&mut self.transport, *peer, &Wire::Word { word: self.word });
            }
            if !c.is_unheard(now_us) {
                pump_whole(
                    &mut self.transport,
                    *peer,
                    c,
                    &mut self.log,
                    self.tick,
                    now_us,
                );
            }
            if c.is_unheard(now_us) {
                if now_us.saturating_sub(c.repeated_us) < UNHEARD_PAUSE_US {
                    continue;
                }
                c.repeated_us = now_us;
            }
            // What the client was never sent, and what it should have confirmed by now. (Only a round in which something may be
            // sent counts for the cursor.)
            let repeat = c.repeat();
            c.cursor.next_round(now_us, repeat);
            for _ in 0..MAX_EVENT_PACKETS {
                let packet = self.log.due_packet(&c.cursor);
                if packet.events.is_empty() {
                    break;
                }
                send_events(&mut self.transport, *peer, &mut c.cursor, packet);
            }
            let told = c.snaps.input_ack_us;
            if told.is_none_or(|t| now_us.saturating_sub(t) >= INPUT_ACK_US)
                && let Some(ack) = c.inputs.as_ref().and_then(|b| b.ack_tick())
            {
                c.snaps.input_ack_us = Some(now_us);
                let tick = u32::try_from(ack).unwrap_or(u32::MAX);
                send_wire(&mut self.transport, *peer, &Wire::InputAck { tick });
            }
        }
        self.transport.advance(now_us);
    }

    /// Tells every client the host is stopping.
    pub fn shutdown(&mut self) {
        let out = self.server.shutdown();
        for _ in 0..GOODBYES {
            self.send_outgoing(out.clone());
        }
        self.drain_server_events();
    }
}

/// What a snapshot's bytes are.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Coded {
    /// The tick of the snapshot they are a delta against, or [`NO_BASELINE`].
    baseline: u32,
    /// Which of the two deltas ([`crate::delta`]).
    moved: bool,
}

impl Coded {
    const WHOLE: Self = Self {
        baseline: NO_BASELINE,
        moved: false,
    };
}

fn send_fragments<T: Transport>(
    t: &mut T,
    peer: PeerId,
    tick: u32,
    acked_input_tick: u32,
    coded: Coded,
    bytes: &[u8],
) {
    let count = bytes.len().div_ceil(FRAGMENT_PAYLOAD).max(1);
    send_fragment_range(t, peer, tick, acked_input_tick, coded, bytes, 0..count);
}

/// Sends the fragments `range` of `bytes` (of all `bytes.len() / FRAGMENT_PAYLOAD` rounded up).
fn send_fragment_range<T: Transport>(
    t: &mut T,
    peer: PeerId,
    tick: u32,
    acked_input_tick: u32,
    coded: Coded,
    bytes: &[u8],
    range: std::ops::Range<usize>,
) {
    let count = bytes.len().div_ceil(FRAGMENT_PAYLOAD).max(1);
    let count16 = u16::try_from(count).unwrap_or(u16::MAX);
    for i in range {
        let lo = i * FRAGMENT_PAYLOAD;
        let hi = (lo + FRAGMENT_PAYLOAD).min(bytes.len());
        send_wire(
            t,
            peer,
            &Wire::Snapshot {
                tick,
                acked_input_tick,
                baseline_tick: coded.baseline,
                index: u16::try_from(i).unwrap_or(u16::MAX),
                count: count16,
                moved: coded.moved,
                data: bytes[lo.min(hi)..hi].to_vec(),
            },
        );
    }
}

/// Sends what the line has room for of the big whole snapshot that is on its way to this client, and sees to it that an event
/// follows it ([`crate::whole`]).
fn pump_whole<T: Transport>(
    t: &mut T,
    peer: PeerId,
    c: &mut HostClient,
    log: &mut EventLog<Vec<u8>>,
    tick: u32,
    now_us: u64,
) {
    let s = &mut c.snaps;
    let Some(w) = &mut s.whole else { return };
    if let Some(event) = c.cursor.first_sent_again() {
        w.was_sent_again(event);
    }
    match w.step(c.cursor.acked(), MAX_WHOLE_RESENDS, now_us) {
        Step::Send(range, mark) => {
            send_fragment_range(
                t,
                peer,
                w.tick,
                w.acked_input_tick,
                Coded::WHOLE,
                &w.payload,
                range,
            );
            if mark {
                if !w.is_marked_by(log.latest_seq()) {
                    log.emit(u64::from(tick), Vec::new());
                }
                w.mark(log.latest_seq(), now_us);
            }
        }
        Step::Wait => {}
        Step::GiveUp => {
            // The next snapshot is a new whole one.
            s.whole = None;
            s.pending_full = None;
            return;
        }
    }
    // The client's events are sent next.
    w.note_events(log.latest_seq());
}

/// Sends one datagram of events: as many of `packet` as fit.
fn send_events<T: Transport>(
    t: &mut T,
    peer: PeerId,
    cursor: &mut EventCursor,
    packet: EventPacket<Vec<u8>>,
) {
    let mut events: Vec<WireEvent> = Vec::new();
    let mut size = 32;
    for e in packet.events {
        size += e.event.len() + 16;
        if size > MAX_DATAGRAM && !events.is_empty() {
            break;
        }
        cursor.note_sent(e.seq);
        events.push(WireEvent {
            seq: e.seq,
            tick: u32::try_from(e.tick).unwrap_or(u32::MAX),
            bytes: e.event,
        });
    }
    let wire = Wire::Events {
        oldest_seq: packet.oldest_seq,
        events,
    };
    send_wire(t, peer, &wire);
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
    /// The secret that lets this client take its seat back after a drop (16 bytes). Empty: the endpoint
    /// makes a random one.
    pub token: Vec<u8>,
    /// How the client retries after a lost connection (`None`: it does not, and reports
    /// [`ClientEvent::Disconnected`] at once).
    pub reconnect: Option<BackoffPolicy>,
}

impl ClientConfig {
    /// No password, a 10 s idle timeout, a random seat token, reconnecting with the default backoff.
    pub fn new(handshake: Handshake, name: &str) -> Self {
        Self {
            handshake,
            name: name.to_owned(),
            password: Vec::new(),
            mod_hash: 0,
            idle_timeout_us: 10_000_000,
            token: Vec::new(),
            reconnect: Some(BackoffPolicy::default()),
        }
    }
}

/// What happened on the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    /// The host admitted us to `slot` (1 or more). Reported again after a successful reconnect.
    Connected {
        /// Our seat.
        slot: u8,
    },
    /// The host said no (or cannot talk to this build).
    Refused {
        /// A sentence for the player.
        reason: String,
    },
    /// The host went silent; the client keeps trying to get its seat back. [`ClientEvent::Connected`]
    /// follows on success, [`ClientEvent::Disconnected`] when it gives up.
    Reconnecting,
    /// The one who answers after a lost connection is not the host of before but one started since at the same address
    /// (T08-114): nothing that was heard before counts any more. [`ClientEvent::Connected`] follows.
    AnotherHost,
    /// A complete snapshot (a delta is already applied), newer than any before it.
    Snapshot {
        /// The host tick.
        tick: u32,
        /// The host has our inputs up to this tick.
        acked_input_tick: u32,
        /// The game's bytes, whole.
        bytes: Vec<u8>,
    },
    /// A reliable event, once, in order.
    Event {
        /// The host tick it happened on.
        tick: u32,
        /// The game's bytes.
        bytes: Vec<u8>,
    },
    /// The connection ended.
    Disconnected {
        /// A sentence for the player.
        reason: String,
    },
}

/// What the client has measured, for an overlay and for the renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientNetStats {
    /// Bytes received in the last full second.
    pub bytes_in_per_sec: u64,
    /// Bytes sent in the last full second.
    pub bytes_out_per_sec: u64,
    /// Bytes received in all.
    pub bytes_in_total: u64,
    /// Bytes sent in all.
    pub bytes_out_total: u64,
    /// Snapshots completed that were sent whole.
    pub full_snapshots: u64,
    /// Snapshots completed that were deltas.
    pub delta_snapshots: u64,
    /// The payload size of the latest whole snapshot.
    pub last_full_bytes: usize,
    /// The payload size of the latest delta.
    pub last_delta_bytes: usize,
    /// Deltas thrown away because their baseline was missing or they did not apply.
    pub dropped_deltas: u64,
    /// Snapshots that never completed or were thrown away, of the latest ones, in parts per thousand.
    pub loss_permille: Option<u32>,
    /// The round trip to the host, once measured (microseconds).
    pub rtt_us: Option<u64>,
    /// How unevenly snapshots arrive (microseconds).
    pub snapshot_jitter_us: u64,
    /// How far behind the host's clock to render (microseconds).
    pub interpolation_delay_us: u64,
    /// Failed attempts of the current reconnect (0 when connected).
    pub reconnect_attempts: u32,
}

/// How often a goodbye is said (T08-114): the one who says it is gone the next moment and cannot say it again when it is
/// lost, and the others would wait for him until his seat is given up. Who has heard it ignores the rest.
const GOODBYES: u32 = 3;

/// A client that has its seat again but does not know yet whether the host is the one of before.
#[derive(Clone, Copy)]
struct Unsure {
    slot: u8,
    /// Only the answers to pings sent since then count.
    since_us: u64,
    /// One answer said that he is another.
    said_once: bool,
}

/// After a lost connection the host's clock may be this far from where it is expected (two clocks drift by milliseconds in
/// a minute); further off, it is the clock of another program.
const HOST_CLOCK_SLACK_US: u64 = 2_000_000;

/// A snapshot that came later than its tick says by more than this may be a host whose world stood still.
const STOOD_STILL_US: u64 = 100_000;
/// This many snapshots at the host's pace after a late one, and nobody made up for the time: the host stood still.
const EVEN_ARRIVALS: u32 = 3;

/// A snapshot (or several) that came late, before it is known why (T08-114). When the line held it up, the ones behind it
/// come in a heap and make up for the time: that is jitter, and the others are drawn later so that it does not show.
/// When the host's world stood still (he loads, reads his statistics, has a long frame), his ticks stood as well and
/// the next ones come as evenly as ever: nothing to be careful about.
#[derive(Clone, Copy, Debug, Default)]
struct LateArrival {
    late_us: u64,
    made_up_us: u64,
    even: u32,
}

struct Partial {
    /// When its first fragment came.
    since_us: u64,
    acked_input_tick: u32,
    coded: Coded,
    count: usize,
    got: usize,
    parts: Vec<Option<Vec<u8>>>,
}

struct Reconnect {
    backoff: Backoff,
    trying: bool,
}

/// The client side: inputs out, snapshots and events in, a clock synced to the host's.
pub struct ClientEndpoint<T: Transport> {
    transport: Counted<T>,
    server: PeerId,
    session_cfg: SessionClientConfig,
    session: SessionClient,
    policy: Option<BackoffPolicy>,
    reconnect: Option<Reconnect>,
    connected: bool,
    /// The seat we were given after a lost connection, until an answer to a ping tells whether it is the same host.
    /// Nothing but the ping passes meanwhile: the numbers of events, snapshots and level starts that another host counts
    /// look like those we had, and an acknowledgement of ours would tell him that we have what we never got.
    unsure: Option<Unsure>,
    tick_hz: u32,
    sender: InputSender<Vec<u8>>,
    last_input_tick: u32,
    sent_input_since_flush: bool,
    /// When inputs, the newest snapshot and the events that came were last sent or confirmed ([`SAY_GAP_US`]), and how often the
    /// last events were.
    input_us: Option<u64>,
    snapshot_ack_us: Option<u64>,
    event_ack_us: Option<u64>,
    event_acks: u8,
    receiver: EventReceiver<Vec<u8>>,
    clock: ClockSync,
    partial: BTreeMap<u32, Partial>,
    baselines: BTreeMap<u32, Vec<u8>>,
    last_snapshot: Option<u32>,
    /// The first snapshot of this connection and when it began to arrive ([`SNAPSHOT_TICK_SLACK`]): a big one on a thin line
    /// takes longer than the slack, and the host plays on meanwhile.
    anchor: Option<(u32, u64)>,
    /// The 64 snapshots before `last_snapshot` that were rebuilt, a bit each (T08-069, `Wire::SnapshotAck`).
    recent_snapshots: u64,
    last_baseline: u32,
    pending: Vec<ClientEvent>,
    stats: ClientNetStats,
    link: LinkMeter,
    delay: InterpolationDelay,
    prev_arrival: Option<(u32, u64)>,
    late: Option<LateArrival>,
    /// When [`ClientEndpoint::poll`] ran last, and whether this machine stood still before the present one: what waited
    /// in its socket meanwhile says nothing of the line.
    last_poll_us: Option<u64>,
    poll_gap_us: u64,
    we_stood_still: bool,
    interval_us: u64,
    /// T08-013b: the stamp sent to the host with every flush until the first snapshot arrives.
    ready: Option<u32>,
    /// T10-014b: what the player said and the host has not confirmed, oldest first, the number of the first one, and when
    /// it was last sent.
    says: VecDeque<Vec<u8>>,
    say_seq: u32,
    say_sent_us: Option<u64>,
    /// T08-171: this app's word and when it was told, and the host's (`None` until he tells one: his version may know none).
    word: u32,
    told: Told,
    host_word: Option<u32>,
    /// T08-143: what the host said he understands, and what goes to him with the next flush in one datagram when he does.
    host_can: u32,
    bundle: wire::Bundle,
    /// When the last flush with a new input was.
    played_us: Option<u64>,
    /// Which mods the host said it plays with when it refused us for ours (T13-006b).
    host_mods: Option<Vec<u8>>,
}

/// How many things said wait for the host at most; more are dropped.
const MAX_SAYS: usize = 8;
/// How long the host has to confirm one before it is sent again.
const SAY_AGAIN_US: u64 = 200_000;

fn random_token(name: &str) -> Vec<u8> {
    let state = RandomState::new();
    let mut out = Vec::with_capacity(16);
    for i in 0..2u64 {
        let mut h = state.build_hasher();
        h.write_u64(i);
        h.write(name.as_bytes());
        out.extend_from_slice(&h.finish().to_le_bytes());
    }
    out
}

impl<T: Transport> ClientEndpoint<T> {
    /// Starts joining the host at `server`; the hello goes out at once and is repeated until answered.
    pub fn connect(transport: T, server: PeerId, cfg: ClientConfig, now_us: u64) -> Self {
        let mut transport = Counted::new(transport);
        transport.advance(now_us);
        let mut sc = SessionClientConfig::new(cfg.handshake, &cfg.name);
        sc.password = cfg.password;
        sc.mod_hash = cfg.mod_hash;
        sc.idle_timeout_us = cfg.idle_timeout_us;
        sc.token = if cfg.token.len() == 16 {
            cfg.token
        } else {
            random_token(&cfg.name)
        };
        let mut session = SessionClient::new(sc.clone());
        for m in session.start(now_us) {
            send_session(&mut transport, server, &m);
        }
        Self {
            transport,
            server,
            session_cfg: sc,
            session,
            policy: cfg.reconnect,
            reconnect: None,
            connected: false,
            unsure: None,
            tick_hz: 60,
            sender: InputSender::new(InputConfig::default()),
            last_input_tick: 0,
            sent_input_since_flush: false,
            input_us: None,
            snapshot_ack_us: None,
            event_ack_us: None,
            event_acks: 0,
            receiver: EventReceiver::new(EventCursor::new()),
            clock: ClockSync::new(SyncConfig::default()),
            partial: BTreeMap::new(),
            baselines: BTreeMap::new(),
            last_snapshot: None,
            anchor: None,
            recent_snapshots: 0,
            last_baseline: NO_BASELINE,
            pending: Vec::new(),
            stats: ClientNetStats::default(),
            link: LinkMeter::new(32, 128),
            delay: InterpolationDelay::new(DelayConfig::default()),
            prev_arrival: None,
            late: None,
            last_poll_us: None,
            poll_gap_us: 0,
            we_stood_still: false,
            interval_us: 1_000_000 / 60,
            ready: None,
            says: VecDeque::new(),
            say_seq: 1,
            say_sent_us: None,
            word: 0,
            told: Told::default(),
            host_word: None,
            host_can: 0,
            bundle: wire::Bundle::default(),
            played_us: None,
            host_mods: None,
        }
    }

    /// This client's word, told to the host from now on (T08-171).
    pub fn set_word(&mut self, word: u32) {
        self.word = word;
    }

    /// The host's last word; `None` while he told none (his version may know none).
    pub fn host_word(&self) -> Option<u32> {
        self.host_word
    }

    /// Which mods the host plays with, in its app's own bytes ([`HostConfig::mods`]), when it refused us because ours differ
    /// and said so; a host of 0.1.5 or older does not.
    pub fn host_mods(&self) -> Option<&[u8]> {
        self.host_mods.as_deref()
    }

    /// Tells the host, with every flush from now on, that this client's game is built for the level start `stamp`
    /// (T08-013b); `None` stops. A host that holds a joiner's stream until it is ready then starts it with a whole
    /// snapshot. The app clears it when the first snapshot of that level start arrives.
    pub fn set_ready(&mut self, stamp: Option<u32>) {
        self.ready = stamp;
    }

    /// Says `bytes` to the host, reliably and in order (T10-014b). `false` when it is empty, too long
    /// ([`wire::MAX_SAY_BYTES`]) or too many others still wait.
    pub fn say(&mut self, bytes: &[u8]) -> bool {
        let fits = (1..=wire::MAX_SAY_BYTES).contains(&bytes.len()) && self.says.len() < MAX_SAYS;
        if fits {
            self.says.push_back(bytes.to_vec());
        }
        fits
    }

    /// Whether the host has admitted us and the connection is up.
    pub fn is_connected(&self) -> bool {
        self.connected && self.unsure.is_none()
    }

    /// Whether the connection was lost and the client is trying to get its seat back.
    pub fn is_reconnecting(&self) -> bool {
        self.reconnect.is_some()
    }

    /// While the client tries to get its seat back: how much longer it will, in microseconds.
    pub fn reconnect_left_us(&self, now_us: u64) -> Option<u64> {
        Some(self.reconnect.as_ref()?.backoff.left_us(now_us))
    }

    /// The baseline tick of the latest snapshot returned (`u32::MAX` if it was a full one).
    pub fn last_baseline_tick(&self) -> u32 {
        self.last_baseline
    }

    /// How unevenly snapshots arrive, in microseconds: a running mean of how far the gap between two
    /// snapshots was from what their ticks say.
    pub fn snapshot_jitter_us(&self) -> u64 {
        self.stats.snapshot_jitter_us
    }

    /// T08-147: how much the line varies, microseconds: the larger of the spread of the snapshots' arrival and of the round
    /// trips of the time sync. What the interpolation delay is sized by, and the app's lead of its inputs.
    pub fn link_jitter_us(&self) -> u64 {
        self.stats
            .snapshot_jitter_us
            .max(self.clock.jitter_us().unwrap_or(0))
    }

    /// How long nothing at all has come from the host, in microseconds: one that loads a level sends no snapshots, but
    /// answers.
    pub fn silence_us(&self, now_us: u64) -> u64 {
        self.session.silence_us(now_us)
    }

    /// How far behind the host's clock the renderer should draw, in microseconds (see
    /// `ss2_net::snapshots::InterpolationDelay`): it rises at once and falls slowly.
    pub fn interpolation_delay_us(&self) -> u64 {
        self.stats.interpolation_delay_us
    }

    /// Traffic, snapshot size, loss and timing numbers for an overlay.
    pub fn stats(&self) -> ClientNetStats {
        let now = self.transport.now_us;
        ClientNetStats {
            bytes_in_per_sec: self.transport.inn.per_sec(now),
            bytes_out_per_sec: self.transport.out.per_sec(now),
            bytes_in_total: self.transport.inn.total(),
            bytes_out_total: self.transport.out.total(),
            loss_permille: self.link.loss_permille(),
            rtt_us: self.clock.rtt_us(),
            reconnect_attempts: self.reconnect.as_ref().map_or(0, |r| r.backoff.attempts()),
            ..self.stats
        }
    }

    /// The host that answers is not the one of before: its events, its clock and its snapshots begin anew.
    fn another_host(&mut self) {
        self.receiver = EventReceiver::new(EventCursor::new());
        self.clock = ClockSync::new(SyncConfig::default());
        self.host_word = None;
        self.pending.push(ClientEvent::AnotherHost);
    }

    fn on_wire(&mut self, msg: Wire, now_us: u64) {
        if let Some(unsure) = self.unsure {
            if msg == Wire::Unknown {
                self.unsure = None;
                self.rejoin_now(now_us);
                return;
            }
            let Wire::Pong {
                client_us,
                server_us,
            } = msg
            else {
                return;
            };
            if client_us < unsure.since_us {
                return;
            }
            let another =
                self.clock
                    .is_of_a_later_start(client_us, server_us, now_us, HOST_CLOCK_SLACK_US);
            if another && !unsure.said_once {
                // One answer may be broken: what he says costs us all we know, so he is asked again.
                self.unsure = Some(Unsure {
                    since_us: now_us,
                    said_once: true,
                    ..unsure
                });
                self.clock.ask_at_once();
                return;
            }
            if another {
                self.another_host();
            }
            self.unsure = None;
            self.pending
                .push(ClientEvent::Connected { slot: unsure.slot });
        }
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
                // Also for one it had already: the host has not heard that.
                self.event_acks = 0;
                for e in self.receiver.receive(&packet) {
                    if e.event.is_empty() {
                        // It was only to be confirmed (T08-188).
                        continue;
                    }
                    self.pending.push(ClientEvent::Event {
                        tick: u32::try_from(e.tick).unwrap_or(u32::MAX),
                        bytes: e.event,
                    });
                }
            }
            Wire::Pong {
                client_us,
                server_us,
            } => {
                // An answer that lay in our own socket while this machine stood still tells no round trip.
                if !self.we_stood_still || !self.clock.is_synced() {
                    let _ = self.clock.on_pong(client_us, server_us, now_us);
                }
            }
            Wire::Snapshot {
                tick,
                acked_input_tick,
                baseline_tick,
                index,
                count,
                moved,
                data,
            } => self.on_fragment(
                tick,
                acked_input_tick,
                Coded {
                    baseline: baseline_tick,
                    moved,
                },
                index,
                count,
                data,
                now_us,
            ),
            Wire::Unknown => self.rejoin_now(now_us),
            Wire::Word { word } => self.host_word = Some(word),
            Wire::Can { bits } => self.host_can = bits,
            Wire::SayAck { seq } if seq == self.say_seq && !self.says.is_empty() => {
                self.says.pop_front();
                self.say_seq += 1;
                self.say_sent_us = None;
            }
            _ => {}
        }
    }

    /// The host says it does not know us (we stalled past its idle timeout): start the token rejoin at once
    /// instead of waiting for our own idle timeout.
    fn rejoin_now(&mut self, now_us: u64) {
        if !self.connected || self.reconnect.is_some() {
            return;
        }
        let Some(policy) = self.policy else { return };
        self.connected = false;
        self.reconnect = Some(Reconnect {
            backoff: Backoff::new(policy, now_us),
            trying: false,
        });
        self.pending.push(ClientEvent::Reconnecting);
    }

    #[allow(clippy::too_many_arguments)]
    fn on_fragment(
        &mut self,
        tick: u32,
        acked_input_tick: u32,
        coded: Coded,
        index: u16,
        count: u16,
        data: Vec<u8>,
        now_us: u64,
    ) {
        if self
            .prev_arrival
            .is_some_and(|(_, at)| now_us.saturating_sub(at) >= SNAPSHOT_STALE_US)
        {
            self.last_snapshot = None;
            self.anchor = None;
            self.prev_arrival = None;
            self.recent_snapshots = 0;
            self.partial.clear();
        }
        // The host makes at most `tick_hz` ticks a second (2 % more here, for clocks that differ).
        let limit = self.anchor.map_or(u64::MAX, |(first, at)| {
            let elapsed_ms = now_us.saturating_sub(at) / 1000;
            u64::from(first) + SNAPSHOT_TICK_SLACK + elapsed_ms * u64::from(self.tick_hz) / 980
        });
        if tick >= MAX_SNAPSHOT_TICK
            || u64::from(tick) > limit
            || self.last_snapshot.is_some_and(|l| tick <= l)
        {
            return;
        }
        self.sender.ack(u64::from(acked_input_tick));
        let count = usize::from(count);
        let p = self.partial.entry(tick).or_insert_with(|| Partial {
            since_us: now_us,
            acked_input_tick,
            coded,
            count,
            got: 0,
            parts: vec![None; count],
        });
        if p.count != count || p.coded != coded || p.parts[usize::from(index)].is_some() {
            return;
        }
        p.parts[usize::from(index)] = Some(data);
        p.got += 1;
        if p.got == p.count {
            let p = self.partial.remove(&tick).expect("just seen");
            let since_us = p.since_us;
            let payload: Vec<u8> = p.parts.into_iter().flatten().flatten().collect();
            // Older snapshots still incomplete will never be used.
            for _ in self.partial.range(..tick) {
                self.link.record_packet(false);
            }
            self.partial = self.partial.split_off(&tick.saturating_add(1));
            let whole = if p.coded == Coded::WHOLE {
                Some(payload.clone())
            } else {
                self.baselines
                    .get(&p.coded.baseline)
                    .and_then(|b| match p.coded.moved {
                        true => apply_moved(b, &payload),
                        false => apply_delta(b, &payload),
                    })
            };
            let Some(bytes) = whole else {
                // The host will notice there is no acknowledgement and send a whole one.
                self.stats.dropped_deltas += 1;
                self.link.record_packet(false);
                return;
            };
            self.link.record_packet(true);
            if p.coded == Coded::WHOLE {
                self.stats.full_snapshots += 1;
                self.stats.last_full_bytes = payload.len();
            } else {
                self.stats.delta_snapshots += 1;
                self.stats.last_delta_bytes = payload.len();
            }
            self.note_arrival(tick, now_us);
            self.recent_snapshots = match self.last_snapshot {
                Some(prev) => {
                    let shift = tick.wrapping_sub(prev);
                    if shift == 0 || shift > 64 {
                        0
                    } else {
                        // `prev` itself is bit `shift - 1`.
                        self.recent_snapshots.checked_shl(shift).unwrap_or(0)
                            | (1u64 << (shift - 1))
                    }
                }
                None => 0,
            };
            self.last_snapshot = Some(tick);
            self.anchor.get_or_insert((tick, since_us));
            self.last_baseline = p.coded.baseline;
            self.baselines.insert(tick, bytes.clone());
            let mut held: usize = self.baselines.values().map(Vec::len).sum();
            while self.baselines.len() > SNAPSHOT_HISTORY
                || (held > MAX_BASELINE_BYTES && self.baselines.len() > 1)
            {
                if let Some((_, old)) = self.baselines.pop_first() {
                    held = held.saturating_sub(old.len());
                }
            }
            self.pending.push(ClientEvent::Snapshot {
                tick,
                acked_input_tick: p.acked_input_tick,
                bytes,
            });
        } else {
            while self.partial.len() > MAX_PARTIAL_SNAPSHOTS {
                // The oldest, but never the one this fragment is of: unfinished ones with higher ticks (broken
                // numbers) would otherwise push out every real one.
                let Some(oldest) = self.partial.keys().copied().find(|t| *t != tick) else {
                    break;
                };
                self.partial.remove(&oldest);
                self.link.record_packet(false);
            }
        }
    }

    fn note_arrival(&mut self, tick: u32, now_us: u64) {
        let period = 1_000_000 / u64::from(self.tick_hz.max(1));
        if let Some((pt, pn)) = self.prev_arrival
            && tick > pt
        {
            let ticks = u64::from(tick - pt);
            let expected = ticks * period;
            let actual = now_us.saturating_sub(pn);
            if !self.we_stood_still {
                self.note_gap(expected, actual);
            }
            self.interval_us = (self.interval_us * 7 + expected) / 8;
        }
        self.prev_arrival = Some((tick, now_us));
        let jitter = self
            .stats
            .snapshot_jitter_us
            .max(self.clock.jitter_us().unwrap_or(0));
        self.stats.interpolation_delay_us = self.delay.update(jitter, self.interval_us);
    }

    /// Counts the time between two snapshots, `expected` by their ticks and `actual` by the clock (see [`LateArrival`]).
    fn note_gap(&mut self, expected: u64, actual: u64) {
        let over = actual.saturating_sub(expected);
        if over > STOOD_STILL_US {
            let late = self.late.get_or_insert_default();
            late.late_us += over;
            late.even = 0;
            return;
        }
        if let Some(late) = &mut self.late {
            late.made_up_us += expected.saturating_sub(actual);
            if actual * 2 >= expected {
                late.even += 1;
            }
            let late = *late;
            if late.made_up_us * 2 > late.late_us {
                self.late = None;
                self.count_jitter(late.late_us);
            } else if late.even >= EVEN_ARRIVALS {
                self.late = None;
            }
        }
        self.count_jitter(actual.abs_diff(expected));
    }

    fn count_jitter(&mut self, dev: u64) {
        let j = self.stats.snapshot_jitter_us;
        self.stats.snapshot_jitter_us = if dev >= j {
            j + (dev - j) / 8
        } else {
            j - (j - dev) / 8
        };
    }

    /// Receives everything that arrived, runs the session and its timeouts, and returns what happened.
    pub fn poll(&mut self, now_us: u64) -> Vec<ClientEvent> {
        self.transport.advance(now_us);
        let gap = now_us.saturating_sub(self.last_poll_us.unwrap_or(now_us));
        // A machine that is always this slow does not stand still.
        self.we_stood_still = gap > STOOD_STILL_US && gap / 2 > self.poll_gap_us;
        self.poll_gap_us = gap;
        self.last_poll_us = Some(now_us);
        for _ in 0..MAX_DATAGRAMS_PER_POLL {
            let Some((peer, bytes)) = self.transport.recv() else {
                break;
            };
            if peer != self.server {
                // A stranger must not stay in the transport's address table.
                self.transport.forget(peer);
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
            } else if let Ok(msg) = wire::decode(&bytes) {
                match msg {
                    Wire::Mods { bytes } => self.host_mods = Some(bytes),
                    msg if self.connected => self.on_wire(msg, now_us),
                    _ => {}
                }
            }
            self.drain_session_events();
        }
        for m in self.session.tick(now_us) {
            send_session(&mut self.transport, self.server, &m);
        }
        self.drain_session_events();
        self.drive_reconnect(now_us);
        std::mem::take(&mut self.pending)
    }

    fn drive_reconnect(&mut self, now_us: u64) {
        let Some(mut r) = self.reconnect.take() else {
            return;
        };
        if !r.trying {
            match r.backoff.poll(now_us) {
                Retry::Now => {
                    let mut sc = self.session_cfg.clone();
                    sc.connect_timeout_us = RECONNECT_ATTEMPT_US;
                    self.session = SessionClient::new(sc);
                    for m in self.session.start(now_us) {
                        send_session(&mut self.transport, self.server, &m);
                    }
                    r.trying = true;
                }
                Retry::WaitUntil(_) => {}
                Retry::GiveUp => {
                    self.pending.push(ClientEvent::Disconnected {
                        reason: "the host stopped answering".to_owned(),
                    });
                    return;
                }
            }
        }
        self.reconnect = Some(r);
    }

    fn drain_session_events(&mut self) {
        let now = self.transport.now_us;
        for ev in self.session.take_events() {
            match ev {
                SessionClientEvent::Connected {
                    slot,
                    tick_hz: hz,
                    server_tick,
                } => {
                    let back = self.reconnect.take().is_some();
                    self.unsure = None;
                    if back {
                        // The host has forgotten what we had: start the streams over. If he was started again, his
                        // snapshot ticks and event numbers begin anew, and what we held would make all of them look
                        // old. His clock tells (his tick may be past ours already, and an old datagram may name an
                        // old one); before we know that, only a tick that went back does.
                        if self.clock.is_synced() {
                            self.unsure = Some(Unsure {
                                slot: slot.saturating_add(1),
                                since_us: now,
                                said_once: false,
                            });
                            self.clock.ask_at_once();
                        } else if self
                            .last_snapshot
                            .is_some_and(|l| server_tick < u64::from(l))
                        {
                            self.another_host();
                        }
                        self.sender = InputSender::new(InputConfig::default());
                        self.last_snapshot = None;
                        self.anchor = None;
                        self.recent_snapshots = 0;
                        self.baselines.clear();
                        self.partial.clear();
                        self.prev_arrival = None;
                        self.late = None;
                    }
                    self.tick_hz = hz.clamp(1, 1000);
                    self.connected = true;
                    // The one who answers may be of an older version.
                    self.host_can = 0;
                    self.bundle = wire::Bundle::default();
                    if self.unsure.is_none() {
                        self.pending.push(ClientEvent::Connected {
                            slot: slot.saturating_add(1),
                        });
                    }
                }
                SessionClientEvent::Refused(_) | SessionClientEvent::Incompatible(_) => {
                    let reason = self
                        .session
                        .refusal_text()
                        .unwrap_or_else(|| "refused".to_owned());
                    if let Some(mut r) = self.reconnect.take() {
                        if let SessionClientEvent::Refused(why) = &ev {
                            r.backoff.refused(now, why);
                        } else {
                            r.backoff
                                .refused(now, &session::RefuseReason::SchemaMismatch);
                        }
                        r.trying = false;
                        if r.backoff.stopped().is_none() {
                            self.reconnect = Some(r);
                            continue;
                        }
                        self.pending.push(ClientEvent::Disconnected { reason });
                    } else {
                        self.pending.push(ClientEvent::Refused { reason });
                    }
                }
                SessionClientEvent::Disconnected(reason) => {
                    self.connected = false;
                    self.reconnect = None;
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
                    if let Some(r) = self.reconnect.as_mut() {
                        // One attempt got no answer.
                        r.trying = false;
                        r.backoff.attempt_failed(now);
                        continue;
                    }
                    let was = self.connected;
                    self.connected = false;
                    if was && let Some(policy) = self.policy {
                        self.reconnect = Some(Reconnect {
                            backoff: Backoff::new(policy, now),
                            trying: false,
                        });
                        self.pending.push(ClientEvent::Reconnecting);
                    } else {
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
    }

    /// Sends the input for `tick` with the last few unacknowledged ones (redundancy), with the next [`Self::flush`] at the
    /// latest. Ticks must increase; inputs over 256 bytes are dropped.
    pub fn send_input(&mut self, tick: u32, bytes: &[u8]) {
        if !self.is_connected() || bytes.len() > MAX_INPUT_BYTES {
            return;
        }
        if self.last_input_tick.saturating_sub(tick) > INPUT_RESTART_TICKS {
            // The app went back far: what it counted from was wrong (a broken snapshot tick), or the host's ticks stood
            // still for a while (T08-113). Start over.
            self.sender = InputSender::new(InputConfig::default());
        }
        if self.sender.push(u64::from(tick), bytes.to_vec()) {
            self.last_input_tick = tick;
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
            self.say_with_others(&Wire::Input { frames });
        }
    }

    /// Sends `msg`: with the others of this flush in one datagram when the host can read that (T08-143).
    fn say_with_others(&mut self, msg: &Wire) {
        if self.host_can & CAN_TOGETHER == 0 {
            send_wire(&mut self.transport, self.server, msg);
        } else if let Some(full) = self.bundle.add(msg) {
            let _ = self.transport.send(self.server, &full);
        }
    }

    fn send_bundle(&mut self) {
        if let Some(bytes) = self.bundle.take() {
            let _ = self.transport.send(self.server, &bytes);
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
        self.reconnect = None;
        let goodbye = self.session.disconnect();
        for _ in 0..GOODBYES {
            for m in &goodbye {
                send_session(&mut self.transport, self.server, m);
            }
        }
        self.drain_session_events();
    }

    /// Sends what is queued: the event and snapshot acknowledgements, a time-sync ping when due, and (if
    /// `send_input` was not called since the last flush) the unacknowledged inputs again.
    pub fn flush(&mut self, now_us: u64) {
        self.transport.advance(now_us);
        if !self.connected {
            return;
        }
        if self.unsure.is_some() {
            self.send_bundle();
            self.ping_if_due(now_us);
            self.transport.advance(now_us);
            return;
        }
        let gap = |at: Option<u64>, us: u64| at.is_none_or(|t| now_us.saturating_sub(t) >= us);
        // T08-143: what travels together goes with the next input, when inputs come.
        let together = self.host_can & CAN_TOGETHER != 0;
        let plays = !gap(self.played_us, 2 * SAY_GAP_US);
        let say_gap = match (together, self.sent_input_since_flush, plays) {
            (true, true, _) => 0,
            (true, false, true) => 2 * SAY_GAP_US,
            _ => SAY_GAP_US,
        };
        if self.sent_input_since_flush {
            self.played_us = Some(now_us);
        }
        let ack = self.receiver.ack_seq();
        let pause = if self.event_acks < EVENT_ACKS {
            say_gap
        } else {
            EVENT_ACK_US
        };
        if ack > 0 && gap(self.event_ack_us, pause) {
            self.event_ack_us = Some(now_us);
            self.event_acks = self.event_acks.saturating_add(1);
            self.say_with_others(&Wire::EventAck { seq: ack });
        }
        if let Some(stamp) = self.ready {
            self.say_with_others(&Wire::Ready { stamp });
        }
        if let Some(bytes) = self.says.front()
            && self
                .say_sent_us
                .is_none_or(|t| now_us.saturating_sub(t) >= SAY_AGAIN_US)
        {
            let seq = self.say_seq;
            let bytes = bytes.clone();
            self.say_sent_us = Some(now_us);
            self.say_with_others(&Wire::Say { seq, bytes });
        }
        if let Some(tick) = self.last_snapshot
            && gap(self.snapshot_ack_us, say_gap)
        {
            self.snapshot_ack_us = Some(now_us);
            self.say_with_others(&Wire::SnapshotAck {
                tick,
                recent: self.recent_snapshots,
            });
        }
        if self.told.is_due(self.word, now_us) {
            let word = Wire::Word { word: self.word };
            self.say_with_others(&word);
        }
        // By itself, so that a host of an older version who took this one's place still reads it, and says that he does not know us.
        self.ping_if_due(now_us);
        if self.sent_input_since_flush {
            self.input_us = Some(now_us);
        } else if gap(self.input_us, SAY_GAP_US) {
            self.input_us = Some(now_us);
            self.send_input_packet();
        }
        self.sent_input_since_flush = false;
        self.send_bundle();
        self.transport.advance(now_us);
    }

    fn ping_if_due(&mut self, now_us: u64) {
        if self.clock.ping_due(now_us) {
            self.clock.note_ping_sent(now_us);
            send_wire(
                &mut self.transport,
                self.server,
                &Wire::Ping { client_us: now_us },
            );
            send_wire(
                &mut self.transport,
                self.server,
                &Wire::Can {
                    bits: CAN_MOVED | CAN_TOGETHER,
                },
            );
        }
    }
}
