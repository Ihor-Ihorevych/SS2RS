//! Byte-level snapshot deltas: XOR against a baseline, then zero-run-length encoding.
//!
//! The game's snapshot blob is opaque but laid out stably between ticks, so most bytes of a new
//! snapshot equal the same offset of the older one. The XOR of the two is then mostly zeros, which
//! the run-length coding squeezes to a few bytes per changed region.
//!
//! Format: `varint new_len`, then groups of `varint zero_run`, `varint literal_len`, literal bytes,
//! until `new_len` bytes are described. A baseline shorter than the new blob counts as zero-padded;
//! a longer one is cut.
//!
//! **What moved** ([`encode_moved`], T08-168): when somebody appears or dies, all that comes after them in the blob moves
//! by a record's length, and the plain delta above sends nearly all of it again. This one first says which pieces of the
//! baseline the new blob is made of, then codes the difference to those pieces laid end to end. Format: `varint pieces`, for
//! each `varint length` and `zigzag varint` of how far its start in the baseline is from the end of the piece before it, then
//! the plain delta.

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

/// The bytes that must agree for a piece of the baseline to be looked at, found by their hash.
const WINDOW: usize = 12;
/// A difference is the new blob's own (a changed number, not a move) when the bytes agree in place again this soon.
const LOOK_AHEAD: usize = 48;
/// The least agreement worth naming a piece for.
const MIN_PIECE: usize = 16;
/// How many places with the same hash are tried.
const MAX_TRIES: usize = 24;
/// After this many bytes found nowhere the search ends: the two blobs have little in common (another level).
const MAX_MISSES: usize = 4000;
/// The most pieces a delta may name.
const MAX_PIECES: usize = 4096;

/// Where each window of the baseline stands, by hash: the newest place, and for each place the one before it.
struct Places {
    newest: Vec<u32>,
    before: Vec<u32>,
    shift: u32,
}

const NOWHERE: u32 = u32::MAX;

impl Places {
    fn new(b: &[u8]) -> Self {
        let bits = (b.len().max(256) * 2).next_power_of_two().trailing_zeros();
        let mut places = Self {
            newest: vec![NOWHERE; 1 << bits],
            before: vec![NOWHERE; b.len()],
            shift: 64 - bits,
        };
        for at in 0..(b.len() + 1).saturating_sub(WINDOW) {
            if let Some(h) = places.hash(&b[at..at + WINDOW]) {
                places.before[at] = places.newest[h];
                places.newest[h] = at as u32;
            }
        }
        places
    }

