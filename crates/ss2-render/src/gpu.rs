//! GPU start-up and recovery (roadmap T04-001): which backend and adapter to ask for, which limits to
//! request, what the device turned out to be (the report), and what to do when the surface or the
//! device is lost.
//!
//! The decisions are plain values and functions so they can be tested without a GPU
//! ([`GpuConfig`], [`LimitTier`], [`RecoveryTracker`], [`DeviceReport::lines`]); the code that calls
//! wgpu with them is small (`request_gpu`) and the [`crate::Renderer`] uses it to start and to
//! rebuild itself. See `docs/GPU_INIT.md`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::RenderError;
use crate::pipeline_cache::PipelineStore;
use ss2_render_api::quality::QualityTier;

/// The environment variable that picks a graphics API: `vulkan`, `dx12`, `metal`, `gl` or `auto`.
pub const BACKEND_ENV: &str = "SS2_GPU_BACKEND";
/// The environment variable that picks which adapter to prefer: `high` (default) or `low` power.
pub const POWER_ENV: &str = "SS2_GPU_POWER";
/// The environment variable that forces the colour target's format: `rgba8unorm`, `rgba8unormsrgb`, `bgra8unorm` or
/// `bgra8unormsrgb`. A window takes it when its surface offers it; an offscreen capture always. For trying a phone's
/// choice on a PC (T04-131).
pub const SURFACE_FORMAT_ENV: &str = "SS2_SURFACE_FORMAT";
/// The environment variable that makes a PC behave like a phone GPU: `mali` (no block-compressed textures, the limits a
/// Mali-G615 reports, MSAA of 4 and 8 only), `downlevel` (the least an OpenGL ES 3.1 device offers), `least` (OpenGL ES
/// 3.0, T03-124) or `default` (T04-132).
pub const LIMITS_ENV: &str = "SS2_GPU_LIMITS";

/// A device to pretend to be ([`LIMITS_ENV`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LimitsProfile {
    /// What the adapter is.
    #[default]
    Native,
    /// A Mali-G615 as the first phone log showed it: texture size 8192, 16 sampled textures per stage, 64 KiB uniform
    /// bindings, 128 MiB storage bindings, no `TEXTURE_COMPRESSION_BC`, multisampling of 4 and 8 only.
    Mali,
    /// wgpu's downlevel limits.
    Downlevel,
    /// A device with OpenGL ES 3.0 only ([`LimitTier::Least`]).
    Least,
}

impl LimitsProfile {
    /// Parse the word of [`LIMITS_ENV`]; `None` for one that is not understood.
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "" | "default" | "native" | "off" => Some(Self::Native),
            "mali" | "phone" => Some(Self::Mali),
            "downlevel" | "gles" => Some(Self::Downlevel),
            "least" | "gles30" => Some(Self::Least),
            _ => None,
        }
    }

    fn from_env() -> Self {
        match std::env::var(LIMITS_ENV) {
            Ok(word) => Self::parse(&word).unwrap_or_else(|| {
                tracing::warn!(
                    "{LIMITS_ENV}={word:?} is not default, mali, downlevel or least; ignored"
                );
                Self::Native
            }),
            Err(_) => Self::Native,
        }
    }

    /// The features to ask for on a device that offers `offered`.
    fn features(self, offered: wgpu::Features) -> wgpu::Features {
        let mut wanted = wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
            | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
            // GPU time per pass for the developer overlay (T04-019b); only asked for when the device has it.
            | wgpu::Features::TIMESTAMP_QUERY
            // The pipeline cache kept on disk (T05-008): only Vulkan offers it; `request_gpu` drops it again when no
            // cache folder is set.
            | wgpu::Features::PIPELINE_CACHE;
        if self != Self::Native {
            wanted.remove(wgpu::Features::TEXTURE_COMPRESSION_BC);
        }
        // What a phone has instead (T04-176).
        if !(offered & wanted).contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            wanted |= wgpu::Features::TEXTURE_COMPRESSION_ASTC;
        }
        offered & wanted
    }

    /// The limits to ask for: `tier`'s, and for a pretended phone no more than it has.
    fn limits(self, tier: LimitTier, adapter: &wgpu::Limits) -> wgpu::Limits {
        match self {
            Self::Native => tier.limits(adapter),
            Self::Mali => wgpu::Limits {
                max_texture_dimension_2d: 8192,
                max_sampled_textures_per_shader_stage: 16,
                max_uniform_buffer_binding_size: 65536,
                max_storage_buffer_binding_size: 128 << 20,
                ..wgpu::Limits::default()
            },
            Self::Downlevel => LimitTier::Downlevel.limits(adapter),
            Self::Least => LimitTier::Least.limits(adapter),
        }
    }

    /// The multisample counts a pretended phone offers out of `counts`.
    fn msaa(self, counts: Vec<u32>) -> Vec<u32> {
        match self {
            Self::Mali => counts.into_iter().filter(|n| *n >= 4).collect(),
            _ => counts,
        }
    }
}

/// The multisample counts the renderer uses out of the `counts` a device offers: none with OpenGL, which cannot read the
/// multisampled depth texture the flares look into (T04-149); FXAA is there for it.
fn msaa_offered(backend: wgpu::Backend, counts: Vec<u32>) -> Vec<u32> {
    if backend == wgpu::Backend::Gl {
        Vec::new()
    } else {
        counts
    }
}

/// How much GPU memory is taken from the driver at a time: 16 to 32 MiB for what lies on the GPU, and half of that for
/// what the CPU writes. The default takes 64 to 256 MiB, and a frame that happened to need the next block stood for
/// about 50 ms per 64 MiB (measured on an RTX 4050, T03-046). Something larger has a block of its own.
const MEMORY_BLOCKS: wgpu::MemoryHints = wgpu::MemoryHints::Manual {
    suballocated_device_memory_block_size: (16 << 20)..(32 << 20),
};

/// What the renderer's own shaders and buffers need from the device, as limits: the most sampled textures one pass
/// binds (the layered ground: nine), the biggest uniform binding (the 256 skin matrices of a skinned model) and the
/// texture side the largest decoded texture and lightmap atlas use.
pub const NEEDED_SAMPLED_TEXTURES: u32 = 9;
/// See [`NEEDED_SAMPLED_TEXTURES`]: 256 matrices of 64 bytes.
pub const NEEDED_UNIFORM_BINDING: u64 = 256 * 64;
/// See [`NEEDED_SAMPLED_TEXTURES`].
pub const NEEDED_TEXTURE_SIDE: u32 = 2048;

