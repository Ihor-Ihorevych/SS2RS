//! The lighting of models without a lightmap from the level's own lights (RFC 0013 amendment 19, T04-073;
//! `docs/re/lighting.md`, `docs/re/wld-lighting.md`).
//!
//! The original does not light such a model per pixel. Once per model and frame it gathers the lights that reach the
//! model's box, turns each into a distant light (a direction and a colour), adds the ambient colours and folds all of
//! it into nine spherical-harmonic coefficients per colour channel; the vertex program then evaluates them at each
//! vertex normal. This module does the CPU half for one target (a placed model): the world shader evaluates the
//! coefficients ([`Sh`]) the same way.
//!
//! What it follows, per light kind:
//!
//! - **Directional** (the sun): the dynamic intensity, scaled by the baked shadow buffer when the light has one (how
//!   much of the four nearest cells see further than the model's centre: 10 % of the light stays in full shade, and
//!   below 20 % the ambient fades as well), then faded by how far the model lies outside the light's box, within a
//!   quarter of the model's squared size. Its ambient is added as it is.
//! - **Point and spot**: scaled by the intensity, nothing beyond the fall-off; half its ambient is added, faded
//!   between the hot spot and the fall-off; the colour is faded the same way, and by the spot's cone, and weakened when
//!   the light is small next to the model.
//! - **Dark** lights multiply instead of adding; they come after the additive ones.
//!
//! The colours are the stored byte colours with the original's byte arithmetic (saturating adds, 8-bit lerps), so the
//! coefficients are in stored (gamma) values like the textures they multiply.
//!
//! Known differences: every light is tested (the original first asks its light grid which lights touch the box,
//! which drops the same lights in practice), and the box of a directional light is measured along the light's own
//! axes rather than a basis the original rebuilds from its direction (the same for the boxes in the game's levels,
//! which are square across the light).

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::{SceneLight, SceneLightKind, ShadowMap};

/// The number of floats of one target's coefficients: nine per channel (red, green, blue), then one unused, so seven
/// `vec4`s.
pub(crate) const SH_FLOATS: usize = 28;

/// One target's lighting: coefficients 0 to 8 of red, then of green, then of blue, then a zero. Evaluated at a unit
/// normal `n` as `c0 + c1 x + c2 y + c3 z + c4 xz + c5 zy + c6 yx + c7 (3z² - 1) + c8 (x² - y²)`.
pub(crate) type Sh = [f32; SH_FLOATS];

/// The weights a distant light's colour adds to the coefficient groups: the usual irradiance constants scaled so a
/// normal facing the light gets exactly its colour.
const K0: f32 = 0.235_294_45;
const K1: f32 = 0.470_589_2;
const K2: f32 = 0.882_352_35;
const K3: f32 = 0.073_529_61;
const K4: f32 = 0.220_588_1;

/// What a world without a single light is lit with: a grey ambient and a grey light from above, to the side.
const DEFAULT_AMBIENT: u32 = 0x3f_3f3f;
const DEFAULT_COLOUR: u32 = 0x9f_9f9f;

/// The level's lights, ready to light targets.
#[derive(Clone, Debug, Default)]
pub(crate) struct LevelLights {
    /// The lights with some intensity, additive ones first (each group in the level's order).
    lights: Vec<SceneLight>,
    /// The level has no light at all: the default pair lights everything.
    none: bool,
}

/// One light as the original folds it in: a byte colour and the unit direction towards the light.
#[derive(Clone, Copy, Debug)]
struct Distant {
    colour: u32,
    towards: Vec3,
    dark: bool,
}

impl LevelLights {
    /// The lights of a level.
    pub(crate) fn new(lights: Vec<SceneLight>) -> Self {
        let none = lights.is_empty();
        let (mut ordered, dark): (Vec<_>, Vec<_>) = lights
            .into_iter()
            .filter(|l| l.intensity != 0.0)
            .partition(|l| !l.dark);
        ordered.extend(dark);
        Self {
            lights: ordered,
            none,
        }
    }

