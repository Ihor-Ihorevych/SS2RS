//! The co-op datagrams that travel next to the session messages (`ss2_net::session`).
//!
//! Session messages use tags 1 to 5; everything here starts with a tag of 0x10 or more, so one
//! first byte tells the two apart. Payloads from the game are opaque bytes. All integers are
//! little endian. A datagram never exceeds [`crate::MAX_DATAGRAM`].

use crate::MAX_DATAGRAM;

/// Revision of the co-op datagrams (this module and `delta`) and of the session messages (`ss2_net::session`). Raise it
/// (never lower it) with every change of their bytes: it is part of the number the connect handshake carries (T08-080).
pub const LAYOUT: u16 = 2;

/// The first tag that belongs to this module (session messages use the ones below it).
pub const FIRST_WIRE_TAG: u8 = 0x10;
/// "No baseline": the snapshot is a full one.
pub const NO_BASELINE: u32 = u32::MAX;
/// The most bytes of snapshot data in one fragment.
pub const FRAGMENT_PAYLOAD: usize = 1000;
/// The most fragments one snapshot may have.
pub const MAX_FRAGMENTS: usize = 1024;
/// The most bytes of one input frame.
pub const MAX_INPUT_BYTES: usize = 256;
/// The most bytes of one reliable event.
pub const MAX_EVENT_BYTES: usize = 900;

const TAG_INPUT: u8 = 0x10;
const TAG_INPUT_ACK: u8 = 0x11;
const TAG_EVENTS: u8 = 0x12;
const TAG_EVENT_ACK: u8 = 0x13;
const TAG_SNAPSHOT: u8 = 0x14;
const TAG_PING: u8 = 0x15;
const TAG_PONG: u8 = 0x16;
const TAG_SNAPSHOT_ACK: u8 = 0x17;
const TAG_UNKNOWN: u8 = 0x18;
const TAG_READY: u8 = 0x19;
const TAG_SAY: u8 = 0x1A;
const TAG_SAY_ACK: u8 = 0x1B;
const TAG_CAN: u8 = 0x1C;
const TAG_SNAPSHOT_MOVED: u8 = 0x1D;
const TAG_WORD: u8 = 0x1E;
const TAG_TOGETHER: u8 = 0x1F;
const TAG_MODS: u8 = 0x20;

/// [`Wire::Can`]: understands snapshots coded by [`crate::delta::encode_moved`] (T08-168).
pub const CAN_MOVED: u32 = 1;
/// [`Wire::Can`]: understands several messages in one datagram ([`Bundle`], T08-143).
pub const CAN_TOGETHER: u32 = 2;
/// The most messages of one [`Bundle`] that are read: an honest one has five or so, and each may ask for an answer.
const MAX_TOGETHER: usize = 16;

/// The most bytes of one [`Wire::Mods`].
pub const MAX_MODS_BYTES: usize = 800;

/// The most bytes of one [`Wire::Say`].
pub const MAX_SAY_BYTES: usize = 800;

/// One reliable event on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireEvent {
    /// The sequence number, from 1.
    pub seq: u64,
    /// The host tick it happened on.
    pub tick: u32,
    /// The game's bytes.
    pub bytes: Vec<u8>,
}

