//! An in-memory datagram network for tests and single-process use.
//!
//! Every node is a [`LoopbackTransport`] with a [`PeerId`] that is the same from every other
//! node's point of view. Datagrams arrive instantly (no clock here), but a deterministic
//! [`Impairment`] can lose, repeat and reorder them.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ss2_net::session::PeerId;

use crate::{MAX_DATAGRAM, Transport, TransportError};

/// What the loopback does to datagrams, in parts per thousand. The same seed gives the same run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Impairment {
    /// Chance a datagram is lost.
    pub loss_permille: u32,
    /// Chance a datagram arrives twice.
    pub duplicate_permille: u32,
    /// Chance a datagram jumps ahead of the one before it.
    pub reorder_permille: u32,
    /// The random seed.
    pub seed: u64,
}

struct Inner {
    inboxes: Vec<VecDeque<(PeerId, Vec<u8>)>>,
    imp: Impairment,
    rng: u64,
}

impl Inner {
    fn roll(&mut self) -> u32 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        u32::try_from((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % 1000).unwrap_or(0)
    }
}

/// The network the nodes live on.
#[derive(Clone)]
pub struct LoopbackNet {
    inner: Arc<Mutex<Inner>>,
}

impl Default for LoopbackNet {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopbackNet {
    /// A perfect network.
    pub fn new() -> Self {
        Self::with_impairment(Impairment::default())
    }

    /// A network that treats datagrams as `imp` says.
    pub fn with_impairment(imp: Impairment) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                inboxes: Vec::new(),
                rng: imp.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
                imp,
            })),
        }
    }

    /// A new node.
    pub fn node(&self) -> LoopbackTransport {
        let mut g = self.inner.lock().expect("loopback lock");
        let id = PeerId(g.inboxes.len() as u64);
        g.inboxes.push(VecDeque::new());
        LoopbackTransport {
            net: self.inner.clone(),
            me: id,
        }
    }

    /// The node `id` of a program that was started again at the same address: what waited for the one before is lost.
    ///
    /// # Panics
    /// There is no such node.
    pub fn node_again(&self, id: PeerId) -> LoopbackTransport {
        let mut g = self.inner.lock().expect("loopback lock");
        g.inboxes[id.0 as usize].clear();
        LoopbackTransport {
            net: self.inner.clone(),
            me: id,
        }
    }

    /// Two nodes on a perfect network: `(host, client)`.
    pub fn pair() -> (LoopbackTransport, LoopbackTransport) {
        let net = Self::new();
        (net.node(), net.node())
    }
}

/// One node of a [`LoopbackNet`].
pub struct LoopbackTransport {
    net: Arc<Mutex<Inner>>,
    me: PeerId,
}

impl LoopbackTransport {
    /// This node's id, as every other node knows it.
    pub fn peer_id(&self) -> PeerId {
        self.me
    }
}

impl Transport for LoopbackTransport {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge(bytes.len()));
        }
        let mut g = self.net.lock().expect("loopback lock");
        let idx = usize::try_from(to.0).unwrap_or(usize::MAX);
        if idx >= g.inboxes.len() {
            return Err(TransportError::UnknownPeer(to));
        }
        if g.imp.loss_permille > 0 && g.roll() < g.imp.loss_permille {
            return Ok(());
        }
        let copies = if g.imp.duplicate_permille > 0 && g.roll() < g.imp.duplicate_permille {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let jump = g.imp.reorder_permille > 0
                && !g.inboxes[idx].is_empty()
                && g.roll() < g.imp.reorder_permille;
            let item = (self.me, bytes.to_vec());
            if jump {
                let at = g.inboxes[idx].len() - 1;
                g.inboxes[idx].insert(at, item);
            } else {
                g.inboxes[idx].push_back(item);
            }
        }
        Ok(())
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let mut g = self.net.lock().expect("loopback lock");
        g.inboxes[self.me.0 as usize].pop_front()
    }

    fn forget(&mut self, _peer: PeerId) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datagrams_cross_and_oversize_is_refused() {
        let (mut a, mut b) = LoopbackNet::pair();
        a.send(b.peer_id(), b"hi").unwrap();
        assert_eq!(b.recv(), Some((a.peer_id(), b"hi".to_vec())));
        assert_eq!(b.recv(), None);
        assert!(matches!(
            a.send(b.peer_id(), &[0; MAX_DATAGRAM + 1]),
            Err(TransportError::TooLarge(_))
        ));
        assert!(matches!(
            a.send(PeerId(9), b"x"),
            Err(TransportError::UnknownPeer(_))
        ));
    }

    #[test]
    fn impairment_is_deterministic_and_loses_some() {
        let run = || {
            let net = LoopbackNet::with_impairment(Impairment {
                loss_permille: 300,
                duplicate_permille: 100,
                reorder_permille: 200,
                seed: 7,
            });
            let (mut a, mut b) = (net.node(), net.node());
            for i in 0..200u8 {
                a.send(b.peer_id(), &[i]).unwrap();
            }
            let mut got = Vec::new();
            while let Some((_, d)) = b.recv() {
                got.push(d[0]);
            }
            got
        };
        let first = run();
        assert_eq!(first, run());
        assert!(first.len() < 260 && first.len() > 80);
    }
}
