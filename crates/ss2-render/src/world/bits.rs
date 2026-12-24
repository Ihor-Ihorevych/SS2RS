//! A map keyed by the exact bits of numbers the renderer made itself (matrices, boxes, handles).
//!
//! [`super::WorldGpu::set_world`] looks up every placement of the level several times, in every frame in which something
//! moves with the world. The standard hasher is made to stand keys chosen by an attacker; these are not, and a
//! multiply for every eight bytes finds them as well for a fraction of the time (T03-046).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A [`HashMap`] for such keys. No result may depend on its order, as with the standard one.
pub(super) type BitsMap<K, V> = HashMap<K, V, BuildHasherDefault<BitsHasher>>;

/// See the module.
#[derive(Default)]
pub(super) struct BitsHasher(u64);

impl BitsHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for BitsHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.add(u64::from_le_bytes(*w));
        }
        if !rest.is_empty() {
            let mut last = [0; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(last));
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.add(u64::from(n));
    }

    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    fn finish(&self) -> u64 {
        // The multiply leaves the low bits, which pick the bucket, the least mixed.
        (self.0 ^ (self.0 >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (self.0 >> 29)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::hash::Hash;

    /// Placements a metre apart, as a level's are: their matrices differ in a few high bits only.
    #[test]
    fn matrices_that_differ_in_one_place_do_not_share_buckets() {
        let hash = |x: f32, z: f32| {
            let mut m = [0f32; 16];
            (m[0], m[5], m[10], m[15]) = (1.0, 1.0, 1.0, 1.0);
            (m[12], m[14]) = (x, z);
            let mut h = BitsHasher::default();
            m.map(f32::to_bits).hash(&mut h);
            h.finish()
        };
        let all: Vec<u64> = (0..64)
            .flat_map(|x| (0..64).map(move |z| hash(x as f32, z as f32)))
            .collect();
        let whole: BTreeSet<u64> = all.iter().copied().collect();
        assert_eq!(whole.len(), all.len());
        // 4096 keys in 8192 buckets: a random hash fills some 3200 of them.
        let buckets: BTreeSet<u64> = all.iter().map(|h| h % 8192).collect();
        assert!(buckets.len() > 2800, "{}", buckets.len());
        let tops: BTreeSet<u64> = all.iter().map(|h| h >> 57).collect();
        assert!(tops.len() > 100, "{}", tops.len());
    }
}
