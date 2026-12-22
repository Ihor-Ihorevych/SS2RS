//! Talking to the router: finding it (SSDP), reading its description, and the SOAP actions of its WAN connection service.
//! Everything the router sends is untrusted (see [`super::http`] and [`super::xml`]).

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use super::http::{self, Url};
use super::xml;
use super::{Config, Failure};

/// The WAN connection services this module speaks, best first.
pub(super) const SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];
/// What an SSDP search asks for.
const SEARCH_TARGETS: [&str; 2] = [
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
];
/// The most routers whose description is read.
const MAX_CANDIDATES: usize = 4;
/// The most datagrams one search reads.
const MAX_REPLIES: usize = 32;
/// How long a search goes on after the first router answered (the others are only a choice).
const GRACE: Duration = Duration::from_millis(300);
/// What the mapping is called on the router's page.
const MAPPING_NAME: &str = "SS2RS co-op";

/// A router's WAN connection service.
#[derive(Clone, Debug)]
pub(super) struct Igd {
    control: Url,
    service: &'static str,
    /// This PC's address as the router sees it.
    pub(super) local: Ipv4Addr,
}

/// Why an action failed.
#[derive(Debug)]
pub(super) enum SoapError {
    /// The router answered with a UPnP error (its code).
    Fault(u32),
    /// An HTTP status that is not 200 and has no UPnP error in it.
    Http(u16),
    /// The connection failed or timed out.
    Io,
    /// The answer is not what the action should give.
    Malformed,
}

impl From<io::Error> for SoapError {
    fn from(e: io::Error) -> Self {
        // The HTTP layer says `InvalidData` for what is not HTTP.
        if e.kind() == ErrorKind::InvalidData {
            Self::Malformed
        } else {
            Self::Io
        }
    }
}

impl From<SoapError> for Failure {
    fn from(e: SoapError) -> Self {
        match e {
            SoapError::Fault(code) => Self::Refused(code),
            SoapError::Http(code) => Self::Refused(u32::from(code)),
            SoapError::Io => Self::Network,
            SoapError::Malformed => Self::BadReply,
        }
    }
}

/// The value of header `name` in the head of an SSDP answer.
fn ssdp_header<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .skip(1)
        .take(32)
        .filter(|l| l.len() <= 1024)
        .find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
        })
}

/// Asks the network for routers; the description addresses of those that answered (only from an address `cfg.allowed` accepts,
/// and only when the address in the answer is that of the sender).
pub(super) fn search(cfg: &Config) -> io::Result<Vec<Url>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // Not past the local network.
    socket.set_multicast_ttl_v4(2).ok();
    for target in SEARCH_TARGETS {
        let message = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {target}\r\n\r\n"
        );
        // A target that cannot be sent to (no network) fails the search at the first one.
        socket.send_to(message.as_bytes(), cfg.search_to)?;
    }
    let mut deadline = Instant::now() + cfg.search_wait;
    let mut found: Vec<Url> = Vec::new();
    let mut buf = [0u8; 2048];
    for _ in 0..MAX_REPLIES {
        let Some(left) = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            break;
        };
        socket.set_read_timeout(Some(left))?;
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
            // Windows reports an earlier send to a closed port here.
            Err(e) if e.kind() == ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(e),
        };
        let SocketAddr::V4(from) = from else { continue };
        if !(cfg.allowed)(*from.ip()) {
            continue;
        }
        let text = String::from_utf8_lossy(&buf[..n]);
        let Some(location) = ssdp_header(&text, "location").and_then(http::parse_url) else {
            continue;
        };
        if location.addr.ip() != from.ip() || found.contains(&location) {
            continue;
        }
        found.push(location);
        if found.len() >= MAX_CANDIDATES {
            break;
        }
        deadline = deadline.min(Instant::now() + GRACE);
    }
    Ok(found)
}

/// The WAN connection services a router's description lists, best first, with their control addresses (on the router's own host).
pub(super) fn describe(
    cfg: &Config,
    location: &Url,
) -> Result<Vec<(&'static str, Url)>, SoapError> {
    let r = http::request(
        location.addr,
        "GET",
        &location.path,
        &[("Accept", "text/xml")],
        b"",
        cfg.http_timeout,
    )?;
    if r.status != 200 {
        return Err(SoapError::Http(r.status));
    }
    let text = String::from_utf8_lossy(&r.body);
    let mut out: Vec<(&'static str, Url)> = Vec::new();
    for service in xml::elements(&text, "service") {
        let Some(kind) = xml::text_of(service, "serviceType") else {
            continue;
        };
        let Some(known) = SERVICES.iter().find(|s| **s == kind) else {
            continue;
        };
        let Some(control) =
            xml::text_of(service, "controlURL").and_then(|c| http::resolve(location, &c))
        else {
            continue;
        };
        out.push((known, control));
    }
    out.sort_by_key(|(kind, _)| SERVICES.iter().position(|s| s == kind));
    Ok(out)
}

/// This PC's address on the route to `router` (a UDP `connect` sends nothing).
fn local_toward(router: SocketAddrV4) -> io::Result<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect(router)?;
    match socket.local_addr()?.ip() {
        std::net::IpAddr::V4(a) if !a.is_unspecified() => Ok(a),
        _ => Err(io::Error::new(
            ErrorKind::AddrNotAvailable,
            "no local address",
        )),
    }
}

