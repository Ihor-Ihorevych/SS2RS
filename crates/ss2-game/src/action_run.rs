//! Running the `.cb` action classes beyond the state change (roadmap T09-086, T09-087).
//!
//! [`crate::brain`] picks an action and answers a state change at once. Every other class lands
//! here, in the per-puppet [`ActionRunner`], which keeps what the original keeps in the brain, its
//! generic behaviour and the puppet's own members
//! (`behavior-action-classes.md` section 2, `behavior-generic-puppet.md` sections 1 to 4), and
//! which [`crate::entities::GameplayWorld::think_ai`] ticks every frame.
//!
//! ## Instant actions
//!
//! They change a member and report "started" (the selection stops there):
//!
//! * `SBADie`: the puppet takes lethal damage ([`WorldEffect::Die`]).
//! * `CBALoseFoe` / `CBAForcePlayerFoe` / `CBAPlayerAssigning`: the foe manager gives the foe up,
//!   takes the closest player at any distance as a forced foe (false when no player exists), or
//!   switches whether players or non-players may become foes ([`FoePolicy`]). This engine's
//!   foes are the players only (`crate::ai::Blackboard::foe` indexes the player list), so the
//!   non-player flag is kept but nothing reads it.
//! * `CBAChangeMovingAbilities`: the abilities become `(abilities OR add) AND NOT remove`
//!   ([`AbilityMask`], the stored 40 = strafe sideways and move backwards).
//! * `SBAEmotion` / `SBAShieldStatus`: the legged puppet's member is set and, for a positive
//!   `auto off` time, reset to normal / not shielded at that time ([`PuppetStatus`]); a puppet
//!   that is not legged (a fixed mount here) refuses.
//! * `CBACrouch`: the desired tempo becomes (0, -1, 0) ([`PuppetStatus::desired_tempo`]).
//! * `CBAStopMoving`: the puppet stands still for this tick.
//! * `CBAPlaySound`: with a scheme id, a [`SoundRequest`] for the app to drain
//!   ([`crate::entities::GameplayWorld::drain_sound_requests`]); the scheme sound takes no
//!   volume or pitch from the action (the explicit-sound branch is null in all 47 stored
//!   actions).
//! * `CBAThrowMacroEvent`: the named event is sent with the puppet as its object.
//! * `CBAThrowPickedTool`: asks for a throw of the item the puppet holds (T09-175,
//!   [`ActionRunner::take_picked_throw`], the world's `pick` module); it answers true whether or
//!   not an item is held, as the original does.
//! * `CBAStopUsingTactic`, `CBAReuseTactic`: empty the desired tactic and end a running tactic
//!   mover, or make the placed tactic the desired one again ([`crate::patrol`]).
//!
//! ## Latent behaviours
//!
//! `SBAAnimation`, `CBAWait`, `SBALocalMove`, `SBAList`, `SBAMelee` and `SBAShoot` start a generic behaviour: the brain
//! stops thinking until it ends ([`Tick::blocking`]), the puppet stands still unless the
//! behaviour lets it move, and when it ends the action timer restarts ([`Tick::finished`]: the
//! caller draws the next think delay, `behavior-generic-puppet.md` section 1 "End").
//!
//! * **Animation**: stops the puppet for the clip's length. The `.cb` id is a term of the model's
//!   animation scheme ([`crate::model_clips`], T09-090): the runner's [`crate::model_clips::ClipTable`]
//!   ([`ActionRunner::set_clips`], resolved at level load) draws the clip by weight and gives its
//!   real length, and [`ActionRunner::animation`] is that clip's name for the app to pose. A
//!   clip the model lacks is refused (the original reports "Can't find animation" and does not
//!   start). A runner with no table (the model could not be read, or a hand-built puppet) keeps
//!   the old stand-in: [`ANIMATION_STAND_IN_SECONDS`] and the id as it is.
//! * **Wait**: a time drawn uniformly in `[min, max]`; the puppet may move during it when
//!   `baw_bMoveDuringWait` is set.
//! * **Local move**: a fixed step at a heading and a forward ratio for `balm_fAutoOffTime`
//!   seconds, then `balm_fWaitAfterMove` standing still (`behavior-generic-puppet.md` section
//!   4). Refused unless the brain's mover reason is `MR_AREA` ([`ExecContext::mover_is_area`]).
//! * **Melee** and **shoot** ([`crate::attack_run`], T09-087): the swing lasts its animation and
//!   hurts at its `Melee blast` event; the series of shots waits for the foe to come near, stops or
//!   keeps walking by its draw, pauses, prepares, aims, shoots `n` times (each shot leaves at the
//!   `Shoot blast` event of its clip) and leaves, each phase for its own time. The blows and shots
//!   are queued as [`Executed`] records the think loop turns into attack events
//!   ([`ActionRunner::take_started`]).
//! * **List**: runs its members in order. A member whose validity term fails is skipped, a
//!   member that is refused is skipped, an instant member is followed by the next at once, a
//!   latent member that started pauses the walk until it ends, and the end of the list ends the
//!   list behaviour (section 3). The terms are tested against the situation that chose the list,
//!   not a rebuilt one. A melee or shot member is the same latent swing or series as a
//!   top-level one and the list waits for it. The weights of the members are not used.
//!
//! ## Not here
//!
//! `SBARunOverFoe` and `SBALeapOntoFoe` are [`crate::charge`]'s. The event moments that most
//! `SBAAnimation` and `CBAPlaySound` objects hang on (`Damage`, `FoeAssigned`) are raised by
//! [`crate::ai_moments`] (T09-079); these actions run unchanged from there.

use ss2_core::math::Quat;
use ss2_core::math::Vec3;
use ss2_format_cb::{ActionKind, LocalMoveAction};
use ss2_sim::EntityId;

use crate::action_select::{ActionRng, Situation, UnitRng};
use crate::ai::AttackKind;
use crate::ai::{AttackEvent, AttackGeometry, MoverReason};
use crate::attack_run::{self, Fire, MeleeRun, ShootRun};
use crate::brain::{self, ExecContext, Executed, PuppetBrain};
use crate::charge::{LeapRun, RunOverRun};
use crate::entities::PuppetRuntime;
use crate::foe::{Foe, Rank};
use crate::model_clips::{PickedClip, SharedClips};

/// Length of a scripted animation of a puppet whose model was not read (no [`crate::model_clips::ClipTable`]), seconds:
/// a stand-in (the same as [`crate::entities::KNOCK_OUT_GET_UP_SECONDS`], the spec's own "without
/// an animation" number). A puppet with a table plays the clip's real length.
pub const ANIMATION_STAND_IN_SECONDS: f32 = 1.0;

/// **Provisional** delay before a puppet that was told to lose its foe may acquire one again,
/// seconds. The original's foe manager looks again after its `CalculateSleepTime`
/// (`foe-manager-numbers.md` section 2.2: 0.1 s near, 1 s with no candidate, 5 s far); this
/// engine looks every tick, so a lost foe would be seen again at once without a delay.
pub const FOE_SEARCH_DELAY_SECONDS: f32 = 0.5;

