//! The body record of a puppet parameter file and the puppet's **size** (roadmap T09-147;
//! `docs/re/brain-line-of-sight.md` section 3, `docs/re/puppet-record-members.md` section 4).
//!
//! A puppet is made at its **stretch** (`GetPuppetStretch`): the parameter file's `pbp_fStretch`
//! times the placed puppet's `en_fStretch` (barbarian 2.25, Kleer 0.75, `tank_monster` 12). The
//! original gives that scale to the model renderable (and so to every attachment slot and held
//! model on it) and to the mechanism (its hulls), and multiplies the eye point and the look-at
//! points of the body record by it. [`PuppetBody`] is the data half; what a spawned puppet does
//! with it is here too, as methods of [`PuppetRuntime`], so that every user of a puppet's size
//! asks one place:
//!
//! | what | method |
//! |---|---|
//! | the scale itself | [`PuppetRuntime::puppet_stretch`] |
//! | model space to the world (drawing, attachment slots, attack origins) | [`PuppetRuntime::world_from_model`] |
//! | the eye point (sight, scream, the fallback shot origin) | [`PuppetRuntime::eye_point`] |
//! | where a homing shot steers | [`PuppetRuntime::shoot_target`] |
//! | the hull (collision) | [`PuppetRuntime::hull`], scaled when the files are resolved |
//! | what a shot meets and the points a blast measures to | [`PuppetRuntime::hit_volumes`], [`PuppetRuntime::hull_points`] |
//!
//! # What a shot meets
//!
//! Every primitive hull of every part of the model's default mechanism
//! ([`crate::hull::primitives_from_model`]), stretched and turned with the puppet: the body the
//! puppet collides with is only the first parts that have hulls ([`crate::hull::Hull`]: a
//! turret's base plate, the feet of a boss), while a shot meets the barrel and the head too.
//! Each hull is met as it is (T09-151): a tilted capsule as a turned capsule, a turned box as a
//! turned box, a cylinder as a cylinder. The parts stand at their rest placement, except where a
//! clip moves them: a puppet whose hulls follow its bones
//! (`pbp_bBonesMoveHulls`, T09-440) is met where the clip it now shows puts each part
//! ([`PuppetRuntime::drawn_parts`], which the simulation works out from the puppet's own clips,
//! T09-450, [`crate::bone_pose`]), and the upper-body override of the Pyramid moves its doors
//! (T09-020g). The movement hull stays as it was. A puppet
//! whose model gives no hulls is met by the capsule of its [`PuppetRuntime::hull`].
//!
//! What stands in a puppet's way as an obstacle, and its height, still use the **upright**
//! reading of the hulls ([`PuppetRuntime::upright_volumes`]: a tilted capsule as a row of
//! spheres, a turned box or a cylinder as a box or capsule that stands), which is all that code
//! handles.
//!
//! # Where a blast measures to
//!
//! The original's range damage takes three points of **every** hull, the middle and both ends of
//! its longest side, and the nearest one that the blast reaches sets the damage
//! ([`PuppetRuntime::hull_points`]). The distance is to the point itself: the blast's ray does
//! not meet characters ([`crate::hull::past_characters`]).
//!
//! [`PuppetRuntime::model_transform`] itself stays the **placement** (rotation and position, no
//! scale), as the original keeps the placement and the stretch apart.
//!
//! Not scaled, because the original does not scale them: a blast's radius, speeds and damage, the
//! numbers of a death explosion, the behaviour's band distances.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use crate::moving_anim::pose;
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_physics::query::Shape;
use ss2_vfs::Vfs;

use crate::entities::PuppetRuntime;
use crate::hull::Primitive;
use crate::level_files;
use crate::model_clips::MovedPart;
use crate::weapon_data::nth_member;

/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own members (`ep-schema.md`).
const BODY_PARAMS_POS: usize = 1;
/// Position of `SPuppetHealthParams`.
const HEALTH_PARAMS_POS: usize = 0;

/// The health bar over a mini-boss (`php_fHealthBar...`, `docs/re/puppet-record-members.md` 3.3).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HealthBar {
    /// `php_fHealthBarSize`: its width, metres; the height is a tenth of it.
    pub width: f32,
    /// `php_fHealthBarCullingDistance`: seen from farther than this it is not drawn, metres.
    pub cull: f32,
    /// `php_fHealthBarOffsetY`: its height over the top of the body's box, metres.
    pub offset: f32,
}

impl Default for HealthBar {
    fn default() -> Self {
        Self {
            width: 2.0,
            cull: 1000.0,
            offset: 0.0,
        }
    }
}

