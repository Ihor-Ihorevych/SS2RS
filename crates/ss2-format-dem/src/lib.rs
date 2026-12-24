//! ss2-format-dem — reader for the original's recorded demos (`.dem`; spec `docs/re/demo-format.md`).
//!
//! A demo is the **client-bound network message stream** the original's server sent to a recorder
//! slot, cut into one block per simulation step, each stamped with the step's time. It holds no
//! player input: it holds what the server decided (entity creates and deletes, member updates,
//! remote calls). Three layers:
//!
//! - [`Demo::from_bytes`]: the container (`DMST` `AVTR` header, `TIME` + `MSGS` blocks, `DMEN`) and
//!   the 19 message types ([`Message`]). Every byte of the three shipped demos is accounted for.
//! - [`bits`]: the bit-packed member bodies of create and update messages
//!   ([`bits::decode_members`]), and [`puppet`]: the member table prefix every puppet (enemies,
//!   NPCs, the player) shares, giving health, alive, position, velocity and heading.
//! - [`calls`]: remote calls by name (pickups, the puppets' animations and shooting, explosions).
//! - [`game_info`]: the statistics and the settings of the recorded game (difficulty, enemy multiplier).
//! - [`timeline`]: an entity timeline built from the stream: when each entity appeared, its class
//!   and parameter file, where it was, when it died and when it was deleted.
//!
//! ```
//! # fn main() -> ss2_core::Result<()> {
//! use ss2_format_dem::{Demo, timeline::Timeline};
//! // In real use `bytes` is `std::fs::read("Demo_0001.dem")?`. This is the smallest demo: a header
//! // (recorder slot 16, start time 0) and the end mark.
//! let mut bytes = b"DMSTAVTR".to_vec();
//! bytes.extend(16u32.to_le_bytes());
//! bytes.extend(b"TIME");
//! bytes.extend(0i64.to_le_bytes());
//! bytes.extend(b"DMEN");
//!
//! let demo = Demo::from_bytes(&bytes)?;
//! println!("{} s on {}", demo.duration_seconds(), demo.world().unwrap_or("?"));
//! for entity in Timeline::build(&demo).puppets() {
//!     println!("{:?} {:?}", entity.params, entity.created_at);
//! }
//! # assert_eq!(demo.recorder_slot, 16);
//! # Ok(())
//! # }
//! ```
//!
//! The reader is safe on arbitrary input: every length is checked against the bytes left before
//! anything is allocated, and nothing recurses.

pub mod bits;
pub mod calls;
pub mod classes;
pub mod game_info;
pub mod members;
pub mod puppet;
pub mod timeline;

#[cfg(test)]
mod tests;

use ss2_core::{Error, Result};

const WHAT: &str = ".dem demo";

/// Units of the engine's `Time` per second: a `Time` is a signed 64-bit count of 2^-32 s.
pub const TIME_UNITS_PER_SECOND: f64 = 4_294_967_296.0;

/// The 19 message types of the original's network layer, by their numbers (spec section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MessageType {
    /// 1, client to server: connect request. Not stored in demos.
    ReqConnect = 1,
    /// 2: authentication challenge. Not stored in demos.
    ReqChallenge = 2,
    /// 3: challenge response. Not stored in demos.
    RepChallenge = 3,
    /// 4: connect response (version, message, world, accepted, client index, time).
    RepConnect = 4,
    /// 5: disconnect with a reason.
    Disconnect = 5,
    /// 6: session parameters.
    SessionParams = 6,
    /// 7: entity remap list (level entity id, server handle).
    RemapList = 7,
    /// 8: module index (the code module that defines entity classes).
    ModuleIndex = 8,
    /// 9: string table entry.
    StringIndex = 9,
    /// 10: create a dynamic entity.
    CreateEntity = 10,
    /// 11: delete an entity.
    DeleteEntity = 11,
    /// 12: member update.
    Update = 12,
    /// 13: first update of a static (level) entity.
    InitialUpdate = 13,
    /// 14: reliable remote call.
    ReliableRpc = 14,
    /// 15: unreliable remote call.
    UnreliableRpc = 15,
    /// 16: keep-alive.
    KeepAlive = 16,
    /// 17: reliable keep-alive.
    ReliableKeepAlive = 17,
    /// 18: the server is about to change worlds.
    PreWorldChange = 18,
    /// 19: the world change finished.
    PostWorldChange = 19,
}

