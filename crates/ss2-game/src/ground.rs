//! Puppets follow the ground (roadmap T09-125).
//!
//! Until this module a puppet moved in the horizontal plane at the height it was placed at for
//! its whole life: nothing put it on the floor, stepped it up a stair or down a slope, let it fall
//! off a ledge or stopped it at a wall. [`Ground`] is the per-puppet state of that, and
//! [`Ground::resolve`] the one step the movement step ([`crate::entities::GameplayWorld::think_ai`])
//! takes after its mover has said where the puppet wants to go: it answers where the puppet is
//! after standing on, climbing, descending or falling to that place.
//!
//! **What the original does.** A legged puppet is a rigid body of the engine's physics (a hull
//! driven by a motion joint, `docs/re/puppet-legged-classes.md`; its movement step reads the
//! level's gravity for the auto-jump over a small obstacle): the world's gravity pulls it, the
//! level's collision carries it, and what this module calls the step, the slope and the fall is
//! whatever that solver does with the hull. The record's heights are read by the brain and the
//! navigation (`ma_fStepUpHeight2`, `ma_fStepDownHeight`: the limits of a link of the mesh,
//! `behavior-navigation-mover.md`), by the auto-jump (rays against the level, compared with the
//! record's maximum slope for a jump) and by the fall bookkeeping (`ma_fAllowedFallHeight`: the
//! drop that costs nothing, `player-movement-constants.md`; no fall damage of a puppet was found
//! in the code, `puppet-damage.md` 6.3). There is no solver here, so this is a **kinematic
//! stand-in** for it, built from the same numbers; each rule says what it is.
//!
//! **The rules** (heights in metres; a puppet's position is its feet):
//!
//! - **Standing.** The floor under a puppet is the first surface of the level's static collision
//!   that a ray cast straight down from its step-up height finds ([`GroundEnv`]); the mesh's own
//!   plane ([`ss2_world::nav::NavGraph::floor_within`]) stands in where the collision has no
//!   surface in reach (a test world, a gap of the level's collision). A puppet that moved is put
//!   on the floor under its new place when that is no more than its step-up height above its
//!   feet (a stair, a ramp) and, going down, no more than [`SNAP_DROP`] plus the length of the step
//!   below them (a stair or a 45 degree ramp down is walked, not fallen).
//! - **What is not a floor.** A surface steeper than [`CLIMBABLE_COS`] (the walker's own 45
//!   degrees, a **stand-in**: the record's slope is only for jumping) that rises more than that
//!   allowance above the feet is a wall or a decoration (a trunk, a rock, the rim of a bank), and
//!   the probe sees through it: climbing it step after step would walk a puppet up a wall.
//! - **A step above the limit.** A wall higher than the step-up height stops the puppet short by
//!   its body radius ([`BODY_RADIUS`]) and it slides along it: a ray cast along the move at the
//!   step-up height tells what rises above what the puppet can climb. A puppet that walks a route
//!   of the navigation mesh is not asked ([`Ground::resolve_with`]): the mesh's authors made the
//!   route walkable, and where the level's collision disagrees (a door the original opens, a
//!   decoration) the route wins.
//! - **A ledge.** A drop deeper than the stairs' allowance is a fall: the puppet goes on with its
//!   move, gravity ([`crate::entities::GameplayWorld::set_gravity`], the level's own) pulls it and it
//!   lands on the floor it reaches ([`Ground::last_fall`] keeps the height it fell). A puppet
//!   walks off a ledge no deeper than the larger of its record's step-down height and allowed
//!   fall height (the navigation sends it down a link of the mesh of up to the first); a deeper
//!   one is an edge it stops at, as at a wall. A puppet that appears in the air (a spawner's
//!   copy, a level that places one there) falls from any height.
//! - **Not touched**: fliers and aircraft (the air medium), fixed mounts, and a puppet that
//!   nothing knows a floor for (it keeps the height it has, as before this module).
//!
//! **Stand-ins, labelled**: the climbable slope (45 degrees), the stairs' drop allowance, the body
//! radius and the wall probe's height; a floor is the static world only (a platform or a door under
//! a puppet is not one, T07-056 carries riders); the air control of a fall (the horizontal move
//! goes on while it falls); no pose or animation for a fall (the animation intent is the run or the
//! idle of the horizontal speed); and the puppet's own size: the collision is probed with rays,
//! not with the hull.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_world::nav::NavGraph;