/// How many sounds one puppet may have waiting for the app to drain (a puppet whose sounds nobody
/// drains must not grow without bound).
pub const MAX_PENDING_SOUNDS: usize = 16;

/// `CE_NORMAL`: the emotion a puppet has until an action sets another (`puppet-classes.md`).
pub const EMOTION_NORMAL: u32 = 1;
/// `CE_CHARGE`: what a run-over shows while it charges.
pub const EMOTION_CHARGE: u32 = 4;

/// `CSS_NOT_SHIELDED`.
pub const SHIELD_NONE: u32 = 0;

/// The abilities bits `balm_bDisableStrafing` removes: `MA_CANSTRAFEH` 8 and `MA_CANMOVEBACKWARD`
/// 32.
const STRAFING_BITS: u32 = 8 | 32;

/// What a local move that stands for less than this distance per tick counts as: no step at all
/// (`behavior-generic-puppet.md` section 4 step 4: a vector of 0.001 or less is zero).
const LOCAL_MOVE_MIN_RATIO: f32 = 0.001;
/// A way to the foe steeper than this (its vertical part) has no heading of its own.
const LOCAL_MOVE_STEEP: f32 = 0.99;

/// `(abilities OR or) AND and`: the net of every `CBAChangeMovingAbilities` the puppet ran, so
/// the result applies to whatever its own `.ep` abilities are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AbilityMask {
    or: u32,
    and: u32,
}

impl Default for AbilityMask {
    fn default() -> Self {
        Self { or: 0, and: !0 }
    }
}

impl AbilityMask {
    /// Fold one action in: `(a OR add) AND NOT remove`, then whatever came before.
    #[must_use]
    pub fn changed(self, add: u32, remove: u32) -> Self {
        Self {
            and: self.and & !remove,
            or: ((self.or & self.and) | add) & !remove,
        }
    }

    /// The abilities a puppet that started with `abilities` has now.
    #[must_use]
    pub fn apply(self, abilities: u32) -> u32 {
        (abilities | self.or) & self.and
    }
}

/// Members the actions set on a legged puppet (`puppet-legged-classes.md`: `en_ceCharacterEmotion`,
/// `en_cssShieldStatus` and their reset times, the desired velocity, the moving abilities). The
/// animation selector reads emotion, shield, the forced pose and the crouch
/// ([`PuppetStatus::crouching`]); the shield has no other effect in the original (damage is soaked
/// by the shield *tool*, T09-215).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PuppetStatus {
    /// `CE_FRIGHTENED` 0, `CE_NORMAL` 1, `CE_BRAVE` 2, `CE_ENRAGE` 3, `CE_CHARGE` 4.
    pub emotion: u32,
    /// The AI-clock time the emotion goes back to normal, `None` for never.
    pub emotion_reset_at: Option<f32>,
    /// `CSS_NOT_SHIELDED` 0, `CSS_SHIELDED` 1.
    pub shield: u32,
    /// The AI-clock time the shield goes off, `None` for never.
    pub shield_reset_at: Option<f32>,
    /// The net abilities change.
    pub abilities: AbilityMask,
    /// `SetDesiredTempo`'s velocity after `CBACrouch`: (0, -1, 0).
    pub desired_tempo: Option<[f32; 3]>,
    /// The pose a local move forces while it runs (`MovingAnimationPose` value).
    pub forced_pose: Option<u32>,
}

impl PuppetStatus {
    /// The puppet is in the crouch pose: its desired velocity points down (what `CBACrouch` sets,
    /// `behavior-generic-puppet.md` section 6; the movement step reads a downward desired
    /// velocity as the crouch, `puppet-legged-classes.md` section 3).
    #[must_use]
    pub fn crouching(&self) -> bool {
        self.desired_tempo
            .is_some_and(|v| v[1] < CROUCH_DOWNWARD_TEMPO)
    }
}

/// How far down (vertical component of the unit desired velocity) the desired velocity must point
/// for the crouch pose. The stored action sets -1, so the exact limit never matters in the data.
pub const CROUCH_DOWNWARD_TEMPO: f32 = -0.5;

impl Default for PuppetStatus {
    fn default() -> Self {
        Self {
            emotion: EMOTION_NORMAL,
            emotion_reset_at: None,
            shield: SHIELD_NONE,
            shield_reset_at: None,
            abilities: AbilityMask::default(),
            desired_tempo: None,
            forced_pose: None,
        }
    }
}

/// The foe manager's switches (`CBAFoeAssigning`, `CBAForcePlayerFoe`, `CBALoseFoe`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FoePolicy {
    /// `EnablePlayerFoes` / `DisablePlayerFoes`.
    pub allow_player: bool,
    /// `EnableNonPlayerFoes` / `DisableNonPlayerFoes`.
    pub allow_non_player: bool,
    /// No foe is acquired before this AI-clock time ([`FOE_SEARCH_DELAY_SECONDS`]).
    pub search_blocked_until: f32,
    /// The AI-clock time a forced foe (`CBAForcePlayerFoe` with a positive auto-off time) is
    /// given up again; `None` for never. The usual 60 s unseen rule
    /// ([`crate::ai::FOE_FORGET_TIME`]) applies to a forced foe as to any other.
    pub forced_until: Option<f32>,
}

impl Default for FoePolicy {
    fn default() -> Self {
        Self {
            allow_player: true,
            allow_non_player: true,
            search_blocked_until: 0.0,
            forced_until: None,
        }
    }
}

/// A scheme sound a puppet says (`SaySchemeSound`): the app plays the model's sound scheme entry
/// with this id at the puppet.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundRequest {
    /// The puppet that speaks.
    pub entity: EntityId,
    /// Where it stood when it spoke.
    pub position: Vec3,
    /// `bacs_idSoundInScheme` (`Sight`, `War`, `Wound`, `Taunt`).
    pub scheme_id: String,
    /// The speaker's parameter file (`.ep`), the key of the model whose sound scheme the id is
    /// looked up in; `None` for a puppet that stores none.
    pub params_path: Option<String>,
}

/// What an action changes on the puppet or the world, beyond the runner's own state: applied by
/// [`apply_effects`] with the whole puppet in hand.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum WorldEffect {
    /// `SBADie`: lethal damage.
    Die,
    /// `CBALoseFoe` (also the end of a forced foe's auto-off time).
    LoseFoe,
    /// `CBAForcePlayerFoe`: this player (an index into the player list) becomes the foe.
    ForceFoe {
        /// The closest player.
        player: usize,
        /// `bafpf_fhHostility`: how strongly (`crate::foe::Rank::from_hostility`).
        hostility: u32,
        /// `bafpf_fAutoOffTime`: seconds until the foe is lost again, `<= 0` for never.
        auto_off: f32,
    },
    /// `CBAThrowMacroEvent`: send this named event with the puppet as its object.
    MacroEvent(String),
    /// `CBAThrowPickedTool`: throw the held item (the throw description's id, may be empty).
    ThrowPicked(String),
    /// `CBAStopUsingTactic`: no tactic is wanted any more, and a running tactic mover ends.
    StopUsingTactic,
    /// `CBAReuseTactic`: the placed (default) tactic is wanted again.
    ReuseTactic,
}

