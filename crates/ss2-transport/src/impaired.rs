//! A bad-network switch: applies an `ss2_net::netsim::LinkConfig` (latency, jitter, loss, duplication,
//! reordering, bandwidth) to any inner [`Transport`], in both directions, deterministically by seed.
//!
//! It needs time: the endpoints call [`Transport::advance`] with their clock from `poll` and `flush`,
//! and datagrams are released to the inner transport (or to the caller of `recv`) when the clock has
//! reached their delivery time.

use std::collections::VecDeque;

use ss2_net::netsim::{LinkConfig, NetSim};
use ss2_net::session::PeerId;

use crate::{MAX_DATAGRAM, Transport, TransportError};

/// An inner transport behind a simulated bad link.
pub struct Impaired<T: Transport> {
    inner: T,
    now_us: u64,
    egress: NetSim<(PeerId, Vec<u8>)>,
    ingress: NetSim<(PeerId, Vec<u8>)>,
    ready: VecDeque<(PeerId, Vec<u8>)>,
}

impl<T: Transport> Impaired<T> {
    /// `link` applies to what this node sends and, separately, to what it receives.
    pub fn new(inner: T, link: LinkConfig, seed: u64) -> Self {
        Self::asymmetric(inner, link.clone(), link, seed)
    }

    /// Different treatment for what is sent (`egress`) and what is received (`ingress`).
    pub fn asymmetric(inner: T, egress: LinkConfig, ingress: LinkConfig, seed: u64) -> Self {
        Self {
            inner,
            now_us: 0,
            egress: NetSim::new(egress, seed),
            ingress: NetSim::new(ingress, seed ^ 0x9E37_79B9_7F4A_7C15),
            ready: VecDeque::new(),
        }
    }

    /// The wrapped transport.
    pub fn inner(&self) -> &T {
        &self.inner
    }

    fn pump(&mut self) {
        while let Some((peer, bytes)) = self.inner.recv() {
            let n = bytes.len();
            let _ = self.ingress.send(self.now_us, (peer, bytes), n);
        }
        for (_, (peer, bytes)) in self.ingress.poll(self.now_us) {
            self.ready.push_back((peer, bytes));
        }
        for (_, (to, bytes)) in self.egress.poll(self.now_us) {
            let _ = self.inner.send(to, &bytes);
        }
    }
}

impl<T: Transport> Transport for Impaired<T> {
    fn origin(&self, peer: PeerId) -> Option<std::net::IpAddr> {
        self.inner.origin(peer)
    }

    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge(bytes.len()));
        }
        let _ = self
            .egress
            .send(self.now_us, (to, bytes.to_vec()), bytes.len());
        Ok(())
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.ready.pop_front()
    }

    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }

    fn advance(&mut self, now_us: u64) {
        self.now_us = self.now_us.max(now_us);
        self.inner.advance(now_us);
        self.pump();
    }

    fn tracked_peers(&self) -> usize {
        self.inner.tracked_peers()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LoopbackNet;

    #[test]
    fn datagrams_are_delayed_by_about_the_latency_both_ways() {
        let net = LoopbackNet::new();
        let mut a = Impaired::new(
            net.node(),
            LinkConfig {
                latency_us: 50_000,
                ..LinkConfig::default()
            },
            1,
        );
        let mut b = net.node();
        let (aid, bid) = (a.inner().peer_id(), b.peer_id());
        a.advance(1_000_000);
        a.send(bid, b"x").unwrap();
        a.advance(1_049_000);
        assert_eq!(b.recv(), None);
        a.advance(1_050_000);
        assert_eq!(b.recv(), Some((aid, b"x".to_vec())));
        // The other way: b -> a is delayed on arrival.
        b.send(aid, b"y").unwrap();
        a.advance(1_060_000);
        assert_eq!(a.recv(), None);
        a.advance(1_110_000);
        assert_eq!(a.recv(), Some((bid, b"y".to_vec())));
    }

    #[test]
    fn loss_is_deterministic_by_seed() {
        let run = |seed| {
            let net = LoopbackNet::new();
            let mut a = Impaired::new(
                net.node(),
                LinkConfig {
                    loss_ppm: 300_000,
                    ..LinkConfig::default()
                },
                seed,
            );
            let mut b = net.node();
            let bid = b.peer_id();
            for i in 0..200u8 {
                a.advance(u64::from(i) * 1000);
                a.send(bid, &[i]).unwrap();
            }
            a.advance(1_000_000);
            let mut got = Vec::new();
            while let Some((_, d)) = b.recv() {
                got.push(d[0]);
            }
            got
        };
        let first = run(3);
        assert_eq!(first, run(3));
        assert!(first.len() > 100 && first.len() < 180, "{}", first.len());
    }
}
