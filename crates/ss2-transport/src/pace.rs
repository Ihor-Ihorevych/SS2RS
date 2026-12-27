//! How many snapshots a client's line takes (T08-142).
//!
//! A line that carries less than it is given keeps what does not fit in a queue, and the queue grows for as long as that goes on:
//! every snapshot arrives, seconds after it was made. The host sees it by the confirmations, which take longer than they did at
//! best. So only so many snapshots may be on their way at once: as many as keep about one of them waiting. The next one goes out
//! when another has arrived, and the client gets fewer snapshots, and new ones.
//!
//! What the best round trip is cannot be learnt from a full line, or its queue would be taken for a longer way, and grow. Now and
//! then a full line is left to run empty, and one snapshot alone on it tells.

use std::collections::VecDeque;

/// By how much a confirmation may be later than the best ones before the line counts as full: jitter and the frames of both
/// machines.
const SLACK_US: u64 = 90_000;
/// However full the line is, a snapshot goes out this long after the one before, or half as long again as a confirmation takes
/// when that is longer (up to [`MAX_PAUSE_US`]): they may all have been lost.
const PAUSE_US: u64 = 250_000;
const MAX_PAUSE_US: u64 = 1_000_000;
/// The best round trip is the shortest one of a while of this length; a full line is measured after it has been full for a
/// moment, and then once in such a while.
const WINDOW_US: u64 = 10_000_000;
const FULL_FOR_US: u64 = 1_500_000;
/// The most snapshots that may be on their way: no limit for any line that has room.
const MAX_ROOM: f64 = 64.0;
/// The most snapshots remembered.
const MAX_OUT: usize = 128;

/// What the host knows of the snapshots on their way to one client.
#[derive(Debug)]
pub struct Pace {
    /// The snapshots sent after the newest confirmed one, oldest first.
    out: VecDeque<Out>,
    sent_us: u64,
    /// How many may be on their way.
    room: f64,
    /// The best round trip, and what one takes lately.
    best_us: Option<u64>,
    lately_us: u64,
    /// The shortest round trip of the present window, and when it began.
    least_us: u64,
    began_us: u64,
    /// Whether the last snapshot took the last room, and since when the line has been full: since when that and late
    /// confirmations came together.
    no_room: bool,
    full_us: Option<u64>,
    /// When a full line was measured last.
    measured_us: Option<u64>,
    /// The next snapshot goes out when no other is on its way.
    measuring: bool,
}

#[derive(Debug)]
struct Out {
    tick: u32,
    at_us: u64,
    /// No other was on its way when this one was sent.
    alone: bool,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            out: VecDeque::new(),
            sent_us: 0,
            room: MAX_ROOM,
            best_us: None,
            lately_us: 0,
            least_us: u64::MAX,
            began_us: 0,
            no_room: false,
            full_us: None,
            measured_us: None,
            measuring: false,
        }
    }
}

impl Pace {
    /// The snapshot of `tick` goes out.
    pub fn note_sent(&mut self, tick: u32, now_us: u64) {
        self.sent_us = now_us;
        let alone = self.out.is_empty();
        self.out.push_back(Out {
            tick,
            at_us: now_us,
            alone,
        });
        self.no_room = self.out.len() as f64 >= self.room;
        if self.out.len() > MAX_OUT {
            self.out.pop_front();
        }
    }

    /// What was sent up to now says nothing of the line: the client's machine stood still.
    pub fn forget_sent(&mut self) {
        self.out.clear();
    }

    /// The client has confirmed the snapshot of `tick`.
    pub fn note_ack(&mut self, tick: u32, now_us: u64) {
        let on_their_way = self.out.len();
        while self.out.front().is_some_and(|o| o.tick <= tick) {
            let Some(o) = self.out.pop_front() else {
                return;
            };
            if o.tick == tick {
                let took_us = now_us.saturating_sub(o.at_us);
                self.note_round_trip(took_us, o.alone, on_their_way, now_us);
            }
        }
    }

    fn note_round_trip(&mut self, took_us: u64, alone: bool, on_their_way: usize, now_us: u64) {
        self.lately_us = match self.best_us {
            // One that is far too late is no jitter.
            Some(_) => {
                ((self.lately_us * 3 + took_us) / 4).max(took_us.saturating_sub(2 * SLACK_US))
            }
            None => took_us,
        };
        if self.measuring && alone {
            self.best_us = Some(took_us);
            self.lately_us = took_us;
            self.measuring = false;
            self.measured_us = Some(now_us);
            self.begin(now_us);
        }
        let best = self.best_us.map_or(took_us, |b| b.min(took_us));
        self.best_us = Some(best);
        self.least_us = self.least_us.min(took_us);
        let good = best + SLACK_US;
        if self.lately_us > good {
            self.room = self.room.min(on_their_way as f64 + 1.0);
            if self.no_room {
                self.full_us.get_or_insert(now_us);
            }
        } else {
            self.full_us = None;
        }
        if self.lately_us <= best + SLACK_US / 2 {
            self.room += 1.0;
        } else {
            // Over a round trip the room goes to as many as were on their way without the wait, and one more.
            let share = (good as f64 / self.lately_us as f64).min(1.0);
            let to = self.room * share + 1.0;
            self.room += (to - self.room) / self.room;
        }
        self.room = self.room.clamp(1.0, MAX_ROOM);
        let long_ago = |at: u64, us: u64| now_us.saturating_sub(at) >= us;
        if self.full_us.is_some_and(|at| long_ago(at, FULL_FOR_US)) {
            if self.measured_us.is_none_or(|at| long_ago(at, WINDOW_US)) {
                self.measuring = true;
            }
        } else if long_ago(self.began_us, WINDOW_US) {
            if self.full_us.is_none() {
                self.best_us = Some(self.least_us);
            }
            self.begin(now_us);
        }
    }

    fn begin(&mut self, now_us: u64) {
        self.began_us = now_us;
        self.least_us = u64::MAX;
        self.full_us = None;
    }

    /// What a confirmation takes lately when that is late: the line is full.
    #[must_use]
    pub fn late_us(&self) -> Option<u64> {
        self.best_us
            .is_some_and(|best| self.lately_us > best + SLACK_US)
            .then_some(self.lately_us)
    }

    /// Whether another snapshot may go out now.
    #[must_use]
    pub fn is_open(&self, now_us: u64) -> bool {
        let free = if self.measuring {
            self.out.is_empty()
        } else {
            (self.out.len() as f64) < self.room
        };
        free || now_us.saturating_sub(self.sent_us)
            >= (self.lately_us * 3 / 2).clamp(PAUSE_US, MAX_PAUSE_US)
    }
}