/// What [`ActionRunner::tick`] says about this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    /// A generic behaviour is running: no think point this tick.
    pub blocking: bool,
    /// What the behaviour does to the puppet's movement.
    pub movement: Movement,
    /// The last behaviour ended this very tick: the action timer restarts (the caller draws the
    /// next think delay).
    pub finished: bool,
    /// A swing or a series of shots ended this tick: the behaviour may change foes.
    pub attack_ended: bool,
}

/// What the running behaviour lets the puppet do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Movement {
    /// The band's mover steers as usual.
    Free,
    /// The puppet stands still.
    Halt,
    /// The puppet stands still and turns all the way to its foe, past the angle it may look
    /// round without turning its body.
    FaceFoe,
    /// The mover the running series forces on the puppet (`sp_pmcCharacterMover`) steers in the
    /// band's place.
    Forced(crate::movers::MoverKind),
    /// The puppet moves by this much this tick, whatever the mover wants.
    Step {
        /// The step's displacement.
        by: Vec3,
        /// The action's `balm_bLookAhead`: face the way it steps, else look at the foe.
        look_ahead: bool,
    },
    /// A leap: the puppet moves by this much along the ground this tick whatever is in its way
    /// to turn it, and takes off with this vertical speed on the first one.
    Leap {
        /// The horizontal displacement.
        by: Vec3,
        /// The vertical take-off speed, metres per second.
        up: Option<f32>,
    },
    /// A flier flies at this point, up or down too: its air-attack mover ([`crate::air_pass`]) or its run-over.
    Fly {
        /// The point.
        to: Vec3,
        /// Metres per second, `None` for the speed its mover has.
        speed: Option<f32>,
    },
}

/// The generic behaviour that is running.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Latent {
    Animation {
        id: String,
        remaining: f32,
        /// The mover goes on steering while it plays (`baa_bMoveDuringAnimation`).
        #[serde(default)]
        move_during: bool,
        /// The one stop at its start is done.
        #[serde(default)]
        stopped: bool,
    },
    Wait {
        remaining: f32,
        move_during: bool,
    },
    /// A melee swing (`SBAMelee`, [`crate::attack_run`]).
    Melee(Box<MeleeRun>),
    /// A series of shots (`SBAShoot`).
    Shoot(Box<ShootRun>),
    /// A leap (`SBALeapOntoFoe`, [`crate::charge`]).
    Leap(Box<LeapRun>),
    /// A run-over (`SBARunOverFoe`).
    RunOver(Box<RunOverRun>),
    LocalMove(Box<LocalMove>),
    List {
        /// The list's action-table index.
        index: u32,
        /// The next member to start.
        next: usize,
        /// The situation that chose the list: the members' terms are tested against it.
        situation: Box<Situation>,
        child: Option<Box<Latent>>,
    },
}

/// A scripted step (`behavior-generic-puppet.md` section 4).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct LocalMove {
    /// Unit direction of the step, horizontal.
    direction: Vec3,
    /// Metres per second.
    speed: f32,
    wait_before: f32,
    walk: f32,
    wait_after: f32,
    saved_abilities: Option<AbilityMask>,
    /// `balm_bLookAhead`.
    look_ahead: bool,
}

/// How a started action ended up.
enum Started {
    /// Refused: `Execute` answered false.
    Refused,
    /// Done at once.
    Instant,
    /// A generic behaviour now runs.
    Latent(Latent),
}

/// How the clip of [`ActionRunner::animation`] is played (T09-276).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ClipPlay {
    /// Changes each time the clip starts again (the next shot of a series, the same action once
    /// more).
    pub serial: u64,
    /// Times its own speed; below 0 it plays backwards.
    pub speed: f32,
    pub looping: bool,
    /// It starts at once, with no cross-fade from what was shown before (T09-849).
    pub snap: bool,
}

impl Default for ClipPlay {
    fn default() -> Self {
        Self {
            serial: 0,
            speed: 1.0,
            looping: false,
            snap: false,
        }
    }
}

/// One puppet's action execution state (module docs). Lives in
/// [`crate::entities::PuppetRuntime::actions`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ActionRunner {
    /// Members the actions set.
    pub status: PuppetStatus,
    /// The foe manager's switches.
    pub foe: FoePolicy,
    latent: Option<Latent>,
    /// Behaviours started so far.
    starts: u32,
    /// A level script's `AttackShoot` waiting for the next tick: the attack and the shots.
    ordered: Option<(String, i32)>,
    /// The running series is a script's: no behaviour ends with it, so it draws no change of foe.
    from_script: bool,
    rng: ActionRng,
    /// The behaviour's animation ids resolved for the puppet's model (module docs).
    clips: Option<SharedClips>,
    halt_now: bool,
    /// An attack behaviour ended since the last tick.
    attack_ended: bool,
    started: Vec<Executed>,
    effects: Vec<WorldEffect>,
    sounds: Vec<SoundRequest>,
    /// A `CBAThrowPickedTool` since the last [`Self::take_picked_throw`]: its description id.
    picked_throw: Option<String>,
    /// The shots its series spent since the last [`Self::take_ammo_use`] (T09-246).
    ammo_use: attack_run::AmmoUse,
    /// T09-259: the attack the puppet ran last, while it is one with melee blasts
    /// ([`Self::last_melee`]).
    last_melee: Option<String>,
    /// The shooting blasts of every series so far, which picks the next shoot animation.
    blasts_fired: usize,
}

impl Default for ActionRunner {
    fn default() -> Self {
        Self::for_key(0)
    }
}

impl ActionRunner {
    /// A runner whose waits draw from the stream of `key` (the puppet's entity id).
    #[must_use]
    pub fn for_key(key: u64) -> Self {
        Self {
            status: PuppetStatus::default(),
            foe: FoePolicy::default(),
            latent: None,
            starts: 0,
            ordered: None,
            from_script: false,
            rng: ActionRng::for_key(key ^ 0x7F4A_7C15_B5AD_4ECE),
            clips: None,
            halt_now: false,
            attack_ended: false,
            started: Vec::new(),
            effects: Vec::new(),
            sounds: Vec::new(),
            picked_throw: None,
            ammo_use: attack_run::AmmoUse::default(),
            last_melee: None,
            blasts_fired: 0,
        }
    }

    /// Give the runner the behaviour's animation ids resolved for the puppet's model.
    pub fn set_clips(&mut self, clips: Option<SharedClips>) {
        self.clips = clips;
    }

    /// The clips of the puppet's model.
    #[cfg(test)]
    pub(crate) fn clip_table(&self) -> Option<&SharedClips> {
        self.clips.as_ref()
    }

    /// A clip of the animation `term` for this puppet's model, and the model's blend time: what
    /// a swing a script orders plays.
    pub(crate) fn swing_clip(&mut self, term: &str) -> Option<(PickedClip, f32)> {
        let table = self.clips.clone()?;
        let rng = &mut self.rng;
        let picked = table.pick(term, || rng.next_unit())?;
        Some((picked, table.lerp()))
    }

