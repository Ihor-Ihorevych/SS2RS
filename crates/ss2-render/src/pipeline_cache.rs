//! The pipeline cache kept on disk between runs (T05-008).
//!
//! On Vulkan the driver compiles every pipeline when it is built, and wgpu can hand out what the driver learned
//! (`wgpu::PipelineCache::get_data`) so that a later run starts from it. This module is the safe half: the file
//! format with its own header, the checks that run **before any byte reaches wgpu**, and the reading and writing of
//! the file. The one `unsafe` call that creates the cache sits in [`crate::pipeline_cache_open`], and takes only a
//! [`Checked`], which only [`decode`] can make.
//!
//! PC drivers mostly keep such a cache themselves; wgpu's documentation says that on Android they leave it to the
//! application.
//!
//! A missing, damaged, foreign, old or oversized file is never an error for the game: it is ignored (the cache starts
//! empty) and written anew after the pipelines are built. DX12, Metal and GL have no such cache in wgpu, so there
//! nothing here runs and nothing is written.
//!
//! File layout, all numbers little-endian:
//!
//! | bytes | meaning |
//! |---|---|
//! | 8 | magic `SS2PLCH\0` |
//! | 4 | format version of this file (not wgpu's) |
//! | 2 + n | adapter key (`wgpu::util::pipeline_cache_key`) |
//! | 2 + n | driver string (driver name and its info) |
//! | 8 | length of the payload |
//! | 8 | checksum of the payload |
//! | rest | payload: exactly what `PipelineCache::get_data` returned |

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};

/// The first bytes of the file.
const MAGIC: [u8; 8] = *b"SS2PLCH\0";
/// The version of this file's layout; a file of another version is ignored.
const FORMAT_VERSION: u32 = 1;
/// The most a cache file may hold, header included. A driver's cache of this game is well under a few MiB; a file
/// larger than this is not ours and is not read.
pub(crate) const MAX_FILE_BYTES: usize = 64 << 20;
/// How often the game may end while the driver works with the cache before this version does without one on this driver, counted
/// from the last time a kept file proved itself. More than once, since a player whose phone goes out behind the first loading
/// screen looks the same.
const MOST_FAILURES: u32 = 3;
/// The longest key or driver string a header may name.
const MAX_TEXT: usize = 256;

/// Who a cache is for: the adapter class, the driver and this version of the game. A cache of another identity is not
/// used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CacheIdentity {
    /// `wgpu::util::pipeline_cache_key`: vendor and device, and the file's name.
    pub key: String,
    /// Our version, the driver's name and its own version line. A cache only grows (nothing can take what an older
    /// version's shaders left out of it), so every version begins its own.
    pub driver: String,
}

impl CacheIdentity {
    /// The identity of `info`, or `None` where wgpu keeps no pipeline cache (anything but Vulkan).
    pub(crate) fn of(info: &wgpu::AdapterInfo) -> Option<Self> {
        let key = wgpu::util::pipeline_cache_key(info)?;
        let driver = format!(
            "{}|{}|{}",
            env!("CARGO_PKG_VERSION"),
            info.driver,
            info.driver_info
        );
        Some(Self { key, driver })
    }

    /// The file name of this identity's cache. The key is made of letters, digits and underscores by wgpu; anything
    /// else is replaced so that it cannot name a folder.
    fn file_name(&self) -> String {
        let safe: String = self
            .key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        format!("{safe}.bin")
    }
}

/// Why a file was not used. Only for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rejected {
    /// Nothing in the file.
    Empty,
    /// Larger than [`MAX_FILE_BYTES`].
    TooBig,
    /// Ends before the header or the payload does.
    Truncated,
    /// More bytes than the header says.
    Extended,
    /// Does not start with our magic: not our file.
    NotOurs,
    /// Another format version.
    Version,
    /// Written for another adapter.
    Adapter,
    /// Written under another driver, or another version of it.
    Driver,
    /// The payload is not what was written.
    Checksum,
}

/// A payload that passed every check of [`decode`]: the bytes of one `get_data`, as this program wrote them for this
/// adapter and driver, unchanged since. Only [`decode`] makes one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Checked<'a> {
    payload: &'a [u8],
}

