//! The puppet's hull and its sweep (roadmap T09-130): what keeps a walking puppet out of the
//! level's walls, props and closed doors.
//!
//! **What the original does.** A legged puppet is a rigid body of the engine's physics: its
//! default mechanism (a named template of its model's `CMechanismTemplateHolder`) has one root part
//! with one primitive hull, a capsule for the legged puppets read (`docs/re/wld-geometry.md`: type
//! 2, the two floats are the full diameter and the full length), and the game's table of hull
//! categories (`docs/re/wld-physics.md`) makes a character hull collide with the `solid` hulls
//! (every static model and every door), the props, the barrier fields and the other characters, and
//! pass through corpses, pickups and the detector hulls. The step, the slope and the ground are the
//! solver's business ([`crate::ground`]).
//!
//! **What this module is.** There is no solver here: puppets move kinematically. [`Hull`] is the
//! capsule read from the model (the **size comes from the data**), and [`slide`] is a
//! **kinematic stand-in** that reproduces the outcome of that collision: the move is swept with
//! the capsule against everything the physics world holds except the puppets
//! ([`PUPPET_LAYER`]), stops at the first thing it touches and slides along it for the rest of the
//! move (up to four contacts), the way the barrier fields keep a puppet out
//! ([`crate::entities::BarrierSet::constrain`]) and the player's walker meets a wall.
//!
//! **Stand-ins, labelled.**
//!
//! - The hull is swept in **two bands** (T09-134). The upper one starts at the height the puppet
//!   climbs (its auto-jump's reach, [`crate::ground::Limits::climb`]) plus [`LIFT`], at most half
//!   the hull's height, and ends at the hull's top; what it meets is a wall unless the auto-jump
//!   takes the puppet over it. The lower one ([`slide_low`]) goes from [`RIDE`] up to the upper
//!   one; what it meets is a face the auto-jump climbs or a wall, but a surface no steeper than
//!   the walkable slope (a ramp, a rim the round bottom rides over) is the floor's. A band at
//!   least [`MIN_BAND`] tall is kept, and the radius is at most half the band's height (a hull
//!   wider than that, a lizard 2.7 m across and 2 m tall, is swept as narrow as the band is tall).
//! - The hull is **upright** whatever the template says. A part turned on its side gets the
//!   radius of its cross-section and the vertical extent of the turned shape; its length is
//!   [`Hull::reach`] (a rhino, the tanks' treads, the T-Mech): the upper band is swept at the feet
//!   and again that far ahead along the move, the front of a body that faces where it walks.
//! - The hull is made at the puppet's **stretch** (`GetPuppetStretch`: `pbp_fStretch` times the
//!   placed `en_fStretch`, [`Hull::scaled`]), the same the model is drawn at
//!   ([`crate::puppet_body`]).
//! - **The mesh does not win over the level's static collision** (T09-135; T09-130 had a stand-in
//!   that it did). A quarter of the retail route pairs cross static collision that the hull
//!   cannot, and the cause is the mesh, not the collision: the original's own table of hull
//!   categories (`docs/re/wld-physics.md`) makes a character hull collide with every `solid` hull,
//!   the category of all of a level's static model hulls and the one the mesh baker's rays hit as
//!   well; the original's characters in the shipped demos all but never cross our static collision (75,000
//!   path segments of four demos, 12 crossings, all in one demo, at one house where they were
//!   inspected); and the mesh is baked from rays grown from valid spots into merged rectangles, so it keeps no clearance for a body (16%
//!   of the retail links have a wall, a fence, a trunk or a rock within a metre of their centre in
//!   the body's band, the links that cross a wall from floor to ceiling end mostly in a stub of one
//!   or two square metres). Every puppet is therefore stopped by the level; a puppet whose route
//!   crosses a wall is held there like the original's rigid body, with only its feelers and
//!   de-blocking to get it away ([`crate::steer`]; the original's navigation has no memory of a
//!   wall, [`crate::navigation`], T09-141).
//! - A hit whose normal is vertical (a floor, a ceiling seen edge-on) does not stop a move: the
//!   floor is [`crate::ground`]'s.
//! - **A model's face stops a body from its front only** (T09-870): a triangle touches a body while the
//!   middle of the body is in front of it, as in the original, whose every primitive hull meets every
//!   model hull so (read in the engine's code; [`crate::entities::BarrierSet`] has the same rule). An
//!   enemy that a level makes inside a tent, a hut or a rock walks out of it through the wall and
//!   cannot go back. A surface flagged double-sided stops from both sides. The floor, the player's
//!   walker and what movers carry do not know the rule (T07-062).
//! - **What a body stands in and leaves does not stop it, and nothing more** (T09-876): each thing it
//!   touches is asked by itself, as each contact of a rigid body is, so a shoulder in one wall does not
//!   take the body through the next. Which way is out of a face that goes right through it (the head
//!   through a sloping roof) is told by the side the middle of the body is on, not by the way it goes:
//!   it can always go back out.
//! - **What a body came down into does not shut it in** (T09-878): a jump or a throw can end between rocks or the
//!   stumps of columns closer together than the body is wide, where whichever way it goes is into one. The
//!   original's body would never be down there: its round bottom rides on them and its solver pushes it off them.
//!   Here one that stands there with no way to go ([`is_shut_in`]) is swept as thin as [`SQUEEZED_RADIUS`] until it
//!   has come away from the place or jumps ([`slide_squeezed`], **stand-in**). Its core still crosses no face: it
//!   comes out through a gap, never through a wall.
//! - Dead puppets, items and fliers are not obstacles; the other puppets are handled by
//!   [`Crowd`], not by the sweep. The other half, the player's walker meeting the puppets, is
//!   [`crate::solid_bodies`] (T09-205).
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_meta::{Container, Value};
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};
use ss2_physics::spatial::Layers;

/// The physics layer of a puppet's own collider (shots hit it, a puppet's sweep skips it: the
/// other puppets are the [`Crowd`]'s business).
pub const PUPPET_LAYER: Layers = Layers(1 << 2);

/// What the original's sight, range-damage and auto-aim rays meet (T09-140, its category table in
/// `docs/re/wld-physics.md`): the level, its doors, movers and props, never a character's body.
#[must_use]
pub fn past_characters() -> QueryFilter {
    QueryFilter {
        mask: Layers(!PUPPET_LAYER.0),
        ..ss2_physics::ballistics::ignore_collider(None)
    }
}

/// The sweep stops this far from what it touched, metres.
pub const SKIN: f32 = 0.005;
/// The lowest point of the swept capsule is this far above the puppet's step-up height, metres.
pub const LIFT: f32 = 0.05;
/// The least height the swept capsule keeps, metres.
pub const MIN_BAND: f32 = 0.3;
/// Contacts one move slides along before the rest of it is given up.
pub const MAX_SLIDES: usize = 4;
/// A move shorter than this, metres, is not swept.
const MIN_MOVE: f32 = 1e-5;
/// A contact no farther than this, metres, is one the hull already touches.
const TOUCH: f32 = 1e-4;
/// A hit whose normal is more vertical than this does not stop a move (a floor or a ceiling).
const VERTICAL_NORMAL: f32 = 0.9;