/// A co-op datagram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wire {
    /// Client to host: the latest unacknowledged inputs, oldest first.
    Input {
        /// `(tick, bytes)` pairs.
        frames: Vec<(u32, Vec<u8>)>,
    },
    /// Host to client: every input up to this tick is in.
    InputAck {
        /// The tick.
        tick: u32,
    },
    /// Host to client: the events not yet acknowledged, oldest first.
    Events {
        /// The oldest sequence number the host still has.
        oldest_seq: u64,
        /// The events.
        events: Vec<WireEvent>,
    },
    /// Client to host: every event up to this sequence number has been delivered.
    EventAck {
        /// The sequence number.
        seq: u64,
    },
    /// Host to client: one fragment of a snapshot.
    Snapshot {
        /// The host tick of the snapshot.
        tick: u32,
        /// The host has every input of this client up to this tick.
        acked_input_tick: u32,
        /// The tick of the snapshot this one is a delta against, or [`NO_BASELINE`].
        baseline_tick: u32,
        /// Which fragment this is.
        index: u16,
        /// How many fragments the snapshot has.
        count: u16,
        /// Coded by [`crate::delta::encode_moved`] and not by [`crate::delta::encode_delta`] (T08-168; a tag of its own,
        /// sent only to a client that said [`CAN_MOVED`]).
        moved: bool,
        /// The fragment's bytes.
        data: Vec<u8>,
    },
    /// Client to host: a time-sync ping.
    Ping {
        /// The client's clock when it was sent.
        client_us: u64,
    },
    /// Host to client: the answer to a ping.
    Pong {
        /// The client's stamp, echoed.
        client_us: u64,
        /// The host's clock.
        server_us: u64,
    },
    /// Client to host: the newest snapshot completed (rebuilt in full); a valid baseline for deltas.
    SnapshotAck {
        /// The host tick of that snapshot.
        tick: u32,
        /// Which of the 64 snapshot ticks before `tick` were rebuilt too: bit `i` is tick `tick - 1 - i` (T08-069).
        /// The host counts a snapshot as lost only when its bit is clear.
        recent: u64,
    },
    /// Client to host, and since T08-143 the host's answer to it (T08-168): what this side understands beyond the first version of the protocol, a bit each
    /// ([`CAN_MOVED`]). Sent with every ping, so that it needs no answer; a host that does not know the tag ignores it, and a
    /// client that never says it is sent what every version understands.
    Can {
        /// The bits; unknown ones mean nothing.
        bits: u32,
    },
    /// Both ways (T08-171): the app's word of how things stand with it now; the newest one counts. Told again and again, so
    /// that it needs no answer. A host tells his to those only who told him theirs: the others do not know the tag.
    Word {
        /// The app's bits.
        word: u32,
    },
    /// Host to client: "I do not know you (any more); join again with your token". One byte, sent
    /// in reply to a datagram from an address that has no connection (for example after a long stall).
    Unknown,
    /// Client to host (T08-013b): "my game is built for the level start `stamp` and can use a snapshot now". Sent
    /// again with every flush until the first snapshot arrives; the host then starts the client's stream over with a
    /// whole snapshot. (A client that is still loading its level must not get a stream: it would confirm snapshots
    /// its game threw away.)
    Ready {
        /// The game's own number of the level start (opaque here).
        stamp: u32,
    },
    /// Client to host (T10-014b): something the player says. Sent again until its [`Wire::SayAck`] arrives; the next one
    /// waits until then.
    Say {
        /// Counts what this client said, from 1.
        seq: u32,
        /// The app's bytes, at most [`MAX_SAY_BYTES`].
        bytes: Vec<u8>,
    },
    /// Host to client: what was said under this number is in.
    SayAck {
        /// The number.
        seq: u32,
    },
    /// Host to a guest that is refused because its mods differ, just before the refusal: which mods the host plays with
    /// (T13-006b).
    Mods {
        /// The app's bytes, at most [`MAX_MODS_BYTES`].
        bytes: Vec<u8>,
    },
}

/// Several messages on their way in one datagram (T08-143): the tag, then each with its length (`u16`) before it. Every datagram
/// costs 28 bytes of headers and more on a phone's radio, and a client has two or three things to say in every tick. Sent only to one
/// who said [`CAN_TOGETHER`].
#[derive(Debug, Default)]
pub struct Bundle {
    bytes: Vec<u8>,
    count: usize,
}

impl Bundle {
    /// Adds `msg`; what was in it already is returned to be sent when there is no room for both.
    pub fn add(&mut self, msg: &Wire) -> Option<Vec<u8>> {
        let one = encode(msg);
        let full = self.count >= MAX_TOGETHER || self.bytes.len() + 3 + one.len() > MAX_DATAGRAM;
        let before = if full { self.take() } else { None };
        if self.bytes.is_empty() {
            self.bytes.push(TAG_TOGETHER);
        }
        put_blob(&mut self.bytes, &one);
        self.count += 1;
        before
    }

