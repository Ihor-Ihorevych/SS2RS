//! Android's half of `ss2_platform::system_ui` (T03-008): immersive full-screen mode and the display cut-out's safe
//! insets, through JNI calls on the activity.
//!
//! `NativeActivity` has no Java code of ours, so this talks to the framework's own classes (`Window`, `View`,
//! `WindowInsets`) by name. Changes to the window go through [`AndroidApp::run_on_java_main_thread`] because views
//! belong to the Java UI thread; the insets are only read. **None of it has been run on a device**: every call
//! reports a failure in the log (`adb logcat -s SS2RS`) and is otherwise ignored, so the worst case is a game with
//! the system bars showing and no safe margin.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use android_activity::input::{InputEvent, Keycode};
use android_activity::{AndroidApp, InputStatus};
use jni::errors::Result as JniResult;
use jni::objects::{JObject, JString};
use jni::{Env, JValue, jni_sig, jni_str};
use ss2_platform::system_ui::{SafeInsets, SystemUi};

/// `View.SYSTEM_UI_FLAG_*`: stable layout, laid out behind the navigation bar and the status bar, both hidden, and
/// "sticky immersive" (a swipe from the edge shows the bars for a moment, then they hide again). The flags are
/// deprecated since Android 11 but still honoured on every version up to the one we target, and they are the only
/// way that also works on Android 8 to 10.
const IMMERSIVE_FLAGS: i32 = 0x0100 | 0x0200 | 0x0400 | 0x0002 | 0x0004 | 0x1000;

/// `WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES` (Android 9): the picture runs under the
/// notch on the short edges, which are the left and right ones in landscape. The insets keep the HUD out of it.
const CUTOUT_SHORT_EDGES: i32 = 1;

/// The first Android version with display cut-outs.
const CUTOUT_API: i32 = 28;

/// How long an answer about the insets is kept before the system is asked again.
const INSETS_TTL: Duration = Duration::from_millis(500);

/// The registered [`SystemUi`] of the activity.
pub struct AndroidSystemUi {
    app: AndroidApp,
    insets: Mutex<Option<(Instant, SafeInsets)>>,
}

impl AndroidSystemUi {
    pub fn new(app: AndroidApp) -> Self {
        Self {
            app,
            insets: Mutex::new(None),
        }
    }
}

/// Run `f` on the current thread with the JNI environment and the activity.
pub(crate) fn with_activity<T>(
    app: &AndroidApp,
    f: impl FnOnce(&mut Env, &JObject) -> JniResult<T>,
) -> JniResult<T> {
    // SAFETY: `android-activity` hands out the process's `JavaVM` pointer, valid for the life of the process.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        let raw: jni::sys::jobject = app.activity_as_ptr().cast();
        // SAFETY: the activity reference is a global one that `android-activity` keeps alive, and this wrapper does
        // not own (and so never deletes) it.
        let activity = unsafe { env.as_cast_raw::<JObject>(&raw)? };
        f(env, &activity)
    })
}

/// The activity's decor view.
fn decor_view<'a>(env: &mut Env<'a>, activity: &JObject) -> JniResult<JObject<'a>> {
    let window = env
        .call_method(
            activity,
            jni_str!("getWindow"),
            jni_sig!("()Landroid/view/Window;"),
            &[],
        )?
        .l()?;
    env.call_method(
        &window,
        jni_str!("getDecorView"),
        jni_sig!("()Landroid/view/View;"),
        &[],
    )?
    .l()
}

/// Hide the bars, and let the picture run under the cut-out.
fn go_immersive(env: &mut Env, activity: &JObject) -> JniResult<()> {
    let window = env
        .call_method(
            activity,
            jni_str!("getWindow"),
            jni_sig!("()Landroid/view/Window;"),
            &[],
        )?
        .l()?;
    if AndroidApp::sdk_version() >= CUTOUT_API {
        let params = env
            .call_method(
                &window,
                jni_str!("getAttributes"),
                jni_sig!("()Landroid/view/WindowManager$LayoutParams;"),
                &[],
            )?
            .l()?;
        env.set_field(
            &params,
            jni_str!("layoutInDisplayCutoutMode"),
            jni_sig!("I"),
            JValue::Int(CUTOUT_SHORT_EDGES),
        )?;
        env.call_method(
            &window,
            jni_str!("setAttributes"),
            jni_sig!("(Landroid/view/WindowManager$LayoutParams;)V"),
            &[JValue::Object(&params)],
        )?;
    }
    let decor = decor_view(env, activity)?;
    env.call_method(
        &decor,
        jni_str!("setSystemUiVisibility"),
        jni_sig!("(I)V"),
        &[JValue::Int(IMMERSIVE_FLAGS)],
    )?;
    Ok(())
}

/// One side of the cut-out's safe insets, in pixels.
fn cutout_side(env: &mut Env, cutout: &JObject, name: &jni::strings::JNIStr) -> JniResult<f32> {
    Ok(env.call_method(cutout, name, jni_sig!("()I"), &[])?.i()? as f32)
}

