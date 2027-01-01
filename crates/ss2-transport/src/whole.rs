//! How fast a big whole snapshot goes to one client (T08-188).
//!
//! The world of somebody who joins is some hundred fragments. Sent faster than their line takes them, those that find its queue
//! full are lost, and the same ones are lost again when all are sent again: they would never get in. So the line is measured, and
//! given what it takes. After some fragments an event is put into the stream, and its confirmation says that they have arrived, or
//! are lost: whatever was sent before it has left the line. How many leave it in how long is the line's speed. They go out twice as
//! fast at first, until the confirmations come late, which says that a queue grows; then a little faster than measured while they
//! are prompt and slower while they are late. The client needs to know nothing of this, and the event is an empty one unless the
//! game had one to send anyway.
//!
//! What is missing after the last confirmation was lost: the snapshot is sent again, and from its end, so that what follows a gap
//! is not always the same. Slower when the line was seen to be full; when it only loses some, as fast, and the next passes follow
//! at once.

use std::collections::VecDeque;
use std::ops::Range;

use ss2_net::events::Repeat;

/// This many fragments go out before anything is known of the line; a snapshot of no more is not sent in parts at all.
pub(crate) const FIRST_FRAGMENTS: usize = 16;
/// However slow the line is, this many may be on their way.
const LEAST_FRAGMENTS: f64 = 4.0;
/// The most fragments in a second (about 8 Mbit/s) and in one flush: a joiner's world must not fill the host's own line.
const MOST_PER_SEC: f64 = 1000.0;
const MAX_PER_FLUSH: f64 = 64.0;
/// A confirmation that comes this much later than the best one, and as much again as the line needs for [`OWN_FRAGMENTS`], is late.
const SLACK_US: f64 = 45_000.0;
const OWN_FRAGMENTS: f64 = 2.0;
/// The speed is the best of this many confirmations.
const MEASURES: usize = 8;
/// How much faster than measured the fragments go: at first, later, and while the confirmations are late.
const AT_FIRST: f64 = 2.0;
const PROMPT: f64 = 1.25;
const LATE: f64 = 0.75;
/// As many are on their way as the line takes in its best round trip and this long.
const WAITING_US: f64 = 180_000.0;
/// What goes out in one flush is no more than what the speed gives in this long.
const AT_ONCE_US: f64 = 40_000.0;
/// When something was lost the next pass is no faster than this share of the speed.
const AFTER_LOSS: f64 = 0.7;
/// Up to this many passes follow each other at once on a line that loses some but is not full.
const AT_ONCE_PASSES: u8 = 3;
/// Without a confirmation for three times as long as they take, and at least this long, what is on its way counts as lost.
const LOST_US: u64 = 1_000_000;
/// The client has the last fragment, and this long to say that the snapshot is whole.
const ANSWER_US: u64 = 30_000;

/// Fragments on their way, and the event behind them.
struct Part {
    event: u64,
    fragments: usize,
    at_us: u64,
    /// How many fragments had left the line by then.
    gone: usize,
    /// The event, or one before it, was lost and sent again.
    again: bool,
}

/// A whole snapshot on its way.
pub(crate) struct Whole {
    pub tick: u32,
    pub acked_input_tick: u32,
    pub payload: Vec<u8>,
    count: usize,
    /// How many fragments of this pass are out, and how many passes came before it.
    next: usize,
    passes: u8,
    /// How many were sent in all.
    sent: usize,
    /// Those on their way, and how many were sent after the last part's event.
    parts: VecDeque<Part>,
    loose: usize,
    /// How many have left the line so far, and the speeds measured lately (fragments a second).
    gone: usize,
    speeds: VecDeque<f64>,
    /// The speed is taken to be no more than this, after a loss.
    most: f64,
    /// The number of the last event when this client's events were last sent: a later one comes after the fragments.
    last_event: u64,
    /// The best round trip, and the last one.
    best_us: Option<u64>,
    lately_us: u64,
    /// Whether two confirmations in a row were late once: the line is known. And whether the last one was.
    known: bool,
    was_late: bool,
    /// How many fragments the speed allows now, and when that was reckoned.
    allowed: f64,
    reckoned_us: Option<u64>,
    /// When the last part of this pass was confirmed.
    done_us: Option<u64>,
}

