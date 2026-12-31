//! `--bad-network <preset>` (T08-044): the co-op transport behind a simulated bad link, for testing the netcode over a real socket.
//!
//! The flag wraps the UDP transport of both a host and a client in [`Impaired`] with one of the [`LinkConfig`] presets (each
//! direction gets the preset, so the round trip is twice the latency). Without the flag the transport is the plain UDP one.

use std::sync::OnceLock;

use ss2_net::netsim::LinkConfig;
use ss2_net::session::PeerId;
use ss2_transport::{Impaired, Socket, Transport, TransportError};

/// The presets, by the word the flag takes.
pub const PRESETS: &[&str] = &["lan", "broadband", "lte", "wifi", "satellite", "bad"];

/// The link a preset word stands for.
pub fn preset(name: &str) -> Option<LinkConfig> {
    Some(match name.to_ascii_lowercase().as_str() {
        "lan" => LinkConfig::lan(),
        "broadband" => LinkConfig::broadband(),
        "lte" | "mobile" => LinkConfig::mobile(),
        "wifi" | "bad_wifi" => LinkConfig::bad_wifi(),
        "satellite" => LinkConfig::satellite(),
        "bad" => LinkConfig::acceptance_100ms_2pct(),
        _ => return None,
    })
}

static CHOSEN: OnceLock<(String, LinkConfig)> = OnceLock::new();

/// The preset of this run (word and link), `None` without the flag.
pub fn chosen() -> Option<&'static (String, LinkConfig)> {
    CHOSEN.get()
}

/// Takes `--bad-network PRESET` (or `--bad-network=PRESET`) out of `args`, remembers the preset and returns the rest.
///
/// # Errors
/// A missing or unknown preset (the message lists the known ones), or the flag given twice.
pub fn extract_args(args: Vec<String>) -> Result<Vec<String>, String> {
    let (chosen, rest) = parse(args)?;
    if let Some((name, link)) = chosen {
        tracing::info!(preset = %name, latency_ms = link.latency_us / 1000, loss_ppm = link.loss_ppm, "co-op: simulated bad network");
        let _ = CHOSEN.set((name, link));
    }
    Ok(rest)
}

type Parsed = (Option<(String, LinkConfig)>, Vec<String>);

fn parse(args: Vec<String>) -> Result<Parsed, String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut found: Option<String> = None;
    let mut words = args.into_iter();
    while let Some(word) = words.next() {
        let value = if word == "--bad-network" {
            Some(
                words
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| {
                        format!("--bad-network needs a preset: {}", PRESETS.join(", "))
                    })?,
            )
        } else {
            word.strip_prefix("--bad-network=").map(str::to_owned)
        };
        match value {
            Some(v) => {
                if found.replace(v).is_some() {
                    return Err("--bad-network was given twice".into());
                }
            }
            None => rest.push(word),
        }
    }
    let chosen = match found {
        Some(name) => {
            let link = preset(&name).ok_or_else(|| {
                format!(
                    "--bad-network: unknown preset {name:?}; use one of {}",
                    PRESETS.join(", ")
                )
            })?;
            Some((name, link))
        }
        None => None,
    };
    Ok((chosen, rest))
}

/// The transport of a co-op run: plain, or behind the simulated link of `--bad-network`.
pub enum AppTransport {
    /// The socket as it is.
    Plain(Socket),
    /// The socket behind a simulated bad link.
    Impaired(Box<Impaired<Socket>>),
    /// T08-116: a test's own link (the in-memory one).
    #[cfg(test)]
    Test(Box<dyn Transport>),
}

impl AppTransport {
    /// Wraps `socket` as the flag says.
    pub fn new(socket: Socket) -> Self {
        match chosen() {
            Some((_, link)) => {
                Self::Impaired(Box::new(Impaired::new(socket, link.clone(), 0x5353_3252)))
            }
            None => Self::Plain(socket),
        }
    }
}

impl Transport for AppTransport {
    fn origin(&self, peer: PeerId) -> Option<std::net::IpAddr> {
        match self {
            Self::Plain(t) => t.origin(peer),
            Self::Impaired(t) => t.origin(peer),
            #[cfg(test)]
            Self::Test(t) => t.origin(peer),
        }
    }

    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        match self {
            Self::Plain(t) => t.send(to, bytes),
            Self::Impaired(t) => t.send(to, bytes),
            #[cfg(test)]
            Self::Test(t) => t.send(to, bytes),
        }
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        match self {
            Self::Plain(t) => t.recv(),
            Self::Impaired(t) => t.recv(),
            #[cfg(test)]
            Self::Test(t) => t.recv(),
        }
    }

    fn forget(&mut self, peer: PeerId) {
        match self {
            Self::Plain(t) => t.forget(peer),
            Self::Impaired(t) => t.forget(peer),
            #[cfg(test)]
            Self::Test(t) => t.forget(peer),
        }
    }

    fn advance(&mut self, now_us: u64) {
        match self {
            Self::Plain(t) => t.advance(now_us),
            Self::Impaired(t) => t.advance(now_us),
            #[cfg(test)]
            Self::Test(t) => t.advance(now_us),
        }
    }

    fn tracked_peers(&self) -> usize {
        match self {
            Self::Plain(t) => t.tracked_peers(),
            Self::Impaired(t) => t.tracked_peers(),
            #[cfg(test)]
            Self::Test(t) => t.tracked_peers(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn every_listed_preset_resolves() {
        for name in PRESETS {
            assert!(preset(name).is_some(), "{name}");
        }
        assert_eq!(preset("LTE"), preset("mobile"));
        assert!(preset("dialup").is_none());
    }

    #[test]
    fn the_flag_is_taken_out_and_a_bad_one_names_the_choices() {
        // A known preset: removed from the rest of the arguments.
        let (chosen, rest) =
            parse(args(&["--level", "x", "--bad-network", "lan", "--host"])).unwrap();
        assert_eq!(rest, args(&["--level", "x", "--host"]));
        assert_eq!(chosen.unwrap().1, LinkConfig::lan());
        let e = parse(args(&["--bad-network", "dialup"])).unwrap_err();
        assert!(e.contains("wifi") && e.contains("lte"), "{e}");
        assert!(parse(args(&["--bad-network"])).is_err());
        assert!(parse(args(&["--bad-network=lan", "--bad-network", "bad"])).is_err());
    }
}
