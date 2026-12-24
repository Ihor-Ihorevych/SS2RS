//! `ss2-app --demo-view <file.dem>` (T11-019): watch an original demo in our engine's window, and compare it with
//! what our simulation does.
//!
//! The window shows the demo's level from the original player's eyes, with every enemy and NPC the original's
//! server recorded drawn at its recorded position and heading (real models where the parameter file resolves,
//! boxes otherwise), and our own puppets, simulated the way `--demo-compare` does and tinted blue, beside them. A
//! text overlay gives the time, the enemies alive on each side, the players' health and armour and the weapons the
//! original player held; keys pause, change the speed (x0.25, x1, x4) and scrub, the scrub bar can be clicked or
//! dragged, F12 saves a screenshot and F switches to the free-fly camera ([`crate::demo_view_model`]).
//!
//! V goes through the views: both sides overlaid, side by side (the original's half and ours, one camera), the
//! original's alone and ours alone.
//!
//! With `--screenshot <png>` nothing opens: the moments given with `--at` are rendered offscreen (one file each; a
//! list gets the time added to the name) and the program ends.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ss2_game::play::PlayInput;
use ss2_platform::window::{PlatformApp, PlatformWindow, WindowConfig};
use ss2_platform_api::{
    AppControl, AppHandler, FrameInfo, InputEvent, KeyCode, LifecycleEvent, MouseButton,
    PlatformEvent, UserDirs,
};
use ss2_render::Renderer;

use crate::demo_view_model::{CameraMode, Controls, View};
use crate::demo_view_sim::{self, Loaded};
use crate::demo_view_stage::Stage;
use crate::level_session::data_dir;
use crate::play_input::PlayControls;
use crate::screenshot::{save_interactive, save_png};

/// What `--demo-view` was asked to do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DemoViewArgs {
    /// The demo file.
    pub demo: PathBuf,
    /// The moments to show (seconds from the recording's start): where the window starts, or the screenshots.
    pub at: Vec<f64>,
    /// Render these offscreen instead of opening a window.
    pub screenshot: Option<PathBuf>,
    /// The screenshots' size.
    pub size: (u32, u32),
    /// The game folder (`--data`, else `SS2_DATA_DIR`).
    pub data: Option<PathBuf>,
    /// Watch from this many units behind the original player instead of from its eyes.
    pub chase: f32,
    /// How the two sides are shown to start with (`--view`).
    pub view: View,
    /// Close the window after this many frames (automated checks).
    pub frames: Option<u32>,
}

/// The file a screenshot of moment `at` goes to: `out` itself for a single moment, else `out` with the time added
/// to its name (`sheet.png` at 12.5 s: `sheet-12.5s.png`).
pub(crate) fn screenshot_path(out: &Path, at: f64, several: bool) -> PathBuf {
    if !several {
        return out.to_path_buf();
    }
    let stem = out
        .file_stem()
        .map_or_else(|| "demo".to_string(), |s| s.to_string_lossy().into_owned());
    let ext = out
        .extension()
        .map_or_else(|| "png".to_string(), |e| e.to_string_lossy().into_owned());
    out.with_file_name(format!("{stem}-{at}s.{ext}"))
}

/// Run `--demo-view`.
///
/// # Errors
/// When the demo, the game data, the GPU or an output file fails; the message says which.
pub(crate) fn run(args: &DemoViewArgs) -> Result<(), String> {
    let data = data_dir(args.data.as_deref())?;
    let started = std::time::Instant::now();
    let mut loaded = demo_view_sim::load(&args.demo, &data)?;
    tracing::info!(
        ms = started.elapsed().as_millis(),
        entities = loaded.model.ghosts.len(),
        "demo viewer: both sides recorded"
    );
    match &args.screenshot {
        Some(out) => screenshots(&mut loaded, args, out),
        None => window(loaded, args),
    }
}

