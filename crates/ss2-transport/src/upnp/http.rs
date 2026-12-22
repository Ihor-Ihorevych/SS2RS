//! A small HTTP/1.1 client for the router's description and control pages. What a router sends is not trusted: the
//! connection, the whole exchange and the size of the answer are bounded, and a bad answer is an error, never a panic.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::{Duration, Instant};

/// The most bytes of an answer that are read (head and body).
pub(super) const MAX_RESPONSE: usize = 64 * 1024;
/// The longest URL that is accepted.
const MAX_URL: usize = 512;
/// The most chunks of a chunked body that are read.
const MAX_CHUNKS: usize = 256;

/// An `http://IPV4[:PORT]/PATH` address. Only literal IPv4 addresses are accepted: a name would have to be looked up, and
/// the answer of a lookup is not what the router said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Url {
    pub(super) addr: SocketAddrV4,
    pub(super) path: String,
}

fn path_ok(path: &str) -> bool {
    path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic())
}

/// Reads an absolute `http://` URL; `None` for anything else (https, a name, a user name, a bad port, odd characters).
pub(super) fn parse_url(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.len() > MAX_URL {
        return None;
    }
    let head = text.get(..7)?;
    if !head.eq_ignore_ascii_case("http://") {
        return None;
    }
    let rest = &text[7..];
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p != 0)?),
        None => (authority, 80),
    };
    let ip: Ipv4Addr = host.parse().ok()?;
    let path = path.split('#').next().unwrap_or("/");
    path_ok(path).then(|| Url {
        addr: SocketAddrV4::new(ip, port),
        path: path.to_owned(),
    })
}

/// `reference` (a control or description URL out of a document `base` came in) as a URL **on the same host as `base`**; `None` when
/// it points elsewhere.
pub(super) fn resolve(base: &Url, reference: &str) -> Option<Url> {
    let reference = reference.trim();
    if reference.len() > MAX_URL {
        return None;
    }
    if reference.contains("://") {
        let url = parse_url(reference)?;
        return (url.addr.ip() == base.addr.ip()).then_some(url);
    }
    if reference.starts_with("//") {
        return None;
    }
    let path = if reference.starts_with('/') {
        reference.to_owned()
    } else {
        let dir = base.path.rsplit_once('/').map_or("", |(d, _)| d);
        format!("{dir}/{reference}")
    };
    let path = path.split('#').next().unwrap_or("/");
    path_ok(path).then(|| Url {
        addr: base.addr,
        path: path.to_owned(),
    })
}

/// What came back.
#[derive(Debug)]
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) body: Vec<u8>,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what.to_owned())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Decodes a chunked body; `Ok(None)` while the last chunk has not arrived.
fn dechunk(mut rest: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    for _ in 0..MAX_CHUNKS {
        let Some(eol) = find(rest, b"\r\n") else {
            return Ok(None);
        };
        let size_text = std::str::from_utf8(&rest[..eol]).map_err(|_| bad("chunk size"))?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| bad("chunk size"))?;
        rest = &rest[eol + 2..];
        if size == 0 {
            return Ok(Some(body));
        }
        if size > MAX_RESPONSE || rest.len() < size + 2 {
            return if size > MAX_RESPONSE {
                Err(bad("chunk too large"))
            } else {
                Ok(None)
            };
        }
        body.extend_from_slice(&rest[..size]);
        if body.len() > MAX_RESPONSE {
            return Err(bad("answer too large"));
        }
        rest = &rest[size + 2..];
    }
    Err(bad("too many chunks"))
}

/// Reads the answer in `buf`: `Ok(None)` while it is not complete (and `eof` is false).
pub(super) fn parse_response(buf: &[u8], eof: bool) -> io::Result<Option<Response>> {
    let Some(end) = find(buf, b"\r\n\r\n") else {
        return if eof {
            Err(bad("no end of head"))
        } else if buf.len() >= MAX_RESPONSE {
            Err(bad("head too large"))
        } else {
            Ok(None)
        };
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    if !parts.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err(bad("not HTTP"));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| bad("no status"))?;
    let mut length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse().map_err(|_| bad("content length"))?);
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            chunked = true;
        }
    }
    let body = &buf[end + 4..];
    if chunked {
        return Ok(dechunk(body)?.map(|body| Response { status, body }));
    }
    match length {
        Some(n) if n > MAX_RESPONSE => Err(bad("answer too large")),
        Some(n) if body.len() >= n => Ok(Some(Response {
            status,
            body: body[..n].to_vec(),
        })),
        _ if eof => Ok(Some(Response {
            status,
            body: body.to_vec(),
        })),
        _ => Ok(None),
    }
}

