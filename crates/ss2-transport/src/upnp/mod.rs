//! Asking the home router to forward the host's UDP port (UPnP IGD, T08-087), so friends can join over the internet.
//!
//! It is **off unless the host chose it**: a mapping opens a port to the whole internet. The protocol is std only: an SSDP
//! search over UDP, the router's device description over HTTP, then the SOAP actions `GetExternalIPAddress`,
//! `GetSpecificPortMappingEntry`, `AddPortMapping` and `DeletePortMapping` of the `WANIPConnection` (1 and 2) or
//! `WANPPPConnection` (1) service.
//!
//! [`PortMapper`] runs all of it on **its own thread**, so the game loop never waits for a router: it asks [`PortMapper::status`]
//! each frame. The mapping gets a lease (an hour by default) that is renewed while the mapper lives; a router that only takes
//! permanent mappings is given one. Dropping the mapper deletes the mapping again (for at most [`Config::stop_wait`]).
//!
//! What the router sends is hostile input: answers are size and time limited, the XML is scanned without recursion, only
//! addresses `Config::allowed` accepts (private and link-local ones) are contacted, and the description and control URLs
//! must be on the host that answered the search. A mapping of the port that belongs to **another machine** is never
//! overwritten ([`Failure::Conflict`]).

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

mod http;
mod igd;
mod xml;

#[cfg(test)]
mod tests;

/// Where the router's SSDP search goes (the multicast group of UPnP).
pub const SSDP_ADDR: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)),
    1900,
);

/// The addresses a router may have: private (RFC 1918) or link-local. Nothing else is ever contacted.
#[must_use]
pub fn is_local_router_address(a: Ipv4Addr) -> bool {
    a.is_private() || a.is_link_local()
}

/// Whether `a` is an address the internet cannot send to: private, link-local, loopback, unspecified, or in `100.64.0.0/10` (the
/// shared space of carrier-grade NAT). A router whose outside address is one of these cannot forward a port to the internet.
#[must_use]
pub fn is_shared_address(a: Ipv4Addr) -> bool {
    let [first, second, ..] = a.octets();
    a.is_private()
        || a.is_link_local()
        || a.is_loopback()
        || a.is_unspecified()
        || a.is_broadcast()
        || a.is_multicast()
        || (first == 100 && (second & 0xC0) == 64)
}

/// How the mapper behaves; [`Config::default`] is what the game uses, tests aim it at a fake router.
#[derive(Clone, Debug)]
pub struct Config {
    /// Where the search is sent.
    pub search_to: SocketAddr,
    /// Whether a router at this address may be contacted.
    pub allowed: fn(Ipv4Addr) -> bool,
    /// How long the search waits for answers.
    pub search_wait: Duration,
    /// The longest one HTTP exchange (connecting, sending and reading) may take.
    pub http_timeout: Duration,
    /// The lease asked for, in seconds; 0 asks for a permanent mapping.
    pub lease_secs: u32,
    /// How often the mapping is renewed.
    pub renew_every: Duration,
    /// How long dropping the mapper waits for the mapping to be deleted.
    pub stop_wait: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            search_to: SSDP_ADDR,
            allowed: is_local_router_address,
            search_wait: Duration::from_secs(2),
            http_timeout: Duration::from_secs(4),
            lease_secs: 3600,
            renew_every: Duration::from_secs(1800),
            stop_wait: Duration::from_secs(5),
        }
    }
}

/// Why no port was forwarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No router answered the search (or none that may be contacted).
    NoRouter,
    /// A router answered but offers no WAN connection service this module speaks.
    NoService,
    /// The router has no outside address (it is not connected).
    NoExternalAddress,
    /// The port is already forwarded to another machine on the network.
    Conflict,
    /// The router refused (its UPnP or HTTP error code).
    Refused(u32),
    /// The router did not answer in time or the connection failed.
    Network,
    /// The router's answer made no sense.
    BadReply,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRouter => f.write_str("No router answered. It may have UPnP switched off"),
            Self::NoService => f.write_str("The router offers no port forwarding service"),
            Self::NoExternalAddress => f.write_str("The router has no internet connection"),
            Self::Conflict => f.write_str("That port is already forwarded to another computer"),
            Self::Refused(code) => {
                write!(f, "The router refused to forward the port (error {code})")
            }
            Self::Network => f.write_str("The router did not answer"),
            Self::BadReply => f.write_str("The router sent an answer that makes no sense"),
        }
    }
}

/// What the mapper has got so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Looking for the router.
    Searching,
    /// The port is forwarded: friends join `external:port` over the internet.
    Mapped {
        /// The router's address on the internet.
        external: Ipv4Addr,
        /// The UDP port (the same outside and inside).
        port: u16,
    },
    /// The router's outside address is not a public one (a carrier shares it): no port was opened, forwarding cannot work.
    Shared {
        /// The address the router reports.
        external: Ipv4Addr,
    },
    /// Nothing was forwarded.
    Failed(Failure),
}

