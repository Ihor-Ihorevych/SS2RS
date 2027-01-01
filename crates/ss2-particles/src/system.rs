//! Every running effect of a level, the particle budget, and the frame of quads to draw.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::pfx::{CloudsEffect, Effect, ParticleEffect, ParticleKind, ParticleTexture};
use ss2_render_api::particles::{ParticleBlend, ParticleFrame};
use ss2_render_api::transparency::{BlendMode, DrawItem, sort_draws};
use ss2_render_api::{Camera, RenderId};

use crate::effect::{RenderOrder, Shape};
use crate::sim::{Budget, Collider, EffectInstance, Owner, Particle, shape_of};

/// The limits of a [`ParticleSystem`] (chosen; the original has a per-emitter count only for effects that play once and
/// a global quality bias, no hard budget).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemConfig {
    /// The most particles alive at once across every effect; emission beyond it is dropped (counted, not made).
    pub budget: usize,
    /// The most particles alive at once in one emitter.
    pub per_emitter_cap: usize,
}

impl Default for SystemConfig {
    fn default() -> Self {
        Self {
            budget: 20_000,
            per_emitter_cap: 4_096,
        }
    }
}

/// A running effect of a [`ParticleSystem`]. A removed effect's handle is refused, even after its slot is reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectHandle {
    index: u32,
    generation: u32,
}

struct Entry {
    instance: EffectInstance,
    owner: Owner,
    /// One texture key per particle effect ([`ParticleSystem::textures`]).
    textures: Vec<Option<u32>>,
    /// The same for the second texture of a clouds effect, its shafts of light.
    shaft_textures: Vec<Option<u32>>,
    /// Removed by itself once it is [`EffectInstance::finished`].
    auto_remove: bool,
    /// How opaque it is drawn, 1 as authored.
    opacity: f32,
    /// Left out of the frames built; it is stepped as ever.
    hidden: bool,
    /// Where it is seen from in place of the camera, for one in the sky's own scene ([`ParticleSystem::set_in_sky`]).
    sky_viewer: Option<Vec3>,
}

struct Slot {
    generation: u32,
    entry: Option<Entry>,
}

/// What [`ParticleSystem::update`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateStats {
    /// Effects that were moved (in range of the camera).
    pub stepped: usize,
    /// Effects removed because they were done.
    pub removed: usize,
    /// Particles alive after the update.
    pub live: usize,
}

/// Every running effect, stepped together on one clock.
pub struct ParticleSystem {
    config: SystemConfig,
    now: f64,
    slots: Vec<Slot>,
    free: Vec<u32>,
    textures: Vec<String>,
    texture_keys: BTreeMap<String, u32>,
    live: usize,
    draws: Vec<DrawItem>,
    draw_refs: Vec<(u32, u16)>,
    order: Vec<u32>,
    density: f32,
    bias: f32,
}

impl ParticleSystem {
    /// An empty system.
    pub fn new(config: SystemConfig) -> Self {
        Self {
            config,
            now: 0.0,
            slots: Vec::new(),
            free: Vec::new(),
            textures: Vec::new(),
            texture_keys: BTreeMap::new(),
            live: 0,
            draws: Vec::new(),
            draw_refs: Vec::new(),
            order: Vec::new(),
            density: 1.0,
            bias: 1.0,
        }
    }

    /// Make only this share of the particles (0 to 1; 1, the default, all of them): the particle density option. Takes effect from the next update.
    pub fn set_density(&mut self, density: f32) {
        self.density = if density.is_finite() {
            density.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// The original's particle amount, `efx_fParticleBias` of its options file: how many times the authored number of particles
    /// its emitters make (the rate, and the count of an effect that plays once). Kept in 0.1 to 10 as the original keeps it; 1,
    /// the default, for a value that is not a number. Takes effect from the next update.
    pub fn set_bias(&mut self, bias: f32) {
        self.bias = if bias.is_finite() {
            bias.clamp(0.1, 10.0)
        } else {
            1.0
        };
    }

    /// The share of particles made.
    pub fn density(&self) -> f32 {
        self.density
    }

    /// The system's clock (seconds of [`ParticleSystem::update`] so far).
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The limits.
    pub fn config(&self) -> SystemConfig {
        self.config
    }

    /// The textures the effects use, by key (the key is the index): the `.tex` paths as the effect files name them.
    pub fn textures(&self) -> &[String] {
        &self.textures
    }

    /// How many particles are alive.
    pub fn live_particles(&self) -> usize {
        self.live
    }

    /// How many effects there are (running or not).
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.entry.is_some()).count()
    }

