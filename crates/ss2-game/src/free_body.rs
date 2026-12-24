//! A free body (roadmap T09-115): what drops a pickup to the floor and carries a thrown item or
//! a thrown puppet.
//!
//! **What the original does.** A free item has a mechanism of its own from its model: one body
//! that moves but does not turn (three degrees of freedom), with the model's pickup hull on it (a
//! ball 2 m across whose centre is 1 m above the item's origin for every class item), a friction
//! and a bounce multiplier of 1, in the collision category `item`, or `item_no_gravity` with the
//! body's gravity switched off when the record's `en_bNoGravity` is set (`docs/re/item-classes.md`
//! section 3, read in full; the bodies of the placed items are in the level files). The placed
//! items' bodies are active when the level starts, so every one with gravity falls from where the
//! editor put it until the level's collision stops it; a spawner's launcher sets the body's
//! velocity (`docs/re/spawner-spawn-side.md` section 9). A spawned puppet gets the same call on
//! its own body: nothing else changes in it, so it is a live, shootable puppet with a thinking
//! brain while it flies (the shipped `Demo_0001` shows a thrown `Lizard` rise 1.9 m under the
//! level's 30 m/s² and begin to run before it is down). [`crate::entities`]'s flights carry it
//! with this body until it first touches a floor.
//!
//! **What this is.** There is no rigid-body solver here, so this is a kinematic stand-in for one
//! body: gravity (integrated exactly for a constant pull, so an arc does not depend on the tick
//! length), the hull swept against everything but the puppets (a character passes through an item
//! and only touches it), and at a contact the velocity into the surface removed together with a
//! friction impulse of the friction multiplier times it.
//!
//! **Stand-ins, labelled.**
//!
//! - Friction and bounce (T09-143) follow the original's contact rule as read from the engine's
//!   contact joint: the friction coefficient of a contact is the product of the two touching
//!   surfaces' friction numbers (`CMaterialAttributes.2` of their physical materials, each times
//!   its body's friction multiplier, 1 in every dynamic body of the level files) and the
//!   restitution the product of their bounce numbers (`.3`, times the body's bounce multiplier);
//!   a surface with no material counts as the engine's default one ([`Surface::DEFAULT`]). The
//!   static world's triangles carry their material ([`SurfaceTable`], loaded from the level's
//!   `.mat` files); a prop, a door or a mover's part met counts as its model's (T09-252,
//!   [`Surfaces::meets`]). A body's own surface is the material the original gives the hull it
//!   makes from the model's default mechanism template: the shape's, else the part's, else the
//!   template's ([`crate::prop_hulls::body_material`]). A walking puppet's body has friction and
//!   bounce multipliers of 0 ([`Surface::LEGGED_BODY`]), so a thrown one neither bounces nor
//!   drags on what it meets; a rolling ball's multipliers are 1.
//!   The impulse's friction is that coefficient times the normal impulse, so a body rests
//!   where the slope's tangent is no more than the coefficient. A body bounces off a contact it
//!   closes on faster than [`BOUNCE_STEP_SPEED`] times the substep (the original's threshold,
//!   just above a gravity of 30 m/s2, so a body at rest does not jitter; raised a little here
//!   for the coarser substeps). The solver's softness
//!   (an iterative, spring-like contact) is not reproduced: the contact here is exact.
//! - One ball stands for the hulls of an item's or a puppet's body (a prop's are swept as
//!   themselves, `crate::prop_body`); a body takes the material of the first hull on a body. A
//!   hit collider with several hulls counts as its model's one material, and a corpse's or a piece
//!   of debris' as the default surface.
//! - "Random friction" bodies (with `phy_bFrictionRandomized` on) have their two friction
//!   directions turned by a random angle in the original; the coefficient does not change. The
//!   friction here is the same in every direction, so there is nothing to turn.
//! - An item with gravity that has nothing at all under it stays where it is: the original would
//!   let it fall out of the world, and here such a place is more likely a gap in the collision.
//!   One that is thrown and falls [`FALL_GIVE_UP`] below where it started is put back there.
//! - Items do not collide with each other.
//! - A mover's part collides as a box round its model (a prop collides as its mechanism's hulls,
//!   [`crate::prop_hulls`]). An item whose origin is made inside a hull ([`FreeBody::settling`],
//!   T09-249) is moved up or aside to the nearest clear place within [`SETTLE_REACH`] and falls
//!   from there; one into which only the pickup ball reaches drops to what is under it. That
//!   stands in for the original's contact solver pushing the two apart. In a mover's box, too deep
//!   in a hull, and for props and puppets, the body still stays until that thing is gone.
//! - A body that cannot be moved out of what it is in rests where it was before the step.
//! - In water ([`Wet`]) a body is lifted and slowed by the original's rule ([`crate::fluids`]).
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, Hit, PhysMaterialId, QueryFilter, Shape, SpatialQuery};
use ss2_physics::spatial::Layers;

use crate::entities::mover_part_of_collider;
use crate::fluids::{Soak, damping_over, lift_in};
use crate::hull::{Hull, PUPPET_LAYER};

/// What water does to a body for one step (T07-064, T09-798; the rule is in [`crate::fluids`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wet {
    /// The fluid's lift as a multiple of the pull of gravity ([`lift_in`], 0 out of water). Over 1
    /// the body rises.
    pub lift: f32,
    /// How fast the fluid takes its speed, per second ([`damping_over`], 0 out of water).
    pub damping: f32,
}

impl Wet {
    /// Out of water.
    pub const DRY: Self = Self {
        lift: 0.0,
        damping: 0.0,
    };