    /// The attack whose blast list a clip's `Melee blast` events are looked up in when no
    /// running attack plays the clip (`docs/re/puppet-attacks.md` section 7 step 2): the melee
    /// attack swung last. A melee attack's id stays after its swing; a series of shots, a leap
    /// and a run-over leave none (the shots and the run-over clear it when they end, the leap's
    /// id is in neither list).
    #[must_use]
    pub fn last_melee(&self) -> Option<&str> {
        self.last_melee.as_deref()
    }

    /// Note the melee attack a swing was started with.
    pub(crate) fn set_last_melee(&mut self, id: &str) {
        self.last_melee = Some(id.to_string());
    }

    /// The clip a running plain animation behaviour plays (not an attack's: that lands its own
    /// blows).
    #[must_use]
    pub(crate) fn plain_animation(&self) -> Option<&str> {
        fn find(l: &Latent) -> Option<&str> {
            match l {
                Latent::Animation { id, .. } => Some(id),
                Latent::List { child, .. } => child.as_deref().and_then(find),
                _ => None,
            }
        }
        self.latent.as_ref().and_then(find)
    }

    /// The events of the clip [`Self::animation`] names; empty without one.
    pub(crate) fn animation_events(&self) -> &[crate::model_clips::BlastEvent] {
        self.animation().map_or(&[], |name| self.events_named(name))
    }

    /// The events of the clip `name` of the puppet's model; empty for one it has not.
    pub(crate) fn events_named(&self, name: &str) -> &[crate::model_clips::BlastEvent] {
        self.clips.as_ref().map_or(&[], |c| c.events_of(name))
    }

    /// The clips resolved for the puppet's model, when they are.
    pub(crate) fn table(&self) -> Option<&SharedClips> {
        self.clips.as_ref()
    }

    /// The clip called `clip` among those resolved for the puppet's model, and the blend time.
    pub(crate) fn clip_called(&self, clip: &str) -> Option<(PickedClip, f32)> {
        let table = self.clips.as_ref()?;
        Some((table.clip_called(clip)?, table.lerp()))
    }