impl<'a> Checked<'a> {
    /// The bytes to give to wgpu.
    pub(crate) fn bytes(self) -> &'a [u8] {
        self.payload
    }
}

/// The checksum of a payload: a damage check (a cut-off or overwritten file), not protection against somebody who
/// edits the file on purpose. Eight bytes at a time.
pub(crate) fn checksum(data: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ data.len() as u64;
    let (words, rest) = data.as_chunks::<8>();
    for word in words {
        hash = (hash ^ u64::from_le_bytes(*word)).wrapping_mul(PRIME);
        hash ^= hash >> 29;
    }
    for &byte in rest {
        hash = (hash ^ u64::from(byte)).wrapping_mul(PRIME);
    }
    hash ^ (hash >> 32)
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    let bytes = &text.as_bytes()[..text.len().min(MAX_TEXT)];
    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// The file for `payload` (the bytes of one `PipelineCache::get_data`) under `identity`.
pub(crate) fn encode(identity: &CacheIdentity, payload: &[u8]) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(payload.len() + 64 + identity.key.len() + identity.driver.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    put_text(&mut out, &identity.key);
    put_text(&mut out, &identity.driver);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&checksum(payload).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// A reader over the header.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.rest.len() < n {
            return None;
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Some(head)
    }

    fn u64(&mut self) -> Option<u64> {
        let bytes: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(bytes))
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let len = self.take(2)?;
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        if len > MAX_TEXT {
            return None;
        }
        self.take(len)
    }
}

/// Check a file against `identity` and give back its payload. Nothing is trusted before it is checked: the size, the
/// magic, the format version, the adapter key, the driver, the length and the checksum, in that order.
pub(crate) fn decode<'a>(
    identity: &CacheIdentity,
    file: &'a [u8],
) -> Result<Checked<'a>, Rejected> {
    if file.is_empty() {
        return Err(Rejected::Empty);
    }
    if file.len() > MAX_FILE_BYTES {
        return Err(Rejected::TooBig);
    }
    let mut cursor = Cursor { rest: file };
    let magic = cursor.take(MAGIC.len()).ok_or(Rejected::Truncated)?;
    if magic != MAGIC {
        return Err(Rejected::NotOurs);
    }
    let version = cursor.take(4).ok_or(Rejected::Truncated)?;
    if version != FORMAT_VERSION.to_le_bytes() {
        return Err(Rejected::Version);
    }
    let key = cursor.text().ok_or(Rejected::Truncated)?;
    if *key != identity.key.as_bytes()[..identity.key.len().min(MAX_TEXT)] {
        return Err(Rejected::Adapter);
    }
    let driver = cursor.text().ok_or(Rejected::Truncated)?;
    if *driver != identity.driver.as_bytes()[..identity.driver.len().min(MAX_TEXT)] {
        return Err(Rejected::Driver);
    }
    let length = cursor.u64().ok_or(Rejected::Truncated)?;
    let expected = cursor.u64().ok_or(Rejected::Truncated)?;
    let payload = cursor.rest;
    let length = usize::try_from(length).map_err(|_| Rejected::Extended)?;
    if payload.len() < length {
        return Err(Rejected::Truncated);
    }
    if payload.len() > length {
        return Err(Rejected::Extended);
    }
    if checksum(payload) != expected {
        return Err(Rejected::Checksum);
    }
    Ok(Checked { payload })
}

