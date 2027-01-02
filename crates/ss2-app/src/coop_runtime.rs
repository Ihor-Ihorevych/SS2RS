//! The co-op loops of the app (T08-040): the host's fixed-tick loop and the client's predict-and-apply loop.
//!
//! Both are written against two small links ([`HostLink`], [`ClientLink`]) that mirror the transport endpoints, and
//! against the game traits of `ss2_game::coop` ([`CoopHost`], [`CoopReplica`]). Neither opens a socket or reads a
//! clock: the app passes the frame time `dt` and a monotonic `now_us`, so the loops are tested with fakes.
//!
//! The level travels on the command line: the host starts with `--level NAME --host`, a client joins with the same
//! `--level NAME --connect IP:PORT`. Slot 0 is the host's own player.

use crate::profiling;
use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;

use ss2_game::coop::{
    CoopHost, CoopReplica, MAX_PLAYERS, NetInput, PlayerSlot, SNAPSHOT_HZ, TICK_HZ, held, pressed,
};
use ss2_game::play::PlayInput;
use ss2_net::session::MAX_PASSWORD;

/// The port a host listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 25600;

/// The most ticks one frame may run to catch up; beyond it the lost time is dropped (a stall, not a stream).
const MAX_CATCH_UP: u32 = 5;

/// How many ticks a client may be late with its inputs for the host to go on with what it held (T08-147, chosen: 0.2 s, the
/// hitch of a phone's frame or a short burst of lost packets). The host repeats the last input for this long and then lets go of
/// the movement and the buttons that do something, and the client runs at least as many ticks of a frame that
/// took longer ([`CLIENT_CATCH_UP`]), so that both sides moved the body the same distance and nothing is left to correct. Before the
/// host repeated for half a second while the client dropped everything past 5 ticks: a stall of 200 ms left the guest 0.5 to 1 m
/// off, one of 2 s walked his body 3 m on its own.
pub(crate) const REPEAT_HELD_TICKS: u32 = 12;

/// The ticks one frame of the client may run to catch up with the time that passed: the ones the host repeats while it hears
/// nothing ([`REPEAT_HELD_TICKS`]) and four more, one of which is sent and the others folded into the next (`NetClientLink`'s
/// `send_input`). The time beyond is dropped, as the host's own frame does beyond [`MAX_CATCH_UP`].
const CLIENT_CATCH_UP: u32 = REPEAT_HELD_TICKS + 4;

/// The buttons that ask for one thing each: a shot, the second kind of shot, a jump (T03-107).
pub(crate) const ONE_THING: u16 = held::FIRE | held::ALT_FIRE | held::JUMP;

/// The buttons a silent seat keeps after [`REPEAT_HELD_TICKS`]: how he stands and looks, nothing that does a thing.
const KEPT_WHEN_SILENT: u16 = held::CROUCH | held::THIRD_PERSON | held::ZOOMED | held::AUTO_AIM;

/// What the local player did in the frames since the last tick (T03-107). A tick is 1/60 s and a frame on a faster screen is
/// shorter, so most frames run no tick: what the player pressed in such a frame (the use key, the grenade, the mark) or tapped
/// (a fire or jump key that came up again before the next tick) was dropped with the frame's input, 60 times in 144 frames of
/// a use key's press in a game at 144 a second, and 9 of 10 at 500. [`Self::first_tick`] gives it to the next tick that runs.
#[derive(Debug, Default)]
struct SinceTick {
    pressed: u16,
    /// The one-thing buttons that went down since the last tick.
    buttons: u16,
    /// The buttons of the frame before.
    before: u16,
}

impl SinceTick {
    /// Take in the input of a frame, before the ticks it runs (if any). A button that was already down is no new tap: it was
    /// seen by the tick it was down at, and one let go in a frame without a tick must not stay on for one more.
    fn note(&mut self, local: &NetInput) {
        self.pressed |= local.pressed;
        self.buttons |= local.buttons & !self.before & ONE_THING;
        self.before = local.buttons;
    }

    /// The input of the first tick of a frame: this frame's, with what was pressed or tapped since the last tick.
    fn first_tick(&mut self, local: &NetInput) -> NetInput {
        let mut input = *local;
        input.pressed |= self.pressed;
        input.buttons |= self.buttons;
        self.pressed = 0;
        self.buttons = 0;
        input
    }
}

/// The most inputs of one remote player kept waiting; older ones are merged away so a late burst cannot lag them.
const MAX_QUEUED_INPUTS: usize = 6;

/// T09-029b: a client from which no input arrives for this many ticks (half a second, chosen: the inputs go out in
/// every packet with the ones before them, so a gap that long is a link that is gone, not a lost packet) lets go of
/// its keys on the host: it keeps looking where it looked, but no longer walks, fires or holds anything down for the
/// seat's hold of a minute.
const SILENT_RELEASE_TICKS: u32 = 30;

/// T08-147: a seat whose client is silent for this many ticks (one second, chosen: past a lost packet and a hitch) is shielded
/// like a joiner who is still loading: a phone in the background in the middle of a fight must not cost a life. The shield
/// lasts until his next input, at most [`SILENT_SHIELD_MAX_TICKS`] (20 s), and a seat gets none for [`SILENT_SHIELD_COOLDOWN_TICKS`]
/// (40 s) after one ended, so that nobody can pull the plug to be untouchable: one third of the time at most, and never past
/// the minute after which the seat is given up.
const SILENT_SHIELD_AFTER_TICKS: u32 = TICK_HZ;
const SILENT_SHIELD_MAX_TICKS: u32 = 20 * TICK_HZ;
const SILENT_SHIELD_COOLDOWN_TICKS: u32 = 40 * TICK_HZ;

/// T08-114: after this many silent ticks (ten seconds, when the link too takes him for lost and only holds his seat)
/// what he carries or drives is let go: a prop a door waits for, the only vehicle of the chapter.
const LET_GO_TICKS: u32 = 10 * TICK_HZ;

/// T08-180: a player of whom nothing was heard for this many ticks (three seconds, chosen: longer than a hitch) is away: the
/// others can skip a scene without him.
const AWAY_TICKS: u32 = 3 * TICK_HZ;

/// How long the host holds a joiner's stream while its game loads the level before it gives up waiting for its
/// "ready" and streams anyway (T08-013b); a very slow disk can take a minute.
const READY_TIMEOUT_US: u64 = 120_000_000;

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
    /// `--dedicated` (T08-004): a host nobody plays on, without a window.
    pub dedicated: bool,
    /// `--password WORD` (T08-090): what a host asks for and a client gives; empty for none.
    pub password: String,
    /// `--max-players N` (T08-131): how many can play, a host at home included; `None`: as the options say.
    pub max_players: Option<u8>,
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

