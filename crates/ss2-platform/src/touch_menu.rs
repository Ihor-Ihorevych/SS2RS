//! One finger on a menu (T03-051): the mouse of a touch screen, with the two things a mouse does not need, **dragging a
//! list to scroll it** (and letting it coast when the finger lifts) and a **long press as the right button**.
//!
//! Since T03-004 the first finger down in a menu is the mouse: landing presses the left button, moving drags (a slider
//! follows the finger), lifting releases (a tap is a click). That stays, and [`MenuTouch`] sits between the finger and
//! those mouse events:
//!
//! * A finger that lands and moves further than the slop **mostly up or down**, on a screen that has a list
//!   ([`MenuContext::scrollable`]), is not a click any more: the press is taken back ([`MenuAction::Cancel`]) and the
//!   finger's vertical movement comes out as [`MenuAction::Scroll`] (window pixels, positive down: the list follows the
//!   finger). Lifted while still moving, the list coasts on ([`MenuTouch::tick`]) and slows down.
//! * A finger that lands on the list's own scroll bar keeps being the mouse ([`MenuContext::bar_grabbed`]): dragging the
//!   bar's thumb is the screen's.
//! * Where a screen has a use for the right button ([`MenuContext::right_click`]) the press is held back until the finger
//!   lifts (then it is a left click, all in one go) or moves past the slop (then it is a mouse drag from where it landed);
//!   a finger that stays down, still, for the long-press time clicks the right button once ([`MenuAction::RightClick`])
//!   instead.
//! * A finger that lands while a list still coasts only stops it (it clicks nothing).
//! * A second finger is ignored while the first is down.
//!
//! Pure data and times in seconds on any steady clock, no windowing: the tests feed simulated drags. The app turns the
//! actions into events ([`ss2_platform_api::InputEvent`]).

use ss2_platform_api::TouchPhase;

use crate::touch::{GestureConfig, Point};

/// What the screen under the finger can do with it; asked of the app on every report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuContext {
    /// A list is on the screen that a vertical drag may scroll.
    pub scrollable: bool,
    /// The press that began this finger took the list's scroll bar: the finger drags the bar (a mouse drag), it does not
    /// scroll by itself.
    pub bar_grabbed: bool,
    /// The screen has a use for the right mouse button, so a long press clicks it (and a finger's left press waits for
    /// its lift). Read when the finger lands.
    pub right_click: bool,
    /// The screen presses at once where the finger lands (a slider, a row of an options page) and has rows to scroll: the
    /// press waits for the lift, or for a move across, so that a drag along the page presses nothing on its way
    /// (T03-106). Read when the finger lands.
    pub defer_press: bool,
}

/// What the finger comes to; the app turns each into input events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    /// The cursor goes here (window pixels).
    Cursor(Point),
    /// The left button goes down at the cursor.
    LeftDown,
    /// The left button goes up at the cursor.
    LeftUp,
    /// Take back a left press that is down: nothing must be clicked when the button comes up (the app moves the cursor
    /// away from everything and releases). Sent when a press turns out to be a list being scrolled.
    Cancel,
    /// The right button is clicked (down and up) at this point.
    RightClick(Point),
    /// Scroll the list: the content moves this many window pixels, positive down (a finger moving down).
    Scroll(f32),
}

/// What a finger is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// The left button went down at the landing and the finger has not left the slop: still anything.
    Pressed,
    /// The landing was held back (the screen takes a right click): no button is down yet.
    Deferred,
    /// The finger is a plain mouse drag (a slider, a scroll bar's thumb, a horizontal move).
    Mouse,
    /// The finger scrolls a list.
    Scrolling,
    /// A long press has been taken (the right click went out): the rest of the finger's life does nothing.
    Held,
    /// The finger landed on a coasting list to stop it: no press went out.
    Stopper,
}