    /// Whether a generic behaviour is running.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.latent.is_some()
    }

    /// Whether an attack is running: a swing, a series of shots, a leap or a run-over, on its
    /// own or as a member of a list (what a spawn source finishes first, T09-114).
    #[must_use]
    pub fn is_attacking(&self) -> bool {
        fn attack(l: &Latent) -> bool {
            match l {
                Latent::Melee(_) | Latent::Shoot(_) | Latent::Leap(_) | Latent::RunOver(_) => true,
                Latent::List { child, .. } => child.as_deref().is_some_and(attack),
                _ => false,
            }
        }
        self.latent.as_ref().is_some_and(attack)
    }

    /// The scheme id of the animation playing now, if one is.
    #[must_use]
    pub fn animation(&self) -> Option<&str> {
        fn find(l: &Latent) -> Option<&str> {
            match l {
                Latent::Animation { id, .. } => Some(id),
                Latent::Melee(m) => m.clip(),
                Latent::Shoot(s) => s.clip(),
                Latent::Leap(l) => l.clip(),
                Latent::RunOver(r) => r.clip(),
                Latent::List { child, .. } => child.as_deref().and_then(find),
                _ => None,
            }
        }
        self.latent.as_ref().and_then(find)
    }

    /// The way the running leap carries the puppet ([`LeapRun::way`]).
    #[must_use]
    pub(crate) fn leap_way(&self) -> Option<Vec3> {
        fn find(l: &Latent) -> Option<Vec3> {
            match l {
                Latent::Leap(l) => l.way(),
                Latent::List { child, .. } => child.as_deref().and_then(find),
                _ => None,
            }
        }
        self.latent.as_ref().and_then(find)
    }

    /// How far the running shot series raises the puppet's aim, radians up (T09-823,
    /// [`ShootRun::added_pitch`]).
    #[must_use]
    pub fn added_pitch(&self) -> f32 {
        fn find(l: &Latent) -> Option<f32> {
            match l {
                Latent::Shoot(s) => Some(s.added_pitch()),
                Latent::List { child, .. } => child.as_deref().and_then(find),
                _ => None,
            }
        }
        self.latent.as_ref().and_then(find).unwrap_or(0.0)
    }

    /// How that animation is played.
    #[must_use]
    pub fn animation_play(&self) -> ClipPlay {
        fn find(l: &Latent) -> Option<ClipPlay> {
            match l {
                Latent::Shoot(s) => Some(s.clip_play()),
                Latent::List { child, .. } => child.as_deref().and_then(find),
                _ => None,
            }
        }
        let play = self.latent.as_ref().and_then(find).unwrap_or_default();
        ClipPlay {
            serial: (u64::from(self.starts) << 32) | play.serial,
            ..play
        }
    }

    /// A level script orders `shots` shots of the shooting process `attack` (empty: the puppet's
    /// first one). The series takes the place of whatever is running at the next tick
    /// (`docs/re/puppet-attacks.md` section 3).
    pub fn order_shot(&mut self, attack: &str, shots: i32) {
        self.ordered = Some((attack.to_string(), shots));
    }

    /// The series of an ordered attack; the puppet's mover goes on steering unless the process
    /// says it must stop.
    fn ordered_series(
        &mut self,
        brain: &PuppetBrain,
        attack: &str,
        shots: i32,
        ctx: &ExecContext,
    ) -> Option<ShootRun> {
        let id = if attack.is_empty() {
            brain.attacks.shoot.first()?.0.as_str()
        } else {
            attack
        };
        let draw = attack_run::ShootDraw {
            count: shots.max(1),
            stop: false,
        };
        ShootRun::start(
            brain.attacks.shoot_named(id)?,
            brain.attacks.series_named(id),
            self.clips.as_ref(),
            draw,
            ctx,
        )
    }

    /// Start the action at `index` (a class [`handles`] accepts) the way the selection does:
    /// `Some(Executed::Handled)` when it started, `None` when it was refused.
    pub fn start(
        &mut self,
        brain: &PuppetBrain,
        index: u32,
        ctx: &ExecContext,
        situation: &Situation,
    ) -> Option<Executed> {
        match self.run_one(brain, index, ctx, situation) {
            Started::Refused => None,
            Started::Instant => Some(Executed::Handled),
            Started::Latent(l) => {
                self.latent = Some(l);
                self.from_script = false;
                self.starts = self.starts.wrapping_add(1);
                Some(Executed::Handled)
            }
        }
    }

    /// Advance the running behaviour by `dt` (module docs). Also ends the emotion, the shield and
    /// a forced foe whose time is up. Call once per puppet per tick, before the think point.
    pub fn tick(&mut self, brain: Option<&PuppetBrain>, ctx: &ExecContext, dt: f32) -> Tick {
        let now = ctx.now;
        if self.status.emotion_reset_at.is_some_and(|t| now >= t) {
            self.status.emotion = EMOTION_NORMAL;
            self.status.emotion_reset_at = None;
        }
        if self.status.shield_reset_at.is_some_and(|t| now >= t) {
            self.status.shield = SHIELD_NONE;
            self.status.shield_reset_at = None;
        }
        if let Some(until) = self.foe.forced_until
            && now >= until
        {
            self.foe.forced_until = None;
            self.effects.push(WorldEffect::LoseFoe);
        }
        if let Some((attack, shots)) = self.ordered.take()
            && let Some(brain) = brain
            && let Some(run) = self.ordered_series(brain, &attack, shots, ctx)
        {
            self.interrupt();
            self.last_melee = None;
            self.latent = Some(Latent::Shoot(Box::new(run)));
            self.from_script = true;
            self.starts = self.starts.wrapping_add(1);
        }
        let mut movement = if std::mem::take(&mut self.halt_now) {
            Movement::Halt
        } else {
            Movement::Free
        };
        let Some(node) = self.latent.take() else {
            return Tick {
                blocking: false,
                movement,
                finished: false,
                attack_ended: false,
            };
        };
        let (step, remaining) = match brain {
            Some(brain) => self.advance(node, brain, ctx, dt),
            None => (Movement::Free, None),
        };
        if step != Movement::Free {
            movement = step;
        }
        let finished = remaining.is_none();
        self.latent = remaining;
        Tick {
            blocking: self.latent.is_some(),
            movement,
            finished,
            attack_ended: std::mem::take(&mut self.attack_ended),
        }
    }

    /// The melee blows, shots and state changes list members started since the last call.
    pub fn take_started(&mut self) -> Vec<Executed> {
        std::mem::take(&mut self.started)
    }

    /// The shots the shooting series spent of the puppet's shot counts since the last call (T09-246).
    pub fn take_ammo_use(&mut self) -> attack_run::AmmoUse {
        std::mem::take(&mut self.ammo_use)
    }

    /// The world effects actions raised since the last call.
    pub fn take_effects(&mut self) -> Vec<WorldEffect> {
        std::mem::take(&mut self.effects)
    }

    /// Say a sound a level script asked for (`PlaySchemeSound`), with the behaviours' own.
    pub fn say(&mut self, request: SoundRequest) {
        self.sounds.push(request);
    }

    /// A throw of the held item is wanted (a brain's `CBAThrowPickedTool`): its description id.
    pub fn request_picked_throw(&mut self, id: String) {
        self.picked_throw = Some(id);
    }

    /// The throw of a held item a brain asked for since the last call (its throw description id,
    /// possibly empty).
    pub fn take_picked_throw(&mut self) -> Option<String> {
        self.picked_throw.take()
    }

    /// The sounds said since the last call.
    pub fn take_sounds(&mut self) -> Vec<SoundRequest> {
        std::mem::take(&mut self.sounds)
    }

    /// A knock-out (or anything else that cancels the brain's behaviour) drops the running
    /// generic behaviour.
    pub fn interrupt(&mut self) {
        match self.latent.take() {
            Some(Latent::LocalMove(m)) => self.end_local_move(&m),
            Some(latent) => self.end_charge(&latent),
            None => {}
        }
        self.latent = None;
        self.ordered = None;
    }

    /// Give the sounds said so far the speaker's entity, place and parameter file.
    pub fn stamp_sounds(&mut self, entity: EntityId, position: Vec3, params_path: Option<&str>) {
        for s in &mut self.sounds {
            if s.entity == EntityId::NULL {
                s.entity = entity;
                s.position = position;
                s.params_path = params_path.map(str::to_owned);
            }
        }
    }

    // ---- one action ------------------------------------------------------------------------

    fn run_one(
        &mut self,
        brain: &PuppetBrain,
        index: u32,
        ctx: &ExecContext,
        situation: &Situation,
    ) -> Started {
        let started = self.start_one(brain, index, ctx, situation);
        #[cfg(test)]
        watch::note(brain.def.action(index), &started);
        started
    }

    fn start_one(
        &mut self,
        brain: &PuppetBrain,
        index: u32,
        ctx: &ExecContext,
        situation: &Situation,
    ) -> Started {
        let Some(kind) = brain.def.action(index) else {
            return Started::Refused;
        };
        match kind {
            ActionKind::NoAction => Started::Instant,
            ActionKind::StopUsingTactic => {
                self.effects.push(WorldEffect::StopUsingTactic);
                Started::Instant
            }
            ActionKind::ReuseTactic => {
                self.effects.push(WorldEffect::ReuseTactic);
                Started::Instant
            }
            ActionKind::ThrowPickedTool { id } => {
                self.effects.push(WorldEffect::ThrowPicked(id.clone()));
                Started::Instant
            }
            ActionKind::PassOn => Started::Refused,
            ActionKind::ChangeState { .. } => self.run_basic(brain, index, ctx),
            ActionKind::Melee { id } => {
                let Some(attack) = brain.attacks.melee_named(id) else {
                    return Started::Refused;
                };
                let swing = brain.attacks.swing_named(id);
                match MeleeRun::start(attack, swing, self.clips.as_ref(), &mut self.rng, ctx) {
                    Some(run) => {
                        self.set_last_melee(id);
                        Started::Latent(Latent::Melee(Box::new(run)))
                    }
                    None => Started::Refused,
                }
            }
            ActionKind::Shoot(action) => {
                let Some(process) = brain.attacks.shoot_named(&action.id) else {
                    return Started::Refused;
                };
                let series = brain.attacks.series_named(&action.id);
                // `CBAShoot::Execute` draws before the behaviour is asked to start.
                let draw = attack_run::draw_shoot(
                    action,
                    situation.distance_ratio,
                    situation.area_ratio,
                    &mut self.rng,
                );
                match ShootRun::start(process, series, self.clips.as_ref(), draw, ctx) {
                    Some(run) => {
                        self.last_melee = None;
                        Started::Latent(Latent::Shoot(Box::new(run)))
                    }
                    None => Started::Refused,
                }
            }
            ActionKind::LeapOntoFoe { id } => {
                let run = brain
                    .attacks
                    .leap_named(id)
                    .filter(|_| ctx.legged && !ctx.airborne)
                    .and_then(|record| LeapRun::start(record, ctx));
                match run {
                    Some(run) => {
                        self.last_melee = None;
                        Started::Latent(Latent::Leap(Box::new(run)))
                    }
                    None => Started::Refused,
                }
            }
            ActionKind::RunOverFoe { id, .. } => {
                let emotion = self.status.emotion;
                let rng = &mut self.rng;
                let run = brain
                    .attacks
                    .run_over_named(id)
                    .filter(|_| ctx.legged)
                    .and_then(|record| RunOverRun::start(record, emotion, ctx, rng));
                match run {
                    Some(run) => {
                        self.last_melee = None;
                        Started::Latent(Latent::RunOver(Box::new(run)))
                    }
                    None => Started::Refused,
                }
            }
            ActionKind::Animation { id, move_during } => {
                if id.is_empty() {
                    return Started::Refused;
                }
                match &self.clips {
                    None => Started::Latent(Latent::Animation {
                        id: id.clone(),
                        remaining: ANIMATION_STAND_IN_SECONDS,
                        move_during: *move_during,
                        stopped: false,
                    }),
                    Some(table) => {
                        let rng = &mut self.rng;
                        match table.pick(id, || rng.next_unit()) {
                            Some(picked) => Started::Latent(Latent::Animation {
                                id: picked.clip,
                                remaining: picked.seconds,
                                move_during: *move_during,
                                stopped: false,
                            }),
                            None => Started::Refused,
                        }
                    }
                }
            }
            ActionKind::Wait {
                move_during,
                min_period,
                max_period,
            } => {
                let u = self.rng.next_unit();
                Started::Latent(Latent::Wait {
                    remaining: (max_period - min_period).mul_add(u, *min_period).max(0.0),
                    move_during: *move_during,
                })
            }
            ActionKind::List { .. } => {
                let mut list = Latent::List {
                    index,
                    next: 0,
                    situation: Box::new(situation.clone()),
                    child: None,
                };
                if self.start_next(&mut list, brain, ctx) {
                    Started::Latent(list)
                } else {
                    Started::Instant
                }
            }
            ActionKind::LocalMove(m) => self.local_move(m, ctx),
            ActionKind::PlaySound { id, .. } => {
                if !id.is_empty() && self.sounds.len() < MAX_PENDING_SOUNDS {
                    self.sounds.push(SoundRequest {
                        entity: EntityId::NULL,
                        position: Vec3::ZERO,
                        scheme_id: id.clone(),
                        params_path: None,
                    });
                }
                Started::Instant
            }
            ActionKind::Die => {
                self.effects.push(WorldEffect::Die);
                Started::Instant
            }
            ActionKind::Crouch => {
                self.status.desired_tempo = Some([0.0, -1.0, 0.0]);
                Started::Instant
            }
            ActionKind::StopMoving => {
                self.halt_now = true;
                Started::Instant
            }
            ActionKind::ChangeMovingAbilities { to_add, to_remove } => {
                self.status.abilities = self.status.abilities.changed(*to_add, *to_remove);
                Started::Instant
            }
            ActionKind::Emotion {
                emotion,
                auto_off_time,
            } => {
                if !ctx.legged {
                    return Started::Refused;
                }
                self.status.emotion = *emotion;
                if *auto_off_time > 0.0 {
                    self.status.emotion_reset_at = Some(ctx.now + auto_off_time);
                }
                Started::Instant
            }
            ActionKind::ShieldStatus {
                status,
                auto_off_time,
            } => {
                if !ctx.legged {
                    return Started::Refused;
                }
                self.status.shield = *status;
                if *auto_off_time > 0.0 {
                    self.status.shield_reset_at = Some(ctx.now + auto_off_time);
                }
                Started::Instant
            }
            ActionKind::ThrowMacroEvent { event } => {
                self.effects.push(WorldEffect::MacroEvent(event.clone()));
                Started::Instant
            }
            ActionKind::PlayerAssigning {
                allow_player,
                allow_non_player,
            } => {
                self.foe.allow_player = *allow_player;
                self.foe.allow_non_player = *allow_non_player;
                Started::Instant
            }
            ActionKind::LoseFoe => {
                self.effects.push(WorldEffect::LoseFoe);
                Started::Instant
            }
            ActionKind::ForcePlayerFoe {
                hostility,
                auto_off_time,
            } => match ctx.closest_player {
                Some(player) => {
                    self.effects.push(WorldEffect::ForceFoe {
                        player,
                        hostility: *hostility,
                        auto_off: *auto_off_time,
                    });
                    Started::Instant
                }
                None => Started::Refused,
            },
            ActionKind::Unknown { .. } => Started::Refused,
        }
    }

    /// A list member that is a state change: the same answer the selection gets
    /// ([`brain::execute`]), queued for the caller.
    fn run_basic(&mut self, brain: &PuppetBrain, index: u32, ctx: &ExecContext) -> Started {
        let Some(executed) = brain::execute(brain, index, ctx) else {
            return Started::Refused;
        };
        self.started.push(executed);
        Started::Instant
    }

    /// What a swing or a series did to the world: queued for the think loop.
    fn record(&mut self, fires: Vec<Fire>) {
        for fire in fires {
            self.started.push(match fire {
                Fire::Melee { damage, blow } => Executed::Melee { damage, blow },
                Fire::Touch { damage, by, blow } => Executed::Touch { damage, by, blow },
                Fire::Shoot {
                    projectile,
                    blast_count,
                    aim,
                } => Executed::Shoot {
                    projectile: Some(projectile),
                    blast_count,
                    aim,
                },
                Fire::Bullets { shot, aim } => Executed::Bullets { shot, aim },
            });
        }
    }

    fn local_move(&mut self, m: &LocalMoveAction, ctx: &ExecContext) -> Started {
        if !ctx.mover_is_area {
            return Started::Refused;
        }
        // The way to the foe's own place, its height included; else the puppet's facing.
        let base = ctx
            .foe_direction
            .filter(|d| d.length_squared() > 1e-8)
            .map_or(ctx.forward, |flat| {
                ctx.foe_point
                    .and_then(|foe| (foe - ctx.position).try_normalize())
                    .unwrap_or(flat)
            });
        // Heading 0 is straight along -Z and positive turns towards -X; the action's heading
        // turns about the up axis of the frame pitched to the foe
        // (`behavior-generic-puppet.md` section 4 step 3).
        let yaw = if base.y.abs() > LOCAL_MOVE_STEEP {
            0.0
        } else {
            f32::atan2(-base.x, -base.z)
        };
        let pitch = base.y.clamp(-1.0, 1.0).asin();
        let (turn_sin, turn_cos) = m.heading.to_radians().sin_cos();
        let forward = Quat::from_rotation_y(yaw)
            * Quat::from_rotation_x(pitch)
            * Vec3::new(-turn_sin, 0.0, -turn_cos);
        let v = forward * m.forward_velocity_ratio + Vec3::Y * m.up_velocity_ratio;
        let length = v.length();
        let ratio = length.min(m.velocity_ratio_clamp);
        let (direction, speed) = if ratio > LOCAL_MOVE_MIN_RATIO && length > 0.0 {
            // A walker goes over the ground towards the goal point, which lies the step's
            // full-speed distance along `v`: a pitched way ends nearer.
            let flat = Vec3::new(v.x, 0.0, v.z) / length;
            let reach = flat.length();
            (
                flat.normalize_or_zero(),
                ctx.nominal_speed * ratio.min(reach),
            )
        } else {
            (Vec3::ZERO, 0.0)
        };
        if m.force_pose {
            self.status.forced_pose = Some(m.pose);
        }
        let saved_abilities = m.disable_strafing.then_some(self.status.abilities);
        if m.disable_strafing {
            self.status.abilities = self.status.abilities.changed(0, STRAFING_BITS);
        }
        Started::Latent(Latent::LocalMove(Box::new(LocalMove {
            direction,
            speed,
            wait_before: m.wait_before_move.max(0.0),
            walk: m.auto_off_time.max(0.0),
            wait_after: m.wait_after_move.max(0.0),
            saved_abilities,
            look_ahead: m.look_ahead,
        })))
    }

    // ---- latent behaviours ---------------------------------------------------------------------

    /// Start list members until one is latent (`true`: it is the list's new child) or the
    /// members run out (`false`: the list is over).
    fn start_next(&mut self, list: &mut Latent, brain: &PuppetBrain, ctx: &ExecContext) -> bool {
        let Latent::List {
            index,
            next,
            situation,
            child,
        } = list
        else {
            return false;
        };
        let Some(entries) = brain.def.list(*index) else {
            return false;
        };
        let situation: &Situation = situation;
        while let Some(entry) = entries.get(*next) {
            *next += 1;
            if let Some(term) = &entry.term
                && !term.holds(situation)
            {
                continue;
            }
            match self.run_one(brain, entry.action, ctx, situation) {
                Started::Refused | Started::Instant => {}
                Started::Latent(l) => {
                    *child = Some(Box::new(l));
                    return true;
                }
            }
        }
        false
    }

    /// Advance `node` by `dt`: what it does to the movement this tick and what is left of it
    /// (`None`: it ended).
    fn advance(
        &mut self,
        node: Latent,
        brain: &PuppetBrain,
        ctx: &ExecContext,
        dt: f32,
    ) -> (Movement, Option<Latent>) {
        match node {
            Latent::Animation {
                id,
                remaining,
                move_during,
                stopped,
            } => {
                let remaining = remaining - dt;
                // The puppet stops once; a moving animation's mover then steers it again.
                (
                    if move_during && stopped {
                        Movement::Free
                    } else {
                        Movement::Halt
                    },
                    (remaining > 0.0).then_some(Latent::Animation {
                        id,
                        remaining,
                        move_during,
                        stopped: true,
                    }),
                )
            }
            Latent::Wait {
                remaining,
                move_during,
            } => {
                let remaining = remaining - dt;
                (
                    if move_during {
                        Movement::Free
                    } else {
                        Movement::Halt
                    },
                    (remaining > 0.0).then_some(Latent::Wait {
                        remaining,
                        move_during,
                    }),
                )
            }
            Latent::Melee(mut run) => {
                let step = run.advance(dt, ctx);
                self.record(step.fires);
                self.attack_ended |= step.done;
                (Movement::Halt, (!step.done).then_some(Latent::Melee(run)))
            }
            Latent::Shoot(mut run) => {
                run.count_blasts_from(self.blasts_fired);
                let step = run.advance(dt, ctx);
                self.blasts_fired = run.blasts_fired();
                self.ammo_use.add(run.take_ammo_use());
                self.record(step.fires);
                self.attack_ended |= step.done && !self.from_script;
                let air = run.air_goal(ctx).filter(|_| !step.done);
                (
                    match (step.halt, air, step.forced_mover) {
                        (true, ..) => Movement::Halt,
                        (false, Some(to), _) => Movement::Fly { to, speed: None },
                        (false, None, Some(mover)) => Movement::Forced(mover),
                        (false, None, None) => Movement::Free,
                    },
                    (!step.done).then_some(Latent::Shoot(run)),
                )
            }
            Latent::Leap(mut run) => {
                let step = run.advance(dt, ctx, self.clips.as_ref(), &mut self.rng);
                self.record(step.fires);
                self.attack_ended |= step.done;
                (step.movement, (!step.done).then_some(Latent::Leap(run)))
            }
            Latent::RunOver(mut run) => {
                let step = run.advance(dt, ctx, self.clips.as_ref(), &mut self.rng);
                self.record(step.fires);
                self.attack_ended |= step.done;
                self.status.emotion = if run.charging() && !step.done {
                    EMOTION_CHARGE
                } else {
                    run.saved_emotion
                };
                (step.movement, (!step.done).then_some(Latent::RunOver(run)))
            }
            Latent::LocalMove(mut m) => {
                let movement = if m.wait_before > 0.0 {
                    m.wait_before -= dt;
                    Movement::Halt
                } else if m.walk > 0.0 {
                    let spent = dt.min(m.walk);
                    m.walk -= dt;
                    Movement::Step {
                        by: m.direction * (m.speed * spent),
                        look_ahead: m.look_ahead,
                    }
                } else {
                    // The move is over before its wait (`OnLocalMoveFinished`): the pose and the
                    // abilities come back now.
                    self.end_local_move(&m);
                    m.wait_after -= dt;
                    Movement::Halt
                };
                if m.wait_before <= 0.0 && m.walk <= 0.0 && m.wait_after <= 0.0 {
                    self.end_local_move(&m);
                    (movement, None)
                } else {
                    (movement, Some(Latent::LocalMove(m)))
                }
            }
            Latent::List {
                index,
                next,
                situation,
                child,
            } => {
                let mut movement = Movement::Free;
                let mut list = Latent::List {
                    index,
                    next,
                    situation,
                    child: None,
                };
                if let Some(child) = child {
                    // A member's end is the list's to hear, not a cue to change foes
                    // (`OnThisBehaviorFinished` draws for a parentless behaviour only).
                    let ended = self.attack_ended;
                    let (m, rest) = self.advance(*child, brain, ctx, dt);
                    self.attack_ended = ended;
                    movement = m;
                    if let Some(rest) = rest {
                        if let Latent::List { child, .. } = &mut list {
                            *child = Some(Box::new(rest));
                        }
                        return (movement, Some(list));
                    }
                }
                // The child ended (or the list had none yet): the next member starts now.
                if self.start_next(&mut list, brain, ctx) {
                    (movement, Some(list))
                } else {
                    (movement, None)
                }
            }
        }
    }

    /// Give back what an interrupted run-over borrowed, alone or inside a list.
    fn end_charge(&mut self, latent: &Latent) {
        match latent {
            Latent::RunOver(run) => self.status.emotion = run.saved_emotion,
            Latent::List {
                child: Some(child), ..
            } => self.end_charge(child),
            _ => {}
        }
    }

    fn end_local_move(&mut self, m: &LocalMove) {
        self.status.forced_pose = None;
        if let Some(saved) = m.saved_abilities {
            self.status.abilities = saved;
        }
    }
}

