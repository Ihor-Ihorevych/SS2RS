//! A [`Transport`] over a non-blocking UDP socket.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

use ss2_net::session::PeerId;

use crate::{MAX_DATAGRAM, Transport, TransportError};

/// The most distinct remote addresses remembered; datagrams from further new ones are dropped
/// until some are forgotten.
pub const MAX_ADDRESSES: usize = 4096;
/// The most datagrams one [`Transport::recv`] throws away before it gives up, so a flood of them cannot hold it.
const MAX_SKIPPED: usize = 1024;

/// UDP, IPv4 or IPv6, never blocking.
pub struct UdpTransport {
    socket: UdpSocket,
    by_addr: BTreeMap<SocketAddr, PeerId>,
    by_peer: BTreeMap<PeerId, SocketAddr>,
    next_id: u64,
    buf: Vec<u8>,
}

impl UdpTransport {
    /// Binds a socket to `addr` (port 0 picks one).
    ///
    /// # Errors
    /// The socket could not be bound or set non-blocking.
    pub fn bind(addr: impl ToSocketAddrs) -> io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            by_addr: BTreeMap::new(),
            by_peer: BTreeMap::new(),
            next_id: 1,
            buf: vec![0; 65_536],
        })
    }

    /// Binds an ephemeral port of the same address family as `remote`, for a client.
    ///
    /// # Errors
    /// As [`UdpTransport::bind`].
    pub fn bind_for(remote: SocketAddr) -> io::Result<Self> {
        if remote.is_ipv4() {
            Self::bind("0.0.0.0:0")
        } else {
            Self::bind("[::]:0")
        }
    }

    /// The address the socket is bound to.
    ///
    /// # Errors
    /// The socket cannot say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn peer_for(&mut self, addr: SocketAddr) -> Option<PeerId> {
        if let Some(p) = self.by_addr.get(&addr) {
            return Some(*p);
        }
        if self.by_addr.len() >= MAX_ADDRESSES {
            return None;
        }
        let id = PeerId(self.next_id);
        self.next_id += 1;
        self.by_addr.insert(addr, id);
        self.by_peer.insert(id, addr);
        Some(id)
    }

    /// The id for a server address (the same id every time).
    pub fn connect_to(&mut self, addr: SocketAddr) -> PeerId {
        self.peer_for(addr).unwrap_or_else(|| {
            // Table full: make room for the one address we asked for.
            if let Some((&old, _)) = self.by_peer.iter().next() {
                self.forget(old);
            }
            self.peer_for(addr).expect("room after forgetting one")
        })
    }
}

impl Transport for UdpTransport {
    fn origin(&self, peer: PeerId) -> Option<std::net::IpAddr> {
        self.by_peer.get(&peer).map(SocketAddr::ip)
    }

    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge(bytes.len()));
        }
        let addr = *self
            .by_peer
            .get(&to)
            .ok_or(TransportError::UnknownPeer(to))?;
        match self.socket.send_to(bytes, addr) {
            Ok(_) => Ok(()),
            // A full buffer or an unreachable host is just a lost datagram.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock
                        | ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        for _ in 0..MAX_SKIPPED {
            match self.socket.recv_from(&mut self.buf) {
                Ok((n, addr)) => {
                    if n > MAX_DATAGRAM || n == 0 {
                        continue;
                    }
                    let Some(peer) = self.peer_for(addr) else {
                        continue;
                    };
                    return Some((peer, self.buf[..n].to_vec()));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return None,
                // Windows reports an earlier send to a closed port here; it is not our problem.
                Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
                Err(_) => return None,
            }
        }
        None
    }

    fn forget(&mut self, peer: PeerId) {
        if let Some(addr) = self.by_peer.remove(&peer) {
            self.by_addr.remove(&addr);
        }
    }

    fn tracked_peers(&self) -> usize {
        self.by_addr.len()
    }
}
