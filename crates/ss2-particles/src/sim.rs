//! One running effect: its clock, its emitters and their particles (behaviour read in the decompiled `ProcRender.dll`,
//! the effect, effect instance, machine particle effect, emitter shape and particle classes; see the crate
//! documentation for what is the original's and what is chosen here).

use std::f32::consts::TAU;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3, Vec4};
use ss2_format_fx::graph::{GraphHolder, MinMax};
use ss2_format_fx::pfx::{Effect, EmitterShape, MachineEffect, ParticleKind, RelativePlacement};

use crate::curve::{gradient_color, max_value, sample};
use crate::effect::{DistanceFade, LifeType, Orientation, RenderOrder, Shape};
use crate::rng::Rng;

/// The engine's gravity, applied through each particle's (and placement's) weight.
pub const GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Below this speed a particle keeps its last direction.
const MIN_SPEED: f32 = 0.001;

/// A gap between two steps of a looping effect longer than this is not caught up: the effect holds still instead.
const LOOP_HOLD_GAP: f64 = 0.2;

/// A position and an orientation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Where.
    pub position: Vec3,
    /// Which way (identity looks down -Z with +Y up).
    pub rotation: Quat,
}

impl Placement {
    /// At `position`, unturned.
    pub fn at(position: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
        }
    }

    fn then(self, local: Placement) -> Placement {
        Placement {
            position: self.position + self.rotation * local.position,
            rotation: (self.rotation * local.rotation).normalize(),
        }
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self::at(Vec3::ZERO)
    }
}

/// What an effect is attached to, as of this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Owner {
    /// The owner's placement.
    pub placement: Placement,
    /// The owner's velocity (emitters that inherit it add it to their particles; [`Orientation::Velocity`] faces it).
    pub velocity: Vec3,
    /// The surface normal the owner gives the effect (a hit's, an explosion's), for [`Orientation::Direction`].
    pub direction: Option<Vec3>,
    /// The direction of travel mirrored in that surface, for [`Orientation::Reflected`].
    pub reflected: Option<Vec3>,
}

/// The rotation looking down `dir`, `otherwise` when there is none.
fn along(dir: Option<Vec3>, otherwise: Quat) -> Quat {
    match dir {
        Some(d) if d.length_squared() > 0.0 => look_along(d),
        _ => otherwise,
    }
}

/// The engine's heading-pitch-banking rotation (radians): heading about +Y, then pitch about +X, then banking about
/// +Z, so heading 0 and pitch 0 look down -Z.
pub fn euler(heading: f32, pitch: f32, banking: f32) -> Quat {
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(banking)
}

/// The rotation that looks down `dir` with no banking (the engine's direction-to-angles rule: pitch from the height,
/// heading from the ground plane, heading 0 when looking nearly straight up or down).
pub fn look_along(dir: Vec3) -> Quat {
    let d = dir.normalize_or_zero();
    if d == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let pitch = d.y.clamp(-1.0, 1.0).asin();
    let heading = if d.y > 0.99 || d.y < -0.99 {
        0.0
    } else {
        (-d.x).atan2(-d.z)
    };
    euler(heading, pitch, 0.0)
}

fn lerp_pair(pair: &MinMax, x: f32, f: f32) -> f32 {
    let a = sample(&pair.min, x);
    a + (sample(&pair.max, x) - a) * f
}

fn pick(pair: &MinMax, x: f32, rng: &mut Rng) -> f32 {
    let f = rng.unit();
    lerp_pair(pair, x, f)
}

