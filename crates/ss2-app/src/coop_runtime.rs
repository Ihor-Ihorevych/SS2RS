//! The co-op loops of the app (T08-040): the host's fixed-tick loop and the client's predict-and-apply loop.
//!
//! Both are written against two small links ([`HostLink`], [`ClientLink`]) that mirror the transport endpoints, and
//! against the game traits of `ss2_game::coop` ([`CoopHost`], [`CoopReplica`]). Neither opens a socket or reads a
//! clock: the app passes the frame time `dt` and a monotonic `now_us`, so the loops are tested with fakes.
//!
//! The level travels on the command line: the host starts with `--level NAME --host`, a client joins with the same
//! `--level NAME --connect IP:PORT`. Slot 0 is the host's own player.

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;

use ss2_game::coop::{
    CoopHost, CoopReplica, NetInput, PlayerSlot, SNAPSHOT_HZ, TICK_HZ, held, pressed,
};
use ss2_game::play::PlayInput;

/// The port a host listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 25600;

/// The most ticks one frame may run to catch up; beyond it the lost time is dropped (a stall, not a stream).
const MAX_CATCH_UP: u32 = 5;

/// The most inputs of one remote player kept waiting; older ones are merged away so a late burst cannot lag them.
const MAX_QUEUED_INPUTS: usize = 6;

/// What this process does in a co-op game, from the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoopRole {
    /// `--host [PORT]`: run the authoritative game and accept clients.
    Host {
        /// The UDP port to listen on.
        port: u16,
    },
    /// `--connect HOST[:PORT]`: join a host.
    Client {
        /// The host's address, `HOST:PORT` (the default port is added when none was given).
        addr: String,
    },
}

/// The co-op part of the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoopArgs {
    /// Host or client.
    pub role: CoopRole,
    /// The name this player goes by.
    pub name: String,
}

static LAUNCH: OnceLock<CoopArgs> = OnceLock::new();

/// Remember the co-op arguments of this run (once, at start-up).
pub fn set_launch_args(args: CoopArgs) {
    let _ = LAUNCH.set(args);
}

/// The co-op arguments of this run; `None` for a single-player run.
pub fn launch_args() -> Option<&'static CoopArgs> {
    LAUNCH.get()
}

/// Takes `--host [PORT]` and `--name NAME` out of `args` and returns what is left; `--connect` stays for the
/// shared launch options. `Ok(None)` when no co-op flag is there.
///
/// # Errors
/// A bad port, a missing name, `--host` with `--connect`, or a flag given twice.
pub fn extract_args(args: Vec<String>) -> Result<(Option<CoopArgs>, Vec<String>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut host: Option<u16> = None;
    let mut name: Option<String> = None;
    let mut connect: Option<String> = None;
    let mut words = args.into_iter().peekable();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--host" => {
                if host.is_some() {
                    return Err("--host was given twice".into());
                }
                let port = match words.next_if(|n| !n.starts_with("--")) {
                    Some(text) => text
                        .parse::<u16>()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or_else(|| format!("--host: {text:?} is not a port from 1 to 65535"))?,
                    None => DEFAULT_PORT,
                };
                host = Some(port);
            }
            "--name" => {
                let value = words
                    .next_if(|n| !n.starts_with("--"))
                    .filter(|n| !n.is_empty())
                    .ok_or("--name needs a player name")?;
                if name.replace(value).is_some() {
                    return Err("--name was given twice".into());
                }
            }
            _ => {
                if word == "--connect" {
                    connect = words.peek().cloned();
                } else if let Some(v) = word.strip_prefix("--connect=") {
                    connect = Some(v.to_owned());
                }
                rest.push(word);
            }
        }
    }
    let name = name.unwrap_or_else(|| "Sam".to_owned());
    let role = match (host, connect) {
        (Some(_), Some(_)) => return Err("--host and --connect cannot be used together".into()),
        (Some(port), None) => CoopRole::Host { port },
        (None, Some(addr)) => CoopRole::Client {
            addr: with_default_port(&addr),
        },
        (None, None) => return Ok((None, rest)),
    };
    Ok((Some(CoopArgs { role, name }), rest))
}