/// The text of `ss2-app --gpu-report` (T04-001b): every adapter the machine offers with the features each has, then the
/// device the renderer would get (the choice of `SS2_GPU_BACKEND`, `SS2_GPU_POWER` and the software switch applies): its
/// adapter, driver, limits, features, multisampling and the problems [`limit_problems`] finds. Opens no window.
///
/// # Errors
/// [`RenderError::NoAdapter`] or [`RenderError::Device`] when no device can be made.
pub fn gpu_report() -> Result<Vec<String>, RenderError> {
    let config = GpuConfig::from_env();
    let instance = make_instance(&config, None);
    let backends = config
        .backend
        .backends()
        .unwrap_or(wgpu::Backends::PRIMARY | wgpu::Backends::SECONDARY);
    let mut lines = Vec::new();
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    lines.push(format!("adapters found: {}", adapters.len()));
    for adapter in &adapters {
        let info = adapter.get_info();
        lines.push(format!(
            "  {} ({:?}, {:?}) offers: {}",
            info.name,
            info.backend,
            info.device_type,
            adapter
                .features()
                .iter_names()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    lines.push("the renderer's device:".to_string());
    let gpu = pollster::block_on(request_gpu(&instance, None, None, &config))?;
    lines.extend(gpu.report.lines());
    let colour = format!("{:?}", gpu.format.remove_srgb_suffix());
    let counts = gpu
        .report
        .msaa
        .iter()
        .find(|(f, _)| *f == colour)
        .map(|(_, c)| c.clone())
        .unwrap_or_default();
    let problems = limit_problems(&gpu.device.limits(), &counts);
    if problems.is_empty() {
        lines.push("nothing the renderer needs is missing".to_string());
    } else {
        lines.push("the renderer falls short of:".to_string());
        lines.extend(problems.into_iter().map(|p| format!("  {p}")));
    }
    Ok(lines)
}

/// What a device with `limits` and `msaa` counts (of the colour target) falls short of, one line each, and what the
/// renderer does about it. Empty when nothing is missing. Logged once at start (T04-132).
pub fn limit_problems(limits: &wgpu::Limits, msaa: &[u32]) -> Vec<String> {
    let mut problems = Vec::new();
    if limits.max_sampled_textures_per_shader_stage < NEEDED_SAMPLED_TEXTURES {
        problems.push(format!(
            "max_sampled_textures_per_shader_stage is {}, the layered ground needs {NEEDED_SAMPLED_TEXTURES}",
            limits.max_sampled_textures_per_shader_stage
        ));
    }
    if limits.max_uniform_buffer_binding_size < NEEDED_UNIFORM_BINDING {
        problems.push(format!(
            "max_uniform_buffer_binding_size is {}, a skinned model needs {NEEDED_UNIFORM_BINDING}",
            limits.max_uniform_buffer_binding_size
        ));
    }
    if limits.max_texture_dimension_2d < NEEDED_TEXTURE_SIDE {
        problems.push(format!(
            "max_texture_dimension_2d is {}: bigger textures are refused and drawn white",
            limits.max_texture_dimension_2d
        ));
    }
    if !msaa.contains(&2) {
        problems.push(
            "2x multisampling is not offered: an anti-aliasing option of 2x falls back to the nearest lower count the device has, which is none"
                .to_string(),
        );
    }
    problems
}

/// Which graphics API to ask wgpu for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendChoice {
    /// Whatever wgpu prefers on this platform (Vulkan, Metal or DX12; GL only as a last resort).
    #[default]
    Auto,
    /// Vulkan (Linux, Windows, Android).
    Vulkan,
    /// Direct3D 12 (Windows).
    Dx12,
    /// Metal (macOS, iOS).
    Metal,
    /// OpenGL or GLES (the fallback of old devices).
    Gl,
}

impl BackendChoice {
    /// Parse a user's word for a backend, ignoring case and spaces. `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "auto" | "default" => Some(Self::Auto),
            "vulkan" | "vk" => Some(Self::Vulkan),
            "dx12" | "d3d12" | "directx12" => Some(Self::Dx12),
            "metal" | "mtl" => Some(Self::Metal),
            "gl" | "gles" | "opengl" => Some(Self::Gl),
            _ => None,
        }
    }

    /// The backends to enable, or `None` to leave wgpu's own default.
    pub fn backends(self) -> Option<wgpu::Backends> {
        match self {
            Self::Auto => None,
            Self::Vulkan => Some(wgpu::Backends::VULKAN),
            Self::Dx12 => Some(wgpu::Backends::DX12),
            Self::Metal => Some(wgpu::Backends::METAL),
            Self::Gl => Some(wgpu::Backends::GL),
        }
    }

    /// The word for this choice, as [`parse`](Self::parse) takes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vulkan => "vulkan",
            Self::Dx12 => "dx12",
            Self::Metal => "metal",
            Self::Gl => "gl",
        }
    }
}

/// Which kind of adapter to prefer when there is a choice (a laptop with two GPUs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerChoice {
    /// The fast one (the default for a game).
    #[default]
    High,
    /// The one that saves the battery.
    Low,
}

impl PowerChoice {
    /// Parse `high` or `low` (and the words `performance` and `battery`), ignoring case.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "high" | "performance" => Some(Self::High),
            "low" | "battery" | "integrated" => Some(Self::Low),
            _ => None,
        }
    }

    fn to_wgpu(self) -> wgpu::PowerPreference {
        match self {
            Self::High => wgpu::PowerPreference::HighPerformance,
            Self::Low => wgpu::PowerPreference::LowPower,
        }
    }
}

/// How to start the GPU: which API, which adapter, and whether to insist on the software one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuConfig {
    /// The graphics API.
    pub backend: BackendChoice,
    /// Which adapter to prefer.
    pub power: PowerChoice,
    /// Use only the software (CPU) adapter: for a result that does not depend on the machine.
    pub force_software: bool,
    /// The folder the pipeline cache file is kept in (T05-008, Vulkan only). `None`, the default, keeps no cache: a
    /// headless or offscreen renderer needs no folder, and DX12, Metal and GL never use one.
    pub pipeline_cache_dir: Option<PathBuf>,
}

/// The folder the app handed over with [`set_pipeline_cache_dir`].
static PIPELINE_CACHE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Hand over the folder where the pipeline cache file is kept (T05-008): every renderer made afterwards by
/// [`Renderer::new_windowed`](crate::Renderer::new_windowed) or [`Renderer::new_offscreen`](crate::Renderer::new_offscreen)
/// reads it from there and, on Vulkan, writes it there once its pipelines are built. `None` takes it back. The folder is
/// made when it is first written. A file in it that is damaged, foreign or from another driver is ignored and written
/// anew; nothing here can stop a game from starting.
pub fn set_pipeline_cache_dir(dir: Option<PathBuf>) {
    *PIPELINE_CACHE_DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
}

/// Whether OpenGL is used where no graphics API was chosen ([`prefer_opengl`]).
static OPENGL_PREFERRED: AtomicBool = AtomicBool::new(false);

/// Make every renderer from now on with OpenGL, unless [`BACKEND_ENV`] chooses an API: for a phone whose Vulkan driver crashes
/// (T03-167).
pub fn prefer_opengl(on: bool) {
    OPENGL_PREFERRED.store(on, Ordering::Relaxed);
}

impl GpuConfig {
    /// This configuration with the pipeline cache kept in `dir`.
    #[must_use]
    pub fn with_pipeline_cache_dir(mut self, dir: &Path) -> Self {
        self.pipeline_cache_dir = Some(dir.to_path_buf());
        self
    }
}

/// A [`GpuConfig`] and what was wrong with the words that made it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedConfig {
    /// The configuration, with the default for every word that could not be understood.
    pub config: GpuConfig,
    /// One line for each word that was not understood, to log.
    pub warnings: Vec<String>,
}

impl GpuConfig {
    /// Build a configuration from the values of [`BACKEND_ENV`], [`POWER_ENV`] and
    /// [`crate::golden::FORCE_SOFTWARE_ENV`]. A word that is not understood is a warning and the
    /// default is used, never a crash: a typo must not stop the game from starting.
    pub fn from_values(
        backend: Option<&str>,
        power: Option<&str>,
        force_software: Option<&str>,
    ) -> ParsedConfig {
        let mut warnings = Vec::new();
        let backend = match backend {
            None => BackendChoice::Auto,
            Some(word) => BackendChoice::parse(word).unwrap_or_else(|| {
                warnings.push(format!(
                    "{BACKEND_ENV}={word:?} is not one of auto, vulkan, dx12, metal, gl; using auto"
                ));
                BackendChoice::Auto
            }),
        };
        let power = match power {
            None => PowerChoice::High,
            Some(word) => PowerChoice::parse(word).unwrap_or_else(|| {
                warnings.push(format!(
                    "{POWER_ENV}={word:?} is not high or low; using high"
                ));
                PowerChoice::High
            }),
        };
        ParsedConfig {
            config: GpuConfig {
                backend,
                power,
                force_software: crate::golden::force_software_requested_from(force_software),
                pipeline_cache_dir: None,
            },
            warnings,
        }
    }

    /// The configuration from the process environment; warnings are logged.
    pub fn from_env() -> GpuConfig {
        let get = |name: &str| std::env::var(name).ok();
        let parsed = Self::from_values(
            get(BACKEND_ENV).as_deref(),
            get(POWER_ENV).as_deref(),
            get(crate::golden::FORCE_SOFTWARE_ENV).as_deref(),
        );
        for warning in &parsed.warnings {
            tracing::warn!("{warning}");
        }
        let mut config = parsed.config;
        if config.backend == BackendChoice::Auto && OPENGL_PREFERRED.load(Ordering::Relaxed) {
            config.backend = BackendChoice::Gl;
        }
        config.pipeline_cache_dir = PIPELINE_CACHE_DIR
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        config
    }
}

/// How much to ask of the device. A device that cannot give wgpu's default limits (an old phone, a
/// GLES driver) may still run this game's 2D and simple 3D, so the second tier asks for less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitTier {
    /// wgpu's default limits (what a PC or a recent phone has).
    Default,
    /// The "downlevel" limits (the least an OpenGL ES 3.1 or old Vulkan device offers), raised to the
    /// adapter's own texture size.
    Downlevel,
    /// What OpenGL ES 3.0 has, raised in the same way: no compute shaders and no storage buffers. The renderer uses neither, so
    /// a phone (or an emulator) with no more than that is not turned away for the lack of them (T03-124).
    Least,
}

impl LimitTier {
    /// The tiers to try, best first.
    pub const ORDER: [LimitTier; 3] = [LimitTier::Default, LimitTier::Downlevel, LimitTier::Least];