/// Apply what the actions of this tick did that needs the whole puppet: death, foe changes, the
/// sounds' place. Returns the macro events to send with the puppet as their object.
#[must_use]
pub fn apply_effects(
    puppet: &mut PuppetRuntime,
    player_positions: &[Vec3],
    now: f32,
) -> Vec<String> {
    puppet.actions.stamp_sounds(
        puppet.entity,
        puppet.position,
        // `model_params`, which would borrow all of the puppet.
        (puppet.own_model_params.as_deref()).or(puppet.params_path.as_deref()),
    );
    let mut events = Vec::new();
    for effect in puppet.actions.take_effects() {
        match effect {
            // `SBADie` is the same lethal hit as a patrol's `Die`: the level's registered boss
            // ignores it (`behavior-marker-movers.md` 2.4a).
            WorldEffect::Die if puppet.script.boss => {}
            WorldEffect::Die => {
                puppet.health = 0.0;
                // Lethal damage of the kill amount: it counts for the explosion threshold.
                puppet.accumulated_damage = crate::entities::KILL_ACCUMULATED_DAMAGE;
                puppet.alive = false;
            }
            WorldEffect::LoseFoe => {
                puppet.blackboard.forget();
                puppet.actions.foe.forced_until = None;
                puppet.actions.foe.search_blocked_until = now + FOE_SEARCH_DELAY_SECONDS;
            }
            WorldEffect::ForceFoe {
                player,
                hostility,
                auto_off,
            } => {
                // `AssignFoe` like any other: a low hostility does not displace a foe, and with
                // none it waits the reaction delay. **Stand-in**: the delay is not scaled by the
                // difficulty, and a foe that waited is given no auto-off time.
                let rank = Rank::from_hostility(hostility);
                let foe = Foe::Player(player);
                let held = puppet.blackboard.foe;
                let raised = held == Some(foe) && rank > puppet.foes.rank;
                let request = crate::foe::Request {
                    foe,
                    rank,
                    evil: puppet.alignment == crate::entities::Alignment::Evil,
                    allow_player: puppet.actions.foe.allow_player,
                    allow_non_player: puppet.actions.foe.allow_non_player,
                    now,
                    delay: crate::foe::reaction_delay(
                        puppet.brain.as_ref().map(|b| b.def.initial_reaction_period),
                        1.0,
                    ),
                };
                let taken = puppet.foes.assign(held, request);
                if !taken && !raised {
                    continue;
                }
                if taken {
                    let board = &mut puppet.blackboard;
                    board.mover_started = now;
                    board.foe = Some(foe);
                    if let Some(at) = player_positions.get(player) {
                        board.foe_last_seen = *at;
                    }
                    board.foe_seen_on_last_test = true;
                    board.last_seen_at = now;
                }
                puppet.actions.foe.forced_until = (auto_off > 0.0).then_some(now + auto_off);
            }
            WorldEffect::MacroEvent(name) => events.push(name),
            WorldEffect::ThrowPicked(id) => puppet.actions.request_picked_throw(id),
            WorldEffect::StopUsingTactic => {
                puppet.patrol.stop_using_tactic();
                if puppet.blackboard.mover_reason == MoverReason::Tactic {
                    puppet.blackboard.release_mover();
                }
            }
            WorldEffect::ReuseTactic => puppet.patrol.reuse_tactic(),
        }
    }
    events
}

