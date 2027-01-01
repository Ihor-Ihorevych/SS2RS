//! The wgpu renderer: windowed or offscreen; quads, text, images, 9-slice, scissor and render targets.

use std::sync::Arc;
use std::time::Instant;

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::scene_data::{Bloom, Fog, MeshData, TexelFormat, TextureData};
use ss2_render_api::skinning::SkinnedMeshData;
use ss2_render_api::texture_sampling::WorldSampling;
use ss2_render_api::{Aabb, Camera, DebugLine};

use crate::bloom::BloomGpu;
use crate::fxaa::FxaaGpu;
use crate::gamma::{GammaGpu, GammaRamp};
use crate::gpu_timer::GpuTimer;
use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;
use ss2_ui::scale::ScreenMetrics;
use ss2_ui::{Canvas, Color, DrawList, Vec2};
use wgpu::util::DeviceExt;

use crate::batch::Vertex;
use crate::bc::TextureMemory;
use crate::gpu::{self, Gpu, GpuConfig, LostSignal, RecoveryTracker, Verdict};
use crate::images::{GpuImage, ImageStore, Recipe, Source};
use crate::pipeline_cache::PipelineStore;
use crate::plan::{BatchKind, Plan};
use crate::text::TextPainter;
use crate::ui_frame::{ImageHandle, ListAndFrame, UiFrame, UiScene, replay_order, would_loop};
use crate::viewmodel::ViewModel;
use crate::world::{
    MeshHandle, SkinnedDraw, SkinnedMeshHandle, SkyBatch, TextureHandle, WorldBatch, WorldGpu,
};

/// Why the renderer could not be created or could not draw.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// No usable GPU adapter (or software fallback) exists.
    #[error("no suitable GPU adapter: {0}")]
    NoAdapter(String),
    /// Device creation, drawing or readback failed.
    #[error("device error: {0}")]
    Device(String),
    /// The window surface could not be created or used.
    #[error("surface error: {0}")]
    Surface(String),
    /// The GPU device was lost and could not be rebuilt (or has been lost too often in a row).
    #[error("GPU device lost: {0}")]
    DeviceLost(String),
    /// An image could not be made or used: a bad size, an unknown or destroyed handle, or a render target that
    /// would be drawn into itself.
    #[error("image error: {0}")]
    Image(String),
    /// World data could not be uploaded or used: bad mesh or texture data, an unsupported texture format, or a
    /// handle from before the world was dropped.
    #[error("world error: {0}")]
    World(String),
    /// The graphics card has no room for what was asked of it (T04-157): the text says what it was. Nothing of it was made. The
    /// level cannot be sent, or the texture detail has to be lowered: [`NO_ROOM`] starts its text.
    #[error("the graphics card has no room: {0}")]
    OutOfMemory(String),
}

/// How the text of a [`RenderError::OutOfMemory`] begins, for an owner that only has the text.
pub const NO_ROOM: &str = "the graphics card has no room";

/// What recovery has done so far (for a log line, an overlay or a test).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// How many times the device (and adapter) was made again after it was lost.
    pub device_rebuilds: u32,
    /// How many times the window surface was configured again.
    pub surface_reconfigures: u32,
    /// Frames not drawn because the surface was outdated or lost.
    pub frames_skipped: u32,
}

/// What the GPU memory holds ([`Renderer::gpu_memory`], T03-108).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuMemory {
    /// Live allocations.
    pub allocations: usize,
    /// Their bytes.
    pub allocated_bytes: u64,
    /// The bytes of the memory blocks they live in, free parts included.
    pub reserved_bytes: u64,
    /// Allocations by label: the label, how many, their bytes; the largest first.
    pub by_label: Vec<(String, usize, u64)>,
}

/// Reads a picture of the install again by the name it was made with ([`Renderer::create_image_named`]).
pub type ImageReloader = Arc<dyn Fn(&str) -> Option<ImageRgba8> + Send + Sync>;

/// An RGBA8 image (row-major, tightly packed, 4 bytes per pixel).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRgba8 {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

enum Target {
    Window {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    Offscreen {
        texture: wgpu::Texture,
    },
    /// A window whose surface has been given up (Android destroys it when the app goes to the background and makes a
    /// new one when it comes back, T03-008): the device, the images and the world stay, nothing is drawn, and
    /// [`Renderer::attach_surface`] puts a new surface on the configuration kept here.
    Parked {
        config: wgpu::SurfaceConfiguration,
    },
    /// Only while the device is being rebuilt.
    Detached,
}

/// The two pipelines of the interface: straight and premultiplied alpha.
fn ui_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::RenderPipeline) {
    let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
        label: Some("ui"),
        source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
            "shader.wgsl",
            include_str!("shader.wgsl"),
        )),
    });
    let make_pipeline = |label: &str, fragment: &str, blend: wgpu::BlendState| {
        device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let straight = make_pipeline("ui", "fs_main", wgpu::BlendState::ALPHA_BLENDING);
    let premultiplied = make_pipeline(
        "ui premultiplied",
        "fs_premultiplied",
        wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
    );
    (straight, premultiplied)
}

/// Draws a [`DrawList`] to a window or to an offscreen image.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    /// Straight-alpha blending (uploaded images, flat quads).
    pipeline: wgpu::RenderPipeline,
    /// Premultiplied blending (render targets).
    pipeline_premultiplied: wgpu::RenderPipeline,
    /// What the two are built with, kept to build them again ([`Renderer::reload_shader`]).
    ui_layout: wgpu::PipelineLayout,
    bind_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    /// The sampler bind groups, indexed by `Filter` (nearest, linear).
    samplers: [wgpu::BindGroup; 2],
    /// A white texel, bound for flat quads.
    white: wgpu::BindGroup,
    images: ImageStore,
    /// Reads a named picture again ([`Renderer::create_image_named`]); the new renderer of a rebuilt device has the same one.
    image_reloader: Option<ImageReloader>,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    vertex_capacity: u64,
    text: TextPainter,
    world: WorldGpu,
    /// Samples per pixel the world is drawn with ([`Renderer::set_msaa`]); 1 is no multisampling.
    msaa: u32,
    /// The most samples the card has had room for (T04-157): lowered when the world's targets were refused, and kept, so that
    /// the owner's wish for more is not asked again every frame.
    msaa_cap: u32,
    /// The most the world's render scale may be for the same reason (1.0: no limit).
    scale_cap: f32,
    /// The world's targets were refused even at the smallest picture, and the player was told.
    out_of_room_said: bool,
    /// The size the render-scale target was refused at.
    scaled_refused: Option<(u32, u32)>,
    /// What was said to the player about running short of memory, not yet taken ([`Renderer::take_memory_notes`]).
    memory_notes: Vec<String>,
    /// The world samplers' anisotropy and skipped mips ([`Renderer::set_world_sampling`]).
    sampling: WorldSampling,
    /// The bloom chain and the blooms of the next frames ([`Renderer::set_blooms`]).
    bloom: BloomGpu,
    blooms: Vec<Bloom>,
    /// The video option scaling every bloom ([`Renderer::set_bloom_bias`]).
    bloom_bias: f32,
    /// A test draws the bloom the way it was drawn before T04-156 (an intermediate texture, copied at the end) to see that
    /// the picture is the same.
    bloom_copies: bool,
    /// Whether the outline pass drawn last was timed and so begins the next picture's commands (T04-159).
    outline_stamped: bool,
    /// The same for the picture being encoded.
    picture_outlined: bool,
    /// The display gamma ramp pass and the ramp in force ([`Renderer::set_gamma_ramp`]).
    gamma: GammaGpu,
    gamma_ramp: GammaRamp,
    /// The colour correction of the picture ([`Renderer::set_color_correction`]).
    color_correction: Option<[[f32; 3]; 3]>,
    /// The share of the window the world (and bloom) are rendered at before being upscaled to it (roadmap
    /// T04-020b, [`Renderer::set_render_scale`]); the UI is always drawn at the window's own resolution. 1.0
    /// draws the world straight into the window (no offscreen target, no upscale pass).
    render_scale: f32,
    /// The player's UI size ([`Renderer::set_ui_scale`]).
    ui_scale: f32,
    /// What the system covers along the window's edges ([`Renderer::set_ui_insets`]).
    ui_insets: ss2_ui::hud::Insets,
    /// How long the last frame waited for the window's next picture ([`Renderer::picture_wait`]).
    picture_wait: std::time::Duration,
    /// Whether the pictures of a window wait for [`Renderer::show_held_picture`] ([`Renderer::hold_pictures`]), and the one
    /// that does, with whether the surface is to be configured after it.
    hold_pictures: bool,
    held: Option<(wgpu::SurfaceTexture, bool)>,
    /// Whether an offscreen renderer draws its frames too ([`Renderer::set_offscreen_frames`]).
    offscreen_frames: bool,
    /// The offscreen target the world (and bloom) are drawn into when `render_scale < 1.0`, its bind group (for
    /// the upscale pass) and the size it was made at; remade when that size changes.
    scaled_target: Option<(
        wgpu::Texture,
        wgpu::TextureView,
        wgpu::BindGroup,
        (u32, u32),
    )>,
    /// The out-of-memory and validation errors caught so far by [`Renderer::checked`] and the start-up.
    gpu_problems: u32,
    /// The timestamp queries of the passes, when the device has them, and whether they run ([`Renderer::set_gpu_timing`]).
    timer: Option<GpuTimer>,
    timing: bool,
    /// Whether FXAA smooths the world ([`Renderer::set_fxaa`]) and its pass, made when it is first asked for.
    fxaa: bool,
    fxaa_gpu: Option<FxaaGpu>,
    /// The six vertices of the full-window quad the render-scale upscale pass draws, rewritten every frame it
    /// runs. Kept separate from `vertices` (the UI's own buffer) so the two writes never race for one frame.
    blit_vertices: wgpu::Buffer,
    instance: wgpu::Instance,
    config: GpuConfig,
    /// What the driver learned about our pipelines, kept between runs where there is such a thing (T05-008).
    pipeline_store: Option<PipelineStore>,
    lost: LostSignal,
    report: gpu::DeviceReport,
    tracker: RecoveryTracker,
    stats: RenderStats,
    started: Instant,
}

/// What the pass of the interface begins with.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Under {
    /// One colour: there is no world.
    Clear(wgpu::Color),
    /// What the picture holds: the world was drawn into it.
    Kept,
    /// The world from its smaller target, stretched over the picture. In the pass of the interface and not in one before it:
    /// a phone's chip would write the whole picture to memory in between and read it back (T04-177).
    Upscale,
}

/// `size` scaled by `scale` and rounded, never below 1x1 (roadmap T04-020b).
fn scaled_size(size: (u32, u32), scale: f32) -> (u32, u32) {
    (
        ((size.0 as f32 * scale).round() as u32).max(1),
        ((size.1 as f32 * scale).round() as u32).max(1),
    )
}

fn to_wgpu_color(c: Color) -> wgpu::Color {
    wgpu::Color {
        r: c.0[0] as f64,
        g: c.0[1] as f64,
        b: c.0[2] as f64,
        a: c.0[3] as f64,
    }
}

impl Renderer {
    /// The pipeline cache of this device (T05-008).
    #[cfg(test)]
    pub(crate) fn pipeline_store(&self) -> Option<&PipelineStore> {
        self.pipeline_store.as_ref()
    }

    /// Whether textures can be transparent black past their edge on this device (else they hold the edge).
    #[cfg(test)]
    pub(crate) fn has_texture_borders(&self) -> bool {
        self.device
            .features()
            .contains(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER)
    }

    /// Create a renderer drawing into a window. `display` is the window system's display handle
    /// (for winit: `event_loop.owned_display_handle()`), `target` the window. When the graphics API of the first choice is
    /// there but does not work, OpenGL is tried before this fails (T03-166).
    pub fn new_windowed(
        display: impl wgpu::wgt::WgpuHasDisplayHandle + Clone,
        target: impl Into<wgpu::SurfaceTarget<'static>> + Clone,
        size: (u32, u32),
        vsync: bool,
    ) -> Result<Renderer, RenderError> {
        gpu::or_with_opengl(&GpuConfig::from_env(), |config| {
            let display = Box::new(display.clone());
            Self::new_windowed_with(config, display, target.clone().into(), size, vsync)
        })
    }

