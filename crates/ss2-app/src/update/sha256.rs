//! SHA-256 (FIPS 180-4), to compare a download with the sum its release lists. Not for secrets.

use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

/// The round constants: the first 32 bits of the fractional parts of the cube roots of the first 64 primes.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// The first 32 bits of the fractional parts of the square roots of the first 8 primes.
const START: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

fn block(state: &mut [u32; 8], bytes: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (word, four) in w.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*four);
    }
    for i in 16..64 {
        let (a, b) = (w[i - 15], w[i - 2]);
        let low = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
        let high = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
        w[i] = w[i - 16]
            .wrapping_add(low)
            .wrapping_add(w[i - 7])
            .wrapping_add(high);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (k, w) in K.iter().zip(w) {
        let high = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let one = h
            .wrapping_add(high)
            .wrapping_add((e & f) ^ (!e & g))
            .wrapping_add(*k)
            .wrapping_add(w);
        let low = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let two = low.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        (h, g, f, e) = (g, f, e, d.wrapping_add(one));
        (d, c, b, a) = (c, b, a, one.wrapping_add(two));
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// The sum of everything `from` gives, in small hexadecimal letters.
fn of(mut from: impl Read) -> std::io::Result<String> {
    let mut state = START;
    let mut length = 0u64;
    let mut buffer = vec![0u8; 1 << 16];
    let mut rest: Vec<u8> = Vec::new();
    loop {
        let got = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(got) => got,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        length += got as u64;
        rest.extend_from_slice(&buffer[..got]);
        let (whole, _) = rest.as_chunks::<64>();
        whole.iter().for_each(|b| block(&mut state, b));
        let done = whole.len() * 64;
        rest.drain(..done);
    }
    rest.push(0x80);
    while rest.len() % 64 != 56 {
        rest.push(0);
    }
    rest.extend_from_slice(&(length * 8).to_be_bytes());
    let (whole, _) = rest.as_chunks::<64>();
    whole.iter().for_each(|b| block(&mut state, b));
    let mut text = String::with_capacity(64);
    for word in state {
        // Writing to a string cannot fail.
        let _ = write!(text, "{word:08x}");
    }
    Ok(text)
}

/// The sum of a file.
pub(crate) fn of_file(path: &Path) -> std::io::Result<String> {
    of(std::fs::File::open(path)?)
}

/// The sum a list in the format of `sha256sum` (`<sum>  <name>`, a `*` before the name of a binary file) has for `name`.
pub(crate) fn listed(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        let right = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        let file = file.trim();
        (right && file.strip_prefix('*').unwrap_or(file) == name).then(|| sum.to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of the standard, and lengths around the edges of a block.
    #[test]
    fn the_sums_are_those_of_the_standard() {
        let sum = |bytes: &[u8]| of(bytes).expect("a slice");
        assert_eq!(
            sum(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sum(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sum(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sum(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn a_list_gives_the_sum_of_exactly_the_file_asked_for() {
        let (a, b) = ("a".repeat(64), "B".repeat(64));
        let list =
            format!("{a}  ss2rs-0.2.0-android.apk\n{b} *ss2rs-0.2.0-x.zip\r\nshort  other.zip\n");
        assert_eq!(listed(&list, "ss2rs-0.2.0-android.apk"), Some(a));
        assert_eq!(
            listed(&list, "ss2rs-0.2.0-x.zip"),
            Some("b".repeat(64)),
            "small letters"
        );
        for name in ["other.zip", "0.2.0-x.zip", "ss2rs-0.2.0-x", ""] {
            assert_eq!(listed(&list, name), None, "{name}");
        }
    }
}