/// Where the lower band starts above the feet, metres (**stand-in**). With the capsule's round
/// bottom, which also rides over what it meets no steeper than the walkable slope, a puppet of the
/// common size walks a stair's riser of up to about 0.38 m, the like of what it walks down
/// ([`crate::ground::SNAP_DROP`]). The original's rigid body rides up a low edge on its round
/// bottom and its momentum; with 0.1 m here the kinematic hull stopped at every step of a stair to
/// wait for its next auto-jump (at most one a second). Above it the lower band ([`slide_low`])
/// meets a face, and the puppet climbs it only by the original's auto-jump ([`crate::ground`]).
pub const RIDE: f32 = 0.2;

/// A puppet's hull: an upright capsule round the vertical axis through its feet.
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Hull {
    /// The capsule's radius, metres.
    pub radius: f32,
    /// The lowest point above the feet, metres.
    pub bottom: f32,
    /// The highest point above the feet, metres.
    pub top: f32,
    /// How far the body reaches from the vertical axis through its feet, its length included
    /// (T09-134): the radius for an upright body, more for one with a part lying on its side (a
    /// rhino, a tank's treads, the T-Mech). The sweep puts the capsule this much minus the radius
    /// ahead along the move (the original's body faces where it walks), so the front of a long
    /// body meets a wall and its width passes a gap.
    pub reach: f32,
}

impl Hull {
    /// The hull of a puppet whose model could not be read (**stand-in**: 0.45 m round and 2.1 m
    /// tall, the size of the human enemies' hulls: the barbarian's is 0.50 and 2.11).
    pub const STAND_IN: Self = Self {
        radius: 0.45,
        bottom: 0.0,
        top: 2.1,
        reach: 0.45,
    };

    /// This hull scaled by `stretch` (`GetPuppetStretch`: the parameter file's `pbp_fStretch`
    /// times the placed puppet's `en_fStretch`; the original makes the model and its mechanism
    /// at that scale). A stretch that is not a positive number leaves the hull as it is.
    #[must_use]
    pub fn scaled(&self, stretch: f32) -> Self {
        if !stretch.is_finite() || stretch <= 0.0 {
            return *self;
        }
        Self {
            radius: self.radius * stretch,
            bottom: self.bottom * stretch,
            top: self.top * stretch,
            reach: self.reach * stretch,
        }
    }

    /// How far ahead of the feet the swept capsule's axis stands (module docs, [`Self::reach`]).
    fn ahead(&self) -> f32 {
        (self.reach - self.radius).max(0.0)
    }

