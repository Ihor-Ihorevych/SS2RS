//! Data-free tests of the port mapper against a fake router on loopback sockets. No real network is touched: the search goes to
//! the fake's own UDP socket and the address rule is replaced by one that accepts loopback.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{Config, Failure, PortMapper, Status, is_local_router_address, is_shared_address, xml};

const PORT: u16 = 25600;

/// What the fake router does.
struct Router {
    /// External port -> (internal client, internal port, lease).
    mappings: BTreeMap<u16, (String, u16, u32)>,
    log: Vec<String>,
    external: String,
    only_permanent: bool,
    service: String,
    control: String,
    /// Replaces the host of the address in the search answer.
    location_host: Option<String>,
    /// What the description answers instead of the usual one.
    description: Option<Vec<u8>>,
    /// What every control request is answered with, instead of the action's own answer.
    raw_answer: Option<Vec<u8>>,
    /// Never answers.
    hang: bool,
    /// Sends endless garbage in place of the description.
    flood: bool,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            mappings: BTreeMap::new(),
            log: Vec::new(),
            external: "203.0.113.9".into(),
            only_permanent: false,
            service: "urn:schemas-upnp-org:service:WANIPConnection:1".into(),
            control: "/ctl/IP".into(),
            location_host: None,
            description: None,
            raw_answer: None,
            hang: false,
            flood: false,
        }
    }
}

struct Fake {
    udp: SocketAddr,
    state: Arc<Mutex<Router>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

fn fault(code: u32) -> (u16, String) {
    (
        500,
        format!(
            "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
        ),
    )
}

fn answer(action: &str, args: &str, r: &mut Router) -> (u16, String) {
    let arg = |n: &str| xml::text_of(args, n).unwrap_or_default();
    let ext: u16 = arg("NewExternalPort").parse().unwrap_or(0);
    r.log.push(action.to_owned());
    match action {
        "GetExternalIPAddress" => (
            200,
            format!(
                "<u:R><NewExternalIPAddress>{}</NewExternalIPAddress></u:R>",
                r.external
            ),
        ),
        "GetSpecificPortMappingEntry" => match r.mappings.get(&ext) {
            Some((client, port, _)) => (
                200,
                format!(
                    "<u:R><NewInternalPort>{port}</NewInternalPort><NewInternalClient>{client}</NewInternalClient></u:R>"
                ),
            ),
            None => fault(714),
        },
        "AddPortMapping" => {
            let lease: u32 = arg("NewLeaseDuration").parse().unwrap_or(0);
            if r.only_permanent && lease != 0 {
                return fault(725);
            }
            let client = arg("NewInternalClient");
            if r.mappings.get(&ext).is_some_and(|m| m.0 != client) {
                return fault(718);
            }
            let internal = arg("NewInternalPort").parse().unwrap_or(0);
            r.mappings.insert(ext, (client, internal, lease));
            (200, "<u:R/>".into())
        }
        "DeletePortMapping" => match r.mappings.remove(&ext) {
            Some(_) => (200, "<u:R/>".into()),
            None => fault(714),
        },
        _ => fault(401),
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<Router>, stop: &AtomicBool, http: SocketAddr) {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let (head_end, length) = loop {
        let Ok(n) = stream.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (i + 4, len);
        }
    };
    while buf.len() < head_end + length {
        let Ok(n) = stream.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let body = String::from_utf8_lossy(&buf[head_end..head_end + length]).into_owned();
    let first = head.lines().next().unwrap_or("").to_owned();
    let (hang, flood, raw, description, service, control) = {
        let r = state.lock().unwrap();
        (
            r.hang,
            r.flood,
            r.raw_answer.clone(),
            r.description.clone(),
            r.service.clone(),
            r.control.clone(),
        )
    };
    if hang {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
        return;
    }
    let reply: Vec<u8> = if first.starts_with("GET /desc.xml") {
        if flood {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            let block = vec![b'<'; 1 << 20];
            for _ in 0..8 {
                if stream.write_all(&block).is_err() {
                    break;
                }
            }
            return;
        }
        let desc = description.unwrap_or_else(|| {
            format!(
                "<?xml version=\"1.0\"?><root><device><deviceList><device><serviceList>\
                 <service><serviceType>urn:other:service:Thing:1</serviceType><controlURL>/other</controlURL></service>\
                 <service><serviceType>{service}</serviceType><controlURL>{control}</controlURL></service>\
                 </serviceList></device></deviceList></device></root>"
            )
            .into_bytes()
        });
        [
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                desc.len()
            )
            .into_bytes(),
            desc,
        ]
        .concat()
    } else if let Some(raw) = raw {
        raw
    } else if first.starts_with("POST /ctl/IP") || first.starts_with(&format!("POST {control}")) {
        let action = head
            .lines()
            .find_map(|l| {
                let (n, v) = l.split_once(':')?;
                n.eq_ignore_ascii_case("soapaction")
                    .then(|| v.trim().trim_matches('"').to_owned())
            })
            .and_then(|a| a.split_once('#').map(|(_, a)| a.to_owned()))
            .unwrap_or_default();
        let (status, text) = answer(&action, &body, &mut state.lock().unwrap());
        format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        )
        .into_bytes()
    } else {
        let _ = http;
        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
    };
    let _ = stream.write_all(&reply);
}