/// One live particle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// World-space position.
    pub position: Vec3,
    /// The speed along `direction`.
    pub speed: f32,
    /// Unit direction of travel.
    pub direction: Vec3,
    /// Unit up vector, kept square to `direction` (for [`Shape::Oriented`] and [`Shape::Trail`]).
    pub up: Vec3,
    /// Rotation in its own plane (radians).
    pub angle: f32,
    /// Spin speed (radians a second).
    pub spin: f32,
    /// Size this frame.
    pub size: f32,
    /// Size at birth.
    pub birth_size: f32,
    /// The system time it was born at.
    pub born: f64,
    /// How long it lives (seconds).
    pub life: f32,
    /// Its own random number (picks its place between `Min`/`Max` graph pairs over its life, its gradient phase, its
    /// atlas frame).
    pub rand: f32,
    /// Colour this frame, `[r, g, b, a]` 0 to 1.
    pub color: [f32; 4],
    /// The atlas frame it shows, when its effect chooses it (the special effects); `None`: by the texture's own rule.
    pub frame: Option<u32>,
}

/// The world a particle may bounce on (the engine's ray per particle per frame, for the effects that ask for it).
pub trait Collider {
    /// How far from `from` along the unit `direction` the world is hit, if within `max` metres.
    fn hit(&self, from: Vec3, direction: Vec3, max: f32) -> Option<f32>;
}

impl Particle {
    /// Seconds since birth at system time `now`.
    pub fn age(&self, now: f64) -> f32 {
        (now - self.born) as f32
    }
}

/// A shaft of light that falls through the puffs of a clouds effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaft {
    /// Its corners: at the cloud, below it on the ground, and back up on the other side.
    pub corners: [Vec3; 4],
    /// Its colour, `[r, g, b, a]` 0 to 1.
    pub color: [f32; 4],
}

/// The state of one particle effect (emitter) of a running effect.
#[derive(Clone, Debug, Default)]
pub struct Emitter {
    /// The next moment it emits at.
    next_emit: f64,
    /// How many it emitted since the effect started (a [`LifeType::Once`] emitter stops at its particle count).
    emitted: u64,
    /// The live particles, in the emitter's list order.
    pub particles: Vec<Particle>,
    /// The shafts of light through its particles (a clouds effect's; drawn after them, with its second texture).
    pub shafts: Vec<Shaft>,
    /// Its placement's integrated velocity.
    drift: Vec3,
    /// Where the emitter was at the last step.
    pub origin: Placement,
    /// The size fade of the last step.
    pub size_fade: f32,
    /// The colour multiplier of the last step (the distance fade on colour and opacity).
    pub color_fade: [f32; 4],
    /// Whether the last step moved it (it is drawn only then).
    pub stepped: bool,
}

/// Where a running effect is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// Running (emitting or not).
    Active,
    /// Stopped: no particles, nothing happens until it is started again.
    Stopped,
}

/// One running effect.
#[derive(Clone, Debug)]
pub struct EffectInstance {
    effect: Arc<Effect>,
    /// The owner's stretch (`ep_fStretch`): scales sizes, speeds and distances.
    stretch: f32,
    state: RunState,
    emitting: bool,
    start: f64,
    last_step: Option<f64>,
    drift: Vec3,
    emitters: Vec<Emitter>,
    rng: Rng,
    /// Particles per emitter this instance never exceeds (the system's own cap, chosen).
    per_emitter_cap: usize,
    /// What the clouds effect's numbers are hashed from.
    seed: u32,
}

/// What a step may still spend: the particles the whole system may still make.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// How many more particles may be alive at once.
    pub remaining: usize,
    /// The share of particles that are made, 0 to 1 (the particle density option): 1 makes them all. The timeline is unchanged (an effect's
    /// count limit and its emission clock run as authored); only some of the particles are left out, evenly spread.
    pub density: f32,
    /// The original's particle amount (`efx_fParticleBias`, [`crate::system::ParticleSystem::set_bias`]): multiplies the
    /// emission rate and the count of an effect that plays once. 1 is as authored.
    pub bias: f32,
}