    /// Whether there is no effect.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn texture_key(&mut self, t: &ParticleTexture) -> Option<u32> {
        let path = t.texture.as_deref()?;
        let lower = path.to_ascii_lowercase();
        if let Some(&k) = self.texture_keys.get(&lower) {
            return Some(k);
        }
        let k = self.textures.len() as u32;
        self.textures.push(path.to_string());
        self.texture_keys.insert(lower, k);
        Some(k)
    }

    /// Add an instance of `effect` for `owner` at `stretch` (1 as authored), its random numbers from `seed`; `start`
    /// starts it at once; `auto_remove` removes it by itself once it is done (a one-shot effect).
    pub fn spawn(
        &mut self,
        effect: Arc<Effect>,
        owner: Owner,
        stretch: f32,
        seed: u64,
        start: bool,
        auto_remove: bool,
    ) -> EffectHandle {
        let textures = effect
            .particle_effects
            .iter()
            .map(|p| self.texture_key(&p.texture))
            .collect();
        let shaft_textures = effect
            .particle_effects
            .iter()
            .map(|p| shafts_of(p).and_then(|c| self.texture_key(&c.texture)))
            .collect();
        let mut instance = EffectInstance::new(effect, stretch, seed, self.config.per_emitter_cap);
        if start {
            instance.start(self.now);
        }
        let entry = Entry {
            instance,
            owner,
            textures,
            shaft_textures,
            auto_remove,
            opacity: 1.0,
            hidden: false,
            sky_viewer: None,
        };
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.entry = Some(entry);
            EffectHandle {
                index,
                generation: slot.generation,
            }
        } else {
            self.slots.push(Slot {
                generation: 0,
                entry: Some(entry),
            });
            EffectHandle {
                index: self.slots.len() as u32 - 1,
                generation: 0,
            }
        }
    }

    fn entry_mut(&mut self, h: EffectHandle) -> Option<&mut Entry> {
        let slot = self.slots.get_mut(h.index as usize)?;
        if slot.generation != h.generation {
            return None;
        }
        slot.entry.as_mut()
    }

    /// The instance behind `h`, if it still exists.
    pub fn instance(&self, h: EffectHandle) -> Option<&EffectInstance> {
        let slot = self.slots.get(h.index as usize)?;
        if slot.generation != h.generation {
            return None;
        }
        slot.entry.as_ref().map(|e| &e.instance)
    }

    /// Move `h` with its owner.
    pub fn set_owner(&mut self, h: EffectHandle, owner: Owner) {
        if let Some(e) = self.entry_mut(h) {
            e.owner = owner;
        }
    }

    /// Draw `h` with this share of its opacity (0 to 1; 1 as authored).
    pub fn set_opacity(&mut self, h: EffectHandle, opacity: f32) {
        if let Some(e) = self.entry_mut(h) {
            e.opacity = opacity.clamp(0.0, 1.0);
        }
    }

    /// Leave `h` out of the frames built, or draw it again. It goes on living: only the picture changes.
    pub fn set_hidden(&mut self, h: EffectHandle, hidden: bool) {
        if let Some(e) = self.entry_mut(h) {
            e.hidden = hidden;
        }
    }

    /// Make `h` part of the sky, seen from `viewer` wherever the camera is: its distance counts from there, and it is in
    /// [`Self::build_sky_frame`] and no longer in [`Self::build_frame`].
    pub fn set_in_sky(&mut self, h: EffectHandle, viewer: Vec3) {
        if let Some(e) = self.entry_mut(h) {
            e.sky_viewer = Some(viewer);
        }
    }

    /// Start `h` (again).
    pub fn start(&mut self, h: EffectHandle) {
        let now = self.now;
        if let Some(e) = self.entry_mut(h) {
            e.instance.start(now);
        }
    }

    /// Stop `h` at once (its particles go).
    pub fn stop(&mut self, h: EffectHandle) {
        if let Some(e) = self.entry_mut(h) {
            e.instance.stop();
        }
    }

    /// Let `h` emit or not.
    pub fn set_emitting(&mut self, h: EffectHandle, on: bool) {
        if let Some(e) = self.entry_mut(h) {
            e.instance.set_emitting(on);
        }
    }

    /// Stop emitting and remove `h` once its particles have died out.
    pub fn terminate(&mut self, h: EffectHandle) {
        if let Some(e) = self.entry_mut(h) {
            e.instance.set_emitting(false);
            e.auto_remove = true;
        }
    }

    /// Remove `h` now.
    pub fn remove(&mut self, h: EffectHandle) {
        if self.entry_mut(h).is_some() {
            let slot = &mut self.slots[h.index as usize];
            slot.entry = None;
            slot.generation = slot.generation.wrapping_add(1);
            self.free.push(h.index);
        }
    }

    /// Remove every effect.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.free.clear();
        self.live = 0;
    }

    /// Advance the clock by `dt` seconds and step every effect for a camera at `camera`.
    pub fn update(&mut self, dt: f32, camera: Vec3) -> UpdateStats {
        self.update_in(dt, camera, None)
    }

    /// [`Self::update`] in a world the particles of the effects that ask for it bounce on.
    pub fn update_in(
        &mut self,
        dt: f32,
        camera: Vec3,
        world: Option<&dyn Collider>,
    ) -> UpdateStats {
        let mut stats = UpdateStats::default();
        if dt.is_finite() && dt > 0.0 {
            self.now += f64::from(dt);
        }
        let mut budget = Budget {
            remaining: self.config.budget.saturating_sub(self.live),
            density: self.density,
            bias: self.bias,
        };
        let now = self.now;
        let mut live = 0;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(entry) = &mut slot.entry else {
                continue;
            };
            let seen_from = entry.sky_viewer.unwrap_or(camera);
            if entry
                .instance
                .step_in(now, &entry.owner, seen_from, &mut budget, world)
            {
                stats.stepped += 1;
            }
            if entry.auto_remove && entry.instance.finished() {
                slot.entry = None;
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(index as u32);
                stats.removed += 1;
                continue;
            }
            live += entry.instance.live_particles();
        }
        self.live = live;
        stats.live = live;
        stats
    }

    /// Fill `out` with this frame's quads as `camera` sees them: effects ordered by the draw sort (blended ones farthest
    /// first, [`sort_draws`]) by the distance of each effect's own origin, each effect's emitters in the order its file lists
    /// them, each emitter's particles in its own render order. The texture of a batch is a key of
    /// [`ParticleSystem::textures`].
    ///
    /// The original draws an effect as one thing: it sorts the effects, and an effect draws its emitters one after the
    /// other as it lists them. Sorting the emitters by where their particles are, as this did before T04-158, made a
    /// fire's flame and its smoke change places from one frame to the next wherever their middles were nearly as far
    /// from the camera as each other (the smoke covered the flame in one frame and lay behind it in the next).
    pub fn build_frame(&mut self, camera: &Camera, out: &mut ParticleFrame<u32>) {
        self.build(camera, false, out);
    }

    /// [`Self::build_frame`] of the effects in the sky ([`Self::set_in_sky`]), as `camera` sees them, which stands where
    /// the sky is seen from and looks where the player does.
    pub fn build_sky_frame(&mut self, camera: &Camera, out: &mut ParticleFrame<u32>) {
        self.build(camera, true, out);
    }

    fn build(&mut self, camera: &Camera, in_sky: bool, out: &mut ParticleFrame<u32>) {
        out.clear();
        self.draws.clear();
        self.draw_refs.clear();
        let forward = camera.forward();
        for (si, slot) in self.slots.iter().enumerate() {
            let Some(entry) = &slot.entry else { continue };
            if entry.hidden || entry.sky_viewer.is_some() != in_sky {
                continue;
            }
            let drawn = entry
                .instance
                .emitters()
                .iter()
                .any(|em| em.stepped && !(em.particles.is_empty() && em.shafts.is_empty()));
            if !drawn {
                continue;
            }
            let id = self.draw_refs.len();
            self.draw_refs.push((si as u32, 0));
            self.draws.push(DrawItem::new(
                RenderId(id as u64),
                BlendMode::Alpha,
                0,
                (entry.owner.placement.position - camera.position).dot(forward),
            ));
        }
        sort_draws(&mut self.draws);
        let view = View::new(camera);
        for d in &self.draws {
            let (si, _) = self.draw_refs[d.id.0 as usize];
            let Some(entry) = &self.slots[si as usize].entry else {
                continue;
            };
            for (ei, em) in entry.instance.emitters().iter().enumerate() {
                if !em.stepped {
                    continue;
                }
                if !em.particles.is_empty() {
                    push_emitter(out, &mut self.order, &view, self.now, entry, ei);
                }
                if !em.shafts.is_empty() {
                    push_shafts(out, entry, ei);
                }
            }
        }
    }
}

