//! The display gamma ramp (T04-107, RFC 0013 amendment 37).
//!
//! The original's only final-image step besides bloom: after the picture is drawn, its 256-entry ramp (one table per
//! colour) is handed to the display. [`GammaRamp`] holds the video options that make the table, as the original
//! clamps them, and [`GammaRamp::map`] is the table's entry for one value. For a stored value `c` in 0..=1:
//!
//! 1. `x = c^(1/gamma)` (not computed at gamma 1);
//! 2. `v = (x - 0.5) * contrast + 0.5 + brightness`;
//! 3. `v` is rounded to one of `levels` steps (`round(v * levels * 65535 / 65536)`, read back as that count times
//!    `65536 / (levels * 65535)`);
//! 4. the step is multiplied by the colour's bias, and the result held to 0..=1.
//!
//! The shipped values (gamma 1, brightness 0, contrast 1, biases 1, 256 levels) make it the identity to within one
//! step, so the renderer draws no pass at all for them ([`GammaRamp::is_identity`]): the picture is then exactly what
//! it was before the ramp existed. Otherwise the whole picture (the world, the bloom and the interface) is drawn into
//! an intermediate texture and written through the ramp by a full-screen pass, in the values the frame stores.

use crate::guarded::GuardedDevice;
use crate::made::NotedDevice;

/// The gamma, contrast and brightness bounds the original clamps its options to, and those of the biases and the
/// levels.
const GAMMA_RANGE: (f32, f32) = (0.1, 10.0);
const BRIGHTNESS_RANGE: (f32, f32) = (-0.9, 0.9);
const CONTRAST_RANGE: (f32, f32) = (0.1, 10.0);
const BIAS_RANGE: (f32, f32) = (0.0, 10.0);
const LEVELS_RANGE: (u32, u32) = (2, 256);

/// The video options that make the display ramp (`gfx_fGamma`, `gfx_fBrightness`, `gfx_fContrast`, the three colour
/// biases `gfx_fRedBias`, `gfx_fGreenBias`, `gfx_fBlueBias` and the step count `gfx_iLevels`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GammaRamp {
    /// The exponent's inverse: above 1 brightens the middle tones. Clamped to 0.1..=10 (the video options' slider
    /// offers 0.5 to 1.5).
    pub gamma: f32,
    /// Added to every value after the contrast, -0.9..=0.9 (the slider offers -0.5 to 0.5).
    pub brightness: f32,
    /// Scales the distance from the middle, 0.1..=10 (the slider offers 0 to 2, held to 0.1 above).
    pub contrast: f32,
    /// Multiplies the red, green and blue step, each 0..=10.
    pub bias: [f32; 3],
    /// How many steps the ramp has, 2..=256.
    pub levels: u32,
}

impl Default for GammaRamp {
    /// The values the install's options file ships: the identity.
    fn default() -> Self {
        Self {
            gamma: 1.0,
            brightness: 0.0,
            contrast: 1.0,
            bias: [1.0; 3],
            levels: 256,
        }
    }
}

fn held(value: f32, (low, high): (f32, f32), otherwise: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        otherwise
    }
}

impl GammaRamp {
    /// The ramp with every value held to the range the original clamps it to (a value that is not a number becomes
    /// the shipped one).
    #[must_use]
    pub fn clamped(self) -> Self {
        let shipped = Self::default();
        Self {
            gamma: held(self.gamma, GAMMA_RANGE, shipped.gamma),
            brightness: held(self.brightness, BRIGHTNESS_RANGE, shipped.brightness),
            contrast: held(self.contrast, CONTRAST_RANGE, shipped.contrast),
            bias: self.bias.map(|b| held(b, BIAS_RANGE, shipped.bias[0])),
            levels: self.levels.clamp(LEVELS_RANGE.0, LEVELS_RANGE.1),
        }
    }

    /// Whether the (clamped) ramp is the shipped one, so that no pass is needed.
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// The ramp's entry for the stored value `c` of the colour `channel` (0 red, 1 green, 2 blue), 0..=1. The
    /// ramp is expected to be [`clamped`](Self::clamped).
    pub fn map(&self, channel: usize, c: f32) -> f32 {
        let mut x = c.clamp(0.0, 1.0);
        if self.gamma != 1.0 {
            x = x.powf(1.0 / self.gamma);
        }
        let v = (x - 0.5) * self.contrast + 0.5 + self.brightness;
        let levels = self.levels as f32;
        let step = (v * (levels * 65535.0 / 65536.0)).round_ties_even();
        (step * (65536.0 / (levels * 65535.0)) * self.bias[channel.min(2)]).clamp(0.0, 1.0)
    }

    /// The pass's uniform (`gamma.wgsl`'s `Params`); `srgb_out` when the frame is written through an sRGB view.
    fn floats(&self, srgb_out: bool) -> [f32; 8] {
        [
            1.0 / self.gamma,
            self.brightness,
            self.contrast,
            self.levels as f32,
            self.bias[0],
            self.bias[1],
            self.bias[2],
            if srgb_out { 1.0 } else { 0.0 },
        ]
    }
}

/// The pass's uniform: the ramp's eight numbers and the three rows of the colour correction.
const UNIFORM_FLOATS: usize = 20;

struct Scene {
    framed: wgpu::TextureView,
    stored: wgpu::TextureView,
    size: (u32, u32),
}

/// The ramp pipeline and the intermediate texture the picture is drawn into while a ramp is in force.
pub(crate) struct GammaGpu {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    format: wgpu::TextureFormat,
    scene: Option<Scene>,
    /// The pipeline and the scene texture were made (T04-153): when the driver refused one, the picture goes out
    /// without the ramp.
    ok: bool,
}

