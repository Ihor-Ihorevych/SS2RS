//! Android's half of `ss2_platform::system_ui` (T03-008): immersive full-screen mode and the display cut-out's safe
//! insets, through JNI calls on the activity.
//!
//! `NativeActivity` has no Java code of ours, so this talks to the framework's own classes (`Window`, `View`,
//! `WindowInsets`) by name. Changes to the window go through [`AndroidApp::run_on_java_main_thread`] because views
//! belong to the Java UI thread; the insets are only read. **None of it has been run on a device**: every call
//! reports a failure in the log (`adb logcat -s SS2RS`) and is otherwise ignored, so the worst case is a game with
//! the system bars showing and no safe margin.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use android_activity::input::{InputEvent, Keycode};
use android_activity::{AndroidApp, InputStatus};
use jni::errors::Result as JniResult;
use jni::objects::{JFloatArray, JIntArray, JObject, JString};
use jni::{Env, JValue, jni_sig, jni_str};
use ss2_platform::gamepad::PadMake;
use ss2_platform::gamepad::android_pads::{PadDevice, describe_axes, is_pad_source, layout_of};
use ss2_platform::system_ui::{SafeInsets, SystemUi, edge_swipe_strips, refresh_for};

use crate::report::Reporter;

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

/// The first Android version with `View.setSystemGestureExclusionRects` (Android 10, which also brought the Back swipe).
const GESTURE_EXCLUSION_API: i32 = 29;

/// `WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON`: a film, a talk or a wait for the others is no reason to go dark,
/// and nobody touches the screen who plays with a gamepad. Taken back while the game stands untouched (T03-168).
const KEEP_SCREEN_ON: i32 = 0x80;

/// The `MotionEvent.AXIS_*` numbers a pad is asked about: X, Y, Z, RX, RY, RZ, the hat, throttle, rudder, wheel and the triggers
/// under both of their names. What a pad has of them says where its right stick and its triggers are.
const AXES_ASKED: [i32; 15] = [0, 1, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23];

/// `HapticFeedbackConstants.VIRTUAL_KEY`: the tick of a key that is drawn on the screen. `View.performHapticFeedback(int)`, called without
/// flags, follows the player's own setting for touch vibration (it does nothing when that is off) and needs no permission (T03-073).
const VIRTUAL_KEY: i32 = 1;

/// How long the same warning about the pads is kept from being written again.
const PADS_WARN_EVERY: Duration = Duration::from_secs(60);

/// How long an answer about the insets is kept before the system is asked again.
const INSETS_TTL: Duration = Duration::from_millis(500);

/// The registered [`SystemUi`] of the activity.
pub struct AndroidSystemUi {
    app: AndroidApp,
    /// The dialog with a report (T03-123); `None` when its Java class could not be loaded.
    reporter: Option<Arc<Reporter>>,
    insets: Mutex<Option<(Instant, SafeInsets)>>,
    /// The numbers of all input devices at the last look, and the gamepads among them.
    pads: Mutex<(Vec<i32>, Vec<PadDevice>)>,
    /// The last warning that the pads were not read, and when it was written.
    pads_warned: Mutex<Option<(String, Instant)>>,
    /// What the system was last told about its edge swipes (on, width, height), so that it is told again only when that changes.
    edge_swipes: Mutex<Option<(bool, u32, u32)>>,
    /// The screen was last let go dark (T03-168); `enter_immersive` keeps it on again.
    screen_let_go: Mutex<bool>,
    /// The system refused a tick: it was said once, and none is asked for again.
    tick_refused: Arc<AtomicBool>,
}