    /// The ambient colour and the distant lights that reach a model drawn with `transform` whose own box is `bounds`.
    fn gather(&self, transform: Mat4, bounds: Aabb) -> (u32, Vec<Distant>) {
        let target = Target::new(transform, bounds);
        let mut ambient = 0u32;
        let mut distant: Vec<Distant> = Vec::new();
        if self.none {
            ambient = DEFAULT_AMBIENT;
            distant.push(Distant {
                colour: DEFAULT_COLOUR,
                towards: Vec3::ONE.normalize(),
                dark: false,
            });
        }
        for light in &self.lights {
            let (amb, d) = match &light.kind {
                SceneLightKind::Directional { min, max, shadow } => {
                    directional(light, *min, *max, shadow.as_deref(), &target)
                }
                SceneLightKind::Point {
                    hot_spot,
                    fall_off,
                    cone,
                    soft,
                } => point(light, [*hot_spot, *fall_off, *cone, *soft], &target),
            };
            let Some(amb) = amb else { continue };
            ambient = if light.dark {
                col_mul(ambient, amb)
            } else {
                col_add(ambient, amb)
            };
            distant.extend(d);
        }
        (ambient, distant)
    }

    /// The one light the original's specular program shines with (RFC 0013 amendment 26, T04-071): the direction
    /// towards the lights around a model, each weighted by its brightness (a dark light by how dark it is), turned by
    /// `frame` as in [`LevelLights::sh`]; and the colour of the additive lights seen from that direction, each
    /// darkened by the dark lights, in stored values 0 to 1. Without a light: straight down -Z and black.
    #[cfg(test)]
    pub(crate) fn average(&self, transform: Mat4, bounds: Aabb, frame: Quat) -> AverageLight {
        let (_, distant) = self.gather(transform, bounds);
        average(&distant, frame)
    }

    /// [`LevelLights::sh`] and [`LevelLights::average`] at once.
    pub(crate) fn light(&self, transform: Mat4, bounds: Aabb, frame: Quat) -> (Sh, AverageLight) {
        let (ambient, distant) = self.gather(transform, bounds);
        let average = average(&distant, frame);
        (sh(ambient, distant, frame), average)
    }
}

/// [`LevelLights::average`] of the gathered `distant` lights.
fn average(distant: &[Distant], frame: Quat) -> AverageLight {
    let luminance = |c: u32| {
        let [r, g, b] = channels(c);
        (r * 72 + g * 152 + b * 33) as f32 / (256.0 * 255.0)
    };
    let mut sum = Vec3::ZERO;
    for d in distant {
        let l = luminance(d.colour);
        sum += d.towards * if d.dark { 1.0 - l } else { l };
    }
    let Some(direction) = sum.try_normalize() else {
        return AverageLight {
            direction: [0.0, 0.0, -1.0],
            colour: [0.0; 3],
        };
    };
    let mut colour = [0f32; 3];
    for d in distant.iter().filter(|d| !d.dark) {
        let k = direction.dot(d.towards).max(0.0);
        for (c, v) in colour.iter_mut().zip(rgb(d.colour)) {
            *c = (*c + v * k).min(1.0);
        }
    }
    for d in distant.iter().filter(|d| d.dark) {
        let k = direction.dot(d.towards).max(0.0);
        for (c, v) in colour.iter_mut().zip(rgb(d.colour)) {
            *c *= (v - 1.0) * k + 1.0;
        }
    }
    AverageLight {
        direction: (frame * direction).normalize_or_zero().to_array(),
        colour,
    }
}

/// The light of [`LevelLights::average`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AverageLight {
    /// The unit direction towards the light.
    pub(crate) direction: [f32; 3],
    /// Its colour in stored values, 0 to 1.
    pub(crate) colour: [f32; 3],
}

impl LevelLights {
    /// The coefficients of a model drawn with `transform` (model to world) whose own box is `bounds`, with the light
    /// directions turned by `frame` (the identity for a world draw; the camera's inverse rotation for the view model,
    /// whose normals are in camera space).
    #[cfg(test)]
    pub(crate) fn sh(&self, transform: Mat4, bounds: Aabb, frame: Quat) -> Sh {
        let (ambient, distant) = self.gather(transform, bounds);
        sh(ambient, distant, frame)
    }
}

