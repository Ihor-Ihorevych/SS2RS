//! The third-person view of the player (roadmap T09-222): the camera behind Sam, where his shots
//! go while it is on, and how his body moves.
//!
//! Read in the original's decompiled game code (the puppet's third-person camera placement and
//! its operator input, the player brain's view key) and in its data (`playerpuppet.ep`,
//! `Databases/Cameras.rsc`, `docs/re/camera-tables.md`):
//!
//! * **The key.** "3rd person view" (`plcmdThirdPersonView`) is bound to `H` by default and turns
//!   the view over each press. A player profile can also start in it (`en_bPrefersThirdPersonView`);
//!   this engine has no such option yet. Riding draws the ride's camera whatever the flag says,
//!   and the zoomed sniper rifle forces the first person while it is zoomed.
//! * **The camera.** The puppet's third-person camera (`pp_id3rdPersonCamera`: the player's is
//!   `3rdPersonCamera_Close`, 4 m behind and 1.424 m up whatever the pitch) is sampled at the look's
//!   pitch: the point it looks from is that height (plus `op_fCameraOriginOffsetY`, 0 for the
//!   player) over his eyes (`GetViewOrigin`; T09-230: it was over his feet), and the camera is
//!   that distance back from it along the whole look,
//!   so it rises as the player looks down (the same placement as a ride's, [`RideCamera::place`]).
//! * **Walls.** Once a step a sphere of [`PROBE_RADIUS`] is swept from that point to the camera.
//!   The camera stands at a fraction of the way out ([`pulled_in`]): a hit pulls it in at once to
//!   [`WALL_GAP`] short of the wall, and with the way clear it goes back out by a third of the
//!   whole distance a second.
//! * **The aim.** The crosshair stays in the middle of the screen. A ray goes from the camera
//!   along the look, starting [`AIM_START`] times the distance from the camera to the eye ahead
//!   of the camera (so it does not stop on Sam); where it stops is the point aimed at (with
//!   nothing in the way, the last distance it stopped at, but at least `pp_fMinMissAimDistance`).
//!   The shots leave the eye as always, at the look's heading and at the pitch that meets that
//!   point ([`aim_pitch`]).
//! * **The body.** Sam's model ([`PLAYER_MODEL`]) moves by its moving-animation scheme
//!   ([`crate::moving_anim`]) with the tools of the weapons in his hands (each weapon's
//!   character tools, `SBaseWeaponParams` members 35 and 36), and plays the scheme's pose
//!   transitions (the start and the end of a jump, crouching). [`BodyAnimation`] chooses; the
//!   app draws, in three layers, each over the bones its clip has keys for: the legs' ("all")
//!   clip, the scheme's **upper-body override** for the tools held
//!   ([`moving_anim::choose_body`]: `Body_2Hands_IdleFight` with two Colts, `Body_Gun_IdleFight`
//!   with a shotgun, `Body_Minigun_IdleFight`, ...; looped at speed 1, restarted with the legs'
//!   clip), and the **actions** (T09-223).
//! * **Drawing a weapon** (the character tools' state machine, `docs/re/puppet-tools.md`): a tool
//!   that comes into a hand plays its draw term (`Body_ColtActivate_R`, the tool's
//!   `ct_idDrawAnimationTerm`) once as an action, blended in over the body's lerp time when the
//!   tool asks for it, and the tool shows from the clip's draw-tool event, growing from nothing
//!   over the event's period. A tool without the clip or the event is there at once. A tool that
//!   leaves the hand goes at once: the player's weapon clips carry no store event, so the
//!   original stores them at once too. The tools at the start (and when the view is turned on)
//!   are there at once.
//!
//! **What the original does not do, so neither does this.** Sam's model plays no firing clip:
//! `Body_Gun_Fire` and `Body_Minigun_Fire` are clips of the shared biped actions that only the
//! enemies' behaviours name. No wound clip: the enemies' wounds are their behaviours' `Damage`
//! reactions, and the player has a player brain. No death clip seen: a dead player's view is not
//! behind him (the original's third-person rule asks for a living puppet, or a dead one killed
//! by an abyss: its view is from where he fell, T09-572), so the first-person death view shows
//! as before. The grab and throw of a carried prop (`ObjectGrab`,
//! `ObjectThrowPrepare`, `ObjectThrow`) are played as actions ([`BodyAnimation::play_term`]) when
//! the model has their clips (a term without a clip plays nothing, as the original's
//! `mdlAnimationExists` check does); the prop is held two metres in front of the eye, where the
//! world draws it, and the weapons are put away while it is carried. The shots leave the barrel of the weapon's view model (its
//! `Barrel01` slot, from the eye) in the third person too: the original takes the shooting
//! placement from the weapon's own (view) model whatever the view.
//!
//! **Stand-ins.** The wall probe stops at the level, doors, lifts and fixed props, not at characters
//! and loose props (the original's meets models); nothing of the view animation of the first person (bob,
//! roll, swim wobble) applies behind him. Clips change without the original's blend, except an
//! action's; an action fades out over the lerp time once it has played (the meaning of the
//! original's play mode for it was not read); the upper-body override stays on through a pose
//! transition.