/// The cosine of the steepest surface a puppet climbs by its step-up height (the walker's own 45
/// degrees, `ss2_physics::controller::WalkConfig::PROVISIONAL`; the record's slope is the jump's, a
/// **stand-in**): a steeper surface that rises more than a step's allowance above a puppet's feet
/// is a wall or a decoration (a trunk, a rock), not a floor to climb.
pub const CLIMBABLE_COS: f32 = 0.707;
/// The drop, metres, a puppet takes without leaving the ground (a stair's riser); a slope down is
/// allowed on top of it by the length of the step (**stand-in**).
pub const SNAP_DROP: f32 = 0.35;
/// How far under a puppet whose floor is not known yet the search for one goes, metres (a
/// puppet in the sky falls to the level's floor from any height).
pub const SEARCH_DEPTH: f32 = 1_000.0;
/// The body radius a puppet keeps from a wall, metres (**stand-in**: under half the width of the
/// 1 m doorways of the navigation meshes).
pub const BODY_RADIUS: f32 = 0.4;
/// The highest the wall probe goes above the feet, metres: a puppet with a bigger step-up height
/// is still stopped by what is higher than this (a ceiling is not a wall).
pub const WALL_PROBE_CAP: f32 = 2.5;
/// The wall probe runs this far above the step-up height, metres.
pub const WALL_PROBE_LIFT: f32 = 0.05;
/// A fall longer than this is given up (the puppet keeps its height), metres.
pub const FALL_GIVE_UP: f32 = 1_000.0;
/// How many steep surfaces in a column a floor probe sees through.
const MAX_SEE_THROUGH: usize = 4;
/// A puppet that moves less than this, metres, stands.
const MOVE_EPSILON: f32 = 1e-5;
/// Ticks a puppet with no floor found waits before it looks again while it does not move.
const LOOK_AGAIN_TICKS: u8 = 20;

/// What the puppet's record says about heights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// `ma_fStepUpHeight2`: the highest step climbed.
    pub step_up: f32,
    /// `ma_fStepDownHeight`: the deepest drop the navigation sends the puppet down.
    pub step_down: f32,
    /// `ma_fAllowedFallHeight`: the drop that costs nothing.
    pub fall: f32,
}

impl Limits {
    /// The deepest ledge a puppet walks off: the larger of its step-down and its allowed fall.
    #[must_use]
    pub fn walk_off(&self) -> f32 {
        self.step_down.max(self.fall).clamp(0.0, SEARCH_DEPTH)
    }
}

impl Default for Limits {
    /// The labelled defaults of a puppet without a record: the navigation's own step limits and
    /// the player's allowed fall of 2.5 m.
    fn default() -> Self {
        Self {
            step_up: crate::navigation::DEFAULT_STEP_UP,
            step_down: crate::navigation::DEFAULT_STEP_DOWN,
            fall: DEFAULT_FALL_HEIGHT,
        }
    }
}

/// The gravity of the retail levels, metres per second squared (`(0, -30, 0)`, `wld-root.md`).
pub const DEFAULT_GRAVITY: f32 = 30.0;
/// `ma_fAllowedFallHeight` of a puppet without a record (the value of most legged records).
pub const DEFAULT_FALL_HEIGHT: f32 = 2.5;

/// What a floor was found from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The level's static collision.
    Collision,
    /// The navigation mesh's plane.
    Mesh,
}

/// How a puppet stands in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Footing {
    /// Nothing is known of the floor under it yet (just placed, moved from outside, or nothing
    /// under it): it keeps its height until a floor is found.
    Unknown,
    /// On a floor.
    Standing(Source),
    /// In the air.
    Falling {
        /// The vertical speed, metres per second (negative: down).
        speed: f32,
        /// The height the fall started from.
        peak: f32,
    },
}

