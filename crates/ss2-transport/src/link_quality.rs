//! What the host can tell about one client's link (T08-062): the round trip from the time a snapshot was sent to the
//! time its confirmation came back, and the share of snapshots that were never confirmed.
//!
//! The client confirms the newest snapshot it has on every flush, so a snapshot that is skipped by a later
//! confirmation was most likely lost. This is an estimate for the scoreboard, not a measurement of the wire.

use std::collections::VecDeque;

/// A snapshot with no confirmation after this long counts as lost.
const LOST_AFTER_US: u64 = 1_500_000;
/// Sent snapshots remembered at most.
const MAX_PENDING: usize = 128;
/// Once this many outcomes are counted, both counters are halved (the figure follows the recent past).
const WINDOW: u32 = 300;

/// Round trip and loss of one client's link, as seen by the host.
#[derive(Clone, Debug, Default)]
pub struct LinkQuality {
    pending: VecDeque<(u32, u64)>,
    rtt_us: Option<u64>,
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
            self.pending.pop_front();
            self.count_lost();
        }
    }

    /// The client confirmed `tick` at `now_us`.
    pub fn note_ack(&mut self, tick: u32, now_us: u64) {
        let Some(at) = self.pending.iter().position(|(t, _)| *t == tick) else {
            return;
        };
        // Older snapshots are skipped by this confirmation: they did not arrive (or arrived out of date).
        for _ in 0..at {
            self.pending.pop_front();
            self.count_lost();
        }
        if let Some((_, sent)) = self.pending.pop_front() {
            let sample = now_us.saturating_sub(sent);
            self.rtt_us = Some(match self.rtt_us {
                Some(old) => (old * 7 + sample) / 8,
                None => sample,
            });
            self.confirmed += 1;
            self.trim();
        }
    }

    fn expire(&mut self, now_us: u64) {
        while self
            .pending
            .front()
            .is_some_and(|(_, sent)| now_us.saturating_sub(*sent) > LOST_AFTER_US)
        {
            self.pending.pop_front();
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
        q.note_ack(1, 41_000);
        assert_eq!(q.rtt_us(), Some(40_000));
        assert_eq!(q.loss_permille(), None);
    }

    #[test]
    fn a_skipped_snapshot_counts_as_lost() {
        let mut q = LinkQuality::default();
        for i in 0..20u32 {
            let now = u64::from(i) * 30_000;
            q.note_sent(i * 2, now);
            q.note_sent(i * 2 + 1, now + 1);
            q.note_ack(i * 2 + 1, now + 20_000); // the even one never confirmed
        }
        assert_eq!(q.loss_permille(), Some(500));
    }

    #[test]
    fn silence_expires_into_loss_and_repeats_are_ignored() {
        let mut q = LinkQuality::default();
        q.note_sent(1, 0);
        q.note_sent(1, 10);
        assert_eq!(q.pending.len(), 1);
        for t in 2..=12 {
            q.note_sent(t, 10_000_000);
        }
        assert_eq!(q.lost, 1);
    }
}