/// [`LevelLights::sh`] of the gathered `ambient` and `distant` lights.
fn sh(ambient: u32, distant: Vec<Distant>, frame: Quat) -> Sh {
    let mut c = [[0f32; 3]; 9];
    c[0] = rgb(ambient);
    for d in distant {
        let colour = d.colour & 0xff_ffff;
        if (!d.dark && colour == 0) || (d.dark && colour == 0xff_ffff) {
            continue;
        }
        let col = rgb(colour);
        if d.dark {
            for coefficient in &mut c {
                for (v, k) in coefficient.iter_mut().zip(col) {
                    *v *= k;
                }
            }
            continue;
        }
        let t = (frame * d.towards).normalize_or_zero();
        let basis = [
            K0,
            K1 * t.x,
            K1 * t.y,
            K1 * t.z,
            K2 * t.z * t.x,
            K2 * t.z * t.y,
            K2 * t.y * t.x,
            K3 * (3.0 * t.z * t.z - 1.0),
            K4 * (t.x * t.x - t.y * t.y),
        ];
        for (coefficient, b) in c.iter_mut().zip(basis) {
            for (v, k) in coefficient.iter_mut().zip(col) {
                *v += k * b;
            }
        }
    }
    std::array::from_fn(|i| if i < 27 { c[i % 9][i / 9] } else { 0.0 })
}

/// Evaluate `sh` at the unit normal `n`, per channel (the world shader's sum, for tests).
#[cfg(test)]
pub(crate) fn evaluate(sh: &Sh, n: Vec3) -> [f32; 3] {
    let b = [
        1.0,
        n.x,
        n.y,
        n.z,
        n.x * n.z,
        n.z * n.y,
        n.y * n.x,
        3.0 * n.z * n.z - 1.0,
        n.x * n.x - n.y * n.y,
    ];
    std::array::from_fn(|ch| (0..9).map(|i| sh[ch * 9 + i] * b[i]).sum())
}

/// A lit model: where it is and how big.
struct Target {
    /// The model's pivot, in the world.
    origin: Vec3,
    /// The centre of its box, in the world.
    centre: Vec3,
    /// The centre the original tests a directional light's box and shadow with: the pivot plus the box's centre in
    /// the model's frame, not turned by the model's rotation.
    planar_centre: Vec3,
    /// The length of the box's diagonal.
    diagonal: f32,
    /// How far outside a directional light's box the model may be and still be lit: a quarter of its squared
    /// diagonal.
    range_limit: f32,
}

impl Target {
    fn new(transform: Mat4, bounds: Aabb) -> Self {
        let scale = Vec3::new(
            transform.x_axis.truncate().length(),
            transform.y_axis.truncate().length(),
            transform.z_axis.truncate().length(),
        );
        let origin = transform.w_axis.truncate();
        let size = (bounds.max - bounds.min) * scale;
        let diagonal = size.length();
        Self {
            origin,
            centre: transform.transform_point3(bounds.center()),
            planar_centre: origin + bounds.center() * scale,
            diagonal,
            range_limit: 0.25 * diagonal * diagonal,
        }
    }
}

/// A directional light's ambient and distant light for `target`; no ambient: the light does not reach it.
fn directional(
    light: &SceneLight,
    min: Vec3,
    max: Vec3,
    shadow: Option<&ShadowMap>,
    target: &Target,
) -> (Option<u32>, Option<Distant>) {
    let mut colour = light.colour;
    let mut ambient = light.ambient;
    let intensity = light.intensity;
    let (mut direct, mut indirect) = (intensity, intensity);
    if let Some(lit) = shadow.and_then(|m| shadow_lit(m, target.planar_centre)) {
        let s = lit * 0.9 + 0.1;
        direct = intensity * s;
        if s < 0.2 {
            indirect = (s + intensity - 0.2).max(0.0);
        }
    }
    if direct != 1.0 {
        colour = col_scale(colour, direct);
        ambient = col_scale(ambient, indirect);
    }
    // How far outside the light's box the model's centre lies.
    let local = light.rotation.inverse() * (target.planar_centre - light.position);
    let outside = (min - local).max(local - max).max(Vec3::ZERO);
    let d2 = outside.length_squared();
    if d2 > target.range_limit {
        return (None, None);
    }
    if d2 > 0.0 {
        let fade = ((1.0 - (d2 / target.range_limit).sqrt()) * 255.0).round() as u32;
        let grey = fade * 0x01_0101;
        colour = col_mul(colour, grey);
        ambient = col_mul(ambient, grey);
    }
    let towards = light.rotation * Vec3::Z;
    (
        Some(ambient & 0xff_ffff),
        Some(Distant {
            colour,
            towards,
            dark: light.dark,
        }),
    )
}

