//! The `winit` side of display modes (T03-017): list the monitors and their video modes as the
//! plain types of [`ss2_platform_api`], and turn a [`DisplayPlan`] into a `winit` [`Fullscreen`].
//! The choosing itself is pure and tested in `ss2_platform_api::display`.

use ss2_platform_api::{
    DisplayPlan, DisplayRequest, MonitorInfo, ResolvedMode, VideoMode, WindowMode, plan_display_on,
};
use winit::monitor::{MonitorHandle, VideoModeHandle};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Fullscreen;

use crate::translate;

/// A monitor with the `winit` handles needed to act on a plan.
struct Snapshot {
    info: MonitorInfo,
    handle: MonitorHandle,
    /// `video_modes[i]` is the handle of `info.modes[i]`.
    video_modes: Vec<VideoModeHandle>,
}

fn video_mode(mode: &VideoModeHandle) -> VideoMode {
    let size = mode.size();
    VideoMode {
        width: size.width,
        height: size.height,
        refresh_millihertz: mode.refresh_rate_millihertz(),
        bit_depth: mode.bit_depth(),
    }
}

fn snapshot(
    monitors: impl IntoIterator<Item = MonitorHandle>,
    primary: Option<&MonitorHandle>,
) -> Vec<Snapshot> {
    monitors
        .into_iter()
        .map(|handle| {
            let video_modes: Vec<VideoModeHandle> = handle.video_modes().collect();
            let size = handle.size();
            let position = handle.position();
            let info = MonitorInfo {
                name: handle.name().unwrap_or_default(),
                size: (size.width, size.height),
                position: (position.x, position.y),
                scale_factor: translate::sanitize_scale(handle.scale_factor()),
                primary: primary == Some(&handle),
                modes: video_modes.iter().map(video_mode).collect(),
            };
            Snapshot {
                info,
                handle,
                video_modes,
            }
        })
        .collect()
}

/// Whether the desktop of `display` lets a program change a monitor's video mode. Wayland does not: `winit` lists the modes there
/// and then ignores a wish for one, which left the game in its window (T03-162).
pub(crate) fn may_switch_modes(display: &impl HasDisplayHandle) -> bool {
    !display
        .display_handle()
        .is_ok_and(|display| matches!(display.as_raw(), RawDisplayHandle::Wayland(_)))
}

/// `request` without what the desktop cannot do: exclusive fullscreen is borderless where no mode can be switched to.
fn possible(request: &DisplayRequest, may_switch: bool) -> DisplayRequest {
    let mut request = request.clone();
    if request.mode == WindowMode::Exclusive && !may_switch {
        request.mode = WindowMode::Borderless;
    }
    request
}

/// The monitors as plain data (for the options screen: monitor names and resolution lists).
pub fn list_monitors(
    monitors: impl IntoIterator<Item = MonitorHandle>,
    primary: Option<&MonitorHandle>,
) -> Vec<MonitorInfo> {
    snapshot(monitors, primary)
        .into_iter()
        .map(|s| s.info)
        .collect()
}

/// The place of `handle` among `monitors` (the order [`list_monitors`] reports them in).
pub fn position_of(
    monitors: impl IntoIterator<Item = MonitorHandle>,
    handle: &MonitorHandle,
) -> Option<usize> {
    monitors.into_iter().position(|m| &m == handle)
}

/// Plan `request` for the given monitors and return the `winit` fullscreen setting for the
/// plan (`None` = a normal window) together with the plan itself (log its `notes`). `may_switch`: whether the desktop lets a
/// program change the monitor's video mode (Wayland does not).
pub fn resolve_fullscreen(
    monitors: impl IntoIterator<Item = MonitorHandle>,
    primary: Option<&MonitorHandle>,
    may_switch: bool,
    request: &DisplayRequest,
) -> (Option<Fullscreen>, DisplayPlan) {
    resolve_fullscreen_on(monitors, primary, None, may_switch, request)
}

/// [`resolve_fullscreen`] for a window that is on the monitor `here`: a request that names no monitor stays there (`ss2_platform_api::plan_display_on`).
pub fn resolve_fullscreen_on(
    monitors: impl IntoIterator<Item = MonitorHandle>,
    primary: Option<&MonitorHandle>,
    here: Option<&MonitorHandle>,
    may_switch: bool,
    request: &DisplayRequest,
) -> (Option<Fullscreen>, DisplayPlan) {
    let snapshots = snapshot(monitors, primary);
    let infos: Vec<MonitorInfo> = snapshots.iter().map(|s| s.info.clone()).collect();
    let here = here.and_then(|h| snapshots.iter().position(|s| &s.handle == h));
    let mut plan = plan_display_on(&possible(request, may_switch), &infos, here);
    if request.mode == WindowMode::Exclusive && !may_switch {
        plan.notes
            .push("this desktop (Wayland) has no exclusive fullscreen: borderless".to_owned());
    }
    let chosen = plan.monitor.and_then(|i| snapshots.get(i));
    let borderless = || Fullscreen::Borderless(chosen.map(|s| s.handle.clone()));
    let fullscreen = match plan.mode {
        ResolvedMode::Windowed => None,
        ResolvedMode::Borderless => Some(borderless()),
        ResolvedMode::Exclusive(wanted) => Some(
            chosen
                .and_then(|s| {
                    let index = s.info.modes.iter().position(|m| *m == wanted)?;
                    s.video_modes.get(index).cloned().map(Fullscreen::Exclusive)
                })
                .unwrap_or_else(borderless),
        ),
    };
    (fullscreen, plan)
}

