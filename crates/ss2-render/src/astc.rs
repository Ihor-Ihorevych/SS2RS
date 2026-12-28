//! The game's opaque textures for a GPU that cannot read them as they are (T04-176).
//!
//! A phone's GPU has no BC1 (see [`crate::bc`]), but nearly every one reads ASTC. A BC1 block without a transparent texel is two
//! end colours and, for each of the 16 texels, one of the four (or three) steps between them. An ASTC block of 4 x 4 texels can
//! say just that, so a block is rewritten and not compressed anew: the end colours stay as they are, half of the way between them
//! stays half, and a third becomes 21/64. No texel is off by more than two steps of 255. It takes a quarter of the memory of the
//! unpacked texture, and no search, so it is quicker than unpacking.
//!
//! What is written, by the public definition of ASTC (Khronos Data Format Specification, "ASTC Compressed Texture Image
//! Formats"): one partition, a grid of 4 x 4 weights in one plane, the end point mode "LDR RGB, direct" with eight bits a value.
//!
//! BC2 and BC3 have an alpha of their own with 16 or 8 steps in a block. Beside the colour, ASTC has room for four, which shows in a
//! soft edge, so those are still unpacked.

use ss2_render_api::scene_data::{TexelFormat, TextureData};

/// The environment variable that keeps the renderer from ASTC (`1`): the textures are unpacked, as on a GPU that has neither.
pub(crate) const NO_ASTC_ENV: &str = "SS2_NO_ASTC";

/// The block modes: 4 x 4 weights, one plane, a weight of 0 to 3 or of 0 to 2.
const FOUR_STEPS: u128 = 0x042;
const THREE_STEPS: u128 = 0x051;
/// The end point mode "LDR RGB, direct", from bit 13 on; one partition is a zero in the two bits before it.
const RGB_DIRECT: u128 = 8 << 13;

/// The bits of five values of 0 to 2 (the first one counts 1, the next 3, 9, 27, 81): the inverse of [`trits`].
const TRITS: [u8; 243] = {
    let mut table = [0u8; 243];
    let mut bits = 256;
    // Some have two spellings: the lower one stays, which is what a group that is cut short needs.
    while bits > 0 {
        bits -= 1;
        let t = trits(bits);
        table[t[0] + 3 * t[1] + 9 * t[2] + 27 * t[3] + 81 * t[4]] = bits as u8;
    }
    table
};

/// The five values of 0 to 2 that eight bits stand for (the table "Trit unpacking" of the definition).
const fn trits(t: usize) -> [usize; 5] {
    let (c, t4, t3);
    if (t >> 2) & 7 == 7 {
        c = ((t >> 5) & 7) << 2 | t & 3;
        (t4, t3) = (2, 2);
    } else {
        c = t & 31;
        if (t >> 5) & 3 == 3 {
            (t4, t3) = (2, (t >> 7) & 1);
        } else {
            (t4, t3) = ((t >> 7) & 1, (t >> 5) & 3);
        }
    }
    let (t2, t1, t0);
    if c & 3 == 3 {
        t2 = 2;
        t1 = (c >> 4) & 1;
        t0 = ((c >> 3) & 1) << 1 | ((c >> 2) & 1) & !((c >> 3) & 1);
    } else if (c >> 2) & 3 == 3 {
        (t2, t1) = (2, 2);
        t0 = c & 3;
    } else {
        t2 = (c >> 4) & 1;
        t1 = (c >> 2) & 3;
        t0 = ((c >> 1) & 1) << 1 | (c & 1) & !((c >> 1) & 1);
    }
    [t0, t1, t2, t3, t4]
}

/// One BC1 block as an ASTC block, `None` when a texel of it is transparent.
fn block(bc: &[u8; 8]) -> Option<[u8; 16]> {
    let c0 = u16::from_le_bytes([bc[0], bc[1]]);
    let c1 = u16::from_le_bytes([bc[2], bc[3]]);
    let steps = u32::from_le_bytes([bc[4], bc[5], bc[6], bc[7]]);
    let (a, b) = (crate::bc::rgb565(c0), crate::bc::rgb565(c1));
    let sum = |c: [u8; 3]| c.iter().map(|v| u32::from(*v)).sum::<u32>();
    // The end point with the larger sum has to be the second one: the other order means something else.
    let turned = sum(b) < sum(a);
    let (from, to) = if turned { (b, a) } else { (a, b) };
    let (low, high) = (steps & 0x5555_5555, (steps >> 1) & 0x5555_5555);
    let (mode, weights) = if c0 > c1 {
        // BC1 counts 0 and 1 for the ends, 2 and 3 for what lies between; ASTC goes from one end to the other.
        let weights = (low << 1) | (low ^ high);
        (FOUR_STEPS, if turned { !weights } else { weights })
    } else {
        if low & high != 0 {
            return None;
        }
        let mut groups = [0usize; 4];
        for texel in (0..16).rev() {
            let weight = [0, 2, 1, 0][((steps >> (2 * texel)) & 3) as usize];
            let weight = if turned { 2 - weight } else { weight };
            groups[texel / 5] = groups[texel / 5] * 3 + weight;
        }
        // Five values in eight bits; of the last one's only the two that are not zero.
        let bits = groups.map(|g| u32::from(TRITS[g]));
        let weights = bits[0] | bits[1] << 8 | bits[2] << 16 | bits[3] << 24;
        (THREE_STEPS, weights)
    };
    let mut out = mode | RGB_DIRECT;
    for (i, (from, to)) in from.into_iter().zip(to).enumerate() {
        out |= u128::from(from) << (17 + 16 * i) | u128::from(to) << (25 + 16 * i);
    }
    // The weights lie at the other end, back to front.
    out |= u128::from(weights.reverse_bits()) << 96;
    Some(out.to_le_bytes())
}

/// The levels of a BC1 `texture` as ASTC blocks of 4 x 4 texels. `None` when it is of another format, its sides are no multiple
/// of four, or a texel of it is transparent.
pub(crate) fn from_bc1(texture: &TextureData) -> Option<Vec<Vec<u8>>> {
    if texture.format != TexelFormat::Bc1
        || !texture.width.is_multiple_of(4)
        || !texture.height.is_multiple_of(4)
    {
        return None;
    }
    texture
        .mips
        .iter()
        .map(|level| {
            let mut out = Vec::with_capacity(level.len() * 2);
            for bc in level.as_chunks::<8>().0 {
                out.extend_from_slice(&block(bc)?);
            }
            Some(out)
        })
        .collect()
}

#[cfg(test)]
#[path = "astc_tests.rs"]
pub(crate) mod tests;