    /// The datagram with all that is in it, which is then empty; a single message goes as itself.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        let bytes = std::mem::take(&mut self.bytes);
        match std::mem::take(&mut self.count) {
            0 => None,
            1 => Some(bytes[3..].to_vec()),
            _ => Some(bytes),
        }
    }
}

/// The messages of a datagram: one, or those of a [`Bundle`]. What cannot be read of one is left out, and none is in another.
pub fn decode_all(bytes: &[u8]) -> Vec<Wire> {
    let Some((&TAG_TOGETHER, rest)) = bytes.split_first() else {
        return decode(bytes).into_iter().collect();
    };
    let mut r = Reader { b: rest };
    let mut out = Vec::new();
    for _ in 0..MAX_TOGETHER {
        let Ok(one) = r.blob() else { break };
        out.extend(decode(&one));
    }
    out
}

/// Why bytes are not a wire message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    /// Nothing, or a tag that is not a wire tag.
    BadTag,
    /// Shorter than its own fields say.
    Truncated,
    /// Fields that cannot be true (a fragment index past the count, too many fragments).
    Invalid,
}

struct Reader<'a> {
    b: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.b.len() < n {
            return Err(WireError::Truncated);
        }
        let (h, t) = self.b.split_at(n);
        self.b = t;
        Ok(h)
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, WireError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
    fn blob(&mut self) -> Result<Vec<u8>, WireError> {
        let n = usize::from(self.u16()?);
        Ok(self.take(n)?.to_vec())
    }
}

fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
    let n = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&bytes[..usize::from(n)]);
}

/// Encodes a message. The caller keeps it within [`MAX_DATAGRAM`] (`debug_assert`ed).
pub fn encode(msg: &Wire) -> Vec<u8> {
    let mut o = Vec::new();
    match msg {
        Wire::Input { frames } => {
            o.push(TAG_INPUT);
            o.push(u8::try_from(frames.len()).unwrap_or(u8::MAX));
            for (tick, bytes) in frames.iter().take(255) {
                o.extend_from_slice(&tick.to_le_bytes());
                put_blob(&mut o, bytes);
            }
        }
        Wire::InputAck { tick } => {
            o.push(TAG_INPUT_ACK);
            o.extend_from_slice(&tick.to_le_bytes());
        }
        Wire::Events { oldest_seq, events } => {
            o.push(TAG_EVENTS);
            o.extend_from_slice(&oldest_seq.to_le_bytes());
            o.push(u8::try_from(events.len()).unwrap_or(u8::MAX));
            for e in events.iter().take(255) {
                o.extend_from_slice(&e.seq.to_le_bytes());
                o.extend_from_slice(&e.tick.to_le_bytes());
                put_blob(&mut o, &e.bytes);
            }
        }
        Wire::EventAck { seq } => {
            o.push(TAG_EVENT_ACK);
            o.extend_from_slice(&seq.to_le_bytes());
        }
        Wire::Snapshot {
            tick,
            acked_input_tick,
            baseline_tick,
            index,
            count,
            moved,
            data,
        } => {
            o.push(if *moved {
                TAG_SNAPSHOT_MOVED
            } else {
                TAG_SNAPSHOT
            });
            o.extend_from_slice(&tick.to_le_bytes());
            o.extend_from_slice(&acked_input_tick.to_le_bytes());
            o.extend_from_slice(&baseline_tick.to_le_bytes());
            o.extend_from_slice(&index.to_le_bytes());
            o.extend_from_slice(&count.to_le_bytes());
            put_blob(&mut o, data);
        }
        Wire::Ping { client_us } => {
            o.push(TAG_PING);
            o.extend_from_slice(&client_us.to_le_bytes());
        }
        Wire::Pong {
            client_us,
            server_us,
        } => {
            o.push(TAG_PONG);
            o.extend_from_slice(&client_us.to_le_bytes());
            o.extend_from_slice(&server_us.to_le_bytes());
        }
        Wire::SnapshotAck { tick, recent } => {
            o.push(TAG_SNAPSHOT_ACK);
            o.extend_from_slice(&tick.to_le_bytes());
            o.extend_from_slice(&recent.to_le_bytes());
        }
        Wire::Can { bits } => {
            o.push(TAG_CAN);
            o.extend_from_slice(&bits.to_le_bytes());
        }
        Wire::Word { word } => {
            o.push(TAG_WORD);
            o.extend_from_slice(&word.to_le_bytes());
        }
        Wire::Unknown => o.push(TAG_UNKNOWN),
        Wire::Ready { stamp } => {
            o.push(TAG_READY);
            o.extend_from_slice(&stamp.to_le_bytes());
        }
        Wire::Say { seq, bytes } => {
            o.push(TAG_SAY);
            o.extend_from_slice(&seq.to_le_bytes());
            put_blob(&mut o, bytes);
        }
        Wire::SayAck { seq } => {
            o.push(TAG_SAY_ACK);
            o.extend_from_slice(&seq.to_le_bytes());
        }
        Wire::Mods { bytes } => {
            o.push(TAG_MODS);
            put_blob(&mut o, bytes);
        }
    }
    debug_assert!(o.len() <= MAX_DATAGRAM, "wire datagram too large");
    o
}

