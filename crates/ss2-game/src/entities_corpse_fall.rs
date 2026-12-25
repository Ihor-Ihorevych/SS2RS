//! The body of a dead puppet moves (T09-585, T09-586). In the original the body stays a body of
//! the physics after its death: it keeps the speed it had, gravity takes it to the floor, and the
//! impulses of the burst of hits that killed it, added up, throw it: 250 for every pellet, along its
//! way and half as much up (`docs/re/hitscan-shot.md` section 5.2), over the body's mass. A living
//! puppet is not moved by a shot; the same sum decides whether it is knocked out.
//!
//! Part of the way through the clip most puppets fall with, the body goes limp (T09-066,
//! [`crate::limp_body`]): from there it is one stiff box that keeps its speed, trips and rolls over
//! its corners and comes to lie as the ground does, and the clip moves the skeleton about it.
//!
//! A barrier field stops it, whoever it was (T09-381, [`super::barriers`]).
//!
//! One that comes to rest on a mover's part or a door goes with it, and falls when that is gone or
//! has left it (T09-860). A body at rest on the level itself keeps nothing and costs nothing.
//!
//! **Stand-ins**, there being no rigid-body solver here: until it goes limp (and for good when its
//! model has no such body) it is stepped with the walkers' own [`Ground`] (floor, walls, fall), keeps
//! the hull it stood in and slides on the floor against a fixed friction; the limp box meets the
//! level as a piece of debris does ([`crate::debris`]). A carried body is moved and not turned, as
//! the living riders are.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};

use super::DoorRiding;
use super::Riding;
use super::{GameplayWorld, PuppetRuntime};
use crate::damage::is_impact_exempt;
use crate::debris::boxes::{self, Build, Tumbler};
use crate::ground::{Footing, Ground, GroundEnv, Limits, Walls, platforms_only};
use crate::hull::Hull;
use crate::limp_body::{LimpBody, LimpFall};
use crate::projectile::{DamageHit, DamageType};
use crate::prop_push::hit_impulse;
use ss2_format_cb::Medium;

/// Hits no further apart than this are one burst, seconds (`puppet-damage.md` section 1).
const BURST_SECONDS: f32 = 0.25;
/// The mass of a puppet whose model was not read, kilograms (**stand-in**).
const DEFAULT_MASS: f32 = 100.0;
/// The fastest a body is thrown or carries on, metres per second (**stand-in**).
const MAX_SPEED: f32 = 40.0;
/// The share of its speed a body loses to the air in a second (the original's default).
const AIR_DAMPING: f32 = 0.5;
/// The furthest a body goes in one look at the level around it, metres.
const STRIDE: f32 = 0.3;
/// How hard the floor slows a sliding body, as a share of gravity (**stand-in**).
const FRICTION: f32 = 0.8;
/// The fastest a knocked-out living puppet is shoved, metres per second (**stand-in**).
const MAX_SHOVE: f32 = 4.0;
/// How fast a shoved living puppet slows down, metres per second squared (**stand-in**).
const SHOVE_DRAG: f32 = 6.0;
/// A body on the floor slower than this lies still, metres per second.
const STILL: f32 = 0.3;
/// The longest a body is stepped, seconds: one that has found no floor by then is left be.
const LONGEST: f32 = 6.0;
/// How fast a body that goes limp partly in the floor comes out of it, metres per second
/// (**stand-in**).
const RISE: f32 = 2.0;
/// A body that goes limp has its middle at least this far above its feet, metres (**stand-in**).
const LOWEST: f32 = 0.1;
/// How far above and below the foot of a body at rest what carries it is looked for, metres.
const SUPPORT_REACH: f32 = 0.3;
/// A support that moves further than this in one step has left the body behind, metres.
const LEFT_BEHIND: f32 = 2.0;

/// The impulse a hit gives the body it kills, kilogram metres per second: a pellet's own, or a
/// blast's ([`hit_impulse`]). **Stand-in:** a blow whose own impulse is not known pushes by its
/// damage.
fn impulse_of(hit: &DamageHit) -> Vec3 {
    if (hit.impulse.is_none() && hit.direction.try_normalize().is_none())
        || is_impact_exempt(hit.damage_type)
    {
        return Vec3::ZERO;
    }
    let damage_type = match hit.damage_type {
        DamageType::Kicking
        | DamageType::Punch
        | DamageType::Blunt
        | DamageType::Crushing
        | DamageType::Cut => DamageType::Impact,
        other => other,
    };
    hit_impulse(&DamageHit {
        damage_type,
        ..*hit
    })
}

