//! The roster of placed props (T09-084, [`crate::props`] module docs): `SPropEntity` crates and
//! barrels that have health from their model, take damage, break, fire their death spawner and
//! leave the collision and the draw when they are gone. Their collision is their mechanism's
//! hulls ([`crate::prop_hulls`], T09-145); the hanging platforms are let go by a hit
//! ([`crate::hanging`], a stand-in).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ss2_core::crew::{KEPT, has_helpers, in_order};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue, SpawnReport};
use ss2_vfs::{Vfs, VfsPath};

use super::GameplayWorld;
use crate::free_body::FreeBody;
use crate::hanging::{Brace, Pendulum, Swing};
use crate::joint_hinges::JointHinge;
use crate::macros::{ActionOutcome, MacroValue};
use crate::play::PLAYER_TARGET;
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::prop_hulls::{self, DEFAULT_MECHANISM, NoHull, PlacedHull, PropMechanism};
use crate::props::{self, Accumulator, Custom, Substitute};
use crate::spawn_shapes::Placement;
use crate::weights::Slider;

/// The layers of a prop's hulls: shots and blasts meet them, the walking player is stopped by them and
/// stands on them, whether the prop is fixed, hangs on a joint or a hinge (T09-914), slides (T09-158) or
/// is free (T07-068); a free one the player pushes ([`crate::prop_push`]).
pub(super) const FIXED_LAYERS: Layers = Layers(Layers::BODY.0 | Layers::PLATFORM.0);

/// A tie of the level between two things, one of them a prop.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct PropJoint {
    /// One end; `None`: the world.
    pub a: Option<EntityId>,
    /// The other end; `None`: the world.
    pub b: Option<EntityId>,
    /// Where the joint is.
    pub anchor: Vec3,
    /// A motor of the level drives [`Self::a`].
    pub motor: bool,
    /// The joint entity itself (it says `Broken` when the joint goes, T09-229).
    pub entity: Option<EntityId>,
    /// `ep_fBreakForce` (`CTestJointProperties.6`, `docs/re/bouncer-motor-joint-rules.md`
    /// section 5): the force past which the joint breaks; not above 0: never.
    pub break_force: f32,
    /// The entity whose model the joint hangs on ([`ss2_sim::wld_records::joint_hosts`]): the
    /// joint goes when that model breaks (T09-229).
    pub host: Option<EntityId>,
    /// A script's `Link` made it (T09-535): the hands of the player can pull the prop off it, and
    /// the joint says `Broken` (the matches of `2_5_land_of_giants` stand in a joint until taken).
    /// **Stand-in:** the original breaks it by the force of the manipulator; here any grip does.
    #[serde(default)]
    pub pullable: bool,
    /// The joint is a hinge ([`crate::joint_hinges`], T09-915): a prop it hangs from swings about it
    /// ([`Swing::hung`]) and does not turn every way ([`Pendulum`]).
    #[serde(default)]
    pub hinge: Option<JointHinge>,
}

/// A joint entity of the level with no ends yet, which a script's `Link` ties at run time
/// (T09-535): where it is and the force that breaks it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct ExternalJoint {
    pub anchor: Vec3,
    pub break_force: f32,
}

/// What a script's `Link` of a joint to an animated mover made (T09-548): a prop or a puppet that
/// goes where the mover goes, from where the mover stood when it was tied.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Tether {
    /// The animated mover that carries it.
    pub mover: EntityId,
    /// The mover's placement when it was tied, then at the last carry.
    pub at: Mat4,
    /// The joint entity whose `Link` this is (its `Unlink` or next `Link` ends it).
    pub joint: EntityId,
}

impl PropJoint {
    /// Whether the joint ties `id`.
    pub(super) fn ties(&self, id: EntityId) -> bool {
        self.a == Some(id) || self.b == Some(id)
    }
}

/// A prop's hanging slab (module docs of [`crate::hanging`]).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Hanging {
    /// The name of the model's bone the slab moves.
    bone: String,
    swing: Swing,
}

/// Where a joint entity's record puts the joint: its placement member, else its placement.
fn joint_place(record: &Record) -> Vec3 {
    if let Some(RecordValue::Struct(members)) =
        record.find(&MemberKey::named("CTestJointEntity", "7"))
        && let Some(RecordValue::Struct(at)) = members.get(1).map(|m| &m.value)
    {
        let part = |i: usize| match at.get(i).map(|m| &m.value) {
            Some(RecordValue::Float(v)) => Some(*v as f32),
            _ => None,
        };
        if let (Some(x), Some(y), Some(z)) = (part(0), part(1), part(2)) {
            return Vec3::new(x, y, z);
        }
    }
    record
        .placement
        .map_or(Vec3::ZERO, |t| Vec3::from_array(t.translation))
}

/// A model matrix from a snapshot this close to another, entry by entry, is the same one rounded.
const SNAPSHOT_ROUNDING: f32 = 0.02;

/// The bits of a prop's `ObjectManipulationFlags`: it can be used.
const OMF_USE: i64 = 1;
/// It can be taken.
const OMF_TAKE: i64 = 2;
/// It is held as it was taken and thrown by the point it is held at.
const OMF_DISABLE_CENTERING: i64 = 4;
/// The view on it says what the use key does.
const OMF_SHOW_MESSAGE: i64 = 8;

/// The object-manipulation flags a prop's record stores.
fn manipulation_flags(record: &Record) -> i64 {
    match record.find(&MemberKey::named(
        "SPropEntity",
        "en_ulCurrentObjectManipulationFlags",
    )) {
        Some(RecordValue::Int(flags)) => *flags,
        _ => 0,
    }
}

/// One placed prop (module docs).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PropRuntime {
    /// The spawned entity.
    pub entity: EntityId,
    target_id: TargetId,
    collider_id: ColliderId,
    /// The entity's serial in the level file (`CEntity.1`, what the original's recording names it
    /// by): `--demo-compare` breaks the prop the original broke.
    pub serial: u32,
    /// Where the prop stands (its placement).
    pub position: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// The uniform stretch of the record (`en_fStretch`).
    pub stretch: f32,
    /// The model it shows now: its own, then a substitute after a break; `None` when the record
    /// names none.
    pub model_path: Option<String>,
    /// Model-to-world, with the stretch (a stick that has swung with its platform included).
    pub model_transform: Mat4,
    /// Model-to-world where the level put the prop.
    rest_transform: Mat4,
    /// The mechanism template its record names.
    pub mechanism: String,
    /// The "appear pose animation" its record names (empty: none): the pose its hulls are made in.
    #[serde(default)]
    pose: String,
    /// The "looping life animation" its record names (empty: none), which plays as long as the prop is there: the flame of a
    /// match is an effect of it (T09-924).
    #[serde(default)]
    life: String,
    /// The object id of its model, when the record's model is stored in the world file itself
    /// (T09-154).
    #[serde(default)]
    pub(super) in_world: Option<u32>,
    /// Its record has it "active on start": its body is awake when the level starts (T09-154).
    #[serde(default)]
    active_at_start: bool,
    /// The damage sum ([`crate::props::Accumulator`]).
    pub accumulator: Accumulator,
    /// The prop is gone (hidden, no collision): its last phase broke.
    pub destroyed: bool,
    /// How many times a break has turned it into a substitute model; a co-op replica catches up by
    /// it (T08-079).
    #[serde(default)]
    pub(super) substituted: u8,
    /// A hit broke it and [`GameplayWorld::sync_deaths`] has not yet made the break: whether
    /// every remaining phase goes at once.
    pending_break: Option<bool>,
    /// The hulls of the model it shows now, where they are ([`crate::prop_hulls`]).
    hulls: Vec<PlacedHull>,
    /// The same, where the level put the prop.
    rest_hulls: Vec<PlacedHull>,
    /// Its slab, when it is a hanging platform.
    hanging: Option<Hanging>,
    /// The platform it is the stick of, and how it is tied to it.
    brace: Option<(EntityId, Brace)>,
    /// It hangs from a fixed point by a joint, and a boss walking into it shoves it aside
    /// ([`crate::hanging::Pendulum`], T09-267); with where the level put it.
    pendulum: Option<(Pendulum, Vec3, Quat)>,
    /// It hangs by its whole body from a hinge joint of the level, and swings under what stands on
    /// it ([`Swing::hung`], T09-915: the swing of `1_6_inside_temple`); with where the level put it.
    #[serde(default)]
    pub(super) hung: Option<(Swing, Vec3, Quat)>,
    /// A hit that bears on a platform has met it since the last [`GameplayWorld::sync_deaths`].
    struck: bool,
    /// What the model it shows now says about taking damage; `None` for a model that does not
    /// read or has no destruction data (the prop is then unhurtable).
    custom: Option<Custom>,
    /// The mass of its mechanism, kilograms; 0 when it has none (T09-158).
    pub mass: f32,
    /// The record lets the player take it (`OMF` take).
    pub(super) take: bool,
    /// It is thrown by the point it was held at, however light (`OMF` disable centering, T09-124).
    #[serde(default)]
    pub(super) by_grip: bool,
    /// The view on it says that it can be taken (`OMF` show message: 23 retail props, T09-124).
    #[serde(default)]
    pub(super) says_take: bool,
    /// The slider joint its body is on (a weight plate).
    pub(super) slider: Option<Slider>,
    /// Its body once it has been taken: it falls and lies where it is put.
    pub(super) loose: Option<FreeBody>,
    /// The mover's part its loose body lies on (T09-248).
    #[serde(default)]
    pub(super) riding: Option<super::Riding>,
    /// The player is carrying it: it collides with nothing and weighs on the player.
    pub(super) carried: bool,
    /// On a co-op replica: the host says a player holds it, so it is in nobody's way (T08-071).
    #[serde(skip)]
    pub(super) held_elsewhere: bool,
    /// On a co-op replica: where it is drawn, between two snapshots (T08-015); `None` where it is.
    #[serde(skip)]
    pub(super) shown: Option<Mat4>,
    /// How it is turned to the view of the player carrying it (T09-176).
    pub(super) grip: Option<Quat>,
    /// Where the player took hold of it, from the middle of its hulls (T09-298): a heavy prop
    /// let go is struck there and turns. Saved with the prop: a heavy prop held across a load is
    /// still struck where it was taken.
    #[serde(default)]
    pub(super) grab: Vec3,
    /// Its record has "collision effects" off: it raises no dust and throws up no splash.
    #[serde(default)]
    pub(super) effects_off: bool,
    /// How fast the hands are moving it, m/s: what it keeps when let go.
    #[serde(default)]
    pub(super) hand_velocity: Vec3,
    /// How it turns, radians per second about this axis, once let go.
    pub(super) spin: Vec3,
    /// The player has had it: it turns as it falls, until it lies still.
    pub(super) tumbling: bool,
    /// The record's shadow setting is the one that casts a dynamic shadow (T05-101: `EntityShadowType` 1; 0 is the
    /// shadow baked into the lightmaps and 2 none): the renderer lays a blob shadow under it.
    #[serde(default)]
    pub casts_shadow: bool,
    /// A script's `DisablePhysics` took its body away (T09-549): it stays where it is, whatever
    /// hits or moves under it, until `EnablePhysics`.
    #[serde(default)]
    pub(super) physics_off: bool,
    /// Seconds since it last touched water (T07-064: its splash waits for a quarter of a second out of it).
    pub(super) water_idle: f32,
    /// Seconds until a hard touch of it raises dust again (T09-299).
    #[serde(skip)]
    pub(super) touch_wait: f32,
    /// The impulse the hits since the last step have given its body, kilogram metres per second
    /// (T07-068, [`crate::prop_push::hit_impulse`]).
    pub(super) push: Vec3,
    /// The angular impulse of the same hits about its middle (T09-124, [`crate::prop_push::twist`]).
    #[serde(default)]
    pub(super) twist: Vec3,
    /// A script armed `ReportDamage`: the next hit is told as `Damaged` (T09-166, the same
    /// one-shot as a static model's).
    pub(super) report: bool,
    /// The armed report has fired and has not been sent yet.
    pub(super) damaged: bool,
}

