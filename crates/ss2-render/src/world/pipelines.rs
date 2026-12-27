//! The pipelines of the world shader (`world.wgsl`), and among them the ones made for the plain opaque materials
//! (T04-155).
//!
//! One pipeline can draw every opaque material: its shader asks the material's numbers what to do. It has to be able to
//! leave a pixel out in four ways (the back of a one-sided face, a texel below the cutoff, a see-through surface's
//! screen-door, a placement fading out), and a graphics card that may only know after shading whether a pixel writes its
//! depth shades far more pixels that something nearer already hides. On built-in graphics that and the unused sums were
//! up to a third of the world pass.
//!
//! So the materials a level is nearly made of, a shade look without blend layers or screen-door ([`Plain::of`]), have
//! pipelines of their own that know what to leave out: the hidden side is culled by the pipeline, a cut-out one tests its
//! cutoff alone and a solid one leaves nothing out. They are built behind the loading screen
//! ([`crate::Renderer::prepare_pipelines`]); a draw whose pipeline is not built, whose placements are turned round in some
//! instances only or are fading out takes the general one, and the picture is the same either way.
//!
//! A surface that has two sides and lies over what is behind it by alpha is drawn twice, one side at a time
//! ([`OneSidePipelines`], T04-167).

use std::sync::OnceLock;

use ss2_core::math::Mat4;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::MeshVertex;
use ss2_render_api::skinning::SkinnedVertex;

use super::{
    DEPTH_FORMAT, INSTANCE_FLOATS, ShadeLook, WIDE_UV_STRIDE, WorldGpu, coverage_write_mask,
    multisample,
};
use crate::drawing::Drawing;
use crate::guarded::GuardedDevice;

/// What a plain material's pipeline knows of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plain {
    /// Its texels below the cutoff are not drawn.
    cut_out: bool,
    /// Only the front of its faces is drawn.
    one_sided: bool,
}

impl Plain {
    /// Whether its texels below the cutoff are not drawn.
    pub(super) fn is_cut_out(self) -> bool {
        self.cut_out
    }

    /// What a draw's own look says, `None` when it takes the general pipeline: one that is not a shade look, blends, lays
    /// its textures over each other or is a screen-door (a cutoff below 0).
    pub(super) fn of(shade: Option<&ShadeLook>, cutoff: f32) -> Option<Self> {
        let shade = shade?;
        let plain = shade.blend == ParticleBlend::Opaque && shade.layers.is_none() && cutoff >= 0.0;
        plain.then_some(Self {
            cut_out: cutoff > 0.0,
            one_sided: shade.one_sided,
        })
    }
}

/// Which side of its triangles a placement shows as the front: a mirrored one turns them round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The counter-clockwise one, as the mesh has it.
    AsMade,
    /// The clockwise one.
    Mirrored,
}

impl Side {
    /// The side of a placement; `None` for one so flat that the shader's own sum may say otherwise.
    pub(super) fn of(placement: &Mat4) -> Option<Self> {
        let [x, y, z] =
            [placement.x_axis, placement.y_axis, placement.z_axis].map(|c| c.truncate());
        let turned = x.dot(y.cross(z));
        let flat = x.length() * y.length() * z.length() * 1.0e-4;
        if turned > flat {
            Some(Self::AsMade)
        } else if turned < -flat {
            Some(Self::Mirrored)
        } else {
            None
        }
    }

    /// The side all of `placements` have, if it is the same one.
    pub(super) fn of_all(placements: &[Mat4]) -> Option<Self> {
        let mut sides = placements.iter().map(Self::of);
        let first = sides.next()??;
        sides.all(|s| s == Some(first)).then_some(first)
    }
}

/// The pipelines that draw one side alone of the surfaces of one shader that blend with alpha (T04-167). The original
/// draws such a surface twice when it has two sides, first the side turned away from the eye and then the one turned to
/// it (every material but the refracting one), so the near side of an ice block lies over its far one whatever the order
/// of its triangles. A surface that writes its depth needs no order, and a blend that adds or multiplies has none.
#[derive(Default)]
pub(super) struct OneSidePipelines {
    /// The static ones, then the skinned ones: the one that leaves out the counter-clockwise side, then the one that
    /// leaves out the clockwise side.
    built: [OnceLock<[wgpu::RenderPipeline; 2]>; 2],
}

