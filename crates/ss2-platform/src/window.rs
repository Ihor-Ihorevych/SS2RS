//! The window and the `winit` event loop, driving an application through the platform contract
//! (`ss2-platform-api`, RFC 0003).
//!
//! [`run`] creates the window, turns what `winit` reports into [`PlatformEvent`]s and calls
//! [`AppHandler::event`] / [`AppHandler::frame`]; the app answers with [`AppControl`]. The one thing
//! the windowing-free contract cannot carry is the window itself, which a renderer needs to create
//! its surface: that is the extra hook of [`PlatformApp`].
//!
//! Keyboard and mouse input arrive as [`InputEvent`]s (T03-002): physical keys with auto-repeat,
//! typed text, raw mouse motion for aiming, absolute cursor position for menus, buttons and
//! scrolling. Losing focus releases every held key and button, as the contract promises. Gamepads
//! (T03-003, see [`crate::gamepad`]) are polled once per loop iteration and arrive as the same
//! [`InputEvent`]s; the standard `SDL_GAMECONTROLLERCONFIG` environment variable adds pad mappings.
//! On Android they are read before `winit` looks at the input, which has no use for them (T03-111).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use ss2_platform_api::{
    AppControl, AppHandler, DisplayPlan, DisplayRequest, FrameInfo, InputEvent, LifecycleEvent,
    MonitorInfo, PlatformEvent, ResolvedMode, SurfaceInfo, WindowMode,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::error::ExternalError;
use winit::event::{DeviceEvent, DeviceId, ElementState, Ime, KeyEvent, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::PhysicalKey;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::{CursorGrabMode, Fullscreen, Icon, Window, WindowId};

use crate::display;
use crate::gamepad::GamepadConfig;
#[cfg(not(all(target_os = "android", feature = "gamepad")))]
use crate::gamepad::GamepadSource;
#[cfg(all(target_os = "android", feature = "gamepad"))]
use crate::gamepad::{AndroidInput as GamepadSource, android_pads};
use crate::input::{self, HeldInputs};
use crate::raw_mouse::RawMouse;
use crate::shown::{Idle, Shown};
use crate::system_ui::{self, SafeInsets};
use crate::translate::{self, Observed, ResizeFilter};

/// Largest logical window size we accept (a typo guard, not a real limit).
const MAX_DIMENSION: u32 = 16_384;

/// A cursor the system would not give is asked for again this often.
const CURSOR_RETRY: Duration = Duration::from_millis(50);

/// A loop that stood still for this long was stopped by the system ([`Stall`]).
const STOPPED: Duration = Duration::from_secs(2);

/// Notices that the system stopped the loop for a while and started it again without a word (T03-135). Android 8 does that when
/// the screen goes dark on a phone without a lock screen: the window stays, the focus stays, and `winit` passes on neither the
/// pause nor the stop of the activity. The app is told that the focus went and came back, which holds a game in play as any
/// other way out does.
#[derive(Default)]
struct Stall {
    last: Option<Moment>,
}

/// A moment by two clocks. T03-140: the steady one stands still while a phone sleeps (the very case a dark screen is), the
/// wall clock goes on; either of them saying that the time went by is enough. The wall clock can be set, which at worst
/// opens the pause menu once.
#[derive(Clone, Copy)]
struct Moment {
    steady: Instant,
    wall: SystemTime,
}

impl Moment {
    fn now() -> Self {
        Self {
            steady: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// The longer of the two clocks' times since `before` (a wall clock set back counts as none).
    fn since(self, before: Self) -> Duration {
        let steady = self.steady.saturating_duration_since(before.steady);
        let wall = self.wall.duration_since(before.wall).unwrap_or_default();
        steady.max(wall)
    }
}

impl Stall {
    /// Call as a frame is asked for. Whether none was asked for in a while since the last one was done ([`Stall::done`]).
    fn noticed(&mut self, now: Moment) -> bool {
        let before = self.last.replace(now);
        before.is_some_and(|before| now.since(before) >= STOPPED)
    }

    /// The frame is done. T03-140: the wait is counted from here, so that a frame that itself takes long (the one that takes a
    /// loaded level, a driver building its shaders) is not taken for a stop and does not throw the player into the pause menu.
    fn done(&mut self, now: Moment) {
        self.last = Some(now);
    }

    /// The loop had a reason to stand still (no window): the next turn is no stall.
    fn forget(&mut self) {
        self.last = None;
    }
}

/// Why [`run`] stopped abnormally.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// The [`WindowConfig`] is unusable.
    #[error("invalid window configuration: {0}")]
    InvalidConfig(String),
    /// The OS event loop could not be created or failed.
    #[error("event loop error: {0}")]
    EventLoop(String),
    /// The machine lacks something the window needs: what, and what to do about it, for the player.
    #[error("{0}")]
    Missing(String),
    /// The window could not be created.
    #[error("cannot create the window: {0}")]
    Window(String),
    /// The application refused to start (its [`PlatformApp::window_ready`] returned an error).
    #[error("application error: {0}")]
    App(String),
}

/// How to create the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowConfig {
    /// Title bar text.
    pub title: String,
    /// Initial client size in **logical** pixels.
    pub size: (u32, u32),
    /// Start borderless-fullscreen (shorthand for `display.mode = Borderless` when `display`
    /// is left at its default).
    pub fullscreen: bool,
    /// Which window mode, monitor, resolution and refresh rate to start with.
    pub display: DisplayRequest,
    /// The picture in the title bar and the task bar; the system's own without one, and always on Android.
    pub icon: Option<WindowIcon>,
}

/// A square picture for [`WindowConfig::icon`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowIcon {
    /// RGBA, straight alpha, row by row from the top.
    pub rgba: Vec<u8>,
    /// Pixels a side.
    pub side: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "SS2RS".to_owned(),
            size: (1280, 720),
            fullscreen: false,
            display: DisplayRequest::default(),
            icon: None,
        }
    }
}