    /// The hull of the default mechanism of the model file `bytes`: the primitive hulls of the
    /// parts of the mechanism template named `Default` (the first template when none is), merged
    /// into one upright capsule (module docs). The template list is the model's own or, when the
    /// model names an external `.mch` file for it, that file's (`read` fetches a file by its
    /// path). `None` when the model has no readable template.
    #[must_use]
    pub fn from_model(bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Self> {
        if let Some(hull) = Self::from_template_bytes(bytes) {
            return Some(hull);
        }
        Self::from_template_bytes(&external_templates(bytes, read)?)
    }

    /// [`Self::from_model`] without the external file: a file (a model or a `.mch`) that holds the
    /// template list itself.
    #[must_use]
    pub fn from_template_bytes(bytes: &[u8]) -> Option<Self> {
        let mut bounds = Bounds::default();
        walk_default_template(bytes, false, &mut |at, kind, size, _| {
            bounds.add(at, kind, size[0], size[1], size[2]);
        })?;
        bounds.hull()
    }

    /// The capsule the sweep casts for a puppet at `feet` that climbs `climb` metres (its
    /// auto-jump's reach, [`crate::ground::Limits::climb`]): its centre, half the length of its
    /// straight part and its radius. `band` is the most it may stand tall above its lowest point
    /// ([`LIFT`] over the climb, at most half the hull): [`f32::MAX`] for the whole hull,
    /// [`MIN_BAND`] for the part that goes under a ceiling lower than the hull.
    #[must_use]
    pub fn probe(&self, feet: Vec3, climb: f32, band: f32) -> (Vec3, f32, f32) {
        let lowest = self.upper_bottom(climb);
        let top = self
            .top
            .max(lowest + MIN_BAND)
            .min(lowest + band.max(MIN_BAND));
        // The capsule stays inside its band: a hull wider than the band is tall is swept with a
        // radius of half the band (a round-bottomed capsule that is wider than it is tall would
        // dip under the band and scrape the terrain the floor follows).
        let radius = self.radius.min(0.5 * (top - lowest));
        let straight = (top - lowest - 2.0 * radius).max(0.0);
        (
            Vec3::new(feet.x, feet.y + (lowest + top) * 0.5, feet.z),
            straight * 0.5,
            radius,
        )
    }

    /// The lowest point of the upper band above the feet.
    fn upper_bottom(&self, climb: f32) -> f32 {
        self.bottom.max(climb.min(0.5 * (self.top - self.bottom))) + LIFT
    }

    /// The capsule of the lower band ([`slide_low`]): from [`RIDE`] (plus [`LIFT`]) above the feet
    /// up to the upper band's lowest point; `None` when the two leave no room for it.
    #[must_use]
    pub fn probe_low(&self, feet: Vec3, climb: f32) -> Option<(Vec3, f32, f32)> {
        let lowest = self.bottom.max(0.0) + RIDE + LIFT;
        let top = self.upper_bottom(climb);
        if top - lowest < 0.05 {
            return None;
        }
        let radius = self.radius.min(0.5 * (top - lowest));
        let straight = (top - lowest - 2.0 * radius).max(0.0);
        Some((
            Vec3::new(feet.x, feet.y + (lowest + top) * 0.5, feet.z),
            straight * 0.5,
            radius,
        ))
    }
}

/// The mass of the default mechanism of the model file `bytes`, kilograms (its own template list
/// or its external one, as [`Hull::from_model`]): the player's is 100, a chicken's 10, an albino's
/// 850. `None` when no template is readable or its mass is not a positive number.
#[must_use]
pub fn mass_from_model(bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<f32> {
    fn of(bytes: &[u8]) -> Option<f32> {
        with_default_template(bytes, |_, template, _| {
            let mass = template.values.get(1)?.as_f64()? as f32;
            (mass.is_finite() && mass > 0.0).then_some(mass)
        })
    }
    of(bytes).or_else(|| of(&external_templates(bytes, read)?))
}

/// What a walk over a template's hulls gives each: its placement, kind, sizes and part.
type Visit<'a> = dyn FnMut(&Placement, i64, [f32; 3], u64) + 'a;

/// Visit the primitive hulls of the mechanism template named `Default` (the first template when
/// none is) of the file `bytes`: those of the first parts that have any, from the root down
/// (`whole` false: the body the puppet collides with), or every part's (`whole` true: what a shot
/// can meet), each with the [`part_id`] of its part's name. `None` when the file has no
/// readable template.
fn walk_default_template(bytes: &[u8], whole: bool, visit: &mut Visit<'_>) -> Option<()> {
    with_default_template(bytes, |decoded, template, named| {
        let root = template.values.get(2)?.as_struct()?;
        let walk = Walk {
            decoded,
            named,
            whole,
        };
        walk.collect(root, &Placement::IDENTITY, visit, 0)
    })
}

/// Give `with` the mechanism template named `Default` (the first one when none is) of the file
/// `bytes`.
pub(crate) fn with_default_template<T>(
    bytes: &[u8],
    with: impl FnOnce(
        &ss2_meta::Decoded,
        &ss2_meta::Struct,
        &dyn Fn(u32) -> Option<String>,
    ) -> Option<T>,
) -> Option<T> {
    pick_template(bytes, "Default", true, with)
}

/// Give `with` the mechanism template named `name` of the file `bytes`.
pub(crate) fn with_template<T>(
    bytes: &[u8],
    name: &str,
    with: impl FnOnce(
        &ss2_meta::Decoded,
        &ss2_meta::Struct,
        &dyn Fn(u32) -> Option<String>,
    ) -> Option<T>,
) -> Option<T> {
    pick_template(bytes, name, false, with)
}

/// Give `with` the mechanism template named `wanted` of the file `bytes`; without one the first,
/// if `or_first`.
fn pick_template<T>(
    bytes: &[u8],
    wanted: &str,
    or_first: bool,
    with: impl FnOnce(
        &ss2_meta::Decoded,
        &ss2_meta::Struct,
        &dyn Fn(u32) -> Option<String>,
    ) -> Option<T>,
) -> Option<T> {
    let container = Container::parse(bytes).ok()?;
    let decoded = container.decode_objects().ok()?;
    let named = |id: u32| container.ident(id);
    let holder = decoded
        .objects
        .iter()
        .find(|o| decoded.types.type_name(o.type_id) == Some("CMechanismTemplateHolder"))?;
    let Value::Struct(holder) = &holder.value else {
        return None;
    };
    // The template list is the holder's last list member (its last member in most models;
    // `Tank_General` and `Tank_Monster` store one more pointer after it).
    let templates = holder.values.iter().rev().find_map(|v| match v {
        Value::List(list) => Some(list),
        _ => None,
    })?;
    let mut chosen = None;
    for template in templates {
        let object = decoded.object(template.as_ref_id()?)?;
        let Value::Struct(s) = &object.value else {
            continue;
        };
        let name = match s.values.first() {
            Some(Value::Ident(id)) => named(*id),
            _ => None,
        };
        if (or_first && chosen.is_none()) || name == Some(wanted) {
            chosen = Some(s);
        }
        if name == Some(wanted) {
            break;
        }
    }
    with(&decoded, chosen?, &|id| named(id).map(str::to_string))
}

/// The external template file (`.mch`) a model names for its mechanisms.
pub(crate) fn external_templates(
    bytes: &[u8],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let container = Container::parse(bytes).ok()?;
    let external = container
        .external_objects
        .iter()
        .find(|e| container.external_type_name(e.type_id) == Some("CMechanismTemplateHolder"))?;
    let path = container
        .files
        .get(external.file_ref as usize)?
        .path
        .to_string();
    read(&path)
}

/// One primitive hull of a part of a puppet's default mechanism, in model space at stretch 1 and
/// the rest placement (T09-147: what a shot meets, [`crate::puppet_body`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Primitive {
    /// 0 sphere, 1 box, 2 capsule, 3 cylinder (`docs/re/wld-geometry.md`).
    pub kind: i64,
    /// Its centre.
    pub centre: Vec3,
    /// Its own axes (x, y, z) in model space; a capsule's length lies along the second.
    pub axes: [Vec3; 3],
    /// Its three sizes, full ones: a sphere's diameter; a box's width, height and depth; a
    /// capsule's or a cylinder's diameter and length.
    pub size: [f32; 3],
    /// The mechanism part it belongs to, as [`part_id`] of its name (T09-215: a shield covers a
    /// part, `docs/re/puppet-tools.md` section 6); 0 for a part without a name.
    pub part: u64,
}

/// The identity of a mechanism part's name (`L_Hand`), ignoring ASCII case; 0 for no name.
#[must_use]
pub fn part_id(name: &str) -> u64 {
    if name.is_empty() {
        return 0;
    }
    // FNV-1a.
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Every primitive hull of every part of the default mechanism of the model file `bytes` (its
/// own template list or its external one, as [`Hull::from_model`]); empty when none is readable.
#[must_use]
pub fn primitives_from_model(
    bytes: &[u8],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<Primitive> {
    fn of(bytes: &[u8]) -> Option<Vec<Primitive>> {
        let mut out = Vec::new();
        walk_default_template(bytes, true, &mut |at, kind, size, part| {
            let usable = at.translation.is_finite() && size.iter().all(|s| s.is_finite());
            if usable && size[0] > 0.0 {
                out.push(Primitive {
                    kind,
                    centre: at.translation,
                    axes: [Vec3::X, Vec3::Y, Vec3::Z].map(|a| at.rotate(a)),
                    size,
                    part,
                });
            }
        })?;
        (!out.is_empty()).then_some(out)
    }
    of(bytes)
        .or_else(|| of(&external_templates(bytes, read)?))
        .unwrap_or_default()
}

impl Primitive {
    /// Its volume, and its moment of inertia about the unit axis `about` through its own centre
    /// per unit of density.
    fn inertia(&self, about: Vec3) -> (f32, f32) {
        use std::f32::consts::PI;
        let along = |i: usize| self.axes[i].dot(about).powi(2);
        let [a, b, c] = self.size;
        let r = a * 0.5;
        let ball = 4.0 / 3.0 * PI * r.powi(3);
        // Turned about its length by `axial`, across it by `across`.
        let round = |axial: f32, across: f32| axial * along(1) + across * (1.0 - along(1));
        match self.kind {
            0 => (ball, ball * 0.4 * r * r),
            1 => {
                let v = a * b * c;
                let sum = a * a + b * b + c * c;
                let about = (0..3).map(|i| along(i) * (sum - self.size[i].powi(2)));
                (v, v / 12.0 * about.sum::<f32>())
            }
            2 => {
                let l = (b - a).max(0.0);
                let rod = PI * r * r * l;
                let axial = rod * r * r * 0.5 + ball * 0.4 * r * r;
                let across = rod * (l * l / 12.0 + r * r * 0.25)
                    + ball * (0.4 * r * r + l * l * 0.25 + 0.375 * l * r);
                (rod + ball, round(axial, across))
            }
            _ => {
                let v = PI * r * r * b;
                let across = v * (b * b / 12.0 + r * r * 0.25);
                (v, round(v * r * r * 0.5, across))
            }
        }
    }
}

/// The centre of mass of a body of `shapes` of one density, in their space; `None` without
/// shapes that have a volume.
#[must_use]
pub fn mass_centre(shapes: &[Primitive]) -> Option<Vec3> {
    let (volume, sum) = shapes.iter().fold((0.0, Vec3::ZERO), |(volume, sum), p| {
        let own = p.inertia(Vec3::Y).0;
        (volume + own, sum + p.centre * own)
    });
    (volume.is_finite() && volume > 0.0)
        .then(|| sum / volume)
        .filter(|c| c.is_finite())
}

/// The moment of inertia per unit of mass, m^2, of a body of `shapes` of one density about the
/// axis `about` through its centre of mass; `None` without shapes that have a volume.
#[must_use]
pub fn inertia_about(shapes: &[Primitive], about: Vec3) -> Option<f32> {
    let about = about.try_normalize()?;
    let each: Vec<(f32, f32, Vec3)> = shapes
        .iter()
        .map(|p| {
            let (volume, own) = p.inertia(about);
            (volume, own, p.centre)
        })
        .collect();
    let volume: f32 = each.iter().map(|e| e.0).sum();
    if !(volume.is_finite() && volume > 0.0) {
        return None;
    }
    let middle = mass_centre(shapes)?;
    let total: f32 = each
        .iter()
        .map(|&(v, own, at)| own + v * (at - middle).reject_from_normalized(about).length_squared())
        .sum();
    (total.is_finite() && total > 0.0).then_some(total / volume)
}

/// A rotation (a unit quaternion, x y z w) and a translation.
#[derive(Clone, Copy, Debug)]
struct Placement {
    rotation: [f32; 4],
    translation: Vec3,
}

impl Placement {
    const IDENTITY: Self = Self {
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: Vec3::ZERO,
    };

    fn of(value: &Value) -> Option<Self> {
        let both = value.as_struct()?;
        let floats = |v: &Value| -> Option<Vec<f32>> {
            v.as_struct()?
                .values
                .iter()
                .map(|f| f.as_f64().map(|f| f as f32))
                .collect()
        };
        let q = floats(both.values.first()?)?;
        let t = floats(both.values.get(1)?)?;
        if q.len() != 4 || t.len() != 3 {
            return None;
        }
        Some(Self {
            rotation: [q[0], q[1], q[2], q[3]],
            translation: Vec3::new(t[0], t[1], t[2]),
        })
    }

    fn rotate(&self, v: Vec3) -> Vec3 {
        let [x, y, z, w] = self.rotation;
        let q = Vec3::new(x, y, z);
        let t = q.cross(v) * 2.0;
        v + t * w + q.cross(t)
    }

    /// This placement, then `inner` inside it.
    fn then(&self, inner: &Self) -> Self {
        let [ax, ay, az, aw] = self.rotation;
        let [bx, by, bz, bw] = inner.rotation;
        Self {
            rotation: [
                aw * bx + ax * bw + ay * bz - az * by,
                aw * by - ax * bz + ay * bw + az * bx,
                aw * bz + ax * by - ay * bx + az * bw,
                aw * bw - ax * bx - ay * by - az * bz,
            ],
            translation: self.translation + self.rotate(inner.translation),
        }
    }
}

/// What [`Walk::collect`] needs throughout a template.
struct Walk<'a> {
    decoded: &'a ss2_meta::Decoded,
    /// The container's identifiers by number.
    named: &'a dyn Fn(u32) -> Option<String>,
    /// Every part's hulls, not only the first that have any.
    whole: bool,
}

impl Walk<'_> {
    /// The hulls of a mechanism part, given to `visit` with the [`part_id`] of the part's name; a
    /// part with none of its own gives its children's (the legs and the trunk of a mech: a part
    /// with its own hull is the body, the parts under it are limbs that follow the bones), and
    /// with `whole` every part gives them too. `None` when the part is not a part. A part is
    /// `(name, placement, body, joint, hulls, children, ...)`.
    fn collect(
        &self,
        part: &ss2_meta::Struct,
        parent: &Placement,
        visit: &mut Visit<'_>,
        depth: usize,
    ) -> Option<()> {
        let decoded = self.decoded;
        let name = match part.values.first() {
            Some(Value::Ident(id)) => (self.named)(*id).map_or(0, |n| part_id(&n)),
            _ => 0,
        };
        let place = parent.then(&Placement::of(part.values.get(1)?)?);
        let mut own_hulls = false;
        if let Value::List(hulls) = part.values.get(4)? {
            own_hulls = !hulls.is_empty();
            for entry in hulls {
                let entry = entry.as_struct()?;
                // The shape's primitive hull is the member that points at a
                // `CPrimitiveHullTemplate`: most models store the shape with five members (the
                // hull fourth), the tank models `Tank_General` and `Tank_Monster` an older layout
                // with four (the hull third).
                let Some(object) = entry
                    .values
                    .iter()
                    .filter_map(Value::as_ref_id)
                    .filter_map(|id| decoded.object(id))
                    .find(|o| decoded.types.type_name(o.type_id) == Some("CPrimitiveHullTemplate"))
                else {
                    continue;
                };
                let Value::Struct(hull) = &object.value else {
                    continue;
                };
                let own = Placement::of(hull.values.first()?)?;
                let desc = hull.values.get(2)?.as_struct()?;
                let kind = desc.values.first().and_then(Value::as_i64)?;
                let float = |i: usize| desc.values.get(i).and_then(Value::as_f64).map(|v| v as f32);
                visit(
                    &place.then(&own),
                    kind,
                    [float(1)?, float(2)?, float(3)?],
                    name,
                );
            }
        }
        if depth < 8
            && (self.whole || !own_hulls)
            && let Some(Value::List(children)) = part.values.get(5)
        {
            for child in children {
                if let Some(child) = child.as_struct() {
                    self.collect(child, &place, visit, depth + 1)?;
                }
            }
        }
        Some(())
    }
}

/// The box round the hulls read so far, and the widest radius.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    low: f32,
    high: f32,
    radius: f32,
    /// The farthest the shapes reach from the vertical axis, their length included.
    far: f32,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            low: f32::MAX,
            high: f32::MIN,
            radius: 0.0,
            far: 0.0,
        }
    }
}

