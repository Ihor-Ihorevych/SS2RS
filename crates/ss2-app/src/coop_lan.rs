//! The network side of the co-op host and join screens (T08-062): this machine's LAN addresses and the remembered join
//! address and name. Nothing here talks to an outside service.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;

/// Private targets whose route tells which interface would be used (a UDP `connect` sends nothing).
const PROBES: [Ipv4Addr; 5] = [
    Ipv4Addr::new(192, 168, 0, 1),
    Ipv4Addr::new(192, 168, 1, 1),
    Ipv4Addr::new(10, 0, 0, 1),
    Ipv4Addr::new(172, 16, 0, 1),
    Ipv4Addr::new(100, 64, 0, 1),
];

/// The IPv4 address the system would use to reach `target`, without sending anything.
fn route_address(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect(SocketAddr::new(IpAddr::V4(target), 9))
        .ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(a) => Some(a),
        IpAddr::V6(_) => None,
    }
}

/// The LAN addresses of this machine that friends can join, found with the route trick over a few private targets (std only; an
/// interface with no route to any of them is missed).
pub(crate) fn lan_addresses() -> Vec<Ipv4Addr> {
    let found: Vec<Ipv4Addr> = PROBES.iter().filter_map(|t| route_address(*t)).collect();
    ss2_ui::coop_addr::usable_lan(&found)
}

/// What is remembered between runs: the last address joined and the player's name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CoopPrefs {
    pub(crate) address: Option<String>,
    pub(crate) name: Option<String>,
}

impl CoopPrefs {
    /// Reads `address = "..."` and `name = "..."` lines (anything else is ignored).
    pub(crate) fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"').to_owned();
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "address" => prefs.address = Some(value),
                "name" => prefs.name = Some(value),
                _ => {}
            }
        }
        prefs
    }

    /// The file's text.
    pub(crate) fn render(&self) -> String {
        let clean = |s: &str| s.replace(['"', '\n', '\r'], "");
        let mut out = String::from("# Co-op: what the CO-OP screen remembers.\n");
        if let Some(a) = &self.address {
            out.push_str(&format!("address = \"{}\"\n", clean(a)));
        }
        if let Some(n) = &self.name {
            out.push_str(&format!("name = \"{}\"\n", clean(n)));
        }
        out
    }

    /// Loads the file; missing or unreadable gives the empty value.
    pub(crate) fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Saves the file, logging a failure (the run goes on).
    pub(crate) fn save(&self, path: &Path) {
        if let Err(e) = std::fs::write(path, self.render()) {
            tracing::warn!(error = %e, "co-op: could not remember the address");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_and_ignore_junk() {
        let p = CoopPrefs {
            address: Some("192.168.1.20:25600".into()),
            name: Some("Ann".into()),
        };
        assert_eq!(CoopPrefs::parse(&p.render()), p);
        assert_eq!(CoopPrefs::parse("junk\nname = \n"), CoopPrefs::default());
    }

    #[test]
    fn the_route_probe_never_returns_an_unusable_address() {
        for a in lan_addresses() {
            assert!(!a.is_loopback() && !a.is_unspecified());
        }
    }
}
