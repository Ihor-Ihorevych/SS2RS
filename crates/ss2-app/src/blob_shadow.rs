//! Blob shadows (roadmap T05-100): the soft dark disc the original lays on the ground under each moving thing.
//!
//! The engine's shadow quality is a number from 0 to 3. At 1, the default of the install's own safe-mode settings,
//! a shadow is not a picture of the thing's outline but a disc: a ray is cast from the top of the model's box centre
//! along the direction the lights around it shine, and where it meets the world (the level's collision) a round,
//! soft-edged image is laid on the surface, lying in its plane, as wide as the box's mean width. It **darkens**
//! what is under it (the engine's blend type 506, `dst x (1 - src)`) by the average light of the spot, so a thing in
//! a dim corner casts a faint shadow and one in the sun a strong one. How strong it is depends on how high the thing
//! is above the surface: it is faintest high up (nothing at four box heights) and strongest near the ground, and a
//! surface that faces away from "up" (a wall) gets less. Things whose box is smaller than a share of the screen's
//! width are given no shadow, and those barely over it a fading one. The values (the screen shares 0.05 and 0.1, the
//! heights 0.75 and 4, the lift 0.01) are read from the engine's own code and settings screen.
//!
//! What casts one (T05-101): what the original's own code turns the dynamic shadow on for: every puppet and corpse,
//! the weapon pickups (the other items and the projectiles leave it off; debris asks only when a game parameter that is
//! 0 in every level file says so), and the props and static models whose record's shadow setting is 1 (0 is the shadow
//! baked into the lightmaps, 2 is none; the roadmap line first took 2 for the dynamic one). Static models are not
//! given the setting by the level's own record (T05-102: [`static_casters`], read once as the level loads; 8 in the
//! first level, none in the second).
//!
//! Stand-ins: the corners of a disc are each brought down to the surface under them (the original lays one flat
//! square in the plane of the surface it hit, which floats on one side of a slope or kerb); a turning pickup casts from
//! its resting box; the disc's picture is ours (a flat core with a soft rim; the original's is a texture of the engine's);
//! the box of an animated puppet is its model's box in its idle pose, where the engine's follows the animation; the
//! quality level 2 (the disc projected on the world's surfaces) is not drawn.
//!
//! Above the low setting a puppet has its outline for a shadow (T04-011, [`crate::outline_shadow`]); the disc is what
//! everything else has, and the puppets for which there is no room.
//!
//! Drawing: the discs are quads of the particle pass (blend type 506 is one of its modes), so they are depth tested
//! against the world and never written to depth, like everything blended. On a target that blends in linear values
//! the colour is corrected so that the ground darkens by the same share the original's stored-value blend gave.

use std::collections::HashMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_render::{Renderer, TextureHandle};
use ss2_render_api::particles::{ParticleBlend, ParticleVertex};
use ss2_render_api::scene_data::{TexelFormat, TextureData};
use ss2_render_api::{Aabb, Camera, Projection};
use ss2_sim::EntityId;

use crate::outline_shadow::{self, Pose, Style};
use crate::projectile_render::GlowRun;

/// A character whose shadow can have its outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Character {
    /// A living puppet or a corpse.
    Puppet(EntityId),
    /// A player's body: this machine's own is 0, the other players' follow.
    Player(usize),
}

/// A thing that casts a blob shadow: its model-to-world matrix and its model's own box.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caster {
    pub(crate) transform: Mat4,
    pub(crate) bounds: Aabb,
    /// The character it is, when it can have an outline for a shadow.
    pub(crate) character: Option<Character>,
}

/// The casters among the level's own static models (T05-102): the placements whose record's shadow setting is 1
/// ([`ss2_world::scene::Instance::casts_shadow`]), each with its model's box. They are placed once as the level
/// loads, so this is read once, not every frame.
pub(crate) fn static_casters(scene: &ss2_world::scene::LevelScene) -> Vec<Caster> {
    scene
        .instances
        .iter()
        .filter(|i| i.casts_shadow)
        .filter_map(|i| {
            let model = scene.models.get(i.model as usize)?;
            let bounds = Aabb::from_points(model.parts.iter().flat_map(|part| {
                part.mesh
                    .vertices
                    .iter()
                    .map(|v| Vec3::from_array(v.position))
            }))
            .filter(|b| b.min.is_finite() && b.max.is_finite())?;
            Some(Caster {
                transform: i.transform.matrix(),
                bounds,
                character: None,
            })
        })
        .collect()
}