/// What a living puppet keeps for the body it may leave.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct DeathMotion {
    /// The speed its knock-out gave the living puppet, along the floor, metres per second.
    shove: Vec3,
    /// What is left of the speed a melee kick gave its body (T09-122), metres per second.
    kicked: Vec3,
    /// Where it was at the last tick.
    last: Option<Vec3>,
    /// How fast it moved over the last tick, metres per second.
    velocity: Vec3,
    /// The impulses of the running burst of hits, added up.
    burst: Vec3,
    /// Seconds since the burst's last hit.
    quiet: f32,
}

impl DeathMotion {
    /// How fast it moved over the last tick, metres per second.
    pub(super) fn velocity(&self) -> Vec3 {
        self.velocity
    }

    /// One tick of the living puppet, now at `at`.
    pub(super) fn tick(&mut self, at: Vec3, dt: f32) {
        if dt > 0.0 {
            self.velocity = self
                .last
                .map_or(Vec3::ZERO, |last| (at - last) / dt)
                .clamp_length_max(MAX_SPEED);
        }
        self.last = Some(at);
        self.quiet += dt;
    }

    /// A hit landed on it.
    pub(super) fn hit(&mut self, hit: &DamageHit) {
        if hit.amount <= 0.0 || hit.amount.is_nan() || is_impact_exempt(hit.damage_type) {
            return;
        }
        if self.quiet > BURST_SECONDS {
            self.burst = Vec3::ZERO;
        }
        self.quiet = 0.0;
        self.burst += impulse_of(hit);
    }

    /// The impulses of the running burst of hits, added up.
    pub(super) fn burst(&self) -> Vec3 {
        self.burst
    }

    /// The knock-out impulse `impulse` on a living puppet of `mass` kilograms: a change of speed of
    /// impulse over mass, along the floor.
    pub(super) fn push(&mut self, impulse: Vec3, mass: Option<f32>) {
        let mass = mass.unwrap_or(DEFAULT_MASS).max(1.0);
        let dv = Vec3::new(impulse.x, 0.0, impulse.z) / mass;
        self.shove = (self.shove + dv).clamp_length_max(MAX_SHOVE);
    }

    /// A melee kick changed the speed of the living puppet's body by `speed` (T09-122).
    pub(super) fn kick(&mut self, speed: Vec3) {
        self.kicked = (self.kicked + speed).clamp_length_max(MAX_SPEED);
    }

    /// How far the shove and the kick carry the puppet along the floor over `dt` seconds; the
    /// shove slows by the drag, the kick by `brake` (the body's own deceleration) once the body
    /// is not `airborne`: its motor brakes on the floor only.
    pub(super) fn shove_step(&mut self, dt: f32, brake: Option<f32>, airborne: bool) -> Vec3 {
        if dt.is_nan() || dt <= 0.0 {
            return Vec3::ZERO;
        }
        // Its vertical part is the take-off's: the ground carries it from here.
        self.kicked.y = 0.0;
        let brake = if airborne {
            0.0
        } else {
            brake.filter(|b| *b > 0.0).unwrap_or(SHOVE_DRAG)
        };
        slowing_step(&mut self.shove, SHOVE_DRAG, dt) + slowing_step(&mut self.kicked, brake, dt)
    }

    /// The shove and the kick are over (the puppet met a wall).
    pub(super) fn stop_shove(&mut self) {
        (self.shove, self.kicked) = (Vec3::ZERO, Vec3::ZERO);
    }

    /// The living puppet has been put at `at`: it has no speed of its own.
    pub(super) fn carried_to(&mut self, at: Vec3) {
        (self.last, self.velocity) = (Some(at), Vec3::ZERO);
    }

    /// The living puppet was moved by hand by `shift`: that is not speed of its own.
    pub(super) fn shoved(&mut self, shift: Vec3) {
        if let Some(last) = &mut self.last {
            *last += shift;
        }
    }

    /// Take the running burst of hits: the change of speed it gives a body of `mass` kilograms.
    pub(super) fn take_burst(&mut self, mass: Option<f32>) -> Vec3 {
        let speed = self.launch(mass) - self.velocity;
        self.burst = Vec3::ZERO;
        speed
    }

