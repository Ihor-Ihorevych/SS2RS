//! Touch in the app (T03-004): a finger on a menu is a mouse.
//!
//! The window loop reports every finger as [`InputEvent::Touch`]. Out of a level (the menus, the level list, the
//! statistics, a movie, the pause menu) the **first** finger down is the mouse: landing presses the left button where it
//! landed, moving drags (a slider follows the finger), lifting releases (a tap on a row or a button is a click). A second
//! finger is ignored while the first is down. On a screen with a list (the level list, the profile and save lists) a
//! finger that drags up or down **scrolls the list** instead and coasts on when it lifts, and where the screen has a use for
//! the right button (the Controls tab waiting for a button to bind) a **long press is a right click**
//! (`ss2_platform::touch_menu`, T03-051). Netricsa's page in a level is scrolled by a finger anywhere off its button. In a level the fingers are the touch controls' (T03-009): the stick, the
//! look pad and the buttons of `ss2_platform::touch_controls`, whose answers are turned into the events a gamepad and a
//! mouse would have sent (the stick is a left stick, looking is mouse motion, a button is the key the player has bound to
//! its action), so that everything downstream (sensitivity, weapon switching, Netricsa, pause) is the code that serves them.
//!
//! Three buttons are **switches** (T03-105) and no key's stand-in, so that one thumb is enough: sprinting stays on until it is
//! tapped again; the combo weapons' button takes a weapon in each hand or puts the second one away; and the left hand's button makes
//! the weapon buttons choose that hand's weapon (as the choose-left-weapon key does while it is held) until it is tapped again
//! or a shot is fired. Where each control is, is the player's to say (`app_touch_edit.rs`).
//!
//! The controls are on for Android, or on a PC with `SS2_TOUCH=1` (or `enabled = true` in `touch.toml`); then the **mouse
//! stands in for a finger** in a level: the left button is a finger down, the cursor moves it, so the controls can be tried
//! with a mouse (the cursor is not captured then). While a gamepad is used they are not shown, and the first finger that lands
//! brings them back.

use ss2_game::rules::GameMode as _;
use ss2_game::weapon_switch::PlayerWeapons;
use ss2_platform::system_ui::SafeInsets;
use ss2_platform::touch::Point;
use ss2_platform::touch_controls::{
    SecondFire, TouchButton, TouchControls, TouchMode, TouchOutput,
};
use ss2_platform::touch_menu::{MenuAction, MenuContext};
use ss2_platform_api::{
    AppControl, AppHandler, Binding, GamepadAxis, InputEvent, KeyCode, MouseButton, PlatformEvent,
    TouchPhase,
};

use super::{App, Phase, Scene};
use crate::controls::{ALT_FIRE, CHAT, CROUCH, DISPLAY_NETRICSA, FIRE, GRENADE, JUMP, PING, USE};
use crate::play_input::TOUCH_PAD;
use ss2_ui::finger;
use ss2_ui::level_select::LevelPicker;

/// The id the mouse's finger has when the mouse stands in for one.
const MOUSE_FINGER: u64 = u64::MAX;

/// The action a button stands for, `None` for the pause button (which is the Escape key, always) and for the switches,
/// which [`App::touch_switch`] takes.
fn action_of(button: TouchButton) -> Option<&'static str> {
    Some(match button {
        TouchButton::Fire => FIRE,
        TouchButton::AltFire => ALT_FIRE,
        TouchButton::Jump => JUMP,
        TouchButton::Crouch => CROUCH,
        TouchButton::Use => USE,
        TouchButton::Grenade => GRENADE,
        TouchButton::PreviousWeapon => "previous_weapon",
        TouchButton::NextWeapon => "next_weapon",
        TouchButton::Netricsa => DISPLAY_NETRICSA,
        TouchButton::Mark => PING,
        TouchButton::Chat => CHAT,
        TouchButton::Pause
        | TouchButton::Sprint
        | TouchButton::Combo
        | TouchButton::LeftHand
        | TouchButton::Scores => return None,
    })
}

/// The event a binding makes when it goes down or up; `None` for the analog ones (a trigger).
fn event_of(binding: Binding, pressed: bool) -> Option<InputEvent> {
    match binding {
        Binding::Key(key) => Some(InputEvent::Key {
            key,
            pressed,
            repeat: false,
        }),
        Binding::Mouse(button) => Some(InputEvent::MouseButton { button, pressed }),
        Binding::GamepadButton(button) => Some(InputEvent::GamepadButton {
            pad: TOUCH_PAD,
            button,
            pressed,
        }),
        _ => None,
    }
}

/// The events one answer of the touch controls comes to; `bound` is the first binding the player has for an action.
pub(crate) fn events_for(
    output: &TouchOutput,
    bound: &dyn Fn(&str) -> Option<Binding>,
) -> Vec<InputEvent> {
    match *output {
        TouchOutput::Move { x, y } => vec![
            InputEvent::GamepadAxis {
                pad: TOUCH_PAD,
                axis: GamepadAxis::LeftStickX,
                value: x,
            },
            InputEvent::GamepadAxis {
                pad: TOUCH_PAD,
                axis: GamepadAxis::LeftStickY,
                value: y,
            },
        ],
        TouchOutput::Look { dx, dy } => vec![InputEvent::MouseMotion { dx, dy }],
        TouchOutput::Button { button, pressed } => match action_of(button) {
            None if button == TouchButton::Pause => vec![InputEvent::Key {
                key: KeyCode::Escape,
                pressed,
                repeat: false,
            }],
            None => Vec::new(),
            Some(action) => bound(action)
                .and_then(|binding| event_of(binding, pressed))
                .into_iter()
                .collect(),
        },
    }
}

/// Where the cursor is sent to take back a press: far outside every screen, so that the release that follows is over
/// nothing and clicks nothing.
const NOWHERE: f32 = -1.0e5;

