//! The pieces thrown by a model that breaks (T09-160): the `CDFXDebris` effects of its
//! destruction configuration (`docs/re/destruction.md`; the choice of a piece's place, way,
//! speed, turning and time checked against the engine module).
//!
//! Presentation only: nothing in the game depends on where a piece is. A piece whose model has a
//! mechanism is a box that tumbles over its corners and comes to lie on a side (`debris_box`,
//! T07-007). **Stand-ins:** one without is a point that falls, bounces off the static level losing
//! most of its speed and then lies; no piece hurts or has a sound of its own.
//!
//! **A piece breaks** (T09-201, the original's `ExplodeAndDie`): when it touches the level harder
//! than its toughness takes ([`breaks_on_touch`]) and, if its file says so, when its time is up.
//! The break is the piece's own model breaking: [`Debris::take_broken`] gives it as a
//! [`ModelBreak`] for the presentation to play the model's destruction configuration (a puff and
//! a sound for flesh and gibs, a piece's own pieces). A piece that does not break just goes when
//! its time is up. Stand-in: only the static level is touched (no puppet, prop or player).
//!
//! **In water** (T07-064): a piece falls into a fluid box and is lifted by it by the density of its model's
//! mechanism (its mass over the volume of its hulls, [`piece_body`]), so a light plank floats and a
//! heavy lump sinks, as the original's rigid pieces do under the solver's fluid force. A debris
//! entity has no splash of its own (only props do). The lift and the drag are the stand-ins of
//! [`crate::fluids`].

#[path = "debris_box.rs"]
pub(crate) mod boxes;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_mdl::{DestructionConfig, DestructionDebris, Spread, WeightedDebris};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::{Vfs, VfsPath};

use crate::fluids::{self, Soak};
use crate::free_body::Wet;
use crate::prop_hulls::{DEFAULT_MECHANISM, PropMechanism, body_surface, bounds_of};

/// A model that broke: where it stood, for the presentation to play its destruction effects.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModelBreak {
    /// The `.mdl` whose phase broke.
    pub model: String,
    /// Its origin.
    pub position: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// Its size factor.
    pub stretch: f32,
    /// Where the bones named by its effects were as it broke, lower-case name and bone-to-model matrix. Only a
    /// model that was animated (a puppet) has any; an effect on a bone not listed sits at the model's origin.
    #[serde(default)]
    pub bones: Vec<(String, Mat4)>,
    /// It breaks without pieces of its own: a piece that made room for a new one ([`Debris::set_limit`]).
    #[serde(default)]
    pub bare: bool,
    /// How fast it was moving as it broke, metres a second: the pieces of a debris effect that transfers velocity
    /// fly with it. A co-op client is not told it.
    #[serde(default)]
    pub velocity: Vec3,
}

impl ModelBreak {
    /// A model that broke with no bone poses known.
    #[must_use]
    pub fn new(model: String, position: Vec3, rotation: Quat, stretch: f32) -> Self {
        Self {
            model,
            position,
            rotation,
            stretch,
            bones: Vec::new(),
            bare: false,
            velocity: Vec3::ZERO,
        }
    }

    /// The world position of `point` of the model.
    #[must_use]
    pub fn place(&self, point: Vec3) -> Vec3 {
        self.position + self.rotation * (point * self.stretch)
    }

    /// The placement (translation, rotation) of a distribution placed at `translation` and `rotation` on `bone`,
    /// in the model's own space: the bone's pose as it broke, then the distribution's own placement relative to
    /// the bone. A distribution with no bone, or on one whose pose is not known, is placed as stored.
    #[must_use]
    pub fn on_bone(&self, bone: &str, translation: Vec3, rotation: Quat) -> (Vec3, Quat) {
        let pose = (!bone.is_empty())
            .then(|| {
                self.bones
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(bone))
            })
            .flatten();
        let Some((_, pose)) = pose else {
            return (translation, rotation);
        };
        let (_, turn, origin) = pose.to_scale_rotation_translation();
        let (place, turned) = (origin + turn * translation, (turn * rotation).normalize());
        if place.is_finite() && turned.is_finite() {
            (place, turned)
        } else {
            (translation, rotation)
        }
    }
}

/// The destruction configuration for the PC of the model at `path`.
#[must_use]
pub fn destruction_of(vfs: &dyn Vfs, path: &str) -> Option<DestructionConfig> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    ss2_format_mdl::destruction_particles(&bytes)
        .ok()?
        .into_iter()
        .find(DestructionConfig::is_for_pc)
}