/// What to do for a [`Whole`] in this flush.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Send these fragments, and then, when asked to, call [`Whole::mark`].
    Send(Range<usize>, bool),
    Wait,
    /// It was sent as often as it may be.
    GiveUp,
}

impl Whole {
    /// `count` is the number of fragments of `payload`, `round_trip_us` what the line takes as far as is known,
    /// `last_event` the number of the last event there is.
    pub fn new(
        tick: u32,
        acked_input_tick: u32,
        payload: Vec<u8>,
        count: usize,
        round_trip_us: Option<u64>,
        last_event: u64,
    ) -> Self {
        Self {
            tick,
            acked_input_tick,
            payload,
            count,
            next: 0,
            passes: 0,
            sent: 0,
            parts: VecDeque::new(),
            loose: 0,
            gone: 0,
            speeds: VecDeque::new(),
            most: f64::MAX,
            last_event,
            best_us: round_trip_us,
            lately_us: 0,
            known: false,
            was_late: false,
            allowed: FIRST_FRAGMENTS as f64,
            reckoned_us: None,
            done_us: None,
        }
    }

    /// The client has confirmed the events up to `acked`. `resends`: how often all of it may be sent again.
    pub fn step(&mut self, acked: u64, resends: u8, now_us: u64) -> Step {
        while self.parts.front().is_some_and(|p| p.event <= acked) {
            if let Some(part) = self.parts.pop_front() {
                self.left_the_line(&part, now_us);
            }
        }
        let patience = (self.lately_us * 3).max(LOST_US);
        if self
            .parts
            .front()
            .is_some_and(|p| now_us.saturating_sub(p.at_us) >= patience)
        {
            // All of it is lost, or the line stands still: a few at a time until one arrives.
            self.parts.clear();
            self.speeds.clear();
            self.speeds.push_back(LEAST_FRAGMENTS);
            self.known = true;
        }
        if self.next >= self.count {
            // Once something was lost on a line that has room, the next pass does not wait for the end of this one.
            let at_once = !self.known && (1..AT_ONCE_PASSES).contains(&self.passes);
            if !at_once {
                if !self.parts.is_empty() {
                    return Step::Wait;
                }
                let done = *self.done_us.get_or_insert(now_us);
                if now_us.saturating_sub(done) < ANSWER_US {
                    return Step::Wait;
                }
            }
            if self.passes >= resends {
                return Step::GiveUp;
            }
            self.passes += 1;
            self.next = 0;
            self.done_us = None;
            // A line whose queue was never seen to grow loses some of everything, however slow it goes.
            if self.known || self.passes > AT_ONCE_PASSES {
                self.known = true;
                self.most = self.speed().unwrap_or(MOST_PER_SEC).min(self.most) * AFTER_LOSS;
            }
        }
        let out = self.parts.iter().map(|p| p.fragments).sum::<usize>() + self.loose;
        let (speed, room) = self.pace();
        let since = now_us.saturating_sub(self.reckoned_us.unwrap_or(now_us)) as f64;
        self.reckoned_us = Some(now_us);
        // (The first ones go at once.)
        let least = if self.sent == 0 {
            FIRST_FRAGMENTS as f64
        } else {
            LEAST_FRAGMENTS
        };
        let most = (speed * AT_ONCE_US / 1e6).max(least);
        self.allowed = (self.allowed + speed * since / 1e6).min(most);
        let free = room - out as f64;
        let n = (free.min(self.allowed).min(MAX_PER_FLUSH).max(0.0) as usize)
            .min(self.count - self.next);
        if n == 0 {
            return Step::Wait;
        }
        self.allowed -= n as f64;
        self.sent += n;
        // Every second pass runs from the end.
        let (from, to) = (self.next, self.next + n);
        let range = if self.passes % 2 == 1 {
            self.count - to..self.count - from
        } else {
            from..to
        };
        self.next = to;
        self.loose += n;
        let mark = self.loose as f64 >= (room / 4.0).max(2.0)
            || free - (n as f64) < 1.0
            || to == self.count;
        Step::Send(range, mark)
    }

