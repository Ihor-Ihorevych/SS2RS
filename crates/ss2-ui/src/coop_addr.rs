//! Pure helpers of the co-op host and join screens (T08-062): which of this machine's addresses to show, how a join
//! address is read, and how a failed connection is told in words. No network access here.

use std::net::Ipv4Addr;

/// The addresses worth telling a friend: not loopback, not "any", not link-local (169.254.x.x), not multicast or
/// broadcast. Order is kept, duplicates dropped.
pub fn usable_lan(addrs: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for a in addrs {
        let bad = a.is_loopback()
            || a.is_unspecified()
            || a.is_link_local()
            || a.is_multicast()
            || a.is_broadcast();
        if !bad && !out.contains(a) {
            out.push(*a);
        }
    }
    out
}

/// `ADDRESS:PORT` for each address, the form a friend types.
pub fn join_addresses(addrs: &[Ipv4Addr], port: u16) -> Vec<String> {
    addrs.iter().map(|a| format!("{a}:{port}")).collect()
}

/// The one line for the host form and the log: where the others on the same network join.
pub fn join_line(addrs: &[Ipv4Addr], port: u16) -> String {
    let list = join_addresses(addrs, port);
    if list.is_empty() {
        format!("No network address found: join with this PC's IP address and port {port}")
    } else {
        format!("Friends on your network join with {}", list.join(" or "))
    }
}

/// The short line of the in-game banner for the first seconds of a hosted game (at most two addresses).
pub fn banner_line(addrs: &[Ipv4Addr], port: u16) -> String {
    let list = join_addresses(&addrs[..addrs.len().min(2)], port);
    if list.is_empty() {
        format!("Hosting on UDP port {port}")
    } else {
        format!("Hosting. Others join at {}", list.join(" or "))
    }
}

/// The note on playing over the internet.
pub fn internet_note(port: u16) -> String {
    format!("Over the internet: forward UDP port {port} on your router (see docs/COOP.md)")
}

/// What is wrong with a typed join address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// Nothing typed.
    Empty,
    /// The port after the colon is not a number from 1 to 65535.
    BadPort,
    /// A space or other character that cannot be in an address.
    BadCharacter,
}

impl AddressError {
    /// The sentence for the player.
    pub fn text(self) -> &'static str {
        match self {
            Self::Empty => "Type the host's address, like 192.168.1.20:25600",
            Self::BadPort => "The port after the colon is a number from 1 to 65535",
            Self::BadCharacter => "The address has a character it cannot have (a space?)",
        }
    }
}

/// Reads `HOST`, `HOST:PORT`, `[V6]` or `[V6]:PORT`; returns the host part and the port (`default_port` when none is typed).
///
/// # Errors
/// See [`AddressError`].
pub fn parse_address(text: &str, default_port: u16) -> Result<(String, u16), AddressError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AddressError::Empty);
    }
    if text
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '@'))
    {
        return Err(AddressError::BadCharacter);
    }
    let port = |p: &str| {
        p.parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or(AddressError::BadPort)
    };
    if let Some(rest) = text.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or(AddressError::BadCharacter)?;
        if host.is_empty() {
            return Err(AddressError::Empty);
        }
        return match tail.strip_prefix(':') {
            Some(p) => Ok((host.to_owned(), port(p)?)),
            None if tail.is_empty() => Ok((host.to_owned(), default_port)),
            None => Err(AddressError::BadCharacter),
        };
    }
    match text.matches(':').count() {
        0 => Ok((text.to_owned(), default_port)),
        1 => {
            let (host, p) = text.split_once(':').unwrap_or((text, ""));
            if host.is_empty() {
                return Err(AddressError::Empty);
            }
            Ok((host.to_owned(), port(p)?))
        }
        // A bare IPv6 address without brackets: no port can be told apart.
        _ => Ok((text.to_owned(), default_port)),
    }
}

/// A failed or ended connection in words: "could not resolve", "refused: <reason>", "different version".
pub fn explain_end(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("cannot resolve") || lower.contains("has no address") {
        return "Could not resolve that address. Check how it is spelled and try again".to_owned();
    }
    if let Some(reason) = raw.strip_prefix("Refused: ") {
        let r = reason.to_ascii_lowercase();
        if r.contains("protocol") || r.contains("message formats") {
            return format!("Different version: {reason}");
        }
        return format!("Refused: {reason}");
    }
    if lower.contains("cannot open a udp socket") {
        return "Could not open a network connection on this PC".to_owned();
    }
    raw.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(a: u8, b: u8, c: u8, d: u8) -> Ipv4Addr {
        Ipv4Addr::new(a, b, c, d)
    }

    #[test]
    fn only_addresses_a_friend_can_use_are_kept() {
        let got = usable_lan(&[
            ip(127, 0, 0, 1),
            ip(0, 0, 0, 0),
            ip(169, 254, 3, 4),
            ip(192, 168, 1, 20),
            ip(192, 168, 1, 20),
            ip(10, 8, 0, 2),
            ip(255, 255, 255, 255),
        ]);
        assert_eq!(got, [ip(192, 168, 1, 20), ip(10, 8, 0, 2)]);
    }

    #[test]
    fn the_join_line_lists_address_and_port() {
        let l = join_line(&[ip(192, 168, 1, 20), ip(10, 8, 0, 2)], 25600);
        assert_eq!(
            l,
            "Friends on your network join with 192.168.1.20:25600 or 10.8.0.2:25600"
        );
        assert!(join_line(&[], 25600).contains("25600"));
        assert!(internet_note(27000).contains("27000"));
        assert_eq!(
            banner_line(&[ip(1, 2, 3, 4), ip(5, 6, 7, 8), ip(9, 9, 9, 9)], 25600),
            "Hosting. Others join at 1.2.3.4:25600 or 5.6.7.8:25600"
        );
        assert_eq!(banner_line(&[], 25600), "Hosting on UDP port 25600");
    }

    #[test]
    fn addresses_parse() {
        assert_eq!(
            parse_address("10.0.0.5", 25600),
            Ok(("10.0.0.5".into(), 25600))
        );
        assert_eq!(
            parse_address(" host.example:3000 ", 1),
            Ok(("host.example".into(), 3000))
        );
        assert_eq!(parse_address("[::1]:27000", 1), Ok(("::1".into(), 27000)));
        assert_eq!(parse_address("[::1]", 9), Ok(("::1".into(), 9)));
        assert_eq!(parse_address("fe80::1", 9), Ok(("fe80::1".into(), 9)));
        assert_eq!(parse_address("", 9), Err(AddressError::Empty));
        assert_eq!(parse_address("a:0", 9), Err(AddressError::BadPort));
        assert_eq!(parse_address("a:99999", 9), Err(AddressError::BadPort));
        assert_eq!(parse_address("a:", 9), Err(AddressError::BadPort));
        assert_eq!(parse_address("a b", 9), Err(AddressError::BadCharacter));
        assert_eq!(parse_address(":25600", 9), Err(AddressError::Empty));
    }

    #[test]
    fn endings_are_told_in_words() {
        assert!(
            explain_end("--connect: cannot resolve \"x:1\": nope").starts_with("Could not resolve")
        );
        assert_eq!(
            explain_end("Refused: the server is full"),
            "Refused: the server is full"
        );
        assert!(
            explain_end(
                "Refused: the server is newer (protocol 3, this build speaks 2): update this game"
            )
            .starts_with("Different version: ")
        );
        assert_eq!(
            explain_end("Connection lost: timed out"),
            "Connection lost: timed out"
        );
    }
}
