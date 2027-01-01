//! The character, weapon or machine that stands on the loading screen (T10-046): the model the level's `.nfo` names
//! (`LOADING_MODEL`), playing its clip (`MODEL_ANIMATION`) and turning when `MODEL_ROTATE` says so.
//!
//! It is drawn on the processor, by a thread of its own, into a picture the screen shows like any other: the
//! renderer's one world is being filled with the level meanwhile, and the frames of the loading screen are the slow
//! ones. The thread waits until its last picture was taken, so it never runs ahead, and ends with the screen.
//!
//! The view is the original's: the camera looks at the middle of the model's box from 15 degrees to the side and 20
//! above, with a field of view of 60 degrees across, from as far as the box fills six tenths of the picture, times
//! the `.nfo`'s `MODEL_DISTANCE`; a turning model turns half a radian a second. The light is the one the original
//! gives a model outside a level. **Stand-ins:** the base texture and colour of a material without its shine and
//! reflections, and models attached to a model attached stand still.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use ss2_core::math::{Mat4, Quat, Vec2, Vec3};
use ss2_render::{ImageHandle, ImageRgba8, Renderer};
use ss2_render_api::Aabb;
use ss2_render_api::particles::ParticleBlend;
use ss2_render_api::scene_data::{AlphaMode, MaterialData, TexelFormat, TextureData};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneModel, load_standalone_model};

use crate::item_render::resolve_prop_models;

/// The camera's place round the model, radians: heading and pitch.
const CAMERA: (f32, f32) = (15.0 * RAD, -20.0 * RAD);
const RAD: f32 = std::f32::consts::PI / 180.0;
/// The field of view across.
const FOV_X: f32 = 60.0 * RAD;
/// How much of the picture the model's box fills at a distance of 1.
const FILLS: f32 = 0.6;
/// Radians a second a turning model turns.
const TURN: f32 = 0.5;
/// The time between two pictures.
const PERIOD: Duration = Duration::from_millis(33);
/// Every pixel is the mean of this many squared; a phone's processor has the level to read.
const SAMPLES: usize = if cfg!(target_os = "android") { 1 } else { 2 };
/// The longest side of a texture it is drawn with.
const TEXTURE_SIDE: u32 = 512;
/// What the original lights a model with that stands in no level: an even grey, and a grey lamp.
const LIGHT: (f32, f32) = (31.0 / 255.0, 159.0 / 255.0);
/// Where that lamp is, in the space the model turns in.
const LAMP: Vec3 = Vec3::ONE;

/// The light on a side of the model whose normal has the cosine `facing` towards the lamp. The original folds the lamp
/// into the light around the model, so it reaches round to the far side; a half is the texture as it is.
fn light_on(facing: f32) -> f32 {
    let lamp = 0.0882 + 0.4706 * facing + 0.4412 * facing * facing;
    2.0 * (LIGHT.0 + LIGHT.1 * lamp).max(0.0)
}

/// What a level's `.nfo` says about its loading model.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ModelInfo {
    pub(crate) path: String,
    pub(crate) clip: String,
    pub(crate) turns: bool,
    pub(crate) distance: f32,
    /// What the screen calls it.
    pub(crate) name: String,
}

impl ModelInfo {
    /// `None` for an `.nfo` that names no model.
    pub(crate) fn read(nfo: &ss2_vfs::Nfo) -> Option<Self> {
        let text = |key| nfo.get(key).unwrap_or_default().trim();
        let path = text("LOADING_MODEL");
        (!path.is_empty()).then(|| Self {
            path: path.to_string(),
            clip: text("MODEL_ANIMATION").to_string(),
            turns: text("MODEL_ROTATE").eq_ignore_ascii_case("yes"),
            distance: (text("MODEL_DISTANCE").parse().ok())
                .filter(|d: &f32| d.is_finite() && *d > 0.0)
                .unwrap_or(1.0),
            name: text("MODEL_NAME").to_string(),
        })
    }
}

/// A texture as it is sampled.
struct Texels {
    width: usize,
    height: usize,
    repeat: (bool, bool),
    pixels: Vec<u8>,
}