impl MessageType {
    /// The type for a message number, if it is one of the 19.
    pub fn from_number(n: u8) -> Option<Self> {
        use MessageType::*;
        Some(match n {
            1 => ReqConnect,
            2 => ReqChallenge,
            3 => RepChallenge,
            4 => RepConnect,
            5 => Disconnect,
            6 => SessionParams,
            7 => RemapList,
            8 => ModuleIndex,
            9 => StringIndex,
            10 => CreateEntity,
            11 => DeleteEntity,
            12 => Update,
            13 => InitialUpdate,
            14 => ReliableRpc,
            15 => UnreliableRpc,
            16 => KeepAlive,
            17 => ReliableKeepAlive,
            18 => PreWorldChange,
            19 => PostWorldChange,
            _ => return None,
        })
    }

    /// The original's name for the type (`NMT_…` without the prefix).
    pub fn name(self) -> &'static str {
        use MessageType::*;
        match self {
            ReqConnect => "REQ_CONNECT",
            ReqChallenge => "REQ_CHALLENGE",
            RepChallenge => "REP_CHALLENGE",
            RepConnect => "REP_CONNECT",
            Disconnect => "DISCONNECT",
            SessionParams => "SESSIONPARAMS",
            RemapList => "REMAPLIST",
            ModuleIndex => "MODULEINDEX",
            StringIndex => "STRINGINDEX",
            CreateEntity => "CREATE_ENTITY",
            DeleteEntity => "DELETE_ENTITY",
            Update => "UPDATE",
            InitialUpdate => "INITIAL_UPDATE",
            ReliableRpc => "RELIABLE_RPC",
            UnreliableRpc => "UNRELIABLE_RPC",
            KeepAlive => "KEEPALIVE",
            ReliableKeepAlive => "RELIABLE_KEEPALIVE",
            PreWorldChange => "PRE_WORLD_CHANGE",
            PostWorldChange => "POST_WORLD_CHANGE",
        }
    }
}

