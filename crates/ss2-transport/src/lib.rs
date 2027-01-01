//! ss2-transport — how co-op datagrams leave and reach this process (track T08, RFC 0006).
//!
//! `ss2-net` is pure: it reads no clock and opens no socket. This crate is the other half. A
//! [`Transport`] is an **unreliable, unordered datagram pipe** between peers; everything above it
//! (`ss2_net::session`, the input stream, snapshots, join chunks) already resends what was not
//! confirmed, so a transport does not have to.
//!
//! Chosen for the first playable co-op (owner, 2026-12-20): plain UDP, with QUIC, encryption and
//! NAT traversal to follow behind the same trait.

use ss2_net::session::PeerId;

/// The largest datagram a transport must carry whole. Larger data is split by the caller
/// (`ss2_net::join` chunks).
pub const MAX_DATAGRAM: usize = 1200;

/// Why a datagram was not sent.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// The datagram is larger than [`MAX_DATAGRAM`].
    #[error("datagram of {0} bytes is larger than {MAX_DATAGRAM}")]
    TooLarge(usize),
    /// The peer is not known to this transport.
    #[error("unknown peer {0:?}")]
    UnknownPeer(PeerId),
    /// The socket refused.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// An unreliable datagram pipe. Never blocks.
pub trait Transport {
    /// Sends one datagram to `to`. It may be lost, repeated or arrive out of order.
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError>;

    /// The next datagram that arrived, with who sent it; `None` when there is none right now. A
    /// sender seen for the first time gets a new [`PeerId`].
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)>;

    /// Forgets a peer (it left or was refused), so its address can be given a new id later.
    fn forget(&mut self, peer: PeerId);

    /// Tells the transport the endpoint's clock (microseconds, monotonic). Called from the endpoints'
    /// `poll` and `flush`. Plain transports ignore it; [`impaired::Impaired`] needs it to delay datagrams.
    fn advance(&mut self, _now_us: u64) {}

    /// How many remote peers (addresses, connections) this transport keeps a table entry for (T08-029b). A host that runs for
    /// days must not see this grow with the players that came and went: [`forget`](Self::forget) is what takes an entry out.
    /// A transport that keeps none says 0.
    fn tracked_peers(&self) -> usize {
        0
    }

    /// The address `peer` comes from, for a transport that knows (T08-177).
    fn origin(&self, _peer: PeerId) -> Option<std::net::IpAddr> {
        None
    }
}

pub(crate) mod counted;
pub mod delta;
pub mod endpoint;
pub mod impaired;
pub mod lan;
pub mod link_quality;
pub mod loopback;
pub mod pace;
pub mod tcp;
pub mod udp;
pub mod upnp;
mod whole;
pub mod wire;

pub use endpoint::{
    ClientConfig, ClientEndpoint, ClientEvent, ClientNetStats, HostConfig, HostEndpoint, HostEvent,
    HostNetStats,
};
pub use impaired::Impaired;
pub use lan::{DISCOVERY_PORT, LanBrowser, LanResponder};
pub use link_quality::LinkQuality;
pub use loopback::{Impairment, LoopbackNet, LoopbackTransport};
pub use tcp::{Socket, TcpClient, TcpHost};
pub use udp::UdpTransport;
