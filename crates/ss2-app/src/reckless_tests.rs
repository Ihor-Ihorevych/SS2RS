//! The reckless player (roadmap T12-028): a seeded player who does what people do in the first hour of a game and
//! no script ever does. He runs off every edge, switches weapons in the middle of a shot, saves and loads in a
//! cutscene, in the air and dead, opens the menus while a level loads, turns every row of the options, leaves to
//! the main menu and starts another level, loses the window's focus, and lets time pass unevenly (a frame of 0 s,
//! 0.25 s, 2 s, thirty of 1/240 s). Everything goes through the keys, the mouse, the pad and the fingers a person
//! has, except where he is put somewhere (told below). It looks for what none of the other tools can: a panic,
//! a number that is not finite, a camera that is not there, a player under the level for good, a state no input
//! leaves, a save that does not load or gives another game, and lists that only grow.
//! How to start it and what its lines mean: `docs/SCENARIOS.md`. Needs the game data and does nothing without
//! `SS2_RECKLESS_LEVEL`.
//!
//! What the player is given or put at that is no input of a person: every weapon and ammunition to the cap every
//! ten seconds (a player finds them), and a place: now and then next to a thing of the level or in the air over a
//! random spot (the way to the edges and corners a walk takes minutes to find). He may die. The other levels he
//! starts are started by the app's own function for it (the menu's route is a list of clicks; the clicks are made
//! as well). A quick save with its load in a second app is the tool's own check (`SAVE`), the same as the sweep's.

use super::sweep::{Seen, Stream, check, hold};
use super::*;
use ss2_platform_api::{
    AppControl, GamepadAxis, GamepadButton, GamepadId, LifecycleEvent, PlatformEvent, TouchPhase,
};
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// What the last panic said and where, and the frame the run was at: a panic ends the run, these tell of it.
static LAST_PANIC: Mutex<String> = Mutex::new(String::new());
static FRAME: AtomicU64 = AtomicU64::new(0);
static WHERE: Mutex<String> = Mutex::new(String::new());
/// Whether a run is going (the watch over a hang looks only then).
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A frame that takes this long in real time is a find, and a run that gives no frame for the second is a hang.
const SLOW_FRAME: Duration = Duration::from_secs(5);
const HANG: Duration = Duration::from_secs(300);

const PAD: GamepadId = GamepadId(0);
/// A state that lasts this long (seconds of game time) with a person pressing everything is a dead end.
const DEAD_END: f32 = 60.0;
/// A seat is left, or called odd, after this long.
const SEAT: f32 = 240.0;
/// How far under the level's box an alive player may be, metres, and for how long.
const UNDER_BY: f32 = 30.0;
const UNDER_FOR: f32 = 10.0;
/// What the loading of a level may take, seconds of real time.
const LOAD_LIMIT: u64 = 180;
/// The keys of the menus.
const MENU_KEYS: [KeyCode; 11] = [
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowDown,
    KeyCode::ArrowRight,
    KeyCode::Enter,
    KeyCode::Enter,
    KeyCode::Escape,
    KeyCode::Backspace,
    KeyCode::Space,
];
const PAD_BUTTONS: [GamepadButton; 9] = [
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
    GamepadButton::South,
    GamepadButton::South,
    GamepadButton::East,
    GamepadButton::Start,
    GamepadButton::Select,
];
const MOVES: [&str; 7] = [
    crate::controls::MOVE_FORWARD,
    crate::controls::MOVE_BACKWARD,
    crate::controls::MOVE_LEFT,
    crate::controls::MOVE_RIGHT,
    crate::controls::JUMP,
    crate::controls::CROUCH,
    crate::controls::SPRINT,
];
const TAPS: [(&str, u64); 9] = [
    (crate::controls::USE, 50),
    (crate::controls::GRENADE, 110),
    ("next_weapon", 70),
    ("previous_weapon", 90),
    ("toggle_last_weapon", 150),
    (crate::controls::TOGGLE_DUAL, 250),
    (crate::controls::CHOOSE_LEFT, 300),
    (crate::controls::THIRD_PERSON, 700),
    (crate::controls::DISPLAY_NETRICSA, 500),
];

/// Where the player is, as far as what he can do goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Where {
    /// A level is loading.
    Loading,
    /// The statistics at the end of a level.
    End,
    /// In a level.
    Level,
    /// In a menu (pause, game over) over a level.
    Over,
    /// No level: the main menu, the picker.
    Nothing,
}

/// A thing the run found, once per kind.
pub(super) struct Find {
    pub(super) kind: &'static str,
    pub(super) text: String,
    pub(super) frame: u64,
    pub(super) at: f32,
}

/// What a co-op game puts beside a run (T12-028): guests who play as recklessly as the host. It gets the host's driver
/// at the moments it needs it.
pub(super) trait Beside {
    /// Before the host's frame, which lets `delta` pass: the guests' clock goes on by it.
    fn before(&mut self, d: &mut Driver, delta: Duration);
    /// After the host's frame: the guests' frames.
    fn after(&mut self, d: &mut Driver, delta: Duration);
    /// What the guests do now and then, asked once in every frame played in a level.
    fn chance(&mut self, d: &mut Driver, rng: &mut Stream);
    /// A level has been loaded (the first one too): the guests of the one before are gone, new ones come.
    fn level(&mut self, d: &mut Driver);
    /// What the guests found, told at the end.
    fn lines(&mut self) -> Vec<String>;
}