/// `HOST` becomes `HOST:25600`; `HOST:PORT`, `[::1]:PORT` stay.
pub(crate) fn with_default_port(addr: &str) -> String {
    let has_port = match addr.strip_prefix('[') {
        Some(rest) => rest.contains("]:"),
        None => addr.matches(':').count() == 1,
    };
    if has_port {
        addr.to_owned()
    } else {
        format!("{addr}:{DEFAULT_PORT}")
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The input on the wire.
// ---------------------------------------------------------------------------------------------------------------

/// The size of an encoded [`NetInput`].
pub const NET_INPUT_BYTES: usize = 20;

/// A [`NetInput`] as a fixed 20-byte little-endian block.
pub fn encode_input(input: &NetInput) -> [u8; NET_INPUT_BYTES] {
    let mut out = [0u8; NET_INPUT_BYTES];
    for (i, m) in input.movement.iter().enumerate() {
        out[i] = m.to_le_bytes()[0];
    }
    out[3..7].copy_from_slice(&input.yaw.to_le_bytes());
    out[7..11].copy_from_slice(&input.pitch.to_le_bytes());
    out[11..13].copy_from_slice(&input.buttons.to_le_bytes());
    out[13..15].copy_from_slice(&input.pressed.to_le_bytes());
    out[15] = input.weapon;
    out[16..20].copy_from_slice(&input.view_tick.to_le_bytes());
    out
}

/// The inverse of [`encode_input`]; `None` for a wrong length or a value an honest client cannot send.
pub fn decode_input(bytes: &[u8]) -> Option<NetInput> {
    let b: &[u8; NET_INPUT_BYTES] = bytes.try_into().ok()?;
    let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let input = NetInput {
        movement: [
            i8::from_le_bytes([b[0]]),
            i8::from_le_bytes([b[1]]),
            i8::from_le_bytes([b[2]]),
        ],
        yaw: f(3),
        pitch: f(7),
        buttons: u16::from_le_bytes([b[11], b[12]]),
        pressed: u16::from_le_bytes([b[13], b[14]]),
        weapon: b[15],
        view_tick: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
    };
    input.is_sane().then_some(input)
}

fn quantize(v: f32) -> i8 {
    // -127..=127; `i8::MIN` is never produced.
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

/// What the frame's [`PlayInput`] says, as a [`NetInput`]. The view is absolute (`yaw`, `pitch` from the session);
/// `extra_pressed` carries the keys the app handles outside [`PlayInput`] (reload, grenade, bomb, respawn), `weapon`
/// the slot asked for (`0` for none) and `view_tick` the host tick the player was looking at.
pub fn net_from_play(
    input: &PlayInput,
    yaw: f32,
    pitch: f32,
    extra_pressed: u16,
    weapon: u8,
    view_tick: u32,
) -> NetInput {
    let mut buttons = 0;
    for (on, bit) in [
        (input.jump, held::JUMP),
        (input.crouch, held::CROUCH),
        (input.sprint || input.boost, held::SPRINT),
        (input.fire, held::FIRE),
        (input.alt_fire, held::ALT_FIRE),
    ] {
        if on {
            buttons |= bit;
        }
    }
    let mut pressed_bits = extra_pressed;
    if input.use_object {
        pressed_bits |= pressed::USE;
    }
    NetInput {
        movement: [
            quantize(input.movement.x),
            quantize(input.movement.y),
            quantize(input.movement.z),
        ],
        yaw,
        pitch,
        buttons,
        pressed: pressed_bits,
        weapon,
        view_tick,
    }
}

/// The [`PlayInput`] a [`NetInput`] stands for (the view is set from the absolute angles, so `look` is zero).
pub fn play_from_net(input: &NetInput) -> PlayInput {
    let m = |v: i8| f32::from(v) / 127.0;
    PlayInput {
        movement: ss2_core::math::Vec3::new(
            m(input.movement[0]),
            m(input.movement[1]),
            m(input.movement[2]),
        ),
        jump: input.buttons & held::JUMP != 0,
        crouch: input.buttons & held::CROUCH != 0,
        sprint: input.buttons & held::SPRINT != 0,
        fire: input.buttons & held::FIRE != 0,
        alt_fire: input.buttons & held::ALT_FIRE != 0,
        use_object: input.pressed & pressed::USE != 0,
        ..PlayInput::default()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The links.
// ---------------------------------------------------------------------------------------------------------------

/// What a host link reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostLinkEvent {
    /// A client was seated by the transport under `slot`.
    Joined {
        /// Its seat.
        slot: u8,
        /// Its player name.
        name: String,
    },
    /// A client left or timed out.
    Left {
        /// Its seat.
        slot: u8,
    },
    /// One input of a client.
    Input {
        /// Its seat.
        slot: u8,
        /// The client's own tick count of this input.
        tick: u32,
        /// The encoded [`NetInput`].
        bytes: Vec<u8>,
    },
}

/// The host's side of the network, as the loop needs it.
pub trait HostLink {
    /// Pumps the network and returns what happened since the last call.
    fn poll(&mut self, now_us: u64) -> Vec<HostLinkEvent>;
    /// Sends a client its snapshot of host tick `tick`; `acked_input_tick` is its last used input.
    fn send_snapshot(&mut self, slot: u8, tick: u32, acked_input_tick: u32, bytes: &[u8]);
    /// Sends an event to every client, reliably.
    fn send_event(&mut self, bytes: &[u8]);
    /// Throws a client out.
    fn kick(&mut self, slot: u8, reason: &str);
    /// Pushes out what was queued.
    fn flush(&mut self, now_us: u64);
    /// Tells the link the next host tick the game will simulate (inputs are handed out up to it).
    fn set_tick(&mut self, _next_tick: u32) {}
}

/// What a client link reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientLinkEvent {
    /// The host accepted this client into `slot`.
    Connected {
        /// Its seat.
        slot: u8,
    },
    /// The host said no.
    Refused {
        /// Why.
        reason: String,
    },
    /// A world state.
    Snapshot {
        /// The host tick it is of.
        tick: u32,
        /// The last input of this client the host had used.
        acked_input_tick: u32,
        /// The state.
        bytes: Vec<u8>,
    },
    /// A one-shot event.
    Event {
        /// The event.
        bytes: Vec<u8>,
    },
    /// The connection is gone.
    Disconnected {
        /// Why.
        reason: String,
    },
}

/// The client's side of the network, as the loop needs it.
pub trait ClientLink {
    /// Pumps the network and returns what happened since the last call.
    fn poll(&mut self, now_us: u64) -> Vec<ClientLinkEvent>;
    /// Sends the input of client tick `tick`.
    fn send_input(&mut self, tick: u32, bytes: &[u8]);
    /// Asks the host to let go of this client.
    fn disconnect(&mut self);
    /// Pushes out what was queued.
    fn flush(&mut self, now_us: u64);
}

// ---------------------------------------------------------------------------------------------------------------
// The host loop.
// ---------------------------------------------------------------------------------------------------------------

/// What a remote player's seat holds between ticks.
#[derive(Default)]
struct RemoteInputs {
    queue: VecDeque<(u32, NetInput)>,
    last: NetInput,
    /// The last client tick fed to the game.
    used_tick: u32,
}

/// The host's loop: collects inputs, steps the game at [`TICK_HZ`], sends snapshots and events.
pub struct HostRuntime<L: HostLink> {
    link: L,
    tick: u32,
    acc: f32,
    remotes: BTreeMap<u8, RemoteInputs>,
}

impl<L: HostLink> HostRuntime<L> {
    /// A host loop over `link`; the host's own player (slot 0) must already be seated in the game.
    pub fn new(link: L) -> Self {
        Self {
            link,
            tick: 0,
            acc: 0.0,
            remotes: BTreeMap::new(),
        }
    }

    /// The host tick the game is at.
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// The link (tests look at what it was told).
    pub fn link(&self) -> &L {
        &self.link
    }

    /// The link, mutably.
    pub fn link_mut(&mut self) -> &mut L {
        &mut self.link
    }

    /// The seats of the connected clients.
    pub fn clients(&self) -> impl Iterator<Item = u8> + '_ {
        self.remotes.keys().copied()
    }

    /// One app frame: `dt` seconds passed, `local` is the host player's input of this frame.
    pub fn frame<G: CoopHost>(&mut self, game: &mut G, local: &NetInput, dt: f32, now_us: u64) {
        self.link.set_tick(self.tick);
        for event in self.link.poll(now_us) {
            match event {
                HostLinkEvent::Joined { slot, name } => {
                    if game.add_player(PlayerSlot(slot), &name) {
                        tracing::info!(slot, %name, "co-op: player joined");
                        self.remotes.insert(slot, RemoteInputs::default());
                    } else {
                        tracing::warn!(slot, %name, "co-op: no room for the joining player");
                        self.link.kick(slot, "the game is full");
                    }
                }
                HostLinkEvent::Left { slot } => {
                    if self.remotes.remove(&slot).is_some() {
                        game.remove_player(PlayerSlot(slot));
                        tracing::info!(slot, "co-op: player left");
                    }
                }
                HostLinkEvent::Input { slot, tick, bytes } => {
                    let Some(seat) = self.remotes.get_mut(&slot) else {
                        continue;
                    };
                    let Some(input) = decode_input(&bytes) else {
                        tracing::warn!(slot, "co-op: a broken input was dropped");
                        continue;
                    };
                    // Late or repeated inputs are of no use.
                    if tick <= seat.used_tick || seat.queue.back().is_some_and(|(t, _)| tick <= *t)
                    {
                        continue;
                    }
                    seat.queue.push_back((tick, input));
                    while seat.queue.len() > MAX_QUEUED_INPUTS {
                        // Merge the oldest into the next so no key press is lost.
                        let (_, old) = seat.queue.pop_front().unwrap_or_default();
                        if let Some((_, next)) = seat.queue.front_mut() {
                            next.pressed |= old.pressed;
                        }
                    }
                }
            }
        }

        let step_dt = 1.0 / TICK_HZ as f32;
        self.acc += dt.max(0.0);
        let mut ran = 0;
        let mut first = true;
        while self.acc >= step_dt {
            self.acc -= step_dt;
            if ran == MAX_CATCH_UP {
                self.acc = 0.0;
                break;
            }
            ran += 1;
            let mut local_now = *local;
            if !first {
                // A press happened once, however many ticks the frame ran.
                local_now.pressed = 0;
            }
            first = false;
            self.run_tick(game, local_now, step_dt);
        }
        self.link.flush(now_us);
    }

    fn run_tick<G: CoopHost>(&mut self, game: &mut G, local: NetInput, dt: f32) {
        let mut inputs: Vec<(PlayerSlot, NetInput)> = vec![(PlayerSlot::HOST, local)];
        for (slot, seat) in &mut self.remotes {
            if let Some((tick, input)) = seat.queue.pop_front() {
                seat.used_tick = tick;
                seat.last = input;
            } else {
                // No news: keep going as before, without pressing again.
                seat.last.pressed = 0;
            }
            inputs.push((PlayerSlot(*slot), seat.last));
        }
        game.step(&inputs, dt);
        self.tick = self.tick.wrapping_add(1);

        for event in game.take_events() {
            self.link.send_event(&event);
        }
        if self.tick.is_multiple_of((TICK_HZ / SNAPSHOT_HZ).max(1)) {
            for (slot, seat) in &self.remotes {
                let bytes = game.snapshot(PlayerSlot(*slot));
                self.link
                    .send_snapshot(*slot, self.tick, seat.used_tick, &bytes);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The client loop.
// ---------------------------------------------------------------------------------------------------------------

/// Where the client's connection stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    /// Asking the host.
    Connecting,
    /// Seated in this slot.
    Connected(PlayerSlot),
    /// The host said no.
    Refused(String),
    /// The connection was lost.
    Lost(String),
}

/// The client's loop: sends an input per tick, predicts, applies what the host sends.
pub struct ClientRuntime<L: ClientLink> {
    link: L,
    state: ConnState,
    input_tick: u32,
    acc: f32,
}

impl<L: ClientLink> ClientRuntime<L> {
    /// A client loop over a link that is already connecting.
    pub fn new(link: L) -> Self {
        Self {
            link,
            state: ConnState::Connecting,
            input_tick: 0,
            acc: 0.0,
        }
    }

    /// The connection state.
    pub fn state(&self) -> &ConnState {
        &self.state
    }

    /// The link (tests look at what it was told).
    pub fn link(&self) -> &L {
        &self.link
    }

    /// The link, mutably.
    pub fn link_mut(&mut self) -> &mut L {
        &mut self.link
    }

    /// The inputs sent so far.
    pub fn input_tick(&self) -> u32 {
        self.input_tick
    }

    /// One app frame. `local` is this frame's input of the local player.
    pub fn frame<G: CoopReplica>(&mut self, game: &mut G, local: &NetInput, dt: f32, now_us: u64) {
        for event in self.link.poll(now_us) {
            match event {
                ClientLinkEvent::Connected { slot } => {
                    tracing::info!(slot, "co-op: connected to the host");
                    game.become_replica(PlayerSlot(slot));
                    self.state = ConnState::Connected(PlayerSlot(slot));
                }
                ClientLinkEvent::Refused { reason } => {
                    tracing::warn!(%reason, "co-op: the host refused us");
                    self.state = ConnState::Refused(reason);
                }
                ClientLinkEvent::Disconnected { reason } => {
                    tracing::warn!(%reason, "co-op: connection lost");
                    self.state = ConnState::Lost(reason);
                }
                ClientLinkEvent::Snapshot {
                    tick,
                    acked_input_tick,
                    bytes,
                } => {
                    if matches!(self.state, ConnState::Connected(_)) {
                        game.apply_snapshot(tick, acked_input_tick, &bytes);
                    }
                }
                ClientLinkEvent::Event { bytes } => {
                    if matches!(self.state, ConnState::Connected(_)) {
                        game.apply_event(&bytes);
                    }
                }
            }
        }

        if matches!(self.state, ConnState::Connected(_)) {
            let step_dt = 1.0 / TICK_HZ as f32;
            self.acc += dt.max(0.0);
            let mut ran = 0;
            let mut first = true;
            while self.acc >= step_dt {
                self.acc -= step_dt;
                if ran == MAX_CATCH_UP {
                    self.acc = 0.0;
                    break;
                }
                ran += 1;
                let mut input = *local;
                if !first {
                    input.pressed = 0;
                }
                first = false;
                self.input_tick = self.input_tick.wrapping_add(1);
                self.link.send_input(self.input_tick, &encode_input(&input));
                game.predict(self.input_tick, &input, step_dt);
            }
        }
        self.link.flush(now_us);
    }

    /// Leaves the game.
    pub fn disconnect(&mut self) {
        self.link.disconnect();
    }
}

#[cfg(test)]
#[path = "coop_runtime_tests.rs"]
mod tests;