/// The attack events, state changes and world effects a puppet's actions produced since the
/// think point started (call once per puppet per tick after it): fires the list members'
/// blows and shots, asks for the state changes and applies [`apply_effects`], and returns the macro
/// events to send. Dead puppets are the caller's to notice (`puppet.alive`).
pub fn finish_tick(
    puppet: &mut PuppetRuntime,
    player_positions: &[Vec3],
    now: f32,
    events: &mut Vec<AttackEvent>,
) -> Vec<String> {
    let started = puppet.actions.take_started();
    events.extend(attack_events(puppet.entity, &started));
    for e in &started {
        if let Executed::ChangeState(state) = *e {
            // `SetDesiredState`: the next think point switches (`crate::ai_moments`).
            puppet.moments.request_state(state);
        }
    }
    apply_effects(puppet, player_positions, now)
}

/// Whether [`ActionRunner`] runs this action class (the others are the state change
/// [`brain::execute`] answers itself, and the classes that stay refused).
#[must_use]
pub fn handles(kind: &ActionKind) -> bool {
    !matches!(
        kind,
        ActionKind::ChangeState { .. } | ActionKind::Unknown { .. }
    )
}

/// The attack events the melee blows and shots a list started this tick fire.
#[must_use]
pub fn attack_events(attacker: EntityId, started: &[Executed]) -> Vec<AttackEvent> {
    started
        .iter()
        .filter_map(|e| match *e {
            Executed::Melee { damage, blow } => Some(AttackEvent {
                attacker,
                kind: AttackKind::Melee { damage },
                geometry: AttackGeometry::Blow(blow),
            }),
            Executed::Touch { damage, by, blow } => Some(AttackEvent {
                attacker,
                kind: AttackKind::Melee { damage },
                geometry: AttackGeometry::Touch { by, blow },
            }),
            Executed::Shoot {
                projectile: Some(projectile),
                blast_count,
                aim,
            } => Some(AttackEvent {
                attacker,
                kind: AttackKind::Shoot {
                    projectile,
                    blast_count,
                },
                geometry: AttackGeometry::Shot(aim),
            }),
            Executed::Bullets { shot, aim } => Some(AttackEvent {
                attacker,
                kind: AttackKind::Bullets { shot },
                geometry: AttackGeometry::Shot(aim),
            }),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
#[path = "action_run_tests.rs"]
mod tests;

/// What the actions did, for the tests that watch whole characters (T09-868).
#[cfg(test)]
pub(crate) mod watch {
    use super::{ActionKind, Started};
    use std::cell::RefCell;

    thread_local! {
        static STARTED: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
        static SHOTS: RefCell<Vec<Shot>> = const { RefCell::new(Vec::new()) };
    }

    /// An action as a word: its kind and its id.
    pub(crate) fn word(kind: &ActionKind) -> String {
        match kind {
            ActionKind::Melee { id } => format!("melee:{id}"),
            ActionKind::Shoot(shoot) => format!("shoot:{}", shoot.id),
            ActionKind::LeapOntoFoe { id } => format!("leap:{id}"),
            ActionKind::RunOverFoe { id, .. } => format!("runover:{id}"),
            ActionKind::Animation { id, .. } => format!("anim:{id}"),
            ActionKind::PlaySound { id, .. } => format!("sound:{id}"),
            ActionKind::ChangeState { state } => format!("state:{state}"),
            ActionKind::List { name, .. } => format!("list:{name}"),
            other => {
                let all = format!("{other:?}");
                let end = all.find([' ', '(', '{']).unwrap_or(all.len());
                all[..end].to_lowercase()
            }
        }
    }

    pub(super) fn note(kind: Option<&ActionKind>, started: &Started) {
        let refused = matches!(started, Started::Refused);
        let word = kind.map_or_else(|| "none".to_owned(), word);
        STARTED.with(|s| s.borrow_mut().push((word, !refused)));
    }

    /// One shot as it left: angles in degrees, heading (positive to the left) and pitch.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Shot {
        /// The way to the foe from there, from the body's front.
        pub foe: (f32, f32),
        /// Where the barrel's attachment points, from the body's front.
        pub barrel: Option<(f32, f32)>,
        /// How far it may bend.
        pub window: (f32, f32),
        /// How far from the foe it went, degrees; `None` when there was no way to hit him.
        pub off: Option<f32>,
    }

    pub(crate) fn shot(shot: Shot) {
        SHOTS.with(|s| s.borrow_mut().push(shot));
    }

    /// The shots since the last call.
    pub(crate) fn take_shots() -> Vec<Shot> {
        SHOTS.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    /// Every action asked for since the last call, and whether it started.
    pub(crate) fn take() -> Vec<(String, bool)> {
        STARTED.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }
}
