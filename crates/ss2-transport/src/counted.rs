//! A [`Transport`] wrapper that counts bytes and remembers the endpoint's clock.

use ss2_net::session::PeerId;

use crate::{Transport, TransportError};

const SECOND_US: u64 = 1_000_000;

/// Bytes per second over the last full second.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Rate {
    start_us: u64,
    cur: u64,
    last: u64,
    total: u64,
}

impl Rate {
    fn roll(&mut self, now_us: u64) {
        if now_us >= self.start_us.saturating_add(2 * SECOND_US) {
            self.last = 0;
            self.cur = 0;
            self.start_us = now_us;
        } else if now_us >= self.start_us.saturating_add(SECOND_US) {
            self.last = self.cur;
            self.cur = 0;
            self.start_us += SECOND_US;
        }
    }

    pub(crate) fn add(&mut self, now_us: u64, bytes: usize) {
        self.roll(now_us);
        self.cur += bytes as u64;
        self.total += bytes as u64;
    }

    pub(crate) fn per_sec(&self, now_us: u64) -> u64 {
        let mut r = *self;
        r.roll(now_us);
        r.last
    }

    pub(crate) fn total(&self) -> u64 {
        self.total
    }
}

pub(crate) struct Counted<T: Transport> {
    pub(crate) inner: T,
    pub(crate) now_us: u64,
    pub(crate) out: Rate,
    pub(crate) inn: Rate,
}

impl<T: Transport> Counted<T> {
    pub(crate) fn new(inner: T) -> Self {
        Self {
            inner,
            now_us: 0,
            out: Rate::default(),
            inn: Rate::default(),
        }
    }
}

impl<T: Transport> Transport for Counted<T> {
    fn origin(&self, peer: PeerId) -> Option<std::net::IpAddr> {
        self.inner.origin(peer)
    }

    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        let r = self.inner.send(to, bytes);
        if r.is_ok() {
            self.out.add(self.now_us, bytes.len());
        }
        r
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let r = self.inner.recv();
        if let Some((_, b)) = &r {
            self.inn.add(self.now_us, b.len());
        }
        r
    }

    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }

    fn advance(&mut self, now_us: u64) {
        self.now_us = self.now_us.max(now_us);
        self.inner.advance(now_us);
    }

    fn tracked_peers(&self) -> usize {
        self.inner.tracked_peers()
    }
}