impl Bounds {
    /// Add a primitive of `kind` (0 sphere, 1 box, 2 capsule, 3 cylinder: `docs/re/wld-geometry.md`;
    /// the three floats are full sizes) at `at`.
    fn add(&mut self, at: &Placement, kind: i64, a: f32, b: f32, c: f32) {
        let up = at.rotate(Vec3::Y);
        let flat = |v: Vec3| v.x.hypot(v.z);
        // How far the shape reaches from its own centre vertically, and its radius round the
        // vertical axis (module docs: a shape on its side keeps its vertical extent and its own
        // cross-section as the radius, its length is left out).
        let (vertical, round) = match kind {
            // A sphere's first float is its diameter.
            0 => (a * 0.5, a * 0.5),
            // A box: its width, height and depth.
            1 => {
                let (hx, hy, hz) = (a * 0.5, b * 0.5, c * 0.5);
                let axes = [(hx, at.rotate(Vec3::X)), (hy, up), (hz, at.rotate(Vec3::Z))];
                (
                    axes.iter().map(|(h, u)| h * u.y.abs()).sum(),
                    (hx + hz) * 0.5,
                )
            }
            // A capsule or a cylinder: the diameter and the full length along its own up axis.
            _ => {
                let radius = a * 0.5;
                let straight = (b * 0.5 - radius).max(0.0);
                (straight * up.y.abs() + radius, radius)
            }
        };
        self.low = self.low.min(at.translation.y - vertical);
        self.high = self.high.max(at.translation.y + vertical);
        self.radius = self.radius.max(flat(at.translation) + round);
        // How far the shape reaches from the vertical axis through the feet, its length included
        // (a capsule or a cylinder on its side, a box turned any way).
        let far = match kind {
            0 => flat(at.translation) + a * 0.5,
            1 => {
                let (hx, hy, hz) = (a * 0.5, b * 0.5, c * 0.5);
                let (ux, uz) = (at.rotate(Vec3::X), at.rotate(Vec3::Z));
                let mut far = 0.0_f32;
                for sx in [-1.0, 1.0] {
                    for sy in [-1.0, 1.0] {
                        for sz in [-1.0, 1.0] {
                            let corner =
                                at.translation + ux * (hx * sx) + up * (hy * sy) + uz * (hz * sz);
                            far = far.max(flat(corner));
                        }
                    }
                }
                far
            }
            _ => {
                let radius = a * 0.5;
                let straight = (b * 0.5 - radius).max(0.0);
                flat(at.translation + up * straight).max(flat(at.translation - up * straight))
                    + radius
            }
        };
        self.far = self.far.max(far);
    }