/// What a piece weighs against water (T07-064): its model's mechanism at stretch 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PieceBody {
    /// The density of its body's material, kilograms per cubic metre ([`crate::fluids`]); 0 when
    /// unknown (the piece is then not lifted).
    pub density: f32,
    /// The height of the box round its hulls, metres; 0 when unknown.
    pub size: f32,
    /// Its mass in kilograms (T09-303: what a blast's impulse is shared by); 0 when unknown.
    pub mass: f32,
    /// Half the box round its hulls, metres; 0 when unknown (the piece then moves as a point).
    pub half: Vec3,
    /// The middle of that box in the model's own space.
    pub centre: Vec3,
}

impl PieceBody {
    /// The same for the model drawn `stretch` times its size: the mass grows with the size.
    fn at_size(self, stretch: f32) -> Self {
        Self {
            density: self.density,
            size: self.size * stretch,
            mass: self.mass * stretch,
            half: self.half * stretch,
            centre: self.centre * stretch,
        }
    }
}

/// What the model at `path` weighs, from its mechanism template (`None` for a model with none).
#[must_use]
pub fn piece_body(vfs: &dyn Vfs, path: &str) -> Option<PieceBody> {
    let file = |p: &str| vfs.read(&VfsPath::new(p).ok()?).ok();
    let mechanism = PropMechanism::read(&file(path)?, DEFAULT_MECHANISM, &file).ok()?;
    let hulls: Vec<_> = mechanism
        .hulls
        .iter()
        .map(|h| h.place(Vec3::ZERO, Quat::IDENTITY, 1.0))
        .collect();
    let bounds = bounds_of(&hulls)?;
    Some(PieceBody {
        density: body_surface(vfs, path).unwrap_or_default().density,
        size: bounds.half_extents().y * 2.0,
        mass: mechanism.mass.max(0.0),
        half: bounds.half_extents(),
        centre: bounds.center(),
    })
}

/// The most pieces at once unless the player chose otherwise ([`Debris::set_limit`]): the original's
/// `sam_ctMaxDebris`.
pub const MAX_PIECES: usize = 20;
/// The most speed a blast's impulse adds to a piece, metres a second. A safety bound for the
/// stepping (a piece must not cross a thin wall in one tick), not a rule of the original: the
/// push is the impulse over the piece's mass, and the masses of the pieces' models (5 to 300 kg)
/// against the death records' impulses (1,000 to 2,000) make the heavy ones fly at 10 to 70 m/s.
pub const MAX_BLAST_SPEED: f32 = 100.0;
/// The share of its speed a piece keeps when it meets something.
pub(crate) const BOUNCE: f32 = 0.35;
/// A piece slower than this on a floor lies still, metres a second.
const REST_SPEED: f32 = 1.5;
/// A piece in water takes this many steps of a tick.
const WET_STEPS: u32 = 4;
/// `DebrisCollision` of a piece that collides with everything (the category `debris_with_all`):
/// the only pieces a force field meets. Solids only (1) and nothing (0) are not met.
pub const COLLIDES_WITH_ALL: u32 = 3;
/// How far off a surface a piece stays, metres.
const SKIN: f32 = 0.05;
/// The touch speed a normally tough piece breaks above, metres a second
/// (`ggp_fNormalDebrisBreakVelocity`).
pub const BREAK_VELOCITY: f32 = 4.0;

/// Whether a piece of `toughness` (`DebrisToughness`: 0 always breaks, 1 easy, 2 normal, 3 tough,
/// 4 never) breaks as it touches the level at `speed` metres a second: easy above half
/// [`BREAK_VELOCITY`], normal above it, tough above twice it.
#[must_use]
pub fn breaks_on_touch(toughness: u32, speed: f32) -> bool {
    match toughness {
        0 => true,
        1 => speed > BREAK_VELOCITY * 0.5,
        2 => speed > BREAK_VELOCITY,
        3 => speed > BREAK_VELOCITY * 2.0,
        _ => false,
    }
}

/// A repeatable stream of numbers in `0..1` (SplitMix64).
#[derive(Clone, Copy, Debug, Default)]
pub struct Rolls(u64);

impl Rolls {
    /// A stream that starts from `seed` (T09-215: the throw of a tool, seeded by who and when).
    #[must_use]
    pub fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    /// The next number between `low` and `high`.
    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        self.within([low, high])
    }

    /// The next number.
    pub fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn within(&mut self, range: [f32; 2]) -> f32 {
        range[0] + (range[1] - range[0]) * self.roll()
    }
}