use ss2_core::math::Vec3;
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_vfs::{Vfs, VfsPath};

use crate::facing;
use crate::model_clips::ModelClips;
use crate::motion::{MA_CAN_MOVE_BACKWARD, MA_CAN_STRAFE_H};
use crate::moving_anim::{self, Locomotion, Selector, Step, pose};
use crate::rides::RideCamera;

/// The single player's parameter file.
pub const PLAYER_PARAMS: &str = "content/serioussam2/databases/entityparams/playerpuppet.ep";
/// Sam's model. The player's parameter file names no body model (the player model is chosen
/// with the player's profile; Sam is the single player's).
pub const PLAYER_MODEL: &str = "Content/SeriousSam2/Models/Player/SeriousSam/SeriousSam.mdl";

/// The radius of the sphere swept from the target to the camera, metres.
pub const PROBE_RADIUS: f32 = 0.3;
/// How far short of a wall the camera stops, metres.
pub const WALL_GAP: f32 = 0.1;
/// How fast the camera goes back out once the way is clear: the fraction of its whole distance
/// per second.
pub const EASE_OUT: f32 = 1.0 / 3.0;
/// The aim ray starts this many times the camera's distance from the eye ahead of the camera.
pub const AIM_START: f32 = 1.5;

/// The player's camera parameters (`SCameras`, `SOperatingParams` of `playerpuppet.ep`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerCameras {
    /// The third-person camera (`pp_id3rdPersonCamera`).
    pub camera: RideCamera,
    /// `op_fCameraOriginOffsetY`: added to the camera's height.
    pub origin: f32,
    /// `pp_fMinMissAimDistance`: the least distance aimed at when the aim ray meets nothing.
    pub min_miss_aim: f32,
}

impl Default for PlayerCameras {
    /// The retail player's: `3rdPersonCamera_Close`, no offset, -1.
    fn default() -> Self {
        Self {
            camera: RideCamera::named("3rdPersonCamera_Close"),
            origin: 0.0,
            min_miss_aim: -1.0,
        }
    }
}

fn member<'a>(of: &'a ParamObject, name: &str) -> Option<&'a ParamValue> {
    of.find(name)
}

impl PlayerCameras {
    /// Read from the parameter file at `path`; what is missing keeps [`Self::default`]'s value.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, path: &str) -> Self {
        let mut out = Self::default();
        let Some(params) = VfsPath::new(path)
            .ok()
            .and_then(|p| vfs.read(&p).ok())
            .and_then(|b| EntityParams::from_bytes(&b).ok())
        else {
            return out;
        };
        let number = |of: &ParamObject, name: &str| {
            member(of, name)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
        };
        if let Some(cameras) = member(&params.root, "pp_cCameras").and_then(ParamValue::as_object) {
            if let Some(ParamValue::Ident(name)) = member(cameras, "pp_id3rdPersonCamera") {
                out.camera = RideCamera::named(name);
            }
            if let Some(v) = number(cameras, "pp_fMinMissAimDistance") {
                out.min_miss_aim = v;
            }
        }
        if let Some(op) =
            member(&params.root, "pp_opOperatingParams").and_then(ParamValue::as_object)
            && let Some(v) = number(op, "op_fCameraOriginOffsetY")
        {
            out.origin = v;
        }
        out
    }

    /// The point the camera looks from and the camera's place with nothing in the way, for a
    /// player whose eyes are at `eye`, looking along the unit `forward` at `pitch` radians.
    #[must_use]
    pub fn place(&self, eye: Vec3, forward: Vec3, pitch: f32) -> (Vec3, Vec3) {
        self.camera.place(eye, self.origin, forward, pitch)
    }
}