/// The body record's numbers that depend on the puppet's size.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PuppetBody {
    /// The health bar it gets when a script marks it a mini-boss.
    #[serde(default)]
    pub health_bar: HealthBar,
    /// `pbp_fStretch`: the parameter file's own scale (0.5 to 30 in the retail files).
    pub stretch: f32,
    /// `pbp_vViewOrigin`: the standing eye point above the placement, in model units (x and z are
    /// 0 and y is 1.5 in most files).
    pub view_origin: Vec3,
    /// `pbp_vViewOriginSitting`: the eye point of a puppet that sits on a ride, model units.
    #[serde(default)]
    pub view_sitting: Option<Vec3>,
    /// The eye heights of a legged puppet's poses; `None` for a body without legs.
    #[serde(default)]
    pub pose_heights: Option<PoseHeights>,
    /// `pbp_vShootTarget`: the point others aim at to hit this puppet, in model units.
    pub shoot_target: Vec3,
    /// The health record's `php_slMaxHealth`: the puppet's nominal health, what it boots with
    /// (`puppet-record-members.md` section 3.1).
    pub max_health: Option<f32>,
    /// The health record's healing members, when they heal (T09-020b).
    pub healing: Option<Healing>,
    /// The kicking record of a kicker (T09-020b).
    pub kick: Option<Kick>,
    /// `pbp_bForcesPiercingProjectileToExplode`: a shot that would fly through the puppet (the
    /// flamer's flame) bursts on it instead (T09-328).
    #[serde(default)]
    pub forces_piercing_to_explode: bool,
    /// `pbp_fPiercingProjectileResilianceMultiplier` (T09-787).
    #[serde(default = "plain")]
    pub piercing_resilience: f32,
    /// `pbp_bBonesMoveHulls`: the hulls of its mechanism follow the bones of their parts, so a
    /// shot meets them where the clip now shown puts them (T09-440, [`drawn_parts`]).
    #[serde(default)]
    pub bones_move_hulls: bool,
    /// How a walking character looks about ([`crate::spine_look`], T09-868).
    #[serde(default)]
    pub look: Option<crate::spine_look::LookLimits>,
}

/// `pbp_fViewHeightCrouch`/`Swim`/`Dive` of a legged body record, model units: the eye's height
/// in that pose, in place of the standing one.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PoseHeights {
    /// Crouching.
    pub crouch: f32,
    /// Swimming.
    pub swim: f32,
    /// Diving.
    pub dive: f32,
}

fn plain() -> f32 {
    1.0
}

/// `php_slHealingStart`/`End`/`PerSec`: healing starts while the health is under `start` and
/// goes on until it reaches `end`, `per_second` points a second.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Healing {
    /// Healing starts under this health.
    pub start: f32,
    /// It stops at this health.
    pub end: f32,
    /// Points a second.
    pub per_second: f32,
}

/// What `SKickingAbilities` says a kicker's touch does.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Kick {
    /// `ka_slMaxKickDamage` (the two limits are equal for the kickers this serves).
    pub damage: f32,
    /// `ka_slMinKickDamage`.
    pub min_damage: f32,
    /// `ka_fEnvDamageMultiplier`: on what is not a character.
    pub env_multiplier: f32,
    /// `ka_fMinKickPeriod`, seconds.
    pub period: f32,
    /// `ka_fMinKickPeriodNonPuppets`.
    pub period_non_puppets: f32,
    /// `ka_fKickImpulse`.
    pub impulse: f32,
    /// `ka_fLaunchAngleV`, degrees.
    pub launch_pitch: f32,
    /// `ka_fLaunchAngleH`, degrees.
    pub launch_heading: f32,
    /// `ka_bAllowTrampling`: a thing under the kicker's feet is kicked too.
    pub trampling: bool,
    /// `ka_bKickAllPuppets`: puppets of its own side are kicked too.
    pub kick_all: bool,
    /// `ka_bExplodeWhenCantKick`: it dies on a thing that can never break (T09-740).
    #[serde(default)]
    pub explodes: bool,
    /// `ka_fKickedDamageMultiplier`: what a kicker that is kicked itself takes of the damage.
    pub kicked_multiplier: f32,
    /// `ka_fMinKickVelocityRatio`: the least speed towards the thing, as a part of the nominal
    /// speed, a touch kicks at.
    pub min_speed_ratio: f32,
    /// `ka_fMaxKickVelocityRatio`: the speed ratio from which the damage is the greatest.
    pub max_speed_ratio: f32,
}

impl Kick {
    /// Whether a touch at `ratio` (the kicker's speed towards the thing over its nominal speed)
    /// kicks at all: it has to be at least [`Self::min_speed_ratio`].
    #[must_use]
    pub fn kicks_at(&self, ratio: f32) -> bool {
        ratio >= self.min_speed_ratio
    }

