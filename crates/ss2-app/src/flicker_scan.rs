//! The arithmetic of the flicker tool (T04-158, `docs/SCENARIOS.md` "Flicker and popping"): frames in, spots out. No GPU, no
//! level: it only looks at grey pictures of one view taken a moment apart, so each test below can make its own.
//!
//! Three questions are put to a run of pictures, each on blocks of pixels because a single pixel moves with the slightest
//! shift of an edge and means nothing:
//!
//! * **Standing still** (the camera shifted by a hair between the frames): a block whose mean changes by far more than a
//!   hair's shift of the edges inside it can is *unstable*: two surfaces in one plane, or an order that is not settled.
//! * **Walking or turning** (time stopped): a block whose mean jumps in one frame by far more than it changes in the frames
//!   round it is a *pop*: a thing that appears or vanishes, a level of detail that is swapped, a shadow that jumps.
//! * **Time running, camera still**: a block that goes one way and comes back in the next frame is a *blink*.

/// The side of a block, in pixels, for each question: a hair's shift moves an edge by a fraction of a pixel, so a small
/// block is the more sensitive one; walking sees a wide jump.
pub(crate) const STILL_BLOCK: usize = 4;
/// See [`STILL_BLOCK`].
pub(crate) const MOVING_BLOCK: usize = 8;

/// A grey picture: one byte a pixel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Grey {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<u8>,
}

impl Grey {
    /// The grey of an RGBA picture (the weights of a television's luma).
    pub(crate) fn of_rgba(width: usize, height: usize, rgba: &[u8]) -> Grey {
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                ((u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8) as u8
            })
            .collect();
        Grey {
            width,
            height,
            pixels,
        }
    }

    /// The mean of each block of `side` by `side` pixels (a part of a block at the right or the bottom edge is left out), row by row, and the number of
    /// blocks across and down.
    pub(crate) fn means(&self, side: usize) -> Blocks {
        let (bw, bh) = (self.width / side, self.height / side);
        let mut mean = vec![0.0f32; bw * bh];
        let mut spread = vec![0.0f32; bw * bh];
        for by in 0..bh {
            for bx in 0..bw {
                let (mut sum, mut n, mut lo, mut hi) = (0u32, 0u32, 255u8, 0u8);
                for y in by * side..((by + 1) * side).min(self.height) {
                    for x in bx * side..((bx + 1) * side).min(self.width) {
                        let v = self.pixels[y * self.width + x];
                        sum += u32::from(v);
                        n += 1;
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
                mean[by * bw + bx] = sum as f32 / n.max(1) as f32;
                spread[by * bw + bx] = f32::from(hi - lo);
            }
        }
        Blocks {
            across: bw,
            down: bh,
            mean,
            spread,
        }
    }
}

/// The means of a picture's blocks, and how much each block's own pixels differ (largest minus smallest).
#[derive(Clone, Debug)]
pub(crate) struct Blocks {
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) mean: Vec<f32>,
    pub(crate) spread: Vec<f32>,
}

/// What kind of find a spot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// Standing still: the block changes with a hair's shift of the camera.
    Unstable,
    /// Walking or turning: the block jumps in one frame.
    Pop,
    /// Time running: the block goes and comes back.
    Blink,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Unstable => "unstable",
            Kind::Pop => "pop",
            Kind::Blink => "blink",
        }
    }
}

/// One block of one frame that the test flags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) frame: usize,
    pub(crate) bx: usize,
    pub(crate) by: usize,
    /// How far the block moved beyond what is allowed, in grey levels.
    pub(crate) score: f32,
}

/// What a still camera may do to a block by a hair's shift: a fraction of the contrast inside it and round it, and a floor
/// (the grey levels below which nothing is seen).
const STILL_FLOOR: f32 = 20.0;
const STILL_SHARE: f32 = 0.12;