    /// A body whose material has the density `material`, in the fluid `soak`.
    #[must_use]
    pub fn of(soak: Option<Soak>, material: f32) -> Self {
        soak.map_or(Self::DRY, |s| Self {
            lift: lift_in(s.density, s.ratio, material),
            damping: s.damping,
        })
    }
}

/// What a surface does to a body that touches it: the two numbers of its physical material that a
/// contact uses (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Surface {
    /// `CMaterialAttributes.2`: 0.173 (ice) to 0.983 (the high-friction materials).
    pub friction: f32,
    /// `CMaterialAttributes.3`: 0.448 to 0.772 in the shipped materials.
    pub bounce: f32,
    /// `CMaterialAttributes.1`, kilograms per cubic metre: what a body of this material is lifted
    /// against in a fluid (T07-067, [`crate::fluids`]).
    pub density: f32,
}

impl Surface {
    /// The body of a walking puppet: the original sets its friction and bounce multipliers to 0
    /// (its motion joint drives it), so every contact of it is frictionless and dead.
    pub const LEGGED_BODY: Self = Self {
        friction: 0.0,
        bounce: 0.0,
        ..Self::DEFAULT
    };

    /// What a contact with no material on a side counts as (the engine's own defaults, the numbers
    /// of `default.mat` too).
    pub const DEFAULT: Self = Self {
        friction: std::f32::consts::FRAC_1_SQRT_2,
        bounce: 0.547_72,
        // What the original's hull without any material counts as.
        density: 10_000.0,
    };

    /// The surface of the physical material `material` (a number that is not finite or is
    /// negative falls back on the default).
    #[must_use]
    pub fn of_material(material: &ss2_format_mat::PhysicalMaterial) -> Self {
        let number = |v: f32, default: f32| {
            if v.is_finite() && v >= 0.0 {
                v
            } else {
                default
            }
        };
        Self {
            friction: number(material.friction, Self::DEFAULT.friction),
            bounce: number(material.attribute3, Self::DEFAULT.bounce),
            density: number(material.density, Self::DEFAULT.density),
        }
    }

    /// The surface of the physical material file `path` (`.mat`); `None` when it cannot be read.
    #[must_use]
    pub fn read(vfs: &dyn ss2_vfs::Vfs, path: &str) -> Option<Self> {
        let bytes = vfs.read(&ss2_vfs::VfsPath::new(path).ok()?).ok()?;
        ss2_format_mat::PhysicalMaterial::from_bytes(&bytes)
            .ok()
            .map(|m| Self::of_material(&m))
    }

    /// The surface of the default mechanism template's material of the model file `bytes` (what
    /// the original gives the body and hulls it makes from that template), `None` when the model
    /// names none or it cannot be read.
    #[must_use]
    pub fn of_model(vfs: &dyn ss2_vfs::Vfs, bytes: &[u8]) -> Option<Self> {
        let read = |path: &str| vfs.read(&ss2_vfs::VfsPath::new(path).ok()?).ok();
        let path = ss2_format_mdl::mechanism_material(bytes, &read)?;
        Self::read(vfs, &path)
    }
}

impl Default for Surface {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The surfaces of the level's static triangles, by [`PhysMaterialId`] (the place of the material
/// in `ss2_world::collision::physical_materials`, plus 1; 0 and anything beyond the table is the
/// default).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SurfaceTable {
    surfaces: Vec<Surface>,
    /// What standing on each material costs (`sm_slApplyDamageAmount` and friends), by the same
    /// ids; empty for a table made from surfaces alone (T09-056).
    damages: Vec<MaterialDamage>,
    /// What standing on each material does to the speed, by the same ids.
    speeds: Vec<MaterialSpeed>,
    /// The surfaces of the props and doors by collider (T09-252). Made from the level's models as
    /// it runs, never saved.
    #[serde(skip)]
    colliders: std::collections::BTreeMap<ColliderId, Surface>,
    /// The surfaces of the movers' parts, by part (each part has several colliders).
    parts: Vec<Surface>,
}

/// The damage a physical material deals to what stands on it (`ApplyMaterialDamage`,
/// `docs/re/puppet-damage.md` section 6.2; `lava` 50 every second, `swampdeadly` 5 every half).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaterialDamage {
    /// Damage per tick (`sm_slApplyDamageAmount`), above 0.
    pub amount: f32,
    /// Seconds between ticks (`sm_fDamageApplyPeriod`).
    pub period: f32,
    /// Only players take it (`sm_bApplyDamageOnPlayersOnly`).
    pub players_only: bool,
}

impl MaterialDamage {
    /// The damage of `material`, `None` when it deals none.
    #[must_use]
    pub fn of_material(material: &ss2_format_mat::PhysicalMaterial) -> Option<Self> {
        (material.damage_amount > 0).then(|| Self {
            amount: material.damage_amount as f32,
            period: if material.damage_period.is_finite() && material.damage_period > 0.0 {
                material.damage_period
            } else {
                1.0
            },
            players_only: material.damage_players_only,
        })
    }
}

/// How a physical material changes the speed of what stands on it (`sm_fMovementSpeedMultiplier`,
/// `docs/re/mat.md`; `lava` 0.75, `swamp` 0.7, `swampdeadly` 0.35, `hardwood_moveslow` 0.6).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaterialSpeed {
    /// The factor on the speed wanted over the ground.
    pub multiplier: f32,
    /// Only players are slowed (`sm_bApplySpeedMultiplierOnPlayersOnly`).
    pub players_only: bool,
}

impl MaterialSpeed {
    /// The speed rule of a material that changes nothing.
    pub const NONE: Self = Self {
        multiplier: 1.0,
        players_only: false,
    };

