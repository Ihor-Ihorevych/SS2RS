//! Android's half of the game-data import (T03-007, `docs/ANDROID.md`): the system's folder picker and the document tree the
//! player picked, as an `ss2_import::Backend` and `SourceTree`.
//!
//! The work is done by a small Java class (`java/io/github/ihorihorevych/ss2rs/Importer.java`) because the app has no Java code
//! of its own and `NativeActivity` cannot receive the picker's result: `build.rs` compiles the class to a DEX, which is
//! embedded here and loaded with `InMemoryDexClassLoader`. This file only calls its static methods through JNI and reads their
//! plain-text answers (`ss2_import::saf`, tested on a PC).
//!
//! **None of it has been run on a device.** The Java class is compiled against `android.jar` (so the framework calls are
//! type-checked) and this file against `jni`, but what the providers answer is unknown. Every failure becomes a message on
//! the import screen and a line in the log (`adb logcat -s SS2RS`); nothing here panics.

use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};

use android_activity::AndroidApp;
use jni::errors::Result as JniResult;
use jni::objects::{Global, JByteArray, JClass, JObject, JString};
use jni::{Env, JValue, JValueOwned, jni_sig, jni_str};
use ss2_import::saf::{PickAnswer, parse_listing, parse_pick, parse_root};
use ss2_import::tree::skip_by_reading;
use ss2_import::{Backend, ImportError, PickState, SourceEntry, SourceTree};

use crate::system_ui::with_activity;

/// The Java helper, compiled by `build.rs` (empty when the build had no Java tools and `SS2_NO_JAVA` was set).
const DEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ss2_import.dex"));

/// The helper's class name as `ClassLoader.loadClass` wants it.
const HELPER_CLASS: &str = "io.github.ihorihorevych.ss2rs.Importer";

/// The size of the Java buffer a file is read through, in bytes.
const READ_CHUNK: usize = 1 << 20;

/// Call a static method of the helper class `$class` (a `&Global<JClass>`).
macro_rules! helper {
    ($env:expr, $class:expr, $name:literal, $sig:literal, $args:expr) => {
        $env.call_static_method($class, jni_str!($name), jni_sig!($sig), $args)
    };
}
pub(crate) use helper;

/// Call a static method of the helper that returns a `String` (or null) and read it.
macro_rules! helper_text {
    ($env:expr, $class:expr, $name:literal, $sig:literal, $args:expr) => {{
        let value = helper!($env, $class, $name, $sig, $args)?;
        string_of($env, value)
    }};
}
pub(crate) use helper_text;

/// The string a method returned, `None` for null.
pub(crate) fn string_of(env: &mut Env, value: JValueOwned) -> JniResult<Option<String>> {
    let object = value.l()?;
    if object.is_null() {
        return Ok(None);
    }
    let string = env.cast_local::<JString>(object)?;
    Ok(Some(string.try_to_string(env)?))
}

/// Load the class `name` from the embedded DEX.
pub(crate) fn load_helper(
    env: &mut Env,
    activity: &JObject,
    name: &str,
) -> JniResult<Global<JClass<'static>>> {
    let bytes = env.byte_array_from_slice(DEX)?;
    let buffer = env
        .call_static_method(
            jni_str!("java/nio/ByteBuffer"),
            jni_str!("wrap"),
            jni_sig!("([B)Ljava/nio/ByteBuffer;"),
            &[JValue::Object(&bytes)],
        )?
        .l()?;
    let parent = env
        .call_method(
            activity,
            jni_str!("getClassLoader"),
            jni_sig!("()Ljava/lang/ClassLoader;"),
            &[],
        )?
        .l()?;
    let loader = env.new_object(
        jni_str!("dalvik/system/InMemoryDexClassLoader"),
        jni_sig!("(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V"),
        &[JValue::Object(&buffer), JValue::Object(&parent)],
    )?;
    let name = env.new_string(name)?;
    let class = env
        .call_method(
            &loader,
            jni_str!("loadClass"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
            &[JValue::Object(&name)],
        )?
        .l()?;
    let class = env.cast_local::<JClass>(class)?;
    env.new_global_ref(&class)
}

