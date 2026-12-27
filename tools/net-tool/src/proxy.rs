//! `net-tool proxy` (roadmap T08-017b): a UDP proxy that puts a [`LinkConfig`] on real traffic between an
//! unmodified client and an unmodified server.
//!
//! ```text
//!   client  --UDP-->  proxy (listen)  --[up link]-->  proxy (one socket per client)  --UDP-->  server
//!   client  <--UDP--  proxy (listen)  <--[down link]-- proxy (one socket per client)  <--UDP--  server
//! ```
//!
//! The client is told to connect to the proxy's address instead of the server's; the server sees one ordinary
//! client per source port. Every client gets its **own flow**: its own upstream socket, its own pair of
//! [`NetSim`] links (a different random stream each) and its own statistics, so two clients on the same
//! proxy do not queue behind one another. The link applies to each direction, so a preset of 50 ms is a round
//! trip of 100 ms (the same as `--bad-network` in the app, which wraps both ends: use one of the two, not both).
//!
//! The decisions (which flow a datagram belongs to, when a packet is due, when a quiet flow is dropped) live in
//! [`Flows`], which takes the time as an argument and does no I/O, so they are tested in virtual time. [`Proxy`] is the
//! thin socket layer around it and the only code here that reads a clock.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ss2_net::netsim::{LinkConfig, NetSim, NetStats};

/// The largest UDP payload; a bigger buffer would be a datagram the OS cannot deliver anyway.
const MAX_UDP: usize = 65_535;

/// Where [`Proxy::run`] sends its periodic reports.
pub type ReportSink<'a> = &'a mut dyn FnMut(&ProxyReport);

/// What a proxy does.
#[derive(Clone, Debug)]
pub struct ProxyConfig {
    /// Where clients send to (use port 0 to let the OS choose, see [`Proxy::local_addr`]).
    pub listen: SocketAddr,
    /// The real server.
    pub target: SocketAddr,
    /// The link client to server.
    pub up: LinkConfig,
    /// The link server to client.
    pub down: LinkConfig,
    /// The seed of the random streams; each flow derives its own from it, so a run is repeatable per client.
    pub seed: u64,
    /// How many clients at once; a datagram of one more is dropped and counted.
    pub max_flows: usize,
    /// A flow that has been quiet this long (and has nothing on its way) is closed, and its upstream socket with it.
    pub idle_timeout: Duration,
}

/// What a flow (one client) did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlowStats {
    /// Client to server.
    pub up: NetStats,
    /// Server to client.
    pub down: NetStats,
}

/// What a whole run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxyReport {
    /// Flows opened over the run.
    pub flows_opened: u64,
    /// Flows closed because they were quiet.
    pub flows_expired: u64,
    /// Flows still open at the end.
    pub flows_open: usize,
    /// Datagrams dropped because `max_flows` was reached.
    pub refused_datagrams: u64,
    /// Datagrams the socket could not take (too large to send on, send errors).
    pub send_errors: u64,
    /// The sum of the statistics of every flow, open or closed.
    pub total: FlowStats,
    /// How long the run took.
    pub seconds: f64,
}

impl ProxyReport {
    /// The report as text, one fact per line.
    pub fn render(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "flows: {} opened, {} expired, {} open at the end, {} datagrams refused (too many clients)",
            self.flows_opened, self.flows_expired, self.flows_open, self.refused_datagrams
        );
        for (name, st) in [
            ("client to server", &self.total.up),
            ("server to client", &self.total.down),
        ] {
            let _ = writeln!(
                s,
                "{name}: {} in, {} out, {} lost on the wire, {} dropped by a full queue, {} duplicated, {} held back to reorder",
                st.sent,
                st.delivered,
                st.dropped_loss,
                st.dropped_queue,
                st.duplicated,
                st.reordered
            );
        }
        let _ = writeln!(s, "socket errors: {}", self.send_errors);
        let _ = writeln!(s, "ran for {:.1} s", self.seconds);
        s
    }
}

fn add(a: &mut NetStats, b: NetStats) {
    a.sent += b.sent;
    a.delivered += b.delivered;
    a.dropped_loss += b.dropped_loss;
    a.dropped_queue += b.dropped_queue;
    a.duplicated += b.duplicated;
    a.reordered += b.reordered;
}

struct Flow {
    up: NetSim<Vec<u8>>,
    down: NetSim<Vec<u8>>,
    /// The last time a datagram came from either side.
    last_seen_us: u64,
}

/// What [`Flows::client_datagram`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// An existing flow took it.
    Known,
    /// A new flow was opened for it: the caller opens the upstream socket.
    Opened,
    /// Too many flows: the datagram is gone.
    Refused,
}

