//! The real network behind the co-op loops (T08-040): adapters from the transport endpoints to the
//! [`HostLink`] / [`ClientLink`] traits, the app clock, and the construction from the command line.
//!
//! The endpoints hand a host a client's input for tick `t` only once the host has reached `t`, and never hand out a
//! late one. The client therefore labels its inputs with the **host's** tick it expects them to arrive at, plus a small
//! lead, while the runtime keeps counting its own ticks (for prediction). [`NetClientLink`] converts between the two:
//! it estimates the host tick from the snapshots (tick, arrival time, round-trip) and maps the acknowledged wire tick
//! back to the runtime's tick.

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::time::Instant;

use ss2_game::coop::{CoopHost, CoopReplica, NetInput, TICK_HZ};
use ss2_game::play::coop_replication::{self, NetEvent, events as coop_events};
use ss2_net::protocol::{Handshake, ProtocolVersion, Schema};
use ss2_net::session::PeerId;
use ss2_net::snapshots::RenderSlew;
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Socket,
    TcpClient, TcpHost, Transport, UdpTransport,
};

use crate::coop_impair::AppTransport;
use crate::coop_runtime::{
    ClientLink, ClientLinkEvent, ClientRuntime, HostLink, HostLinkEvent, HostRuntime,
    REPEAT_HELD_TICKS,
};
use crate::coop_tape::{Player, Recorder};

/// How long a client keeps trying to win its seat back after it noticed that the host fell silent (T08-114): as long as
/// the host holds the seat, for both notice it after the same ten seconds. T08-074 had it give up after 25 s, for the
/// sake of a host who is gone for good; a line that breaks for half a minute is far more common, the banner counts the
/// seconds, and whoever does not want to wait leaves through the menu.
pub const RECONNECT_GIVE_UP_US: u64 = 60_000_000;
/// The longest wait between two tries: a line that is back must not wait for its player.
const RECONNECT_MAX_WAIT_US: u64 = 3_000_000;
/// Ticks of margin an input is sent ahead of the host tick it is expected to meet, on a quiet line (T08-147: more on a rough
/// one, up to [`MAX_INPUT_LEAD_TICKS`]; see [`NetClientLink::lead_ticks`]).
const INPUT_LEAD_TICKS: u64 = 3;
/// The most margin a rough line gets (T08-147): 133 ms. A packet that comes later than this is a late input, whose presses
/// the host still does ([`ss2_net::inputstream::InputBuffer::take_late`]).
const MAX_INPUT_LEAD_TICKS: u64 = 8;
/// A gap between two polls this long is a hitch of this machine (T08-147): what waited in the socket meanwhile did not arrive
/// when it is read, and the time of its arrival is not known.
const STALL_US: u64 = 100_000;
/// How long the margin is kept after the line has quietened before it shrinks by one tick (T08-147): it rises at once.
const LEAD_FALL_EVERY_US: u64 = 1_000_000;
/// How far ahead of the estimate the labels may run before a tick's input is not sent (a clock drift guard).
const MAX_AHEAD_TICKS: u64 = 8;
/// T08-150: how far behind the host's clock the labels may fall before they jump up to it (a hitch of this machine puts them
/// behind by the ticks it lost; the one tick that the estimate wanders by is not a hitch: a jump leaves a hole the host stands
/// a tick in, and the guest was then corrected for it).
const JUMP_MIN_TICKS: u64 = 2;
/// T08-150: how long the arrival times of the snapshots are kept for the host's clock: the best of them (the one read soonest
/// after it came) is the clock, for a snapshot can only be read later than it came.
const CLOCK_WINDOW_US: u64 = 3_000_000;
/// T08-150: a snapshot that shows the host's clock this much behind the best of the window, five times in a row, is a host
/// whose clock stepped back, not a line that jitters: the window starts again.
const CLOCK_STEP_US: i64 = 100_000;
/// A sound or a spark from longer ago than this is not played any more (T08-189): a second, far more than a bad line's way.
const OLD_TICKS: u64 = TICK_HZ as u64;
/// The most local input ticks remembered before the first snapshot.
const MAX_UNSENT: usize = 1024;
/// Input ticks this far ahead of the host are counted anew: it takes none further ahead (`InputConfig::max_ahead_ticks`).
/// The labels run ahead when the host's world stands still (it loads, its list of levels is up, a long frame) while this
/// machine's clock goes on. T08-113: at 600 the player's keys were dead for up to ten seconds after that.
const RESTART_TICKS: u64 = 30;
/// Players at most, the host's seat included, until the options screen says otherwise.
const MAX_PLAYERS: u8 = 4;
/// The most players the next hosted game takes (the Network page's row, T10-012b).
static HOST_LIMIT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(MAX_PLAYERS);