/// Read the file at `path` if it is not larger than [`MAX_FILE_BYTES`]. `None` for a file that is not there or cannot
/// be read; a file that is too large is read only as far as to see that (the check then says `TooBig`).
fn read_limited(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut out = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// Where the file of one identity lies, and the other name it has while it is on trial.
///
/// A driver may crash over a cache that is whole in every way we can check. The game would then crash at every start, and
/// nothing a player does in it could mend that. So a file is renamed while pipelines are made with it, at the start and
/// behind the first loading screen, and has its name back when they are and the driver has given back what it learned:
/// after a crash there is no file under that name, and the next start begins without one. In the menu it has its name, for
/// that is where an app is closed. A driver that crashes without a file as well, or over every new one, would still end the
/// game at every start or every other one: after [`MOST_FAILURES`] this version goes without a cache (T03-133). They are
/// forgotten when a game got through all its pipelines with a file from before; one that began without says nothing about
/// such a driver.
struct Shelf {
    path: PathBuf,
}

impl Shelf {
    fn on_trial(&self) -> PathBuf {
        self.path.with_extension("trying")
    }

    fn failures(&self) -> PathBuf {
        self.path.with_extension("failed")
    }

    /// When the last run ended while its file was on trial, that file is thrown away and the failure is noted. How many
    /// there were for `driver`.
    fn count_failures(&self, driver: &str) -> u32 {
        let noted = std::fs::read_to_string(self.failures()).unwrap_or_default();
        let before = (noted.split_once('\n'))
            .filter(|(_, whose)| *whose == driver)
            .and_then(|(count, _)| count.parse::<u32>().ok())
            .unwrap_or(0);
        if std::fs::remove_file(self.on_trial()).is_err() {
            return before;
        }
        let now = before.saturating_add(1);
        if let Err(e) = std::fs::write(self.failures(), format!("{now}\n{driver}")) {
            tracing::debug!("the failure of the pipeline cache is not noted: {e}");
        }
        now
    }

    /// A file from before has proved itself with this driver.
    fn forget_failures(&self) {
        let _ = std::fs::remove_file(self.failures());
    }

    /// Whatever ends the game from now on is noticed by the next start: the file has another name, and without one there
    /// is an empty file of that name.
    fn begin_trial(&self) -> std::io::Result<()> {
        match std::fs::rename(&self.path, self.on_trial()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = self.path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(self.on_trial(), [])
            }
            done => done,
        }
    }

    fn end_trial(&self) -> std::io::Result<()> {
        let tried = self.on_trial();
        if std::fs::metadata(&tried)?.len() == 0 {
            return std::fs::remove_file(&tried);
        }
        std::fs::rename(tried, &self.path)
    }

    /// `file` is the newest: it replaces the one on trial.
    fn put(&self, file: &[u8]) -> std::io::Result<()> {
        write_replacing(&self.path, file)?;
        let _ = std::fs::remove_file(self.on_trial());
        Ok(())
    }
}

/// The caches in use and the devices they belong to: a pipeline is made in one place (`guarded.rs`), which knows the
/// device only.
static IN_USE: Mutex<Vec<(wgpu::Device, Weak<Inner>)>> = Mutex::new(Vec::new());

fn in_use() -> MutexGuard<'static, Vec<(wgpu::Device, Weak<Inner>)>> {
    IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The cache of `device`, when it has one.
pub(crate) fn of(device: &wgpu::Device) -> Option<PipelineStore> {
    let inner = in_use()
        .iter()
        .find(|(d, _)| d == device)
        .and_then(|(_, inner)| inner.upgrade())?;
    Some(PipelineStore { inner })
}

/// The pipeline cache of one device and where it is kept. Cloning shares it.
#[derive(Clone)]
pub(crate) struct PipelineStore {
    inner: Arc<Inner>,
}

struct Inner {
    cache: wgpu::PipelineCache,
    identity: CacheIdentity,
    shelf: Shelf,
    /// How many pipelines were made since the cache was last written.
    made: AtomicU32,
    /// The checksum of what the file holds, so that an unchanged cache is not written again. Held while writing.
    on_disk: Mutex<Option<u64>>,
    /// Whether the cache was started from a file.
    loaded: bool,
    /// Whether the file is on trial now.
    on_trial: AtomicBool,
    /// Whether pipelines are being made behind a loading screen: the trial goes on until they are all made.
    loading: AtomicBool,
    /// Whether every pipeline was made with it once: there is nothing left to try.
    proven: AtomicBool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The game was closed, or the driver's device is made anew: neither is a crash of the driver.
        if !std::thread::panicking() {
            self.end_trial();
        }
        let gone: Vec<_> = {
            let mut all = in_use();
            let (gone, kept) = all.drain(..).partition(|(_, i)| i.strong_count() == 0);
            *all = kept;
            gone
        };
        // The devices go after the lock: a device's end may drop more.
        drop(gone);
    }
}