#[derive(Clone, Copy, Debug)]
struct Active {
    id: u64,
    start: Point,
    at: Point,
    down_at: f32,
    mode: Mode,
    /// When the finger last moved, and how fast it was going down the screen (pixels a second, smoothed).
    moved_at: f32,
    velocity: f32,
    /// The last stretch of time it moved in: how long, how far, and how fast it was going before. The reports of one frame
    /// have one time, and all of them count for the stretch that ends there (T03-161).
    stretch: f32,
    went: f32,
    before: f32,
}

/// A list that coasts after the finger left it.
#[derive(Clone, Copy, Debug)]
struct Coast {
    velocity: f32,
    last: f32,
}

/// The tuning of the finger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuTouchConfig {
    /// The tap and long-press limits.
    pub gesture: GestureConfig,
    /// The slowest coast that still starts, pixels a second.
    pub min_fling: f32,
    /// The fastest coast, pixels a second.
    pub max_fling: f32,
    /// How fast a coast slows down: the speed is multiplied by `exp(-decay * seconds)`.
    pub decay: f32,
    /// A finger that waits this long (seconds) before lifting has stopped: no coast.
    pub rest_seconds: f32,
    /// Whether the finger is a mouse at all. `false` for a page that only scrolls (Netricsa in a level): no cursor, no
    /// button, only [`MenuAction::Scroll`].
    pub mouse: bool,
}

impl Default for MenuTouchConfig {
    fn default() -> Self {
        Self {
            gesture: GestureConfig::default(),
            min_fling: 300.0,
            max_fling: 9000.0,
            decay: 3.2,
            rest_seconds: 0.08,
            mouse: true,
        }
    }
}

/// The mouse of a touch screen: one finger at a time, scrolling and the long press.
#[derive(Clone, Debug, Default)]
pub struct MenuTouch {
    config: MenuTouchConfig,
    finger: Option<Active>,
    coast: Option<Coast>,
}

impl MenuTouch {
    /// A finger tracker with these limits.
    pub fn new(config: MenuTouchConfig) -> Self {
        Self {
            config,
            finger: None,
            coast: None,
        }
    }

    /// How far a finger may stray from where it landed and still be still (a tap), window pixels: the display's own slop
    /// (T03-146), where the default is 24 whatever the density. Not a number, or under 1: unchanged.
    pub fn set_slop(&mut self, pixels: f32) {
        if pixels.is_finite() && pixels >= 1.0 {
            self.config.gesture.slop = pixels;
        }
    }

    /// Whether no finger is down. (A coasting list does not count.)
    pub fn is_empty(&self) -> bool {
        self.finger.is_none()
    }

    /// Whether the finger `id` is the one being followed.
    pub fn tracks(&self, id: u64) -> bool {
        self.finger.is_some_and(|f| f.id == id)
    }

    /// Whether a list is coasting.
    pub fn is_coasting(&self) -> bool {
        self.coast.is_some()
    }

    fn out(&self, action: MenuAction, into: &mut Vec<MenuAction>) {
        let is_mouse = !matches!(action, MenuAction::Scroll(_));
        if is_mouse && !self.config.mouse {
            return;
        }
        into.push(action);
    }

