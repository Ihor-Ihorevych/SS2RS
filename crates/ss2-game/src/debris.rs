//! The pieces thrown by a model that breaks (T09-160): the `CDFXDebris` effects of its
//! destruction configuration (`docs/re/destruction.md`; the choice of a piece's place, way,
//! speed, turning and time checked against the engine module).
//!
//! Presentation only: nothing in the game depends on where a piece is. **Stand-ins:** a piece is a
//! point that falls, bounces off the static level losing most of its speed and then lies; it does
//! not hurt, has no trail and no sound of its own, and just goes when its time is up.

use ss2_core::math::{Quat, Vec3};
use ss2_format_mdl::{DestructionConfig, DestructionDebris, Spread, WeightedDebris};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::{Vfs, VfsPath};

/// A model that broke: where it stood, for the presentation to play its destruction effects.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelBreak {
    /// The `.mdl` whose phase broke.
    pub model: String,
    /// Its origin.
    pub position: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// Its size factor.
    pub stretch: f32,
}

impl ModelBreak {
    /// The world position of `point` of the model.
    #[must_use]
    pub fn place(&self, point: Vec3) -> Vec3 {
        self.position + self.rotation * (point * self.stretch)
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

/// The most pieces at once; the oldest goes first.
pub const MAX_PIECES: usize = 256;
/// The share of its speed a piece keeps when it meets something.
const BOUNCE: f32 = 0.35;
/// A piece slower than this on a floor lies still, metres a second.
const REST_SPEED: f32 = 1.5;
/// How far off a surface a piece stays, metres.
const SKIN: f32 = 0.05;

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
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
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
    resting: bool,
}

/// Every piece there is.
#[derive(Clone, Debug, Default)]
pub struct Debris {
    pieces: Vec<Piece>,
    rolls: Rolls,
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

impl Debris {
    /// The pieces there are, oldest first.
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Throw the pieces of `effect` of the model that broke `at`.
    pub fn spawn(&mut self, effect: &DestructionDebris, at: &ModelBreak) {
        for off in spread_places(effect.spread, &mut self.rolls) {
            let Some(what) = choose(&effect.alternatives, self.rolls.roll()) else {
                return;
            };
            let position = at.place(effect.translation + effect.rotation * off);
            // Several places throw away from their middle unless the file fixes the way.
            let own = if what.fixed_direction || off.length_squared() < 1e-6 {
                what.direction
            } else {
                off
            };
            let way = at.rotation * effect.rotation * own.normalize_or(Vec3::NEG_Z);
            let [heading, pitch, bank] = what.disturbance.map(|range| self.rolls.within(range));
            let velocity = disturbed(way, heading, pitch, bank) * self.rolls.within(what.speed);
            let mut turn = || self.rolls.within(what.spin).to_radians();
            let spin = Vec3::new(turn(), turn(), turn());
            let stretch = self.rolls.within(what.stretch) * at.stretch;
            let left = self.rolls.within(what.life);
            if !(position.is_finite() && velocity.is_finite() && spin.is_finite())
                || !(left > 0.0 && stretch > 0.0)
            {
                continue;
            }
            if self.pieces.len() >= MAX_PIECES {
                self.pieces.remove(0);
            }
            self.pieces.push(Piece {
                model: what.model.clone(),
                position,
                rotation: (at.rotation * effect.rotation).normalize(),
                stretch,
                velocity,
                spin,
                left,
                resting: false,
            });
        }
    }

    /// Throw one piece of `model` (T09-215: a tool that flew off a character): from `position`
    /// turned as `rotation`, at `velocity` turning `spin` radians a second about each axis, for
    /// `life` seconds.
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
    ) {
        if !(position.is_finite() && velocity.is_finite() && spin.is_finite())
            || !(life > 0.0 && stretch > 0.0)
        {
            return;
        }
        if self.pieces.len() >= MAX_PIECES {
            self.pieces.remove(0);
        }
        self.pieces.push(Piece {
            model: model.to_string(),
            position,
            rotation: rotation.normalize(),
            stretch,
            velocity,
            spin,
            left: life,
            resting: false,
        });
    }

    /// Move every piece `dt` seconds under `gravity` against the static level of `world`.
    pub fn step(&mut self, world: &dyn SpatialQuery, gravity: Vec3, dt: f32) {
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
            p.velocity += gravity * dt;
            let delta = p.velocity * dt;
            let hit = Ray::new(p.position, delta)
                .and_then(|ray| world.raycast(&ray, delta.length() + SKIN, &statics));
            match hit {
                Some(hit) => {
                    p.position = hit.point + hit.normal * SKIN;
                    let into = p.velocity.dot(hit.normal);
                    p.velocity = (p.velocity - hit.normal * (2.0 * into)) * BOUNCE;
                    p.spin *= BOUNCE;
                    p.resting = hit.normal.y > 0.5 && p.velocity.length() < REST_SPEED;
                }
                None => p.position += delta,
            }
            p.rotation = (Quat::from_scaled_axis(p.spin * dt) * p.rotation).normalize();
        }
        self.pieces.retain(|p| p.left > 0.0);
    }
}

#[cfg(test)]
#[path = "debris_tests.rs"]
mod tests;