/// Set how many players the games hosted from now on take, the host's seat included (2 to 8).
pub fn set_max_players(n: u8) {
    HOST_LIMIT.store(n.clamp(2, 8), std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn max_players() -> u8 {
    HOST_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// The most who can play on a dedicated server: the host's seat, one of the game's eight, stays empty there.
pub(crate) const MAX_ON_DEDICATED: u8 = ss2_game::coop::MAX_PLAYERS as u8 - 1;

/// The seats of a hosted game for `players`. A dedicated server's own seat is nobody's, so it has one more (T08-131).
pub(crate) fn seats_for(players: u8, dedicated: bool) -> u8 {
    if dedicated {
        players.min(MAX_ON_DEDICATED) + 1
    } else {
        players
    }
}

/// The parts of the wire format, each with the constant to raise when it changes. Every constant only ever grows.
const WIRE_PARTS: [(&str, u16); 4] = [
    ("transport", ss2_transport::wire::LAYOUT),
    ("input", ss2_game::coop::INPUT_LAYOUT),
    ("snapshot", coop_replication::VERSION as u16),
    ("event", coop_events::LAYOUT),
];

/// The one number of the wire format (T08-080): the sum of [`WIRE_PARTS`], so it grows with any of them and a higher
/// number is a newer build. Builds before it said 1, which every sum is above.
pub const WIRE_REVISION: u16 = {
    let mut sum = 0;
    let mut i = 0;
    while i < WIRE_PARTS.len() {
        sum += WIRE_PARTS[i].1;
        i += 1;
    }
    sum
};

/// What this build speaks, for the connect handshake and the LAN reply: protocol `0.`[`WIRE_REVISION`] (before 1.0 the
/// minors must match), and a hash of the single parts, so two builds whose sums happen to agree are still refused.
pub fn handshake() -> Handshake {
    let parts = WIRE_PARTS.map(|(name, revision)| (name, revision.to_string()));
    let fields = parts.each_ref().map(|(name, r)| (*name, r.as_str()));
    Handshake {
        version: ProtocolVersion::new(0, WIRE_REVISION),
        schema_hash: Schema::new().message("coop", &fields).hash(),
    }
}

/// What the handshake's `mod_hash` carries with no mod: the game and mod set, not the level (T08-049: the host tells the
/// level, and a level change keeps the connection). A game with mods has [`mod_hash`] instead.
pub const MOD_HASH: u64 = 0;

/// The hash of the mods this run plays with (0: none), set once at start-up by [`set_mods`].
static MODS_HASH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(MOD_HASH);

/// The `mod_hash` of the handshake and of the LAN answer (T13-001b, T13-006): [`MOD_HASH`] (0) for the plain game, else a hash of the
/// mods in load order, each by its id **and a digest of its files** (`ss2_vfs::ActiveMod::content`: the names of its archives and
/// the archive directories' sizes and checksums, never the contents), so that two players with the same mod id but another version,
/// another file or another order refuse each other ("your mods do not match the server's") instead of playing different games.
pub fn mod_hash() -> u64 {
    MODS_HASH.load(std::sync::atomic::Ordering::Relaxed)
}

/// The hash of a load order of mods, each `(id, digest of its files)`: FNV-1a over both and a separator; no mod is [`MOD_HASH`], so a
/// plain game talks to a plain game as it always did.
pub fn hash_of_mods(mods: &[(&str, u64)]) -> u64 {
    if mods.is_empty() {
        return MOD_HASH;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for (id, content) in mods {
        id.bytes().for_each(&mut mix);
        mix(b'\n');
        content.to_le_bytes().into_iter().for_each(&mut mix);
        mix(b'\n');
    }
    // Never the plain game's value.
    hash.max(1)
}

/// A mod as the two sides of a refusal compare it: its id, its display name and the digest of its files.
type ModFacts = (String, String, u64);

/// The mods this run plays with, in load order, for the sentence a refused guest reads.
static MODS: std::sync::Mutex<Vec<ModFacts>> = std::sync::Mutex::new(Vec::new());

/// The most bytes of a mod's id or name that a refused guest is told (T13-006b).
const MOD_TEXT: usize = 48;

/// Tell the co-op code which mods this run plays with (at start-up, and when the player switches mods in the menu).
pub fn set_mods(active: &[ss2_vfs::ActiveMod]) {
    let mods: Vec<(&str, u64)> = active.iter().map(|m| (m.id.as_str(), m.content)).collect();
    MODS_HASH.store(hash_of_mods(&mods), std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut mods) = MODS.lock() {
        let facts = |m: &ss2_vfs::ActiveMod| (m.id.clone(), m.name.clone(), m.content);
        *mods = active.iter().map(facts).collect();
    }
}

/// The mods this run plays with, in load order (empty: the plain game).
fn own_mods() -> Vec<ModFacts> {
    MODS.lock().map(|m| m.clone()).unwrap_or_default()
}

/// The display names of the mods this run plays with, in load order (empty: the plain game).
pub fn mod_names() -> Vec<String> {
    own_mods().into_iter().map(|m| m.1).collect()
}

/// `text` as it goes out and is shown: one line of at most [`MOD_TEXT`] bytes.
fn mod_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MOD_TEXT {
            break;
        }
        out.push(c);
    }
    out
}

/// What a host tells a guest it refuses for its mods (T13-006b, `HostConfig::mods`): how many it plays with, then for each the
/// digest of its files, its id and its name, each text behind its length. Too many for one message are not told (the endpoint
/// leaves them out).
fn encode_mods(mods: &[ModFacts]) -> Vec<u8> {
    let Ok(count) = u8::try_from(mods.len()) else {
        return Vec::new();
    };
    let mut out = vec![count];
    for (id, name, content) in mods {
        out.extend_from_slice(&content.to_le_bytes());
        for text in [mod_text(id), mod_text(name)] {
            out.push(text.len() as u8);
            out.extend_from_slice(text.as_bytes());
        }
    }
    out
}

/// What [`encode_mods`] wrote; `None` for anything else.
fn decode_mods(bytes: &[u8]) -> Option<Vec<ModFacts>> {
    fn text(rest: &mut &[u8]) -> Option<String> {
        let (len, tail) = rest.split_first()?;
        let (text, tail) = tail.split_at_checked(usize::from(*len))?;
        *rest = tail;
        Some(mod_text(std::str::from_utf8(text).ok()?))
    }
    let (count, mut rest) = bytes.split_first()?;
    let mut mods = Vec::new();
    for _ in 0..*count {
        let (content, tail) = rest.split_first_chunk::<8>()?;
        rest = tail;
        let id = text(&mut rest)?;
        mods.push((id, text(&mut rest)?, u64::from_le_bytes(*content)));
    }
    rest.is_empty().then_some(mods)
}

/// Why the host refused, with which mods differ when it said which it plays with (T13-006b).
fn refusal(reason: String, host_mods: Option<&[u8]>) -> String {
    match host_mods.and_then(decode_mods) {
        Some(theirs) if ss2_ui::coop_addr::is_refused_for_mods(&reason) => {
            let own: Vec<ModFacts> = (own_mods().into_iter())
                .map(|(id, name, content)| (mod_text(&id), mod_text(&name), content))
                .collect();
            ss2_ui::coop_addr::mods_facts(&own, &theirs)
        }
        _ => reason,
    }
}

/// Whether a host whose handshake or LAN answer says `theirs` plays with other mods than we do (T13-006): the player is told
/// before the join, not after the host's refusal.
pub fn mods_differ(theirs: u64) -> bool {
    theirs != mod_hash()
}

/// A monotonic microsecond clock.
pub struct AppClock {
    start: Instant,
    /// T08-025e: a recording's own time, and when it last went on: it stands while nothing is played, and runs faster with it.
    played: Option<(u64, Instant)>,
    /// T08-116: a test that plays host and guest in one process keeps the time itself.
    #[cfg(test)]
    manual: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
}

impl AppClock {
    /// A clock starting at zero now.
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            played: None,
            #[cfg(test)]
            manual: None,
        }
    }

    /// The clock of a recording: it goes on with what is played ([`Self::play`], [`Self::wait`]).
    pub(crate) fn of_a_recording() -> Self {
        Self {
            played: Some((0, Instant::now())),
            ..Self::new()
        }
    }

    /// `dt` seconds of a recording were played; no other clock is moved.
    pub(crate) fn play(&mut self, dt: f32) {
        if let Some((now, at)) = &mut self.played {
            *now += (f64::from(dt.max(0.0)) * 1e6) as u64;
            *at = Instant::now();
        }
    }

    /// A recording waits (for a level that loads): the real time goes by, a tenth of a second at most.
    pub(crate) fn wait(&mut self) {
        if let Some((_, at)) = &self.played {
            self.play(at.elapsed().as_secs_f32().min(0.1));
        }
    }

    /// A clock that shows what the test sets.
    #[cfg(test)]
    pub fn manual(now_us: std::sync::Arc<std::sync::atomic::AtomicU64>) -> Self {
        Self {
            start: Instant::now(),
            played: None,
            manual: Some(now_us),
        }
    }

    /// Microseconds since [`AppClock::new`].
    pub fn now_us(&self) -> u64 {
        #[cfg(test)]
        if let Some(now) = &self.manual {
            return now.load(std::sync::atomic::Ordering::Relaxed);
        }
        if let Some((now, _)) = self.played {
            return now;
        }
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }
}