    /// One report about a finger at time `now`.
    pub fn event(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: Point,
        now: f32,
        ctx: MenuContext,
    ) -> Vec<MenuAction> {
        let mut out = Vec::new();
        if !(at.x.is_finite() && at.y.is_finite()) {
            return out;
        }
        match phase {
            TouchPhase::Started => {
                if let Some(old) = self.finger {
                    if old.id != id {
                        return out;
                    }
                    // A lift was lost: let go of the old press first.
                    self.finger = None;
                    self.release(old.mode, &mut out);
                }
                let stops = self.coast.take().is_some();
                let deferred = (ctx.right_click || ctx.defer_press) && self.config.mouse;
                let mode = match (stops, deferred) {
                    (true, _) => Mode::Stopper,
                    (false, true) => Mode::Deferred,
                    (false, false) => Mode::Pressed,
                };
                self.finger = Some(Active {
                    id,
                    start: at,
                    at,
                    down_at: now,
                    mode,
                    moved_at: now,
                    velocity: 0.0,
                    stretch: 0.0,
                    went: 0.0,
                    before: 0.0,
                });
                if mode == Mode::Pressed {
                    self.out(MenuAction::Cursor(at), &mut out);
                    self.out(MenuAction::LeftDown, &mut out);
                } else if mode == Mode::Deferred && !ctx.right_click {
                    // T03-146: the press waits, but the thing under the finger shows it is the one: the cursor is there, as a
                    // mouse over it would be (a row of an options page takes the focus), and nothing is pressed yet.
                    self.out(MenuAction::Cursor(at), &mut out);
                }
            }
            TouchPhase::Moved => {
                let Some(mut finger) = self.finger.filter(|f| f.id == id) else {
                    return out;
                };
                let (dx, dy) = (at.x - finger.start.x, at.y - finger.start.y);
                let far = dx.hypot(dy) > self.config.gesture.slop;
                let step = at.y - finger.at.y;
                finger.at = at;
                match finger.mode {
                    Mode::Pressed | Mode::Stopper => {
                        let vertical = dy.abs() >= dx.abs();
                        if far && ctx.scrollable && !ctx.bar_grabbed && vertical {
                            if finger.mode == Mode::Pressed {
                                self.out(MenuAction::Cancel, &mut out);
                            }
                            finger.mode = Mode::Scrolling;
                            finger.velocity = 0.0;
                            finger.moved_at = now;
                            out.push(MenuAction::Scroll(dy));
                        } else if finger.mode == Mode::Pressed {
                            if far {
                                finger.mode = Mode::Mouse;
                            }
                            self.out(MenuAction::Cursor(at), &mut out);
                        }
                    }
                    Mode::Deferred => {
                        let vertical = dy.abs() >= dx.abs();
                        if far && ctx.scrollable && !ctx.bar_grabbed && vertical {
                            // Nothing was pressed: the finger scrolls.
                            finger.mode = Mode::Scrolling;
                            finger.velocity = 0.0;
                            finger.moved_at = now;
                            out.push(MenuAction::Scroll(dy));
                        } else if far {
                            // A drag: the press that was held back goes out now, from where the finger landed.
                            finger.mode = Mode::Mouse;
                            self.out(MenuAction::Cursor(finger.start), &mut out);
                            self.out(MenuAction::LeftDown, &mut out);
                            self.out(MenuAction::Cursor(at), &mut out);
                        }
                    }
                    Mode::Mouse => self.out(MenuAction::Cursor(at), &mut out),
                    Mode::Scrolling => {
                        let dt = now - finger.moved_at;
                        if dt > 0.0 {
                            finger.stretch = dt.max(1.0 / 240.0);
                            finger.went = 0.0;
                            finger.before = finger.velocity;
                            finger.moved_at = now;
                        }
                        // (No stretch yet: still the frame in which it began to scroll.)
                        if finger.stretch > 0.0 {
                            finger.went += step;
                            let instant = finger.went / finger.stretch;
                            finger.velocity = 0.6 * instant + 0.4 * finger.before;
                        }
                        if step != 0.0 {
                            out.push(MenuAction::Scroll(step));
                        }
                    }
                    Mode::Held => {}
                }
                self.finger = Some(finger);
            }
            TouchPhase::Ended => {
                let Some(finger) = self.finger.filter(|f| f.id == id) else {
                    return out;
                };
                self.finger = None;
                match finger.mode {
                    Mode::Pressed | Mode::Mouse => {
                        self.out(MenuAction::Cursor(at), &mut out);
                        self.out(MenuAction::LeftUp, &mut out);
                    }
                    Mode::Deferred => {
                        // A tap: the whole click now.
                        self.out(MenuAction::Cursor(at), &mut out);
                        self.out(MenuAction::LeftDown, &mut out);
                        self.out(MenuAction::LeftUp, &mut out);
                    }
                    Mode::Scrolling => {
                        let rested = now - finger.moved_at > self.config.rest_seconds;
                        let speed = finger
                            .velocity
                            .clamp(-self.config.max_fling, self.config.max_fling);
                        if !rested && ctx.scrollable && speed.abs() >= self.config.min_fling {
                            self.coast = Some(Coast {
                                velocity: speed,
                                last: now,
                            });
                        }
                    }
                    Mode::Held | Mode::Stopper => {}
                }
            }
            TouchPhase::Cancelled => {
                if let Some(finger) = self.finger.filter(|f| f.id == id) {
                    self.finger = None;
                    self.take_back(finger.mode, &mut out);
                }
            }
        }
        out
    }