    /// The damage of a kick at `ratio`: the minimum damage at the least speed, rising to the
    /// maximum plus one at [`Self::max_speed_ratio`] and over (the original draws the whole
    /// number below `max + 1`, so the very top of the range is one over the file's maximum).
    #[must_use]
    pub fn damage_at(&self, ratio: f32) -> f32 {
        let along = if ratio == self.min_speed_ratio {
            0.0
        } else if ratio >= self.max_speed_ratio {
            1.0
        } else {
            (ratio - self.min_speed_ratio) / (self.max_speed_ratio - self.min_speed_ratio)
        };
        (self.min_damage + along * (self.damage + 1.0 - self.min_damage)).floor()
    }

    /// The speed a kick throws a player off with. `toward` is the horizontal unit vector from
    /// the kicker to him and `forward` the way the kicker faces. The direction swings out to the
    /// side he is on (away from the kicker's axis) by [`Self::launch_heading`] and rises by
    /// [`Self::launch_pitch`]; the speed is the impulse over the victim's `mass`, kilograms.
    #[must_use]
    pub fn push(&self, toward: Vec3, forward: Vec3, mass: f32) -> Vec3 {
        let right = Vec3::new(-forward.z, 0.0, forward.x);
        // The original turns by the heading to the right of a thing on its right or ahead (up
        // to a tenth of the way to its left) and to the left of one on its left.
        let side = if toward.dot(right) >= -0.1 { -1.0 } else { 1.0 };
        let (sin, cos) = (self.launch_heading.to_radians() * side).sin_cos();
        let swung = Vec3::new(
            toward.x * cos + toward.z * sin,
            0.0,
            -toward.x * sin + toward.z * cos,
        );
        let (up, along) = self.launch_pitch.to_radians().sin_cos();
        (swung * along + Vec3::Y * up) * self.impulse / mass
    }
}

impl PuppetBody {
    /// Read the body record of a parameter file's root; `None` without one.
    #[must_use]
    pub fn from_params(params: &EntityParams) -> Option<Self> {
        let body = nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)?.as_object()?;
        let stretch = body
            .get("SPuppetBodyParams", "1")
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .filter(|s| s.is_finite() && *s > 0.0)?;
        let health = nth_member(&params.root, "SPuppetParams", HEALTH_PARAMS_POS)
            .and_then(ParamValue::as_object);
        let number = |object: &ParamObject, name: &str| {
            object
                .find(name)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
        };
        let healing = health.and_then(|h| {
            Some(Healing {
                start: number(h, "php_slHealingStart")?,
                end: number(h, "php_slHealingEnd")?,
                per_second: number(h, "php_slHealingPerSec").filter(|v| *v > 0.0)?,
            })
        });
        let kick = params
            .root
            .members
            .iter()
            .filter_map(|m| m.value.as_object())
            .find(|o| number(o, "ka_bIsKicker").is_some_and(|v| v != 0.0))
            .and_then(|k| {
                Some(Kick {
                    damage: number(k, "ka_slMaxKickDamage")?,
                    min_damage: number(k, "ka_slMinKickDamage")?,
                    env_multiplier: number(k, "ka_fEnvDamageMultiplier")?,
                    period: number(k, "ka_fMinKickPeriod")?,
                    period_non_puppets: number(k, "ka_fMinKickPeriodNonPuppets")?,
                    impulse: number(k, "ka_fKickImpulse")?,
                    launch_pitch: number(k, "ka_fLaunchAngleV")?,
                    launch_heading: number(k, "ka_fLaunchAngleH")?,
                    trampling: number(k, "ka_bAllowTrampling")? != 0.0,
                    kick_all: number(k, "ka_bKickAllPuppets")? != 0.0,
                    explodes: number(k, "ka_bExplodeWhenCantKick")? != 0.0,
                    kicked_multiplier: number(k, "ka_fKickedDamageMultiplier")?,
                    min_speed_ratio: number(k, "ka_fMinKickVelocityRatio")?,
                    max_speed_ratio: number(k, "ka_fMaxKickVelocityRatio")?,
                })
            });
        let forces_piercing_to_explode = body
            .get(
                "SPuppetBodyParams",
                "pbp_bForcesPiercingProjectileToExplode",
            )
            .and_then(ParamValue::as_i64)
            .is_some_and(|v| v != 0);
        let piercing_resilience =
            number(body, "pbp_fPiercingProjectileResilianceMultiplier").unwrap_or(plain());
        let bones_move_hulls = body
            .get("SPuppetBodyParams", "pbp_bBonesMoveHulls")
            .and_then(ParamValue::as_i64)
            .is_some_and(|v| v != 0);
        let legged = params
            .root
            .find("lpp_lpbBody")
            .and_then(ParamValue::as_object);
        let pose_heights = legged.and_then(|l| {
            Some(PoseHeights {
                crouch: number(l, "pbp_fViewHeightCrouch")?,
                swim: number(l, "pbp_fViewHeightSwim")?,
                dive: number(l, "pbp_fViewHeightDive")?,
            })
        });
        let plain_bar = HealthBar::default();
        let bar = |name: &str, or: f32| health.and_then(|h| number(h, name)).unwrap_or(or);
        let health_bar = HealthBar {
            width: bar("php_fHealthBarSize", plain_bar.width),
            cull: bar("php_fHealthBarCullingDistance", plain_bar.cull),
            offset: bar("php_fHealthBarOffsetY", plain_bar.offset),
        };
        Some(Self {
            health_bar,
            view_sitting: vector(body, "11"),
            pose_heights,
            bones_move_hulls,
            look: crate::spine_look::LookLimits::of(params),
            forces_piercing_to_explode,
            piercing_resilience,
            healing,
            kick,
            stretch,
            view_origin: vector(body, "3")?,
            shoot_target: vector(body, "6")?,
            max_health: health
                .and_then(|h| h.get("SPuppetHealthParams", "1"))
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
                .filter(|v| v.is_finite() && *v > 0.0),
        })
    }

    /// Read the body record of the parameter file at `path`.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, path: &str) -> Option<Self> {
        Self::from_params(&*level_files::params(vfs, path).ok()?)
    }
}

