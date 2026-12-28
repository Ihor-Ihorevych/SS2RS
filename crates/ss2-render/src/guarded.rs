//! GPU objects that may fail to be made, without the picture going with them (T04-153).
//!
//! A graphics driver can refuse one shader, one texture, one buffer, and wgpu then hands back an *invalid* object all
//! the same: the error reaches the device's handler, and every command buffer that uses the object is refused whole.
//! A pipeline kept in a cache after a failed creation therefore loses every picture from then on, not just what it
//! draws. The objects here are made inside error scopes ([`attempt`]) so that a failure is known at once, logged with
//! what it was (once, for the object is made once), and answered in the way that costs the picture least:
//!
//! - a pipeline of a pass that adds to the picture ([`render_pipeline`]) is replaced by a *null* pipeline: the same
//!   targets, depth and sampling, a shader that draws nothing. Every draw that used it goes on being recorded and does
//!   nothing, so no draw site needs a check and a healthy frame pays nothing;
//! - a pipeline of a pass that transforms the picture (anti-aliasing, bloom, gamma) is [`try_render_pipeline`]: the
//!   owner gets `None` and leaves the pass out;
//! - a texture ([`texture`]) comes back as `None`: the owner uses a placeholder, or leaves out what it was for.
//!
//! Nothing here is per draw or per frame: the scopes surround a creation, which costs milliseconds anyway.

use crate::gpu_errors::describe;
use crate::made::NotedDevice;

/// Run `make` with the device's validation, out-of-memory and internal errors caught: what it made, or the first
/// error. A driver that refuses a shader reports an internal error, not a validation one. On the native back ends the
/// scopes' answers are ready at once.
pub(crate) fn attempt<T>(
    device: &wgpu::Device,
    make: impl FnOnce() -> T,
) -> Result<T, wgpu::Error> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = make();
    // Last in, first out.
    let validation = pollster::block_on(validation.pop());
    let memory = pollster::block_on(memory.pop());
    let internal = pollster::block_on(internal.pop());
    match validation.or(memory).or(internal) {
        None => Ok(made),
        Some(error) => Err(error),
    }
}