/// How far a finger may slide in the tap that skips a scene, as a share of the window's height.
const TAP_SLOP: f32 = 0.04;

/// Whether the system's swipes from the side edges (Android's Back) are kept off the lower part of the window (T03-144,
/// T03-146): with the touch controls on, in a level in play, where a thumb that lands on a side edge steers or looks, and
/// while the keyboard on the screen is up, where it types on the outer keys. Menus otherwise keep the swipe.
fn keeps_edge_swipes(touch: bool, playing: bool, keyboard: bool) -> bool {
    touch && (playing || keyboard)
}

/// Whether what the touch controls just asked for is a button going down that earns a tick under the finger (T03-073): one
/// for the frame however many went down, none for a button coming up, none for the stick or the look, which are not pressed, none for
/// one still held (nothing is said of it again), and none when the player has switched the tick off.
pub(crate) fn wants_tick(outputs: &[TouchOutput], haptics: bool) -> bool {
    haptics
        && outputs
            .iter()
            .any(|output| matches!(output, TouchOutput::Button { pressed: true, .. }))
}

/// The mouse events an action of a menu finger comes to (a scroll is none: the list takes it). Pure, so that the sequence of
/// a drag can be tested without an app.
pub(crate) fn mouse_events(action: &MenuAction) -> Vec<InputEvent> {
    let at = |p: &Point| InputEvent::CursorMoved { x: p.x, y: p.y };
    let button = |button, pressed| InputEvent::MouseButton { button, pressed };
    match action {
        MenuAction::Cursor(p) => vec![at(p)],
        MenuAction::LeftDown => vec![button(MouseButton::Left, true)],
        MenuAction::LeftUp => vec![button(MouseButton::Left, false)],
        MenuAction::Cancel => vec![
            InputEvent::CursorMoved {
                x: NOWHERE,
                y: NOWHERE,
            },
            button(MouseButton::Left, false),
        ],
        MenuAction::RightClick(p) => vec![
            at(p),
            button(MouseButton::Right, true),
            button(MouseButton::Right, false),
        ],
        MenuAction::Scroll(_) => Vec::new(),
    }
}

/// Pixels to the inch of a display with the system scale factor `scale_factor`: a factor of 1 is 160 pixels an inch on
/// Android and 96 elsewhere. `said` (`SS2_PPI`) is what the player says it is, for a look at a phone's menus on a PC.
fn pixels_per_inch(scale_factor: f32, said: Option<f32>) -> f32 {
    let per_factor = if cfg!(target_os = "android") {
        160.0
    } else {
        96.0
    };
    said.filter(|p| p.is_finite() && *p > 0.0)
        .unwrap_or(per_factor * scale_factor)
}

/// How far a finger may stray from where it landed and still be a tap, in dp (Android's own touch slop, T03-146): a thumb
/// rolling on YES moves more than 24 pixels of a dense display and less than 24 of a sparse one.
const SLOP_DP: f32 = 8.0;
/// The least and the most of that, pixels.
const SLOP_PIXELS: (f32, f32) = (12.0, 64.0);

/// The slop of a display of `per_inch` pixels to the inch, pixels: 8 dp (a dp is 1/160 inch).
fn slop_pixels(per_inch: f32) -> f32 {
    (SLOP_DP / 160.0 * per_inch).clamp(SLOP_PIXELS.0, SLOP_PIXELS.1)
}

/// How far a tap may miss a row: 4 mm in canvas units, on a display of `per_inch` pixels to the inch and a canvas of
/// `canvas_scale` pixels a unit.
fn tap_reach(per_inch: f32, canvas_scale: f32) -> f32 {
    finger::units_of_mm(4.0, per_inch, canvas_scale)
}

/// A line of Netricsa's page in window heights: the page's text is about this tall, so a finger that travels this far moves
/// the page one line (**chosen**: the page lays its lines 20 of 480 units apart, and its panel fills the height).
const PAGE_LINE: f32 = 1.0 / 24.0;

/// What is left over of a drag of Netricsa's page between two reports, and which of its two boxes the finger is on.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PageScroll {
    rest: f32,
    /// The finger landed on the right half of the screen (the objectives); the left half is the description.
    right: bool,
    /// The finger that is down on the page, to tell a tap from a drag (T03-144).
    finger: Option<PageFinger>,
}

/// The finger on Netricsa's page: where it landed, when, and how far it has been from there.
#[derive(Clone, Copy, Debug)]
struct PageFinger {
    start: Point,
    down_at: f32,
    farthest: f32,
    /// It landed on a list that was still coasting, to stop it: that is no tap.
    stopping: bool,
}

impl PageScroll {
    /// A finger landed on the page at `at`, at time `now` (`stopping`: on a page that was still coasting).
    pub(super) fn land(&mut self, at: Point, now: f32, right: bool, stopping: bool) {
        *self = PageScroll {
            rest: 0.0,
            right,
            finger: Some(PageFinger {
                start: at,
                down_at: now,
                farthest: 0.0,
                stopping,
            }),
        };
    }

    /// The finger is at `at`.
    pub(super) fn moved(&mut self, at: Point) {
        if let Some(finger) = &mut self.finger {
            finger.farthest = finger.farthest.max(at.distance(finger.start));
        }
    }

    /// The finger lifted at `at`, at time `now`: `true` when it was a tap (it landed and lifted within the slop and the
    /// tap time of every other screen, and did not stop a coasting page), which is a click of a mouse there.
    pub(super) fn lift(&mut self, at: Point, now: f32, slop: f32) -> bool {
        let Some(finger) = self.finger.take() else {
            return false;
        };
        let gesture = ss2_platform::touch::GestureConfig::default();
        let farthest = finger.farthest.max(at.distance(finger.start));
        !finger.stopping && farthest <= slop && now - finger.down_at <= gesture.tap_seconds
    }

    /// The finger was taken away: it is no tap.
    pub(super) fn cancel(&mut self) {
        self.finger = None;
    }