    /// The limits to request from an adapter that offers `adapter`.
    pub fn limits(self, adapter: &wgpu::Limits) -> wgpu::Limits {
        match self {
            // A window over several monitors is wider than the 8192 pixels of the default, and the surface takes no more (T04-185).
            Self::Default => {
                let least = wgpu::Limits::default();
                wgpu::Limits {
                    max_texture_dimension_2d: least
                        .max_texture_dimension_2d
                        .max(adapter.max_texture_dimension_2d),
                    ..least
                }
            }
            Self::Downlevel => wgpu::Limits::downlevel_defaults().using_resolution(adapter.clone()),
            Self::Least => {
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.clone())
            }
        }
    }

    /// A word for logs and the report.
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Downlevel => "downlevel",
            Self::Least => "least",
        }
    }
}

/// Written by the device-lost callback (from any thread), read by the renderer once a frame.
#[derive(Clone, Debug, Default)]
pub struct LostSignal(Arc<Mutex<Option<String>>>);

impl LostSignal {
    /// A signal that has not fired.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that the device is lost, and why. The first reason is kept.
    pub fn set(&self, reason: impl Into<String>) {
        let mut slot = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(reason.into());
        }
    }

    /// Whether it has fired.
    pub fn is_set(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Take the reason and rearm the signal; `None` if the device is fine.
    pub fn take(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

/// What the tracker tells the renderer to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Configure the surface again and skip the frame.
    Reconfigure,
    /// Make a new device (and adapter) and rebuild everything on it.
    RebuildDevice,
    /// Too many failures: report the error instead of trying again.
    GiveUp,
}

/// How patient to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryPolicy {
    /// How many times the device may be rebuilt within [`window_ms`](Self::window_ms) before giving up.
    pub max_rebuilds: usize,
    /// The window for counting rebuilds, in milliseconds.
    pub window_ms: u64,
    /// This many frames in a row with an unusable surface also count as a lost device (the surface
    /// stays lost until its window comes back, and some drivers only recover with a new device).
    pub bad_surface_frames: u32,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self {
            max_rebuilds: 3,
            window_ms: 60_000,
            bad_surface_frames: 30,
        }
    }
}

/// A device that is lost again gets this long after the rebuild before it, in milliseconds (T03-102): what took the first
/// one (a driver that is being reset) is often not over when the new one is made, and three rebuilds in three frames
/// were three tries at the same moment.
const SETTLE_MS: u64 = 1000;

/// How often a new device is asked for while the driver has none to give, and how long the wait between two tries is
/// (T03-102): a driver that is reset or replaced is away for a second or two. 3.5 seconds in all, under the 5
/// after which Windows and Android call a window that does not answer a hung one.
const DEVICE_TRIES: u32 = 8;
const DEVICE_RETRY: std::time::Duration = std::time::Duration::from_millis(500);

/// Call `make` until it works, at most [`DEVICE_TRIES`] times, with `wait` between two tries; the last error if none did.
pub(crate) fn make_patiently<T>(
    mut wait: impl FnMut(std::time::Duration),
    mut make: impl FnMut() -> Result<T, RenderError>,
) -> Result<T, RenderError> {
    let mut tried = 1;
    loop {
        match make() {
            Err(e) if tried < DEVICE_TRIES => {
                tracing::warn!("no GPU device yet (try {tried} of {DEVICE_TRIES}): {e}");
                tried += 1;
                wait(DEVICE_RETRY);
            }
            result => return result,
        }
    }
}

/// Refuse the processor's own renderer in place of a graphics card that was there (T03-102): while the driver is away it
/// is all that answers, and the rest of the game would be drawn by it at a few pictures a second.
pub(crate) fn same_kind(had_card: bool, found: &DeviceReport) -> Result<(), RenderError> {
    if had_card && found.is_software() {
        return Err(RenderError::NoAdapter(
            "only the software renderer answers".into(),
        ));
    }
    Ok(())
}

/// Counts failures and decides between reconfiguring, rebuilding and giving up. Time is given by
/// the caller (milliseconds from any fixed start), so it is testable.
#[derive(Clone, Debug)]
pub struct RecoveryTracker {
    policy: RecoveryPolicy,
    rebuilds: VecDeque<u64>,
    bad_frames: u32,
}

impl RecoveryTracker {
    /// A tracker with no failures yet.
    pub fn new(policy: RecoveryPolicy) -> Self {
        Self {
            policy,
            rebuilds: VecDeque::new(),
            bad_frames: 0,
        }
    }

    /// The device was lost at `now_ms`: rebuild it, unless that has already been tried too often
    /// recently (a device that is lost again at once will not be saved by a fourth try).
    pub fn device_lost(&mut self, now_ms: u64) -> Verdict {
        while let Some(&oldest) = self.rebuilds.front() {
            if now_ms.saturating_sub(oldest) >= self.policy.window_ms {
                self.rebuilds.pop_front();
            } else {
                break;
            }
        }
        if self.rebuilds.len() >= self.policy.max_rebuilds {
            return Verdict::GiveUp;
        }
        self.rebuilds.push_back(now_ms);
        self.bad_frames = 0;
        Verdict::RebuildDevice
    }

    /// The surface was outdated or lost on this frame.
    pub fn surface_unusable(&mut self, now_ms: u64) -> Verdict {
        self.bad_frames += 1;
        if self.bad_frames >= self.policy.bad_surface_frames {
            self.device_lost(now_ms)
        } else {
            Verdict::Reconfigure
        }
    }

    /// A frame was drawn: the run of bad surface frames is over.
    pub fn frame_ok(&mut self) {
        self.bad_frames = 0;
    }

    /// How long to wait before the rebuild [`Self::device_lost`] just asked for: nothing for the first in a while, else
    /// what is missing to [`SETTLE_MS`] since the one before it.
    pub(crate) fn settle(&self) -> std::time::Duration {
        let mut latest = self.rebuilds.iter().rev();
        let wait = match (latest.next(), latest.next()) {
            (Some(now), Some(before)) => SETTLE_MS.saturating_sub(now.saturating_sub(*before)),
            _ => 0,
        };
        std::time::Duration::from_millis(wait)
    }

    /// How many rebuilds are still counted against the policy's window.
    pub fn recent_rebuilds(&self) -> usize {
        self.rebuilds.len()
    }
}

impl Default for RecoveryTracker {
    fn default() -> Self {
        Self::new(RecoveryPolicy::default())
    }
}

/// What the adapter and device turned out to be: for the log at start-up and a bug report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceReport {
    /// The adapter's name.
    pub adapter: String,
    /// The graphics API in use.
    pub backend: String,
    /// "discrete GPU", "integrated GPU", "virtual GPU", "software (CPU)" or "other".
    pub device_type: String,
    /// The driver's name and its own description.
    pub driver: String,
    /// PCI vendor and device ids as the API reports them.
    pub vendor_device: (u32, u32),
    /// Which limits were requested.
    pub limit_tier: LimitTier,
    /// The limits of the device that matter to this renderer.
    pub limits: Vec<(String, u64)>,
    /// The features the device was created with.
    pub features: Vec<String>,
    /// The downlevel capabilities the adapter lacks (empty on a full desktop API).
    pub missing_downlevel: Vec<String>,
    /// The surface's formats and present modes, if there is a surface.
    pub surface: Option<(Vec<String>, Vec<String>)>,
    /// The multisample counts (above 1) the device supports, for the main target formats.
    pub msaa: Vec<(String, Vec<u32>)>,
    /// The memory the card has to itself in bytes, when the system says (T04-157): wgpu does not, so this is read from the registry on
    /// Windows and from the driver's files on Linux. Only a discrete card is asked: `None` for an integrated chip, an APU, a virtual or
    /// a software adapter (whatever the system writes for those is a slice set aside at start, not what they may use), and for what
    /// cannot be read.
    pub video_memory: Option<u64>,
}

impl DeviceReport {
    /// Whether this is a software (CPU) adapter: slow, but the same everywhere.
    pub fn is_software(&self) -> bool {
        self.device_type.starts_with("software")
    }

    /// The quality tier to start a player on before they have chosen one themselves (roadmap T04-020b): what
    /// the adapter turned out to be is the only signal, so this stays conservative. Software and anything with a
    /// small texture-size limit (a very old or constrained device) get [`QualityTier::Low`]; an integrated GPU
    /// without that limitation gets [`QualityTier::Medium`], and so does every phone: over OpenGL, which the weaker ones use, some
    /// chips do not say what they are (T04-193). A discrete or virtual GPU gets [`QualityTier::High`].
    /// Never [`QualityTier::Ultra`]: that one is always an explicit choice.
    pub fn default_quality_tier(&self) -> QualityTier {
        self.tier_on(cfg!(target_os = "android"))
    }

    fn tier_on(&self, phone: bool) -> QualityTier {
        let max_texture = self
            .limits
            .iter()
            .find(|(name, _)| name == "max_texture_dimension_2d")
            .map_or(0, |(_, value)| *value);
        if self.is_software() || max_texture < 4096 {
            return QualityTier::Low;
        }
        if phone || self.device_type == "integrated GPU" {
            return QualityTier::Medium;
        }
        // T04-157: a card with little memory of its own starts lower; one whose memory is not known as it was.
        let by_memory = self
            .video_memory
            .map_or(QualityTier::Ultra, crate::video_memory::highest_tier_for);
        QualityTier::High.min(by_memory)
    }