/// The places of `spread` about its placement, in the placement's own frame.
#[must_use]
pub fn spread_places(spread: Spread, rolls: &mut Rolls) -> Vec<Vec3> {
    match spread {
        Spread::Point => vec![Vec3::ZERO],
        Spread::Box { size, count } => (0..count)
            .map(|_| Vec3::new(rolls.roll() - 0.5, rolls.roll() - 0.5, rolls.roll() - 0.5) * size)
            .collect(),
        Spread::Line {
            length,
            radius,
            count,
        } => (0..count)
            .map(|i| {
                let along = if count > 1 {
                    i as f32 / (count - 1) as f32 - 0.5
                } else {
                    0.0
                };
                let (sin, cos) = (rolls.roll() * std::f32::consts::TAU).sin_cos();
                let off = rolls.roll() * radius;
                Vec3::new(along * length, cos * off, sin * off)
            })
            .collect(),
        Spread::Sphere {
            radius,
            heading,
            pitch,
            count,
        } => (0..count)
            .map(|_| {
                let way = Quat::from_rotation_y(rolls.within(heading).to_radians())
                    * Quat::from_rotation_x(rolls.within(pitch).to_radians());
                way * Vec3::NEG_Z * rolls.within(radius)
            })
            .collect(),
    }
}

/// One piece in the air or lying.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Piece {
    /// Which piece this is, for what follows it.
    pub id: u64,
    /// The `.pfx` that trails it while it flies.
    pub trail: Option<String>,
    /// Its `.mdl`.
    pub model: String,
    /// Where it is.
    pub position: Vec3,
    /// How it is turned.
    pub rotation: Quat,
    /// Its size factor.
    pub stretch: f32,
    velocity: Vec3,
    /// Radians a second about each axis.
    spin: Vec3,
    /// Seconds it has left.
    left: f32,
    /// `DebrisToughness` ([`breaks_on_touch`]).
    toughness: u32,
    /// It breaks when its time is up (`en_bExplodeOnTimer`) instead of just going.
    explode_on_timer: bool,
    /// `DebrisCollision` ([`COLLIDES_WITH_ALL`]).
    collision: u32,
    resting: bool,
    /// How long a box has been still on the ground, seconds.
    still: f32,
    /// What it weighs against water and its box, at its own size.
    body: PieceBody,
}

/// Every piece there is.
#[derive(Clone, Debug)]
pub struct Debris {
    pieces: Vec<Piece>,
    /// The most pieces kept.
    limit: usize,
    rolls: Rolls,
    made: u64,
    /// The pieces that broke and are not yet taken ([`Self::take_broken`]).
    broken: Vec<ModelBreak>,
}

impl Default for Debris {
    fn default() -> Self {
        Self {
            pieces: Vec::new(),
            limit: MAX_PIECES,
            rolls: Rolls::default(),
            made: 0,
            broken: Vec::new(),
        }
    }
}

/// One of `alternatives`, by their weights.
fn choose(alternatives: &[WeightedDebris], roll: f32) -> Option<&WeightedDebris> {
    let total: i64 = alternatives.iter().map(|a| a.weight.max(0)).sum();
    let mut at = (roll * total as f32) as i64;
    alternatives
        .iter()
        .find(|a| {
            at -= a.weight.max(0);
            at < 0
        })
        .or_else(|| alternatives.last())
}

/// `way` turned by `heading`, `pitch` and `bank` degrees from where it points.
fn disturbed(way: Vec3, heading: f32, pitch: f32, bank: f32) -> Vec3 {
    let along = Quat::from_rotation_y((-way.x).atan2(-way.z))
        * Quat::from_rotation_x(way.y.clamp(-1.0, 1.0).asin());
    let off = Quat::from_rotation_y(heading.to_radians())
        * Quat::from_rotation_x(pitch.to_radians())
        * Quat::from_rotation_z(bank.to_radians());
    along * off * Vec3::NEG_Z
}

/// The force impulse of a blast (a death record's `pdp_fExplosionForceImpulse` and the radii of
/// its explosion).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlastPush {
    /// The impulse at full strength.
    pub impulse: f32,
    /// How much of the way it pushes is up: the push is along away-from-the-centre plus up times this.
    pub up_ratio: f32,
    /// Metres from the centre up to which the push is at full strength.
    pub hotspot: f32,
    /// Metres from the centre where the push falls to 0.
    pub falloff: f32,
}