/// Takes `--host [PORT]`, `--dedicated`, `--max-players N`, `--password WORD`, `--name NAME` and `--replay FILE` out of `args` and returns what
/// is left; `--connect` stays for the shared launch options. `Ok(None)` when no co-op flag is there.
///
/// # Errors
/// A bad port or number of players, a missing name, `--host` with `--connect`, or a flag given twice.
pub fn extract_args(args: Vec<String>) -> Result<(Option<CoopArgs>, Vec<String>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut host: Option<u16> = None;
    let mut name: Option<String> = None;
    let mut connect: Option<String> = None;
    let mut dedicated = false;
    let mut password = String::new();
    let mut max_players: Option<String> = None;
    let mut replay: Option<String> = None;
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
            "--dedicated" => dedicated = true,
            "--password" => {
                password = words
                    .next()
                    .filter(|p| !p.is_empty() && p.len() <= MAX_PASSWORD)
                    .ok_or("--password needs a word of up to 128 bytes")?;
            }
            "--max-players" => {
                let value = words.next().ok_or("--max-players needs a number")?;
                if max_players.replace(value).is_some() {
                    return Err("--max-players was given twice".into());
                }
            }
            "--replay" => {
                let value = words
                    .next()
                    .filter(|f| !f.is_empty())
                    .ok_or("--replay needs the file of a recorded co-op game")?;
                if replay.replace(value).is_some() {
                    return Err("--replay was given twice".into());
                }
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
    if dedicated {
        if connect.is_some() {
            return Err("--dedicated and --connect cannot be used together".into());
        }
        host = host.or(Some(DEFAULT_PORT));
    }
    let name = name.unwrap_or_else(|| {
        if dedicated {
            "SS2RS server".to_owned()
        } else {
            crate::coop_lan::first_name()
        }
    });
    if replay.is_some() && (host.is_some() || connect.is_some()) {
        return Err("--replay goes with neither --host nor --connect".into());
    }
    let role = match (host, connect) {
        (Some(_), Some(_)) => return Err("--host and --connect cannot be used together".into()),
        (Some(port), None) => CoopRole::Host { port },
        (None, _) if max_players.is_some() => {
            return Err("--max-players needs --host or --dedicated".into());
        }
        (None, Some(addr)) => CoopRole::Client {
            addr: with_default_port(&addr),
        },
        (None, None) if replay.is_some() => CoopRole::Client {
            addr: format!(
                "{}{}",
                crate::coop_tape::ADDRESS,
                replay.unwrap_or_default()
            ),
        },
        (None, None) if !password.is_empty() => {
            return Err("--password needs --host or --connect".into());
        }
        (None, None) => return Ok((None, rest)),
    };
    let (fewest, most) = if dedicated {
        (1, crate::coop_net::MAX_ON_DEDICATED)
    } else {
        crate::coop_lan::PLAYER_LIMITS
    };
    let max_players = max_players
        .map(|text| {
            let n = text.parse().ok().filter(|n| (fewest..=most).contains(n));
            n.ok_or_else(|| format!("--max-players: {text:?} is not from {fewest} to {most}"))
        })
        .transpose()?;
    let args = CoopArgs {
        role,
        name,
        dedicated,
        password,
        max_players,
    };
    Ok((Some(args), rest))
}

/// `HOST` becomes `HOST:25600`; `HOST:PORT`, `[::1]:PORT` stay.
pub(crate) fn with_default_port(addr: &str) -> String {
    // T08-086: a tunnel's address (`tcp://HOST:PORT`) has its own port.
    if ss2_ui::coop_addr::tunnel_target(addr).is_some() {
        return addr.trim().to_owned();
    }
    let has_port = match addr.strip_prefix('[') {
        Some(rest) => rest.contains("]:"),
        None => addr.matches(':').count() == 1,
    };
    // T08-074: a bare IPv6 address (`fe80::1`) gets brackets, else `:25600` would be read as part of it.
    if addr.matches(':').count() > 1 && !addr.starts_with('[') {
        return format!("[{addr}]:{DEFAULT_PORT}");
    }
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
pub const NET_INPUT_BYTES: usize = 22;

/// A [`NetInput`] as a fixed 22-byte little-endian block.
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
    out[20] = input.fire_seq;
    out[21] = input.left_weapon;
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
        fire_seq: b[20],
        left_weapon: b[21],
    };
    input.is_sane().then_some(input)
}

fn quantize(v: f32) -> i8 {
    // -127..=127; `i8::MIN` is never produced.
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

/// What the frame's [`PlayInput`] says, as a [`NetInput`]. The view is absolute (`yaw`, `pitch` from the session);
/// `extra_pressed` carries the keys the app handles outside [`PlayInput`] (reload, grenade, bomb, respawn), `weapon`
/// the chosen weapon ([`NetInput::weapon`]) and `view_tick` the host tick the player was looking at.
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
        left_weapon: 0,
        view_tick,
        fire_seq: 0,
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
        sprint_on_land_only: input.buttons & held::SPRINTS_IN_WATER == 0,
        no_auto_jump: input.buttons & held::NO_AUTO_JUMP != 0,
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
    /// A client whose connection was lost won it back, in the seat that was kept for it (T08-113).
    Rejoined {
        /// Its seat.
        slot: u8,
    },
    /// A client left or timed out.
    Left {
        /// Its seat.
        slot: u8,
    },
    /// A client says its game is built for the level start `stamp` (T08-013b); repeated until its first snapshot.
    Ready {
        /// Its seat.
        slot: u8,
        /// The level-start counter it follows.
        stamp: u32,
    },
    /// A client's player said something (T10-014b).
    Said {
        /// Its seat.
        slot: u8,
        /// The words, UTF-8.
        bytes: Vec<u8>,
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
    /// T08-147: an input of a client that came after its tick was played and never before (its packet was late), once.
    /// What it asked for once (a press, a shot) is still done; where it moved is not.
    LateInput {
        /// Its seat.
        slot: u8,
        /// The tick it was for.
        tick: u32,
        /// The encoded [`NetInput`].
        bytes: Vec<u8>,
    },
}

/// How long somebody who was voted out is kept out (T08-177, chosen).
const KEPT_OUT_MINUTES: u64 = 10;
const MINUTE_US: u64 = 60_000_000;
/// What he reads.
const VOTED_OUT: &str = "the other players voted you out";
const THROWN_OUT: &str = "the host threw you out";

/// By what a player who was voted out is known when he comes back (T08-177): the address, which a new name does not change, or the
/// name where the address says nothing (a tunnel's guests all come from this machine).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Newcomer {
    From(std::net::IpAddr),
    Named(String),
}

impl Newcomer {
    fn new(origin: Option<std::net::IpAddr>, name: &str) -> Self {
        match origin.map(|ip| ip.to_canonical()) {
            Some(ip) if !ip.is_loopback() => Self::From(ip),
            _ => Self::Named(name.to_lowercase()),
        }
    }
}

/// A player who was voted out (T08-177).
#[derive(Clone, Debug)]
struct KeptOut {
    who: Newcomer,
    /// What he reads: [`VOTED_OUT`] or [`THROWN_OUT`].
    why: &'static str,
    /// Until when, on the app's clock.
    until: u64,
    /// Those who played from the same address then (two phones on one Wi-Fi): they come back under their names (T08-178).
    spared: Vec<String>,
}

/// The host's side of the network, as the loop needs it.
pub trait HostLink {
    /// Pumps the network and returns what happened since the last call.
    fn poll(&mut self, now_us: u64) -> Vec<HostLinkEvent>;
    /// Sends a client its snapshot of host tick `tick`; `acked_input_tick` is its last used input.
    fn send_snapshot(&mut self, slot: u8, tick: u32, acked_input_tick: u32, bytes: &[u8]);
    /// Whether the line of `slot` takes a snapshot now (T08-142).
    fn takes_snapshot(&self, _slot: u8) -> bool {
        true
    }
    /// The ticks of the snapshots `slot` confirmed lately, oldest first (T08-056); empty when the
    /// link cannot tell.
    fn acked_snapshots(&self, _slot: u8) -> Vec<u32> {
        Vec::new()
    }
    /// Sends an event to every client, reliably.
    fn send_event(&mut self, bytes: &[u8]);
    /// The clients that are there and the last word of each (T08-171); `None` for one whose version knows no words.
    fn words(&self) -> Vec<(u8, Option<u32>)> {
        Vec::new()
    }
    /// The host's word to them all from now on (T08-171).
    fn set_word(&mut self, _word: u32) {}
    /// Throws a client out.
    fn kick(&mut self, slot: u8, reason: &str);
    /// The address the client in `slot` comes from, when the link knows it (T08-177).
    fn origin(&self, _slot: u8) -> Option<std::net::IpAddr> {
        None
    }
    /// Pushes out what was queued.
    fn flush(&mut self, now_us: u64);
    /// Tells the link the next host tick the game will simulate (inputs are handed out up to it).
    fn set_tick(&mut self, _next_tick: u32) {}
    /// Forgets what the clients confirmed, so their next snapshot is a whole one (a new level starts: T08-049).
    fn reset_baselines(&mut self) {}
    /// Forgets what the client in `slot` confirmed, so its next snapshot is a whole one (it became ready: T08-013b).
    fn reset_baseline(&mut self, _slot: u8) {}
    /// Tells every client the host is stopping (T08-058), so they leave at once instead of timing out.
    fn shutdown(&mut self, _now_us: u64) {}
}