    /// The report as lines of text.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "GPU: {} ({}, {})",
                self.adapter, self.backend, self.device_type
            ),
            format!(
                "driver: {}  ids: vendor {:#06x} device {:#06x}",
                if self.driver.is_empty() {
                    "unknown"
                } else {
                    &self.driver
                },
                self.vendor_device.0,
                self.vendor_device.1
            ),
            format!("limits requested: {}", self.limit_tier.name()),
        ];
        for (name, value) in &self.limits {
            lines.push(format!("  {name} = {value}"));
        }
        lines.push(if self.features.is_empty() {
            "features: none".to_string()
        } else {
            format!(
                "features ({}): {}",
                self.features.len(),
                self.features.join(", ")
            )
        });
        if !self.missing_downlevel.is_empty() {
            lines.push(format!(
                "missing downlevel capabilities: {}",
                self.missing_downlevel.join(", ")
            ));
        }
        lines.push(match self.video_memory {
            Some(bytes) => format!("video memory: {} MiB of its own", bytes >> 20),
            None => {
                "video memory: not known (a chip that shares the main memory is not asked, or the system does not say)"
                    .to_owned()
            }
        });
        if let Some((formats, modes)) = &self.surface {
            lines.push(format!("surface formats: {}", formats.join(", ")));
            lines.push(format!("present modes: {}", modes.join(", ")));
        }
        for (format, counts) in &self.msaa {
            lines.push(if counts.is_empty() {
                format!("msaa {format}: none")
            } else {
                let counts: Vec<String> = counts.iter().map(|c| format!("{c}x")).collect();
                format!("msaa {format}: {}", counts.join(" "))
            });
        }
        lines
    }

    fn collect(
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        tier: LimitTier,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Self {
        let info = adapter.get_info();
        let device_type = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => "discrete GPU",
            wgpu::DeviceType::IntegratedGpu => "integrated GPU",
            wgpu::DeviceType::VirtualGpu => "virtual GPU",
            wgpu::DeviceType::Cpu => "software (CPU)",
            wgpu::DeviceType::Other => "other",
        };
        let driver = match (info.driver.is_empty(), info.driver_info.is_empty()) {
            (true, true) => String::new(),
            (false, true) => info.driver.clone(),
            (true, false) => info.driver_info.clone(),
            (false, false) => format!("{} {}", info.driver, info.driver_info),
        };
        let surface = surface.map(|s| {
            let caps = s.get_capabilities(adapter);
            (
                caps.formats.iter().map(|f| format!("{f:?}")).collect(),
                caps.present_modes
                    .iter()
                    .map(|m| format!("{m:?}"))
                    .collect(),
            )
        });
        let adapter_specific = device
            .features()
            .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
        let msaa = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Depth32Float,
        ]
        .into_iter()
        .map(|format| {
            let flags = adapter.get_texture_format_features(format).flags;
            // Only 4 (and 1) are guaranteed; the others need the adapter-specific format features on the device.
            let counts = [2u32, 4, 8, 16]
                .into_iter()
                .filter(|&n| n == 4 || adapter_specific)
                .filter(|&n| flags.sample_count_supported(n))
                .collect();
            (format!("{format:?}"), counts)
        })
        .collect();
        let downlevel = adapter.get_downlevel_capabilities();
        let (adapter_name, bus_id) = (info.name.clone(), info.device_pci_bus_id.clone());
        let discrete = info.device_type == wgpu::DeviceType::DiscreteGpu;
        Self {
            adapter: info.name,
            backend: format!("{:?}", info.backend),
            device_type: device_type.to_string(),
            driver,
            vendor_device: (info.vendor, info.device),
            limit_tier: tier,
            limits: limit_rows(&device.limits()),
            features: device
                .features()
                .iter_names()
                .map(|(name, _)| name.to_string())
                .collect(),
            missing_downlevel: wgpu::DownlevelFlags::all()
                .difference(downlevel.flags)
                .iter_names()
                .map(|(name, _)| name.to_string())
                .collect(),
            surface,
            msaa,
            video_memory: crate::video_memory::dedicated_bytes(&adapter_name, &bus_id, discrete),
        }
    }
}

/// The limits worth reporting (the ones the renderer sizes things by).
pub fn limit_rows(limits: &wgpu::Limits) -> Vec<(String, u64)> {
    let row = |name: &str, value: u64| (name.to_string(), value);
    vec![
        row(
            "max_texture_dimension_2d",
            u64::from(limits.max_texture_dimension_2d),
        ),
        row(
            "max_texture_array_layers",
            u64::from(limits.max_texture_array_layers),
        ),
        row("max_bind_groups", u64::from(limits.max_bind_groups)),
        row(
            "max_bindings_per_bind_group",
            u64::from(limits.max_bindings_per_bind_group),
        ),
        row(
            "max_sampled_textures_per_shader_stage",
            u64::from(limits.max_sampled_textures_per_shader_stage),
        ),
        row(
            "max_uniform_buffer_binding_size",
            limits.max_uniform_buffer_binding_size,
        ),
        row(
            "max_storage_buffer_binding_size",
            limits.max_storage_buffer_binding_size,
        ),
        row("max_buffer_size", limits.max_buffer_size),
        row(
            "max_storage_buffers_per_shader_stage",
            u64::from(limits.max_storage_buffers_per_shader_stage),
        ),
        row("max_vertex_buffers", u64::from(limits.max_vertex_buffers)),
        row(
            "max_color_attachments",
            u64::from(limits.max_color_attachments),
        ),
    ]
}

/// The wgpu objects the renderer lives on, with the settings they were made from.
pub(crate) struct Gpu {
    pub instance: wgpu::Instance,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub format: wgpu::TextureFormat,
    pub lost: LostSignal,
    pub report: DeviceReport,
    pub config: GpuConfig,
    /// How a window surface blends with what is behind it (`Auto` without a surface).
    pub alpha_mode: wgpu::CompositeAlphaMode,
    /// What a window surface's frames are made for: drawn into, and copied from when the surface allows it (the
    /// refraction reads a copy of the picture, T04-078).
    pub surface_usage: wgpu::TextureUsages,
    /// The pipeline cache of the device, where there is one (T05-008).
    pub pipeline_store: Option<PipelineStore>,
}

/// The format a word of [`SURFACE_FORMAT_ENV`] names (any case, with or without `_`/`-`).
pub fn parse_surface_format(word: &str) -> Option<wgpu::TextureFormat> {
    let word: String = word
        .trim()
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    match word.as_str() {
        "rgba8unorm" => Some(wgpu::TextureFormat::Rgba8Unorm),
        "rgba8unormsrgb" => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        "bgra8unorm" => Some(wgpu::TextureFormat::Bgra8Unorm),
        "bgra8unormsrgb" => Some(wgpu::TextureFormat::Bgra8UnormSrgb),
        _ => None,
    }
}

/// The format of a window surface that offers `offered`: the first that is not sRGB (the renderer's shaders write
/// values as they are stored, as the PC does), unless `forced` is one of `offered`. Returns the choice and a line to log
/// when `forced` was ignored.
pub fn choose_surface_format(
    offered: &[wgpu::TextureFormat],
    forced: Option<wgpu::TextureFormat>,
) -> Option<(wgpu::TextureFormat, Option<String>)> {
    if let Some(forced) = forced {
        if offered.contains(&forced) {
            return Some((forced, None));
        }
        let own = choose_surface_format(offered, None)?;
        let note = format!(
            "{SURFACE_FORMAT_ENV}={forced:?} is not offered by the surface ({offered:?}); using {:?}",
            own.0
        );
        return Some((own.0, Some(note)));
    }
    offered
        .iter()
        .copied()
        .find(|f| !f.is_srgb())
        .or_else(|| offered.first().copied())
        .map(|f| (f, None))
}

/// The backends to enable for a window, or `None` to leave wgpu's own default.
///
/// On `android` only one, unless one was chosen (T03-124): wgpu makes a surface for every enabled backend, and Android's Vulkan
/// takes the window for itself even on a phone with no Vulkan device, so that OpenGL, which is there for just that phone, cannot
/// have it any more ("already connected to another API").
fn window_backends(
    choice: BackendChoice,
    android: bool,
    has_vulkan: impl FnOnce() -> bool,
) -> Option<wgpu::Backends> {
    choice.backends().or_else(|| {
        android.then(|| {
            if has_vulkan() {
                wgpu::Backends::VULKAN
            } else {
                wgpu::Backends::GL
            }
        })
    })
}