/// Decodes a datagram that starts with a wire tag.
///
/// # Errors
/// [`WireError`] if the bytes are not a well-formed wire message.
pub fn decode(bytes: &[u8]) -> Result<Wire, WireError> {
    let mut r = Reader { b: bytes };
    let tag = r.u8().map_err(|_| WireError::BadTag)?;
    Ok(match tag {
        TAG_INPUT => {
            let n = r.u8()?;
            let mut frames = Vec::new();
            for _ in 0..n {
                let tick = r.u32()?;
                frames.push((tick, r.blob()?));
            }
            Wire::Input { frames }
        }
        TAG_INPUT_ACK => Wire::InputAck { tick: r.u32()? },
        TAG_EVENTS => {
            let oldest_seq = r.u64()?;
            let n = r.u8()?;
            let mut events = Vec::new();
            for _ in 0..n {
                let seq = r.u64()?;
                let tick = r.u32()?;
                let bytes = r.blob()?;
                if bytes.len() > MAX_EVENT_BYTES {
                    return Err(WireError::Invalid);
                }
                events.push(WireEvent { seq, tick, bytes });
            }
            Wire::Events { oldest_seq, events }
        }
        TAG_EVENT_ACK => Wire::EventAck { seq: r.u64()? },
        TAG_SNAPSHOT | TAG_SNAPSHOT_MOVED => {
            let tick = r.u32()?;
            let acked_input_tick = r.u32()?;
            let baseline_tick = r.u32()?;
            let index = r.u16()?;
            let count = r.u16()?;
            if count == 0 || usize::from(count) > MAX_FRAGMENTS || index >= count {
                return Err(WireError::Invalid);
            }
            let data = r.blob()?;
            // An honest host never sends more than a fragment's worth.
            if data.len() > FRAGMENT_PAYLOAD {
                return Err(WireError::Invalid);
            }
            Wire::Snapshot {
                tick,
                acked_input_tick,
                baseline_tick,
                index,
                count,
                moved: tag == TAG_SNAPSHOT_MOVED,
                data,
            }
        }
        TAG_CAN => Wire::Can { bits: r.u32()? },
        TAG_WORD => Wire::Word { word: r.u32()? },
        TAG_PING => Wire::Ping {
            client_us: r.u64()?,
        },
        TAG_PONG => Wire::Pong {
            client_us: r.u64()?,
            server_us: r.u64()?,
        },
        TAG_SNAPSHOT_ACK => Wire::SnapshotAck {
            tick: r.u32()?,
            recent: r.u64()?,
        },
        TAG_UNKNOWN => Wire::Unknown,
        TAG_READY => Wire::Ready { stamp: r.u32()? },
        TAG_SAY => {
            let seq = r.u32()?;
            let bytes = r.blob()?;
            if bytes.len() > MAX_SAY_BYTES {
                return Err(WireError::Invalid);
            }
            Wire::Say { seq, bytes }
        }
        TAG_SAY_ACK => Wire::SayAck { seq: r.u32()? },
        TAG_MODS => {
            let bytes = r.blob()?;
            if bytes.len() > MAX_MODS_BYTES {
                return Err(WireError::Invalid);
            }
            Wire::Mods { bytes }
        }
        _ => return Err(WireError::BadTag),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_holds_what_fits_and_nothing_nested() {
        let mut b = Bundle::default();
        assert_eq!(b.take(), None);
        let ack = Wire::EventAck { seq: 7 };
        assert_eq!(b.add(&ack), None);
        assert_eq!(b.take(), Some(encode(&ack)), "one goes as itself");
        let input = Wire::Input {
            frames: vec![(5, vec![1; 200]); 3],
        };
        assert_eq!(b.add(&input), None);
        assert_eq!(b.add(&ack), None);
        let full = b.add(&input).expect("no room for a second one");
        assert!(full.len() <= MAX_DATAGRAM);
        assert_eq!(decode_all(&full), [input.clone(), ack.clone()]);
        assert_eq!(b.take(), Some(encode(&input)));
        // Cut anywhere it gives what is whole.
        for n in 0..full.len() {
            assert!(decode_all(&full[..n]).len() < 2);
        }
        // One in another is not read, and of a flood of small ones a few.
        let mut nested = vec![TAG_TOGETHER];
        put_blob(&mut nested, &full);
        assert_eq!(decode_all(&nested), []);
        let mut many = vec![TAG_TOGETHER];
        for _ in 0..100 {
            put_blob(&mut many, &encode(&Wire::Ping { client_us: 1 }));
        }
        assert_eq!(decode_all(&many).len(), MAX_TOGETHER);
        assert_eq!(decode(&full), Err(WireError::BadTag), "an older version");
    }

    #[test]
    fn every_message_round_trips() {
        let msgs = [
            Wire::Input {
                frames: vec![(5, vec![1, 2]), (6, vec![])],
            },
            Wire::InputAck { tick: 9 },
            Wire::Mods {
                bytes: vec![1, 2, 3],
            },
            Wire::Events {
                oldest_seq: 3,
                events: vec![WireEvent {
                    seq: 3,
                    tick: 4,
                    bytes: vec![7; 10],
                }],
            },
            Wire::EventAck { seq: 77 },
            Wire::Snapshot {
                tick: 1,
                acked_input_tick: 2,
                baseline_tick: NO_BASELINE,
                index: 1,
                count: 3,
                moved: false,
                data: vec![9; 100],
            },
            Wire::Snapshot {
                tick: 4,
                acked_input_tick: 2,
                baseline_tick: 1,
                index: 0,
                count: 1,
                moved: true,
                data: vec![9; 10],
            },
            Wire::Can { bits: CAN_MOVED },
            Wire::Word { word: 0x0102_0304 },
            Wire::Ping { client_us: 5 },
            Wire::Pong {
                client_us: 5,
                server_us: 6,
            },
            Wire::SnapshotAck {
                tick: 12,
                recent: 0b101,
            },
            Wire::Unknown,
            Wire::Ready { stamp: 7 },
            Wire::Say {
                seq: 3,
                bytes: vec![1; 9],
            },
            Wire::SayAck { seq: 3 },
        ];
        for m in msgs {
            assert_eq!(decode(&encode(&m)), Ok(m));
        }
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert_eq!(decode(&[]), Err(WireError::BadTag));
        assert_eq!(decode(&[0x42]), Err(WireError::BadTag));
        assert_eq!(decode(&[TAG_INPUT, 3, 1]), Err(WireError::Truncated));
        let bad = encode(&Wire::Snapshot {
            tick: 1,
            acked_input_tick: 0,
            baseline_tick: 0,
            index: 0,
            count: 1,
            moved: false,
            data: vec![],
        });
        let mut bad = bad;
        bad[13] = 5; // index 5 of count 1
        assert_eq!(decode(&bad), Err(WireError::Invalid));
    }
}