impl AndroidSystemUi {
    pub fn new(app: AndroidApp, reporter: Option<Arc<Reporter>>) -> Self {
        Self {
            app,
            reporter,
            insets: Mutex::new(None),
            pads: Mutex::default(),
            pads_warned: Mutex::new(None),
            edge_swipes: Mutex::new(None),
            screen_let_go: Mutex::new(false),
            tick_refused: Arc::new(AtomicBool::new(false)),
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

/// The tick under the finger: the decor view's `performHapticFeedback`. Whether the system gave one (`false` when the player has
/// switched touch vibration off, which is no failure).
fn tick(env: &mut Env, activity: &JObject) -> JniResult<bool> {
    let decor = decor_view(env, activity)?;
    env.call_method(
        &decor,
        jni_str!("performHapticFeedback"),
        jni_sig!("(I)Z"),
        &[JValue::Int(VIRTUAL_KEY)],
    )?
    .z()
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
    env.call_method(
        &window,
        jni_str!("addFlags"),
        jni_sig!("(I)V"),
        &[JValue::Int(KEEP_SCREEN_ON)],
    )?;
    let decor = decor_view(env, activity)?;
    env.call_method(
        &decor,
        jni_str!("setSystemUiVisibility"),
        jni_sig!("(I)V"),
        &[JValue::Int(IMMERSIVE_FLAGS)],
    )?;
    Ok(())
}

/// Keep the screen on while the window shows, or leave it to the phone's own time. On the UI thread.
fn set_screen_on(env: &mut Env, activity: &JObject, on: bool) -> JniResult<()> {
    let window = env
        .call_method(
            activity,
            jni_str!("getWindow"),
            jni_sig!("()Landroid/view/Window;"),
            &[],
        )?
        .l()?;
    let flag = [JValue::Int(KEEP_SCREEN_ON)];
    if on {
        env.call_method(&window, jni_str!("addFlags"), jni_sig!("(I)V"), &flag)?;
    } else {
        env.call_method(&window, jni_str!("clearFlags"), jni_sig!("(I)V"), &flag)?;
    }
    Ok(())
}

/// Take the system's edge swipes off the lower 200 dp of the left and right edges of the decor view, or give them back
/// (`wide` and `high` are the window's pixels; `on == false` sets no rectangle). On the UI thread, from Android 10.
fn set_edge_exclusion(
    env: &mut Env,
    activity: &JObject,
    on: bool,
    wide: i32,
    high: i32,
) -> JniResult<()> {
    if AndroidApp::sdk_version() < GESTURE_EXCLUSION_API {
        return Ok(());
    }
    let decor = decor_view(env, activity)?;
    let list = env.new_object(jni_str!("java/util/ArrayList"), jni_sig!("()V"), &[])?;
    if on {
        let resources = env
            .call_method(
                activity,
                jni_str!("getResources"),
                jni_sig!("()Landroid/content/res/Resources;"),
                &[],
            )?
            .l()?;
        let metrics = env
            .call_method(
                &resources,
                jni_str!("getDisplayMetrics"),
                jni_sig!("()Landroid/util/DisplayMetrics;"),
                &[],
            )?
            .l()?;
        let density = env
            .get_field(&metrics, jni_str!("density"), jni_sig!("F"))?
            .f()?;
        for (left, top, right, bottom) in edge_swipe_strips(density, wide, high) {
            let rect = env.new_object(
                jni_str!("android/graphics/Rect"),
                jni_sig!("(IIII)V"),
                &[
                    JValue::Int(left),
                    JValue::Int(top),
                    JValue::Int(right),
                    JValue::Int(bottom),
                ],
            )?;
            env.call_method(
                &list,
                jni_str!("add"),
                jni_sig!("(Ljava/lang/Object;)Z"),
                &[JValue::Object(&rect)],
            )?;
        }
    }
    env.call_method(
        &decor,
        jni_str!("setSystemGestureExclusionRects"),
        jni_sig!("(Ljava/util/List;)V"),
        &[JValue::Object(&list)],
    )?;
    Ok(())
}

/// The screen the activity is on.
fn display<'a>(env: &mut Env<'a>, activity: &JObject) -> JniResult<JObject<'a>> {
    let manager = env
        .call_method(
            activity,
            jni_str!("getWindowManager"),
            jni_sig!("()Landroid/view/WindowManager;"),
            &[],
        )?
        .l()?;
    env.call_method(
        &manager,
        jni_str!("getDefaultDisplay"),
        jni_sig!("()Landroid/view/Display;"),
        &[],
    )?
    .l()
}

/// Ask for the refresh rate that suits `limit` frames a second while our window is in front (T03-129).
fn prefer_rate(env: &mut Env, activity: &JObject, limit: u32) -> JniResult<()> {
    let display = display(env, activity)?;
    let rates = env
        .call_method(
            &display,
            jni_str!("getSupportedRefreshRates"),
            jni_sig!("()[F"),
            &[],
        )?
        .l()?;
    let rates = env.cast_local::<JFloatArray>(rates)?;
    let mut offered = vec![0.0; rates.len(env)?];
    rates.get_region(env, 0, &mut offered)?;
    let wanted = refresh_for(limit, &offered);
    let window = env
        .call_method(
            activity,
            jni_str!("getWindow"),
            jni_sig!("()Landroid/view/Window;"),
            &[],
        )?
        .l()?;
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
        jni_str!("preferredRefreshRate"),
        jni_sig!("F"),
        JValue::Float(wanted.unwrap_or(0.0)),
    )?;
    env.call_method(
        &window,
        jni_str!("setAttributes"),
        jni_sig!("(Landroid/view/WindowManager$LayoutParams;)V"),
        &[JValue::Object(&params)],
    )?;
    tracing::info!(
        "the screen has the refresh rates {offered:?}; for a limit of {limit} frames a second it is asked for {wanted:?}"
    );
    Ok(())
}