/// What `make` gives for `config`, and when it fails and no graphics API was chosen, what it gives with OpenGL (T03-166): a
/// driver can list a device and then fail to open it, as old phones' Vulkan does. The first try is gone by then, with its hold
/// on the window. When both fail the first error is the one to tell.
pub(crate) fn or_with_opengl<T, E: std::fmt::Display>(
    config: &GpuConfig,
    mut make: impl FnMut(&GpuConfig) -> Result<T, E>,
) -> Result<T, E> {
    let first = match make(config) {
        Err(e) if config.backend == BackendChoice::Auto => e,
        done => return done,
    };
    tracing::warn!("the renderer did not start ({first}); trying OpenGL");
    let gl = GpuConfig {
        backend: BackendChoice::Gl,
        ..config.clone()
    };
    make(&gl).map_err(|second| {
        tracing::warn!("nor with OpenGL: {second}");
        first
    })
}

/// Whether there is a Vulkan device wgpu can use. Needs no window.
fn has_vulkan() -> bool {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(descriptor);
    !pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)).is_empty()
}

/// A new instance for `config`: with only the chosen backend if one was chosen. With a `display` it is one for a window.
pub(crate) fn make_instance(
    config: &GpuConfig,
    display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>,
) -> wgpu::Instance {
    let (backends, mut descriptor) = match display {
        Some(display) => (
            window_backends(config.backend, cfg!(target_os = "android"), has_vulkan),
            wgpu::InstanceDescriptor::new_with_display_handle(display),
        ),
        None => (
            config.backend.backends(),
            wgpu::InstanceDescriptor::new_without_display_handle(),
        ),
    };
    if let Some(backends) = backends {
        descriptor.backends = backends;
    }
    wgpu::Instance::new(descriptor)
}

/// Ask for an adapter (hardware first, then software, as `config` allows) and a device on it, trying
/// each [`LimitTier`] in turn. Registers the device-lost callback on the device it returns.
pub(crate) async fn request_gpu(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    format_override: Option<wgpu::TextureFormat>,
    config: &GpuConfig,
) -> Result<Gpu, RenderError> {
    let mut last_error = String::from("no adapter returned");
    let profile = LimitsProfile::from_env();
    if profile != LimitsProfile::Native {
        tracing::info!("{LIMITS_ENV}: pretending to be a {profile:?} GPU");
    }
    for &fallback in crate::golden::adapter_modes(config.force_software) {
        let options = wgpu::RequestAdapterOptions {
            power_preference: config.power.to_wgpu(),
            force_fallback_adapter: fallback,
            compatible_surface: surface,
            ..Default::default()
        };
        let adapter = match instance.request_adapter(&options).await {
            Ok(adapter) => adapter,
            Err(e) => {
                last_error = e.to_string();
                continue;
            }
        };
        let adapter_limits = adapter.limits();
        let mut offered = profile.features(adapter.features());
        // The pipeline cache is asked for only where there is a folder for it.
        if config.pipeline_cache_dir.is_none() {
            offered.remove(wgpu::Features::PIPELINE_CACHE);
        }
        let mut device_error = String::new();
        let mut made = None;
        for tier in LimitTier::ORDER {
            let mut features = offered;
            if tier == LimitTier::Least {
                // The timer of the developer overlay marks the ends of a frame with empty compute passes.
                features.remove(wgpu::Features::TIMESTAMP_QUERY);
            }
            let descriptor = wgpu::DeviceDescriptor {
                label: Some("ss2 device"),
                // Block-compressed textures (the game's DXT data) when the adapter has them.
                // The adapter-specific format features let the multisample counts beyond the guaranteed 1 and 4 (2 and 8)
                // be used where the adapter has them (the report lists them).
                required_features: features,
                required_limits: profile.limits(tier, &adapter_limits),
                memory_hints: MEMORY_BLOCKS,
                ..Default::default()
            };
            match adapter.request_device(&descriptor).await {
                Ok(pair) => {
                    made = Some((pair, tier));
                    break;
                }
                Err(e) => device_error = format!("{} limits: {e}", tier.name()),
            }
        }
        let Some(((device, queue), tier)) = made else {
            last_error = device_error;
            continue;
        };
        let lost = LostSignal::new();
        // A picture that fails is not the end of a game; without a window (the tests, the stills) it is. A device that fails
        // every picture for ten seconds is taken for a lost one (T03-101).
        if surface.is_some() {
            crate::gpu_errors::go_on_after_errors(&device, &lost);
        }
        {
            let lost = lost.clone();
            device.set_device_lost_callback(move |reason, message| {
                // Dropping a device on purpose reports "Destroyed" too: not an error.
                if reason == wgpu::DeviceLostReason::Destroyed {
                    tracing::debug!("GPU device destroyed: {message}");
                } else {
                    tracing::error!("GPU device lost ({reason:?}): {message}");
                }
                lost.set(format!("{reason:?}: {message}"));
            });
        }
        let forced = std::env::var(SURFACE_FORMAT_ENV).ok().and_then(|word| {
            let format = parse_surface_format(&word);
            if format.is_none() {
                tracing::warn!(
                    "{SURFACE_FORMAT_ENV}={word:?} is not rgba8unorm, rgba8unormsrgb, bgra8unorm or bgra8unormsrgb; ignored"
                );
            }
            format
        });
        let format = match (format_override, surface) {
            (Some(f), _) => f,
            (None, Some(s)) => {
                let (format, note) =
                    choose_surface_format(&s.get_capabilities(&adapter).formats, forced)
                        .ok_or_else(|| RenderError::Surface("surface reports no formats".into()))?;
                if let Some(note) = note {
                    tracing::warn!("{note}");
                }
                format
            }
            (None, None) => forced.unwrap_or(wgpu::TextureFormat::Rgba8Unorm),
        };
        tracing::info!("colour target format: {format:?}");
        let alpha_mode = surface
            .and_then(|s| s.get_capabilities(&adapter).alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);
        let surface_usage = surface.map_or(wgpu::TextureUsages::RENDER_ATTACHMENT, |s| {
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | (s.get_capabilities(&adapter).usages & wgpu::TextureUsages::COPY_SRC)
        });
        let mut report = DeviceReport::collect(&adapter, &device, tier, surface);
        for (_, counts) in &mut report.msaa {
            *counts = msaa_offered(
                adapter.get_info().backend,
                profile.msaa(std::mem::take(counts)),
            );
        }
        for line in report.lines() {
            tracing::info!("{line}");
        }
        let colour_counts = report
            .msaa
            .iter()
            .find(|(f, _)| f.as_str() == format!("{:?}", format.remove_srgb_suffix()))
            .map(|(_, counts)| counts.clone())
            .unwrap_or_default();
        for problem in limit_problems(&device.limits(), &colour_counts) {
            tracing::warn!("GPU limits: {problem}");
        }
        // Before the first pipeline is made: every one of this device goes through it.
        let pipeline_store = config
            .pipeline_cache_dir
            .as_deref()
            .and_then(|dir| PipelineStore::open(&device, &adapter.get_info(), dir));
        return Ok(Gpu {
            instance: instance.clone(),
            device,
            queue,
            format,
            lost,
            report,
            config: config.clone(),
            alpha_mode,
            surface_usage,
            pipeline_store,
        });
    }
    if crate::golden::adapter_required() {
        // Not `NoAdapter`: the tests skip on that one, and this run must not pass on nothing.
        return Err(RenderError::Device(format!(
            "no GPU adapter, and {} says there must be one: {last_error}",
            crate::golden::REQUIRE_ADAPTER_ENV
        )));
    }
    Err(RenderError::NoAdapter(last_error))
}