    /// The whole lines a drag of `dy` window pixels on a window `height` pixels tall moves the page: a finger moving down
    /// pulls the text down, which is back up the page (negative lines). Fractions are kept for the next report.
    pub(super) fn lines(&mut self, dy: f32, height: f32) -> i32 {
        if !dy.is_finite() || height <= 0.0 {
            return 0;
        }
        self.rest -= dy / (height * PAGE_LINE);
        let whole = self.rest.trunc();
        self.rest -= whole;
        whole as i32
    }
}

impl App {
    /// How far a finger may stray from where it landed and still be a tap, window pixels (T03-146).
    pub(super) fn touch_slop(&self) -> f32 {
        let scale_factor = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        slop_pixels(pixels_per_inch(scale_factor, self.ppi))
    }

    /// Tell the menus how tall a thumb needs a pressed thing to be (T03-106, `ss2_ui::finger`): with the touch controls
    /// on, `AIM_MM` millimetres of the display; without them nothing, and every menu is the PC's, to the pixel. Called
    /// wherever the layout is used: before an event and a frame.
    pub(super) fn sync_finger(&self) {
        let press = if self.touch_prefs.enabled {
            self.canvas().map(|canvas| {
                let scale_factor = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                let per_inch = pixels_per_inch(scale_factor, self.ppi);
                finger::units_of_mm(finger::AIM_MM, per_inch, canvas.scale)
            })
        } else {
            None
        };
        finger::set_press(press);
    }

    /// One finger report. Returns what the app answers to the loop.
    pub(super) fn touch_event(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        if self.keyboard_finger(id, phase, x, y) {
            return self.control();
        }
        if self.is_playing() {
            return if self.touch_prefs.enabled {
                self.touch_play(id, phase, x, y)
            } else {
                self.control()
            };
        }
        self.touch_menus(id, phase, x, y)
    }

    /// One finger report in the menus (or anywhere that is not a level in play): the first finger is the mouse.
    fn touch_menus(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        // The controls' fingers do not follow into a menu: let go of what they held.
        if self.touch_controls.as_ref().is_some_and(|c| c.is_busy())
            && self.release_play_touch() == AppControl::Exit
        {
            return AppControl::Exit;
        }
        let now = self.clock.as_secs_f32();
        let slop = self.touch_slop();
        self.touch_menu.set_slop(slop);
        // Only the first finger is the mouse; a second one lands on nobody.
        let ctx = self.menu_context();
        let actions = self.touch_menu.event(id, phase, Point::new(x, y), now, ctx);
        self.feed_menu_actions(&actions)
    }

    /// What the screen under a menu finger can do with it (T03-051).
    pub(super) fn menu_context(&self) -> MenuContext {
        let picker = self.picker_shown();
        MenuContext {
            scrollable: self.wizard.as_ref().is_some_and(|w| w.scrollable())
                || self
                    .profile_screen
                    .as_ref()
                    .is_some_and(ss2_ui::profile_screen::ProfileScreen::scrollable)
                || self
                    .slots
                    .as_ref()
                    .is_some_and(ss2_ui::slot_screen::SlotScreen::scrollable)
                || picker.is_some()
                || self
                    .coop_screen
                    .as_ref()
                    .is_some_and(ss2_ui::coop_menu::CoopMenu::scrollable)
                || self.setup.as_ref().is_some_and(|s| s.screen.scrollable())
                || self.menu_on_top() && self.menu.scrollable(),
            // The options' sliders and rows are pressed where the finger lands: a press waits until it is known not to be a
            // drag along the page (T03-106).
            defer_press: self.menu_on_top() && self.menu.shows_options_panel(),
            // Only the level list has a scroll bar to grab (the others are scrolled by dragging alone).
            bar_grabbed: self.profile_screen.is_none()
                && self.slots.is_none()
                && picker.is_some_and(LevelPicker::scrollbar_grabbed),
            // No screen takes a right click from a finger: the Controls tab, which waits for a button to bind, gives up when it
            // is tapped (T03-112).
            right_click: false,
        }
    }

    /// Whether the menu itself is what shows: no other screen is over it.
    fn menu_on_top(&self) -> bool {
        matches!(self.state.scene, Scene::Menu)
            && self.wizard.is_none()
            && self.movie.is_none()
            && self.coop_screen.is_none()
            && self.setup.is_none()
            && self.profile_screen.is_none()
            && self.slots.is_none()
    }

    /// The level list when it is what the wheel would scroll (the same test as the wheel's).
    fn picker_shown(&self) -> Option<&LevelPicker> {
        match &self.phase {
            Some(Phase::Picking(picker))
                if self.wizard.is_none()
                    && self.setup.is_none()
                    && matches!(self.state.scene, Scene::Playing) =>
            {
                Some(picker)
            }
            _ => None,
        }
    }

    /// Feed what menu fingers came to: the mouse events, and the scrolls to the list under them.
    fn feed_menu_actions(&mut self, actions: &[MenuAction]) -> AppControl {
        for action in actions {
            if let MenuAction::Scroll(dy) = *action {
                self.pan_menu_list(dy);
                continue;
            }
            let action = match *action {
                MenuAction::Cursor(p) => MenuAction::Cursor(self.snapped_tap(p)),
                other => other,
            };
            for event in mouse_events(&action) {
                if self.finger_event(event) == AppControl::Exit {
                    return AppControl::Exit;
                }
            }
        }
        self.control()
    }

    /// Where a finger at `p` (window pixels) points (T03-072): on a list's screen a near miss counts for the row.
    fn snapped_tap(&self, p: Point) -> Point {
        let (Some(canvas), Some(window)) = (self.canvas(), self.window.as_ref()) else {
            return p;
        };
        let at = canvas.to_canvas(ss2_ui::Vec2 { x: p.x, y: p.y });
        let reach = tap_reach(
            pixels_per_inch(window.scale_factor(), self.ppi),
            canvas.scale,
        );
        let to = if let Some(profiles) = &self.profile_screen {
            profiles.snap_tap(at, reach)
        } else if let Some(slots) = &self.slots {
            slots.snap_tap(at, reach)
        } else if let Some(coop) = &self.coop_screen {
            coop.snap_tap(at, reach)
        } else if let Some(picker) = self.picker_shown() {
            picker.snap_tap(at, reach)
        } else {
            at
        };
        if to == at {
            return p;
        }
        let to = canvas.to_screen(to);
        Point::new(to.x, to.y)
    }

