//! Tells the player on a phone what went wrong, and offers to send a report (T03-122): the words and the report come from
//! `ss2_app::report` (tested on a PC), the dialog, the system's record of the last end and the sharing from the Java class
//! `Reports` (`java/`, loaded as `import.rs` loads the importer).
//!
//! The dialog is the phone's own, so it also shows when our graphics are what failed. It is tried in the emulator with every
//! release (`scripts/apk_in_an_emulator.sh`), and has **not been run on a real phone**.
//! Whatever fails here is a line in `adb logcat -s SS2RS` and no dialog; the game starts and ends as it would without.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use android_activity::AndroidApp;
use jni::errors::Result as JniResult;
use jni::objects::{Global, JByteArray, JClass, JObject};
use jni::{Env, JValue, jni_sig, jni_str};
use ss2_app::report::{
    LastEnd, Trouble, dialog_words, last_trouble, log_dir, on_request, this_trouble,
};

use crate::import::{helper, helper_text, load_helper, string_of};
use crate::system_ui::{is_destroyed, with_activity};

/// The class's name as `ClassLoader.loadClass` wants it.
const CLASS: &str = "io.github.ihorihorevych.ss2rs.Reports";

/// How long the app stays after the player chose to send: the system's list of apps opens in this time.
const SEND_TIME: Duration = Duration::from_secs(1);

/// The way to tell the player. Without the Java class or a folder for the log there is none.
pub struct Reporter {
    app: AndroidApp,
    class: Global<JClass<'static>>,
    log_dir: PathBuf,
    phone: String,
}

impl Reporter {
    /// Load the Java class. Call after the app's folders are known.
    pub fn new(app: &AndroidApp) -> Option<Self> {
        let log_dir = log_dir()?;
        let class = with_activity(app, |env, activity| load_helper(env, activity, CLASS)).ok()?;
        let phone = with_activity(app, |env, _| {
            helper_text!(env, &class, "phone", "()Ljava/lang/String;", &[])
        });
        Some(Self {
            app: app.clone(),
            class,
            log_dir,
            phone: phone.ok().flatten().unwrap_or_default(),
        })
    }

    /// Before the game starts: when the last run ended in a fault the player has not been told of, ask whether they want to
    /// report it. The dialog lies over the game, which starts meanwhile.
    pub fn offer_last(&self) {
        let end = with_activity(&self.app, |env, activity| self.last_end(env, activity));
        if let Some(trouble) = last_trouble(&self.log_dir, end.ok().flatten(), &self.phone) {
            self.show(&trouble, "Not now", None);
        }
    }

    /// After a run that failed: say why, and wait for the answer. Nothing else is on the screen.
    pub fn tell_and_wait(&self) {
        self.show(&this_trouble(&self.log_dir, &self.phone), "Close", None);
        while self.showing() && !is_destroyed(&self.app) {
            self.wait(Duration::from_millis(100));
        }
        let until = Instant::now() + SEND_TIME;
        while Instant::now() < until && !is_destroyed(&self.app) {
            self.wait(Duration::from_millis(100));
        }
    }

    /// The player wants to go to the group at `url` (T03-123): ask whether a report shall go out instead. Whether they were asked.
    pub fn ask_about_group(&self, url: &str) -> bool {
        self.show(&on_request(&self.log_dir, &self.phone), "Back", Some(url))
    }

    /// The end of the app's last process by the system's record, when it was a fault.
    fn last_end(&self, env: &mut Env, activity: &JObject) -> JniResult<Option<LastEnd>> {
        let answer = helper_text!(
            env,
            &self.class,
            "lastEnd",
            "(Landroid/content/Context;)Ljava/lang/String;",
            &[JValue::Object(activity)]
        )?;
        // T03-167: a crash may be the graphics driver's.
        ss2_app::driver_watch::note_end(answer.as_deref().unwrap_or_default());
        let Some(mut end) = answer.as_deref().and_then(LastEnd::parse) else {
            return Ok(None);
        };
        let trace = helper!(
            env,
            &self.class,
            "lastTrace",
            "(Landroid/content/Context;)[B",
            &[JValue::Object(activity)]
        )?
        .l()?;
        let trace = env.cast_local::<JByteArray>(trace)?;
        end.trace = env.convert_byte_array(&trace)?;
        Ok(Some(end))
    }

    /// Show the dialog, with a button `close` and one that opens the group when `group` has its address. Whether the call went
    /// through.
    fn show(&self, trouble: &Trouble, close: &str, group: Option<&str>) -> bool {
        let shown = with_activity(&self.app, |env, activity| {
            let message = env.new_string(&trouble.message)?;
            let words = env.new_string(dialog_words(close))?;
            let report = env.new_string(&trouble.report)?;
            let brief = env.new_string(&trouble.brief)?;
            let group = env.new_string(group.unwrap_or_default())?;
            helper!(
                env,
                &self.class,
                "show",
                "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(activity),
                    JValue::Object(&message),
                    JValue::Object(&words),
                    JValue::Object(&report),
                    JValue::Object(&brief),
                    JValue::Object(&group),
                ]
            )?;
            Ok(())
        });
        if let Err(error) = &shown {
            tracing::warn!("the dialog could not be shown: {error}");
        }
        shown.is_ok()
    }

    fn showing(&self) -> bool {
        with_activity(&self.app, |env, _| {
            helper!(env, &self.class, "showing", "()Z", &[])?.z()
        })
        .unwrap_or(false)
    }

    /// Let the system have its answers for `time`: the game's own loop has ended, and an app that does not answer is closed.
    fn wait(&self, time: Duration) {
        self.app.poll_events(Some(time), |_| {});
        ss2_platform::system_ui::answer_input();
    }
}
