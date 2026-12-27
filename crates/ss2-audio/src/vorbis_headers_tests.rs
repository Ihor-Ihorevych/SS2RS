//! Tests of the look through the Vorbis headers. The files are the hand-made ones of `testdata/audio`, taken apart and put together
//! again with numbers that lie.

use std::io::Cursor;

use ogg::reading::PacketReader;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};

use super::*;
use crate::decode::{decode, probe};
use crate::stream::OggDecoder;

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audio")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The three headers of a fixture.
fn headers(name: &str) -> [Vec<u8>; 3] {
    let file = fixture(name);
    let mut packets = PacketReader::new(Cursor::new(file.as_slice()));
    std::array::from_fn(|_| packets.read_packet_expected().unwrap().data)
}

/// An Ogg file of these headers, with checksums that are right.
fn file(headers: [Vec<u8>; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut writer = PacketWriter::new(&mut out);
    for (i, packet) in headers.into_iter().enumerate() {
        let end = if i == 2 {
            PacketWriteEndInfo::EndStream
        } else {
            PacketWriteEndInfo::EndPage
        };
        writer
            .write_packet(packet.into_boxed_slice(), 7, end, 0)
            .unwrap();
    }
    out
}

fn refused_everywhere(what: &str, headers: [Vec<u8>; 3]) {
    let bytes = file(headers);
    assert!(probe(&bytes).is_err(), "{what}: probe");
    assert!(decode(&bytes).is_err(), "{what}: decode");
    assert!(
        OggDecoder::open(Box::new(Cursor::new(bytes))).is_err(),
        "{what}: the music's decoder"
    );
}

/// Writes numbers as Vorbis packs them.
#[derive(Default)]
struct Pack {
    bytes: Vec<u8>,
    used: u32,
}

impl Pack {
    fn put(mut self, value: u32, count: u32) -> Self {
        for i in 0..count {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= ((value >> i & 1) as u8) << (self.used % 8);
            self.used += 1;
        }
        self
    }
}

/// A setup header whose first codebook is `dimensions` by `entries`, all entries of one length, with the lookup `lookup`.
fn setup(dimensions: u32, entries: u32, length: u32, lookup: u32) -> Vec<u8> {
    let run = u32::BITS - entries.leading_zeros();
    let pack = Pack::default()
        .put(0, 8)
        .put(0x56_4342, 24)
        .put(dimensions, 16)
        .put(entries, 24)
        .put(1, 1)
        .put(length - 1, 5)
        .put(entries, run)
        .put(lookup, 4);
    let mut out = b"\x05vorbis".to_vec();
    out.extend(pack.bytes);
    out.extend([0; 64]);
    out
}

#[test]
fn the_hand_made_files_pass() {
    for name in ["vorbis_mono.ogg", "vorbis_stereo.ogg"] {
        check(&mut Cursor::new(fixture(name))).unwrap();
        let bytes = file(headers(name));
        check(&mut Cursor::new(bytes.as_slice())).unwrap();
        assert!(probe(&bytes).is_ok(), "{name}");
    }
}

/// The decoder asked for 48 GB, for 4 GB and for 2 TB; the last ended the program, and on Linux the first did too.
#[test]
fn numbers_that_lie_are_refused_and_nothing_is_reserved_for_them() {
    let good = headers("vorbis_mono.ogg");
    let vendor = u32::from_le_bytes(good[1][7..11].try_into().unwrap()) as usize;
    let count_at = 11 + vendor;

    let mut comments = good.clone();
    comments[1][count_at..count_at + 4].copy_from_slice(&0x4000_0055u32.to_le_bytes());
    refused_everywhere("a billion comments", comments);

    let mut name = good.clone();
    name[1][7..11].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    refused_everywhere("a vendor of 4 GB", name);

    for (what, packet) in [
        ("terabytes of vectors", setup(65_535, 1 << 23, 23, 1)),
        ("the same as a full list", setup(65_535, 1 << 23, 23, 2)),
        ("vectors of nothing", setup(0, 2, 1, 1)),
        ("a tree of millions of leaves", setup(1, 1 << 23, 23, 0)),
    ] {
        let mut lying = good.clone();
        lying[2] = packet;
        refused_everywhere(what, lying);
    }
}

#[test]
fn a_header_cut_anywhere_is_refused() {
    let good = headers("vorbis_stereo.ogg");
    let vendor = u32::from_le_bytes(good[1][7..11].try_into().unwrap()) as usize;
    for cut in 0..11 + vendor + 4 {
        assert!(check_comments(&good[1][..cut]).is_err(), "{cut}");
    }
    // The codebooks fill the first part of the setup header; behind them the check does not look.
    let mut first_to_pass = None;
    for cut in 0..good[2].len() {
        let passes = check_setup(&good[2][..cut]).is_ok();
        assert!(passes || first_to_pass.is_none(), "{cut}");
        if passes {
            first_to_pass.get_or_insert(cut);
        }
    }
    assert!(first_to_pass.is_some_and(|cut| cut > good[2].len() / 2));
}

#[test]
fn the_length_of_a_lookup_is_the_whole_root() {
    for (entries, dimensions, root) in [
        (1025, 10, 2),
        (1023, 10, 1),
        (3125, 5, 5),
        (3124, 5, 4),
        (6561, 8, 3),
        (1, 1, 1),
        (0, 4, 0),
        (0xFF_FFFF, 1, 0xFF_FFFF),
        (0xFF_FFFF, 65_535, 1),
    ] {
        assert_eq!(
            lookup1_values(entries, dimensions),
            root,
            "{entries}, {dimensions}"
        );
    }
}