    /// `None` for a window of one value: there are too many of those, and they say nothing of where they belong.
    fn hash(&self, w: &[u8]) -> Option<usize> {
        if w.iter().all(|x| *x == w[0]) {
            return None;
        }
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for x in w {
            h = (h ^ u64::from(*x)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Some((h.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> self.shift) as usize)
    }

    /// The place in `b` the bytes from `new[i..]` agree with longest, and for how long. Of two as long the one nearest to
    /// `near`.
    fn longest(&self, b: &[u8], new: &[u8], i: usize, near: usize) -> Option<(usize, usize)> {
        let mut at = self.newest[self.hash(new.get(i..i + WINDOW)?)?];
        let mut best: Option<(usize, usize)> = None;
        for _ in 0..MAX_TRIES {
            if at == NOWHERE {
                break;
            }
            let from = at as usize;
            let long = agree(&b[from..], &new[i..]);
            if long >= MIN_PIECE
                && best.is_none_or(|(p, l)| {
                    long > l || long == l && from.abs_diff(near) < p.abs_diff(near)
                })
            {
                best = Some((from, long));
            }
            at = self.before[from];
        }
        best
    }
}

/// How many bytes `a` and `b` have in common from their start.
fn agree(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// The pieces of `baseline` that `new` is made of: how long each is and where in the baseline it starts.
fn pieces(baseline: &[u8], new: &[u8]) -> Vec<(usize, usize)> {
    let places = Places::new(baseline);
    let mut out = Vec::new();
    // The piece being laid: where it starts in the new blob and in the baseline.
    let (mut start, mut from) = (0, 0);
    let (mut i, mut misses) = (0, 0);
    while i < new.len() && misses < MAX_MISSES {
        let here = from + (i - start);
        let rest = baseline.get(here..).unwrap_or(&[]);
        let same = agree(rest, &new[i..]);
        if same > 0 {
            i += same;
            continue;
        }
        // The next bytes in place.
        let ahead = (1..LOOK_AHEAD).find(|k| {
            rest.get(*k..k + WINDOW)
                .is_some_and(|r| new.get(i + k..i + k + WINDOW) == Some(r))
        });
        if let Some(k) = ahead {
            i += k;
        } else if out.len() + 2 < MAX_PIECES
            && let Some((at, long)) = places.longest(baseline, new, i, here)
        {
            out.push((i - start, from));
            (start, from) = (i, at);
            i += long;
        } else {
            i += 1;
            misses += 1;
        }
    }
    out.push((new.len() - start, from));
    out
}

/// The pieces laid end to end, zeros where one reaches past the baseline's end.
fn laid(baseline: &[u8], pieces: &[(usize, usize)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pieces.iter().map(|p| p.0).sum());
    for &(long, from) in pieces {
        let end = out.len() + long;
        let there = baseline.get(from..).unwrap_or(&[]);
        out.extend_from_slice(&there[..there.len().min(long)]);
        out.resize(end, 0);
    }
    out
}

/// Encodes `new` as a delta against the pieces of `baseline` it is made of (module docs).
pub fn encode_moved(baseline: &[u8], new: &[u8]) -> Vec<u8> {
    let pieces = pieces(baseline, new);
    let mut out = Vec::with_capacity(64);
    put_varint(&mut out, pieces.len());
    let mut end = 0_usize;
    for &(long, from) in &pieces {
        put_varint(&mut out, long);
        let ahead = from >= end;
        put_varint(&mut out, from.abs_diff(end) << 1 | usize::from(!ahead));
        end = from + long;
    }
    out.extend(encode_delta(&laid(baseline, &pieces), new));
    out
}

/// Rebuilds the blob from what [`encode_moved`] made against the same `baseline`. `None` for a malformed one.
pub fn apply_moved(baseline: &[u8], delta: &[u8]) -> Option<Vec<u8>> {
    let mut at = 0;
    let count = get_varint(delta, &mut at)?;
    if count > MAX_PIECES {
        return None;
    }
    let mut pieces = Vec::with_capacity(count);
    let (mut end, mut total) = (0_usize, 0_usize);
    for _ in 0..count {
        let long = get_varint(delta, &mut at)?;
        let step = get_varint(delta, &mut at)?;
        let from = if step & 1 == 0 {
            end.checked_add(step >> 1)?
        } else {
            end.checked_sub(step >> 1)?
        };
        total = total.checked_add(long)?;
        if total > MAX_BLOB || from > MAX_BLOB {
            return None;
        }
        end = from + long;
        pieces.push((long, from));
    }
    let new = apply_delta(&laid(baseline, &pieces), &delta[at..])?;
    (new.len() == total).then_some(new)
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

    fn moved(base: &[u8], new: &[u8]) -> usize {
        let d = encode_moved(base, new);
        assert_eq!(apply_moved(base, &d).as_deref(), Some(new));
        d.len()
    }

    /// `n` records of 40 bytes with their own ids, the changing numbers of tick `t` in some of them.
    fn crowd(ids: impl Iterator<Item = u32>, t: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for id in ids {
            let mix =
                |k: u32| (id.wrapping_mul(2_654_435_761) ^ k.wrapping_mul(40_503)).to_le_bytes();
            let start = out.len();
            for k in 0..10 {
                out.extend(mix(k));
            }
            if id % 5 == 0 {
                out[start + 8..start + 12].copy_from_slice(&(id * 1000 + t).to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn one_more_or_one_less_costs_a_record_and_not_all_that_follows() {
        let before = crowd(0..300, 1);
        let one_less = crowd((0..300).filter(|i| *i != 7), 2);
        let one_more = crowd((0..3).chain(900..901).chain(3..300), 2);
        let quiet = encode_delta(&before, &crowd(0..300, 2)).len();
        for new in [one_less, one_more] {
            let plain = encode_delta(&before, &new).len();
            let small = moved(&before, &new);
            assert!(plain > 8_000, "{plain}");
            assert!(small < quiet + 80, "{small}, {quiet} with nobody new");
        }
        // Nothing to gain costs next to nothing.
        assert!(moved(&before, &crowd(0..300, 2)) <= quiet + 4);
    }

    #[test]
    fn whatever_the_two_are_the_moved_one_round_trips() {
        moved(&[], &[]);
        moved(&[], &[1, 2, 3]);
        moved(&[1, 2, 3], &[]);
        let mut s = 99_u64;
        let mut next = |n: u64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % n) as usize
        };
        for _ in 0..300 {
            let a: Vec<u8> = (0..next(900)).map(|_| next(3) as u8).collect();
            // Cut up, laid in another order, with new bytes between.
            let mut b = Vec::new();
            for _ in 0..next(6) {
                let from = next(a.len() as u64 + 1);
                let to = (from + next(200)).min(a.len());
                b.extend_from_slice(&a[from..to]);
                b.extend((0..next(9)).map(|_| next(256) as u8));
            }
            moved(&a, &b);
        }
    }

    #[test]
    fn a_malformed_moved_one_is_none_not_a_panic() {
        let base = crowd(0..20, 1);
        let good = encode_moved(&base, &crowd(3..25, 2));
        for cut in 0..good.len() {
            assert_eq!(apply_moved(&base, &good[..cut]), None);
        }
        for k in 0..good.len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[k] ^= 1 << bit;
                let _ = apply_moved(&base, &bad);
            }
        }
        let huge = [1, 0xff, 0xff, 0xff, 0xff, 0x7f, 0, 0];
        assert_eq!(apply_moved(&base, &huge), None);
        assert_eq!(apply_moved(&base, &[0xff, 0xff, 0x7f]), None);
    }
}
