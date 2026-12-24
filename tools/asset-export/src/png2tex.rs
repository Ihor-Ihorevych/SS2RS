//! A PNG to a `.tex` file (format version 8, roadmap T13-010b).
//!
//! The reader (`ss2-format-tex`) keeps a mip chain only for the block-compressed formats, so the
//! default is DXT1 for an opaque picture and DXT5 for one with alpha, each with every level down to
//! 1 x 1. `rgb` and `rgba` store the pixels exactly, in one level.

use ss2_format_tex::{WRAP_CLAMP, WRAP_REPEAT};

use crate::error::{ExportError, Result};
use crate::fixtures::{encode_bc1_colour, encode_bc3, texture_file};
use crate::image::Rgba;

/// The largest side written; larger textures are not safe on every GPU.
pub const MAX_SIDE: u32 = 4096;

/// How the pixels are stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TexKind {
    /// DXT5 if any pixel is transparent, else DXT1.
    #[default]
    Auto,
    /// 24-bit, one level, lossless; alpha is dropped.
    Rgb,
    /// 32-bit, one level, lossless.
    Rgba,
    /// Block compressed, opaque, with mips.
    Dxt1,
    /// Block compressed with alpha and mips.
    Dxt5,
}

/// Turn the PNG `png_bytes` into the bytes of a `.tex` file. `clamp` stops the texture repeating
/// past its edges (menu and interface pictures).
///
/// # Errors
/// [`ExportError::Format`] for a damaged PNG, [`ExportError::Option`] for a size that is not a
/// power of two up to [`MAX_SIDE`].
pub fn png_to_tex(png_bytes: &[u8], kind: TexKind, clamp: bool) -> Result<Vec<u8>> {
    let image = read_png(png_bytes)?;
    let (w, h) = (image.width, image.height);
    let kind = match kind {
        TexKind::Auto if image.has_transparency() => TexKind::Dxt5,
        TexKind::Auto => TexKind::Dxt1,
        other => other,
    };
    let wrap = if clamp { WRAP_CLAMP } else { WRAP_REPEAT };
    let pixels = image.pixels.as_chunks::<4>().0;
    // Flag 0x20: the pixels are zlib-packed (always set); 0x01: there are mips.
    let (flags, code, data) = match kind {
        TexKind::Rgb => {
            let data = pixels.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
            (0x20, 0, data)
        }
        TexKind::Rgba => {
            let data = pixels
                .iter()
                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                .collect();
            (0x20, 1, data)
        }
        TexKind::Dxt1 => (0x21, 7, compress(&image, false)),
        TexKind::Dxt5 | TexKind::Auto => (0x21, 9, compress(&image, true)),
    };
    Ok(texture_file(
        w as i32,
        h as i32,
        flags,
        code,
        (wrap, wrap),
        &data,
    ))
}

/// Every level of the chain, largest first, as BC1 or BC3 blocks.
fn compress(image: &Rgba, alpha: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut level = image.clone();
    loop {
        let (w, h) = (level.width as usize, level.height as usize);
        for by in 0..h.div_ceil(4) {
            for bx in 0..w.div_ceil(4) {
                let mut tile = [[0u8; 4]; 16];
                for (i, t) in tile.iter_mut().enumerate() {
                    // A level under 4 pixels repeats its edge to fill the block.
                    let x = (bx * 4 + i % 4).min(w - 1);
                    let y = (by * 4 + i / 4).min(h - 1);
                    t.copy_from_slice(&level.pixels[(y * w + x) * 4..][..4]);
                }
                if alpha {
                    let mut block = encode_bc3(&tile);
                    four_colours(&mut block[8..]);
                    out.extend(block);
                } else {
                    let mut block = encode_bc1_colour(&tile);
                    four_colours(&mut block);
                    out.extend(block);
                }
            }
        }
        if w == 1 && h == 1 {
            return out;
        }
        level = half(&level);
    }
}

/// A BC1 colour block whose first end point is the smaller number means "three colours and
/// transparent black": swap the ends (index 0 with 1, 2 with 3) so that it never does.
fn four_colours(block: &mut [u8]) {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    if c0 < c1 {
        block.swap(0, 2);
        block.swap(1, 3);
        for b in &mut block[4..8] {
            *b ^= 0x55;
        }
    }
}