impl PropRuntime {
    /// Drawn, hit and in the way of a shot.
    #[must_use]
    pub fn present(&self) -> bool {
        !self.destroyed
    }

    /// How far along its slider a weight plate has moved from where the level put it, metres.
    #[must_use]
    pub fn slider_offset(&self) -> Option<f32> {
        self.slider.map(|s| s.offset)
    }

    /// Model-to-world to draw it with: [`Self::model_transform`], but on a co-op replica a moving
    /// prop is drawn between two snapshots (T08-015).
    #[must_use]
    pub fn drawn_transform(&self) -> Mat4 {
        self.shown.unwrap_or(self.model_transform)
    }

    /// The host says its model is at `transform` now (T08-071, a co-op replica): its collision goes
    /// with it, by the same motion from where the level put it.
    pub(super) fn follow(&mut self, transform: Mat4) {
        self.model_transform = transform;
        // Where the level put it, but for the snapshot's rounding: its own hulls, not rounded ones.
        if transform.abs_diff_eq(self.rest_transform, SNAPSHOT_ROUNDING) {
            self.hulls.clone_from(&self.rest_hulls);
            return;
        }
        let motion = transform * self.rest_transform.inverse();
        if !motion.is_finite() {
            return;
        }
        let (_, turn, _) = motion.to_scale_rotation_translation();
        self.hulls = self
            .rest_hulls
            .iter()
            .map(|h| PlacedHull {
                position: motion.transform_point3(h.position),
                rotation: (turn * h.rotation).normalize(),
                ..*h
            })
            .collect();
    }

    /// Move the whole prop by `by`.
    pub(super) fn shift(&mut self, by: Vec3) {
        self.position += by;
        let moved = Mat4::from_translation(by);
        self.model_transform = moved * self.model_transform;
        self.rest_transform = moved * self.rest_transform;
        for hull in self.hulls.iter_mut().chain(&mut self.rest_hulls) {
            hull.position += by;
        }
    }

    /// Its collision is `hulls` from now on ([`Self::turn_to`]).
    pub(super) fn set_placed(&mut self, hulls: Vec<PlacedHull>) {
        self.rest_transform = self.model_transform;
        self.rest_hulls.clone_from(&hulls);
        self.hulls = hulls;
    }

    /// Whether a hit has broken it and the break has not been made yet.
    #[must_use]
    pub fn break_pending(&self) -> bool {
        self.pending_break.is_some()
    }

    /// The animation it plays as long as it is there, if any (T09-924).
    #[must_use]
    pub fn life_animation(&self) -> Option<&str> {
        (!self.life.is_empty()).then_some(self.life.as_str())
    }

    /// Whether the view on it says that the player can take it (T09-124).
    #[must_use]
    pub fn says_take(&self) -> bool {
        self.says_take
    }

    /// The hulls it collides with, where they are now; none for a model without the mechanism it
    /// names.
    #[must_use]
    pub fn hulls(&self) -> &[PlacedHull] {
        &self.hulls
    }

    /// The body of a prop that hangs from a hinge of the level, with all of it swinging
    /// ([`Swing::hung`], T09-915).
    #[must_use]
    pub fn hung(&self) -> Option<&Swing> {
        self.hung.as_ref().map(|(swing, _, _)| swing)
    }

    /// The swing of a hanging platform's slab ([`crate::hanging`]).
    #[must_use]
    pub fn swing(&self) -> Option<&Swing> {
        self.hanging.as_ref().map(|h| &h.swing)
    }

    /// The platform this prop is the stick of.
    #[must_use]
    pub fn braces(&self) -> Option<EntityId> {
        self.brace.map(|(platform, _)| platform)
    }

    /// For a platform whose slab has swung: the name of the bone of its model that the slab is
    /// drawn with, and that part's model-to-world. The rest of the model stays at
    /// [`Self::model_transform`].
    #[must_use]
    pub fn swung_part(&self) -> Option<(&str, Mat4)> {
        let h = self.hanging.as_ref()?;
        (h.swing.angle() > 0.0).then(|| (h.bone.as_str(), h.swing.motion() * self.model_transform))
    }

    /// The bone [`Self::swung_part`] will name once the slab of this platform swings; `None` for any other prop.
    #[must_use]
    pub fn hinged_bone(&self) -> Option<&str> {
        Some(self.hanging.as_ref()?.bone.as_str())
    }

    /// Whether `hit` meets the hanging slab rather than the fixed bracket: a blast does, any
    /// other hit by the part its point is nearer to.
    fn meets_slab(&self, hit: &DamageHit) -> bool {
        if matches!(
            hit.damage_type,
            DamageType::Explosion | DamageType::Shockwave
        ) {
            return true;
        }
        let nearest = |hinged: bool| {
            self.hulls
                .iter()
                .filter(|h| h.hinged == hinged)
                .map(|h| h.distance(hit.point))
                .fold(f32::MAX, f32::min)
        };
        nearest(true) <= nearest(false)
    }
}

/// The text of a file reference or text member.
fn text(record: &Record, owner: &str, name: &str) -> Option<String> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
        _ => None,
    }
}

fn float(record: &Record, owner: &str, name: &str) -> Option<f32> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Float(v)) => Some(*v as f32),
        _ => None,
    }
}

/// The "appear pose animation" of a prop's record.
fn pose_of(record: &Record) -> String {
    text(record, "SPropEntity", "24")
        .or_else(|| text(record, "SPropProperties", "24"))
        .unwrap_or_default()
}

/// The "looping life animation" of a prop's record.
fn life_of(record: &Record) -> String {
    text(record, "SPropEntity", "23")
        .or_else(|| text(record, "SPropProperties", "23"))
        .unwrap_or_default()
}

/// The object id of the model a prop's record names, when that model is stored in the world file.
fn in_world(record: &Record) -> Option<u32> {
    [("SPropEntity", "200"), ("SPropProperties", "2")]
        .iter()
        .find_map(
            |(owner, name)| match record.find(&MemberKey::named(owner, name)) {
                Some(RecordValue::Ref(Some(id))) => Some(*id),
                _ => None,
            },
        )
}

/// A yes-or-no setting a prop's record holds under either of two members.
fn flag_of(record: &Record, members: [(&str, &str); 2]) -> bool {
    members.iter().any(|(owner, name)| {
        matches!(
            record.find(&MemberKey::named(owner, name)),
            Some(RecordValue::Int(v)) if *v != 0
        )
    })
}