    /// The speed rule of `material`.
    #[must_use]
    pub fn of_material(material: &ss2_format_mat::PhysicalMaterial) -> Self {
        let multiplier = material.speed_multiplier;
        if multiplier.is_finite() && multiplier >= 0.0 {
            Self {
                multiplier,
                players_only: material.speed_players_only,
            }
        } else {
            Self::NONE
        }
    }
}

impl SurfaceTable {
    /// A table of `surfaces`, the first for material id 1.
    #[must_use]
    pub fn new(surfaces: Vec<Surface>) -> Self {
        Self {
            surfaces,
            ..Self::default()
        }
    }

    /// Say that the moving collider `id` is made of `surface`, unless it is known already.
    pub fn note_collider(&mut self, id: ColliderId, surface: impl FnOnce() -> Option<Surface>) {
        if let std::collections::btree_map::Entry::Vacant(free) = self.colliders.entry(id)
            && let Some(surface) = surface()
        {
            free.insert(surface);
        }
    }

    /// Take from `level`, the table of a freshly spawned level, what a saved one does not hold
    /// (T09-855): what each prop's and door's collider is made of.
    pub(crate) fn adopt_colliders(&mut self, level: &Self) {
        self.colliders.clone_from(&level.colliders);
    }

    /// Say what the movers' parts are made of, in their order.
    pub fn set_parts(&mut self, parts: Vec<Surface>) {
        self.parts = parts;
    }

    /// The surface met on `collider` (`None`: the static level, whose triangle has the material
    /// `material`).
    #[must_use]
    pub fn met(&self, collider: Option<ColliderId>, material: PhysMaterialId) -> Surface {
        let Some(collider) = collider else {
            return self.get(material);
        };
        mover_part_of_collider(collider)
            .map_or_else(
                || self.colliders.get(&collider),
                |part| self.parts.get(part),
            )
            .copied()
            .unwrap_or_else(|| self.get(material))
    }

    /// The same table with the touch damage of its materials, `damages[i]` for material id
    /// `i + 1` (T09-056).
    #[must_use]
    pub fn with_damages(mut self, damages: Vec<Option<MaterialDamage>>) -> Self {
        // Kept as a dense list: a material with none is an amount-0 entry that `damage` skips.
        self.damages = damages
            .into_iter()
            .map(|d| {
                d.unwrap_or(MaterialDamage {
                    amount: 0.0,
                    period: 1.0,
                    players_only: false,
                })
            })
            .collect();
        self
    }

    /// The same table with the speed rules of its materials, `speeds[i]` for material id `i + 1`.
    #[must_use]
    pub fn with_speeds(mut self, speeds: Vec<MaterialSpeed>) -> Self {
        self.speeds = speeds;
        self
    }

    /// The factor standing on material `id` puts on the speed of a player (`player`) or of anything
    /// else; 1 for the default surface.
    #[must_use]
    pub fn speed(&self, id: PhysMaterialId, player: bool) -> f32 {
        usize::from(id.0)
            .checked_sub(1)
            .and_then(|i| self.speeds.get(i))
            .filter(|s| player || !s.players_only)
            .map_or(1.0, |s| s.multiplier)
    }

    /// Whether any material of the table slows or hurts what is not a player: a level without one needs
    /// no look at the floor under its characters (T03-100).
    #[must_use]
    pub fn acts_on_puppets(&self) -> bool {
        self.speeds
            .iter()
            .any(|s| !s.players_only && s.multiplier != 1.0)
            || self
                .damages
                .iter()
                .any(|d| d.amount > 0.0 && !d.players_only)
    }

    /// What standing on material `id` costs, `None` when it costs nothing.
    #[must_use]
    pub fn damage(&self, id: PhysMaterialId) -> Option<MaterialDamage> {
        usize::from(id.0)
            .checked_sub(1)
            .and_then(|i| self.damages.get(i))
            .copied()
            .filter(|d| d.amount > 0.0)
    }

    /// The table of the materials `paths` name (a file that cannot be read is the default
    /// surface).
    #[must_use]
    pub fn read(vfs: &dyn ss2_vfs::Vfs, paths: &[String]) -> Self {
        let materials: Vec<Option<ss2_format_mat::PhysicalMaterial>> = paths
            .iter()
            .map(|p| {
                let bytes = vfs.read(&ss2_vfs::VfsPath::new(p).ok()?).ok()?;
                ss2_format_mat::PhysicalMaterial::from_bytes(&bytes).ok()
            })
            .collect();
        Self::new(
            materials
                .iter()
                .map(|m| m.as_ref().map_or(Surface::DEFAULT, Surface::of_material))
                .collect(),
        )
        .with_damages(
            materials
                .iter()
                .map(|m| m.as_ref().and_then(MaterialDamage::of_material))
                .collect(),
        )
        .with_speeds(
            materials
                .iter()
                .map(|m| {
                    m.as_ref()
                        .map_or(MaterialSpeed::NONE, MaterialSpeed::of_material)
                })
                .collect(),
        )
    }

    /// The surface of material `id`.
    #[must_use]
    pub fn get(&self, id: PhysMaterialId) -> Surface {
        usize::from(id.0)
            .checked_sub(1)
            .and_then(|i| self.surfaces.get(i))
            .copied()
            .unwrap_or(Surface::DEFAULT)
    }

    /// How many materials the table has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    /// Whether the table has none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }

    /// What a body of surface `own` meets in this table.
    #[must_use]
    pub fn for_body(&self, own: Surface) -> Surfaces<'_> {
        Surfaces {
            table: self,
            own,
            roll: None,
        }
    }
}

/// What a body's contacts are made of: its own surface and the level's table.
#[derive(Clone, Copy, Debug)]
pub struct Surfaces<'a> {
    table: &'a SurfaceTable,
    own: Surface,
    /// The level axis the body rolls about, when it is a lying round thing (T09-814).
    roll: Option<Vec3>,
}