/// Blocks of the frames of a camera that stands still (shifted by a hair) whose mean changes more than the hair allows.
pub(crate) fn unstable(frames: &[Blocks]) -> Vec<Cell> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let (bw, bh) = (first.across, first.down);
    let mut out = Vec::new();
    for by in 0..bh {
        for bx in 0..bw {
            let at = by * bw + bx;
            let (mut lo, mut hi, mut lo_at, mut hi_at) = (f32::MAX, f32::MIN, 0, 0);
            for (i, f) in frames.iter().enumerate() {
                let m = f.mean[at];
                if m < lo {
                    (lo, lo_at) = (m, i);
                }
                if m > hi {
                    (hi, hi_at) = (m, i);
                }
            }
            // The contrast of the neighbourhood, over every frame: an edge there may move a little.
            let mut contrast = 0.0f32;
            for y in by.saturating_sub(1)..(by + 2).min(bh) {
                for x in bx.saturating_sub(1)..(bx + 2).min(bw) {
                    for f in frames {
                        contrast = contrast.max(f.spread[y * bw + x]);
                    }
                }
            }
            let range = hi - lo;
            let allowed = (STILL_SHARE * contrast + 6.0).max(STILL_FLOOR);
            if range > allowed {
                out.push(Cell {
                    frame: lo_at.max(hi_at),
                    bx,
                    by,
                    score: range - allowed,
                });
            }
        }
    }
    out
}

/// The grey levels by which a block's mean may step in one frame of a walk before it counts, and how many times the steps
/// round it it must exceed.
const POP_FLOOR: f32 = 20.0;
const POP_TIMES: f32 = 4.0;
/// How many frames to each side give the block's ambient rate of change.
const POP_WINDOW: usize = 5;

/// Blocks that jump in one frame by much more than they change in the frames round it (`frames` are in order, time stopped).
pub(crate) fn pops(frames: &[Blocks]) -> Vec<Cell> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let (bw, bh) = (first.across, first.down);
    let mut out = Vec::new();
    let mut steps = vec![0.0f32; frames.len()];
    for by in 0..bh {
        for bx in 0..bw {
            let at = by * bw + bx;
            for n in 1..frames.len() {
                steps[n] = (frames[n].mean[at] - frames[n - 1].mean[at]).abs();
            }
            for n in 1..frames.len() {
                if steps[n] < POP_FLOOR {
                    continue;
                }
                // A thing that crosses the block changes it in several frames in a row by much the same; a pop is one step with
                // the frames either side of it nearly still, and what it changed stays changed.
                let (before, after) = (steps[n - 1], steps.get(n + 1).copied().unwrap_or(0.0));
                if n + 1 >= frames.len() || before > 0.35 * steps[n] || after > 0.35 * steps[n] {
                    continue;
                }
                if (frames[n + 1].mean[at] - frames[n - 1].mean[at]).abs() < 0.6 * steps[n] {
                    continue;
                }
                let mut ambient: Vec<f32> = (n.saturating_sub(POP_WINDOW).max(1)
                    ..(n + POP_WINDOW + 1).min(frames.len()))
                    .filter(|&k| k != n)
                    .map(|k| steps[k])
                    .collect();
                ambient.sort_by(f32::total_cmp);
                let median = ambient.get(ambient.len() / 2).copied().unwrap_or(0.0);
                if steps[n] > POP_TIMES * median + 8.0 {
                    out.push(Cell {
                        frame: n,
                        bx,
                        by,
                        score: steps[n] - median,
                    });
                }
            }
        }
    }
    out
}

/// The grey levels by which a block may differ from the mean of the frames either side of it (time running, camera still).
const BLINK_FLOOR: f32 = 16.0;