/// `pbp_fKeepBreathPeriod` of a parameter file's legged body record (`lpp_lpbBody`), seconds: how long the puppet stays
/// under water before it drowns (T09-410). `None` for a file with no breath limit: no such member
/// (only the legged body record has it) or a value below 0.
#[must_use]
pub fn keep_breath_period(params: &EntityParams) -> Option<f32> {
    params
        .root
        .find("lpp_lpbBody")?
        .as_object()?
        .find("pbp_fKeepBreathPeriod")
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// [`keep_breath_period`] of the parameter file at `path`.
#[must_use]
pub fn read_keep_breath_period(vfs: &dyn Vfs, path: &str) -> Option<f32> {
    keep_breath_period(&*level_files::params(vfs, path).ok()?)
}

/// A `Vector3f` member of the body record.
fn vector(body: &ParamObject, name: &str) -> Option<Vec3> {
    let v = body.get("SPuppetBodyParams", name)?.as_object()?;
    let part = |n: &str| {
        v.get("Vector3f", n)
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
    };
    Some(Vec3::new(part("1")?, part("2")?, part("3")?))
}

/// A stretch that can scale something: a positive finite number, else 1.
fn usable(stretch: f32) -> f32 {
    if stretch.is_finite() && stretch > 0.0 {
        stretch
    } else {
        1.0
    }
}

impl PuppetRuntime {
    /// `GetPuppetStretch`: the parameter file's `pbp_fStretch` (1 until the file is resolved, and
    /// without one) times the placed puppet's `en_fStretch` ([`Self::stretch`]).
    #[must_use]
    pub fn puppet_stretch(&self) -> f32 {
        usable(self.body.map_or(1.0, |b| b.stretch) * usable(self.stretch))
    }

    /// Model space to the world: the placement ([`Self::model_transform`]) and the stretch. What
    /// the model is drawn with, its held models with it, and what takes a model-space attachment
    /// slot into the world.
    #[must_use]
    pub fn world_from_model(&self) -> Mat4 {
        world_from_model(self.model_transform, self.puppet_stretch())
    }

    /// A point of the body record, stretched and turned with the placement.
    fn body_point(&self, local: Vec3) -> Vec3 {
        let (_, rotation, _) = self.model_transform.to_scale_rotation_translation();
        self.position + rotation * (local * self.puppet_stretch())
    }

    /// `GetViewOrigin`: where the puppet's eyes are, `pbp_vViewOrigin` times the stretch above its
    /// placement. A puppet whose parameter file is not resolved has them `fallback_height` (a
    /// stand-in, [`crate::ai::AiProfile::eye_height`]) times the stretch above its placement. A
    /// puppet that sits on a ride has its sitting point, and a legged one that crouches, swims or
    /// dives that pose's height (`brain-line-of-sight.md` 3).
    #[must_use]
    pub fn eye_point(&self, fallback_height: f32) -> Vec3 {
        match self.body {
            Some(b) => self.body_point(self.view_origin_now(&b)),
            None => self.position + Vec3::Y * (fallback_height * self.puppet_stretch()),
        }
    }

    /// `GetRelativeViewOrigin` before the stretch.
    fn view_origin_now(&self, body: &PuppetBody) -> Vec3 {
        if self.moments.sits() {
            return body.view_sitting.unwrap_or(body.view_origin);
        }
        let mut origin = body.view_origin;
        if let Some(heights) = body.pose_heights {
            match super::entities::body_pose(self) {
                pose::CROUCH => origin.y = heights.crouch,
                pose::SWIM => origin.y = heights.swim,
                pose::DIVE => origin.y = heights.dive,
                _ => {}
            }
        }
        origin
    }

    /// `GetViewTarget(LRP_SHOOT)`: the point a shot steers at, the renderable's position plus the
    /// stretch times `pbp_vShootTarget`, **not** turned. The placement without a body record.
    #[must_use]
    pub fn shoot_target(&self) -> Vec3 {
        self.body.map_or(self.position, |b| {
            self.position + b.shoot_target * self.puppet_stretch()
        })
    }

    /// `solid` where the clip now shown has moved its part: the bones of a puppet whose hulls
    /// follow them ([`Self::drawn_parts`], T09-440), else the upper-body override that moved it
    /// (T09-020g, [`PuppetRuntime::moved_parts`]: the Pyramid's doors swing open), else as it
    /// rests.
    fn posed(&self, solid: &Primitive) -> Primitive {
        let moved = self.drawn_parts.iter().chain(&self.moved_parts);
        posed_primitive(solid, moved)
    }

    /// The mechanism parts that have hulls, as [`crate::hull::part_id`]s, each once, when this
    /// puppet's hulls follow its bones (T09-440); empty for any other.
    #[must_use]
    pub fn bone_driven_parts(&self) -> Vec<u64> {
        if !self.body.is_some_and(|b| b.bones_move_hulls) {
            return Vec::new();
        }
        let mut parts: Vec<u64> = self
            .solids
            .iter()
            .map(|s| s.part)
            .filter(|&p| p != 0)
            .collect();
        parts.sort_unstable();
        parts.dedup();
        parts
    }

    /// What a shot, a projectile or another puppet's blast line meets (module docs, "What a
    /// shot meets"): shapes and where their centres are in the world, at least one.
    #[must_use]
    pub fn hit_volumes(&self) -> Vec<(Vec3, Shape)> {
        self.volumes(shapes_of)
    }

    /// [`Self::hit_volumes`] into `out`, which is emptied first and keeps its room: for a caller that asks it of many
    /// puppets one after the other and has no use for a list of its own for each (T08-146).
    pub fn hit_volumes_into(&self, out: &mut Vec<(Vec3, Shape)>) {
        out.clear();
        self.volumes_into(shapes_of, out);
    }

    /// [`Self::hit_volumes`] with every hull read as standing: only spheres, upright capsules and
    /// axis-aligned boxes (the module docs, "What a shot meets").
    #[must_use]
    pub fn upright_volumes(&self) -> Vec<(Vec3, Shape)> {
        self.volumes(upright_shapes_of)
    }

    fn volumes(&self, shapes: ShapesOf) -> Vec<(Vec3, Shape)> {
        let mut out = Vec::with_capacity(self.solids.len().max(1));
        self.volumes_into(shapes, &mut out);
        out
    }

    /// The volumes of [`Self::volumes`], appended to the empty `out`.
    fn volumes_into(&self, shapes: ShapesOf, out: &mut Vec<(Vec3, Shape)>) {
        let (_, rotation, _) = self.model_transform.to_scale_rotation_translation();
        let stretch = self.puppet_stretch();
        for solid in self.solids.iter() {
            let solid = self.posed(solid);
            shapes(&solid, self.model_origin(), rotation, stretch, out);
        }
        if out.is_empty() {
            out.push(self.hull_volume());
        }
    }

    /// The mechanism part ([`crate::hull::part_id`]) whose hulls a hit at `point` met (T09-215:
    /// a shield covers a part, `docs/re/puppet-tools.md` section 6): the part with a volume of
    /// [`Self::hit_volumes`] nearest the point, when the point is on or inside it (within
    /// [`PART_REACH`]); `None` for a point off the body (an explosion's centre, a blow) or a
    /// puppet whose model gave no hulls.
    #[must_use]
    pub fn part_at(&self, point: Vec3) -> Option<u64> {
        self.nearest_part(point)
            .filter(|(d, _)| *d <= PART_REACH)
            .map(|(_, part)| part)
    }

    /// The part a blast from `centre` meets the body by (T09-270): the nearest, however far. The
    /// original's range damage hands its victim the hull its rays reached first.
    #[must_use]
    pub(crate) fn part_nearest(&self, centre: Vec3) -> Option<u64> {
        self.nearest_part(centre).map(|(_, part)| part)
    }

    /// How far `point` is outside the nearest part of the body, metres, and the part.
    pub(crate) fn nearest_part(&self, point: Vec3) -> Option<(f32, u64)> {
        let (_, rotation, _) = self.model_transform.to_scale_rotation_translation();
        let stretch = self.puppet_stretch();
        let mut best: Option<(f32, u64)> = None;
        let mut shapes = Vec::new();
        for solid in self.solids.iter() {
            shapes.clear();
            shapes_of(
                &self.posed(solid),
                self.model_origin(),
                rotation,
                stretch,
                &mut shapes,
            );
            for (centre, shape) in &shapes {
                let d = distance_outside(*centre, shape, point);
                if best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, solid.part));
                }
            }
        }
        best
    }

    /// The box the player's auto-aim grows its margin around (T09-240,
    /// `GetBoundingBoxForAutoAiming`): `(origin, rotation, min, max)`, the corners from `origin`
    /// along the axes of `rotation`. It is the box round every primitive hull of the model's
    /// default mechanism at rest, at the puppet's stretch, turned with the body; the box of the
    /// [`hull`](Self::hull), upright, when the model gave none.
    #[must_use]
    pub fn auto_aim_box(&self) -> (Vec3, Quat, Vec3, Vec3) {
        let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
        for solid in self.solids.iter() {
            let half = half_extents(solid);
            min = min.min(solid.centre - half);
            max = max.max(solid.centre + half);
        }
        if min.cmple(max).all() {
            let (_, rotation, _) = self.model_transform.to_scale_rotation_translation();
            let stretch = self.puppet_stretch();
            return (self.model_origin(), rotation, min * stretch, max * stretch);
        }
        let hull = &self.hull;
        (
            self.position,
            Quat::IDENTITY,
            Vec3::new(-hull.radius, hull.bottom, -hull.radius),
            Vec3::new(hull.radius, hull.top, hull.radius),
        )
    }

    /// The upright volume of the [`hull`](Self::hull) (already at its stretch): a capsule; a
    /// body wider than it is tall (a lizard) is a box of its own height, so that nothing above or
    /// below it is hit.
    fn hull_volume(&self) -> (Vec3, Shape) {
        let hull = &self.hull;
        let half = ((hull.top - hull.bottom) * 0.5).max(0.0);
        let centre = self.position + Vec3::Y * (hull.bottom + half);
        let shape = if hull.radius <= half {
            Shape::Capsule {
                half_height: half - hull.radius,
                radius: hull.radius,
            }
        } else {
            Shape::Box {
                half_extents: Vec3::new(hull.radius, half, hull.radius),
            }
        };
        (centre, shape)
    }

    /// The lowest and the highest point of what a shot meets ([`Self::hit_volumes`]), metres
    /// above the placement.
    #[must_use]
    pub fn hit_extent(&self) -> (f32, f32) {
        self.upright_volumes()
            .iter()
            .map(|(centre, shape)| {
                let half = match *shape {
                    Shape::Sphere { radius } => radius,
                    Shape::Capsule {
                        half_height,
                        radius,
                    } => half_height + radius,
                    Shape::Box { half_extents } => half_extents.y,
                    // Turned shapes (T09-145): not upright, measured all the same.
                    Shape::TurnedBox {
                        half_extents,
                        rotation,
                    } => (rotation.inverse() * Vec3::Y).abs().dot(half_extents),
                    Shape::Cylinder {
                        half_height,
                        radius,
                        rotation,
                    } => {
                        let up = (rotation * Vec3::Y).y;
                        up.abs() * half_height + radius * (1.0 - up * up).max(0.0).sqrt()
                    }
                    Shape::TurnedCapsule {
                        half_height,
                        radius,
                        rotation,
                    } => (rotation * Vec3::Y).y.abs() * half_height + radius,
                };
                let height = centre.y - self.position.y;
                (height - half, height + half)
            })
            .fold((f32::MAX, f32::MIN), |(low, high), (a, b)| {
                (low.min(a), high.max(b))
            })
    }

    /// The two ends and the middle of what a shot meets, on the vertical axis through the
    /// placement: where no blast is in question (a kick's touch), and the points of a puppet
    /// whose model gave no hulls.
    #[must_use]
    pub fn blast_points(&self) -> [Vec3; 3] {
        let (low, high) = self.hit_extent();
        [low, (low + high) * 0.5, high].map(|height| self.position + Vec3::Y * height)
    }

    /// The points a blast measures its distance to (the module docs, "Where a blast measures
    /// to"): the middle and the ends of the longest side of every hull, in the hulls' order.
    #[must_use]
    pub fn hull_points(&self) -> Vec<Vec3> {
        if self.solids.is_empty() {
            return self.blast_points().to_vec();
        }
        let (_, rotation, _) = self.model_transform.to_scale_rotation_translation();
        let stretch = self.puppet_stretch();
        self.solids
            .iter()
            .flat_map(|solid| axis_points(&self.posed(solid)))
            .map(|point| self.model_origin() + rotation * (point * stretch))
            .collect()
    }
}