pub(super) struct Reckless<'a> {
    pub(super) d: Driver,
    pub(super) beside: Option<Box<dyn Beside>>,
    level: String,
    all: &'a [String],
    seed: u64,
    rng: Stream,
    /// The frames run, and the seconds of game time they let pass.
    index: u64,
    pub(super) now: f32,
    /// Frames of 1/240 s still to come.
    burst: u32,
    /// What is held down and the way he turns.
    held: [bool; 7],
    fire: bool,
    alt: bool,
    turn: (f32, f32),
    /// Keys to let go of at the next frame.
    release: Vec<&'static str>,
    pub(super) seen: Seen,
    printed: BTreeSet<String>,
    pub(super) finds: Vec<Find>,
    kinds: BTreeSet<&'static str>,
    /// Since when (game time) a state lasts.
    dead_since: Option<f32>,
    over_since: Option<f32>,
    camera_since: Option<f32>,
    seat_since: Option<f32>,
    under_since: Option<f32>,
    nothing_frames: u64,
    over_frames: u64,
    /// Lists of the level, sampled every 5 s of game time since it began.
    samples: Vec<Vec<(&'static str, usize)>>,
    next_sample: f32,
    next_weapons: f32,
    loads: u64,
    /// The first quick save of the run, for a load of a save of another level or an older one.
    first_save: Option<Vec<u8>>,
    saves_left: u32,
    quits: u32,
    folder: tempfile::TempDir,
    until: Option<u64>,
    log: bool,
    /// How many frames were run in each state (for the line at the end).
    kinds_of_frames: [u64; 5],
    macros: u64,
    /// When he was last put somewhere (game time).
    last_put: f32,
    /// Frames still to go in a menu without the keys that get out of it (the dive into the options rows).
    dive: u32,
    /// Frames still to go of a shot at his own feet, and of a press of use on every frame but two.
    at_feet: u32,
    use_burst: u32,
    /// The deaths and the respawns seen.
    deaths: u32,
    last_deaths: u32,
}

impl<'a> Reckless<'a> {
    pub(super) fn start(level: &str, seed: u64, all: &'a [String]) -> Option<Self> {
        let d = Driver::start(level)?;
        let folder = tempfile::tempdir().expect("a folder");
        let number = |key: &str, or: u64| {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(or)
        };
        let mut r = Self {
            d,
            beside: None,
            level: level.to_owned(),
            all,
            seed,
            rng: Stream::new(level, seed),
            index: 0,
            now: 0.0,
            burst: 0,
            held: [false; 7],
            fire: false,
            alt: false,
            turn: (0.0, 0.0),
            release: Vec::new(),
            seen: Seen::default(),
            printed: BTreeSet::new(),
            finds: Vec::new(),
            kinds: BTreeSet::new(),
            dead_since: None,
            over_since: None,
            camera_since: None,
            seat_since: None,
            under_since: None,
            nothing_frames: 0,
            over_frames: 0,
            samples: Vec::new(),
            next_sample: 5.0,
            next_weapons: 0.0,
            loads: 0,
            first_save: None,
            saves_left: number("SS2_RECKLESS_SAVES", 2) as u32,
            quits: 0,
            folder,
            until: std::env::var("SS2_RECKLESS_UNTIL")
                .ok()
                .and_then(|v| v.parse().ok()),
            log: std::env::var_os("SS2_RECKLESS_LOG").is_some(),
            kinds_of_frames: [0; 5],
            macros: 0,
            last_put: -1000.0,
            dive: 0,
            at_feet: 0,
            use_burst: 0,
            deaths: 0,
            last_deaths: 0,
        };
        r.prepare();
        r.arm();
        Some(r)
    }

    /// The driver made to play as a person plays: not kept alive, no frame limit, a screen to click on, a folder to save in.
    pub(super) fn prepare(&mut self) {
        self.d.top_up = false;
        self.d.a.game.video.max_fps = 0;
        self.d.a.test_canvas =
            ss2_ui::Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
        self.d.a.save_dir = Some(self.folder.path().to_path_buf());
        // He hears the game (the audio engine on its headless device), unless `SS2_RECKLESS_SILENT` says not.
        if std::env::var_os("SS2_RECKLESS_SILENT").is_none() {
            let vfs = self.d.a.levels.shared_vfs();
            self.d.a.sound = AppAudio::new(crate::audio_out::start_headless(vfs));
        }
    }

    /// A level has just been loaded: what a level starts with.
    pub(super) fn arm(&mut self) {
        self.loads += 1;
        if let Some(mut b) = self.beside.take() {
            b.level(&mut self.d);
            self.beside = Some(b);
        }
        self.samples.clear();
        self.next_sample = self.now + 5.0;
        self.dead_since = None;
        self.over_since = None;
        self.camera_since = None;
        self.seat_since = None;
        self.under_since = None;
        self.held = [false; 7];
        self.fire = false;
        self.alt = false;
        if let Some(Phase::Playing(p)) = &mut self.d.a.phase {
            // A person presses fire to come back (the driver's own "no one presses fire" is not his).
            p.session.set_respawn_on_fire(true);
            p.session.gameplay_mut().set_door_collision(true);
            // Nobody reads the events: the driver's own log would only grow.
            p.session.gameplay_mut().set_event_log(false);
            if let Some(weapons) = p.weapons.as_mut() {
                super::sweep::every_weapon(weapons);
            }
        }
    }

    fn say(&self, what: &str) {
        if self.log {
            eprintln!(
                "RECKLESS {} seed {} frame {} t={:.1}: {what}",
                self.level, self.seed, self.index, self.now
            );
        }
    }

    /// A find, once per kind in a run.
    fn find(&mut self, kind: &'static str, text: String) {
        if self.kinds.insert(kind) {
            self.finds.push(Find {
                kind,
                text,
                frame: self.index,
                at: self.now,
            });
        }
    }

    fn whereabouts(&self) -> Where {
        let a = &self.d.a;
        if matches!(a.phase, Some(Phase::Loading(_))) {
            Where::Loading
        } else if a.level_end.is_some() {
            Where::End
        } else if matches!(a.phase, Some(Phase::Playing(_))) {
            if a.state.scene == crate::state::Scene::Menu {
                Where::Over
            } else {
                Where::Level
            }
        } else {
            Where::Nothing
        }
    }

    fn describe(&self) -> String {
        let a = &self.d.a;
        let phase = match &a.phase {
            None => "no phase".to_owned(),
            Some(Phase::Picking(_)) => "picker".to_owned(),
            Some(Phase::Loading(_)) => "loading".to_owned(),
            Some(Phase::Playing(p)) => format!(
                "playing {} alive {} game over {} riding {} camera {}",
                p.level_id,
                p.session.vitals().is_alive(),
                p.session.game_over(),
                p.session.riding().is_some(),
                p.session.gameplay().current_camera().is_some()
            ),
        };
        format!(
            "{phase}; scene {:?}; level end {}; menu {:?}",
            a.state.scene,
            a.level_end.is_some(),
            a.menu_place()
        )
    }