/// The pipelines of [`Device`](wgpu::Device) made as [`render_pipeline`] and [`render_pipeline_or_null`], as methods so
/// that a call reads like the one it replaces.
pub(crate) trait GuardedDevice {
    /// [`render_pipeline`].
    fn create_render_pipeline_guarded(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::RenderPipeline;
    /// [`render_pipeline_or_null`].
    fn pipeline_or_null(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> (wgpu::RenderPipeline, bool);
}

impl GuardedDevice for wgpu::Device {
    fn create_render_pipeline_guarded(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::RenderPipeline {
        render_pipeline(self, desc)
    }

    fn pipeline_or_null(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> (wgpu::RenderPipeline, bool) {
        render_pipeline_or_null(self, desc)
    }
}

/// How many different failures are logged; the rest are counted.
const LOGGED: usize = 40;

thread_local! {
    /// How many objects this thread could not make, and the driver's words for the last one: an outer error scope
    /// ([`Renderer::checked`](crate::Renderer::checked), the shader reload) does not see what [`attempt`] caught.
    static FAILED: std::cell::RefCell<(u64, String)> = const { std::cell::RefCell::new((0, String::new())) };
}

/// How many objects this thread could not make so far.
pub(crate) fn failures() -> u64 {
    FAILED.with(|f| f.borrow().0)
}

/// The driver's words for the last object this thread could not make.
pub(crate) fn last_failure() -> String {
    FAILED.with(|f| f.borrow().1.clone())
}

/// What was logged already, so that an object tried again every frame says so once.
static LOGGED_LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Say in the log what was being made and what the driver said, once for the same words.
fn report(what: &str, detail: &str, error: &wgpu::Error) {
    FAILED.with(|f| {
        let mut f = f.borrow_mut();
        f.0 += 1;
        f.1 = error.to_string();
    });
    let line = format!("{} [{detail}]", describe(&format!("making {what}"), error));
    let mut seen = LOGGED_LINES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if seen.len() < LOGGED && !seen.contains(&line) {
        tracing::error!("{line}");
        seen.push(line);
    }
}

/// A pipeline of a pass that adds to the picture: `desc` made, or, when the driver refuses it, a null pipeline that
/// draws nothing and is compatible with whatever the pass binds (see the module doc). Logged once.
pub(crate) fn render_pipeline(
    device: &wgpu::Device,
    desc: &wgpu::RenderPipelineDescriptor<'_>,
) -> wgpu::RenderPipeline {
    render_pipeline_or_null(device, desc).0
}

/// [`render_pipeline`], and whether `desc` itself was made (`false`: the pipeline is the null one). For a pass that
/// transforms the picture (anti-aliasing, bloom, gamma): its owner then leaves the pass out, for a null pipeline there
/// would blank the picture.
pub(crate) fn render_pipeline_or_null(
    device: &wgpu::Device,
    desc: &wgpu::RenderPipelineDescriptor<'_>,
) -> (wgpu::RenderPipeline, bool) {
    match try_render_pipeline(device, desc) {
        Some(pipeline) => (pipeline, true),
        None => (null_pipeline(device, desc), false),
    }
}

/// `desc` made, or `None` (logged once) when the driver refuses it.
pub(crate) fn try_render_pipeline(
    device: &wgpu::Device,
    desc: &wgpu::RenderPipelineDescriptor<'_>,
) -> Option<wgpu::RenderPipeline> {
    let label = desc.label.unwrap_or("unnamed");
    let refused;
    let desc = if refused_on_purpose(label) {
        refused = wgpu::RenderPipelineDescriptor {
            vertex: wgpu::VertexState {
                entry_point: Some("no_such_entry_point"),
                ..desc.vertex.clone()
            },
            ..desc.clone()
        };
        &refused
    } else {
        desc
    };
    crate::made::pipeline();
    // T05-008: with what the driver learned in earlier runs, where there is such a thing. It may only save time: a
    // pipeline that fails with it is made without.
    if let Some(store) = crate::pipeline_cache::of(device) {
        let with_cache = wgpu::RenderPipelineDescriptor {
            cache: Some(store.for_a_pipeline()),
            ..desc.clone()
        };
        match attempt(device, || device.create_render_pipeline(&with_cache)) {
            Ok(pipeline) => return Some(pipeline),
            Err(error) => {
                tracing::debug!("the pipeline \"{label}\" with the pipeline cache: {error}");
            }
        }
    }
    match attempt(device, || device.create_render_pipeline(desc)) {
        Ok(pipeline) => Some(pipeline),
        Err(error) => {
            let targets: Vec<String> = desc
                .fragment
                .iter()
                .flat_map(|f| f.targets.iter().flatten())
                .map(|t| format!("{:?}", t.format))
                .collect();
            let detail = format!(
                "the pipeline \"{label}\", targets [{}], {} samples",
                targets.join(", "),
                desc.multisample.count
            );
            report("a pipeline", &detail, &error);
            None
        }
    }
}

/// A pipeline with `desc`'s targets, depth and sampling whose shader draws nothing and writes nothing. It has no
/// bindings and no vertex inputs: wgpu lets a draw bind more than a pipeline uses.
fn null_pipeline(
    device: &wgpu::Device,
    desc: &wgpu::RenderPipelineDescriptor<'_>,
) -> wgpu::RenderPipeline {
    let outputs = desc.fragment.as_ref().map_or(0, |f| f.targets.len());
    let mut source = String::from(
        "@vertex fn vs_null() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0, 0.0, 2.0, 1.0); }\n",
    );
    if outputs > 0 {
        source.push_str("struct Out {\n");
        for i in 0..outputs {
            source.push_str(&format!("  @location({i}) c{i}: vec4<f32>,\n"));
        }
        source.push_str("}\n@fragment fn fs_null() -> Out {\n  var o: Out;\n");
        for i in 0..outputs {
            source.push_str(&format!("  o.c{i} = vec4<f32>(0.0);\n"));
        }
        source.push_str("  return o;\n}\n");
    }
    let module = device.noted_shader(wgpu::ShaderModuleDescriptor {
        label: Some("null"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let targets: Vec<Option<wgpu::ColorTargetState>> = desc
        .fragment
        .iter()
        .flat_map(|f| f.targets.iter())
        .map(|t| {
            t.as_ref().map(|t| wgpu::ColorTargetState {
                format: t.format,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })
        })
        .collect();
    let null = wgpu::RenderPipelineDescriptor {
        label: Some("null"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_null"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..desc.primitive
        },
        depth_stencil: desc.depth_stencil.clone().map(|mut d| {
            d.depth_write_enabled = Some(false);
            d.stencil.write_mask = 0;
            d
        }),
        multisample: wgpu::MultisampleState {
            alpha_to_coverage_enabled: false,
            ..desc.multisample
        },
        fragment: desc.fragment.as_ref().map(|_| wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_null"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    };
    match attempt(device, || device.create_render_pipeline(&null)) {
        Ok(pipeline) => pipeline,
        Err(error) => {
            // The device cannot make even this: the frame will be refused, and the recovery of the device takes over.
            report("a stand-in pipeline", "nothing to fall back on", &error);
            device.create_render_pipeline(&null)
        }
    }
}

/// A diagnostic for a small card (T04-157): every texture, target or buffer made here whose size is over this many MiB is refused
/// as out of memory, and nothing is made. A card that is nearly full refuses the large ones first; this makes the game meet that
/// without a full card: `SS2_GPU_REFUSE_OVER_MIB=64` and a level at 3840x2160 show what each size does.
pub const REFUSE_OVER_ENV: &str = "SS2_GPU_REFUSE_OVER_MIB";

thread_local! {
    static OVER: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The size in bytes over which an object is refused, from [`REFUSE_OVER_ENV`] (whole MiB, one or more) or a test.
fn refuse_over() -> Option<u64> {
    if let Some(bytes) = OVER.with(std::cell::Cell::get) {
        return Some(bytes);
    }
    static FROM_ENV: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *FROM_ENV.get_or_init(|| {
        std::env::var(REFUSE_OVER_ENV)
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|mib| *mib >= 1)
            .map(|mib| mib << 20)
    })
}

/// The error of a card that is pretended to be full, for an object of `bytes`.
fn pretend_full(bytes: u64) -> Option<wgpu::Error> {
    refuse_over()
        .filter(|limit| bytes > *limit)
        .map(|limit| wgpu::Error::OutOfMemory {
            source: Box::new(std::io::Error::other(format!(
                "{REFUSE_OVER_ENV} refuses what is over {} MiB",
                limit >> 20
            ))),
        })
}

/// For tests, here and of an owner that has to answer a card without room: objects over `bytes` are refused as out of memory, on
/// this thread, until the returned guard is dropped. Nothing is filled; the refusal is made in our own code.
pub fn pretend_over(bytes: u64) -> Full {
    OVER.with(|o| o.set(Some(bytes)));
    Full
}

/// What [`pretend_over`] gives back: the refusal ends when it is dropped.
pub struct Full;

impl Drop for Full {
    fn drop(&mut self) {
        OVER.with(|o| o.set(None));
    }
}

/// The bytes a texture of `desc` takes (every level and sample; a driver may pad).
pub(crate) fn texture_bytes(desc: &wgpu::TextureDescriptor<'_>) -> u64 {
    let (bw, bh) = desc.format.block_dimensions();
    let each = u64::from(
        desc.format
            .block_copy_size(Some(wgpu::TextureAspect::DepthOnly))
            .or_else(|| desc.format.block_copy_size(None))
            .unwrap_or(4),
    );
    (0..desc.mip_level_count.max(1))
        .map(|level| {
            let w = u64::from((desc.size.width >> level).max(1).div_ceil(bw));
            let h = u64::from((desc.size.height >> level).max(1).div_ceil(bh));
            w * h * each
        })
        .sum::<u64>()
        * u64::from(desc.size.depth_or_array_layers)
        * u64::from(desc.sample_count.max(1))
}

/// A buffer of `desc` made, or `None` (logged once) when the driver refuses it or has no room.
pub(crate) fn buffer(
    device: &wgpu::Device,
    desc: &wgpu::BufferDescriptor<'_>,
) -> Option<wgpu::Buffer> {
    crate::made::buffer(desc.size);
    let made = match pretend_full(desc.size) {
        Some(error) => Err(error),
        None => attempt(device, || device.create_buffer(desc)),
    };
    made.map_err(|error| {
        let label = desc.label.unwrap_or("unnamed");
        report(
            "a buffer",
            &format!("the buffer \"{label}\", {} bytes", desc.size),
            &error,
        );
    })
    .ok()
}

/// [`buffer`] holding `desc.contents`.
pub(crate) fn buffer_init(
    device: &wgpu::Device,
    desc: &wgpu::util::BufferInitDescriptor<'_>,
) -> Option<wgpu::Buffer> {
    use wgpu::util::DeviceExt;
    let bytes = desc.contents.len() as u64;
    crate::made::buffer(bytes);
    let made = match pretend_full(bytes) {
        Some(error) => Err(error),
        None => attempt(device, || device.create_buffer_init(desc)),
    };
    made.map_err(|error| {
        let label = desc.label.unwrap_or("unnamed");
        report(
            "a buffer",
            &format!("the buffer \"{label}\", {bytes} bytes"),
            &error,
        );
    })
    .ok()
}

/// `desc` made, or `None` (logged once, with its size and format) when the driver refuses it: too large, a format
/// it does not take, out of memory.
pub(crate) fn texture(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor<'_>,
) -> Option<wgpu::Texture> {
    made_texture(device, desc, 0, |desc| device.create_texture(desc))
}

/// [`texture`] with `data` written into it (the levels of each layer together, as
/// [`wgpu::util::DeviceExt::create_texture_with_data`] takes them): a refused upload is caught with the texture.
pub(crate) fn texture_with_data(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    desc: &wgpu::TextureDescriptor<'_>,
    data: &[u8],
) -> Option<wgpu::Texture> {
    use wgpu::util::DeviceExt;
    made_texture(device, desc, data.len() as u64, |desc| {
        device.create_texture_with_data(queue, desc, wgpu::util::TextureDataOrder::LayerMajor, data)
    })
}

fn made_texture(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor<'_>,
    bytes: u64,
    make: impl FnOnce(&wgpu::TextureDescriptor<'_>) -> wgpu::Texture,
) -> Option<wgpu::Texture> {
    crate::made::texture(bytes);
    let label = desc.label.unwrap_or("unnamed");
    let refused;
    let desc = if refused_on_purpose(label) {
        refused = wgpu::TextureDescriptor {
            sample_count: 3,
            ..desc.clone()
        };
        &refused
    } else {
        desc
    };
    let made = match pretend_full(texture_bytes(desc)) {
        Some(error) => Err(error),
        None => attempt(device, || make(desc)),
    };
    match made {
        Ok(texture) => Some(texture),
        Err(error) => {
            let detail = format!(
                "the texture \"{label}\", {}x{}x{}, {} levels, {:?}",
                desc.size.width,
                desc.size.height,
                desc.size.depth_or_array_layers,
                desc.mip_level_count,
                desc.format
            );
            report("a texture", &detail, &error);
            None
        }
    }
}

#[cfg(test)]
thread_local! {
    static REFUSED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether a test asked for the object labelled `label` to be refused by the driver.
#[cfg(test)]
fn refused_on_purpose(label: &str) -> bool {
    REFUSED.with(|r| r.borrow().iter().any(|wanted| wanted == label))
}

#[cfg(not(test))]
#[inline(always)]
fn refused_on_purpose(_label: &str) -> bool {
    false
}

/// For tests: the pipelines and textures labelled `label` are made invalid (a vertex entry point that is
/// not there, a sample count no device has), as a driver's refusal makes them, until this is dropped.
#[cfg(test)]
pub(crate) struct Refusal(String);

#[cfg(test)]
pub(crate) fn refuse(label: &str) -> Refusal {
    REFUSED.with(|r| r.borrow_mut().push(label.to_owned()));
    Refusal(label.to_owned())
}

#[cfg(test)]
impl Drop for Refusal {
    fn drop(&mut self) {
        REFUSED.with(|r| {
            let mut r = r.borrow_mut();
            if let Some(i) = r.iter().position(|l| *l == self.0) {
                r.remove(i);
            }
        });
    }
}
