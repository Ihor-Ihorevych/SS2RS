//! "Play Demos" (T10-165, the original's `CMSPlayDemo`): the list of the demos of the install, and the chosen one
//! played in the game's window by the demo viewer ([`crate::demo_view_stage`], as `--demo-view` does). Esc goes back.
//!
//! Recording is not done, so there is no folder of demos of our own.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ss2_core::input::NavInput;
use ss2_game::play::PlayInput;
use ss2_platform_api::{InputEvent, KeyCode, LifecycleEvent, MouseButton, PlatformEvent};
use ss2_render::Renderer;
use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};
use ss2_ui::{CANVAS_W, DrawList, TextAlign, TextRun, theme};

use super::App;
use crate::demo_view_model::{CameraMode, Controls};
use crate::demo_view_sim::{self, Loaded};
use crate::demo_view_stage::{Shot, Stage};
use crate::input::nav_for_button;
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
    /// The last picture, for a screenshot.
    shot: Option<Shot>,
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
            let text = String::from_utf8_lossy(&text);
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

impl App {
    /// Show the list of the demos over the menu.
    pub(super) fn open_demos(&mut self) {
        let entries = self.levels.data_folder().map(demo_list).unwrap_or_default();
        self.slots = Some(SlotScreen::new(SlotMode::Demos, entries));
    }

    /// Play the demo at `file`; the list stays beneath, for Esc to return to.
    pub(super) fn play_demo(&mut self, file: &str) {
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
        let Some(mut demo) = self.demo.take() else {
            return;
        };
        // The renderer goes on: the split view's images go back to it.
        if let Demo::Playing(player) = &mut demo
            && let (Some(stage), Some(r)) = (&mut player.stage, self.renderer.as_mut())
        {
            stage.release(r);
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
                        shot: None,
                    })));
                }
                Ok(Err(e)) => self.demo_failed(&e),
                Err(TryRecvError::Disconnected) => self.demo_failed("the loading stopped"),
                Err(TryRecvError::Empty) => {}
            },
            Some(Demo::Playing(player)) => {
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
            _ => false,
        };
        if back {
            self.stop_demo();
            return true;
        }
        let canvas = self.canvas();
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
                list.texts.push(loading_line());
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
        let (Some(stage), Some(shot)) = (&player.stage, &player.shot) else {
            return;
        };
        let saved = stage
            .capture(renderer, shot)
            .and_then(|image| screenshot::save_interactive(dir, &image));
        match saved {
            Ok(path) => tracing::info!(path = %path.display(), "saved screenshot"),
            Err(e) => tracing::warn!("screenshot failed: {e}"),
        }
    }
}

fn loading_line() -> TextRun {
    TextRun {
        pos: ss2_ui::Vec2 {
            x: CANVAS_W / 2.0,
            y: 520.0,
        },
        text: "Loading the demo...  (Esc: back)".into(),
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
    let shot = stage.frame(
        renderer,
        &player.loaded.model,
        &player.controls,
        &input,
        dt,
        size,
    )?;
    stage.present(renderer, &shot)?;
    player.shot = Some(shot);
    Ok(())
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
