//! What a texture is known by, so that a picture that is on the graphics card already is not sent again.

use std::hash::{Hash, Hasher};

use ss2_render_api::scene_data::TextureData;

/// What tells two textures apart: size, how it is read, how much there is of it, and a hash of the texels.
pub(super) type TextureKey = (u32, u32, [bool; 4], usize, u64);

/// Mix `block` into `lanes`: for lanes that differ, or for blocks that do, the answers differ too.
fn mix_texels(lanes: &mut [u64; 4], block: &[u8; 32]) {
    for (lane, word) in lanes.iter_mut().zip(block.as_chunks::<8>().0) {
        let mixed = (*lane ^ u64::from_le_bytes(*word)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        *lane = mixed.rotate_left(29);
    }
}

/// `level` brought down to 32 bytes, eight bytes at a time (T03-109): a level's pictures are hundreds of megabytes, and
/// the library's hasher takes a few of its bytes in the time of one of these blocks.
fn texel_lanes(level: &[u8]) -> [u64; 4] {
    let mut lanes = [
        0x243F_6A88_85A3_08D3,
        0x1319_8A2E_0370_7344,
        0xA409_3822_299F_31D0,
        0x082E_FA98_EC4E_6C89,
    ];
    let (blocks, rest) = level.as_chunks::<32>();
    for block in blocks {
        mix_texels(&mut lanes, block);
    }
    let mut last = [0; 32];
    last[..rest.len()].copy_from_slice(rest);
    mix_texels(&mut lanes, &last);
    lanes
}

/// The key of `texture`.
pub(super) fn of(texture: &TextureData) -> TextureKey {
    let mut hasher = std::hash::DefaultHasher::new();
    std::mem::discriminant(&texture.format).hash(&mut hasher);
    for level in &texture.mips {
        (level.len(), texel_lanes(level)).hash(&mut hasher);
    }
    (
        texture.width,
        texture.height,
        [
            texture.cube,
            texture.repeat_u,
            texture.repeat_v,
            texture.border,
        ],
        texture.mips.iter().map(Vec::len).sum(),
        hasher.finish(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block-compressed picture with a chain, of `side` by `side` texels.
    fn picture(side: usize) -> TextureData {
        let bytes = |n: usize| (0..n).map(|i| (i * 31 % 251) as u8).collect::<Vec<u8>>();
        TextureData {
            width: side as u32,
            height: side as u32,
            mips: vec![bytes(side * side), bytes(side * side / 4 + 5)],
            ..TextureData::solid([0; 4])
        }
    }

    #[test]
    fn a_picture_is_known_again_and_one_that_differs_in_a_byte_is_another() {
        let first = picture(64);
        let key = of(&first);
        assert_eq!(of(&first.clone()), key);
        // Every byte counts: in the four lanes, in the last block that is not whole, and in the smaller level.
        for (level, at) in [
            (0, 0),
            (0, 9),
            (0, 18),
            (0, 31),
            (0, 4095),
            (1, 0),
            (1, 1028),
        ] {
            for bit in [1, 128] {
                let mut other = first.clone();
                other.mips[level][at] ^= bit;
                assert_ne!(of(&other), key, "level {level}, byte {at}");
            }
        }
    }

    #[test]
    fn where_a_level_ends_and_how_it_is_read_count_too() {
        let first = picture(64);
        let mut moved = first.clone();
        let last = moved.mips[0].pop().unwrap();
        moved.mips[1].insert(0, last);
        assert_ne!(of(&moved), of(&first));
        let mut swapped = first.clone();
        swapped.mips[0].swap(0, 32);
        assert_ne!(of(&swapped), of(&first), "blocks in another order");
        let mut clamped = first.clone();
        clamped.repeat_u = false;
        assert_ne!(of(&clamped), of(&first));
    }
}