/// What the hulls of a model are kept under: the model, the mechanism's name and, where a pose
/// animation changes them, that pose after it.
fn mechanism_key(model: &str, mechanism: &str, pose: &str) -> (String, String) {
    let mechanism = match pose {
        "" => mechanism.to_string(),
        pose => format!("{mechanism}\n{pose}"),
    };
    (model.to_string(), mechanism)
}

/// What [`mechanism_key`] has for a model stored in the world, which has no path: no file is
/// named so.
fn in_world_name(object: u32) -> String {
    format!("\nworld#{object}")
}

/// The object a model's name of [`in_world_name`] stands for.
fn in_world_of(name: &str) -> Option<u32> {
    name.strip_prefix("\nworld#")?.parse().ok()
}

/// The files of the props a level has, read by the threads of its load (T02-048); empty when it has only the one.
#[derive(Default)]
struct PropsAhead {
    /// By path.
    models: BTreeMap<String, Option<props::ModelDestruction>>,
    hulls: BTreeMap<(String, String), Result<PropMechanism, NoHull>>,
}

impl PropsAhead {
    /// Read `wanted` (model, mechanism, pose) and what each turns into.
    fn read(vfs: &dyn Vfs, wanted: BTreeSet<(String, String, String)>) -> Self {
        let mut ahead = Self::default();
        if !has_helpers() {
            return ahead;
        }
        let mut now = wanted;
        while !now.is_empty() {
            let mut later = BTreeSet::new();
            let list: Vec<_> = now.into_iter().collect();
            let read = |(path, mechanism, pose): &(String, String, String)| {
                let hulls = posed_mechanism(vfs, path, mechanism, pose);
                (props::read_path(vfs, path), hulls)
            };
            in_order(
                &list,
                KEPT,
                read,
                |(path, mechanism, pose), (data, hulls)| {
                    if let Some(d) = &data
                        && let Substitute::Model(next) = &d.substitute
                        && !ahead
                            .hulls
                            .contains_key(&mechanism_key(next, mechanism, pose))
                    {
                        later.insert((next.clone(), mechanism.clone(), pose.clone()));
                    }
                    ahead.models.insert(path.clone(), data);
                    ahead
                        .hulls
                        .insert(mechanism_key(path, mechanism, pose), hulls);
                },
            );
            later.retain(|(path, mechanism, pose)| {
                let key = mechanism_key(path, mechanism, pose);
                !ahead.hulls.contains_key(&key)
            });
            now = later;
        }
        ahead
    }
}

/// The hulls of the model at `path` as a prop in the pose `pose` makes them
/// ([`PropMechanism::read_posed`]).
fn posed_mechanism(
    vfs: &dyn Vfs,
    path: &str,
    mechanism: &str,
    pose: &str,
) -> Result<PropMechanism, NoHull> {
    let file = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
    let bytes = file(path).ok_or(NoHull::Unreadable)?;
    let bones = ss2_format_mdl::Model::from_bytes(&bytes)
        .ok()
        .and_then(|m| crate::model_attach::bones_at(vfs, &m, pose))
        .unwrap_or_default();
    PropMechanism::read_posed(&bytes, mechanism, &file, &|name| {
        let (_, at) = bones.iter().find(|(bone, _)| bone == name)?;
        prop_hulls::Pose::of_bone(*at)
    })
}

impl PropRuntime {
    /// What the model it shows now is known by: its path, else for a model stored in the world
    /// itself a name of its object there (no file is named so).
    #[must_use]
    pub fn model_key(&self) -> Option<Cow<'_, str>> {
        match (&self.model_path, self.in_world) {
            (Some(path), _) => Some(Cow::Borrowed(path)),
            (None, object) => object.map(|o| Cow::Owned(in_world_name(o))),
        }
    }

    /// What the hulls of the model it shows now are kept under ([`mechanism_key`]); `None` for a
    /// prop with no model.
    pub(super) fn mechanism_key(&self) -> Option<(String, String)> {
        match (&self.model_path, self.in_world) {
            (Some(path), _) => Some(mechanism_key(path, &self.mechanism, &self.pose)),
            (None, Some(object)) => {
                Some(mechanism_key(&in_world_name(object), &self.mechanism, ""))
            }
            (None, None) => None,
        }
    }
}

/// How far under a prop's hulls something may be for it to lie on that, metres.
const AT_REST: f32 = 0.1;