impl OneSidePipelines {
    /// What the two sides of a placement whose front is `side` are drawn with, the far side first; `None` when they are
    /// not built or the front differs in the placements: the surface is then drawn once, with both.
    pub(super) fn far_side_first(
        &self,
        side: Option<Side>,
        skinned: bool,
    ) -> Option<[&wgpu::RenderPipeline; 2]> {
        let [clockwise, counter_clockwise] = self.built[usize::from(skinned)].get()?;
        Some(match side? {
            Side::AsMade => [clockwise, counter_clockwise],
            Side::Mirrored => [counter_clockwise, clockwise],
        })
    }

    /// Build the static or the skinned ones with `make` (skinned or not, the side to leave out); `false` when all are
    /// there.
    pub(super) fn build_next(
        &self,
        make: impl Fn(bool, wgpu::Face) -> wgpu::RenderPipeline,
    ) -> bool {
        let Some(next) = self.built.iter().position(|b| b.get().is_none()) else {
            return false;
        };
        self.built[next].get_or_init(|| {
            [wgpu::Face::Front, wgpu::Face::Back].map(|left_out| make(next == 1, left_out))
        });
        true
    }
}

/// Draw with `both`, or when the two sides have pipelines of their own ([`OneSidePipelines::far_side_first`]) once with
/// each.
pub(super) fn draw_sides(
    pass: &mut Drawing<'_>,
    both: &wgpu::RenderPipeline,
    sides: Option<[&wgpu::RenderPipeline; 2]>,
    draw: impl Fn(&mut Drawing<'_>),
) {
    match sides {
        Some(sides) => {
            for side in sides {
                pass.set_pipeline(side);
                draw(pass);
            }
        }
        None => {
            pass.set_pipeline(both);
            draw(pass);
        }
    }
}

/// One use of the world shader.
#[derive(Clone, Copy)]
pub(super) enum Program {
    /// Any opaque material.
    Opaque { skinned: bool },
    /// A plain opaque one ([`Plain`]) whose faces are culled by `cull`.
    Plain {
        skinned: bool,
        cut_out: bool,
        cull: Option<wgpu::Face>,
    },
    /// A surface laid over what is behind it, without the side `cull` names.
    Blended {
        skinned: bool,
        blend: wgpu::BlendState,
        cull: Option<wgpu::Face>,
    },
    /// The sky, where the world left the depth buffer empty (`WorldGpu::encode_sky`).
    Sky,
}

/// What the world shader's pipelines are made of, and the plain materials' ones once they are.
pub(super) struct WorldPipelines {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    skinned_layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    samples: u32,
    /// By [`slot`].
    plain: [OnceLock<wgpu::RenderPipeline>; PLAIN],
    /// Of the surfaces blended with alpha.
    pub(super) one_side: OneSidePipelines,
}

/// How many plain pipelines there are: static or skinned, solid or cut out, and three ways to cull.
const PLAIN: usize = 12;

const CULLS: [Option<wgpu::Face>; 3] = [None, Some(wgpu::Face::Back), Some(wgpu::Face::Front)];

/// The place of a plain pipeline; `cull` is one of [`CULLS`].
fn slot(skinned: bool, cut_out: bool, cull: usize) -> usize {
    usize::from(skinned) * 6 + usize::from(cut_out) * 3 + cull
}

impl WorldPipelines {
    pub(super) fn new(
        shader: wgpu::ShaderModule,
        layout: wgpu::PipelineLayout,
        skinned_layout: wgpu::PipelineLayout,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        Self {
            shader,
            layout,
            skinned_layout,
            format,
            samples,
            plain: Default::default(),
            one_side: OneSidePipelines::default(),
        }
    }

    /// The pipeline of a plain material on placements whose front is `side`; `None` when the general one has to do.
    pub(super) fn plain(
        &self,
        of: Plain,
        side: Option<Side>,
        skinned: bool,
    ) -> Option<&wgpu::RenderPipeline> {
        let cull = match (of.one_sided, side) {
            (false, _) => 0,
            (true, Some(Side::AsMade)) => 1,
            (true, Some(Side::Mirrored)) => 2,
            (true, None) => return None,
        };
        self.plain[slot(skinned, of.cut_out, cull)].get()
    }

    /// Build one more of the plain pipelines or two that draw one side; `false` when all are there.
    pub(super) fn build_next(&self, device: &wgpu::Device) -> bool {
        for skinned in [false, true] {
            for cut_out in [false, true] {
                for (i, cull) in CULLS.into_iter().enumerate() {
                    let slot = &self.plain[slot(skinned, cut_out, i)];
                    if slot.get().is_none() {
                        slot.get_or_init(|| {
                            let program = Program::Plain {
                                skinned,
                                cut_out,
                                cull,
                            };
                            self.make(device, "world plain", program)
                        });
                        return true;
                    }
                }
            }
        }
        let Some(blend) = super::blend_state(ParticleBlend::Alpha) else {
            return false;
        };
        self.one_side.build_next(|skinned, left_out| {
            let program = Program::Blended {
                skinned,
                blend,
                cull: Some(left_out),
            };
            self.make(device, "world blended, one side", program)
        })
    }

    /// The pipeline for one use of the shader.
    pub(super) fn make(
        &self,
        device: &wgpu::Device,
        label: &str,
        program: Program,
    ) -> wgpu::RenderPipeline {
        use wgpu::CompareFunction::{Greater, GreaterEqual};
        let samples = self.samples;
        let (skinned, blend) = match program {
            Program::Opaque { skinned } | Program::Plain { skinned, .. } => (skinned, None),
            Program::Blended { skinned, blend, .. } => (skinned, Some(blend)),
            Program::Sky => (false, None),
        };
        // Whether a cut-out's edge is written as coverage, which only a multisampled target has.
        let coverage = matches!(
            program,
            Program::Opaque { .. } | Program::Plain { cut_out: true, .. }
        );
        let mut constants: Vec<(&str, f64)> = Vec::new();
        if coverage && samples > 1 {
            constants.push(("A2C", 1.0));
        }
        let mut cull_mode = None;
        if let Program::Plain { cut_out, cull, .. } = program {
            constants.push(("PLAIN", 1.0));
            constants.push(("CUT_OUT", if cut_out { 1.0 } else { 0.0 }));
            cull_mode = cull;
        }
        if let Program::Blended { cull, .. } = program {
            cull_mode = cull;
        }
        // Blended surfaces are depth-tested against the opaque ones but do not hide what is drawn after them.
        let (depth_write, compare, entry_point) = match program {
            Program::Opaque { .. } | Program::Plain { .. } => (true, Greater, "vs_main"),
            Program::Blended { .. } => (false, Greater, "vs_main"),
            Program::Sky => (false, GreaterEqual, "vs_sky"),
        };
        let write_mask = match program {
            // A blended surface leaves the frame's alpha alone, as the particles do: what it wrote there darkened it in
            // the render-scale upscale and made a capture see-through.
            Program::Blended { .. } => wgpu::ColorWrites::COLOR,
            Program::Opaque { .. } | Program::Plain { .. } => coverage_write_mask(samples),
            Program::Sky => wgpu::ColorWrites::ALL,
        };
        let instance_attributes = wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4];
        let instance_buffer = wgpu::VertexBufferLayout {
            array_stride: 64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attributes,
        };
        // A static instance also carries its level-light coefficients (RFC 0013 amendment 19).
        let static_instance_attributes = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
            12 => Float32x4, 13 => Float32x4, 14 => Float32x4
        ];
        let static_attributes =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let lightmap_attributes = wgpu::vertex_attr_array![7 => Float32x2];
        // A mesh's second coordinates (RFC 0013 amendment 29), or its lightmap UVs again for a mesh without them.
        let second_uv_attributes = wgpu::vertex_attr_array![15 => Float32x4];
        let static_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &static_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: (INSTANCE_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &static_instance_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &lightmap_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: WIDE_UV_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &second_uv_attributes,
            }),
        ];
        let skinned_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 8 => Uint16x4, 9 => Float32x4
        ];
        let skinned_lightmap_attributes = wgpu::vertex_attr_array![10 => Float32x2];
        let skinned_second_uv_attributes = wgpu::vertex_attr_array![11 => Float32x4];
        let skinned_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SkinnedVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skinned_attributes,
            }),
            Some(instance_buffer),
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skinned_lightmap_attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: WIDE_UV_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &skinned_second_uv_attributes,
            }),
        ];
        device.create_render_pipeline_guarded(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(if skinned {
                &self.skinned_layout
            } else {
                &self.layout
            }),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some(if skinned { "vs_skinned" } else { entry_point }),
                compilation_options: Default::default(),
                buffers: if skinned {
                    &skinned_buffers
                } else {
                    &static_buffers
                },
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend,
                    write_mask,
                })],
            }),
            // Only a plain material's pipeline and those that draw one side cull faces: elsewhere the shader leaves out
            // the back of a one-sided material's faces, which a mirrored placement in the same draw turns round (T04-141).
            primitive: wgpu::PrimitiveState {
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(compare),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: multisample(samples, coverage),
            multiview_mask: None,
            cache: None,
        })
    }
}

