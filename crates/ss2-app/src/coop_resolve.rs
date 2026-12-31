//! Looking up the name of a co-op host without stopping the window (T08-145).
//!
//! `ToSocketAddrs` asks the system's resolver and waits for the answer: on a phone with a bad connection that is many seconds
//! (a window that answers nothing for five is told "not responding" by Android). The join form hands the typed address to
//! [`Lookup`], which asks on a thread of its own; the app asks [`Lookup::poll`] once a frame, shows "Connecting to ..." and lets the
//! player cancel while it waits. An address with a number in it (`192.168.1.20:25600`) needs no lookup, and a tunnel's `tcp://`
//! address looks its name up on the tunnel's own thread.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long a lookup may take before it is given up as not found.
pub(crate) const GIVE_UP: Duration = Duration::from_secs(20);

/// Whether joining `addr` (`HOST:PORT`) starts with a lookup of a name: not a tunnel, not a recording, and no number the socket address would parse.
pub(crate) fn needs_lookup(addr: &str) -> bool {
    !addr.starts_with(crate::coop_tape::ADDRESS)
        && ss2_ui::coop_addr::tunnel_target(addr).is_none()
        && addr.trim().parse::<SocketAddr>().is_err()
}

type Found = std::io::Result<Vec<SocketAddr>>;

/// A name being looked up on a thread.
pub(crate) struct Lookup {
    addr: String,
    rx: Receiver<Found>,
    since: Instant,
}

impl Lookup {
    /// Starts looking `addr` up with the system's resolver.
    pub(crate) fn start(addr: &str) -> Self {
        Self::start_with(addr, |a| a.to_socket_addrs().map(Iterator::collect))
    }

    /// Starts looking `addr` up with `resolver` (tests give one that waits).
    pub(crate) fn start_with(
        addr: &str,
        resolver: impl FnOnce(&str) -> Found + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let name = addr.to_owned();
        let spawned = std::thread::Builder::new()
            .name("co-op lookup".into())
            .spawn({
                let tx = tx.clone();
                move || {
                    // A lookup nobody waits for any more has nobody to tell: the send fails and the thread ends.
                    let _ = tx.send(resolver(&name));
                }
            });
        if let Err(e) = spawned {
            let _ = tx.send(Err(e));
        }
        Self {
            addr: addr.to_owned(),
            rx,
            since: Instant::now(),
        }
    }

    /// What was typed.
    pub(crate) fn addr(&self) -> &str {
        &self.addr
    }

    /// `None` while the answer is awaited. Then the address to join (IPv4 first, [`crate::coop_net::prefer_ipv4`]), or the sentence
    /// for the player when the name is not found (or the answer takes longer than [`GIVE_UP`]).
    pub(crate) fn poll(&self) -> Option<Result<SocketAddr, String>> {
        let not_found = || ss2_ui::coop_addr::lookup_failed_text(&self.addr);
        match self.rx.try_recv() {
            Ok(Ok(found)) => Some(crate::coop_net::prefer_ipv4(&found).ok_or_else(not_found)),
            Ok(Err(e)) => {
                tracing::info!(addr = %self.addr, error = %e, "co-op: the host's name was not found");
                Some(Err(not_found()))
            }
            Err(TryRecvError::Disconnected) => Some(Err(not_found())),
            Err(TryRecvError::Empty) if self.since.elapsed() > GIVE_UP => Some(Err(not_found())),
            Err(TryRecvError::Empty) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn v4(port: u16) -> SocketAddr {
        (Ipv4Addr::new(192, 0, 2, 7), port).into()
    }

    fn v6(port: u16) -> SocketAddr {
        (Ipv6Addr::LOCALHOST, port).into()
    }

    /// T08-145: a host listens on IPv4 only, so an IPv6 address that comes first is not the one to join.
    #[test]
    fn an_ipv4_address_wins_over_an_ipv6_one_that_came_first() {
        use crate::coop_net::prefer_ipv4;
        assert_eq!(prefer_ipv4(&[v6(25600), v4(25600)]), Some(v4(25600)));
        assert_eq!(prefer_ipv4(&[v4(1), v6(1)]), Some(v4(1)));
        // Nothing else to try: the IPv6 one, as before.
        assert_eq!(prefer_ipv4(&[v6(25600)]), Some(v6(25600)));
        assert_eq!(prefer_ipv4(&[]), None);
    }

    #[test]
    fn only_a_name_needs_a_lookup() {
        assert!(needs_lookup("friend.example:25600"));
        assert!(needs_lookup("localhost:25600"));
        assert!(!needs_lookup("192.168.1.20:25600"));
        assert!(!needs_lookup("[::1]:25600"));
        assert!(!needs_lookup("tcp://0.tcp.eu.ngrok.io:12345"));
    }

    /// T08-145: asking does not wait for the resolver.
    #[test]
    fn the_answer_is_awaited_without_blocking_and_taken_when_it_comes() {
        let (open, wait) = mpsc::channel::<()>();
        let lookup = Lookup::start_with("friend.example:25600", move |_| {
            let _ = wait.recv();
            Ok(vec![v6(25600), v4(25600)])
        });
        assert!(lookup.poll().is_none(), "the resolver has not answered");
        assert!(lookup.poll().is_none());
        open.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let answer = loop {
            if let Some(answer) = lookup.poll() {
                break answer;
            }
            assert!(Instant::now() < until, "no answer");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(answer, Ok(v4(25600)));
    }

    #[test]
    fn a_name_that_is_not_found_says_so_in_words() {
        let lookup = Lookup::start_with("friend.example:25600", |_| {
            Err(std::io::Error::other("no such host"))
        });
        let until = Instant::now() + Duration::from_secs(10);
        let answer = loop {
            if let Some(answer) = lookup.poll() {
                break answer;
            }
            assert!(Instant::now() < until, "no answer");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(
            answer,
            Err("Cannot find friend.example. Check the address.".to_owned())
        );
        // A name with no address at all is not found either.
        let empty = Lookup::start_with("friend.example:25600", |_| Ok(Vec::new()));
        let until = Instant::now() + Duration::from_secs(10);
        while empty.poll().is_none() {
            assert!(Instant::now() < until, "no answer");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