/// A point or spot light's ambient and distant light for `target`; no ambient: the light does not reach it.
fn point(
    light: &SceneLight,
    [hot_spot, fall_off, cone, soft]: [f32; 4],
    target: &Target,
) -> (Option<u32>, Option<Distant>) {
    let (mut colour, mut ambient) = (light.colour, light.ambient);
    if light.intensity != 1.0 {
        colour = col_scale(colour, light.intensity);
        ambient = col_scale(ambient, light.intensity);
    }
    let hot = hot_spot.max(0.0);
    let fall = fall_off.max(hot + 0.01);
    let distance = light.position.distance(target.centre);
    if distance.is_nan() || distance > fall {
        return (None, None);
    }
    let none = if light.dark { 0xff_ffff } else { 0 };
    // How much of the light is left at the model, from the hot spot (all) to the fall-off (none).
    let falloff = if distance <= hot {
        1.0
    } else {
        (fall - distance) / (fall - hot)
    };
    let mut amb = (ambient >> 1) & 0x7f_7f7f;
    if distance > hot {
        amb = col_lerp(none, amb, (falloff * 255.0).round() as i32);
    }
    let towards = (light.position - target.origin).normalize_or_zero();
    let mut spot = 1.0;
    if cone < std::f32::consts::TAU {
        let along = towards.dot(light.rotation * Vec3::Z);
        let (outer, inner) = ((soft * 0.5).cos(), (cone * 0.5).cos());
        spot = if along < outer {
            0.0
        } else if along < inner && inner > outer {
            (along - outer) / (inner - outer)
        } else {
            1.0
        };
    }
    let size = if target.diagonal > 0.0 {
        (2.0 * (hot + fall) / target.diagonal).min(1.0)
    } else {
        1.0
    };
    let factor = (size * falloff * spot).clamp(0.0, 1.0);
    let colour = col_lerp(none, colour, (factor * 255.0).round() as i32);
    (
        Some(amb),
        Some(Distant {
            colour,
            towards,
            dark: light.dark,
        }),
    )
}

/// How much of the four cells of `map` nearest `centre` see further than it, 0 to 1; `None` when the centre is
/// outside the map's view (no shadow then).
fn shadow_lit(map: &ShadowMap, centre: Vec3) -> Option<f32> {
    let m = &map.matrix;
    let row = |r: usize| {
        m[4 * r] * centre.x + m[4 * r + 1] * centre.y + m[4 * r + 2] * centre.z + m[4 * r + 3]
    };
    let (x, y, z, w) = (row(0), row(1), row(2), row(3));
    let edge = (w + 1e-4).abs();
    if x.abs() > edge || y.abs() > edge || z.abs() > edge || map.width == 0 || map.height == 0 {
        return None;
    }
    let (width, height) = (map.width as usize, map.height as usize);
    let u = (x * 0.5 / w + 0.5) * width as f32;
    let v = (1.0 - (y * 0.5 / w + 0.5)) * height as f32;
    let depth = ((z * 0.5 / w + 0.5) * 65535.0) as i64;
    let i0 = (u.max(0.0) as usize).min(width - 1);
    let j0 = (v.max(0.0) as usize).min(height - 1);
    let (i1, j1) = ((i0 + 1).min(width - 1), (j0 + 1).min(height - 1));
    let (fu, fv) = (u - i0 as f32, v - j0 as f32);
    let sees = |i: usize, j: usize| i64::from(map.depths[j * width + i]) > depth;
    let mut lit = 0.0;
    for (i, j, weight) in [
        (i0, j0, (1.0 - fu) * (1.0 - fv)),
        (i1, j0, fu * (1.0 - fv)),
        (i0, j1, (1.0 - fu) * fv),
        (i1, j1, fu * fv),
    ] {
        if sees(i, j) {
            lit += weight;
        }
    }
    Some(lit)
}

/// A byte colour's red, green and blue, 0 to 1.
fn rgb(c: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| ((c >> s) & 0xff) as f32 / 255.0)
}

fn channels(c: u32) -> [u32; 3] {
    [16, 8, 0].map(|s| (c >> s) & 0xff)
}

fn pack([r, g, b]: [u32; 3]) -> u32 {
    (r << 16) | (g << 8) | b
}

/// Each byte plus the other's, at most 255.
fn col_add(a: u32, b: u32) -> u32 {
    let (a, b) = (channels(a), channels(b));
    pack(std::array::from_fn(|i| (a[i] + b[i]).min(255)))
}

