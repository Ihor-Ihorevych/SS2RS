//! "Play Demos" (T10-165, the original's `CMSPlayDemo`): the list of the demos of the install, and the chosen one
//! played in the game's window by the demo viewer ([`crate::demo_view_stage`], as `--demo-view` does). Esc goes back.
//!
//! Before them stand the co-op games this machine recorded (T08-025c, [`crate::coop_tape`]): such a one is played by the game itself,
//! as a joined game is, and comes back to the list at its end.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use ss2_core::input::NavInput;
use ss2_game::play::PlayInput;
use ss2_platform_api::{
    GamepadButton, InputEvent, KeyCode, LifecycleEvent, MouseButton, PlatformEvent,
};
use ss2_render::Renderer;
use ss2_render_api::Camera;
use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};
use ss2_ui::{CANVAS_W, DrawList, TextAlign, TextRun, theme};

use super::App;
use crate::demo_view_model::{CameraMode, Controls};
use crate::demo_view_sim::{self, Loaded};
use crate::demo_view_stage::Stage;
use crate::input::nav_for_button;
use crate::level_session::SKY;
use crate::play_input::PlayControls;
use crate::screenshot;

/// The install's folder of demos.
const FOLDER: [&str; 3] = ["Content", "SeriousSam2", "Demos"];

/// A demo from the choice in the list to Esc.
pub(super) enum Demo {
    /// Both sides of it are being recorded, on a thread of its own.
    Loading(Receiver<Result<Loaded, String>>),
    /// On screen.
    Playing(Box<Player>),
}

/// The demo on screen.
pub(super) struct Player {
    loaded: Loaded,
    /// Made with the first picture, which is when a renderer is at hand.
    stage: Option<Stage>,
    controls: Controls,
    play: PlayControls,
    /// The free camera's movement of this frame, and the frame's length.
    input: (PlayInput, f32),
    /// The camera of the last picture, for a screenshot.
    camera: Option<Camera>,
}