impl EffectInstance {
    /// A stopped instance of `effect` at `stretch` (1 for the effect as authored), its random numbers from `seed`.
    pub fn new(effect: Arc<Effect>, stretch: f32, seed: u64, per_emitter_cap: usize) -> Self {
        let emitters = vec![Emitter::default(); effect.particle_effects.len()];
        Self {
            effect,
            stretch: if stretch.is_finite() { stretch } else { 1.0 },
            state: RunState::Stopped,
            emitting: false,
            start: 0.0,
            last_step: None,
            drift: Vec3::ZERO,
            emitters,
            rng: Rng::new(seed),
            per_emitter_cap,
            seed: (seed ^ (seed >> 32)) as u32,
        }
    }

    /// The effect.
    pub fn effect(&self) -> &Arc<Effect> {
        &self.effect
    }

    /// The emitters' state, one per particle effect.
    pub fn emitters(&self) -> &[Emitter] {
        &self.emitters
    }

    /// Whether it runs.
    pub fn state(&self) -> RunState {
        self.state
    }

    /// Whether it emits.
    pub fn emitting(&self) -> bool {
        self.emitting
    }

    /// How many particles are alive.
    pub fn live_particles(&self) -> usize {
        self.emitters.iter().map(|e| e.particles.len()).sum()
    }

    /// The life type of the effect.
    pub fn life_type(&self) -> LifeType {
        LifeType::from_raw(self.effect.life_type)
    }

    /// Start (or start again) at system time `now`: the particles go, every emitter waits for its start delay, the
    /// effect emits (the engine's `StartEffect`).
    pub fn start(&mut self, now: f64) {
        self.state = RunState::Active;
        self.emitting = true;
        self.start = now;
        self.last_step = Some(now);
        self.drift = Vec3::ZERO;
        for (e, p) in self.emitters.iter_mut().zip(&self.effect.particle_effects) {
            e.particles.clear();
            e.shafts.clear();
            e.next_emit = now + f64::from(p.member_8);
            e.emitted = 0;
            e.drift = Vec3::ZERO;
            e.stepped = false;
        }
    }

    /// Stop at once: every particle goes (the engine's `StopEffect`).
    pub fn stop(&mut self) {
        self.state = RunState::Stopped;
        self.emitting = false;
        for e in &mut self.emitters {
            e.particles.clear();
            e.shafts.clear();
            e.stepped = false;
        }
    }

    /// Emit or not; the live particles live on either way (the engine's `EnableEmitting`/`DisableEmitting`).
    pub fn set_emitting(&mut self, on: bool) {
        self.emitting = on;
    }

    /// Whether nothing is left to show or to come: stopped, or not emitting (a [`LifeType::Once`] effect stops by itself
    /// at the end of its duration) with no live particle.
    pub fn finished(&self) -> bool {
        self.state == RunState::Stopped || (self.live_particles() == 0 && !self.emitting)
    }

    /// Hold still over a gap: every stored time moves on by `gap` (the engine's `AdjustTimes`).
    fn hold(&mut self, gap: f64) {
        self.start += gap;
        for e in &mut self.emitters {
            e.next_emit += gap;
            for p in &mut e.particles {
                p.born += gap;
            }
        }
    }

    /// Out of sight an effect holds still, but what can never be seen again goes: a one-shot whose time is up stops
    /// emitting, and the dead particles of an effect that does not emit are dropped. Otherwise both would keep their
    /// places in the system (the particles in its budget) until the camera came back.
    fn expire(&mut self, now: f64) {
        let fx = &self.effect;
        if LifeType::from_raw(fx.life_type) == LifeType::Once {
            let longest_delay = fx
                .particle_effects
                .iter()
                .map(|p| p.member_8)
                .fold(0.0, f32::max);
            if (now - self.start) as f32 > fx.member_1.max(1e-3) + longest_delay {
                self.emitting = false;
            }
        }
        if !self.emitting {
            for e in &mut self.emitters {
                // The special effects' particles (their frame chosen) have no life of their own.
                e.particles
                    .retain(|p| p.frame.is_none() && p.age(now) <= p.life);
            }
        }
    }