impl BlastPush {
    /// The share of the impulse a body `distance` metres from the centre gets: all of it up to the
    /// hot spot, then falling linearly to nothing at the fall-off.
    #[must_use]
    pub fn share_at(&self, distance: f32) -> f32 {
        if self.falloff.is_nan() || self.falloff <= 0.0 {
            0.0
        } else if distance <= self.hotspot {
            1.0
        } else if distance < self.falloff {
            (self.falloff - distance) / (self.falloff - self.hotspot)
        } else {
            0.0
        }
    }
}

impl Debris {
    /// The pieces there are, oldest first.
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Keep at most `limit` pieces; 0 makes no pieces at all (the original's `sam_bEnableDebris` off).
    /// The oldest over a lowered limit just go.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        let over = self.pieces.len().saturating_sub(limit);
        self.pieces.drain(..over);
    }

    /// Lay the pieces of a saved game in place of those there are, the newest of them up to the limit.
    pub fn restore(&mut self, pieces: Vec<Piece>) {
        self.made = pieces.iter().map(|p| p.id).fold(self.made, u64::max);
        self.pieces = pieces;
        self.set_limit(self.limit);
    }

    /// Whether one more piece may be made. At the limit the oldest makes room: it breaks at once,
    /// with its model's effects and without pieces of its own ([`ModelBreak::bare`]).
    fn make_room(&mut self) -> bool {
        if self.limit == 0 {
            return false;
        }
        if self.pieces.len() >= self.limit {
            let old = self.pieces.remove(0);
            let mut broke = ModelBreak::new(old.model, old.position, old.rotation, old.stretch);
            broke.bare = true;
            self.broken.push(broke);
        }
        true
    }

    /// Throw the pieces of `effect` of the model that broke `at`.
    pub fn spawn(&mut self, effect: &DestructionDebris, at: &ModelBreak) {
        self.spawn_weighing(effect, at, &|_| PieceBody::default());
    }

    /// [`Self::spawn`], with `body` saying what each piece model weighs against water (T07-064).
    pub fn spawn_weighing(
        &mut self,
        effect: &DestructionDebris,
        at: &ModelBreak,
        body: &dyn Fn(&str) -> PieceBody,
    ) {
        // On a bone the distribution turns with the bone as it was posed.
        let (translation, turned) = at.on_bone(&effect.bone, effect.translation, effect.rotation);
        for off in spread_places(effect.spread, &mut self.rolls) {
            let Some(what) = choose(&effect.alternatives, self.rolls.roll()) else {
                return;
            };
            let position = at.place(translation + turned * off);
            // Several places throw away from their middle unless the file fixes the way.
            let own = if what.fixed_direction || off.length_squared() < 1e-6 {
                what.direction
            } else {
                off
            };
            // A way the file fixes is one of the world, however the model is turned (T09-829).
            let turn_with_model = if what.fixed_direction {
                Quat::IDENTITY
            } else {
                at.rotation * turned
            };
            let way = turn_with_model * own.normalize_or(Vec3::NEG_Z);
            let [heading, pitch, bank] = what.disturbance.map(|range| self.rolls.within(range));
            let mut velocity = disturbed(way, heading, pitch, bank) * self.rolls.within(what.speed);
            // The original adds the breaker's velocity to the piece's own throw, as the breaker moved.
            if effect.transfer_velocity {
                velocity += at.velocity;
            }
            let mut turn = || self.rolls.within(what.spin).to_radians();
            let spin = Vec3::new(turn(), turn(), turn());
            let stretch = self.rolls.within(what.stretch) * at.stretch;
            let left = self.rolls.within(what.life);
            if !(position.is_finite() && velocity.is_finite() && spin.is_finite())
                || !(left > 0.0 && stretch > 0.0)
            {
                continue;
            }
            if !self.make_room() {
                return;
            }
            let own = body(&what.model);
            self.made += 1;
            self.pieces.push(Piece {
                id: self.made,
                trail: what.trail.clone(),
                model: what.model.clone(),
                position,
                rotation: (at.rotation * turned).normalize(),
                stretch,
                velocity,
                spin,
                left,
                toughness: what.toughness,
                explode_on_timer: what.explode_on_timer,
                collision: what.collision,
                resting: false,
                still: 0.0,
                body: own.at_size(stretch),
            });
        }
    }