impl WindowConfig {
    /// The display request to start with: `display`, with `fullscreen` meaning borderless
    /// fullscreen when no other mode was asked for.
    pub fn display_request(&self) -> DisplayRequest {
        let mut request = self.display.clone();
        if self.fullscreen && request.mode == WindowMode::Windowed {
            request.mode = WindowMode::Borderless;
        }
        request
    }

    /// Check the values before touching the OS.
    ///
    /// # Errors
    /// [`PlatformError::InvalidConfig`] for an empty title or a size that is zero or absurd.
    pub fn validate(&self) -> Result<(), PlatformError> {
        if self.title.trim().is_empty() {
            return Err(PlatformError::InvalidConfig("the title is empty".into()));
        }
        let (w, h) = self.size;
        if w == 0 || h == 0 || w > MAX_DIMENSION || h > MAX_DIMENSION {
            return Err(PlatformError::InvalidConfig(format!(
                "size {w}x{h} must be within 1..={MAX_DIMENSION} in both directions"
            )));
        }
        Ok(())
    }
}

/// The live window, as handed to the application for creating a rendering surface and for the few
/// window operations an app needs. Cheap to clone.
#[derive(Clone)]
pub struct PlatformWindow {
    window: Arc<Window>,
    display: OwnedDisplayHandle,
    /// Shared with the loop, which must know whether the cursor is captured (to stop reporting
    /// absolute positions) and releases the capture when the window loses focus.
    captured: Arc<AtomicBool>,
    /// The app asked for the cursor and has not let it go: it is taken as soon as the system gives it (T03-116).
    wanted: Arc<AtomicBool>,
    /// Whether the free cursor shows ([`Self::set_cursor_shown`]).
    shown: Arc<AtomicBool>,
}

impl PlatformWindow {
    /// The `winit` window (implements `raw-window-handle`; `wgpu` surfaces are created from it).
    pub fn window(&self) -> &Arc<Window> {
        &self.window
    }

    /// The display connection, needed by `wgpu` to create an instance on some platforms.
    pub fn display_handle(&self) -> OwnedDisplayHandle {
        self.display.clone()
    }