impl Fake {
    fn start(setup: impl FnOnce(&mut Router)) -> Self {
        let mut router = Router::default();
        setup(&mut router);
        let state = Arc::new(Mutex::new(router));
        let stop = Arc::new(AtomicBool::new(false));
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let udp_addr = udp.local_addr().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let http = listener.local_addr().unwrap();
        let mut threads = Vec::new();
        {
            let (state, stop) = (Arc::clone(&state), Arc::clone(&stop));
            threads.push(std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((n, from)) = udp.recv_from(&mut buf) else { continue };
                    if !buf[..n].starts_with(b"M-SEARCH") {
                        continue;
                    }
                    let host = state
                        .lock()
                        .unwrap()
                        .location_host
                        .clone()
                        .unwrap_or_else(|| "127.0.0.1".into());
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLocation: http://{host}:{}/desc.xml\r\nST: upnp:rootdevice\r\n\r\n",
                        http.port()
                    );
                    let _ = udp.send_to(reply.as_bytes(), from);
                }
            }));
        }
        {
            let (state, stop) = (Arc::clone(&state), Arc::clone(&stop));
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            stream.set_nonblocking(false).ok();
                            serve(stream, &state, &stop, http);
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            }));
        }
        Self {
            udp: udp_addr,
            state,
            stop,
            threads,
        }
    }

    fn config(&self) -> Config {
        Config {
            search_to: self.udp,
            allowed: |a| a.is_loopback(),
            search_wait: Duration::from_millis(600),
            http_timeout: Duration::from_millis(800),
            lease_secs: 3600,
            renew_every: Duration::from_millis(150),
            stop_wait: Duration::from_secs(3),
        }
    }

    fn count(&self, action: &str) -> usize {
        self.state
            .lock()
            .unwrap()
            .log
            .iter()
            .filter(|a| *a == action)
            .count()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Waits (up to 8 s) until the mapper's status satisfies `ok`.
fn wait_for(m: &PortMapper, ok: impl Fn(Status) -> bool) -> Status {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let (_, s) = m.status();
        if ok(s) || Instant::now() > until {
            return s;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn settled(s: Status) -> bool {
    s != Status::Searching
}

#[test]
fn a_port_is_mapped_renewed_and_deleted_on_drop() {
    let fake = Fake::start(|_| {});
    let mapper = PortMapper::start(fake.config(), PORT);
    let status = wait_for(&mapper, |s| matches!(s, Status::Mapped { .. }));
    assert_eq!(
        status,
        Status::Mapped {
            external: Ipv4Addr::new(203, 0, 113, 9),
            port: PORT
        }
    );
    assert_eq!(
        fake.state.lock().unwrap().mappings.get(&PORT),
        Some(&("127.0.0.1".to_owned(), PORT, 3600))
    );
    // It is renewed while the mapper lives.
    let until = Instant::now() + Duration::from_secs(8);
    while fake.count("AddPortMapping") < 3 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fake.count("AddPortMapping") >= 3, "renewed");
    drop(mapper);
    assert!(fake.state.lock().unwrap().mappings.is_empty(), "deleted");
    assert_eq!(fake.count("DeletePortMapping"), 1);
}

/// T08-209: the service of a router that restarted may be somewhere else, and its table is empty.
#[test]
fn a_router_that_restarted_is_looked_for_again() {
    let fake = Fake::start(|r| r.control = "/before".into());
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
    {
        let mut r = fake.state.lock().unwrap();
        r.control = "/after".into();
        r.external = "203.0.113.77".into();
        r.mappings.clear();
    }
    let external = Ipv4Addr::new(203, 0, 113, 77);
    let status = wait_for(
        &mapper,
        |s| matches!(s, Status::Mapped { external: e, .. } if e == external),
    );
    assert_eq!(
        status,
        Status::Mapped {
            external,
            port: PORT
        }
    );
    assert!(fake.state.lock().unwrap().mappings.contains_key(&PORT));
    drop(mapper);
    assert!(fake.state.lock().unwrap().mappings.is_empty(), "deleted");
}

/// T08-209: a game hosted while the router is still connecting gets its port later; the host is told once that it failed.
#[test]
fn a_router_that_is_not_connected_yet_is_tried_again() {
    let fake = Fake::start(|r| r.external = "0.0.0.0".into());
    let mapper = PortMapper::start(fake.config(), PORT);
    let failed = Status::Failed(Failure::NoExternalAddress);
    assert_eq!(wait_for(&mapper, settled), failed);
    let (told, _) = mapper.status();
    let asked = fake.count("GetExternalIPAddress");
    let until = Instant::now() + Duration::from_secs(8);
    while fake.count("GetExternalIPAddress") < asked + 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(mapper.status(), (told, failed), "told once");
    fake.state.lock().unwrap().external = "203.0.113.9".into();
    assert!(matches!(
        wait_for(&mapper, |s| s != failed),
        Status::Mapped { .. }
    ));
}

#[test]
fn a_router_that_takes_permanent_mappings_only_gets_one() {
    let fake = Fake::start(|r| r.only_permanent = true);
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
    assert_eq!(
        fake.state.lock().unwrap().mappings.get(&PORT).map(|m| m.2),
        Some(0)
    );
    drop(mapper);
    assert!(fake.state.lock().unwrap().mappings.is_empty());
}

#[test]
fn the_ppp_service_is_spoken_too() {
    let fake = Fake::start(|r| {
        r.service = "urn:schemas-upnp-org:service:WANPPPConnection:1".into();
        r.control = "ctl/IP".into();
    });
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
}

#[test]
fn a_mapping_of_another_computer_is_never_taken_over() {
    let fake = Fake::start(|r| {
        r.mappings.insert(PORT, ("192.168.1.77".into(), PORT, 0));
    });
    let mapper = PortMapper::start(fake.config(), PORT);
    assert_eq!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::Conflict)
    );
    drop(mapper);
    let state = fake.state.lock().unwrap();
    assert_eq!(
        state.mappings.get(&PORT),
        Some(&("192.168.1.77".to_owned(), PORT, 0))
    );
    assert_eq!(
        state.log.iter().filter(|a| *a == "AddPortMapping").count(),
        0
    );
    assert_eq!(
        state
            .log
            .iter()
            .filter(|a| *a == "DeletePortMapping")
            .count(),
        0
    );
}