    /// Step to system time `now` for an owner at `owner` seen from `camera`: returns whether the effect is drawn this
    /// frame (it is not stepped at all, and so holds still, beyond its fade-end distance).
    pub fn step(&mut self, now: f64, owner: &Owner, camera: Vec3, budget: &mut Budget) -> bool {
        self.step_in(now, owner, camera, budget, None)
    }

    /// [`Self::step`] in a world its particles may bounce on.
    pub fn step_in(
        &mut self,
        now: f64,
        owner: &Owner,
        camera: Vec3,
        budget: &mut Budget,
        world: Option<&dyn Collider>,
    ) -> bool {
        for e in &mut self.emitters {
            e.stepped = false;
        }
        if self.state != RunState::Active {
            return false;
        }
        let fx = Arc::clone(&self.effect);
        let stretch = if self.stretch.abs() > 1e-6 {
            self.stretch.abs()
        } else {
            1.0
        };
        let distance = (camera - owner.placement.position).length() / stretch;
        let (fade_start, fade_end) = (fx.member_10, fx.member_11);
        let fade = if distance <= fade_start {
            1.0
        } else if distance >= fade_end {
            0.0
        } else {
            (fade_end - distance) / (fade_end - fade_start)
        };
        if fade <= 0.0 {
            self.expire(now);
            return false;
        }
        let life_type = LifeType::from_raw(fx.life_type);
        let mut dt = self.last_step.map_or(0.0, |t| now - t);
        self.last_step = Some(now);
        if dt < 0.0 {
            self.start(now);
            dt = 0.0;
        } else if dt > LOOP_HOLD_GAP && life_type == LifeType::Looping {
            self.hold(dt);
            dt = 0.0;
        }
        let duration = fx.member_1.max(1e-3);
        let age = (now - self.start) as f32;
        let mut ratio = age / duration;
        let g_stretch = sample(&fx.stretch_over_life, ratio)
            * sample(&fx.stretch_over_distance, distance)
            * self.stretch;
        let mut emit_allowed = true;
        if ratio > 1.0 {
            match life_type {
                LifeType::Looping => {
                    ratio = 0.0;
                    self.start = now;
                }
                LifeType::Once => {
                    let longest_delay = fx
                        .particle_effects
                        .iter()
                        .map(|p| p.member_8)
                        .fold(0.0, f32::max);
                    if longest_delay + duration < age {
                        emit_allowed = false;
                    }
                }
                LifeType::Endless => {}
            }
        }
        let dtf = dt as f32;
        let effect_local = relative(
            &fx.placement,
            ratio,
            dtf * g_stretch,
            &mut self.drift,
            g_stretch,
        );
        let effect_fall = GRAVITY * sample(&fx.placement.weight, ratio) * 0.5 * age * age;
        for (i, pe) in fx.particle_effects.iter().enumerate() {
            if !pe.member_2 {
                continue;
            }
            let (pe_age, pe_ratio) = if life_type == LifeType::Looping {
                (age, ratio)
            } else {
                let a = age - pe.member_8;
                (a, a / duration)
            };
            if pe_age < 0.0 {
                continue;
            }
            let base_rot = match Orientation::from_raw(pe.orientation) {
                Orientation::World => Quat::IDENTITY,
                Orientation::Owner => owner.placement.rotation,
                Orientation::Velocity => {
                    if owner.velocity.length_squared() > 0.0 {
                        look_along(owner.velocity)
                    } else {
                        owner.placement.rotation
                    }
                }
                Orientation::Direction => along(owner.direction, owner.placement.rotation),
                Orientation::Reflected => along(owner.reflected, owner.placement.rotation),
            };
            let base = Placement {
                position: owner.placement.position,
                rotation: base_rot,
            };
            let mut origin = base.then(effect_local);
            origin.position += effect_fall;
            let e = &mut self.emitters[i];
            let local = relative(
                &pe.placement,
                pe_ratio,
                dtf * g_stretch,
                &mut e.drift,
                g_stretch,
            );
            origin = origin.then(local);
            origin.position +=
                GRAVITY * sample(&pe.placement.weight, pe_ratio) * 0.5 * pe_age * pe_age;
            e.origin = origin;
            let flags = DistanceFade::from_raw(pe.distance_flags);
            e.size_fade = if flags.size { fade } else { 1.0 };
            let c = if flags.color { fade } else { 1.0 };
            e.color_fade = [c, c, c, if flags.alpha { fade } else { 1.0 }];
            e.stepped = true;
            let rate_fade = if flags.rate { fade } else { 1.0 };
            let pe_emits =
                emit_allowed && !(life_type == LifeType::Once && !(0.0..=1.0).contains(&pe_ratio));
            if !pe_emits {
                // The engine clears the whole effect's emitting flag here, not this emitter's alone.
                self.emitting = false;
            }
            let e = &mut self.emitters[i];
            let m = match &pe.kind {
                ParticleKind::Machine(m) => m,
                ParticleKind::Atomic(a) => {
                    if self.emitting {
                        crate::special::atomic(
                            a,
                            pe,
                            &e.origin,
                            pe_age,
                            pe_ratio,
                            g_stretch,
                            &mut e.particles,
                        );
                    } else {
                        e.particles.clear();
                    }
                    continue;
                }
                ParticleKind::Clouds(c) => {
                    if self.emitting {
                        crate::special::clouds(
                            c,
                            pe,
                            &e.origin,
                            pe_age,
                            g_stretch,
                            self.seed,
                            &mut e.particles,
                            &mut e.shafts,
                        );
                    } else {
                        e.particles.clear();
                        e.shafts.clear();
                    }
                    continue;
                }
            };
            if self.emitting {
                emit(
                    e,
                    m,
                    EmitContext {
                        now,
                        dt,
                        ratio: pe_ratio,
                        stretch: g_stretch,
                        rate_fade,
                        cap: if life_type == LifeType::Looping {
                            u64::MAX
                        } else {
                            (f64::from(pe.max_particles) * f64::from(budget.bias)) as u64
                        },
                        per_emitter_cap: self.per_emitter_cap,
                        inherit_velocity: pe.member_9.then_some(owner.velocity),
                    },
                    budget,
                    &mut self.rng,
                );
            }
            let keep_order = RenderOrder::from_raw(pe.rendering.render_order).keeps_order();
            let before = e.particles.len();
            move_particles(&mut e.particles, m, now, dtf, g_stretch, keep_order, world);
            budget.remaining += before - e.particles.len();
        }
        true
    }
}