impl Texels {
    /// The first level of `data` that is small enough; `None` for what cannot be decoded.
    fn new(data: &TextureData) -> Option<Self> {
        if data.cube {
            return None;
        }
        let side = |s: u32, level: usize| (s >> level).max(1);
        let level = (0..data.mips.len())
            .find(|&l| side(data.width.max(data.height), l) <= TEXTURE_SIDE)
            .unwrap_or(data.mips.len().checked_sub(1)?);
        let (w, h) = (side(data.width, level), side(data.height, level));
        let (width, height) = (w as usize, h as usize);
        let bytes = &data.mips[level];
        if (bytes.len() as u64) < data.format.level_size(w, h) {
            return None;
        }
        let pixels = if data.format == TexelFormat::Rgba8 {
            bytes.clone()
        } else {
            let mut pixels = vec![0; width * height * 4];
            let size = if data.format == TexelFormat::Bc1 {
                8
            } else {
                16
            };
            for (i, block) in bytes.chunks_exact(size).enumerate() {
                let (bx, by) = (i % width.div_ceil(4), i / width.div_ceil(4));
                let texels = match data.format {
                    TexelFormat::Bc1 => ss2_format_tex::decode_bc1_block(block.try_into().ok()?),
                    TexelFormat::Bc2 => ss2_format_tex::decode_bc2_block(block.try_into().ok()?),
                    _ => ss2_format_tex::decode_bc3_block(block.try_into().ok()?),
                };
                for (k, texel) in texels.iter().enumerate() {
                    let (x, y) = (bx * 4 + k % 4, by * 4 + k / 4);
                    if x < width && y < height {
                        let at = (y * width + x) * 4;
                        pixels[at..at + 4].copy_from_slice(texel);
                    }
                }
            }
            pixels
        };
        Some(Self {
            width,
            height,
            repeat: (data.repeat_u, data.repeat_v),
            pixels,
        })
    }

    fn at(&self, uv: Vec2) -> [f32; 4] {
        let index = |t: f32, size: usize, repeat: bool| {
            let t = if repeat { t - t.floor() } else { t };
            ((t * size as f32) as usize).min(size - 1)
        };
        let x = index(uv.x, self.width, self.repeat.0);
        let y = index(uv.y, self.height, self.repeat.1);
        let i = (y * self.width + x) * 4;
        [0, 1, 2, 3].map(|c| f32::from(self.pixels[i + c]) / 255.0)
    }
}

/// How a part's pixels are laid over what is there.
#[derive(Clone, Copy, PartialEq)]
enum Lay {
    /// Those with less alpha than this are left out.
    Solid(f32),
    Over,
    Add,
}

/// What a part is drawn with.
struct Paint {
    texture: Option<usize>,
    /// Multiplies the texel, both as stored.
    tint: [f32; 4],
    lay: Lay,
    lit: bool,
    both_sides: bool,
    uv: [f32; 6],
}

impl Paint {
    fn new(material: &MaterialData) -> Self {
        let [r, g, b, a] = material.base_color;
        let mut tint = [r, g, b].map(|c| c.max(0.0).powf(1.0 / 2.2));
        let mut paint = Self {
            texture: material.base_texture.map(|t| t as usize),
            tint: [1.0; 4],
            lay: match material.alpha {
                AlphaMode::Opaque => Lay::Solid(0.0),
                AlphaMode::Mask { cutoff } => Lay::Solid(cutoff),
                AlphaMode::Blend => Lay::Over,
            },
            lit: true,
            both_sides: material.double_sided,
            uv: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        };
        let mut alpha = a;
        if let Some(shade) = &material.shade {
            for (t, c) in tint.iter_mut().zip(shade.colour) {
                *t *= 2.0 * c;
            }
            alpha *= shade.colour[3];
            paint.lit = !shade.full_bright;
            paint.uv = shade.base_uv;
            paint.lay = match shade.blend {
                ParticleBlend::Opaque => paint.lay,
                ParticleBlend::Additive | ParticleBlend::AdditiveAlpha => Lay::Add,
                _ => Lay::Over,
            };
        }
        paint.tint = [tint[0], tint[1], tint[2], alpha];
        paint
    }
}

/// Triangles in a model's own space, posed.
struct Part {
    corners: Vec<Corner>,
    indices: Vec<u32>,
    paint: usize,
}

#[derive(Clone, Copy)]
struct Corner {
    at: Vec3,
    normal: Vec3,
    uv: Vec2,
}

/// One loaded model with where it stands in the whole.
struct Piece {
    built: StandaloneModel,
    place: Mat4,
    clip: usize,
    textures: Vec<Option<Texels>>,
    paints: Vec<Paint>,
}