impl Default for AppClock {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The host adapter.
// ---------------------------------------------------------------------------------------------------------------

/// How many refusals for other mods the log tells of (T13-041); the next one says that the rest is not told.
const MAX_MOD_REFUSALS_LOGGED: u32 = 5;

/// The log lines for `refused` more addresses that were refused because their mods are not `ours`, after `logged` were told: none
/// once the limit is reached, and the line that says so when it is. No address, no name: the log says no more of a guest than it
/// does elsewhere.
fn mod_refusal_lines(logged: &mut u32, refused: u32, ours: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let playing = if ours.is_empty() {
        "no mod".to_owned()
    } else {
        ours.join(", ")
    };
    for _ in 0..refused {
        if *logged >= MAX_MOD_REFUSALS_LOGGED {
            break;
        }
        *logged += 1;
        lines.push(format!(
            "co-op: a guest was refused: its mods are not the ones this game plays with ({playing})"
        ));
        if *logged == MAX_MOD_REFUSALS_LOGGED {
            lines.push(
                "co-op: more guests with other mods will be refused; they are not logged further"
                    .to_owned(),
            );
        }
    }
    lines
}

/// A [`HostEndpoint`] as a [`HostLink`].
pub struct NetHostLink<T: Transport> {
    ep: HostEndpoint<T>,
    /// How many refusals for other mods were told in the log ([`MAX_MOD_REFUSALS_LOGGED`]).
    mod_refusals_logged: u32,
    /// The wrong passwords not told of yet, and when the log last did (T08-184).
    wrong_passwords: u32,
    told_us: Option<u64>,
}

impl<T: Transport> NetHostLink<T> {
    /// Wraps an endpoint.
    pub fn new(ep: HostEndpoint<T>) -> Self {
        Self {
            ep,
            mod_refusals_logged: 0,
            wrong_passwords: 0,
            told_us: None,
        }
    }

    /// The endpoint.
    pub fn endpoint(&self) -> &HostEndpoint<T> {
        &self.ep
    }
}

impl<T: Transport> HostLink for NetHostLink<T> {
    fn poll(&mut self, now_us: u64) -> Vec<HostLinkEvent> {
        let events = self.ep.poll(now_us);
        let refused = self.ep.take_mod_refusals();
        if refused > 0 {
            for line in mod_refusal_lines(&mut self.mod_refusals_logged, refused, &mod_names()) {
                tracing::warn!("{line}");
            }
        }
        // T08-184: whoever runs a server sees that somebody guesses, in a line a minute at most.
        let wrong = self
            .wrong_passwords
            .saturating_add(self.ep.take_wrong_passwords());
        self.wrong_passwords = wrong;
        if wrong > 0 && (self.told_us).is_none_or(|at| now_us.saturating_sub(at) >= 60_000_000) {
            tracing::warn!("co-op: {wrong} wrong password(s) since the last such line");
            (self.wrong_passwords, self.told_us) = (0, Some(now_us));
        }
        events
            .into_iter()
            .map(|e| match e {
                HostEvent::Joined { slot, name } => HostLinkEvent::Joined { slot, name },
                HostEvent::Left { slot } => HostLinkEvent::Left { slot },
                HostEvent::Ready { slot, stamp } => HostLinkEvent::Ready { slot, stamp },
                HostEvent::Said { slot, bytes } => HostLinkEvent::Said { slot, bytes },
                HostEvent::Input { slot, tick, bytes } => {
                    HostLinkEvent::Input { slot, tick, bytes }
                }
                HostEvent::LateInput { slot, tick, bytes } => {
                    HostLinkEvent::LateInput { slot, tick, bytes }
                }
                // The endpoint sends the client a full snapshot by itself.
                HostEvent::Rejoined { slot } => HostLinkEvent::Rejoined { slot },
            })
            .collect()
    }

    fn send_snapshot(&mut self, slot: u8, tick: u32, acked_input_tick: u32, bytes: &[u8]) {
        self.ep.send_snapshot(slot, tick, acked_input_tick, bytes);
    }

    fn takes_snapshot(&self, slot: u8) -> bool {
        self.ep.takes_snapshot(slot)
    }