impl PipelineStore {
    /// Open the cache of `device` kept in `dir`: the file is read and checked, and the wgpu cache is made from what
    /// passed. From then on every pipeline of `device` is made with it ([`of`]). `None` (nothing is cached) when the
    /// device lacks the feature or the backend has no pipeline cache.
    pub(crate) fn open(
        device: &wgpu::Device,
        info: &wgpu::AdapterInfo,
        dir: &Path,
    ) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let identity = CacheIdentity::of(info)?;
        let shelf = Shelf {
            path: dir.join(identity.file_name()),
        };
        let failures = shelf.count_failures(&identity.driver);
        if failures >= MOST_FAILURES {
            tracing::warn!(
                "the game ended {failures} times while the driver worked with its pipeline cache; this version goes without"
            );
            return None;
        }
        let file = read_limited(&shelf.path);
        let checked = file.as_deref().and_then(|bytes| {
            decode(&identity, bytes)
                .inspect_err(|why| {
                    tracing::info!("the pipeline cache is not used ({why:?}); it is written anew");
                })
                .ok()
        });
        shelf
            .begin_trial()
            .inspect_err(|e| tracing::warn!("the pipeline cache is not used: {e}"))
            .ok()?;
        let started = std::time::Instant::now();
        let cache = crate::guarded::attempt(device, || {
            crate::pipeline_cache_open::create(device, checked)
        })
        .inspect_err(|e| {
            tracing::warn!("there is no pipeline cache: {e}");
            // The driver said no and did not crash.
            let _ = shelf.end_trial();
        })
        .ok()?;
        match checked {
            Some(c) => tracing::info!(
                "pipeline cache: {} KB read in {:.1} ms",
                c.bytes().len() / 1024,
                started.elapsed().as_secs_f32() * 1000.0
            ),
            None => tracing::info!("pipeline cache: empty"),
        }
        let inner = Arc::new(Inner {
            cache,
            identity,
            shelf,
            made: AtomicU32::new(0),
            on_disk: Mutex::new(checked.map(|c| checksum(c.bytes()))),
            loaded: checked.is_some(),
            on_trial: AtomicBool::new(true),
            loading: AtomicBool::new(false),
            proven: AtomicBool::new(checked.is_none()),
        });
        in_use().push((device.clone(), Arc::downgrade(&inner)));
        Some(Self { inner })
    }

    /// The cache to put in the descriptor of a pipeline that is made now.
    pub(crate) fn for_a_pipeline(&self) -> &wgpu::PipelineCache {
        self.inner.made.fetch_add(1, Ordering::Relaxed);
        &self.inner.cache
    }

    /// The pipelines of the start are made, and nobody knows when the next ones are: what is new is written, and the file
    /// has its name back.
    pub(crate) fn started(&self) {
        self.save_in_background();
    }

    /// More pipelines are about to be made: the file is on trial until [`Self::all_made`]. For every step of a loading
    /// screen.
    pub(crate) fn go_on(&self) {
        let inner = &self.inner;
        if inner.proven.load(Ordering::SeqCst) {
            return;
        }
        inner.loading.store(true, Ordering::SeqCst);
        // A frame does not wait for a phone's storage: while the file is written, its writer sees that there is more to
        // come, or the next step does this.
        if !matches!(inner.on_disk.try_lock(), Err(TryLockError::WouldBlock)) {
            inner.begin_trial();
        }
    }

    /// The game is put aside (T03-136): no pipeline is made until it is back, so what ends it meanwhile is not the driver, and a
    /// phone does end it. The next step of a loading screen puts the file on trial again.
    pub(crate) fn put_aside(&self) {
        self.inner.loading.store(false, Ordering::SeqCst);
        self.inner.rest();
    }

    /// All pipelines are made: when the driver has given back what it learned, the file has proved itself, and what is new
    /// is written.
    pub(crate) fn all_made(&self) {
        self.inner.proven.store(true, Ordering::SeqCst);
        self.inner.loading.store(false, Ordering::SeqCst);
        self.save_in_background();
    }

    /// Write what the driver learned, on a thread of its own. Nothing happens when no pipeline was made since the last time
    /// and nothing is on trial.
    fn save_in_background(&self) {
        let made = self.inner.made.swap(0, Ordering::Relaxed);
        if made == 0 && !self.inner.on_trial.load(Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let thread = std::thread::Builder::new()
            .name("ss2-pipeline-cache".into())
            .spawn(move || inner.save());
        if let Err(e) = thread {
            tracing::warn!("the pipeline cache is not written: {e}");
        }
    }

    /// The driver ends the game here (tests): nothing tidies up.
    #[cfg(test)]
    pub(crate) fn crash(&self) {
        assert!(self.inner.on_trial.swap(false, Ordering::SeqCst));
    }

    /// A writer that is at work for `time`, from before this returns (tests).
    #[cfg(test)]
    pub(crate) fn write_slowly(&self, time: std::time::Duration) -> std::thread::JoinHandle<()> {
        let (inner, (tell, told)) = (Arc::clone(&self.inner), std::sync::mpsc::channel());
        let writer = std::thread::spawn(move || {
            inner.save_with(|| {
                tell.send(()).unwrap();
                std::thread::sleep(time);
            });
        });
        told.recv().unwrap();
        writer
    }

    /// Whether the cache was started from a file (tests).
    #[cfg(test)]
    pub(crate) fn was_loaded(&self) -> bool {
        self.inner.loaded
    }

    /// Asks whether nobody has this cache any more, its writers included (tests).
    #[cfg(test)]
    pub(crate) fn watch(&self) -> impl Fn() -> bool + use<> {
        let inner = Arc::downgrade(&self.inner);
        move || inner.strong_count() == 0
    }

    /// Where the cache is kept (tests).
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.inner.shelf.path
    }

    /// Whom the cache is for (tests).
    #[cfg(test)]
    pub(crate) fn identity(&self) -> &CacheIdentity {
        &self.inner.identity
    }
}