    /// Current client size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        let s = self.window.inner_size();
        (s.width, s.height)
    }

    /// Physical pixels per logical pixel.
    pub fn scale_factor(&self) -> f32 {
        translate::sanitize_scale(self.window.scale_factor())
    }

    /// The strips along the edges the system covers (a notch, rounded corners, a gesture bar), in physical pixels of
    /// this window (T03-008). Nothing on a PC, unless `SS2_SAFE_INSETS` says otherwise; the HUD and the touch controls
    /// stay inside the rest. Asked every frame: it is cheap, and it changes with the orientation.
    pub fn safe_insets(&self) -> SafeInsets {
        let (width, height) = self.size();
        system_ui::current_insets(width, height)
    }

    /// Switch between windowed and borderless fullscreen.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.window
            .set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
    }

    /// The connected monitors with their video modes, for the options screen.
    pub fn monitors(&self) -> Vec<MonitorInfo> {
        display::list_monitors(
            self.window.available_monitors(),
            self.window.primary_monitor().as_ref(),
        )
    }

    /// The place of the monitor the window is on now in [`PlatformWindow::monitors`], when the system says (it may not, for a window that is not shown).
    pub fn current_monitor_index(&self) -> Option<usize> {
        let here = self.window.current_monitor()?;
        display::position_of(self.window.available_monitors(), &here)
    }

    /// Apply a window mode, monitor, resolution and refresh rate. Wishes that cannot be met
    /// fall back (see [`ss2_platform_api::plan_display`]) and are logged; the plan that was
    /// really applied is returned.
    ///
    /// A request that names no monitor is for the one the window is on (T10-193): the player who changes the window mode on a second screen
    /// keeps the game there. The size of a window is kept inside that monitor as it is when the window is made (`fit_to_monitor`).
    pub fn set_display(&self, request: &DisplayRequest) -> DisplayPlan {
        let here = self.window.current_monitor();
        let (fullscreen, plan) = display::resolve_fullscreen_on(
            self.window.available_monitors(),
            self.window.primary_monitor().as_ref(),
            here.as_ref(),
            display::may_switch_modes(&self.display),
            request,
        );
        for note in &plan.notes {
            tracing::warn!("{note}");
        }
        self.window.set_fullscreen(fullscreen);
        // A windowed window takes the requested resolution as the size of its client area (fullscreen modes get theirs from the video mode).
        if plan.mode == ResolvedMode::Windowed
            && let Some((width, height)) = request.resolution.filter(|&(w, h)| w > 0 && h > 0)
        {
            // Not bigger than the monitor lets a window be: one as large as the screen loses its bottom, where Apply and Back are.
            let (width, height) = match here.or_else(|| self.window.primary_monitor()) {
                Some(monitor) if !cfg!(target_os = "android") => {
                    let screen = monitor.size();
                    display::fit_to_monitor((width, height), 1.0, (screen.width, screen.height))
                }
                _ => (width, height),
            };
            // The system may answer later (or with another size); the resize event reports what it really is.
            let _ = self
                .window
                .request_inner_size(winit::dpi::PhysicalSize::new(width, height));
        }
        plan
    }

    /// Change the title bar text.
    pub fn set_title(&self, title: &str) {
        self.window.set_title(title);
    }

    /// Capture the cursor for mouse-look: hide it and keep it from leaving the window, so
    /// [`InputEvent::MouseMotion`] keeps flowing and no absolute [`InputEvent::CursorMoved`] is
    /// sent meanwhile. Tries a true lock first and falls back to confining the cursor to the window
    /// (Windows only offers the latter). `false` releases it and shows the cursor again.
    ///
    /// **Losing focus releases the capture** (the OS drops the grab anyway); capture again from
    /// the `FocusChanged(true)` event if the game wants it back.
    ///
    /// **A window without the focus does not take it** (T03-116): an X server gives the pointer to whoever asks, and a
    /// level that was ready while the player read something else locked it into the game's window. It is taken when the
    /// focus comes. Refused for the moment (a window manager may hold the pointer itself for the click that brought the
    /// window to the front), it is asked for again until it is had or let go of.
    ///
    /// # Errors
    /// The OS refused both grab modes; the cursor is left as it was.
    pub fn set_cursor_captured(&self, captured: bool) -> Result<(), String> {
        self.wanted.store(captured, Ordering::Relaxed);
        if captured {
            return if self.window.has_focus() {
                self.take_cursor()
            } else {
                Ok(())
            };
        }
        // Releasing cannot meaningfully fail; the cursor must come back regardless.
        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        self.window
            .set_cursor_visible(self.shown.load(Ordering::Relaxed));
        self.captured.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn take_cursor(&self) -> Result<(), String> {
        // T03-175: a Mac holds the pointer where it is, which may be over another program's window: the clicks went there.
        #[cfg(target_os = "macos")]
        {
            let size = self.window.inner_size();
            let middle = winit::dpi::PhysicalPosition::new(size.width / 2, size.height / 2);
            if let Err(e) = self.window.set_cursor_position(middle) {
                tracing::debug!("the pointer stays where it is: {e}");
            }
        }
        self.window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
            .map_err(|e| {
                if matches!(e, ExternalError::NotSupported(_)) {
                    // Asking again would not help.
                    self.wanted.store(false, Ordering::Relaxed);
                }
                format!("cannot capture the cursor: {e}")
            })?;
        self.window.set_cursor_visible(false);
        self.captured.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Whether the cursor was asked for and is still to be taken.
    fn cursor_is_due(&self) -> bool {
        self.wanted.load(Ordering::Relaxed) && !self.is_cursor_captured() && self.window.has_focus()
    }

    /// Whether the desktop says after each picture that the next may come, and says nothing to a window nobody sees
    /// (Wayland, T03-118). There a picture is to be kept back until [`PlatformApp::show_picture`]: handed over at once it
    /// would hold the whole program up while the window is hidden.
    pub fn is_told_when_to_show(&self) -> bool {
        self.display
            .display_handle()
            .is_ok_and(|display| matches!(display.as_raw(), RawDisplayHandle::Wayland(_)))
    }

    /// Ask for the word that the picture about to be handed over was shown. Call it right before, and only then: the word
    /// comes for a picture, and without one there would be none.
    pub fn picture_follows(&self) {
        self.window.pre_present_notify();
    }

    /// Whether the window is one of an X server.
    fn is_on_x11(&self) -> bool {
        self.display.display_handle().is_ok_and(|display| {
            matches!(
                display.as_raw(),
                RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)
            )
        })
    }

    /// Show or hide the cursor while it is free (T10-166: it goes away while a pad is used). A captured one is hidden
    /// whatever this says, and what was said last holds when it is let go.
    pub fn set_cursor_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
        if !self.is_cursor_captured() {
            self.window.set_cursor_visible(shown);
        }
    }

    /// Whether the cursor is currently captured.
    pub fn is_cursor_captured(&self) -> bool {
        self.captured.load(Ordering::Relaxed)
    }

    /// Allow input-method (IME) composition for the console and chat. Plain typing produces
    /// [`InputEvent::Text`] either way; this is for text that needs composing (CJK, accents).
    pub fn set_text_input(&self, enabled: bool) {
        self.window.set_ime_allowed(enabled);
    }
}

/// An [`AppHandler`] that also wants the window.
///
/// Call order at startup, which a renderer can rely on:
/// 1. `event(Lifecycle(Resumed))`
/// 2. [`window_ready`](Self::window_ready): create the surface from the window here
/// 3. `event(Lifecycle(SurfaceReady))`, then frames
///
/// When the surface goes away ([`SurfaceLost`](LifecycleEvent::SurfaceLost), a suspend, or the
/// loop ending) [`window_lost`](Self::window_lost) is called so the app can drop everything that
/// holds the window (the renderer) **before** the window is destroyed.
pub trait PlatformApp: AppHandler {
    /// The window exists. Return an error to abort startup; [`run`] then returns
    /// [`PlatformError::App`] with that message.
    ///
    /// # Errors
    /// Any message; it ends the loop.
    fn window_ready(&mut self, window: &PlatformWindow) -> Result<(), String>;

    /// The window is going away; release anything tied to it. Default: nothing.
    fn window_lost(&mut self) {}

    /// The picture drawn by the last frame may be shown now (T03-118): hand it over if it was kept back, with
    /// [`PlatformWindow::picture_follows`] right before. Only a window that
    /// [`is_told_when_to_show`](PlatformWindow::is_told_when_to_show) needs it. Default: nothing.
    ///
    /// While such a window is hidden the frames go on, about 60 a second, with no call of this between them, and after a
    /// second it is told as a minimised one is: resized to nothing, and to its size again when it is seen.
    fn show_picture(&mut self) {}

    /// The event loop is ending for good (T08-072): the last chance to say goodbye on a network. Default: nothing.
    fn exiting(&mut self) {}
}