/// The due packets of one [`Flows::poll`], per client.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Due<K> {
    /// To send to the server, on the client's upstream socket.
    pub to_server: Vec<(K, Vec<u8>)>,
    /// To send to the client, from the listening socket.
    pub to_client: Vec<(K, Vec<u8>)>,
}

/// The flows of a proxy and their links, in virtual time (microseconds on any clock that does not go back).
pub struct Flows<K: Ord + Clone> {
    up: LinkConfig,
    down: LinkConfig,
    seed: u64,
    max_flows: usize,
    idle_timeout_us: u64,
    flows: BTreeMap<K, Flow>,
    opened: u64,
    expired: u64,
    refused: u64,
    /// What closed flows did, so that the totals survive them.
    closed: FlowStats,
}

impl<K: Ord + Clone> Flows<K> {
    /// No flows yet.
    pub fn new(
        up: LinkConfig,
        down: LinkConfig,
        seed: u64,
        max_flows: usize,
        idle_timeout_us: u64,
    ) -> Self {
        Self {
            up,
            down,
            seed,
            max_flows,
            idle_timeout_us,
            flows: BTreeMap::new(),
            opened: 0,
            expired: 0,
            refused: 0,
            closed: FlowStats::default(),
        }
    }

    /// How many flows are open.
    pub fn len(&self) -> usize {
        self.flows.len()
    }

    /// Whether no flow is open.
    pub fn is_empty(&self) -> bool {
        self.flows.is_empty()
    }

    /// A datagram from client `key` for the server.
    pub fn client_datagram(&mut self, now_us: u64, key: &K, bytes: Vec<u8>) -> Admission {
        let admission = if self.flows.contains_key(key) {
            Admission::Known
        } else if self.flows.len() >= self.max_flows {
            self.refused += 1;
            return Admission::Refused;
        } else {
            // Each flow its own random streams, from its number: repeatable and different from its neighbours'.
            let n = self.opened;
            self.opened += 1;
            let seed = self.seed ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            self.flows.insert(
                key.clone(),
                Flow {
                    up: NetSim::new(self.up.clone(), seed),
                    down: NetSim::new(self.down.clone(), seed ^ 0xA5A5_A5A5_5A5A_5A5A),
                    last_seen_us: now_us,
                },
            );
            Admission::Opened
        };
        if let Some(flow) = self.flows.get_mut(key) {
            flow.last_seen_us = now_us;
            let n = bytes.len();
            let _ = flow.up.send(now_us, bytes, n);
        }
        admission
    }

    /// A datagram from the server to client `key`; `false` if that flow has gone.
    pub fn server_datagram(&mut self, now_us: u64, key: &K, bytes: Vec<u8>) -> bool {
        match self.flows.get_mut(key) {
            Some(flow) => {
                flow.last_seen_us = now_us;
                let n = bytes.len();
                let _ = flow.down.send(now_us, bytes, n);
                true
            }
            None => false,
        }
    }

    /// Everything due at `now_us` or earlier, earliest first within a flow.
    pub fn poll(&mut self, now_us: u64) -> Due<K> {
        let mut due = Due {
            to_server: Vec::new(),
            to_client: Vec::new(),
        };
        for (key, flow) in &mut self.flows {
            for (_, bytes) in flow.up.poll(now_us) {
                due.to_server.push((key.clone(), bytes));
            }
            for (_, bytes) in flow.down.poll(now_us) {
                due.to_client.push((key.clone(), bytes));
            }
        }
        due
    }