/// The view's own state.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ThirdPerson {
    /// The view key's flag (`en_bPrefersThirdPersonView` at the start).
    pub on: bool,
    /// How far out the camera stands, 0 (at the target) to 1 (the camera's whole distance).
    pub ratio: f32,
    /// The distance the aim ray last stopped at, metres.
    pub aim_distance: f32,
    /// Seconds the feet have been off the ground.
    pub air_time: f32,
}

impl Default for ThirdPerson {
    fn default() -> Self {
        Self {
            on: false,
            ratio: 1.0,
            aim_distance: 0.0,
            air_time: 0.0,
        }
    }
}

/// The camera's new fraction of the way out after a step of `dt` seconds from `ratio`: `hit` is
/// the fraction at which the probe met a wall (already [`WALL_GAP`] short of it), `None` for a
/// clear way. Pulled in at once, eased back out at [`EASE_OUT`].
#[must_use]
pub fn pulled_in(ratio: f32, hit: Option<f32>, dt: f32) -> f32 {
    let out = ratio + EASE_OUT * dt.max(0.0);
    match hit {
        None => out.min(1.0),
        Some(at) if ratio <= at => out.min(at),
        Some(at) => at.max(0.0),
    }
}

/// The pitch, radians (up positive), from `eye` to `point`; `None` when they coincide.
#[must_use]
pub fn aim_pitch(eye: Vec3, point: Vec3) -> Option<f32> {
    let to = (point - eye).try_normalize()?;
    Some(to.y.clamp(-1.0, 1.0).asin())
}

/// How Sam's body stands or moves, for [`BodyAnimation::update`].
#[derive(Clone, Debug, PartialEq)]
pub struct BodyMotion {
    /// The feet's velocity, metres per second.
    pub velocity: Vec3,
    /// The body's heading ([`facing::heading_of`] convention: the look's).
    pub yaw: f32,
    /// [`pose`]: standing, crouched, swimming, diving or falling.
    pub pose: i32,
    /// The character tools in his hands (`PlayerWeapon_Colt_R`, ...).
    pub tools: Vec<String>,
    /// Dead, and the way he fell ([`moving_anim::fall_direction`]).
    pub fell: Option<i32>,
}

/// The clip a dead body falls with (T09-783).
#[derive(Clone, Debug, PartialEq)]
struct Fall {
    /// It and its length, seconds; `None` for a model that has none.
    clip: Option<(String, f32)>,
    elapsed: f32,
}

/// A pose transition being played.
#[derive(Clone, Debug, PartialEq)]
struct Transition {
    clip: String,
    seconds: f32,
    reverse: bool,
    elapsed: f32,
}

/// The pose of the body while it is in the air: the falling pose.
pub const AIR_POSE: i32 = 5;

/// A body off the ground this long falls (shorter, a step down a stair does not), seconds.
pub const FALL_AFTER: f32 = 0.2;
/// A body rising faster than this is jumping, metres per second.
pub const JUMP_SPEED: f32 = 0.5;

/// Whether a body `air_time` seconds off the ground and rising at `rise` metres per second is in
/// the air for its animation: jumping at once, falling after [`FALL_AFTER`].
#[must_use]
pub fn in_air(air_time: f32, rise: f32) -> bool {
    air_time > 0.0 && (rise > JUMP_SPEED || air_time >= FALL_AFTER)
}

/// The default blend time of a character's animations when its file gives none, seconds.
pub const DEFAULT_LERP: f32 = 0.2;
/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own members (`ep-schema.md`).
const BODY_PARAMS_POS: usize = 1;
/// Position of `pbp_fDefaultAnimationLerpTime` among `SPuppetBodyParams`'s own members.
const LERP_POS: usize = 3;

/// A clip played once over everything (the original's action group): a tool's draw.
#[derive(Clone, Debug, PartialEq)]
struct Action {
    clip: String,
    seconds: f32,
    elapsed: f32,
    /// Seconds it takes to blend in (0: at once).
    fade_in: f32,
}