/// The loaded helper and the activity it works for.
struct Shared {
    app: AndroidApp,
    class: Global<JClass<'static>>,
}

impl Shared {
    /// Run `f` on this thread with the JNI environment, the activity and the helper class.
    fn call<T>(
        &self,
        f: impl FnOnce(&mut Env, &JObject, &Global<JClass<'static>>) -> JniResult<T>,
    ) -> JniResult<T> {
        with_activity(&self.app, |env, activity| f(env, activity, &self.class))
    }

    /// A call that answers with text.
    fn text(
        &self,
        f: impl FnOnce(&mut Env, &JObject, &Global<JClass<'static>>) -> JniResult<Option<String>>,
    ) -> Result<String, String> {
        self.call(f)
            .map(Option::unwrap_or_default)
            .map_err(|e| e.to_string())
    }

    fn last_error(&self) -> String {
        self.text(|env, _, class| {
            helper_text!(env, class, "lastError", "()Ljava/lang/String;", &[])
        })
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown error".into())
    }
}

/// A folder the player picked, as a source tree.
struct SafTree {
    shared: Arc<Shared>,
    tree: String,
    root_id: String,
    label: String,
}

impl SafTree {
    /// Open the tree `uri`: asks the provider for the root, which fails when the grant is gone.
    fn open(shared: Arc<Shared>, uri: String) -> Result<Self, String> {
        let answer = shared.text(|env, activity, class| {
            let tree = env.new_string(&uri)?;
            helper_text!(
                env,
                class,
                "rootInfo",
                "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(activity), JValue::Object(&tree)]
            )
        })?;
        let (root_id, label) = parse_root(&answer)?;
        Ok(Self {
            shared,
            tree: uri,
            root_id,
            label,
        })
    }
}

/// The part of a document id after the last `/` or `:`, for a message.
fn short_name(id: &str) -> String {
    id.rsplit(['/', ':']).next().unwrap_or(id).to_owned()
}

impl SourceTree for SafTree {
    fn root(&self) -> String {
        self.root_id.clone()
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError> {
        let unreadable = |reason: String| ImportError::Unreadable {
            what: short_name(dir),
            reason,
        };
        let answer = self
            .shared
            .text(|env, activity, class| {
                let tree = env.new_string(&self.tree)?;
                let parent = env.new_string(dir)?;
                helper_text!(
                    env,
                    class,
                    "list",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[
                        JValue::Object(activity),
                        JValue::Object(&tree),
                        JValue::Object(&parent)
                    ]
                )
            })
            .map_err(unreadable)?;
        parse_listing(&answer).map_err(unreadable)
    }

    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
        Ok(Box::new(self.open_reader(id)?))
    }

    fn open_at(&self, id: &str, offset: u64) -> Result<Box<dyn Read + Send>, ImportError> {
        let mut reader = self.open_reader(id)?;
        let left = offset.saturating_sub(reader.skip(offset));
        skip_by_reading(&mut reader, left).map_err(|e| ImportError::Source {
            file: short_name(id),
            reason: e.to_string(),
        })?;
        Ok(Box::new(reader))
    }
}

impl SafTree {
    /// Open the document `id` at its start.
    fn open_reader(&self, id: &str) -> Result<SafReader, ImportError> {
        let source_error = |reason: String| ImportError::Source {
            file: short_name(id),
            reason,
        };
        let opened = self
            .shared
            .call(|env, activity, class| {
                let tree = env.new_string(&self.tree)?;
                let document = env.new_string(id)?;
                let handle = helper!(
                    env,
                    class,
                    "open",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)J",
                    &[
                        JValue::Object(activity),
                        JValue::Object(&tree),
                        JValue::Object(&document)
                    ]
                )?
                .j()?;
                if handle < 0 {
                    return Ok(None);
                }
                let buffer = env.new_byte_array(READ_CHUNK)?;
                let buffer = env.new_global_ref(&buffer)?;
                Ok(Some((handle, buffer)))
            })
            .map_err(|e| source_error(e.to_string()))?;
        match opened {
            Some((handle, buffer)) => Ok(SafReader {
                shared: self.shared.clone(),
                handle,
                buffer,
            }),
            None => Err(source_error(self.shared.last_error())),
        }
    }
}

/// An open document, read through the helper's stream a chunk at a time.
struct SafReader {
    shared: Arc<Shared>,
    handle: i64,
    buffer: Global<JByteArray<'static>>,
}

impl SafReader {
    /// Jump over `count` bytes as far as the stream can: how many it did.
    fn skip(&mut self, count: u64) -> u64 {
        let mut done = 0;
        while done < count {
            let want = i64::try_from(count - done).unwrap_or(i64::MAX);
            let jumped = self
                .shared
                .call(|env, _activity, class| {
                    helper!(
                        env,
                        class,
                        "skip",
                        "(JJ)J",
                        &[JValue::Long(self.handle), JValue::Long(want)]
                    )?
                    .j()
                })
                .unwrap_or(0);
            match u64::try_from(jumped) {
                Ok(n) if n > 0 => done += n,
                _ => break,
            }
        }
        done
    }
}

impl Read for SafReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let max = i32::try_from(out.len().min(READ_CHUNK)).unwrap_or(i32::MAX);
        let count = self
            .shared
            .call(|env, _activity, class| {
                let array: &JObject = self.buffer.as_ref();
                let n = helper!(
                    env,
                    class,
                    "read",
                    "(J[BI)I",
                    &[
                        JValue::Long(self.handle),
                        JValue::Object(array),
                        JValue::Int(max)
                    ]
                )?
                .i()?;
                if n > 0 {
                    let mut bytes = vec![0i8; n as usize];
                    self.buffer.get_region(env, 0, &mut bytes)?;
                    for (to, from) in out.iter_mut().zip(&bytes) {
                        *to = *from as u8;
                    }
                }
                Ok(n)
            })
            .map_err(io::Error::other)?;
        match count {
            n if n > 0 => Ok(n as usize),
            -1 => Ok(0),
            _ => Err(io::Error::other(self.shared.last_error())),
        }
    }
}