/// Blocks that differ from both neighbouring frames the same way while those two agree with each other: a blink.
pub(crate) fn blinks(frames: &[Blocks]) -> Vec<Cell> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let (bw, bh) = (first.across, first.down);
    let mut out = Vec::new();
    for by in 0..bh {
        for bx in 0..bw {
            let at = by * bw + bx;
            for n in 1..frames.len().saturating_sub(1) {
                let (a, b, c) = (
                    frames[n - 1].mean[at],
                    frames[n].mean[at],
                    frames[n + 1].mean[at],
                );
                let spike = (b - (a + c) / 2.0).abs();
                if spike > BLINK_FLOOR && (c - a).abs() < spike / 2.0 {
                    out.push(Cell {
                        frame: n,
                        bx,
                        by,
                        score: spike,
                    });
                }
            }
        }
    }
    out
}

/// A group of flagged blocks that touch, in the frames that touch.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) kind: Kind,
    /// The first and last frame it was flagged in.
    pub(crate) frames: (usize, usize),
    /// The frame with the largest score.
    pub(crate) worst_frame: usize,
    /// The pixels it covers: left, top, right, bottom (exclusive).
    pub(crate) rect: (usize, usize, usize, usize),
    pub(crate) cells: usize,
    /// The largest score of a block, and the sum of all.
    pub(crate) peak: f32,
    pub(crate) total: f32,
}

