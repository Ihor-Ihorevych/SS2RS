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

/// T08-099: the line under the host's list of players: where others join, on this network and, when the router forwards
/// the port, over the internet.
pub fn invite_line(addrs: &[Ipv4Addr], port: u16, public: Option<(Ipv4Addr, u16)>) -> String {
    let near = banner_line(&addrs[..addrs.len().min(1)], port);
    match public {
        Some((a, port)) => format!("{near}, over the internet at {a}:{port}"),
        None => near,
    }
}

/// The note on playing over the internet.
pub fn internet_note(port: u16) -> String {
    format!("Over the internet: forward UDP port {port} on your router, or run: ngrok tcp {port}")
}

/// T08-087: the host asked the router to forward the port and is waiting for its answer.
pub fn router_searching_line(port: u16) -> String {
    format!("Asking the router to open UDP port {port}...")
}

/// T08-087: the router forwards the port: where friends over the internet join.
pub fn router_public_line(public: Ipv4Addr, port: u16) -> String {
    format!("Over the internet: {public}:{port}")
}

/// T08-087: the router would not or could not forward the port; `reason` is a plain sentence.
pub fn router_failed_line(reason: &str, port: u16) -> String {
    format!("The router did not open the port. {reason}. Or run: ngrok tcp {port}")
}

/// T08-087: the router's outside address is private or in `100.64.0.0/10` (carrier-grade NAT), so no forwarding can work.
pub fn router_shared_line(outside: Ipv4Addr, port: u16) -> String {
    format!(
        "The router's outside address {outside} is not a public one (your provider shares it), so a port cannot be forwarded.\nRun: ngrok tcp {port}  (docs/COOP.md)"
    )
}

/// What a tunnel's address starts with (T08-086): `tcp://0.tcp.eu.ngrok.io:12345`, as `ngrok tcp` prints it.
pub const TUNNEL_PREFIX: &str = "tcp://";

/// The `HOST:PORT` of a tunnel address, `None` for an ordinary one.
pub fn tunnel_target(text: &str) -> Option<&str> {
    let text = text.trim();
    let head = text.get(..TUNNEL_PREFIX.len())?;
    head.eq_ignore_ascii_case(TUNNEL_PREFIX)
        .then(|| &text[TUNNEL_PREFIX.len()..])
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
    /// Several colons that are not an IPv6 address (`a:b:c`).
    Malformed,
}

impl AddressError {
    /// The sentence for the player.
    pub fn text(self) -> &'static str {
        match self {
            Self::Empty => "Type the host's address, like 192.168.1.20:25600",
            Self::BadPort => "The port after the colon is a number from 1 to 65535",
            Self::BadCharacter => "The address has a character it cannot have (a space?)",
            Self::Malformed => {
                "That is not an address. Use HOST or HOST:PORT, like 192.168.1.20:25600"
            }
        }
    }
}

/// Reads `HOST`, `HOST:PORT`, `[V6]` or `[V6]:PORT`, or a tunnel's `tcp://HOST:PORT` (which needs its port); returns the host part and the port (`default_port` when none is typed).
///
/// # Errors
/// See [`AddressError`].
pub fn parse_address(text: &str, default_port: u16) -> Result<(String, u16), AddressError> {
    if let Some(target) = tunnel_target(text) {
        // A tunnel's port is never ours: 0, which no address has, stands for "none typed".
        return match parse_address(target, 0)? {
            (_, 0) => Err(AddressError::BadPort),
            found => Ok(found),
        };
    }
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
        // A bare IPv6 address without brackets: no port can be told apart. `a:b:c` is no address at all.
        _ if text.parse::<std::net::Ipv6Addr>().is_ok() => Ok((text.to_owned(), default_port)),
        _ => Err(AddressError::Malformed),
    }
}

/// T08-145: the port of a game to host could not be opened (another program has it, or the system does not allow it).
pub fn host_port_problem(port: u16) -> String {
    format!("Cannot host on port {port}: it is in use or not allowed. Choose another port.")
}

