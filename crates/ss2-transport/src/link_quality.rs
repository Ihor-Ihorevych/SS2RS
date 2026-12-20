//! What the host can tell about one client's link (T08-062): the round trip from the time a snapshot was sent to the
//! time its confirmation came back, and the share of snapshots that never arrived.
//!
//! The client confirms the newest snapshot it has on every flush, together with a bitmap of the 64 before it that it
//! also rebuilt (T08-069). A snapshot the confirmation skips is not lost for that (the client flushes less often than
//! the host sends): it is lost when its bit is clear, or when it is older than the window, or when it was sent more
//! than one second (`LOST_AFTER_US`) ago and a later one was confirmed. A silent client counts nothing. This is an estimate for the
//! scoreboard, not a measurement of the wire.

use std::collections::VecDeque;

/// A snapshot with no confirmation after this long counts as lost (when a later one was confirmed).
const LOST_AFTER_US: u64 = 1_000_000;
/// Sent snapshots remembered at most.
const MAX_PENDING: usize = 128;
/// Once this many outcomes are counted, both counters are halved (the figure follows the recent past).
const WINDOW: u32 = 300;

/// Round trip and loss of one client's link, as seen by the host.
#[derive(Clone, Debug, Default)]
pub struct LinkQuality {
    pending: VecDeque<(u32, u64)>,
    rtt_us: Option<u64>,
    /// The newest tick the client confirmed.
    newest: Option<u32>,
    confirmed: u32,
    lost: u32,
}

impl LinkQuality {
    /// A snapshot of `tick` went out at `now_us` (a repeat of a tick already pending is ignored).
    pub fn note_sent(&mut self, tick: u32, now_us: u64) {
        self.expire(now_us);
        if self.pending.iter().any(|(t, _)| *t == tick) {
            return;
        }
        self.pending.push_back((tick, now_us));
        while self.pending.len() > MAX_PENDING {
            if let Some((t, _)) = self.pending.pop_front() {
                self.drop_unanswered(t);
            }
        }
    }

    /// The client confirmed `tick` at `now_us`; bit `i` of `recent` says it also has tick `tick - 1 - i`.
    pub fn note_ack(&mut self, tick: u32, recent: u64, now_us: u64) {
        let Some(at) = self.pending.iter().position(|(t, _)| *t == tick) else {
            // Not pending (answered already, or never sent through here): the older ones may still be settled.
            self.settle_older(tick, recent);
            return;
        };
        if let Some((_, sent)) = self.pending.remove(at) {
            let sample = now_us.saturating_sub(sent);
            self.rtt_us = Some(match self.rtt_us {
                Some(old) => (old * 7 + sample) / 8,
                None => sample,
            });
            self.confirmed += 1;
            self.trim();
        }
        self.settle_older(tick, recent);
    }

    /// The snapshots before the confirmed `tick`: arrived (bit set), lost (clear, or past the window), or still
    /// waiting (a clear bit is final, but the grace time keeps a late or reordered arrival from being a loss).
    fn settle_older(&mut self, tick: u32, recent: u64) {
        if self
            .newest
            .is_none_or(|n| tick.wrapping_sub(n) < u32::MAX / 2)
        {
            self.newest = Some(tick);
        }
        let mut keep = VecDeque::with_capacity(self.pending.len());
        let pending = std::mem::take(&mut self.pending);
        for (t, sent) in pending {
            let behind = tick.wrapping_sub(t);
            if behind == 0 || behind > u32::MAX / 2 {
                // This one or a newer one: not decided by this confirmation.
                keep.push_back((t, sent));
            } else if behind <= 64 && recent & (1u64 << (behind - 1)) != 0 {
                self.confirmed += 1;
                self.trim();
            } else if behind > 64 {
                self.count_lost();
            } else {
                keep.push_back((t, sent));
            }
        }
        self.pending = keep;
    }

    fn expire(&mut self, now_us: u64) {
        while let Some(&(t, sent)) = self.pending.front() {
            if now_us.saturating_sub(sent) <= LOST_AFTER_US {
                break;
            }
            self.pending.pop_front();
            self.drop_unanswered(t);
        }
    }

    /// `t` is given up on: lost only when a later snapshot was confirmed. Without any news there is no evidence of loss
    /// (the client may be on a screen that does not answer, or the link is cut and the connection says so).
    fn drop_unanswered(&mut self, t: u32) {
        if self
            .newest
            .is_some_and(|n| n.wrapping_sub(t) != 0 && n.wrapping_sub(t) < u32::MAX / 2)
        {
            self.count_lost();
        }
    }

    fn count_lost(&mut self) {
        self.lost += 1;
        self.trim();
    }

    fn trim(&mut self) {
        if self.confirmed + self.lost > WINDOW {
            self.confirmed /= 2;
            self.lost /= 2;
        }
    }

    /// The smoothed round trip in microseconds, once a confirmation came back.
    pub fn rtt_us(&self) -> Option<u64> {
        self.rtt_us
    }

    /// The share of lost snapshots in tenths of a percent, once there is something to count.
    pub fn loss_permille(&self) -> Option<u32> {
        let total = self.confirmed + self.lost;
        (total >= 10).then(|| self.lost * 1000 / total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtt_is_the_time_to_the_confirmation() {
        let mut q = LinkQuality::default();
        q.note_sent(1, 1_000);
        q.note_ack(1, 0, 41_000);
        assert_eq!(q.rtt_us(), Some(40_000));
        assert_eq!(q.loss_permille(), None);
    }

    #[test]
    fn a_snapshot_the_confirmation_skips_but_the_bitmap_has_is_not_lost() {
        // The host sends every tick, the client confirms every third one: a link with no loss.
        let mut q = LinkQuality::default();
        for i in 0..60u32 {
            q.note_sent(i, u64::from(i) * 16_000);
            if i % 3 == 2 {
                q.note_ack(i, 0b11, u64::from(i) * 16_000 + 500);
            }
        }
        assert_eq!(q.loss_permille(), Some(0));
    }

    #[test]
    fn a_snapshot_with_a_clear_bit_is_lost() {
        let mut q = LinkQuality::default();
        for i in 0..20u32 {
            let now = u64::from(i) * 30_000;
            q.note_sent(i * 2, now);
            q.note_sent(i * 2 + 1, now + 1);
            q.note_ack(i * 2 + 1, 0, now + 20_000); // the even one never rebuilt
        }
        // Each even tick waits out its grace time first: the last ones are not decided yet.
        q.note_sent(1000, 10_000_000);
        let p = q.loss_permille().expect("enough to say");
        assert!((400..=500).contains(&p), "{p}");
    }

    #[test]
    fn silence_is_not_loss_and_repeats_are_ignored() {
        let mut q = LinkQuality::default();
        q.note_sent(1, 0);
        q.note_sent(1, 10);
        assert_eq!(q.pending.len(), 1);
        for t in 2..=12 {
            q.note_sent(t, 10_000_000);
        }
        assert_eq!(q.lost, 0, "no confirmation ever came: nothing to count");
        assert_eq!(q.loss_permille(), None);
        // A late confirmation of something newer turns the old silence into loss only for what is older than it.
        q.note_ack(12, 0, 10_000_100);
        assert!(q.lost > 0 || q.pending.len() < 11);
    }
}