    /// The speed a body of `mass` kilograms starts with: what it had, and the burst's impulse.
    fn launch(&self, mass: Option<f32>) -> Vec3 {
        let mass = mass.unwrap_or(DEFAULT_MASS).max(1.0);
        let mut thrown = self.burst / mass;
        // A shot from above does not drive the body into the floor.
        thrown.y = thrown.y.max(0.0);
        (self.velocity + self.kicked + thrown).clamp_length_max(MAX_SPEED)
    }
}

/// How far `velocity` carries over `dt` seconds while `drag` slows it, which it does.
fn slowing_step(velocity: &mut Vec3, drag: f32, dt: f32) -> Vec3 {
    let speed = velocity.length();
    if speed <= 0.0 {
        return Vec3::ZERO;
    }
    let left = (speed - drag * dt).max(0.0);
    let step = *velocity * ((speed + left) * 0.5 * dt / speed);
    *velocity *= left / speed;
    step
}

/// A body that has not come to rest yet.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct CorpseFall {
    /// Its horizontal speed, and until [`Self::started`] its vertical one too.
    velocity: Vec3,
    ground: Ground,
    hull: Hull,
    started: bool,
    age: f32,
    /// The stiff body it has gone limp into (T09-066).
    #[serde(default)]
    limp: Option<Tumbler>,
}

impl CorpseFall {
    /// The motion of the body `p` leaves; `None` for one that stays where it died (a fixed mount,
    /// a boss, a ball, a swimmer, a class that neither walks nor flies).
    pub(super) fn of(p: &PuppetRuntime) -> Option<Self> {
        let flies = p.medium() == Medium::Air;
        if p.fixed_mount
            || p.script.boss
            || p.vigour.is_ball()
            || p.medium() == Medium::Water
            || !(p.walks_on_ground() || (flies && p.motion.is_some()))
        {
            return None;
        }
        Some(Self::new(p.death_motion.launch(p.mass), p.hull))
    }

    fn new(velocity: Vec3, hull: Hull) -> Self {
        Self {
            velocity,
            ground: Ground::default(),
            hull,
            started: false,
            age: 0.0,
            limp: None,
        }
    }

    /// The fluid it lies in leaves it the share `kept` of its speed and of its spin (T07-095,
    /// [`crate::fluids::damping_over`]).
    pub(super) fn soak(&mut self, kept: f32) {
        match &mut self.limp {
            Some(body) => {
                body.velocity *= kept;
                body.spin *= kept;
            }
            None => {
                self.velocity *= kept;
                self.ground.soak(kept);
            }
        }
    }

    /// Whether it is still in the air.
    pub(super) fn airborne(&self) -> bool {
        match &self.limp {
            Some(body) => body.still <= 0.0 && self.age < LONGEST,
            None => self.ground.is_falling(),
        }
    }