    fn send(&mut self, input: InputEvent) {
        if self.d.a.event(PlatformEvent::Input(input)) == AppControl::Exit {
            self.quits += 1;
            self.say("the app was asked to quit");
            self.again_from_the_start();
        }
    }

    fn key(&mut self, key: KeyCode) {
        for pressed in [true, false] {
            self.send(InputEvent::Key {
                key,
                pressed,
                repeat: false,
            });
        }
    }

    fn click_at(&mut self, x: f32, y: f32) {
        self.send(InputEvent::CursorMoved { x, y });
        for pressed in [true, false] {
            self.send(InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            });
        }
    }

    fn pad(&mut self, button: GamepadButton) {
        for pressed in [true, false] {
            self.send(InputEvent::GamepadButton {
                pad: PAD,
                button,
                pressed,
            });
        }
    }

    fn tap(&mut self, action: &'static str) {
        hold(&mut self.d, action, true);
        self.release.push(action);
    }

    /// The app has been asked to quit: a player who comes back starts it anew on the same level.
    fn again_from_the_start(&mut self) {
        if let Some(d) = Driver::start(&self.level) {
            self.d = d;
            self.prepare();
            self.arm();
        }
    }

    /// One frame of `delta`.
    fn frame(&mut self, delta: Duration) {
        self.index += 1;
        FRAME.store(self.index, Ordering::Relaxed);
        if self.index.is_multiple_of(30)
            && let Ok(mut place) = WHERE.lock()
        {
            *place = self.describe();
        }
        let began = Instant::now();
        let mut beside = self.beside.take();
        if let Some(b) = beside.as_mut() {
            b.before(&mut self.d, delta);
        }
        let control = self.d.a.frame(&FrameInfo {
            index: self.index,
            delta,
        });
        if let Some(b) = beside.as_mut() {
            b.after(&mut self.d, delta);
        }
        self.beside = beside;
        if began.elapsed() > SLOW_FRAME {
            let text = format!(
                "a frame of {:.2} s of game took {:.1} s: {}",
                delta.as_secs_f32(),
                began.elapsed().as_secs_f32(),
                self.describe()
            );
            self.find("SLOW", text);
        }
        self.now += delta.as_secs_f32();
        if control == AppControl::Exit {
            self.quits += 1;
            self.say("the app was asked to quit");
            self.again_from_the_start();
        }
    }

    /// How long the next frame is: mostly a sixtieth of a second.
    fn pick_delta(&mut self) -> Duration {
        if self.burst > 0 {
            self.burst -= 1;
            return Duration::from_secs_f64(1.0 / 240.0);
        }
        match self.rng.below(1500) {
            10..11 if self.rng.one_in(4) => {
                self.say("a frame of 30 s");
                Duration::from_secs(30)
            }
            0..3 => {
                self.say("a frame of 0 s");
                Duration::ZERO
            }
            3..6 => {
                self.say("a frame of 0.25 s");
                Duration::from_millis(250)
            }
            6..8 => {
                self.say("a frame of 2 s");
                Duration::from_secs(2)
            }
            8..10 => {
                self.say("thirty frames of 1/240 s");
                self.burst = 29;
                Duration::from_secs_f64(1.0 / 240.0)
            }
            _ => DT,
        }
    }

    /// Wait (the loader works on its own thread) until no level loads; nothing is pressed and no time passes.
    fn wait_loaded(&mut self) {
        let until = Instant::now() + Duration::from_secs(LOAD_LIMIT);
        let before = LAST_PANIC.lock().map(|p| p.clone()).unwrap_or_default();
        while matches!(self.d.a.phase, Some(Phase::Loading(_))) {
            let panics = LAST_PANIC.lock().map(|p| p.clone()).unwrap_or_default();
            if Instant::now() > until || panics != before {
                let text = format!(
                    "a level never finished loading ({}); the last panic: {panics:?}",
                    self.describe()
                );
                self.find("LOAD", text);
                panic!("the loader hangs");
            }
            self.frame_without_time();
            std::thread::sleep(Duration::from_millis(5));
        }
        if matches!(self.d.a.phase, Some(Phase::Playing(_))) {
            self.arm();
        }
    }

    /// A frame that lets no time pass: the clock of the level must not run while it loads.
    fn frame_without_time(&mut self) {
        self.index += 1;
        FRAME.store(self.index, Ordering::Relaxed);
        let control = self.d.a.frame(&FrameInfo {
            index: self.index,
            delta: Duration::ZERO,
        });
        if control == AppControl::Exit {
            self.quits += 1;
            self.again_from_the_start();
        }
    }

    /// A person at the loading screen: keys, the menu, another level, the focus.
    fn while_loading(&mut self) {
        let mut fork = Stream::new(&format!("{}/load{}", self.level, self.index), self.seed);
        for _ in 0..24 {
            let roll = fork.below(100);
            let (x, y) = (
                fork.below(ss2_ui::CANVAS_W as u64) as f32,
                fork.below(ss2_ui::CANVAS_H as u64) as f32,
            );
            let other = self.all[fork.below(self.all.len() as u64) as usize].clone();
            let loading = matches!(self.d.a.phase, Some(Phase::Loading(_)));
            if loading {
                match roll {
                    0..12 => self.key(KeyCode::Escape),
                    12..24 => self.key(MENU_KEYS[(roll % 11) as usize]),
                    24..30 => self.click_at(x, y),
                    30..33 => {
                        self.say(&format!("another level ({other}) while one loads"));
                        self.d.a.start_loading(&other);
                    }
                    33..36 => {
                        let on = roll.is_multiple_of(2);
                        self.send_event(LifecycleEvent::FocusChanged(on).into());
                    }
                    36..40 => self.pad(PAD_BUTTONS[(roll % 9) as usize]),
                    _ => {}
                }
            }
            self.frame(DT);
            std::thread::sleep(Duration::from_millis(8));
        }
        self.send_event(LifecycleEvent::FocusChanged(true).into());
        self.wait_loaded();
    }

    fn send_event(&mut self, event: PlatformEvent) {
        if self.d.a.event(event) == AppControl::Exit {
            self.quits += 1;
            self.again_from_the_start();
        }
    }

    /// What a person does in a menu: keys, clicks, the pad, a finger, and in the end the Escape that gets out.
    fn in_a_menu(&mut self) {
        let roll = self.rng.below(120);
        let (x, y) = (
            self.rng.below(ss2_ui::CANVAS_W as u64) as f32,
            self.rng.below(ss2_ui::CANVAS_H as u64) as f32,
        );
        if self.dive > 0 {
            // Down, up, left, right, Enter and Space: every row of every page is turned, none left by the way back.
            self.dive -= 1;
            const IN: [KeyCode; 6] = [
                KeyCode::ArrowDown,
                KeyCode::ArrowDown,
                KeyCode::ArrowUp,
                KeyCode::ArrowLeft,
                KeyCode::ArrowRight,
                KeyCode::Enter,
            ];
            if roll < 90 {
                let key = IN[self.rng.below(IN.len() as u64) as usize];
                self.key(key);
            }
            return;
        }
        match roll {
            0..40 => {
                let key = MENU_KEYS[self.rng.below(MENU_KEYS.len() as u64) as usize];
                self.key(key);
            }
            40..46 => self.click_at(x, y),
            46..56 => {
                let button = PAD_BUTTONS[self.rng.below(PAD_BUTTONS.len() as u64) as usize];
                self.pad(button);
            }
            56..58 => {
                for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
                    self.send(InputEvent::Touch { id: 3, phase, x, y });
                }
            }
            58..59 => self.send(InputEvent::Scroll { dx: 0.0, dy: 3.0 }),
            59..60 => self.send(InputEvent::Scroll { dx: 0.0, dy: -3.0 }),
            60..61 => {
                self.send_event(LifecycleEvent::FocusChanged(false).into());
                self.frame(DT);
                self.send_event(LifecycleEvent::FocusChanged(true).into());
            }
            61..70 => {
                // A name for a save, a profile or a game: whatever a keyboard can make.
                let text = self.random_text();
                self.send(InputEvent::Text(text));
            }
            _ => {}
        }
    }

    /// What a keyboard can type: letters, digits, spaces, marks of other alphabets, control characters, an emoji, a
    /// very long line.
    fn random_text(&mut self) -> String {
        const POOL: [&str; 20] = [
            "a",
            "Z",
            "0",
            " ",
            "\u{e9}",
            "\u{4e16}",
            "\u{1f642}",
            "\t",
            "\n",
            "\u{8}",
            "\\",
            "\"",
            "'",
            "%",
            "{}",
            "/",
            "..",
            "\u{0}",
            "\u{202e}",
            "\u{ffff}",
        ];
        let mut text = String::new();
        let length = if self.rng.one_in(30) {
            4000
        } else {
            1 + self.rng.below(40)
        };
        for _ in 0..length {
            text.push_str(POOL[self.rng.below(POOL.len() as u64) as usize]);
        }
        text
    }

    /// The developer console, which any player may open with the key under Escape: a command that is real, one that
    /// is not, and what a keyboard can type.
    fn console(&mut self) {
        let level = self.all[self.rng.below(self.all.len() as u64) as usize].clone();
        let line = match self.rng.below(16) {
            0 => format!("map {level}"),
            1 => "map".to_owned(),
            2 => "map no_such_level".to_owned(),
            3 => "r_show_fps".to_owned(),
            4 => "r_gpu_times".to_owned(),
            5 => "r_draw_world".to_owned(),
            6 => "net_graph".to_owned(),
            7 => "players".to_owned(),
            8 => "kick 99999999999999999999".to_owned(),
            9 => "inspect".to_owned(),
            10 => "give all".to_owned(),
            11 => "god".to_owned(),
            12 => "noclip".to_owned(),
            13 => "killall".to_owned(),
            14 => "give health -1".to_owned(),
            _ => self.random_text(),
        };
        self.say(&format!(
            "console: {}",
            line.chars().take(40).collect::<String>()
        ));
        self.key(KeyCode::Backquote);
        self.send(InputEvent::Text(line));
        self.key(KeyCode::Enter);
        self.key(KeyCode::Backquote);
    }

    /// What the window and the system do besides losing the focus.
    fn window_event(&mut self) {
        let event = match self.rng.below(8) {
            0 => LifecycleEvent::Resized {
                width: 0,
                height: 0,
            },
            1 => LifecycleEvent::Resized {
                width: 800,
                height: 600,
            },
            2 => LifecycleEvent::Resized {
                width: 3840,
                height: 1080,
            },
            3 => LifecycleEvent::ScaleFactorChanged { scale_factor: 2.5 },
            4 => LifecycleEvent::LowMemory,
            5 => LifecycleEvent::SurfaceLost,
            6 => LifecycleEvent::Suspended,
            _ => LifecycleEvent::Resumed,
        };
        self.say(&format!("window: {event:?}"));
        self.send_event(event.into());
    }

    fn move_about(&mut self) {
        for action in std::mem::take(&mut self.release) {
            hold(&mut self.d, action, false);
        }
        if self.rng.one_in(40) {
            for (i, action) in MOVES.into_iter().enumerate() {
                let on = match i {
                    0 => !self.rng.one_in(3),
                    1..=3 => self.rng.one_in(5),
                    4 => !self.rng.one_in(3),
                    5 => self.rng.one_in(8),
                    _ => self.rng.one_in(4),
                };
                if on != self.held[i] {
                    self.held[i] = on;
                    hold(&mut self.d, action, on);
                }
            }
            let big = if self.rng.one_in(8) { 10.0 } else { 1.0 };
            self.turn = (
                (self.rng.below(81) as f32 - 40.0) * big,
                (self.rng.below(21) as f32 - 10.0) * big,
            );
        }
        self.send(InputEvent::MouseMotion {
            dx: self.turn.0,
            dy: self.turn.1,
        });
    }

    /// What a person does in a level, one frame's worth.
    fn in_a_level(&mut self) {
        self.move_about();
        // A shot, a grenade or a bomb at his own feet: he looks straight down and fires everything.
        if self.at_feet == 0 && self.rng.one_in(500) {
            self.say("looks down and fires at his own feet");
            self.at_feet = 40;
        }
        if self.at_feet > 0 {
            self.at_feet -= 1;
            self.send(InputEvent::MouseMotion {
                dx: 0.0,
                dy: 4000.0,
            });
            if self.at_feet % 10 == 5 {
                self.tap(crate::controls::GRENADE);
                let slot = self.rng.below(9) as usize;
                self.tap(crate::weapon_keys::SLOT_ACTIONS[slot]);
            }
            if self.at_feet == 20 {
                self.tap(crate::weapon_keys::SLOT_ACTIONS[8]);
            }
            hold(&mut self.d, crate::controls::FIRE, true);
            self.fire = true;
        }
        if self.use_burst > 0 {
            self.use_burst -= 1;
            if self.use_burst.is_multiple_of(3) {
                self.tap(crate::controls::USE);
            }
        }
        if self.rng.one_in(30) {
            self.fire = !self.fire;
            hold(&mut self.d, crate::controls::FIRE, self.fire);
        }
        if self.rng.one_in(60) {
            self.alt = !self.alt;
            hold(&mut self.d, crate::controls::ALT_FIRE, self.alt);
        }
        for (action, one_in) in TAPS {
            if self.rng.one_in(one_in) {
                self.tap(action);
            }
        }
        // A weapon by its number, also in the middle of a shot, a reload or a throw; the serious bomb among them.
        if self.rng.one_in(45) {
            let slot = self.rng.below(9) as usize;
            self.tap(crate::weapon_keys::SLOT_ACTIONS[slot]);
        }
        if self.rng.one_in(400) {
            self.tap(crate::weapon_keys::SLOT_ACTIONS[8]);
        }
        if self.rng.one_in(600) {
            self.tap(crate::controls::QUICK_SAVE);
        }
        if self.rng.one_in(800) {
            self.tap(crate::controls::QUICK_LOAD);
        }
        if self.rng.one_in(500) {
            self.key(KeyCode::Escape);
        }
        // A page of Netricsa, if one is open, takes the arrows and Enter.
        if self.rng.one_in(25) {
            let key = MENU_KEYS[self.rng.below(MENU_KEYS.len() as u64) as usize];
            self.key(key);
        }
        // The pad and the fingers.
        if self.rng.one_in(300) {
            let button = PAD_BUTTONS[self.rng.below(PAD_BUTTONS.len() as u64) as usize];
            self.pad(button);
        }
        if self.rng.one_in(200) {
            let value = self.rng.below(201) as f32 / 100.0 - 1.0;
            for axis in [GamepadAxis::LeftStickX, GamepadAxis::LeftStickY] {
                self.send(InputEvent::GamepadAxis {
                    pad: PAD,
                    axis,
                    value,
                });
            }
        }
        if self.rng.one_in(400) {
            let (x, y) = (
                self.rng.below(ss2_ui::CANVAS_W as u64) as f32,
                self.rng.below(ss2_ui::CANVAS_H as u64) as f32,
            );
            for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
                self.send(InputEvent::Touch { id: 7, phase, x, y });
            }
        }
        if self.rng.one_in(1200) {
            self.say("the focus is lost");
            self.send_event(LifecycleEvent::FocusChanged(false).into());
            for _ in 0..self.rng.below(40) {
                self.frame(DT);
            }
            self.send_event(LifecycleEvent::FocusChanged(true).into());
        }
        if self.rng.one_in(1500) {
            self.console();
        }
        if self.rng.one_in(1200) {
            self.window_event();
        }
        self.places_and_levels();
        if self.now >= self.next_weapons {
            self.next_weapons = self.now + 10.0;
            if let Some(Phase::Playing(p)) = &mut self.d.a.phase
                && let Some(weapons) = p.weapons.as_mut()
            {
                super::sweep::every_weapon(weapons);
            }
        }
    }

    /// What puts the player somewhere, and what changes the level under him.
    fn places_and_levels(&mut self) {
        let Some(Phase::Playing(_)) = &self.d.a.phase else {
            return;
        };
        if self.rng.one_in(300) {
            // Next to a thing of the level: a ride, a door, a switch, an item, a spawner.
            let g = self.d.session().gameplay();
            let all = g.model().entities();
            if !all.is_empty() {
                let pick = all[self.rng.below(all.len() as u64) as usize];
                if let Some(at) = g.entity_position(pick)
                    && at.is_finite()
                {
                    self.say(&format!("put next to an entity at {at}"));
                    self.macros += 1;
                    self.last_put = self.now;
                    self.use_burst = 30;
                    self.d.teleport(at + Vec3::new(1.5, 0.5, 0.0));
                }
            }
        }
        if self.rng.one_in(500) {
            // On a ride, at any moment: next to it, looking at it, and use.
            let g = self.d.session().gameplay();
            let rides: Vec<Vec3> = g.rides().filter_map(|id| g.entity_position(id)).collect();
            if !rides.is_empty() {
                let at = rides[self.rng.below(rides.len() as u64) as usize];
                self.say(&format!("put next to a ride at {at}"));
                self.macros += 1;
                self.last_put = self.now;
                self.d.teleport(at + Vec3::new(1.5, 0.5, 0.0));
                self.d.playing_mut().session.look_at(at);
                self.use_burst = 40;
            }
        }
        if self.rng.one_in(700) {
            // In the air over a random spot of the level: a fall, an edge, deep water.
            // (Over a thing of the level, not over a random spot of its box: most of the box is rock.)
            let g = self.d.session().gameplay();
            let all = g.model().entities();
            if !all.is_empty() {
                let pick = all[self.rng.below(all.len() as u64) as usize];
                let height = 3.0 + self.rng.below(60) as f32;
                if let Some(at) = g.entity_position(pick)
                    && at.is_finite()
                {
                    let at = at + Vec3::Y * height;
                    self.say(&format!("put in the air at {at}"));
                    self.macros += 1;
                    self.last_put = self.now;
                    self.d.teleport(at);
                }
            }
        }
        if self.rng.one_in(6000) {
            self.say("restart level");
            self.macros += 1;
            self.d.a.restart_level();
        }
        if self.rng.one_in(7000) {
            let other = self.all[self.rng.below(self.all.len() as u64) as usize].clone();
            self.say(&format!("another level ({other}) from a level"));
            self.macros += 1;
            self.d.a.start_loading(&other);
        }
        if self.rng.one_in(9000) {
            self.say("to the main menu");
            self.macros += 1;
            self.d.a.leave_game();
        }
        if self.first_save.is_none()
            && self.index.is_multiple_of(120)
            && let Some(dir) = self.d.a.save_dir.clone()
        {
            crate::save_writer::flush();
            self.first_save = std::fs::read(dir.join(crate::app::saves::QUICK_SAVE)).ok();
        }
        if self.rng.one_in(2500)
            && let Some(bytes) = self.first_save.clone()
            && let Some(dir) = self.d.a.save_dir.clone()
        {
            // An older save, or one of another level, put where the quick load looks.
            self.say("an older quick save is laid back and loaded");
            self.macros += 1;
            if std::fs::write(dir.join(crate::app::saves::QUICK_SAVE), bytes).is_ok() {
                crate::save_writer::flush();
                self.tap(crate::controls::QUICK_LOAD);
            }
        }
        if self.saves_left > 0 && self.rng.one_in(2500) {
            self.saves_left -= 1;
            self.save_here_and_load_there();
        }
    }

    /// A quick save at this moment, read by a second app of the same level, and the two compared.
    fn save_here_and_load_there(&mut self) {
        use super::super::save_round_trip_tests::{mp, node_diff, state};
        if !matches!(self.d.a.phase, Some(Phase::Playing(_))) || self.d.a.level_end.is_some() {
            return;
        }
        self.say("a quick save is made, and loaded into a second app");
        self.macros += 1;
        let Some(dir) = self.d.a.save_dir.clone() else {
            return;
        };
        let path = dir.join(crate::app::saves::QUICK_SAVE);
        let _ = std::fs::remove_file(&path);
        self.d.a.quick_save();
        crate::save_writer::flush();
        let Ok(bytes) = std::fs::read(&path) else {
            // Refused (a ride's quick save, a cutscene): nothing to compare.
            return;
        };
        if self.first_save.is_none() {
            self.first_save = Some(bytes);
        }
        let (x, weapons_x) = state(&mut self.d.a);
        let level = match &self.d.a.phase {
            Some(Phase::Playing(p)) => p.level_id.clone(),
            _ => return,
        };
        let Some(mut other) = Driver::start(&level) else {
            return;
        };
        // The same options: a game's rules (lives, difficulty) are the app's, not the save's.
        other.a.game = self.d.a.game.clone();
        other.a.save_dir = Some(dir);
        other.a.refresh_continue();
        if let Err(e) = other.a.load_save(Some(path)) {
            self.find("SAVE", format!("the save does not load: {e}"));
            return;
        }
        other.until_loaded();
        // As the first app has it: the driver's own settings are not part of a game.
        if let Some(Phase::Playing(p)) = &mut other.a.phase {
            p.session.set_respawn_on_fire(true);
            p.session.gameplay_mut().set_event_log(false);
        }
        let (y, weapons_y) = state(&mut other.a);
        if x != y {
            let mut lines = Vec::new();
            node_diff("", &mp(&x, &mut 0), &mp(&y, &mut 0), &mut lines);
            // The app's own line "Game loaded" is a message of the loaded game only.
            lines.retain(|l| {
                !l.starts_with(r#"."gameplay"."flow"."messages""#)
                    && !(l.starts_with(r#"."seats"["#) && l.contains(r#"."name""#))
            });
            lines.truncate(8);
            if !lines.is_empty() {
                self.find(
                    "SAVE",
                    format!("the loaded game is another: {}", lines.join(" | ")),
                );
            }
        } else if weapons_x != weapons_y {
            self.find("SAVE", "the loaded game has other weapons".into());
        }
        for index in 0..120 {
            let _ = other.a.frame(&FrameInfo { index, delta: DT });
        }
    }

    /// The watch of every frame in a level.
    fn watch(&mut self) {
        let at = format!("{} seed {} frame {}", self.level, self.seed, self.index);
        check(&self.d, &at, &mut self.seen);
        let new: Vec<String> = self
            .seen
            .broken
            .iter()
            .filter(|b| !self.printed.contains(*b))
            .cloned()
            .collect();
        for b in new {
            self.printed.insert(b.clone());
            self.find("NUMBER", b);
        }
        let Some(Phase::Playing(p)) = &self.d.a.phase else {
            return;
        };
        let session = &p.session;
        let alive = session.vitals().is_alive();
        let camera = session.camera();
        let (position, rotation) = (camera.position, camera.rotation);
        let feet = session.feet();
        let under = session
            .scene()
            .bounds()
            .is_some_and(|b| feet.y < b.min.y - UNDER_BY);
        let in_camera = session.gameplay().current_camera().is_some();
        let riding = session.riding().is_some();
        let over = session.game_over();
        let deaths = session.deaths();
        let sizes = (self.now >= self.next_sample).then(|| session.sizes());
        if !position.is_finite() || !rotation.is_finite() || rotation.length_squared() < 0.5 {
            self.find(
                "CAMERA",
                format!("no camera to see from: {position} {rotation}"),
            );
        }
        self.deaths += deaths.saturating_sub(self.last_deaths);
        self.last_deaths = deaths;
        let now = self.now;
        let long = |since: &mut Option<f32>, on: bool| -> Option<f32> {
            if on {
                let start = *since.get_or_insert(now);
                Some(now - start)
            } else {
                *since = None;
                None
            }
        };
        let dead = long(&mut self.dead_since, !alive && !over);
        let cutscene = long(&mut self.camera_since, in_camera);
        let seat = long(&mut self.seat_since, riding);
        let below = long(&mut self.under_since, under && alive);
        let state = self.describe();
        if dead.is_some_and(|t| t > DEAD_END) {
            self.find(
                "STUCK",
                format!("dead for {DEAD_END} s of fire presses: {state}"),
            );
        }
        if cutscene.is_some_and(|t| t > DEAD_END) {
            self.find("STUCK", format!("a cutscene for {DEAD_END} s: {state}"));
        }
        if seat.is_some_and(|t| t > SEAT) {
            self.find(
                "SEAT",
                format!("in a seat for {SEAT} s of use presses: {state}"),
            );
        }
        if below.is_some_and(|t| t > UNDER_FOR) {
            self.find(
                "UNDER",
                format!("alive {UNDER_BY} m under the level for {UNDER_FOR} s: {feet}"),
            );
        }
        if let Some(sizes) = sizes {
            self.next_sample = self.now + 5.0;
            self.samples.push(sizes);
        }
    }

    /// Whether the lists of the level only grew over the samples of its time.
    pub(super) fn growth(&mut self) {
        if self.samples.len() < 6 {
            return;
        }
        let names: Vec<&'static str> = self.samples[0].iter().map(|(n, _)| *n).collect();
        for name in names {
            let series: Vec<usize> = self
                .samples
                .iter()
                .filter_map(|s| s.iter().find(|(n, _)| *n == name).map(|(_, v)| *v))
                .collect();
            let rising = series.windows(2).all(|w| w[1] >= w[0]);
            let last = *series.last().unwrap_or(&0);
            if series.len() >= 6 && rising && last > series[0] * 2 + 50 {
                self.seen
                    .odd
                    .entry(format!("{name} only grows"))
                    .or_insert_with(|| format!("{series:?} every 5 s"));
            }
        }
    }

    /// One frame of play, by where he is.
    pub(super) fn step(&mut self) {
        let place = self.whereabouts();
        self.kinds_of_frames[place as usize] += 1;
        match place {
            Where::Loading => self.while_loading(),
            Where::End => {
                if self.rng.one_in(6) {
                    self.key(KeyCode::Enter);
                }
                let delta = self.pick_delta();
                self.frame(delta);
            }
            Where::Level => {
                self.over_frames = 0;
                self.dive = 0;
                self.nothing_frames = 0;
                self.in_a_level();
                if let Some(mut b) = self.beside.take() {
                    b.chance(&mut self.d, &mut self.rng);
                    self.beside = Some(b);
                }
                let delta = self.pick_delta();
                self.frame(delta);
                self.watch();
            }
            Where::Over => {
                self.over_frames += 1;
                if self.over_frames == 1 && self.rng.one_in(2) {
                    self.dive = 600;
                }
                self.in_a_menu();
                // He gives up now and then: Escape until it is closed.
                if self.over_frames % 900 == 899 {
                    for _ in 0..6 {
                        self.key(KeyCode::Escape);
                        self.frame(DT);
                    }
                }
                let delta = self.pick_delta();
                self.frame(delta);
                self.watch();
                let since = *self.over_since.get_or_insert(self.now);
                if self.now - since > DEAD_END * 2.0 {
                    let state = self.describe();
                    self.find("STUCK", format!("a menu with no way back: {state}"));
                    self.over_since = None;
                }
            }
            Where::Nothing => {
                self.over_since = None;
                self.nothing_frames += 1;
                if self.nothing_frames == 1 && self.rng.one_in(2) {
                    self.dive = 400;
                }
                self.in_a_menu();
                let delta = self.pick_delta();
                self.frame(delta);
                if self.nothing_frames > 500 {
                    // He goes in again: the first level of the list, or another.
                    let other = self.all[self.rng.below(self.all.len() as u64) as usize].clone();
                    self.say(&format!("starts {other} from the main menu"));
                    self.nothing_frames = 0;
                    self.d.a.start_level = Some(other);
                }
            }
        }
        if !matches!(place, Where::Over) {
            self.over_since = None;
        }
    }

    /// After the run: can a person still get on? The way he gets out of a corner, in order.
    pub(super) fn gets_on(&mut self) {
        let mut overs = 0;
        // The development room of the level list is no level of the game.
        if matches!(&self.d.a.phase, Some(Phase::Playing(p)) if p.level_id == crate::play::TEST_ROOM_ID)
        {
            return;
        }
        for _ in 0..100 {
            match self.whereabouts() {
                Where::Loading => self.wait_loaded(),
                Where::End => {
                    self.key(KeyCode::Enter);
                    self.frame(DT);
                }
                Where::Nothing => {
                    self.d.a.start_level = Some(self.level.clone());
                    self.frame(DT);
                    std::thread::sleep(Duration::from_millis(5));
                }
                Where::Over => {
                    // Escape takes a menu back, a page at a time; Enter only when that has not helped for a while
                    // (a game-over screen has no Escape).
                    overs += 1;
                    self.key(if overs > 12 && overs % 3 == 0 {
                        KeyCode::Enter
                    } else {
                        KeyCode::Escape
                    });
                    self.frame(DT);
                }
                Where::Level => {
                    let (alive, riding, camera) = {
                        let s = self.d.session();
                        (
                            s.vitals().is_alive(),
                            s.riding().is_some(),
                            s.gameplay().current_camera().is_some(),
                        )
                    };
                    if alive && !riding && !camera {
                        break;
                    }
                    // Dead: fire. In a seat: use. In a cutscene: fire.
                    for action in [crate::controls::USE, crate::controls::FIRE] {
                        hold(&mut self.d, action, true);
                        for _ in 0..4 {
                            self.frame(DT);
                        }
                        hold(&mut self.d, action, false);
                        self.frame(DT);
                    }
                }
            }
        }
        for action in std::mem::take(&mut self.release) {
            hold(&mut self.d, action, false);
        }
        for (i, action) in MOVES.into_iter().enumerate() {
            if self.held[i] {
                hold(&mut self.d, action, false);
            }
        }
        for (on, action) in [
            (self.fire, crate::controls::FIRE),
            (self.alt, crate::controls::ALT_FIRE),
        ] {
            if on {
                hold(&mut self.d, action, false);
            }
        }
        if self.whereabouts() != Where::Level {
            let state = self.describe();
            self.find("STUCK", format!("no way back to the game: {state}"));
            return;
        }
        let (alive, riding, camera) = {
            let s = self.d.session();
            (
                s.vitals().is_alive(),
                s.riding().is_some(),
                s.gameplay().current_camera().is_some(),
            )
        };
        if !alive || camera {
            let state = self.describe();
            self.find(
                "STUCK",
                format!("cannot get on (dead or in a cutscene): {state}"),
            );
            return;
        }
        if riding {
            let state = self.describe();
            self.find("SEAT", format!("cannot get out of a seat: {state}"));
            return;
        }
        // And he moves: one of four ways, a second each.
        let from = self.d.session().feet();
        let mut moved = 0.0f32;
        for action in [
            crate::controls::MOVE_FORWARD,
            crate::controls::MOVE_BACKWARD,
            crate::controls::MOVE_LEFT,
            crate::controls::MOVE_RIGHT,
        ] {
            hold(&mut self.d, action, true);
            for _ in 0..60 {
                self.frame(DT);
            }
            hold(&mut self.d, action, false);
            moved = moved.max(self.d.session().feet().distance(from));
            if moved > 0.3 {
                break;
            }
        }
        if moved <= 0.3 && self.whereabouts() == Where::Level {
            let state = self.describe();
            // Put into rock by the tool's own teleport is not a dead end of the game.
            if self.now - self.last_put < 60.0 {
                self.seen
                    .odd
                    .entry("does not move after being put somewhere".into())
                    .or_insert(state);
            } else {
                self.find("STUCK", format!("does not move in any direction: {state}"));
            }
        }
    }
}

/// Run one level with one seed for `seconds` of game time; the lines of what was found.
fn reckless_run(level: &str, seed: u64, seconds: f32, all: &[String], coop: bool) -> Vec<String> {
    let began = Instant::now();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut r = Reckless::start(level, seed, all).expect("game data");
        if coop {
            assert!(
                super::guest::reckless_coop::attach(&mut r, level, seed, all),
                "the level starts as a hosted game"
            );
        }
        while r.now < seconds && r.until.is_none_or(|u| r.index < u) {
            r.step();
        }
        r.gets_on();
        r.growth();
        r
    }));
    let mut lines = Vec::new();
    match result {
        Ok(mut r) => {
            if let Some(mut beside) = r.beside.take() {
                lines.extend(beside.lines());
            }
            for f in &r.finds {
                lines.push(format!(
                    "RECKLESS {level} seed {seed} frame {} t={:.1}: {} {}",
                    f.frame, f.at, f.kind, f.text
                ));
            }
            for (what, how) in &r.seen.odd {
                lines.push(format!("RECKLESS {level} seed {seed}: ODD {what}: {how}"));
            }
            lines.push(format!(
                "RECKLESS {level} seed {seed}: {:.0} s of game time in {:.0} s, {} frames (level {} menu-over {} none {} loading {} end {}), {} macros, {} loads, {} quits, {} deaths, {} finds",

                r.now,
                began.elapsed().as_secs_f32(),
                r.index,
                r.kinds_of_frames[Where::Level as usize],
                r.kinds_of_frames[Where::Over as usize],
                r.kinds_of_frames[Where::Nothing as usize],
                r.kinds_of_frames[Where::Loading as usize],
                r.kinds_of_frames[Where::End as usize],
                r.macros,
                r.loads,
                r.quits,
                r.deaths,
                r.finds.len()
            ));
        }
        Err(panic) => {
            let text = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("?");
            let said = LAST_PANIC.lock().map(|p| p.clone()).unwrap_or_default();
            let place = WHERE.lock().map(|p| p.clone()).unwrap_or_default();
            lines.push(format!(
                "RECKLESS {level} seed {seed} frame {}: PANIC {text} [{said}] while {place}",
                FRAME.load(Ordering::Relaxed)
            ));
        }
    }
    lines
}