    /// Drag the list on screen `dy` window pixels down (negative: up), the profile and save lists first, then the level list:
    /// the order the wheel has.
    pub(super) fn pan_menu_list(&mut self, dy: f32) {
        // (Without a window, as in a test, a pixel is a canvas unit.)
        let dy = dy / self.canvas().map_or(1.0, |canvas| canvas.scale);
        if let Some(wizard) = &mut self.wizard {
            wizard.pan(dy);
        } else if let Some(profiles) = &mut self.profile_screen {
            profiles.pan(dy);
        } else if let Some(slots) = &mut self.slots {
            slots.pan(dy);
        } else if let Some(coop) = &mut self.coop_screen {
            coop.pan(dy);
        } else if let Some(setup) = &mut self.setup {
            setup.screen.pan(dy);
        } else if self.wizard.is_none()
            && self.setup.is_none()
            && matches!(self.state.scene, Scene::Playing)
            && let Some(Phase::Picking(picker)) = &mut self.phase
        {
            picker.pan(dy);
        } else if self.menu_on_top() {
            self.menu.pan(dy);
        }
    }

    /// Once a frame: a long press goes off, a list that was flicked coasts on.
    pub(super) fn touch_tick(&mut self) {
        let now = self.clock.as_secs_f32();
        let slop = self.touch_slop();
        self.touch_menu.set_slop(slop);
        self.touch_page.set_slop(slop);
        let ctx = self.menu_context();
        let actions = self.touch_menu.tick(now, ctx);
        if !actions.is_empty() {
            self.feed_menu_actions(&actions);
        }
        let page = self.touch_page.tick(
            now,
            MenuContext {
                scrollable: self.netricsa_open(),
                ..MenuContext::default()
            },
        );
        self.feed_page_actions(&page);
    }

    /// Scroll Netricsa's page by what a finger dragged on it: the right half of the screen is the objectives, the left half
    /// the description (when the left box shows it).
    fn feed_page_actions(&mut self, actions: &[MenuAction]) {
        let Some((_, height)) = self.window.as_ref().map(|w| w.size()) else {
            return;
        };
        for action in actions {
            let MenuAction::Scroll(dy) = *action else {
                continue;
            };
            let lines = self.page_scroll.lines(dy, height as f32);
            if lines == 0 || !self.netricsa_open() {
                continue;
            }
            if self.page_scroll.right {
                self.hud.scroll_netricsa(lines);
            } else {
                self.hud.scroll_netricsa_description(lines);
            }
        }
    }

    /// One finger report while Netricsa's page is open and the finger is not on its button: it scrolls the page.
    ///
    /// A **tap** on it (T03-144) is what a click of the mouse is there: it switches the left box between the description and
    /// the level's figures, where a finger had no way to (the Use key, Enter or a click). On the word "exit" it closes the page (T10-204).
    pub(super) fn page_finger(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        let now = self.clock.as_secs_f32();
        let slop = self.touch_slop();
        self.touch_page.set_slop(slop);
        let at = Point::new(x, y);
        // The page follows one finger; a second one landing on it must not reset the first.
        let first = self.touch_page.is_empty() || self.touch_page.tracks(id);
        if phase == TouchPhase::Started && first {
            let width = self.window.as_ref().map_or(0, |w| w.size().0) as f32;
            let stopping = self.touch_page.is_coasting();
            self.page_scroll.land(at, now, x >= width / 2.0, stopping);
        }
        let mine = self.touch_page.tracks(id);
        let tapped = match phase {
            TouchPhase::Moved if mine => {
                self.page_scroll.moved(at);
                false
            }
            TouchPhase::Ended if mine => self.page_scroll.lift(at, now, slop),
            TouchPhase::Cancelled if mine => {
                self.page_scroll.cancel();
                false
            }
            _ => false,
        };
        if tapped && self.netricsa_open() {
            if self.hud.netricsa_exit_tapped(ss2_ui::Vec2 { x, y }) {
                self.hud.close_netricsa();
            } else {
                self.hud.toggle_netricsa_left();
            }
        }
        let ctx = MenuContext {
            scrollable: true,
            ..MenuContext::default()
        };
        let actions = self.touch_page.event(id, phase, Point::new(x, y), now, ctx);
        self.feed_page_actions(&actions);
        self.control()
    }

    /// One finger report in a level: the touch controls take it, and what they answer is fed in as the events of a pad and
    /// a mouse.
    fn touch_play(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        // A finger that came from a menu is not the controls'.
        if !self.touch_menu.is_empty() {
            self.release_touch();
        }
        // A finger that began on Netricsa's page goes on scrolling it.
        if self.touch_page.tracks(id) {
            return self.page_finger(id, phase, x, y);
        }
        let window = self.window.as_ref().map(|w| (w.size(), w.safe_insets()));
        let Some(((width, height), insets)) = window else {
            return self.control();
        };
        let now = self.clock.as_secs_f32();
        let page = self.netricsa_open();
        let scene = !page && self.cutscene_is_view();
        if scene
            && let Some(Phase::Playing(playing)) = &mut self.phase
            && playing
                .skip_hint
                .finger(id, phase, Point::new(x, y), now, height as f32 * TAP_SLOP)
        {
            self.skip_cutscene();
        }
        let controls = self.touch_controls_now((width, height), insets, page);
        // A finger that lands on a button of a scene presses nothing: the buttons are not drawn (T03-112). One on the stick's or the
        // view's part is followed, so that a thumb put down early walks when the scene is over.
        let unseen = scene && phase == TouchPhase::Started && controls.on_button(Point::new(x, y));
        // With Netricsa's page open a finger off its button scrolls the page.
        if page && phase == TouchPhase::Started && !controls.claims(Point::new(x, y)) {
            return self.page_finger(id, phase, x, y);
        }
        if !unseen {
            controls.event(id, phase, Point::new(x, y), now);
        }
        self.feed_touch_outputs()
    }