impl Drop for SafReader {
    fn drop(&mut self) {
        let handle = self.handle;
        let _ = self.shared.call(|env, _activity, class| {
            helper!(env, class, "close", "(J)V", &[JValue::Long(handle)])?;
            Ok(())
        });
    }
}

/// The folder picker of Android, for `ss2_import::backend::set_backend`.
pub struct AndroidBackend {
    app: AndroidApp,
    shared: Mutex<Option<Arc<Shared>>>,
}

impl AndroidBackend {
    /// A backend for the activity `app`; the Java helper is loaded on first use.
    pub fn new(app: AndroidApp) -> Self {
        Self {
            app,
            shared: Mutex::new(None),
        }
    }

    /// The loaded helper, loading it now if needed.
    fn shared(&self) -> Result<Arc<Shared>, String> {
        let mut slot = self
            .shared
            .lock()
            .map_err(|_| "the folder helper is locked".to_owned())?;
        if let Some(shared) = &*slot {
            return Ok(shared.clone());
        }
        if DEX.is_empty() {
            return Err(
                "this build has no folder picker (it was built without the Java helper)".into(),
            );
        }
        let class = with_activity(&self.app, |env, activity| {
            load_helper(env, activity, HELPER_CLASS)
        })
        .map_err(|e| {
            tracing::warn!("the folder helper could not be loaded: {e}");
            format!("the folder helper could not be loaded: {e}")
        })?;
        let shared = Arc::new(Shared {
            app: self.app.clone(),
            class,
        });
        *slot = Some(shared.clone());
        Ok(shared)
    }
}