/// A tool coming into one of Sam's hands, for [`BodyAnimation::hold`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnTool {
    /// The tool's file (`.ctl`).
    pub path: String,
    /// Its draw animation term (`ct_idDrawAnimationTerm`; empty: none).
    pub draw: String,
    /// Whether the draw blends in (`ct_bLerpDrawAnimation`).
    pub blend: bool,
}

/// A tool in Sam's hands and how far it has grown.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    path: String,
    /// Seconds since it came into the hand.
    elapsed: f32,
    /// When it starts to grow and over how long, seconds.
    appear: f32,
    period: f32,
}

impl Held {
    fn size(&self) -> f32 {
        if self.elapsed < self.appear {
            0.0
        } else if self.period <= 0.0 {
            1.0
        } else {
            ((self.elapsed - self.appear) / self.period).min(1.0)
        }
    }
}

/// Which clips Sam's body plays (module docs, "The body").
#[derive(Clone, Debug)]
pub struct BodyAnimation {
    clips: ModelClips,
    slow_limit: f32,
    /// `pbp_fDefaultAnimationLerpTime`.
    lerp: f32,
    locomotion: Locomotion,
    pose: Option<i32>,
    yaw: Option<f32>,
    transition: Option<Transition>,
    actions: Vec<Action>,
    held: Vec<Held>,
    fall: Option<Fall>,
}

/// The default animation blend time of the puppet parameter file at `path`, seconds.
fn lerp_of(vfs: &dyn Vfs, path: &str) -> Option<f32> {
    let params = VfsPath::new(path)
        .ok()
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|b| EntityParams::from_bytes(&b).ok())?;
    let body = crate::weapon_data::nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)?
        .as_object()?;
    crate::weapon_data::nth_member(body, "SPuppetBodyParams", LERP_POS)
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

impl BodyAnimation {
    /// The animation of the model at `model_path`, walking by the land record of the parameter
    /// file at `params_path`; `None` when the model cannot be read.
    #[must_use]
    pub fn load(vfs: &dyn Vfs, model_path: &str, params_path: &str) -> Option<Self> {
        let clips = ModelClips::load(vfs, model_path).ok()?;
        let slow_limit = crate::motion::Motion::read(vfs, params_path)
            .and_then(|m| {
                m.environment(ss2_format_cb::Medium::Land)
                    .map(|e| e.slow_limit)
            })
            .unwrap_or(moving_anim::DEFAULT_SLOW_LIMIT);
        let mut body = Self::with_clips(clips, slow_limit);
        body.lerp = lerp_of(vfs, params_path).unwrap_or(DEFAULT_LERP);
        Some(body)
    }

    /// The animation of `clips`, walking up to `slow_limit` metres per second.
    #[must_use]
    pub fn with_clips(clips: ModelClips, slow_limit: f32) -> Self {
        Self {
            clips,
            slow_limit,
            lerp: DEFAULT_LERP,
            locomotion: Locomotion::default(),
            pose: None,
            yaw: None,
            transition: None,
            actions: Vec::new(),
            held: Vec::new(),
            fall: None,
        }
    }

    /// Whether he lies dead, or falls, in a clip of his model's own.
    #[must_use]
    pub fn falls(&self) -> bool {
        self.fall.as_ref().is_some_and(|f| f.clip.is_some())
    }

    /// The tools now in Sam's hands (module docs, "Drawing a weapon"): one that leaves goes at
    /// once; one that comes plays its draw clip and grows from its draw event, or is there at
    /// once when `at_once` (the start, the view just turned on) or without the clip.
    pub fn hold(&mut self, tools: &[DrawnTool], at_once: bool) {
        self.held
            .retain(|h| tools.iter().any(|t| t.path.eq_ignore_ascii_case(&h.path)));
        for tool in tools {
            if self
                .held
                .iter()
                .any(|h| h.path.eq_ignore_ascii_case(&tool.path))
            {
                continue;
            }
            let drawn = (!at_once && !tool.draw.is_empty())
                .then(|| self.clips.resolve(&tool.draw))
                .and_then(|r| {
                    r.alternatives.into_iter().find_map(|a| {
                        let seconds = a.seconds.filter(|s| *s > 0.0)?;
                        let event = a
                            .blasts
                            .iter()
                            .find(|e| e.kind == crate::model_clips::BlastKind::DrawTool)?
                            .clone();
                        Some((a.clip, seconds, event))
                    })
                });
            let (appear, period) = match drawn {
                Some((clip, seconds, event)) => {
                    self.actions.retain(|a| a.clip != clip);
                    self.actions.push(Action {
                        clip,
                        seconds,
                        elapsed: 0.0,
                        fade_in: if tool.blend { self.lerp } else { 0.0 },
                    });
                    (event.seconds.max(0.0), event.period)
                }
                None => (0.0, 0.0),
            };
            self.held.push(Held {
                path: tool.path.clone(),
                elapsed: 0.0,
                appear,
                period,
            });
        }
    }

