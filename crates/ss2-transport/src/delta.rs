//! Byte-level snapshot deltas: XOR against a baseline, then zero-run-length encoding.
//!
//! The game's snapshot blob is opaque but laid out stably between ticks, so most bytes of a new
//! snapshot equal the same offset of the older one. The XOR of the two is then mostly zeros, which
//! the run-length coding squeezes to a few bytes per changed region.
//!
//! Format: `varint new_len`, then groups of `varint zero_run`, `varint literal_len`, literal bytes,
//! until `new_len` bytes are described. A baseline shorter than the new blob counts as zero-padded;
//! a longer one is cut.

/// The largest blob a delta may describe (what `MAX_FRAGMENTS` fragments can carry).
pub const MAX_BLOB: usize = crate::wire::MAX_FRAGMENTS * crate::wire::FRAGMENT_PAYLOAD;

/// A zero run shorter than this inside changed data is kept in the literal (ending the literal costs two bytes).
const MIN_GAP: usize = 4;

fn put_varint(out: &mut Vec<u8>, mut v: usize) {
    while v >= 0x80 {
        out.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get_varint(b: &[u8], at: &mut usize) -> Option<usize> {
    let mut v = 0usize;
    for shift in (0..35).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Encodes `new` as a delta against `baseline`.
pub fn encode_delta(baseline: &[u8], new: &[u8]) -> Vec<u8> {
    let x = |i: usize| new[i] ^ baseline.get(i).copied().unwrap_or(0);
    let mut out = Vec::with_capacity(64);
    put_varint(&mut out, new.len());
    let n = new.len();
    let mut i = 0;
    while i < n {
        let zero_start = i;
        while i < n && x(i) == 0 {
            i += 1;
        }
        let zeros = i - zero_start;
        if i == n {
            // Trailing zeros: one group with no literal ends the blob.
            put_varint(&mut out, zeros);
            put_varint(&mut out, 0);
            break;
        }
        // A literal runs until a zero run of MIN_GAP or more starts (or the end).
        let lit_start = i;
        let mut end = i;
        let mut j = i;
        while j < n {
            if x(j) != 0 {
                j += 1;
                end = j;
            } else {
                let z0 = j;
                while j < n && x(j) == 0 {
                    j += 1;
                }
                if j - z0 >= MIN_GAP || j == n {
                    break;
                }
            }
        }
        put_varint(&mut out, zeros);
        put_varint(&mut out, end - lit_start);
        for k in lit_start..end {
            out.push(x(k));
        }
        i = end;
    }
    out
}

/// Rebuilds the blob from `delta` and the same `baseline` it was made against. `None` for a malformed delta.
pub fn apply_delta(baseline: &[u8], delta: &[u8]) -> Option<Vec<u8>> {
    let mut at = 0;
    let n = get_varint(delta, &mut at)?;
    if n > MAX_BLOB {
        return None;
    }
    // A few bytes can describe a long zero run, so the size the delta claims is not trusted for the
    // allocation: the output grows as groups are validated (and stays within `MAX_BLOB`).
    let mut out = Vec::with_capacity(n.min(delta.len().saturating_mul(4)));
    while out.len() < n {
        let zeros = get_varint(delta, &mut at)?;
        let lits = get_varint(delta, &mut at)?;
        if zeros.checked_add(lits)? > n - out.len() {
            return None;
        }
        let lit = delta.get(at..at.checked_add(lits)?)?;
        at += lits;
        for _ in 0..zeros {
            let i = out.len();
            out.push(baseline.get(i).copied().unwrap_or(0));
        }
        for &b in lit {
            let i = out.len();
            out.push(b ^ baseline.get(i).copied().unwrap_or(0));
        }
    }
    (at == delta.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(base: &[u8], new: &[u8]) -> usize {
        let d = encode_delta(base, new);
        assert_eq!(apply_delta(base, &d).as_deref(), Some(new));
        d.len()
    }

    #[test]
    fn identical_blobs_are_a_few_bytes() {
        let b = vec![7u8; 20_000];
        assert!(roundtrip(&b, &b) <= 8);
    }

    #[test]
    fn different_lengths_and_empty_blobs_round_trip() {
        roundtrip(&[], &[]);
        roundtrip(&[], &[1, 2, 3]);
        roundtrip(&[1, 2, 3, 4, 5], &[]);
        roundtrip(&[1, 2, 3], &[1, 2, 3, 9, 9]);
        roundtrip(&[1, 2, 3, 4, 5, 6], &[1, 2, 3]);
        roundtrip(&[0; 10], &[0; 10]);
    }

    #[test]
    fn a_few_changes_cost_a_few_bytes_each() {
        let base: Vec<u8> = (0..20_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let mut new = base.clone();
        for k in 0..30usize {
            new[k * 600 + 5] ^= 0x55;
            new[k * 600 + 7] ^= 0x11;
        }
        let n = roundtrip(&base, &new);
        assert!(n < 300, "{n}");
    }

    #[test]
    fn random_pairs_round_trip() {
        let mut s = 12345u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for _ in 0..200 {
            let la = (next() % 300) as usize;
            let lb = (next() % 300) as usize;
            let a: Vec<u8> = (0..la).map(|_| (next() % 3) as u8).collect();
            let b: Vec<u8> = (0..lb).map(|_| (next() % 3) as u8).collect();
            roundtrip(&a, &b);
        }
    }

    #[test]
    fn malformed_deltas_are_none_not_a_panic() {
        assert_eq!(apply_delta(&[], &[]), None);
        assert_eq!(apply_delta(&[], &[5, 9, 9]), None);
        assert_eq!(
            apply_delta(&[], &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            None
        );
        assert_eq!(apply_delta(&[], &[2, 0, 5, 1]), None);
        // trailing junk
        let mut d = encode_delta(&[1], &[2]);
        d.push(0);
        assert_eq!(apply_delta(&[1], &d), None);
    }
}