impl Piece {
    fn load(vfs: &dyn Vfs, path: &str, place: Mat4, clip: &str) -> Result<Self, String> {
        let path = VfsPath::new(path).map_err(|e| e.to_string())?;
        let built = load_standalone_model(vfs, &path, &LoadOptions::default())
            .map_err(|e| e.to_string())?;
        let clip = built.skinned.as_ref().map_or(0, |s| {
            (s.animations.iter())
                .position(|a| a.name.eq_ignore_ascii_case(clip))
                .unwrap_or(s.default_animation as usize)
        });
        Ok(Self {
            textures: built.textures.iter().map(Texels::new).collect(),
            paints: built.materials.iter().map(Paint::new).collect(),
            built,
            place,
            clip,
        })
    }

    /// Its parts at `time` seconds, with what it holds.
    fn posed(&self, time: f32) -> Vec<Part> {
        let still = |part: &ss2_world::scene::ModelPart, place: Mat4| Part {
            corners: (part.mesh.vertices.iter())
                .map(|v| Corner {
                    at: place.transform_point3(v.position.into()),
                    normal: place.transform_vector3(v.normal.into()),
                    uv: v.uv.into(),
                })
                .collect(),
            indices: part.mesh.indices.clone(),
            paint: part.material as usize,
        };
        let Some(skinned) = &self.built.skinned else {
            return (self.built.model.parts.iter())
                .map(|p| still(p, self.place))
                .collect();
        };
        let palette = skinned.palette(self.clip, time);
        let mut parts: Vec<Part> = (skinned.parts.iter())
            .map(|part| {
                let bones: Vec<Mat4> = (part.mesh.inverse_bind.iter().zip(&palette))
                    .map(|(bind, bone)| self.place * *bone * *bind)
                    .collect();
                let vertices = part.mesh.shaped(&palette);
                let corners = vertices.iter().map(|v| {
                    let mut blend = Mat4::ZERO;
                    let mut sum = 0.0;
                    for (&joint, &weight) in v.joints.iter().zip(&v.weights) {
                        if let Some(bone) = bones.get(usize::from(joint)).filter(|_| weight > 0.0) {
                            blend += *bone * weight;
                            sum += weight;
                        }
                    }
                    let blend = if sum > 0.0 {
                        blend * (1.0 / sum)
                    } else {
                        self.place
                    };
                    Corner {
                        at: blend.transform_point3(v.position.into()),
                        normal: blend.transform_vector3(v.normal.into()),
                        uv: v.uv.into(),
                    }
                });
                Part {
                    corners: corners.collect(),
                    indices: part.mesh.indices.clone(),
                    paint: part.material as usize,
                }
            })
            .collect();
        for held in skinned.attachments.iter().filter(|a| !a.hidden) {
            let (Some(model), Some(bone)) = (&held.model, palette.get(held.bone)) else {
                continue;
            };
            let place = self.place * *bone * held.local_matrix();
            parts.extend(model.parts.iter().map(|p| still(p, place)));
        }
        parts
    }
}

/// The model ready to be drawn.
struct Figure {
    pieces: Vec<Piece>,
    bounds: Aabb,
    turns: bool,
    distance: f32,
}

impl Figure {
    fn load(vfs: &dyn Vfs, info: &ModelInfo) -> Option<Self> {
        // A model with bones carries what it holds itself; a pickup is a wrapper without a mesh.
        let whole = Piece::load(vfs, &info.path, Mat4::IDENTITY, &info.clip)
            .map_err(|error| tracing::debug!(model = info.path, error, "loading model"))
            .ok()
            .filter(|p| p.built.skinned.is_some());
        let pieces: Vec<Piece> = match whole {
            Some(piece) => vec![piece],
            None => (resolve_prop_models(vfs, &info.path).into_iter())
                .filter_map(|p| {
                    Piece::load(vfs, &p.path, p.local_offset, &info.clip)
                        .map_err(|error| tracing::warn!(model = p.path, error, "loading model"))
                        .ok()
                })
                .collect(),
        };
        if pieces.is_empty() {
            tracing::warn!(model = info.path, "loading model: nothing to draw");
        }
        let bounds = Aabb::from_points((pieces.iter().flat_map(|p| p.posed(0.0))).flat_map(|p| {
            let corners = p.corners;
            p.indices
                .into_iter()
                .filter_map(move |i| corners.get(i as usize).map(|c| c.at))
        }))
        .filter(|b| b.min.is_finite() && b.max.is_finite())?;
        Some(Self {
            pieces,
            bounds,
            turns: info.turns,
            distance: info.distance,
        })
    }

