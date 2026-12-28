//! Block-compressed textures on a GPU that cannot read them (T04-130).
//!
//! The game's textures are BC1/BC2/BC3 (DXT). Desktop GPUs sample them as they are; a mobile GPU (Mali,
//! Adreno, PowerVR) has no BC support and would fail to create the texture. Then the renderer decodes the
//! levels on the CPU and uploads RGBA8 with the same mip chain (the opaque ones go as ASTC where it has that:
//! [`crate::astc`]). That costs four to eight times the memory,
//! so the top levels of a big texture can be dropped (`max_side`).
//!
//! The decoder follows the public S3TC definition: two RGB565 end points and 2-bit indices (BC1), a 4-bit
//! alpha per texel in front of a BC1 colour block (BC2), an interpolated 8-bit alpha block in front of one
//! (BC3).

use ss2_render_api::scene_data::{TexelFormat, TextureData};

/// The environment variable that makes the renderer decode block-compressed textures even where the GPU could sample
/// them (`1`), the way a phone's GPU is served: for trying that path on a PC.
pub const NO_BC_ENV: &str = "SS2_NO_BC";
/// The environment variable that caps the side of a decoded texture (a power of two, 64 or more).
pub const MAX_SIDE_ENV: &str = "SS2_TEXTURE_MAX_SIDE";
/// The largest side kept of a texture decoded to RGBA8 when `SS2_TEXTURE_MAX_SIDE` does not say.
pub const DECODED_MAX_SIDE: u32 = 2048;

/// The environment variable that sets the budget, in MiB, for decoded textures (see [`side_for_budget`]).
pub const BUDGET_ENV: &str = "SS2_TEXTURE_BUDGET_MIB";
/// The budget for decoded textures when `SS2_TEXTURE_BUDGET_MIB` does not say: a jungle level takes about 290 MiB.
pub const DECODED_BUDGET_MIB: u64 = 384;

/// The budget in bytes from a value of [`BUDGET_ENV`] (a number of MiB, 32 or more) or the default.
pub(crate) fn budget_from(env: Option<&str>) -> u64 {
    env.and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v >= 32)
        .unwrap_or(DECODED_BUDGET_MIB)
        << 20
}

/// The side cap for the next decoded texture when `used` bytes are taken of `budget`: `max_side` while the budget holds,
/// then 512 and past one and a half times the budget 256, so that a big level gets blurrier textures instead of
/// running the phone out of memory (T04-130). Never raises `max_side`.
pub(crate) fn side_for_budget(max_side: u32, used: u64, budget: u64) -> u32 {
    let cap = if used >= budget + budget / 2 {
        256
    } else if used >= budget {
        512
    } else {
        max_side
    };
    cap.min(max_side)
}

/// What the textures uploaded to the world take on the GPU, by their sizes (an estimate: a driver may pad).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureMemory {
    /// Textures uploaded.
    pub textures: u32,
    /// Bytes of all of them, every mip level.
    pub bytes: u64,
    /// How many of them were block-compressed ones decoded to RGBA8 (the GPU has no block compression).
    pub decoded: u32,
    /// How many of them were block-compressed ones sent as ASTC, which such a GPU mostly has (T04-176).
    pub repacked: u32,
    /// Top mip levels left out of decoded textures to keep to the side cap.
    pub dropped_levels: u32,
    /// Top mip levels that were not sent at all: the texture detail option, the room the level's textures may take, a card
    /// that refused the bigger texture (T04-157).
    pub left_out_levels: u32,
    /// Textures sent smaller than the texture detail asks, for want of room or because the card refused the bigger one.
    pub shrunk: u32,
}

impl TextureMemory {
    pub(crate) fn add(&mut self, bytes: u64, decoded: bool, dropped_levels: u32) {
        self.textures += 1;
        self.bytes += bytes;
        self.decoded += u32::from(decoded);
        self.dropped_levels += dropped_levels;
    }

    /// A texture left `levels` top levels out; `shrunk` when that was more than the texture detail asks.
    pub(crate) fn left_out(&mut self, levels: u32, shrunk: bool) {
        self.left_out_levels += levels;
        self.shrunk += u32::from(shrunk);
    }

    /// One line for the log.
    pub fn summary(&self) -> String {
        format!(
            "{} textures, {:.1} MiB on the GPU ({} decoded from block compression, {} repacked as ASTC, {} top mip levels dropped, {} left out, {} made smaller than asked)",
            self.textures,
            self.bytes as f64 / (1024.0 * 1024.0),
            self.decoded,
            self.repacked,
            self.dropped_levels,
            self.left_out_levels,
            self.shrunk
        )
    }
}