/// The share of the screen's width below which a thing casts no shadow (the settings screen's level-1 value).
const CULL_SIZE: f32 = 0.05;
/// The share from which a shadow is as strong as the light makes it; between the two it fades in.
const FADE_SIZE: f32 = 0.1;
/// The most outline shadows at once.
const MAX_OUTLINES: usize = 64;
/// How far the ray reaches, in box heights.
const REACH: f32 = 4.0;
/// Below this height above the surface (in box heights) the shadow fades out towards the surface itself.
const NEAR: f32 = 0.75;
/// How far the disc is lifted off the surface so that it is not lost in it.
const LIFT: f32 = 0.02;

/// The light around a caster: the unit direction towards it and its colour in stored values 0 to 1.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Light {
    pub(crate) towards: Vec3,
    pub(crate) colour: [f32; 3],
}

/// What a ray cast through the world found: how far along it, and the unit normal of the surface.
pub(crate) type Ground<'a> = dyn Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)> + 'a;

/// The ground of `world`: the nearest surface of its static part along a ray (moving colliders, the casters' own
/// bodies among them, are not the ground).
pub(crate) fn ground_in(
    world: &dyn SpatialQuery,
) -> impl Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)> + '_ {
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    move |origin, direction, reach| {
        let ray = Ray::new(origin, direction)?;
        let hit = world.raycast(&ray, reach, &filter)?;
        (!hit.started_overlapping).then_some((hit.distance, hit.normal))
    }
}

/// One shadow: the disc's four corners and the colour the ground is darkened by (stored values, 0 to 255).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Blob {
    pub(crate) corners: [Vec3; 4],
    pub(crate) colour: [u8; 3],
}

/// How much of the screen's width a thing of size `diagonal` at `depth` takes (the engine's own cut-off measure).
fn screen_share(diagonal: f32, depth: f32, camera: &Camera, aspect: f32) -> f32 {
    let Projection::Perspective { fov_y, .. } = camera.projection else {
        return 0.0;
    };
    0.5 * diagonal / (depth * (fov_y * 0.5).tan() * aspect)
}

/// How much of the screen's width `caster` takes; `None` behind the camera.
fn share_of(caster: &Caster, camera: &Camera, aspect: f32) -> Option<f32> {
    let size = (caster.bounds.max - caster.bounds.min) * scales(caster.transform);
    let centre = caster
        .transform
        .transform_point3((caster.bounds.min + caster.bounds.max) * 0.5);
    let depth = (centre - camera.position).dot(camera.forward());
    (depth > 0.01).then(|| screen_share(size.length(), depth, camera, aspect))
}

/// The scale of a matrix along each model axis.
fn scales(m: Mat4) -> Vec3 {
    Vec3::new(
        m.x_axis.truncate().length(),
        m.y_axis.truncate().length(),
        m.z_axis.truncate().length(),
    )
}

/// Where the light throws the disc of a caster, whoever looks at it.
#[derive(Clone, Copy, Debug)]
struct Fallen {
    /// Its middle on the surface, and the surface's unit normal.
    hit: Vec3,
    normal: Vec3,
    /// How strong it is there, 0 to 1.
    strength: f32,
}

/// [`Fallen`] and the disc's corners, worked out when they are first asked for.
#[derive(Default)]
struct Landing {
    /// `Some(None)`: on nothing.
    fallen: Option<Option<Fallen>>,
    corners: Option<[Vec3; 4]>,
    /// Whether it was asked for since the last [`Landings::forget_unused`].
    used: bool,
}

/// The landings of the last frame's casters (T03-104): a caster that stands still, as nearly all the things of a level
/// do, throws its shadow where it did, so the ray down and one for every corner are not cast again.
#[derive(Default)]
struct Landings {
    /// The caster's matrix, its box and the direction towards the light, bit by bit.
    held: HashMap<[u32; 25], Landing>,
    /// The state of the ground they lie on.
    ground: u64,
}