    fn hull(&self) -> Option<Hull> {
        if self.radius.is_nan() || self.radius <= 0.0 || self.high.is_nan() || self.high <= self.low
        {
            return None;
        }
        Some(Hull {
            radius: self.radius,
            bottom: self.low,
            top: self.high,
            reach: self.far.max(self.radius),
        })
    }
}

/// What a swept move came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    /// The horizontal move that is allowed.
    pub delta: Vec3,
    /// Whether something stopped or bent it.
    pub blocked: bool,
    /// The horizontal unit normal of the first thing that stopped it.
    pub normal: Option<Vec3>,
    /// Where the first thing that stopped it was touched.
    pub contact: Option<Vec3>,
    /// Whether that thing is what a puppet may jump off (T09-148): the level's static collision
    /// or a mover's part. A door is one too, which only the caller can tell (`collider`).
    pub contact_solid: bool,
    /// The id of the moving collider that was touched, when it is one.
    pub collider: Option<u64>,
}

/// Which part of the hull a sweep casts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Band {
    /// From the climb height (at most half the hull) to the top, put ahead by the body's length.
    Upper,
    /// From [`RIDE`] to the upper band ([`slide_low`]).
    Lower,
}

/// What the body of `hull` at `feet` is stopped by: a model's faces only from their front, the middle of the body
/// decides (module docs, T09-870). What it stands in and leaves neither stops it nor hides what else is on its way
/// (T09-876).
pub(crate) fn filter_of(hull: &Hull, feet: Vec3, statics: bool) -> QueryFilter {
    QueryFilter {
        mask: Layers(!PUPPET_LAYER.0),
        statics,
        middle: Some(feet + Vec3::Y * (0.5 * (hull.bottom + hull.top))),
        leaves: true,
        ..QueryFilter::default()
    }
}

/// How far the feeler `probe` of the puppet at `feet` gets before it meets something a hull is
/// stopped by, never another puppet (T09-136, [`crate::steer`]); `None` when it meets nothing.
pub fn feel<S: SpatialQuery + ?Sized>(
    physics: &S,
    feet: Vec3,
    probe: crate::steer::Probe,
) -> Option<f32> {
    // As the original's rays: through a face from behind.
    let filter = QueryFilter {
        mask: Layers(!PUPPET_LAYER.0),
        front_only: true,
        ..QueryFilter::default()
    };
    let from = feet + Vec3::Y * probe.height;
    if probe.radius > 0.0 {
        let ball = Shape::Sphere {
            radius: probe.radius,
        };
        let cast = physics.shapecast(&ball, from, probe.direction * probe.reach, &filter);
        return cast.ok().flatten().map(|hit| hit.distance);
    }
    let ray = ss2_physics::geometry::Ray::new(from, probe.direction)?;
    physics
        .raycast(&ray, probe.reach, &filter)
        .map(|hit| hit.distance)
}

/// Where a horizontal move `flat` of the puppet at `feet` ends against what the physics world
/// holds, with `hull`'s capsule above its climb height `climb` (module docs): the move itself
/// when nothing is in the way, else the move up to the first contact and the rest slid along it,
/// up to [`MAX_SLIDES`] contacts. A puppet that starts inside something may move away from it,
/// and one that only touches something is stepped [`SKIN`] off it unless it moves into it.
/// `statics` false leaves the level's static collision out (module docs).
pub fn slide<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    climb: f32,
    feet: Vec3,
    flat: Vec3,
    statics: bool,
) -> Slide {
    let whole = (Band::Upper, f32::MAX);
    sweep(physics, hull, climb, feet, flat, statics, whole)
}

/// [`slide`] for the hull's lower band (T09-134): from [`RIDE`] above the feet up to the upper
/// band. A face met there is what the original's puppet climbs by its auto-jump or is held by
/// ([`crate::ground`]); a surface no steeper than the walkable slope (a ramp, the rim of a kerb
/// the round bottom rides over) is the floor rule's and does not stop the move.
pub fn slide_low<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    climb: f32,
    feet: Vec3,
    flat: Vec3,
    statics: bool,
) -> Slide {
    let whole = (Band::Lower, f32::MAX);
    sweep(physics, hull, climb, feet, flat, statics, whole)
}

/// [`slide`] and then [`slide_low`] for a body that things shut in, as thin as [`SQUEEZED_RADIUS`] (T09-878, module
/// docs): the core of each band's capsule, so what the round ends ride over is still ridden over.
pub fn slide_squeezed<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    climb: f32,
    feet: Vec3,
    flat: Vec3,
    statics: bool,
) -> (Slide, Slide) {
    let thin = |flat, band| {
        let core = (band, SQUEEZED_RADIUS);
        sweep(physics, hull, climb, feet, flat, statics, core)
    };
    let upper = thin(flat, Band::Upper);
    let lower = thin(upper.delta, Band::Lower);
    (upper, lower)
}

/// The radius of a body that comes out from between things that shut it in, metres (**stand-in**, module docs).
pub const SQUEEZED_RADIUS: f32 = 0.1;
/// The ways [`is_shut_in`] tries.
const WAYS_OUT: u32 = 8;

/// Whether the puppet at `feet`, which is held on its way along `flat`, can go no other way either, not half its own
/// radius (T09-878, module docs). The way back is asked first, so one that pushes against a wall costs two sweeps.
pub fn is_shut_in<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    climb: f32,
    feet: Vec3,
    flat: Vec3,
    statics: bool,
) -> bool {
    let back = (-flat.z).atan2(-flat.x);
    (0..WAYS_OUT).all(|i| {
        let angle = back + i as f32 * std::f32::consts::TAU / WAYS_OUT as f32;
        let way = Vec3::new(angle.cos(), 0.0, angle.sin()) * hull.radius;
        let upper = slide(physics, hull, climb, feet, way, statics);
        let lower = slide_low(physics, hull, climb, feet, upper.delta, statics);
        lower.delta.length() < 0.5 * hull.radius
    })
}

