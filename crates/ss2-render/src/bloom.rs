//! The bloom chain (T04-043, T04-068, RFC 0013 amendments 6 and 18, `docs/re/environment.md` "Bloom").
//!
//! With any active bloom the world is drawn into an intermediate texture ([`BloomGpu::scene`]); each [`Bloom`] then
//! runs the original's chain on it in turn, adding onto it, so a later bloom sees an earlier one's result; finally the
//! intermediate is copied to the frame, under the 2D overlay. When the frame is itself a texture the chain can read (the
//! picture FXAA reads, the render-scale target), the world is drawn into it and the chain adds onto it
//! ([`BloomGpu::encode_onto`]): no intermediate and no copy (T04-156). All of it works in the values the frame stores (on an
//! sRGB target through a view without the sRGB decoding), as the original's 8-bit back buffer does. Per bloom:
//!
//! 1. `intensity = clamp(fade * strength * bias, 0, 2)`, where `bias` is the video option `efx_fBloomBias`
//!    ([`Renderer::set_bloom_bias`](crate::Renderer::set_bloom_bias)); nothing is done below an intensity of 0.01, a
//!    bias of 0.1 or on a frame smaller than 32x32.
//! 2. Quarter-size steps from the frame's own size, a side never going below 128, until both sides are 128
//!    ([`step_sizes`]): each step averages 4x4 texels.
//! 3. The contrast pass: each texel times `clamp(f0 + (x^8 - f0) * k, 0, 1)`, where `x` is its brightness
//!    (0.35 r + 0.5 g + 0.25 b), `f0 = 2x^2 - x^3` and `k = min(high_pass / sqrt(bias), 1)`.
//! 4. A horizontal, then a vertical blur: the centre and the taps at 1.5, 3.5 and 5.5 times `blur / 128` either side,
//!    weighted by the fixed three-anchor table at `ramp` ([`blur_weights`]) times the intensity, each capped at 1.
//!    `balance` below 1 narrows the horizontal spacing, above 1 the vertical one.
//! 5. Added onto the frame times `2 * min(colour.rgb * sqrt(bias), 1) * colour.a` (the original's grey mask, 0.5,
//!    times its factor 4); the frame's alpha is not touched.

use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

use ss2_render_api::scene_data::Bloom;

/// The engine's default of the video option scaling every bloom (`efx_fBloomBias`; the menu sets 0, 0.8, 1, 1.1 or
/// 1.2).
pub const DEFAULT_BLOOM_BIAS: f32 = 1.0;
/// Below this intensity a bloom is skipped.
pub const MIN_INTENSITY: f32 = 0.01;
/// Below this bias no bloom is drawn.
pub const MIN_BIAS: f32 = 0.1;
/// The side the steps end at; the blur's spacing is in its texels.
const SMALLEST: u32 = 128;
/// The blur weights (centre, 1.5, 3.5 and 5.5 texels) at `ramp` 0, 1 and 2 (`docs/re/environment.md`).
const WEIGHTS: [[f32; 4]; 3] = [
    [0.66, 0.10, 0.05, 0.02],
    [0.24, 0.21, 0.10, 0.07],
    [0.16, 0.15, 0.14, 0.13],
];
const STEP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The blur weights of the centre and the three tap pairs at `ramp` (clamped to 0..=2): a narrow blur at 0, a wide
/// one at 2. Each set sums to 1 with both sides counted.
pub fn blur_weights(ramp: f32) -> [f32; 4] {
    let r = if ramp.is_finite() {
        ramp.clamp(0.0, 2.0)
    } else {
        0.0
    };
    let i = (r.floor() as usize).min(1);
    let t = r - i as f32;
    std::array::from_fn(|j| WEIGHTS[i][j] + (WEIGHTS[i + 1][j] - WEIGHTS[i][j]) * t)
}