/// `SS2_RECKLESS_LEVEL` names levels (commas) or `all`; `SS2_RECKLESS_SEEDS` is `3` (one seed), `1,4,9` or `1-5`;
/// `SS2_RECKLESS_SECONDS` is the game time of each run; `SS2_RECKLESS_PART=i/n` takes every n-th level;
/// `SS2_RECKLESS_UNTIL=<frame>` stops a run after that frame; `SS2_RECKLESS_LOG` tells what he does that is not a key.
#[test]
fn the_reckless_player() {
    let Ok(asked) = std::env::var("SS2_RECKLESS_LEVEL") else {
        return;
    };
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let seconds: f32 = std::env::var("SS2_RECKLESS_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60.0);
    let seeds: Vec<u64> = {
        let text = std::env::var("SS2_RECKLESS_SEEDS").unwrap_or_else(|_| "1".into());
        if let Some((a, b)) = text.split_once('-')
            && let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>())
        {
            (a..=b).collect()
        } else {
            text.split(',').filter_map(|s| s.parse().ok()).collect()
        }
    };
    let coop = std::env::var_os("SS2_RECKLESS_COOP").is_some();
    let all = super::asked_levels(&dir, "all", "SS2_RECKLESS_NONE");
    let levels = super::asked_levels(&dir, &asked, "SS2_RECKLESS_PART");
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut last) = LAST_PANIC.lock() {
            *last = info.to_string().replace('\n', " ");
        }
    }));
    // A loop that never ends cannot be caught: whoever sees no frame for five minutes says where and ends the process.
    std::thread::spawn(|| {
        let mut last = (u64::MAX, Instant::now());
        loop {
            std::thread::sleep(Duration::from_secs(10));
            let frame = FRAME.load(Ordering::Relaxed);
            if frame != last.0 || !RUNNING.load(Ordering::Relaxed) {
                last = (frame, Instant::now());
            } else if last.1.elapsed() > HANG {
                let place = WHERE.lock().map(|p| p.clone()).unwrap_or_default();
                eprintln!("RECKLESS HANG: no frame for {HANG:?}, at frame {frame}, while {place}");
                std::process::exit(3);
            }
        }
    });
    let began = Instant::now();
    let (mut game_seconds, mut crashes) = (0.0f32, 0);
    for level in &levels {
        for &seed in &seeds {
            RUNNING.store(true, Ordering::Relaxed);
            let lines = reckless_run(level, seed, seconds, &all, coop);
            RUNNING.store(false, Ordering::Relaxed);
            for line in lines {
                if line.contains(": PANIC ") {
                    crashes += 1;
                }
                eprintln!("{line}");
            }
            game_seconds += seconds;
        }
    }
    eprintln!(
        "RECKLESS all: {} levels x {} seeds, {:.0} s of game time asked in {:.0} s, {crashes} panics",
        levels.len(),
        seeds.len(),
        game_seconds,
        began.elapsed().as_secs_f32()
    );
    let _ = std::panic::take_hook();
}
