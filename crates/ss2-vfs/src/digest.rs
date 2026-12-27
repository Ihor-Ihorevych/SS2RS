//! A small, fixed 64-bit digest (FNV-1a) for what must come out the same on every machine and in every build: the content
//! fingerprint of a mod (T13-006). It is not a security measure: it tells two honest players that they play with other files.

/// FNV-1a, 64 bit. The numbers are the published ones, so another build can reproduce a value.
pub(crate) struct Digest(u64);

impl Digest {
    pub(crate) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    /// Mix in `bytes` and a separator, so that `ab` + `c` and `a` + `bc` differ.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes.iter().chain(std::iter::once(&0xff)) {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// Mix in a number (little endian, always eight bytes).
    pub(crate) fn u64(&mut self, value: u64) {
        for byte in value.to_le_bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub(crate) fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_separator_keeps_neighbouring_names_apart() {
        let mut a = Digest::new();
        a.bytes(b"ab");
        a.bytes(b"c");
        let mut b = Digest::new();
        b.bytes(b"a");
        b.bytes(b"bc");
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn the_value_is_the_published_one() {
        // FNV-1a 64 of the single byte 0xff then nothing else is fixed by the algorithm; a change here breaks co-op between builds.
        let mut d = Digest::new();
        d.bytes(b"");
        assert_eq!(
            d.finish(),
            (0xcbf2_9ce4_8422_2325_u64 ^ 0xff).wrapping_mul(0x0000_0100_0000_01b3)
        );
    }
}