#[allow(clippy::too_many_arguments)]
fn sweep<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    climb: f32,
    feet: Vec3,
    flat: Vec3,
    statics: bool,
    (part, thin): (Band, f32),
) -> Slide {
    let flat = Vec3::new(flat.x, 0.0, flat.z);
    let free = Slide {
        delta: flat,
        blocked: false,
        normal: None,
        contact: None,
        contact_solid: false,
        collider: None,
    };
    if flat.length() < MIN_MOVE || !flat.is_finite() || !feet.is_finite() {
        return free;
    }
    let mut at = feet;
    let mut rest = flat;
    let mut first: Option<(Vec3, Vec3, bool, Option<u64>)> = None;
    for _ in 0..MAX_SLIDES {
        let length = rest.length();
        if length < MIN_MOVE {
            break;
        }
        let direction = rest / length;
        let filter = filter_of(hull, at, statics);
        let found = match part {
            Band::Upper => {
                // A floor or a ceiling is no wall: the hull's upper part under a ceiling lower
                // than it is left out, the part above the climb goes on.
                // A long body is swept at its feet and at its front (the nearer contact wins).
                let ahead = direction * hull.ahead();
                let offsets: &[Vec3] = if hull.ahead() > 0.01 && thin > hull.radius {
                    &[Vec3::ZERO, ahead]
                } else {
                    &[Vec3::ZERO]
                };
                let mut found = None;
                for band in [f32::MAX, MIN_BAND] {
                    let (centre, half_height, radius) = hull.probe(at, climb, band);
                    let shape = Shape::Capsule {
                        half_height,
                        radius: radius.min(thin),
                    };
                    let mut cast: Result<
                        Option<ss2_physics::query::Hit>,
                        ss2_physics::query::QueryError,
                    > = Ok(None);
                    for offset in offsets {
                        match physics.shapecast(&shape, centre + *offset, rest, &filter) {
                            Ok(Some(hit)) => {
                                let nearer = match &cast {
                                    Ok(Some(best)) => hit.distance < best.distance,
                                    _ => true,
                                };
                                if nearer {
                                    cast = Ok(Some(hit));
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                cast = Err(e);
                                break;
                            }
                        }
                    }
                    match cast {
                        Ok(Some(hit)) if hit.normal.y.abs() > VERTICAL_NORMAL => continue,
                        other => {
                            found = Some(other);
                            break;
                        }
                    }
                }
                found
            }
            Band::Lower => hull
                .probe_low(at, climb)
                .map(|(centre, half_height, radius)| {
                    match physics.shapecast(
                        &Shape::Capsule {
                            half_height,
                            radius: radius.min(thin),
                        },
                        centre,
                        rest,
                        &filter,
                    ) {
                        // A walkable slope or a rim the round bottom rides over is the floor's.
                        Ok(Some(hit))
                            if hit.normal.y > crate::ground::CLIMBABLE_COS
                                || hit.normal.y < -VERTICAL_NORMAL =>
                        {
                            Ok(None)
                        }
                        other => other,
                    }
                }),
        };
        let Some(Ok(Some(hit))) = found else {
            at += rest;
            break;
        };
        let Some(normal) = Vec3::new(hit.normal.x, 0.0, hit.normal.z).try_normalize() else {
            at += rest;
            break;
        };
        let into = rest.dot(normal);
        if !hit.started_overlapping && into >= -1e-6 && hit.distance <= TOUCH {
            // Only touched and not moved into: the sweep reports it at distance 0 whichever way
            // the move goes, and it hides what lies beyond. Step off it and sweep again.
            at += normal * SKIN;
            continue;
        }
        let solid = hit
            .collider
            .is_none_or(|c| crate::entities::mover_part_of_collider(c).is_some());
        first = first.or(Some((normal, hit.point, solid, hit.collider.map(|c| c.0))));
        let travel = if hit.started_overlapping {
            0.0
        } else {
            (hit.distance - SKIN).clamp(0.0, length)
        };
        at += direction * travel;
        let left = rest - direction * travel;
        let into = left.dot(normal);
        rest = left - normal * into.min(0.0);
    }
    let delta = Vec3::new(at.x - feet.x, 0.0, at.z - feet.z);
    Slide {
        delta,
        blocked: first.is_some(),
        normal: first.map(|f| f.0),
        contact: first.map(|f| f.1),
        contact_solid: first.is_some_and(|f| f.2),
        collider: first.and_then(|f| f.3),
    }
}

/// Whether the hull at `feet` overlaps anything but the puppets and the floor: its swept capsule
/// (module docs, `band` as in [`Hull::probe`]) shrunk by `shrink` metres. `None` when the physics world cannot answer.
pub fn overlaps<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    step_up: f32,
    band: f32,
    feet: Vec3,
    shrink: f32,
) -> Option<bool> {
    overlaps_from(physics, hull, step_up, band, feet, feet, shrink)
}

/// [`overlaps`] at `feet` for a body whose middle is on the sides of the faces it was on at `from`
/// (T09-870): what [`overlaps`] says and this does not is a face the step has brought it out through.
pub fn overlaps_from<S: SpatialQuery + ?Sized>(
    physics: &S,
    hull: &Hull,
    step_up: f32,
    band: f32,
    from: Vec3,
    feet: Vec3,
    shrink: f32,
) -> Option<bool> {
    let (centre, half_height, radius) = hull.probe(feet, step_up, band);
    let mut out = Vec::new();
    physics
        .overlap(
            &Shape::Capsule {
                half_height,
                radius: (radius - shrink).max(0.0),
            },
            centre,
            &filter_of(hull, from, true),
            &mut out,
        )
        .ok()?;
    Some(!out.is_empty())
}

/// How far over the feet the ceiling probe of [`duck_under_ceiling`] starts, metres.
const DUCK_PROBE_LIFT: f32 = 0.05;
/// How far under a ceiling the head is put by [`duck_under_ceiling`], metres.
const DUCK_CLEARANCE: f32 = 0.05;

/// Where a body that appears at `feet` with its head `top` metres over them stands once the level's
/// own ceiling is not in its head (T09-624): a spawnee that a carrying projectile brought is made
/// where the projectile ended, and a projectile that ended against a ceiling is a ball's radius
/// under it, with the body's head far into the slab. The floor probe of [`crate::ground`] then finds
/// the slab's top face a step above the feet and stands the body on the roof, out of the room and
/// out of every line of sight (the Statue room of `5_4_town_sewers` kept two of its twenty zombies
/// there for good); the original's rigid body is pushed down out of the slab and falls. Here the
/// feet are lowered until the head is a hand under the ceiling, but never under the floor below
/// (**stand-in** for the solver's push out). `feet` itself when nothing of the static level is
/// within the head's height over it, or when the level cannot answer.
#[must_use]
pub fn duck_under_ceiling<S: SpatialQuery>(physics: &S, feet: Vec3, top: f32) -> Vec3 {
    if !(top.is_finite() && top > 0.0 && feet.is_finite()) {
        return feet;
    }
    let statics = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let start = feet + Vec3::Y * DUCK_PROBE_LIFT;
    let Some(ceiling) = ss2_physics::ballistics::ray_hit(physics, start, Vec3::Y, top, &statics)
        .filter(|hit| !hit.started_overlapping)
    else {
        return feet;
    };
    let room = DUCK_PROBE_LIFT + ceiling.distance;
    if room + DUCK_CLEARANCE >= top {
        return feet;
    }
    let mut lowered = feet.y - (top - room + DUCK_CLEARANCE);
    // Not into the floor: a low room keeps what it can.
    if let Some(floor) =
        ss2_physics::ballistics::ray_hit(physics, start, Vec3::NEG_Y, top, &statics)
    {
        lowered = lowered.max(start.y - floor.distance);
    }
    Vec3::new(feet.x, lowered.min(feet.y), feet.z)
}