impl Backend for AndroidBackend {
    fn start_pick(&self) -> Result<(), String> {
        let shared = self.shared()?;
        let answer = shared.text(|env, activity, class| {
            helper_text!(
                env,
                class,
                "startPick",
                "(Landroid/app/Activity;)Ljava/lang/String;",
                &[JValue::Object(activity)]
            )
        })?;
        if answer.is_empty() {
            Ok(())
        } else {
            Err(answer)
        }
    }

    fn poll_pick(&self) -> PickState {
        let shared = match self.shared() {
            Ok(shared) => shared,
            Err(reason) => return PickState::Failed(reason),
        };
        let answer = match shared.text(|env, _activity, class| {
            helper_text!(env, class, "pollPick", "()Ljava/lang/String;", &[])
        }) {
            Ok(answer) => answer,
            Err(reason) => return PickState::Failed(reason),
        };
        match parse_pick(&answer) {
            PickAnswer::Idle => PickState::Idle,
            PickAnswer::Waiting => PickState::Waiting,
            PickAnswer::Cancelled => PickState::Cancelled,
            PickAnswer::Failed(reason) => PickState::Failed(reason),
            PickAnswer::Picked(uri) => match SafTree::open(shared, uri) {
                Ok(tree) => PickState::Picked(Arc::new(tree)),
                Err(reason) => PickState::Failed(reason),
            },
        }
    }

    fn remembered(&self) -> Option<Arc<dyn SourceTree>> {
        let shared = self.shared().ok()?;
        let uri = shared
            .text(|env, activity, class| {
                helper_text!(
                    env,
                    class,
                    "persistedTree",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(activity)]
                )
            })
            .ok()
            .filter(|uri| !uri.is_empty())?;
        match SafTree::open(shared, uri) {
            Ok(tree) => Some(Arc::new(tree)),
            Err(reason) => {
                tracing::info!("the folder picked before cannot be read any more: {reason}");
                None
            }
        }
    }

    fn all_files_access(&self) -> Option<bool> {
        // A helper that cannot load answers "not allowed": the screen then offers the picker as before.
        let shared = self.shared().ok()?;
        // T03-165: nothing to ask for on Android 10, so the screen offers the picker alone.
        let to_ask_for = shared
            .call(|env, _, class| helper!(env, class, "hasAllFilesPermission", "()Z", &[])?.z())
            .unwrap_or(true);
        if !to_ask_for {
            return None;
        }
        shared
            .call(|env, activity, class| {
                helper!(
                    env,
                    class,
                    "hasAllFilesAccess",
                    "(Landroid/content/Context;)Z",
                    &[JValue::Object(activity)]
                )?
                .z()
            })
            .map_err(|e| tracing::warn!("the storage permission could not be read: {e}"))
            .ok()
            .or(Some(false))
    }

    fn request_all_files_access(&self) -> Result<(), String> {
        let shared = self.shared()?;
        let answer = shared.text(|env, activity, class| {
            helper_text!(
                env,
                class,
                "requestAllFilesAccess",
                "(Landroid/app/Activity;)Ljava/lang/String;",
                &[JValue::Object(activity)]
            )
        })?;
        if answer.is_empty() {
            Ok(())
        } else {
            Err(answer)
        }
    }

    fn free_space(&self, dir: &Path) -> Option<u64> {
        let shared = self.shared().ok()?;
        let free = shared
            .call(|env, _activity, class| {
                let path = env.new_string(dir.to_string_lossy())?;
                helper!(
                    env,
                    class,
                    "freeSpace",
                    "(Ljava/lang/String;)J",
                    &[JValue::Object(&path)]
                )?
                .j()
            })
            .ok()?;
        u64::try_from(free).ok()
    }
}