/// One message of the stream. Strings are kept as bytes (the original writes 8-bit text).
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Connect response: the first message of every demo.
    RepConnect {
        /// The server's version string (`$Version: Serious Sam 2; 2.068.00:61409; …$`).
        version: Vec<u8>,
        /// `DemoRec` in a demo (a refusal text or `Connection accepted` on a network link).
        message: Vec<u8>,
        /// The world file path, for example `Content/SeriousSam2/Levels/…/2_3_Branchester.wld`.
        world: Vec<u8>,
        /// Accepted flag.
        accepted: u8,
        /// The client index of the receiver (16 in the shipped demos: the host's own slot).
        client_index: u8,
        /// The server's simulation time at the snapshot, in `Time` units.
        time: i64,
    },
    /// Disconnect with a reason.
    Disconnect {
        /// The reason text (translated by the receiver).
        reason: Vec<u8>,
    },
    /// Session parameters.
    SessionParams {
        /// Bandwidth cap (10,000 in the shipped demos).
        bandwidth: u32,
        /// The avatar position the receiver reported (zero in demos).
        avatar: [f32; 3],
        /// Two bytes of unknown meaning.
        unknown: [u8; 2],
        /// Pause requested.
        pause_requested: u8,
        /// Paused.
        paused: u8,
    },
    /// Remap list: (entity id in the level file, server handle) pairs.
    RemapList(Vec<(u32, u32)>),
    /// Module index: a code module that defines entity classes, and its index.
    ModuleIndex {
        /// Module path, `Bin/Sam2Game.module` in the shipped demos.
        name: Vec<u8>,
        /// Its index (the create message's module byte refers to it).
        index: u8,
    },
    /// String table entry: later member values refer to strings by this index. An index can be
    /// assigned again later in the stream; the newest string wins.
    StringIndex {
        /// The string (a resource path, an animation or mechanism name, …).
        string: Vec<u8>,
        /// Its index.
        index: u32,
    },
    /// Create a dynamic entity.
    CreateEntity {
        /// The server's handle for the new entity.
        handle: u32,
        /// The entity's id in the level file, or `u32::MAX` for an entity made at run time.
        level_id: u32,
        /// Index of the module that defines the class ([`Message::ModuleIndex`]).
        module: u8,
        /// The class code (the same numbers as the world files' entity class codes, see
        /// [`classes::class_name`]).
        class_code: u32,
        /// The entity's initial state: a bit-packed member body ([`bits::decode_members`]),
        /// the difference from the class defaults.
        body: Vec<u8>,
    },
    /// Delete an entity.
    DeleteEntity {
        /// The server handle.
        handle: u32,
    },
    /// A member update (`initial` = the first update of a static level entity).
    Update {
        /// The server handle.
        handle: u32,
        /// The bit-packed member body; empty when nothing differs from the baseline.
        body: Vec<u8>,
        /// `true` for message 13 (initial update), `false` for 12.
        initial: bool,
    },
    /// A remote call.
    Rpc {
        /// `true` for message 14.
        reliable: bool,
        /// A flag byte.
        flags: u8,
        /// The target entity's handle.
        handle: u32,
        /// The function id.
        function: u32,
        /// The packed arguments.
        args: Vec<u8>,
    },
    /// A keep-alive (`reliable` = message 17).
    KeepAlive {
        /// `true` for message 17.
        reliable: bool,
    },
    /// The server is about to change worlds.
    PreWorldChange {
        /// The next world.
        world: Vec<u8>,
    },
    /// The world change finished.
    PostWorldChange {
        /// Success flag.
        ok: u8,
    },
}

impl Message {
    /// The message's type.
    pub fn kind(&self) -> MessageType {
        match self {
            Message::RepConnect { .. } => MessageType::RepConnect,
            Message::Disconnect { .. } => MessageType::Disconnect,
            Message::SessionParams { .. } => MessageType::SessionParams,
            Message::RemapList(_) => MessageType::RemapList,
            Message::ModuleIndex { .. } => MessageType::ModuleIndex,
            Message::StringIndex { .. } => MessageType::StringIndex,
            Message::CreateEntity { .. } => MessageType::CreateEntity,
            Message::DeleteEntity { .. } => MessageType::DeleteEntity,
            Message::Update { initial: false, .. } => MessageType::Update,
            Message::Update { initial: true, .. } => MessageType::InitialUpdate,
            Message::Rpc { reliable: true, .. } => MessageType::ReliableRpc,
            Message::Rpc {
                reliable: false, ..
            } => MessageType::UnreliableRpc,
            Message::KeepAlive { reliable: false } => MessageType::KeepAlive,
            Message::KeepAlive { reliable: true } => MessageType::ReliableKeepAlive,
            Message::PreWorldChange { .. } => MessageType::PreWorldChange,
            Message::PostWorldChange { .. } => MessageType::PostWorldChange,
        }
    }
}

/// One block: the messages the server produced in one simulation step.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// The step's time (`Time` units); playback hands the block over once its clock reaches it.
    pub time: i64,
    /// The messages, in stream order.
    pub messages: Vec<Message>,
}