impl GammaGpu {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.noted_shader(wgpu::ShaderModuleDescriptor {
            label: Some("gamma ramp"),
            source: wgpu::ShaderSource::Wgsl(crate::shader_source::get(
                "gamma.wgsl",
                include_str!("gamma.wgsl"),
            )),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gamma ramp layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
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
            label: Some("gamma ramp pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let (pipeline, ok) = device.pipeline_or_null(&wgpu::RenderPipelineDescriptor {
            label: Some("gamma ramp"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_ramp"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.noted_buffer(&wgpu::BufferDescriptor {
            label: Some("gamma ramp params"),
            size: 4 * UNIFORM_FLOATS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            uniform,
            format,
            scene: None,
            ok,
        }
    }

    /// The texture the picture is drawn into this frame, made or remade for `size`: the view in the frame's format
    /// (what the drawing passes use).
    /// `fallback` (the frame) instead when the ramp cannot be had: [`GammaGpu::encode`] then draws nothing.
    pub(crate) fn scene(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        fallback: &wgpu::TextureView,
    ) -> wgpu::TextureView {
        if !self.ok {
            return fallback.clone();
        }
        let size = (size.0.max(1), size.1.max(1));
        if self.scene.as_ref().is_none_or(|s| s.size != size) {
            let stored = self.format.remove_srgb_suffix();
            let Some(texture) = crate::guarded::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("gamma scene"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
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
                self.ok = false;
                self.scene = None;
                return fallback.clone();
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
        self.scene.as_ref().expect("made above").framed.clone()
    }

    /// Write the picture drawn into [`GammaGpu::scene`] to `frame` through `ramp`.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::TextureView,
        ramp: &GammaRamp,
        correction: Option<&[[f32; 3]; 3]>,
    ) {
        let Some(scene) = self.scene.as_ref().filter(|_| self.ok) else {
            return;
        };
        let mut floats = [0.0; UNIFORM_FLOATS];
        floats[..8].copy_from_slice(&ramp.floats(self.format.is_srgb()));
        if let Some(rows) = correction {
            for (to, row) in floats[8..].as_chunks_mut::<4>().0.iter_mut().zip(rows) {
                to[..3].copy_from_slice(row);
            }
            floats[11] = 1.0;
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&floats));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gamma ramp pass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene.stored),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        let stamp = crate::gpu_timer::stamp("gamma");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gamma ramp"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(crate::gpu_timer::PassStamp::writes),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_values_are_the_identity() {
        let ramp = GammaRamp::default();
        assert!(ramp.is_identity());
        assert!(ramp.clamped().is_identity());
        // One step of the 256-entry table at most from the value itself.
        for i in 0..=255u32 {
            let c = i as f32 / 255.0;
            for channel in 0..3 {
                assert!((ramp.map(channel, c) - c).abs() < 1.0 / 255.0, "{i}");
            }
        }
    }

    #[test]
    fn the_values_are_held_to_the_originals_ranges() {
        let wild = GammaRamp {
            gamma: 99.0,
            brightness: -5.0,
            contrast: 0.0,
            bias: [-1.0, 20.0, f32::NAN],
            levels: 1,
        }
        .clamped();
        assert_eq!(wild.gamma, 10.0);
        assert_eq!(wild.brightness, -0.9);
        assert_eq!(wild.contrast, 0.1);
        assert_eq!(wild.bias, [0.0, 10.0, 1.0]);
        assert_eq!(wild.levels, 2);
        assert_eq!(
            GammaRamp {
                levels: 900,
                ..GammaRamp::default()
            }
            .clamped()
            .levels,
            256
        );
    }

    #[test]
    fn a_higher_gamma_brightens_the_middle_and_leaves_the_ends() {
        let ramp = GammaRamp {
            gamma: 1.5,
            ..GammaRamp::default()
        };
        assert!(ramp.map(0, 0.5) > 0.5 + 0.05, "{}", ramp.map(0, 0.5));
        assert!(ramp.map(0, 0.0) < 0.01);
        assert!(ramp.map(0, 1.0) > 0.99);
        let darker = GammaRamp {
            gamma: 0.5,
            ..GammaRamp::default()
        };
        assert!(darker.map(0, 0.5) < 0.5 - 0.1);
    }

    #[test]
    fn brightness_and_contrast_move_and_stretch_the_ramp() {
        let brighter = GammaRamp {
            brightness: 0.2,
            ..GammaRamp::default()
        };
        assert!((brighter.map(1, 0.5) - 0.7).abs() < 0.01);
        assert!(brighter.map(1, 0.9) > 0.99, "held to 1");
        let flat = GammaRamp {
            contrast: 0.1,
            ..GammaRamp::default()
        };
        assert!((flat.map(1, 0.0) - 0.45).abs() < 0.01);
        assert!((flat.map(1, 1.0) - 0.55).abs() < 0.01);
    }

    #[test]
    fn a_bias_scales_one_colour_and_few_levels_posterise() {
        let red_off = GammaRamp {
            bias: [0.0, 1.0, 1.0],
            ..GammaRamp::default()
        };
        assert_eq!(red_off.map(0, 0.8), 0.0);
        assert!((red_off.map(1, 0.8) - 0.8).abs() < 0.01);
        let four = GammaRamp {
            levels: 4,
            ..GammaRamp::default()
        };
        // Four steps: 0, 1/4, 2/4, 3/4 and the top one at 1.
        assert_eq!(four.map(0, 0.3), four.map(0, 0.2));
        assert_ne!(four.map(0, 0.3), four.map(0, 0.6));
    }
}