    /// The picture of it at `time` seconds, `size` pixels, transparent around it.
    fn draw(&self, time: f32, size: (u32, u32)) -> ImageRgba8 {
        let (w, h) = (size.0 as usize * SAMPLES, size.1 as usize * SAMPLES);
        let (wide, high) = (w as f32, h as f32);
        let extent = (self.bounds.max - self.bounds.min).max(Vec3::splat(1.0e-3));
        // Pixels a metre at the middle of the box.
        let scale = (wide / extent.x).min(high / extent.y).min(high / extent.z) * FILLS;
        let focal = wide / (2.0 * (FOV_X / 2.0).tan());
        let away = focal / scale * self.distance;
        let camera = Quat::from_rotation_y(CAMERA.0) * Quat::from_rotation_x(CAMERA.1);
        let turned = std::f32::consts::PI + if self.turns { time * TURN } else { 0.0 };
        let lamp = camera.inverse() * LAMP.normalize();
        // Where the middle of the box is stays in the middle while the model turns.
        let view = Mat4::from_translation(Vec3::new(0.0, 0.0, -away))
            * Mat4::from_quat(camera.inverse() * Quat::from_rotation_y(turned))
            * Mat4::from_translation(-(self.bounds.min + self.bounds.max) * 0.5);
        let mut canvas = Canvas {
            w,
            h,
            focal,
            colour: vec![[0.0; 4]; w * h],
            depth: vec![0.0; w * h],
        };
        let posed: Vec<(usize, Part)> = (self.pieces.iter().enumerate())
            .flat_map(|(i, p)| p.posed(time).into_iter().map(move |part| (i, part)))
            .collect();
        for solid in [true, false] {
            for (piece, part) in &posed {
                let piece = &self.pieces[*piece];
                let Some(paint) = piece.paints.get(part.paint) else {
                    continue;
                };
                if matches!(paint.lay, Lay::Solid(_)) == solid {
                    let texture = paint.texture.and_then(|t| piece.textures.get(t)?.as_ref());
                    canvas.part(part, paint, texture, view, lamp);
                }
            }
        }
        canvas.picture()
    }
}

/// The picture being drawn, [`SAMPLES`] times as wide and high as it will be.
struct Canvas {
    w: usize,
    h: usize,
    focal: f32,
    /// Premultiplied.
    colour: Vec<[f32; 4]>,
    /// One over the distance; 0 where nothing is.
    depth: Vec<f32>,
}

impl Canvas {
    fn part(
        &mut self,
        part: &Part,
        paint: &Paint,
        texture: Option<&Texels>,
        view: Mat4,
        lamp: Vec3,
    ) {
        let middle = Vec2::new(self.w as f32, self.h as f32) * 0.5;
        // On the picture: x, y (down), one over the distance; the light.
        let seen: Vec<(Vec3, f32)> = (part.corners.iter())
            .map(|c| {
                let at = view.transform_point3(c.at);
                let near = if at.z < -0.01 { -1.0 / at.z } else { 0.0 };
                let facing = view
                    .transform_vector3(c.normal)
                    .normalize_or_zero()
                    .dot(lamp);
                let light = if paint.lit { light_on(facing) } else { 1.0 };
                let x = middle.x + at.x * near * self.focal;
                let y = middle.y - at.y * near * self.focal;
                (Vec3::new(x, y, near), light)
            })
            .collect();
        for t in part.indices.as_chunks::<3>().0 {
            let corner = |i: usize| {
                let i = t[i] as usize;
                Some((*seen.get(i)?, part.corners[i].uv))
            };
            let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else {
                continue;
            };
            self.triangle([a, b, c], paint, texture);
        }
    }