/// Why the last move was refused (diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A wall higher than the step-up height (the move was slid along it or stopped).
    Wall,
    /// A ledge deeper than the puppet walks off.
    Ledge,
    /// No floor in reach where the collision has one under the puppet's feet.
    Hole,
}

/// What the world offers one resolve: the level's collision, the mesh and the gravity.
pub struct GroundEnv<'a, S: SpatialQuery + ?Sized> {
    /// The collision of the level (only its static part is read).
    pub physics: &'a S,
    /// The navigation mesh, the fallback floor.
    pub nav: Option<&'a NavGraph>,
    /// The magnitude of the level's gravity, metres per second squared.
    pub gravity: f32,
}

/// A floor under a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorProbe {
    /// The height of the surface.
    pub y: f32,
    /// The vertical part of its unit normal (1: flat).
    pub normal_y: f32,
    /// Where it was found.
    pub source: Source,
}

fn statics_only() -> QueryFilter {
    QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    }
}

/// Where a floor probe looks, and what it takes for a floor.
struct Window {
    /// The probe starts here, above the puppet's feet by its step-up height.
    top: f32,
    /// How far down the window goes.
    depth: f32,
    /// The puppet's feet.
    feet: f32,
    /// How far above its feet a steep surface is still taken for a floor.
    rise: f32,
    /// A walking puppet goes by the mesh's floor where the collision has none in reach; a falling
    /// one only where the collision has no surface at all.
    trust_mesh: bool,
}

impl<S: SpatialQuery + ?Sized> GroundEnv<'_, S> {
    /// The floor under `(x, z)` in `window`: the first surface of the collision under its top that
    /// is a floor (a steep surface well above the feet is seen through: it is a wall or a
    /// decoration, and the floor is what lies under it); when the collision has none in reach, the
    /// mesh's highest plane in the range, if the window trusts it (a collision surface deeper than
    /// the range, the bottom of a level, is not the floor of the place).
    fn floor(&self, x: f32, z: f32, window: &Window) -> Option<FloorProbe> {
        let bottom = window.top - window.depth;
        let mut start = window.top;
        let mut collision_below = false;
        for _ in 0..MAX_SEE_THROUGH {
            let Some(ray) = Ray::new(Vec3::new(x, start, z), Vec3::NEG_Y) else {
                break;
            };
            let Some(hit) =
                self.physics
                    .raycast(&ray, (start - bottom).max(SEARCH_DEPTH), &statics_only())
            else {
                break;
            };
            if hit.point.y < bottom {
                collision_below = true;
                break;
            }
            if hit.normal.y < CLIMBABLE_COS && hit.point.y > window.feet + window.rise {
                start = hit.point.y - 0.02;
                continue;
            }
            return Some(FloorProbe {
                y: hit.point.y,
                normal_y: hit.normal.y,
                source: Source::Collision,
            });
        }
        if collision_below && !window.trust_mesh {
            return None;
        }
        self.nav
            .and_then(|graph| graph.floor_within(x, z, bottom, window.top))
            .map(|y| FloorProbe {
                y,
                normal_y: 1.0,
                source: Source::Mesh,
            })
    }

    /// Where a horizontal move of `flat` from `at`, probed at height `y`, ends against the
    /// level's walls: the move itself, slid along a wall, or none of it.
    fn clip_to_walls(&self, at: Vec3, y: f32, flat: Vec3) -> Vec3 {
        let mut flat = flat;
        for _ in 0..2 {
            let length = flat.length();
            if length < MOVE_EPSILON {
                return Vec3::ZERO;
            }
            let direction = flat / length;
            let Some(ray) = Ray::new(Vec3::new(at.x, y, at.z), direction) else {
                return flat;
            };
            let Some(hit) = self
                .physics
                .raycast(&ray, length + 2.0 * BODY_RADIUS, &statics_only())
            else {
                return flat;
            };
            // A flat surface met sideways is a ceiling's edge or a floor's, not a wall.
            if hit.normal.y.abs() > CLIMBABLE_COS {
                return flat;
            }
            let Some(normal) = Vec3::new(hit.normal.x, 0.0, hit.normal.z).try_normalize() else {
                return flat;
            };
            let into = flat.dot(normal);
            if into >= 0.0 {
                return flat;
            }
            // The body keeps its radius from the wall's plane: what is left of the way to the
            // wall, across the plane, after this move.
            let across = -direction.dot(normal);
            if (hit.distance - length) * across >= BODY_RADIUS {
                return flat;
            }
            flat -= normal * into;
        }
        // Still blocked after sliding along the wall: the corner stops the puppet.
        Vec3::ZERO
    }
}