/// Whether anything but `prop` itself is just under its hulls: under their middle or one of the
/// four corners of the box round them.
fn lies_on_something<S: SpatialQuery + ?Sized>(prop: &PropRuntime, physics: &S) -> bool {
    let Some(bounds) = prop_hulls::bounds_of(&prop.hulls) else {
        return false;
    };
    let filter = QueryFilter {
        exclude: Some(prop.collider_id),
        ..QueryFilter::default()
    };
    let (centre, half) = (bounds.center(), bounds.half_extents() * 0.8);
    // From above the foot, so that a surface the hulls already reach into is met.
    let lift = half.y.min(0.3);
    [
        (0.0, 0.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ]
    .into_iter()
    .any(|(x, z)| {
        let from = Vec3::new(
            centre.x + x * half.x,
            bounds.min.y + lift,
            centre.z + z * half.z,
        );
        Ray::new(from, Vec3::NEG_Y)
            .is_some_and(|ray| physics.raycast(&ray, lift + AT_REST, &filter).is_some())
    })
}

/// Whether the record's shadow setting (`EntityShadowType`) is the dynamic one, 1: what the original gives a prop
/// the renderable flag that makes its model cast a dynamic shadow for (0 and 2 leave it without).
fn casts_dynamic_shadow(record: &Record) -> bool {
    [("SPropEntity", "204"), ("SPropProperties", "13")]
        .iter()
        .find_map(
            |(owner, name)| match record.find(&MemberKey::named(owner, name)) {
                Some(RecordValue::Int(v)) => Some(*v == 1),
                _ => None,
            },
        )
        .unwrap_or(false)
}

impl GameplayWorld {
    /// Register every live placed prop of `records` (a spawner's template props are dormant:
    /// [`Self::dormant_prop_templates`]) and the level's ties between them.
    pub(super) fn register_props(&mut self, records: &[Record], report: &SpawnReport) {
        self.collect_prop_joints(records, report);
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if !record.members.iter().any(|m| m.owner == "SPropEntity")
                || super::is_dormant_template(record, "SPropEntity")
            {
                continue;
            }
            if let Some(prop) = self.build_prop_runtime(id, record) {
                self.props.insert(id, prop);
                self.props_revision += 1;
                self.enable_prop_usage(id, record);
            }
        }
    }

    /// Switch usage on for a prop whose record carries the use bit: it is used, and not taken
    /// while usage is on (T09-807, `puppet-carry-rides.md` 1.9).
    pub(super) fn enable_prop_usage(&mut self, id: EntityId, record: &Record) {
        if manipulation_flags(record) & OMF_USE != 0 {
            self.flow.usage.insert(id);
        }
    }

    /// The runtime of the prop entity `id` made from `record` (a placed prop or a spawner's copy).
    pub(super) fn build_prop_runtime(&self, id: EntityId, record: &Record) -> Option<PropRuntime> {
        let transform = self.model.world_transform(id).ok()?;
        let [x, y, z, w] = transform.rotation;
        let rotation = Quat::from_xyzw(x, y, z, w);
        let position = Vec3::from_array(transform.translation);
        let manipulation = manipulation_flags(record);
        let stretch = float(record, "SPropEntity", "en_fStretch")
            .or_else(|| float(record, "SPropProperties", "60"))
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0);
        let serial = match record.find(&MemberKey::named("CEntity", "1")) {
            Some(RecordValue::Int(v)) => u32::try_from(*v).unwrap_or(0),
            _ => 0,
        };
        let model_path =
            text(record, "SPropEntity", "200").or_else(|| text(record, "SPropProperties", "2"));
        let mechanism = text(record, "SPropEntity", "7")
            .or_else(|| text(record, "SPropProperties", "10"))
            .unwrap_or_else(|| DEFAULT_MECHANISM.to_string());
        let model_transform =
            Mat4::from_scale_rotation_translation(Vec3::splat(stretch), rotation, position);
        let mut prop = PropRuntime {
            entity: id,
            target_id: TargetId(id.to_u64() + 1),
            collider_id: ColliderId(id.to_u64()),
            serial,
            position,
            rotation,
            stretch,
            model_path,
            model_transform,
            rest_transform: model_transform,
            mechanism,
            pose: pose_of(record),
            life: life_of(record),
            in_world: in_world(record),
            active_at_start: flag_of(record, [("SPropEntity", "53"), ("SPropProperties", "52")]),
            accumulator: Accumulator::FRESH,
            destroyed: false,
            substituted: 0,
            pending_break: None,
            hulls: Vec::new(),
            rest_hulls: Vec::new(),
            hanging: None,
            brace: None,
            pendulum: None,
            hung: None,
            struck: false,
            custom: None,
            mass: 0.0,
            take: manipulation & OMF_TAKE != 0,
            by_grip: manipulation & OMF_DISABLE_CENTERING != 0,
            says_take: manipulation & (OMF_USE | OMF_TAKE | OMF_SHOW_MESSAGE)
                == OMF_TAKE | OMF_SHOW_MESSAGE,
            slider: None,
            loose: None,
            riding: None,
            water_idle: crate::fluids::SPLASH_GAP * 4.0,
            touch_wait: 0.0,
            carried: false,
            held_elsewhere: false,
            shown: None,
            grip: None,
            grab: Vec3::ZERO,
            hand_velocity: Vec3::ZERO,
            // `en_bSpawnEffects`, "Collision effects": off only where the record says so.
            effects_off: matches!(
                record.find(&MemberKey::named("SPropEntity", "11")),
                Some(RecordValue::Int(0))
            ),
            spin: Vec3::ZERO,
            tumbling: false,
            casts_shadow: casts_dynamic_shadow(record),
            physics_off: false,
            push: Vec3::ZERO,
            twist: Vec3::ZERO,
            report: false,
            damaged: false,
        };
        self.fit_prop(&mut prop);
        Some(prop)
    }

    /// The hulls and the health of the model the prop shows now, once its model has been read.
    pub(super) fn fit_prop(&self, prop: &mut PropRuntime) {
        let data = prop
            .model_key()
            .and_then(|k| self.prop_models.get(k.as_ref()))
            .and_then(Option::as_ref);
        prop.custom = data.and_then(|d| d.custom.clone());
        let (mass, slider) = match self.mechanism_of(prop) {
            Some(Ok(m)) => (m.mass * prop.stretch, m.slider),
            _ => (0.0, None),
        };
        prop.mass = mass;
        if prop.slider.is_none() {
            // T09-867: how far it goes is not stretched with the prop: the joints stored in the
            // worlds have the template's limits whatever the size (the half-size piano keys of
            // `2_5` go down as far as whole ones, or they never reach their detectors).
            prop.slider = slider.map(|s| Slider::new(prop.rotation * s.axis, s.min, s.max));
        }
        // T09-917: what hangs and swings (a weight, a swing) has its rest hulls made where the level hung it
        // and turned with the swing it has now: made where it has swung to, a break while it swings would
        // turn them a second time and leave the remnant solid away from where it is drawn.
        let (position, rotation) = prop
            .hanging_rest()
            .unwrap_or((prop.position, prop.rotation));
        prop.rest_hulls = match self.mechanism_of(prop) {
            Some(Ok(m)) => m
                .hulls
                .iter()
                .map(|h| h.place(position, rotation, prop.stretch))
                .collect(),
            _ => Vec::new(),
        };
        prop.hulls = match (&prop.pendulum, &prop.hung) {
            (Some((pendulum, _, _)), _) => {
                prop.rest_hulls.iter().map(|r| pendulum.carry(r)).collect()
            }
            (None, Some((swing, _, _))) => prop.rest_hulls.iter().map(|r| swing.carry(r)).collect(),
            _ => prop.rest_hulls.clone(),
        };
    }

    /// The model `prop` turns into when its present one breaks.
    fn substitute_of(&self, prop: &PropRuntime) -> Substitute {
        prop.model_key()
            .and_then(|k| self.prop_models.get(k.as_ref()))
            .and_then(Option::as_ref)
            .map_or(Substitute::None, |d| d.substitute.clone())
    }

    /// The host's prop has turned into a substitute model `times` times (T08-079, a co-op replica):
    /// this one does the same, without the effects of a break (the host's events carry those).
    /// Returns whether it changed; the caller then puts its collision where the host's model is.
    pub(super) fn catch_up_substitute(&self, prop: &mut PropRuntime, times: u8) -> bool {
        let mut changed = false;
        while prop.substituted < times {
            let Substitute::Model(path) = self.substitute_of(prop) else {
                break;
            };
            prop.model_path = Some(path);
            prop.substituted += 1;
            prop.accumulator = Accumulator::FRESH;
            changed = true;
        }
        if changed {
            // The hulls are placed where the level put the prop, for `follow` to move from.
            let at = prop.position;
            prop.position = prop.rest_transform.w_axis.truncate();
            self.fit_prop(prop);
            prop.position = at;
        }
        changed
    }

    /// Read the hulls of the models the props of `records` have stored in the world file itself
    /// (T09-154), for [`Self::resolve_props`] to give them.
    pub(super) fn collect_in_world_mechanisms(
        &mut self,
        records: &[Record],
        parsed: &ss2_sim::wld_records::ParsedWld<'_>,
    ) {
        for record in records {
            let Some(object) = in_world(record) else {
                continue;
            };
            if !record.members.iter().any(|m| m.owner == "SPropEntity") {
                continue;
            }
            let mechanism = text(record, "SPropEntity", "7")
                .or_else(|| text(record, "SPropProperties", "10"))
                .unwrap_or_else(|| DEFAULT_MECHANISM.to_string());
            let hulls = PropMechanism::read_in_world(
                &parsed.container,
                &parsed.decoded,
                object,
                &mechanism,
            );
            // Object ids are the world's own, so a later level's replace these.
            self.prop_models.insert(
                in_world_name(object),
                props::read_object(&parsed.container, &parsed.decoded, object),
            );
            self.prop_mechanisms
                .insert(mechanism_key(&in_world_name(object), &mechanism, ""), hulls);
        }
    }

    /// The bodies of the props whose record has them active at level start (T09-154), looked at
    /// once, when their surroundings are in `physics`: one that nothing holds up is woken and
    /// falls. One that lies on something stays asleep: the original's body is awake and at rest
    /// at once, where this one's single ball would shift it.
    pub(super) fn wake_active_props<S: SpatialQuery + ?Sized>(&mut self, physics: &S) {
        let ids: Vec<EntityId> = self
            .props
            .values()
            .filter(|p| p.active_at_start)
            .map(|p| p.entity)
            .collect();
        for id in ids {
            let Some(prop) = self.props.get_mut(&id) else {
                continue;
            };
            prop.active_at_start = false;
            if prop.loose.is_none() && !lies_on_something(prop, physics) {
                self.wake_prop(id);
            }
        }
    }

    /// The object ids of the models stored in the world that its props started with (T09-154), for
    /// the presentation to load ([`PropRuntime::model_key`] names them). A prop broken into a file
    /// model by now is listed too: a restart or an earlier save shows it whole with no new load.
    /// So are the models of a spawner's templates (T09-860): their copies come later.
    #[must_use]
    pub fn in_world_prop_models(&self) -> BTreeMap<u32, String> {
        self.props
            .values()
            .filter_map(|p| p.in_world)
            .chain(self.prop_models.keys().filter_map(|key| in_world_of(key)))
            .map(|object| (object, in_world_name(object)))
            .collect()
    }

    fn mechanism_of(&self, prop: &PropRuntime) -> Option<Result<&PropMechanism, NoHull>> {
        self.prop_mechanisms
            .get(&prop.mechanism_key()?)
            .map(|m| m.as_ref().map_err(|&e| e))
    }

    /// What the mechanism of the model prop `id` shows gave: its template, or why there is none.
    /// `None` before [`Self::resolve_enemy_attacks`] has read the models and for a prop whose record
    /// names no model.
    #[must_use]
    pub fn prop_mechanism(&self, id: EntityId) -> Option<Result<&PropMechanism, NoHull>> {
        self.mechanism_of(self.props.get(&id)?)
    }

    /// The level's ties that name something by record: the test joints (which are what ties the
    /// sticks to the hanging platforms) and the motor entities.
    fn collect_prop_joints(&mut self, records: &[Record], report: &SpawnReport) {
        let ids: std::collections::BTreeMap<u32, EntityId> = records
            .iter()
            .zip(&report.entities)
            .filter_map(|(r, &(_, id))| Some((r.id, id?)))
            .collect();
        let end = |record: &Record, owner: &str, name: &str| match record
            .find(&MemberKey::named(owner, name))
        {
            Some(RecordValue::Ref(Some(to))) => ids.get(to).copied(),
            _ => None,
        };
        for (record, &(_, entity)) in records.iter().zip(&report.entities) {
            let has = |owner: &str| record.members.iter().any(|m| m.owner == owner);
            // The motor joins its first body to its second; a null end is the world. A plate
            // is the first body (`1_1`); the gong of `3_5` is the second, held by the world.
            let (first, second) = (
                end(record, "CGenericMotorEntity", "3"),
                end(record, "CGenericMotorEntity", "5"),
            );
            if has("CGenericMotorEntity")
                && let Some(motor) = entity
                && let Some(source) = first.or(second)
            {
                self.add_motor(motor, source, first.is_none());
            }
            let joint = if has("CTestJointEntity") {
                PropJoint {
                    a: end(record, "CTestJointEntity", "3"),
                    b: end(record, "CTestJointEntity", "5"),
                    anchor: joint_place(record),
                    motor: false,
                    entity,
                    break_force: float(record, "CTestJointProperties", "6").unwrap_or(-1.0),
                    host: self
                        .joint_hosts
                        .get(&record.id)
                        .and_then(|h| ids.get(h))
                        .copied(),
                    pullable: false,
                    hinge: self.joint_hinges.get(&record.id).copied(),
                }
            } else if has("CGenericMotorEntity") {
                PropJoint {
                    a: end(record, "CGenericMotorEntity", "3")
                        .or_else(|| end(record, "CGenericMotorEntity", "5")),
                    b: None,
                    anchor: Vec3::ZERO,
                    motor: true,
                    entity,
                    break_force: -1.0,
                    host: None,
                    pullable: false,
                    hinge: None,
                }
            } else {
                continue;
            };
            // A joint entity is one a script ties later (`Link`) or lets go (`Unlink`), whether or
            // not the record names ends: the editor's ends of `5_6_skyislands` are templates the
            // script replaces by what it spawns (T09-548).
            if !joint.motor
                && let Some(joint_entity) = joint.entity
            {
                self.external_joints.insert(
                    joint_entity,
                    ExternalJoint {
                        anchor: joint.anchor,
                        break_force: joint.break_force,
                    },
                );
            }
            if joint.a.is_some() || joint.b.is_some() {
                self.prop_joints.push(joint);
            }
        }
    }

    /// Set up the swing of every prop whose mechanism is the hanging shape and that the level
    /// neither ties to the world nor drives, and the sticks tied to them ([`crate::hanging`]).
    fn hang_props(&mut self) {
        let ids: Vec<EntityId> = self.props.keys().copied().collect();
        for id in ids {
            self.hang_prop(id);
        }
    }

    /// The joints that held `ids` to the world are gone: a slab nothing else ties there hangs from
    /// its hinge now, and falls.
    pub(super) fn drop_unheld_slabs(&mut self, ids: &[EntityId]) {
        for &id in ids {
            if self.props.get(&id).is_none_or(|p| p.hanging.is_some()) {
                continue;
            }
            self.hang_prop(id);
            if let Some(h) = self.props.get_mut(&id).and_then(|p| p.hanging.as_mut()) {
                h.swing.release();
                self.props_revision += 1;
            }
        }
    }

    /// [`Self::hang_props`] of one prop.
    fn hang_prop(&mut self, id: EntityId) {
        let Some(prop) = self.props.get(&id) else {
            return;
        };
        let Some(Ok(mechanism)) = self.mechanism_of(prop) else {
            return;
        };
        let Some(hinge) = &mechanism.hinge else {
            return;
        };
        // A motor does not hold it: a script's torque does, while it lasts (T09-529).
        let held = self.prop_joints.iter().any(|j| {
            (j.a == Some(id) || j.b == Some(id)) && !j.motor && (j.a.is_none() || j.b.is_none())
        });
        // The slab: the largest hull on the hinge.
        let size = |h: &PlacedHull| {
            let half = h.bounds().half_extents();
            half.x * half.y * half.z
        };
        let slab = prop
            .rest_hulls
            .iter()
            .filter(|h| h.hinged)
            .max_by(|a, b| size(a).total_cmp(&size(b)));
        let Some(slab) = slab.filter(|_| !held) else {
            return;
        };
        let Some(swing) = Swing::new(
            prop.position + prop.rotation * (hinge.pivot * prop.stretch),
            prop.rotation * hinge.axis,
            hinge.max,
            slab,
        ) else {
            return;
        };
        let hanging = Hanging {
            bone: hinge.part.clone(),
            swing,
        };
        let sticks: Vec<(EntityId, Brace)> = self
            .prop_joints
            .iter()
            .filter_map(|j| {
                let other = match (j.a, j.b) {
                    (Some(a), Some(b)) if a == id => b,
                    (Some(a), Some(b)) if b == id => a,
                    _ => return None,
                };
                let stick = self.props.get(&other)?;
                let middle = prop_hulls::bounds_of(&stick.rest_hulls)?.center();
                Some((other, Brace::new(j.anchor, middle)?))
            })
            .collect();
        if let Some(prop) = self.props.get_mut(&id) {
            prop.hanging = Some(hanging);
        }
        for (stick, brace) in sticks {
            if let Some(prop) = self.props.get_mut(&stick) {
                prop.brace = Some((id, brace));
            }
        }
    }

    /// T09-267: hang every prop that one joint of the level ties to the world or to a model that
    /// is not a prop, below the joint, and that no hinge, slider, brace or motor holds otherwise
    /// ([`Pendulum`]: the weights on the cranes of `6_5_bossarena`). T09-915: when that joint is a hinge
    /// of the level the prop swings about it instead ([`Swing::hung`]: the swing of `1_6_inside_temple`).
    fn hang_weights(&mut self) {
        let hung: Vec<(EntityId, Result<Swing, Pendulum>)> = self
            .props
            .iter()
            .filter(|(_, p)| {
                p.hanging.is_none()
                    && p.brace.is_none()
                    && p.slider.is_none()
                    && p.mass > 0.0
                    && !p.rest_hulls.is_empty()
                    && p.rest_hulls.iter().all(|h| h.body)
            })
            .filter_map(|(&id, prop)| {
                let mut joints = self.prop_joints.iter().filter(|j| j.ties(id));
                let joint = joints.next()?;
                let other = if joint.a == Some(id) {
                    joint.b
                } else {
                    joint.a
                };
                let fixed = other.is_none_or(|o| !self.props.contains_key(&o));
                if joints.next().is_some() || joint.motor || !fixed {
                    return None;
                }
                if let Some(hinge) = joint.hinge
                    && let Some(swing) = Swing::hung(
                        joint.anchor,
                        hinge.axis,
                        hinge.low,
                        hinge.high,
                        &prop.rest_hulls,
                        prop.mass,
                    )
                {
                    return Some((id, Ok(swing)));
                }
                let centre = prop_hulls::bounds_of(&prop.rest_hulls)?.center();
                Some((id, Err(Pendulum::new(joint.anchor, centre)?)))
            })
            .collect();
        for (id, body) in hung {
            if let Some(prop) = self.props.get_mut(&id) {
                match body {
                    Ok(swing) => prop.hung = Some((swing, prop.position, prop.rotation)),
                    Err(pendulum) => {
                        prop.pendulum = Some((pendulum, prop.position, prop.rotation));
                    }
                }
            }
        }
    }

    /// T09-915: the hung bodies swing on by `dt` seconds under the level's gravity, the weight of
    /// who stands on them and whatever landed on them ([`Swing::hung`]). In a co-op session
    /// ([`Self::set_hung_still`]) they lie still, as in 0.1.4: a guest's walker is not carried by
    /// them. A prop whose joint is gone hangs no more.
    fn swing_hung(&mut self, dt: f32) {
        if !self.props.values().any(|p| p.hung.is_some()) {
            return;
        }
        let gravity = self.gravity;
        let still = self.hung_still;
        let joints = &self.prop_joints;
        let mut moved = false;
        for (&id, prop) in &mut self.props {
            let Some((mut swing, rest_position, rest_rotation)) = prop.hung else {
                continue;
            };
            if prop.destroyed || prop.carried || prop.loose.is_some() {
                continue;
            }
            if !joints.iter().any(|j| j.ties(id)) {
                prop.hung = None;
                continue;
            }
            let changed = if still {
                swing.rest()
            } else {
                let turned = swing.tick(dt, gravity);
                let settled = swing.settle();
                turned || settled
            };
            // What stands on it is told again by the session in every step.
            swing.set_load(None);
            prop.hung = Some((swing, rest_position, rest_rotation));
            if !changed {
                continue;
            }
            let turn = swing.turn();
            prop.hulls = prop.rest_hulls.iter().map(|r| swing.carry(r)).collect();
            prop.model_transform = swing.motion() * prop.rest_transform;
            prop.position = swing.pivot + turn * (rest_position - swing.pivot);
            prop.rotation = (turn * rest_rotation).normalize();
            moved = true;
        }
        if moved {
            self.props_revision += 1;
        }
    }

    /// Whether `collider` is the whole body of a prop that hangs from a hinge ([`Swing::hung`]).
    #[must_use]
    pub fn is_hung(&self, collider: ColliderId) -> bool {
        self.props
            .get(&EntityId::from_u64(collider.0))
            .is_some_and(|p| p.hung.is_some())
    }

    /// T09-915: a co-op session keeps the hung bodies still (`swing_hung`).
    pub fn set_hung_still(&mut self, still: bool) {
        self.hung_still = still;
    }

    /// T09-915: a player of `mass` kilograms stands with his feet at `feet` on the collider `ground`
    /// (`None`: on nothing that moves), and has just come down on it at `landed` metres per second
    /// (0: he has not landed this step). If that is a hung body, his weight turns it in the next
    /// step and a landing sets it off ([`Swing::land`], [`Swing::set_load`]).
    pub fn hung_stand(&mut self, ground: Option<ColliderId>, feet: Vec3, mass: f32, landed: f32) {
        if self.hung_still {
            return;
        }
        for prop in self.props.values_mut() {
            let on = ground == Some(prop.collider_id);
            if let Some((swing, _, _)) = &mut prop.hung {
                if on {
                    swing.land(feet, mass, landed);
                    swing.set_load(Some((feet, mass)));
                } else {
                    swing.set_load(None);
                }
            }
        }
    }

    /// T09-915: a state loaded from a save made before the swing swung holds the swing as a
    /// [`Pendulum`] at rest: it becomes the hung body the fresh level has made.
    pub(super) fn adopt_hung_swings(&mut self, fresh: &GameplayWorld) {
        for (id, prop) in &mut self.props {
            if prop.hung.is_none()
                && prop.pendulum.is_some()
                && let Some(hung) = fresh.props.get(id).and_then(|p| p.hung)
            {
                prop.pendulum = None;
                prop.hung = Some(hung);
            }
        }
    }

    /// T09-267: the hung props a boss's body walks into are shoved aside, and those that swing
    /// swing on ([`Pendulum`]). A prop whose joint is gone hangs no more.
    fn swing_weights(&mut self, dt: f32) {
        if !self.props.values().any(|p| p.pendulum.is_some()) {
            return;
        }
        let bodies: Vec<(Vec3, crate::hull::Hull)> = self
            .puppets
            .values()
            .filter(|p| p.alive && p.present() && p.script.boss)
            .map(|p| (p.position, p.hull))
            .collect();
        let gravity = self.gravity;
        let joints = &self.prop_joints;
        let mut moved = false;
        for (&id, prop) in &mut self.props {
            let Some((mut pendulum, rest_position, rest_rotation)) = prop.pendulum else {
                continue;
            };
            if prop.destroyed || prop.carried || prop.loose.is_some() {
                continue;
            }
            if !joints.iter().any(|j| j.ties(id)) {
                prop.pendulum = None;
                continue;
            }
            let mut changed = pendulum.tick(dt, gravity);
            if let Some(bounds) = prop_hulls::bounds_of(&prop.hulls) {
                for (feet, hull) in &bodies {
                    let by = crate::hanging::shove_out(*feet, hull, &bounds);
                    if by != Vec3::ZERO {
                        pendulum.shove(by, dt);
                        changed = true;
                    }
                }
            }
            if !changed {
                continue;
            }
            let turn = pendulum.turn();
            prop.hulls = prop.rest_hulls.iter().map(|r| pendulum.carry(r)).collect();
            prop.model_transform = pendulum.motion() * prop.rest_transform;
            prop.position = pendulum.anchor + turn * (rest_position - pendulum.anchor);
            prop.rotation = (turn * rest_rotation).normalize();
            prop.pendulum = Some((pendulum, rest_position, rest_rotation));
            moved = true;
        }
        if moved {
            self.props_revision += 1;
        }
    }

    /// Let go of every platform whose slab or stick a hit has met, or whose stick is gone.
    fn release_hanging(&mut self) {
        let mut release = Vec::new();
        for (&id, prop) in &mut self.props {
            if prop.struck && prop.hanging.is_some() {
                release.push(id);
            }
            if (prop.struck || prop.destroyed)
                && let Some((platform, _)) = prop.brace
            {
                release.push(platform);
            }
            prop.struck = false;
        }
        for id in release {
            if let Some(h) = self.props.get_mut(&id).and_then(|p| p.hanging.as_mut()) {
                h.swing.release();
            }
        }
    }

    /// Swing the released platforms and their sticks on by `dt` seconds under the level's
    /// gravity ([`crate::hanging`]; part of [`Self::think_mechanisms`]). Returns whether anything
    /// moved.
    pub fn swing_hanging(&mut self, dt: f32) -> bool {
        self.release_hanging();
        let gravity = self.gravity;
        let mut moved = std::collections::BTreeMap::new();
        for (&id, prop) in &mut self.props {
            let Some(h) = &mut prop.hanging else {
                continue;
            };
            if prop.destroyed {
                continue;
            }
            // T09-529: a motor of the level that holds the slab takes it where the script says; one
            // that was given numbers and does not hold it has woken it, and it falls.
            let drive = self.hinge_drives.get(&id);
            let turned = match drive.and_then(|d| d.hold(h.swing.angle())) {
                Some((target, speed)) => h.swing.tick_toward(dt, target, speed),
                None => {
                    if drive.is_some_and(|d| d.touched()) {
                        h.swing.release();
                    }
                    h.swing.tick(dt, gravity)
                }
            };
            if !turned {
                continue;
            }
            prop.hulls = prop
                .rest_hulls
                .iter()
                .map(|r| if r.hinged { h.swing.carry(r) } else { *r })
                .collect();
            moved.insert(id, h.swing);
        }
        if moved.is_empty() {
            return false;
        }
        for prop in self.props.values_mut() {
            if let Some((platform, brace)) = prop.brace
                && let Some(swing) = moved.get(&platform)
            {
                prop.hulls = prop
                    .rest_hulls
                    .iter()
                    .map(|r| brace.carry(swing, r))
                    .collect();
                prop.model_transform = brace.motion(swing) * prop.rest_transform;
            }
        }
        self.props_revision += 1;
        true
    }

    /// Read what every model the props show (and every substitute they turn into) says about
    /// them from `vfs`: health, body type and substitute ([`crate::props`]), and the hulls of the
    /// mechanism the prop names ([`crate::prop_hulls`]); then hang the platforms
    /// ([`crate::hanging`]). Called by [`Self::resolve_enemy_attacks`]; props whose model does
    /// not read stay unhurtable and without a collider. Returns how many distinct models read.
    pub(super) fn resolve_props(&mut self, vfs: &dyn Vfs) -> usize {
        let mut wanted: Vec<(String, String, String)> = self
            .props
            .values()
            .filter_map(|p| Some((p.model_path.clone()?, p.mechanism.clone(), p.pose.clone())))
            // A spawner's prop template shows its model once it is made.
            .chain(self.spawner_setups.values().filter_map(|s| {
                let model = text(&s.template, "SPropEntity", "200")
                    .or_else(|| text(&s.template, "SPropProperties", "2"))?;
                let mechanism = text(&s.template, "SPropEntity", "7")
                    .or_else(|| text(&s.template, "SPropProperties", "10"))
                    .unwrap_or_else(|| DEFAULT_MECHANISM.to_string());
                Some((model, mechanism, pose_of(&s.template)))
            }))
            .collect();
        // A model stored in the world has no file to read, but what it breaks into may have one.
        let stored = self
            .props
            .values()
            .filter(|p| p.model_path.is_none())
            .filter_map(|p| Some((p.in_world?, p.mechanism.clone(), p.pose.clone())))
            .chain(self.spawner_setups.values().filter_map(|s| {
                let mechanism = text(&s.template, "SPropEntity", "7")
                    .or_else(|| text(&s.template, "SPropProperties", "10"))
                    .unwrap_or_else(|| DEFAULT_MECHANISM.to_string());
                Some((in_world(&s.template)?, mechanism, pose_of(&s.template)))
            }));
        wanted.extend(stored.filter_map(|(object, mechanism, pose)| {
            match &self
                .prop_models
                .get(&in_world_name(object))?
                .as_ref()?
                .substitute
            {
                Substitute::Model(next) => Some((next.clone(), mechanism, pose)),
                _ => None,
            }
        }));
        let mut read = 0;
        let unread = wanted.iter().filter(|(path, mechanism, pose)| {
            let key = mechanism_key(path, mechanism, pose);
            !self.prop_mechanisms.contains_key(&key)
        });
        let mut ahead = PropsAhead::read(vfs, unread.cloned().collect());
        while let Some((path, mechanism, pose)) = wanted.pop() {
            let key = mechanism_key(&path, &mechanism, &pose);
            if self.prop_mechanisms.contains_key(&key) {
                continue;
            }
            let path = &path;
            if !self.prop_models.contains_key(path) {
                let data = ahead
                    .models
                    .remove(path)
                    .unwrap_or_else(|| props::read_path(vfs, path));
                read += usize::from(data.is_some());
                self.prop_models.insert(path.clone(), data);
            }
            if let Some(Some(d)) = self.prop_models.get(path)
                && let Substitute::Model(next) = &d.substitute
            {
                wanted.push((next.clone(), mechanism.clone(), pose.clone()));
            }
            let hulls = ahead
                .hulls
                .remove(&key)
                .unwrap_or_else(|| posed_mechanism(vfs, path, &mechanism, &pose));
            self.prop_mechanisms.insert(key, hulls);
        }
        let ids: Vec<EntityId> = self.props.keys().copied().collect();
        for id in ids {
            if let Some(mut prop) = self.props.remove(&id) {
                self.fit_prop(&mut prop);
                self.props.insert(id, prop);
            }
        }
        self.hang_props();
        self.hang_weights();
        // T07-068: what the level put in water floats up or sinks.
        self.wake_props_in_water();
        self.props_revision += 1;
        read
    }

    /// The model file and life animation of every prop of the level that has both, the templates of its spawners among them.
    #[must_use]
    pub fn prop_life_animations(&self) -> BTreeSet<(String, String)> {
        let placed = self
            .props
            .values()
            .filter_map(|p| Some((p.model_path.clone()?, p.life.clone())));
        let templates = self.spawner_setups.values().filter_map(|s| {
            let model = text(&s.template, "SPropEntity", "200")
                .or_else(|| text(&s.template, "SPropProperties", "2"))?;
            Some((model, life_of(&s.template)))
        });
        placed
            .chain(templates)
            .filter(|(_, life)| !life.is_empty())
            .collect()
    }

    /// Every prop that is still there, for a renderer.
    pub fn alive_props(&self) -> impl Iterator<Item = &PropRuntime> + '_ {
        self.props.values().filter(|p| p.present())
    }

    /// How many props are still there.
    #[must_use]
    pub fn prop_count(&self) -> usize {
        self.alive_props().count()
    }

    /// How many props the level placed (broken ones included).
    #[must_use]
    pub fn props_placed(&self) -> usize {
        self.props.len()
    }

    /// A counter that changes whenever a prop is added, changes its model or goes: a renderer that
    /// caches the props' draw rebuilds when it changes.
    #[must_use]
    pub const fn props_revision(&self) -> u64 {
        self.props_revision
    }

    /// The prop whose serial in the level file is `serial`.
    #[must_use]
    pub fn prop_by_serial(&self, serial: u32) -> Option<EntityId> {
        self.props
            .values()
            .find(|p| p.serial == serial)
            .map(|p| p.entity)
    }

    /// What scripts have tied or switched off so far: `(hinge platforms a motor was given numbers
    /// for, joints that tie something at their ends, props carried by a mover, props whose physics
    /// is off)`.
    #[must_use]
    pub fn script_ties(&self) -> (usize, usize, usize, usize) {
        (
            self.hinge_drives.len(),
            self.prop_joints
                .iter()
                .filter(|j| j.entity.is_some())
                .count(),
            self.tethers.len(),
            self.props.values().filter(|p| p.physics_off).count(),
        )
    }

    /// The prop `id`, if it is one.
    #[must_use]
    pub fn prop(&self, id: EntityId) -> Option<&PropRuntime> {
        self.props.get(&id)
    }

    /// How many placed props have a model whose destruction data reads and gives them health, and
    /// how many have a death spawner (the census test): `(placed, with health, with a death
    /// spawner)`.
    #[must_use]
    pub fn prop_census(&self) -> (usize, usize, usize) {
        let with_health = self
            .props
            .values()
            .filter(|p| {
                p.model_key()
                    .and_then(|k| self.prop_models.get(k.as_ref()))
                    .and_then(Option::as_ref)
                    .is_some_and(|d| d.custom.is_some())
            })
            .count();
        let with_spawner = self
            .props
            .keys()
            .filter(|id| self.death_spawners.contains_key(id))
            .count();
        (self.props.len(), with_health, with_spawner)
    }

    /// Age every prop's damage sum and swing the released platforms on.
    pub(super) fn tick_props(&mut self, dt: f32) {
        for prop in self.props.values_mut() {
            prop.accumulator.tick(dt);
        }
        self.swing_hanging(dt);
        self.swing_weights(dt);
        self.swing_hung(dt);
        self.step_plates(dt);
    }

    /// Break the prop `id` as if a hit had (a script, or a recording that shows it broken):
    /// `every_phase` takes it through all its phases at once. The break itself is made by the next
    /// [`Self::sync_deaths`].
    pub fn break_prop(&mut self, id: EntityId, every_phase: bool) -> bool {
        match self.props.get_mut(&id) {
            Some(p) if p.present() => {
                p.pending_break = Some(p.pending_break.unwrap_or(false) || every_phase);
                true
            }
            _ => false,
        }
    }

    /// `macDestroyOnePhase(everyPhase)` of a script on props and static models: `None` unless
    /// every target is a prop or a static model that breaks ([`Self::register_static_breakables`]),
    /// e.g. the door in the monkey's mouth that closes `1_1_jungle`'s exit.
    pub(super) fn prop_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        // T09-549: the physics of a prop on and off, asleep and awake.
        if matches!(
            name,
            "EnablePhysics" | "DisablePhysics" | "GoToSleep" | "WakeUp"
        ) {
            if targets.is_empty() || !targets.iter().all(|t| self.props.contains_key(t)) {
                return None;
            }
            for &t in targets {
                self.prop_physics(t, name);
            }
            return Some(ActionOutcome::Done);
        }
        // T09-027a: scripts spell it with the `mac` prefix.
        if !matches!(name, "macDestroyOnePhase" | "DestroyOnePhase") {
            return None;
        }
        let breaks = |this: &Self, t: EntityId| {
            this.props.contains_key(&t) || this.static_breakable(t).is_some()
        };
        // T09-552: a list (`macGetAllEntitiesOfClass`'s answer, the boss arenas break every
        // static model that breaks) has members that have no phase to lose: they stay as they
        // are. A single target that does not break is left to the other handlers.
        let targets: Vec<EntityId> = if targets.len() > 1 {
            targets
                .iter()
                .copied()
                .filter(|&t| breaks(self, t))
                .collect()
        } else if targets.iter().all(|&t| breaks(self, t)) {
            targets.to_vec()
        } else {
            return None;
        };
        let every_phase = args.first().is_some_and(MacroValue::truthy);
        for t in targets {
            if !self.break_prop(t, every_phase) {
                // T09-163: the static models.
                self.break_static(t, every_phase);
            }
        }
        self.process_prop_breaks();
        self.process_static_breaks();
        Some(ActionOutcome::Done)
    }

    /// `EnablePhysics`, `DisablePhysics`, `GoToSleep` and `WakeUp` of one prop (T09-549,
    /// `docs/re/worldcontent-models-props.md`: physics on and off by creating or deleting the
    /// mechanism, wake and sleep activate and deactivate it). Off, the prop is a fixed body;
    /// asleep it stays where it is until a hit, a push or `WakeUp` moves it; awake it falls if
    /// nothing holds it.
    fn prop_physics(&mut self, id: EntityId, name: &str) {
        match name {
            "DisablePhysics" => {
                if let Some(p) = self.props.get_mut(&id) {
                    p.physics_off = true;
                    p.loose = None;
                }
            }
            "EnablePhysics" => {
                if let Some(p) = self.props.get_mut(&id) {
                    p.physics_off = false;
                }
            }
            "GoToSleep" => {
                if let Some(p) = self.props.get_mut(&id) {
                    p.loose = None;
                }
            }
            _ => {
                self.wake_prop(id);
            }
        }
    }

    /// The hulls of the props still there, as moving colliders; a prop's hulls share its id.
    pub(super) fn prop_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        let there = self
            .props
            .values()
            .filter(|p| p.present() && !p.carried && !p.held_elsewhere);
        there.flat_map(|p| {
            p.hulls.iter().map(move |h| DynamicCollider {
                id: p.collider_id,
                layers: FIXED_LAYERS,
                shape: h.shape(),
                position: h.position,
                material: PhysMaterialId::default(),
            })
        })
    }

    /// Forget every break asked for and not made yet (T08-155, a co-op replica).
    pub(super) fn drop_asked_prop_breaks(&mut self) {
        for prop in self.props.values_mut() {
            prop.pending_break = None;
        }
    }

    /// Make every break a hit (or [`Self::break_prop`]) asked for: the death spawner fires where
    /// the prop stood, the prop turns into the substitute model, and, with none or after the
    /// last, leaves the world. Returns how many props left it entirely or changed model.
    pub(super) fn process_prop_breaks(&mut self) -> usize {
        let pending: Vec<(EntityId, bool)> = self
            .props
            .iter()
            .filter_map(|(&id, p)| p.pending_break.map(|all| (id, all)))
            .collect();
        let mut made = 0;
        let mut gone = Vec::new();
        // T07-068: what lay on a prop that breaks falls.
        let mut under = Vec::new();
        for (id, every_phase) in pending {
            let Some(mut prop) = self.props.remove(&id) else {
                continue;
            };
            prop.pending_break = None;
            under.extend(prop_hulls::bounds_of(&prop.hulls));
            let at = Placement {
                rotation: prop.rotation,
                position: prop.position,
            };
            // The blast is dealt once, by the phase that was hit, not by those a break of every
            // phase goes through after it (`ExecuteDestruction`).
            let mut blasts = true;
            loop {
                if prop.destroyed {
                    break;
                }
                self.fire_death_spawner(id, at);
                self.flow_parent_destroyed(id);
                made += 1;
                // T06-030: the sounds of the phase that breaks.
                if let Some(model) = &prop.model_path {
                    self.sounds.push(crate::world_sounds::WorldSound::Broke {
                        model: model.clone(),
                        position: prop.position,
                    });
                    // T09-160: its particles, debris and damage around.
                    let range = self
                        .prop_models
                        .get(model)
                        .and_then(Option::as_ref)
                        .and_then(|d| d.custom.as_ref())
                        .and_then(|c| c.range);
                    let mut broke = crate::debris::ModelBreak::new(
                        model.clone(),
                        prop.position,
                        prop.rotation,
                        prop.stretch,
                    );
                    // T09-829: what flies from a moving prop moves on with it.
                    broke.velocity = prop.loose.as_ref().map_or(Vec3::ZERO, FreeBody::velocity);
                    if prop.carried {
                        broke.velocity = prop.hand_velocity;
                    }
                    self.note_model_break(id, prop.collider_id, broke, range.filter(|_| blasts));
                    blasts = false;
                }
                match self.substitute_of(&prop) {
                    // Models that name each other as their substitute (a mod; the retail ones that name themselves
                    // are cut when read) are a chain with no end: after the longest chain, the prop is gone.
                    Substitute::Model(_) if usize::from(prop.substituted) >= props::CHAIN_LIMIT => {
                        prop.destroyed = true;
                        gone.push(id);
                        break;
                    }
                    Substitute::Model(path) => {
                        prop.model_path = Some(path);
                        prop.substituted = prop.substituted.saturating_add(1);
                        prop.accumulator = Accumulator::FRESH;
                        self.fit_prop(&mut prop);
                        if !every_phase {
                            break;
                        }
                    }
                    Substitute::None | Substitute::Embedded => {
                        prop.destroyed = true;
                        gone.push(id);
                        break;
                    }
                }
            }
            self.props.insert(id, prop);
        }
        if made > 0 {
            self.props_revision += 1;
            self.wake_props_on(&under);
        }
        self.release_hanging();
        // T09-027b: told once every prop of this round is back in the list.
        for id in gone {
            self.raise_spawner_event("Destroyed", id);
        }
        made
    }
}