    /// Play the clip of an animation term once over everything (the grab and the throw of a
    /// carried prop, T09-317): resolved like a tool's draw term, through the model's sound and
    /// animation scheme. Nothing plays when the model has no clip for it.
    pub fn play_term(&mut self, term: &str) {
        let found = self
            .clips
            .resolve(term)
            .alternatives
            .into_iter()
            .find_map(|a| Some((a.clip, a.seconds.filter(|s| *s > 0.0)?)));
        if let Some((clip, seconds)) = found {
            self.actions.retain(|a| a.clip != clip);
            self.actions.push(Action {
                clip,
                seconds,
                elapsed: 0.0,
                fade_in: self.lerp,
            });
        }
    }

    /// How big the tool at `path` shows, 0 to 1 (1 for a tool [`Self::hold`] was not told of).
    #[must_use]
    pub fn tool_size(&self, path: &str) -> f32 {
        self.held
            .iter()
            .find(|h| h.path.eq_ignore_ascii_case(path))
            .map_or(1.0, Held::size)
    }

    /// The upper-body override to lay over [`Self::clip`] and how far into it, seconds; `None`
    /// when the scheme gives none.
    #[must_use]
    pub fn body_clip(&self) -> Option<(&str, f32)> {
        if self.falls() {
            return None;
        }
        self.locomotion.body()
    }

    /// The actions to lay over everything, oldest first: each clip, how far into it (seconds)
    /// and its weight (0 to 1).
    #[must_use]
    pub fn actions(&self) -> Vec<(&str, f32, f32)> {
        self.actions
            .iter()
            .map(|a| {
                let fade_in = if a.fade_in > 0.0 {
                    (a.elapsed / a.fade_in).min(1.0)
                } else {
                    1.0
                };
                let fade_out = if a.elapsed <= a.seconds {
                    1.0
                } else if self.lerp > 0.0 {
                    (1.0 - (a.elapsed - a.seconds) / self.lerp).max(0.0)
                } else {
                    0.0
                };
                (
                    a.clip.as_str(),
                    a.elapsed.min(a.seconds),
                    fade_in.min(fade_out),
                )
            })
            .collect()
    }

    /// One step of `dt` seconds.
    pub fn update(&mut self, motion: &BodyMotion, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let ground = Vec3::new(motion.velocity.x, 0.0, motion.velocity.z);
        let speed = ground.length();
        let moving = speed > facing::MIN_WANTED_SPEED;
        let turned = self.yaw.map_or(0.0, |y| facing::wrap(motion.yaw - y));
        self.yaw = Some(motion.yaw);
        let direction = if moving {
            let relative = facing::wrap(facing::heading_of(ground) - motion.yaw);
            moving_anim::walking_direction(facing::quadrant(
                relative,
                MA_CAN_STRAFE_H | MA_CAN_MOVE_BACKWARD,
            ))
        } else if dt > 0.0 {
            moving_anim::standing_direction(turned / dt)
        } else {
            moving_anim::direction::NOT_MOVING
        };
        let wanted = Selector {
            pose: motion.pose,
            direction,
            speed: self.locomotion.class(),
            // The player always has his weapon ready; normal emotion, no shield.
            readiness: 1,
            shield: crate::action_run::SHIELD_NONE as i32,
            emotion: crate::action_run::EMOTION_NORMAL as i32,
            tools: motion.tools.clone(),
        };
        // T09-783: the dead fall as any puppet does, and stay down.
        let Some(direction) = motion.fell else {
            self.fall = None;
            self.walk(motion, wanted, if moving { speed } else { 0.0 }, dt);
            return;
        };
        if self.fall.is_none() {
            self.actions.clear();
            self.transition = None;
            let from = Selector {
                direction,
                ..wanted
            };
            self.fall = Some(Fall {
                clip: moving_anim::death_clip(&self.clips, &from, 0),
                elapsed: 0.0,
            });
        } else if let Some(fall) = &mut self.fall {
            fall.elapsed += dt;
        }
    }