impl Surfaces<'_> {
    /// The same for a body that rolls about the level axis `axis`: across it the friction is
    /// `ROLLING` of what it is along it.
    #[must_use]
    pub fn rolling(mut self, axis: Option<Vec3>) -> Self {
        self.roll = axis;
        self
    }

    /// The friction coefficient and the bounce of a contact with material `id`: the products of
    /// the two surfaces' numbers.
    #[must_use]
    pub fn between(&self, id: PhysMaterialId) -> (f32, f32) {
        self.with(self.table.get(id))
    }

    /// [`Self::between`] for what a query hit: a moving collider counts as its own surface
    /// ([`SurfaceTable::met`]).
    #[must_use]
    pub fn meets(&self, collider: Option<ColliderId>, material: PhysMaterialId) -> (f32, f32) {
        self.with(self.table.met(collider, material))
    }

    fn with(&self, other: Surface) -> (f32, f32) {
        (
            self.own.friction * other.friction,
            self.own.bounce * other.bounce,
        )
    }
}

/// The closing speed over which a contact bounces, per second of the substep it is found in: the
/// original's [`BOUNCE_STEP_SPEED`], raised so that a hop comes down slower than it left (a body
/// that hops comes down about three substeps' pull faster than it left, because it is found at the
/// skin's width over the surface and the substeps are coarser than the solver's; a bounce `bounce`
/// times the arrival must not be over the threshold again, or a body at rest would keep hopping).
pub(crate) fn bounce_over(pull: f32, bounce: f32) -> f32 {
    let keep = 1.0 - bounce.clamp(0.0, 0.9);
    BOUNCE_STEP_SPEED.max(3.2 * pull.max(0.0) / keep)
}

/// Whether a surface of unit `normal` holds a body at rest when the friction coefficient is `mu`:
/// the tangent of its slope is no more than `mu`.
fn holds(normal: Vec3, mu: f32) -> bool {
    let up = normal.y.clamp(-1.0, 1.0);
    up > 0.0 && (mu + HOLD_SLACK) * up >= (1.0 - up * up).sqrt()
}

/// [`holds`] of a body that may roll about `roll`: the part of the slope across that axis is held
/// by `ROLLING` of the friction only.
fn holds_rolling(normal: Vec3, mu: f32, roll: Option<Vec3>) -> bool {
    let Some(axis) = roll else {
        return holds(normal, mu);
    };
    let down = (normal * normal.y - Vec3::Y).normalize_or_zero();
    let along = down.dot(axis).abs().min(1.0);
    let across = (1.0 - along * along).sqrt();
    let up = normal.y.clamp(-1.0, 1.0);
    let slope = (1.0 - up * up).sqrt();
    up > 0.0
        && (mu + HOLD_SLACK) * up >= slope * along
        && (mu * ROLLING + HOLD_SLACK) * up >= slope * across
}

/// The part of its friction a round body has where it rolls.
pub(crate) const ROLLING: f32 = 0.05;

/// The friction coefficient a sleeping prop's resistance to a force field is reckoned with
/// ([`crate::force_fields`]); the player's push and the contact of a moving body use the
/// surfaces' own numbers ([`Surface`]).
pub const FRICTION: f32 = 1.0;
/// A surface whose normal is at least this upright is a floor: a thrown body that meets one has
/// landed ([`FreeBody::has_touched_floor`]), the steepest slope a walking character stands on.
pub const SUPPORT_COS: f32 = 0.707;
/// How much margin the slope that a friction coefficient holds is given (a flat floor's normal is
/// not exactly up).
const HOLD_SLACK: f32 = 0.01;
/// The original's bounce threshold: a body bounces off a contact it closes on faster than this
/// times the length of the solver's substep (metres per second per second, a little over the
/// pull of 30 that every level has).
pub const BOUNCE_STEP_SPEED: f32 = 33.0;
/// An item on a supporting surface that is slower than this rests, metres per second.
pub const REST_SPEED: f32 = 0.05;
/// A body stops this far from what it met, metres.
pub const SKIN: f32 = 0.005;
/// A body that falls this far below where it started is put back there, metres.
pub const FALL_GIVE_UP: f32 = 1_000.0;
/// The ground search of `en_bAutoFallDown` starts this far above the spawn, metres
/// (`spawner-spawn-side.md` section 9 rule 8).
pub const AUTO_FALL_LIFT: f32 = 0.1;
/// The longest step the body is moved by at once, seconds.
const SUBSTEP: f32 = 1.0 / 60.0;
/// A body in water takes this many substeps where one on land takes one.
const WET_SUBSTEPS: f32 = 4.0;
/// The most substeps one call makes (a longer call moves the body less far).
const MAX_SUBSTEPS: u32 = 30;
/// Contacts one substep slides along.
const MAX_CONTACTS: u32 = 4;
/// A body that starts inside something is moved out in steps of this, metres.
const PUSH_OUT: f32 = 0.1;
/// How many such steps one substep takes before the body is given up as stuck.
const MAX_PUSHES: u32 = 60;
/// A body is inside a moving collider when this much less than its hull still overlaps it,
/// metres.
const INSIDE: f32 = 0.1;
/// The furthest an item made inside a hull is moved to get out of it, metres.
pub const SETTLE_REACH: f32 = 3.0;
/// An item was made inside a hull when the point this far above its origin is in it, metres.
const BASE_LIFT: f32 = 0.2;
/// A body that has stayed within [`WEDGED_ROOM`] of one spot for this long without finding a
/// support (wedged between steep faces) rests where it is, seconds.
const WEDGED_SECONDS: f32 = 1.0;
/// See [`WEDGED_SECONDS`], metres.
const WEDGED_ROOM: f32 = 0.3;