impl PropRuntime {
    /// Something gives the body `impulse` at `point`: its share for the next step.
    pub(super) fn strike(&mut self, point: Vec3, impulse: Vec3) {
        self.push += impulse;
        if let Some(bounds) = prop_hulls::bounds_of(&self.hulls) {
            self.twist += crate::prop_push::twist(&bounds, point, impulse);
        }
    }

    /// Where the level hung it and how it is turned, for a prop that hangs from a joint and swings
    /// ([`Pendulum`], [`Swing::hung`]).
    fn hanging_rest(&self) -> Option<(Vec3, Quat)> {
        self.pendulum
            .map(|(_, position, rotation)| (position, rotation))
            .or(self
                .hung
                .map(|(_, position, rotation)| (position, rotation)))
    }

    /// Whether it rolls: it is a ball, or a round thing that lies (T09-814).
    pub(super) fn is_round(&self) -> bool {
        matches!(self.hulls.as_slice(), [hull] if matches!(hull.kind, prop_hulls::HullKind::Sphere { .. }))
            || crate::prop_body::rolling_axis(&self.hulls).is_some()
    }
}

impl DamageTarget for PropRuntime {
    fn target_id(&self) -> TargetId {
        self.target_id
    }

    fn collider_id(&self) -> ColliderId {
        self.collider_id
    }