/// Whether the device's block-compressed support is used: `native` is the adapter's feature, `env` the value of
/// `SS2_NO_BC`, or `SS2_NO_ASTC` for the feature ASTC (any value except empty, `0`, `false` or `no` turns it off, for testing the phone's path on a PC).
pub(crate) fn use_native_bc(native: bool, env: Option<&str>) -> bool {
    let forced_off = env.is_some_and(|v| {
        let v = v.trim().to_ascii_lowercase();
        !(v.is_empty() || v == "0" || v == "false" || v == "no")
    });
    native && !forced_off
}

/// The largest side kept for a decoded texture, from `SS2_TEXTURE_MAX_SIDE` (a power of two from 64 up) or `default`.
pub(crate) fn max_side_from(env: Option<&str>, default: u32) -> u32 {
    env.and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|v| *v >= 64)
        .map_or(default, u32::next_power_of_two)
}

pub(crate) fn rgb565(word: u16) -> [u8; 3] {
    let (r, g, b) = (
        u32::from(word >> 11) & 31,
        u32::from(word >> 5) & 63,
        u32::from(word) & 31,
    );
    [
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
    ]
}

fn mix(a: [u8; 3], b: [u8; 3], wa: u32, wb: u32) -> [u8; 3] {
    let total = wa + wb;
    std::array::from_fn(|i| {
        ((u32::from(a[i]) * wa + u32::from(b[i]) * wb + total / 2) / total) as u8
    })
}

/// The 16 texels of a BC1 colour block (row-major); `punch` is BC1's one-bit alpha (BC2 and BC3 always use four colours).
pub(crate) fn colour_block(block: &[u8], punch: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (a, b) = (rgb565(c0), rgb565(c1));
    let four = c0 > c1 || !punch;
    let palette: [[u8; 4]; 4] = if four {
        let (m0, m1) = (mix(a, b, 2, 1), mix(a, b, 1, 2));
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            [m0[0], m0[1], m0[2], 255],
            [m1[0], m1[1], m1[2], 255],
        ]
    } else {
        let m = mix(a, b, 1, 1);
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            [m[0], m[1], m[2], 255],
            [0, 0, 0, 0],
        ]
    };
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    std::array::from_fn(|i| palette[((bits >> (2 * i)) & 3) as usize])
}

/// The 16 alpha values of a BC3 alpha block.
fn alpha_block(block: &[u8]) -> [u8; 16] {
    let (a0, a1) = (u32::from(block[0]), u32::from(block[1]));
    let mut table = [0u32; 8];
    table[0] = a0;
    table[1] = a1;
    if a0 > a1 {
        for i in 1..7u32 {
            table[1 + i as usize] = ((7 - i) * a0 + i * a1 + 3) / 7;
        }
    } else {
        for i in 1..5u32 {
            table[1 + i as usize] = ((5 - i) * a0 + i * a1 + 2) / 5;
        }
        table[6] = 0;
        table[7] = 255;
    }
    let mut bits = 0u64;
    for (i, byte) in block[2..8].iter().enumerate() {
        bits |= u64::from(*byte) << (8 * i);
    }
    std::array::from_fn(|i| table[((bits >> (3 * i)) & 7) as usize] as u8)
}

/// Decode one `w` x `h` level of `format` (blocks rounded up, edge blocks cropped) into RGBA8.
fn decode_level(format: TexelFormat, w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let size = if format == TexelFormat::Bc1 { 8 } else { 16 };
    let mut out = vec![0u8; w * h * 4];
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * size..][..size];
            let texels = match format {
                TexelFormat::Bc1 => colour_block(block, true),
                TexelFormat::Bc2 => {
                    let mut t = colour_block(&block[8..], false);
                    for (i, texel) in t.iter_mut().enumerate() {
                        let nibble = (block[i / 2] >> (4 * (i % 2))) & 15;
                        texel[3] = nibble * 17;
                    }
                    t
                }
                _ => {
                    let mut t = colour_block(&block[8..], false);
                    let alpha = alpha_block(block);
                    for (texel, a) in t.iter_mut().zip(alpha) {
                        texel[3] = a;
                    }
                    t
                }
            };
            for (i, texel) in texels.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * 4..][..4].copy_from_slice(texel);
                }
            }
        }
    }
    out
}

/// What [`to_rgba8`] made.
pub(crate) struct Decoded {
    /// The texture as RGBA8, with the levels the cap left.
    pub texture: TextureData,
    /// Levels dropped from the top to fit `max_side`.
    pub dropped_levels: u32,
}