impl Landings {
    /// Take them all back if the ground is another than `ground`.
    fn on(&mut self, ground: u64) {
        if self.ground != ground {
            self.held.clear();
            self.ground = ground;
        }
    }

    fn of(&mut self, caster: &Caster, towards: Vec3) -> &mut Landing {
        let mut key = [0; 25];
        let numbers = (caster.transform.to_cols_array().into_iter())
            .chain(caster.bounds.min.to_array())
            .chain(caster.bounds.max.to_array())
            .chain(towards.to_array());
        for (bits, number) in key.iter_mut().zip(numbers) {
            *bits = number.to_bits();
        }
        let landing = self.held.entry(key).or_default();
        landing.used = true;
        landing
    }

    fn forget_unused(&mut self) {
        self.held.retain(|_, l| std::mem::take(&mut l.used));
    }
}

/// Where the disc of `caster`, whose box is `size` in the world with its middle at `centre`, falls. `ground` casts the
/// ray.
fn fall(size: Vec3, centre: Vec3, towards: Vec3, ground: &Ground<'_>) -> Option<Fallen> {
    let height = size.y;
    let direction = -towards.try_normalize()?;
    let origin = centre + Vec3::Y * (height * 0.5);
    let (distance, normal) = ground(origin, direction, height * REACH)?;
    let normal = normal.try_normalize()?;
    let hit = origin + direction * distance;
    let above = origin.y - hit.y;
    let ramp = if above > height * NEAR {
        1.0 - above / (height * REACH)
    } else {
        above / (height * NEAR)
    };
    Some(Fallen {
        hit,
        normal,
        strength: (ramp * normal.y).clamp(0.0, 1.0),
    })
}

/// The shadow of `caster` seen by `camera` (of the window's `aspect`), if it has one. `ground` casts the rays that
/// `landing` does not know the answers of.
fn blob(
    caster: &Caster,
    light: Light,
    landing: &mut Landing,
    ground: &Ground<'_>,
    camera: &Camera,
    aspect: f32,
) -> Option<Blob> {
    let scale = scales(caster.transform);
    let size = (caster.bounds.max - caster.bounds.min) * scale;
    let height = size.y;
    if !(height.is_finite() && height > 1e-4) || !(size.x > 0.0 || size.z > 0.0) {
        return None;
    }
    let centre = caster
        .transform
        .transform_point3((caster.bounds.min + caster.bounds.max) * 0.5);
    let depth = (centre - camera.position).dot(camera.forward());
    if depth <= 0.01 {
        return None;
    }
    let share = screen_share(size.length(), depth, camera, aspect);
    if share < CULL_SIZE {
        return None;
    }
    let fade = if share < FADE_SIZE {
        (share - CULL_SIZE) / (FADE_SIZE - CULL_SIZE)
    } else {
        1.0
    };
    let Fallen {
        hit,
        normal,
        strength,
    } = (*landing
        .fallen
        .get_or_insert_with(|| fall(size, centre, light.towards, ground)))?;
    let amount = light.colour.map(|c| (c * fade * strength).clamp(0.0, 1.0));
    let colour = amount.map(|a| (a * 255.0).round() as u8);
    // The engine draws nothing when the colour's grey is under two of 255.
    let grey =
        (u32::from(colour[0]) * 72 + u32::from(colour[1]) * 152 + u32::from(colour[2]) * 33) / 257;
    if grey < 2 {
        return None;
    }
    let corners = *landing.corners.get_or_insert_with(|| {
        let width = (size.x + size.z) * 0.5;
        disc_corners(hit, normal, width, ground)
    });
    Some(Blob { corners, colour })
}

/// The corners of a disc of `width` that lies at `hit` on a surface.
fn disc_corners(hit: Vec3, normal: Vec3, width: f32, ground: &Ground<'_>) -> [Vec3; 4] {
    let helper = if normal.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let a = normal.cross(helper).normalize() * (width * 0.5);
    let b = normal.cross(a).normalize() * (width * 0.5);
    let at = hit + normal * LIFT;
    [at - a - b, at - a + b, at + a + b, at + a - b]
        .map(|corner| settle(corner, normal, width * 0.5, ground))
}