/// A whole demo file.
#[derive(Clone, Debug, PartialEq)]
pub struct Demo {
    /// The `u32` after `DMST` `AVTR`: the recorder's client slot (16 in the shipped demos).
    pub recorder_slot: u32,
    /// The time of the header's `TIME` chunk: playback sets its clock to it when the file opens.
    pub start_time: i64,
    /// The blocks, in file order. The first block repeats the header time and carries the join
    /// snapshot. A `TIME` chunk not followed by `MSGS` would make an empty block (none occurs in
    /// the shipped demos).
    pub blocks: Vec<Block>,
}

struct Cursor<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Cursor<'a> {
    fn err(&self, detail: impl Into<String>) -> Error {
        Error::invalid(WHAT, format!("{} at byte {}", detail.into(), self.p))
    }
    fn left(&self) -> usize {
        self.d.len() - self.p
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.left() < n {
            return Err(self.err(format!("needs {n} bytes, {} left", self.left())));
        }
        let s = &self.d[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i64(&mut self) -> Result<i64> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(i64::from_le_bytes(a))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn string(&mut self) -> Result<Vec<u8>> {
        let n = self.u16()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn peek4(&self) -> Option<&'a [u8]> {
        self.d.get(self.p..self.p + 4)
    }
}

impl Demo {
    /// Parses a whole demo. Fails on anything the format does not allow: a wrong header, a
    /// message type outside 4 to 19 (types 1 to 3 never travel to a client), a length that runs
    /// past the end, a missing `DMEN`, or bytes after it.
    pub fn from_bytes(d: &[u8]) -> Result<Demo> {
        let mut c = Cursor { d, p: 0 };
        if c.take(8)? != b"DMSTAVTR" {
            return Err(Error::invalid(WHAT, "does not start with DMSTAVTR"));
        }
        let recorder_slot = c.u32()?;
        if c.take(4)? != b"TIME" {
            return Err(c.err("expected the header TIME chunk"));
        }
        let start_time = c.i64()?;
        let mut blocks: Vec<Block> = Vec::new();
        loop {
            match c.peek4() {
                Some(b"TIME") => {
                    c.p += 4;
                    let time = c.i64()?;
                    blocks.push(Block {
                        time,
                        messages: Vec::new(),
                    });
                }
                Some(b"MSGS") => {
                    if blocks.is_empty() {
                        return Err(c.err("MSGS before the first block TIME"));
                    }
                    c.p += 4;
                }
                Some(b"DMEN") => {
                    c.p += 4;
                    break;
                }
                _ => {
                    let Some(block) = blocks.last_mut() else {
                        return Err(c.err("message before the first block TIME"));
                    };
                    let m = read_message(&mut c)?;
                    block.messages.push(m);
                }
            }
        }
        if c.left() != 0 {
            return Err(c.err(format!("{} bytes after DMEN", c.left())));
        }
        Ok(Demo {
            recorder_slot,
            start_time,
            blocks,
        })
    }

    /// Every message with its block time, in stream order.
    pub fn messages(&self) -> impl Iterator<Item = (i64, &Message)> {
        self.blocks
            .iter()
            .flat_map(|b| b.messages.iter().map(move |m| (b.time, m)))
    }

    /// The connect response (the first message of a demo), if present.
    pub fn connect(&self) -> Option<&Message> {
        self.messages()
            .map(|(_, m)| m)
            .find(|m| matches!(m, Message::RepConnect { .. }))
    }

    /// The world path the demo was recorded on, from the connect response.
    pub fn world(&self) -> Option<&str> {
        match self.connect()? {
            Message::RepConnect { world, .. } => std::str::from_utf8(world).ok(),
            _ => None,
        }
    }

    /// The version string of the recording build.
    pub fn version(&self) -> Option<&str> {
        match self.connect()? {
            Message::RepConnect { version, .. } => std::str::from_utf8(version).ok(),
            _ => None,
        }
    }

    /// Seconds from the header time to the last block.
    pub fn duration_seconds(&self) -> f64 {
        self.blocks
            .last()
            .map_or(0.0, |b| seconds_between(self.start_time, b.time))
    }

    /// Number of messages per type.
    pub fn counts(&self) -> std::collections::BTreeMap<MessageType, usize> {
        let mut out = std::collections::BTreeMap::new();
        for (_, m) in self.messages() {
            *out.entry(m.kind()).or_insert(0) += 1;
        }
        out
    }
}

/// Seconds from `from` to `to` (both `Time` units).
pub fn seconds_between(from: i64, to: i64) -> f64 {
    (to.wrapping_sub(from)) as f64 / TIME_UNITS_PER_SECOND
}

fn read_message(c: &mut Cursor<'_>) -> Result<Message> {
    let n = c.u8()?;
    let Some(t) = MessageType::from_number(n) else {
        return Err(c.err(format!("invalid message type {n}")));
    };
    use MessageType as T;
    Ok(match t {
        T::ReqConnect | T::ReqChallenge | T::RepChallenge => {
            return Err(c.err(format!(
                "message type {n} is client-to-server, not in a demo"
            )));
        }
        T::RepConnect => {
            let version = c.string()?;
            let message = c.string()?;
            let world = c.string()?;
            let accepted = c.u8()?;
            let client_index = c.u8()?;
            let time = c.i64()?;
            Message::RepConnect {
                version,
                message,
                world,
                accepted,
                client_index,
                time,
            }
        }
        T::Disconnect => Message::Disconnect {
            reason: c.string()?,
        },
        T::SessionParams => {
            let bandwidth = c.u32()?;
            let avatar = [c.f32()?, c.f32()?, c.f32()?];
            let unknown = [c.u8()?, c.u8()?];
            let pause_requested = c.u8()?;
            let paused = c.u8()?;
            Message::SessionParams {
                bandwidth,
                avatar,
                unknown,
                pause_requested,
                paused,
            }
        }
        T::RemapList => {
            let count = c.u16()? as usize;
            let raw = c.take(count * 8)?;
            let pairs = raw
                .chunks(8)
                .map(|p| {
                    (
                        u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                        u32::from_le_bytes([p[4], p[5], p[6], p[7]]),
                    )
                })
                .collect();
            Message::RemapList(pairs)
        }
        T::ModuleIndex => {
            let name = c.string()?;
            Message::ModuleIndex {
                name,
                index: c.u8()?,
            }
        }
        T::StringIndex => {
            let string = c.string()?;
            Message::StringIndex {
                string,
                index: c.u32()?,
            }
        }
        T::CreateEntity => {
            let handle = c.u32()?;
            let level_id = c.u32()?;
            let module = c.u8()?;
            let class_code = c.u32()?;
            let size = c.u16()? as usize;
            let body = c.take(size)?.to_vec();
            Message::CreateEntity {
                handle,
                level_id,
                module,
                class_code,
                body,
            }
        }
        T::DeleteEntity => Message::DeleteEntity { handle: c.u32()? },
        T::Update | T::InitialUpdate => {
            let handle = c.u32()?;
            let size = c.u8()? as usize;
            let body = c.take(size)?.to_vec();
            Message::Update {
                handle,
                body,
                initial: t == T::InitialUpdate,
            }
        }
        T::ReliableRpc | T::UnreliableRpc => {
            let flags = c.u8()?;
            let handle = c.u32()?;
            let function = c.u32()?;
            let size = c.u16()? as usize;
            let args = c.take(size)?.to_vec();
            Message::Rpc {
                reliable: t == T::ReliableRpc,
                flags,
                handle,
                function,
                args,
            }
        }
        T::KeepAlive => Message::KeepAlive { reliable: false },
        T::ReliableKeepAlive => Message::KeepAlive { reliable: true },
        T::PreWorldChange => Message::PreWorldChange { world: c.string()? },
        T::PostWorldChange => Message::PostWorldChange { ok: c.u8()? },
    })
}