/// A puppet's footing and what it remembers of it (T09-125, module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    footing: Footing,
    /// Where the last resolve left the puppet: a puppet found anywhere else was put there by
    /// somebody else (placed, teleported, scripted) and its floor is looked for again.
    at: Option<Vec3>,
    /// The height of the last fall that ended, metres.
    last_fall: Option<f32>,
    /// Ticks to wait before looking for a floor again while the puppet does not move.
    wait: u8,
    /// How many moves a wall or an edge refused (diagnostics).
    refused: u32,
    /// Why the last move was refused (diagnostics).
    cause: Option<Refusal>,
}

impl Default for Ground {
    fn default() -> Self {
        Self {
            footing: Footing::Unknown,
            at: None,
            last_fall: None,
            wait: 0,
            refused: 0,
            cause: None,
        }
    }
}

impl Ground {
    /// How the puppet stands.
    #[must_use]
    pub fn footing(&self) -> Footing {
        self.footing
    }

    /// Whether the puppet is in the air.
    #[must_use]
    pub fn is_falling(&self) -> bool {
        matches!(self.footing, Footing::Falling { .. })
    }

    /// The height of the last fall that ended in a landing, metres (a hook for the fall's
    /// consequences: the original has no fall damage of a puppet that was found).
    #[must_use]
    pub fn last_fall(&self) -> Option<f32> {
        self.last_fall
    }

    /// Why the last refused move was refused (diagnostics).
    #[must_use]
    pub fn last_refusal(&self) -> Option<Refusal> {
        self.cause
    }

    /// How many moves a wall or an edge refused so far.
    #[must_use]
    pub fn refused(&self) -> u32 {
        self.refused
    }

    /// Whether [`Self::resolve`] has anything to do for a puppet at `at` that wants to stay
    /// there: nothing, for one that stands on a known floor where it was left.
    #[must_use]
    pub fn is_settled_at(&self, at: Vec3) -> bool {
        self.at == Some(at) && matches!(self.footing, Footing::Standing(_))
    }