/// `corner` of a disc lying in the plane of the surface `normal`, brought down to the surface under it: the disc is
/// as wide as a person, so on a slope or a kerb its flat plane would float over the ground on one side and dig in
/// on the other. A ray along the normal from `reach` above the corner finds the surface there; a corner with no
/// surface of nearly the same facing under it (an edge, a wall) stays where it is.
fn settle(corner: Vec3, normal: Vec3, reach: f32, ground: &Ground<'_>) -> Vec3 {
    let origin = corner + normal * reach;
    let Some((distance, under)) = ground(origin, -normal, reach * 2.0) else {
        return corner;
    };
    match under.try_normalize() {
        Some(under) if under.dot(normal) > 0.8 => origin - normal * distance + under * LIFT,
        _ => corner,
    }
}

/// The byte of the vertex colour that makes the particle pass darken by `amount` (0 to 1, as the original's
/// stored-value blend does). The pass doubles texture times vertex colour, so the byte is half the value; a
/// target that blends in linear values is given the value that darkens the same share there.
pub(crate) fn vertex_byte(amount: u8, srgb: bool) -> u8 {
    let c = f32::from(amount) / 255.0;
    let value = if srgb {
        // The pass hands the target `srgb_to_linear(value)`: it must equal the linear share that matches a
        // multiplication of the stored values by `1 - c`.
        let share = 1.0 - (1.0 - c).powf(2.2);
        linear_to_srgb(share)
    } else {
        c
    };
    ((value * 0.5).clamp(0.0, 0.5) * 255.0).round() as u8
}

/// [`vertex_byte`] of every amount, worked out once.
pub(crate) fn vertex_bytes(srgb: bool) -> &'static [u8; 256] {
    static BYTES: std::sync::LazyLock<[[u8; 256]; 2]> = std::sync::LazyLock::new(|| {
        [false, true].map(|srgb| std::array::from_fn(|amount| vertex_byte(amount as u8, srgb)))
    });
    &BYTES[usize::from(srgb)]
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The six vertices (two triangles) of a blob's disc.
pub(crate) fn vertices(blob: &Blob, srgb: bool) -> [ParticleVertex; 6] {
    let [r, g, b] = blob.colour.map(|c| vertex_byte(c, srgb));
    let uv = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
    [0usize, 1, 2, 0, 2, 3].map(|i| ParticleVertex {
        position: blob.corners[i].to_array(),
        uv: uv[i],
        color: [r, g, b, 255],
    })
}

/// The disc's picture: a flat core with a soft rim, as bright (full darkening) at the middle as the light makes it.
pub(crate) fn disc_texture() -> TextureData {
    const SIDE: u32 = 64;
    let mut texels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let dx = (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let dy = (y as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let d = (dx * dx + dy * dy).sqrt();
            // 1 up to 0.35 of the radius, 0 at the rim, smooth between.
            let t = ((1.0 - d) / 0.65).clamp(0.0, 1.0);
            let v = (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8;
            texels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    TextureData {
        width: SIDE,
        height: SIDE,
        format: TexelFormat::Rgba8,
        mips: vec![texels],
        cube: false,
        repeat_u: false,
        repeat_v: false,
        border: false,
    }
}

/// What the outline shadows need: how they are drawn, the level they fall on and how each character is posed now.
pub(crate) struct Outlines<'a> {
    pub(crate) style: Style,
    pub(crate) world: &'a QueryWorld,
    pub(crate) pose: &'a dyn Fn(Character) -> Option<Pose>,
}

/// The shadows of the puppets among `casters` that have an outline, largest on the screen first, and the indices of
/// those casters.
fn outline_run(
    renderer: &mut Renderer,
    casters: &[Caster],
    outlines: &Outlines<'_>,
    camera: &Camera,
    aspect: f32,
) -> (Option<GlowRun>, Vec<usize>) {
    let style = &outlines.style;
    let mut seen: Vec<(f32, usize, Character)> = casters
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let share = share_of(c, camera, aspect)?;
            (share >= style.cull).then_some((share, i, c.character?))
        })
        .collect();
    seen.sort_by(|a, b| b.0.total_cmp(&a.0));
    seen.truncate(MAX_OUTLINES);
    let mut casts = Vec::new();
    let mut whose = Vec::new();
    for (share, i, id) in seen {
        let caster = &casters[i];
        let Some((direction, colour)) = renderer.average_light(caster.transform, caster.bounds)
        else {
            continue;
        };
        let light = Light {
            towards: Vec3::from(direction),
            colour,
        };
        let fade = if share < style.fade {
            (share - style.cull) / (style.fade - style.cull)
        } else {
            1.0
        };
        if let Some(cast) =
            (outlines.pose)(id).and_then(|p| outline_shadow::cast(p, light, fade, style))
        {
            casts.push(cast);
            whose.push(i);
        }
    }
    let wanted: Vec<_> = casts.iter().map(|c| c.outline.clone()).collect();
    let atlas = match renderer.draw_outlines(style.side, &wanted) {
        Ok(Some(atlas)) => atlas,
        Ok(None) => return (None, Vec::new()),
        Err(e) => {
            tracing::debug!(error = %e, "outline shadows not drawn");
            return (None, Vec::new());
        }
    };
    whose.truncate((atlas.tiles * atlas.tiles) as usize);
    let srgb = renderer.target_is_srgb();
    let mut vertices = Vec::new();
    for ((tile, cast), _) in (0u32..).zip(&casts).zip(&whose) {
        outline_shadow::project(
            &cast.view,
            &outline_shadow::surfaces(outlines.world, &cast.view),
            cast.colour,
            (tile, atlas.tiles),
            camera.position,
            srgb,
            &mut vertices,
        );
    }
    let run = (!vertices.is_empty()).then_some(GlowRun {
        tiled: false,
        texture: Some(atlas.texture),
        blend: ParticleBlend::Darken,
        vertices,
    });
    (run, whose)
}