    /// The touch controls as they are this moment: the player's settings and places, the window, and what the game allows and
    /// has switched on.
    fn touch_controls_now(
        &mut self,
        window: (u32, u32),
        insets: SafeInsets,
        netricsa_open: bool,
    ) -> &mut TouchControls {
        let (sprint, combo) = match &self.phase {
            Some(Phase::Playing(playing)) => (
                playing.session.game_mode().rules().sprint_enabled(),
                playing
                    .weapons
                    .as_ref()
                    .filter(|weapons| weapons.combo_weapons())
                    .map(PlayerWeapons::fires_separately),
            ),
            _ => (true, None),
        };
        let second_fire = self.second_fire();
        let prefs = &self.touch_prefs;
        let controls = self
            .touch_controls
            .get_or_insert_with(|| TouchControls::new(prefs.settings, window.0, window.1));
        controls.set_layout(&prefs.layout);
        // Nobody reads a mark or a line in a recording that is watched; its scores are there (T03-161).
        controls.set_team(self.coop.as_ref().is_some_and(|c| !c.is_recording()));
        controls.set_scores(self.coop.is_some());
        controls.set_sprint(sprint);
        controls.set_second_fire(second_fire);
        controls.set_combo(combo);
        controls.set_lit(TouchButton::Sprint, self.controls.touch_sprint());
        controls.set_lit(TouchButton::LeftHand, self.controls.touch_choose_left());
        controls.set_lit(TouchButton::Scores, self.controls.touch_scores());
        controls.set_screen(
            window.0,
            window.1,
            (insets.left, insets.top, insets.right, insets.bottom),
        );
        controls.set_mode(if netricsa_open {
            TouchMode::NetricsaOpen
        } else {
            TouchMode::Play
        });
        controls
    }

    /// What the second fire key would do now. Most of the time that is nothing, and then there is no button for it (T03-105).
    fn second_fire(&self) -> Option<SecondFire> {
        let Some(Phase::Playing(playing)) = &self.phase else {
            return None;
        };
        let session = &playing.session;
        // A vehicle's second gun; a dead player of a team looks at the next teammate with it.
        if session.ride_has_second_gun() || session.spectated_slot().is_some() {
            return Some(SecondFire::Gun);
        }
        let weapons = playing.weapons.as_ref()?;
        if session.weapons_put_down() {
            None
        } else if weapons.fires_separately() {
            Some(SecondFire::Gun)
        } else {
            weapons.may_zoom().then_some(SecondFire::Scope)
        }
    }

    /// A button that is a switch went down or up: `true` when it was one, and nothing else is to come of it.
    fn touch_switch(&mut self, button: TouchButton, pressed: bool) -> bool {
        match button {
            TouchButton::Sprint if pressed => self.controls.switch_touch_sprint(),
            TouchButton::Combo if pressed => self.touch_combo(),
            TouchButton::LeftHand if pressed => {
                let on = !self.controls.touch_choose_left();
                self.controls.set_touch_choose_left(on);
            }
            TouchButton::Scores if pressed => {
                let on = !self.controls.touch_scores();
                self.controls.set_touch_scores(on);
            }
            // Whoever shoots has chosen.
            TouchButton::Fire | TouchButton::AltFire if pressed => {
                self.controls.set_touch_choose_left(false);
            }
            _ => {}
        }
        matches!(
            button,
            TouchButton::Sprint | TouchButton::Combo | TouchButton::LeftHand | TouchButton::Scores
        )
    }

    /// Whether the player holds a weapon of their own choice in each hand.
    fn combo_wielding(&self) -> bool {
        matches!(&self.phase, Some(Phase::Playing(playing))
            if playing.weapons.as_ref().is_some_and(PlayerWeapons::fires_separately))
    }

    /// The combo weapons' button: a second weapon, and the weapon buttons choose it at once; or away with it.
    fn touch_combo(&mut self) {
        let before = self.combo_wielding();
        self.toggle_dual_wielding();
        let now = self.combo_wielding();
        // (A busy weapon refuses, as it does the key.)
        if now != before {
            self.controls.set_touch_choose_left(now);
        }
    }

    /// Feed what the touch controls have asked as the events of a pad, a mouse and the keys.
    fn feed_touch_outputs(&mut self) -> AppControl {
        let outputs = match &mut self.touch_controls {
            Some(controls) => controls.take_outputs(),
            None => return self.control(),
        };
        // The system's call is posted to its own thread, so the frame does not wait for it.
        if wants_tick(&outputs, self.touch_prefs.settings.haptics) {
            ss2_platform::system_ui::haptic_tick();
        }
        let outputs: Vec<TouchOutput> = outputs
            .into_iter()
            .filter(|output| match *output {
                TouchOutput::Button { button, pressed } => !self.touch_switch(button, pressed),
                _ => true,
            })
            .collect();
        let mut events = Vec::new();
        {
            let keys = self.controls.keys();
            let bound = |action: &str| {
                keys.bindings(action)
                    .iter()
                    .copied()
                    .find(|b| !matches!(b, Binding::GamepadAxis { .. }))
            };
            for output in &outputs {
                events.extend(events_for(output, &bound));
            }
        }
        // What is fed in is the app's own: the mouse stand-in must not take the fire button's click for a finger.
        let was_synthetic = std::mem::replace(&mut self.touch_synthetic, true);
        let mut answer = self.control();
        for event in events {
            if self.event(PlatformEvent::Input(event)) == AppControl::Exit {
                answer = AppControl::Exit;
                break;
            }
        }
        self.touch_synthetic = was_synthetic;
        answer
    }