#[test]
fn another_computers_mapping_of_the_same_port_to_another_port_is_a_conflict_too() {
    let fake = Fake::start(|r| {
        r.mappings.insert(PORT, ("127.0.0.1".into(), 9999, 0));
    });
    let mapper = PortMapper::start(fake.config(), PORT);
    assert_eq!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::Conflict)
    );
}

#[test]
fn our_own_earlier_mapping_is_taken_again() {
    let fake = Fake::start(|r| {
        r.mappings.insert(PORT, ("127.0.0.1".into(), PORT, 100));
    });
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
    assert_eq!(
        fake.state.lock().unwrap().mappings.get(&PORT).map(|m| m.2),
        Some(3600)
    );
}

#[test]
fn a_shared_outside_address_opens_nothing() {
    for ext in [
        "100.64.1.2",
        "100.127.255.255",
        "10.1.2.3",
        "192.168.0.9",
        "169.254.1.1",
    ] {
        let fake = Fake::start(|r| r.external = ext.into());
        let mapper = PortMapper::start(fake.config(), PORT);
        assert_eq!(
            wait_for(&mapper, settled),
            Status::Shared {
                external: ext.parse().unwrap()
            },
            "{ext}"
        );
        drop(mapper);
        assert_eq!(fake.count("AddPortMapping"), 0, "{ext}");
    }
    // 100.128.0.1 is outside 100.64.0.0/10.
    let fake = Fake::start(|r| r.external = "100.128.0.1".into());
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
}

