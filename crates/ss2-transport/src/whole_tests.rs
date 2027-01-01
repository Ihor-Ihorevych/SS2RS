//! Tests of [`super`]: a line that carries so much in a second and keeps so much waiting.

use super::*;

const TICK_US: u64 = 16_667;
const FRAGMENT_BYTES: u64 = 1_060;

/// Plays a snapshot of `count` fragments over a line of `rate` bytes a second with a queue of `queue` bytes and `way_us` each way.
/// Returns when the client has all of it (microseconds), and how many fragments were sent.
fn play(count: usize, rate: u64, queue: u64, way_us: u64) -> (Option<u64>, usize) {
    let mut whole = Whole::new(1, 0, Vec::new(), count, Some(2 * way_us), 0);
    let (mut free_at, mut sent, mut event) = (0u64, 0usize, 0u64);
    let mut has = vec![false; count];
    let mut confirmations: VecDeque<(u64, u64)> = VecDeque::new();
    let (mut acked, mut complete): (u64, Option<u64>) = (0, None);
    for now in (0..4_000u64).map(|n| n * TICK_US) {
        while let Some((_, e)) = confirmations.pop_front_if(|(at, _)| *at <= now) {
            acked = e;
        }
        if let Some(at) = complete
            && acked == event
        {
            return (Some(at), sent);
        }
        match whole.step(acked, 4, now) {
            Step::Send(range, mark) => {
                for i in range {
                    sent += 1;
                    let begins = free_at.max(now);
                    if (begins - now) * rate / 1_000_000 + FRAGMENT_BYTES > queue {
                        continue;
                    }
                    free_at = begins + FRAGMENT_BYTES * 1_000_000 / rate;
                    has[i] = true;
                    if complete.is_none() && has.iter().all(|h| *h) {
                        complete = Some(free_at + way_us);
                    }
                }
                if mark {
                    event += 1;
                    whole.mark(event, now);
                    confirmations.push_back((free_at.max(now) + 2 * way_us, event));
                }
            }
            Step::Wait => {}
            Step::GiveUp => return (None, sent),
        }
    }
    (None, sent)
}

/// The world of a big level gets in over every line, in little more than the time the line needs for it.
#[test]
fn a_big_world_gets_in_over_a_thin_line() {
    for count in [40, 100, 300] {
        for rate in [15_000, 30_000, 60_000, 250_000] {
            for queue in [20_000, 64_000, 1_000_000] {
                let (at, sent) = play(count, rate, queue, 50_000);
                let words = format!("{count} fragments, {rate} B/s, queue {queue}: {at:?}, {sent}");
                let needs = count as u64 * FRAGMENT_BYTES * 1_000_000 / rate;
                let at = at.expect(&words);
                // (A short queue on a fast line overflows before the delay tells, and then it looks like one that loses some.)
                let short = rate == 250_000 && queue == 20_000;
                let (longer, most) = if short { (4, 4) } else { (3, 2) };
                assert!(at <= needs * longer / 2 + 1_000_000, "{words}");
                assert!(sent <= count * most, "{words}");
            }
        }
    }
}

/// On a fast line it takes no longer than the pace allows and a few round trips.
#[test]
fn a_fast_line_is_used() {
    let (at, sent) = play(300, 12_500_000, 1_000_000, 10_000);
    assert!(at.is_some_and(|at| at < 800_000), "{at:?}");
    assert_eq!(sent, 300);
}

/// What nobody confirms is not poured out: it is sent a little at a time, as often as it may be, and given up.
#[test]
fn a_dead_line_gets_little() {
    let mut whole = Whole::new(1, 0, Vec::new(), 100, None, 0);
    let (mut sent, mut event) = (0, 0);
    for now in (0..60 * 10).map(|n| n * TICK_US) {
        if let Step::Send(range, mark) = whole.step(0, 4, now) {
            sent += range.len();
            if mark {
                event += 1;
                whole.mark(event, now);
            }
        }
    }
    assert!((FIRST_FRAGMENTS..70).contains(&sent), "{sent}");
}

/// A snapshot that arrived but for a fragment is sent again from its end, after the client had a moment to answer.
#[test]
fn the_second_pass_runs_from_the_end() {
    let mut whole = Whole::new(1, 0, Vec::new(), 40, Some(20_000), 0);
    assert_eq!(whole.step(0, 1, 0), Step::Send(0..16, true));
    whole.mark(1, 0);
    assert_eq!(whole.step(0, 1, 10_000), Step::Wait);
    let (mut event, mut passes) = (1, vec![vec![0..16]]);
    let mut last_us = 0;
    for now in (2..).map(|n| n * 10_000) {
        // Every event is confirmed 10 ms later.
        match whole.step(event, 1, now) {
            Step::Send(range, mark) => {
                if passes
                    .last()
                    .is_some_and(|p| p.iter().map(Range::len).sum::<usize>() == 40)
                {
                    assert!(
                        now - last_us >= ANSWER_US,
                        "the client had no time to answer"
                    );
                    passes.push(Vec::new());
                }
                passes.last_mut().expect("one").push(range);
                last_us = now;
                if mark {
                    event += 1;
                    whole.mark(event, now);
                }
            }
            Step::Wait => {}
            Step::GiveUp => break,
        }
    }
    let [first, second] = passes.as_slice() else {
        panic!("two passes: {passes:?}");
    };
    assert!(
        first.windows(2).all(|w| w[0].end == w[1].start),
        "{first:?}"
    );
    assert!(
        second.windows(2).all(|w| w[1].end == w[0].start),
        "{second:?}"
    );
    assert_eq!(
        (second[0].end, second.last().map(|r| r.start)),
        (40, Some(0))
    );
}

/// An event that is sent after the fragments marks them; one that went before them does not.
#[test]
fn only_a_later_event_marks() {
    let mut whole = Whole::new(1, 0, Vec::new(), 20, None, 7);
    assert!(!whole.is_marked_by(7));
    assert!(whole.is_marked_by(8));
    whole.note_events(8);
    assert!(!whole.is_marked_by(8));
}