    /// Whether the event numbered `latest` comes after the fragments just sent.
    pub fn is_marked_by(&self, latest: u64) -> bool {
        latest > self.last_event
    }

    /// The event numbered `event` follows the fragments sent so far.
    pub fn mark(&mut self, event: u64, now_us: u64) {
        self.parts.push_back(Part {
            event,
            fragments: std::mem::take(&mut self.loose),
            at_us: now_us,
            gone: self.gone,
            again: false,
        });
    }

    /// The event numbered `event` was lost and sent again. How long its confirmation takes, and that of those after it, does not
    /// measure the line.
    pub fn was_sent_again(&mut self, event: u64) {
        for part in self.parts.iter_mut().filter(|p| p.event >= event) {
            part.again = true;
        }
    }

    /// The events up to `latest` are sent before the next fragments.
    pub fn note_events(&mut self, latest: u64) {
        self.last_event = latest;
    }

    /// How events are repeated meanwhile, when they would be as `usual` without it: they wait behind the fragments, and what is
    /// sent again before its confirmation can be there takes the line from them.
    pub fn repeat(&self, usual: Repeat) -> Repeat {
        let takes = if self.speeds.is_empty() {
            LOST_US
        } else {
            self.lately_us * 3 / 2
        };
        Repeat {
            copies: if self.known { 2 } else { usual.copies },
            pause_us: usual.pause_us.max(takes),
        }
    }

    /// The speed of the line, fragments a second, once something has been confirmed.
    fn speed(&self) -> Option<f64> {
        self.speeds.iter().copied().reduce(f64::max)
    }

    /// Whether the last confirmation was late, on a line of `speed`.
    fn is_late(&self, speed: f64) -> bool {
        let best = self.best_us.unwrap_or(self.lately_us) as f64;
        self.lately_us as f64 > best + SLACK_US + OWN_FRAGMENTS * 1e6 / speed
    }

    /// How many fragments a second go out now, and how many may be on their way.
    fn pace(&self) -> (f64, f64) {
        let Some(speed) = self.speed() else {
            return (0.0, FIRST_FRAGMENTS as f64);
        };
        let faster = match (self.known, self.was_late) {
            (false, _) => AT_FIRST,
            (true, false) => PROMPT,
            (true, true) => LATE,
        };
        let speed = speed.min(self.most);
        let waiting = self.best_us.unwrap_or(0) as f64 + WAITING_US;
        let room = speed * waiting / 1e6 * if self.known { 1.0 } else { AT_FIRST };
        (
            (speed * faster).min(MOST_PER_SEC),
            room.max(LEAST_FRAGMENTS),
        )
    }

    /// `part` has left the line.
    fn left_the_line(&mut self, part: &Part, now_us: u64) {
        self.gone += part.fragments;
        if part.again && !self.speeds.is_empty() {
            return;
        }
        let took = now_us.saturating_sub(part.at_us).max(1);
        self.lately_us = took;
        self.best_us = Some(self.best_us.map_or(took, |best| best.min(took)));
        let speed = (self.gone - part.gone) as f64 * 1e6 / took as f64;
        self.speeds.push_back(speed);
        while self.speeds.len() > MEASURES {
            self.speeds.pop_front();
        }
        // (One alone may be an event that was lost and sent again.)
        let late = self.is_late(self.speed().unwrap_or(speed));
        self.known |= late && self.was_late;
        self.was_late = late;
    }
}

#[cfg(test)]
#[path = "whole_tests.rs"]
mod tests;