struct View {
    position: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
}

impl View {
    fn new(c: &Camera) -> Self {
        Self {
            position: c.position,
            right: c.right(),
            up: c.up(),
            forward: c.forward(),
        }
    }
}

/// The atlas frame of a particle `age` seconds old with random number `rand` (the engine's rule: `.4` is seconds per
/// frame, `.5` starts each particle at a random frame; with no rate the frame is fixed, random or the first; the
/// roundings are to nearest, ties to even, like the FPU's).
pub fn atlas_frame(t: &ParticleTexture, age: f32, rand: f32) -> u32 {
    let n = t.columns.max(1) * t.rows.max(1);
    if n <= 1 {
        return 0;
    }
    let random_start = (n as f32 * rand - 0.5).round_ties_even().max(0.0);
    if t.animation_rate != 0.0 {
        let mut a = age.max(0.0);
        if t.flag {
            a += random_start * t.animation_rate;
        }
        ((a / t.animation_rate - 0.5).round_ties_even() as i64).rem_euclid(i64::from(n)) as u32
    } else if t.flag {
        (random_start as u32).min(n - 1)
    } else {
        0
    }
}

/// The texture rectangle `[u0, v0, u1, v1]` of atlas frame `frame` (frames left to right, then top to bottom).
pub fn atlas_rect(t: &ParticleTexture, frame: u32) -> [f32; 4] {
    let (cols, rows) = (t.columns.max(1), t.rows.max(1));
    let (c, r) = (frame % cols, (frame / cols) % rows);
    let (w, h) = (1.0 / cols as f32, 1.0 / rows as f32);
    [
        c as f32 * w,
        r as f32 * h,
        (c + 1) as f32 * w,
        (r + 1) as f32 * h,
    ]
}