/// The next mip level: the mean of each 2 x 2 (2 x 1 once a side is 1).
fn half(image: &Rgba) -> Rgba {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut out = Rgba::new((image.width / 2).max(1), (image.height / 2).max(1));
    let (nw, nh) = (out.width as usize, out.height as usize);
    for y in 0..nh {
        for x in 0..nw {
            let (x0, y0) = ((x * 2).min(w - 1), (y * 2).min(h - 1));
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            for c in 0..4 {
                let sum: u32 = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
                    .iter()
                    .map(|&(px, py)| u32::from(image.pixels[(py * w + px) * 4 + c]))
                    .sum();
                out.pixels[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Any PNG (palette, grey, 16-bit) as 8-bit RGBA.
fn read_png(bytes: &[u8]) -> Result<Rgba> {
    let bad = |e: png::DecodingError| ExportError::Format(format!("not a readable PNG: {e}"));
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(bad)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if !(w.is_power_of_two() && h.is_power_of_two() && w <= MAX_SIDE && h <= MAX_SIDE) {
        return Err(ExportError::Option(format!(
            "the picture is {w} x {h}: each side must be a power of two up to {MAX_SIDE}"
        )));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| ExportError::Format("the PNG is too large".into()))?;
    let mut buffer = vec![0; size];
    let info = reader.next_frame(&mut buffer).map_err(bad)?;
    let data = &buffer[..info.buffer_size()];
    let pixels = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => {
            return Err(ExportError::Format("the palette was not expanded".into()));
        }
    };
    Ok(Rgba {
        width: w,
        height: h,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_format_tex::{PixelFormat, Texture};

    fn png_of(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    }

    /// Red and cyan in every block: the pair whose darker colour is the larger RGB565.
    fn two_tone(alpha: u8) -> Vec<u8> {
        let data: Vec<u8> = (0..8 * 8)
            .flat_map(|i| {
                if i % 4 < 2 {
                    [255, 0, 0, alpha]
                } else {
                    [0, 255, 255, alpha]
                }
            })
            .collect();
        png_of(8, 8, png::ColorType::Rgba, &data)
    }

    #[test]
    fn raw_formats_keep_every_pixel() {
        let data: Vec<u8> = (0..4u8 * 2 * 4).map(|v| v * 7).collect();
        let png = png_of(4, 2, png::ColorType::Rgba, &data);
        let tex = Texture::from_bytes(&png_to_tex(&png, TexKind::Rgba, true).unwrap()).unwrap();
        assert_eq!((tex.format, tex.mip_levels), (PixelFormat::Bgra8, 1));
        assert_eq!((tex.wrap_u, tex.wrap_v), (WRAP_CLAMP, WRAP_CLAMP));
        assert_eq!(tex.decode_level(0).unwrap().pixels, data);
        let rgb = Texture::from_bytes(&png_to_tex(&png, TexKind::Rgb, false).unwrap()).unwrap();
        assert_eq!(rgb.format, PixelFormat::Bgr8);
        assert_eq!(rgb.wrap_u, WRAP_REPEAT);
        assert_eq!(rgb.decode_level(0).unwrap().pixels[4..8], [28, 35, 42, 255]);
    }

    #[test]
    fn auto_compresses_with_a_whole_mip_chain_and_keeps_opaque_blocks_opaque() {
        for (alpha, format) in [(255, PixelFormat::Dxt1), (64, PixelFormat::Dxt5)] {
            let bytes = png_to_tex(&two_tone(alpha), TexKind::Auto, false).unwrap();
            let tex = Texture::from_bytes(&bytes).unwrap();
            assert_eq!((tex.format, tex.mip_levels), (format, 4), "8, 4, 2, 1");
            let top = tex.decode_level(0).unwrap().pixels;
            assert_eq!(top[..4], [255, 0, 0, alpha]);
            assert_eq!(top[8..12], [0, 255, 255, alpha]);
            // The 1 x 1 level is the mean of the two colours.
            let last = tex.decode_level(3).unwrap().pixels;
            for (got, want) in last.iter().zip([128u8, 128, 128, alpha]) {
                assert!(got.abs_diff(want) <= 8, "{last:?}");
            }
        }
    }

    #[test]
    fn grey_is_expanded_and_an_odd_size_is_refused() {
        let grey = png_of(2, 1, png::ColorType::Grayscale, &[10, 200]);
        let tex = Texture::from_bytes(&png_to_tex(&grey, TexKind::Rgb, false).unwrap()).unwrap();
        assert_eq!(
            tex.decode_level(0).unwrap().pixels[4..8],
            [200, 200, 200, 255]
        );
        let odd = png_of(3, 4, png::ColorType::Grayscale, &[0; 12]);
        let error = png_to_tex(&odd, TexKind::Auto, false).unwrap_err();
        assert!(error.to_string().contains("3 x 4"), "{error}");
        assert!(png_to_tex(b"not a png", TexKind::Auto, false).is_err());
    }
}
