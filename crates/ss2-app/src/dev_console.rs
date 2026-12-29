//! The developer console and the frame-rate overlay in the running app (T10-007b).
//!
//! The back quote key opens the drop-down console of `ss2_ui::devconsole` over whatever is on screen (a menu, a level,
//! the loading screen); while it is open it takes every key and every typed character, so nothing reaches the game
//! behind it. Console variables: `r_show_fps` (a corner overlay with the frame rate and frame times), `r_gpu_times` (the
//! GPU time of each pass, T04-019b) and `net_graph`
//! (the network figures of a co-op run; in the single-player game the overlay says there is no session). Commands:
//! `map <level>` starts a level by its id, `quit` leaves the program; the console's own `help`, `cvarlist`, `set`
//! and `toggle` work as in any console. The sound variables and commands are in `dev_console_audio.rs` (T06-025).
//! T10-134: the cheat commands of `ss2_game::cheats` (applied by `app_cheats.rs`, single player only) and `r_debug`.
//!
//! The model is [`DevConsole`]; `App` feeds it the platform's input events and each frame's time, and draws
//! [`DevConsole::overlay`] over the frame that is rendered (`over`).

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ss2_core::Error;
use ss2_core::console::{CVarSpec, CVarValue, Console};
use ss2_game::cheats::Cheats;
use ss2_platform_api::{InputEvent, KeyCode};
use ss2_render::UiFrame;
use ss2_render_api::{DebugCategory, DebugConsole, DebugDraw};
use ss2_ui::DrawList;
use ss2_ui::devconsole::{
    ConsoleKey, ConsoleView, Corner, FrameStats, LineKind, draw_overlay, stats_lines,
};

#[path = "dev_console_audio.rs"]
mod audio;

pub(crate) use audio::{AudioVars, ConsoleAudio};

/// The lines of scrollback the console remembers.
const SCROLLBACK: usize = 200;
/// The frames the overlay's numbers are taken over (a second or two of play).
const STATS_WINDOW: usize = 120;

/// What the console asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConsoleRequest {
    /// Start the level with this id.
    Map(String),
    /// Leave the program.
    Quit,
    /// T08-062: list the seats of the co-op game.
    Players,
    /// T10-018b: throw the player in this seat out of the game this machine hosts.
    Kick(u8),
    /// T06-025: play the sound at this path of the game data.
    Play(String),
    /// T06-025: say what the sound system is doing.
    SoundInfo,
    /// T11-005: say which entity is looked at.
    Inspect,
}

/// The console, its view and the frame-time window of the overlay.
pub(crate) struct DevConsole {
    console: Console,
    view: ConsoleView,
    stats: FrameStats,
    /// T08-044: the lines of the `net_graph` overlay, set by the app while a co-op run goes on.
    net_lines: Vec<String>,
    /// T04-019b: the lines of the `r_gpu_times` overlay, set by the app each frame while it is on.
    gpu_lines: Vec<String>,
    /// T06-025: the sound variables' and `play`'s state.
    audio: ConsoleAudio,
    requests: Rc<RefCell<Vec<ConsoleRequest>>>,
    /// T10-134: the cheat commands and `r_debug`.
    cheats: Cheats,
    debug: DebugConsole,
    /// T11-005: the names over the entities, placed by the app each frame.
    labels: DrawList,
    /// The key that opened the console also sends its text right after it: drop that text.
    swallow_text: bool,
}

impl DevConsole {
    /// A closed console with the app's variables and commands.
    pub(crate) fn new() -> Self {
        let mut console = Console::new();
        let requests = Rc::new(RefCell::new(Vec::new()));
        // Every name is new on a fresh console, so none of these can fail.
        let registered = Self::register(&mut console, &requests);
        debug_assert!(registered.is_ok(), "{registered:?}");
        let cheats = Cheats::register(&mut console);
        let debug = DebugConsole::register(&mut console);
        debug_assert!(cheats.is_ok() && debug.is_ok());
        let (cheats, debug) = (cheats.unwrap_or_default(), debug.unwrap_or_default());
        // The boxes for what has no model are part of the picture, so that overlay starts on.
        debug.set(DebugCategory::Gameplay, true);
        let mut view = ConsoleView::new(SCROLLBACK);
        view.print(
            "Developer console. help lists the commands, cvarlist the variables.".to_owned(),
            LineKind::Output,
        );
        Self {
            console,
            view,
            stats: FrameStats::new(STATS_WINDOW),
            net_lines: Vec::new(),
            gpu_lines: Vec::new(),
            audio: ConsoleAudio::default(),
            requests,
            cheats,
            debug,
            labels: DrawList::default(),
            swallow_text: false,
        }
    }