/// The relative placement of an effect or an emitter at `ratio` (`docs/re/pfx-schema.md`'s `CRelativePlacement`): its
/// offset scaled by the stretch, turned by its heading, pitch and banking (degrees), and the integral of its velocity.
fn relative(
    p: &RelativePlacement,
    ratio: f32,
    dt_stretch: f32,
    drift: &mut Vec3,
    stretch: f32,
) -> Placement {
    let v = Vec3::new(
        sample(&p.velocity[0], ratio),
        sample(&p.velocity[1], ratio),
        sample(&p.velocity[2], ratio),
    );
    *drift += v * dt_stretch;
    let offset = Vec3::new(
        sample(&p.offset[0], ratio),
        sample(&p.offset[1], ratio),
        sample(&p.offset[2], ratio),
    ) * stretch;
    let (h, pi, b) = (
        sample(&p.heading, ratio).to_radians(),
        sample(&p.pitch, ratio).to_radians(),
        sample(&p.banking, ratio).to_radians(),
    );
    Placement {
        position: offset + *drift,
        rotation: if h == 0.0 && pi == 0.0 && b == 0.0 {
            Quat::IDENTITY
        } else {
            euler(h, pi, b)
        },
    }
}

struct EmitContext {
    now: f64,
    dt: f64,
    ratio: f32,
    stretch: f32,
    rate_fade: f32,
    cap: u64,
    per_emitter_cap: usize,
    inherit_velocity: Option<Vec3>,
}