impl Inner {
    fn begin_trial(&self) {
        if !self.on_trial.swap(true, Ordering::SeqCst)
            && let Err(e) = self.shelf.begin_trial()
        {
            tracing::debug!("the pipeline cache is not put on trial: {e}");
        }
    }

    fn end_trial(&self) {
        if self.on_trial.swap(false, Ordering::SeqCst)
            && let Err(e) = self.shelf.end_trial()
        {
            tracing::debug!("the pipeline cache is not put back: {e}");
        }
    }

    fn save(&self) {
        self.save_with(|| ());
    }

    /// [`Self::save`], with `first` done once the file is the writer's.
    fn save_with(&self, first: impl FnOnce()) {
        let mut on_disk = self.on_disk.lock().unwrap_or_else(PoisonError::into_inner);
        // The driver may end the game here as well as in making a pipeline.
        self.begin_trial();
        first();
        self.write(&mut on_disk);
        if self.loading.load(Ordering::SeqCst) {
            self.begin_trial();
        }
        drop(on_disk);
        // Whoever put the game aside meanwhile did not wait for this.
        self.rest();
    }

    /// The trial is over when nobody makes pipelines. Without a wait (T03-137): while the file is written its writer does this
    /// after it, for Android says that an app does not answer when it keeps its window for some seconds.
    fn rest(&self) {
        if self.loading.load(Ordering::SeqCst) {
            return;
        }
        match self.on_disk.try_lock() {
            Err(TryLockError::WouldBlock) => {}
            _writer => self.end_trial(),
        }
    }

    /// What [`Self::save`] does while the file is on trial. The trial is over after it, unless there are more pipelines to
    /// come.
    fn write(&self, on_disk: &mut Option<u64>) {
        let data = self.cache.get_data().unwrap_or_default();
        if self.loading.load(Ordering::SeqCst) {
            // The next pipelines are being made already; what they and the start brought is written after them.
            return;
        }
        let now = checksum(&data);
        if self.loaded && self.proven.load(Ordering::SeqCst) {
            self.shelf.forget_failures();
        }
        if data.is_empty() || Some(now) == *on_disk {
            // What was read is all there is, and it has proved itself.
            self.end_trial();
            return;
        }
        match self.shelf.put(&encode(&self.identity, &data)) {
            Ok(()) => {
                *on_disk = Some(now);
                self.on_trial.store(false, Ordering::SeqCst);
                tracing::info!("pipeline cache: {} KB written", data.len() / 1024);
            }
            Err(e) => {
                // A full disk, say: what was there is still good.
                self.end_trial();
                tracing::warn!(
                    "the pipeline cache is not written to {}: {e}",
                    self.shelf.path.display()
                );
            }
        }
    }
}