/// Create the window and run the application until it asks to exit (or the window closes with
/// nobody handling `CloseRequested`: the app decides, so it must return [`AppControl::Exit`]).
///
/// Must be called on the main thread (an OS requirement on macOS and Windows event loops).
///
/// # Errors
/// [`PlatformError`] if the configuration is invalid, the event loop or window cannot be created,
/// or the app's `window_ready` fails.
pub fn run(config: &WindowConfig, app: &mut dyn PlatformApp) -> Result<(), PlatformError> {
    config.validate()?;
    let event_loop = new_event_loop()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    // A machine without gamepad support (or one where the system library will not start) just has no pads.
    let mappings = std::env::var("SDL_GAMECONTROLLERCONFIG").ok();
    let gamepads = match GamepadSource::new(GamepadConfig::default(), mappings.as_deref()) {
        Ok(source) => Some(source),
        Err(error) => {
            tracing::warn!("no gamepads will be read: {error}");
            None
        }
    };
    let mut driver = Driver {
        config,
        app,
        gamepads,
        window: None,
        main_window: None,
        resizes: ResizeFilter::default(),
        held: HeldInputs::default(),
        focused: false,
        unfocused: false,
        on_x11: false,
        raw_mouse: RawMouse::default(),
        told_when_to_show: false,
        shown: Shown::default(),
        asked_for_cursor: Instant::now(),
        stall: Stall::default(),
        frame_index: 0,
        last_frame: None,
        failure: None,
    };
    event_loop
        .run_app(&mut driver)
        .map_err(|e| PlatformError::EventLoop(e.to_string()))?;
    match driver.failure.take() {
        Some(failure) => Err(failure),
        None => Ok(()),
    }
}

/// The `winit` loop of this platform. Android's loop is tied to the `NativeActivity` the entry point registered
/// ([`crate::android::set_app`]); everywhere else it is the plain one.
#[cfg(not(target_os = "android"))]
fn new_event_loop() -> Result<EventLoop<()>, PlatformError> {
    // T03-114: `winit` loads the libraries of a Linux desktop as it starts, and panics over some that are not there.
    let made = std::panic::catch_unwind(EventLoop::new).map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        match what_is_missing(text) {
            Some(missing) => missing,
            None => std::panic::resume_unwind(panic),
        }
    })?;
    made.map_err(|e| {
        let text = e.to_string();
        what_is_missing(&text)
            .unwrap_or_else(|| PlatformError::EventLoop(format!("cannot create it: {text}")))
    })
}

/// What a Linux machine lacks when the event loop fails with `text`, if that is known (T03-114).
#[cfg(not(target_os = "android"))]
fn what_is_missing(text: &str) -> Option<PlatformError> {
    // (The Wayland and the X11 side both use libxkbcommon; the second library is for X11 alone, and the lighter desktops
    // do not bring it.)
    let library = ["libxkbcommon-x11", "libxkbcommon"]
        .into_iter()
        .find(|library| text.contains(library));
    if let Some(library) = library {
        return Some(PlatformError::Missing(format!(
            "SS2RS needs the system library {library}, which is not installed. Install it and start SS2RS again:\n  \
             Debian, Ubuntu, Mint: sudo apt install {library}{0}\n  \
             Fedora: sudo dnf install {library}\n  \
             Arch: sudo pacman -S {library}\n  \
             openSUSE: sudo zypper install {library}{0}",
            if library == "libxkbcommon" { "0" } else { "-0" }
        )));
    }
    text.contains("nor DISPLAY is set").then(|| {
        PlatformError::Missing(
            "There is no desktop here to open the window on. Start SS2RS from a desktop session. To host a co-op game on a \
             machine without one, start ss2-server."
                .into(),
        )
    })
}

#[cfg(target_os = "android")]
fn new_event_loop() -> Result<EventLoop<()>, PlatformError> {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let app = crate::android::app().ok_or_else(|| {
        PlatformError::EventLoop("the Android activity was not registered (`set_app`)".into())
    })?;
    EventLoop::builder()
        .with_android_app(app)
        .build()
        .map_err(|e| PlatformError::EventLoop(format!("cannot create it: {e}")))
}

/// What the app hears when the focus changes. The news of a loss comes first and the releases of what was held after
/// it: the app has let go by then, so none of them ends a press that would act (the next weapon goes on release).
fn focus_events(focused: bool, held: &mut HeldInputs, pads: Vec<InputEvent>) -> Vec<PlatformEvent> {
    let mut events = vec![PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(
        focused,
    ))];
    if !focused {
        let releases = held.release_all().into_iter().chain(pads);
        events.extend(releases.map(PlatformEvent::Input));
    }
    events
}

struct Driver<'a> {
    config: &'a WindowConfig,
    app: &'a mut dyn PlatformApp,
    gamepads: Option<GamepadSource>,
    window: Option<PlatformWindow>,
    main_window: Option<WindowId>,
    resizes: ResizeFilter,
    held: HeldInputs,
    focused: bool,
    /// The system said the window lost the focus and has not given it back. Not the same as `!focused`: a pad is read
    /// on a platform that never reports the focus.
    unfocused: bool,
    /// The window is one of an X server, which tells the movements of a held mouse twice.
    on_x11: bool,
    raw_mouse: RawMouse,
    /// The desktop says when the next picture may come (Wayland), and what it has said.
    told_when_to_show: bool,
    shown: Shown,
    /// When a cursor that was refused was last asked for again.
    asked_for_cursor: Instant,
    stall: Stall,
    frame_index: u64,
    last_frame: Option<Instant>,
    failure: Option<PlatformError>,
}