/// T08-145: the name of a host that was typed could not be found (`addr` as typed, with or without a port).
pub fn lookup_failed_text(addr: &str) -> String {
    let host = parse_address(addr, 0).map_or_else(|_| addr.trim().to_owned(), |(host, _)| host);
    format!("Cannot find {host}. Check the address.")
}

/// T08-145: whether the host's refusal `reason` is a plain wrong password. The lockout after too many of them ("too many
/// wrong passwords: try again in 30 seconds") mentions the same words and is not one: asking for the password again would only
/// be refused again.
pub fn is_wrong_password(reason: &str) -> bool {
    let r = reason.to_ascii_lowercase();
    r.contains("wrong password") && lockout_seconds(&r).is_none() && !r.contains("too many")
}

/// T08-145: the seconds a host's lockout of a client that guessed too many passwords asks it to wait, when `reason` is that
/// refusal. The words are the client's own (`ss2_net`'s `refusal_text`); the host sends only the number of milliseconds.
pub fn lockout_seconds(reason: &str) -> Option<u64> {
    let r = reason.to_ascii_lowercase();
    if !r.contains("too many wrong passwords") {
        return None;
    }
    let (_, tail) = r.split_once("try again in ")?;
    let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// T08-145: what the player reads when the host will not take passwords from this machine for `seconds` more.
pub fn locked_out_text(seconds: u64) -> String {
    if seconds == 1 {
        "Too many wrong passwords. Try again in 1 second.".to_owned()
    } else {
        format!("Too many wrong passwords. Try again in {seconds} seconds.")
    }
}

/// A failed or ended connection in words: "could not resolve", "refused: REASON", "different version".
pub fn explain_end(raw: &str) -> String {
    explain_end_with_mods(raw, &[])
}

/// [`explain_end`] for a game that has `own_mods` (display names) on, which a refusal over mods names (T13-006).
pub fn explain_end_with_mods(raw: &str, own_mods: &[String]) -> String {
    if raw.contains(MODS_REFUSED) {
        return mods_refused_text(raw, own_mods);
    }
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

/// T08-074: what the player reads when the host refused the join (`reason` is the host's sentence, `addr` what was typed).
pub fn refused_text(reason: &str, addr: &str) -> String {
    refused_text_with_mods(reason, addr, &[])
}

/// What the guest reads when the host refused because the mods differ (T13-006): which mods this game has on and what to do. The
/// refusal of a host of 0.1.5 or older does not come with its list ([`mods_facts`]), so the host is asked.
pub fn mods_differ_text(own_mods: &[String]) -> String {
    let own = if own_mods.is_empty() {
        "You have no mod on".to_owned()
    } else {
        format!("You have these mods on: {}", own_mods.join(", "))
    };
    format!(
        "Different mods: {own}, and the host plays with other ones (another mod, another version of one, or another order). Ask the host which mods are on, then pick the same ones, with the same files, on the SELECT MOD page of the main menu. If the host plays without mods, switch yours off"
    )
}

/// What [`mods_facts`] begins with: the guest's own sentence of the refusal, which the host's list follows.
const MODS_REFUSED: &str = "your mods do not match the server's";

/// Whether the host refused because the mods differ.
pub fn is_refused_for_mods(reason: &str) -> bool {
    reason.contains(MODS_REFUSED)
}

/// The reason of a refusal over mods when the host said which it plays with (T13-006b): `reason` itself when that tells nothing.
/// Each mod is its id, its display name and a digest of its files, in load order. [`refused_text_with_mods`] and
/// [`explain_end_with_mods`] make the player's sentence of it.
pub fn mods_facts(own: &[(String, String, u64)], hosts: &[(String, String, u64)]) -> String {
    let names = |mods: &[(String, String, u64)]| {
        let names: Vec<&str> = mods.iter().map(|m| m.1.as_str()).collect();
        if names.is_empty() {
            "no mods".to_owned()
        } else {
            names.join(", ")
        }
    };
    if !own.iter().map(|m| &m.0).eq(hosts.iter().map(|m| &m.0)) {
        return format!(
            "{MODS_REFUSED}: the host plays with {}, and you with {}. Pick the same ones in the same order on the SELECT MOD page of the main menu",
            names(hosts),
            names(own)
        );
    }
    let other: Vec<_> = (hosts.iter().zip(own).filter(|(h, o)| h.2 != o.2))
        .map(|(h, _)| h.clone())
        .collect();
    if other.is_empty() {
        return MODS_REFUSED.to_owned();
    }
    format!(
        "{MODS_REFUSED}: the host has other files than you of {}. Install the same version as the host",
        names(&other)
    )
}

/// The sentence of a refusal over mods: with what the host said ([`mods_facts`]), else [`mods_differ_text`].
fn mods_refused_text(reason: &str, own_mods: &[String]) -> String {
    match reason.split_once(MODS_REFUSED) {
        Some((_, facts)) if facts.starts_with(": ") => format!("Different mods{facts}"),
        _ => mods_differ_text(own_mods),
    }
}

/// [`refused_text`] for a game that has `own_mods` (display names, in load order) on.
pub fn refused_text_with_mods(reason: &str, addr: &str, own_mods: &[String]) -> String {
    // Ahead of the others: a mod may be called anything.
    if reason.contains(MODS_REFUSED) {
        return mods_refused_text(reason, own_mods);
    }
    let r = reason.to_ascii_lowercase();
    if let Some(seconds) = lockout_seconds(reason) {
        return locked_out_text(seconds);
    }
    let side = |what: &str, fix: &str| {
        let numbers = reason
            .split_once('(')
            .and_then(|(_, t)| t.split_once(')'))
            .map_or(String::new(), |(n, _)| format!(" ({n})"));
        format!("Different version: the host is {what}{numbers}. {fix}")
    };
    if r.contains("no answer") {
        format!("No answer from {addr}. Is the host running and the port open?")
    } else if r.contains("already using that name") {
        "That name is taken on this host. Pick another name and join again".to_owned()
    } else if r.contains("name cannot be used") {
        "That name cannot be used. Pick another name".to_owned()
    } else if r.contains("is full") {
        "The host is full. Try again when someone leaves".to_owned()
    } else if r.contains("is newer") {
        side("newer", "Update this game")
    } else if r.contains("is older") {
        side("older", "The host needs to update")
    } else if r.contains("message formats") {
        "Different version: the builds are not from the same source".to_owned()
    } else if r.contains("banned") {
        "You are banned from this host".to_owned()
    } else {
        format!("Refused: {reason}")
    }
}

/// Why a guest left whose file of the level holds other things than the host's (T08-191).
pub const ANOTHER_VERSION_OF_THE_LEVEL: &str = "another version of the level";

/// T08-074: what the player reads when an established connection ended (`reason` as the endpoint worded it).
pub fn lost_text(reason: &str) -> String {
    match reason {
        "the host stopped" => "The host stopped the game".to_owned(),
        "the recording is over" => "The recording is over".to_owned(),
        "the host stopped answering" => {
            "Lost the host: no answer for a minute. Check your network, then join again".to_owned()
        }
        "banned" => "You are banned from this host".to_owned(),
        "left" => "You left the game".to_owned(),
        ANOTHER_VERSION_OF_THE_LEVEL => {
            "This level is not the same in your copy of Serious Sam 2 and in the host's. You need the same patches of the game".to_owned()
        }
        _ => match reason.strip_prefix("kicked: ") {
            Some(why) => format!("The host removed you: {why}"),
            None => format!("Connection lost: {reason}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(a: u8, b: u8, c: u8, d: u8) -> Ipv4Addr {
        Ipv4Addr::new(a, b, c, d)
    }

    /// T13-006b: a refused guest reads which mods the host plays with, or of which he has another version.
    #[test]
    fn a_refusal_names_the_mods_that_differ() {
        let m = |id: &str, files| (id.to_lowercase(), id.to_owned(), files);
        let say = |own: &[_], hosts: &[_]| {
            let reason = mods_facts(own, hosts);
            let text = refused_text_with_mods(&reason, "10.0.0.2:25600", &["Ren".to_owned()]);
            assert_eq!(
                explain_end_with_mods(&format!("Refused: {reason}"), &["Ren".to_owned()]),
                text
            );
            text
        };
        assert_eq!(
            say(&[], &[m("Ren", 1), m("Banned", 2)]),
            "Different mods: the host plays with Ren, Banned, and you with no mods. Pick the same ones in the same order on the SELECT MOD page of the main menu"
        );
        assert!(
            say(&[m("Ren", 1)], &[]).contains("the host plays with no mods, and you with Ren.")
        );
        let order = say(&[m("A", 1), m("B", 2)], &[m("B", 2), m("A", 1)]);
        assert!(
            order.contains("the host plays with B, A, and you with A, B."),
            "{order}"
        );
        assert_eq!(
            say(&[m("A", 1), m("B", 2)], &[m("A", 1), m("B", 3)]),
            "Different mods: the host has other files than you of B. Install the same version as the host"
        );
        // Nothing told: as from an older host.
        assert_eq!(
            say(&[m("A", 1)], &[m("A", 1)]),
            mods_differ_text(&["Ren".to_owned()])
        );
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
    fn the_router_lines_say_what_happened() {
        let public = Ipv4Addr::new(203, 0, 113, 9);
        assert_eq!(
            router_public_line(public, 25600),
            "Over the internet: 203.0.113.9:25600"
        );
        assert!(router_searching_line(25600).contains("25600"));
        let failed = router_failed_line("No router answered", 25600);
        assert!(failed.contains("No router answered") && failed.contains("ngrok tcp 25600"));
        let shared = router_shared_line(Ipv4Addr::new(100, 64, 1, 2), 26000);
        assert!(shared.contains("100.64.1.2") && shared.contains("ngrok tcp 26000"));
        assert_eq!(shared.lines().count(), 2, "it fits the banner as two lines");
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
    fn a_tunnel_address_keeps_its_own_port() {
        let ngrok = "tcp://0.tcp.eu.ngrok.io:12345";
        assert_eq!(tunnel_target(ngrok), Some("0.tcp.eu.ngrok.io:12345"));
        assert_eq!(tunnel_target(" TCP://h:1 "), Some("h:1"));
        assert_eq!(tunnel_target("192.168.1.20:25600"), None);
        assert_eq!(tunnel_target("t\u{e9}l\u{e9}phone"), None);
        assert_eq!(
            parse_address(ngrok, 25600),
            Ok(("0.tcp.eu.ngrok.io".into(), 12345))
        );
        assert_eq!(parse_address("tcp://host", 9), Err(AddressError::BadPort));
        assert_eq!(parse_address("tcp://", 9), Err(AddressError::Empty));
        assert_eq!(
            parse_address("tcp://a/b:1", 9),
            Err(AddressError::BadCharacter)
        );
        assert_eq!(
            parse_address("http://a:1", 9),
            Err(AddressError::BadCharacter)
        );
        assert_eq!(
            parse_address("tcp://tcp://a:1", 9),
            Ok(("a".into(), 1)),
            "pasted twice over the prefix"
        );
    }

    #[test]
    fn malformed_addresses_are_told_at_once() {
        assert_eq!(parse_address("a:b:c", 9), Err(AddressError::Malformed));
        assert_eq!(parse_address("1:2:3:4", 9), Err(AddressError::Malformed));
        assert_eq!(parse_address("a:99999", 9), Err(AddressError::BadPort));
        assert_eq!(parse_address("   ", 9), Err(AddressError::Empty));
        // A host name is fine here; whether it resolves is known only when connecting.
        assert!(parse_address("my-pc.local", 9).is_ok());
        for e in [
            AddressError::Empty,
            AddressError::BadPort,
            AddressError::BadCharacter,
            AddressError::Malformed,
        ] {
            assert!(!e.text().is_empty());
        }
    }

    #[test]
    fn a_refusal_says_what_to_do() {
        let a = "10.0.0.5:25600";
        assert_eq!(
            refused_text("no answer from the host", a),
            "No answer from 10.0.0.5:25600. Is the host running and the port open?"
        );
        assert!(refused_text("the server is full", a).starts_with("The host is full"));
        assert!(refused_text("someone is already using that name", a).contains("name is taken"));
        let newer = refused_text(
            "the server is newer (protocol 0.3, this build speaks 0.2): update this game",
            a,
        );
        assert_eq!(
            newer,
            "Different version: the host is newer (protocol 0.3, this build speaks 0.2). Update this game"
        );
        let older = refused_text(
            "the server is older (protocol 0.1, this build speaks 0.2): the host needs to update",
            a,
        );
        assert!(older.contains("the host is older") && older.contains("host needs to update"));
        assert!(refused_text("the builds report the same protocol version but disagree about the message formats", a).starts_with("Different version"));
        assert_eq!(refused_text("odd", a), "Refused: odd");
        // T13-006: the mods the guest has on are named, with what to do about it.
        let mods = refused_text_with_mods(
            "your mods do not match the server's",
            a,
            &["Renovation".to_owned(), "Extra".to_owned()],
        );
        assert!(
            mods.starts_with("Different mods: You have these mods on: Renovation, Extra")
                && mods.contains("Ask the host which mods are on")
                && mods.contains("SELECT MOD page"),
            "{mods}"
        );
        assert!(
            refused_text("your mods do not match the server's", a).contains("You have no mod on")
        );
        // The join screen keeps the sentence as it is.
        assert_eq!(explain_end(&newer), newer);
    }

    #[test]
    fn a_lost_connection_says_who_ended_it() {
        assert_eq!(lost_text("the host stopped"), "The host stopped the game");
        assert!(lost_text("the host stopped answering").starts_with("Lost the host"));
        assert_eq!(lost_text("kicked: afk"), "The host removed you: afk");
        assert_eq!(lost_text("weird"), "Connection lost: weird");
    }

    #[test]
    fn endings_are_told_in_words() {
        assert!(
            explain_end("--connect: cannot resolve \"x:1\": nope").starts_with("Could not resolve")
        );
        assert_eq!(
            explain_end_with_mods(
                "Refused: your mods do not match the server's",
                &["Ren".to_owned()]
            ),
            mods_differ_text(&["Ren".to_owned()])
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

    /// T08-145: the lockout is not a plain wrong password, whatever words they share.
    #[test]
    fn the_lockout_is_told_apart_from_a_wrong_password() {
        let plain = refused_text("wrong password", "10.0.0.5:25600");
        assert!(is_wrong_password(&plain), "{plain}");
        assert!(is_wrong_password("wrong password"));
        // The words the client makes of the host's refusal (`refusal_text`), and what the banner makes of them.
        let locked = "too many wrong passwords: try again in 30 seconds";
        assert!(!is_wrong_password(locked));
        assert_eq!(lockout_seconds(locked), Some(30));
        assert_eq!(lockout_seconds("wrong password"), None);
        let shown = refused_text(locked, "10.0.0.5:25600");
        assert_eq!(shown, "Too many wrong passwords. Try again in 30 seconds.");
        assert!(!is_wrong_password(&shown), "{shown}");
        assert_eq!(lockout_seconds(&shown), Some(30));
        assert!(!is_wrong_password(
            "Refused: too many wrong passwords: try again in 5 seconds"
        ));
        assert_eq!(
            lockout_seconds("Refused: too many wrong passwords: try again in 5 seconds"),
            Some(5)
        );
        assert_eq!(
            locked_out_text(1),
            "Too many wrong passwords. Try again in 1 second."
        );
    }

    #[test]
    fn a_port_that_cannot_be_opened_and_a_name_that_is_not_found_say_what_to_do() {
        assert_eq!(
            host_port_problem(25601),
            "Cannot host on port 25601: it is in use or not allowed. Choose another port."
        );
        assert_eq!(
            lookup_failed_text("friend.example:25600"),
            "Cannot find friend.example. Check the address."
        );
        assert_eq!(
            lookup_failed_text("friend.example"),
            "Cannot find friend.example. Check the address."
        );
    }
}