/// The status and how often it changed.
struct Shared {
    state: Mutex<(u64, Status)>,
}

impl Shared {
    fn set(&self, status: Status) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if s.1 != status {
            *s = (s.0 + 1, status);
        }
    }

    fn get(&self) -> (u64, Status) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A forwarded port, kept alive while this lives and taken away when it is dropped.
pub struct PortMapper {
    shared: Arc<Shared>,
    /// Dropping it tells the thread to delete the mapping and end.
    stop: Option<Sender<()>>,
    done: Receiver<()>,
    wait: Duration,
}

impl PortMapper {
    /// Starts looking for the router and forwarding UDP `port`; returns at once.
    #[must_use]
    pub fn start(cfg: Config, port: u16) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new((0, Status::Searching)),
        });
        let (stop_tx, stop_rx) = channel::<()>();
        let (done_tx, done_rx) = channel::<()>();
        let wait = cfg.stop_wait;
        let worker = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("upnp".to_owned())
            .spawn(move || {
                run(&cfg, port, &worker, &stop_rx);
                drop(done_tx);
            });
        if spawned.is_err() {
            shared.set(Status::Failed(Failure::Network));
        }
        Self {
            shared,
            stop: Some(stop_tx),
            done: done_rx,
            wait,
        }
    }

    /// The status now and a number that grows whenever it changed.
    #[must_use]
    pub fn status(&self) -> (u64, Status) {
        self.shared.get()
    }
}

impl Drop for PortMapper {
    fn drop(&mut self) {
        drop(self.stop.take());
        // The thread ends by dropping its end of `done`; a router that hangs is not waited for longer than `wait`.
        let _ = self.done.recv_timeout(self.wait);
    }
}

/// What one look at the router came to.
enum Round {
    /// The port is forwarded; `permanent` when the router keeps it without a lease.
    Open { external: Ipv4Addr, permanent: bool },
    /// The router's outside address is not a public one: nothing to open.
    Shared { external: Ipv4Addr },
}

/// Forward the port through `igd`, or renew that.
fn forward(cfg: &Config, port: u16, igd: &igd::Igd) -> Result<Round, Failure> {
    let external = igd.external_address(cfg)?;
    if is_shared_address(external) {
        return Ok(Round::Shared { external });
    }
    let permanent = igd.open(cfg, port)?;
    Ok(Round::Open {
        external,
        permanent,
    })
}

/// One look at the router, through the one in `known` where there is one. A router that restarted may have moved its service to
/// another place, and another one may stand there now (T08-209): where the known one fails, the search is made again.
fn look(cfg: &Config, port: u16, known: &mut Option<igd::Igd>) -> Result<Round, Failure> {
    if let Some(igd) = known
        && let Ok(round) = forward(cfg, port, igd)
    {
        return Ok(round);
    }
    *known = None;
    forward(cfg, port, known.insert(igd::find(cfg)?))
}

/// Whether a failure may be over in a minute: a router that starts, or that is not connected yet.
fn may_pass(failure: Failure) -> bool {
    matches!(
        failure,
        Failure::NoRouter | Failure::Network | Failure::NoExternalAddress
    )
}

/// The thread: find the router, forward the port, renew until told to stop, then delete the mapping.
fn run(cfg: &Config, port: u16, shared: &Shared, stop: &Receiver<()>) {
    let mut known = None;
    let mut mapped = false;
    loop {
        let wait = match look(cfg, port, &mut known) {
            Ok(Round::Open {
                external,
                permanent,
            }) => {
                mapped = true;
                shared.set(Status::Mapped { external, port });
                if permanent {
                    PERMANENT_CHECK.max(cfg.renew_every)
                } else {
                    cfg.renew_every
                }
            }
            Ok(Round::Shared { external }) => {
                if mapped && let Some(igd) = &known {
                    igd.close(cfg, port);
                }
                shared.set(Status::Shared { external });
                // Wait for the end (a changed address is looked at again by a restart).
                let _ = stop.recv();
                return;
            }
            Err(failure) => {
                // The host is told once that it does not work, and not again for each try.
                if !matches!(shared.get().1, Status::Failed(_)) {
                    shared.set(Status::Failed(failure));
                }
                if !mapped && !may_pass(failure) {
                    return;
                }
                RETRY.min(cfg.renew_every)
            }
        };
        match stop.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if mapped && let Some(igd) = &known {
        igd.close(cfg, port);
    }
}

/// How soon a failed try is made again.
const RETRY: Duration = Duration::from_secs(60);
/// How often a permanent mapping is looked at (a router that restarted forgets it).
const PERMANENT_CHECK: Duration = Duration::from_secs(600);
