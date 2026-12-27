//! Looks through the headers of an Ogg Vorbis file before the decoder reads them (T06-070).
//!
//! The decoder crate reserves the memory a header *says* its lists need before it reads them. A file of a few hundred bytes can so
//! ask for terabytes, and the program ends at once: a failed allocation is no panic that could be caught. This walks the two
//! headers that hold lists (the comments and the setup's codebooks, after the public Vorbis I specification) and refuses what the
//! packet cannot hold, or what no encoder writes.

use std::io::{Read, Seek};

use ogg::reading::PacketReader;
use ss2_core::{Error, Result};

/// The most entries of all codebooks together. An encoder writes some ten thousand.
const MAX_ENTRIES: u64 = 1 << 20;
/// The most numbers in the vectors of all codebooks together.
const MAX_VALUES: u64 = 1 << 23;
/// The packet type and the word "vorbis" that begin every header.
const PREFIX: usize = 7;

fn bad<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::invalid("ogg", why.into()))
}

/// Reads the headers `source` begins with. Its position afterwards is anywhere.
///
/// # Errors
/// Not an Ogg file, a file that ends in its headers, or a header that promises more than it holds.
pub(crate) fn check<T: Read + Seek>(source: &mut T) -> Result<()> {
    let mut packets = PacketReader::new(source);
    let mut serial = None;
    let mut next = || -> Result<Vec<u8>> {
        loop {
            let packet = packets
                .read_packet_expected()
                .map_err(|e| Error::invalid("ogg", format!("not a readable Ogg stream: {e}")))?;
            // The decoder, too, takes the stream of the first packet and passes over the others.
            if *serial.get_or_insert(packet.stream_serial()) == packet.stream_serial() {
                return Ok(packet.data);
            }
        }
    };
    let _identification = next()?;
    check_comments(&next()?)?;
    check_setup(&next()?)
}

/// A length of 32 bits at the front of `rest`, which must hold that many times `unit` bytes after it.
fn take_length(rest: &mut &[u8], unit: usize) -> Result<usize> {
    let Some((length, after)) = rest.split_first_chunk::<4>() else {
        return bad("the comment header ends too early");
    };
    let length = u32::from_le_bytes(*length) as usize;
    if length > after.len() / unit {
        return bad("the comment header promises more than it holds");
    }
    *rest = after;
    Ok(length)
}

fn check_comments(packet: &[u8]) -> Result<()> {
    let mut rest = packet.get(PREFIX..).unwrap_or_default();
    let vendor = take_length(&mut rest, 1)?;
    rest = &rest[vendor..];
    // Every comment has a length of four bytes.
    for _ in 0..take_length(&mut rest, 4)? {
        let comment = take_length(&mut rest, 1)?;
        rest = &rest[comment..];
    }
    Ok(())
}

/// Vorbis packs its numbers from the lowest bit of the first byte upwards.
struct Bits<'a> {
    bytes: &'a [u8],
    /// The next bit.
    at: u64,
}

impl Bits<'_> {
    fn skip(&mut self, count: u64) -> Result<()> {
        let at = self.at.saturating_add(count);
        if at > self.bytes.len() as u64 * 8 {
            return bad("the setup header ends too early");
        }
        self.at = at;
        Ok(())
    }

    /// The next `count` (at most 32) bits.
    fn take(&mut self, count: u32) -> Result<u32> {
        let from = self.at;
        self.skip(u64::from(count))?;
        Ok((0..count).fold(0, |value, i| {
            let bit = from + u64::from(i);
            let byte = self.bytes[(bit / 8) as usize];
            value | u32::from(byte >> (bit % 8) & 1) << i
        }))
    }
}

/// The largest whole number whose `dimensions`th power is at most `entries`: how many numbers a lookup of type 1 lists.
fn lookup1_values(entries: u32, dimensions: u32) -> u64 {
    let fits = |base: u64| {
        let mut power = 1u64;
        (0..dimensions).all(|_| {
            power = power.saturating_mul(base);
            power <= u64::from(entries)
        })
    };
    let (mut low, mut high) = (0, u64::from(entries) + 1);
    // `low` fits and `high` does not (for at least one dimension); a power of 0 or 1 needs no more than one round.
    while high - low > 1 {
        let middle = u64::midpoint(low, high);
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

fn check_setup(packet: &[u8]) -> Result<()> {
    let mut bits = Bits {
        bytes: packet.get(PREFIX..).unwrap_or_default(),
        at: 0,
    };
    let (mut all_entries, mut all_values) = (0, 0);
    for _ in 0..=bits.take(8)? {
        if bits.take(24)? != 0x56_4342 {
            return bad("a codebook does not begin with its mark");
        }
        let dimensions = bits.take(16)?;
        let entries = bits.take(24)?;
        all_entries += u64::from(entries);
        if all_entries > MAX_ENTRIES {
            return bad("the codebooks have too many entries");
        }
        if bits.take(1)? == 0 {
            let sparse = bits.take(1)? == 1;
            for _ in 0..entries {
                if !sparse || bits.take(1)? == 1 {
                    bits.skip(5)?;
                }
            }
        } else {
            bits.skip(5)?;
            let mut done = 0;
            while done < entries {
                let left = entries - done;
                let run = bits.take(u32::BITS - left.leading_zeros())?;
                if run > left {
                    return bad("a codebook lists more lengths than entries");
                }
                done += run;
            }
        }
        let lookup = bits.take(4)?;
        if lookup == 0 {
            continue;
        }
        all_values += u64::from(entries) * u64::from(dimensions);
        if dimensions == 0 || all_values > MAX_VALUES {
            return bad(format!(
                "a codebook of {entries} vectors of {dimensions} numbers"
            ));
        }
        bits.skip(64)?;
        let width = u64::from(bits.take(4)?) + 1;
        bits.skip(1)?;
        let listed = match lookup {
            1 => lookup1_values(entries, dimensions),
            2 => u64::from(entries) * u64::from(dimensions),
            other => return bad(format!("a codebook with a lookup of type {other}")),
        };
        bits.skip(listed * width)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "vorbis_headers_tests.rs"]
mod tests;