    fn register(
        console: &mut Console,
        requests: &Rc<RefCell<Vec<ConsoleRequest>>>,
    ) -> ss2_core::Result<()> {
        console.register_cvar(CVarSpec::new(
            "r_show_fps",
            CVarValue::Bool(false),
            "show the frame rate and frame times in a corner of the screen",
        ))?;
        console.register_cvar(CVarSpec::new(
            "r_gpu_times",
            CVarValue::Bool(false),
            "show the GPU time of each render pass (needs a graphics card with timestamp queries)",
        ))?;
        console.register_cvar(CVarSpec::new(
            "r_draw_world",
            CVarValue::Bool(true),
            "draw the level's static geometry (0 leaves it out; needs sv_cheats 1)",
        ))?;
        console.register_cvar(CVarSpec::new(
            "net_graph",
            CVarValue::Bool(false),
            "show the network figures (needs a network session)",
        ))?;
        let queue = Rc::clone(requests);
        console.register_command(
            "map",
            "map <level id>: start a level (the ids are those of the level list)",
            move |_, args| match args {
                [id] => {
                    queue.borrow_mut().push(ConsoleRequest::Map(id.clone()));
                    Ok(format!("loading {id}"))
                }
                _ => Err(Error::invalid("console command", "usage: map <level id>")),
            },
        )?;
        let queue = Rc::clone(requests);
        console.register_command("quit", "leave the program", move |_, _| {
            queue.borrow_mut().push(ConsoleRequest::Quit);
            Ok("bye".to_owned())
        })?;
        let queue = Rc::clone(requests);
        console.register_command(
            "players",
            "list the players of a co-op game: slot, name, ping, kills, alive",
            move |_, _| {
                queue.borrow_mut().push(ConsoleRequest::Players);
                Ok("players:".to_owned())
            },
        )?;
        let queue = Rc::clone(requests);
        console.register_command(
            "kick",
            "kick <slot>: throw a player out of the game you host (`players` lists the slots)",
            move |_, args| match args {
                [slot] if slot.parse::<u8>().is_ok_and(|s| s > 0) => {
                    let slot = slot.parse().unwrap_or(u8::MAX);
                    queue.borrow_mut().push(ConsoleRequest::Kick(slot));
                    Ok(String::new())
                }
                _ => Err(Error::invalid(
                    "console command",
                    "usage: kick <slot>, a number from the list of `players`; the host is 0 and stays",
                )),
            },
        )?;
        let queue = Rc::clone(requests);
        console.register_command(
            "inspect",
            "say which entity you look at: class, name, place (needs sv_cheats 1)",
            move |_, _| {
                queue.borrow_mut().push(ConsoleRequest::Inspect);
                Ok(String::new())
            },
        )?;
        audio::register(console, requests)
    }

    /// Whether the console is showing (it then takes the keyboard).
    pub(crate) fn is_open(&self) -> bool {
        self.view.is_open()
    }

    /// T10-134: the cheat commands' switches and requests.
    pub(crate) fn cheats(&self) -> &Cheats {
        &self.cheats
    }

    /// Whether `sv_cheats` is on.
    pub(crate) fn cheats_on(&self) -> bool {
        self.flag("sv_cheats")
    }

    /// Whether the level's static geometry is to be drawn: not only while `r_draw_world` is off with `sv_cheats` on.
    pub(crate) fn world_drawn(&self) -> bool {
        self.flag("r_draw_world") || !self.cheats_on()
    }

    /// The names to write over the world this frame (T11-005); empty for none.
    pub(crate) fn set_labels(&mut self, labels: DrawList) {
        self.labels = labels;
    }

    /// Switch `debug`'s overlays as `r_debug` left them.
    pub(crate) fn apply_debug(&self, debug: &mut DebugDraw) {
        self.debug.apply(debug);
    }

    /// Run `line` as if it had been typed; what it says goes to the scrollback.
    pub(crate) fn run(&mut self, line: &str) {
        match self.console.execute(line) {
            Ok(text) => self.view.print(text, LineKind::Output),
            Err(e) => self.view.print(e.to_string(), LineKind::Error),
        }
    }

    /// Put a line in the scrollback (the app's answer to a request).
    pub(crate) fn print(&mut self, text: String, kind: LineKind) {
        self.view.print(text, kind);
    }

    /// What the console asked for since the last call.
    pub(crate) fn take_requests(&mut self) -> Vec<ConsoleRequest> {
        std::mem::take(&mut *self.requests.borrow_mut())
    }