/// What the queries of an item's body see: everything but the puppets.
#[must_use]
pub fn solid_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers(!PUPPET_LAYER.0),
        ..QueryFilter::default()
    }
}

/// The ground under a spawn of `en_bAutoFallDown`: the first solid thing a ray from
/// [`AUTO_FALL_LIFT`] above `at` straight down meets; `None` leaves the spawn where it is.
#[must_use]
pub fn auto_fall_position<S: SpatialQuery + ?Sized>(physics: &S, at: Vec3) -> Option<Vec3> {
    let ray = Ray::new(at + Vec3::Y * AUTO_FALL_LIFT, Vec3::NEG_Y)?;
    physics
        .raycast(&ray, FALL_GIVE_UP, &solid_filter())
        .map(|hit| hit.point)
}

/// What the body is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Motion {
    /// It stays where it is for good: no gravity and nothing threw it.
    Still,
    /// It has not been looked at yet: it falls, if there is anything to fall to.
    Loose,
    /// It is moving.
    Moving,
    /// It was made into a moving collider and stays while that is there.
    Held(ColliderId),
    /// It lies on something; `on_moving`: on a door, a mover or a prop, which may leave it.
    Resting {
        /// The support is not part of the level's static collision.
        on_moving: bool,
    },
}

/// A body's own hull as its sweeps take it (T09-814): the shape and its middle from the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Whole {
    pub(crate) shape: Shape,
    pub(crate) middle: Vec3,
}

/// One free body (module docs).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FreeBody {
    motion: Motion,
    velocity: Vec3,
    /// The origin it started from.
    home: Vec3,
    /// The spawn asked for the ground search of `en_bAutoFallDown` before anything else.
    auto_fall: bool,
    /// It has met a surface that holds it since it started.
    touched_floor: bool,
    /// The collider that is the body's own (a prop's), which its sweeps pass through.
    own: Option<ColliderId>,
    /// An item's body: made into a hull, it gets out and lies on it ([`Self::settling`]).
    settles: bool,
    /// The spot it has stayed near ([`WEDGED_ROOM`]) and for how long.
    near: Vec3,
    wedged: f32,
    /// The friction coefficient of the contact it lies by, and the level velocity it has over the
    /// ground while what it lies on carries it ([`Self::carry`], T09-248).
    #[serde(default)]
    grip: f32,
    #[serde(default)]
    carried: Vec3,
}

impl FreeBody {
    /// The body of an item or a puppet placed or made at `at`.
    #[must_use]
    pub fn new(at: Vec3, no_gravity: bool) -> Self {
        Self {
            motion: if no_gravity {
                Motion::Still
            } else {
                Motion::Loose
            },
            velocity: Vec3::ZERO,
            home: at,
            auto_fall: false,
            touched_floor: false,
            own: None,
            settles: false,
            near: at,
            wedged: 0.0,
            grip: 0.0,
            carried: Vec3::ZERO,
        }
    }

    /// How far the body lying on a support that moved by `by` in `dt` seconds goes with it, under
    /// a pull of `gravity` (T09-248). The support has a velocity in the original (a mover sets its
    /// kinematic bodies' each step, `door-mover-rules.md`) and the contact's friction brings the
    /// body to it by at most the friction coefficient times the pull a second: a platform that
    /// starts, stops or turns more sharply than that slides from under it. Up and down it follows.
    pub(crate) fn carry(&mut self, by: Vec3, gravity: f32, dt: f32) -> Vec3 {
        if !(dt > 0.0 && by.is_finite()) {
            return Vec3::ZERO;
        }
        let support = Vec3::new(by.x, 0.0, by.z) / dt;
        let missing = support - self.carried;
        let most = self.grip * gravity.max(0.0) * dt;
        self.carried = if missing.length() <= most {
            support
        } else {
            self.carried + missing.normalize_or_zero() * most
        };
        self.carried * dt + Vec3::Y * by.y
    }

    /// Nothing carries the body: what [`Self::carry`] kept is forgotten.
    pub(crate) fn uncarried(&mut self) {
        self.carried = Vec3::ZERO;
    }

    /// The body of something that has a collider of its own among the moving ones.
    #[must_use]
    pub fn with_own_collider(mut self, own: ColliderId) -> Self {
        self.own = Some(own);
        self
    }

    /// The body of an item: made inside a prop's hull it does not wait there for the prop to go,
    /// it gets out and lies on it (T09-249).
    #[must_use]
    pub fn settling(mut self) -> Self {
        self.settles = true;
        self
    }

    fn filter(&self) -> QueryFilter {
        QueryFilter {
            exclude: self.own,
            ..solid_filter()
        }
    }

    /// What a spawner does to a new item: the ground search when `auto_fall` is set, then the
    /// launcher's `velocity` (zero without one).
    pub fn launch(&mut self, velocity: Vec3, auto_fall: bool) {
        self.auto_fall = auto_fall;
        if velocity.is_finite() && velocity != Vec3::ZERO {
            self.velocity = velocity;
            self.motion = Motion::Moving;
        }
    }

    /// A push of `by` metres per second on top of how it moves (T07-068: a hit's impulse over its
    /// mass, or the walking player): it wakes and moves, whatever it was doing.
    pub fn kick(&mut self, by: Vec3) {
        if by.is_finite() && by != Vec3::ZERO {
            self.velocity += by;
            self.motion = Motion::Moving;
        }
    }