/// What a client link reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientLinkEvent {
    /// The host accepted this client into `slot`.
    Connected {
        /// Its seat.
        slot: u8,
    },
    /// The host that answers after a lost connection is another one, started since (T08-114): what is known of the
    /// level and its number is of the one before.
    AnotherHost,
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
    /// Tells the host, with everything sent from now on, that the game follows the level start `stamp` and can take a
    /// snapshot; `None` stops (T08-013b).
    fn set_ready(&mut self, _stamp: Option<u32>) {}
    /// This client's word to the host from now on (T08-171).
    fn set_word(&mut self, _word: u32) {}
    /// The host's last word; `None` while he told none (T08-171).
    fn host_word(&self) -> Option<u32> {
        None
    }
    /// Says `text` to the host, reliably (T10-014b); `false` when it cannot be sent.
    fn say(&mut self, _text: &str) -> bool {
        false
    }
    /// A recording being played (T08-025b) has the input of the tick about to run; `None` for a live game.
    fn recorded_step(&mut self) -> Option<crate::coop_tape::Next> {
        None
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The level announcement (T08-049).
// ---------------------------------------------------------------------------------------------------------------

/// The first byte of the host's level announcement, an event of its own that the game never sees. (The game's events
/// use small tags, see `ss2_game::play::coop_events`.)
const ANNOUNCE_TAG: u8 = 0xA1;

/// Which level the host plays now, and which start of it this is. The counter rises with every level start (a restart
/// too), so a client can tell a new session from the one it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelAnnounce {
    /// The level-session counter, from 1.
    pub counter: u32,
    /// The level id.
    pub level: String,
    /// What the host's file of the level holds (`GameplayWorld::level_mark`, T08-191); `None` from a host that does not say.
    pub mark: Option<u64>,
}

impl LevelAnnounce {
    /// The event bytes.
    pub fn encode(&self) -> Vec<u8> {
        let name = self.level.as_bytes();
        let name = &name[..name.len().min(200)];
        let mut out = Vec::with_capacity(name.len() + 7);
        out.push(ANNOUNCE_TAG);
        out.extend_from_slice(&self.counter.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(name);
        // A build that does not know it reads no further than the name.
        if let Some(mark) = self.mark {
            out.extend_from_slice(&mark.to_le_bytes());
        }
        out
    }

    /// The inverse of [`encode`](Self::encode); `None` for any other event.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&tag, rest) = bytes.split_first()?;
        if tag != ANNOUNCE_TAG || rest.len() < 6 {
            return None;
        }
        let counter = u32::from_le_bytes(rest[..4].try_into().ok()?);
        let len = usize::from(u16::from_le_bytes([rest[4], rest[5]]));
        let name = rest.get(6..)?.get(..len)?;
        let level = String::from_utf8(name.to_vec()).ok()?;
        let mark = (rest.get(6 + len..))
            .and_then(|r| r.first_chunk())
            .map(|m| u64::from_le_bytes(*m));
        // The client loads the level by this name from its own data: a hostile host must not be able to
        // point it anywhere else.
        level_name_is_safe(&level).then_some(Self {
            counter,
            level,
            mark,
        })
    }
}

/// The longest level id a client accepts from the host.
pub const MAX_LEVEL_NAME: usize = 64;

/// Whether `name` is something a level id can be: empty (not named yet) or up to [`MAX_LEVEL_NAME`] letters,
/// digits, `_`, `-`, `.` and spaces, with no `..`, so never a path.
pub fn level_name_is_safe(name: &str) -> bool {
    name.len() <= MAX_LEVEL_NAME
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
}

/// The longest player name the host keeps (characters).
pub const MAX_PLAYER_NAME_CHARS: usize = 24;

/// A joining player's name as the host uses it: control characters removed, cut to
/// [`MAX_PLAYER_NAME_CHARS`] characters, and `Player N` when nothing is left.
pub fn sanitize_player_name(name: &str, slot: u8) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PLAYER_NAME_CHARS)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        format!("Player {}", u16::from(slot) + 1)
    } else {
        clean.to_owned()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The host loop.
// ---------------------------------------------------------------------------------------------------------------

/// T08-147: what a seat's late inputs left to do: the one-shot things of frames whose packet came after their tick.
#[derive(Default)]
struct LateOnes {
    /// Keys that went down.
    pressed: u16,
    /// One-thing buttons that went down and were not seen going down by the host.
    taps: u16,
    /// Where he looked and what he named when he did it: (yaw, pitch, view tick, fire sequence).
    aim: Option<(f32, f32, u32, u8)>,
}

/// How many inputs' buttons of a seat are remembered, to tell a button that went down in a late input from one that was
/// held on (T08-147).
const REMEMBERED_FRAMES: usize = 64;

/// T08-147: whether a seat is shielded because it fell silent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shield {
    /// Heard of lately, or silent only for a short while.
    #[default]
    Ready,
    /// Shielded since this host tick.
    On(u32),
    /// Was shielded; none again before this host tick.
    Cooling(u32),
}

/// What a remote player's seat holds between ticks.
#[derive(Default)]
struct RemoteInputs {
    /// T08-147: the buttons of the inputs seen lately (the late ones too), by the client's label.
    recent: BTreeMap<u32, u16>,
    late: LateOnes,
    shield: Shield,
    queue: VecDeque<(u32, NetInput)>,
    last: NetInput,
    /// The last client tick fed to the game.
    used_tick: u32,
    /// T09-029b: how many ticks in a row no input of the client was there to use.
    silent_ticks: u32,
    /// The player's name, kept for the next level's session.
    name: String,
    /// T08-013b: since when (the app clock) the client's game is loading the level; it gets no snapshots and its body
    /// is protected until it says it is ready. `None`: streaming.
    loading_since: Option<u64>,
    /// T08-113: the level has changed under him and he has not said that he is in the new one: the inputs that still come
    /// were made on the one before (they wait in the link while this machine loads).
    of_old_level: bool,
    /// T08-021b: how many of the client's inputs could not be read or were nothing an honest client sends.
    refused: u32,
    /// T08-163: how many ticks in a row the player did nothing: no input, or the same one as before, and not a word in the chat.
    idle_ticks: u32,
    /// T10-014b: what the player said lately, as time in microseconds that has to pass ([`SAY_COST_US`] each), and when
    /// that was worked out.
    say_debt_us: u64,
    say_at_us: u64,
}

impl RemoteInputs {
    /// T08-163: whether `input` shows somebody at the keys: anything but the same stand, look and weapon as before. What the
    /// client's machine counts by itself (the tick it looks at) is no sign of him.
    fn is_news(&self, input: &NetInput) -> bool {
        let does = |i: &NetInput| {
            (
                i.movement,
                i.yaw,
                i.pitch,
                i.buttons,
                i.weapon,
                i.left_weapon,
            )
        };
        input.pressed != 0 || does(input) != does(&self.last)
    }

    /// T08-147: an input of the client that came after its tick was played. Where it moved is gone with the tick; what it
    /// pressed is kept for the next tick of the seat, and a one-thing button that went down in it (no button of the input
    /// before it was down, and the one after it, if known, does not show it either: that one the host saw) is a tap to be done.
    fn note_late(&mut self, tick: u32, input: &NetInput) {
        if self.recent.contains_key(&tick) {
            return;
        }
        let before = self
            .recent
            .range(..tick)
            .next_back()
            .map_or(0, |(_, buttons)| *buttons);
        let after = self.recent.get(&tick.wrapping_add(1)).copied().unwrap_or(0);
        let taps = input.buttons & ONE_THING & !before & !after;
        self.recent.insert(tick, input.buttons);
        while self.recent.len() > REMEMBERED_FRAMES {
            self.recent.pop_first();
        }
        if input.pressed == 0 && taps == 0 {
            return;
        }
        self.late.pressed |= input.pressed;
        self.late.taps |= taps;
        self.late.aim = Some((input.yaw, input.pitch, input.view_tick, input.fire_seq));
    }