/// The body of a puppet or a player as the [`Crowd`] sees it: an upright cylinder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Where its feet are.
    pub feet: Vec3,
    /// Its radius.
    pub radius: f32,
    /// Its lowest point above the feet.
    pub bottom: f32,
    /// Its highest point above the feet.
    pub top: f32,
}

/// A player's body for the crowd: the standing hull of [`crate::player_hull`].
pub const PLAYER_RADIUS: f32 = crate::player_hull::PLAYER_HULL_RADIUS;
/// The height of the player's body for the crowd, metres.
pub const PLAYER_HEIGHT: f32 = crate::player_hull::PLAYER_HULL_HEIGHT;
/// How much of the sum of two radii two bodies keep apart (**stand-in**: the original's hulls touch
/// at the full sum, a kinematic puppet that is pushed against a crowd would jam).
pub const CROWD_SPACING: f32 = 0.85;
/// The cell size of the crowd's grid, metres.
const CELL: f32 = 2.0;
/// How deep a puppet's body and a player's may sit in each other, metres (T09-205, **stand-in**:
/// the original's hulls touch at the full sum of the radii). A bigger give would put a player's
/// eyes inside a boss.
pub const CONTACT_GIVE: f32 = 0.2;

/// How near the axes of a player and a body whose radii add up to `sum` may come, metres:
/// [`CROWD_SPACING`] of it for small bodies, at most [`CONTACT_GIVE`] inside it for big ones.
#[must_use]
pub fn player_spacing(sum: f32) -> f32 {
    (sum * CROWD_SPACING).max(sum - CONTACT_GIVE)
}

/// How much of an overlap a body that stands inside another is pushed out in one tick.
const SEPARATE_SHARE: f32 = 0.25;
/// How far inside another's spacing a body still counts as clear of it, metres: the slide keeps
/// the spacing only to rounding.
const SETTLED: f32 = 1e-3;
/// The least a flier on a player's head slides off it in one tick, metres (T09-199).
const SLIDE_OFF: f32 = 0.05;
/// How far over a player's head a flier is still on it and slides off, metres (T09-199): a
/// body hovering that low over him sits on him.
const OVERHEAD: f32 = 2.0;

/// The bodies that keep each other out: a grid of the puppets as they stood when the tick began,
/// their live positions, and the players. Broad phase by cell, so a horde costs what its
/// neighbours cost. Puppets are added first, then the players.
#[derive(Clone, Debug, Default)]
pub struct Crowd {
    bodies: Vec<Body>,
    /// Each body's id, in the order of `bodies` (a player's is `u64::MAX`).
    ids: Vec<u64>,
    /// The slot of each puppet's id.
    slots: std::collections::BTreeMap<u64, u32>,
    /// The cell of each puppet when the tick began.
    cells: std::collections::BTreeMap<(i32, i32), Vec<u32>>,
    /// How many of the bodies are puppets (the rest are players).
    players_from: usize,
    /// The widest body's radius.
    widest: f32,
}

fn cell_of(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
}

impl Crowd {
    /// An empty crowd.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add puppet `id` (before any player).
    pub fn add_puppet(&mut self, id: u64, body: Body) {
        let slot = self.bodies.len() as u32;
        self.cells
            .entry(cell_of(body.feet.x, body.feet.z))
            .or_default()
            .push(slot);
        self.slots.insert(id, slot);
        self.bodies.push(body);
        self.ids.push(id);
        self.players_from = self.bodies.len();
        self.widest = self.widest.max(body.radius);
    }

    /// Add a player standing at `feet`.
    pub fn add_player(&mut self, feet: Vec3) {
        self.bodies.push(Body {
            feet,
            radius: PLAYER_RADIUS,
            bottom: 0.0,
            top: PLAYER_HEIGHT,
        });
        self.ids.push(u64::MAX);
    }

    /// How many bodies the crowd holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    /// Whether the crowd holds nobody.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Puppet `id` stands at `feet` now (call it after the puppet moved).
    pub fn moved(&mut self, id: u64, feet: Vec3) {
        if let Some(&slot) = self.slots.get(&id) {
            self.bodies[slot as usize].feet = feet;
        }
    }

    /// Where body `me` (puppet `id`) ends when it moves from `from` to `to`: it does not get closer
    /// than [`CROWD_SPACING`] times the sum of the radii ([`player_spacing`] to a player) to any
    /// body whose height overlaps its own
    /// (it slides along the one it meets), and a body that already stands inside another is pushed
    /// out a share of the overlap a tick. One pressed into a pocket between bodies settles in it
    /// (it takes the one slide that keeps clear of everyone, or stays) instead of bouncing from
    /// wall to wall of the pocket. Returns `to` when nobody is near.
    #[must_use]
    pub fn constrain(&self, id: u64, me: &Body, from: Vec3, to: Vec3) -> Vec3 {
        // Bodies as far as both radii (spacing included) and a moved puppet's drift away.
        let reach = (me.radius + self.widest) * CROWD_SPACING + 0.5;
        let lo = cell_of(from.x.min(to.x) - reach, from.z.min(to.z) - reach);
        let hi = cell_of(from.x.max(to.x) + reach, from.z.max(to.z) + reach);
        let mut near = self.puppets_in(lo, hi);
        near.retain(|&s| self.ids[s as usize] != id);
        near.extend(self.players_from as u32..self.bodies.len() as u32);
        let mut target = to;
        // Sliding along one body may push into the next: a few passes settle a small crowd.
        for _ in 0..3 {
            let before = target;
            for &slot in &near {
                target = self.keep_out(
                    &self.bodies[slot as usize],
                    self.ids[slot as usize],
                    me,
                    id,
                    from,
                    target,
                );
            }
            if target == before {
                break;
            }
        }
        // A pocket between bodies (the slide along one leads into the next): the passes can end
        // inside a body the puppet was clear of, or bounce it back against the way it wants to
        // go, one wall of the pocket a tick, so that it shakes on the spot. A body pressed into a
        // pocket settles in it instead: the best single slide that stays clear of everyone and
        // does not go back, else it stays (only what it already stands in pushes it out).
        let step = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
        let went = Vec3::new(target.x - from.x, 0.0, target.z - from.z);
        let clear = !self.inside_any(&near, me, from);
        if self.enters_any(&near, me, from, target) || (clear && went.dot(step) < 0.0) {
            target = self.settle(&near, id, me, from, to);
        }
        target
    }

    /// The puppets whose cells lie from `lo` to `hi`, cell by cell. Only the cells with somebody in them are gone through
    /// (T03-104): the widest body of a level decides how far everybody looks, and around one as big as a building that is
    /// tens of thousands of empty cells for every puppet and tick.
    fn puppets_in(&self, lo: (i32, i32), hi: (i32, i32)) -> Vec<u32> {
        self.cells
            .range((lo.0, i32::MIN)..=(hi.0, i32::MAX))
            .filter(|((_, z), _)| (lo.1..=hi.1).contains(z))
            .flat_map(|(_, members)| members.iter().copied())
            .collect()
    }

