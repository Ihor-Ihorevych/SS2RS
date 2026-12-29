//! Multi-touch tracking (T03-004): fingers down, up and moving, **who owns each finger**, and the two gestures every
//! touch screen needs, the tap and the drag.
//!
//! The platform reports a finger as `(id, phase, x, y)` ([`ss2_platform_api::InputEvent::Touch`]). A game that has
//! a move stick under the left thumb and a look pad under the right one needs more than that: a finger must belong to
//! *one* of them from the moment it touches down until it lifts, however far it wanders, so that a thumb that slides
//! out of the stick's circle still steers, and a second finger that lands on the look pad does not take the first
//! one's place. [`TouchTracker`] does that bookkeeping and nothing else: the caller decides what a new finger belongs to
//! (an `owner` of its own type, or none to ignore the finger), and gets back one [`FingerEvent`] per report, tagged
//! with that owner.
//!
//! Pure data, no windowing: the tests feed simulated multi-touch sequences. Times are seconds on any clock the caller
//! keeps (the app's own), compared only with each other.

use std::collections::BTreeMap;

use ss2_platform_api::TouchPhase;

/// A position in window pixels, origin top-left, y down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// X in window pixels.
    pub x: f32,
    /// Y in window pixels.
    pub y: f32,
}

impl Point {
    /// A point.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// The distance to `other`.
    pub fn distance(self, other: Point) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// What makes a touch a tap or a long press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureConfig {
    /// A finger that stays within this many pixels of where it landed is still (a tap, a press); a finger lifts a little
    /// as it goes up and shakes as it comes down, so this is not zero.
    pub slop: f32,
    /// A still finger that lifts within this many seconds is a tap.
    pub tap_seconds: f32,
    /// A still finger that stays down this long is a long press.
    pub long_press_seconds: f32,
}

impl Default for GestureConfig {
    /// The values phones use: about 8 mm of slop on a 400 dpi screen is 120 px, but games feel better with less, so
    /// this is `24` px; a tap is under a third of a second, a long press over half a second.
    fn default() -> Self {
        Self {
            slop: 24.0,
            tap_seconds: 0.3,
            long_press_seconds: 0.5,
        }
    }
}

/// A finger that is down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finger<O> {
    /// What the finger belongs to, decided when it landed.
    pub owner: O,
    /// Where it landed.
    pub start: Point,
    /// Where it is.
    pub at: Point,
    /// When it landed.
    pub down_at: f32,
    /// The farthest it has been from where it landed.
    pub farthest: f32,
}

/// What a report about a finger came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FingerEvent<O> {
    /// A finger landed and has an owner now.
    Down {
        /// The platform's id of the finger.
        id: u64,
        /// Its owner.
        owner: O,
        /// Where it landed.
        at: Point,
    },
    /// A finger moved.
    Moved {
        /// The platform's id of the finger.
        id: u64,
        /// Its owner.
        owner: O,
        /// Where it is now.
        at: Point,
        /// How far it moved since the last report about it.
        delta: Point,
        /// How far it is from where it landed.
        from_start: Point,
    },
    /// A finger lifted.
    Up {
        /// The platform's id of the finger.
        id: u64,
        /// Its owner.
        owner: O,
        /// Where it lifted.
        at: Point,
        /// It stayed within the slop and lifted quickly: a tap.
        tap: bool,
    },
    /// The system took the finger away (a gesture of the system's own, the app going to the background).
    Cancelled {
        /// The platform's id of the finger.
        id: u64,
        /// Its owner.
        owner: O,
    },
}

/// The fingers that are down and what they belong to.
#[derive(Clone, Debug)]
pub struct TouchTracker<O> {
    config: GestureConfig,
    fingers: BTreeMap<u64, Finger<O>>,
}

impl<O: Copy> Default for TouchTracker<O> {
    fn default() -> Self {
        Self::new(GestureConfig::default())
    }
}

impl<O: Copy> TouchTracker<O> {
    /// A tracker with no finger down.
    pub fn new(config: GestureConfig) -> Self {
        Self {
            config,
            fingers: BTreeMap::new(),
        }
    }