    fn position(&self) -> Vec3 {
        prop_hulls::bounds_of(&self.hulls).map_or(self.position, |b| b.center())
    }

    /// A kicker touches the nearest point of the prop's hulls (T09-204); a blast keeps to the
    /// middle.
    fn kick_point_at(&self, centre: Vec3) -> Vec3 {
        prop_hulls::bounds_of(&self.hulls).map_or(self.position, |b| b.closest_point(centre))
    }

    /// A prop lets the beam through while its model has a health of 0 or more to break
    /// ([`crate::beam_gun`]).
    fn stops_beam(&self) -> bool {
        !self.custom.as_ref().is_some_and(|c| c.health >= 0)
    }

    fn piercing_resilience(&self, _dealer: TargetId) -> Option<f32> {
        let health = self.custom.as_ref()?.health;
        (health >= 0 && !self.destroyed).then_some(health as f32)
    }

    /// The damage rule of [`crate::props`]; a prop is never a kill (no score, no kill count).
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if self.destroyed {
            return false;
        }
        // T09-166: `ReportDamage` is told for any hit, whether or not the model can be hurt.
        if hit.amount > 0.0 && std::mem::take(&mut self.report) {
            self.damaged = true;
        }
        // T07-068: the hit's impulse, for its body when it is free to move.
        if !self.carried {
            self.strike(hit.point, crate::prop_push::hit_impulse(&hit));
        }
        // The stand-in's release (`crate::hanging`): the original's impulse wakes the body.
        if hit.amount > 0.0
            && (self.brace.is_some()
                || (self.hanging.as_ref().is_some_and(|h| !h.swing.released())
                    && self.meets_slab(&hit)))
        {
            self.struck = true;
        }
        // T09-146: the slab takes the hit's impulse on its hinge.
        if hit.amount > 0.0
            && self.meets_slab(&hit)
            && let Some(h) = &mut self.hanging
        {
            h.swing
                .kick(hit.point, crate::prop_push::hit_impulse(&hit), self.mass);
        }
        let Some(custom) = self.custom.clone() else {
            return false;
        };
        let applied = props::applied_damage(
            hit.amount,
            hit.damage_type,
            custom.body_type,
            hit.dealer == PLAYER_TARGET,
        );
        if self.accumulator.receive(applied, custom.health) {
            let every = props::breaks_every_phase(hit.damage_type);
            self.pending_break = Some(self.pending_break.unwrap_or(false) || every);
        }
        false
    }
}