/// The blob shadows of the level being played.
#[derive(Default)]
pub(crate) struct BlobShadows {
    /// The disc's texture and the renderer's world generation it belongs to.
    texture: Option<(u64, Option<TextureHandle>)>,
    landings: Landings,
}

impl BlobShadows {
    /// The shadows of `casters` for the particle pass: `ground` casts a ray into the level's collision. The puppets have
    /// their outline when `outlines` is given, everything else the disc.
    pub(crate) fn runs(
        &mut self,
        renderer: &mut Renderer,
        casters: &[Caster],
        (ground, ground_state): (&Ground<'_>, u64),
        camera: &Camera,
        aspect: f32,
        outlines: Option<&Outlines<'_>>,
    ) -> Vec<GlowRun> {
        if casters.is_empty() {
            return Vec::new();
        }
        let generation = renderer.world_generation();
        if self.texture.is_none_or(|(g, _)| g != generation) {
            let handle = renderer
                .create_texture(&disc_texture())
                .map_err(|e| tracing::warn!(error = %e, "the blob shadow's disc not uploaded"))
                .ok();
            self.texture = Some((generation, handle));
        }
        let Some((_, Some(texture))) = self.texture else {
            return Vec::new();
        };
        let srgb = renderer.target_is_srgb();
        let (outlined, drawn) = outlines.map_or_else(Default::default, |o| {
            outline_run(renderer, casters, o, camera, aspect)
        });
        let mut runs: Vec<GlowRun> = outlined.into_iter().collect();
        let mut quads = Vec::new();
        self.landings.on(ground_state);
        for (i, caster) in casters.iter().enumerate() {
            if drawn.contains(&i) {
                continue;
            }
            // Before its light is worked out, which goes over the level's lights: most casters are behind the view or
            // too far away for a shadow.
            if !share_of(caster, camera, aspect).is_some_and(|share| share >= CULL_SIZE) {
                continue;
            }
            let Some((direction, colour)) = renderer.average_light(caster.transform, caster.bounds)
            else {
                continue;
            };
            let light = Light {
                towards: Vec3::from(direction),
                colour,
            };
            let landing = self.landings.of(caster, light.towards);
            if let Some(shadow) = blob(caster, light, landing, ground, camera, aspect) {
                quads.extend(vertices(&shadow, srgb));
            }
        }
        self.landings.forget_unused();
        if !quads.is_empty() {
            runs.push(GlowRun {
                tiled: false,
                texture: Some(texture),
                blend: ParticleBlend::Darken,
                vertices: quads,
            });
        }
        runs
    }
}

#[cfg(test)]
#[path = "blob_shadow_tests.rs"]
mod tests;
