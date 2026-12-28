//! `net-tool proxy` on real sockets (loopback): an unmodified "server" and "clients" talk through it.

use std::net::{SocketAddr, UdpSocket};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use net_tool::proxy::{Proxy, ProxyConfig, ProxyReport};
use ss2_net::netsim::LinkConfig;

/// A server that answers every datagram with the same bytes prefixed by `S`, and writes down who it heard from.
struct Echo {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Vec<SocketAddr>>>,
}

impl Echo {
    fn start() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let addr = socket.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut heard = Vec::new();
            let mut buf = [0u8; 2048];
            while !flag.load(Ordering::Relaxed) {
                if let Ok((n, from)) = socket.recv_from(&mut buf) {
                    if !heard.contains(&from) {
                        heard.push(from);
                    }
                    let mut answer = vec![b'S'];
                    answer.extend_from_slice(&buf[..n]);
                    let _ = socket.send_to(&answer, from);
                }
            }
            heard
        });
        Self {
            addr,
            stop,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Vec<SocketAddr> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap()
    }
}

struct Running {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<ProxyReport>,
}

fn start_proxy(target: SocketAddr, link: LinkConfig, max_flows: usize) -> Running {
    let mut proxy = Proxy::bind(ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        target,
        up: link.clone(),
        down: link,
        seed: 3,
        max_flows,
        idle_timeout: Duration::from_secs(30),
    })
    .unwrap();
    let addr = proxy.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = thread::spawn(move || {
        proxy
            .run(&flag, Some(Duration::from_secs(20)), None)
            .unwrap()
    });
    Running { addr, stop, thread }
}

fn client(proxy: SocketAddr) -> UdpSocket {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.connect(proxy).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    s
}

fn round_trip(c: &UdpSocket, payload: &[u8]) -> Option<(Vec<u8>, Duration)> {
    let t = Instant::now();
    c.send(payload).unwrap();
    let mut buf = [0u8; 2048];
    let n = c.recv(&mut buf).ok()?;
    Some((buf[..n].to_vec(), t.elapsed()))
}

#[test]
fn clients_reach_the_server_through_the_link_and_the_run_ends_cleanly() {
    let server = Echo::start();
    let link = LinkConfig {
        latency_us: 40_000,
        ..LinkConfig::default()
    };
    let proxy = start_proxy(server.addr, link, 8);
    let a = client(proxy.addr);
    let b = client(proxy.addr);
    for round in 0..3u8 {
        for c in [&a, &b] {
            let (answer, took) = round_trip(c, &[round, 7]).expect("answered");
            assert_eq!(answer, vec![b'S', round, 7]);
            // 40 ms each way; a little less is the timer's rounding, never the sum of nothing.
            assert!(took >= Duration::from_millis(75), "{took:?}");
            assert!(took < Duration::from_millis(1500), "{took:?}");
        }
    }
    proxy.stop.store(true, Ordering::Relaxed);
    let report = proxy.thread.join().unwrap();
    let heard = server.finish();
    assert_eq!(heard.len(), 2, "the server saw two clients: {heard:?}");
    assert!(
        !heard.contains(&a.local_addr().unwrap()),
        "not the client itself"
    );
    assert_eq!(report.flows_opened, 2);
    assert_eq!(report.total.up.sent, 6);
    assert_eq!(report.total.down.sent, 6);
    assert_eq!(report.total.up.delivered, 6);
    assert_eq!(report.total.down.delivered, 6);
    assert_eq!(report.refused_datagrams, 0);
    assert!(report.render().contains("2 opened"));
}

#[test]
fn a_total_loss_link_delivers_nothing_and_counts_it() {
    let server = Echo::start();
    let link = LinkConfig {
        loss_ppm: 1_000_000,
        ..LinkConfig::default()
    };
    let proxy = start_proxy(server.addr, link, 8);
    let a = client(proxy.addr);
    a.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    assert!(round_trip(&a, b"x").is_none());
    proxy.stop.store(true, Ordering::Relaxed);
    let report = proxy.thread.join().unwrap();
    assert!(server.finish().is_empty());
    assert_eq!(report.total.up.dropped_loss, 1);
}

#[test]
fn a_client_over_the_limit_is_refused_and_the_others_carry_on() {
    let server = Echo::start();
    let proxy = start_proxy(server.addr, LinkConfig::default(), 1);
    let first = client(proxy.addr);
    let second = client(proxy.addr);
    second
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    assert!(round_trip(&first, b"1").is_some());
    assert!(round_trip(&second, b"2").is_none());
    assert!(round_trip(&first, b"3").is_some());
    proxy.stop.store(true, Ordering::Relaxed);
    let report = proxy.thread.join().unwrap();
    server.finish();
    assert_eq!(report.flows_opened, 1);
    assert_eq!(report.refused_datagrams, 1);
}

#[test]
fn the_real_binary_ends_by_itself_and_prints_its_report() {
    let server = Echo::start();
    let out = Command::new(env!("CARGO_BIN_EXE_net-tool"))
        .args([
            "proxy",
            "--listen",
            "127.0.0.1:0",
            "--to",
            &server.addr.to_string(),
            "--preset",
            "lan",
            "--seconds",
            "1",
            "--report-seconds",
            "0",
        ])
        .output()
        .unwrap();
    server.finish();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("flows: 0 opened"), "{text}");
    assert!(text.contains("ran for"), "{text}");
}

#[test]
fn a_bad_preset_or_an_unusable_listen_address_is_an_error() {
    let bad = Command::new(env!("CARGO_BIN_EXE_net-tool"))
        .args(["proxy", "--to", "127.0.0.1:9", "--preset", "dialup"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
    let busy = Command::new(env!("CARGO_BIN_EXE_net-tool"))
        .args([
            "proxy",
            "--to",
            "127.0.0.1:9",
            "--listen",
            &taken.local_addr().unwrap().to_string(),
        ])
        .output()
        .unwrap();
    assert_eq!(busy.status.code(), Some(2));
}