#[cfg(test)]
#[path = "entities_props_tests.rs"]
mod tests;

#[cfg(test)]
impl GameplayWorld {
    /// T08-071 harness: a prop that is one box of half extents `half` and `mass` kilograms, its
    /// middle at `at`.
    pub(crate) fn test_add_box_prop(
        &mut self,
        record: u32,
        at: Vec3,
        half: Vec3,
        mass: f32,
    ) -> EntityId {
        let path = format!("test/box_{record}.mdl");
        let prop = Record {
            placement: Some(ss2_sim::Transform::from_translation(at.to_array())),
            ..Record::new(record, "SPropEntity")
        }
        .member("SPropEntity", "200", RecordValue::File(path.clone()));
        let id = self
            .spawn_records(&[prop])
            .entities
            .iter()
            .find_map(|e| e.1)
            .expect("a prop record spawns");
        self.prop_mechanisms.insert(
            (path, DEFAULT_MECHANISM.to_string()),
            Ok(PropMechanism {
                hulls: vec![crate::prop_hulls::TemplateHull {
                    kind: crate::prop_hulls::HullKind::Box { half },
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    part: String::new(),
                    body: true,
                    hinged: false,
                }],
                mass,
                ..PropMechanism::default()
            }),
        );
        let mut prop = self.props.remove(&id).expect("spawned as a prop");
        self.fit_prop(&mut prop);
        self.props.insert(id, prop);
        id
    }

