//! How much of a new world list is the start of the one before it (T03-046).
//!
//! The app gives the whole list again in every frame in which something moves with the world, and puts the level's own
//! batches first: nearly all of the list is the start of the last one, unchanged. [`super::WorldGpu::set_world`] keeps
//! what it made for that start, its place in the instance buffer included, and makes only the rest.
//!
//! The batches of a list are not independent: the ones that share a placement are the parts of one model, lit for (and
//! sorted by) the box around them all. So the start that is kept ends before the first batch that shares a placement
//! with a batch after it, in the old list or in the new one.

use super::bits::BitsMap;
use super::{WorldBatch, matrix_key};

/// The list the renderer holds.
#[derive(Default)]
pub(super) struct KeptList {
    batches: Vec<WorldBatch>,
    /// The first batch each placement is in.
    first: BitsMap<[u32; 16], usize>,
}

/// The start of a list: its batches, how many of them have an instance, and their instances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Start {
    pub(super) batches: usize,
    pub(super) drawn: usize,
    pub(super) instances: usize,
}

impl KeptList {
    /// Forget the list: nothing of the next one is taken from it.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The start of `next` that is as it is held, whatever comes after it.
    pub(super) fn start_of(&self, next: &[WorldBatch]) -> Start {
        let same = self
            .batches
            .iter()
            .zip(next)
            .take_while(|(a, b)| a == b)
            .count();
        let mut kept = same;
        // The batches looked at so far: those from here on.
        let (mut old, mut new) = (self.batches.len(), next.len());
        loop {
            let rest = self.batches[kept..old]
                .iter()
                .chain(&next[kept.min(new)..new]);
            let shared = rest
                .flat_map(|b| &b.instances)
                .filter_map(|m| self.first.get(&matrix_key(m)))
                .fold(kept, |least, &first| least.min(first));
            if shared == kept {
                break;
            }
            // The batches between are the same in both lists: from now on they are looked at once.
            (old, new) = (kept, 0);
            kept = shared;
        }
        let start = &self.batches[..kept];
        Start {
            batches: kept,
            drawn: start.iter().filter(|b| !b.instances.is_empty()).count(),
            instances: start.iter().map(|b| b.instances.len()).sum(),
        }
    }

    /// Hold `next`, whose first `kept` batches are the ones held.
    pub(super) fn replace(&mut self, kept: usize, next: Vec<WorldBatch>) {
        for m in self.batches[kept..].iter().flat_map(|b| &b.instances) {
            let key = matrix_key(m);
            if self.first.get(&key).is_some_and(|&first| first >= kept) {
                self.first.remove(&key);
            }
        }
        self.batches.truncate(kept);
        for b in next.into_iter().skip(kept) {
            let at = self.batches.len();
            for m in &b.instances {
                self.first.entry(matrix_key(m)).or_insert(at);
            }
            self.batches.push(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::MeshHandle;
    use super::*;
    use ss2_core::math::{Mat4, Vec3};

    fn batch(tint: f32, at: &[f32]) -> WorldBatch {
        WorldBatch {
            mesh: MeshHandle {
                generation: 0,
                index: 0,
            },
            texture: None,
            tint: [tint; 4],
            alpha_cutoff: None,
            instances: at
                .iter()
                .map(|x| Mat4::from_translation(Vec3::new(*x, 0.0, 0.0)))
                .collect(),
            lightmap: None,
            shade: None,
            passes: Vec::new(),
        }
    }

    fn held(list: &[WorldBatch]) -> KeptList {
        let mut k = KeptList::default();
        k.replace(0, list.to_vec());
        k
    }

    #[test]
    fn the_unchanged_start_is_kept_and_counted() {
        let list = [batch(1.0, &[1.0, 2.0]), batch(1.0, &[]), batch(1.0, &[3.0])];
        let mut next = list.to_vec();
        next[2] = batch(1.0, &[4.0]);
        let start = held(&list).start_of(&next);
        assert_eq!(
            start,
            Start {
                batches: 2,
                drawn: 1,
                instances: 2
            }
        );
        assert_eq!(held(&list).start_of(&list).batches, 3);
        assert_eq!(held(&list).start_of(&list[..1]).batches, 1);
        assert_eq!(KeptList::default().start_of(&list), Start::default());
    }

    /// Batch 1 shares a placement with batch 2, and batch 2 one with what comes, went or stays after it.
    #[test]
    fn the_start_ends_before_a_model_that_goes_on_after_it() {
        let level = [
            batch(1.0, &[1.0]),
            batch(1.0, &[2.0]),
            batch(1.0, &[2.0, 3.0]),
        ];
        let with = |b: WorldBatch| level.iter().cloned().chain([b]).collect::<Vec<_>>();
        let (joined, apart) = (with(batch(2.0, &[3.0])), with(batch(2.0, &[9.0])));
        assert_eq!(held(&apart).start_of(&joined).batches, 1, "a part comes");
        assert_eq!(held(&joined).start_of(&apart).batches, 1, "a part goes");
        assert_eq!(held(&joined).start_of(&level).batches, 1);
        assert_eq!(held(&apart).start_of(&level).batches, 3);
        assert_eq!(held(&joined).start_of(&joined).batches, 4);
    }

    #[test]
    fn a_list_put_together_step_by_step_is_held_as_one_given_whole() {
        let level = [batch(1.0, &[1.0]), batch(1.0, &[2.0])];
        let mut k = held(&level);
        for step in 0..5 {
            let mut next = level.to_vec();
            next.push(batch(3.0, &[10.0 + step as f32]));
            let start = k.start_of(&next);
            assert_eq!(start.batches, 2);
            k.replace(start.batches, next.clone());
            let whole = held(&next);
            assert!(k.batches == whole.batches && k.first == whole.first);
        }
    }
}