/// The value of the line `KEY="value"` of a demo's `.nfo`.
fn value<'a>(nfo: &'a str, key: &str) -> Option<&'a str> {
    nfo.lines().find_map(|line| {
        let (name, value) = line.trim_start_matches('\u{feff}').split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

/// The demos under `install`: every `.nfo` with a `.dem` beside it, in descending order of file name, as the
/// original lists them. An entry carries the demo's path.
pub(crate) fn demo_list(install: &Path) -> Vec<SlotEntry> {
    let folder: PathBuf = FOLDER.iter().fold(install.to_path_buf(), |p, f| p.join(f));
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nfo")))
        .filter(|p| p.with_extension("dem").is_file())
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    files
        .into_iter()
        .map(|nfo| {
            let text = std::fs::read(&nfo).unwrap_or_default();
            let text = ss2_vfs::decode_text(&text);
            let stem = nfo.file_stem().unwrap_or_default().to_string_lossy();
            let name = value(&text, "NAME").unwrap_or(&stem);
            let file = nfo.with_extension("dem");
            let mut entry = SlotEntry::new(&file.to_string_lossy(), name, "", name);
            entry.age = stem.to_string();
            entry.date = value(&text, "TIMESTAMP").unwrap_or_default().to_string();
            entry
        })
        .collect()
}

/// The co-op games that were recorded here, as rows of the list, the newest first.
fn recorded_games(now: SystemTime) -> Vec<SlotEntry> {
    let row = |(file, made): (PathBuf, SystemTime)| {
        let mut entry = SlotEntry::new(&file.to_string_lossy(), "CO-OP GAME", "", "CO-OP GAME");
        entry.age = super::slots_screen::age(now.duration_since(made).unwrap_or_default());
        let offset = ss2_platform::local_time::utc_offset_seconds(made);
        entry.date = super::slots_screen::date(made, offset);
        entry
    };
    crate::coop_tape::all().into_iter().map(row).collect()
}

impl App {
    /// Show the list of the demos over the menu, the co-op games recorded here before them.
    pub(super) fn open_demos(&mut self) {
        let mut entries = recorded_games(SystemTime::now());
        entries.extend(self.levels.data_folder().map(demo_list).unwrap_or_default());
        self.slots = Some(SlotScreen::new(SlotMode::Demos, entries));
    }

    /// The list again after a recorded game, with what ended it; nothing is said of one that was left.
    pub(super) fn recording_ended(&mut self, reason: &str) {
        self.open_demos();
        if reason != super::LEFT_COOP
            && let Some(screen) = &mut self.slots
        {
            screen.set_message(reason);
        }
    }

    /// Plays the co-op game recorded in `file`, as a game that was joined.
    fn play_recorded_game(&mut self, file: &str) {
        let args = crate::coop_runtime::CoopArgs {
            role: crate::coop_runtime::CoopRole::Client {
                addr: format!("{}{file}", crate::coop_tape::ADDRESS),
            },
            name: String::new(),
            dedicated: false,
            password: String::new(),
            max_players: None,
        };
        match crate::coop_app::CoopApp::start(&args, "") {
            Ok(coop) => {
                self.slots = None;
                self.coop_ux.joined = false;
                self.coop_from_menu = true;
                self.coop_menu_args = None;
                self.pending_carry = None;
                self.enter_waiting(coop);
            }
            Err(e) => self.demo_failed(&e),
        }
    }

    /// Play the demo at `file`; the list stays beneath, for Esc to return to.
    pub(super) fn play_demo(&mut self, file: &str) {
        if Path::new(file).extension() == Some(crate::coop_tape::EXTENSION.as_ref()) {
            self.play_recorded_game(file);
            return;
        }
        let Some(install) = self.levels.data_folder().map(Path::to_path_buf) else {
            return;
        };
        let (send, receive) = channel();
        let file = PathBuf::from(file);
        let spawned = std::thread::Builder::new()
            .name("demo-load".to_string())
            .spawn(move || {
                // Nobody waits any more when the player left meanwhile.
                let _ = send.send(demo_view_sim::load(&file, &install));
            });
        match spawned {
            Ok(_) => self.demo = Some(Demo::Loading(receive)),
            Err(e) => self.demo_failed(&e.to_string()),
        }
    }

    /// Leave the demo: the menu is as it was.
    pub(super) fn stop_demo(&mut self) {
        if self.demo.take().is_none() {
            return;
        }
        // The releases of what was held went to the demo.
        (self.dpad_xy, self.stick_xy) = ((0.0, 0.0), (0.0, 0.0));
        self.capture_cursor(false);
        let vfs = self.levels.vfs();
        if let Some(r) = self.renderer.as_mut() {
            r.clear_world();
            r.set_debug_lines(&[]);
            if let Some(vfs) = vfs {
                crate::level_session::apply_anti_aliasing(r, vfs, self.game.video.anti_aliasing);
            }
        }
    }

    fn demo_failed(&mut self, why: &str) {
        tracing::warn!("cannot play the demo: {why}");
        self.stop_demo();
        if let Some(screen) = &mut self.slots {
            screen.set_message(&format!("Cannot play: {why}"));
        }
    }

    /// Once a frame while a demo has the screen.
    pub(super) fn advance_demo(&mut self, dt: f32) {
        match &mut self.demo {
            Some(Demo::Loading(receive)) => match receive.try_recv() {
                Ok(Ok(loaded)) => {
                    let controls = Controls::new(loaded.model.duration);
                    self.demo = Some(Demo::Playing(Box::new(Player {
                        loaded,
                        stage: None,
                        controls,
                        play: PlayControls::default(),
                        input: (PlayInput::default(), 0.0),
                        camera: None,
                    })));
                }
                Ok(Err(e)) => self.demo_failed(&e),
                Err(TryRecvError::Disconnected) => self.demo_failed("the loading stopped"),
                Err(TryRecvError::Empty) => {}
            },
            Some(Demo::Playing(player)) => {
                player.controls.pad = self.pad_in_use;
                player.controls.finger = self.touch_prefs.enabled;
                if !player.controls.dragging {
                    player.controls.playback.advance(dt);
                }
                player.input = (player.play.frame(dt), dt);
            }
            None => {}
        }
    }

    /// An event while a demo has the screen; `false` for those the window itself needs.
    pub(super) fn demo_event(&mut self, event: &PlatformEvent) -> bool {
        if let PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(false)) = event
            && let Some(Demo::Playing(player)) = &mut self.demo
        {
            // Nothing stays held while the window is away.
            player.play.release_all();
            player.controls.dragging = false;
        }
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        // The screenshot key stays the app's.
        if matches!(
            input,
            InputEvent::Key {
                key: KeyCode::F12,
                ..
            }
        ) {
            return false;
        }
        // T10-166: the pad's buttons are the keys that do the same.
        let as_key;
        let input = match pad_key(input) {
            Some(key) => {
                as_key = key;
                &as_key
            }
            None => input,
        };
        let back = match *input {
            InputEvent::Key {
                key: KeyCode::Escape,
                pressed: true,
                ..
            } => true,
            InputEvent::GamepadButton {
                button,
                pressed: true,
                ..
            } => nav_for_button(button) == Some(NavInput::Back),
            InputEvent::MouseButton {
                button: MouseButton::Right | MouseButton::Back,
                pressed,
            } => pressed,
            _ => false,
        };
        if back {
            self.stop_demo();
            return true;
        }
        let canvas = self.canvas();
        if let InputEvent::GamepadButton {
            button: GamepadButton::DPadLeft | GamepadButton::DPadRight,
            ..
        } = input
        {
            self.step_dpad();
            return true;
        }
        let Some(Demo::Playing(player)) = &mut self.demo else {
            return true;
        };
        match *input {
            InputEvent::CursorMoved { x, y } => {
                if let Some(canvas) = canvas {
                    let at = canvas.to_canvas(ss2_ui::Vec2 { x, y });
                    player.controls.pointer_moved(at.x, at.y);
                }
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => player.controls.pointer_button(pressed),
            InputEvent::Key {
                key,
                pressed,
                repeat,
            } => {
                // Held arrows keep scrubbing; the toggles act once per press.
                let repeats = matches!(
                    key,
                    KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Comma | KeyCode::Period
                );
                if (!repeat || repeats) && player.controls.key(key, pressed) {
                    if key == KeyCode::F {
                        let free = player.controls.camera == CameraMode::Free;
                        self.capture_cursor(free);
                    }
                    return true;
                }
            }
            _ => {}
        }
        player.play.on_event(input);
        true
    }

    /// A step of the D-pad, repeated while held: it scrubs as the arrows do.
    pub(super) fn demo_step(&mut self, nav: NavInput) {
        let key = match nav {
            NavInput::Left => KeyCode::ArrowLeft,
            NavInput::Right => KeyCode::ArrowRight,
            _ => return,
        };
        if let Some(Demo::Playing(player)) = &mut self.demo {
            player.controls.key(key, true);
        }
    }

    /// The picture while a demo has the screen.
    pub(super) fn redraw_demo(&mut self) {
        let size = self.window.as_ref().map_or((1280, 720), |w| w.size());
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let drawn = match &mut self.demo {
            Some(Demo::Playing(player)) => draw_player(player, renderer, size),
            _ => {
                let mut list = DrawList::default();
                let mut line = loading_line(self.pad_in_use);
                line.text = ss2_ui::own_text::say(self.hud.strings(), &line.text)
                    .into_owned()
                    .into();
                list.texts.push(line);
                renderer
                    .render(&list, theme::BACKGROUND)
                    .map(drop)
                    .map_err(|e| e.to_string())
            }
        };
        if let Err(e) = drawn {
            self.demo_failed(&e);
            return;
        }
        if std::mem::take(&mut self.capture_pending) {
            self.save_demo_shot();
        }
    }

    fn save_demo_shot(&mut self) {
        let (Some(Demo::Playing(player)), Some(renderer), Some(dir)) =
            (&self.demo, &mut self.renderer, &self.screenshot_dir)
        else {
            return;
        };
        let (Some(stage), Some(camera)) = (&player.stage, &player.camera) else {
            return;
        };
        let saved = stage
            .capture(renderer, camera)
            .and_then(|image| screenshot::save_interactive(dir, &image));
        match saved {
            Ok(path) => tracing::info!(path = %path.display(), "saved screenshot"),
            Err(e) => tracing::warn!("screenshot failed: {e}"),
        }
    }
}

/// The key that does what a pad's button does here.
fn pad_key(input: &InputEvent) -> Option<InputEvent> {
    let InputEvent::GamepadButton {
        button, pressed, ..
    } = *input
    else {
        return None;
    };
    let key = match button {
        GamepadButton::South => KeyCode::Space,
        GamepadButton::North => KeyCode::F,
        GamepadButton::LeftBumper => KeyCode::BracketLeft,
        GamepadButton::RightBumper => KeyCode::BracketRight,
        _ => return None,
    };
    Some(InputEvent::Key {
        key,
        pressed,
        repeat: false,
    })
}

fn loading_line(pad: bool) -> TextRun {
    TextRun {
        pos: ss2_ui::Vec2 {
            x: CANVAS_W / 2.0,
            y: 520.0,
        },
        text: if pad {
            ss2_ui::pad_words::line("Loading the demo...  (B: back)")
        } else {
            "Loading the demo...  (Esc: back)".into()
        },
        size: 36.0,
        color: theme::TEXT,
        align: TextAlign::Center,
        wrap: None,
        spans: Vec::new(),
    }
}

/// One picture of the demo, as the viewer's window draws it.
fn draw_player(
    player: &mut Player,
    renderer: &mut Renderer,
    size: (u32, u32),
) -> Result<(), String> {
    if player.stage.is_none() {
        player.stage = Some(Stage::build(renderer, &mut player.loaded)?);
    }
    let Some(stage) = player.stage.as_mut() else {
        return Ok(());
    };
    let (input, dt) = player.input;
    let camera = stage.frame(
        renderer,
        &player.loaded.model,
        &player.controls,
        &input,
        dt,
        size,
    )?;
    player.camera = Some(camera);
    renderer
        .render_world(&camera, &stage.draw_list, SKY)
        .map(drop)
        .map_err(|e| format!("rendering failed: {e}"))
}

#[cfg(test)]
mod tests {
    use ss2_ui::{MenuCommand, UiInput};

    use super::*;
    use crate::app::Scene;

    #[test]
    fn play_demos_opens_the_list_and_esc_leaves_a_demo_for_it() {
        let mut a = crate::app::tests::app();
        a.run_menu_commands(vec![MenuCommand::OpenDemos]);
        assert_eq!(
            a.slots.as_ref().map(SlotScreen::mode),
            Some(SlotMode::Demos)
        );
        let (_send, receive) = channel();
        a.demo = Some(Demo::Loading(receive));
        let esc = PlatformEvent::Input(InputEvent::Key {
            key: KeyCode::Escape,
            pressed: true,
            repeat: false,
        });
        let shot = PlatformEvent::Input(InputEvent::Key {
            key: KeyCode::F12,
            pressed: true,
            repeat: false,
        });
        assert!(!a.demo_event(&shot), "F12 stays the app's");
        // The list beneath hears nothing while the demo has the screen.
        a.dispatch(UiInput::Nav(NavInput::Back));
        assert!(a.slots.is_some());
        assert!(a.demo_event(&esc));
        assert!(a.demo.is_none() && a.slots.is_some(), "back to the list");
        assert!(a.state.scene == Scene::Menu);
        // A demo that cannot be loaded ends the same way, saying why.
        let (send, receive) = channel();
        send.send(Err("broken".to_string())).unwrap();
        a.demo = Some(Demo::Loading(receive));
        a.advance_demo(0.1);
        assert!(a.demo.is_none());
        let view = a.slots.as_ref().map(SlotScreen::view);
        assert_eq!(view.and_then(|v| v.message), Some("Cannot play: broken"));
    }

    /// T10-166: a pad and a mouse get out of a demo too, and the pad works it by the keys' own ways.
    #[test]
    fn a_pad_and_a_mouse_leave_a_demo_and_the_pads_buttons_are_its_keys() {
        let press = |button| InputEvent::GamepadButton {
            pad: ss2_platform_api::GamepadId(0),
            button,
            pressed: true,
        };
        let right = InputEvent::MouseButton {
            button: MouseButton::Right,
            pressed: true,
        };
        for back in [press(GamepadButton::East), right] {
            let mut a = crate::app::tests::app();
            let (_send, receive) = channel();
            a.demo = Some(Demo::Loading(receive));
            assert!(a.demo_event(&PlatformEvent::Input(press(GamepadButton::South))));
            assert!(a.demo.is_some());
            assert!(a.demo_event(&PlatformEvent::Input(back)));
            assert!(a.demo.is_none());
        }
        let mut controls = Controls::new(60.0);
        let mut push = |button| match pad_key(&press(button)) {
            Some(InputEvent::Key { key, pressed, .. }) => {
                assert!(controls.key(key, pressed), "{button:?}");
                (
                    controls.playback.paused,
                    controls.playback.speed(),
                    controls.camera == CameraMode::Free,
                )
            }
            _ => panic!("{button:?} does nothing"),
        };
        let (paused, speed, _) = push(GamepadButton::South);
        assert!(push(GamepadButton::RightBumper).1 > speed);
        assert_eq!(push(GamepadButton::LeftBumper).1, speed);
        assert!(push(GamepadButton::North).2);
        assert_ne!(push(GamepadButton::South).0, paused);
    }

    #[test]
    fn the_demos_with_a_recording_are_listed_newest_name_first() {
        let install = std::env::temp_dir().join(format!("ss2rs-demos-{}", std::process::id()));
        let folder = FOLDER.iter().fold(install.clone(), |p, f| p.join(f));
        std::fs::create_dir_all(&folder).unwrap();
        for (file, text) in [
            (
                "Demo_0001.nfo",
                "\u{feff}NAME=\"JUNGLE\"\r\nTIMESTAMP=\"Mon\"\r\n",
            ),
            ("Demo_0001.dem", ""),
            ("Demo_0002.nfo", ""),
            ("Demo_0002.dem", ""),
            // No recording beside it.
            ("Demo_0004.nfo", "NAME=\"GONE\""),
        ] {
            std::fs::write(folder.join(file), text).unwrap();
        }
        let listed = demo_list(&install);
        std::fs::remove_dir_all(&install).unwrap();
        let names: Vec<(&str, &str)> = listed
            .iter()
            .map(|e| (e.name.as_str(), e.date.as_str()))
            .collect();
        assert_eq!(names, [("Demo_0002", ""), ("JUNGLE", "Mon")]);
        assert!(listed[1].file.ends_with("Demo_0001.dem"));
    }
}