    /// The gesture limits in force.
    pub fn config(&self) -> GestureConfig {
        self.config
    }

    /// How many fingers are down (and owned).
    pub fn len(&self) -> usize {
        self.fingers.len()
    }

    /// Whether no finger is down.
    pub fn is_empty(&self) -> bool {
        self.fingers.is_empty()
    }

    /// The finger `id`, if it is down.
    pub fn finger(&self, id: u64) -> Option<&Finger<O>> {
        self.fingers.get(&id)
    }

    /// Every finger that is down, by id.
    pub fn fingers(&self) -> impl Iterator<Item = (u64, &Finger<O>)> {
        self.fingers.iter().map(|(id, finger)| (*id, finger))
    }

    /// Give the finger `id`, if it is down, another owner (a finger that landed on a button and turned out to be a drag).
    /// Where it landed and when stay as they were.
    pub fn set_owner(&mut self, id: u64, owner: O) {
        if let Some(finger) = self.fingers.get_mut(&id) {
            finger.owner = owner;
        }
    }

    /// Whether the finger `id` is down, has stayed within the slop and has been down for the long-press time.
    pub fn is_long_press(&self, id: u64, now: f32) -> bool {
        self.fingers.get(&id).is_some_and(|f| {
            f.farthest <= self.config.slop && now - f.down_at >= self.config.long_press_seconds
        })
    }

    /// One report from the platform at time `now`. `claim` is asked for the owner of a finger that has just landed
    /// (and is not asked otherwise): `None` means nobody wants it, and every later report about it is ignored.
    ///
    /// Reports about a finger that is not down (a move or a lift of one nobody claimed, a repeat) and positions that
    /// are not numbers give `None`. A landing on an id that is still down (a lift was lost) first cancels the old
    /// finger: the cancel is the *first* of the two events, so use [`TouchTracker::event_all`] when that matters;
    /// this returns the landing.
    pub fn event(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: Point,
        now: f32,
        claim: impl FnOnce(Point) -> Option<O>,
    ) -> Option<FingerEvent<O>> {
        self.event_all(id, phase, at, now, claim).pop()
    }

    /// Like [`TouchTracker::event`], but all the events the report came to, in order (one, or two when a landing on a
    /// finger that was still down cancelled it first).
    pub fn event_all(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: Point,
        now: f32,
        claim: impl FnOnce(Point) -> Option<O>,
    ) -> Vec<FingerEvent<O>> {
        let mut out = Vec::new();
        if !at.is_finite() {
            return out;
        }
        match phase {
            TouchPhase::Started => {
                if let Some(old) = self.fingers.remove(&id) {
                    out.push(FingerEvent::Cancelled {
                        id,
                        owner: old.owner,
                    });
                }
                if let Some(owner) = claim(at) {
                    self.fingers.insert(
                        id,
                        Finger {
                            owner,
                            start: at,
                            at,
                            down_at: now,
                            farthest: 0.0,
                        },
                    );
                    out.push(FingerEvent::Down { id, owner, at });
                }
            }
            TouchPhase::Moved => {
                if let Some(finger) = self.fingers.get_mut(&id) {
                    let delta = Point::new(at.x - finger.at.x, at.y - finger.at.y);
                    finger.at = at;
                    finger.farthest = finger.farthest.max(at.distance(finger.start));
                    out.push(FingerEvent::Moved {
                        id,
                        owner: finger.owner,
                        at,
                        delta,
                        from_start: Point::new(at.x - finger.start.x, at.y - finger.start.y),
                    });
                }
            }
            TouchPhase::Ended => {
                if let Some(finger) = self.fingers.remove(&id) {
                    let farthest = finger.farthest.max(at.distance(finger.start));
                    let tap = farthest <= self.config.slop
                        && now - finger.down_at <= self.config.tap_seconds;
                    out.push(FingerEvent::Up {
                        id,
                        owner: finger.owner,
                        at,
                        tap,
                    });
                }
            }
            TouchPhase::Cancelled => {
                if let Some(finger) = self.fingers.remove(&id) {
                    out.push(FingerEvent::Cancelled {
                        id,
                        owner: finger.owner,
                    });
                }
            }
        }
        out
    }