    /// T08-147: whether the seat is shielded at host tick `now`, and the account of it: a silent seat is shielded from
    /// [`SILENT_SHIELD_AFTER_TICKS`] of silence for at most [`SILENT_SHIELD_MAX_TICKS`], an input ends it, and none follows for
    /// [`SILENT_SHIELD_COOLDOWN_TICKS`] after an end.
    fn shielded(&mut self, now: u32) -> bool {
        if self.silent_ticks == 0 && matches!(self.shield, Shield::On(_)) {
            self.shield = Shield::Cooling(now.wrapping_add(SILENT_SHIELD_COOLDOWN_TICKS));
        }
        if let Shield::Cooling(until) = self.shield
            && (now.wrapping_sub(until) as i32) >= 0
        {
            self.shield = Shield::Ready;
        }
        if self.silent_ticks < SILENT_SHIELD_AFTER_TICKS {
            return false;
        }
        match self.shield {
            Shield::Ready => {
                self.shield = Shield::On(now);
                true
            }
            Shield::On(since) if now.wrapping_sub(since) < SILENT_SHIELD_MAX_TICKS => true,
            Shield::On(_) => {
                self.shield = Shield::Cooling(now.wrapping_add(SILENT_SHIELD_COOLDOWN_TICKS));
                false
            }
            Shield::Cooling(_) => false,
        }
    }

    /// T08-147: the input of this tick with what late inputs asked for once. A tap is held for this one tick only, and the
    /// shot or the grenade goes where its own input aimed.
    fn with_late(&mut self, mut input: NetInput) -> NetInput {
        let late = std::mem::take(&mut self.late);
        input.pressed |= late.pressed;
        input.buttons |= late.taps;
        if let Some((yaw, pitch, view_tick, fire_seq)) = late.aim {
            (input.yaw, input.pitch, input.view_tick, input.fire_seq) =
                (yaw, pitch, view_tick, fire_seq);
        }
        input
    }
}

/// T10-014b: a player may say one thing a second in the long run and five at once (chosen); the host drops the rest.
const SAY_COST_US: u64 = 1_000_000;
const MAX_SAY_DEBT_US: u64 = 5 * SAY_COST_US;
/// How many things one player said wait for the next frame of a host that is busy with something else; the debt lets as many through.
const MAX_DEFERRED_SAYS: usize = 5;

/// Whose event it is.
fn slot_of(event: &HostLinkEvent) -> u8 {
    match event {
        HostLinkEvent::Joined { slot, .. }
        | HostLinkEvent::Rejoined { slot }
        | HostLinkEvent::Left { slot }
        | HostLinkEvent::Ready { slot, .. }
        | HostLinkEvent::Said { slot, .. }
        | HostLinkEvent::Input { slot, .. }
        | HostLinkEvent::LateInput { slot, .. } => *slot,
    }
}

/// T08-021b: a client with this many refused inputs is thrown out (chosen: an honest one has none, the transport's
/// checksums drop damaged packets before they come here).
const MAX_REFUSED_INPUTS: u32 = 120;

/// T08-163: on a server nobody watches, a player who does nothing for this long gives his seat up (the owner's choice).
const IDLE_MINUTES: u32 = 20;
const IDLE_TICKS: u32 = IDLE_MINUTES * 60 * TICK_HZ;

/// T08-181: and again so many ticks later (a minute, chosen) while he still sits there: a player whose line was gone at that
/// very moment cannot be sent away then, and came back to a seat that was his for good.
const IDLE_AGAIN_TICKS: u32 = 60 * TICK_HZ;

/// The host's loop: collects inputs, steps the game at [`TICK_HZ`], sends snapshots and events.
pub struct HostRuntime<L: HostLink> {
    link: L,
    tick: u32,
    acc: f32,
    remotes: BTreeMap<u8, RemoteInputs>,
    /// T08-177: who was voted out, and until when (the app's clock) he is kept out.
    kept_out: Vec<KeptOut>,
    /// The level being played (T08-049).
    level: Option<LevelAnnounce>,
    /// What the file of the level about to begin holds ([`HostRuntime::set_level_mark`]).
    mark: Option<u64>,
    /// Joins and leaves seen while the app was loading, handled by the next frame.
    deferred: Vec<HostLinkEvent>,
    /// The app clock at the last frame or idle call (T08-013b: when a joiner started loading).
    now_us: u64,
    /// What the host's player did since the last tick.
    since: SinceTick,
    /// T08-119: what the host's loop itself cost since it was last asked (wall time).
    cost: HostCost,
    /// T08-163: whether a player who does nothing for [`IDLE_MINUTES`] is sent away.
    sends_idle_away: bool,
}

/// T08-119: the host's own time in the loop, wall clock, since it was last taken ([`HostRuntime::take_cost`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostCost {
    /// The game's step of every tick, nanoseconds.
    pub step_ns: u64,
    /// Writing and handing over every client's snapshot, nanoseconds.
    pub send_ns: u64,
    /// How many ticks the step took, and how many of them sent snapshots.
    pub ticks: u32,
    pub sends: u32,
    /// The longest send of one tick, nanoseconds.
    pub worst_send_ns: u64,
}

impl<L: HostLink> HostRuntime<L> {
    /// What the loop cost since the last call.
    pub fn take_cost(&mut self) -> HostCost {
        std::mem::take(&mut self.cost)
    }

    /// A host loop over `link`; the host's own player (slot 0) must already be seated in the game.
    pub fn new(link: L) -> Self {
        Self {
            link,
            tick: 0,
            acc: 0.0,
            remotes: BTreeMap::new(),
            kept_out: Vec::new(),
            // Until the app names the level (`begin_level`), the first start of an unnamed one.
            level: Some(LevelAnnounce {
                counter: 1,
                level: String::new(),
                mark: None,
            }),
            mark: None,
            deferred: Vec::new(),
            now_us: 0,
            since: SinceTick::default(),
            cost: HostCost::default(),
            sends_idle_away: false,
        }
    }

    /// T08-163: players who do nothing for [`IDLE_MINUTES`] lose their seats: nobody is at the server to see to it, and a few of them
    /// would keep everybody else out.
    #[must_use]
    pub fn send_idle_away(mut self, yes: bool) -> Self {
        self.sends_idle_away = yes;
        self
    }

    /// How far into the next tick the last frame ended, seconds (T03-107): what the game has not been stepped through yet.
    #[must_use]
    pub fn ahead(&self) -> f32 {
        self.acc
    }