fn to_u8(c: [f32; 4], fade: [f32; 4]) -> [u8; 4] {
    std::array::from_fn(|i| ((c[i] * fade[i]).clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Add the particles of emitter `ei` of `entry`.
fn push_emitter(
    out: &mut ParticleFrame<u32>,
    order: &mut Vec<u32>,
    view: &View,
    now: f64,
    entry: &Entry,
    ei: usize,
) {
    let pe = &entry.instance.effect().particle_effects[ei];
    let em = &entry.instance.emitters()[ei];
    let texture = entry.textures[ei].as_ref();
    let (shape, machine) = match &pe.kind {
        ParticleKind::Machine(m) => (shape_of(m), Some(m.as_ref())),
        ParticleKind::Atomic(_) => (Shape::Billboard, None),
        ParticleKind::Clouds(_) => (Shape::Oriented, None),
    };
    let blend = ParticleBlend::from_gfu(pe.rendering.blend);
    let ps = &em.particles;
    order.clear();
    order.extend(0..ps.len() as u32);
    match RenderOrder::from_raw(pe.rendering.render_order) {
        RenderOrder::NewestFirst => order.reverse(),
        RenderOrder::BackToFront => {
            let depth = |i: &u32| (ps[*i as usize].position - view.position).dot(view.forward);
            order.sort_by(|a, b| depth(b).total_cmp(&depth(a)).then(a.cmp(b)));
        }
        RenderOrder::Unordered | RenderOrder::OldestFirst => {}
    }
    let mut prev_edge: Option<(Vec3, Vec3)> = None;
    if shape == Shape::Trail && machine.is_some_and(|m| m.member_6) {
        // The trail starts at the emitter, its edge across the emitter's own side axis.
        if let Some(first) = order.first().map(|&i| &ps[i as usize]) {
            let side = em.origin.rotation * Vec3::X * (first.size * em.size_fade * 0.5);
            prev_edge = Some((em.origin.position + side, em.origin.position - side));
        }
    }
    for &i in order.iter() {
        let p = &ps[i as usize];
        let size = p.size * em.size_fade;
        let [r, g, b, a] = em.color_fade;
        let color = to_u8(p.color, [r, g, b, a * entry.opacity]);
        let frame = p
            .frame
            .unwrap_or_else(|| atlas_frame(&pe.texture, p.age(now), p.rand));
        let uv = atlas_rect(&pe.texture, frame);
        let h = size * 0.5;
        let corners = match shape {
            Shape::Billboard => {
                let (s, c) = p.angle.sin_cos();
                let a = (view.right * c + view.up * s) * h;
                let b = (view.up * c - view.right * s) * h;
                quad(p.position, a, b)
            }
            Shape::Line => {
                let (stretch, ratio) =
                    machine.map_or((0.0, 0.0), |m| (m.collision.member_3, m.member_4));
                let length = (stretch * p.speed + 1.0) * size;
                let tail = p.position - p.direction * length;
                let width = if ratio != 0.0 { size / ratio } else { size };
                let across = p.direction.cross(view.position - p.position);
                let w = across.normalize_or(view.right) * (width * 0.5);
                [
                    (tail + w).to_array(),
                    (tail - w).to_array(),
                    (p.position - w).to_array(),
                    (p.position + w).to_array(),
                ]
            }
            Shape::Oriented | Shape::Trail => {
                let (side, up) = particle_axes(p);
                if shape == Shape::Oriented {
                    quad(p.position, side * h, up * h)
                } else {
                    let edge = (p.position + side * h, p.position - side * h);
                    let Some(prev) = prev_edge.replace(edge) else {
                        continue;
                    };
                    [
                        prev.0.to_array(),
                        prev.1.to_array(),
                        edge.1.to_array(),
                        edge.0.to_array(),
                    ]
                }
            }
        };
        out.push_quad(texture, blend, corners, uv, color);
    }
}

/// The clouds effect `pe` is, if light falls through it in shafts.
pub fn shafts_of(pe: &ParticleEffect) -> Option<&CloudsEffect> {
    match &pe.kind {
        ParticleKind::Clouds(c) if c.member_26 => Some(c),
        _ => None,
    }
}

/// Add the shafts of light of emitter `ei` of `entry`.
fn push_shafts(out: &mut ParticleFrame<u32>, entry: &Entry, ei: usize) {
    let Some(c) = shafts_of(&entry.instance.effect().particle_effects[ei]) else {
        return;
    };
    let em = &entry.instance.emitters()[ei];
    let texture = entry.shaft_textures[ei].as_ref();
    let blend = ParticleBlend::from_gfu(c.rendering.blend);
    let uv = atlas_rect(&c.texture, 0);
    let [r, g, b, a] = em.color_fade;
    for s in &em.shafts {
        let color = to_u8(s.color, [r, g, b, a * entry.opacity]);
        let corners = s.corners.map(|p| p.to_array());
        out.push_quad(texture, blend, corners, uv, color);
    }
}

/// A square around `centre` with half-axes `a` (to the right) and `b` (up): top-left, bottom-left, bottom-right,
/// top-right.
fn quad(centre: Vec3, a: Vec3, b: Vec3) -> [[f32; 3]; 4] {
    [
        (centre - a + b).to_array(),
        (centre - a - b).to_array(),
        (centre + a - b).to_array(),
        (centre + a + b).to_array(),
    ]
}

/// A particle's own side and up axes, turned by its rotation about its direction.
fn particle_axes(p: &Particle) -> (Vec3, Vec3) {
    let side = p.direction.cross(p.up).normalize_or(Vec3::X);
    let up = p.up;
    if p.angle == 0.0 {
        return (side, up);
    }
    let q = Quat::from_axis_angle(p.direction.normalize_or(Vec3::NEG_Z), p.angle);
    (q * side, q * up)
}