/// What part of the monitor's width and height a new window may take. The rest is for the title bar, the window's
/// frame and the task bar, which the monitor's size does not leave out.
const WIDTH_SHARE: f64 = 0.90;
const HEIGHT_SHARE: f64 = 0.85;

/// The logical size to open a window with: `size`, made smaller (keeping its shape) when it would not fit on a monitor of
/// `monitor` physical pixels at `scale`. A window is asked for in logical pixels, so on a 1080p laptop set to 150 % a
/// 1280 by 720 window is 1920 by 1080 pixels and its bottom and title bar are off the screen.
pub(crate) fn fit_to_monitor(size: (u32, u32), scale: f32, monitor: (u32, u32)) -> (u32, u32) {
    let scale = f64::from(scale);
    if size.0 == 0 || size.1 == 0 || monitor.0 == 0 || monitor.1 == 0 || scale <= 0.0 {
        return size;
    }
    let width = f64::from(size.0) * scale;
    let height = f64::from(size.1) * scale;
    let shrink = (f64::from(monitor.0) * WIDTH_SHARE / width)
        .min(f64::from(monitor.1) * HEIGHT_SHARE / height)
        .min(1.0);
    if shrink >= 1.0 {
        return size;
    }
    let logical = |n: u32| ((f64::from(n) * shrink).floor() as u32).max(1);
    (logical(size.0), logical(size.1))
}

#[cfg(test)]
mod tests {
    use super::{DisplayRequest, WindowMode, fit_to_monitor, possible};

    /// T03-162: on Wayland a window that asks for exclusive fullscreen stays a window.
    #[test]
    fn exclusive_is_borderless_where_no_mode_can_be_switched_to() {
        for mode in [
            WindowMode::Windowed,
            WindowMode::Borderless,
            WindowMode::Exclusive,
        ] {
            let request = DisplayRequest {
                mode,
                resolution: Some((1280, 720)),
                ..DisplayRequest::default()
            };
            assert_eq!(possible(&request, true), request);
            let there = possible(&request, false);
            assert_eq!(
                there.mode,
                match mode {
                    WindowMode::Windowed => WindowMode::Windowed,
                    _ => WindowMode::Borderless,
                }
            );
            assert_eq!(there.resolution, request.resolution);
        }
    }

    #[test]
    fn a_window_that_fits_is_left_alone() {
        assert_eq!(fit_to_monitor((1280, 720), 1.0, (1920, 1080)), (1280, 720));
        assert_eq!(fit_to_monitor((1280, 720), 1.5, (3840, 2160)), (1280, 720));
        assert_eq!(fit_to_monitor((1280, 720), 1.25, (1920, 1080)), (1280, 720));
    }

    #[test]
    fn a_1080p_laptop_at_150_percent_gets_a_smaller_window() {
        // 1280 by 720 at 150 % is 1920 by 1080 pixels: the whole screen, and the title bar above it.
        let (w, h) = fit_to_monitor((1280, 720), 1.5, (1920, 1080));
        assert!(f64::from(w) * 1.5 <= 1920.0 * 0.90, "{w}");
        assert!(f64::from(h) * 1.5 <= 1080.0 * 0.85, "{h}");
        assert!((w, h) != (1280, 720));
    }

    #[test]
    fn a_size_asked_in_physical_pixels_as_large_as_the_screen_is_kept_inside_it() {
        // `PlatformWindow::set_display` asks in physical pixels (scale 1): the size the Resolution row lists for a 1080p monitor is the monitor's own,
        // and a window of that size has its bottom, with Apply and Back, under the task bar.
        let (w, h) = fit_to_monitor((1920, 1080), 1.0, (1920, 1080));
        assert!(w <= 1728 && h <= 918, "{w}x{h}");
        assert_eq!(fit_to_monitor((1280, 720), 1.0, (1920, 1080)), (1280, 720));
    }

    #[test]
    fn a_small_screen_keeps_the_shape_of_the_window() {
        let (w, h) = fit_to_monitor((1280, 720), 1.0, (1366, 768));
        assert!(w < 1280 && h < 720, "{w}x{h}");
        let (shape, wanted) = (f64::from(w) / f64::from(h), 1280.0 / 720.0);
        assert!((shape - wanted).abs() < 0.02, "{shape}");
        assert!(f64::from(h) <= 768.0 * 0.85);
    }

    #[test]
    fn nonsense_leaves_the_size_as_it_is() {
        assert_eq!(fit_to_monitor((1280, 720), 0.0, (1920, 1080)), (1280, 720));
        assert_eq!(fit_to_monitor((1280, 720), 1.0, (0, 0)), (1280, 720));
        assert_eq!(fit_to_monitor((0, 720), 1.0, (800, 600)), (0, 720));
    }

    #[test]
    fn a_tiny_monitor_never_gives_an_empty_window() {
        let (w, h) = fit_to_monitor((1280, 720), 4.0, (100, 100));
        assert!(w >= 1 && h >= 1);
    }
}