    /// Give the body exactly `velocity` (T09-380: what a force field's push and drag leave it
    /// with): it wakes and moves, whatever it was doing.
    pub fn set_velocity(&mut self, velocity: Vec3) {
        if velocity.is_finite() {
            self.velocity = velocity;
            self.motion = Motion::Moving;
        }
    }

    /// What the body is doing.
    #[must_use]
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Whether it has met a surface that holds it since it started.
    #[must_use]
    pub fn has_touched_floor(&self) -> bool {
        self.touched_floor
    }

    /// Its velocity, metres per second.
    #[must_use]
    pub fn velocity(&self) -> Vec3 {
        self.velocity
    }

    /// Whether [`Self::step`] has anything to do.
    #[must_use]
    pub fn is_awake(&self) -> bool {
        self.auto_fall
            || matches!(
                self.motion,
                Motion::Loose
                    | Motion::Moving
                    | Motion::Held(_)
                    | Motion::Resting { on_moving: true }
            )
    }

    /// Where the item whose origin is at `origin`, with the pickup hull `hull` whose middle is
    /// `middle` away from the origin, is after `dt` seconds under a pull of `gravity` metres per
    /// second squared (`no_gravity`: none), its contacts made of `surfaces`.
    #[allow(clippy::too_many_arguments)]
    pub fn step<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        hull: &Hull,
        middle: Vec3,
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
        surfaces: Surfaces<'_>,
    ) -> Vec3 {
        self.step_wet(
            physics,
            hull,
            middle,
            origin,
            gravity,
            no_gravity,
            dt,
            surfaces,
            &|_| Wet::DRY,
        )
    }

    /// [`Self::step`] with water: `wet` says what the water is at the body's origin at the start of
    /// each substep (T07-064).
    #[allow(clippy::too_many_arguments)]
    pub fn step_wet<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        hull: &Hull,
        middle: Vec3,
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
        surfaces: Surfaces<'_>,
        wet: &dyn Fn(Vec3) -> Wet,
    ) -> Vec3 {
        self.step_shape(
            physics,
            &[Whole {
                shape: shape_of(hull),
                middle,
            }],
            origin,
            gravity,
            no_gravity,
            dt,
            surfaces,
            wet,
        )
    }

    /// [`Self::step_wet`] of a body with hulls of its own (T09-814): it is swept as all of
    /// `whole` together where they are clear of everything before and after the step and its
    /// middle went through no wall or floor, and as the ball `hull` at `middle` where not (made
    /// against a wall, turned into the floor by a hit, in a gap narrower than it) or where
    /// `whole` is empty. A box pushed out of what it
    /// is in can come out under a floor; the ball's step is the one that stands then.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step_whole<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        whole: &[Whole],
        hull: &Hull,
        middle: Vec3,
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
        surfaces: Surfaces<'_>,
        wet: &dyn Fn(Vec3) -> Wet,
    ) -> Vec3 {
        if !whole.is_empty() {
            let filter = self.filter();
            let clear = |origin: Vec3| {
                let mut found = Vec::new();
                whole.iter().all(|w| {
                    found.clear();
                    physics
                        .overlap(&shrunk(w.shape), origin + w.middle, &filter, &mut found)
                        .is_ok()
                        && found.is_empty()
                })
            };
            if clear(origin) {
                let mut body = *self;
                let to = body.step_shape(
                    physics, whole, origin, gravity, no_gravity, dt, surfaces, wet,
                );
                let went = to - origin;
                // (The ground search and the way back home move it through things on purpose.)
                let through = !self.auto_fall
                    && to != self.home
                    && Ray::new(origin + middle, went)
                        .and_then(|ray| physics.raycast(&ray, went.length(), &filter))
                        .is_some();
                if !through && clear(to) {
                    *self = body;
                    return to;
                }
            }
        }
        self.step_wet(
            physics, hull, middle, origin, gravity, no_gravity, dt, surfaces, wet,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn step_shape<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        parts: &[Whole],
        origin: Vec3,
        gravity: f32,
        no_gravity: bool,
        dt: f32,
        surfaces: Surfaces<'_>,
        wet: &dyn Fn(Vec3) -> Wet,
    ) -> Vec3 {
        if !(origin.is_finite()
            && parts.iter().all(|p| p.middle.is_finite())
            && dt.is_finite()
            && dt > 0.0)
        {
            return origin;
        }
        let mut origin = origin;
        if self.auto_fall {
            self.auto_fall = false;
            if let Some(ground) = auto_fall_position(physics, origin) {
                origin = ground;
                self.home = ground;
            }
        }
        let pull = if no_gravity { 0.0 } else { gravity.max(0.0) };
        match self.motion {
            Motion::Still => return origin,
            Motion::Held(by) => {
                if inside(physics, parts, origin, &self.filter()).contains(&by) {
                    return origin;
                }
                self.motion = Motion::Moving;
            }
            Motion::Loose => {
                let found = inside(physics, parts, origin, &self.filter());
                if let Some(&by) = found.first() {
                    // (A mover's part is only a box round its model: nothing to lie on.)
                    if !self.settles || found.iter().any(|&c| mover_part_of_collider(c).is_some()) {
                        self.motion = Motion::Held(by);
                        return origin;
                    }
                    let base = origin + Vec3::Y * BASE_LIFT;
                    let point = [Whole {
                        shape: Shape::Sphere { radius: SKIN },
                        middle: Vec3::ZERO,
                    }];
                    if inside(physics, &point, base, &self.filter()).is_empty() {
                        // Only the pickup ball, much wider than the model, reaches in.
                        let under = Ray::new(base, Vec3::NEG_Y)
                            .and_then(|ray| physics.raycast(&ray, FALL_GIVE_UP, &self.filter()));
                        self.motion = Motion::Held(by);
                        return under.map_or(origin, |hit| hit.point);
                    }
                    let Some(out) = way_out(physics, parts, origin, &self.filter()) else {
                        self.motion = Motion::Held(by);
                        return origin;
                    };
                    origin = out;
                }
                let down = Vec3::NEG_Y * FALL_GIVE_UP;
                if cast(physics, parts, origin, down, &self.filter()).is_none() {
                    self.motion = Motion::Still;
                    return origin;
                }
                self.motion = Motion::Moving;
            }
            Motion::Resting { on_moving: false } => return origin,
            Motion::Resting { on_moving: true } => {
                // Only what is lowest of it can lie on something: one cast for most.
                let under = cast(
                    physics,
                    &lowest(parts),
                    origin,
                    Vec3::NEG_Y * (SKIN * 8.0),
                    &self.filter(),
                );
                if let Some(hit) = under
                    && !hit.started_overlapping
                    && hit.distance <= SKIN * 4.0
                {
                    let mu = surfaces.meets(hit.collider, hit.material).0;
                    if holds_rolling(hit.normal, mu, surfaces.roll) {
                        self.grip = mu;
                        return origin;
                    }
                }
                // It goes on as fast as it was carried (T09-248).
                self.velocity += std::mem::replace(&mut self.carried, Vec3::ZERO);
                self.motion = Motion::Moving;
            }
            Motion::Moving => {}
        }
        let mut left = dt;
        for _ in 0..MAX_SUBSTEPS {
            if left <= 0.0 || self.motion != Motion::Moving {
                break;
            }
            let water = wet(origin);
            // A body in water moves in finer steps: its lift is a stiff spring at the surface.
            let finest = if water.lift > 0.0 || water.damping > 0.0 {
                SUBSTEP / WET_SUBSTEPS
            } else {
                SUBSTEP
            };
            let h = left.min(finest);
            left -= h;
            // A body lifted by the water falls less, or rises.
            let lift = if water.lift.is_finite() {
                water.lift.max(0.0)
            } else {
                0.0
            };
            origin = self.substep(physics, parts, origin, pull * (1.0 - lift), h, surfaces);
            if lift > 0.0 {
                // Bobbing on the water is not being wedged.
                self.wedged = 0.0;
            }
            self.velocity *= damping_over(water.damping, h);
        }
        origin
    }

    #[allow(clippy::too_many_arguments)]
    fn substep<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        parts: &[Whole],
        origin: Vec3,
        pull: f32,
        h: f32,
        surfaces: Surfaces<'_>,
    ) -> Vec3 {
        // A negative pull is a rise (a body lighter than the water it is in).
        let acceleration = Vec3::NEG_Y * pull;
        let mut remaining = self.velocity * h + acceleration * (0.5 * h * h);
        let whole = remaining.length();
        self.velocity += acceleration * h;
        let mut at = origin;
        let mut support = None;
        let (mut contacts, mut pushes) = (0, 0);
        while remaining.length_squared() > 0.0 {
            let Some(hit) = cast(physics, parts, at, remaining, &self.filter()) else {
                at += remaining;
                break;
            };
            let normal = hit.normal;
            let (mu, bounce) = surfaces.meets(hit.collider, hit.material);
            // A hull that starts inside what it meets (it is being moved out) does not bounce.
            let bounce = if hit.started_overlapping { 0.0 } else { bounce };
            let over = bounce_over(pull, bounce) * h;
            self.contact(normal, mu, bounce, over, surfaces.roll);
            if holds_rolling(normal, mu, surfaces.roll) {
                support = Some(hit.collider.is_some());
            }
            if normal.y >= SUPPORT_COS {
                self.touched_floor = true;
            }
            if hit.started_overlapping {
                // Move out of what it is in, then go on with the same move.
                pushes += 1;
                if pushes > MAX_PUSHES {
                    self.velocity = Vec3::ZERO;
                    self.motion = Motion::Resting { on_moving: false };
                    return origin;
                }
                at += normal * PUSH_OUT;
                continue;
            }
            let length = remaining.length();
            let travel = hit.distance.clamp(0.0, length);
            // Stopped the skin's width out along the surface's normal, however flat the
            // approach.
            at += remaining / length * travel + normal * SKIN;
            contacts += 1;
            if contacts >= MAX_CONTACTS || whole <= 0.0 {
                break;
            }
            // What is left of the substep, at the speed the contact left.
            remaining = self.velocity * (h * (length - travel) / whole);
        }
        let result = at;
        if (result - self.near).length() > WEDGED_ROOM {
            self.near = result;
            self.wedged = 0.0;
        } else {
            self.wedged += h;
        }
        // (A body the water lifts does not lie on the floor.)
        if let Some(on_moving) = support
            && pull >= 0.0
            && self.velocity.length() < REST_SPEED
        {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Resting { on_moving };
        } else if self.wedged >= WEDGED_SECONDS {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Resting { on_moving: false };
        }
        if self.home.y - result.y > FALL_GIVE_UP {
            self.velocity = Vec3::ZERO;
            self.motion = Motion::Still;
            return self.home;
        }
        result
    }

    /// A contact with a surface of unit `normal`, friction coefficient `mu` and bounce `bounce`: the
    /// velocity into it is removed, a closing speed over `bounce_over` comes back as `bounce`
    /// times itself, and friction takes `mu` times the whole normal impulse from what runs along
    /// the surface.
    fn contact(
        &mut self,
        normal: Vec3,
        mu: f32,
        bounce: f32,
        bounce_over: f32,
        roll: Option<Vec3>,
    ) {
        let into = -self.velocity.dot(normal);
        if into <= 0.0 {
            return;
        }
        let back = if bounce > 0.0 && into > bounce_over {
            into * bounce
        } else {
            0.0
        };
        let along = self.velocity + normal * into;
        let impulse = mu.max(0.0) * (into + back);
        let slowed = |v: Vec3, by: f32| {
            let speed = v.length();
            if speed > 0.0 {
                v * ((speed - by).max(0.0) / speed)
            } else {
                v
            }
        };
        let axis = roll.map_or(Vec3::ZERO, |a| {
            (a - normal * a.dot(normal)).normalize_or_zero()
        });
        let along = if axis == Vec3::ZERO {
            slowed(along, impulse)
        } else {
            let slides = axis * along.dot(axis);
            slowed(slides, impulse) + slowed(along - slides, impulse * ROLLING)
        };
        self.velocity = along + normal * back;
    }
}