    /// The press of a finger that goes away without a lift.
    /// The finger was taken from us, it did not lift: a press that has not moved must click nothing (T09-855). A
    /// drag that is under way ends where it is, for moving the cursor away would drag along.
    fn take_back(&self, mode: Mode, out: &mut Vec<MenuAction>) {
        match mode {
            Mode::Pressed => self.out(MenuAction::Cancel, out),
            _ => self.release(mode, out),
        }
    }

    fn release(&self, mode: Mode, out: &mut Vec<MenuAction>) {
        if matches!(mode, Mode::Pressed | Mode::Mouse) {
            self.out(MenuAction::LeftUp, out);
        }
    }

    /// Time passing (call once a frame): a long press goes off, a coasting list moves and slows down.
    pub fn tick(&mut self, now: f32, ctx: MenuContext) -> Vec<MenuAction> {
        let mut out = Vec::new();
        let (mouse, long_press) = (self.config.mouse, self.config.gesture.long_press_seconds);
        if let Some(finger) = &mut self.finger
            && finger.mode == Mode::Deferred
            && ctx.right_click
            && now - finger.down_at >= long_press
        {
            finger.mode = Mode::Held;
            if mouse {
                out.push(MenuAction::RightClick(finger.at));
            }
        }
        if let Some(coast) = &mut self.coast {
            let dt = (now - coast.last).clamp(0.0, 0.25);
            coast.last = now;
            let step = coast.velocity * dt;
            coast.velocity *= (-self.config.decay * dt).exp();
            if step != 0.0 {
                out.push(MenuAction::Scroll(step));
            }
            if coast.velocity.abs() < self.config.min_fling / 4.0 || !ctx.scrollable {
                self.coast = None;
            }
        }
        out
    }