/// The middle and the two ends of the longest side of `solid`, in model space.
fn axis_points(solid: &Primitive) -> [Vec3; 3] {
    let [a, b, c] = solid.size.map(f32::abs);
    let [x, y, z] = match solid.kind {
        0 => [a, a, a],
        1 => [a, b, c],
        _ => [a, b, a],
    };
    // Of equal sides the later one, as the original picks.
    let longest = if x <= y {
        if y <= z { 2 } else { 1 }
    } else if x <= z {
        2
    } else {
        0
    };
    let reach = solid.axes[longest] * ([x, y, z][longest] * 0.5);
    [solid.centre - reach, solid.centre, solid.centre + reach]
}

/// `solid` moved by the first of `parts` that is its own part; as it rests without one.
#[must_use]
pub fn posed_primitive<'a>(
    solid: &Primitive,
    parts: impl IntoIterator<Item = &'a MovedPart>,
) -> Primitive {
    let Some(moved) = parts.into_iter().find(|m| m.part == solid.part) else {
        return *solid;
    };
    Primitive {
        centre: moved.moved.transform_point3(solid.centre),
        axes: solid.axes.map(|a| moved.moved.transform_vector3(a)),
        ..*solid
    }
}

/// Half the size of the box round `solid` along the axes of the space it is placed in.
fn half_extents(solid: &Primitive) -> Vec3 {
    let [x, y, z] = solid.axes.map(Vec3::abs);
    let [a, b, c] = solid.size;
    let r = a * 0.5;
    match solid.kind {
        0 => Vec3::splat(r),
        1 => (x * a + y * b + z * c) * 0.5,
        // A capsule's length (`b`) includes its two round ends.
        2 => y * (b * 0.5 - r).max(0.0) + Vec3::splat(r),
        _ => y * (b * 0.5) + (Vec3::ONE - y * y).max(Vec3::ZERO).map(f32::sqrt) * r,
    }
}