    /// How many pieces were ever thrown: the mark for [`Self::blast`] to push the ones thrown after it.
    #[must_use]
    pub fn thrown(&self) -> u64 {
        self.made
    }

    /// An explosion at `centre` pushes the pieces thrown since `since` ([`Self::thrown`], T09-303,
    /// T09-319). The force the radius-damage service gives a body it reaches is
    /// `normalize(away from the centre + up x up_ratio) x impulse x share`, where the share is 1
    /// up to `hotspot` metres from the centre, then falls linearly to 0 at `falloff` metres, and
    /// the body is not reached at all when its nearest point is beyond `falloff` (a blast with a
    /// `falloff` of 0 reaches nothing). The body gains that impulse over its mass as speed.
    ///
    /// **Stand-ins:** the distance is from the centre to the piece's middle less half its height
    /// (the original measures to the nearest point of the hull, found with rays, and that no
    /// wall stands between); the push acts at the middle, so it gives no spin; the speed gained
    /// is at most [`MAX_BLAST_SPEED`]; a piece whose model has no mass is not pushed.
    pub fn blast(&mut self, since: u64, centre: Vec3, push: BlastPush) {
        if !(push.impulse > 0.0 && push.impulse.is_finite()) {
            return;
        }
        for p in self.pieces.iter_mut().filter(|p| p.id > since) {
            if p.body.mass <= 0.0 || p.body.mass.is_nan() {
                continue;
            }
            let to = p.position - centre;
            let reach = (to.length() - p.body.size.max(0.0) * 0.5).max(0.0);
            let share = push.share_at(reach);
            if share <= 0.0 {
                continue;
            }
            let away = to.normalize_or(Vec3::Y);
            let way = (away + Vec3::Y * push.up_ratio).normalize_or(Vec3::Y);
            let speed = (push.impulse * share / p.body.mass).min(MAX_BLAST_SPEED);
            p.velocity += way * speed;
            p.resting = false;
            p.still = 0.0;
        }
    }

    /// Throw one piece of `model` (T09-215: a tool that flew off a character): from `position`
    /// turned as `rotation`, at `velocity` turning `spin` radians a second about each axis, for
    /// `life` seconds, then breaks by its model's destruction configuration
    /// ([`Self::take_broken`]; T09-218: every debris creator of the tool files says so,
    /// `dtec_bExplodeOnTimer`, and none names a trail). `body` is what its model weighs and its
    /// box ([`piece_body`]).
    #[allow(clippy::too_many_arguments)]
    pub fn fling(
        &mut self,
        model: &str,
        position: Vec3,
        rotation: Quat,
        stretch: f32,
        velocity: Vec3,
        spin: Vec3,
        life: f32,
        body: PieceBody,
    ) {
        if !(position.is_finite() && velocity.is_finite() && spin.is_finite())
            || !(life > 0.0 && stretch > 0.0)
        {
            return;
        }
        if !self.make_room() {
            return;
        }
        self.made += 1;
        self.pieces.push(Piece {
            id: self.made,
            trail: None,
            model: model.to_string(),
            position,
            rotation: rotation.normalize(),
            stretch,
            velocity,
            spin,
            left: life,
            toughness: 4,
            explode_on_timer: true,
            // Stand-in: the collision mode of a tool's debris creator was not read; solids only.
            collision: 1,
            resting: false,
            still: 0.0,
            body: body.at_size(stretch),
        });
    }

    /// Let `push(middle, velocity, mass)` move the pieces that collide with everything
    /// ([`COLLIDES_WITH_ALL`]) and have a mass (T09-415: a force field): it answers the new
    /// velocity and the newtons on a body at that speed. A lying piece stays unless the push
    /// beats the friction of its weight under `gravity`. A piece it moves keeps
    /// [`crate::force_fields::SPIN_KEPT`] of its spin. Called before [`Self::step`].
    pub fn push(&mut self, gravity: f32, push: impl Fn(Vec3, Vec3, f32) -> Option<(Vec3, f32)>) {
        for p in &mut self.pieces {
            if p.collision != COLLIDES_WITH_ALL || p.body.mass.is_nan() || p.body.mass <= 0.0 {
                continue;
            }
            let Some((velocity, newtons)) = push(p.middle(), p.velocity, p.body.mass) else {
                continue;
            };
            if p.resting {
                if newtons <= boxes::FRICTION * p.body.mass * gravity {
                    continue;
                }
                p.resting = false;
                p.still = 0.0;
            }
            p.velocity = velocity;
            p.spin *= crate::force_fields::SPIN_KEPT;
        }
    }

