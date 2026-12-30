//! ss2-platform — window, input, lifecycle and platform paths (track T03)

#[cfg(target_os = "android")]
pub mod android;
pub mod awake;
pub mod clipboard;
pub mod dialog;
pub mod display;
pub mod gamepad;
pub mod input;
pub mod link;
pub mod local_time;
pub mod locale;
pub mod nav;
mod raw_mouse;
mod shown;
pub mod system_ui;
pub mod touch;
pub mod touch_controls;
pub mod touch_edit;
pub mod touch_menu;
pub mod touch_preset;
pub mod translate;
pub mod window;
#[cfg(any(test, all(unix, not(target_os = "android"))))]
mod zone_file;