    /// One step of a body that has gone limp, or does now: where its model and the foot of
    /// its body are after it, and whether it has come to rest. `None` before that.
    fn step_limp<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        body: &LimpBody,
        fall: &LimpFall,
        placed: &Placed,
        dt: f32,
    ) -> Option<(Placed, Vec3, bool)> {
        if self.age < fall.after {
            return None;
        }
        let half = fall.half * placed.stretch;
        let (mut middle, rotation) = placed.body(fall, fall.moved_at(self.age));
        let mut limp = self.limp.take().unwrap_or_else(|| {
            middle.y = middle.y.max(placed.position.y + LOWEST);
            let vertical = match self.ground.footing() {
                Footing::Falling { speed, .. } | Footing::Floating { speed } => speed,
                Footing::Standing(_) | Footing::Unknown => 0.0,
            };
            Tumbler {
                velocity: Vec3::new(self.velocity.x, vertical, self.velocity.z),
                ..Tumbler::default()
            }
        });
        (limp.middle, limp.rotation) = (middle, rotation);
        let balls: Vec<(Vec3, f32)> = fall
            .balls
            .iter()
            .map(|&(at, r)| (at * placed.stretch, r * placed.stretch))
            .collect();
        let build = Build {
            half,
            balls: &balls,
            friction: boxes::FRICTION * body.friction,
            bounce: crate::debris::BOUNCE * body.bounce,
            rise: RISE,
        };
        let level = QueryFilter {
            statics: true,
            dynamics: env.platforms,
            ..platforms_only()
        };
        let steps = ((dt / boxes::LONGEST_STEP).ceil() as u32).clamp(1, boxes::MOST_STEPS);
        let h = dt / steps as f32;
        for _ in 0..steps {
            if limp.rests() {
                break;
            }
            limp.velocity.y -= env.gravity * h;
            let kept = (1.0 - AIR_DAMPING * h).max(0.0);
            limp.velocity = (limp.velocity * kept).clamp_length_max(MAX_SPEED);
            limp.spin *= kept;
            limp.step(&build, env.physics, &level, h);
        }
        self.age += dt;
        let rests = (limp.rests() && self.age >= fall.ends()) || self.age >= LONGEST;
        let now = Placed::holding(
            fall,
            fall.moved_at(self.age),
            limp.middle,
            limp.rotation,
            placed.stretch,
        );
        let foot = limp.middle - Vec3::Y * boxes::depth(&balls, limp.rotation);
        self.limp = Some(limp);
        Some((now, foot, rests))
    }

    /// Carry the body whose model stands at `model` and whose foot is at `position` on by `dt` seconds; `limp` is
    /// the way it goes limp in the clip it falls with. Gives whether it has to be carried further.
    pub(super) fn carry<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limp: Option<(&LimpBody, &LimpFall)>,
        model: &mut Mat4,
        position: &mut Vec3,
        stretch: f32,
        dt: f32,
    ) -> bool {
        let dt = dt.min(0.05);
        if let Some((body, way)) = limp {
            let (_, rotation, at) = model.to_scale_rotation_translation();
            let placed = Placed {
                position: at,
                rotation,
                stretch,
            };
            if let Some((now, foot, rests)) = self.step_limp(env, body, way, &placed, dt) {
                *model = Mat4::from_rotation_translation(now.rotation, now.position);
                *position = foot;
                return !rests;
            }
        }
        let strides = (self.velocity.length() * dt / STRIDE)
            .ceil()
            .clamp(1.0, 8.0);
        let (mut at, mut rests) = (*position, false);
        for _ in 0..strides as u32 {
            (at, rests) = self.step(env, at, dt / strides);
            if rests {
                break;
            }
        }
        let shift = at - *position;
        if shift != Vec3::ZERO {
            *model = Mat4::from_translation(shift) * *model;
            *position = at;
        }
        // A body that lies still already goes limp all the same when its clip says so.
        !rests || (limp.is_some() && self.age < LONGEST)
    }

    /// The hits that killed a puppet as it lay knocked out give its body `speed` more.
    pub(super) fn push(&mut self, speed: Vec3) {
        if speed == Vec3::ZERO {
            return;
        }
        self.age = self.age.min(LONGEST * 0.5);
        match &mut self.limp {
            Some(body) => {
                body.velocity = (body.velocity + speed).clamp_length_max(MAX_SPEED);
                body.still = 0.0;
            }
            None => {
                self.velocity += Vec3::new(speed.x, 0.0, speed.z);
            }
        }
    }

    /// One step from `from`: where the body is after it, and whether it has come to rest.
    fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        from: Vec3,
        dt: f32,
    ) -> (Vec3, bool) {
        // A body has no legs: nothing is an edge to it and it jumps onto nothing.
        let limits = Limits {
            step_up: 0.3,
            step_down: 1000.0,
            fall: 1000.0,
            jump: 0.0,
            jump_slope_cos: 1.0,
            // A dead body has its friction back: it stands where it lands.
            brake: f32::INFINITY,
            drive: 0.0,
            huge: false,
        };
        if !self.started {
            self.started = true;
            if self.velocity.y > 0.5 {
                self.ground.leap(from, self.velocity.y);
            }
            self.velocity.y = 0.0;
        }
        self.velocity *= (1.0 - AIR_DAMPING * dt).max(0.0);
        let fell = match self.ground.footing() {
            Footing::Falling { speed, .. } | Footing::Floating { speed } => speed.abs(),
            Footing::Standing(_) | Footing::Unknown => 0.0,
        };
        let to = from + self.velocity * dt;
        let landed =
            self.ground
                .resolve_with(env, &limits, Some(Walls::of(&self.hull)), from, to, dt);
        if let Some(wall) = self.ground.last_block() {
            let into = self.velocity.dot(wall).min(0.0);
            self.velocity -= wall * into;
        }
        let standing = matches!(self.ground.footing(), Footing::Standing(_));
        if standing {
            let speed = self.velocity.length();
            // The floor's friction, and that of the blow it lands with.
            let left = (speed - FRICTION * (env.gravity * dt + fell)).max(0.0);
            self.velocity = self.velocity.normalize_or_zero() * left;
        }
        self.age += dt;
        let still = standing && self.velocity.length() < STILL;
        (landed, still || self.age >= LONGEST)
    }
}