/// The display cut-out's safe insets of the window now (zero without a cut-out, before the window has insets, and
/// before Android 9).
fn read_insets(env: &mut Env, activity: &JObject) -> JniResult<SafeInsets> {
    if AndroidApp::sdk_version() < CUTOUT_API {
        return Ok(SafeInsets::ZERO);
    }
    let decor = decor_view(env, activity)?;
    let window_insets = env
        .call_method(
            &decor,
            jni_str!("getRootWindowInsets"),
            jni_sig!("()Landroid/view/WindowInsets;"),
            &[],
        )?
        .l()?;
    if window_insets.is_null() {
        return Ok(SafeInsets::ZERO);
    }
    let cutout = env
        .call_method(
            &window_insets,
            jni_str!("getDisplayCutout"),
            jni_sig!("()Landroid/view/DisplayCutout;"),
            &[],
        )?
        .l()?;
    if cutout.is_null() {
        return Ok(SafeInsets::ZERO);
    }
    Ok(SafeInsets {
        left: cutout_side(env, &cutout, jni_str!("getSafeInsetLeft"))?,
        top: cutout_side(env, &cutout, jni_str!("getSafeInsetTop"))?,
        right: cutout_side(env, &cutout, jni_str!("getSafeInsetRight"))?,
        bottom: cutout_side(env, &cutout, jni_str!("getSafeInsetBottom"))?,
    })
}

/// The text of the clipboard's first item (T08-086). Android lets only the app in front read it.
fn read_clipboard(env: &mut Env, activity: &JObject) -> JniResult<Option<String>> {
    let service = env.new_string("clipboard")?;
    let manager = env
        .call_method(
            activity,
            jni_str!("getSystemService"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
            &[JValue::Object(&service)],
        )?
        .l()?;
    let clip = env
        .call_method(
            &manager,
            jni_str!("getPrimaryClip"),
            jni_sig!("()Landroid/content/ClipData;"),
            &[],
        )?
        .l()?;
    if clip.is_null() {
        return Ok(None);
    }
    // A clip always has at least one item.
    let item = env
        .call_method(
            &clip,
            jni_str!("getItemAt"),
            jni_sig!("(I)Landroid/content/ClipData$Item;"),
            &[JValue::Int(0)],
        )?
        .l()?;
    let chars = env
        .call_method(
            &item,
            jni_str!("coerceToText"),
            jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;"),
            &[JValue::Object(activity)],
        )?
        .l()?;
    if chars.is_null() {
        return Ok(None);
    }
    let text = env
        .call_method(
            &chars,
            jni_str!("toString"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    let text = env.cast_local::<JString>(text)?;
    Ok(Some(text.try_to_string(env)?))
}

/// Whether the activity is being destroyed or has been.
fn destroyed(env: &mut Env, activity: &JObject) -> JniResult<bool> {
    env.call_method(activity, jni_str!("isDestroyed"), jni_sig!("()Z"), &[])?
        .z()
}

/// End the activity and then this process (T03-097). A process of ours cannot take a second activity: `winit` makes one
/// event loop in a process's life, and the client's globals belong to the first. Android would keep the process and
/// open the app in it the next time.
pub fn end_process(app: &AndroidApp) {
    let ended = with_activity(app, |env, activity| {
        // The system takes the activity off its list before this returns, so it does not start it again when the
        // process goes.
        env.call_method(activity, jni_str!("finish"), jni_sig!("()V"), &[])?;
        let process = env.find_class(jni_str!("android/os/Process"))?;
        let pid = env
            .call_static_method(&process, jni_str!("myPid"), jni_sig!("()I"), &[])?
            .i()?;
        env.call_static_method(
            &process,
            jni_str!("killProcess"),
            jni_sig!("(I)V"),
            &[JValue::Int(pid)],
        )?;
        Ok(())
    });
    if let Err(error) = ended {
        tracing::warn!("the process was not ended by the system: {error}");
        std::process::exit(0);
    }
}

impl SystemUi for AndroidSystemUi {
    fn is_gone(&self) -> bool {
        with_activity(&self.app, destroyed).unwrap_or(false)
    }

    fn enter_immersive(&self) {
        let app = self.app.clone();
        self.app.run_on_java_main_thread(Box::new({
            let app = app.clone();
            move || {
                if let Err(error) = with_activity(&app, go_immersive) {
                    tracing::warn!("immersive mode was not entered: {error}");
                }
            }
        }));
        // The window may have a different cut-out now (a turn from one landscape to the other).
        if let Ok(mut cached) = self.insets.lock() {
            *cached = None;
        }
    }

    fn safe_insets(&self) -> SafeInsets {
        let now = Instant::now();
        let Ok(mut cached) = self.insets.lock() else {
            return SafeInsets::ZERO;
        };
        if let Some((at, insets)) = *cached
            && now.duration_since(at) < INSETS_TTL
        {
            return insets;
        }
        let insets = with_activity(&self.app, read_insets).unwrap_or_else(|error| {
            tracing::warn!("the safe insets were not read: {error}");
            SafeInsets::ZERO
        });
        *cached = Some((now, insets));
        insets
    }

    fn answer_input(&self) -> usize {
        // The event loop holds no iterator while it calls the app, so the queue is free here; it is an error, and
        // nothing is done, if that ever changes.
        let Ok(mut events) = self.app.input_events_iter() else {
            return 0;
        };
        let mut answered = 0;
        while events.next(|event| match event {
            // The volume keys stay the system's, as in the event loop.
            InputEvent::KeyEvent(key)
                if matches!(
                    key.key_code(),
                    Keycode::VolumeUp | Keycode::VolumeDown | Keycode::VolumeMute
                ) =>
            {
                InputStatus::Unhandled
            }
            _ => InputStatus::Handled,
        }) {
            answered += 1;
        }
        answered
    }

    fn clipboard_text(&self) -> Option<String> {
        with_activity(&self.app, read_clipboard).unwrap_or_else(|error| {
            tracing::warn!("the clipboard was not read: {error}");
            None
        })
    }
}