/// Render each of `args.at` offscreen into `out`.
fn screenshots(loaded: &mut Loaded, args: &DemoViewArgs, out: &Path) -> Result<(), String> {
    let mut renderer = Renderer::new_offscreen(args.size).map_err(|e| e.to_string())?;
    let mut stage = Stage::build(&mut renderer, loaded)?;
    stage.chase = args.chase;
    let moments = if args.at.is_empty() {
        vec![0.0]
    } else {
        args.at.clone()
    };
    for &at in &moments {
        let mut controls = Controls::new(loaded.model.duration);
        controls.playback.seek(at);
        controls.playback.paused = true;
        controls.set_view(args.view);
        let shot = stage.frame(
            &mut renderer,
            &loaded.model,
            &controls,
            &PlayInput::default(),
            0.0,
            args.size,
        )?;
        let image = stage.capture(&mut renderer, &shot)?;
        let path = screenshot_path(out, at, moments.len() > 1);
        save_png(&path, &image)?;
        tracing::info!(at, path = %path.display(), "demo view saved");
    }
    Ok(())
}

/// Where F12 puts its pictures: the game's own screenshot folder.
fn screenshot_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let paths = crate::diagnostics::paths_for(
        &ss2_core::cli::LaunchOptions::default(),
        exe.parent()?,
        UserDirs::detect().ok(),
    );
    Some(paths.ok()?.save_dir.join("screenshots"))
}