impl Driver<'_> {
    /// Deliver events in order; stop and quit the loop at the first `Exit`.
    fn deliver(&mut self, event_loop: &ActiveEventLoop, events: Vec<LifecycleEvent>) {
        for event in events {
            if self.app.event(PlatformEvent::Lifecycle(event)) == AppControl::Exit {
                event_loop.exit();
                return;
            }
        }
    }

    /// Deliver input from the OS in order, remembering what is held. A release of something the
    /// app never saw pressed (a key pressed in another window, a release that follows our own
    /// focus-loss release) is dropped so the app's view stays consistent. Stops at the first `Exit`.
    fn deliver_input(&mut self, event_loop: &ActiveEventLoop, events: Vec<InputEvent>) {
        let accepted: Vec<InputEvent> = events
            .into_iter()
            .filter(|event| self.held.accept(event))
            .collect();
        self.deliver_input_unfiltered(event_loop, accepted);
    }

    /// Deliver input exactly as given (the releases the platform synthesizes itself).
    fn deliver_input_unfiltered(&mut self, event_loop: &ActiveEventLoop, events: Vec<InputEvent>) {
        for event in events {
            if self.app.event(PlatformEvent::Input(event)) == AppControl::Exit {
                event_loop.exit();
                return;
            }
        }
    }

    fn cursor_is_captured(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(PlatformWindow::is_cursor_captured)
    }

    /// Focus changed. Losing it releases every held key and button first (the OS will not send the
    /// key-ups) and gives the cursor back, then the app hears `FocusChanged`.
    fn focus_changed(&mut self, event_loop: &ActiveEventLoop, focused: bool) {
        self.focused = focused;
        self.unfocused = !focused;
        if focused && let Some(ui) = system_ui::system_ui() {
            // The system shows its bars again after a dialog or the notification shade.
            ui.enter_immersive();
        }
        if !focused
            && let Some(window) = &self.window
            && (window.is_cursor_captured() || window.wanted.load(Ordering::Relaxed))
        {
            let _ = window.set_cursor_captured(false);
        }
        let mut pads = Vec::new();
        if !focused && let Some(source) = &mut self.gamepads {
            source.release_all(&mut pads);
        }
        for event in focus_events(focused, &mut self.held, pads) {
            if self.app.event(event) == AppControl::Exit {
                event_loop.exit();
                return;
            }
        }
    }

    fn keyboard(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent) {
        let mut out = Vec::new();
        // Android's Back key has no physical key: it is named by what it does, and does what Escape does.
        if cfg!(target_os = "android")
            && let Some(back) =
                input::back_button_event(&event.logical_key, event.state, event.repeat)
        {
            self.deliver_input(event_loop, vec![back]);
            return;
        }
        #[cfg(all(target_os = "android", feature = "gamepad"))]
        if let PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Android(code)) =
            event.physical_key
            && android_pads::pad_button(code).is_some()
            && let Some(source) = &mut self.gamepads
        {
            // The library took it from the queue before the pad reader could: it is told from here (T03-145).
            let events =
                source.missed_key(code, event.state == ElementState::Pressed, event.repeat);
            if !events.is_empty() {
                crate::awake::somebody_is_here();
                self.deliver_input(event_loop, events);
            }
            return;
        }
        if let PhysicalKey::Code(code) = event.physical_key
            && let Some(key) = input::key_event(code, event.state, event.repeat)
        {
            out.push(key);
        }
        if event.state == ElementState::Pressed
            && let Some(text) = event.text.as_deref().and_then(input::printable_text)
        {
            out.push(InputEvent::Text(text));
        }
        self.deliver_input(event_loop, out);
    }

    /// What the pads have done since the last time.
    fn poll_pads(&mut self, event_loop: &ActiveEventLoop) {
        let Some(source) = &mut self.gamepads else {
            return;
        };
        let mut events = Vec::new();
        if self.unfocused {
            source.poll_unfocused(&mut events);
        } else {
            source.poll(&mut events);
        }
        if !events.is_empty() {
            if !self.unfocused {
                crate::awake::somebody_is_here();
            }
            self.deliver_input(event_loop, events);
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, failure: PlatformError) {
        self.failure = Some(failure);
        event_loop.exit();
    }

    fn surface_info(&self) -> Option<SurfaceInfo> {
        let w = self.window.as_ref()?;
        let (width, height) = w.size();
        Some(translate::surface_info(
            width,
            height,
            f64::from(w.scale_factor()),
        ))
    }

    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), PlatformError> {
        let (w, h) = self.config.size;
        let (fullscreen, plan) = display::resolve_fullscreen(
            event_loop.available_monitors(),
            event_loop.primary_monitor().as_ref(),
            display::may_switch_modes(&event_loop.owned_display_handle()),
            &self.config.display_request(),
        );
        for note in &plan.notes {
            tracing::warn!("{note}");
        }
        // A window asked for in logical pixels can be bigger than a small or scaled screen (T12-023).
        let (w, h) = match (
            &fullscreen,
            event_loop
                .primary_monitor()
                .or_else(|| event_loop.available_monitors().next()),
        ) {
            (None, Some(monitor)) if !cfg!(target_os = "android") => {
                let screen = monitor.size();
                display::fit_to_monitor(
                    (w, h),
                    translate::sanitize_scale(monitor.scale_factor()),
                    (screen.width, screen.height),
                )
            }
            _ => (w, h),
        };
        let attributes = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_window_icon(self.config.icon.as_ref().and_then(|icon| {
                Icon::from_rgba(icon.rgba.clone(), icon.side, icon.side)
                    .inspect_err(|e| tracing::warn!("window icon not used: {e}"))
                    .ok()
            }))
            .with_inner_size(LogicalSize::new(f64::from(w), f64::from(h)))
            .with_fullscreen(fullscreen);
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| PlatformError::Window(e.to_string()))?;
        self.main_window = Some(window.id());
        let window = PlatformWindow {
            window: Arc::new(window),
            display: event_loop.owned_display_handle(),
            captured: Arc::new(AtomicBool::new(false)),
            wanted: Arc::new(AtomicBool::new(false)),
            shown: Arc::new(AtomicBool::new(true)),
        };
        self.on_x11 = window.is_on_x11();
        self.told_when_to_show = window.is_told_when_to_show();
        self.shown = Shown::default();
        self.window = Some(window);
        Ok(())
    }

    /// T03-118: the next picture was asked for. Sleep until the desktop wants it, and go on without one when it does not.
    fn wait_for_the_word(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut flow = ControlFlow::Poll;
        match self.shown.idle(now, self.last_frame.unwrap_or(now)) {
            Idle::Wait(nap) => flow = ControlFlow::WaitUntil(now + nap),
            Idle::Frame => self.frame(event_loop),
            Idle::Hide => {
                self.seen(event_loop, false);
                self.frame(event_loop);
            }
        }
        event_loop.set_control_flow(flow);
    }

    /// Somebody can see the window, or nobody can: the app is told a hidden window as a minimised one, which has no size.
    fn seen(&mut self, event_loop: &ActiveEventLoop, seen: bool) {
        if !seen {
            self.shown.hide();
            self.told_size(event_loop, 0, 0);
        } else if self.shown.word(Instant::now())
            && let Some((width, height)) = self.window.as_ref().map(PlatformWindow::size)
        {
            self.told_size(event_loop, width, height);
        }
    }

    /// The window has this size now, as far as the app is concerned.
    fn told_size(&mut self, event_loop: &ActiveEventLoop, width: u32, height: u32) {
        if self.resizes.accept(width, height) {
            let events = translate::lifecycle_events(Observed::Resized { width, height });
            self.deliver(event_loop, events);
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let delta = self
            .last_frame
            .map_or(Duration::ZERO, |last| now.duration_since(last));
        self.last_frame = Some(now);
        let info = FrameInfo {
            index: self.frame_index,
            delta,
        };
        self.frame_index += 1;
        if self.app.frame(&info) == AppControl::Exit {
            event_loop.exit();
        }
    }
}