/// The emission rule (the engine's `EmitNewParticles`): `rate` particles a second (at least one every 1,000 s), each
/// born at its own moment `next + k / rate`; a [`LifeType::Once`] emitter stops at its particle count. Particles whose
/// moment lies so far back that they would already be dead are counted but not made (chosen: the engine makes and
/// immediately drops them), and nothing is made past the per-emitter cap or the system budget.
fn emit(e: &mut Emitter, m: &MachineEffect, cx: EmitContext, budget: &mut Budget, rng: &mut Rng) {
    let em = &m.emission;
    let rate = (sample(&em.emitting_freq, cx.ratio) * cx.rate_fade * budget.bias).max(0.001);
    let period = 1.0 / f64::from(rate);
    if cx.dt > 100.0 {
        e.next_emit += cx.dt - 100.0;
    }
    let due = ((cx.now - e.next_emit) / period).floor();
    if due < 1.0 {
        return;
    }
    let due = due.min(1.0e9) as u64;
    let max_life = f64::from(max_value(&em.particle_life.max).max(0.0));
    // The first moment whose particle could still be alive now.
    let oldest_useful = cx.now - max_life - cx.dt;
    let mut made = 0u64;
    for k in 1..=due {
        if e.emitted >= cx.cap {
            break;
        }
        let index = e.emitted;
        e.emitted += 1;
        made = k;
        if !kept_by_density(index, budget.density, e.particles.len()) {
            continue;
        }
        let born = e.next_emit + k as f64 * period;
        if born < oldest_useful || e.particles.len() >= cx.per_emitter_cap || budget.remaining == 0
        {
            continue;
        }
        budget.remaining -= 1;
        let p = spawn(e, m, &cx, born, rng);
        e.particles.push(p);
    }
    e.next_emit += made as f64 * period;
}

/// How many particles of an emitter the density never takes away: a quarter of the game's are a single one, such as the flash of an
/// explosion, and a glow is one after another (T04-191).
const FEW: u64 = 2;

/// Whether the `index`th particle of an emitter is made at `density` (0 to 1) while `living` of it are there: the first [`FEW`], those
/// without which fewer would be seen, and of the others that share, spread evenly. 1 keeps every one.
fn kept_by_density(index: u64, density: f32, living: usize) -> bool {
    if density >= 1.0 || !density.is_finite() {
        return true;
    }
    if density <= 0.0 {
        return false;
    }
    let kept_of = |n: u64| ((n as f64 * f64::from(density)).floor() as u64).max(n.min(FEW));
    (living as u64) < FEW || kept_of(index + 1) > kept_of(index)
}

fn spawn(e: &Emitter, m: &MachineEffect, cx: &EmitContext, born: f64, rng: &mut Rng) -> Particle {
    let em = &m.emission;
    let x = cx.ratio;
    let (local_pos, frame) = shape_point(&em.emitter, x, cx.stretch, rng);
    let position = e.origin.position + e.origin.rotation * local_pos;
    let frame = e.origin.rotation * frame;
    let mut speed = pick(&em.velocity, x, rng) * cx.stretch;
    let h = pick(&em.dir_heading, x, rng).to_radians();
    let p = pick(&em.dir_pitch, x, rng).to_radians();
    let q = if h == 0.0 && p == 0.0 {
        frame
    } else {
        frame * euler(h, p, 0.0)
    };
    let mut direction = q * Vec3::NEG_Z;
    let up = q * Vec3::Y;
    if let Some(v) = cx.inherit_velocity {
        let total = direction * speed + v;
        speed = total.length();
        if speed > MIN_SPEED {
            direction = total / speed;
        }
    }
    let life = pick(&em.particle_life, x, rng);
    let birth_size = pick(&em.birth_size, x, rng) * cx.stretch;
    let rand = rng.unit();
    let l = &m.life;
    let color = if l.member_14 == 0.0 {
        gradient_color(&l.gradient_1, if l.member_2 { rand } else { 0.0 })
    } else {
        [1.0; 4]
    };
    let angle = if em.member_20 { rng.unit() * TAU } else { 0.0 };
    let spin = pick(&em.spin, x, rng).to_radians();
    Particle {
        position,
        speed,
        direction,
        up,
        angle,
        spin,
        size: birth_size,
        birth_size,
        born,
        life,
        rand,
        color,
        frame: None,
    }
}