/// What moves under a body at rest.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Support {
    Part(Riding),
    Door(DoorRiding),
}

/// A body at rest on something that may move: its fall is kept, to be taken up again.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct CorpseRest {
    on: Support,
    fall: CorpseFall,
}

impl CorpseFall {
    /// A body on its way at `velocity`.
    #[cfg(test)]
    pub(super) fn flying(velocity: Vec3) -> Self {
        Self::new(velocity, Hull::STAND_IN)
    }

    /// How fast the body moves, metres per second.
    pub(super) fn velocity(&self) -> Vec3 {
        match &self.limp {
            Some(body) => body.velocity,
            None => {
                let vertical = match self.ground.footing() {
                    Footing::Falling { speed, .. } | Footing::Floating { speed } => speed,
                    Footing::Standing(_) | Footing::Unknown => 0.0,
                };
                self.velocity + Vec3::Y * vertical
            }
        }
    }

    /// What it lay on has left: it falls from where it is, with no speed of its own.
    fn wake(&mut self) {
        self.velocity = Vec3::ZERO;
        self.ground = Ground::default();
        self.started = false;
        self.age = self.age.min(LONGEST * 0.5);
        if let Some(body) = &mut self.limp {
            (body.velocity, body.spin, body.still) = (Vec3::ZERO, Vec3::ZERO, 0.0);
        }
    }
}

/// The body of a dead player, carried as a puppet's is (T09-783): it goes limp where the clip
/// he falls with says so.
///
/// **Stand-in:** it starts with the speed his feet had; the blow that killed him gives it none.
/// Its capsule is [`Hull::STAND_IN`]. One who died in water has no such body, as a swimmer
/// leaves none that moves.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerCorpse {
    fall: CorpseFall,
    model: Mat4,
    foot: Vec3,
    rests: bool,
}

impl PlayerCorpse {
    /// The body whose model stands at `model` (no stretch in it), moving at `velocity`.
    #[must_use]
    pub fn new(model: Mat4, velocity: Vec3) -> Self {
        Self {
            fall: CorpseFall::new(velocity.clamp_length_max(MAX_SPEED), Hull::STAND_IN),
            model,
            foot: model.w_axis.truncate(),
            rests: false,
        }
    }

    /// One tick of it: where its model stands after it.
    pub(crate) fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        way: Option<(&LimpBody, &LimpFall)>,
        stretch: f32,
        dt: f32,
    ) -> Mat4 {
        // A long frame is taken in parts: the clip it follows runs the whole of it.
        let mut left = dt.clamp(0.0, 0.5);
        while !self.rests && left > 0.0 {
            let part = left.min(0.05);
            self.rests = !self
                .fall
                .carry(env, way, &mut self.model, &mut self.foot, stretch, part);
            left -= part;
        }
        self.model
    }
}

/// Where a corpse's model stands.
#[derive(Clone, Copy, Debug)]
struct Placed {
    position: Vec3,
    rotation: Quat,
    stretch: f32,
}

impl Placed {
    /// The middle and the turn of the box of `body`, which the clip has `moved` in the model.
    fn body(&self, body: &LimpFall, moved: (Vec3, Quat)) -> (Vec3, Quat) {
        let (shift, turn) = moved;
        let middle = turn * body.centre + shift;
        (
            self.position + self.rotation * (middle * self.stretch),
            (self.rotation * turn).normalize(),
        )
    }

    /// Where the model stands for that box to be at `middle`, turned by `rotation`.
    fn holding(
        body: &LimpFall,
        moved: (Vec3, Quat),
        middle: Vec3,
        rotation: Quat,
        stretch: f32,
    ) -> Self {
        let (shift, turn) = moved;
        let model = (rotation * turn.inverse()).normalize();
        Self {
            position: middle - model * ((turn * body.centre + shift) * stretch),
            rotation: model,
            stretch,
        }
    }
}

