use super::*;

/// The 16 texels of an ASTC block, by the public definition: as much of it as [`block`] writes, and an error for the rest.
fn unpack(block: &[u8; 16]) -> [[u8; 3]; 16] {
    let bits = u128::from_le_bytes(*block);
    let at = |from: u32, count: u32| ((bits >> from) & ((1 << count) - 1)) as u32;
    // The 2D block mode with a width of B + 4 and a height of A + 2.
    assert_eq!(at(2, 2), 0, "that layout of the block mode");
    assert_eq!((at(7, 2), at(5, 2)), (0, 2), "a grid of 4 x 4");
    assert_eq!((at(9, 1), at(10, 1)), (0, 0), "low precision, one plane");
    assert_eq!(
        (at(11, 2), at(13, 4)),
        (0, 8),
        "one partition, LDR RGB direct"
    );
    let v: [u8; 6] = std::array::from_fn(|i| at(17 + 8 * i as u32, 8) as u8);
    let sum = |i: usize| u32::from(v[i]) + u32::from(v[i + 2]) + u32::from(v[i + 4]);
    assert!(sum(1) >= sum(0), "the other order means contracted blue");
    let weight_bit = |i: u32| at(127 - i, 1);
    let weights: [u32; 16] = match at(0, 2) << 1 | at(4, 1) {
        // R = 4: two bits a weight, spread over 0 to 64.
        0b100 => std::array::from_fn(|i| {
            let i = i as u32;
            [0, 21, 43, 64][(weight_bit(2 * i) | weight_bit(2 * i + 1) << 1) as usize]
        }),
        // R = 3: five weights of 0 to 2 in eight bits.
        0b011 => std::array::from_fn(|i| {
            let group = i as u32 / 5;
            let bits = (0..if group == 3 { 2 } else { 8 })
                .map(|b| weight_bit(8 * group + b) << b)
                .sum::<u32>();
            32 * trits(bits as usize)[i % 5] as u32
        }),
        other => panic!("weights of another range: {other:03b}"),
    };
    weights.map(|w| {
        std::array::from_fn(|c| {
            let (a, b) = (u32::from(v[2 * c]) * 257, u32::from(v[2 * c + 1]) * 257);
            let wide = (a * (64 - w) + b * w + 32) / 64;
            ((wide * 255 + 32767) / 65535) as u8
        })
    })
}

fn bc1(c0: u16, c1: u16, steps: u32) -> [u8; 8] {
    let (c0, c1, s) = (c0.to_le_bytes(), c1.to_le_bytes(), steps.to_le_bytes());
    [c0[0], c0[1], c1[0], c1[1], s[0], s[1], s[2], s[3]]
}

/// Numbers that look like chance and are the same every time.
pub(crate) fn numbers() -> impl Iterator<Item = u64> {
    let mut x = 0x9E37_79B9_7F4A_7C15_u64;
    std::iter::repeat_with(move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    })
}

/// A block of BC1 with chance in it and no transparent texel.
pub(crate) fn opaque(n: u64) -> [u8; 8] {
    let (c0, c1, mut steps) = (n as u16, (n >> 16) as u16, (n >> 32) as u32);
    if c0 <= c1 {
        // The transparent step becomes the one before it.
        steps &= !(steps & (steps >> 1) & 0x5555_5555);
    }
    bc1(c0, c1, steps)
}

fn worst(bc: &[u8; 8]) -> i32 {
    let ours = unpack(&block(bc).expect("no transparent texel"));
    let theirs = crate::bc::colour_block(bc, true);
    ours.iter()
        .zip(theirs)
        .flat_map(|(o, t)| (0..3).map(move |c| (i32::from(o[c]) - i32::from(t[c])).abs()))
        .max()
        .unwrap()
}

#[test]
fn a_block_keeps_its_colours() {
    let mut four = 0;
    for n in numbers().take(200_000) {
        let bc = opaque(n);
        let off = worst(&bc);
        if n as u16 > (n >> 16) as u16 {
            four += 1;
            assert!(off <= 2, "{off} off in {bc:02x?}");
        } else {
            assert!(off <= 1, "{off} off in {bc:02x?}");
        }
    }
    assert!((90_000..110_000).contains(&four), "{four}");
}

#[test]
fn both_ends_are_exact_whichever_is_the_brighter() {
    for (c0, c1) in [
        (0xFFFF, 0),
        (0xF800, 0x001F),
        (0x07E0, 0x001F),
        (0x8410, 0x8410),
    ] {
        for (a, b) in [(c0, c1), (c1, c0)] {
            assert_eq!(worst(&bc1(a, b, 0)), 0);
            assert_eq!(worst(&bc1(a, b, 0x5555_5555)), 0);
            assert_eq!(worst(&bc1(a, b, 0x1144_5410)), 0);
        }
    }
}

#[test]
fn a_transparent_texel_is_not_repacked() {
    // Three colours and a hole (the first is not the larger one), and the same steps with four colours.
    assert_eq!(block(&bc1(0, 0xFFFF, 3)), None);
    assert!(block(&bc1(0xFFFF, 0, 3)).is_some());
}

#[test]
fn every_group_of_five_has_its_bits() {
    for (n, bits) in TRITS.into_iter().enumerate() {
        let want = [n % 3, n / 3 % 3, n / 9 % 3, n / 27 % 3, n / 81];
        assert_eq!(trits(usize::from(bits)), want);
    }
    // A lone value has only two bits of the eight.
    assert_eq!(TRITS[..3], [0, 1, 2]);
}

#[test]
fn a_chain_and_a_cube_map_keep_their_levels() {
    let some: Vec<u8> = numbers().take(4 * 6).flat_map(opaque).collect();
    let mut texture = TextureData {
        width: 8,
        height: 8,
        format: TexelFormat::Bc1,
        mips: vec![some.clone(), some[..48].to_vec()],
        cube: true,
        repeat_u: false,
        repeat_v: false,
        border: false,
    };
    let repacked = from_bc1(&texture).unwrap();
    assert_eq!(repacked.len(), 2);
    assert_eq!((repacked[0].len(), repacked[1].len()), (384, 96));
    let sixth: [u8; 8] = some[40..48].try_into().unwrap();
    assert_eq!(repacked[1][80..], block(&sixth).unwrap());
    // What is not for this: another format, sides that are no multiple of four, a hole anywhere.
    let not = |change: fn(&mut TextureData)| {
        let mut t = texture.clone();
        change(&mut t);
        from_bc1(&t).is_none()
    };
    assert!(not(|t| t.format = TexelFormat::Bc3));
    assert!(not(|t| t.width = 6));
    texture.mips[1][..8].copy_from_slice(&bc1(0, 0xFFFF, 3));
    assert_eq!(from_bc1(&texture), None);
}