    /// Move every piece `dt` seconds under `gravity` against the static level of `world`.
    pub fn step(&mut self, world: &dyn SpatialQuery, gravity: Vec3, dt: f32) {
        self.step_in_water(world, gravity, dt, &|_, _| None);
    }

    /// [`Self::step`] with water (T07-064): `water(feet, height)` is the fluid a body of that height standing at
    /// `feet` is in, if any.
    pub fn step_in_water(
        &mut self,
        world: &dyn SpatialQuery,
        gravity: Vec3,
        dt: f32,
        water: &dyn Fn(Vec3, f32) -> Option<Soak>,
    ) {
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        let statics = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        for p in &mut self.pieces {
            p.left -= dt;
            if p.resting {
                continue;
            }
            if p.left <= 0.0 {
                continue;
            }
            // A piece in water moves in finer steps: its lift is a stiff spring at the surface.
            let wet = p.wet(water).is_some();
            let steps = if wet {
                WET_STEPS
            } else if p.is_box() {
                ((dt / boxes::LONGEST_STEP).ceil() as u32).clamp(1, boxes::MOST_STEPS)
            } else {
                1
            };
            let h = dt / steps as f32;
            for _ in 0..steps {
                let wet = Wet::of(p.wet(water), p.body.density);
                let left = fluids::damping_over(wet.damping, h);
                p.velocity += gravity * (h * (1.0 - wet.lift));
                p.velocity *= left;
                p.spin *= left;
                // `DC_IGNORE_ALL`: it meets nothing, so it neither lies down nor breaks on a touch.
                if p.collision == 0 {
                    p.position += p.velocity * h;
                    p.rotation = (Quat::from_scaled_axis(p.spin * h) * p.rotation).normalize();
                    continue;
                }
                if p.is_box() {
                    if let Some(speed) = p.tumble(world, &statics, h)
                        && breaks_on_touch(p.toughness, speed)
                    {
                        p.left = 0.0;
                        p.explode_on_timer = true;
                        break;
                    }
                    if p.resting {
                        break;
                    }
                    continue;
                }
                let delta = p.velocity * h;
                let hit = Ray::new(p.position, delta)
                    .and_then(|ray| world.raycast(&ray, delta.length() + SKIN, &statics));
                match hit {
                    Some(hit) => {
                        p.position = hit.point + hit.normal * SKIN;
                        // A touch hard enough breaks it (T09-201): it ends here.
                        if breaks_on_touch(p.toughness, p.velocity.length()) {
                            p.left = 0.0;
                            p.explode_on_timer = true;
                            break;
                        }
                        let into = p.velocity.dot(hit.normal);
                        p.velocity = (p.velocity - hit.normal * (2.0 * into)) * BOUNCE;
                        p.spin *= BOUNCE;
                        p.resting = hit.normal.y > 0.5 && p.velocity.length() < REST_SPEED;
                    }
                    None => p.position += delta,
                }
                p.rotation = (Quat::from_scaled_axis(p.spin * h) * p.rotation).normalize();
                if p.resting {
                    break;
                }
            }
        }
        // A piece whose time is up breaks if it is made to (a touch that broke it set both).
        let broken = &mut self.broken;
        self.pieces.retain(|p| {
            if p.left > 0.0 {
                return true;
            }
            if p.explode_on_timer {
                let mut broke = ModelBreak::new(p.model.clone(), p.position, p.rotation, p.stretch);
                broke.velocity = p.velocity;
                broken.push(broke);
            }
            false
        });
    }

    /// The pieces that broke since the last call, oldest first (T09-201): each is its model
    /// breaking where it lay, to play the model's destruction configuration.
    pub fn take_broken(&mut self) -> Vec<ModelBreak> {
        std::mem::take(&mut self.broken)
    }
}

impl Piece {
    /// How it flies, metres a second; `None` once it lies still.
    #[must_use]
    pub fn flying(&self) -> Option<Vec3> {
        (!self.resting).then_some(self.velocity)
    }

    /// The fluid the piece's box is in and the fraction of it under (`None` out of water or with
    /// no known size).
    fn wet(&self, water: &dyn Fn(Vec3, f32) -> Option<Soak>) -> Option<Soak> {
        let size = self.body.size;
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let feet = self.middle() - Vec3::Y * (size * 0.5);
        water(feet, size)
    }
}

#[cfg(test)]
#[path = "debris_tests.rs"]
mod tests;