impl GameplayWorld {
    /// Move the bodies that have not come to rest for `dt` seconds against `physics` (module
    /// docs). The session calls it every frame, before [`Self::tick_corpses`].
    pub fn step_corpses<S: SpatialQuery + ?Sized>(&mut self, physics: &S, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        self.carry_resting_corpses(physics);
        if self.corpses.iter().all(|c| c.fall.is_none()) {
            return;
        }
        let water: Vec<_> = self
            .fluids()
            .map(|(_, fluid, at)| (fluid.clone(), at))
            .collect();
        let platforms = self.has_closing_colliders();
        let owned = self.owned_part_ids();
        let fields = self.barrier_set();
        let env = GroundEnv {
            physics: &fields.around(physics, super::barriers::Mover::Corpse),
            nav: None,
            gravity: self.gravity,
            platforms,
            doors: &[],
            owned: &owned,
        };
        let mut corpses = std::mem::take(&mut self.corpses);
        for corpse in &mut corpses {
            let Some(mut fall) = corpse.fall.take() else {
                continue;
            };
            let height = (fall.hull.top - fall.hull.bottom).max(0.0);
            let boxes = water.iter().map(|(fluid, at)| (fluid, *at));
            if let Some(soak) = crate::fluids::box_in(boxes, corpse.position, height) {
                fall.soak(crate::fluids::damping_over(soak.damping, dt));
            }
            let limp = corpse
                .params_path
                .as_deref()
                .and_then(|p| self.anims.puppet_clips.get(p))
                .and_then(|(clips, _)| clips.limp_body())
                .and_then(|body| Some((body, body.fall(corpse.clip.as_deref()?)?)));
            let mut at = corpse.position;
            let goes_on = fall.carry(
                &env,
                limp,
                &mut corpse.model_transform,
                &mut at,
                corpse.stretch,
                dt,
            );
            corpse.moved(at - corpse.position);
            if goes_on {
                corpse.fall = Some(fall);
            } else if platforms {
                // A walker's footing says what it stands on even at an edge.
                let on = fall
                    .ground
                    .platform()
                    .filter(|_| fall.limp.is_none())
                    .and_then(|part| self.ride(part))
                    .map(Support::Part)
                    .or_else(|| self.support_under(physics, corpse.position));
                corpse.rest = on.map(|on| Box::new(CorpseRest { on, fall }));
            }
        }
        self.corpses = corpses;
    }

    /// The mover's part or the door right under `foot`.
    fn support_under<S: SpatialQuery + ?Sized>(&self, physics: &S, foot: Vec3) -> Option<Support> {
        let ray = Ray::new(foot + Vec3::Y * SUPPORT_REACH, Vec3::NEG_Y)?;
        let hit = physics.raycast(&ray, SUPPORT_REACH * 2.0, &platforms_only())?;
        self.rider_on(hit.collider)
            .map(Support::Part)
            .or_else(|| self.door_rider_on(hit.collider, foot).map(Support::Door))
    }

    /// The bodies at rest on something that moves go with it (T09-860). One whose support is gone,
    /// has jumped away, or, a door, is no longer under it, falls again.
    fn carry_resting_corpses<S: SpatialQuery + ?Sized>(&mut self, physics: &S) {
        if self.corpses.iter().all(|c| c.rest.is_none()) {
            return;
        }
        let mut corpses = std::mem::take(&mut self.corpses);
        for corpse in &mut corpses {
            let Some(mut rest) = corpse.rest.take() else {
                continue;
            };
            let at = corpse.position;
            let carried = match rest.on {
                Support::Part(riding) => self
                    .carry_rider(riding, at)
                    .map(|(to, riding)| (to, Support::Part(riding))),
                Support::Door(riding) => self
                    .carry_door_rider(riding, at)
                    .map(|(to, riding)| (to, Support::Door(riding))),
            };
            let carried = carried.filter(|&(to, on)| {
                to.distance(at) <= LEFT_BEHIND
                    && (to == at
                        || matches!(on, Support::Part(_))
                        || self.support_under(physics, to).is_some())
            });
            let Some((to, on)) = carried else {
                rest.fall.wake();
                corpse.fall = Some(rest.fall);
                continue;
            };
            if to != at {
                corpse.model_transform = Mat4::from_translation(to - at) * corpse.model_transform;
                corpse.moved(to - at);
            }
            rest.on = on;
            corpse.rest = Some(rest);
        }
        self.corpses = corpses;
    }
}

impl super::Corpse {
    /// Its body has gone `shift` further: so do where it lies and what a hit on it meets.
    fn moved(&mut self, shift: Vec3) {
        self.position += shift;
        if let Some(body) = self.body.as_mut() {
            for (volume, _) in &mut body.volumes {
                *volume += shift;
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_corpse_fall_tests.rs"]
pub(super) mod tests;