/// Open the window and play the demo.
fn window(loaded: Loaded, args: &DemoViewArgs) -> Result<(), String> {
    let mut controls = Controls::new(loaded.model.duration);
    if let Some(&at) = args.at.first() {
        controls.playback.seek(at);
    }
    controls.set_view(args.view);
    let mut app = DemoViewApp {
        loaded,
        controls,
        play: PlayControls::default(),
        renderer: None,
        stage: None,
        window: None,
        chase: args.chase,
        frames_left: args.frames,
        exit: false,
        failure: None,
        size: args.size,
        capture: false,
    };
    let config = WindowConfig {
        title: format!("SS2RS demo viewer: {}", app.loaded.model.name),
        ..WindowConfig::default()
    };
    ss2_platform::window::run(&config, &mut app).map_err(|e| e.to_string())?;
    match app.failure {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

struct DemoViewApp {
    loaded: Loaded,
    controls: Controls,
    play: PlayControls,
    renderer: Option<Renderer>,
    stage: Option<Stage>,
    window: Option<PlatformWindow>,
    chase: f32,
    frames_left: Option<u32>,
    exit: bool,
    failure: Option<String>,
    size: (u32, u32),
    /// F12 was pressed: save the next frame.
    capture: bool,
}

impl DemoViewApp {
    fn control(&self) -> AppControl {
        if self.exit {
            AppControl::Exit
        } else {
            AppControl::Continue
        }
    }

    fn fail(&mut self, message: String) {
        self.failure = Some(message);
        self.exit = true;
    }

    /// The mouse looks only while the free camera flies.
    fn capture_cursor(&self) {
        if let Some(w) = &self.window
            && let Err(e) = w.set_cursor_captured(self.controls.camera == CameraMode::Free)
        {
            tracing::debug!("cursor capture: {e}");
        }
    }
}

impl AppHandler for DemoViewApp {
    fn event(&mut self, event: PlatformEvent) -> AppControl {
        match event {
            PlatformEvent::Lifecycle(LifecycleEvent::CloseRequested) => self.exit = true,
            PlatformEvent::Lifecycle(LifecycleEvent::FocusChanged(false)) => {
                self.play.release_all();
                self.controls.dragging = false;
            }
            PlatformEvent::Lifecycle(
                LifecycleEvent::Resized { width, height }
                | LifecycleEvent::SurfaceReady(ss2_platform_api::SurfaceInfo {
                    width, height, ..
                }),
            ) => {
                self.size = (width, height);
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(width, height);
                }
            }
            PlatformEvent::Input(InputEvent::Key {
                key: KeyCode::Escape,
                pressed: true,
                ..
            }) => self.exit = true,
            PlatformEvent::Input(InputEvent::Key {
                key: KeyCode::F12,
                pressed: true,
                repeat,
            }) => self.capture |= !repeat,
            PlatformEvent::Input(input) => {
                match input {
                    InputEvent::CursorMoved { x, y } => {
                        let size = self.window.as_ref().map_or(self.size, PlatformWindow::size);
                        if let Some(canvas) = crate::window_canvas(size.0, size.1) {
                            let at = canvas.to_canvas(ss2_ui::Vec2 { x, y });
                            self.controls.pointer_moved(at.x, at.y);
                        }
                    }
                    InputEvent::MouseButton {
                        button: MouseButton::Left,
                        pressed,
                    } => self.controls.pointer_button(pressed),
                    _ => {}
                }
                if let InputEvent::Key {
                    key,
                    pressed,
                    repeat,
                } = input
                {
                    // Held arrows keep scrubbing; the toggles act once per press.
                    let repeats = matches!(
                        key,
                        KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Comma | KeyCode::Period
                    );
                    if (!repeat || repeats) && self.controls.key(key, pressed) {
                        if key == KeyCode::F {
                            self.capture_cursor();
                        }
                        return self.control();
                    }
                }
                self.play.on_event(&input);
            }
            _ => {}
        }
        self.control()
    }

    fn frame(&mut self, frame: &FrameInfo) -> AppControl {
        let dt = frame
            .delta
            .as_secs_f32()
            .min(Duration::from_millis(250).as_secs_f32());
        if !self.controls.dragging {
            self.controls.playback.advance(dt);
        }
        let input = self.play.frame(dt);
        if let (Some(renderer), Some(stage)) = (self.renderer.as_mut(), self.stage.as_mut()) {
            let size = self.window.as_ref().map_or(self.size, PlatformWindow::size);
            let result = stage
                .frame(
                    renderer,
                    &self.loaded.model,
                    &self.controls,
                    &input,
                    dt,
                    size,
                )
                .and_then(|shot| {
                    stage.present(renderer, &shot)?;
                    Ok(shot)
                });
            if std::mem::take(&mut self.capture)
                && let Ok(shot) = &result
            {
                let saved = stage.capture(renderer, shot).and_then(|image| {
                    let dir = screenshot_dir().ok_or("no screenshot folder is available")?;
                    save_interactive(&dir, &image)
                });
                match saved {
                    Ok(path) => tracing::warn!(path = %path.display(), "saved screenshot"),
                    Err(e) => tracing::warn!("screenshot failed: {e}"),
                }
            }
            if let Err(message) = result {
                self.fail(message);
                return self.control();
            }
        }
        if let Some(left) = self.frames_left.as_mut() {
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.exit = true;
            }
        }
        self.control()
    }
}

impl PlatformApp for DemoViewApp {
    fn window_ready(&mut self, window: &PlatformWindow) -> Result<(), String> {
        if self.renderer.is_none() {
            let mut renderer = Renderer::new_windowed(
                Box::new(window.display_handle()),
                window.window().clone(),
                window.size(),
                true,
            )
            .map_err(|e| format!("cannot start the renderer: {e}"))?;
            let mut stage = Stage::build(&mut renderer, &mut self.loaded)?;
            stage.chase = self.chase;
            self.stage = Some(stage);
            self.renderer = Some(renderer);
        }
        self.window = Some(window.clone());
        Ok(())
    }

    fn window_lost(&mut self) {
        // The GPU handles die with the renderer: the viewer ends rather than rebuilding its stage.
        self.stage = None;
        self.renderer = None;
        self.window = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_screenshots_get_their_time_in_the_name() {
        let out = Path::new("renders/sheet.png");
        assert_eq!(screenshot_path(out, 12.5, false), out);
        assert_eq!(
            screenshot_path(out, 12.5, true),
            Path::new("renders/sheet-12.5s.png")
        );
        assert_eq!(
            screenshot_path(Path::new("a"), 3.0, true),
            Path::new("a-3s.png")
        );
    }
}