    /// Let go of the finger and stop any coast (the app lost the focus, a screen went away): what the finger had pressed
    /// comes up.
    pub fn cancel_all(&mut self) -> Vec<MenuAction> {
        let mut out = Vec::new();
        self.coast = None;
        if let Some(finger) = self.finger.take() {
            self.take_back(finger.mode, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: MenuContext = MenuContext {
        scrollable: true,
        bar_grabbed: false,
        right_click: false,
        defer_press: false,
    };
    const PLAIN: MenuContext = MenuContext {
        scrollable: false,
        bar_grabbed: false,
        right_click: false,
        defer_press: false,
    };

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn scrolled(actions: &[MenuAction]) -> f32 {
        actions
            .iter()
            .map(|a| {
                if let MenuAction::Scroll(d) = a {
                    *d
                } else {
                    0.0
                }
            })
            .sum()
    }

    /// T03-146: the slop is the display's: 30 pixels of a dense one are a tap where 24 are a scroll of a sparse one.
    #[test]
    fn the_slop_is_set_by_the_display() {
        let moved = |slop: Option<f32>| {
            let mut t = MenuTouch::default();
            if let Some(slop) = slop {
                t.set_slop(slop);
            }
            t.event(1, TouchPhase::Started, p(100.0, 100.0), 0.0, LIST);
            t.event(1, TouchPhase::Moved, p(100.0, 130.0), 0.05, LIST)
        };
        assert_eq!(scrolled(&moved(None)), 30.0, "30 pixels are a scroll at 24");
        assert_eq!(scrolled(&moved(Some(40.0))), 0.0, "and a roll at 40");
        assert_eq!(
            scrolled(&moved(Some(f32::NAN))),
            30.0,
            "nonsense changes nothing"
        );
        assert_eq!(scrolled(&moved(Some(0.0))), 30.0);
    }

    #[test]
    fn a_tap_is_a_click_as_before() {
        let mut t = MenuTouch::default();
        assert_eq!(
            t.event(1, TouchPhase::Started, p(100.0, 50.0), 0.0, LIST),
            vec![MenuAction::Cursor(p(100.0, 50.0)), MenuAction::LeftDown]
        );
        // A shake within the slop is still the cursor following the finger.
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(104.0, 53.0), 0.05, LIST),
            vec![MenuAction::Cursor(p(104.0, 53.0))]
        );
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(104.0, 53.0), 0.1, LIST),
            vec![MenuAction::Cursor(p(104.0, 53.0)), MenuAction::LeftUp]
        );
        assert!(t.is_empty());
    }

    #[test]
    fn a_vertical_drag_on_a_list_takes_the_press_back_and_scrolls_with_the_finger() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 300.0), 0.0, LIST);
        let first = t.event(1, TouchPhase::Moved, p(402.0, 340.0), 0.05, LIST);
        assert_eq!(first, vec![MenuAction::Cancel, MenuAction::Scroll(40.0)]);
        // From then on every move is the step since the last report, and the total is what the finger travelled.
        let a = t.event(1, TouchPhase::Moved, p(402.0, 380.0), 0.10, LIST);
        let b = t.event(1, TouchPhase::Moved, p(402.0, 350.0), 0.15, LIST);
        assert_eq!(a, vec![MenuAction::Scroll(40.0)]);
        assert_eq!(b, vec![MenuAction::Scroll(-30.0)]);
        assert!((scrolled(&first) + scrolled(&a) + scrolled(&b) - 50.0).abs() < 1e-3);
        // Lifting after a pause does not click and does not coast.
        assert!(
            t.event(1, TouchPhase::Ended, p(402.0, 350.0), 0.6, LIST)
                .is_empty()
        );
        assert!(!t.is_coasting());
    }

    #[test]
    fn a_drag_on_a_screen_without_a_list_is_a_mouse_drag() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 300.0), 0.0, PLAIN);
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(400.0, 360.0), 0.1, PLAIN),
            vec![MenuAction::Cursor(p(400.0, 360.0))]
        );
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(400.0, 380.0), 0.2, PLAIN),
            vec![MenuAction::Cursor(p(400.0, 380.0)), MenuAction::LeftUp]
        );
    }

    #[test]
    fn a_horizontal_drag_on_a_list_stays_a_mouse_drag() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 300.0), 0.0, LIST);
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(480.0, 310.0), 0.1, LIST),
            vec![MenuAction::Cursor(p(480.0, 310.0))]
        );
        // Even when it later goes up and down a lot: it began as a drag across.
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(480.0, 500.0), 0.2, LIST),
            vec![MenuAction::Cursor(p(480.0, 500.0))]
        );
    }

    #[test]
    fn the_scroll_bar_is_dragged_by_the_screen_not_scrolled() {
        let mut t = MenuTouch::default();
        let bar = MenuContext {
            bar_grabbed: true,
            ..LIST
        };
        t.event(1, TouchPhase::Started, p(1500.0, 300.0), 0.0, bar);
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(1500.0, 400.0), 0.1, bar),
            vec![MenuAction::Cursor(p(1500.0, 400.0))]
        );
    }

    #[test]
    fn a_fast_flick_coasts_and_slows_to_a_stop() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 900.0), 0.0, LIST);
        let mut y = 900.0;
        for i in 1..=6 {
            y -= 40.0;
            t.event(1, TouchPhase::Moved, p(400.0, y), i as f32 * 0.016, LIST);
        }
        t.event(1, TouchPhase::Ended, p(400.0, y), 0.1, LIST);
        assert!(t.is_coasting());
        let mut now = 0.1;
        let mut total = 0.0;
        let mut steps = 0;
        while t.is_coasting() && steps < 600 {
            now += 0.016;
            let actions = t.tick(now, LIST);
            total += scrolled(&actions);
            steps += 1;
        }
        assert!(!t.is_coasting(), "it stops by itself");
        assert!(total < -100.0, "it carried on up the screen: {total}");
        assert!(steps < 300, "and not for ever: {steps} frames");
    }

    /// T03-161: a screen that reports a finger more often than the game draws: the reports of a frame have one time, and the
    /// flick is as fast as with one report a frame.
    #[test]
    fn a_flick_is_as_fast_with_several_reports_in_a_frame() {
        let speed = |reports: usize| {
            let mut t = MenuTouch::default();
            t.event(1, TouchPhase::Started, p(400.0, 900.0), 0.0, LIST);
            let mut y = 900.0;
            for frame in 1..=8 {
                for _ in 0..reports {
                    y -= 40.0 / reports as f32;
                    t.event(
                        1,
                        TouchPhase::Moved,
                        p(400.0, y),
                        frame as f32 * 0.016,
                        LIST,
                    );
                }
            }
            t.event(1, TouchPhase::Ended, p(400.0, y), 0.13, LIST);
            t.coast.expect("it coasts").velocity
        };
        let one = speed(1);
        assert!(one < -2000.0, "{one}");
        for reports in [2, 4] {
            let many = speed(reports);
            assert!(
                (many / one - 1.0).abs() < 0.02,
                "{reports}: {many}, not {one}"
            );
        }
    }

    #[test]
    fn a_slow_drag_does_not_coast() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 900.0), 0.0, LIST);
        t.event(1, TouchPhase::Moved, p(400.0, 850.0), 0.5, LIST);
        t.event(1, TouchPhase::Moved, p(400.0, 840.0), 1.0, LIST);
        t.event(1, TouchPhase::Ended, p(400.0, 840.0), 1.02, LIST);
        assert!(!t.is_coasting());
    }

    #[test]
    fn a_finger_that_lands_on_a_coasting_list_only_stops_it() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 900.0), 0.0, LIST);
        for i in 1..=6 {
            t.event(
                1,
                TouchPhase::Moved,
                p(400.0, 900.0 - 40.0 * i as f32),
                i as f32 * 0.016,
                LIST,
            );
        }
        t.event(1, TouchPhase::Ended, p(400.0, 660.0), 0.1, LIST);
        assert!(t.is_coasting());
        assert!(
            t.event(2, TouchPhase::Started, p(400.0, 500.0), 0.12, LIST)
                .is_empty(),
            "no press"
        );
        assert!(!t.is_coasting());
        assert!(t.tick(0.2, LIST).is_empty());
        // Lifting it again is not a click either.
        assert!(
            t.event(2, TouchPhase::Ended, p(400.0, 500.0), 0.2, LIST)
                .is_empty()
        );
        // But dragging it scrolls at once.
        t.event(3, TouchPhase::Started, p(400.0, 500.0), 0.3, LIST);
        assert!(!t.is_empty());
    }

    #[test]
    fn a_stopping_finger_can_drag() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(400.0, 900.0), 0.0, LIST);
        for i in 1..=6 {
            t.event(
                1,
                TouchPhase::Moved,
                p(400.0, 900.0 - 40.0 * i as f32),
                i as f32 * 0.016,
                LIST,
            );
        }
        t.event(1, TouchPhase::Ended, p(400.0, 660.0), 0.1, LIST);
        t.event(2, TouchPhase::Started, p(400.0, 500.0), 0.12, LIST);
        assert_eq!(
            t.event(2, TouchPhase::Moved, p(400.0, 560.0), 0.2, LIST),
            vec![MenuAction::Scroll(60.0)],
            "no press to take back"
        );
    }

    #[test]
    fn a_long_press_is_a_right_click_where_a_screen_uses_it() {
        let mut t = MenuTouch::default();
        let right = MenuContext {
            right_click: true,
            ..PLAIN
        };
        assert!(
            t.event(1, TouchPhase::Started, p(300.0, 200.0), 0.0, right)
                .is_empty(),
            "the left press waits"
        );
        assert!(t.tick(0.3, right).is_empty(), "not yet");
        assert_eq!(
            t.tick(0.55, right),
            vec![MenuAction::RightClick(p(300.0, 200.0))]
        );
        assert!(t.tick(0.7, right).is_empty(), "once");
        assert!(
            t.event(1, TouchPhase::Ended, p(300.0, 200.0), 0.9, right)
                .is_empty()
        );
    }

    #[test]
    fn a_long_press_is_nothing_where_no_screen_uses_the_right_button() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(300.0, 200.0), 0.0, PLAIN);
        assert!(t.tick(2.0, PLAIN).is_empty());
        // So a slow press is still a click on lift.
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(300.0, 200.0), 2.1, PLAIN),
            vec![MenuAction::Cursor(p(300.0, 200.0)), MenuAction::LeftUp]
        );
    }

    #[test]
    fn a_finger_that_moved_is_not_a_long_press() {
        let mut t = MenuTouch::default();
        let right = MenuContext {
            right_click: true,
            ..PLAIN
        };
        t.event(1, TouchPhase::Started, p(300.0, 200.0), 0.0, right);
        assert_eq!(
            t.event(1, TouchPhase::Moved, p(400.0, 200.0), 0.2, right),
            vec![
                MenuAction::Cursor(p(300.0, 200.0)),
                MenuAction::LeftDown,
                MenuAction::Cursor(p(400.0, 200.0))
            ],
            "a drag: the press goes out from where it landed"
        );
        assert!(t.tick(1.0, right).is_empty());
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(400.0, 200.0), 1.1, right),
            vec![MenuAction::Cursor(p(400.0, 200.0)), MenuAction::LeftUp]
        );
    }

    #[test]
    fn a_tap_where_the_right_button_is_used_is_still_a_left_click() {
        let mut t = MenuTouch::default();
        let right = MenuContext {
            right_click: true,
            ..PLAIN
        };
        t.event(1, TouchPhase::Started, p(300.0, 200.0), 0.0, right);
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(302.0, 201.0), 0.1, right),
            vec![
                MenuAction::Cursor(p(302.0, 201.0)),
                MenuAction::LeftDown,
                MenuAction::LeftUp
            ]
        );
        // The system taking the finger first clicks nothing.
        t.event(2, TouchPhase::Started, p(300.0, 200.0), 1.0, right);
        assert!(
            t.event(2, TouchPhase::Cancelled, p(0.0, 0.0), 1.1, right)
                .is_empty()
        );
    }

    #[test]
    fn a_second_finger_is_ignored_and_a_lost_lift_lets_go() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(100.0, 50.0), 0.0, LIST);
        assert!(
            t.event(2, TouchPhase::Started, p(400.0, 300.0), 0.1, LIST)
                .is_empty()
        );
        assert!(
            t.event(2, TouchPhase::Moved, p(410.0, 300.0), 0.2, LIST)
                .is_empty()
        );
        assert!(
            t.event(2, TouchPhase::Ended, p(410.0, 300.0), 0.3, LIST)
                .is_empty()
        );
        assert!(t.tracks(1) && !t.tracks(2));
        // The same id landing again first lifts the old press.
        assert_eq!(
            t.event(1, TouchPhase::Started, p(7.0, 8.0), 0.4, LIST),
            vec![
                MenuAction::LeftUp,
                MenuAction::Cursor(p(7.0, 8.0)),
                MenuAction::LeftDown
            ]
        );
    }

    #[test]
    fn the_system_taking_a_finger_lets_go_of_the_press_and_the_page_only_scrolls() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(100.0, 50.0), 0.0, LIST);
        assert_eq!(
            t.event(1, TouchPhase::Cancelled, p(0.0, 0.0), 0.1, LIST),
            vec![MenuAction::Cancel]
        );
        let mut page = MenuTouch::new(MenuTouchConfig {
            mouse: false,
            ..MenuTouchConfig::default()
        });
        assert!(
            page.event(1, TouchPhase::Started, p(100.0, 50.0), 0.0, LIST)
                .is_empty()
        );
        assert_eq!(
            page.event(1, TouchPhase::Moved, p(100.0, 120.0), 0.1, LIST),
            vec![MenuAction::Scroll(70.0)]
        );
        assert!(
            page.event(1, TouchPhase::Ended, p(100.0, 120.0), 0.7, LIST)
                .is_empty()
        );
        assert!(page.cancel_all().is_empty());
    }

    #[test]
    fn cancel_all_lets_go_of_a_press_and_stops_a_coast() {
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(100.0, 50.0), 0.0, LIST);
        assert_eq!(t.cancel_all(), vec![MenuAction::Cancel]);
        assert!(t.is_empty());
        assert!(t.cancel_all().is_empty());
    }

    /// A page of sliders and rows that scrolls (T03-106): the press waits, so that a drag along the page presses nothing.
    #[test]
    fn a_page_that_presses_where_the_finger_lands_waits_and_a_drag_along_it_scrolls() {
        let page = MenuContext {
            defer_press: true,
            ..LIST
        };
        // Down the page: nothing was pressed, nothing is taken back, the page follows the finger.
        let mut t = MenuTouch::default();
        // (T03-146: the cursor is under it at once, so that the row shows it is the one, as it does under a mouse.)
        assert_eq!(
            t.event(1, TouchPhase::Started, p(500.0, 600.0), 0.0, page),
            vec![MenuAction::Cursor(p(500.0, 600.0))],
            "no press yet"
        );
        let moved = t.event(1, TouchPhase::Moved, p(502.0, 500.0), 0.1, page);
        assert!(!moved.contains(&MenuAction::Cancel), "{moved:?}");
        assert!(!moved.contains(&MenuAction::LeftDown), "{moved:?}");
        assert!((scrolled(&moved) + 100.0).abs() < 1e-3, "{moved:?}");
        assert!(
            t.event(1, TouchPhase::Ended, p(502.0, 500.0), 0.5, page)
                .iter()
                .all(|a| !matches!(a, MenuAction::LeftDown | MenuAction::LeftUp)),
            "the lift presses nothing"
        );
        // Along a slider: the press goes out from where the finger landed, and the finger drags.
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(500.0, 600.0), 0.0, page);
        let moved = t.event(1, TouchPhase::Moved, p(600.0, 603.0), 0.1, page);
        assert_eq!(
            moved,
            vec![
                MenuAction::Cursor(p(500.0, 600.0)),
                MenuAction::LeftDown,
                MenuAction::Cursor(p(600.0, 603.0)),
            ]
        );
        // A tap: the whole click at the lift.
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(500.0, 600.0), 0.0, page);
        assert_eq!(
            t.event(1, TouchPhase::Ended, p(500.0, 600.0), 0.1, page),
            vec![
                MenuAction::Cursor(p(500.0, 600.0)),
                MenuAction::LeftDown,
                MenuAction::LeftUp
            ]
        );
        // Not a long press: the right button is for the screens that ask for it.
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(500.0, 600.0), 0.0, page);
        assert!(t.tick(2.0, page).is_empty());
        // Without rows to scroll a vertical drag is still a mouse drag from where it landed.
        let flat = MenuContext {
            scrollable: false,
            ..page
        };
        let mut t = MenuTouch::default();
        t.event(1, TouchPhase::Started, p(500.0, 600.0), 0.0, flat);
        let moved = t.event(1, TouchPhase::Moved, p(502.0, 500.0), 0.1, flat);
        assert!(moved.contains(&MenuAction::LeftDown), "{moved:?}");
    }
}