#[test]
fn a_router_without_an_outside_address_is_told() {
    for ext in ["0.0.0.0", ""] {
        let fake = Fake::start(|r| r.external = ext.into());
        let mapper = PortMapper::start(fake.config(), PORT);
        assert_eq!(
            wait_for(&mapper, settled),
            Status::Failed(Failure::NoExternalAddress),
            "{ext:?}"
        );
    }
}

#[test]
fn no_answer_to_the_search_is_no_router() {
    let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
    let cfg = Config {
        search_to: silent.local_addr().unwrap(),
        allowed: |a| a.is_loopback(),
        search_wait: Duration::from_millis(200),
        ..Config::default()
    };
    let mapper = PortMapper::start(cfg, PORT);
    assert_eq!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::NoRouter)
    );
}

#[test]
fn only_addresses_the_rule_accepts_are_contacted() {
    let fake = Fake::start(|_| {});
    let cfg = Config {
        allowed: is_local_router_address,
        ..fake.config()
    };
    let mapper = PortMapper::start(cfg, PORT);
    assert_eq!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::NoRouter)
    );
    assert_eq!(fake.count("GetExternalIPAddress"), 0);
}

#[test]
fn a_description_address_on_another_host_than_the_answer_is_ignored() {
    let fake = Fake::start(|r| r.location_host = Some("127.0.0.2".into()));
    let mapper = PortMapper::start(fake.config(), PORT);
    assert_eq!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::NoRouter)
    );
}

#[test]
fn a_control_address_on_another_host_is_ignored() {
    for control in [
        "http://127.0.0.2:80/ctl",
        "http://8.8.8.8/ctl",
        "https://127.0.0.1/ctl",
        "//8.8.8.8/x",
        "http://evil.example/x",
    ] {
        let fake = Fake::start(|r| r.control = control.into());
        let mapper = PortMapper::start(fake.config(), PORT);
        assert_eq!(
            wait_for(&mapper, settled),
            Status::Failed(Failure::NoService),
            "{control}"
        );
        assert_eq!(fake.count("GetExternalIPAddress"), 0);
    }
}

#[test]
fn a_description_of_something_else_is_no_service() {
    for desc in [
        &b"<root/>"[..],
        b"",
        b"not xml at all",
        b"<service><serviceType>x</serviceType>",
        &[0xff, 0xfe, 0x00, b'<'][..],
    ] {
        let fake = Fake::start(|r| r.description = Some(desc.to_vec()));
        let mapper = PortMapper::start(fake.config(), PORT);
        assert_eq!(
            wait_for(&mapper, settled),
            Status::Failed(Failure::NoService),
            "{desc:?}"
        );
    }
}