/// Each byte times the other's, as fractions of 255.
fn col_mul(a: u32, b: u32) -> u32 {
    let (a, b) = (channels(a), channels(b));
    pack(std::array::from_fn(|i| {
        ((a[i] | a[i] << 8) * (b[i] | b[i] << 8)) >> 24
    }))
}

/// From `a` (`f` = 0) to `b` (`f` = 255), per byte.
fn col_lerp(a: u32, b: u32, f: i32) -> u32 {
    let f = (f.clamp(0, 255) * 0x101 + 1) >> 8;
    let (a, b) = (channels(a), channels(b));
    pack(std::array::from_fn(|i| {
        let (x, y) = (a[i] as i32, b[i] as i32);
        (x + (((y - x) * f) >> 8)) as u32
    }))
}

/// Each byte times `k`, at most 255.
fn col_scale(c: u32, k: f32) -> u32 {
    let k = (k * 256.0).max(0.0) as u32;
    pack(channels(c).map(|b| ((b * k) >> 8).min(255)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUN_COLOUR: u32 = 0xdf_c88a;
    const SUN_AMBIENT: u32 = 0x3b_4a54;

    fn sun(rotation: Quat) -> SceneLight {
        SceneLight {
            colour: SUN_COLOUR,
            ambient: SUN_AMBIENT,
            dark: false,
            intensity: 1.0,
            rotation,
            position: Vec3::new(0.0, 100.0, 0.0),
            kind: SceneLightKind::Directional {
                min: Vec3::new(-500.0, -500.0, -1000.0),
                max: Vec3::new(500.0, 500.0, 0.0),
                shadow: None,
            },
        }
    }

    fn unit_box() -> Aabb {
        Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0))
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-3)
    }

    /// The specular program's one light (RFC 0013 amendment 26): towards the brighter of two suns, the colour of
    /// each sun seen from there, darkened by a dark light; turned by the frame; black and down -Z with none.
    #[test]
    fn the_average_light_leans_to_the_brighter_light() {
        let up = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let mut dim = sun(Quat::IDENTITY);
        dim.colour = 0x40_4040;
        let lights = LevelLights::new(vec![sun(up), dim.clone()]);
        let a = lights.average(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let d = Vec3::from(a.direction);
        assert!((d.length() - 1.0).abs() < 1e-5);
        assert!(d.y > d.z && d.z > 0.0 && d.x.abs() < 1e-5, "{d:?}");
        let k = |towards: Vec3| d.dot(towards).max(0.0);
        let want: [f32; 3] = std::array::from_fn(|i| {
            (rgb(SUN_COLOUR)[i] * k(Vec3::Y) + rgb(0x40_4040)[i] * k(Vec3::Z)).min(1.0)
        });
        assert!(close(a.colour, want), "{:?} vs {want:?}", a.colour);
        let turned = lights.average(Mat4::IDENTITY, unit_box(), Quat::from_rotation_y(1.0));
        assert!(Vec3::from(turned.direction).distance(Quat::from_rotation_y(1.0) * d) < 1e-5);
        // A black dark light from the same side as the bright sun takes all of its colour seen from there.
        let mut dark = sun(up);
        dark.dark = true;
        dark.colour = 0;
        let darkened = LevelLights::new(vec![sun(up), dark]).average(
            Mat4::IDENTITY,
            unit_box(),
            Quat::IDENTITY,
        );
        assert!(close(darkened.colour, [0.0; 3]), "{:?}", darkened.colour);
        let none =
            LevelLights::new(vec![dim_off()]).average(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        assert_eq!(none.direction, [0.0, 0.0, -1.0]);
        assert_eq!(none.colour, [0.0; 3]);
    }

    /// A light that is there but gives nothing.
    fn dim_off() -> SceneLight {
        let mut l = sun(Quat::IDENTITY);
        l.colour = 0;
        l
    }

    #[test]
    fn a_normal_facing_a_directional_light_gets_its_colour_plus_the_ambient() {
        // Turned so the light travels straight down: its +Z (towards the light) is +Y.
        let rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let lights = LevelLights::new(vec![sun(rotation)]);
        let sh = lights.sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let up = evaluate(&sh, Vec3::Y);
        let want: [f32; 3] = std::array::from_fn(|i| rgb(SUN_COLOUR)[i] + rgb(SUN_AMBIENT)[i]);
        assert!(close(up, want), "{up:?} vs {want:?}");
        // Facing away: the ambient and a little of the light's spill (the band-limited cosine).
        let down = evaluate(&sh, -Vec3::Y);
        assert!(
            down.iter()
                .zip(rgb(SUN_AMBIENT))
                .all(|(d, a)| *d < a + 0.06 && *d > a - 0.1)
        );
        // Side on: a quarter of the light minus its share of the cosine's second band.
        let side = evaluate(&sh, Vec3::X);
        let f = (16.0 / 17.0) * (0.25 - 0.156_25);
        let want: [f32; 3] = std::array::from_fn(|i| rgb(SUN_AMBIENT)[i] + f * rgb(SUN_COLOUR)[i]);
        assert!(close(side, want), "{side:?} vs {want:?}");
    }

    #[test]
    fn a_model_outside_the_light_box_by_more_than_its_range_is_not_lit() {
        let rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let lights = LevelLights::new(vec![sun(rotation)]);
        // The box spans 1000 m across the light; 600 m to the side is 100 m outside it.
        let far = Mat4::from_translation(Vec3::new(600.0, 0.0, 0.0));
        let sh = lights.sh(far, unit_box(), Quat::IDENTITY);
        assert!(sh.iter().all(|c| *c == 0.0));
        // A model big enough reaches it, dimmed.
        let big = Aabb::new(Vec3::splat(-150.0), Vec3::splat(150.0));
        let sh = lights.sh(far, big, Quat::IDENTITY);
        let up = evaluate(&sh, Vec3::Y);
        assert!(up[0] > 0.1 && up[0] < rgb(SUN_COLOUR)[0] + rgb(SUN_AMBIENT)[0]);
    }

    #[test]
    fn a_world_without_lights_gets_the_grey_default() {
        let sh = LevelLights::new(Vec::new()).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let towards = evaluate(&sh, Vec3::ONE.normalize());
        let grey = rgb(DEFAULT_AMBIENT)[0] + rgb(DEFAULT_COLOUR)[0];
        assert!(close(towards, [grey; 3]), "{towards:?}");
    }

    #[test]
    fn a_light_with_no_intensity_does_nothing() {
        let mut light = sun(Quat::IDENTITY);
        light.intensity = 0.0;
        let sh = LevelLights::new(vec![light]).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        assert!(sh.iter().all(|c| *c == 0.0));
    }

    fn point_light(position: Vec3, cone: f32) -> SceneLight {
        SceneLight {
            colour: 0xff_0000,
            ambient: 0x00_80fe,
            dark: false,
            intensity: 1.0,
            // +Z (towards the light, back along the spot) is +Y: the spot shines down.
            rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            position,
            kind: SceneLightKind::Point {
                hot_spot: 5.0,
                fall_off: 10.0,
                cone,
                soft: cone * 2.0,
            },
        }
    }

    #[test]
    fn a_point_light_adds_half_its_ambient_and_fades_to_its_fall_off() {
        let lights = LevelLights::new(vec![point_light(Vec3::new(0.0, 3.0, 0.0), 7.0)]);
        let sh = lights.sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let up = evaluate(&sh, Vec3::Y);
        assert!(
            close(up, [1.0, 0x40 as f32 / 255.0, 0x7f as f32 / 255.0]),
            "{up:?}"
        );
        // Halfway between the hot spot and the fall-off: half the light, a quarter of the ambient.
        let lights = LevelLights::new(vec![point_light(Vec3::new(0.0, 7.5, 0.0), 7.0)]);
        let up = evaluate(
            &lights.sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY),
            Vec3::Y,
        );
        assert!((up[0] - 0.5).abs() < 0.01, "{up:?}");
        assert!((up[2] - 0x3f as f32 / 255.0).abs() < 0.01, "{up:?}");
        // Beyond the fall-off: nothing.
        let lights = LevelLights::new(vec![point_light(Vec3::new(0.0, 11.0, 0.0), 7.0)]);
        let sh = lights.sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        assert!(sh.iter().all(|c| *c == 0.0));
    }

    #[test]
    fn a_spot_lights_only_inside_its_cone() {
        let below = point_light(Vec3::new(0.0, 3.0, 0.0), 0.5);
        let up = evaluate(
            &LevelLights::new(vec![below]).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY),
            Vec3::Y,
        );
        assert!(up[0] > 0.99, "{up:?}");
        // To the side of the spot: only the ambient (no red).
        let beside = point_light(Vec3::new(3.0, 0.5, 0.0), 0.5);
        let sh = LevelLights::new(vec![beside]).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        assert!(sh[..9].iter().all(|c| c.abs() < 1e-6), "{sh:?}");
    }

    #[test]
    fn a_dark_light_multiplies_what_the_others_added() {
        let rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let mut dark = sun(rotation);
        dark.dark = true;
        dark.colour = 0x80_8080;
        dark.ambient = 0xff_ffff;
        // Given first, applied after the additive light.
        let lights = LevelLights::new(vec![dark, sun(rotation)]);
        let up = evaluate(
            &lights.sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY),
            Vec3::Y,
        );
        let half = 128.0 / 255.0;
        let want: [f32; 3] =
            std::array::from_fn(|i| (rgb(SUN_COLOUR)[i] + rgb(SUN_AMBIENT)[i]) * half);
        assert!(close(up, want), "{up:?} vs {want:?}");
    }

    #[test]
    fn a_shadow_map_leaves_a_tenth_of_the_light_in_full_shade() {
        let rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let mut light = sun(rotation);
        // An identity clip space: the model's centre (0, 0, 0) lands on the middle of a 2x2 map at depth 0.5.
        let mut matrix = [0f32; 16];
        for i in 0..4 {
            matrix[5 * i] = 1.0;
        }
        let map = |depth: u16| ShadowMap {
            width: 2,
            height: 2,
            matrix,
            depths: vec![depth; 4],
        };
        light.kind = SceneLightKind::Directional {
            min: Vec3::new(-500.0, -500.0, -1000.0),
            max: Vec3::new(500.0, 500.0, 500.0),
            shadow: Some(std::sync::Arc::new(map(1000))),
        };
        let shaded =
            LevelLights::new(vec![light.clone()]).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let up = evaluate(&shaded, Vec3::Y);
        // 10 % of the light (25 of 256 per byte), the ambient faded to nothing (0.1 + 1 - 0.2 = 0.9 of it).
        let want: [f32; 3] = std::array::from_fn(|i| {
            let byte = |c: u32, k: u32| ((((c >> (16 - 8 * i)) & 0xff) * k) >> 8) as f32 / 255.0;
            byte(SUN_COLOUR, 25) + byte(SUN_AMBIENT, 230)
        });
        assert!(close(up, want), "{up:?} vs {want:?}");
        if let SceneLightKind::Directional { shadow, .. } = &mut light.kind {
            *shadow = Some(std::sync::Arc::new(map(65535)));
        }
        let open = LevelLights::new(vec![light]).sh(Mat4::IDENTITY, unit_box(), Quat::IDENTITY);
        let up = evaluate(&open, Vec3::Y);
        let want: [f32; 3] = std::array::from_fn(|i| rgb(SUN_COLOUR)[i] + rgb(SUN_AMBIENT)[i]);
        assert!(close(up, want), "{up:?} vs {want:?}");
    }

    #[test]
    fn the_frame_turns_the_light_into_the_draws_space() {
        let rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let lights = LevelLights::new(vec![sun(rotation)]);
        // A camera looking straight down: the light (above) is behind it, along its +Z.
        let camera = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let sh = lights.sh(Mat4::IDENTITY, unit_box(), camera.inverse());
        let back = evaluate(&sh, Vec3::Z);
        let want: [f32; 3] = std::array::from_fn(|i| rgb(SUN_COLOUR)[i] + rgb(SUN_AMBIENT)[i]);
        assert!(close(back, want), "{back:?} vs {want:?}");
    }

    #[test]
    fn the_byte_colour_arithmetic_saturates_and_lerps_like_the_original() {
        assert_eq!(col_add(0xf0_1020, 0x20_1020), 0xff_2040);
        assert_eq!(col_mul(0xff_8000, 0xff_ffff), 0xff_8000);
        assert_eq!(col_mul(0x80_8080, 0x80_8080), 0x40_4040);
        assert_eq!(col_lerp(0, 0xff_ffff, 255), 0xff_ffff);
        assert_eq!(col_lerp(0xff_ffff, 0, 0), 0xff_ffff);
        assert_eq!(col_lerp(0, 0xff_ffff, 128), 0x7f_7f7f);
        assert_eq!(col_scale(0xff_8040, 0.5), 0x7f_4020);
        assert_eq!(col_scale(0xff_8040, 2.0), 0xff_ff80);
    }
}