/// `texture` (block-compressed) as an RGBA8 texture with the same chain, without the top levels that are wider or taller
/// than `max_side` (never the last level). A texture that is not block-compressed is returned as it is, with no level dropped.
pub(crate) fn to_rgba8(texture: &TextureData, max_side: u32) -> Decoded {
    if texture.format == TexelFormat::Rgba8 {
        return Decoded {
            texture: texture.clone(),
            dropped_levels: 0,
        };
    }
    let max_side = max_side.max(1);
    let last = texture.mips.len().saturating_sub(1);
    let skip = (0..texture.mips.len())
        .find(|l| {
            ((texture.width >> l).max(1)) <= max_side && ((texture.height >> l).max(1)) <= max_side
        })
        .unwrap_or(last)
        .min(last);
    let faces = if texture.cube { 6 } else { 1 };
    let mips = texture
        .mips
        .iter()
        .enumerate()
        .skip(skip)
        .map(|(l, data)| {
            let (w, h) = ((texture.width >> l).max(1), (texture.height >> l).max(1));
            let face = data.len() / faces;
            (0..faces)
                .flat_map(|f| decode_level(texture.format, w, h, &data[f * face..(f + 1) * face]))
                .collect()
        })
        .collect();
    Decoded {
        texture: TextureData {
            width: (texture.width >> skip).max(1),
            height: (texture.height >> skip).max(1),
            format: TexelFormat::Rgba8,
            mips,
            cube: texture.cube,
            repeat_u: texture.repeat_u,
            repeat_v: texture.repeat_v,
            border: texture.border,
        },
        dropped_levels: skip as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(format: TexelFormat, w: u32, h: u32, blocks: &[u8]) -> TextureData {
        TextureData {
            width: w,
            height: h,
            format,
            mips: vec![blocks.to_vec()],
            cube: false,
            repeat_u: true,
            repeat_v: true,
            border: false,
        }
    }

    #[test]
    fn the_environment_switch_turns_native_support_off() {
        assert!(use_native_bc(true, None));
        assert!(use_native_bc(true, Some("0")));
        assert!(use_native_bc(true, Some("")));
        assert!(use_native_bc(true, Some("false")));
        assert!(!use_native_bc(true, Some("1")));
        assert!(!use_native_bc(true, Some("yes")));
        assert!(!use_native_bc(false, None));
    }

    #[test]
    fn a_decoded_budget_lowers_the_side_cap_once_it_is_used_up() {
        let mib = 1u64 << 20;
        let budget = budget_from(None);
        assert_eq!(budget, 384 * mib);
        assert_eq!(budget_from(Some("512")), 512 * mib);
        assert_eq!(budget_from(Some("8")), 384 * mib);
        assert_eq!(side_for_budget(2048, 0, budget), 2048);
        assert_eq!(side_for_budget(2048, budget - 1, budget), 2048);
        assert_eq!(side_for_budget(2048, budget, budget), 512);
        assert_eq!(side_for_budget(2048, budget * 3 / 2, budget), 256);
        assert_eq!(side_for_budget(128, budget * 2, budget), 128);
    }

    #[test]
    fn the_side_cap_reads_a_number_and_ignores_nonsense() {
        assert_eq!(max_side_from(None, 2048), 2048);
        assert_eq!(max_side_from(Some("512"), 2048), 512);
        assert_eq!(max_side_from(Some("600"), 2048), 1024);
        assert_eq!(max_side_from(Some("8"), 2048), 2048);
        assert_eq!(max_side_from(Some("abc"), 2048), 2048);
    }

    #[test]
    fn bc1_four_colour_block_interpolates_the_end_points() {
        // c0 = pure red (0xF800), c1 = pure blue (0x001F); c0 > c1 so four colours; indices 0,1,2,3 in the first row.
        let block = [0x00, 0xF8, 0x1F, 0x00, 0b11_10_01_00, 0, 0, 0];
        let d = to_rgba8(&texture(TexelFormat::Bc1, 4, 4, &block), 4096);
        let px = |i: usize| &d.texture.mips[0][i * 4..i * 4 + 4];
        assert_eq!(px(0), [255, 0, 0, 255]);
        assert_eq!(px(1), [0, 0, 255, 255]);
        assert_eq!(px(2), [170, 0, 85, 255]);
        assert_eq!(px(3), [85, 0, 170, 255]);
    }

    #[test]
    fn bc1_three_colour_block_has_a_transparent_black_index() {
        // c0 < c1: three colours and index 3 is transparent.
        let block = [0x1F, 0x00, 0x00, 0xF8, 0b11_10_01_00, 0, 0, 0];
        let d = to_rgba8(&texture(TexelFormat::Bc1, 4, 4, &block), 4096);
        let px = |i: usize| &d.texture.mips[0][i * 4..i * 4 + 4];
        assert_eq!(px(0), [0, 0, 255, 255]);
        assert_eq!(px(1), [255, 0, 0, 255]);
        assert_eq!(px(2), [128, 0, 128, 255]);
        assert_eq!(px(3), [0, 0, 0, 0]);
    }

    #[test]
    fn bc2_takes_four_bit_alpha_and_bc3_interpolated_alpha() {
        let colour = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0]; // white, all index 0
        let mut bc2 = vec![0u8; 8];
        bc2[0] = 0xF0; // texel 0 alpha 0, texel 1 alpha 15
        bc2.extend_from_slice(&colour);
        let d = to_rgba8(&texture(TexelFormat::Bc2, 4, 4, &bc2), 4096);
        assert_eq!(
            &d.texture.mips[0][..8],
            [255, 255, 255, 0, 255, 255, 255, 255]
        );
        // BC3: a0 = 255, a1 = 0 (eight-value mode); texel 0 index 0 (255), texel 1 index 1 (a1 = 0), texel 2 index 7 (36).
        let mut bc3 = vec![255u8, 0];
        let bits: u64 = (1 << 3) | (7 << 6);
        bc3.extend_from_slice(&bits.to_le_bytes()[..6]);
        bc3.extend_from_slice(&colour);
        let d = to_rgba8(&texture(TexelFormat::Bc3, 4, 4, &bc3), 4096);
        let alpha = |i: usize| d.texture.mips[0][i * 4 + 3];
        assert_eq!((alpha(0), alpha(1), alpha(2)), (255, 0, 36));
        // Six-value mode (a0 <= a1) ends in transparent and opaque.
        let a = alpha_block(&[10, 200, 0b1011_1000, 0b0000_0001, 0, 0, 0, 0]);
        assert_eq!((a[0], a[1], a[2]), (10, 255, 0));
    }

    #[test]
    fn a_chain_keeps_its_levels_and_the_cap_drops_the_top_ones() {
        let block = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]; // red
        let mut t = texture(TexelFormat::Bc1, 8, 8, &block.repeat(4));
        t.mips.push(block.to_vec()); // 4x4
        t.mips.push(block.to_vec()); // 2x2
        t.mips.push(block.to_vec()); // 1x1
        t.validate().unwrap();
        let all = to_rgba8(&t, 4096);
        assert_eq!(all.dropped_levels, 0);
        assert_eq!((all.texture.width, all.texture.height), (8, 8));
        assert_eq!(all.texture.mips.len(), 4);
        assert_eq!(all.texture.mips[2].len(), 2 * 2 * 4);
        assert_eq!(all.texture.mips[3], [255, 0, 0, 255]);
        all.texture.validate().unwrap();
        let capped = to_rgba8(&t, 4);
        assert_eq!(capped.dropped_levels, 1);
        assert_eq!((capped.texture.width, capped.texture.height), (4, 4));
        assert_eq!(capped.texture.mips.len(), 3);
        capped.texture.validate().unwrap();
    }

    #[test]
    fn a_cube_map_decodes_each_face_of_each_level() {
        let red = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
        let blue = [0x1F, 0x00, 0x1F, 0x00, 0, 0, 0, 0];
        let mut faces = Vec::new();
        for f in 0..6 {
            faces.extend_from_slice(if f % 2 == 0 { &red } else { &blue });
        }
        let mut t = texture(TexelFormat::Bc1, 4, 4, &faces);
        t.cube = true;
        t.validate().unwrap();
        let d = to_rgba8(&t, 4096);
        d.texture.validate().unwrap();
        let level = &d.texture.mips[0];
        assert_eq!(level.len(), 6 * 16 * 4);
        assert_eq!(&level[..4], [255, 0, 0, 255]);
        assert_eq!(&level[16 * 4..16 * 4 + 4], [0, 0, 255, 255]);
    }

    #[test]
    fn an_uncompressed_texture_is_left_alone() {
        let t = TextureData::solid([1, 2, 3, 4]);
        let d = to_rgba8(&t, 64);
        assert_eq!(d.texture, t);
        assert_eq!(d.dropped_levels, 0);
    }
}