    /// [`Self::constrain`] for a body whose slides do not agree (a pocket between bodies).
    fn settle(&self, near: &[u32], id: u64, me: &Body, from: Vec3, to: Vec3) -> Vec3 {
        let step = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
        let mut best: Option<(f32, Vec3)> = None;
        // A body it stands in pushes it out: no single slide is tried then.
        let slides = if self.inside_any(near, me, from) {
            &[][..]
        } else {
            near
        };
        for &slot in slides {
            let slid = self.keep_out(
                &self.bodies[slot as usize],
                self.ids[slot as usize],
                me,
                id,
                from,
                to,
            );
            let gain = Vec3::new(slid.x - from.x, 0.0, slid.z - from.z).dot(step);
            if gain > 0.0
                && best.is_none_or(|(most, _)| gain > most)
                && !self.enters_any(near, me, from, slid)
            {
                best = Some((gain, slid));
            }
        }
        if let Some((_, slid)) = best {
            return slid;
        }
        let mut stay = from;
        for &slot in near {
            stay = self.keep_out(
                &self.bodies[slot as usize],
                self.ids[slot as usize],
                me,
                id,
                from,
                stay,
            );
        }
        let mut stay = if self.enters_any(near, me, from, stay) {
            from
        } else {
            stay
        };
        stay.y = to.y;
        stay
    }

    /// Whether body `me` at `from` stands inside the spacing of a body of `near`.
    fn inside_any(&self, near: &[u32], me: &Body, from: Vec3) -> bool {
        near.iter().any(|&slot| {
            let other = &self.bodies[slot as usize];
            Self::spacing_between(me, other, self.ids[slot as usize]).is_some_and(|spacing| {
                (from.x - other.feet.x).hypot(from.z - other.feet.z) < spacing - SETTLED
            })
        })
    }

    /// Whether `target` lies inside the spacing of a body of `near` that body `me` at `from` was
    /// clear of.
    fn enters_any(&self, near: &[u32], me: &Body, from: Vec3, target: Vec3) -> bool {
        near.iter().any(|&slot| {
            let other = &self.bodies[slot as usize];
            let other_id = self.ids[slot as usize];
            let Some(spacing) = Self::spacing_between(me, other, other_id) else {
                return false;
            };
            let was = (from.x - other.feet.x).hypot(from.z - other.feet.z);
            let ends = (target.x - other.feet.x).hypot(target.z - other.feet.z);
            was >= spacing - SETTLED && ends < spacing - SETTLED
        })
    }

    /// How near the axes of `me` and `other` (whose id is `other_id`) may come, or `None` when
    /// their heights do not overlap.
    fn spacing_between(me: &Body, other: &Body, other_id: u64) -> Option<f32> {
        let low = me.feet.y + me.bottom;
        let high = me.feet.y + me.top;
        if other.feet.y + other.top <= low || other.feet.y + other.bottom >= high {
            return None;
        }
        let sum = me.radius + other.radius;
        Some(if other_id == u64::MAX {
            player_spacing(sum)
        } else {
            sum * CROWD_SPACING
        })
    }

    /// Where flier `me` (puppet `id`, T09-199) ends when it flies from `from` to `to`: it does
    /// not sink into a player from above nor hover on his head (one less than 2 m over
    /// it slides off, outwards, and one coming down beside him stays out of him), and one level
    /// with him is kept out as [`Self::constrain`] keeps out the walkers. The puppets are not in
    /// its way.
    #[must_use]
    pub fn keep_flier_out(&self, id: u64, me: &Body, from: Vec3, to: Vec3) -> Vec3 {
        let mut target = to;
        for slot in self.players_from..self.bodies.len() {
            let other = &self.bodies[slot];
            let other_id = self.ids[slot];
            let spacing = player_spacing(me.radius + other.radius);
            let head = other.feet.y + other.top;
            let (tx, tz) = (target.x - other.feet.x, target.z - other.feet.z);
            let (fx, fz) = (from.x - other.feet.x, from.z - other.feet.z);
            let near = fx.hypot(fz);
            let low = from.y + me.bottom;
            let above = low >= head - 1e-3;
            let sinks = target.y + me.bottom < head;
            let over = target.y + me.bottom <= head + OVERHEAD;
            if above && (sinks || over) && tx.hypot(tz) < spacing {
                if near < spacing {
                    let away = apart(fx, fz, id, other_id);
                    let flat = (target.x - from.x).hypot(target.z - from.z);
                    let gap = spacing - near;
                    let slide = flat.max(gap * SEPARATE_SHARE).max(SLIDE_OFF).min(gap);
                    target = Vec3::new(
                        from.x + away.x * slide,
                        target.y.max(head - me.bottom),
                        from.z + away.z * slide,
                    );
                } else {
                    let away = apart(tx, tz, id, other_id);
                    target.x = other.feet.x + away.x * spacing;
                    target.z = other.feet.z + away.z * spacing;
                }
            }
            let at = Body {
                feet: target,
                ..*me
            };
            target = self.keep_out(other, other_id, &at, id, from, target);
        }
        target
    }

    fn keep_out(
        &self,
        other: &Body,
        other_id: u64,
        me: &Body,
        id: u64,
        from: Vec3,
        target: Vec3,
    ) -> Vec3 {
        let Some(spacing) = Self::spacing_between(me, other, other_id) else {
            return target;
        };
        let (tx, tz) = (target.x - other.feet.x, target.z - other.feet.z);
        let (ox, oz) = (from.x - other.feet.x, from.z - other.feet.z);
        let limit = spacing * spacing;
        if tx * tx + tz * tz >= limit && ox * ox + oz * oz >= limit {
            return target;
        }
        let before = ox.hypot(oz);
        let away = apart(ox, oz, id, other_id);
        let step = Vec3::new(target.x - from.x, 0.0, target.z - from.z);
        let into = step.dot(away);
        let along = if into < 0.0 { step - away * into } else { step };
        let push = if before < spacing {
            (spacing - before) * SEPARATE_SHARE
        } else {
            0.0
        };
        let mut next = from + along + away * push;
        if before >= spacing {
            // It came in from outside: the slide keeps the spacing.
            let (nx, nz) = (next.x - other.feet.x, next.z - other.feet.z);
            let n = nx.hypot(nz);
            if n < spacing && n > 1e-5 {
                next.x = other.feet.x + nx / n * spacing;
                next.z = other.feet.z + nz / n * spacing;
            }
        }
        Vec3::new(next.x, target.y, next.z)
    }
}

/// The horizontal unit vector `(x, z)`, or for two bodies on top of each other a fixed direction
/// from their ids.
fn apart(x: f32, z: f32, id: u64, other_id: u64) -> Vec3 {
    let length = x.hypot(z);
    if length > 1e-4 {
        Vec3::new(x / length, 0.0, z / length)
    } else {
        let a = (id ^ other_id).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let angle = (a >> 40) as f32 / (1u64 << 24) as f32 * std::f32::consts::TAU;
        Vec3::new(angle.cos(), 0.0, angle.sin())
    }
}

#[cfg(test)]
#[path = "hull_tests.rs"]
mod tests;