    fn new_windowed_with(
        gpu_config: &GpuConfig,
        display: Box<dyn wgpu::wgt::WgpuHasDisplayHandle>,
        target: wgpu::SurfaceTarget<'static>,
        size: (u32, u32),
        vsync: bool,
    ) -> Result<Renderer, RenderError> {
        let instance = gpu::make_instance(gpu_config, Some(display));
        let surface = instance
            .create_surface(target)
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        let gpu = pollster::block_on(gpu::request_gpu(
            &instance,
            Some(&surface),
            None,
            gpu_config,
        ))?;
        let config = wgpu::SurfaceConfiguration {
            usage: gpu.surface_usage,
            format: gpu.format,
            width: size.0.max(1),
            height: size.1.max(1),
            present_mode: present_mode(vsync),
            alpha_mode: gpu.alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        if size.0 > 0 && size.1 > 0 {
            surface.configure(&gpu.device, &config);
        }
        Ok(Self::build(gpu, Target::Window { surface, config }, size))
    }

    /// Create a renderer drawing into an offscreen RGBA8 texture. Tries a hardware adapter and
    /// then a software fallback; returns [`RenderError::NoAdapter`] if neither exists.
    pub fn new_offscreen(size: (u32, u32)) -> Result<Renderer, RenderError> {
        Self::new_offscreen_with(size, &GpuConfig::from_env())
    }

    /// [`Renderer::new_offscreen`] with the configuration given instead of read from the environment.
    pub(crate) fn new_offscreen_with(
        size: (u32, u32),
        gpu_config: &GpuConfig,
    ) -> Result<Renderer, RenderError> {
        let instance = gpu::make_instance(gpu_config, None);
        let gpu = pollster::block_on(gpu::request_gpu(&instance, None, None, gpu_config))?;
        let texture = capture_texture(&gpu.device, gpu.format, (size.0.max(1), size.1.max(1)))?;
        Ok(Self::build(gpu, Target::Offscreen { texture }, size))
    }

    fn build(gpu: Gpu, target: Target, size: (u32, u32)) -> Renderer {
        // T04-001b: what the start-up asks of the device is checked, and a failure is said in the log.
        let scopes = crate::gpu_errors::begin(&gpu.device);
        let Gpu {
            instance,
            device,
            queue,
            format,
            lost,
            report,
            config,
            alpha_mode: _,
            surface_usage: _,
            pipeline_store,
        } = gpu;
        let uniform = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewport"),
            contents: bytemuck::cast_slice(&[size.0.max(1) as f32, size.1.max(1) as f32, 0.0, 0.0]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sampler layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            }],
        });
        let sampler_group = |label: &str, filter: wgpu::FilterMode| {
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: wgpu::MipmapFilterMode::Nearest,
                ..Default::default()
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &sampler_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                }],
            })
        };
        let samplers = [
            sampler_group("nearest", wgpu::FilterMode::Nearest),
            sampler_group("linear", wgpu::FilterMode::Linear),
        ];
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui layout"),
            bind_group_layouts: &[Some(&bgl), Some(&texture_layout), Some(&sampler_layout)],
            immediate_size: 0,
        });
        let (pipeline, pipeline_premultiplied) = ui_pipelines(&device, &layout, format);
        let white_texture = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("white texel"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255, 255, 255, 255],
        );
        let white = texture_group(&device, &texture_layout, &white_texture, "white texel");
        let vertex_capacity = 6 * 256;
        let vertices = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("quad vertices"),
            size: vertex_capacity * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let text = TextPainter::new(&device, &queue, format);
        let world = WorldGpu::new(&device, &queue, format, 1, 0, Default::default());
        let bloom = BloomGpu::new(&device, format);
        let gamma = GammaGpu::new(&device, format);
        let timer = GpuTimer::new(&device, &queue);
        let blit_vertices = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("render-scale upscale quad"),
            size: 6 * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut renderer = Renderer {
            device,
            queue,
            target,
            size,
            format,
            pipeline,
            pipeline_premultiplied,
            ui_layout: layout,
            bind_group,
            texture_layout,
            samplers,
            white,
            images: ImageStore::default(),
            image_reloader: None,
            uniform,
            vertices,
            vertex_capacity,
            text,
            world,
            msaa: 1,
            msaa_cap: u32::MAX,
            scale_cap: 1.0,
            out_of_room_said: false,
            scaled_refused: None,
            memory_notes: Vec::new(),
            sampling: WorldSampling::default(),
            bloom,
            blooms: Vec::new(),
            bloom_bias: crate::bloom::DEFAULT_BLOOM_BIAS,
            bloom_copies: false,
            outline_stamped: false,
            picture_outlined: false,
            gamma,
            gamma_ramp: GammaRamp::default(),
            color_correction: None,
            render_scale: 1.0,
            ui_scale: 1.0,
            ui_insets: ss2_ui::hud::Insets::default(),
            picture_wait: std::time::Duration::ZERO,
            hold_pictures: false,
            held: None,
            offscreen_frames: false,
            scaled_target: None,
            fxaa: false,
            fxaa_gpu: None,
            timer,
            timing: false,
            blit_vertices,
            instance,
            config,
            pipeline_store,
            lost,
            report,
            tracker: RecoveryTracker::default(),
            stats: RenderStats::default(),
            started: Instant::now(),
            gpu_problems: 0,
        };
        renderer.gpu_problems += scopes.end("starting the renderer").len() as u32;
        if let Some(store) = &renderer.pipeline_store {
            store.started();
        }
        renderer
    }

    /// A renderer on an offscreen `texture` of any format (tests of the other formats).
    #[cfg(test)]
    pub(crate) fn from_gpu_for_tests(
        gpu: Gpu,
        texture: wgpu::Texture,
        size: (u32, u32),
    ) -> Renderer {
        Self::build(gpu, Target::Offscreen { texture }, size)
    }

    /// The device, to make it fail on purpose (tests of the error scopes).
    #[cfg(test)]
    pub(crate) fn device_for_tests(&self) -> &wgpu::Device {
        &self.device
    }

    /// The device's queue, for the same tests.
    #[cfg(test)]
    pub(crate) fn queue_for_tests(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Destroy the GPU device, as a driver reset would (tests of recovery).
    #[cfg(test)]
    pub(crate) fn destroy_device_for_tests(&self) {
        self.device.destroy();
    }

    /// What the adapter and device turned out to be (also logged at start-up).
    pub fn report(&self) -> &gpu::DeviceReport {
        &self.report
    }

    /// What recovery has done so far.
    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// Which targets of the world's picture are held now (its depth, its multisampled colour, the weapon's own depth), for the tests
    /// that must say something on a backend whose allocator reports nothing.
    #[cfg(test)]
    pub(crate) fn held_world_targets(&self) -> (bool, bool, bool) {
        self.world.held_targets()
    }

    /// What the GPU memory is holding now, from the allocator's own report (T03-108): the number of live allocations and their
    /// bytes, the bytes reserved in blocks, and the allocations by label (count and bytes), the largest first. Waits for the
    /// GPU's work to finish first, so that what was let go of is gone. `None` for a backend that does not report its memory.
    pub fn gpu_memory(&self) -> Option<GpuMemory> {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let report = self.device.generate_allocator_report()?;
        let mut by_label: std::collections::BTreeMap<String, (usize, u64)> = Default::default();
        for a in &report.allocations {
            let label = if a.name.is_empty() { "--" } else { &a.name };
            let e = by_label.entry(label.to_owned()).or_default();
            e.0 += 1;
            e.1 += a.size;
        }
        let mut by_label: Vec<_> = by_label.into_iter().map(|(l, (n, b))| (l, n, b)).collect();
        by_label.sort_by_key(|a| std::cmp::Reverse(a.2));
        Some(GpuMemory {
            allocations: report.allocations.len(),
            allocated_bytes: report.total_allocated_bytes,
            reserved_bytes: report.total_reserved_bytes,
            by_label,
        })
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Notice a lost device (the callback only sets a flag) and rebuild it. `Ok(true)` if it was
    /// rebuilt now, `Err` if it was lost too often to try again.
    fn check_device(&mut self) -> Result<bool, RenderError> {
        // The loss is reported while the device is polled; this is a quick no-wait poll.
        let _ = self.device.poll(wgpu::PollType::Poll);
        let Some(reason) = self.lost.take() else {
            return Ok(false);
        };
        match self.tracker.device_lost(self.now_ms()) {
            Verdict::GiveUp => Err(RenderError::DeviceLost(reason)),
            _ => {
                std::thread::sleep(self.tracker.settle());
                self.rebuild_device(&reason).map(|()| true)
            }
        }
    }

    /// Ask for a new adapter and device, put the surface (or the offscreen texture) on it and
    /// rebuild every GPU object. Everything the renderer holds is made again from the draw lists, so
    /// nothing is lost but the frame in flight.
    fn rebuild_device(&mut self, reason: &str) -> Result<(), RenderError> {
        tracing::warn!("rebuilding the GPU device: {reason}");
        self.held = None;
        let surface = match &self.target {
            Target::Window { surface, .. } => Some(surface),
            _ => None,
        };
        // T03-102: the picture stands while the driver comes back; a single try ended the game when it was not there yet.
        let had_card = !self.report.is_software();
        let gpu = gpu::make_patiently(std::thread::sleep, || {
            let gpu = pollster::block_on(gpu::request_gpu(
                &self.instance,
                surface,
                None,
                &self.config,
            ))?;
            gpu::same_kind(had_card, &gpu.report)?;
            Ok(gpu)
        })?;
        let offscreen = if matches!(self.target, Target::Offscreen { .. }) {
            let size = (self.size.0.max(1), self.size.1.max(1));
            Some(capture_texture(&gpu.device, gpu.format, size)?)
        } else {
            None
        };
        let target = match std::mem::replace(&mut self.target, Target::Detached) {
            Target::Window {
                surface,
                mut config,
            } => {
                config.format = gpu.format;
                config.usage = gpu.surface_usage;
                if self.size.0 > 0 && self.size.1 > 0 {
                    surface.configure(&gpu.device, &config);
                }
                Target::Window { surface, config }
            }
            other => match offscreen {
                Some(texture) => Target::Offscreen { texture },
                None => other,
            },
        };
        let mut target = target;
        if let Target::Parked { config } = &mut target {
            // No surface to ask about: the format is the device's own choice; `attach_surface` sees to a mismatch.
            config.format = gpu.format;
            config.usage = gpu.surface_usage;
        }
        let mut fresh = Self::build(gpu, target, self.size);
        // Every image is uploaded again, and every render target drawn again from its recipe.
        fresh.images = self.images.clone_cpu();
        fresh.image_reloader = self.image_reloader.clone();
        fresh.restore_images()?;
        fresh.tracker = self.tracker.clone();
        fresh.stats = self.stats;
        fresh.gpu_problems += self.gpu_problems;
        fresh.stats.device_rebuilds += 1;
        fresh.started = self.started;
        // The world is not kept on the CPU: it is dropped, and its owner uploads it again.
        // Multisampling is kept when the new device has it for this format, else it falls back as `set_msaa` does.
        fresh.hold_pictures = self.hold_pictures;
        fresh.msaa = fresh.supported_samples(self.msaa);
        fresh.set_fxaa(self.fxaa);
        fresh.ui_scale = self.ui_scale;
        fresh.ui_insets = self.ui_insets;
        fresh.text.min_px = self.text.min_px;
        fresh.world = WorldGpu::new(
            &fresh.device,
            &fresh.queue,
            fresh.format,
            fresh.msaa,
            self.world.generation() + 1,
            self.sampling,
        );
        fresh.world.set_refraction_mip(self.world.refraction_mip());
        fresh.world.set_view_distance(self.world.view_distance());
        fresh.world.set_lod_bias(self.world.lod_bias());
        fresh.world.set_sky_fog(self.world.sky_fog());
        fresh.sampling = self.sampling;
        *self = fresh;
        Ok(())
    }

    /// Whether a window surface is there to draw on (`false` for an offscreen renderer and while the surface is
    /// given up, see [`Renderer::release_surface`]).
    pub fn has_surface(&self) -> bool {
        matches!(self.target, Target::Window { .. })
    }

    /// Give up the window surface and keep everything else: the device, every image, the world and the settings
    /// stay, [`Renderer::render`] and its siblings draw nothing (and succeed) until [`Renderer::attach_surface`] is
    /// called. The window the surface was made from can be dropped now. Android takes the window away when the app
    /// goes to the background and hands out a new one on its return (T03-008); a renderer with no window surface
    /// is left as it is.
    pub fn release_surface(&mut self) {
        self.held = None;
        if let Some(store) = &self.pipeline_store {
            store.put_aside();
        }
        self.target = match std::mem::replace(&mut self.target, Target::Detached) {
            Target::Window { config, .. } => {
                tracing::info!("the window surface was released");
                Target::Parked { config }
            }
            other => other,
        };
    }

    /// Draw into `target`, a new window, after [`Renderer::release_surface`]: the surface is made on the instance the
    /// device came from and configured as the old one was, at `size`. A device that was lost in the meantime is
    /// rebuilt on the new surface at once (the world is then dropped, see [`Renderer::world_generation`]).
    ///
    /// # Errors
    /// [`RenderError::Surface`] when the surface cannot be made, or the renderer has no parked surface to replace
    /// (the renderer is left as it was); a rebuild's errors.
    pub fn attach_surface(
        &mut self,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
    ) -> Result<(), RenderError> {
        let Target::Parked { config } = &self.target else {
            return Err(RenderError::Surface(
                "there is no released surface to replace".into(),
            ));
        };
        let mut config = config.clone();
        let surface = self
            .instance
            .create_surface(target)
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        self.size = size;
        config.width = size.0.max(1);
        config.height = size.1.max(1);
        self.target = Target::Window { surface, config };
        // A device that was lost while there was no surface is made again on the new one (this also picks the
        // surface's format); a healthy one only has the surface configured.
        let _ = self.device.poll(wgpu::PollType::Poll);
        if let Some(reason) = self.lost.take() {
            return self.rebuild_device(&reason);
        }
        self.reconfigure_surface_if_sized();
        tracing::info!(
            "a window surface was attached again at {}x{}",
            size.0,
            size.1
        );
        Ok(())
    }

    fn reconfigure_surface_if_sized(&mut self) {
        self.held = None;
        if self.size.0 > 0
            && self.size.1 > 0
            && let Target::Window { surface, config } = &self.target
        {
            surface.configure(&self.device, config);
        }
    }

    fn reconfigure_surface(&mut self) {
        // A surface is not configured while one of its pictures is out.
        self.held = None;
        if let Target::Window { surface, config } = &self.target {
            surface.configure(&self.device, config);
            self.stats.surface_reconfigures += 1;
        }
    }

    /// The surface was outdated or lost on this frame: skip it, and reconfigure or rebuild.
    fn surface_unusable(&mut self) -> Result<(), RenderError> {
        self.stats.frames_skipped += 1;
        match self.tracker.surface_unusable(self.now_ms()) {
            Verdict::Reconfigure => {
                self.reconfigure_surface();
                Ok(())
            }
            Verdict::RebuildDevice => self.rebuild_device("the surface stayed unusable"),
            Verdict::GiveUp => Err(RenderError::Surface(
                "the surface stays unusable and the device was rebuilt too often to try again"
                    .into(),
            )),
        }
    }

    /// The size of what is drawn into, pixels.
    pub(crate) fn pixel_size(&self) -> (u32, u32) {
        self.size
    }

    /// Resize the drawing surface. A 0x0 size (minimized window) is remembered but not applied.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.size != (width, height) {
            // What the card could not hold at the old size (T04-157) is asked for again at the new one, at the next level.
            self.msaa_cap = u32::MAX;
            self.scale_cap = 1.0;
            self.out_of_room_said = false;
        }
        self.size = (width, height);
        if width == 0 || height == 0 {
            return;
        }
        self.held = None;
        match &mut self.target {
            Target::Window { surface, config } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
            }
            Target::Parked { config } => {
                config.width = width;
                config.height = height;
            }
            _ => {}
        }
    }

    /// The share of the window the world, the view model and the bloom are rendered at, 0.5 to 1.0 (roadmap T04-020b,
    /// `ss2_render_api::quality::QualitySettings::render_scale` and `DynamicResolution::scale`); the UI is
    /// always drawn at the window's own resolution. A value outside that range is clamped; a non-finite one is
    /// ignored. 1.0 (the default) draws the world straight into the window, with no offscreen target or
    /// upscale pass.
    pub fn set_render_scale(&mut self, scale: f32) {
        if scale.is_finite() {
            self.render_scale = scale.clamp(0.5, 1.0);
        }
    }

    /// The player's UI size, 0.5 to 1.0 (1.0, the default, is the design size; T10-057): the canvas of the draw lists
    /// and UI frames is `ss2_ui::scale::ScreenMetrics::scaled` of the window with it, the one the app must lay
    /// its screens out with. A value outside the range is limited; one that is not a number is ignored.
    pub fn set_ui_scale(&mut self, scale: f32) {
        if scale.is_finite() {
            self.ui_scale = scale.clamp(0.5, 1.0);
        }
    }

    /// What the system covers along the window's edges, in pixels (a notch, rounded corners; none by default): the
    /// canvas of the draw lists and UI frames keeps clear of it (T03-071), `ScreenMetrics::scaled_in`, as the app's
    /// pointer map must.
    pub fn set_ui_insets(&mut self, insets: ss2_ui::hud::Insets) {
        self.ui_insets = insets;
    }

    /// The display's system scale factor (1.0 for 100 %, the default): above it no line of the embedded font is drawn
    /// smaller than `ss2_ui::scale::min_text_px` (T10-057b).
    pub fn set_system_scale(&mut self, scale: f32) {
        self.text.min_px = ss2_ui::scale::min_text_px(scale);
    }

    /// The canvas the UI is drawn on in a window of `size` pixels (neither side 0).
    fn ui_canvas(&self, size: (u32, u32)) -> Canvas {
        ScreenMetrics::scaled_in(size.0, size.1, self.ui_scale, self.ui_insets)
            .expect("size is non-zero")
            .screen_canvas()
    }

    /// The largest sample count up to `wanted` (a power of two, 1 to 8) the device can draw the world with into the
    /// frame's format and the depth buffer: the original too goes down a step at a time until the device agrees.
    fn supported_samples(&self, wanted: u32) -> u32 {
        let has = |format: wgpu::TextureFormat, n: u32| {
            let name = format!("{format:?}");
            self.report
                .msaa
                .iter()
                .any(|(f, counts)| *f == name && counts.contains(&n))
        };
        let wanted = wanted.min(self.msaa_cap);
        let mut n = wanted.clamp(1, 16).next_power_of_two().min(16);
        if n > wanted {
            n /= 2;
        }
        while n > 1
            && !(has(self.format.remove_srgb_suffix(), n) && has(crate::world::DEPTH_FORMAT, n))
        {
            n /= 2;
        }
        n.max(1)
    }

    /// Draw the world (and the view model, flares and particles with it) with `samples` samples per pixel:
    /// multisampled anti-aliasing, with alpha-tested edges (grass blades, leaves) written as coverage so they are
    /// smoothed too. The original's option (`gfx_iAntiAliasing`) is a level `n` for `1 << n` samples; this takes the
    /// count. A count the device cannot do is lowered to the nearest it can (1 is always possible). Returns the count
    /// now in use. The UI and the render-scale upscale are never multisampled.
    ///
    /// The pipelines depend on the count, so a change drops the world (see [`Renderer::world_generation`]): set it
    /// before the level is uploaded. Setting the count already in use does nothing.
    pub fn set_msaa(&mut self, samples: u32) -> u32 {
        let samples = self.supported_samples(samples);
        if samples != self.msaa {
            self.msaa = samples;
            self.world = self.new_world(samples, self.sampling);
        }
        samples
    }

    /// Set the world's texture filtering from the graphics options (anisotropy, texture detail). A change drops the
    /// world like [`Renderer::set_msaa`] does, because the materials hold the samplers: its owner uploads it again.
    /// Returns the sampling in force.
    pub fn set_world_sampling(&mut self, wanted: WorldSampling) -> WorldSampling {
        let sampling = WorldSampling {
            anisotropy: wanted.anisotropy.clamp(1, 16),
            skipped_mips: wanted.skipped_mips.min(2),
        };
        if sampling != self.sampling {
            self.sampling = sampling;
            self.world = self.new_world(self.msaa, sampling);
        }
        sampling
    }

    /// An empty world with its pipelines, of the next generation, keeping the view settings.
    fn new_world(&self, samples: u32, sampling: WorldSampling) -> WorldGpu {
        let mut world = WorldGpu::new(
            &self.device,
            &self.queue,
            self.format,
            samples,
            self.world.generation() + 1,
            sampling,
        );
        world.set_texture_room(self.world.texture_room());
        world.set_refraction_mip(self.world.refraction_mip());
        world.set_view_distance(self.world.view_distance());
        world.set_lod_bias(self.world.lod_bias());
        world.set_sky_fog(self.world.sky_fog());
        world
    }

    /// Developer mode (T04-033b): use `source` for the shader `file` (a name of
    /// [`SHADER_FILES`](crate::SHADER_FILES)) and build every pipeline again. The world is
    /// dropped as by [`Renderer::set_msaa`], so its owner uploads it again.
    ///
    /// # Errors
    /// The first line of what the driver refused; the shader and the pipelines then stay as they
    /// were.
    pub fn reload_shader(&mut self, file: &str, source: String) -> Result<(), String> {
        let Some(&file) = crate::SHADER_FILES.iter().find(|f| **f == file) else {
            return Err(format!("{file} is not a shader of the renderer"));
        };
        let previous = crate::shader_source::set(file, Some(source));
        let failed_before = crate::guarded::failures();
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let ui = ui_pipelines(&self.device, &self.ui_layout, self.format);
        let world = self.new_world(self.msaa, self.sampling);
        // The pipelines that are otherwise built when first needed.
        while world.prepare_pipelines(&self.device) {}
        let bloom = BloomGpu::new(&self.device, self.format);
        let gamma = GammaGpu::new(&self.device, self.format);
        let fxaa = FxaaGpu::new(&self.device, self.format);
        if let Some(error) = pollster::block_on(scope.pop()) {
            crate::shader_source::set(file, previous);
            return Err(crate::shader_source::first_error_line(&error.to_string()).to_owned());
        }
        // What the guarded creations caught (a pipeline the shader does not fit) did not reach the scope.
        if crate::guarded::failures() != failed_before {
            crate::shader_source::set(file, previous);
            return Err(
                crate::shader_source::first_error_line(&crate::guarded::last_failure()).to_owned(),
            );
        }
        (self.pipeline, self.pipeline_premultiplied) = ui;
        self.world = world;
        self.bloom = bloom;
        self.gamma = gamma;
        self.fxaa_gpu = self.fxaa.then_some(fxaa);
        Ok(())
    }

    /// The sample counts above 1 the device can draw the world with (into the frame's format and the depth buffer),
    /// smallest first: what the options screen's anti-aliasing row may list (T04-029b).
    pub fn msaa_counts(&self) -> Vec<u32> {
        [2u32, 4, 8, 16]
            .into_iter()
            .filter(|&n| self.supported_samples(n) == n)
            .collect()
    }

    /// Smooth the world (with the view model and the bloom, not the interface) with FXAA from the next frame: the
    /// world is drawn aside at the window's size and one pass writes it to the frame (T04-029b). It is the choice
    /// for a device or a player that does without multisampling, and works with it: this does not touch
    /// [`Renderer::set_msaa`]. Off (the default) draws nothing extra and builds nothing.
    pub fn set_fxaa(&mut self, on: bool) {
        self.fxaa = on;
        if on && self.fxaa_gpu.is_none() {
            self.fxaa_gpu = Some(FxaaGpu::new(&self.device, self.format));
        }
    }

    /// Run `work` with the device's out-of-memory and validation errors caught, and log what it caused, one clear line
    /// each, saying `what` was going on (a phrase like "loading the level"): without this wgpu hands such an error to a
    /// handler that panics. The game goes on; what failed is not drawn. For the start-up and the level load (T04-001b).
    pub fn checked<T>(&mut self, what: &str, work: impl FnOnce(&mut Renderer) -> T) -> T {
        let scopes = crate::gpu_errors::begin(&self.device);
        let failed_before = crate::guarded::failures();
        let out = work(self);
        // What the guarded creations caught (T04-153) is counted too.
        let guarded = crate::guarded::failures() - failed_before;
        self.gpu_problems += scopes.end(what).len() as u32 + guarded as u32;
        out
    }

    /// How many errors [`Renderer::checked`] and the start-up have caught (and logged) so far.
    pub fn gpu_problems(&self) -> u32 {
        self.gpu_problems
    }

    /// Time the passes of every frame drawn to the window on the GPU from the next frame, or stop. Returns whether
    /// the device can (it needs timestamp queries; a capture is timed too, and read back at once). Off (the default) adds nothing to
    /// the passes. The result is read some frames after the one it is of, without waiting for the GPU
    /// ([`Renderer::gpu_pass_times`]).
    pub fn set_gpu_timing(&mut self, on: bool) -> bool {
        let Some(timer) = self.timer.as_mut() else {
            return false;
        };
        if self.timing && !on {
            timer.clear();
        }
        self.timing = on;
        true
    }

    /// The GPU time of a recent frame from its first command to its last, gaps between the passes and what has no
    /// timer of its own included (T04-159), once [`Renderer::set_gpu_timing`] is on and a frame has come back from the
    /// GPU; `None` before that and on a device without timestamp queries.
    pub fn gpu_frame_ms(&self) -> Option<f64> {
        self.timer.as_ref().and_then(GpuTimer::latest_frame_ms)
    }

    /// The GPU time of each pass of a recent frame (passes with one name added up, in the order they ran), once
    /// [`Renderer::set_gpu_timing`] is on and a frame has come back from the GPU; `None` before that and on a device
    /// without timestamp queries.
    pub fn gpu_pass_times(&self) -> Option<&[ss2_render_api::frame_timing::PassTiming]> {
        self.timer.as_ref().and_then(GpuTimer::latest)
    }

    /// How long the last frame drawn to the window waited for the window's next picture: the display or the GPU was
    /// behind, not the CPU's work (T03-046).
    pub fn picture_wait(&self) -> std::time::Duration {
        self.picture_wait
    }

    /// The same, once: zero until another frame has waited.
    pub fn take_picture_wait(&mut self) -> std::time::Duration {
        std::mem::take(&mut self.picture_wait)
    }

    /// Whether FXAA is on ([`Renderer::set_fxaa`]).
    pub fn fxaa(&self) -> bool {
        self.fxaa
    }

    /// The sample count set by [`Renderer::set_msaa`] (1 until changed).
    pub fn msaa(&self) -> u32 {
        self.msaa
    }

    /// The render scale set by [`Renderer::set_render_scale`] (1.0 until changed).
    pub fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// The size of the offscreen render-scale target made by the last render with `render_scale < 1.0`, or
    /// `None` when no such render has happened since the renderer (or its size) last changed (test only).
    #[cfg(test)]
    pub(crate) fn scaled_target_size_for_tests(&self) -> Option<(u32, u32)> {
        self.scaled_target.as_ref().map(|(_, _, _, s)| *s)
    }

    /// The size of the texture FXAA smooths: the picture's own size, which is the scaled size when the render scale is below 1
    /// (T04-151), or `None` before a picture was smoothed (test only).
    #[cfg(test)]
    pub(crate) fn fxaa_scene_size_for_tests(&self) -> Option<(u32, u32)> {
        self.fxaa_gpu
            .as_ref()
            .and_then(FxaaGpu::scene_size_for_tests)
    }

    /// Switch vsync on or off (windowed only).
    pub fn set_vsync(&mut self, vsync: bool) {
        self.held = None;
        match &mut self.target {
            Target::Window { surface, config } => {
                config.present_mode = present_mode(vsync);
                if self.size.0 > 0 && self.size.1 > 0 {
                    surface.configure(&self.device, config);
                }
            }
            Target::Parked { config } => config.present_mode = present_mode(vsync),
            _ => {}
        }
    }

    /// Whether a finished picture of the window waits for [`Renderer::show_held_picture`] instead of being shown at once
    /// (T03-118). For a desktop that lets the graphics driver wait, without end, for a window nobody sees (Wayland): there
    /// the caller knows when the next picture is wanted. While one waits nothing is drawn, as with a minimised window. With
    /// vertical sync off nothing waits and the pictures are shown at once.
    pub fn hold_pictures(&mut self, hold: bool) {
        self.hold_pictures = hold;
    }

    /// Whether a finished picture waits to be shown.
    pub fn holds_a_picture(&self) -> bool {
        self.held.is_some()
    }

    /// Show the picture that waits, if there is one.
    pub fn show_held_picture(&mut self) {
        if let Some((picture, reconfigure)) = self.held.take() {
            self.queue.present(picture);
            if reconfigure {
                self.reconfigure_surface();
            }
        }
    }

    /// Whether the pictures come with the screen (vertical sync).
    fn waits_for_the_screen(&self) -> bool {
        matches!(&self.target, Target::Window { config, .. } if config.present_mode == present_mode(true))
    }

    /// Draw `list` into the window. Does nothing (returns `Ok`) while the window is 0x0 or
    /// occluded; reconfigures and skips the frame when the surface is outdated or lost.
    pub fn render(&mut self, list: &DrawList, clear: Color) -> Result<(), RenderError> {
        self.render_scene(list, clear, None)
    }

    /// Like [`Renderer::render`], with the world (see [`Renderer::set_world`]) drawn first as `camera` sees it
    /// and `overlay` on top.
    pub fn render_world(
        &mut self,
        camera: &Camera,
        overlay: &DrawList,
        clear: Color,
    ) -> Result<(), RenderError> {
        self.render_scene(overlay, clear, Some(camera))
    }

    /// Like [`Renderer::render_world`] with `list` (quads and text) and then `frame` (pictures, 9-slice, clip
    /// rectangles and the rest of what a [`UiFrame`] holds) drawn over the world, in that order.
    pub fn render_world_with_frame(
        &mut self,
        camera: &Camera,
        list: &DrawList,
        frame: &UiFrame,
        clear: Color,
    ) -> Result<(), RenderError> {
        self.render_scene(&ListAndFrame(list, frame), clear, Some(camera))
    }

    /// Like [`Renderer::render`] for a [`UiFrame`] (images, 9-slice, clip rectangles and everything else a
    /// frame can hold).
    pub fn render_frame(&mut self, frame: &UiFrame, clear: Color) -> Result<(), RenderError> {
        self.render_scene(frame, clear, None)
    }

    fn render_scene(
        &mut self,
        scene: &dyn UiScene,
        clear: Color,
        world: Option<&Camera>,
    ) -> Result<(), RenderError> {
        let drawn = self.draw_scene(scene, clear, world);
        if !matches!(drawn, Ok(true)) {
            self.hand_over();
        }
        drawn.map(drop)
    }

    /// Draw the frames of an offscreen renderer into its texture, as those of a window are drawn, instead of refusing them
    /// (RFC 0013 amendment 63, T03-104): for a tool that measures frames without a window. Off at first. Nothing is
    /// shown and nothing waits for the GPU; [`Renderer::finish_gpu_work`] does between two frames.
    pub fn set_offscreen_frames(&mut self, on: bool) {
        self.offscreen_frames = on;
    }

    /// Give the GPU what was written for a picture that was not drawn (T03-046). What the world is sent every frame
    /// waits for the next submission and is let go of only after it: a hidden or minimised window has none, and the
    /// memory of a game that goes on behind it grew by half a megabyte a frame.
    fn hand_over(&self) {
        self.queue.submit([]);
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// [`Renderer::render_scene`]; `Ok(false)` when there was nothing to draw on.
    fn draw_scene(
        &mut self,
        scene: &dyn UiScene,
        clear: Color,
        world: Option<&Camera>,
    ) -> Result<bool, RenderError> {
        // No surface (the app is in the background): nothing to draw on, nothing wrong either.
        if matches!(self.target, Target::Parked { .. }) {
            return Ok(false);
        }
        self.check_device()?;
        if self.size.0 == 0 || self.size.1 == 0 {
            return Ok(false);
        }
        // The picture before this one has not been wanted yet.
        if self.held.is_some() {
            return Ok(false);
        }
        // A suboptimal picture is drawn and presented, and the surface configured after: configuring while
        // the picture is held panics.
        let mut suboptimal = false;
        let (view, frame) = match &self.target {
            Target::Window { surface, .. } => {
                let asked = Instant::now();
                let picture = surface.get_current_texture();
                self.picture_wait = asked.elapsed();
                let frame = match picture {
                    wgpu::CurrentSurfaceTexture::Success(frame) => frame,
                    wgpu::CurrentSurfaceTexture::Timeout
                    | wgpu::CurrentSurfaceTexture::Occluded => {
                        return Ok(false);
                    }
                    wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                        suboptimal = true;
                        frame
                    }
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                        return self.surface_unusable().map(|()| false);
                    }
                    wgpu::CurrentSurfaceTexture::Validation => {
                        return Err(RenderError::Surface("surface validation error".into()));
                    }
                };
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                (view, Some(frame))
            }
            Target::Offscreen { texture } if self.offscreen_frames => {
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                (view, None)
            }
            _ => {
                return Err(RenderError::Surface(
                    "render() needs a windowed renderer".into(),
                ));
            }
        };
        let mut encoder = self.picture_encoder("frame");
        let size = (self.size.0.max(1), self.size.1.max(1));
        let canvas = self.ui_canvas(size);
        // GPU time per pass (T04-019b): the finished frames are read first, then this one's passes take their slots.
        let timed = match self.timer.as_mut().filter(|_| self.timing) {
            Some(timer) => {
                timer.collect(&self.device);
                let scope = timer.begin_frame();
                if scope.is_some() {
                    timer.start_frame(&mut encoder, self.picture_outlined);
                }
                scope
            }
            None => None,
        };
        // With a gamma ramp in force the whole picture is drawn aside and written through the ramp (T04-107).
        let ramp = self.active_ramp();
        let drawn = ramp.map_or_else(
            || view.clone(),
            |_| self.gamma.scene(&self.device, size, &view),
        );
        let under = self.encode_world(&mut encoder, &drawn, size, world, clear);
        self.draw(&drawn, &mut encoder, scene, under, size, &canvas, true)?;
        if let Some(ramp) = ramp {
            self.gamma.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                &view,
                &ramp,
                self.color_correction.as_ref(),
            );
        }
        if let (Some(timer), Some(_)) = (self.timer.as_mut(), &timed) {
            timer.resolve(&mut encoder);
        }
        self.queue.submit(Some(encoder.finish()));
        if let (Some(timer), Some(_)) = (self.timer.as_mut(), &timed) {
            timer.submitted();
        }
        drop(timed);
        if let Some(frame) = frame {
            if self.hold_pictures && self.waits_for_the_screen() {
                self.held = Some((frame, std::mem::take(&mut suboptimal)));
            } else {
                self.queue.present(frame);
            }
        }
        if suboptimal {
            // Nothing of the old picture may be held.
            drop((view, drawn));
            self.reconfigure_surface();
        }
        self.text.trim();
        self.tracker.frame_ok();
        Ok(true)
    }

    /// Draw `list` into the offscreen texture and read it back as RGBA8.
    pub fn render_to_image(
        &mut self,
        list: &DrawList,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        self.render_scene_to_image(list, clear)
    }

    /// Like [`Renderer::render_to_image`] for a [`UiFrame`].
    pub fn render_frame_to_image(
        &mut self,
        frame: &UiFrame,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        self.render_scene_to_image(frame, clear)
    }

    fn render_scene_to_image(
        &mut self,
        scene: &dyn UiScene,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        if !matches!(self.target, Target::Offscreen { .. }) {
            return Err(RenderError::Device(
                "render_to_image() needs an offscreen renderer".into(),
            ));
        }
        self.capture_image(
            Some(scene),
            clear,
            (self.size.0.max(1), self.size.1.max(1)),
            None,
        )
    }

    /// Draw the world as `camera` sees it, with `overlay` on top, and read it back as RGBA8 (offscreen or
    /// windowed, at the current size). Needs an 8-bit colour target.
    pub fn render_world_to_image(
        &mut self,
        camera: &Camera,
        overlay: Option<&DrawList>,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        if self.size.0 == 0 || self.size.1 == 0 {
            return Err(RenderError::Device(
                "cannot capture a zero-size framebuffer".into(),
            ));
        }
        self.capture_image(
            overlay.map(|l| l as &dyn UiScene),
            clear,
            self.size,
            Some(camera),
        )
    }

    /// Like [`Renderer::render_world_to_image`] with `list` and then `frame` over the world (see
    /// [`Renderer::render_world_with_frame`]).
    pub fn render_world_with_frame_to_image(
        &mut self,
        camera: &Camera,
        list: &DrawList,
        frame: &UiFrame,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        if self.size.0 == 0 || self.size.1 == 0 {
            return Err(RenderError::Device(
                "cannot capture a zero-size framebuffer".into(),
            ));
        }
        let scene = ListAndFrame(list, frame);
        self.capture_image(Some(&scene), clear, self.size, Some(camera))
    }

    /// Render a capture with the current framebuffer size and return tightly packed RGBA8 pixels.
    /// Pass `None` to suppress quads and text, for example when taking a photo without the HUD.
    /// A windowed renderer draws into a separate texture. Non-8-bit targets use an RGBA8 capture
    /// pass on the same device. This waits for GPU readback and requires a nonzero size.
    pub fn capture_frame(
        &mut self,
        overlay: Option<&DrawList>,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        self.capture_scene(overlay.map(|l| l as &dyn UiScene), clear)
    }

    /// Like [`Renderer::capture_frame`] with a [`UiFrame`] as the overlay.
    pub fn capture_ui_frame(
        &mut self,
        overlay: Option<&UiFrame>,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        self.capture_scene(overlay.map(|f| f as &dyn UiScene), clear)
    }

    fn capture_scene(
        &mut self,
        overlay: Option<&dyn UiScene>,
        clear: Color,
    ) -> Result<ImageRgba8, RenderError> {
        if self.size.0 == 0 || self.size.1 == 0 {
            return Err(RenderError::Device(
                "cannot capture a zero-size framebuffer".into(),
            ));
        }
        self.capture_image(overlay, clear, self.size, None)
    }

    fn capture_image(
        &mut self,
        overlay: Option<&dyn UiScene>,
        clear: Color,
        size: (u32, u32),
        world: Option<&Camera>,
    ) -> Result<ImageRgba8, RenderError> {
        self.check_device()?;
        let format = match &self.target {
            Target::Window { config, .. } => config.format,
            Target::Offscreen { texture } => texture.format(),
            Target::Parked { .. } | Target::Detached => {
                return Err(RenderError::Device("the renderer has no target".into()));
            }
        };
        match format {
            wgpu::TextureFormat::Rgba8Unorm
            | wgpu::TextureFormat::Rgba8UnormSrgb
            | wgpu::TextureFormat::Bgra8Unorm
            | wgpu::TextureFormat::Bgra8UnormSrgb => {
                self.read_frame(overlay, clear, size, format, world)
            }
            _ if world.is_some() => Err(RenderError::World(format!(
                "capturing the world needs an 8-bit target, not {format:?}"
            ))),
            _ => {
                let format = wgpu::TextureFormat::Rgba8Unorm;
                let texture = capture_texture(&self.device, format, size)?;
                let gpu = Gpu {
                    instance: self.instance.clone(),
                    device: self.device.clone(),
                    queue: self.queue.clone(),
                    format,
                    lost: self.lost.clone(),
                    report: self.report.clone(),
                    config: self.config.clone(),
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    surface_usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    pipeline_store: self.pipeline_store.clone(),
                };
                let mut temporary = Self::build(gpu, Target::Offscreen { texture }, size);
                // The images are made again in the temporary renderer's own format.
                temporary.images = self.images.clone_cpu();
                temporary.image_reloader = self.image_reloader.clone();
                temporary.gamma_ramp = self.gamma_ramp;
                temporary.color_correction = self.color_correction;
                temporary.restore_images()?;
                temporary.read_frame(overlay, clear, size, format, None)
            }
        }
    }

    fn read_frame(
        &mut self,
        overlay: Option<&dyn UiScene>,
        clear: Color,
        (w, h): (u32, u32),
        format: wgpu::TextureFormat,
        world: Option<&Camera>,
    ) -> Result<ImageRgba8, RenderError> {
        let swap_red_blue = matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let texture = match &self.target {
            Target::Offscreen { texture } if (texture.width(), texture.height()) == (w, h) => {
                texture.clone()
            }
            _ => capture_texture(&self.device, format, (w, h))?,
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.picture_encoder("capture");
        let size = (self.size.0.max(1), self.size.1.max(1));
        let canvas = self.ui_canvas(size);
        let timed = match self.timer.as_mut().filter(|_| self.timing) {
            Some(timer) => {
                let scope = timer.begin_frame();
                if scope.is_some() {
                    timer.start_frame(&mut encoder, self.picture_outlined);
                }
                scope
            }
            None => None,
        };
        let ramp = self.active_ramp();
        let drawn = ramp.map_or_else(
            || view.clone(),
            |_| self.gamma.scene(&self.device, (w, h), &view),
        );
        let under = self.encode_world(&mut encoder, &drawn, (w, h), world, clear);
        self.draw(
            &drawn,
            &mut encoder,
            overlay.unwrap_or(&DrawList::default()),
            under,
            size,
            &canvas,
            true,
        )?;
        if let Some(ramp) = ramp {
            self.gamma.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                &view,
                &ramp,
                self.color_correction.as_ref(),
            );
        }
        if let (Some(timer), Some(_)) = (self.timer.as_mut(), &timed) {
            timer.resolve(&mut encoder);
        }
        let pixels = self.read_texture(encoder, &texture, (w, h), swap_red_blue);
        // The capture waited for the GPU, so what the passes timed can be read at once.
        if let (Some(timer), Some(_)) = (self.timer.as_mut(), &timed) {
            timer.submitted();
            timer.collect(&self.device);
        }
        drop(timed);
        let pixels = pixels?;
        self.text.trim();
        Ok(ImageRgba8 {
            width: w,
            height: h,
            pixels,
        })
    }

    /// Finish `encoder` (which has drawn into `texture`), copy `texture` out and return its pixels as tightly
    /// packed RGBA8 (`swap_red_blue` for a BGRA texture).
    fn read_texture(
        &self,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        (w, h): (u32, u32),
        swap_red_blue: bool,
    ) -> Result<Vec<u8>, RenderError> {
        let row_bytes = w * 4;
        let bytes_per_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback_size = u64::from(bytes_per_row) * u64::from(h);
        if readback_size > self.device.limits().max_buffer_size {
            return Err(RenderError::Device(format!(
                "capture readback buffer is too large for {w}x{h}"
            )));
        }
        let readback = self.device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let (tx, rx) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::Device(format!("poll: {e}")))?;
        rx.recv()
            .map_err(|e| RenderError::Device(format!("readback channel: {e}")))?
            .map_err(|e| RenderError::Device(format!("readback map: {e}")))?;
        let data = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|e| RenderError::Device(format!("readback range: {e}")))?;
        let pixels = pack_capture_rows(
            &data,
            row_bytes as usize,
            bytes_per_row as usize,
            swap_red_blue,
        );
        drop(data);
        readback.unmap();
        Ok(pixels)
    }

    /// With a camera, clear `view` and draw the world into it (or beside it, at a render scale below 1). Returns what the
    /// 2D pass has to begin with.
    fn encode_world(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: Option<&Camera>,
        clear: Color,
    ) -> Under {
        let clear = to_wgpu_color(clear);
        let Some(camera) = camera else {
            return Under::Clear(clear);
        };
        // Render scale (roadmap T04-020b): below 1.0 the world, the view model and the bloom are drawn into an
        // offscreen target at the scaled size, which the 2D pass begins with, upscaled with linear filtering; at 1.0 (the
        // default) they go straight into `view`, exactly as before the setting existed.
        let scale = self.render_scale.min(self.scale_cap);
        if scale < 0.999
            && size.0 > 0
            && size.1 > 0
            && self.ensure_scaled_target(scaled_size(size, scale))
        {
            let world_size = scaled_size(size, scale);
            let target_view = self
                .scaled_target
                .as_ref()
                .expect("made just above")
                .1
                .clone();
            if let Some(fxaa) = self.fxaa_gpu.as_mut().filter(|_| self.fxaa) {
                // Smoothed at the size it was drawn at (T04-151): the pass reads and writes the pixels of the picture
                // that exist, a share of the window's own (a third of them at 0.6), and the upscale carries the result.
                let scene = fxaa.scene(&self.device, world_size, &target_view);
                let own = fxaa.has_scene();
                self.encode_world_pass(encoder, &scene, world_size, camera, clear, own);
                if let Some(fxaa) = &self.fxaa_gpu {
                    fxaa.encode(&self.device, &self.queue, encoder, &target_view);
                }
            } else {
                // The scaled target is a texture of its own: the bloom may add onto it.
                self.encode_world_pass(encoder, &target_view, world_size, camera, clear, true);
            }
            self.place_scaled_target(size);
            return Under::Upscale;
        } else if let Some(fxaa) = self.fxaa_gpu.as_mut().filter(|_| self.fxaa) {
            let scene = fxaa.scene(&self.device, size, view);
            let own = fxaa.has_scene();
            self.encode_world_pass(encoder, &scene, size, camera, clear, own);
            if let Some(fxaa) = &self.fxaa_gpu {
                fxaa.encode(&self.device, &self.queue, encoder, view);
            }
        } else {
            self.encode_world_pass(encoder, view, size, camera, clear, false);
        }
        Under::Kept
    }

    /// The world, then the view model on top of it, then the bloom (if any) into `view` at `size`, with no
    /// render-scale upscale: either straight into `view`, or into the bloom's own scene texture with the bloom result
    /// copied to `view`. The view model is drawn before the bloom, as the original queues the held weapon before its
    /// post-processing effects, so its glowing parts glow too (RFC 0013 amendment 20). `readable`: `view` is a texture of
    /// its own that passes can read (not the window's picture), in the frame's format: the bloom then needs no texture of
    /// its own and no copy of its result (T04-156), which for a frame stored without sRGB decoding gives the same picture.
    fn encode_world_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        clear: wgpu::Color,
        readable: bool,
    ) {
        let onto = readable && !self.format.is_srgb() && !self.bloom_copies;
        let bloomed = !self.blooms.is_empty() && self.bloom.ready(&self.device, size, onto);
        let target = if bloomed && !onto {
            self.bloom.scene().clone()
        } else {
            view.clone()
        };
        if !self.world.targets_fit(&self.device, &target, size) {
            self.out_of_room(encoder, view, clear);
            return;
        }
        if !bloomed {
            self.world.encode(
                &self.device,
                &self.queue,
                encoder,
                view,
                size,
                camera,
                clear,
            );
            self.world
                .encode_viewmodel(&self.device, &self.queue, encoder, view, size);
        } else if onto {
            // The world goes into `view`, the blooms run on it and add onto it.
            self.world.encode(
                &self.device,
                &self.queue,
                encoder,
                view,
                size,
                camera,
                clear,
            );
            self.world
                .encode_viewmodel(&self.device, &self.queue, encoder, view, size);
            self.bloom.encode_onto(
                (&self.device, &self.queue),
                encoder,
                view,
                size,
                &self.blooms,
                self.bloom_bias,
            );
        } else {
            // The world goes into the bloom's own texture, the blooms run on it, and the result is copied to `view`.
            let scene = self.bloom.scene().clone();
            self.world.encode(
                &self.device,
                &self.queue,
                encoder,
                &scene,
                size,
                camera,
                clear,
            );
            self.world
                .encode_viewmodel(&self.device, &self.queue, encoder, &scene, size);
            self.bloom.encode(
                (&self.device, &self.queue),
                encoder,
                view,
                size,
                &self.blooms,
                self.bloom_bias,
            );
        }
        self.world.encode_glare(&self.device, encoder, view);
        self.world.flush(&self.queue);
    }

    /// The commands of a picture of the world: they start with the outlines that wait to be drawn, if any do.
    fn picture_encoder(&mut self, label: &str) -> wgpu::CommandEncoder {
        let outlined = std::mem::take(&mut self.outline_stamped);
        match self.world.take_outlines() {
            Some(encoder) => {
                self.picture_outlined = outlined;
                encoder
            }
            None => {
                self.picture_outlined = false;
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
            }
        }
    }

    /// Make (or remake, if `size` changed) the offscreen target the world is rendered into at less than full
    /// resolution.
    ///
    /// `false` when the card has no room for it (T04-157): the world is then drawn straight into the picture, at its full
    /// size, which needs no target of its own. The size that was refused is not tried again until another one is asked for.
    fn ensure_scaled_target(&mut self, size: (u32, u32)) -> bool {
        if self
            .scaled_target
            .as_ref()
            .is_none_or(|(_, _, _, s)| *s != size)
        {
            if self.scaled_refused == Some(size) {
                return false;
            }
            let Some(texture) = crate::guarded::texture(
                &self.device,
                &wgpu::TextureDescriptor {
                    label: Some("render-scale target"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    // COPY_SRC: the refraction reads a copy of the picture (T04-078).
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
            ) else {
                self.scaled_target = None;
                self.scaled_refused = Some(size);
                return false;
            };
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = texture_group(
                &self.device,
                &self.texture_layout,
                &texture,
                "render-scale target",
            );
            self.scaled_target = Some((texture, view, bind_group, size));
        }
        true
    }

    /// The world's targets do not fit the card (T04-157): clear the picture, and make the next ones cost less, one step at a
    /// time: fewer samples per pixel (the owner uploads the level again, as after any change of the count), then a smaller
    /// world picture. What is done is told once ([`Renderer::take_memory_notes`]). With nothing left to give up the picture
    /// is the interface alone.
    fn out_of_room(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        clear: wgpu::Color,
    ) {
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("no room"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        let note = if self.msaa > 1 {
            self.msaa_cap = (self.msaa / 2).max(1);
            let was = self.msaa;
            self.set_msaa(self.msaa_cap);
            Some(format!(
                "The graphics card is short of memory: anti-aliasing went from {was}x to {}x. Lower the texture size or the resolution on the options screen to get it back.",
                self.msaa
            ))
        } else if self.render_scale.min(self.scale_cap) > 0.5 {
            self.scale_cap = (self.render_scale.min(self.scale_cap) - 0.2).max(0.5);
            Some(format!(
                "The graphics card is short of memory: the 3D picture is drawn at {:.0} % of the window. Lower the resolution on the options screen to get it back.",
                self.scale_cap * 100.0
            ))
        } else if !self.out_of_room_said {
            self.out_of_room_said = true;
            Some("The graphics card has no memory left for the 3D picture. Lower the resolution and the texture size on the options screen.".to_owned())
        } else {
            None
        };
        if let Some(note) = note {
            tracing::error!("{note}");
            self.memory_notes.push(note);
        }
    }

    /// What was told to the log about running short of graphics memory and is meant for the player too, once each, oldest
    /// first (T04-157). The renderer has made the picture cheaper already.
    pub fn take_memory_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.memory_notes)
    }

    /// Lay out the full-window quad of `dst_size` pixels that carries the offscreen render-scale target (made by
    /// [`Renderer::ensure_scaled_target`]) into the picture. [`Renderer::draw`] draws it, linear-filtered, before the
    /// interface ([`Under::Upscale`]).
    fn place_scaled_target(&self, dst_size: (u32, u32)) {
        let (w, h) = (dst_size.0 as f32, dst_size.1 as f32);
        const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
        let quad = [
            Vertex {
                pos: [0.0, 0.0],
                uv: [0.0, 0.0],
                color: WHITE,
            },
            Vertex {
                pos: [w, 0.0],
                uv: [1.0, 0.0],
                color: WHITE,
            },
            Vertex {
                pos: [0.0, h],
                uv: [0.0, 1.0],
                color: WHITE,
            },
            Vertex {
                pos: [w, 0.0],
                uv: [1.0, 0.0],
                color: WHITE,
            },
            Vertex {
                pos: [w, h],
                uv: [1.0, 1.0],
                color: WHITE,
            },
            Vertex {
                pos: [0.0, h],
                uv: [0.0, 1.0],
                color: WHITE,
            },
        ];
        self.queue
            .write_buffer(&self.blit_vertices, 0, bytemuck::cast_slice(&quad));
    }

    /// Draw `scene` into `view` (a texture of `size` pixels): plan the batches, upload the vertices and prepare
    /// the text, then one render pass that draws the batches in order, each with its own scissor rectangle. The
    /// pass begins with what `under` says.
    /// With `strict` an image the scene names that is not registered is an error; without it the command is
    /// skipped (used to draw a render target again, whose images may have been destroyed since).
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        view: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
        scene: &dyn UiScene,
        under: Under,
        size: (u32, u32),
        canvas: &Canvas,
        strict: bool,
    ) -> Result<(), RenderError> {
        let images = &self.images;
        let plan = Plan::build(scene, canvas, size, &|h| images.size_of(h));
        if strict && let Some(missing) = plan.missing.first() {
            return Err(RenderError::Image(format!(
                "image {} is not registered (destroyed, or made by another renderer)",
                missing.id()
            )));
        }
        if plan.unbalanced_pops > 0 {
            tracing::warn!(
                "{} PopClip command(s) without a PushClip were ignored",
                plan.unbalanced_pops
            );
        }
        let needed = plan.vertices.len() as u64;
        if needed > self.vertex_capacity {
            self.vertex_capacity = needed.next_power_of_two();
            self.vertices = self.device.noted_buffer(&wgpu::BufferDescriptor {
                label: Some("quad vertices"),
                size: self.vertex_capacity * std::mem::size_of::<Vertex>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !plan.vertices.is_empty() {
            self.queue
                .write_buffer(&self.vertices, 0, bytemuck::cast_slice(&plan.vertices));
        }
        self.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[size.0 as f32, size.1 as f32, 0.0, 0.0]),
        );
        self.text.begin(&self.queue, size);
        let mut slot = 0;
        for batch in &plan.batches {
            if let BatchKind::Text { runs } = &batch.kind {
                self.text.prepare(
                    slot,
                    &self.device,
                    &self.queue,
                    size,
                    canvas,
                    &plan.texts[runs.clone()],
                    batch.scissor,
                )?;
                slot += 1;
            }
        }

        let stamp = crate::gpu_timer::stamp("ui");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match under {
                        Under::Clear(colour) => wgpu::LoadOp::Clear(colour),
                        Under::Kept => wgpu::LoadOp::Load,
                        Under::Upscale => wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let (Under::Upscale, Some((_, _, world, _))) = (under, &self.scaled_target) {
            let linear = &self.samplers[crate::ui_frame::Filter::Linear as usize];
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_bind_group(1, world, &[]);
            pass.set_bind_group(2, linear, &[]);
            pass.set_vertex_buffer(0, self.blit_vertices.slice(..));
            pass.draw(0..6, 0..1);
        }
        let mut slot = 0;
        for batch in &plan.batches {
            match batch.scissor {
                Some(r) => pass.set_scissor_rect(r.x, r.y, r.w, r.h),
                None => pass.set_scissor_rect(0, 0, size.0, size.1),
            }
            match &batch.kind {
                BatchKind::Geometry {
                    image,
                    filter,
                    vertices,
                } => {
                    let (pipeline, texture) = match image.and_then(|h| self.images.get(h)) {
                        Some(entry) => {
                            let Some(gpu) = &entry.gpu else {
                                continue;
                            };
                            let pipeline = if entry.is_target() {
                                &self.pipeline_premultiplied
                            } else {
                                &self.pipeline
                            };
                            (pipeline, &gpu.bind_group)
                        }
                        None => (&self.pipeline, &self.white),
                    };
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.bind_group, &[]);
                    pass.set_bind_group(1, texture, &[]);
                    pass.set_bind_group(2, &self.samplers[*filter as usize], &[]);
                    pass.set_vertex_buffer(0, self.vertices.slice(..));
                    pass.draw(vertices.clone(), 0..1);
                }
                BatchKind::Text { .. } => {
                    self.text.render(slot, &mut pass)?;
                    slot += 1;
                }
            }
        }
        Ok(())
    }

    /// Whether textures in `format` can be uploaded: all can. A block-compressed one is sampled as it is where the GPU
    /// supports that, and decoded to RGBA8 on upload where it does not (a phone's Mali) or `SS2_NO_BC=1` asks (T04-130).
    pub fn supports(&self, format: TexelFormat) -> bool {
        self.world.supports(format)
    }

    /// Whether the GPU samples block-compressed (DXT) textures itself.
    pub fn native_block_compression(&self) -> bool {
        self.world.native_bc()
    }

    /// Make the world decode block-compressed textures, as a GPU without them does (tests).
    #[cfg(test)]
    pub(crate) fn force_decoded_textures_for_tests(&mut self) {
        self.world.force_decoded_textures();
    }

    /// What the world's textures take on the GPU so far (T04-130).
    pub fn texture_memory(&self) -> TextureMemory {
        self.world.texture_memory()
    }

    /// The bytes the level's textures may take together on the card (T04-157): a texture that would take the total past
    /// it is sent without its top mip levels (the texture detail option does the same for every texture), the rest of the
    /// level goes on. `None` (the start): no limit. It holds for the textures uploaded from now on; the owner of the level
    /// sets it before the level is sent. Kept when the world is dropped.
    pub fn set_texture_room(&mut self, room: Option<u64>) {
        self.world.set_texture_room(room);
    }

    /// What a test says the card has (the report's `video_memory`).
    #[cfg(test)]
    pub(crate) fn pretend_video_memory(&mut self, bytes: Option<u64>) {
        self.report.video_memory = bytes;
    }

    /// The size of the picture the renderer draws, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Give the level's textures the room a card with the memory it has leaves them at this picture size, sample count and render
    /// scale ([`texture_room`](crate::texture_room), T04-157). A card whose memory is not known (a chip that shares the main memory)
    /// leaves the room as it is, so nothing is held back that need not be. Call it before the level's textures are sent, after the
    /// anti-aliasing is set. Returns the room set.
    pub fn fit_textures_to_card(&mut self) -> Option<u64> {
        let memory = self.report.video_memory?;
        // The targets of the picture may take half of the card at the most: with more samples than that, fewer (a 4K window with
        // four samples takes 0.5 GiB of targets, which a card of 1 GiB does not have next to the level's textures).
        let was = self.msaa;
        while self.msaa > 1
            && crate::video_memory::targets_estimate(
                self.size,
                self.render_scale.min(self.scale_cap),
                self.msaa,
            ) > memory / 2
        {
            self.msaa_cap = (self.msaa / 2).max(1);
            self.set_msaa(self.msaa_cap);
        }
        if self.msaa != was {
            let note = format!(
                "The graphics card has {} MiB: anti-aliasing is {}x instead of {was}x at this window size.",
                memory >> 20,
                self.msaa
            );
            tracing::warn!("{note}");
            self.memory_notes.push(note);
        }
        let room = crate::video_memory::texture_room(
            memory,
            self.size,
            self.render_scale.min(self.scale_cap),
            self.msaa,
        );
        self.set_texture_room(Some(room));
        Some(room)
    }

    /// Wait until the GPU has done everything it was given so far. For a loading screen: in play it would hold the
    /// frame for as long as the GPU is behind (RFC 0013 amendment 55, T03-046).
    pub fn finish_gpu_work(&self) {
        if let Err(e) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            tracing::debug!(error = %e, "the GPU's work was not waited for");
        }
    }

    /// [`WorldGpu::drawn_as_plain`].
    #[cfg(test)]
    pub(crate) fn drawn_as_plain(&self) -> usize {
        self.world.drawn_as_plain()
    }

    /// Build one more of the pipelines that are otherwise built when a model that needs them is first drawn and hold that
    /// frame (a material pass's), or without which the same picture takes the GPU longer (a plain material's, T04-155).
    /// `false` when there is nothing left to build. For a loading screen: call it until then, as often as a frame has time
    /// for.
    ///
    /// When nothing is left, what the driver learned is written for the next run (T05-008).
    pub fn prepare_pipelines(&self) -> bool {
        let store = self.pipeline_store.as_ref();
        if let Some(store) = store {
            store.go_on();
        }
        let more = self.world.prepare_pipelines(&self.device);
        if !more && let Some(store) = store {
            store.all_made();
        }
        more
    }

    /// Upload a mesh for the world. The handle lasts until the world is dropped (see
    /// [`Renderer::world_generation`]).
    pub fn create_mesh(&mut self, mesh: &MeshData) -> Result<MeshHandle, RenderError> {
        self.world.create_mesh(&self.device, &self.queue, mesh)
    }

    /// Upload a texture for the world. Bytes are used as they are: on an sRGB target the texture is sampled as
    /// sRGB, so a texel drawn at full light shows its own bytes either way.
    pub fn create_texture(&mut self, texture: &TextureData) -> Result<TextureHandle, RenderError> {
        self.world
            .create_texture(&self.device, &self.queue, texture, false)
    }

    /// [`Self::create_texture`] for a texture that is not drawn by the world's own passes but as a glow, a lens flare or a
    /// particle (T04-157): the texture detail option never cut those (it was a clamp in the world's sampler), so they keep all
    /// their levels. Only what the card has no room for is cut from them. A cube map keeps its levels in either case.
    pub fn create_texture_whole(
        &mut self,
        texture: &TextureData,
    ) -> Result<TextureHandle, RenderError> {
        self.world
            .create_texture(&self.device, &self.queue, texture, true)
    }

    /// Replace what the world draws. Nothing changes if it returns an error (a stale or unknown handle, a
    /// non-finite matrix, tint or cutoff).
    pub fn set_world(&mut self, batches: Vec<WorldBatch>) -> Result<(), RenderError> {
        self.world.set_world(&self.device, &self.queue, batches)
    }

    /// [`Self::set_world`] with the first `known` batches that are drawn now and `rest` after them (RFC 0013 amendment 63,
    /// T03-104): for what moves with the world and is given in every frame, without the level's own batches being copied
    /// and compared for it. Nothing changes if it returns an error: that of [`Self::set_world`], or that fewer are drawn.
    pub fn set_world_after(
        &mut self,
        known: usize,
        rest: Vec<WorldBatch>,
    ) -> Result<(), RenderError> {
        self.world
            .set_world_after(&self.device, &self.queue, known, rest)
    }

    /// A number that is another one after every [`Self::set_world`] and every new world, and the same after
    /// [`Self::set_world_after`]: whether that would go on from the list its caller means.
    pub fn world_serial(&self) -> u64 {
        self.world.world_serial()
    }

    /// Replace the ground crumbs the world draws (RFC 0013 amendment 14, T04-064): fields of small instanced meshes,
    /// each lit by its own light and drawn only near the eye. Nothing changes if it returns an error (a stale or
    /// unknown handle, a run outside the field's crumbs or models, a non-finite number).
    pub fn set_crumbs(&mut self, fields: Vec<crate::CrumbField>) -> Result<(), RenderError> {
        self.world.set_crumbs(&self.device, fields)
    }

    /// Run the materials' modifiers (scrolling, pulsing and flickering shade looks, RFC 0013 amendment 22) at
    /// `seconds` of the animation clock from the next frame on; the app gives its own clock every frame (the clock
    /// starts at 0).
    pub fn set_animation_time(&mut self, seconds: f64) {
        self.world.set_animation_time(seconds);
    }

    /// Light models without a lightmap (trees, characters, items, the view model) from the level's own lights, as the
    /// original does (RFC 0013 amendment 19, T04-073); `None` (the default) lights them with a flat light from the
    /// camera. Static batches take it from the next [`Renderer::set_world`] on, so call it first; skinned draws and the
    /// view model from the next frame. It is dropped with the world. Nothing changes if it returns an error (a light
    /// that does not pass [`SceneLight::validate`](ss2_render_api::scene_data::SceneLight::validate)).
    pub fn set_lights(
        &mut self,
        lights: Option<Vec<ss2_render_api::scene_data::SceneLight>>,
    ) -> Result<(), RenderError> {
        self.world.set_lights(lights)
    }

    /// The one light the level's lights (set with [`Renderer::set_lights`]) make around a model drawn with
    /// `transform` (model to world) whose own box is `bounds`: the unit direction towards it and its colour, in stored
    /// values 0 to 1 (RFC 0013 amendment 38, T05-100: what the original's blob shadow is cast along and darkened by).
    /// `None` without level lights.
    pub fn average_light(&self, transform: Mat4, bounds: Aabb) -> Option<([f32; 3], [f32; 3])> {
        self.world.average_light(transform, bounds)
    }

    /// Whether the frame's format is sRGB: blending then happens on linear values, where the original's happened on
    /// the stored ones (T05-100: a darkening blend has to be corrected for it).
    pub fn target_is_srgb(&self) -> bool {
        self.format.is_srgb()
    }

    /// Upload a mesh for layered batches (RFC 0013 amendment 15, T04-065): `mask_uvs` are the blend mask's texture
    /// coordinates, one per vertex. The handle lasts until the world is dropped.
    pub fn create_layered_mesh(
        &mut self,
        mesh: &MeshData,
        mask_uvs: &[[f32; 2]],
    ) -> Result<MeshHandle, RenderError> {
        self.world
            .create_layered_mesh(&self.device, &self.queue, mesh, mask_uvs)
    }

    /// Upload a mesh for shade textures on other UV maps than the base texture's (RFC 0013 amendments 29 and 35, T04-072,
    /// T04-086): `second` are the coordinates of the part's second UV map, `third` those of its third when a texture is
    /// on it, one per vertex each. A [`crate::ShadeLook`] flags the layers read there in `second_uv` and `third_uv`.
    pub fn create_shade_mesh(
        &mut self,
        mesh: &MeshData,
        second: &[[f32; 2]],
        third: Option<&[[f32; 2]]>,
    ) -> Result<MeshHandle, RenderError> {
        self.world
            .create_shade_mesh(&self.device, &self.queue, mesh, second, third)
    }

    /// Replace the layered ground the world draws (RFC 0013 amendment 15, T04-065). Nothing changes if it returns an
    /// error (a stale or unknown handle, a mesh without mask coordinates, a batch without a first layer, a non-finite
    /// number).
    pub fn set_layered(&mut self, batches: Vec<crate::LayeredBatch>) -> Result<(), RenderError> {
        self.world.set_layered(&self.device, batches)
    }

    /// Move instance `instance` of layered batch `batch` (as numbered in the list given to [`Self::set_layered`]) to the
    /// model-to-world `transform` from the next frame on (T04-154: a door or bridge a mover carries).
    ///
    /// # Errors
    /// When there is no such instance (a batch without instances is not drawn) or the matrix is not finite.
    pub fn set_layered_transform(
        &mut self,
        batch: usize,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        self.world
            .set_layered_transform(&self.queue, batch, instance, transform)
    }

    /// Replace the water surfaces the world draws (RFC 0013 amendment 16, T04-066); their meshes are made with
    /// [`Self::create_layered_mesh`]. Nothing changes if it returns an error.
    pub fn set_water(&mut self, batches: Vec<crate::WaterBatch>) -> Result<(), RenderError> {
        self.world.set_water(&self.device, batches)
    }

    /// Move instance `instance` of water batch `batch` (as numbered in the list given to [`Self::set_water`]) to the
    /// model-to-world `transform` from the next frame on (T04-088: the water a mover carries).
    ///
    /// # Errors
    /// When there is no such instance (a batch without instances is not drawn) or the matrix is not finite.
    pub fn set_water_transform(
        &mut self,
        batch: usize,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        self.world
            .set_water_transform(&self.queue, batch, instance, transform)
    }

    /// Replace the refracting surfaces the world draws (RFC 0013 amendment 25, T04-078): glass and the like, drawn
    /// over a copy of the picture at each draw, before water; their meshes are made with [`Self::create_layered_mesh`].
    /// A target that cannot be copied shows mid grey through them. Nothing changes if it returns an error.
    pub fn set_refraction(
        &mut self,
        batches: Vec<crate::RefractionBatch>,
    ) -> Result<(), RenderError> {
        self.world.set_refraction(&self.device, batches)
    }

    /// Replace the refracting surfaces of what flies about (RFC 0013 amendment 41, T04-087: a projectile's body, the
    /// shards of a broken glass), drawn after those of [`Self::set_refraction`], which they leave alone. Sent every
    /// frame there are any, and once empty when there are none left. Nothing changes if it returns an error.
    pub fn set_moving_refraction(
        &mut self,
        batches: &[crate::RefractionBatch],
    ) -> Result<(), RenderError> {
        self.world.set_moving_refraction(&self.device, batches)
    }

    /// Set the refraction copy's resolution bias (`sha_iRefractionMip`, T04-081). Each step halves the scratch
    /// dimensions before their size limits are applied. The bias is clamped to 0–3 and defaults to 0.
    pub fn set_refraction_mip(&mut self, mip: u32) {
        self.world.set_refraction_mip(mip);
    }

    /// Set the view-distance option as a scale (0.5 to 2, 1.0 = the default picture). It scales the crumbs' draw distance, and below 1.0 also stops
    /// drawing skinned things beyond a stand-in distance times the scale; it takes effect on the next frame, no reload.
    pub fn set_view_distance(&mut self, scale: f32) {
        self.world.set_view_distance(scale);
    }

    /// Make `mesh` one level of detail of a model: it is drawn only where the model's level for that distance is its
    /// own (RFC 0013 amendment 51, T04-024b; `ss2_render_api::model_lod`). Call it before the batches that use the mesh
    /// are given to [`Renderer::set_world`]; a mesh never given this is drawn everywhere.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_mesh_lod(
        &mut self,
        mesh: MeshHandle,
        lod: ss2_render_api::model_lod::MeshLod,
    ) -> Result<(), RenderError> {
        self.world.set_mesh_lod(mesh, lod)
    }

    /// [`Renderer::set_mesh_lod`] for a skinned mesh: the draws that use it are drawn (and posed on the GPU) only
    /// where the model's level is the mesh's own.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_skinned_mesh_lod(
        &mut self,
        mesh: SkinnedMeshHandle,
        lod: ss2_render_api::model_lod::MeshLod,
    ) -> Result<(), RenderError> {
        self.world.set_skinned_mesh_lod(mesh, lod)
    }

    /// Give `mesh` its model's cull distance and fade-out (RFC 0013 amendment 53, T04-024c;
    /// `ss2_render_api::model_cull`): a placement of it is drawn only within the distance (judged from the model's box),
    /// fading out over the last metres, and a placement given its own values with [`Renderer::set_placement_culls`] takes
    /// them. Call it before the batches that use the mesh are given to [`Renderer::set_world`]; a mesh never given this
    /// is drawn at every distance.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_mesh_cull(
        &mut self,
        mesh: MeshHandle,
        cull: ss2_render_api::model_cull::MeshCull,
    ) -> Result<(), RenderError> {
        self.world.set_mesh_cull(mesh, cull)
    }

    /// [`Renderer::set_mesh_cull`] for a skinned mesh: the draws that use it fade out and are gone at the distance.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_skinned_mesh_cull(
        &mut self,
        mesh: SkinnedMeshHandle,
        cull: ss2_render_api::model_cull::MeshCull,
    ) -> Result<(), RenderError> {
        self.world.set_skinned_mesh_cull(mesh, cull)
    }

    /// Give `mesh` its model's fade distance in the model's own space, which places its alpha-blended surfaces in the
    /// draw order (T04-085): while a placement's box is nearer than the distance (times its largest stretch) they are
    /// drawn before the other alpha-blended ones, nearest first; else, as for a mesh never given this, last and farthest
    /// first.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_mesh_fade_distance(
        &mut self,
        mesh: MeshHandle,
        distance: f32,
    ) -> Result<(), RenderError> {
        self.world.set_mesh_fade_distance(mesh, distance)
    }

    /// [`Renderer::set_mesh_fade_distance`] for a skinned mesh.
    ///
    /// # Errors
    /// [`RenderError`] for a handle that is stale or unknown.
    pub fn set_skinned_mesh_fade_distance(
        &mut self,
        mesh: SkinnedMeshHandle,
        distance: f32,
    ) -> Result<(), RenderError> {
        self.world.set_skinned_mesh_fade_distance(mesh, distance)
    }

    /// The level's vis boxes and the group each placement (by its model-to-world matrix) and flare (by its position) is
    /// in (RFC 0013 amendment 57, T04-145): past a box's cull distance from the eye its group is not drawn
    /// (`ss2_render_api::model_cull::vis_groups_drawn`). Give every placement, the ones in no group with `None`.
    /// Replaces the earlier lists; call it before [`Renderer::set_world`].
    pub fn set_vis_boxes(
        &mut self,
        boxes: &[ss2_render_api::model_cull::VisBox],
        placements: &[(ss2_core::math::Mat4, Option<usize>)],
        flares: &[(ss2_core::math::Vec3, Option<usize>)],
    ) {
        self.world.set_vis_boxes(boxes, placements, flares);
    }

    /// More placements (by model-to-world matrix) and the vis box each is in, for the items, props and doors made after
    /// the level was sent (RFC 0013 amendment 60, T04-145): they are judged like the placements of
    /// [`Renderer::set_vis_boxes`], whose boxes they name. Give a placement that stays where it is; one that moves is
    /// drawn as long as it is not in the list. Call it before the batches that hold the placements are set.
    pub fn add_vis_placements(&mut self, placements: &[(ss2_core::math::Mat4, Option<usize>)]) {
        self.world.add_vis_placements(placements);
    }

    /// Which vis box's group the effect of each entity (by its serial) is in, for [`Renderer::hidden_vis_effects`]; the
    /// boxes are those of [`Renderer::set_vis_boxes`]. Replaces the earlier list.
    pub fn set_vis_effects(&mut self, effects: impl IntoIterator<Item = (u32, usize)>) {
        self.world.set_vis_effects(effects);
    }

    /// The entities (by serial) whose effect is not to be drawn as `camera` sees it: its vis group is hidden. The effect
    /// itself goes on.
    #[must_use]
    pub fn hidden_vis_effects(
        &self,
        camera: &ss2_render_api::Camera,
    ) -> std::collections::BTreeSet<u32> {
        self.world.hidden_vis_effects(camera, self.size)
    }

    /// Whether the group of each vis box ([`Renderer::set_vis_boxes`]) is drawn as `camera` sees it, into `drawn`: for
    /// what a caller draws by itself and builds before the frame, such as particles.
    pub fn vis_groups_drawn(&self, camera: &ss2_render_api::Camera, drawn: &mut Vec<bool>) {
        self.world.vis_groups(camera, self.size, drawn);
    }

    /// The placements that are part of the sky (RFC 0013 amendment 75), by their model-to-world matrix: a static instance
    /// placed by exactly one of them is drawn right after the sky and behind everything of the world, through the frame's
    /// camera moved to `viewer`, without fog and at every distance, and no longer where it stands. Nothing of them shows
    /// while the sky is drawn as the flat fog colour. Replaces the earlier list, which also goes with the world; call it
    /// before [`Renderer::set_world`]. Layered grounds, water and refracting surfaces stay in the world.
    pub fn set_sky_placements(
        &mut self,
        viewer: ss2_core::math::Vec3,
        placements: &[ss2_core::math::Mat4],
    ) {
        self.world.set_sky_placements(viewer, placements);
    }

    /// The placements that carry a cull distance or a fade length of their own (RFC 0013 amendment 53), by their
    /// model-to-world matrix: a static instance placed by exactly that matrix takes the values, which can only shorten
    /// its mesh's distance. Replaces the earlier list; call it before [`Renderer::set_world`].
    pub fn set_placement_culls(
        &mut self,
        placements: &[(
            ss2_core::math::Mat4,
            ss2_render_api::model_cull::PlacementCull,
        )],
    ) {
        self.world.set_placement_culls(placements);
    }

    /// Set the quality's `lod_bias` (-4 to 4; [`ss2_render_api::quality::QualitySettings::lod_bias`]): every model is
    /// judged at 2 to the power of it times its distance, so a higher bias draws coarser levels sooner and 0 is the
    /// original's own distances. It takes effect on the next frame. A caller that has the original's multiplier
    /// (`ren_fLODBias`) passes its base-2 logarithm.
    pub fn set_lod_bias(&mut self, bias: f32) {
        self.world.set_lod_bias(bias);
    }

    /// The bias set by [`Renderer::set_lod_bias`] (0 until changed).
    pub fn lod_bias(&self) -> f32 {
        self.world.lod_bias()
    }

    /// Upload a skinned mesh for the world (RFC 0013 amendment 7). The handle lasts until the world is dropped.
    pub fn create_skinned_mesh(
        &mut self,
        mesh: &SkinnedMeshData,
    ) -> Result<SkinnedMeshHandle, RenderError> {
        self.world
            .create_skinned_mesh(&self.device, &self.queue, mesh)
    }

    /// [`Renderer::create_skinned_mesh`] with a second set of texture coordinates, one per vertex, for the shade
    /// textures a [`crate::ShadeLook`] lays there (RFC 0013 amendment 29, T04-072: the palms' gradients).
    pub fn create_skinned_mesh_with_second_uvs(
        &mut self,
        mesh: &SkinnedMeshData,
        second_uvs: &[[f32; 2]],
    ) -> Result<SkinnedMeshHandle, RenderError> {
        self.world.create_skinned_mesh_with_second_uvs(
            &self.device,
            &self.queue,
            mesh,
            second_uvs,
            None,
        )
    }

    /// [`Renderer::create_skinned_mesh_with_second_uvs`] with a third set of texture coordinates too, for the shade
    /// textures a [`crate::ShadeLook`] lays there in `third_uv` (RFC 0013 amendment 35, T04-086: the bush's stain).
    pub fn create_skinned_mesh_with_third_uvs(
        &mut self,
        mesh: &SkinnedMeshData,
        second_uvs: &[[f32; 2]],
        third_uvs: &[[f32; 2]],
    ) -> Result<SkinnedMeshHandle, RenderError> {
        self.world.create_skinned_mesh_with_second_uvs(
            &self.device,
            &self.queue,
            mesh,
            second_uvs,
            Some(third_uvs),
        )
    }

    /// Replace the skinned meshes the world draws: `draws[i]` becomes skinned instance `i`, posed by its own palette
    /// and drawn after the static batches with the same lighting and fog. They are dropped with the world. Nothing
    /// changes if it returns an error (a stale or unknown handle, a palette whose length is not the mesh's bone
    /// count, a non-finite value).
    pub fn set_skinned(&mut self, draws: Vec<SkinnedDraw>) -> Result<(), RenderError> {
        self.world.set_skinned(&self.device, draws)
    }

    /// [`Self::set_skinned`] for a list whose first `known` draws are the ones drawn now, which stay where they were
    /// moved to and as they were posed last: `draws[i]` becomes skinned instance `known + i`. A level's own animated
    /// placements stay so while its characters come and go (T03-104).
    ///
    /// # Errors
    /// The ones of [`Self::set_skinned`], and fewer than `known` draws; nothing changes then.
    pub fn set_skinned_after(
        &mut self,
        known: usize,
        draws: &[SkinnedDraw],
    ) -> Result<(), RenderError> {
        self.world.set_skinned_after(&self.device, known, draws)
    }

    /// Pose skinned instance `instance` from the next frame on: one bone-to-model matrix per bone of its mesh
    /// (see [`ss2_render_api::skinning::SkeletonData::model_transforms`]). Call it every frame an animation plays.
    /// Nothing changes if it returns an error (an unknown instance, a wrong length, a non-finite matrix).
    pub fn set_bone_palette(
        &mut self,
        instance: usize,
        palette: &[Mat4],
    ) -> Result<(), RenderError> {
        self.world.set_bone_palette(instance, &palette.into())
    }

    /// [`Self::set_bone_palette`] for a palette that is given to many instances (one model in one pose) and
    /// that most of them need on the GPU in no frame: it is checked and kept, and written in the first frame its
    /// instance is drawn. The picture is the one `set_bone_palette` gives (T09-281).
    ///
    /// # Errors
    /// The ones of [`Self::set_bone_palette`]; nothing changes then.
    pub fn set_bone_palette_shared(
        &mut self,
        instance: usize,
        palette: &std::sync::Arc<[Mat4]>,
    ) -> Result<(), RenderError> {
        self.world.set_bone_palette(instance, palette)
    }

    /// Move skinned instance `instance` to the model-to-world `transform` from the next frame on.
    pub fn set_skinned_transform(
        &mut self,
        instance: usize,
        transform: Mat4,
    ) -> Result<(), RenderError> {
        self.world.set_skinned_transform(instance, transform)
    }

    /// How many static batch looks GPU objects have been made for, for the tests.
    #[cfg(test)]
    pub(crate) fn batch_looks_built(&self) -> u64 {
        self.world.batch_looks_built
    }

    /// Per static batch, the instance ranges `camera` can show on a square target, for the tests.
    #[cfg(test)]
    pub(crate) fn runs_seen(&self, camera: &Camera) -> Vec<Vec<std::ops::Range<u32>>> {
        self.world.runs_seen(camera)
    }

    /// How many static instances [`Self::set_world`] has made.
    #[cfg(test)]
    pub(crate) fn instances_made(&self) -> u64 {
        self.world.instances_made
    }

    /// How many skinned draws are drawn with a shape of their mesh, for the tests.
    #[cfg(test)]
    pub(crate) fn shaped_draws(&self) -> usize {
        self.world.shaped_draws()
    }

    /// How many skinned draws GPU objects have been made for, for the tests.
    #[cfg(test)]
    pub(crate) fn skinned_built(&self) -> u64 {
        self.world.skinned_built
    }

    /// How many looks were made for them.
    #[cfg(test)]
    pub(crate) fn skinned_looks_built(&self) -> u64 {
        self.world.skinned_looks_built()
    }

    /// The number of skinned instances ([`Renderer::set_skinned`]).
    pub fn skinned_count(&self) -> usize {
        self.world.skinned_count()
    }

    /// Replace the sky drawn behind the world (`None`: no sky, the clear colour shows); it is dropped with the world.
    /// Nothing changes if it returns an error (a stale or unknown texture, a non-finite tint).
    pub fn set_sky(&mut self, sky: Option<SkyBatch>) -> Result<(), RenderError> {
        self.world.set_sky(&self.device, sky)
    }

    /// Replace what the viewmodel pass draws (`None`: nothing) from the next frame on: the first-person weapon,
    /// drawn after the world in its own projection, landing on top of it, before the bloom (T04-030,
    /// `ss2_render::viewmodel`, RFC 0013 amendment 20). Nothing changes if it returns an error (an out-of-range field of view or near
    /// plane, or a draw with a stale or unknown mesh, a wrong-length palette or a non-finite value).
    pub fn set_viewmodel(&mut self, viewmodel: Option<ViewModel>) -> Result<(), RenderError> {
        self.world.set_viewmodel(&self.device, viewmodel)
    }

    /// Fog the world from the next frame on (`None`: no fog; RFC 0013 amendment 4). The sky is not fogged unless
    /// [`Renderer::set_sky_fog`] is on. Call it
    /// every frame with the fog where the camera is; it survives [`Renderer::clear_world`] and is reset by a device
    /// rebuild. Nothing changes if it returns an error ([`Fog::validate`]).
    pub fn set_fog(&mut self, fog: Option<Fog>) -> Result<(), RenderError> {
        self.world.set_fog(fog)
    }

    /// With `on`, the sky is drawn as the flat fog colour whenever there is fog, as the original does (its sky shader
    /// writes a constant full fog, `docs/re/environment.md` T01-429); off (the default) keeps the sky visible. It
    /// survives [`Renderer::clear_world`] and is reset by a device rebuild.
    pub fn set_sky_fog(&mut self, on: bool) {
        self.world.set_sky_fog(on);
    }

    /// Draw the level's static geometry (the placed models, the terrain, the water and the crumbs;
    /// refracting surfaces stay) or leave it out, for a developer
    /// looking at what is behind it (T11-005). On by default; only the picture changes.
    pub fn set_draw_static(&mut self, on: bool) {
        self.world.set_draw_static(on);
    }

    /// The level's lens flares and lamp glows (roadmap T04-089, [`ss2_render_api::flares`]), drawn over the world from
    /// the next frame on wherever their sources are seen; they are dropped with the world. Nothing changes if it
    /// returns an error (a stale or unknown texture).
    pub fn set_flares(
        &mut self,
        flares: &[ss2_render_api::flares::Flare<TextureHandle>],
    ) -> Result<(), RenderError> {
        self.world.set_flares(&self.device, flares)
    }

    /// Draw `frame`'s particles from the next frame on (roadmap T04-013, `ss2_render::particles`): after the opaque
    /// world, depth-tested against it without writing depth, batch by batch in the frame's order with each batch's
    /// blend mode and texture (`None`: white). Call it every frame with that frame's particles (an empty frame draws
    /// none); they are dropped with the world. Nothing changes if it returns an error (a stale or unknown texture).
    pub fn set_particles(
        &mut self,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
    ) -> Result<(), RenderError> {
        self.world.set_particles(&self.device, &self.queue, frame)
    }

    /// Draw `frame`'s particles as part of the sky from the next frame on (RFC 0013 amendment 74: a level's moving
    /// clouds): right after the sky and behind everything opaque, through the frame's camera moved to `viewer`, the place
    /// the sky's own scene is seen from, and without fog. Nothing of it shows while the sky is drawn as the flat fog
    /// colour ([`Renderer::set_sky_fog`]). Call it every frame (an empty frame draws none); they are dropped with the
    /// world. Nothing changes if it returns an error (a stale or unknown texture).
    pub fn set_sky_particles(
        &mut self,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
        viewer: Vec3,
    ) -> Result<(), RenderError> {
        self.world
            .set_sky_particles(&self.device, &self.queue, frame, viewer)
    }

    /// Draw `frame`'s particles in the viewmodel pass from the next frame on (roadmap T04-050: a weapon's muzzle
    /// flash and smoke): their positions are in that pass's own camera space (that of [`ViewModel`]'s draws), they are drawn
    /// after the weapon, depth-tested against it without writing depth, batch by batch in the frame's order. Nothing
    /// is drawn while no view model is set. Call it every frame (an empty frame draws none); they are dropped with
    /// the world. Nothing changes if it returns an error (a stale or unknown texture).
    pub fn set_viewmodel_particles(
        &mut self,
        frame: &ss2_render_api::particles::ParticleFrame<TextureHandle>,
    ) -> Result<(), RenderError> {
        self.world
            .set_viewmodel_particles(&self.device, &self.queue, frame)
    }

    /// Draw the outlines of skinned instances as the next picture poses them, white on black, each into a tile of `side`
    /// pixels of one texture, for shadows (RFC 0013 amendment 39, T04-011). As many as fit are drawn, the first ones;
    /// `None`: nothing was. The texture is good until the next call or until the world is dropped.
    pub fn draw_outlines(
        &mut self,
        side: u32,
        outlines: &[crate::Outline],
    ) -> Result<Option<crate::OutlineAtlas>, RenderError> {
        let stamp = self
            .timer
            .as_ref()
            .filter(|_| self.timing)
            .map(GpuTimer::outline_stamp);
        let atlas =
            self.world
                .draw_outlines(&self.device, &self.queue, side, outlines, stamp.as_ref())?;
        // The frame this belongs to starts with the pass, which wrote the start of the frame's time.
        self.outline_stamped = atlas.is_some() && stamp.is_some();
        Ok(atlas)
    }

    /// Draw `lines` (typically `DebugDraw::lines()`, roadmap T04-018b, `docs/DEBUG_DRAW.md`) from the next frame
    /// on, in the debug-overlay stage after the world's own geometry: a depth-tested line
    /// ([`ss2_render_api::DebugLine::depth_test`]) is hidden behind whatever the world and skinned draws put in
    /// the depth buffer that frame, an always-on-top one never is. Call it every frame with the latest lines
    /// (an empty slice draws none). Labels are not drawn here: project them with
    /// [`ss2_render_api::DebugDraw::project_labels`] and add them to a [`crate::UiFrame`] with
    /// [`crate::push_debug_labels`] instead.
    pub fn set_debug_lines(&mut self, lines: &[DebugLine]) {
        self.world.set_debug_lines(&self.device, lines);
    }

    /// Bloom the world from the next frame on, each of `blooms` in turn (empty: no bloom; RFC 0013 amendment 6). Call
    /// it every frame with the blooms where the camera is. Nothing changes if any fails [`Bloom::validate`].
    pub fn set_blooms(&mut self, blooms: &[Bloom]) -> Result<(), RenderError> {
        for b in blooms {
            b.validate()
                .map_err(|e| RenderError::World(e.to_string()))?;
        }
        self.blooms = blooms.to_vec();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_bloom_copies_for_tests(&mut self, on: bool) {
        self.bloom_copies = on;
    }

    /// Scale every bloom by `bias`, the original's video option `efx_fBloomBias` (clamped to 0..=10, as the original
    /// does; below 0.1 no bloom is drawn; the engine's default is 1, RFC 0013 amendment 18).
    pub fn set_bloom_bias(&mut self, bias: f32) {
        self.bloom_bias = if bias.is_finite() {
            bias.clamp(0.0, 10.0)
        } else {
            crate::bloom::DEFAULT_BLOOM_BIAS
        };
    }

    /// Put the whole picture (world, bloom and interface) through the original's display gamma ramp from the next frame
    /// on (RFC 0013 amendment 37, T04-107): its values are held to the ranges the original clamps them to. The shipped
    /// values ([`GammaRamp::default`]) are the identity and draw no pass, so a caller that never sets one changes
    /// nothing.
    pub fn set_gamma_ramp(&mut self, ramp: GammaRamp) {
        self.gamma_ramp = ramp.clamped();
    }

    /// The ramp in force ([`Renderer::set_gamma_ramp`]).
    pub fn gamma_ramp(&self) -> GammaRamp {
        self.gamma_ramp
    }

    /// Multiply every colour of the whole picture, in linear light, by `rows` (rows by columns) before the ramp, from
    /// the next frame on (RFC 0013 amendment 54, T10-010b): the correction for a colour-blind player. `None`, the
    /// default, draws no pass of its own; so does a matrix with a number that is not finite.
    pub fn set_color_correction(&mut self, rows: Option<[[f32; 3]; 3]>) {
        self.color_correction = rows.filter(|m| m.iter().flatten().all(|v| v.is_finite()));
    }

    /// The ramp to draw through this frame, if it or the colour correction changes anything.
    fn active_ramp(&self) -> Option<GammaRamp> {
        (!self.gamma_ramp.is_identity() || self.color_correction.is_some())
            .then_some(self.gamma_ramp)
    }

    #[cfg(test)]
    pub(crate) fn sky_fog_for_tests(&self) -> bool {
        self.world.sky_fog()
    }

    /// Drop every mesh, texture and batch of the world, the skinned meshes and instances, and the sky.
    pub fn clear_world(&mut self) {
        self.world.clear();
        // The targets of the picture go with the level (T04-157): the menu draws no world, and the next level makes them again.
        self.bloom.release();
        self.scaled_target = None;
    }

    /// Changes whenever the world is dropped: by [`Renderer::clear_world`], or by a GPU device rebuild after
    /// which the owner of the level must upload it again. Handles from another generation are refused.
    pub fn world_generation(&self) -> u64 {
        self.world.generation()
    }

    /// The bytes of pixels the renderer keeps on the CPU for the images it was given (T03-110): what a rebuilt device is
    /// filled from.
    #[must_use]
    pub fn image_pixel_bytes(&self) -> u64 {
        self.images.pixel_bytes()
    }

    /// Say how a picture made by [`Renderer::create_image_named`] is read again, by its name. `None` (the start) makes those
    /// pictures keep their pixels like any other.
    pub fn set_image_reloader(&mut self, reloader: Option<ImageReloader>) {
        self.image_reloader = reloader;
    }

    /// [`Renderer::create_image`] for a picture that can be read again from the install by `name`
    /// ([`Renderer::set_image_reloader`]): the renderer keeps no copy of the pixels (91 MiB of interface pictures at the
    /// highest quality) and reads them again only when it has to fill a new device. Without a reloader it keeps them as
    /// `create_image` does. A picture that cannot be read then is a transparent one of the same size.
    pub fn create_image_named(
        &mut self,
        image: &ImageRgba8,
        name: &str,
    ) -> Result<ImageHandle, RenderError> {
        if self.image_reloader.is_none() {
            return self.create_image(image);
        }
        let (w, h) = (image.width, image.height);
        self.check_image_size((w, h))?;
        let expected = w as usize * h as usize * 4;
        if image.pixels.len() != expected {
            return Err(RenderError::Image(format!(
                "a {w}x{h} image needs {expected} bytes of RGBA8, got {}",
                image.pixels.len()
            )));
        }
        let handle = self
            .images
            .insert((w, h), Source::Named(name.into()))
            .ok_or_else(|| RenderError::Image("out of image handles".into()))?;
        self.make_gpu_image_from(handle, Some(image));
        Ok(handle)
    }

    /// Make an image the renderer can draw: `image` is uploaded and a copy of its pixels is kept, so that it
    /// can be uploaded again after the GPU device is rebuilt. Nothing changes if it returns an error.
    ///
    /// Uploaded images have straight (not premultiplied) alpha. The texture is `Rgba8Unorm`, or `Rgba8UnormSrgb`
    /// when the target is an sRGB format, so that an image drawn 1:1 shows its own bytes in either case.
    pub fn create_image(&mut self, image: &ImageRgba8) -> Result<ImageHandle, RenderError> {
        let (w, h) = (image.width, image.height);
        self.check_image_size((w, h))?;
        let expected = w as usize * h as usize * 4;
        if image.pixels.len() != expected {
            return Err(RenderError::Image(format!(
                "a {w}x{h} image needs {expected} bytes of RGBA8, got {}",
                image.pixels.len()
            )));
        }
        let handle = self
            .images
            .insert((w, h), Source::Pixels(Arc::new(image.clone())))
            .ok_or_else(|| RenderError::Image("out of image handles".into()))?;
        self.make_gpu_image(handle);
        Ok(handle)
    }

    /// Replace the pixels of an uploaded image in place: the same handle and GPU texture, new content (a movie's
    /// picture, 30 or 60 times a second, instead of a new image each time). `image` must be as large as the image
    /// that was made; a render target, an unknown handle, another size or a wrong byte count is an error and
    /// changes nothing. The kept CPU copy is updated too, so the new pixels survive a rebuilt device.
    pub fn update_image(
        &mut self,
        handle: ImageHandle,
        image: &ImageRgba8,
    ) -> Result<(), RenderError> {
        let (w, h) = (image.width, image.height);
        let expected = w as usize * h as usize * 4;
        if image.pixels.len() != expected {
            return Err(RenderError::Image(format!(
                "a {w}x{h} image needs {expected} bytes of RGBA8, got {}",
                image.pixels.len()
            )));
        }
        let Some(entry) = self.images.get_mut(handle) else {
            return Err(RenderError::Image(format!(
                "image {} is not registered",
                handle.id()
            )));
        };
        let Source::Pixels(kept) = &mut entry.source else {
            return Err(RenderError::Image(
                "a render target is drawn into, and a picture read from the install is not updated"
                    .into(),
            ));
        };
        if entry.size != (w, h) {
            return Err(RenderError::Image(format!(
                "the image is {}x{}, the update {w}x{h}",
                entry.size.0, entry.size.1
            )));
        }
        // Where nobody else holds the kept copy it is overwritten without allocating.
        match Arc::get_mut(kept) {
            Some(own) => own.pixels.copy_from_slice(&image.pixels),
            None => *kept = Arc::new(image.clone()),
        }
        if let Some(gpu) = &entry.gpu {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &gpu.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &image.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        Ok(())
    }

    /// Make an empty (transparent) image of `width` x `height` pixels that [`Renderer::render_to_target`] can
    /// draw into and that can then be drawn like any other image.
    pub fn create_render_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<ImageHandle, RenderError> {
        self.check_image_size((width, height))?;
        let handle = self
            .images
            .insert((width, height), Source::Target(None))
            .ok_or_else(|| RenderError::Image("out of image handles".into()))?;
        self.make_gpu_image(handle);
        Ok(handle)
    }

    fn check_image_size(&self, (w, h): (u32, u32)) -> Result<(), RenderError> {
        let limit = self.device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > limit || h > limit {
            return Err(RenderError::Image(format!(
                "an image must be between 1x1 and {limit}x{limit} pixels, not {w}x{h}"
            )));
        }
        Ok(())
    }

    /// Forget an image and free its GPU memory. `false` if there was no such image. Drawing it afterwards is an
    /// error. A render target that was drawn from it keeps its pixels; if the device is rebuilt it is drawn again
    /// without the destroyed image.
    pub fn destroy_image(&mut self, image: ImageHandle) -> bool {
        self.images.remove(image)
    }

    /// The size of an image, `None` if it does not exist.
    pub fn image_size(&self, image: ImageHandle) -> Option<(u32, u32)> {
        self.images.size_of(image)
    }

    /// How many images are registered.
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// Draw `frame` into the render target `target`, replacing what it held.
    ///
    /// Coordinates are the **pixels of the target** (origin top left; the 1920x1080 canvas is not applied), and
    /// the target is cleared to `clear` first. The target holds **premultiplied alpha**, so `clear` is
    /// premultiplied before it is used, and the target is drawn with premultiplied blending later: semi-transparent
    /// pictures come out the same as when drawn directly.
    ///
    /// **A picture cannot be drawn into itself**: it is an error if `frame` draws `target`, or draws an image
    /// that was rendered (however indirectly) from `target`. Drawing one target into another is fine, to any
    /// depth: render the inner one first.
    ///
    /// The frame is kept (a copy) as the recipe of the target, so that it can be drawn again after the GPU
    /// device is rebuilt; a target drawn from other targets is replayed after them, and so shows *their latest*
    /// content, not the content they had when it was rendered.
    pub fn render_to_target(
        &mut self,
        target: ImageHandle,
        frame: &UiFrame,
        clear: Color,
    ) -> Result<(), RenderError> {
        self.check_device()?;
        match self.images.get(target) {
            Some(entry) if entry.is_target() => {}
            Some(_) => {
                return Err(RenderError::Image(format!(
                    "image {} is an uploaded image, not a render target",
                    target.id()
                )));
            }
            None => {
                return Err(RenderError::Image(format!(
                    "image {} is not registered",
                    target.id()
                )));
            }
        }
        let used: Vec<ImageHandle> = frame.images().collect();
        let images = &self.images;
        if would_loop(target, &used, &|h| images.rendered_from(h)) {
            return Err(RenderError::Image(format!(
                "the frame would draw render target {} into itself",
                target.id()
            )));
        }
        self.draw_into_target(target, frame, clear, true)?;
        if let Some(entry) = self.images.get_mut(target) {
            match &mut entry.source {
                Source::Target(Some(recipe)) => {
                    recipe.frame.clone_from(frame);
                    recipe.clear = clear;
                }
                source => {
                    *source = Source::Target(Some(Recipe {
                        frame: frame.clone(),
                        clear,
                    }));
                }
            }
        }
        Ok(())
    }

    fn draw_into_target(
        &mut self,
        target: ImageHandle,
        frame: &UiFrame,
        clear: Color,
        strict: bool,
    ) -> Result<(), RenderError> {
        let (size, texture) = match self.images.get(target) {
            Some(entry) => match &entry.gpu {
                Some(gpu) => (entry.size, gpu.texture.clone()),
                None => {
                    return Err(RenderError::Image(format!(
                        "render target {} has no GPU texture",
                        target.id()
                    )));
                }
            },
            None => {
                return Err(RenderError::Image(format!(
                    "image {} is not registered",
                    target.id()
                )));
            }
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("render target"),
            });
        let a = f64::from(clear.0[3]);
        let premultiplied = wgpu::Color {
            r: f64::from(clear.0[0]) * a,
            g: f64::from(clear.0[1]) * a,
            b: f64::from(clear.0[2]) * a,
            a,
        };
        // Pixels of the target: no scale, no offset.
        let canvas = Canvas {
            scale: 1.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        };
        self.draw(
            &view,
            &mut encoder,
            frame,
            Under::Clear(premultiplied),
            size,
            &canvas,
            strict,
        )?;
        self.queue.submit(Some(encoder.finish()));
        self.text.trim();
        Ok(())
    }

    /// Read an image back as RGBA8. Slow (it waits for the GPU): meant for tests and tools. A render target
    /// holds premultiplied alpha; an uploaded image is returned as it was given.
    pub fn read_image(&mut self, image: ImageHandle) -> Result<ImageRgba8, RenderError> {
        self.check_device()?;
        let Some(entry) = self.images.get(image) else {
            return Err(RenderError::Image(format!(
                "image {} is not registered",
                image.id()
            )));
        };
        if let Source::Pixels(pixels) = &entry.source {
            return Ok((**pixels).clone());
        }
        if let Source::Named(name) = &entry.source {
            return self
                .reload(name, entry.size)
                .ok_or_else(|| RenderError::Image(format!("{name} cannot be read again")));
        }
        let size = entry.size;
        let Some(gpu) = &entry.gpu else {
            return Err(RenderError::Image("the image has no GPU texture".into()));
        };
        let swap = match self.format {
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => false,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => true,
            other => {
                return Err(RenderError::Image(format!(
                    "a render target of format {other:?} cannot be read back as RGBA8"
                )));
            }
        };
        let texture = gpu.texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("read image"),
            });
        let pixels = self.read_texture(encoder, &texture, size, swap)?;
        Ok(ImageRgba8 {
            width: size.0,
            height: size.1,
            pixels,
        })
    }

    /// The picture `name` read again, if the reloader gives one of the size `size`.
    fn reload(&self, name: &str, size: (u32, u32)) -> Option<ImageRgba8> {
        let image = (self.image_reloader.as_ref()?)(name)?;
        ((image.width, image.height) == size
            && image.pixels.len() == size.0 as usize * size.1 as usize * 4)
            .then_some(image)
    }

    /// Make the GPU objects of image `handle` (its content is uploaded, or left transparent for a target).
    fn make_gpu_image(&mut self, handle: ImageHandle) {
        self.make_gpu_image_from(handle, None);
    }

    /// The GPU objects of an image; `given` are the pixels of a picture that has just been made by name (no reading again).
    fn make_gpu_image_from(&mut self, handle: ImageHandle, given: Option<&ImageRgba8>) {
        let Some(entry) = self.images.get(handle) else {
            return;
        };
        let reloaded: Option<ImageRgba8> = match (&entry.source, given) {
            (Source::Named(name), None) => self.reload(name, entry.size),
            _ => None,
        };
        let (w, h) = entry.size;
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let named = given.or(reloaded.as_ref());
        let blank;
        let texture = match &entry.source {
            Source::Pixels(_) | Source::Named(_) => {
                let pixels: &[u8] = match (&entry.source, named) {
                    (Source::Pixels(image), _) => &image.pixels,
                    (_, Some(image)) => &image.pixels,
                    _ => {
                        // Read again and not found: transparent, so that the picture is left out and nothing else is.
                        blank = vec![0u8; w as usize * h as usize * 4];
                        &blank
                    }
                };
                let format = if self.format.is_srgb() {
                    wgpu::TextureFormat::Rgba8UnormSrgb
                } else {
                    wgpu::TextureFormat::Rgba8Unorm
                };
                crate::guarded::texture_with_data(
                    &self.device,
                    &self.queue,
                    &wgpu::TextureDescriptor {
                        label: Some("image"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    },
                    pixels,
                )
            }
            Source::Target(_) => crate::guarded::texture(
                &self.device,
                &wgpu::TextureDescriptor {
                    label: Some("render target"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
            ),
        };
        // A refused image is left out of the picture (its draws are skipped, as for an image without a texture).
        let Some(texture) = texture else {
            if let Some(entry) = self.images.get_mut(handle) {
                entry.gpu = None;
            }
            return;
        };
        let bind_group = texture_group(&self.device, &self.texture_layout, &texture, "image");
        if let Some(entry) = self.images.get_mut(handle) {
            entry.gpu = Some(GpuImage {
                texture,
                bind_group,
            });
        }
    }

    /// Make the GPU objects of every image again (after the device was rebuilt) and draw the render targets
    /// again, each after the images it was drawn from.
    fn restore_images(&mut self) -> Result<(), RenderError> {
        let handles: Vec<ImageHandle> = self.images.handles().collect();
        for handle in handles {
            self.make_gpu_image(handle);
        }
        for handle in replay_order(&self.images.dependencies()) {
            let recipe = match self.images.get(handle) {
                Some(entry) => match &entry.source {
                    Source::Target(Some(recipe)) => Some((recipe.frame.clone(), recipe.clear)),
                    _ => None,
                },
                None => None,
            };
            if let Some((frame, clear)) = recipe {
                self.draw_into_target(handle, &frame, clear, false)?;
            }
        }
        Ok(())
    }
}

fn texture_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    texture: &wgpu::Texture,
    label: &str,
) -> wgpu::BindGroup {
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    })
}