/// The screen's refresh rate now.
fn read_rate(env: &mut Env, activity: &JObject) -> JniResult<f32> {
    let display = display(env, activity)?;
    env.call_method(&display, jni_str!("getRefreshRate"), jni_sig!("()F"), &[])?
        .f()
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

/// Show `url` in the app the player has for it (T10-171): `Intent.ACTION_VIEW`, which the system answers with the browser or, for a
/// Telegram address, with Telegram. An error when no app takes it (`ActivityNotFoundException`).
fn view_link(env: &mut Env, activity: &JObject, url: &str) -> JniResult<()> {
    let text = env.new_string(url)?;
    let uri = env
        .call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&text)],
        )?
        .l()?;
    let action = env.new_string("android.intent.action.VIEW")?;
    let intent = env.new_object(
        jni_str!("android/content/Intent"),
        jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
        &[JValue::Object(&action), JValue::Object(&uri)],
    )?;
    env.call_method(
        activity,
        jni_str!("startActivity"),
        jni_sig!("(Landroid/content/Intent;)V"),
        &[JValue::Object(&intent)],
    )?;
    Ok(())
}

/// Where `url` leads (T12-029): one HEAD request with Java's own `HttpURLConnection`, which does not follow the redirect. Empty when the
/// page leads nowhere.
fn read_redirect(env: &mut Env, url: &str) -> JniResult<String> {
    /// The longest wait for a connection and for the answer, each, in milliseconds.
    const PATIENCE: i32 = 15_000;
    let text = env.new_string(url)?;
    let address = env.new_object(
        jni_str!("java/net/URL"),
        jni_sig!("(Ljava/lang/String;)V"),
        &[JValue::Object(&text)],
    )?;
    let connection = env
        .call_method(
            &address,
            jni_str!("openConnection"),
            jni_sig!("()Ljava/net/URLConnection;"),
            &[],
        )?
        .l()?;
    env.call_method(
        &connection,
        jni_str!("setInstanceFollowRedirects"),
        jni_sig!("(Z)V"),
        &[JValue::Bool(false)],
    )?;
    env.call_method(
        &connection,
        jni_str!("setConnectTimeout"),
        jni_sig!("(I)V"),
        &[JValue::Int(PATIENCE)],
    )?;
    env.call_method(
        &connection,
        jni_str!("setReadTimeout"),
        jni_sig!("(I)V"),
        &[JValue::Int(PATIENCE)],
    )?;
    let head = env.new_string("HEAD")?;
    env.call_method(
        &connection,
        jni_str!("setRequestMethod"),
        jni_sig!("(Ljava/lang/String;)V"),
        &[JValue::Object(&head)],
    )?;
    let name = env.new_string("Location")?;
    let place = env
        .call_method(
            &connection,
            jni_str!("getHeaderField"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
            &[JValue::Object(&name)],
        )?
        .l()?;
    env.call_method(&connection, jni_str!("disconnect"), jni_sig!("()V"), &[])?;
    if place.is_null() {
        return Ok(String::new());
    }
    let place = env.cast_local::<JString>(place)?;
    place.try_to_string(env)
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

/// The tag of the language the player has set, `ru-RU` (T10-175): Java's default locale, which the system sets when it starts the app.
/// (`AndroidApp::config` has the language too, but ends the program over one with three letters.)
fn read_language(env: &mut Env) -> JniResult<String> {
    let locale = env
        .call_static_method(
            jni_str!("java/util/Locale"),
            jni_str!("getDefault"),
            jni_sig!("()Ljava/util/Locale;"),
            &[],
        )?
        .l()?;
    let tag = env
        .call_method(
            &locale,
            jni_str!("toLanguageTag"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    env.cast_local::<JString>(tag)?.try_to_string(env)
}

/// The milliseconds to add to UTC in the player's time zone at `millis` after 1970 (T10-175).
fn read_utc_offset(env: &mut Env, millis: i64) -> JniResult<i32> {
    let zone = env
        .call_static_method(
            jni_str!("java/util/TimeZone"),
            jni_str!("getDefault"),
            jni_sig!("()Ljava/util/TimeZone;"),
            &[],
        )?
        .l()?;
    env.call_method(
        &zone,
        jni_str!("getOffset"),
        jni_sig!("(J)I"),
        &[JValue::Long(millis)],
    )?
    .i()
}

/// The gamepads among the input devices (T03-111). `known` is the answer of the last time and stays while the devices do.
fn read_pads(env: &mut Env, known: &mut (Vec<i32>, Vec<PadDevice>)) -> JniResult<()> {
    let class = env.find_class(jni_str!("android/view/InputDevice"))?;
    let ids = env
        .call_static_method(&class, jni_str!("getDeviceIds"), jni_sig!("()[I"), &[])?
        .l()?;
    let ids = env.cast_local::<JIntArray>(ids)?;
    let mut now = vec![0; ids.len(env)?];
    ids.get_region(env, 0, &mut now)?;
    if now == known.0 {
        return Ok(());
    }
    let mut pads = Vec::new();
    let mut devices = Vec::new();
    for &id in &now {
        let device = env
            .call_static_method(
                &class,
                jni_str!("getDevice"),
                jni_sig!("(I)Landroid/view/InputDevice;"),
                &[JValue::Int(id)],
            )?
            .l()?;
        // One that went since the list was made.
        if device.is_null() {
            continue;
        }
        let sources = env
            .call_method(&device, jni_str!("getSources"), jni_sig!("()I"), &[])?
            .i()?;
        let name = env
            .call_method(
                &device,
                jni_str!("getName"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        let name = env.cast_local::<JString>(name)?.try_to_string(env)?;
        if !is_pad_source(sources as u32) {
            devices.push(format!("{id} {name:?} sources {sources:#x}"));
            continue;
        }
        // The axes it has: where its right stick and its triggers are is worked out from them.
        let mut axes = Vec::new();
        for axis in AXES_ASKED {
            let range = env
                .call_method(
                    &device,
                    jni_str!("getMotionRange"),
                    jni_sig!("(I)Landroid/view/InputDevice$MotionRange;"),
                    &[JValue::Int(axis)],
                )?
                .l()?;
            if !range.is_null() {
                axes.push(axis);
            }
        }
        let vendor = env
            .call_method(&device, jni_str!("getVendorId"), jni_sig!("()I"), &[])?
            .i()?;
        let (layout, analog_triggers) = layout_of(&axes);
        tracing::info!(
            "gamepad {id}: {name} (sources {sources:#x}, analog triggers: {analog_triggers}, layout: {}, axes: {})",
            layout.name(),
            describe_axes(&axes)
        );
        pads.push(PadDevice {
            id,
            analog_triggers,
            layout,
            make: PadMake::of(u16::try_from(vendor).ok(), &name),
        });
    }
    // Said once for each change of the devices (this is only reached when they changed).
    if pads.is_empty() {
        tracing::info!(
            "pad scan: no pad among {} input devices: {}",
            now.len(),
            devices.join("; ")
        );
    }
    *known = (now, pads);
    Ok(())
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
    ss2_app::finish_the_log();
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

/// Whether the system has destroyed the activity.
pub(crate) fn is_destroyed(app: &AndroidApp) -> bool {
    with_activity(app, destroyed).unwrap_or(false)
}

impl SystemUi for AndroidSystemUi {
    fn is_gone(&self) -> bool {
        is_destroyed(&self.app)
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
        // And the system may have dropped what it was told about its swipes with the old window.
        if let Ok(mut told) = self.edge_swipes.lock() {
            *told = None;
        }
        if let Ok(mut let_go) = self.screen_let_go.lock() {
            *let_go = false;
        }
    }

    fn keep_screen_on(&self, on: bool) {
        let Ok(mut let_go) = self.screen_let_go.lock() else {
            return;
        };
        if *let_go != on {
            return;
        }
        *let_go = !on;
        let app = self.app.clone();
        self.app.run_on_java_main_thread(Box::new({
            let app = app.clone();
            move || {
                if let Err(error) =
                    with_activity(&app, |env, activity| set_screen_on(env, activity, on))
                {
                    tracing::warn!("the screen's rest was not set: {error}");
                }
            }
        }));
    }

    fn keep_edge_swipes(&self, on: bool, width: u32, height: u32) {
        let Ok(mut told) = self.edge_swipes.lock() else {
            return;
        };
        // No need to tell the system the same thing again.
        let now = (on, if on { width } else { 0 }, if on { height } else { 0 });
        if *told == Some(now) {
            return;
        }
        *told = Some(now);
        let app = self.app.clone();
        let (wide, high) = (
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
        );
        self.app.run_on_java_main_thread(Box::new({
            let app = app.clone();
            move || {
                if let Err(error) = with_activity(&app, |env, activity| {
                    set_edge_exclusion(env, activity, on, wide, high)
                }) {
                    tracing::warn!("the edge swipes were not kept off: {error}");
                }
            }
        }));
    }

    fn haptic_tick(&self) {
        if self.tick_refused.load(Ordering::Relaxed) {
            return;
        }
        // Views belong to the Java UI thread, and the frame does not wait for it.
        let refused = Arc::clone(&self.tick_refused);
        self.app.run_on_java_main_thread(Box::new({
            let app = self.app.clone();
            move || {
                if let Err(error) = with_activity(&app, tick)
                    && !refused.swap(true, Ordering::Relaxed)
                {
                    tracing::warn!("the system refused a tick for a touch button: {error}; none is asked for again");
                }
            }
        }));
    }

    fn prefer_frame_rate(&self, limit: u32) {
        let app = self.app.clone();
        self.app.run_on_java_main_thread(Box::new({
            let app = app.clone();
            move || {
                if let Err(error) =
                    with_activity(&app, |env, activity| prefer_rate(env, activity, limit))
                {
                    tracing::warn!("no refresh rate was asked for: {error}");
                }
            }
        }));
    }

    fn refresh_rate(&self) -> Option<f32> {
        with_activity(&self.app, read_rate)
            .inspect_err(|error| tracing::warn!("the refresh rate was not read: {error}"))
            .ok()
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

    fn pads(&self) -> Option<Vec<PadDevice>> {
        let mut known = self.pads.lock().ok()?;
        if let Err(error) = with_activity(&self.app, |env, _| read_pads(env, &mut known)) {
            // Asked every second: said again only when it is another error, or after a minute.
            let error = error.to_string();
            let mut warned = self.pads_warned.lock().ok()?;
            let again = warned
                .as_ref()
                .is_none_or(|(said, at)| *said != error || at.elapsed() >= PADS_WARN_EVERY);
            if again {
                tracing::warn!("the gamepads were not read: {error}");
                *warned = Some((error, Instant::now()));
            }
            return None;
        }
        if let Ok(mut warned) = self.pads_warned.lock() {
            *warned = None;
        }
        Some(known.1.clone())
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

    fn open_link(&self, url: &str) -> bool {
        with_activity(&self.app, |env, activity| view_link(env, activity, url))
            .inspect_err(|error| tracing::warn!("the link was not opened: {error}"))
            .is_ok()
    }

    fn ask_about_group(&self, url: &str) -> bool {
        self.reporter
            .as_ref()
            .is_some_and(|reporter| reporter.ask_about_group(url))
    }

    fn redirect_of(&self, url: &str) -> Option<String> {
        with_activity(&self.app, |env, _| read_redirect(env, url))
            .inspect_err(|error| tracing::info!("no answer from {url}: {error}"))
            .ok()
    }

    fn language(&self) -> Option<String> {
        with_activity(&self.app, |env, _| read_language(env))
            .inspect_err(|error| tracing::warn!("the phone's language was not read: {error}"))
            .ok()
    }

    fn utc_offset_seconds(&self, at: SystemTime) -> Option<i32> {
        let millis = at.duration_since(UNIX_EPOCH).ok()?.as_millis();
        let millis = i64::try_from(millis).ok()?;
        with_activity(&self.app, |env, _| read_utc_offset(env, millis))
            .inspect_err(|error| tracing::warn!("the phone's time zone was not read: {error}"))
            .ok()
            .map(|offset| offset / 1000)
    }

    fn clipboard_text(&self) -> Option<String> {
        with_activity(&self.app, read_clipboard).unwrap_or_else(|error| {
            tracing::warn!("the clipboard was not read: {error}");
            None
        })
    }
}