    /// Whether the touch controls are on the screen: in a level in play, but not over a cutscene, nor while the player has a
    /// gamepad in the hands (T03-111).
    pub(super) fn shows_touch_controls(&self) -> bool {
        self.touch_prefs.enabled
            && self.is_playing()
            && !self.cutscene_is_view()
            && !self.pad_in_use
    }

    /// Put the touch controls over this frame's HUD, where they show.
    pub(super) fn draw_touch_controls(&mut self, window: (u32, u32), insets: SafeInsets) {
        // T03-144: while a level is played with them, a thumb that lands on a side edge is no swipe back (menus keep it).
        // T03-146: and while the keyboard on the screen is up, whose outer keys a thumb drifting inward would otherwise take for a
        // Back swipe, which drops what was typed.
        ss2_platform::system_ui::keep_edge_swipes(
            keeps_edge_swipes(
                self.touch_prefs.enabled,
                self.is_playing(),
                self.keyboard_up(),
            ),
            window.0,
            window.1,
        );
        if !self.shows_touch_controls() {
            // A scene, or a pad in the hands: the button that takes the score table away is gone.
            self.controls.set_touch_scores(false);
            return;
        }
        let page = self.hud.netricsa_open();
        let shapes = self.touch_controls_now(window, insets, page).overlay();
        if let Some(renderer) = self.renderer.as_mut() {
            self.touch_art.prepare(renderer, &shapes);
        }
        let art = &self.touch_art;
        let image_of = |image| art.handle(image);
        crate::touch_overlay::fill(&shapes, &image_of, &mut self.touch_frame);
        self.hud.add_overlay(&self.touch_frame, window, &image_of);
    }

    /// Let go of everything the touch controls hold, as events (a menu opened, the focus left).
    pub(super) fn release_play_touch(&mut self) -> AppControl {
        if let Some(controls) = &mut self.touch_controls {
            controls.release_all();
        }
        self.feed_touch_outputs()
    }

