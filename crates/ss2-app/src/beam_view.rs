//! The beam gun's beam on screen (roadmap T09-156): `BeamLooping.mdl` (`bwp_pmcModel`), a tube of two blended,
//! scrolling surfaces (an orange and a blue one) round one bone that its looping `Fire` animation turns about the
//! beam's length.
//!
//! **The original's rule** (`CBeamGunWeaponEntity::StartBeam`, `ShowBeamAttachment`, `DoDamage`, `StopBeam`,
//! read in the decompiled game module). As the beam starts, a copy of the model is made a child of the view model's
//! barrel slot (`Barrel01`) and its `Fire` animation looped; every damage tick sets its stretch to
//! `(1, 1, length)`, the length being what the damage ray reached (the range, or the first thing it does not go
//! through: [`ss2_game::beam_gun::BeamTick::length`]); when the beam stops, the child is taken away. The model runs
//! from its origin along -Z for one metre.
//!
//! **Drawn here** as triangles of the viewmodel pass's particle layer ([`crate::muzzle::Muzzle`], as the flares
//! are): the view model's skinned draws are opaque or alpha tested, and the beam is additive. The bone's turn
//! is applied on the CPU (a single-bone tube of about ten thousand corners), and the surfaces' own animated texture
//! mapping ([`ss2_render_api::material_animation::ShadeAnimation`]: the scroll along the length, the flicker and
//! the breathing of the blue surface) is worked out for each part every frame. The texture is tiled along the beam
//! (the viewmodel pass's particle sampler repeats). The colour is the surface's constant colour; the particle
//! program doubles it, as the original's shade program does.
//!
//! **In the world** (T09-730) every other view shows the same model, from the gun in the hand of the player's body
//! ([`crate::puppet_render::PlayerBody::beam_glow`]).
//!
//! **Not done:** the model's own light.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::material_animation::ShadeFrame;
use ss2_render_api::particles::{ParticleBlend, ParticleVertex};
use ss2_render_api::scene_data::{MaterialData, ShadeMaterial, TextureData};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};
use ss2_world::scene::SkinnedModelData;

/// The animation the beam loops.
const FIRE: &str = "Fire";

/// How one part of the beam's model looks.
#[derive(Clone, Debug)]
struct PartLook {
    /// Its texture: an index into [`BeamModel::textures`].
    texture: Option<u32>,
    /// Its blend, and the colour and mapping it animates.
    shade: Option<ShadeMaterial>,
    /// The material's own colour, for a part without a shade material.
    base_color: [f32; 4],
}

/// The beam model, ready to be placed.
#[derive(Clone, Debug)]
pub(crate) struct BeamModel {
    skinned: SkinnedModelData,
    looks: Vec<PartLook>,
    /// The pictures the parts name.
    pub(crate) textures: Vec<TextureData>,
    /// The `Fire` animation of `skinned`.
    animation: usize,
}

/// One run of the beam's triangles that share a picture and a blend.
#[derive(Clone, Debug)]
pub(crate) struct BeamDraw {
    /// An index into [`BeamModel::textures`].
    pub(crate) texture: Option<u32>,
    pub(crate) blend: ParticleBlend,
    pub(crate) vertices: Vec<ParticleVertex>,
}

impl BeamModel {
    /// Read the model at `path`.
    ///
    /// # Errors
    /// The file cannot be read or has no animated build.
    pub(crate) fn load(vfs: &dyn Vfs, path: &str) -> Result<Self, String> {
        let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
        let built = load_standalone_model(vfs, &vpath, &LoadOptions::default())
            .map_err(|e| format!("{path}: {e}"))?;
        let skinned = built
            .skinned
            .ok_or_else(|| format!("{path}: the beam has no animated build"))?;
        let looks = skinned
            .parts
            .iter()
            .map(|part| {
                let material: Option<&MaterialData> = built.materials.get(part.material as usize);
                PartLook {
                    texture: material.and_then(|m| m.base_texture),
                    shade: material.and_then(|m| m.shade.clone()),
                    base_color: material.map_or([1.0; 4], |m| m.base_color),
                }
            })
            .collect();
        let animation = skinned
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(FIRE))
            .unwrap_or(skinned.default_animation as usize);
        Ok(Self {
            skinned,
            looks,
            textures: built.textures,
            animation,
        })
    }

    /// The beam's triangles `age` seconds after it started, its origin placed by `place` and stretched to `length`
    /// along its own -Z.
    pub(crate) fn draws(&self, place: Mat4, length: f32, age: f32) -> Vec<BeamDraw> {
        let place = place * Mat4::from_scale(Vec3::new(1.0, 1.0, length));
        let palette = self.skinned.palette(self.animation, age);
        self.skinned
            .parts
            .iter()
            .zip(&self.looks)
            .map(|(part, look)| {
                let frame = look.frame(age);
                let bones: Vec<Mat4> = part
                    .mesh
                    .inverse_bind
                    .iter()
                    .enumerate()
                    .map(|(i, inverse)| {
                        palette.get(i).copied().unwrap_or(Mat4::IDENTITY) * *inverse
                    })
                    .collect();
                let color =
                    [0, 1, 2, 3].map(|c| (frame.colour[c].clamp(0.0, 1.0) * 255.0).round() as u8);
                let corner = |index: u32| {
                    let v = &part.mesh.vertices[index as usize];
                    let at = Vec3::from(v.position);
                    let total: f32 = v.weights.iter().sum();
                    let skinned = if total > 0.0 {
                        let mut sum = Vec3::ZERO;
                        for (joint, weight) in v.joints.iter().zip(v.weights) {
                            if weight > 0.0
                                && let Some(m) = bones.get(usize::from(*joint))
                            {
                                sum += m.transform_point3(at) * (weight / total);
                            }
                        }
                        sum
                    } else {
                        at
                    };
                    let [m0, m1, m2, m3, m4, m5] = frame.base_uv;
                    ParticleVertex {
                        position: place.transform_point3(skinned).to_array(),
                        uv: [
                            m0 * v.uv[0] + m1 * v.uv[1] + m2,
                            m3 * v.uv[0] + m4 * v.uv[1] + m5,
                        ],
                        color,
                    }
                };
                BeamDraw {
                    texture: look.texture,
                    blend: look
                        .shade
                        .as_ref()
                        .map_or(ParticleBlend::AdditiveAlpha, |s| s.blend),
                    vertices: part
                        .mesh
                        .indices
                        .iter()
                        .filter(|i| (**i as usize) < part.mesh.vertices.len())
                        .map(|&i| corner(i))
                        .collect(),
                }
            })
            .collect()
    }
}

impl PartLook {
    /// The surface's colour and texture mapping `age` seconds into the animation clock.
    fn frame(&self, age: f32) -> ShadeFrame {
        let mut frame = ShadeFrame {
            colour: self.shade.as_ref().map_or(self.base_color, |s| s.colour),
            base_uv: self
                .shade
                .as_ref()
                .map_or(ShadeMaterial::IDENTITY_UV, |s| s.base_uv),
            layer_uv: [[1.0, 1.0, 0.0, 0.0]; 4],
            add_colour: [0.0; 3],
        };
        if let Some(animation) = self.shade.as_ref().and_then(|s| s.animation.as_ref()) {
            animation.apply(f64::from(age), &mut frame);
        }
        frame
    }
}

#[cfg(test)]
#[path = "beam_view_tests.rs"]
mod tests;