    fn triangle(
        &mut self,
        corners: [((Vec3, f32), Vec2); 3],
        paint: &Paint,
        texture: Option<&Texels>,
    ) {
        let [a, b, c] = corners.map(|k| k.0.0);
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        // The front is counter-clockwise, which `y` down turns round.
        let unseen = a.z.min(b.z).min(c.z) <= 0.0 || area == 0.0 || !area.is_finite();
        if unseen || (area > 0.0 && !paint.both_sides) {
            return;
        }
        let span = |lo: f32, hi: f32, size: usize| {
            (lo.floor().max(0.0) as usize)..((hi.ceil().max(0.0) as usize).min(size))
        };
        let columns = span(a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x), self.w);
        for y in span(a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y), self.h) {
            for x in columns.clone() {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let share = |q: Vec3, r: Vec3| {
                    ((q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x)) / area
                };
                let k = Vec3::new(share(b, c), share(c, a), share(a, b));
                if k.min_element() < 0.0 {
                    continue;
                }
                let near = k.dot(Vec3::new(a.z, b.z, c.z));
                let i = y * self.w + x;
                if near <= self.depth[i] {
                    continue;
                }
                let k = k * Vec3::new(a.z, b.z, c.z) / near;
                let k = [k.x, k.y, k.z];
                let (mut uv, mut light) = (Vec2::ZERO, 0.0);
                for ((corner, at), k) in corners.iter().zip(k) {
                    uv += *at * k;
                    light += corner.1 * k;
                }
                let [ua, ub, uc, va, vb, vc] = paint.uv;
                let uv = Vec2::new(ua * uv.x + ub * uv.y + uc, va * uv.x + vb * uv.y + vc);
                let texel = texture.map_or([1.0; 4], |t| t.at(uv));
                let alpha = (texel[3] * paint.tint[3]).clamp(0.0, 1.0);
                let colour = [0, 1, 2].map(|c| (texel[c] * paint.tint[c] * light).min(1.0));
                let (cover, keeps) = match paint.lay {
                    Lay::Solid(cutoff) if alpha < cutoff => continue,
                    Lay::Solid(_) => {
                        self.depth[i] = near;
                        (1.0, 0.0)
                    }
                    Lay::Over => (alpha, 1.0 - alpha),
                    Lay::Add => (alpha, 1.0),
                };
                let under = &mut self.colour[i];
                for c in 0..3 {
                    under[c] = (under[c] * keeps + colour[c] * cover).min(1.0);
                }
                let own = if paint.lay == Lay::Add {
                    // Light has no body: only as much as can be seen of it.
                    cover * colour[0].max(colour[1]).max(colour[2])
                } else {
                    cover
                };
                under[3] = own + under[3] * (1.0 - own);
            }
        }
    }

    fn picture(&self) -> ImageRgba8 {
        let (w, h) = (self.w / SAMPLES, self.h / SAMPLES);
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0f32; 4];
                for row in 0..SAMPLES {
                    let from = (y * SAMPLES + row) * self.w + x * SAMPLES;
                    for sample in &self.colour[from..from + SAMPLES] {
                        for (s, c) in sum.iter_mut().zip(sample) {
                            *s += c;
                        }
                    }
                }
                let cover = sum[3].max(1.0e-6);
                let alpha = sum[3] / (SAMPLES * SAMPLES) as f32;
                pixels.extend([sum[0], sum[1], sum[2]].map(|c| byte(c / cover)));
                pixels.push(byte(alpha));
            }
        }
        ImageRgba8 {
            width: w as u32,
            height: h as u32,
            pixels,
        }
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The thread that draws the model, and its pictures.
pub(crate) struct ModelShow {
    pictures: Receiver<ImageRgba8>,
}

impl ModelShow {
    /// Start to read and draw `info`'s model, in pictures of `size` pixels.
    pub(crate) fn start(vfs: Arc<dyn Vfs>, info: ModelInfo, size: (u32, u32)) -> Option<Self> {
        let (send, pictures) = sync_channel(1);
        std::thread::Builder::new()
            .name("loading model".to_string())
            .spawn(move || draw_all(vfs.as_ref(), &info, size, &send))
            .map_err(|e| tracing::warn!(error = %e, "no thread for the loading model"))
            .ok()?;
        Some(Self { pictures })
    }

    /// Put the newest picture into `image`, when there is one that was not taken yet. `false`: it cannot be shown.
    pub(crate) fn update(&self, renderer: &mut Renderer, image: &mut Option<ImageHandle>) -> bool {
        let Some(picture) = self.pictures.try_iter().last() else {
            return true;
        };
        let taken = match *image {
            Some(handle) => renderer.update_image(handle, &picture),
            None => (renderer.create_image(&picture)).map(|handle| *image = Some(handle)),
        };
        (taken.map_err(|e| tracing::warn!(error = %e, "a model's picture is not shown"))).is_ok()
    }
}

fn draw_all(vfs: &dyn Vfs, info: &ModelInfo, size: (u32, u32), send: &SyncSender<ImageRgba8>) {
    let Some(figure) = Figure::load(vfs, info) else {
        tracing::warn!(model = info.path, "the loading screen has no model");
        return;
    };
    let began = Instant::now();
    loop {
        let frame = Instant::now();
        // Waits for the last one to be taken; the screen that is gone takes none.
        if send
            .send(figure.draw(began.elapsed().as_secs_f32(), size))
            .is_err()
        {
            return;
        }
        std::thread::sleep(PERIOD.saturating_sub(frame.elapsed()));
    }
}

#[cfg(test)]
#[path = "loading_model_tests.rs"]
mod tests;