impl Igd {
    /// Runs `action` and gives the answer's text.
    fn call(
        &self,
        cfg: &Config,
        action: &str,
        args: &[(&str, String)],
    ) -> Result<String, SoapError> {
        let body = xml::envelope(self.service, action, args);
        let action_header = format!("\"{}#{action}\"", self.service);
        let r = http::request(
            self.control.addr,
            "POST",
            &self.control.path,
            &[
                ("Content-Type", "text/xml; charset=\"utf-8\""),
                ("SOAPAction", &action_header),
            ],
            body.as_bytes(),
            cfg.http_timeout,
        )?;
        let text = String::from_utf8_lossy(&r.body).into_owned();
        match r.status {
            200 => Ok(text),
            _ => match xml::text_of(&text, "errorCode").and_then(|c| c.parse().ok()) {
                Some(code) => Err(SoapError::Fault(code)),
                None => Err(SoapError::Http(r.status)),
            },
        }
    }

    /// The router's address on the internet side.
    pub(super) fn external_address(&self, cfg: &Config) -> Result<Ipv4Addr, Failure> {
        let text = self.call(cfg, "GetExternalIPAddress", &[])?;
        let value = xml::text_of(&text, "NewExternalIPAddress").ok_or(Failure::BadReply)?;
        match value.parse::<Ipv4Addr>() {
            Ok(a) if !a.is_unspecified() => Ok(a),
            Ok(_) => Err(Failure::NoExternalAddress),
            Err(_) if value.is_empty() => Err(Failure::NoExternalAddress),
            Err(_) => Err(Failure::BadReply),
        }
    }

    /// Who has `port` (UDP) mapped: `Ok(None)` for nobody, else the machine and its port.
    fn mapping_of(&self, cfg: &Config, port: u16) -> Result<Option<(String, u16)>, SoapError> {
        let args = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", port.to_string()),
            ("NewProtocol", "UDP".to_owned()),
        ];
        match self.call(cfg, "GetSpecificPortMappingEntry", &args) {
            Ok(text) => {
                let client =
                    xml::text_of(&text, "NewInternalClient").ok_or(SoapError::Malformed)?;
                let internal = xml::text_of(&text, "NewInternalPort")
                    .and_then(|p| p.parse().ok())
                    .ok_or(SoapError::Malformed)?;
                Ok(Some((client, internal)))
            }
            // 714: no such entry.
            Err(SoapError::Fault(714)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn add(&self, cfg: &Config, port: u16, lease: u32) -> Result<(), SoapError> {
        let args = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", port.to_string()),
            ("NewProtocol", "UDP".to_owned()),
            ("NewInternalPort", port.to_string()),
            ("NewInternalClient", self.local.to_string()),
            ("NewEnabled", "1".to_owned()),
            ("NewPortMappingDescription", MAPPING_NAME.to_owned()),
            ("NewLeaseDuration", lease.to_string()),
        ];
        self.call(cfg, "AddPortMapping", &args).map(|_| ())
    }

    /// Maps UDP `port` of this PC to the same external port with the lease in `cfg` (renewing our own mapping), and tells
    /// whether the mapping is permanent (a router that takes no lease). A port that **another machine** has mapped is never
    /// taken over.
    pub(super) fn open(&self, cfg: &Config, port: u16) -> Result<bool, Failure> {
        // A router that cannot tell is asked to add anyway; it may refuse a taken port itself (718).
        if let Ok(Some((client, internal))) = self.mapping_of(cfg, port)
            && (client != self.local.to_string() || internal != port)
        {
            return Err(Failure::Conflict);
        }
        match self.add(cfg, port, cfg.lease_secs) {
            Ok(()) => Ok(cfg.lease_secs == 0),
            // 725: only permanent leases.
            Err(SoapError::Fault(725)) if cfg.lease_secs != 0 => match self.add(cfg, port, 0) {
                Ok(()) => Ok(true),
                Err(SoapError::Fault(718)) => Err(Failure::Conflict),
                Err(e) => Err(e.into()),
            },
            Err(SoapError::Fault(718)) => Err(Failure::Conflict),
            Err(e) => Err(e.into()),
        }
    }

    /// Takes our mapping of `port` away. Best effort: the lease ends it anyway.
    pub(super) fn close(&self, cfg: &Config, port: u16) {
        let args = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", port.to_string()),
            ("NewProtocol", "UDP".to_owned()),
        ];
        let _ = self.call(cfg, "DeletePortMapping", &args);
    }
}

/// Finds a router with a WAN connection service that answers `GetExternalIPAddress`.
pub(super) fn find(cfg: &Config) -> Result<Igd, Failure> {
    let locations = search(cfg).map_err(|_| Failure::NoRouter)?;
    if locations.is_empty() {
        return Err(Failure::NoRouter);
    }
    let mut last = Failure::NoService;
    for location in &locations {
        let services = match describe(cfg, location) {
            Ok(s) => s,
            Err(e) => {
                last = e.into();
                continue;
            }
        };
        for (service, control) in services {
            let Ok(local) = local_toward(control.addr) else {
                last = Failure::Network;
                continue;
            };
            let igd = Igd {
                control,
                service,
                local,
            };
            match igd.external_address(cfg) {
                Ok(_) | Err(Failure::NoExternalAddress) => return Ok(igd),
                Err(e) => last = e,
            }
        }
    }
    Err(last)
}
