//! Which top mip levels of a texture are left out of the graphics card (T04-157).
//!
//! The texture detail option ("half", "quarter") used to be a clamp on the sampler: the card held every level and never read the
//! top ones. A level costs three times what all the levels below it do together, so "half" kept 100 % of the memory it was meant
//! to save, and a card that was short of memory could not be helped by lowering it. Now the levels are not sent at all.
//!
//! A texture is then smaller by `dropped` levels. A block-compressed texture must be a multiple of four texels along both sides
//! at its first level, so a texture whose next levels are not is cut as far as that allows, and the rest (`hidden`) is left to
//! the texture view, which starts at a lower level: the card holds those few levels (they are small) but they are not read, which
//! is what the sampler's clamp did for every level. In both cases the picture is the one the clamp drew: a view that starts at level `k`
//! of the texture is a texture of the size of that level, so the filter's choice of level is shifted by exactly `k`.

/// What is done to the top levels of one texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Levels not sent to the card: the texture is created from the next one on.
    pub dropped: u32,
    /// Levels that are sent and not read: the view starts after them.
    pub hidden: u32,
}

/// The size of level `level` of a texture whose first level is `width` x `height` (never below one texel).
pub(crate) fn level_size(width: u32, height: u32, level: u32) -> (u32, u32) {
    let shift = level.min(31);
    ((width >> shift).max(1), (height >> shift).max(1))
}

/// How to leave out the top `skip` levels of a texture of `levels` levels. At least one level is always left, and a level
/// that is a texture of its own (`block`: its sides are a multiple of four) is the most that is cut off physically.
pub(crate) fn plan(width: u32, height: u32, levels: usize, block: bool, skip: u32) -> Trim {
    let skip = skip.min(levels.saturating_sub(1) as u32);
    let ok = |d: u32| {
        let (w, h) = level_size(width, height, d);
        !block || (w.is_multiple_of(4) && h.is_multiple_of(4))
    };
    let dropped = (0..=skip).rev().find(|&d| ok(d)).unwrap_or(0);
    Trim {
        dropped,
        hidden: skip - dropped,
    }
}

/// The bytes of levels `from` and below of `mips`.
pub(crate) fn bytes_from(mips: &[Vec<u8>], from: u32) -> u64 {
    mips.iter()
        .skip(from as usize)
        .map(|l| l.len() as u64)
        .sum()
}

/// The number of top levels to leave out of a texture so that it asks for no more than `room` bytes where it can (`asked` of
/// them are left out anyway). Never more than the texture has but one.
pub(crate) fn skip_for_room(
    width: u32,
    height: u32,
    block: bool,
    mips: &[Vec<u8>],
    asked: u32,
    room: Option<u64>,
) -> u32 {
    let last = mips.len().saturating_sub(1) as u32;
    let mut skip = asked.min(last);
    if let Some(room) = room {
        while skip < last
            && bytes_from(mips, plan(width, height, mips.len(), block, skip).dropped) > room
        {
            skip += 1;
        }
    }
    skip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_texture_loses_the_top_levels_and_keeps_one() {
        assert_eq!(
            plan(256, 256, 9, false, 0),
            Trim {
                dropped: 0,
                hidden: 0
            }
        );
        assert_eq!(
            plan(256, 256, 9, false, 2),
            Trim {
                dropped: 2,
                hidden: 0
            }
        );
        // The sampler's clamp went to the last level when it was asked for more than the texture had.
        assert_eq!(
            plan(4, 4, 3, false, 5),
            Trim {
                dropped: 2,
                hidden: 0
            }
        );
        assert_eq!(
            plan(256, 256, 1, false, 2),
            Trim {
                dropped: 0,
                hidden: 0
            }
        );
    }

    #[test]
    fn a_block_texture_is_cut_where_its_sides_stay_a_multiple_of_four() {
        // 64 -> 32 -> 16 -> 8 -> 4 -> 2 -> 1: down to 4 it can be cut.
        assert_eq!(
            plan(64, 64, 7, true, 2),
            Trim {
                dropped: 2,
                hidden: 0
            }
        );
        assert_eq!(
            plan(64, 64, 7, true, 6),
            Trim {
                dropped: 4,
                hidden: 2
            }
        );
        // 12 -> 6: the first level is a multiple of four, the next is not.
        assert_eq!(
            plan(12, 12, 4, true, 1),
            Trim {
                dropped: 0,
                hidden: 1
            }
        );
        // A 4 x 4 block texture is the smallest there is.
        assert_eq!(
            plan(4, 4, 3, true, 2),
            Trim {
                dropped: 0,
                hidden: 2
            }
        );
    }

    #[test]
    fn the_room_asked_for_takes_more_levels_off_until_it_fits() {
        let mips: Vec<Vec<u8>> = (0..5)
            .map(|l| vec![0; (16usize.pow(2) * 4) >> (2 * l)])
            .collect();
        let sizes: Vec<u64> = (0..5).map(|d| bytes_from(&mips, d)).collect();
        let pick = |asked, room| skip_for_room(16, 16, false, &mips, asked, room);
        assert_eq!(pick(0, None), 0);
        assert_eq!(pick(1, None), 1);
        assert_eq!(pick(0, Some(sizes[0])), 0);
        assert_eq!(pick(0, Some(sizes[0] - 1)), 1);
        assert_eq!(pick(0, Some(sizes[2])), 2);
        assert_eq!(pick(1, Some(sizes[2])), 2);
        // Nothing fits: the smallest level is what is left.
        assert_eq!(pick(0, Some(0)), 4);
    }
}