/// One test at a time may own a GPU device: tests that make or destroy devices while others do the same in this process hung the run
/// (twice, under load, on the software and the hardware adapters), as the integration tests found before (`docs/GOLDEN_IMAGES.md`).
#[cfg(test)]
pub(crate) fn gpu_test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_words_are_understood_in_any_case_and_unknown_ones_are_not() {
        assert_eq!(BackendChoice::parse("Vulkan"), Some(BackendChoice::Vulkan));
        assert_eq!(BackendChoice::parse(" DX12 "), Some(BackendChoice::Dx12));
        assert_eq!(BackendChoice::parse("d3d12"), Some(BackendChoice::Dx12));
        assert_eq!(BackendChoice::parse("metal"), Some(BackendChoice::Metal));
        assert_eq!(BackendChoice::parse("GLES"), Some(BackendChoice::Gl));
        assert_eq!(BackendChoice::parse("auto"), Some(BackendChoice::Auto));
        assert_eq!(BackendChoice::parse(""), Some(BackendChoice::Auto));
        assert_eq!(BackendChoice::parse("directx11"), None);
        assert_eq!(BackendChoice::parse("vulkan,gl"), None);
        for choice in [
            BackendChoice::Auto,
            BackendChoice::Vulkan,
            BackendChoice::Dx12,
            BackendChoice::Metal,
            BackendChoice::Gl,
        ] {
            assert_eq!(BackendChoice::parse(choice.name()), Some(choice));
        }
    }

    #[test]
    fn each_backend_choice_enables_exactly_its_backend_and_auto_enables_none_explicitly() {
        assert_eq!(BackendChoice::Auto.backends(), None);
        assert_eq!(
            BackendChoice::Vulkan.backends(),
            Some(wgpu::Backends::VULKAN)
        );
        assert_eq!(BackendChoice::Dx12.backends(), Some(wgpu::Backends::DX12));
        assert_eq!(BackendChoice::Metal.backends(), Some(wgpu::Backends::METAL));
        assert_eq!(BackendChoice::Gl.backends(), Some(wgpu::Backends::GL));
    }

    #[test]
    fn surface_format_words_are_understood() {
        use wgpu::TextureFormat as F;
        assert_eq!(parse_surface_format("rgba8unorm"), Some(F::Rgba8Unorm));
        assert_eq!(
            parse_surface_format(" Rgba8_Unorm_Srgb "),
            Some(F::Rgba8UnormSrgb)
        );
        assert_eq!(parse_surface_format("BGRA8-UNORM"), Some(F::Bgra8Unorm));
        assert_eq!(
            parse_surface_format("bgra8unormsrgb"),
            Some(F::Bgra8UnormSrgb)
        );
        assert_eq!(parse_surface_format("rgba16float"), None);
        assert_eq!(parse_surface_format(""), None);
    }

    #[test]
    fn a_surface_takes_the_first_linear_format_unless_an_offered_one_is_forced() {
        use wgpu::TextureFormat as F;
        let phone = [F::Rgba8UnormSrgb, F::Rgba8Unorm, F::Rgba16Float];
        assert_eq!(
            choose_surface_format(&phone, None),
            Some((F::Rgba8Unorm, None))
        );
        assert_eq!(
            choose_surface_format(&phone, Some(F::Rgba8UnormSrgb)),
            Some((F::Rgba8UnormSrgb, None))
        );
        let (format, note) = choose_surface_format(&phone, Some(F::Bgra8Unorm)).unwrap();
        assert_eq!(format, F::Rgba8Unorm);
        assert!(note.unwrap().contains(SURFACE_FORMAT_ENV));
        // Only sRGB offered: it is taken, as before.
        assert_eq!(
            choose_surface_format(&[F::Bgra8UnormSrgb], None),
            Some((F::Bgra8UnormSrgb, None))
        );
        assert_eq!(choose_surface_format(&[], None), None);
    }

    #[test]
    fn limit_profile_words_are_understood_and_a_pretended_phone_keeps_four_and_eight_samples() {
        assert_eq!(LimitsProfile::parse("MALI"), Some(LimitsProfile::Mali));
        assert_eq!(
            LimitsProfile::parse("downlevel"),
            Some(LimitsProfile::Downlevel)
        );
        assert_eq!(LimitsProfile::parse(""), Some(LimitsProfile::Native));
        assert_eq!(LimitsProfile::parse("adreno"), None);
        assert!(msaa_offered(wgpu::Backend::Gl, vec![2, 4, 8]).is_empty());
        assert_eq!(
            msaa_offered(wgpu::Backend::Dx12, vec![2, 4, 8]),
            vec![2, 4, 8]
        );
        assert_eq!(LimitsProfile::Mali.msaa(vec![2, 4, 8]), vec![4, 8]);
        assert_eq!(LimitsProfile::Native.msaa(vec![2, 4, 8]), vec![2, 4, 8]);
        let mali = LimitsProfile::Mali.limits(LimitTier::Default, &wgpu::Limits::default());
        assert_eq!(mali.max_texture_dimension_2d, 8192);
        assert_eq!(mali.max_uniform_buffer_binding_size, 65536);
        assert_eq!(mali.max_storage_buffer_binding_size, 128 << 20);
        let features = wgpu::Features::all();
        assert!(
            !LimitsProfile::Mali
                .features(features)
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        );
        assert!(
            LimitsProfile::Native
                .features(features)
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        );
        // ASTC only where the game's own compression is missing.
        let astc = wgpu::Features::TEXTURE_COMPRESSION_ASTC;
        assert!(!LimitsProfile::Native.features(features).contains(astc));
        assert!(LimitsProfile::Mali.features(features).contains(astc));
        let phone = features - wgpu::Features::TEXTURE_COMPRESSION_BC;
        assert!(LimitsProfile::Native.features(phone).contains(astc));
        assert!(!LimitsProfile::Mali.features(features - astc).contains(astc));
    }

    #[test]
    fn what_the_renderer_needs_is_found_missing_or_fine() {
        // The Mali's numbers from the first phone log: nothing missing, a lack of 2x is only a note.
        let mali = LimitsProfile::Mali.limits(LimitTier::Default, &wgpu::Limits::default());
        assert!(limit_problems(&mali, &[4, 8]).len() == 1);
        assert!(limit_problems(&mali, &[2, 4, 8]).is_empty());
        let poor = wgpu::Limits {
            max_sampled_textures_per_shader_stage: 8,
            max_uniform_buffer_binding_size: 4096,
            max_texture_dimension_2d: 1024,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert_eq!(limit_problems(&poor, &[2]).len(), 3);
        assert!(
            NEEDED_UNIFORM_BINDING
                <= wgpu::Limits::downlevel_defaults().max_uniform_buffer_binding_size
        );
        assert!(
            NEEDED_SAMPLED_TEXTURES
                <= wgpu::Limits::downlevel_defaults().max_sampled_textures_per_shader_stage
        );
    }

    #[test]
    fn power_words_are_understood() {
        assert_eq!(PowerChoice::parse("LOW"), Some(PowerChoice::Low));
        assert_eq!(PowerChoice::parse("battery"), Some(PowerChoice::Low));
        assert_eq!(PowerChoice::parse("integrated"), Some(PowerChoice::Low));
        assert_eq!(PowerChoice::parse("high"), Some(PowerChoice::High));
        assert_eq!(PowerChoice::parse("performance"), Some(PowerChoice::High));
        assert_eq!(PowerChoice::parse("medium"), None);
        assert_eq!(
            PowerChoice::High.to_wgpu(),
            wgpu::PowerPreference::HighPerformance
        );
        assert_eq!(PowerChoice::Low.to_wgpu(), wgpu::PowerPreference::LowPower);
    }

    #[test]
    fn nothing_set_gives_the_default_configuration_without_warnings() {
        let parsed = GpuConfig::from_values(None, None, None);
        assert_eq!(parsed.config, GpuConfig::default());
        assert!(parsed.warnings.is_empty());
        assert!(!parsed.config.force_software);
    }

    #[test]
    fn set_values_are_used() {
        let parsed = GpuConfig::from_values(Some("vulkan"), Some("low"), Some("1"));
        assert_eq!(
            parsed.config,
            GpuConfig {
                backend: BackendChoice::Vulkan,
                power: PowerChoice::Low,
                force_software: true,
                pipeline_cache_dir: None,
            }
        );
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn a_word_that_is_not_understood_is_a_warning_and_the_default_not_a_failure() {
        let parsed = GpuConfig::from_values(Some("glide"), Some("turbo"), Some("0"));
        assert_eq!(parsed.config, GpuConfig::default());
        assert_eq!(parsed.warnings.len(), 2, "{:?}", parsed.warnings);
        assert!(parsed.warnings[0].contains("glide") && parsed.warnings[0].contains(BACKEND_ENV));
        assert!(parsed.warnings[1].contains("turbo") && parsed.warnings[1].contains(POWER_ENV));
        // One bad word does not spoil a good one next to it.
        let parsed = GpuConfig::from_values(Some("glide"), Some("low"), None);
        assert_eq!(parsed.config.power, PowerChoice::Low);
        assert_eq!(parsed.config.backend, BackendChoice::Auto);
        assert_eq!(parsed.warnings.len(), 1);
    }

    #[test]
    fn the_default_tier_asks_for_wgpus_defaults_and_the_downlevel_one_for_less_but_keeps_the_adapters_textures()
     {
        let adapter = wgpu::Limits {
            max_texture_dimension_2d: 4096,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert_eq!(LimitTier::ORDER[0], LimitTier::Default, "best tier first");
        assert_eq!(LimitTier::Default.limits(&adapter), wgpu::Limits::default());
        let large = wgpu::Limits {
            max_texture_dimension_2d: 16384,
            ..wgpu::Limits::default()
        };
        assert_eq!(LimitTier::Default.limits(&large), large, "a wide window");
        let down = LimitTier::Downlevel.limits(&adapter);
        assert_eq!(down.max_texture_dimension_2d, 4096);
        assert!(
            down.max_bind_groups <= wgpu::Limits::default().max_bind_groups,
            "downlevel asks for no more than the default"
        );
        assert!(
            down.max_texture_dimension_2d < wgpu::Limits::default().max_texture_dimension_2d,
            "and for smaller textures when the adapter has no more"
        );
        assert!(
            down.check_limits(&adapter),
            "an adapter that offers `adapter` can give these limits"
        );
    }

    /// T03-166: OpenGL is tried once when the first choice fails, not when it works or was chosen; of two failures the first is told.
    #[test]
    fn opengl_is_tried_when_the_first_choice_does_not_start() {
        let tries = |backend, works: &[BackendChoice]| {
            let config = GpuConfig {
                backend,
                ..GpuConfig::default()
            };
            let mut asked = Vec::new();
            let got = or_with_opengl(&config, |c| {
                asked.push(c.backend);
                if works.contains(&c.backend) {
                    Ok(c.backend)
                } else {
                    Err(c.backend.name())
                }
            });
            (asked, got)
        };
        use BackendChoice::{Auto, Gl, Vulkan};
        assert_eq!(tries(Auto, &[Auto, Gl]), (vec![Auto], Ok(Auto)));
        assert_eq!(tries(Auto, &[Gl]), (vec![Auto, Gl], Ok(Gl)));
        assert_eq!(tries(Auto, &[]), (vec![Auto, Gl], Err(Auto.name())));
        assert_eq!(tries(Vulkan, &[Gl]), (vec![Vulkan], Err(Vulkan.name())));
    }

    #[test]
    fn a_phone_without_vulkan_gets_its_window_for_opengl_alone() {
        use wgpu::Backends;
        let auto = BackendChoice::Auto;
        assert_eq!(
            window_backends(auto, true, || false),
            Some(Backends::GL),
            "with Vulkan enabled beside it OpenGL cannot have the window"
        );
        assert_eq!(window_backends(auto, true, || true), Some(Backends::VULKAN));
        // A PC keeps wgpu's own choice, and what a player chose stands everywhere; neither has to look.
        let not_asked = || panic!("nothing to look for");
        assert_eq!(window_backends(auto, false, not_asked), None);
        assert_eq!(
            window_backends(BackendChoice::Gl, true, not_asked),
            Some(Backends::GL)
        );
    }

    #[test]
    fn a_device_with_opengl_es_3_0_is_not_turned_away() {
        // What Android's emulator offers with OpenGL: neither compute shaders nor storage buffers.
        let adapter = wgpu::Limits {
            max_texture_dimension_2d: 8192,
            ..wgpu::Limits::downlevel_webgl2_defaults()
        };
        let fits = |tier: &LimitTier| tier.limits(&adapter).check_limits(&adapter);
        assert_eq!(
            LimitTier::ORDER.into_iter().find(fits),
            Some(LimitTier::Least)
        );
        let least = LimitTier::Least.limits(&adapter);
        assert_eq!(least.max_texture_dimension_2d, 8192);
        assert_eq!(limit_problems(&least, &[2, 4]), Vec::<String>::new());
        // A PC can pretend to be one.
        let profile = LimitsProfile::parse("least").expect("a word for it");
        assert_eq!(profile.limits(LimitTier::Default, &adapter), least);
    }

    #[test]
    fn the_lost_signal_keeps_the_first_reason_and_rearms_when_taken() {
        let signal = LostSignal::new();
        assert!(!signal.is_set());
        assert_eq!(signal.take(), None);
        let from_callback = signal.clone();
        from_callback.set("first");
        signal.set("second");
        assert!(signal.is_set());
        assert_eq!(signal.take().as_deref(), Some("first"));
        assert!(!signal.is_set());
        signal.set("third");
        assert_eq!(signal.take().as_deref(), Some("third"));
    }

    #[test]
    fn a_lost_device_is_rebuilt_a_limited_number_of_times_within_the_window() {
        let mut tracker = RecoveryTracker::new(RecoveryPolicy {
            max_rebuilds: 3,
            window_ms: 1000,
            bad_surface_frames: 30,
        });
        assert_eq!(tracker.device_lost(0), Verdict::RebuildDevice);
        assert_eq!(tracker.device_lost(10), Verdict::RebuildDevice);
        assert_eq!(tracker.device_lost(20), Verdict::RebuildDevice);
        assert_eq!(tracker.recent_rebuilds(), 3);
        assert_eq!(
            tracker.device_lost(30),
            Verdict::GiveUp,
            "a fourth loss within the window is not worth another try"
        );
        assert_eq!(
            tracker.device_lost(999),
            Verdict::GiveUp,
            "the first rebuild (at 0) is still inside the window at 999"
        );
        assert_eq!(
            tracker.device_lost(1000),
            Verdict::RebuildDevice,
            "at 1000 the first one has left the window (exactly window_ms old)"
        );
    }

    #[test]
    fn a_device_that_is_lost_again_at_once_is_given_time_before_the_next_rebuild() {
        let ms = std::time::Duration::from_millis;
        let mut tracker = RecoveryTracker::default();
        assert_eq!(tracker.settle(), ms(0));
        tracker.device_lost(5000);
        assert_eq!(tracker.settle(), ms(0), "the first is rebuilt at once");
        tracker.device_lost(5100);
        assert_eq!(tracker.settle(), ms(900));
        tracker.device_lost(6300);
        assert_eq!(tracker.settle(), ms(0), "that was long enough");
    }

    #[test]
    fn a_driver_that_is_away_for_a_moment_is_asked_again_and_not_for_ever() {
        let error = || RenderError::Surface("no adapter".into());
        let (mut waited, mut calls) = (std::time::Duration::ZERO, 0);
        let made = make_patiently(
            |d| waited += d,
            || {
                calls += 1;
                if calls < 4 { Err(error()) } else { Ok(calls) }
            },
        );
        assert_eq!(made.ok(), Some(4));
        assert_eq!(waited, 3 * DEVICE_RETRY);
        // One that never comes back: an error, before the system calls the window hung.
        let (mut waited, mut calls) = (std::time::Duration::ZERO, 0);
        let made: Result<(), _> = make_patiently(
            |d| waited += d,
            || {
                calls += 1;
                Err(error())
            },
        );
        assert!(made.is_err());
        assert_eq!(calls, DEVICE_TRIES);
        assert!(waited < std::time::Duration::from_secs(5), "{waited:?}");
        // One that works at once waits for nothing.
        let made = make_patiently(|_| panic!("no wait"), || Ok(1));
        assert_eq!(made.ok(), Some(1));
    }

    #[test]
    fn rebuilds_that_are_far_apart_never_add_up() {
        let mut tracker = RecoveryTracker::new(RecoveryPolicy {
            max_rebuilds: 1,
            window_ms: 100,
            bad_surface_frames: 30,
        });
        for i in 0..20u64 {
            assert_eq!(tracker.device_lost(i * 100), Verdict::RebuildDevice, "{i}");
        }
        assert_eq!(tracker.recent_rebuilds(), 1);
    }

    #[test]
    fn a_lost_surface_is_reconfigured_and_only_a_long_run_of_them_rebuilds_the_device() {
        let mut tracker = RecoveryTracker::new(RecoveryPolicy {
            max_rebuilds: 3,
            window_ms: 60_000,
            bad_surface_frames: 5,
        });
        for _ in 0..4 {
            assert_eq!(tracker.surface_unusable(0), Verdict::Reconfigure);
        }
        assert_eq!(
            tracker.surface_unusable(0),
            Verdict::RebuildDevice,
            "the fifth bad frame in a row"
        );
        assert_eq!(tracker.recent_rebuilds(), 1);
        for _ in 0..4 {
            assert_eq!(
                tracker.surface_unusable(1),
                Verdict::Reconfigure,
                "the run starts again after a rebuild"
            );
        }
    }

    #[test]
    fn a_good_frame_ends_the_run_of_bad_surface_frames() {
        let mut tracker = RecoveryTracker::new(RecoveryPolicy {
            max_rebuilds: 3,
            window_ms: 60_000,
            bad_surface_frames: 3,
        });
        for _ in 0..100 {
            assert_eq!(tracker.surface_unusable(0), Verdict::Reconfigure);
            assert_eq!(tracker.surface_unusable(0), Verdict::Reconfigure);
            tracker.frame_ok();
        }
        assert_eq!(tracker.recent_rebuilds(), 0);
    }

    #[test]
    fn a_surface_that_never_comes_back_ends_in_giving_up_and_stays_given_up() {
        let mut tracker = RecoveryTracker::new(RecoveryPolicy {
            max_rebuilds: 2,
            window_ms: 60_000,
            bad_surface_frames: 2,
        });
        let verdicts: Vec<Verdict> = (0..8).map(|_| tracker.surface_unusable(0)).collect();
        assert_eq!(
            verdicts,
            [
                Verdict::Reconfigure,
                Verdict::RebuildDevice,
                Verdict::Reconfigure,
                Verdict::RebuildDevice,
                Verdict::Reconfigure,
                Verdict::GiveUp,
                Verdict::GiveUp,
                Verdict::GiveUp,
            ]
        );
    }

    fn sample_report() -> DeviceReport {
        DeviceReport {
            adapter: "Test GPU 9000".into(),
            backend: "Vulkan".into(),
            device_type: "discrete GPU".into(),
            driver: "testdrv 1.2".into(),
            vendor_device: (0x10de, 0x2684),
            limit_tier: LimitTier::Default,
            limits: vec![("max_texture_dimension_2d".into(), 16384)],
            features: vec!["TIMESTAMP_QUERY".into(), "PUSH_CONSTANTS".into()],
            missing_downlevel: vec![],
            surface: Some((
                vec!["Bgra8Unorm".into(), "Rgba16Float".into()],
                vec!["Fifo".into(), "Mailbox".into()],
            )),
            msaa: vec![
                ("Bgra8Unorm".into(), vec![2, 4]),
                ("Depth32Float".into(), vec![]),
            ],
            video_memory: Some(8 << 30),
        }
    }

    #[test]
    fn the_report_reads_as_lines() {
        let lines = sample_report().lines();
        assert_eq!(
            lines,
            [
                "GPU: Test GPU 9000 (Vulkan, discrete GPU)",
                "driver: testdrv 1.2  ids: vendor 0x10de device 0x2684",
                "limits requested: default",
                "  max_texture_dimension_2d = 16384",
                "features (2): TIMESTAMP_QUERY, PUSH_CONSTANTS",
                "video memory: 8192 MiB of its own",
                "surface formats: Bgra8Unorm, Rgba16Float",
                "present modes: Fifo, Mailbox",
                "msaa Bgra8Unorm: 2x 4x",
                "msaa Depth32Float: none",
            ]
        );
    }

    #[test]
    fn the_report_shows_what_a_weak_device_lacks_and_says_so_when_there_is_no_driver_name() {
        let mut report = sample_report();
        report.driver.clear();
        report.features.clear();
        report.surface = None;
        report.missing_downlevel = vec!["COMPUTE_SHADERS".into(), "INDIRECT_EXECUTION".into()];
        report.limit_tier = LimitTier::Downlevel;
        let lines = report.lines();
        assert!(lines[1].starts_with("driver: unknown  ids:"), "{lines:?}");
        assert!(lines.contains(&"limits requested: downlevel".to_string()));
        assert!(lines.contains(&"features: none".to_string()));
        assert!(
            lines.contains(
                &"missing downlevel capabilities: COMPUTE_SHADERS, INDIRECT_EXECUTION".to_string()
            ),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.starts_with("surface formats")),
            "no surface, no surface lines"
        );
    }

    #[test]
    fn only_a_cpu_adapter_is_software() {
        let mut report = sample_report();
        assert!(!report.is_software());
        report.device_type = "software (CPU)".into();
        assert!(report.is_software());
    }

    #[test]
    fn a_card_is_not_replaced_by_the_software_renderer() {
        let mut report = sample_report();
        assert!(same_kind(true, &report).is_ok());
        report.device_type = "software (CPU)".into();
        assert!(same_kind(true, &report).is_err());
        assert!(
            same_kind(false, &report).is_ok(),
            "a machine that never had one keeps what it has"
        );
    }

    #[test]
    fn the_default_tier_follows_what_the_adapter_turned_out_to_be() {
        // The sample report is a discrete GPU with a generous limit: High.
        assert_eq!(sample_report().default_quality_tier(), QualityTier::High);

        let mut virtual_gpu = sample_report();
        virtual_gpu.device_type = "virtual GPU".into();
        assert_eq!(virtual_gpu.default_quality_tier(), QualityTier::High);

        let mut integrated = sample_report();
        integrated.device_type = "integrated GPU".into();
        assert_eq!(integrated.default_quality_tier(), QualityTier::Medium);

        // A phone's chip that OpenGL has no word for (T04-193).
        let mut nameless = sample_report();
        nameless.device_type = "other".into();
        assert_eq!(nameless.tier_on(true), QualityTier::Medium);
        assert_eq!(nameless.tier_on(false), QualityTier::High);

        let mut software = sample_report();
        software.device_type = "software (CPU)".into();
        assert_eq!(software.default_quality_tier(), QualityTier::Low);

        // An integrated GPU with a tiny texture limit (a very old or constrained device) is Low even though
        // it is not reported as software.
        let mut weak_integrated = sample_report();
        weak_integrated.device_type = "integrated GPU".into();
        weak_integrated.limits = vec![("max_texture_dimension_2d".into(), 2048)];
        assert_eq!(weak_integrated.default_quality_tier(), QualityTier::Low);

        // A discrete GPU somehow reporting a tiny limit is still Low: the limit wins over the device type.
        let mut weak_discrete = sample_report();
        weak_discrete.limits = vec![("max_texture_dimension_2d".into(), 1024)];
        assert_eq!(weak_discrete.default_quality_tier(), QualityTier::Low);

        // T04-157: a discrete card with little memory of its own starts lower; the sample's 8 GiB and a card that cannot
        // say are as before.
        for (bytes, tier) in [
            (256u64 << 20, QualityTier::Low),
            (512 << 20, QualityTier::Medium),
            (768 << 20, QualityTier::Medium),
            (1 << 30, QualityTier::High),
            (2 << 30, QualityTier::High),
        ] {
            let mut small = sample_report();
            small.video_memory = Some(bytes);
            assert_eq!(small.default_quality_tier(), tier, "{} MiB", bytes >> 20);
        }
        let mut unknown = sample_report();
        unknown.video_memory = None;
        assert_eq!(unknown.default_quality_tier(), QualityTier::High);

        // No max_texture_dimension_2d row at all reads as 0: Low.
        let mut no_limits = sample_report();
        no_limits.limits = vec![];
        assert_eq!(no_limits.default_quality_tier(), QualityTier::Low);

        // Never Ultra: that is only ever an explicit choice.
        for tier in [QualityTier::Low, QualityTier::Medium, QualityTier::High] {
            assert_ne!(tier, QualityTier::Ultra);
        }
    }

    #[test]
    fn the_limit_rows_name_what_they_hold() {
        let limits = wgpu::Limits {
            max_texture_dimension_2d: 1234,
            max_buffer_size: 99,
            ..wgpu::Limits::default()
        };
        let rows = limit_rows(&limits);
        let get = |name: &str| rows.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
        assert_eq!(get("max_texture_dimension_2d"), Some(1234));
        assert_eq!(get("max_buffer_size"), Some(99));
        assert_eq!(
            get("max_bind_groups"),
            Some(u64::from(limits.max_bind_groups))
        );
    }

    #[test]
    fn a_real_device_reports_itself() {
        let _gpu = crate::gpu::gpu_test_guard();
        let config = GpuConfig::from_env();
        let instance = make_instance(&config, None);
        let gpu = match pollster::block_on(request_gpu(&instance, None, None, &config)) {
            Ok(gpu) => gpu,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(error) => panic!("device creation failed: {error}"),
        };
        let lines = gpu.report.lines();
        eprintln!(
            "{}",
            lines.join(
                "
"
            )
        );
        assert!(lines[0].starts_with("GPU: "), "{lines:?}");
        assert!(!gpu.report.adapter.is_empty());
        assert!(!gpu.report.backend.is_empty());
        let texture = gpu
            .report
            .limits
            .iter()
            .find(|(n, _)| n == "max_texture_dimension_2d")
            .map(|(_, v)| *v)
            .unwrap();
        assert!(
            texture >= 2048,
            "even the weakest device draws a 2048 texture: {texture}"
        );
        assert!(gpu.report.surface.is_none(), "offscreen has no surface");
        assert_eq!(
            gpu.report.msaa.len(),
            3,
            "one line per checked format: {lines:?}"
        );
        assert!(!gpu.lost.is_set(), "a fresh device is not lost");

        // The best tier that the adapter can give is the one that was used.
        let options = wgpu::RequestAdapterOptions {
            power_preference: config.power.to_wgpu(),
            force_fallback_adapter: gpu.report.is_software(),
            compatible_surface: None,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).unwrap();
        if wgpu::Limits::default().check_limits(&adapter.limits()) {
            assert_eq!(
                gpu.report.limit_tier,
                LimitTier::Default,
                "an adapter that can give the default limits is asked for them"
            );
        }
    }
}