    /// Closes the flows that have been quiet for the idle timeout and have nothing on their way; returns their keys
    /// (the caller closes the upstream sockets).
    pub fn expire(&mut self, now_us: u64) -> Vec<K> {
        let timeout = self.idle_timeout_us;
        let gone: Vec<K> = self
            .flows
            .iter()
            .filter(|(_, f)| {
                now_us.saturating_sub(f.last_seen_us) >= timeout
                    && f.up.in_flight() == 0
                    && f.down.in_flight() == 0
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in &gone {
            if let Some(flow) = self.flows.remove(key) {
                add(&mut self.closed.up, flow.up.stats());
                add(&mut self.closed.down, flow.down.stats());
                self.expired += 1;
            }
        }
        gone
    }

    /// The time the next packet of any flow is due, if one is on its way.
    pub fn next_due_us(&self) -> Option<u64> {
        self.flows
            .values()
            .flat_map(|f| [f.up.next_delivery_us(), f.down.next_delivery_us()])
            .flatten()
            .min()
    }

    /// The statistics so far, closed flows included (without the socket-level counters, which the proxy adds).
    pub fn report(&self) -> ProxyReport {
        let mut total = self.closed;
        for f in self.flows.values() {
            add(&mut total.up, f.up.stats());
            add(&mut total.down, f.down.stats());
        }
        ProxyReport {
            flows_opened: self.opened,
            flows_expired: self.expired,
            flows_open: self.flows.len(),
            refused_datagrams: self.refused,
            send_errors: 0,
            total,
            seconds: 0.0,
        }
    }
}

struct Upstream {
    socket: UdpSocket,
}

/// The proxy: bound sockets and the loop that serves them.
pub struct Proxy {
    config: ProxyConfig,
    listener: UdpSocket,
    upstream: BTreeMap<SocketAddr, Upstream>,
    flows: Flows<SocketAddr>,
    send_errors: u64,
}

fn unspecified_for(target: SocketAddr) -> SocketAddr {
    if target.is_ipv4() {
        SocketAddr::from(([0, 0, 0, 0], 0))
    } else {
        SocketAddr::from(([0u16; 8], 0))
    }
}

/// A receive error that says nothing about the proxy: on Windows a datagram sent to a port nobody listens on comes back
/// as a reset on the *next* receive of that socket.
fn is_ignorable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted
    )
}

impl Proxy {
    /// Binds the listening socket.
    ///
    /// # Errors
    /// The address cannot be bound.
    pub fn bind(config: ProxyConfig) -> io::Result<Self> {
        let listener = UdpSocket::bind(config.listen)?;
        listener.set_nonblocking(true)?;
        let flows = Flows::new(
            config.up.clone(),
            config.down.clone(),
            config.seed,
            config.max_flows,
            u64::try_from(config.idle_timeout.as_micros()).unwrap_or(u64::MAX),
        );
        Ok(Self {
            config,
            listener,
            upstream: BTreeMap::new(),
            flows,
            send_errors: 0,
        })
    }