    fn acked_snapshots(&self, slot: u8) -> Vec<u32> {
        self.ep.acked_snapshot_ticks(slot)
    }

    fn send_event(&mut self, bytes: &[u8]) {
        self.ep.send_event(bytes);
    }

    fn words(&self) -> Vec<(u8, Option<u32>)> {
        self.ep.words().collect()
    }

    fn set_word(&mut self, word: u32) {
        self.ep.set_word(word);
    }

    fn kick(&mut self, slot: u8, reason: &str) {
        self.ep.kick(slot, reason);
    }

    fn origin(&self, slot: u8) -> Option<std::net::IpAddr> {
        self.ep.origin(slot)
    }

    fn flush(&mut self, now_us: u64) {
        self.ep.flush(now_us);
    }

    fn set_tick(&mut self, next_tick: u32) {
        self.ep.set_tick(next_tick);
    }

    fn reset_baselines(&mut self) {
        self.ep.reset_snapshot_baselines();
    }

    fn reset_baseline(&mut self, slot: u8) {
        self.ep.reset_snapshot_baseline(slot);
    }

    fn shutdown(&mut self, now_us: u64) {
        self.ep.shutdown();
        self.ep.flush(now_us);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The client adapter.
// ---------------------------------------------------------------------------------------------------------------

/// A [`ClientEndpoint`] as a [`ClientLink`], with the tick conversion described in the module docs.
pub struct NetClientLink<T: Transport> {
    ep: ClientEndpoint<T>,
    /// T08-025b: the recording that is made of this game, or that is played in place of the network (then `ep` is left alone).
    tape: Tape,
    now_us: u64,
    /// The latest snapshot: (host tick, local arrival time).
    last_snapshot: Option<(u32, u64)>,
    /// The last wire label used.
    last_wire: u32,
    /// (runtime tick, wire tick) of the inputs not yet acknowledged.
    sent: VecDeque<(u32, u32)>,
    /// T08-123: the render time as it runs, not as it is found afresh each frame.
    render_clock: RenderSlew,
    /// The render time of this frame, found at the last poll.
    render_time: Option<u64>,
    /// T08-147: when this link was polled last, and the host tick it then expected the host to be at.
    polled_us: u64,
    expected_then: Option<u64>,
    /// T08-147: the margin the inputs are sent ahead of the host's tick, in ticks, found from the line's jitter.
    lead: u64,
    /// When the margin last rose or fell.
    lead_moved_us: u64,
    /// Ticks to leave out of the stream because the labels jumped ahead (see [`NetClientLink::send_input`]).
    pay_folds: u32,
    /// Ticks to leave out of the stream to bring the labels down after the margin fell (they only drift down by folding).
    fall_folds: u32,
    /// What the ticks that were left out asked for once, for the next input that is sent.
    carried: Carried,
    /// T08-150: the time of the frame whose jump made `pay_folds`: only the ticks that frame still runs are left out (a hitch's
    /// catch-up, which the host has stood through already); a tick of a later frame is its own.
    pay_at_us: u64,
    /// T08-150: for each snapshot of the last [`CLOCK_WINDOW_US`]: when it was read here, and the host time of its tick less that.
    offsets: VecDeque<(u64, i64)>,
    /// How many snapshots in a row showed the host's clock far behind the best of the window.
    low_offsets: u8,
}

/// What a link has to do with a recording.
#[derive(Default)]
enum Tape {
    #[default]
    None,
    Made(Box<Recorder>),
    Played(Box<Player>),
}

/// T08-147: the one-shot things of inputs that were not sent (folded into the label before), for the next one that is.
#[derive(Clone, Copy, Debug, Default)]
struct Carried {
    pressed: u16,
    buttons: u16,
    fire_seq: u8,
}

impl Carried {
    fn note(&mut self, bytes: &[u8]) {
        if let Some(input) = crate::coop_runtime::decode_input(bytes) {
            self.pressed |= input.pressed;
            self.buttons |= input.buttons & crate::coop_runtime::ONE_THING;
            if input.fire_seq != 0 {
                self.fire_seq = input.fire_seq;
            }
        }
    }

    /// `bytes` with what was carried put in, or `None` when nothing was.
    fn put_in(&mut self, bytes: &[u8]) -> Option<[u8; crate::coop_runtime::NET_INPUT_BYTES]> {
        if self.pressed == 0 && self.buttons == 0 && self.fire_seq == 0 {
            return None;
        }
        let carried = std::mem::take(self);
        let mut input = crate::coop_runtime::decode_input(bytes)?;
        input.pressed |= carried.pressed;
        input.buttons |= carried.buttons;
        if input.fire_seq == 0 {
            input.fire_seq = carried.fire_seq;
        }
        Some(crate::coop_runtime::encode_input(&input))
    }
}

impl<T: Transport> NetClientLink<T> {
    /// Wraps an endpoint that is already connecting.
    pub fn new(ep: ClientEndpoint<T>) -> Self {
        Self {
            ep,
            tape: Tape::None,
            now_us: 0,
            last_snapshot: None,
            last_wire: 0,
            sent: VecDeque::new(),
            render_clock: RenderSlew::default(),
            render_time: None,
            polled_us: 0,
            expected_then: None,
            lead: INPUT_LEAD_TICKS,
            lead_moved_us: 0,
            pay_folds: 0,
            fall_folds: 0,
            carried: Carried::default(),
            pay_at_us: 0,
            offsets: VecDeque::new(),
            low_offsets: 0,
        }
    }

    /// Records this game from now on (T08-025b).
    pub(crate) fn record(&mut self, recorder: Recorder) {
        self.tape = Tape::Made(Box::new(recorder));
    }

    /// Plays `player` in place of the network from now on (T08-025b).
    pub(crate) fn play(&mut self, player: Player) {
        self.tape = Tape::Played(Box::new(player));
    }

    /// The recording this link plays.
    pub(crate) fn played(&self) -> Option<&Player> {
        match &self.tape {
            Tape::Played(player) => Some(player),
            _ => None,
        }
    }

    /// What a recording says for this frame.
    fn poll_recording(&mut self, now_us: u64) -> Option<Vec<ClientLinkEvent>> {
        let Tape::Played(player) = &mut self.tape else {
            return None;
        };
        let events = player.poll();
        for event in &events {
            match event {
                ClientLinkEvent::Connected { .. } => {
                    self.last_snapshot = None;
                    self.render_clock.reset();
                }
                ClientLinkEvent::Snapshot { tick, .. } => {
                    self.last_snapshot = Some((*tick, now_us));
                }
                _ => {}
            }
        }
        self.render_time = self
            .found_render_time_us()
            .map(|found| self.render_clock.update(now_us, found));
        Some(events)
    }

    /// The endpoint.
    pub fn endpoint(&self) -> &ClientEndpoint<T> {
        &self.ep
    }

    /// T08-147: how many ticks ahead of the host's the inputs are labelled now: [`INPUT_LEAD_TICKS`] on a quiet line, up to
    /// [`MAX_INPUT_LEAD_TICKS`] when the snapshots and the round trips vary much. A late input is of use only for what it
    /// pressed, so the margin covers the jitter (twice and a half the mean spread, and two ticks); it rises at once and falls
    /// a tick a second. The host takes the shot of a late input from the view the client named, so a larger margin costs
    /// the guest nothing he can see (his own body is predicted), only that his shots and presses reach the host up to 83 ms
    /// later than before, which counts against the host's rewind window of 30 ticks (`MAX_REWIND_TICKS` of the game's
    /// co-op prediction).
    #[must_use]
    pub fn lead_ticks(&self) -> u64 {
        self.lead
    }

    /// Finds the margin for the line as it is now.
    fn update_lead(&mut self) {
        let tick_us = 1_000_000 / u64::from(TICK_HZ);
        let jitter = self.ep.link_jitter_us();
        let wanted =
            (2 + (jitter * 5 / 2).div_ceil(tick_us)).clamp(INPUT_LEAD_TICKS, MAX_INPUT_LEAD_TICKS);
        if wanted >= self.lead {
            if wanted > self.lead {
                self.lead_moved_us = self.now_us;
            }
            self.lead = wanted;
        } else if self.now_us.saturating_sub(self.lead_moved_us) >= LEAD_FALL_EVERY_US {
            self.lead -= 1;
            self.lead_moved_us = self.now_us;
            // The labels sit at the old margin and only come down when a tick is left out of them.
            self.fall_folds = (self.fall_folds + 1).min(4);
        }
    }

    /// The host tick an input sent now will meet, or `None` before the first snapshot.
    ///
    /// T08-150: from the host's clock as the best snapshot of the last seconds shows it, not as the newest one does: each
    /// snapshot is read at the next frame of this machine, so the newest moved the estimate by up to a frame (a whole tick on a
    /// phone's 60 frames a second) from one snapshot to the next, and every tick it went up the labels jumped.
    fn expected_host_tick(&self) -> Option<u64> {
        let offset = self.offsets.iter().map(|o| o.1).max()?;
        let host_us = self.now_us as i64 + offset + self.ep.rtt_us().unwrap_or(0) as i64;
        Some(u64::try_from(host_us).unwrap_or(0) * u64::from(TICK_HZ) / 1_000_000)
    }

    /// Whether an event of host tick `tick` is a sound or a spark of more than [`OLD_TICKS`] ago (T08-189). Events wait for a
    /// line that stands still and come all at once when it is back: a fight of some seconds would be heard in one moment.
    fn is_over(&self, tick: u32, bytes: &[u8]) -> bool {
        self.expected_host_tick()
            .is_some_and(|now| u64::from(tick) + OLD_TICKS < now)
            && NetEvent::decode(bytes).is_some_and(|e| e.is_of_the_moment())
    }

    /// Note that the snapshot of host tick `tick` was read here at `at_us` ([`Self::expected_host_tick`]).
    fn note_offset(&mut self, tick: u32, at_us: u64) {
        let offset = ss2_game::play::coop_predict::tick_time_us(tick) as i64 - at_us as i64;
        let best = self.offsets.iter().map(|o| o.1).max();
        if best.is_some_and(|b| offset + CLOCK_STEP_US < b) {
            self.low_offsets += 1;
            if self.low_offsets >= 5 {
                self.offsets.clear();
                self.low_offsets = 0;
            }
        } else {
            self.low_offsets = 0;
        }
        self.offsets.push_back((at_us, offset));
        while self
            .offsets
            .front()
            .is_some_and(|o| at_us.saturating_sub(o.0) > CLOCK_WINDOW_US)
        {
            self.offsets.pop_front();
        }
    }

    /// The host time the other players are drawn at, in the tick clock of [`ss2_game::play::coop_predict::tick_time_us`]:
    /// the newest snapshot's tick plus the time since it arrived, minus the interpolation delay. `None` before the first snapshot.
    ///
    /// T08-123: that time, as found each frame, moves by the jitter at once (a late snapshot, a delay that rises), and a
    /// running enemy stepped a metre in one frame; it is made to run evenly ([`RenderSlew`]), and a shot is judged
    /// against the same time.
    pub fn render_time_us(&self) -> Option<u64> {
        self.render_time
    }

    /// How far the even render time is from the one found afresh this frame, microseconds (positive: the clock is behind
    /// what it would be); a diagnostic of the co-op tools.
    #[must_use]
    pub fn render_backlog_us(&self) -> Option<i64> {
        let found = self.found_render_time_us()?;
        Some(found as i64 - self.render_time? as i64)
    }

    /// The render time as found now, before it is made even.
    fn found_render_time_us(&self) -> Option<u64> {
        let (tick, at) = self.last_snapshot?;
        let since = self.now_us.saturating_sub(at);
        let newest = ss2_game::play::coop_predict::tick_time_us(tick) + since;
        Some(newest.saturating_sub(self.ep.interpolation_delay_us()))
    }

    /// Microseconds since the newest snapshot arrived; `None` before the first one.
    pub fn snapshot_age_us(&self) -> Option<u64> {
        let (_, at) = self.last_snapshot?;
        Some(self.now_us.saturating_sub(at))
    }

    /// While the seat is being won back: how much longer it will be tried, in microseconds.
    pub fn reconnect_left_us(&self) -> Option<u64> {
        self.ep.reconnect_left_us(self.now_us)
    }

    /// Microseconds since anything at all came from the host.
    pub fn silence_us(&self) -> u64 {
        self.ep.silence_us(self.now_us)
    }

    /// When the snapshot of host tick `tick`, read now, arrived. After a hitch of this machine (`gap_us` since the last poll)
    /// the snapshots read at once waited in the socket, some from the start of it, and the host sends none to a guest who
    /// does not answer: reading them as arrived just now makes the host's clock run behind by what the hitch was, and the
    /// inputs sent after it are labelled for ticks that are over (T08-147). The time is put back by what the host's tick, run
    /// on from where it was thought to be before the hitch, says it was behind.
    fn arrived_at(&self, tick: u32, gap_us: u64) -> u64 {
        let now = self.now_us;
        let (Some(was), true) = (self.expected_then, gap_us > STALL_US && self.polled_us != 0)
        else {
            return now;
        };
        let rate = u64::from(TICK_HZ);
        let rtt = self.ep.rtt_us().unwrap_or(0) * rate / 1_000_000;
        let run_on = was + gap_us * rate / 1_000_000;
        let behind = run_on.saturating_sub(u64::from(tick) + rtt);
        now.saturating_sub((behind * 1_000_000 / rate).min(gap_us))
    }

    /// The runtime tick that wire tick `acked` stands for (everything up to it is acknowledged).
    fn runtime_ack(&mut self, acked: u32) -> u32 {
        let mut out = 0;
        while let Some(&(rt, wire)) = self.sent.front() {
            if wire > acked {
                break;
            }
            out = rt;
            self.sent.pop_front();
        }
        out
    }
}

impl<T: Transport> ClientLink for NetClientLink<T> {
    fn poll(&mut self, now_us: u64) -> Vec<ClientLinkEvent> {
        self.now_us = now_us;
        if let Some(events) = self.poll_recording(now_us) {
            return events;
        }
        let gap_us = now_us.saturating_sub(self.polled_us);
        let events = self.ep.poll(now_us);
        let mut out = Vec::with_capacity(events.len());
        for e in events {
            out.push(match e {
                // The endpoint is winning its seat back; the loop sees Connected or Disconnected next.
                ClientEvent::Reconnecting => continue,
                ClientEvent::AnotherHost => ClientLinkEvent::AnotherHost,
                ClientEvent::Connected { slot } => {
                    // A new session (first, or after a drop): input ticks are counted from the host's snapshots
                    // again, which may have started over.
                    self.last_snapshot = None;
                    self.offsets.clear();
                    self.last_wire = 0;
                    self.sent.clear();
                    self.render_clock.reset();
                    ClientLinkEvent::Connected { slot }
                }
                ClientEvent::Refused { reason } => ClientLinkEvent::Refused {
                    reason: refusal(reason, self.ep.host_mods()),
                },
                ClientEvent::Disconnected { reason } => ClientLinkEvent::Disconnected { reason },
                ClientEvent::Event { tick, bytes } => {
                    if self.is_over(tick, &bytes) {
                        continue;
                    }
                    ClientLinkEvent::Event { bytes }
                }
                ClientEvent::Snapshot {
                    tick,
                    acked_input_tick,
                    bytes,
                } => {
                    let at = self.arrived_at(tick, gap_us);
                    self.last_snapshot = Some((tick, at));
                    self.note_offset(tick, at);
                    ClientLinkEvent::Snapshot {
                        tick,
                        acked_input_tick: self.runtime_ack(acked_input_tick),
                        bytes,
                    }
                }
            });
        }
        self.render_time = self
            .found_render_time_us()
            .map(|found| self.render_clock.update(now_us, found));
        self.update_lead();
        self.polled_us = now_us;
        self.expected_then = self.expected_host_tick();
        if let Tape::Made(recorder) = &mut self.tape {
            recorder.heard(&out, self.ep.host_word());
        }
        out
    }

    fn recorded_step(&mut self) -> Option<crate::coop_tape::Next> {
        match &mut self.tape {
            Tape::Played(player) => Some(player.step()),
            _ => None,
        }
    }

    fn send_input(&mut self, tick: u32, bytes: &[u8]) {
        match &mut self.tape {
            Tape::Played(_) => return,
            Tape::Made(recorder) => recorder.stepped(tick, bytes),
            Tape::None => {}
        }
        let Some(expected) = self.expected_host_tick() else {
            // No host tick known yet: nothing is sent, and the input counts as acknowledged at once.
            // No snapshot yet: nothing to aim at. Only the latest are remembered (the host may take long).
            self.sent.push_back((tick, 0));
            while self.sent.len() > MAX_UNSENT {
                self.sent.pop_front();
            }
            return;
        };
        let target = expected + self.lead;
        if u64::from(self.last_wire) > target + RESTART_TICKS {
            // The host stood still, or a snapshot's tick was wrong: from what the host's tick is now.
            self.last_wire = 0;
            self.sent.clear();
            self.pay_folds = 0;
            self.fall_folds = 0;
        }
        let next = u64::from(self.last_wire) + 1;
        // T08-147: the label jumps ahead when this machine fell behind the host's clock (a hitch of a frame, a snapshot that
        // came early, a margin that rose): the host plays the ticks in between with what the player held, so as many of
        // the ticks this machine runs to catch up are not sent. Both then moved the body the same distance; before, the
        // host walked on for the hitch and the guest ran 5 ticks, 0.5 to 1 m apart after 200 ms and 3 m after 2 s.
        let jumped = self.last_wire != 0 && target >= next + JUMP_MIN_TICKS;
        if jumped {
            let held = (target - next).min(u64::from(REPEAT_HELD_TICKS)) as u32;
            self.pay_folds = (self.pay_folds + held).min(REPEAT_HELD_TICKS);
            self.pay_at_us = self.now_us;
        }
        if self.pay_at_us != self.now_us {
            // T08-150: what the host stood through on its held keys is what this machine runs on in the same frame to catch up.
            // A tick of a later frame is left out of the stream only by the margin falling: leaving it out for the jump would
            // put the labels behind the host's clock again, which is a jump again, and so on for ever (the host then stood a
            // tick in every other one, and the guest was corrected at most snapshots).
            self.pay_folds = 0;
        }
        let ahead = next > target;
        let pay = !jumped && self.pay_folds > 0;
        let fall = !jumped && !pay && ahead && self.fall_folds > 0;
        if pay || fall || next > target + MAX_AHEAD_TICKS {
            // Not sent: this tick is folded into the previous label. What it pressed is not lost with it: the next input
            // that is sent carries it.
            if pay {
                self.pay_folds -= 1;
            } else if fall {
                self.fall_folds -= 1;
            }
            self.carried.note(bytes);
            self.sent.push_back((tick, self.last_wire));
            return;
        }
        // The first label (of a session, or after the host stood still) is the host's own tick too.
        let anew = self.last_wire == 0;
        let label = if jumped || anew { target } else { next };
        let wire = u32::try_from(label.max(next)).unwrap_or(u32::MAX);
        self.last_wire = wire;
        self.sent.push_back((tick, wire));
        match self.carried.put_in(bytes) {
            Some(merged) => self.ep.send_input(wire, &merged),
            None => self.ep.send_input(wire, bytes),
        }
    }

    fn disconnect(&mut self) {
        if self.played().is_none() {
            self.ep.disconnect();
        }
    }

    fn flush(&mut self, now_us: u64) {
        if self.played().is_none() {
            self.ep.flush(now_us);
        }
    }

    fn set_word(&mut self, word: u32) {
        self.ep.set_word(word);
    }

    fn host_word(&self) -> Option<u32> {
        match self.played() {
            Some(player) => player.word(),
            None => self.ep.host_word(),
        }
    }

    fn say(&mut self, text: &str) -> bool {
        self.played().is_none() && self.ep.say(text.as_bytes())
    }

    fn set_ready(&mut self, stamp: Option<u32>) {
        self.ep.set_ready(stamp);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Construction and the per-frame drivers.
// ---------------------------------------------------------------------------------------------------------------

/// The address a hosted game listens on: every interface. The unit tests talk to themselves and listen on loopback
/// only, so that a firewall has nothing to ask about.
pub(crate) const LISTEN: Ipv4Addr = if cfg!(test) {
    Ipv4Addr::LOCALHOST
} else {
    Ipv4Addr::UNSPECIFIED
};

/// The socket of a client that joins `remote`: on loopback only in the unit tests, as [`LISTEN`].
fn client_socket(remote: SocketAddr) -> std::io::Result<UdpTransport> {
    if cfg!(test) && remote.is_ipv4() && remote.ip().is_loopback() {
        UdpTransport::bind((LISTEN, 0))
    } else {
        UdpTransport::bind_for(remote)
    }
}

/// The host's runtime over UDP on `0.0.0.0:port` (`0` picks a free port).
///
/// # Errors
/// The port could not be bound.
pub fn udp_host(port: u16) -> Result<HostRuntime<NetHostLink<UdpTransport>>, String> {
    let transport = UdpTransport::bind((LISTEN, port))
        .map_err(|e| format!("--host: cannot listen on UDP port {port}: {e}"))?;
    Ok(host_over(transport))
}

/// A host runtime over any transport (the tests use the loopback and impaired sockets).
pub fn host_over<T: Transport>(transport: T) -> HostRuntime<NetHostLink<T>> {
    host_with(transport, "")
}

/// [`host_over`] that asks those who join for `password` (T08-090), unless it is empty.
pub fn host_with<T: Transport>(transport: T, password: &str) -> HostRuntime<NetHostLink<T>> {
    host_for(transport, password, max_players())
}

/// [`host_with`] and `seats`, the host's own included.
pub(crate) fn host_for<T: Transport>(
    transport: T,
    password: &str,
    seats: u8,
) -> HostRuntime<NetHostLink<T>> {
    let mut cfg = HostConfig::new(handshake());
    cfg.max_players = seats;
    cfg.tick_hz = TICK_HZ;
    cfg.mod_hash = mod_hash();
    cfg.mods = encode_mods(&own_mods());
    cfg.password = (!password.is_empty()).then(|| password.as_bytes().to_vec());
    HostRuntime::new(NetHostLink::new(HostEndpoint::new(transport, cfg)))
}

/// The address to join among those a name resolved to (T08-145). A host listens on IPv4 (`0.0.0.0`) and `localhost` or a name with an
/// AAAA record may give `::1` or an IPv6 address first, which no host answers: an IPv4 address wins, the first one otherwise.
pub(crate) fn prefer_ipv4(found: &[SocketAddr]) -> Option<SocketAddr> {
    found
        .iter()
        .find(|a| a.is_ipv4())
        .or(found.first())
        .copied()
}

/// The address `addr` (`HOST:PORT`) stands for, resolved here and now (it may take a while on a slow resolver; the menu's join
/// resolves on a thread, [`crate::coop_resolve`]).
///
/// # Errors
/// The address does not resolve.
fn resolve_now(addr: &str) -> Result<SocketAddr, String> {
    let found: Vec<SocketAddr> = addr
        .to_socket_addrs()
        .map_err(|e| format!("--connect: cannot resolve {addr:?}: {e}"))?
        .collect();
    prefer_ipv4(&found).ok_or_else(|| format!("--connect: {addr:?} has no address"))
}

/// The client's runtime joining the host at `addr` (`HOST:PORT`).
///
/// # Errors
/// The address does not resolve or no socket could be opened.
pub fn udp_client(
    addr: &str,
    name: &str,
    now_us: u64,
) -> Result<ClientRuntime<NetClientLink<UdpTransport>>, String> {
    let remote = resolve_now(addr)?;
    let mut transport =
        client_socket(remote).map_err(|e| format!("--connect: cannot open a UDP socket: {e}"))?;
    let server = transport.connect_to(remote);
    Ok(client_over(transport, server, name, now_us))
}

/// [`udp_host`] with `seats` and the transport `--bad-network` asks for (T08-044), open to a TCP tunnel too (T08-086).
///
/// # Errors
/// The port could not be bound.
pub fn app_host(
    port: u16,
    password: &str,
    seats: u8,
) -> Result<HostRuntime<NetHostLink<AppTransport>>, String> {
    let udp = UdpTransport::bind((LISTEN, port))
        .map_err(|e| format!("--host: cannot listen on UDP port {port}: {e}"))?;
    // T08-086: a tunnel program on this PC (`ngrok tcp PORT`) connects here. Without it the game goes on over UDP.
    let tcp = udp
        .local_addr()
        .and_then(|a| TcpHost::bind(a.port()))
        .map_err(|e| tracing::warn!(error = %e, "co-op: no TCP tunnel into this game"));
    let socket = match tcp {
        Ok(tcp) => Socket::Host(udp, tcp),
        Err(()) => Socket::Udp(udp),
    };
    Ok(host_for(AppTransport::new(socket), password, seats))
}

/// [`udp_client`] with the transport `--bad-network` asks for (T08-044); a `tcp://HOST:PORT` address goes through a tunnel.
///
/// # Errors
/// The address does not resolve or no socket could be opened.
pub fn app_client(
    addr: &str,
    name: &str,
    password: &str,
    now_us: u64,
) -> Result<ClientRuntime<NetClientLink<AppTransport>>, String> {
    if let Some(file) = addr.strip_prefix(crate::coop_tape::ADDRESS) {
        return played(Path::new(file), now_us);
    }
    if let Some(target) = ss2_ui::coop_addr::tunnel_target(addr) {
        let transport = AppTransport::new(Socket::Tunnel(TcpClient::connect(target)));
        return Ok(client_with(
            transport,
            TcpClient::SERVER,
            name,
            password,
            now_us,
        ));
    }
    app_client_at(resolve_now(addr)?, name, password, now_us)
}

/// [`app_client`] for a host whose address is known (the menu's join looks a name up on a thread first, T08-145). The connection's
/// clock starts here, so a slow lookup does not use up the time the host has to answer.
///
/// # Errors
/// No socket could be opened.
pub fn app_client_at(
    remote: SocketAddr,
    name: &str,
    password: &str,
    now_us: u64,
) -> Result<ClientRuntime<NetClientLink<AppTransport>>, String> {
    let mut udp =
        client_socket(remote).map_err(|e| format!("--connect: cannot open a UDP socket: {e}"))?;
    let server = udp.connect_to(remote);
    Ok(client_with(
        AppTransport::new(Socket::Udp(udp)),
        server,
        name,
        password,
        now_us,
    ))
}

/// The client's runtime that plays the recording `file` (T08-025b). No packet is sent to anybody: the socket the endpoint is made
/// with talks to itself and is never read.
fn played(file: &Path, now_us: u64) -> Result<ClientRuntime<NetClientLink<AppTransport>>, String> {
    let player = Player::open(file)?;
    let mut udp = UdpTransport::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| format!("--replay: cannot open a UDP socket: {e}"))?;
    let itself = udp
        .local_addr()
        .map_err(|e| format!("--replay: the socket has no address: {e}"))?;
    let server = udp.connect_to(itself);
    let transport = AppTransport::new(Socket::Udp(udp));
    let mut rt = client_with(transport, server, player.name(), "", now_us);
    rt.link_mut().play(player);
    Ok(rt)
}

/// A client runtime over any transport (the tests use the loopback).
pub fn client_over<T: Transport>(
    transport: T,
    server: PeerId,
    name: &str,
    now_us: u64,
) -> ClientRuntime<NetClientLink<T>> {
    client_with(transport, server, name, "", now_us)
}

/// [`client_over`] that gives `password` (T08-090).
pub fn client_with<T: Transport>(
    transport: T,
    server: PeerId,
    name: &str,
    password: &str,
    now_us: u64,
) -> ClientRuntime<NetClientLink<T>> {
    let mut cfg = ClientConfig::new(handshake(), name);
    cfg.password = password.as_bytes().to_vec();
    cfg.mod_hash = mod_hash();
    cfg.reconnect = Some(ss2_net::reconnect::BackoffPolicy {
        max_wait_us: RECONNECT_MAX_WAIT_US,
        // The time is the limit.
        max_attempts: u32::MAX,
        give_up_after_us: RECONNECT_GIVE_UP_US,
        ..ss2_net::reconnect::BackoffPolicy::default()
    });
    ClientRuntime::new(NetClientLink::new(ClientEndpoint::connect(
        transport, server, cfg, now_us,
    )))
}

/// One host frame: what `app.rs` calls instead of stepping the session itself when the run is a host.
pub fn host_frame<T: Transport, G: CoopHost>(
    rt: &mut HostRuntime<NetHostLink<T>>,
    clock: &AppClock,
    game: &mut G,
    local: &NetInput,
    dt: f32,
) {
    rt.frame(game, local, dt, clock.now_us());
}

/// One client frame: what `app.rs` calls instead of stepping the session itself when the run is a client.
pub fn client_frame<T: Transport, G: CoopReplica>(
    rt: &mut ClientRuntime<NetClientLink<T>>,
    clock: &AppClock,
    game: &mut G,
    local: &NetInput,
    dt: f32,
) {
    rt.frame(game, local, dt, clock.now_us());
}

#[cfg(test)]
#[path = "coop_net_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "coop_net_udp_tests.rs"]
mod udp_tests;

#[cfg(test)]
#[path = "coop_desync_tests.rs"]
mod desync_tests;

#[cfg(test)]
#[path = "coop_real_level_tests.rs"]
mod real_level_tests;

#[cfg(test)]
#[path = "coop_coverage_tests.rs"]
mod coverage_tests;

#[cfg(test)]
#[path = "coop_prediction_tests.rs"]
mod prediction_tests;

#[cfg(test)]
#[path = "coop_guest_sight_tests.rs"]
mod guest_sight_tests;

#[cfg(test)]
#[path = "coop_level_change_tests.rs"]
mod level_change_tests;

#[cfg(test)]
#[path = "coop_multi_tests.rs"]
mod multi_tests;

#[cfg(test)]
#[path = "coop_poor_link_tests.rs"]
mod poor_link_tests;