/// A point of an emitter shape in the emitter's own space, and the frame its particles launch in: facing away from the
/// shape's pivot, pulled towards a fixed axis by the override ratio (the engine's three shape classes).
fn shape_point(
    emitter: &ss2_format_fx::pfx::Emitter,
    x: f32,
    stretch: f32,
    rng: &mut Rng,
) -> (Vec3, Quat) {
    let local = match &emitter.shape {
        EmitterShape::Sphere {
            heading,
            pitch,
            radius,
        } => {
            let h = pick(heading, x, rng).to_radians();
            let p = pick(pitch, x, rng).to_radians();
            let r = pick(radius, x, rng) * stretch;
            Vec3::new(-p.cos() * h.sin(), p.sin(), -p.cos() * h.cos()) * r
        }
        EmitterShape::Box {
            width,
            height,
            length,
        } => {
            let mut along = |g: &GraphHolder| {
                let s = sample(g, x);
                (-0.5 * s + s * rng.unit()) * stretch
            };
            Vec3::new(along(width), along(height), along(length))
        }
        EmitterShape::Cylinder {
            height,
            top_radius,
            bottom_radius,
            h,
        } => {
            let height = sample(height, x);
            let v = rng.unit();
            let u = rng.unit();
            let top = lerp_pair(top_radius, x, u);
            let bottom = lerp_pair(bottom_radius, x, u);
            let r = bottom + (top - bottom) * v;
            let a = pick(h, x, rng).to_radians();
            Vec3::new(-a.sin() * r, (v - 0.5) * height, -a.cos() * r) * stretch
        }
    };
    let pivot = Vec3::new(
        sample(&emitter.pivot_offset[0], x),
        sample(&emitter.pivot_offset[1], x),
        sample(&emitter.pivot_offset[2], x),
    ) * stretch;
    let mut out = local - pivot;
    if out.length() < 1.2e-7 {
        out = Vec3::NEG_Z;
    }
    let axis = match emitter.launch_dir_override {
        0 => Some(Vec3::X),
        1 => Some(Vec3::Y),
        2 => Some(Vec3::Z),
        _ => None,
    };
    if let Some(axis) = axis {
        let f = sample(&emitter.override_ratio, x);
        out += (axis - out) * f;
    }
    (local, look_along(out))
}

/// Move every particle one step and drop the dead (the engine's particle `Move`): `keep_order` drops by shifting the
/// rest up, otherwise the last particle takes the dead one's place.
fn move_particles(
    particles: &mut Vec<Particle>,
    m: &MachineEffect,
    now: f64,
    dt: f32,
    stretch: f32,
    keep_order: bool,
    world: Option<&dyn Collider>,
) {
    let world = world.filter(|_| m.collision.enabled);
    let mut i = 0;
    while i < particles.len() {
        if move_one(&mut particles[i], m, now, dt, stretch, world) {
            i += 1;
        } else if keep_order {
            particles.remove(i);
        } else {
            particles.swap_remove(i);
        }
    }
}