    /// One step of the living body, at `speed` along the ground.
    fn walk(&mut self, motion: &BodyMotion, wanted: Selector, speed: f32, dt: f32) {
        if let Some(from) = self.pose
            && from != motion.pose
        {
            let from_selector = Selector {
                pose: from,
                ..wanted.clone()
            };
            self.transition = moving_anim::choose_transition(
                self.clips.moving_schemes(),
                &from_selector,
                motion.pose,
            )
            .and_then(|record| {
                let clip = self.clips.resolve_plain(&record.animation);
                let seconds = clip.seconds.filter(|s| *s > 0.0)?;
                Some(Transition {
                    clip: clip.clip,
                    seconds,
                    reverse: record.reverse,
                    elapsed: 0.0,
                })
            });
        }
        self.pose = Some(motion.pose);
        if let Some(t) = &mut self.transition {
            t.elapsed += dt;
            if t.elapsed >= t.seconds {
                self.transition = None;
            }
        }
        let step = Step {
            speed,
            slow_limit: self.slow_limit,
            stretch: 1.0,
            dt,
        };
        self.locomotion.update(&self.clips, wanted, step, 0);
        for held in &mut self.held {
            held.elapsed += dt;
        }
        let lerp = self.lerp;
        for action in &mut self.actions {
            action.elapsed += dt;
        }
        self.actions.retain(|a| a.elapsed <= a.seconds + lerp);
    }

    /// The seconds one clip of the body is cross-faded into the next over (`pbp_fDefaultAnimationLerpTime`).
    #[must_use]
    pub fn lerp(&self) -> f32 {
        self.lerp
    }

    /// The clip to show and how far into it, seconds; `None` when the scheme gives nothing.
    #[must_use]
    pub fn clip(&self) -> Option<(&str, f32)> {
        if let Some((clip, seconds, elapsed)) = self
            .fall
            .as_ref()
            .and_then(|f| f.clip.as_ref().map(|(c, s)| (c, *s, f.elapsed)))
        {
            return Some((clip, elapsed.min(seconds)));
        }
        if let Some(t) = &self.transition {
            let at = if t.reverse {
                (t.seconds - t.elapsed).max(0.0)
            } else {
                t.elapsed.min(t.seconds)
            };
            return Some((&t.clip, at));
        }
        self.locomotion
            .playing()
            .map(|p| (p.clip.as_str(), p.time()))
    }
}

/// The pose of a walking body in the moving-animation scheme: standing, crouched, swimming
/// (`swim`), diving (`dive`), or falling once it is `in_air`.
#[must_use]
pub fn body_pose(crouched: bool, swim: bool, dive: bool, in_air: bool) -> i32 {
    if dive {
        2
    } else if swim {
        pose::SWIM
    } else if in_air {
        AIR_POSE
    } else if crouched {
        1
    } else {
        pose::STAND
    }
}

/// The character tool of each hand that the weapon at `index` puts in it: the right hand's
/// (`SBaseWeaponParams` member 36) and the left's (member 35), as `.ctl` paths.
#[must_use]
pub fn weapon_tools(vfs: &dyn Vfs, index: u16) -> (Option<String>, Option<String>) {
    let Some(params) = crate::weapon_data::weapon_params_path(index, false)
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|b| EntityParams::from_bytes(&b).ok())
    else {
        return (None, None);
    };
    let file = |name: &str| {
        params
            .root
            .get("SBaseWeaponParams", name)
            .and_then(ParamValue::as_file)
            .map(str::to_string)
    };
    (file("36"), file("35"))
}

/// The identifier a moving-animation scheme knows a tool by: the stem of its `.ctl` file.
#[must_use]
pub fn tool_id(ctl_path: &str) -> String {
    let name = ctl_path.rsplit(['/', '\\']).next().unwrap_or(ctl_path);
    name.strip_suffix(".ctl")
        .or_else(|| name.strip_suffix(".CTL"))
        .unwrap_or(name)
        .to_string()
}

#[cfg(test)]
#[path = "third_person_tests.rs"]
mod tests;
