//! T08-087: a hosted game asks the home router to forward its UDP port (UPnP). The protocol is `ss2_transport::upnp`; this
//! module is the switch (the Network page's "Open port on router" row, off by default) and the words for the host.
//!
//! The public address is shown on the host's screen only: it is never written to the log.

use std::sync::atomic::{AtomicBool, Ordering};

use ss2_transport::upnp::{Config, Failure, PortMapper, Status};

/// Whether the games hosted from now on ask the router to forward their port.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Switch the request on or off (the Network page's row; read when a game is hosted).
pub(crate) fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Starts forwarding `port` (on its own thread) when the host chose it; `None` otherwise.
pub(crate) fn start(port: u16) -> Option<PortMapper> {
    enabled().then(|| PortMapper::start(Config::default(), port))
}

/// What the host reads for `status`, and what may go to the log (never an address).
pub(crate) fn lines(status: Status, port: u16) -> (String, &'static str) {
    match status {
        Status::Searching => (
            ss2_ui::coop_addr::router_searching_line(port),
            "asking the router to forward the port",
        ),
        Status::Mapped { external, port } => (
            ss2_ui::coop_addr::router_public_line(external, port),
            "the router forwards the port",
        ),
        Status::Shared { external } => (
            ss2_ui::coop_addr::router_shared_line(external, port),
            "the router's outside address is not public: no port was forwarded",
        ),
        Status::Failed(f) => (
            ss2_ui::coop_addr::router_failed_line(&f.to_string(), port),
            failure_log(f),
        ),
    }
}

/// A fixed sentence per failure for the log.
fn failure_log(f: Failure) -> &'static str {
    match f {
        Failure::NoRouter => "no router answered",
        Failure::NoService => "the router offers no port forwarding service",
        Failure::NoExternalAddress => "the router has no internet connection",
        Failure::Conflict => "the port is already forwarded to another computer",
        Failure::Refused(_) => "the router refused to forward the port",
        Failure::Network => "the router did not answer",
        Failure::BadReply => "the router's answer made no sense",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn nothing_is_asked_of_the_router_unless_chosen() {
        set_enabled(false);
        assert!(start(25600).is_none());
    }

    #[test]
    fn the_host_reads_the_address_and_the_log_does_not() {
        let external = Ipv4Addr::new(203, 0, 113, 9);
        let (screen, log) = lines(
            Status::Mapped {
                external,
                port: 25601,
            },
            25600,
        );
        assert!(screen.contains("203.0.113.9:25601"));
        assert!(!log.contains("203"));
        let carrier = Ipv4Addr::new(100, 64, 1, 2);
        let (screen, log) = lines(Status::Shared { external: carrier }, 25600);
        assert!(screen.contains("ngrok tcp 25600") && screen.contains("100.64.1.2"));
        assert!(!log.contains("100.64"));
        for f in [Failure::NoRouter, Failure::Conflict, Failure::Refused(501)] {
            let (screen, log) = lines(Status::Failed(f), 25600);
            assert!(screen.contains(&f.to_string()));
            assert!(!log.is_empty() && !log.chars().any(|c| c.is_ascii_digit()));
        }
    }
}