    /// The seats whose clients are still loading the level and get no snapshots yet (T08-013b).
    pub fn loading(&self) -> impl Iterator<Item = u8> + '_ {
        self.remotes
            .iter()
            .filter(|(_, r)| r.loading_since.is_some())
            .map(|(s, _)| *s)
    }

    /// How many link events wait for the next frame.
    #[cfg(test)]
    fn deferred_len(&self) -> usize {
        self.deferred.len()
    }

    /// The length of every list of the loop, by name (T08-029b): seats, inputs waiting, events that wait for the next frame.
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("remote seats", self.remotes.len()),
            (
                "inputs waiting",
                self.remotes.values().map(|r| r.queue.len()).sum(),
            ),
            ("deferred link events", self.deferred.len()),
        ]
    }

    /// The level announced to the clients.
    pub fn level(&self) -> Option<&LevelAnnounce> {
        self.level.as_ref()
    }

    /// What the file of the level that [`begin_level`](Self::begin_level) announces next holds; 0 is not told (T08-191).
    pub fn set_level_mark(&mut self, mark: u64) {
        self.mark = Some(mark).filter(|m| *m != 0);
    }

    /// How many guests there are, those who are still loading included.
    pub fn guests(&self) -> usize {
        self.remotes.len()
    }

    /// A level starts in `game` (the first one, a next one, a restart): the seats of the connected clients are taken
    /// again in the new game with their names, their stale inputs are dropped, the clients' snapshot baselines are
    /// forgotten and the level is announced. A client that is still loading it joins in progress with the first whole
    /// snapshot it can use, as a late joiner does.
    pub fn begin_level<G: CoopHost>(&mut self, game: &mut G, level: &str) {
        let counter = self
            .level
            .as_ref()
            .map_or(0, |l| l.counter)
            .wrapping_add(1)
            .max(1);
        self.level = Some(LevelAnnounce {
            counter,
            level: level.to_owned(),
            mark: self.mark,
        });
        let slots: Vec<u8> = self.remotes.keys().copied().collect();
        for slot in slots {
            let name = self
                .remotes
                .get(&slot)
                .map(|r| r.name.clone())
                .unwrap_or_default();
            if game.add_player(PlayerSlot(slot), &name) {
                if let Some(seat) = self.remotes.get_mut(&slot) {
                    seat.queue.clear();
                    seat.recent.clear();
                    seat.late = LateOnes::default();
                    seat.last = NetInput::default();
                    // The client loads the new level: no stream until it says it is ready for it.
                    seat.loading_since = Some(self.now_us);
                    seat.of_old_level = true;
                }
            } else {
                tracing::warn!(slot, "co-op: no room for a player in the new level");
                self.remotes.remove(&slot);
                self.link.kick(slot, "the game is full");
            }
        }
        self.link.reset_baselines();
        self.announce();
        tracing::info!(counter, level, "co-op: level announced");
    }

    fn announce(&mut self) {
        if let Some(l) = &self.level {
            self.link.send_event(&l.encode());
        }
    }

    /// While the app does something else than play (a level loads, the statistics are read): keeps the connections
    /// alive. Joins and leaves wait for the next frame.
    pub fn idle(&mut self, now_us: u64) {
        self.now_us = now_us;
        self.link.set_tick(self.tick);
        for event in self.link.poll(now_us) {
            if !matches!(
                event,
                HostLinkEvent::Input { .. } | HostLinkEvent::LateInput { .. }
            ) {
                // T08-081: a waiting client says "ready" with every frame; one of each seat is kept, however long
                // the host stays on its statistics screen.
                if let HostLinkEvent::Ready { slot, .. } = event {
                    self.deferred.retain(
                        |e| !matches!(e, HostLinkEvent::Ready { slot: s, .. } if *s == slot),
                    );
                }
                if let HostLinkEvent::Rejoined { slot } = event {
                    self.deferred.retain(
                        |e| !matches!(e, HostLinkEvent::Rejoined { slot: s } if *s == slot),
                    );
                }
                // T08-205: who came and went again while the host waited was never there.
                if let HostLinkEvent::Left { slot } = event
                    && let Some(came) = (self.deferred.iter()).rposition(
                        |e| matches!(e, HostLinkEvent::Joined { slot: s, .. } if *s == slot),
                    )
                {
                    let mut at = 0;
                    self.deferred.retain(|e| {
                        at += 1;
                        at <= came || slot_of(e) != slot
                    });
                    continue;
                }
                // T08-029b: nor does a player who says things without end fill the host while it loads or shows the statistics
                // (a hosted game may stay there for minutes): the frame lets through five at once and drops the rest anyway.
                if let HostLinkEvent::Said { slot, .. } = &event {
                    let waiting = self
                        .deferred
                        .iter()
                        .filter(|e| matches!(e, HostLinkEvent::Said { slot: s, .. } if s == slot))
                        .count();
                    if waiting >= MAX_DEFERRED_SAYS {
                        continue;
                    }
                }
                self.deferred.push(event);
            }
        }
        self.link.flush(now_us);
    }

    /// The host stops (it quit to the menu): every client is told, so it returns to its menu at once (T08-058).
    pub fn shutdown(&mut self, now_us: u64) {
        self.link.shutdown(now_us);
        self.remotes.clear();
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

    /// T10-018b: throws the client in `slot` out; his body goes with the link's next report. His name, `None` when nobody
    /// sits there.
    pub fn kick(&mut self, slot: u8) -> Option<String> {
        let name = self.remotes.get(&slot)?.name.clone();
        tracing::info!(slot, %name, "co-op: the host threw a player out");
        self.link.kick(slot, THROWN_OUT);
        Some(name)
    }

    /// T08-177: the players voted the client in `slot` out: he goes, and is kept out for [`KEPT_OUT_MINUTES`]. His name, `None` when
    /// nobody sits there.
    pub fn vote_out(&mut self, slot: u8) -> Option<String> {
        self.keep_out(slot, VOTED_OUT)
    }

    /// T08-183: [`Self::kick`], and he is kept out as one who was voted out is.
    pub fn ban(&mut self, slot: u8) -> Option<String> {
        self.keep_out(slot, THROWN_OUT)
    }

    fn keep_out(&mut self, slot: u8, why: &'static str) -> Option<String> {
        let name = self.remotes.get(&slot)?.name.clone();
        tracing::info!(slot, %name, why, "co-op: a player goes and is kept out for {KEPT_OUT_MINUTES} minutes");
        let until = self.now_us + KEPT_OUT_MINUTES * MINUTE_US;
        let who = Newcomer::new(self.link.origin(slot), &name);
        let others = self.remotes.iter().filter(|(s, _)| **s != slot);
        let spared = others
            .filter(|(s, seat)| Newcomer::new(self.link.origin(**s), &seat.name) == who)
            .map(|(_, seat)| seat.name.to_lowercase())
            .collect();
        self.kept_out.push(KeptOut {
            who,
            why,
            until,
            spared,
        });
        self.link.kick(slot, why);
        Some(name)
    }

    /// For how many minutes more the newcomer in `slot` is kept out, and why; `None` for everybody else.
    fn kept_out_for(&mut self, slot: u8, name: &str) -> Option<(u64, &'static str)> {
        let now = self.now_us;
        self.kept_out.retain(|k| k.until > now);
        let who = Newcomer::new(self.link.origin(slot), name);
        let name = name.to_lowercase();
        let kept = (self.kept_out.iter()).find(|k| k.who == who && !k.spared.contains(&name))?;
        Some(((kept.until - now).div_ceil(MINUTE_US), kept.why))
    }

    /// `name`, or with a number after it when a guest has it already (T08-183): the names that the link tells apart can be the same
    /// after [`sanitize_player_name`], and a vote or a saved seat would be the wrong one's.
    fn free_name(&self, name: String) -> String {
        let taken = |n: &str| {
            let n = n.to_lowercase();
            (self.remotes.values()).any(|seat| seat.name.to_lowercase() == n)
        };
        if !taken(&name) {
            return name;
        }
        let begin: String = name.chars().take(MAX_PLAYER_NAME_CHARS - 4).collect();
        let numbered = (2..=9).map(|n| format!("{} ({n})", begin.trim_end()));
        numbered.into_iter().find(|n| !taken(n)).unwrap_or(name)
    }

    /// The seats of the connected clients.
    pub fn clients(&self) -> impl Iterator<Item = u8> + '_ {
        self.remotes.keys().copied()
    }

    /// One app frame: `dt` seconds passed, `local` is the host player's input of this frame.
    pub fn frame<G: CoopHost>(&mut self, game: &mut G, local: &NetInput, dt: f32, now_us: u64) {
        self.now_us = now_us;
        self.link.set_tick(self.tick);
        let mut events = std::mem::take(&mut self.deferred);
        events.extend(self.link.poll(now_us));
        for event in events {
            match event {
                HostLinkEvent::Joined { slot, name } => {
                    let name = self.free_name(sanitize_player_name(&name, slot));
                    if let Some((minutes, why)) = self.kept_out_for(slot, &name) {
                        tracing::info!(slot, %name, "co-op: a player who is kept out came back too early");
                        let why = format!("{why}. Try again in {minutes} min");
                        self.link.kick(slot, &why);
                        continue;
                    }
                    if game.add_player(PlayerSlot(slot), &name) {
                        tracing::info!(slot, %name, "co-op: player joined");
                        self.remotes.insert(
                            slot,
                            RemoteInputs {
                                name,
                                // T08-013b: it loads the level first; its stream starts when it says so.
                                loading_since: Some(now_us),
                                ..RemoteInputs::default()
                            },
                        );
                        // The client learns the level before it gets a snapshot.
                        self.announce();
                    } else {
                        tracing::warn!(slot, %name, "co-op: no room for the joining player");
                        self.link.kick(slot, "the game is full");
                    }
                }
                HostLinkEvent::Rejoined { slot } => {
                    // T08-113: a level is announced once and the event kept for seconds only, his seat for a minute:
                    // he may not know which level is played. One he knows already changes nothing.
                    if let Some(seat) = self.remotes.get_mut(&slot) {
                        if let Some(since) = &mut seat.loading_since {
                            *since = now_us;
                        }
                        self.announce();
                    }
                }
                HostLinkEvent::Left { slot } => {
                    if self.remotes.remove(&slot).is_some() {
                        game.remove_player(PlayerSlot(slot));
                        tracing::info!(slot, "co-op: player left");
                    }
                }
                HostLinkEvent::Ready { slot, stamp } => {
                    let current = self.level.as_ref().map(|l| l.counter);
                    if let Some(seat) = self.remotes.get_mut(&slot)
                        && seat.loading_since.is_some()
                        && current == Some(stamp)
                    {
                        seat.loading_since = None;
                        seat.of_old_level = false;
                        // The silence of a seat is counted from here (T08-147), not from the moment it joined.
                        seat.silent_ticks = 0;
                        seat.idle_ticks = 0;
                        // Its first snapshot is the whole world as it is now.
                        game.resync_client(slot);
                        self.link.reset_baseline(slot);
                        tracing::info!(slot, "co-op: a joining player's game is ready");
                    }
                }
                HostLinkEvent::Said { slot, bytes } => {
                    let Some(seat) = self.remotes.get_mut(&slot) else {
                        continue;
                    };
                    seat.idle_ticks = 0;
                    let passed = now_us.saturating_sub(seat.say_at_us);
                    let debt = seat.say_debt_us.saturating_sub(passed) + SAY_COST_US;
                    if debt <= MAX_SAY_DEBT_US
                        && let Ok(text) = std::str::from_utf8(&bytes)
                    {
                        (seat.say_debt_us, seat.say_at_us) = (debt, now_us);
                        game.say(PlayerSlot(slot), text);
                    }
                }
                HostLinkEvent::LateInput { slot, tick, bytes } => {
                    let Some(seat) = self.remotes.get_mut(&slot) else {
                        continue;
                    };
                    if seat.of_old_level || seat.loading_since.is_some() {
                        continue;
                    }
                    if let Some(input) = decode_input(&bytes) {
                        if seat.is_news(&input) {
                            seat.idle_ticks = 0;
                        }
                        seat.note_late(tick, &input);
                    }
                }
                HostLinkEvent::Input { slot, tick, bytes } => {
                    let Some(seat) = self.remotes.get_mut(&slot) else {
                        continue;
                    };
                    let Some(input) = decode_input(&bytes) else {
                        // One line for the first, not one a packet: a client must not fill the host's log.
                        seat.refused += 1;
                        if seat.refused == 1 {
                            tracing::warn!(slot, "co-op: a broken input was dropped");
                        } else if seat.refused == MAX_REFUSED_INPUTS {
                            tracing::warn!(
                                slot,
                                "co-op: a player who sends only broken inputs is thrown out"
                            );
                            self.link
                                .kick(slot, "the host cannot read what your game sends");
                        }
                        continue;
                    };
                    // Late or repeated inputs are of no use.
                    if tick <= seat.used_tick
                        || seat.queue.back().is_some_and(|(t, _)| tick <= *t)
                        || seat.of_old_level
                    {
                        continue;
                    }
                    seat.recent.insert(tick, input.buttons);
                    while seat.recent.len() > REMEMBERED_FRAMES {
                        seat.recent.pop_first();
                    }
                    seat.queue.push_back((tick, input));
                    while seat.queue.len() > MAX_QUEUED_INPUTS {
                        // Merge the oldest into the next so no key press is lost.
                        let (_, old) = seat.queue.pop_front().unwrap_or_default();
                        if let Some((_, next)) = seat.queue.front_mut() {
                            next.pressed |= old.pressed;
                            // T08-182: nor a quick shot or jump.
                            next.buttons |= old.buttons & ONE_THING;
                        }
                    }
                }
            }
        }

        let step_dt = 1.0 / TICK_HZ as f32;
        self.acc += dt.max(0.0);
        self.since.note(local);
        let mut ran = 0;
        let mut first = true;
        while self.acc >= step_dt {
            self.acc -= step_dt;
            if ran == MAX_CATCH_UP {
                self.acc = 0.0;
                break;
            }
            ran += 1;
            let local_now = if first {
                self.since.first_tick(local)
            } else {
                // A press happened once, however many ticks the frame ran.
                NetInput {
                    pressed: 0,
                    ..*local
                }
            };
            first = false;
            self.run_tick(game, local_now, step_dt);
        }
        self.link.flush(now_us);
    }

    fn run_tick<G: CoopHost>(&mut self, game: &mut G, local: NetInput, dt: f32) {
        let mut inputs: Vec<(PlayerSlot, NetInput)> = vec![(PlayerSlot::HOST, local)];
        let now = self.tick;
        for (slot, seat) in &mut self.remotes {
            seat.idle_ticks = seat.idle_ticks.saturating_add(1);
            if seat.loading_since.is_some() {
                game.protect_joiner(*slot);
            }
            if let Some((tick, input)) = seat.queue.pop_front() {
                seat.used_tick = tick;
                if seat.is_news(&input) {
                    seat.idle_ticks = 0;
                }
                seat.last = input;
                seat.silent_ticks = 0;
            } else {
                // No news: keep going as before, without pressing again.
                seat.last.pressed = 0;
                seat.silent_ticks = seat.silent_ticks.saturating_add(1);
                if seat.silent_ticks > REPEAT_HELD_TICKS {
                    // ... for as long as the client's own frame would have run on (T08-147), then he stands still and
                    // does nothing: no walking on, no shooting, no jump.
                    seat.last.movement = [0; 3];
                    seat.last.buttons &= KEPT_WHEN_SILENT;
                }
                if seat.silent_ticks > SILENT_RELEASE_TICKS {
                    // ... until the silence is too long for a lost packet: the keys come up.
                    seat.last.buttons = 0;
                }
                if seat.loading_since.is_none() && seat.silent_ticks.is_multiple_of(LET_GO_TICKS) {
                    game.let_go(PlayerSlot(*slot));
                }
            }
            if seat.loading_since.is_none() && seat.shielded(now) {
                game.protect_joiner(*slot);
            }
            game.set_away(
                PlayerSlot(*slot),
                seat.loading_since.is_some() || seat.silent_ticks > AWAY_TICKS,
            );
            let too_long = seat.idle_ticks.checked_sub(IDLE_TICKS);
            if self.sends_idle_away && too_long.is_some_and(|t| t.is_multiple_of(IDLE_AGAIN_TICKS))
            {
                tracing::info!(slot, name = %seat.name, "co-op: a player who did nothing for {IDLE_MINUTES} minutes is sent away");
                // The number is a part of the sentence the player's game has in his language.
                self.link.kick(
                    *slot,
                    &format!("you did nothing for {IDLE_MINUTES} minutes"),
                );
            }
            let input = seat.with_late(seat.last);
            inputs.push((PlayerSlot(*slot), input));
        }
        self.tick = self.tick.wrapping_add(1);
        // T12-027: a new level's game counts on with the connection, for the shots are judged by this clock.
        game.set_host_tick(self.tick);
        let stepped = std::time::Instant::now();
        game.step(&inputs, dt);
        self.cost.step_ns += stepped.elapsed().as_nanos() as u64;
        self.cost.ticks += 1;

        for event in game.take_events() {
            self.link.send_event(&event);
        }
        if self.tick.is_multiple_of((TICK_HZ / SNAPSHOT_HZ).max(1)) {
            // T08-018b: the host's send path (write every client's snapshot and hand it to the transport).
            profiling::profile_scope!("coop_send_snapshots");
            let counter = self.level.as_ref().map_or(0, |l| l.counter as u8);
            let sending = std::time::Instant::now();
            let mut viewers: Vec<PlayerSlot> = Vec::new();
            for (slot, seat) in &mut self.remotes {
                if let Some(since) = seat.loading_since {
                    if self.now_us.saturating_sub(since) < READY_TIMEOUT_US {
                        continue;
                    }
                    // Never said it was ready (another build, or a load that never ends): stream anyway.
                    tracing::warn!(slot, "co-op: a joining player never said it was ready");
                    seat.loading_since = None;
                    seat.of_old_level = false;
                    game.resync_client(*slot);
                    self.link.reset_baseline(*slot);
                }
                if !self.link.takes_snapshot(*slot) {
                    continue;
                }
                game.set_client_ack(*slot, self.tick, &self.link.acked_snapshots(*slot));
                viewers.push(PlayerSlot(*slot));
            }
            // T08-119: what the snapshots of this tick have in common is made once for all of them.
            let snapshots = game.snapshots(&viewers);
            for (viewer, snapshot) in viewers.iter().zip(snapshots) {
                let Some(seat) = self.remotes.get(&viewer.0) else {
                    continue;
                };
                // The first byte says which start of the level the snapshot is of (the client drops the others).
                let mut bytes = vec![counter];
                bytes.extend(snapshot);
                self.link
                    .send_snapshot(viewer.0, self.tick, seat.used_tick, &bytes);
            }
            let took = sending.elapsed().as_nanos() as u64;
            self.cost.send_ns += took;
            self.cost.sends += 1;
            self.cost.worst_send_ns = self.cost.worst_send_ns.max(took);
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
    /// The newest level announcement of the host (T08-049).
    announced: Option<LevelAnnounce>,
    /// The counter of the level start this client's game is a replica of; `0` until it has one.
    session_counter: u32,
    /// The app decides whether the first announcement is the level it loaded (see [`ClientRuntime::adopt_announced`]); else the
    /// first one is followed at once.
    manual_adopt: bool,
    /// T08-013b: a snapshot of the level start the game follows has been applied, so the host knows we are ready.
    heard_snapshot: bool,
    /// T08-113: the seat given while no game was there to be told of it ([`ClientRuntime::idle`]): the next frame tells it.
    seat_due: Option<u8>,
    /// T08-114: how many hosts were started again under this client.
    hosts_before: u32,
    /// What the player did since the last tick (T03-107).
    since: SinceTick,
    /// T08-147: what came from the host after the frame's share of events was applied, for the next frame.
    backlog: VecDeque<ClientLinkEvent>,
}

/// The `session_counter` of a game that follows a host who is gone: no level start of the next one has this number.
const OF_ANOTHER_HOST: u32 = u32::MAX;

/// The most host events a client applies in one frame (an honest host sends a few per tick). T08-147: the rest wait for the
/// next frame, in order; they were dropped for good before, after the transport had acknowledged them, so that a hitch in a
/// fight cost the key ones (the end of the campaign, a death, an item taken).
const MAX_EVENTS_PER_FRAME: usize = 256;

/// The most link events a client keeps for later frames. Over it the snapshots but the newest go first, then the cosmetic events
/// (a sound, a spark: [`NetEvent::is_key`]) oldest first; the key ones stay up to [`HARD_BACKLOG`], which only a host that floods
/// him can reach.
const MAX_BACKLOG: usize = 4096;
const HARD_BACKLOG: usize = 16 * 1024;

/// Whether losing the event costs the game nothing but a sound or a spark. What cannot be read is dropped first too.
fn is_cosmetic(bytes: &[u8]) -> bool {
    ss2_game::play::coop_replication::NetEvent::decode(bytes).is_none_or(|e| !e.is_key())
}

/// What the game gets of one link event.
enum Delivery {
    /// The connection was accepted: the game becomes a replica of this seat.
    Seat(u8),
    Snapshot {
        tick: u32,
        acked_input_tick: u32,
        bytes: Vec<u8>,
    },
    Event(Vec<u8>),
}

impl<L: ClientLink> ClientRuntime<L> {
    /// How far into the next tick the last frame ended, seconds (T03-107): what the game has not been predicted through yet.
    #[must_use]
    pub fn ahead(&self) -> f32 {
        self.acc
    }

    /// A client loop over a link that is already connecting.
    pub fn new(link: L) -> Self {
        Self {
            link,
            state: ConnState::Connecting,
            input_tick: 0,
            acc: 0.0,
            announced: None,
            session_counter: 0,
            manual_adopt: false,
            heard_snapshot: false,
            seat_due: None,
            hosts_before: 0,
            since: SinceTick::default(),
            backlog: VecDeque::new(),
        }
    }

    /// How many link events wait for the next frame (T08-147).
    #[must_use]
    pub fn backlog_len(&self) -> usize {
        self.backlog.len()
    }

    /// Keeps what waits for the next frame within [`MAX_BACKLOG`].
    fn trim_backlog(&mut self) {
        if self.backlog.len() <= MAX_BACKLOG {
            return;
        }
        // Snapshots: only the newest is of use.
        let newest = self
            .backlog
            .iter()
            .rposition(|e| matches!(e, ClientLinkEvent::Snapshot { .. }));
        let mut index = 0;
        self.backlog.retain(|e| {
            index += 1;
            !matches!(e, ClientLinkEvent::Snapshot { .. }) || Some(index - 1) == newest
        });
        let mut over = self.backlog.len().saturating_sub(MAX_BACKLOG);
        if over > 0 {
            self.backlog.retain(|e| {
                let cosmetic = matches!(e, ClientLinkEvent::Event { bytes }
                    if bytes.first() != Some(&ANNOUNCE_TAG) && is_cosmetic(bytes));
                if cosmetic && over > 0 {
                    over -= 1;
                    return false;
                }
                true
            });
        }
        while self.backlog.len() > HARD_BACKLOG {
            self.backlog.pop_front();
        }
    }

    /// The app compares the announced level with the one it loaded and calls [`adopt_announced`](Self::adopt_announced) or
    /// loads the other level itself.
    pub fn manual_adopt(mut self) -> Self {
        self.manual_adopt = true;
        self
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

    /// The host's newest announcement.
    pub fn announced(&self) -> Option<&LevelAnnounce> {
        self.announced.as_ref()
    }

    /// The counter of the level start the game follows; `0` before it has one.
    pub fn session_counter(&self) -> u32 {
        self.session_counter
    }

    /// How many hosts were started again under this client: level starts are counted anew by each.
    pub fn hosts_before(&self) -> u32 {
        self.hosts_before
    }

    /// The announcement of a level start this client's game is not (yet) a replica of.
    pub fn pending_level(&self) -> Option<&LevelAnnounce> {
        self.announced
            .as_ref()
            .filter(|a| a.counter != self.session_counter)
    }

    /// The game that is running is the announced level start (the first level, whose name the player gave): from now on its
    /// snapshots and events are applied.
    pub fn adopt_announced(&mut self) {
        if let Some(a) = &self.announced {
            self.session_counter = a.counter;
            self.heard_snapshot = false;
            // What waits was said in the level before.
            self.backlog.clear();
        }
    }

    /// T08-191: `own` is what our file of the level the game follows holds. Leaves a host who said that his holds something
    /// else: the same numbers mean different things there, and the two would play different games.
    pub fn leave_another_version(&mut self, own: u64) {
        let theirs = (self.announced.as_ref())
            .filter(|a| a.counter == self.session_counter)
            .and_then(|a| a.mark);
        if own == 0 || theirs.is_none_or(|t| t == own) || self.has_ended() {
            return;
        }
        tracing::warn!(
            ?theirs,
            own,
            "co-op: the host's file of this level is another version"
        );
        self.link.disconnect();
        self.state = ConnState::Lost(ss2_ui::coop_addr::ANOTHER_VERSION_OF_THE_LEVEL.to_owned());
    }

    fn has_ended(&self) -> bool {
        matches!(self.state, ConnState::Lost(_) | ConnState::Refused(_))
    }

    /// `game` is a fresh session of the announced level: it becomes the replica of the seat again and follows the new
    /// level start. The connection, the seat and the input clock stay.
    pub fn rebind<G: CoopReplica>(&mut self, game: &mut G) {
        self.adopt_announced();
        self.acc = 0.0;
        self.seat_due = None;
        if let ConnState::Connected(slot) = self.state {
            game.become_replica(slot);
        }
    }

    fn absorb(&mut self, event: ClientLinkEvent) -> Option<Delivery> {
        match event {
            ClientLinkEvent::Connected { slot } if usize::from(slot) >= MAX_PLAYERS => {
                tracing::warn!(slot, "co-op: the host gave a seat this game does not have");
                self.state = ConnState::Refused("the host answered with a broken seat".to_owned());
                None
            }
            ClientLinkEvent::Connected { slot } => {
                tracing::info!(slot, "co-op: connected to the host");
                self.state = ConnState::Connected(PlayerSlot(slot));
                // A new seat (or the same one won back): the host starts our stream over once it hears we are ready.
                self.heard_snapshot = false;
                Some(Delivery::Seat(slot))
            }
            ClientLinkEvent::AnotherHost => {
                tracing::info!("co-op: the host was started again");
                self.hosts_before += 1;
                self.announced = None;
                self.backlog.clear();
                if self.session_counter != 0 {
                    self.session_counter = OF_ANOTHER_HOST;
                }
                None
            }
            ClientLinkEvent::Refused { reason } => {
                tracing::warn!(%reason, "co-op: the host refused us");
                self.state = ConnState::Refused(reason);
                None
            }
            ClientLinkEvent::Disconnected { reason } => {
                tracing::warn!(%reason, "co-op: connection lost");
                // The link's word for our own goodbye does not take the reason's place.
                let own = ss2_ui::coop_addr::ANOTHER_VERSION_OF_THE_LEVEL;
                if !matches!(&self.state, ConnState::Lost(why) if why == own) {
                    self.state = ConnState::Lost(reason);
                }
                None
            }
            ClientLinkEvent::Snapshot {
                tick,
                acked_input_tick,
                bytes,
            } => {
                // Only the snapshots of the level start the game follows: the first byte is the host's counter.
                let (&c, rest) = bytes.split_first()?;
                let wanted = matches!(self.state, ConnState::Connected(_))
                    && ![0, OF_ANOTHER_HOST].contains(&self.session_counter)
                    && c == self.session_counter as u8;
                if wanted && !self.heard_snapshot {
                    self.heard_snapshot = true;
                    // With the time of this line, how long the join took.
                    tracing::info!(tick, "co-op: first snapshot of the level");
                }
                wanted.then(|| Delivery::Snapshot {
                    tick,
                    acked_input_tick,
                    bytes: rest.to_vec(),
                })
            }
            ClientLinkEvent::Event { bytes } => {
                if let Some(a) = LevelAnnounce::decode(&bytes) {
                    if self
                        .announced
                        .as_ref()
                        .is_none_or(|old| a.counter != old.counter)
                    {
                        tracing::info!(counter = a.counter, level = %a.level, "co-op: the host announced a level");
                        if !self.manual_adopt && self.session_counter == 0 {
                            self.session_counter = a.counter;
                        }
                        self.announced = Some(a);
                    }
                    return None;
                }
                // The events of the host's next level wait until the game has been built for it.
                (matches!(self.state, ConnState::Connected(_))
                    && self.session_counter != 0
                    && self
                        .announced
                        .as_ref()
                        .is_some_and(|a| a.counter == self.session_counter))
                .then_some(Delivery::Event(bytes))
            }
        }
    }

    /// While there is no game to apply things to (a level loads): keeps the connection alive, takes in the host's
    /// announcements and drops the snapshots.
    pub fn idle(&mut self, now_us: u64) {
        for event in self.link.poll(now_us) {
            if let Some(Delivery::Seat(slot)) = self.absorb(event) {
                self.seat_due = Some(slot);
            }
        }
        self.link.flush(now_us);
    }

    /// One app frame. `local` is this frame's input of the local player.
    pub fn frame<G: CoopReplica>(&mut self, game: &mut G, local: &NetInput, dt: f32, now_us: u64) {
        // T08-018b: the client's receive path (poll the transport, read and apply what arrived).
        profiling::profile_scope!("coop_receive");
        if let Some(slot) = self.seat_due.take() {
            game.become_replica(PlayerSlot(slot));
        }
        let mut game_events = 0;
        let mut events = std::mem::take(&mut self.backlog);
        events.extend(self.link.poll(now_us));
        let mut behind = false;
        while let Some(event) = events.pop_front() {
            // The announcement of a level is told once: it does not count, or the player stayed behind.
            let announcement = matches!(&event, ClientLinkEvent::Event { bytes } if bytes.first() == Some(&ANNOUNCE_TAG));
            if !announcement && behind {
                self.backlog.push_back(event);
                continue;
            }
            if matches!(&event, ClientLinkEvent::Event { .. }) && !announcement {
                if game_events == MAX_EVENTS_PER_FRAME {
                    // A host that floods events, or a frame that came late: this one and all after it wait, in order
                    // (the announcements are heard at once).
                    behind = true;
                    self.backlog.push_back(event);
                    continue;
                }
                game_events += 1;
            }
            match self.absorb(event) {
                Some(Delivery::Seat(slot)) => game.become_replica(PlayerSlot(slot)),
                Some(Delivery::Snapshot {
                    tick,
                    acked_input_tick,
                    bytes,
                }) => game.apply_snapshot(tick, acked_input_tick, &bytes),
                Some(Delivery::Event(bytes)) => game.apply_event(&bytes),
                None => {}
            }
        }
        self.trim_backlog();

        if matches!(self.state, ConnState::Connected(_)) && self.pending_level().is_none() {
            let step_dt = 1.0 / TICK_HZ as f32;
            self.acc += dt.max(0.0);
            self.since.note(local);
            let mut ran = 0;
            let mut first = true;
            while self.acc >= step_dt {
                if ran == CLIENT_CATCH_UP {
                    self.acc = 0.0;
                    break;
                }
                let recorded = self.link.recorded_step();
                if matches!(recorded, Some(crate::coop_tape::Next::Wait)) {
                    // The time stays: the tick runs once the next frame has heard what comes before it.
                    self.acc = self.acc.min(CLIENT_CATCH_UP as f32 * step_dt);
                    break;
                }
                self.acc -= step_dt;
                ran += 1;
                let input = if let Some(crate::coop_tape::Next::Input(input)) = recorded {
                    input
                } else if first {
                    self.since.first_tick(local)
                } else {
                    NetInput {
                        pressed: 0,
                        ..*local
                    }
                };
                first = false;
                self.input_tick = self.input_tick.wrapping_add(1);
                self.link.send_input(self.input_tick, &encode_input(&input));
                game.predict(self.input_tick, &input, step_dt);
            }
        }
        // T08-013b: until the first snapshot of this level start arrives, the host hears that the game is ready for it.
        let want = (matches!(self.state, ConnState::Connected(_))
            && ![0, OF_ANOTHER_HOST].contains(&self.session_counter)
            && !self.heard_snapshot
            && self.pending_level().is_none())
        .then_some(self.session_counter);
        self.link.set_ready(want);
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

#[cfg(test)]
#[path = "coop_churn_tests.rs"]
mod churn_tests;