    /// Where the puppet at `from` that wants to go to `to` (a move in the horizontal plane; the
    /// height of `to` is ignored) is after the step of `dt` seconds.
    pub fn resolve<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        self.resolve_with(env, limits, true, from, to, dt)
    }

    /// [`Self::resolve`] with the wall probe switched by `walls`: a puppet that walks a route of
    /// the navigation mesh does not ask it, since the mesh's authors made the route walkable and
    /// the level's collision is not the whole truth of it (a door that the original opens, a
    /// decoration), so a wall of the collision does not stop it; a puppet steering by itself does.
    pub fn resolve_with<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        walls: bool,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        if self.at != Some(from) {
            // Placed, teleported or moved by a script: the floor is not the one remembered.
            self.footing = Footing::Unknown;
            self.wait = 0;
        }
        let result = self.step(env, limits, walls, from, to, dt);
        self.at = Some(result);
        result
    }

    fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        walls: bool,
        from: Vec3,
        to: Vec3,
        dt: f32,
    ) -> Vec3 {
        let mut flat = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
        if !flat.is_finite() {
            return from;
        }
        let moved = flat.length() > MOVE_EPSILON;
        let standing = matches!(self.footing, Footing::Standing(_));
        if !moved && standing {
            return from;
        }
        if !moved && matches!(self.footing, Footing::Unknown) && self.wait > 0 {
            self.wait -= 1;
            return from;
        }
        if moved && walls {
            flat = self.clip(env, limits, from, flat);
            if standing && flat.length() <= MOVE_EPSILON {
                // Stopped dead by a wall: it stands where it is.
                return from;
            }
        }
        let target = Vec3::new(from.x + flat.x, from.y, from.z + flat.z);
        match self.footing {
            Footing::Falling { speed, peak } => self.fall(env, from, target, speed, peak, dt),
            Footing::Standing(_) | Footing::Unknown => self.walk(env, limits, from, target, dt),
        }
    }

    /// `flat`, the move the mover asked for, after the level's walls.
    fn clip<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        flat: Vec3,
    ) -> Vec3 {
        let height = from.y + limits.step_up.min(WALL_PROBE_CAP) + WALL_PROBE_LIFT;
        let allowed = env.clip_to_walls(from, height, flat);
        if allowed.length() + MOVE_EPSILON < flat.length() {
            self.refused += 1;
            self.cause = Some(Refusal::Wall);
        }
        allowed
    }

    /// A move of a puppet on the ground or of one that has no floor yet.
    fn walk<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        limits: &Limits,
        from: Vec3,
        target: Vec3,
        dt: f32,
    ) -> Vec3 {
        let step = Vec3::new(target.x - from.x, 0.0, target.z - from.z).length();
        let standing = matches!(self.footing, Footing::Standing(_));
        let allowance = SNAP_DROP + step;
        let reach_down = if standing {
            limits.walk_off() + allowance
        } else {
            SEARCH_DEPTH
        };
        let window = Window {
            top: from.y + limits.step_up,
            depth: limits.step_up + reach_down,
            feet: from.y,
            rise: allowance,
            trust_mesh: true,
        };
        let Some(floor) = env.floor(target.x, target.z, &window) else {
            // No floor in reach. A puppet that stood on collision has come to an edge deeper than
            // it walks off (or to a hole): it stays. One with no known floor goes on at its height.
            if matches!(self.footing, Footing::Standing(Source::Collision)) && step > MOVE_EPSILON {
                self.refused += 1;
                self.cause = Some(Refusal::Hole);
                return from;
            }
            self.footing = Footing::Unknown;
            self.wait = LOOK_AGAIN_TICKS;
            return target;
        };
        let drop = from.y - floor.y;
        if drop <= allowance {
            self.footing = Footing::Standing(floor.source);
            return Vec3::new(target.x, floor.y, target.z);
        }
        // A drop deeper than the stairs'.
        if standing && drop > limits.walk_off() {
            self.refused += 1;
            self.cause = Some(Refusal::Ledge);
            return from;
        }
        self.footing = Footing::Falling {
            speed: 0.0,
            peak: from.y,
        };
        self.fall(env, from, target, 0.0, from.y, dt)
    }

    /// One tick of a fall: gravity, then the floor the puppet reaches, if any.
    fn fall<S: SpatialQuery + ?Sized>(
        &mut self,
        env: &GroundEnv<'_, S>,
        from: Vec3,
        target: Vec3,
        speed: f32,
        peak: f32,
        dt: f32,
    ) -> Vec3 {
        let speed = speed - env.gravity * dt;
        let y = from.y + speed * dt;
        // The floor between the puppet's old height and its new one: a puppet in the air lands,
        // it does not climb (a balcony above it is not a step).
        let window = Window {
            top: from.y + WALL_PROBE_LIFT,
            depth: WALL_PROBE_LIFT + from.y - y,
            feet: from.y,
            rise: WALL_PROBE_LIFT,
            trust_mesh: false,
        };
        if let Some(floor) = env.floor(target.x, target.z, &window)
            && floor.y >= y - f32::EPSILON
        {
            self.last_fall = Some((peak - floor.y).max(0.0));
            self.footing = Footing::Standing(floor.source);
            return Vec3::new(target.x, floor.y, target.z);
        }
        if peak - y > FALL_GIVE_UP {
            self.footing = Footing::Unknown;
            self.wait = LOOK_AGAIN_TICKS;
            return Vec3::new(target.x, from.y, target.z);
        }
        self.footing = Footing::Falling { speed, peak };
        Vec3::new(target.x, y, target.z)
    }
}

#[cfg(test)]
#[path = "ground_tests.rs"]
mod tests;
