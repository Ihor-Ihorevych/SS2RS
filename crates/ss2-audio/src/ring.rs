//! A lock-free single-producer, single-consumer ring of stereo frames: how the mixer thread hands finished audio to the device
//! callback (T06-001).
//!
//! The device callback **must not allocate and must not wait on a lock another thread may hold**, so the only things it touches are
//! this ring (atomics, no `unsafe`: every `f32` is stored as its bits in an `AtomicU32`) and a few counters. One side writes whole
//! frames and then publishes them with a release store of the write position; the other reads up to what it has seen published
//! with an acquire load and then releases the room it freed. Positions only ever grow (they wrap after 2^64 frames, which is
//! never), and a slot is `position % capacity`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

struct Ring {
    /// `capacity * 2` interleaved samples as bits.
    slots: Box<[AtomicU32]>,
    capacity: usize,
    /// Frames ever written (published).
    head: AtomicUsize,
    /// Frames ever read (released).
    tail: AtomicUsize,
}

/// The writing end: the mixer thread.
pub struct RingWriter {
    ring: Arc<Ring>,
}

/// The reading end: the device callback (or the null device).
pub struct RingReader {
    ring: Arc<Ring>,
}

/// A ring holding `capacity_frames` stereo frames (at least 1).
pub fn frame_ring(capacity_frames: usize) -> (RingWriter, RingReader) {
    let capacity = capacity_frames.max(1);
    let slots: Box<[AtomicU32]> = (0..capacity * 2).map(|_| AtomicU32::new(0)).collect();
    let ring = Arc::new(Ring {
        slots,
        capacity,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (
        RingWriter {
            ring: Arc::clone(&ring),
        },
        RingReader { ring },
    )
}

impl RingWriter {
    /// How many frames fit in the ring in all.
    pub fn capacity(&self) -> usize {
        self.ring.capacity
    }

    /// Frames written and not yet read.
    pub fn queued(&self) -> usize {
        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    /// Frames that can be written now.
    pub fn free(&self) -> usize {
        self.ring.capacity - self.queued()
    }

    /// Write whole frames of interleaved stereo `samples` (a trailing odd sample is ignored); returns how many frames were
    /// written, which is fewer than offered when the ring is full.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        let frames = (samples.len() / 2).min(self.free());
        let head = self.ring.head.load(Ordering::Relaxed);
        for f in 0..frames {
            let slot = (head.wrapping_add(f) % self.ring.capacity) * 2;
            self.ring.slots[slot].store(samples[2 * f].to_bits(), Ordering::Relaxed);
            self.ring.slots[slot + 1].store(samples[2 * f + 1].to_bits(), Ordering::Relaxed);
        }
        self.ring
            .head
            .store(head.wrapping_add(frames), Ordering::Release);
        frames
    }
}

impl RingReader {
    /// Frames ready to read.
    pub fn available(&self) -> usize {
        let tail = self.ring.tail.load(Ordering::Relaxed);
        let head = self.ring.head.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    /// Hand up to `max` frames to `each(left, right)` in order and release them; returns how many were read. Allocation-free and
    /// wait-free: this is what the device callback calls.
    pub fn read_with(&mut self, max: usize, mut each: impl FnMut(f32, f32)) -> usize {
        let tail = self.ring.tail.load(Ordering::Relaxed);
        let head = self.ring.head.load(Ordering::Acquire);
        let frames = head.wrapping_sub(tail).min(max);
        for f in 0..frames {
            let slot = (tail.wrapping_add(f) % self.ring.capacity) * 2;
            each(
                f32::from_bits(self.ring.slots[slot].load(Ordering::Relaxed)),
                f32::from_bits(self.ring.slots[slot + 1].load(Ordering::Relaxed)),
            );
        }
        self.ring
            .tail
            .store(tail.wrapping_add(frames), Ordering::Release);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_out_in_order_across_the_wrap() {
        let (mut w, mut r) = frame_ring(5);
        let mut next = 0.0f32;
        let mut expect = 0.0f32;
        for round in 0..40 {
            let n = 1 + round % 4;
            let block: Vec<f32> = (0..n)
                .flat_map(|_| {
                    let v = [next, -next];
                    next += 1.0;
                    v
                })
                .collect();
            assert_eq!(w.push(&block), n);
            let got = r.read_with(10, |l, rr| {
                assert_eq!((l, rr), (expect, -expect));
                expect += 1.0;
            });
            assert_eq!(got, n);
        }
        assert_eq!(r.available(), 0);
    }

    #[test]
    fn a_full_ring_takes_only_what_fits_and_gives_the_room_back_on_read() {
        let (mut w, mut r) = frame_ring(4);
        assert_eq!(w.push(&[1.0; 12]), 4, "six frames offered, room for four");
        assert_eq!((w.free(), w.queued(), r.available()), (0, 4, 4));
        assert_eq!(w.push(&[2.0; 2]), 0);
        assert_eq!(r.read_with(3, |_, _| {}), 3);
        assert_eq!(w.free(), 3);
        assert_eq!(w.push(&[9.0; 4]), 2);
        let mut seen = Vec::new();
        r.read_with(10, |l, _| seen.push(l));
        assert_eq!(seen, vec![1.0, 9.0, 9.0]);
        // An odd trailing sample is not a frame.
        assert_eq!(w.push(&[1.0, 2.0, 3.0]), 1);
    }

    #[test]
    fn the_ends_work_from_two_threads() {
        let (mut w, mut r) = frame_ring(64);
        let total = 200_000usize;
        let writer = std::thread::spawn(move || {
            let mut sent = 0usize;
            while sent < total {
                let n = (total - sent).min(17);
                let block: Vec<f32> = (0..n)
                    .flat_map(|i| [(sent + i) as f32, (sent + i) as f32 + 0.5])
                    .collect();
                sent += w.push(&block);
                // `push` may take fewer frames than offered: resend from `sent` next time.
            }
        });
        let mut expect = 0usize;
        while expect < total {
            r.read_with(31, |l, rr| {
                assert_eq!(l, expect as f32);
                assert_eq!(rr, expect as f32 + 0.5);
                expect += 1;
            });
        }
        writer.join().unwrap();
    }
}