/// One request and its answer, all within `timeout`.
///
/// # Errors
/// The connection or the exchange failed or ran out of time, or the answer is not HTTP or is too large.
pub(super) fn request(
    to: SocketAddrV4,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> io::Result<Response> {
    let deadline = Instant::now() + timeout;
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(ErrorKind::TimedOut, "router too slow"))
    };
    let mut stream = TcpStream::connect_timeout(&SocketAddr::V4(to), left()?)?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {to}\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.set_write_timeout(Some(left()?))?;
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        stream.set_read_timeout(Some(left()?))?;
        let n = match stream.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(io::Error::new(ErrorKind::TimedOut, "router too slow"));
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_RESPONSE + 4096 {
            return Err(bad("answer too large"));
        }
        if let Some(r) = parse_response(&buf, n == 0)? {
            return Ok(r);
        }
        if n == 0 {
            return Err(bad("answer cut short"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_literal_http_addresses_only() {
        let u = parse_url("http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert_eq!(u.addr, "192.168.1.1:5000".parse().unwrap());
        assert_eq!(u.path, "/rootDesc.xml");
        assert_eq!(parse_url("http://10.0.0.1").unwrap().path, "/");
        assert_eq!(parse_url("HTTP://10.0.0.1:80/a#frag").unwrap().path, "/a");
        for bad in [
            "https://10.0.0.1/",
            "http://router.local/",
            "http://user@10.0.0.1/",
            "http://10.0.0.1:0/",
            "http://10.0.0.1:99999/",
            "http://10.0.0.1/a b",
            "http://10.0.0.1/a\r\nX: y",
            "ftp://10.0.0.1/",
            "http://",
            "",
            "ht",
        ] {
            assert_eq!(parse_url(bad), None, "{bad:?}");
        }
        assert_eq!(
            parse_url(&format!("http://10.0.0.1/{}", "a".repeat(600))),
            None
        );
    }

    #[test]
    fn a_reference_stays_on_the_host_it_came_from() {
        let base = parse_url("http://192.168.1.1:5000/desc/root.xml").unwrap();
        let same = |r: &str| resolve(&base, r).map(|u| (u.addr.to_string(), u.path));
        assert_eq!(
            same("/ctl/IP"),
            Some(("192.168.1.1:5000".into(), "/ctl/IP".into()))
        );
        assert_eq!(
            same("ctl"),
            Some(("192.168.1.1:5000".into(), "/desc/ctl".into()))
        );
        assert_eq!(
            same("http://192.168.1.1:49000/up"),
            Some(("192.168.1.1:49000".into(), "/up".into()))
        );
        assert_eq!(same("http://192.168.1.2/up"), None, "another host");
        assert_eq!(same("http://8.8.8.8/up"), None);
        assert_eq!(same("//8.8.8.8/up"), None);
        assert_eq!(same("https://192.168.1.1/up"), None);
        assert_eq!(same("/a b"), None);
    }

    #[test]
    fn answers_are_read_by_length_by_chunks_or_by_closing() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcdef", false)
            .unwrap()
            .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"abc"[..]));
        assert!(
            parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc", false)
                .unwrap()
                .is_none()
        );
        let r = parse_response(
            b"HTTP/1.1 500 X\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;ext\r\nde\r\n0\r\n\r\n",
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (500, &b"abcde"[..]));
        let r = parse_response(b"HTTP/1.0 200 OK\r\n\r\nrest", true)
            .unwrap()
            .unwrap();
        assert_eq!(r.body, b"rest");
    }

    #[test]
    fn malformed_answers_are_errors() {
        for bad in [
            &b"garbage\r\n\r\n"[..],
            b"HTTP/1.1 abc\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: nope\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n",
            b"",
        ] {
            assert!(parse_response(bad, true).is_err(), "{bad:?}");
        }
        // Head that never ends.
        assert!(parse_response(&vec![b'a'; MAX_RESPONSE], false).is_err());
        // Lots of tiny chunks.
        let mut many = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for _ in 0..(MAX_CHUNKS + 5) {
            many.extend_from_slice(b"1\r\na\r\n");
        }
        assert!(parse_response(&many, false).is_err());
    }
}