    /// With the touch controls on and a level in play the mouse is a finger: a click is a landing, the cursor moves it, and
    /// the raw motion (which would also turn the view) is dropped. `true` when the event was taken.
    pub(super) fn mouse_as_finger(&mut self, event: &PlatformEvent) -> bool {
        if !self.touch_prefs.enabled || self.touch_synthetic || !self.is_playing() {
            return false;
        }
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        match *input {
            InputEvent::MouseMotion { .. } => true,
            InputEvent::CursorMoved { x, y } => {
                self.cursor = ss2_ui::Vec2 { x, y };
                if self.mouse_finger_down {
                    self.touch_play(MOUSE_FINGER, TouchPhase::Moved, x, y);
                }
                true
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => {
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.mouse_finger_down = pressed;
                let phase = if pressed {
                    TouchPhase::Started
                } else {
                    TouchPhase::Ended
                };
                self.touch_play(MOUSE_FINGER, phase, x, y);
                true
            }
            _ => false,
        }
    }

    /// A menu finger's mouse event: it clicks when lifted, not when it lands ([`App::left_button`]).
    fn finger_event(&mut self, event: InputEvent) -> AppControl {
        let was = std::mem::replace(&mut self.finger_click, true);
        let answer = self.event(PlatformEvent::Input(event));
        self.finger_click = was;
        answer
    }

    /// Let go of every finger that stands for the mouse (the app lost the focus, a level began).
    pub(super) fn release_touch(&mut self) {
        for action in self.touch_menu.cancel_all() {
            for mouse in mouse_events(&action) {
                self.finger_event(mouse);
            }
        }
        // Netricsa's page is no mouse: there is nothing to put right.
        self.touch_page.cancel_all();
        // T03-146: a finger on the on-screen keyboard (a held Backspace) goes with the others.
        self.keyboard.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound_to_keys(action: &str) -> Option<Binding> {
        match action {
            FIRE => Some(Binding::Mouse(MouseButton::Left)),
            JUMP => Some(Binding::Key(KeyCode::Space)),
            _ => None,
        }
    }

    /// T03-073.
    #[test]
    fn a_button_going_down_ticks_once_and_nothing_else_does() {
        let down = |button| TouchOutput::Button {
            button,
            pressed: true,
        };
        let up = |button| TouchOutput::Button {
            button,
            pressed: false,
        };
        assert!(wants_tick(&[down(TouchButton::Jump)], true));
        // Two at once, or a switch that is a button too: still one tick for the frame.
        assert!(wants_tick(
            &[down(TouchButton::Jump), down(TouchButton::Sprint)],
            true
        ));
        // Letting go is not a press, the stick and the look are not buttons, and a frame with nothing says nothing.
        assert!(!wants_tick(&[up(TouchButton::Fire)], true));
        assert!(!wants_tick(
            &[
                TouchOutput::Move { x: 1.0, y: 0.0 },
                TouchOutput::Look { dx: 3.0, dy: 0.0 }
            ],
            true
        ));
        assert!(!wants_tick(&[], true));
        // The player's switch.
        assert!(!wants_tick(&[down(TouchButton::Fire)], false));
    }

    /// A finger that stays on a button, and moves a little, ticks when it lands and not again: the controls say a button once.
    #[test]
    fn a_button_held_down_ticks_when_it_lands_only() {
        let mut controls = TouchControls::new(
            ss2_platform::touch_controls::TouchSettings::default(),
            2400,
            1080,
        );
        let fire = controls
            .overlay()
            .into_iter()
            .find_map(|s| match s.kind {
                ss2_platform::touch_controls::ShapeKind::Button {
                    button: TouchButton::Fire,
                    ..
                } => Some(s.center),
                _ => None,
            })
            .unwrap();
        let mut ticks = 0;
        let mut frame = |controls: &mut TouchControls| {
            if wants_tick(&controls.take_outputs(), true) {
                ticks += 1;
            }
        };
        controls.event(1, TouchPhase::Started, fire, 0.0);
        frame(&mut controls);
        for step in 1..30 {
            let at = Point::new(fire.x + step as f32, fire.y);
            controls.event(1, TouchPhase::Moved, at, step as f32 / 60.0);
            frame(&mut controls);
        }
        controls.event(1, TouchPhase::Ended, fire, 1.0);
        frame(&mut controls);
        assert_eq!(ticks, 1);
    }

    /// T03-105: only the pause button is the Escape key; a switch is nobody's key.
    #[test]
    fn the_back_swipe_is_kept_off_the_side_edges_in_play_and_over_the_keyboard() {
        assert!(keeps_edge_swipes(true, true, false), "a level in play");
        assert!(keeps_edge_swipes(true, false, true), "a text field");
        assert!(!keeps_edge_swipes(true, false, false), "a menu keeps it");
        assert!(!keeps_edge_swipes(false, true, true), "a PC has none");
    }

    #[test]
    fn a_switch_comes_to_no_key() {
        for button in TouchButton::ALL {
            let output = TouchOutput::Button {
                button,
                pressed: true,
            };
            let events = events_for(&output, &|_| Some(Binding::Key(KeyCode::Space)));
            let escape = events.iter().any(|e| {
                matches!(
                    e,
                    InputEvent::Key {
                        key: KeyCode::Escape,
                        ..
                    }
                )
            });
            assert_eq!(escape, button == TouchButton::Pause, "{button:?}");
            let switch = matches!(
                button,
                TouchButton::Sprint
                    | TouchButton::Combo
                    | TouchButton::LeftHand
                    | TouchButton::Scores
            );
            assert_eq!(events.is_empty(), switch, "{button:?}");
        }
    }

    #[test]
    fn the_stick_is_a_left_stick_and_a_swipe_is_mouse_motion() {
        let events = events_for(&TouchOutput::Move { x: 0.5, y: -1.0 }, &bound_to_keys);
        assert_eq!(
            events,
            vec![
                InputEvent::GamepadAxis {
                    pad: TOUCH_PAD,
                    axis: GamepadAxis::LeftStickX,
                    value: 0.5
                },
                InputEvent::GamepadAxis {
                    pad: TOUCH_PAD,
                    axis: GamepadAxis::LeftStickY,
                    value: -1.0
                },
            ]
        );
        assert_eq!(
            events_for(&TouchOutput::Look { dx: 3.0, dy: -2.0 }, &bound_to_keys),
            vec![InputEvent::MouseMotion { dx: 3.0, dy: -2.0 }]
        );
    }

    #[test]
    fn a_button_is_whatever_the_player_bound_to_its_action() {
        let press =
            |button, pressed| events_for(&TouchOutput::Button { button, pressed }, &bound_to_keys);
        assert_eq!(
            press(TouchButton::Fire, true),
            vec![InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed: true
            }]
        );
        assert_eq!(
            press(TouchButton::Jump, false),
            vec![InputEvent::Key {
                key: KeyCode::Space,
                pressed: false,
                repeat: false
            }]
        );
        assert!(
            press(TouchButton::Crouch, true).is_empty(),
            "an unbound action does nothing"
        );
    }

    #[test]
    fn the_pause_button_is_escape_whatever_the_bindings_are() {
        assert_eq!(
            events_for(
                &TouchOutput::Button {
                    button: TouchButton::Pause,
                    pressed: true
                },
                &|_| None
            ),
            vec![InputEvent::Key {
                key: KeyCode::Escape,
                pressed: true,
                repeat: false
            }]
        );
    }

    #[test]
    fn every_button_but_pause_and_the_switches_has_an_action_of_the_binding_table() {
        for button in [
            TouchButton::Fire,
            TouchButton::AltFire,
            TouchButton::Jump,
            TouchButton::Crouch,
            TouchButton::Use,
            TouchButton::Grenade,
            TouchButton::PreviousWeapon,
            TouchButton::NextWeapon,
            TouchButton::Netricsa,
            TouchButton::Mark,
            TouchButton::Chat,
        ] {
            let action = action_of(button).expect("an action");
            let keys = crate::controls::KeyMap::standard();
            assert!(
                !keys.bindings(action).is_empty(),
                "{action} has no standard binding"
            );
        }
    }

    use ss2_platform::touch_menu::MenuTouch;

    #[test]
    fn a_tap_reaches_four_millimetres_of_the_display() {
        let inch = if cfg!(target_os = "android") {
            160.0
        } else {
            96.0
        };
        let one = super::tap_reach(super::pixels_per_inch(1.0, None), 1.0);
        assert!((one - inch * 4.0 / 25.4).abs() < 1e-3);
        // A denser display takes more pixels, a larger canvas fewer units.
        let dense = super::tap_reach(super::pixels_per_inch(2.5, None), 1.0);
        assert!((dense - 2.5 * one).abs() < 1e-3);
        assert!(
            (super::tap_reach(super::pixels_per_inch(1.0, None), 2.0) - one / 2.0).abs() < 1e-3
        );
        // The player can say what the display is: 395 pixels to the inch is 15.55 units to the millimetre.
        let said = super::pixels_per_inch(1.0, Some(395.0));
        assert!((super::tap_reach(said, 1.0) / 4.0 - 15.55).abs() < 0.01);
        for bad in [0.0, -1.0, f32::NAN] {
            assert_eq!(super::pixels_per_inch(1.0, Some(bad)), inch);
        }
    }

    const LIST: MenuContext = MenuContext {
        scrollable: true,
        bar_grabbed: false,
        right_click: false,
        defer_press: false,
    };

    fn feed(t: &mut MenuTouch, id: u64, phase: TouchPhase, x: f32, y: f32) -> Vec<InputEvent> {
        t.event(id, phase, Point::new(x, y), 0.0, LIST)
            .iter()
            .flat_map(mouse_events)
            .collect()
    }

    fn moved(x: f32, y: f32) -> InputEvent {
        InputEvent::CursorMoved { x, y }
    }

    fn button(button: MouseButton, pressed: bool) -> InputEvent {
        InputEvent::MouseButton { button, pressed }
    }

    #[test]
    fn a_drag_of_one_finger_is_a_press_a_run_of_moves_and_a_release() {
        let mut t = MenuTouch::default();
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0),
            vec![moved(100.0, 50.0), button(MouseButton::Left, true)]
        );
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Moved, 140.0, 50.0),
            vec![moved(140.0, 50.0)]
        );
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Ended, 180.0, 50.0),
            vec![moved(180.0, 50.0), button(MouseButton::Left, false)]
        );
    }

    #[test]
    fn a_second_finger_is_not_a_second_mouse() {
        let mut t = MenuTouch::default();
        feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0);
        assert!(feed(&mut t, 2, TouchPhase::Started, 400.0, 300.0).is_empty());
        assert!(feed(&mut t, 2, TouchPhase::Moved, 410.0, 300.0).is_empty());
        assert!(feed(&mut t, 2, TouchPhase::Ended, 410.0, 300.0).is_empty());
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Ended, 100.0, 50.0),
            vec![moved(100.0, 50.0), button(MouseButton::Left, false)]
        );
    }

    #[test]
    fn a_finger_the_system_takes_away_lets_go_of_the_button() {
        let mut t = MenuTouch::default();
        feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0);
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Cancelled, 0.0, 0.0),
            // Away from everything first, so that nothing is clicked.
            vec![moved(NOWHERE, NOWHERE), button(MouseButton::Left, false)]
        );
    }

    #[test]
    fn a_press_that_turns_into_a_scroll_is_taken_back_away_from_every_row() {
        let mut t = MenuTouch::default();
        feed(&mut t, 1, TouchPhase::Started, 400.0, 300.0);
        let events = feed(&mut t, 1, TouchPhase::Moved, 400.0, 360.0);
        // The scroll itself is the list's, not a mouse event; the release is over nothing.
        assert_eq!(
            events,
            vec![moved(NOWHERE, NOWHERE), button(MouseButton::Left, false)]
        );
        assert!(feed(&mut t, 1, TouchPhase::Moved, 400.0, 400.0).is_empty());
        assert!(feed(&mut t, 1, TouchPhase::Ended, 400.0, 400.0).is_empty());
    }

    #[test]
    fn a_right_click_is_the_cursor_and_the_right_button_down_and_up() {
        assert_eq!(
            mouse_events(&MenuAction::RightClick(Point::new(5.0, 6.0))),
            vec![
                moved(5.0, 6.0),
                button(MouseButton::Right, true),
                button(MouseButton::Right, false)
            ]
        );
    }

    /// T03-144: a finger that lands on the page and lifts without moving is a click of the left button there; one that
    /// drags, one that waits too long and one that only stops a coasting page are not.
    #[test]
    fn a_tap_on_netricsas_page_is_a_click_and_a_drag_is_not() {
        let mut p = PageScroll::default();
        let at = Point::new(300.0, 400.0);
        p.land(at, 1.0, false, false);
        assert!(p.lift(Point::new(305.0, 402.0), 1.1, 24.0), "a tap");
        assert!(!p.lift(at, 1.2, 24.0), "and only once");
        p.land(at, 1.0, false, false);
        p.moved(Point::new(300.0, 480.0));
        assert!(!p.lift(at, 1.1, 24.0), "it went and came back: a drag");
        p.land(at, 1.0, false, false);
        assert!(!p.lift(at, 1.5, 24.0), "a long press is no tap");
        p.land(at, 1.0, false, true);
        assert!(!p.lift(at, 1.1, 24.0), "it stopped a coasting page");
        p.land(at, 1.0, false, false);
        p.cancel();
        assert!(!p.lift(at, 1.1, 24.0), "a finger the system took is none");
    }

    /// T03-146: the slop is 8 dp of the display, so that a thumb rolling on a button of a dense display is not taken for a drag.
    #[test]
    fn a_tap_may_stray_eight_dp() {
        // Android's own dp is 1/160 inch: a 2.625 density (420 dpi) is 21 pixels, a 3.5 one (560 dpi) 28.
        assert!((slop_pixels(420.0) - 21.0).abs() < 1e-3);
        assert!((slop_pixels(560.0) - 28.0).abs() < 1e-3);
        // Never nothing, never a fifth of the screen.
        assert_eq!(slop_pixels(96.0), SLOP_PIXELS.0);
        assert_eq!(slop_pixels(5000.0), SLOP_PIXELS.1);
        // The page's tap follows it.
        let mut p = PageScroll::default();
        let at = Point::new(300.0, 400.0);
        p.land(at, 1.0, false, false);
        assert!(p.lift(Point::new(300.0, 428.0), 1.1, 30.0), "28 px of 30");
        p.land(at, 1.0, false, false);
        assert!(!p.lift(Point::new(300.0, 428.0), 1.1, 21.0), "28 px of 21");
    }

    #[test]
    fn netricsas_page_moves_a_line_for_every_line_of_finger_and_keeps_the_fractions() {
        let mut p = PageScroll::default();
        let line = 1080.0 * PAGE_LINE;
        // A finger moving up the screen (negative) reads further down the page: positive lines.
        assert_eq!(p.lines(-3.0 * line, 1080.0), 3);
        assert_eq!(p.lines(-0.5 * line, 1080.0), 0);
        assert_eq!(p.lines(-0.5 * line, 1080.0), 1);
        assert_eq!(p.lines(2.0 * line, 1080.0), -2);
        assert_eq!(p.lines(f32::NAN, 1080.0), 0);
        assert_eq!(p.lines(10.0, 0.0), 0);
    }
}