impl WorldGpu {
    /// How many static batches and skinned draws are drawn with a plain material's own pipeline, for the tests.
    #[cfg(test)]
    pub(crate) fn drawn_as_plain(&self) -> usize {
        let batches = self.batches.iter().filter(|b| {
            b.look.blend.is_none() && self.pipeline_of(b, &b.instances) != &self.pipeline
        });
        let skinned = self
            .skinned
            .iter()
            .filter(|d| d.blend.is_none() && self.skinned_pipeline_of(d) != &self.skinned_pipeline);
        batches.count() + skinned.count()
    }
}

#[cfg(test)]
mod tests {
    use ss2_core::math::{Quat, Vec3};
    use ss2_render_api::scene_data::ShadeMaterial;

    use super::*;

    fn look(blend: ParticleBlend, one_sided: bool) -> ShadeLook {
        ShadeLook {
            colour: [0.5, 0.5, 0.5, 1.0],
            full_bright: false,
            one_sided,
            blend,
            base_uv: ShadeMaterial::IDENTITY_UV,
            shades: [None; 3],
            add: None,
            second_uv: [false; 4],
            third_uv: [false; 4],
            layers: None,
            animation: None,
        }
    }

    #[test]
    fn a_plain_material_is_an_opaque_shade_look_without_a_screen_door() {
        let opaque = look(ParticleBlend::Opaque, true);
        let plain = |cut_out| {
            Some(Plain {
                cut_out,
                one_sided: true,
            })
        };
        assert_eq!(Plain::of(Some(&opaque), 0.0), plain(false));
        assert_eq!(Plain::of(Some(&opaque), 0.5), plain(true));
        assert_eq!(Plain::of(Some(&opaque), -1.0), None, "a screen-door");
        assert_eq!(Plain::of(None, 0.5), None, "no shade look");
        let blended = look(ParticleBlend::Alpha, true);
        assert_eq!(Plain::of(Some(&blended), 0.0), None, "blended");
    }

    #[test]
    fn a_placements_side_is_its_determinants_sign() {
        let turned = Mat4::from_scale_rotation_translation(
            Vec3::new(0.01, 2.0, 0.5),
            Quat::from_rotation_y(2.0),
            Vec3::new(500.0, -3.0, 9.0),
        );
        let mirrored = turned * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let flat = turned * Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        assert_eq!(Side::of(&turned), Some(Side::AsMade));
        assert_eq!(Side::of(&mirrored), Some(Side::Mirrored));
        assert_eq!(Side::of(&flat), None);
        assert_eq!(Side::of(&Mat4::from_scale(Vec3::splat(f32::NAN))), None);
        assert_eq!(Side::of_all(&[mirrored, mirrored]), Some(Side::Mirrored));
        assert_eq!(Side::of_all(&[turned, mirrored]), None);
        assert_eq!(Side::of_all(&[turned, flat]), None);
        assert_eq!(Side::of_all(&[]), None);
    }
}