    /// T09-915 harness: [`Self::test_add_box_prop`] hung from a hinge joint at `anchor` about the X
    /// axis, 30 degrees to each side, as the swing of `1_6_inside_temple` hangs.
    pub(crate) fn test_hang_box_prop(
        &mut self,
        record: u32,
        at: Vec3,
        half: Vec3,
        mass: f32,
        anchor: Vec3,
    ) -> EntityId {
        let id = self.test_add_box_prop(record, at, half, mass);
        self.prop_joints.push(PropJoint {
            a: Some(id),
            b: None,
            anchor,
            motor: false,
            entity: None,
            break_force: -1.0,
            host: None,
            pullable: false,
            hinge: JointHinge::new(
                Quat::IDENTITY,
                Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
                -30.0,
                30.0,
            ),
        });
        self.hang_weights();
        id
    }

    /// T09-915 harness: a hit of `impulse` at `point` on the hung prop `id`.
    pub(crate) fn test_shove_hung(&mut self, id: EntityId, point: Vec3, impulse: Vec3) {
        let mass = self.props[&id].mass;
        if let Some((swing, _, _)) = self.props.get_mut(&id).and_then(|p| p.hung.as_mut()) {
            swing.kick(point, impulse, mass);
        }
    }

    /// T08-079 harness: a break turns the box prop `id` into a box of `half` extents, `aside` of
    /// where the first one stood.
    pub(crate) fn test_give_substitute(&mut self, id: EntityId, aside: Vec3, half: Vec3) {
        let Some(path) = self.props.get(&id).and_then(|p| p.model_path.clone()) else {
            return;
        };
        let next = format!("{path}.broken");
        self.prop_models.insert(
            path,
            Some(crate::props::ModelDestruction {
                min: Vec3::ZERO,
                max: Vec3::ZERO,
                custom: None,
                substitute: Substitute::Model(next.clone()),
                breakable: true,
            }),
        );
        self.prop_mechanisms.insert(
            (next, DEFAULT_MECHANISM.to_string()),
            Ok(PropMechanism {
                hulls: vec![crate::prop_hulls::TemplateHull {
                    kind: crate::prop_hulls::HullKind::Box { half },
                    position: aside,
                    rotation: Quat::IDENTITY,
                    part: String::new(),
                    body: true,
                    hinged: false,
                }],
                ..PropMechanism::default()
            }),
        );
    }

    /// T08-155 harness: how the model of the prop `id` breaks.
    pub(crate) fn test_custom(&self, id: EntityId) -> props::Custom {
        let path = self.props.get(&id).and_then(|p| p.model_path.clone());
        path.and_then(|p| self.prop_models.get(&p)?.as_ref()?.custom.clone())
            .expect("a prop that breaks")
    }

    /// T08-155 harness: how many models on the prop `id` is.
    pub(crate) fn test_substituted(&self, id: EntityId) -> u8 {
        self.props[&id].substituted
    }

    /// T08-155 harness: the collider of the prop or static model `id`.
    pub(crate) fn test_collider_of(&self, id: EntityId) -> Option<ColliderId> {
        self.props
            .get(&id)
            .map(|p| p.collider_id)
            .or_else(|| self.scenery.roster.get(&id).map(|s| s.collider_id()))
    }

    /// Harness: the box prop `id` deals `range` around itself when it breaks.
    pub(crate) fn test_give_range_damage(&mut self, id: EntityId, range: props::RangeDamage) {
        let path = self.props.get(&id).and_then(|p| p.model_path.clone());
        if let Some(data) = path
            .and_then(|p| self.prop_models.get_mut(&p))
            .and_then(Option::as_mut)
        {
            data.custom = Some(props::Custom {
                range: Some(range),
                health: 10,
                body_type: 0,
            });
            if let Some(p) = self.props.get_mut(&id) {
                p.custom.clone_from(&data.custom);
            }
        }
    }

    /// T08-071 harness: the prop `id` is in a player's hands.
    pub(crate) fn test_set_carried(&mut self, id: EntityId, carried: bool) {
        if let Some(p) = self.props.get_mut(&id) {
            p.carried = carried;
        }
    }
}