    /// The address clients must send to.
    ///
    /// # Errors
    /// The socket cannot say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves until `stop` is set or `limit` has passed, then returns what happened. Nothing is left running: the
    /// sockets close when the proxy is dropped, and packets still on their way are not delivered.
    ///
    /// # Errors
    /// An upstream socket cannot be opened.
    pub fn run(
        &mut self,
        stop: &AtomicBool,
        limit: Option<Duration>,
        mut report_every: Option<(Duration, ReportSink<'_>)>,
    ) -> io::Result<ProxyReport> {
        let started = Instant::now();
        let mut next_report = report_every.as_ref().map(|(d, _)| started + *d);
        let mut buf = vec![0u8; MAX_UDP];
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if limit.is_some_and(|l| now.duration_since(started) >= l) {
                break;
            }
            let now_us = u64::try_from(now.duration_since(started).as_micros()).unwrap_or(u64::MAX);
            let mut busy = false;
            // Clients to the proxy.
            loop {
                match self.listener.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        busy = true;
                        let admission =
                            self.flows.client_datagram(now_us, &from, buf[..n].to_vec());
                        if admission == Admission::Opened {
                            let socket = UdpSocket::bind(unspecified_for(self.config.target))?;
                            socket.set_nonblocking(true)?;
                            self.upstream.insert(from, Upstream { socket });
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if is_ignorable(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            // The server to the proxy, per flow.
            for (client, up) in &self.upstream {
                loop {
                    match up.socket.recv_from(&mut buf) {
                        Ok((n, from)) => {
                            busy = true;
                            // Only the real server may talk to a flow.
                            if from == self.config.target {
                                self.flows
                                    .server_datagram(now_us, client, buf[..n].to_vec());
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) if is_ignorable(&e) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            // What is due.
            let due = self.flows.poll(now_us);
            for (client, bytes) in due.to_server {
                busy = true;
                if let Some(up) = self.upstream.get(&client)
                    && up.socket.send_to(&bytes, self.config.target).is_err()
                {
                    self.send_errors += 1;
                }
            }
            for (client, bytes) in due.to_client {
                busy = true;
                if self.listener.send_to(&bytes, client).is_err() {
                    self.send_errors += 1;
                }
            }
            for gone in self.flows.expire(now_us) {
                self.upstream.remove(&gone);
            }
            if let (Some(at), Some((every, sink))) = (next_report, report_every.as_mut())
                && now >= at
            {
                sink(&self.report(started));
                next_report = Some(now + *every);
            }
            if !busy {
                // The shortest sleep the OS gives that does not burn a core; the next due packet is at most this late.
                std::thread::sleep(Duration::from_micros(250));
            }
        }
        Ok(self.report(started))
    }

    fn report(&self, started: Instant) -> ProxyReport {
        let mut r = self.flows.report();
        r.send_errors = self.send_errors;
        r.seconds = started.elapsed().as_secs_f64();
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flows(up: LinkConfig, max: usize) -> Flows<u32> {
        Flows::new(up.clone(), up, 7, max, 1_000_000)
    }

    fn ms(v: u64) -> u64 {
        v * 1000
    }

    #[test]
    fn a_packet_comes_out_after_the_latency_and_a_flow_is_opened_once() {
        let link = LinkConfig {
            latency_us: ms(50),
            ..LinkConfig::default()
        };
        let mut f = flows(link, 4);
        assert_eq!(f.client_datagram(0, &1, vec![1, 2, 3]), Admission::Opened);
        assert_eq!(f.client_datagram(ms(1), &1, vec![4]), Admission::Known);
        assert!(f.poll(ms(49)).to_server.is_empty());
        let due = f.poll(ms(51));
        assert_eq!(due.to_server, vec![(1, vec![1, 2, 3]), (1, vec![4])]);
        assert!(f.server_datagram(ms(60), &1, vec![9]));
        assert!(f.poll(ms(100)).to_client.is_empty());
        assert_eq!(f.poll(ms(111)).to_client, vec![(1, vec![9])]);
    }

    #[test]
    fn two_clients_have_separate_links_and_the_cap_refuses_a_third() {
        // 10 kB/s: a 1000-byte packet takes 100 ms to leave. A second client is not held up behind the first.
        let link = LinkConfig {
            bandwidth_bytes_per_sec: Some(10_000),
            queue_limit_bytes: usize::MAX,
            ..LinkConfig::default()
        };
        let mut f = flows(link, 2);
        for _ in 0..5 {
            f.client_datagram(0, &1, vec![0; 1000]);
        }
        f.client_datagram(0, &2, vec![0; 1000]);
        let due = f.poll(ms(100));
        let from_2 = due.to_server.iter().filter(|(k, _)| *k == 2).count();
        let from_1 = due.to_server.iter().filter(|(k, _)| *k == 1).count();
        assert_eq!(
            (from_1, from_2),
            (1, 1),
            "client 1 queues behind itself only"
        );
        assert_eq!(f.client_datagram(0, &3, vec![1]), Admission::Refused);
        assert_eq!(f.report().refused_datagrams, 1);
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn loss_and_the_totals_survive_a_flow_closing() {
        let link = LinkConfig {
            loss_ppm: 1_000_000,
            ..LinkConfig::default()
        };
        let mut f = flows(link, 4);
        for _ in 0..3 {
            f.client_datagram(0, &1, vec![0; 10]);
        }
        assert!(f.poll(ms(10)).to_server.is_empty());
        assert!(f.expire(ms(500)).is_empty(), "not quiet long enough");
        assert_eq!(f.expire(ms(1100)), vec![1]);
        let r = f.report();
        assert_eq!((r.flows_opened, r.flows_expired, r.flows_open), (1, 1, 0));
        assert_eq!(r.total.up.sent, 3);
        assert_eq!(r.total.up.dropped_loss, 3);
        assert!(f.is_empty());
    }

    #[test]
    fn a_flow_with_packets_on_their_way_is_not_closed_and_a_returning_client_gets_a_new_one() {
        let link = LinkConfig {
            latency_us: 5_000_000,
            ..LinkConfig::default()
        };
        let mut f = flows(link, 4);
        f.client_datagram(0, &1, vec![1]);
        assert!(
            f.expire(ms(3000)).is_empty(),
            "a packet is still on its way"
        );
        assert_eq!(f.next_due_us(), Some(5_000_000));
        assert_eq!(f.poll(5_000_000).to_server.len(), 1);
        assert_eq!(f.expire(7_000_000), vec![1]);
        // Same client again: a fresh flow (the caller opens a fresh upstream socket).
        assert_eq!(f.client_datagram(7_000_001, &1, vec![2]), Admission::Opened);
        assert_eq!(f.report().flows_opened, 2);
        // A server datagram for a flow that is gone is told so.
        assert!(!f.server_datagram(0, &9, vec![1]));
    }

    #[test]
    fn the_same_seed_gives_the_same_loss_for_the_same_client() {
        let link = LinkConfig {
            loss_ppm: 300_000,
            ..LinkConfig::default()
        };
        let run = || {
            let mut f = flows(link.clone(), 4);
            for i in 0..200u32 {
                f.client_datagram(u64::from(i), &1, vec![i as u8]);
            }
            f.poll(ms(10)).to_server.len()
        };
        let a = run();
        assert_eq!(a, run());
        assert!((100..180).contains(&a), "about 70 % arrive: {a}");
    }
}