#[test]
fn an_endless_description_is_cut_off() {
    let fake = Fake::start(|r| r.flood = true);
    let started = Instant::now();
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(
        wait_for(&mapper, settled),
        Status::Failed(Failure::BadReply | Failure::Network)
    ));
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn bad_control_answers_are_failures_not_panics() {
    let cases: [(&[u8], Failure); 5] = [
        (b"garbage", Failure::BadReply),
        (b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", Failure::BadReply),
        (b"HTTP/1.1 500 X\r\nContent-Length: 0\r\n\r\n", Failure::Refused(500)),
        (
            b"HTTP/1.1 500 X\r\nContent-Length: 40\r\n\r\n<errorCode>402</errorCode>                  ",
            Failure::Refused(402),
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 62\r\n\r\n<NewExternalIPAddress>not an address</NewExternalIPAddress>    ",
            Failure::BadReply,
        ),
    ];
    for (raw, expected) in cases {
        let fake = Fake::start(|r| r.raw_answer = Some(raw.to_vec()));
        let mapper = PortMapper::start(fake.config(), PORT);
        let status = wait_for(&mapper, settled);
        assert!(matches!(status, Status::Failed(_)), "{raw:?}: {status:?}");
        if let Status::Failed(f) = status {
            // The last candidate's failure is the one reported; a cut-short answer may also read as a bad one.
            assert!(f == expected || f == Failure::BadReply, "{raw:?}: {f:?}");
        }
    }
}

#[test]
fn a_router_that_never_answers_is_given_up_on() {
    let fake = Fake::start(|_| {});
    let mapper = PortMapper::start(fake.config(), PORT);
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
    // From now on the router hangs: renewing fails (the mapping is reported failed), dropping does not wait for ever.
    fake.state.lock().unwrap().hang = true;
    let cfg_wait = Duration::from_millis(300);
    let mut mapper = mapper;
    mapper.wait = cfg_wait;
    let started = Instant::now();
    drop(mapper);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn the_status_counter_rises_with_each_change() {
    let fake = Fake::start(|_| {});
    let mapper = PortMapper::start(fake.config(), PORT);
    let (first, _) = mapper.status();
    assert!(matches!(wait_for(&mapper, settled), Status::Mapped { .. }));
    let (second, _) = mapper.status();
    assert!(second > first);
}

#[test]
fn address_rules() {
    let ip = |a, b, c, d| Ipv4Addr::new(a, b, c, d);
    for a in [
        ip(10, 0, 0, 1),
        ip(172, 16, 5, 5),
        ip(192, 168, 1, 1),
        ip(169, 254, 1, 1),
        ip(100, 64, 0, 1),
        ip(100, 127, 1, 1),
        ip(127, 0, 0, 1),
        ip(0, 0, 0, 0),
    ] {
        assert!(is_shared_address(a), "{a}");
    }
    for a in [
        ip(8, 8, 8, 8),
        ip(100, 63, 255, 255),
        ip(100, 128, 0, 1),
        ip(203, 0, 113, 9),
        ip(172, 32, 0, 1),
    ] {
        assert!(!is_shared_address(a), "{a}");
    }
    assert!(is_local_router_address(ip(192, 168, 0, 1)));
    assert!(is_local_router_address(ip(169, 254, 3, 3)));
    assert!(!is_local_router_address(ip(8, 8, 8, 8)));
    assert!(!is_local_router_address(ip(127, 0, 0, 1)));
    assert!(!is_local_router_address(ip(100, 64, 0, 1)));
    for f in [
        Failure::NoRouter,
        Failure::NoService,
        Failure::NoExternalAddress,
        Failure::Conflict,
        Failure::Refused(501),
        Failure::Network,
        Failure::BadReply,
    ] {
        assert!(!f.to_string().is_empty() && !f.to_string().contains('\n'));
    }
}

#[test]
fn the_default_search_goes_to_the_upnp_group() {
    let c = Config::default();
    assert_eq!(c.search_to, super::SSDP_ADDR);
    assert_eq!(c.search_to.to_string(), "239.255.255.250:1900");
    assert_eq!(c.lease_secs, 3600);
}
