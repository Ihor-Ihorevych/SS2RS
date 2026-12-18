//! The Android half of the window loop (T03-006): the `NativeActivity` the entry point (`ss2-android`) hands over.
//!
//! Android starts the program through `android_main(app)`, not `main`, and `winit` needs that `AndroidApp` to build
//! its event loop. The entry point calls [`set_app`] once, then runs the ordinary client; [`crate::window::run`]
//! reads the activity back through [`app`].

use std::sync::OnceLock;

pub use android_activity::AndroidApp;

static APP: OnceLock<AndroidApp> = OnceLock::new();

/// Remember the activity this process runs in. The first call wins; later calls do nothing.
pub fn set_app(app: AndroidApp) {
    let _ = APP.set(app);
}

/// The activity registered with [`set_app`], if any.
pub fn app() -> Option<AndroidApp> {
    APP.get().cloned()
}