/// T03-159: how long the loop of a phone's app may sleep before it looks again, `None` while it draws. Android gives an app
/// that is not in front no frames, but the loop turned on as fast as a core can: with no window, and with one under
/// another app's page (a folder picker, a question for a permission). What happens to the app ends the sleep at once, and so
/// does a frame that is due; the look now and then is for the activity's end, which nobody tells (T03-097).
fn nap_unseen(window: bool, since_the_last_frame: Option<Duration>) -> Option<Duration> {
    const NAP: Duration = Duration::from_millis(100);
    const NO_FRAMES_AFTER: Duration = Duration::from_millis(250);
    let draws = window && since_the_last_frame.is_none_or(|since| since < NO_FRAMES_AFTER);
    (!draws).then_some(NAP)
}

impl ApplicationHandler for Driver<'_> {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: StartCause) {
        // Android has one queue for all input, and `winit` empties it right after this.
        if cfg!(target_os = "android") && self.window.is_some() {
            self.poll_pads(event_loop);
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Android calls this again after every background trip; desktop calls it once.
        if self.window.is_none()
            && let Err(e) = self.create_window(event_loop)
        {
            self.fail(event_loop, e);
            return;
        }
        if let Some(ui) = system_ui::system_ui() {
            ui.enter_immersive();
        }
        self.stall.forget();
        self.deliver(event_loop, vec![LifecycleEvent::Resumed]);
        let Some(window) = self.window.clone() else {
            return;
        };
        if let Err(message) = self.app.window_ready(&window) {
            self.fail(event_loop, PlatformError::App(message));
            return;
        }
        if let Some(info) = self.surface_info() {
            self.resizes.reset(info.width, info.height);
            self.deliver(event_loop, vec![LifecycleEvent::SurfaceReady(info)]);
        }
        // T03-168: a word that the focus is back, said before there was a window to say it of, went to nobody.
        if cfg!(target_os = "android") && self.unfocused && window.window().has_focus() {
            self.focus_changed(event_loop, true);
        }
        window.window().request_redraw();
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        // The contract promises SurfaceLost before Suspended, and that the app has let go of the
        // window by the time the OS takes it away.
        self.deliver(
            event_loop,
            vec![LifecycleEvent::SurfaceLost, LifecycleEvent::Suspended],
        );
        self.app.window_lost();
        self.window = None;
        self.main_window = None;
    }

    /// T03-138: Android says beforehand that the phone is running short of memory (`onLowMemory`); the app is told, and
    /// gives back what it can do without.
    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.deliver(event_loop, vec![LifecycleEvent::LowMemory]);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.main_window != Some(id) {
            return;
        }
        let observed = match event {
            // macOS says it in so many words. Nothing waits for the screen there while the window is hidden, and the frames ran
            // as fast as a core can (2,300 a second). An X server says it too, but of a window that is only covered.
            WindowEvent::Occluded(hidden) if cfg!(target_os = "macos") => {
                self.seen(event_loop, !hidden);
                return;
            }
            // A hidden window is told its size when it is seen again.
            WindowEvent::Resized(_) if self.shown.is_hidden() => return,
            WindowEvent::Resized(size) => {
                if !self.resizes.accept(size.width, size.height) {
                    return;
                }
                Observed::Resized {
                    width: size.width,
                    height: size.height,
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                Observed::ScaleFactor(scale_factor)
            }
            WindowEvent::Focused(focused) => {
                self.focus_changed(event_loop, focused);
                return;
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // `winit` replays held keys as "synthetic" presses when the window gains focus
                // and releases when it loses it. We track held keys ourselves, so these would
                // only duplicate (or invent) events.
                if !is_synthetic {
                    self.keyboard(event_loop, &event);
                }
                return;
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                if let Some(text) = input::printable_text(&text) {
                    self.deliver_input(event_loop, vec![InputEvent::Text(text)]);
                }
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                // While captured the position is meaningless; the app uses raw motion.
                if !self.cursor_is_captured() {
                    let event = InputEvent::CursorMoved {
                        x: position.x as f32,
                        y: position.y as f32,
                    };
                    self.deliver_input(event_loop, vec![event]);
                }
                return;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let event = input::mouse_button_event(button, state);
                self.deliver_input(event_loop, vec![event]);
                return;
            }
            WindowEvent::Touch(touch) => {
                // T03-004: a finger, in window pixels with its own id. The window loop does not interpret it.
                let event =
                    input::touch_event(touch.id, touch.phase, touch.location.x, touch.location.y);
                self.deliver_input(event_loop, vec![event]);
                return;
            }
            WindowEvent::DroppedFile(path) => {
                // T10-037: a file or folder dropped on the window (the first-run wizard takes the game's folder this way).
                self.deliver_input(event_loop, vec![InputEvent::FileDropped(path)]);
                return;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self
                    .window
                    .as_ref()
                    .map_or(1.0, |w| f64::from(w.scale_factor()));
                self.deliver_input(event_loop, vec![input::scroll_event(delta, scale)]);
                return;
            }
            WindowEvent::CloseRequested => Observed::CloseRequested,
            WindowEvent::Destroyed => Observed::Destroyed,
            WindowEvent::RedrawRequested => {
                if self.told_when_to_show {
                    self.app.show_picture();
                    self.seen(event_loop, true);
                }
                // Only a phone stops an app that has its window and the focus; a PC's loop stands while its window is dragged.
                // The frames tell: a stopped app's loop turns on, and is asked for no picture.
                let stalled = self.stall.noticed(Moment::now());
                if cfg!(target_os = "android") && stalled && self.focused {
                    tracing::info!("the system stopped the app for a while: the focus was away");
                    self.focus_changed(event_loop, false);
                    self.focus_changed(event_loop, true);
                }
                self.frame(event_loop);
                self.stall.done(Moment::now());
                return;
            }
            _ => return,
        };
        self.deliver(event_loop, translate::lifecycle_events(observed));
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        // Raw, unaccelerated relative motion, the thing mouse-look wants. Only while the window
        // has focus: other applications' mouse movement must not turn the camera.
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.focused
        {
            let twice = self.on_x11 && self.cursor_is_captured();
            if !self.raw_mouse.counts((dx, dy), twice) {
                return;
            }
            let motion = InputEvent::MouseMotion {
                dx: dx as f32,
                dy: dy as f32,
            };
            self.deliver_input(event_loop, vec![motion]);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if cfg!(not(target_os = "android")) {
            self.poll_pads(event_loop);
        }
        if let Some(window) = &self.window {
            if window.cursor_is_due() && self.asked_for_cursor.elapsed() > CURSOR_RETRY {
                self.asked_for_cursor = Instant::now();
                if let Err(e) = window.take_cursor() {
                    tracing::debug!("{e}");
                }
            }
            if !self.shown.is_asked() {
                window.window().request_redraw();
            }
            if self.told_when_to_show {
                self.wait_for_the_word(event_loop);
            }
        } else if system_ui::system_ui().is_some_and(|ui| ui.is_gone()) {
            // T03-097: `winit` does not pass on that Android destroys the activity, and the system waits for this loop to
            // end: with it running on, the process stays with its main thread stuck, and the app opened again hangs in it.
            event_loop.exit();
        }
        if cfg!(target_os = "android") {
            let now = Instant::now();
            let since = self.last_frame.map(|last| now.duration_since(last));
            event_loop.set_control_flow(match nap_unseen(self.window.is_some(), since) {
                Some(nap) => ControlFlow::WaitUntil(now + nap),
                None => ControlFlow::Poll,
            });
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.app.exiting();
        if self.window.is_some() {
            self.app.window_lost();
        }
        self.window = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T03-114: the words are those of `winit` 0.30 and `xkbcommon-dl` 0.4 on a machine that lacks these things.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn a_linux_machine_that_lacks_something_says_what() {
        let said = |text| what_is_missing(text).map(|e| e.to_string());
        let x11 = said("Library libxkbcommon-x11.so could not be loaded.").unwrap();
        assert!(x11.contains("apt install libxkbcommon-x11-0\n"), "{x11}");
        assert!(x11.contains("dnf install libxkbcommon-x11\n"), "{x11}");
        let both = said("Library libxkbcommon.so could not be loaded.").unwrap();
        assert!(both.contains("apt install libxkbcommon0\n"), "{both}");
        let server = said(
            "os error at mod.rs:765: neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set.",
        );
        assert!(server.unwrap().contains("ss2-server"));
        assert_eq!(said("anything else"), None);
    }

    /// T03-159.
    #[test]
    fn a_phones_loop_sleeps_while_the_app_gets_no_frames() {
        let ms = Duration::from_millis;
        assert_eq!(nap_unseen(true, Some(ms(16))), None, "it plays");
        assert_eq!(nap_unseen(true, None), None, "the first frame is due");
        assert!(nap_unseen(true, Some(ms(300))).is_some(), "paused");
        for since in [None, Some(ms(0)), Some(ms(9_000))] {
            let nap = nap_unseen(false, since).expect("no window");
            assert!(nap >= ms(50) && nap <= ms(250), "{nap:?}");
        }
    }

    #[test]
    fn a_loop_that_stood_still_is_noticed_once() {
        let (mut stall, start) = (Stall::default(), Moment::now());
        let at = |ms: u64| Moment {
            steady: start.steady + Duration::from_millis(ms),
            wall: start.wall + Duration::from_millis(ms),
        };
        assert!(!stall.noticed(at(0)), "the first turn");
        assert!(!stall.noticed(at(16)));
        assert!(!stall.noticed(at(1500)), "a long frame is none");
        assert!(stall.noticed(at(6500)), "five seconds of a dark screen");
        assert!(!stall.noticed(at(6516)), "and it goes on");
        // T03-140: a frame that takes three seconds itself is no stop; the wait after it counts.
        stall.done(at(9516));
        assert!(!stall.noticed(at(9530)), "a long frame");
        stall.done(at(9540));
        assert!(stall.noticed(at(12_000)), "a wait after a frame");
        // A phone that slept: its steady clock stood still, the wall clock did not.
        stall.done(at(12_010));
        let slept = Moment {
            steady: at(12_030).steady,
            wall: at(17_030).wall,
        };
        assert!(stall.noticed(slept), "a sleeping phone");
        // A wall clock that was set back is no stop.
        let set_back = Moment {
            steady: at(12_050).steady,
            wall: start.wall,
        };
        assert!(!stall.noticed(set_back));
        // Without a window the loop may stand.
        stall.forget();
        assert!(!stall.noticed(at(60_000)));
    }

    #[test]
    fn a_lost_focus_is_told_before_the_releases_of_what_was_held() {
        use ss2_platform_api::KeyCode;
        let key = |pressed| InputEvent::Key {
            key: KeyCode::Q,
            pressed,
            repeat: false,
        };
        let mut held = HeldInputs::default();
        held.observe(&key(true));
        let events = focus_events(false, &mut held, Vec::new());
        assert_eq!(
            events,
            [
                PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(false)),
                PlatformEvent::Input(key(false)),
            ]
        );
        assert!(held.is_empty());
    }

    #[test]
    fn the_default_display_request_is_a_normal_window() {
        assert_eq!(
            WindowConfig::default().display_request().mode,
            WindowMode::Windowed
        );
    }

    #[test]
    fn the_fullscreen_flag_means_borderless_unless_another_mode_was_asked_for() {
        let flag = WindowConfig {
            fullscreen: true,
            ..WindowConfig::default()
        };
        assert_eq!(flag.display_request().mode, WindowMode::Borderless);

        let exclusive = WindowConfig {
            fullscreen: true,
            display: DisplayRequest {
                mode: WindowMode::Exclusive,
                resolution: Some((1920, 1080)),
                ..DisplayRequest::default()
            },
            ..WindowConfig::default()
        };
        let request = exclusive.display_request();
        assert_eq!(request.mode, WindowMode::Exclusive, "an explicit mode wins");
        assert_eq!(request.resolution, Some((1920, 1080)));

        let borderless = WindowConfig {
            display: DisplayRequest {
                mode: WindowMode::Borderless,
                ..DisplayRequest::default()
            },
            ..WindowConfig::default()
        };
        assert_eq!(borderless.display_request().mode, WindowMode::Borderless);
    }

    #[test]
    fn default_config_is_valid() {
        assert!(WindowConfig::default().validate().is_ok());
    }

    #[test]
    fn bad_configs_are_rejected_before_touching_the_os() {
        let bad = |edit: &dyn Fn(&mut WindowConfig)| {
            let mut c = WindowConfig::default();
            edit(&mut c);
            let err = c.validate().unwrap_err();
            assert!(matches!(err, PlatformError::InvalidConfig(_)), "{err}");
        };
        bad(&|c| c.title = "  ".into());
        bad(&|c| c.size = (0, 720));
        bad(&|c| c.size = (1280, 0));
        bad(&|c| c.size = (MAX_DIMENSION + 1, 720));
    }

    #[test]
    fn run_rejects_an_invalid_config_without_creating_an_event_loop() {
        struct Never;
        impl AppHandler for Never {
            fn event(&mut self, _: PlatformEvent) -> AppControl {
                unreachable!("no event must be delivered for an invalid config")
            }
            fn frame(&mut self, _: &FrameInfo) -> AppControl {
                unreachable!()
            }
        }
        impl PlatformApp for Never {
            fn window_ready(&mut self, _: &PlatformWindow) -> Result<(), String> {
                unreachable!()
            }
        }
        let config = WindowConfig {
            size: (0, 0),
            ..WindowConfig::default()
        };
        let err = run(&config, &mut Never).unwrap_err();
        assert!(
            err.to_string().contains("invalid window configuration"),
            "{err}"
        );
    }

    #[test]
    fn platform_app_is_object_safe_and_defaults_window_lost() {
        struct Quiet;
        impl AppHandler for Quiet {
            fn event(&mut self, _: PlatformEvent) -> AppControl {
                AppControl::Continue
            }
            fn frame(&mut self, _: &FrameInfo) -> AppControl {
                AppControl::Continue
            }
        }
        impl PlatformApp for Quiet {
            fn window_ready(&mut self, _: &PlatformWindow) -> Result<(), String> {
                Ok(())
            }
        }
        let mut app = Quiet;
        let dynamic: &mut dyn PlatformApp = &mut app;
        dynamic.window_lost(); // the default is a no-op
    }

    #[test]
    fn errors_name_what_went_wrong() {
        assert!(
            PlatformError::Window("no display".into())
                .to_string()
                .contains("no display")
        );
        assert!(PlatformError::App("gpu".into()).to_string().contains("gpu"));
        assert!(
            PlatformError::EventLoop("x".into())
                .to_string()
                .contains("event loop")
        );
    }
}