pub(crate) fn capture_texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> Result<wgpu::Texture, RenderError> {
    let limit = device.limits().max_texture_dimension_2d;
    if width > limit || height > limit {
        return Err(RenderError::Device(format!(
            "capture size {width}x{height} exceeds the texture limit of {limit}"
        )));
    }
    Ok(device.noted_texture(&wgpu::TextureDescriptor {
        label: Some("capture texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    }))
}

fn pack_capture_rows(data: &[u8], row_bytes: usize, pitch: usize, swap_red_blue: bool) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(data.len() / pitch * row_bytes);
    for row in data.chunks_exact(pitch) {
        pixels.extend_from_slice(&row[..row_bytes]);
    }
    if swap_red_blue {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    pixels
}

fn present_mode(vsync: bool) -> wgpu::PresentMode {
    if vsync {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_capture_rows_are_unpadded_and_swizzled() {
        let rows = [10, 20, 30, 40, 0, 0, 0, 0, 50, 60, 70, 80, 0, 0, 0, 0];
        assert_eq!(
            pack_capture_rows(&rows, 4, 8, true),
            [30, 20, 10, 40, 70, 60, 50, 80]
        );
        assert_eq!(
            pack_capture_rows(&rows, 4, 8, false),
            [10, 20, 30, 40, 50, 60, 70, 80]
        );
    }

    #[test]
    fn floating_point_target_can_be_captured_as_rgba8() {
        let _gpu = crate::gpu::gpu_test_guard();
        let config = GpuConfig::from_env();
        let instance = gpu::make_instance(&config, None);
        let format = wgpu::TextureFormat::Rgba16Float;
        let gpu = match pollster::block_on(gpu::request_gpu(&instance, None, Some(format), &config))
        {
            Ok(gpu) => gpu,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(error) => panic!("renderer creation failed: {error}"),
        };
        let size = (37, 19);
        let texture = capture_texture(&gpu.device, format, size).unwrap();
        let mut renderer = Renderer::build(gpu, Target::Offscreen { texture }, size);
        let capture = renderer
            .capture_frame(None, Color([0.0, 0.0, 1.0, 1.0]))
            .unwrap();
        assert_eq!((capture.width, capture.height), size);
        assert_eq!(capture.pixels.len(), (size.0 * size.1 * 4) as usize);
        assert!(
            capture
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [0, 0, 255, 255])
        );
    }

    fn offscreen_or_skip(size: (u32, u32)) -> Option<Renderer> {
        match Renderer::new_offscreen(size) {
            Ok(renderer) => Some(renderer),
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                None
            }
            Err(error) => panic!("renderer creation failed: {error}"),
        }
    }

    fn one_red_square() -> DrawList {
        let mut list = DrawList::default();
        list.quads.push(ss2_ui::Quad {
            rect: ss2_ui::Rect {
                x: 100.0,
                y: 100.0,
                w: 400.0,
                h: 300.0,
            },
            color: Color([1.0, 0.0, 0.0, 1.0]),
        });
        list
    }

    /// T03-046: what is sent for pictures that are not drawn (here for want of a window) is let go of.
    #[test]
    fn a_game_that_goes_on_unseen_does_not_pile_up_gpu_memory() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((16, 16)) else {
            return;
        };
        let texel = TextureData::solid([255; 4]);
        let mut held = Vec::new();
        for _ in 0..4 {
            for _ in 0..50 {
                renderer.create_texture(&texel).unwrap();
                renderer.clear_world();
                assert!(
                    renderer
                        .render(&DrawList::default(), Color([0.0; 4]))
                        .is_err()
                );
            }
            renderer.finish_gpu_work();
            let Some(report) = renderer.device.generate_allocator_report() else {
                eprintln!("SKIPPED (this backend does not report its memory)");
                return;
            };
            held.push(report.allocations.len());
        }
        assert!(held[3] <= held[0] + 8, "{held:?}");
    }

    #[test]
    fn a_device_that_is_destroyed_is_rebuilt_and_the_same_picture_comes_out() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((160, 90)) else {
            return;
        };
        let list = one_red_square();
        let clear = Color([0.0, 0.0, 0.2, 1.0]);
        let before = renderer.render_to_image(&list, clear).unwrap();
        assert_eq!(renderer.stats(), RenderStats::default());
        assert!(
            before
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 200 && p[1] < 50),
            "the square is drawn before the loss"
        );

        renderer.device.destroy();
        let after = renderer
            .render_to_image(&list, clear)
            .expect("the next frame rebuilds the device and draws");
        assert_eq!(after, before, "the rebuilt renderer draws the same picture");
        assert_eq!(renderer.stats().device_rebuilds, 1);
        assert!(!renderer.lost.is_set(), "the new device is not lost");
        let lines = renderer.report().lines();
        assert!(lines[0].starts_with("GPU: "), "{lines:?}");

        // And it can happen again.
        renderer.device.destroy();
        assert_eq!(renderer.render_to_image(&list, clear).unwrap(), before);
        assert_eq!(renderer.stats().device_rebuilds, 2);
    }

    #[test]
    fn a_device_that_keeps_being_lost_ends_in_an_error_not_an_endless_loop() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((32, 32)) else {
            return;
        };
        let list = DrawList::default();
        let clear = Color([0.0, 0.0, 0.0, 1.0]);
        let mut outcome = Ok(());
        for _ in 0..10 {
            renderer.device.destroy();
            outcome = renderer.render_to_image(&list, clear).map(|_| ());
            if outcome.is_err() {
                break;
            }
        }
        assert!(
            matches!(outcome, Err(RenderError::DeviceLost(_))),
            "after the allowed rebuilds it gives up: {outcome:?}"
        );
        assert_eq!(
            renderer.stats().device_rebuilds,
            3,
            "three rebuilds are allowed within the window"
        );
    }

    #[test]
    fn render_looks_for_a_lost_device_before_anything_else() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((32, 32)) else {
            return;
        };
        renderer.device.destroy();
        // An offscreen renderer cannot render() to a window, but the lost device is noticed first.
        let result = renderer.render(&DrawList::default(), Color([0.0, 0.0, 0.0, 1.0]));
        assert!(matches!(result, Err(RenderError::Surface(_))), "{result:?}");
        assert_eq!(renderer.stats().device_rebuilds, 1);
    }

    #[test]
    fn a_renderer_whose_surface_was_released_draws_nothing_and_keeps_what_it_holds() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((32, 32)) else {
            return;
        };
        // An offscreen renderer has no window surface to give up.
        renderer.release_surface();
        assert!(!renderer.has_surface());
        assert!(matches!(renderer.target, Target::Offscreen { .. }));
        // Put a window's parked state on it, as a released surface leaves it.
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: renderer.format,
            width: 32,
            height: 32,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        renderer.target = Target::Parked { config };
        let clear = Color([0.0, 0.0, 0.0, 1.0]);
        assert!(renderer.render(&DrawList::default(), clear).is_ok());
        renderer.resize(64, 48);
        renderer.set_vsync(false);
        let Target::Parked { config } = &renderer.target else {
            panic!("still parked");
        };
        assert_eq!(
            (config.width, config.height),
            (64, 48),
            "the size is kept for the new surface"
        );
        assert_eq!(config.present_mode, present_mode(false));
        assert_eq!(renderer.stats(), RenderStats::default());
    }

    #[test]
    fn a_healthy_renderer_never_rebuilds() {
        let _gpu = crate::gpu::gpu_test_guard();
        let Some(mut renderer) = offscreen_or_skip((32, 32)) else {
            return;
        };
        let list = one_red_square();
        for _ in 0..20 {
            renderer
                .render_to_image(&list, Color([0.0, 0.0, 0.0, 1.0]))
                .unwrap();
        }
        assert_eq!(renderer.stats(), RenderStats::default());
    }
}