/// The first thing any of `parts` of a body at `at` meets on the way `delta`.
fn cast<S: SpatialQuery + ?Sized>(
    physics: &S,
    parts: &[Whole],
    at: Vec3,
    delta: Vec3,
    filter: &QueryFilter,
) -> Option<Hit> {
    parts
        .iter()
        .filter_map(|p| {
            physics
                .shapecast(&p.shape, at + p.middle, delta, filter)
                .ok()
                .flatten()
        })
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
}

/// The parts that reach down as far as the lowest one.
fn lowest(parts: &[Whole]) -> Vec<Whole> {
    let foot = |p: &Whole| p.shape.bounds_at(p.middle).min.y;
    let low = parts.iter().map(foot).fold(f32::INFINITY, f32::min);
    parts
        .iter()
        .filter(|p| foot(p) <= low + SKIN * 8.0)
        .copied()
        .collect()
}

/// The moving colliders (not puppets) well inside which a body of `parts` at `at` is.
fn inside<S: SpatialQuery + ?Sized>(
    physics: &S,
    parts: &[Whole],
    at: Vec3,
    filter: &QueryFilter,
) -> Vec<ColliderId> {
    let dynamics = QueryFilter {
        statics: false,
        ..*filter
    };
    let mut found = Vec::new();
    let mut ids = Vec::new();
    for part in parts {
        let smaller = match part.shape {
            Shape::Sphere { radius } => Shape::Sphere {
                radius: (radius - INSIDE).max(0.0),
            },
            Shape::Capsule {
                half_height,
                radius,
            } => Shape::Capsule {
                half_height,
                radius: (radius - INSIDE).max(0.0),
            },
            Shape::TurnedCapsule {
                half_height,
                radius,
                rotation,
            } => Shape::TurnedCapsule {
                half_height,
                radius: (radius - INSIDE).max(0.0),
                rotation,
            },
            // (A prop's own box, T09-814: what only touches it does not hold it.)
            Shape::Box { half_extents } => Shape::Box {
                half_extents: (half_extents - Vec3::splat(INSIDE)).max(half_extents * 0.5),
            },
            Shape::TurnedBox {
                half_extents,
                rotation,
            } => Shape::TurnedBox {
                half_extents: (half_extents - Vec3::splat(INSIDE)).max(half_extents * 0.5),
                rotation,
            },
            other => other,
        };
        found.clear();
        if physics
            .overlap(&smaller, at + part.middle, &dynamics, &mut found)
            .is_ok()
        {
            ids.extend(found.iter().filter_map(|o| o.collider));
        }
    }
    ids
}