fn move_one(
    p: &mut Particle,
    m: &MachineEffect,
    now: f64,
    dt: f32,
    stretch: f32,
    world: Option<&dyn Collider>,
) -> bool {
    let age = p.age(now);
    if age < 0.0 || age > p.life {
        return false;
    }
    let t = if p.life > 0.0 { age / p.life } else { 1.0 };
    let step = age.min(dt);
    let l = &m.life;
    let weight = lerp_pair(&l.weight, t, p.rand) * stretch;
    let damping = sample(&l.velocity_damping, t);
    let v = p.direction * p.speed;
    let v = v + (GRAVITY * weight - v * damping) * step;
    let speed = v.length();
    p.speed = speed;
    if speed > MIN_SPEED {
        p.direction = v / speed;
    }
    // Keep `up` square to the direction (any axis if they line up).
    let mut side = p.up.cross(p.direction);
    if side.length_squared() < 1e-6 {
        side = p.direction.any_orthonormal_vector();
    }
    p.up = p.direction.cross(side).normalize_or(Vec3::Y);
    let dh = sample(&l.h_modifier, t);
    let dp = sample(&l.p_modifier, t);
    let db = sample(&l.b_modifier, t);
    if dh != 0.0 || dp != 0.0 || db != 0.0 {
        let back = -p.direction;
        let frame = Quat::from_mat4(&Mat4::from_cols(
            p.up.cross(back).normalize_or(Vec3::X).extend(0.0),
            p.up.extend(0.0),
            back.extend(0.0),
            Vec4::W,
        ));
        let turned = frame
            * euler(
                (dh * step).to_radians(),
                (dp * step).to_radians(),
                (db * step).to_radians(),
            );
        p.direction = turned * Vec3::NEG_Z;
        p.up = turned * Vec3::Y;
    }
    let velocity_scale = sample(&l.velocity_multiplier, t) * stretch;
    let before = p.position;
    p.position += p.direction * (step * velocity_scale * p.speed);
    p.position.y += step * sample(&l.rising, t) * stretch;
    p.size = sample(&l.size_multiplier, t) * p.birth_size * stretch;
    if let Some(world) = world {
        bounce(p, before, m.collision.member_2, world);
    }
    p.spin -= step * sample(&l.spin_damping, t) * p.spin;
    p.angle += sample(&l.spin_multiplier, t) * step * p.spin;
    if l.member_14 != 0.0 {
        let phase = ((if l.member_2 { p.rand } else { 0.0 }) + t) * l.member_14;
        let c = gradient_color(&l.gradient_1, phase - phase.floor());
        p.color[..3].copy_from_slice(&c[..3]);
    }
    p.color[3] = gradient_color(&l.gradient_3, t)[3];
    true
}

/// The engine's bounce: a ray from where the particle was along its way, as long as the step and half the particle's
/// size; on a hit the particle stops at the hit (half its size short) and goes on, for the rest of the step, along the
/// way **mirrored in the horizontal plane** (the engine does not use the hit surface's normal), at `restitution`
/// times its speed.
fn bounce(p: &mut Particle, before: Vec3, restitution: f32, world: &dyn Collider) {
    let moved = (p.position - before).length();
    let reach = moved + p.size * 0.5;
    if !reach.is_finite() || reach <= 0.0 || p.direction.length_squared() < 0.5 {
        return;
    }
    let direction = p.direction.normalize();
    let Some(hit) = world
        .hit(before, direction, reach)
        .filter(|h| h.is_finite())
    else {
        return;
    };
    let mirrored = Vec3::new(direction.x, -direction.y, direction.z);
    p.position = before
        + direction * (hit - p.size * 0.5).max(0.0)
        + mirrored * ((reach - hit).max(0.0) * restitution);
    p.speed *= restitution.max(0.0);
    p.direction = mirrored;
}

/// The shape a particle effect draws its particles as, if it is a machine effect.
pub fn shape_of(m: &MachineEffect) -> Shape {
    Shape::from_raw(m.particle_shape).unwrap_or(Shape::Billboard)
}

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