    /// The time the last frame took.
    pub(crate) fn record_frame(&mut self, delta: Duration) {
        self.stats
            .record_micros(u64::try_from(delta.as_micros()).unwrap_or(u64::MAX));
    }

    /// Whether the `r_gpu_times` overlay is on (the app then times the passes and builds its lines each frame).
    pub(crate) fn gpu_times_on(&self) -> bool {
        self.flag("r_gpu_times")
    }

    /// The lines of the `r_gpu_times` overlay.
    pub(crate) fn set_gpu_lines(&mut self, lines: Vec<String>) {
        self.gpu_lines = lines;
    }

    /// Whether the `net_graph` overlay is on (the app then builds its lines each frame).
    pub(crate) fn net_graph_on(&self) -> bool {
        self.flag("net_graph")
    }

    /// Switch the `net_graph` overlay (the options screen's Net graph row).
    pub(crate) fn set_net_graph(&mut self, on: bool) {
        let _ = self
            .console
            .cvars_mut()
            .set("net_graph", if on { "true" } else { "false" });
    }

    /// The figures of the `net_graph` overlay; empty when there is no network session.
    pub(crate) fn set_net_lines(&mut self, lines: Vec<String>) {
        self.net_lines = lines;
    }

    fn flag(&self, name: &str) -> bool {
        self.console.get_bool(name).unwrap_or(false)
    }

    /// Take `event` if the console wants it. `text_field` is whether a text field of a menu is open: the back quote
    /// then types a back quote and does not open the console. Returns `Some(opened)` when the event was taken, `opened`
    /// being whether this event opened the console (the app lets go of the keys the game holds); `None` leaves the
    /// event to the app.
    pub(crate) fn event(&mut self, event: &InputEvent, text_field: bool) -> Option<bool> {
        // T10-169: on a layout where the key is a dead key (German `^`, French `^` and `\u{a8}`) it makes no text, so the text that is to be left out
        // never comes: any key after it ends the wait, or the first letter typed in the console would be lost.
        if matches!(event, InputEvent::Key { .. })
            && !matches!(
                event,
                InputEvent::Key {
                    key: KeyCode::Backquote,
                    pressed: true,
                    ..
                }
            )
        {
            self.swallow_text = false;
        }
        match event {
            InputEvent::Key {
                key: KeyCode::Backquote,
                pressed: true,
                repeat,
            } if !text_field || self.is_open() => {
                if !*repeat {
                    self.view.toggle();
                    self.swallow_text = true;
                }
                Some(self.is_open())
            }
            InputEvent::Text(text) => {
                let swallowed = std::mem::take(&mut self.swallow_text);
                if swallowed {
                    Some(false)
                } else if self.is_open() {
                    self.view.handle_text(text);
                    Some(false)
                } else {
                    None
                }
            }
            // F12 takes its screenshot with the console in it.
            InputEvent::Key {
                key: KeyCode::F12, ..
            } => None,
            _ if !self.is_open() => None,
            InputEvent::Key {
                key, pressed: true, ..
            } => {
                if let Some(key) = console_key(*key) {
                    self.view.handle_key(key, &mut self.console);
                }
                Some(false)
            }
            // The rest of the keyboard and the mouse and pad buttons belong to the console while it shows; the
            // sticks and touches go on to the app.
            InputEvent::Key { .. }
            | InputEvent::MouseMotion { .. }
            | InputEvent::CursorMoved { .. }
            | InputEvent::MouseButton { .. }
            | InputEvent::Scroll { .. }
            | InputEvent::GamepadButton { .. } => Some(false),
            _ => None,
        }
    }

    /// What the console and the overlays draw this frame (canvas units); `None` when there is nothing to draw.
    pub(crate) fn overlay(&self) -> Option<DrawList> {
        let mut list = DrawList::default();
        append(&mut list, self.labels.clone());
        if self.flag("r_show_fps") {
            append(
                &mut list,
                draw_overlay(&stats_lines(&self.stats), Corner::TopRight),
            );
        }
        if self.flag("r_gpu_times") {
            append(&mut list, draw_overlay(&self.gpu_lines, Corner::TopLeft));
        }
        if self.sound_info_on() {
            append(
                &mut list,
                draw_overlay(&self.audio.info, Corner::BottomLeft),
            );
        }
        if self.flag("net_graph") {
            let lines = if self.net_lines.is_empty() {
                vec!["net_graph".to_owned(), "no network session".to_owned()]
            } else {
                self.net_lines.clone()
            };
            append(&mut list, draw_overlay(&lines, Corner::BottomRight));
        }
        append(&mut list, self.view.draw());
        let empty = list.quads.is_empty() && list.texts.is_empty() && list.titles.is_empty();
        (!empty).then_some(list)
    }
}