/// How far a bone has to move from its rest placement, in any matrix element, for its part to
/// count as moved by the clip shown ([`drawn_parts`]).
const DRAWN_EPSILON: f32 = 1e-3;

/// The parts of `hulled` (as [`crate::hull::part_id`] of their bone's name) that the pose
/// `posed` (the model-space matrix of every bone, as drawn) has moved from the rest pose of
/// `skeleton`, with how: what a puppet whose hulls follow its bones is met by (T09-440). Parts
/// that sit where they rest are left out; so is every bone no hull hangs on.
#[must_use]
pub fn drawn_parts(
    skeleton: &ss2_render_api::skinning::SkeletonData,
    posed: &[Mat4],
    hulled: &[u64],
) -> Vec<MovedPart> {
    let Ok(rest) = skeleton.model_transforms(&skeleton.rest_pose()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (index, (now, was)) in posed.iter().zip(&rest).enumerate() {
        let part = skeleton.bone_name(index).map_or(0, crate::hull::part_id);
        if part == 0 || !hulled.contains(&part) || out.iter().any(|m: &MovedPart| m.part == part) {
            continue;
        }
        let moved = *now * was.inverse();
        if moved.is_finite() && !moved.abs_diff_eq(Mat4::IDENTITY, DRAWN_EPSILON) {
            out.push(MovedPart { part, moved });
        }
    }
    out
}

/// The most spheres a tilted capsule is made of, less one.
const MAX_SEGMENTS: usize = 8;
/// A capsule whose axis is at least this vertical is taken as upright.
const UPRIGHT: f32 = 0.99;
/// [`shapes_of`]'s: an axis this near to one of the world's is along it.
const ALIGNED: f32 = 0.999_99;

/// What makes the shapes of one hull: [`shapes_of`] or [`upright_shapes_of`].
type ShapesOf = fn(&Primitive, Vec3, Quat, f32, &mut Vec<(Vec3, Shape)>);

/// The physics shape of one primitive hull of a puppet at `position`, turned by `rotation` and
/// made at `stretch` (module docs, "What a shot meets"): the upright or axis-aligned one where
/// the turn allows it, else the turned one.
fn shapes_of(
    solid: &Primitive,
    position: Vec3,
    rotation: Quat,
    stretch: f32,
    out: &mut Vec<(Vec3, Shape)>,
) {
    let centre = position + rotation * (solid.centre * stretch);
    let size = solid.size.map(|s| (s * stretch).abs());
    let turned = solid.axes.map(|a| rotation * a);
    // A clip may scale the axes it moves (T09-440).
    let scale = turned.map(Vec3::length);
    let [x, y, z] = turned.map(Vec3::normalize_or_zero);
    let Some(orientation) = orientation(x, y) else {
        upright_shapes_of(solid, position, rotation, stretch, out);
        return;
    };
    let radius = size[0] * 0.5;
    let upright = y.y.abs() >= ALIGNED;
    let shape = match solid.kind {
        0 => Shape::Sphere { radius },
        1 => {
            let half = Vec3::new(size[0] * scale[0], size[1] * scale[1], size[2] * scale[2]) * 0.5;
            if [x, y, z].iter().all(|a| a.abs().max_element() >= ALIGNED) {
                Shape::Box {
                    half_extents: x.abs() * half.x + y.abs() * half.y + z.abs() * half.z,
                }
            } else {
                Shape::TurnedBox {
                    half_extents: half,
                    rotation: orientation,
                }
            }
        }
        2 => {
            let half_height = (size[1] * 0.5 - radius).max(0.0) * scale[1];
            if half_height <= 0.0 {
                Shape::Sphere { radius }
            } else if upright {
                Shape::Capsule {
                    half_height,
                    radius,
                }
            } else {
                Shape::TurnedCapsule {
                    half_height,
                    radius,
                    rotation: orientation,
                }
            }
        }
        _ => Shape::Cylinder {
            half_height: size[1] * 0.5 * scale[1],
            radius,
            rotation: orientation,
        },
    };
    out.push((centre, shape));
}

/// The rotation that takes Y to `y` and X as near to `x` as a right angle allows; `None` when
/// the two span no plane.
fn orientation(x: Vec3, y: Vec3) -> Option<Quat> {
    let x = (x - y * x.dot(y)).try_normalize()?;
    let y = y.try_normalize()?;
    let z = x.cross(y);
    Some(
        Quat::from_mat4(&Mat4::from_cols(
            x.extend(0.0),
            y.extend(0.0),
            z.extend(0.0),
            Vec3::ZERO.extend(1.0),
        ))
        .normalize(),
    )
}

/// [`shapes_of`] with every hull read as standing.
fn upright_shapes_of(
    solid: &Primitive,
    position: Vec3,
    rotation: Quat,
    stretch: f32,
    out: &mut Vec<(Vec3, Shape)>,
) {
    let centre = position + rotation * (solid.centre * stretch);
    let [a, b, c] = solid.size.map(|s| (s * stretch).abs());
    match solid.kind {
        0 => out.push((centre, Shape::Sphere { radius: a * 0.5 })),
        1 => {
            let half = [a * 0.5, b * 0.5, c * 0.5];
            let half_extents = solid
                .axes
                .iter()
                .zip(half)
                .map(|(axis, h)| (rotation * *axis).abs() * h)
                .sum();
            out.push((centre, Shape::Box { half_extents }));
        }
        _ => {
            let radius = a * 0.5;
            let straight = (b * 0.5 - radius).max(0.0);
            let axis = rotation * solid.axes[1];
            if straight <= 0.0 {
                out.push((centre, Shape::Sphere { radius }));
            } else if axis.y.abs() >= UPRIGHT {
                out.push((
                    centre,
                    Shape::Capsule {
                        half_height: straight,
                        radius,
                    },
                ));
            } else {
                // Spheres no farther apart than their radius.
                let segments =
                    ((2.0 * straight / radius.max(1e-3)).ceil() as usize).clamp(1, MAX_SEGMENTS);
                for i in 0..=segments {
                    let along = straight * (2.0 * i as f32 / segments as f32 - 1.0);
                    out.push((centre + axis * along, Shape::Sphere { radius }));
                }
            }
        }
    }
}

/// How far off a volume a hit may be and still count as on its part, metres ([`PuppetRuntime::part_at`]).
pub const PART_REACH: f32 = 0.1;

/// How far `point` is outside `shape` at `centre` (0 inside).
pub(crate) fn distance_outside(centre: Vec3, shape: &Shape, point: Vec3) -> f32 {
    let d = point - centre;
    match *shape {
        Shape::Sphere { radius } => (d.length() - radius).max(0.0),
        Shape::Capsule {
            half_height,
            radius,
        } => {
            let along = Vec3::new(d.x, d.y.clamp(-half_height, half_height), d.z);
            ((d - Vec3::Y * along.y).length() - radius).max(0.0)
        }
        Shape::Box { half_extents } => (d.abs() - half_extents).max(Vec3::ZERO).length(),
        Shape::TurnedBox {
            half_extents,
            rotation,
        } => ((rotation.inverse() * d).abs() - half_extents)
            .max(Vec3::ZERO)
            .length(),
        Shape::TurnedCapsule {
            half_height,
            radius,
            rotation,
        } => {
            let up = rotation * Vec3::Y;
            let along = up * d.dot(up).clamp(-half_height, half_height);
            ((d - along).length() - radius).max(0.0)
        }
        Shape::Cylinder {
            half_height,
            radius,
            rotation,
        } => {
            let local = rotation.inverse() * d;
            let across = (local.x.hypot(local.z) - radius).max(0.0);
            across.hypot((local.y.abs() - half_height).max(0.0))
        }
    }
}

/// `placement` (rotation and position) with `stretch`: model space to the world.
#[must_use]
pub fn world_from_model(placement: Mat4, stretch: f32) -> Mat4 {
    placement * Mat4::from_scale(Vec3::splat(usable(stretch)))
}