/// Write `bytes` to `path` through a temporary file in the same folder and a rename.
fn write_replacing(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let written =
        std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> CacheIdentity {
        CacheIdentity {
            key: "wgpu_pipeline_cache_vulkan_4318_10497".into(),
            driver: "NVIDIA|581.57".into(),
        }
    }

    fn payload() -> Vec<u8> {
        (0..1000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn a_file_we_wrote_for_this_adapter_and_driver_is_accepted_whole() {
        let file = encode(&identity(), &payload());
        let checked = decode(&identity(), &file).expect("accepted");
        assert_eq!(checked.bytes(), payload().as_slice());
    }

    #[test]
    fn an_empty_payload_round_trips() {
        let file = encode(&identity(), &[]);
        assert_eq!(decode(&identity(), &file).unwrap().bytes(), &[] as &[u8]);
    }

    #[test]
    fn an_empty_file_is_rejected() {
        assert_eq!(decode(&identity(), &[]).unwrap_err(), Rejected::Empty);
    }

    #[test]
    fn a_file_that_is_not_ours_is_rejected_by_its_magic() {
        let mut file = encode(&identity(), &payload());
        file[0] ^= 0xff;
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::NotOurs);
        // wgpu's own blob, or any other file.
        assert_eq!(
            decode(&identity(), b"WGPUPLCH and then some more bytes").unwrap_err(),
            Rejected::NotOurs
        );
    }

    #[test]
    fn another_format_version_is_rejected() {
        let mut file = encode(&identity(), &payload());
        file[8] = FORMAT_VERSION as u8 + 1;
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Version);
    }

    #[test]
    fn another_adapter_is_rejected() {
        let file = encode(&identity(), &payload());
        let other = CacheIdentity {
            key: "wgpu_pipeline_cache_vulkan_4098_29760".into(),
            ..identity()
        };
        assert_eq!(decode(&other, &file).unwrap_err(), Rejected::Adapter);
    }

    #[test]
    fn another_driver_or_driver_version_is_rejected() {
        let file = encode(&identity(), &payload());
        let other = CacheIdentity {
            driver: "NVIDIA|582.00".into(),
            ..identity()
        };
        assert_eq!(decode(&other, &file).unwrap_err(), Rejected::Driver);
    }

    #[test]
    fn a_damaged_payload_is_rejected_by_the_checksum() {
        let mut file = encode(&identity(), &payload());
        let last = file.len() - 1;
        file[last] ^= 1;
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Checksum);
        let mut file = encode(&identity(), &payload());
        let middle = file.len() - 500;
        file[middle] ^= 0x80;
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Checksum);
    }

    #[test]
    fn a_cut_off_file_is_rejected_wherever_it_ends() {
        let file = encode(&identity(), &payload());
        for len in 1..file.len() {
            let why = decode(&identity(), &file[..len]).unwrap_err();
            assert!(
                matches!(
                    why,
                    Rejected::Truncated | Rejected::NotOurs | Rejected::Version
                ),
                "{len}: {why:?}"
            );
        }
    }

    #[test]
    fn a_file_with_bytes_after_the_payload_is_rejected() {
        let mut file = encode(&identity(), &payload());
        file.push(0);
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Extended);
    }

    #[test]
    fn a_file_over_the_size_limit_is_rejected_before_anything_is_read() {
        let file = vec![0u8; MAX_FILE_BYTES + 1];
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::TooBig);
        // The limit itself is a size, not a verdict: a big file of garbage is "not ours".
        let file = vec![0u8; MAX_FILE_BYTES];
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::NotOurs);
    }

    #[test]
    fn a_header_that_names_an_absurd_text_length_is_rejected() {
        let mut file = Vec::new();
        file.extend_from_slice(&MAGIC);
        file.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        file.extend_from_slice(&u16::MAX.to_le_bytes());
        file.extend_from_slice(&[b'a'; 64]);
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Truncated);
    }

    #[test]
    fn a_header_that_claims_a_huge_payload_is_rejected_without_allocating() {
        let mut file = encode(&identity(), &payload());
        let at = 8 + 4 + 2 + identity().key.len() + 2 + identity().driver.len();
        file[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(decode(&identity(), &file).unwrap_err(), Rejected::Truncated);
    }

    #[test]
    fn the_checksum_sees_every_byte_and_the_length() {
        let a = payload();
        let base = checksum(&a);
        for i in [0, 1, 7, 8, 500, 999] {
            let mut b = a.clone();
            b[i] ^= 1;
            assert_ne!(checksum(&b), base, "byte {i}");
        }
        assert_ne!(checksum(&a[..999]), base);
        assert_ne!(checksum(&[]), checksum(&[0]));
    }

    #[test]
    fn the_file_name_cannot_leave_the_folder() {
        let hostile = CacheIdentity {
            key: "../../x/y\\z".into(),
            driver: String::new(),
        };
        let name = hostile.file_name();
        assert!(!name.contains(['/', '\\', '.']) || name.ends_with(".bin"));
        assert!(!name[..name.len() - 4].contains(['/', '\\', '.']));
    }

    #[test]
    fn only_vulkan_has_an_identity() {
        let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        info.vendor = 0x10de;
        info.device = 0x28e1;
        info.driver = "NVIDIA".into();
        info.driver_info = "581.57".into();
        let id = CacheIdentity::of(&info).expect("vulkan");
        assert!(id.key.contains("vulkan"));
        assert_eq!(
            id.driver,
            format!("{}|NVIDIA|581.57", env!("CARGO_PKG_VERSION"))
        );
        for backend in [
            wgpu::Backend::Dx12,
            wgpu::Backend::Metal,
            wgpu::Backend::Gl,
            wgpu::Backend::Noop,
        ] {
            info.backend = backend;
            assert_eq!(CacheIdentity::of(&info), None, "{backend:?}");
        }
    }

    #[test]
    fn writing_replaces_the_old_file_and_leaves_no_temporary() {
        let dir = std::env::temp_dir().join(format!("ss2-plc-test-{}", std::process::id()));
        let path = dir.join("nested").join("cache.bin");
        write_replacing(&path, b"first").expect("written");
        write_replacing(&path, b"second").expect("replaced");
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 1, "{left:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_was_on_trial_when_the_game_ended_is_thrown_away() {
        let dir = std::env::temp_dir().join(format!("ss2-plc-trial-{}", std::process::id()));
        let shelf = Shelf {
            path: dir.join("cache.bin"),
        };
        let failures = |driver| shelf.count_failures(driver);
        assert_eq!(failures("Mali|1"), 0, "nothing was tried yet");
        // A trial without a file that ends well.
        shelf.begin_trial().unwrap();
        shelf.end_trial().unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        shelf.put(b"first").unwrap();
        // One with a file.
        shelf.begin_trial().unwrap();
        assert!(!shelf.path.exists(), "it has another name for so long");
        shelf.end_trial().unwrap();
        assert_eq!(failures("Mali|1"), 0);
        assert_eq!(std::fs::read(&shelf.path).unwrap(), b"first");
        // One that ends with something newer.
        shelf.begin_trial().unwrap();
        shelf.put(b"second").unwrap();
        assert_eq!(failures("Mali|1"), 0);
        assert_eq!(std::fs::read(&shelf.path).unwrap(), b"second");
        // One in which the game crashed: the next start finds nothing.
        shelf.begin_trial().unwrap();
        assert_eq!(failures("Mali|1"), 1);
        assert!(!shelf.path.exists() && !shelf.on_trial().exists());
        // One without a file counts as well, and a good one in between does not make up for them.
        shelf.begin_trial().unwrap();
        assert_eq!(failures("Mali|1"), 2);
        shelf.begin_trial().unwrap();
        shelf.put(b"third").unwrap();
        assert_eq!(failures("Mali|1"), 2);
        shelf.begin_trial().unwrap();
        assert_eq!(failures("Mali|1"), 3);
        assert_eq!(failures("Mali|1"), 3, "it stays so");
        // Another driver or another version of the game begins anew.
        assert_eq!(failures("Mali|2"), 0);
        shelf.begin_trial().unwrap();
        assert_eq!(failures("Mali|2"), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reading_stops_at_the_limit_and_a_missing_file_is_nothing() {
        let dir = std::env::temp_dir().join(format!("ss2-plc-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_limited(&dir.join("absent.bin")).is_none());
        let big = dir.join("big.bin");
        std::fs::write(&big, vec![1u8; MAX_FILE_BYTES + 100]).unwrap();
        assert_eq!(read_limited(&big).unwrap().len(), MAX_FILE_BYTES + 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