/// The console open with `help` run and the frame-rate overlay on, over a steady 60 frames a second: what the screenshot
/// diagnostic `SS2_SHOT_CONSOLE` draws.
pub(crate) fn sample_overlay() -> DrawList {
    let mut dev = DevConsole::new();
    for _ in 0..STATS_WINDOW {
        dev.record_frame(Duration::from_micros(16_667));
    }
    let key = |key| InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    };
    let line = |dev: &mut DevConsole, text: &str| {
        dev.event(&InputEvent::Text(text.into()), false);
        dev.event(&key(KeyCode::Enter), false);
    };
    dev.event(&key(KeyCode::Backquote), false);
    dev.event(&InputEvent::Text("`".into()), false);
    line(&mut dev, "r_show_fps 1");
    line(&mut dev, "help");
    dev.event(&InputEvent::Text("cvarl".into()), false);
    dev.overlay().unwrap_or_default()
}

fn append(into: &mut DrawList, from: DrawList) {
    into.quads.extend(from.quads);
    into.texts.extend(from.texts);
    into.titles.extend(from.titles);
}

/// What a frame is made of, decided once for the window and for an F12 screenshot.
pub(crate) enum Picture<'a> {
    /// The world with this frame over it (the HUD, the console).
    WorldFrame(Cow<'a, UiFrame>),
    /// The world alone.
    World,
    /// A screen's own frame (a menu, a movie, the loading screen).
    Frame(Cow<'a, UiFrame>),
    /// The plain draw list, drawn as it is (nothing lies over it).
    Plain,
}

/// `world`: a level is drawn under `hud`; else `screen` is the frame of what shows, if it has one, else `plain` is.
///
/// A plain list draws all its quads and then all its text, so what lies over it (the console, the touch keyboard) must not be
/// pushed into it: the screen's own words would be drawn over the keys. With an overlay the list is made a frame (quads, then
/// text, as it was) and the overlay follows it, quads and text, on top (T03-146).
pub(crate) fn picture<'a>(
    world: bool,
    hud: &'a UiFrame,
    screen: Option<&'a UiFrame>,
    plain: &DrawList,
    overlay: Option<&DrawList>,
) -> Picture<'a> {
    match screen {
        _ if world && (!hud.is_empty() || overlay.is_some()) => {
            Picture::WorldFrame(with_overlay(hud, overlay))
        }
        _ if world => Picture::World,
        Some(screen) => Picture::Frame(with_overlay(screen, overlay)),
        None => match overlay {
            Some(overlay) => Picture::Frame(Cow::Owned(over(&frame_of(plain), overlay))),
            None => Picture::Plain,
        },
    }
}

/// What a plain draw list draws, as a frame: its quads, then its text.
pub(crate) fn frame_of(list: &DrawList) -> UiFrame {
    let mut frame = UiFrame::new();
    frame.push_draw_list(list);
    frame
}

/// `frame`, with `overlay` drawn over it when there is one (borrowed when there is not).
pub(crate) fn with_overlay<'a>(frame: &'a UiFrame, overlay: Option<&DrawList>) -> Cow<'a, UiFrame> {
    match overlay {
        Some(overlay) => Cow::Owned(over(frame, overlay)),
        None => Cow::Borrowed(frame),
    }
}

/// `frame` with `overlay` drawn over it.
pub(crate) fn over(frame: &UiFrame, overlay: &DrawList) -> UiFrame {
    let mut combined = frame.clone();
    combined.push_draw_list(overlay);
    combined
}

fn console_key(key: KeyCode) -> Option<ConsoleKey> {
    Some(match key {
        KeyCode::Backspace => ConsoleKey::Backspace,
        KeyCode::Delete => ConsoleKey::Delete,
        KeyCode::ArrowLeft => ConsoleKey::Left,
        KeyCode::ArrowRight => ConsoleKey::Right,
        KeyCode::ArrowUp => ConsoleKey::Up,
        KeyCode::ArrowDown => ConsoleKey::Down,
        KeyCode::Home => ConsoleKey::Home,
        KeyCode::End => ConsoleKey::End,
        KeyCode::Tab => ConsoleKey::Tab,
        KeyCode::Enter | KeyCode::NumpadEnter => ConsoleKey::Enter,
        KeyCode::PageUp => ConsoleKey::PageUp,
        KeyCode::PageDown => ConsoleKey::PageDown,
        KeyCode::Escape => ConsoleKey::Escape,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "dev_console_tests.rs"]
mod tests;