/// The step sizes from a `(w, h)` frame: each side divided by 4 (rounding down, never below 128) until both are 128;
/// a frame no larger than 128x128 is used at its own size.
pub fn step_sizes((w, h): (u32, u32)) -> Vec<(u32, u32)> {
    let (mut w, mut h) = (w.max(1), h.max(1));
    let mut out = Vec::new();
    while w > SMALLEST || h > SMALLEST {
        w = (w / 4).max(SMALLEST);
        h = (h / 4).max(SMALLEST);
        out.push((w, h));
    }
    if out.is_empty() {
        out.push((w, h));
    }
    out
}

/// One bloom's intensity with the bias `bias`, or `None` when it adds nothing.
pub fn intensity(b: &Bloom, bias: f32) -> Option<f32> {
    if bias.is_nan() || bias < MIN_BIAS {
        return None;
    }
    let i = (b.fade * b.strength * bias).clamp(0.0, 2.0);
    (i >= MIN_INTENSITY).then_some(i)
}

/// The high-pass amount `k` of the contrast pass.
pub fn high_pass(b: &Bloom, bias: f32) -> f32 {
    (b.high_pass / bias.max(MIN_BIAS).sqrt()).min(1.0)
}

/// What the add pass multiplies the blurred image by.
pub fn add_tint(b: &Bloom, bias: f32) -> [f32; 3] {
    let scale = bias.max(0.0).sqrt();
    std::array::from_fn(|j| {
        2.0 * (b.colour[j] * scale).clamp(0.0, 1.0) * b.colour[3].clamp(0.0, 1.0)
    })
}

struct Target {
    view: wgpu::TextureView,
    size: (u32, u32),
}

/// The bloom pipelines and their textures on one device.
pub(crate) struct BloomGpu {
    groups: Groups,
    down: wgpu::RenderPipeline,
    high: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    /// The world is drawn here when a bloom is active: the texture without sRGB decoding, its view in the frame's
    /// format (what the world pass and the final copy use) and its view without the decoding (what the chain uses).
    scene: Option<Scene>,
    /// One texture per quarter-size step, and two more at the last step's size for the contrast and blur passes.
    steps: Vec<Target>,
    spare: Option<(Target, Target)>,
    format: wgpu::TextureFormat,
    /// All five pipelines were made and no texture was refused (T04-153): otherwise [`BloomGpu::ready`] says no and the
    /// picture goes on without bloom.
    ok: bool,
}

struct Scene {
    framed: wgpu::TextureView,
    stored: wgpu::TextureView,
    size: (u32, u32),
}

/// What each pass of a frame binds, in the order they are drawn: kept from frame to frame (T03-104), as the textures stay
/// and the numbers change seldom.
struct Groups {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    kept: Vec<Group>,
    /// How many of them this frame has taken.
    taken: usize,
}