/// The nearest place up or aside of `from`, within [`SETTLE_REACH`] and with no static wall on
/// the way, where a body of `parts` is inside no moving collider; up wins over aside.
fn way_out<S: SpatialQuery + ?Sized>(
    physics: &S,
    parts: &[Whole],
    from: Vec3,
    filter: &QueryFilter,
) -> Option<Vec3> {
    let statics = QueryFilter {
        dynamics: false,
        ..*filter
    };
    let middle = parts.first()?.middle;
    let mut away = 0.0;
    while away < SETTLE_REACH {
        away += PUSH_OUT;
        for way in [Vec3::Y, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
            let to = from + way * away;
            if inside(physics, parts, to, filter).is_empty()
                && Ray::new(from + middle, way)
                    .is_some_and(|ray| physics.raycast(&ray, away, &statics).is_none())
            {
                return Some(to);
            }
        }
    }
    None
}

/// `shape` smaller by [`SKIN`] / 2 each way: what touches it is not inside it.
pub(crate) fn shrunk(shape: Shape) -> Shape {
    let less = |v: f32| (v - SKIN * 0.5).max(v * 0.5);
    let half = |h: Vec3| Vec3::new(less(h.x), less(h.y), less(h.z));
    match shape {
        Shape::Sphere { radius } => Shape::Sphere {
            radius: less(radius),
        },
        Shape::Capsule {
            half_height,
            radius,
        } => Shape::Capsule {
            half_height,
            radius: less(radius),
        },
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => Shape::TurnedCapsule {
            half_height,
            radius: less(radius),
            rotation,
        },
        Shape::Box { half_extents } => Shape::Box {
            half_extents: half(half_extents),
        },
        Shape::TurnedBox {
            half_extents,
            rotation,
        } => Shape::TurnedBox {
            half_extents: half(half_extents),
            rotation,
        },
        other => other,
    }
}

/// The shape a body's hull is swept as.
fn shape_of(hull: &Hull) -> Shape {
    let half_height = ((hull.top - hull.bottom) * 0.5 - hull.radius).max(0.0);
    if half_height > 0.0 {
        Shape::Capsule {
            half_height,
            radius: hull.radius,
        }
    } else {
        Shape::Sphere {
            radius: hull.radius,
        }
    }
}

#[cfg(test)]
#[path = "free_body_tests.rs"]
mod tests;
