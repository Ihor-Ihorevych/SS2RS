//! Mip chains for textures that arrive without one (T04-114).
//!
//! A texture stored with a single level would be sampled without minification filtering and alias when it
//! is far away or at a grazing angle (a thin dark border turns into noise or vanishes). The GPU of the
//! original builds the missing chain, so the renderer does too.

/// The levels below `level0` of a `w` x `h` RGBA8 image, each a 2x2 box average of the one above, down to 1x1.
/// Odd sides use the nearest source texel for the missing neighbour (clamped).
pub(crate) fn rgba8_chain(w: u32, h: u32, level0: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![level0.to_vec()];
    let (mut cw, mut ch) = (w as usize, h as usize);
    while cw > 1 || ch > 1 {
        let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
        let src = out.last().expect("one level at least");
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let xs = [(x * 2).min(cw - 1), (x * 2 + 1).min(cw - 1)];
                let ys = [(y * 2).min(ch - 1), (y * 2 + 1).min(ch - 1)];
                for c in 0..4 {
                    let sum: u32 = ys
                        .iter()
                        .flat_map(|&sy| xs.iter().map(move |&sx| (sy, sx)))
                        .map(|(sy, sx)| u32::from(src[(sy * cw + sx) * 4 + c]))
                        .sum();
                    next[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push(next);
        (cw, ch) = (nw, nh);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::rgba8_chain;

    #[test]
    fn chain_runs_down_to_one_texel_and_averages() {
        // 4x2: left half black, right half white.
        let mut l0 = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 255 };
                l0.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let chain = rgba8_chain(4, 2, &l0);
        assert_eq!(chain.len(), 3);
        assert_eq!(chain[1].len(), 2 * 4);
        assert_eq!(&chain[1][..4], &[0, 0, 0, 255]);
        assert_eq!(&chain[1][4..], &[255, 255, 255, 255]);
        assert_eq!(chain[2].len(), 4);
        assert_eq!(chain[2][0], 128);
    }
}