struct Group {
    view: wgpu::TextureView,
    params: [f32; 16],
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl BloomGpu {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("bloom"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "bloom.wgsl",
                include_str!("bloom.wgsl"),
            )),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let mut all_made = true;
        let mut make =
            |label: &str, entry: &str, format, blend: Option<wgpu::BlendState>, writes| {
                let (pipeline, made) = device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
                            write_mask: writes,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                });
                all_made &= made;
                pipeline
            };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let (down, high, blur, add, copy) = (
            make(
                "bloom down",
                "fs_down",
                STEP_FORMAT,
                None,
                wgpu::ColorWrites::ALL,
            ),
            make(
                "bloom contrast",
                "fs_high",
                STEP_FORMAT,
                None,
                wgpu::ColorWrites::ALL,
            ),
            make(
                "bloom blur",
                "fs_blur",
                STEP_FORMAT,
                None,
                wgpu::ColorWrites::ALL,
            ),
            make(
                "bloom add",
                "fs_add",
                format.remove_srgb_suffix(),
                Some(additive),
                wgpu::ColorWrites::COLOR,
            ),
            make(
                "bloom copy",
                "fs_copy",
                format,
                None,
                wgpu::ColorWrites::ALL,
            ),
        );
        BloomGpu {
            down,
            high,
            blur,
            add,
            copy,
            ok: all_made,
            groups: Groups {
                sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("bloom sampler"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                }),
                layout,
                kept: Vec::new(),
                taken: 0,
            },
            scene: None,
            steps: Vec::new(),
            spare: None,
            format,
        }
    }

    /// Give the textures back (T04-157): the next frame with a bloom makes them again.
    pub(crate) fn release(&mut self) {
        self.scene = None;
        self.steps.clear();
        self.spare = None;
    }

    /// Make (or remake, for a new `size`) the texture the world is drawn into and the chain's steps; `false` when
    /// the bloom cannot be had (the driver refused a pipeline or a texture: it is logged once, and the picture goes on
    /// without bloom). Call it before [`BloomGpu::scene`] and [`BloomGpu::encode`]. With `onto` (the world is drawn into a
    /// texture of the frame's own, [`BloomGpu::encode_onto`]) there is no intermediate texture, and one that was made is let go.
    pub(crate) fn ready(&mut self, device: &wgpu::Device, size: (u32, u32), onto: bool) -> bool {
        if !self.ok {
            return false;
        }
        if onto {
            self.scene = None;
        }
        self.ok = self.make_textures(device, size, !onto);
        if !self.ok {
            self.scene = None;
            self.steps.clear();
            self.spare = None;
        }
        self.ok
    }

    fn make_textures(&mut self, device: &wgpu::Device, size: (u32, u32), with_scene: bool) -> bool {
        if with_scene && self.scene.as_ref().is_none_or(|t| t.size != size) {
            let stored = self.format.remove_srgb_suffix();
            let Some(texture) = crate::guarded::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("bloom scene"),
                    size: extent(size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: stored,
                    // COPY_SRC: the refraction reads a copy of the picture (T04-078).
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[self.format],
                },
            ) else {
                return false;
            };
            let view = |format| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                })
            };
            self.scene = Some(Scene {
                framed: view(self.format),
                stored: view(stored),
                size,
            });
        }
        let sizes = step_sizes(size);
        if self.steps.iter().map(|t| t.size).ne(sizes.iter().copied()) {
            let last = *sizes.last().expect("at least one");
            let made: Option<Vec<Target>> = sizes.iter().map(|s| step_target(device, *s)).collect();
            let spare = step_target(device, last).zip(step_target(device, last));
            let (Some(steps), Some(spare)) = (made, spare) else {
                return false;
            };
            self.steps = steps;
            self.spare = Some(spare);
        }
        true
    }

    /// The texture the world is drawn into this frame, made by [`BloomGpu::ready`].
    pub(crate) fn scene(&self) -> &wgpu::TextureView {
        &self.scene.as_ref().expect("made by ready").framed
    }

    pub(crate) fn encode(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::TextureView,
        size: (u32, u32),
        blooms: &[Bloom],
        bias: f32,
    ) {
        let scene = self.scene.as_ref().expect("made by ready").stored.clone();
        self.encode_chain((device, queue), encoder, &scene, size, blooms, bias);
        let scene = &self.scene.as_ref().expect("made by ready").framed;
        let group = self.groups.next(device, queue, scene, Params::new(size));
        draw(encoder, frame, &self.copy, &group, Some(wgpu::Color::BLACK));
    }

    /// The blooms on a picture the world was drawn into (made by [`BloomGpu::ready`] with `onto`): `picture`, a texture
    /// of the frame's size in the format the frame stores, which the chain reads and adds onto. What
    /// [`BloomGpu::encode`] does without its copy, so the picture is the same.
    pub(crate) fn encode_onto(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::TextureView,
        size: (u32, u32),
        blooms: &[Bloom],
        bias: f32,
    ) {
        self.encode_chain((device, queue), encoder, picture, size, blooms, bias);
    }

    fn encode_chain(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        size: (u32, u32),
        blooms: &[Bloom],
        bias: f32,
    ) {
        self.groups.taken = 0;
        let big_enough = size.0 >= 32 && size.1 >= 32;
        for bloom in blooms.iter().filter(|_| big_enough) {
            let Some(intensity) = intensity(bloom, bias) else {
                continue;
            };
            self.encode_one(
                (device, queue),
                encoder,
                scene,
                bloom,
                intensity,
                bias,
                size,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_one(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        bloom: &Bloom,
        intensity: f32,
        bias: f32,
        size: (u32, u32),
    ) {
        let mut source = (scene, size);
        for step in &self.steps {
            let params = Params::new(source.1);
            let group = self.groups.next(device, queue, source.0, params);
            draw(
                encoder,
                &step.view,
                &self.down,
                &group,
                Some(wgpu::Color::BLACK),
            );
            source = (&step.view, step.size);
        }
        let (a, b) = self.spare.as_ref().expect("made by encode");
        let mut params = Params::new(source.1);
        params.k = high_pass(bloom, bias);
        let group = self.groups.next(device, queue, source.0, params);
        draw(
            encoder,
            &a.view,
            &self.high,
            &group,
            Some(wgpu::Color::BLACK),
        );
        // The spacing is in texels of the original's last canvas, always 128 wide.
        let unit = bloom.blur / SMALLEST as f32;
        let balance = bloom.balance.max(0.1);
        let weights = blur_weights(bloom.ramp).map(|w| w * intensity);
        for (from, to, spacing) in [
            (a, b, [unit * balance.min(1.0), 0.0]),
            (b, a, [0.0, unit / balance.max(1.0)]),
        ] {
            let mut params = Params::new(from.size);
            params.spacing = spacing;
            params.weights = weights;
            let group = self.groups.next(device, queue, &from.view, params);
            draw(
                encoder,
                &to.view,
                &self.blur,
                &group,
                Some(wgpu::Color::BLACK),
            );
        }
        let mut params = Params::new(a.size);
        params.tint = add_tint(bloom, bias);
        let group = self.groups.next(device, queue, &a.view, params);
        draw(encoder, scene, &self.add, &group, None);
    }
}

impl Groups {
    /// What the frame's next pass binds: `view` and `params`.
    fn next(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        params: Params,
    ) -> wgpu::BindGroup {
        let params = params.floats();
        let place = self.taken;
        self.taken += 1;
        if let Some(kept) = self.kept.get_mut(place)
            && kept.view == *view
        {
            if kept.params != params {
                queue.write_buffer(&kept.buffer, 0, bytemuck::cast_slice(&params));
                kept.params = params;
            }
            return kept.group.clone();
        }
        let buffer = device.noted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bloom params"),
            contents: bytemuck::cast_slice(&params),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bloom pass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        // The passes of a frame that has other blooms are others from here on.
        self.kept.truncate(place);
        self.kept.push(Group {
            view: view.clone(),
            params,
            buffer,
            group: group.clone(),
        });
        group
    }
}

/// One pass's uniform (`bloom.wgsl`'s `Params`).
struct Params {
    texel: [f32; 2],
    spacing: [f32; 2],
    weights: [f32; 4],
    k: f32,
    tint: [f32; 3],
}

impl Params {
    /// Nothing but the texel size of a `source` texture.
    fn new(source: (u32, u32)) -> Self {
        Params {
            texel: [1.0 / source.0.max(1) as f32, 1.0 / source.1.max(1) as f32],
            spacing: [0.0; 2],
            weights: [0.0; 4],
            k: 0.0,
            tint: [0.0; 3],
        }
    }

    fn floats(&self) -> [f32; 16] {
        let [tx, ty] = self.texel;
        let [sx, sy] = self.spacing;
        let [w0, w1, w2, w3] = self.weights;
        let [r, g, b] = self.tint;
        [
            tx, ty, sx, sy, w0, w1, w2, w3, self.k, 0.0, 0.0, 0.0, r, g, b, 1.0,
        ]
    }
}

fn extent((w, h): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: w.max(1),
        height: h.max(1),
        depth_or_array_layers: 1,
    }
}

fn step_target(device: &wgpu::Device, size: (u32, u32)) -> Option<Target> {
    let texture = crate::guarded::texture(
        device,
        &wgpu::TextureDescriptor {
            label: Some("bloom step"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: STEP_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
    )?;
    Some(Target {
        view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        size,
    })
}

/// One full-screen pass into `view`; `clear` clears it first, `None` keeps what it holds.
fn draw(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    clear: Option<wgpu::Color>,
) {
    let stamp = crate::gpu_timer::stamp("bloom");
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("bloom pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_quarter_the_frame_down_to_128() {
        // 1920x1080 -> 480x270 -> 128x128 (67 is below 128).
        assert_eq!(step_sizes((1920, 1080)), [(480, 270), (128, 128)]);
        assert_eq!(
            step_sizes((3840, 2160)),
            [(960, 540), (240, 135), (128, 128)]
        );
        assert_eq!(step_sizes((640, 360)), [(160, 128), (128, 128)]);
        // A small frame is used at its own size.
        assert_eq!(step_sizes((64, 64)), [(64, 64)]);
        assert_eq!(step_sizes((0, 0)), [(1, 1)]);
    }

    #[test]
    fn the_blur_weights_run_from_narrow_to_wide_and_sum_to_one() {
        assert_eq!(blur_weights(0.0), WEIGHTS[0]);
        assert_eq!(blur_weights(2.0), WEIGHTS[2]);
        assert_eq!(blur_weights(5.0), WEIGHTS[2]);
        assert_eq!(blur_weights(f32::NAN), WEIGHTS[0]);
        for ramp in [0.0, 0.5, 0.846, 1.0, 1.5, 2.0] {
            let [c, a, b, d] = blur_weights(ramp);
            assert!((c + 2.0 * (a + b + d) - 1.0).abs() < 1e-5, "{ramp}");
        }
        assert!(blur_weights(0.0)[0] > blur_weights(2.0)[0]);
    }

    #[test]
    fn the_intensity_is_fade_times_strength_times_the_bias_clamped_and_skipped_when_tiny() {
        let b = Bloom {
            colour: [0.2; 4],
            fade: 0.5,
            strength: 1.2,
            blur: 1.0,
            balance: 1.0,
            high_pass: 0.5,
            ramp: 1.0,
        };
        assert_eq!(intensity(&b, 1.0), Some(0.6));
        assert!((intensity(&b, 1.2).unwrap() - 0.72).abs() < 1e-6);
        assert_eq!(
            intensity(
                &Bloom {
                    strength: 10.0,
                    ..b
                },
                1.0
            ),
            Some(2.0)
        );
        assert_eq!(intensity(&Bloom { fade: 0.0, ..b }, 1.0), None);
        assert_eq!(intensity(&b, 0.05), None, "the option is off");
    }

    /// `1_1_jungle`'s bloom with the menu's highest setting (1.2).
    #[test]
    fn the_jungle_bloom_adds_a_fifth_of_its_blurred_light() {
        let b = Bloom {
            colour: [27.0 / 255.0, 24.0 / 255.0, 18.0 / 255.0, 1.0],
            fade: 1.0,
            strength: 0.898,
            blur: 1.0,
            balance: 1.0,
            high_pass: 0.5,
            ramp: 0.846,
        };
        let k = high_pass(&b, 1.2);
        assert!((k - 0.5 / 1.2f32.sqrt()).abs() < 1e-6);
        let tint = add_tint(&b, 1.2);
        assert!((tint[0] - 2.0 * 27.0 / 255.0 * 1.2f32.sqrt()).abs() < 1e-6);
        assert!(tint[0] > tint[1] && tint[1] > tint[2]);
    }
}