    /// Let go of every finger (the app lost the focus, the window went away): one [`FingerEvent::Cancelled`] each, by id.
    pub fn cancel_all(&mut self) -> Vec<FingerEvent<O>> {
        std::mem::take(&mut self.fingers)
            .into_iter()
            .map(|(id, finger)| FingerEvent::Cancelled {
                id,
                owner: finger.owner,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who a finger belongs to in these tests: the left half of a 1000-pixel-wide screen is the stick's, the right
    /// half the look pad's.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Who {
        Stick,
        Look,
    }

    fn by_half(at: Point) -> Option<Who> {
        Some(if at.x < 500.0 { Who::Stick } else { Who::Look })
    }

    fn feed(
        tracker: &mut TouchTracker<Who>,
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
        now: f32,
    ) -> Option<FingerEvent<Who>> {
        tracker.event(id, phase, Point::new(x, y), now, by_half)
    }

    #[test]
    fn two_thumbs_each_keep_their_own_finger_however_far_it_wanders() {
        let mut t = TouchTracker::default();
        let down = feed(&mut t, 7, TouchPhase::Started, 100.0, 800.0, 0.0);
        assert_eq!(
            down,
            Some(FingerEvent::Down {
                id: 7,
                owner: Who::Stick,
                at: Point::new(100.0, 800.0)
            })
        );
        feed(&mut t, 9, TouchPhase::Started, 800.0, 500.0, 0.1);
        assert_eq!(t.len(), 2);
        // The left thumb slides across the middle of the screen and far into the look pad's half: still the stick's.
        let moved = feed(&mut t, 7, TouchPhase::Moved, 900.0, 700.0, 0.2);
        let Some(FingerEvent::Moved {
            owner, delta, at, ..
        }) = moved
        else {
            panic!("a move: {moved:?}");
        };
        assert_eq!(owner, Who::Stick);
        assert_eq!(at, Point::new(900.0, 700.0));
        assert_eq!(delta, Point::new(800.0, -100.0));
        // The right thumb moves: its own.
        let moved = feed(&mut t, 9, TouchPhase::Moved, 790.0, 520.0, 0.3);
        let Some(FingerEvent::Moved {
            owner,
            delta,
            from_start,
            ..
        }) = moved
        else {
            panic!("a move: {moved:?}");
        };
        assert_eq!(owner, Who::Look);
        assert_eq!(delta, Point::new(-10.0, 20.0));
        assert_eq!(from_start, Point::new(-10.0, 20.0));
        // The left thumb lifts: the right one stays.
        let up = feed(&mut t, 7, TouchPhase::Ended, 900.0, 700.0, 0.4);
        assert!(matches!(
            up,
            Some(FingerEvent::Up {
                id: 7,
                owner: Who::Stick,
                tap: false,
                ..
            })
        ));
        assert_eq!(t.len(), 1);
        assert_eq!(t.finger(9).map(|f| f.owner), Some(Who::Look));
    }

    #[test]
    fn a_quick_still_touch_is_a_tap_and_a_slow_or_wandering_one_is_not() {
        let mut t = TouchTracker::default();
        feed(&mut t, 1, TouchPhase::Started, 600.0, 300.0, 0.0);
        let up = feed(&mut t, 1, TouchPhase::Ended, 604.0, 301.0, 0.15);
        assert!(
            matches!(up, Some(FingerEvent::Up { tap: true, .. })),
            "{up:?}"
        );
        // Too slow.
        feed(&mut t, 2, TouchPhase::Started, 600.0, 300.0, 1.0);
        let up = feed(&mut t, 2, TouchPhase::Ended, 600.0, 300.0, 1.6);
        assert!(
            matches!(up, Some(FingerEvent::Up { tap: false, .. })),
            "{up:?}"
        );
        // Too far, even though it came back: a drag is not a tap.
        feed(&mut t, 3, TouchPhase::Started, 600.0, 300.0, 2.0);
        feed(&mut t, 3, TouchPhase::Moved, 700.0, 300.0, 2.05);
        feed(&mut t, 3, TouchPhase::Moved, 600.0, 300.0, 2.1);
        let up = feed(&mut t, 3, TouchPhase::Ended, 600.0, 300.0, 2.15);
        assert!(
            matches!(up, Some(FingerEvent::Up { tap: false, .. })),
            "{up:?}"
        );
    }

    #[test]
    fn a_still_finger_held_long_enough_is_a_long_press() {
        let mut t = TouchTracker::default();
        feed(&mut t, 1, TouchPhase::Started, 600.0, 300.0, 0.0);
        assert!(!t.is_long_press(1, 0.3));
        assert!(t.is_long_press(1, 0.6));
        feed(&mut t, 1, TouchPhase::Moved, 650.0, 300.0, 0.7);
        assert!(!t.is_long_press(1, 0.9), "a finger that moved is dragging");
        assert!(!t.is_long_press(5, 0.9), "no such finger");
    }

    #[test]
    fn a_finger_nobody_claims_is_ignored_for_its_whole_life() {
        let mut t: TouchTracker<Who> = TouchTracker::default();
        let none = |_: Point| None;
        assert_eq!(
            t.event(4, TouchPhase::Started, Point::new(1.0, 1.0), 0.0, none),
            None
        );
        assert!(t.is_empty());
        assert_eq!(
            t.event(4, TouchPhase::Moved, Point::new(5.0, 5.0), 0.1, by_half),
            None,
            "the claim is not asked again for a move"
        );
        assert_eq!(
            t.event(4, TouchPhase::Ended, Point::new(5.0, 5.0), 0.2, by_half),
            None
        );
    }

    #[test]
    fn a_landing_on_a_finger_that_never_lifted_cancels_the_old_one_first() {
        let mut t = TouchTracker::default();
        feed(&mut t, 1, TouchPhase::Started, 100.0, 100.0, 0.0);
        let events = t.event_all(
            1,
            TouchPhase::Started,
            Point::new(800.0, 100.0),
            1.0,
            by_half,
        );
        assert_eq!(
            events,
            vec![
                FingerEvent::Cancelled {
                    id: 1,
                    owner: Who::Stick
                },
                FingerEvent::Down {
                    id: 1,
                    owner: Who::Look,
                    at: Point::new(800.0, 100.0)
                },
            ]
        );
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn cancelling_one_finger_or_all_of_them_says_who_lost_theirs() {
        let mut t = TouchTracker::default();
        feed(&mut t, 2, TouchPhase::Started, 100.0, 100.0, 0.0);
        feed(&mut t, 5, TouchPhase::Started, 900.0, 100.0, 0.0);
        let one = feed(&mut t, 2, TouchPhase::Cancelled, 0.0, 0.0, 0.1);
        assert_eq!(
            one,
            Some(FingerEvent::Cancelled {
                id: 2,
                owner: Who::Stick
            })
        );
        feed(&mut t, 6, TouchPhase::Started, 100.0, 200.0, 0.2);
        assert_eq!(
            t.cancel_all(),
            vec![
                FingerEvent::Cancelled {
                    id: 5,
                    owner: Who::Look
                },
                FingerEvent::Cancelled {
                    id: 6,
                    owner: Who::Stick
                },
            ]
        );
        assert!(t.is_empty());
    }

    #[test]
    fn reports_that_make_no_sense_change_nothing() {
        let mut t = TouchTracker::default();
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Moved, 5.0, 5.0, 0.0),
            None,
            "a move of a finger never seen"
        );
        assert_eq!(feed(&mut t, 1, TouchPhase::Ended, 5.0, 5.0, 0.0), None);
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Started, f32::NAN, 5.0, 0.0),
            None
        );
        assert!(t.is_empty());
        feed(&mut t, 1, TouchPhase::Started, 5.0, 5.0, 0.0);
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Moved, f32::INFINITY, 5.0, 0.1),
            None
        );
        assert_eq!(t.finger(1).map(|f| f.at), Some(Point::new(5.0, 5.0)));
    }
}