/// Group `cells` (blocks of `side` pixels) that touch in the picture (also diagonally) and in the same or the next frame.
pub(crate) fn group(kind: Kind, cells: &[Cell], side: usize) -> Vec<Spot> {
    let mut parent: Vec<usize> = (0..cells.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // Cells in a map by place, so neighbours are found without comparing every pair.
    let mut by_place: std::collections::BTreeMap<(usize, usize, usize), Vec<usize>> =
        Default::default();
    for (i, c) in cells.iter().enumerate() {
        by_place.entry((c.frame, c.bx, c.by)).or_default().push(i);
    }
    for (i, c) in cells.iter().enumerate() {
        for df in 0..2usize {
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    if df == 0 && (dy < 0 || (dy == 0 && dx <= 0)) {
                        continue;
                    }
                    let (Some(x), Some(y)) = (
                        c.bx.checked_add_signed(dx as isize),
                        c.by.checked_add_signed(dy as isize),
                    ) else {
                        continue;
                    };
                    if let Some(near) = by_place.get(&(c.frame + df, x, y)) {
                        for &j in near {
                            let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                            parent[a] = b;
                        }
                    }
                }
            }
        }
    }
    let mut spots: std::collections::BTreeMap<usize, Spot> = Default::default();
    for (i, c) in cells.iter().enumerate() {
        let r = root(&mut parent, i);
        let (x0, y0) = (c.bx * side, c.by * side);
        let (x1, y1) = (x0 + side, y0 + side);
        let spot = spots.entry(r).or_insert(Spot {
            kind,
            frames: (c.frame, c.frame),
            worst_frame: c.frame,
            rect: (x0, y0, x1, y1),
            cells: 0,
            peak: 0.0,
            total: 0.0,
        });
        spot.frames = (spot.frames.0.min(c.frame), spot.frames.1.max(c.frame));
        spot.rect = (
            spot.rect.0.min(x0),
            spot.rect.1.min(y0),
            spot.rect.2.max(x1),
            spot.rect.3.max(y1),
        );
        spot.cells += 1;
        spot.total += c.score;
        if c.score > spot.peak {
            spot.peak = c.score;
            spot.worst_frame = c.frame;
        }
    }
    let mut out: Vec<Spot> = spots.into_values().collect();
    out.sort_by(|a, b| b.total.total_cmp(&a.total));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of one flat grey with a square of another grey at (`x`, `y`).
    fn square(grey: u8, patch: u8, x: usize, y: usize, side: usize) -> Grey {
        let (width, height) = (64, 64);
        let mut pixels = vec![grey; width * height];
        for yy in y..(y + side).min(height) {
            for xx in x..(x + side).min(width) {
                pixels[yy * width + xx] = patch;
            }
        }
        Grey {
            width,
            height,
            pixels,
        }
    }

    fn all(frames: &[Grey], side: usize) -> Vec<Blocks> {
        frames.iter().map(|g| g.means(side)).collect()
    }

    #[test]
    fn a_patch_that_flips_between_two_greys_is_unstable_and_a_nudged_edge_is_not() {
        // Two surfaces in one plane: a 16 by 16 patch that is bright in some frames and dark in the others.
        let flip: Vec<Grey> = (0..6)
            .map(|i| square(120, if i % 2 == 0 { 220 } else { 40 }, 16, 16, 16))
            .collect();
        let cells = unstable(&all(&flip, STILL_BLOCK));
        let spots = group(Kind::Unstable, &cells, STILL_BLOCK);
        assert_eq!(spots.len(), 1, "{spots:?}");
        assert_eq!(spots[0].rect, (16, 16, 32, 32));
        // The edge of a patch that a hair's shift moves by a quarter of a pixel (the edge pixel's grey is what the patch covers
        // of it) is the picture's own.
        let nudged: Vec<Grey> = (0..6)
            .map(|i| {
                let mut g = square(120, 220, 17, 16, 15);
                let cover = 0.5 + 0.25 * (i % 2) as f32;
                for y in 16..31 {
                    g.pixels[y * 64 + 16] = (120.0 + 100.0 * cover) as u8;
                }
                g
            })
            .collect();
        assert!(unstable(&all(&nudged, STILL_BLOCK)).is_empty());
    }

    #[test]
    fn a_patch_that_appears_in_one_frame_of_a_walk_is_a_pop_and_a_slide_is_not() {
        // A square appears at frame 7 and stays.
        let appear: Vec<Grey> = (0..16)
            .map(|i| square(100, if i < 7 { 100 } else { 230 }, 8, 8, 24))
            .collect();
        let cells = pops(&all(&appear, MOVING_BLOCK));
        assert!(!cells.is_empty());
        assert!(cells.iter().all(|c| c.frame == 7), "{cells:?}");
        let spots = group(Kind::Pop, &cells, MOVING_BLOCK);
        assert_eq!(spots.len(), 1);
        assert_eq!(spots[0].frames, (7, 7));
        // The same square sliding two pixels a frame changes the blocks it crosses a little each frame.
        let slide: Vec<Grey> = (0..16).map(|i| square(100, 230, 2 * i, 8, 24)).collect();
        assert!(pops(&all(&slide, MOVING_BLOCK)).is_empty());
    }

    #[test]
    fn a_patch_that_is_there_for_one_frame_only_is_a_blink_and_a_steady_one_is_not() {
        let blink: Vec<Grey> = (0..9)
            .map(|i| square(100, if i == 4 { 230 } else { 100 }, 8, 8, 16))
            .collect();
        let cells = blinks(&all(&blink, MOVING_BLOCK));
        assert!(!cells.is_empty());
        assert!(cells.iter().all(|c| c.frame == 4), "{cells:?}");
        // A fade in over nine frames is smooth.
        let fade: Vec<Grey> = (0..9)
            .map(|i| square(100, 100 + 14 * i as u8, 8, 8, 16))
            .collect();
        assert!(blinks(&all(&fade, MOVING_BLOCK)).is_empty());
        assert!(pops(&all(&fade, MOVING_BLOCK)).is_empty());
    }

    #[test]
    fn spots_that_touch_in_frames_that_touch_are_one() {
        let cell = |frame, bx, by| Cell {
            frame,
            bx,
            by,
            score: 10.0,
        };
        let cells = [cell(3, 1, 1), cell(3, 2, 2), cell(4, 2, 3), cell(9, 20, 20)];
        let spots = group(Kind::Pop, &cells, 8);
        assert_eq!(spots.len(), 2);
        assert_eq!((spots[0].cells, spots[0].frames), (3, (3, 4)));
        assert_eq!(spots[0].rect, (8, 8, 24, 32));
    }
}
