//! The pipeline cache kept on disk between runs (T05-008).
//!
//! On Vulkan the driver compiles every pipeline when it is built, and wgpu can hand out what the driver learned
//! (`wgpu::PipelineCache::get_data`) so that a later run starts from it. This module is the safe half: the file
//! format with its own header, the checks that run **before any byte reaches wgpu**, and the reading and writing of
//! the file. The one `unsafe` call that creates the cache sits in [`crate::pipeline_cache_open`], and takes only a
//! [`Checked`], which only [`decode`] can make.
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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The first bytes of the file.
const MAGIC: [u8; 8] = *b"SS2PLCH\0";
/// The version of this file's layout; a file of another version is ignored.
const FORMAT_VERSION: u32 = 1;
/// The most a cache file may hold, header included. A driver's cache of this game is well under a few MiB; a file
/// larger than this is not ours and is not read.
pub(crate) const MAX_FILE_BYTES: usize = 64 << 20;
/// The longest key or driver string a header may name.
const MAX_TEXT: usize = 256;

/// Who a cache is for: the adapter class and the driver. A cache of another identity is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CacheIdentity {
    /// `wgpu::util::pipeline_cache_key`: vendor and device, and the file's name.
    pub key: String,
    /// The driver's name and its own version line.
    pub driver: String,
}

impl CacheIdentity {
    /// The identity of `info`, or `None` where wgpu keeps no pipeline cache (anything but Vulkan).
    pub(crate) fn of(info: &wgpu::AdapterInfo) -> Option<Self> {
        let key = wgpu::util::pipeline_cache_key(info)?;
        let driver = format!("{}|{}", info.driver, info.driver_info);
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

/// The pipeline cache of one device and where it is kept. Cloning shares it.
#[derive(Clone)]
pub(crate) struct PipelineStore {
    inner: Arc<Inner>,
}

struct Inner {
    cache: wgpu::PipelineCache,
    identity: CacheIdentity,
    path: PathBuf,
    /// The checksum of the payload that was loaded, so that an unchanged cache is not written again.
    loaded: Option<u64>,
    /// Whether the cache was already handed to the writer by this renderer.
    saved: AtomicBool,
}

impl PipelineStore {
    /// Open the cache of `device` kept in `dir`: the file is read and checked, and the wgpu cache is made from what
    /// passed. `None` (nothing is cached) when there is no folder, the device lacks the feature, or the backend has no
    /// pipeline cache.
    pub(crate) fn open(
        device: &wgpu::Device,
        info: &wgpu::AdapterInfo,
        dir: Option<&Path>,
    ) -> Option<Self> {
        let dir = dir?;
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let identity = CacheIdentity::of(info)?;
        let path = dir.join(identity.file_name());
        let started = std::time::Instant::now();
        let file = read_limited(&path);
        let checked = match file.as_deref() {
            None => {
                tracing::debug!(target: "ss2_render", path = %path.display(), "no pipeline cache yet");
                None
            }
            Some(bytes) => match decode(&identity, bytes) {
                Ok(checked) => Some(checked),
                Err(why) => {
                    tracing::info!(
                        target: "ss2_render",
                        path = %path.display(),
                        ?why,
                        "the pipeline cache file is not used; it is written anew"
                    );
                    None
                }
            },
        };
        let loaded = checked.map(|c| checksum(c.bytes()));
        let cache = crate::pipeline_cache_open::create(device, checked);
        tracing::info!(
            target: "ss2_render",
            loaded = checked.map(|c| c.bytes().len()),
            millis = started.elapsed().as_secs_f32() * 1000.0,
            "pipeline cache opened"
        );
        Some(Self {
            inner: Arc::new(Inner {
                cache,
                identity,
                path,
                loaded,
                saved: AtomicBool::new(false),
            }),
        })
    }

    /// The cache to put in every pipeline descriptor.
    pub(crate) fn cache(&self) -> &wgpu::PipelineCache {
        &self.inner.cache
    }

    /// Write the cache to its file, once per store: the data is asked for and written by a thread of its own, to a
    /// temporary file that is then renamed over the old one, so a crash or a second game never leaves half a file.
    /// Nothing is written when the cache holds what was loaded.
    ///
    /// Returns the thread, for a caller that must wait for the file (the tests); the renderer lets it go.
    pub(crate) fn save_in_background(&self) -> Option<std::thread::JoinHandle<()>> {
        if self.inner.saved.swap(true, Ordering::AcqRel) {
            return None;
        }
        let inner = Arc::clone(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("ss2-pipeline-cache".into())
            .spawn(move || inner.save());
        match spawned {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::warn!(target: "ss2_render", error = %e, "the pipeline cache is not written: no thread");
                None
            }
        }
    }

    /// Whether the cache was started from a file (tests).
    #[cfg(test)]
    pub(crate) fn was_loaded(&self) -> bool {
        self.inner.loaded.is_some()
    }

    /// Where the cache is kept (tests).
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.inner.path
    }
}

impl Inner {
    fn save(&self) {
        let Some(data) = self.cache.get_data() else {
            return;
        };
        if data.is_empty() || Some(checksum(&data)) == self.loaded {
            return;
        }
        let file = encode(&self.identity, &data);
        match write_replacing(&self.path, &file) {
            Ok(()) => tracing::info!(
                target: "ss2_render",
                bytes = data.len(),
                path = %self.path.display(),
                "pipeline cache written"
            ),
            Err(e) => tracing::warn!(
                target: "ss2_render",
                path = %self.path.display(),
                error = %e,
                "the pipeline cache is not written"
            ),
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
        assert_eq!(id.driver, "NVIDIA|581.57");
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
