//! Level-flow commands of the macro scripts (roadmap T09-073): the latent mover animations, the
//! mission objectives, secrets and navigation beacons, effect and static-sound switches, the
//! usage flag, and the Netricsa/player messages — each performed on [`GameplayWorld`] by
//! `WorldHost::action` (`crate::entities_macros`) through [`GameplayWorld::level_flow_action`].
//!
//! Derived from the original's own classes (`Sam2Game.dll`'s `CAnimatedMoverEntity`,
//! `CMissionObjectiveEntity`, `CNavigationalBeaconEntity`, `CSecretEntity`, the effect and static
//! sound entities, `CPlayerPuppetEntity`; `Engine.dll`'s `CMacroLatentID`), checked against
//! `docs/re/door-mover-rules.md` section 8 and `docs/re/secrets-objectives-beacons.md`.
//!
//! ## Latent actions
//!
//! A script thread that calls a *latent* action (`PlayAnimWait`) is suspended until the entity
//! says it is done. The original keeps **one latent slot per entity** (`en_mlidMacroLatentID`):
//! beginning a latent action first **ends** whoever still waits on the slot, then records the new
//! waiter. The entity itself ends the slot from a **think** it scheduled earlier, and an entity
//! has **one pending think** (`SetNextThink` replaces it, whatever it was for), so:
//!
//! * `PlayAnimWait(id)` on a mover: `SetState(1)` schedules `WaitMoverToEndMoving` 0.00001 s
//!   later; when that runs, a played-animation length other than -1 schedules
//!   `OnLatentAnimationFinished` that many seconds later; that ends the slot, the script resumes.
//!   The length is `(last frame - first frame + 1) / frames per second`.
//! * `PlayAnim`/`PlayAnimLoop`/`Start` set the length to -1 and call `SetState(1)` too, so they
//!   **replace** a pending finish think: the earlier waiter is not woken by the timer any more
//!   (only by a later `BeginLatent` on the same slot or by the thread being killed).
//! * `Stop` is `SetState(0)`: it schedules nothing and clears nothing, so a pending finish still
//!   fires and still ends the wait.
//! * `OnTrigger` on a mover that is not moving sets the length to -1 and calls `SetState(1)`.
//!
//! The think queue is [`ss2_sim::ThinkQueue`] on the macro runtime's own tick
//! ([`crate::macros::MacroHost::advance`]), so a delay becomes `round(seconds * tick rate)` ticks
//! exactly like a script's `Wait N sec`.
//!
//! ## Delivered by T09-081
//!
//! * `Enable`/`Disable` of barrier and force fields (`crate::entities::barriers`, which also keeps
//!   the players and puppets out of an enabled field).
//! * `Disappear`/`Appear` of puppets and static models (`crate::entities::appear`).
//! * An effect's `DisableEmitting`/`EnableEmitting`/`Terminate` (`CParticleEffectEntity`): refused
//!   with auto start like `Start`/`Stop`; `Enable`/`DisableEmitting` flip the emitting flag,
//!   `Terminate` enters the terminating state (state 2) and stops emitting.
//! * A static sound's `PlayOnceWait(fade_in, fade_out)` as a **latent** action and the end of a
//!   `PlayOnce`: the sound's length is data given to the world
//!   ([`GameplayWorld::set_static_sound_length`], read from the file's header by the app at level
//!   load, no device involved). `PlayOnceWait` begins the entity's latent slot, enters state 2 and
//!   schedules the end `length` seconds later; the end ends the slot and sets the state back to
//!   0. `PlayOnce` schedules its own stop `length` seconds later. A static sound entity has
//!   **one pending think**, so a later play replaces the earlier end and the earlier waiter is
//!   woken only by a later `BeginLatent` on the slot, exactly like the mover's `PlayAnimWait`.
//!   A sound whose length is unknown (not loaded, no audio files) ends at once, as a play of a
//!   null sound does in the original.
//!
//! `PlayAnim*` on static models, characters and cameras is T09-080's own module
//! (`entities_anim.rs`, [`GameplayWorld::macro_animations`]).
//!
//! ## Not modelled (counted as unsupported, follow-ups in the roadmap)
//!
//! The chapter save's secrets (a death leaves them as they are; T09-210 keeps the objectives and
//! beacons, `GameplayWorld::reset_to_chapter`), and the actual HUD/audio presentation of
//! messages and effects: this module keeps their state ([`GameplayWorld::script_messages`],
//! [`GameplayWorld::effect_state`], [`GameplayWorld::static_sound_mode`]) for the layer that
//! draws and plays them. A static sound's placement ([`GameplayWorld::static_sounds`]) and the
//! commands scripts gave it ([`GameplayWorld::take_static_sound_commands`], a queue like the
//! script messages) are what the app's audio layer plays (T06-024).

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport, ThinkQueue, World, due_tick_after};

use super::{GameplayWorld, MemberKey, TRIGGER_TICK_HZ};
use crate::macros::{ActionOutcome, MacroValue};
use crate::radar::{RadarKind, RadarPoint};
use crate::sound_environment::{SoundEnvironmentBox, environment_at};
use crate::way_markers::{WayMarker, WayMarkerKind};

/// `SetNextThink`'s delay in the original (`0x3727c5ac` as a float): the "next step" hop.
const THINK_HOP: f32 = 0.00001;

/// Think ids of the animated mover.
const THINK_WAIT_MOVER: u32 = 1;
const THINK_ANIM_FINISHED: u32 = 2;
/// Think ids of the static sound: the end of a `PlayOnce`, the end of a `PlayOnceWait`.
const THINK_SOUND_STOP: u32 = 3;
/// How long a `SetText` line stays (T09-772).
const SCRIPT_TEXT_SECONDS: f32 = 5.0;
const THINK_SOUND_WAIT_END: u32 = 4;

/// Most script lines kept while nobody takes them (the oldest is dropped).
const MAX_PENDING_MESSAGES: usize = 64;

/// `en_fPlayedAnimationLength`'s "no wait" value.
const NO_WAIT: f32 = -1.0;

/// What kind of level-flow entity a record spawned as (by record class name).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Kind {
    Objective,
    Beacon,
    Secret,
    Portal,
    Effect,
    StaticSound,
    Barrier,
    ForceField,
    /// Takes no command; a script asks its configuration (T09-540).
    TextEffect,
}

/// `MissionObjectiveState` (`secrets-objectives-beacons.md` section 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ObjectiveState {
    /// 0 `MOS_NONE`: never activated.
    #[default]
    None,
    /// 1 `MOS_ACTIVATED`.
    Activated,
    /// 2 `MOS_ACCOMPLISHED`.
    Accomplished,
    /// 3 `MOS_FAILED`.
    Failed,
}

/// One mission objective: its state and its HUD slot (`en_iRenderingIndex`, -1 until assigned).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Objective {
    /// `en_mosMissionObjectiveState`.
    pub state: ObjectiveState,
    /// `en_iRenderingIndex`.
    pub slot: i32,
}

/// `ParticleEffectState` of an effect entity (`CEffectEntity.en_pesEffectState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EffectState {
    /// 0: not started (a freshly booted effect with auto start off).
    #[default]
    Idle,
    /// 1: `Start()` ran.
    Started,
    /// 3: `Stop()` ran.
    Stopped,
    /// 2: `Terminate()` ran (the effect stops emitting and dies out).
    Terminating,
}

/// One particle effect entity as the level placed it (`CEffectEntity` with its `CEffectProperties` record,
/// `docs/re/worldcontent-effects.md` section 1), for the layer that draws it: its state is
/// [`GameplayWorld::effect_state`]/[`GameplayWorld::effect_emitting`], its placement the entity's world transform.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParticleEffectSetup {
    /// The entity the script commands name.
    pub entity: EntityId,
    /// The `.pfx` file (`ep_pefEffect`, `CEffectProperties.1`), as the world file names it.
    pub effect: String,
    /// `ep_fStretch` (`CEffectProperties.2`): scales the effect (1 as authored).
    pub stretch: f32,
    /// `en_bAutoStart`: started at boot (the script commands are refused for it).
    pub auto_start: bool,
    /// The entity's serial (`CEntity.1`), by which the level says which vis group its effect is in.
    #[serde(default)]
    pub serial: Option<u32>,
}

/// What a static sound entity was last told to do (`StaticSoundState`, `PlayOnce`/`PlayLooping`/
/// `Stop`/`StopLooping`'s own mode numbers 1, 3, 4, 5; the sound's end is not timed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StaticSoundMode {
    /// Not playing.
    #[default]
    Stopped,
    /// `PlayOnce`: playing once.
    Once,
    /// `PlayOnceWait`: playing once with a script waiting for its end (state 2).
    OnceWait,
    /// `PlayLooping`: playing in a loop.
    Looping,
}

/// One static sound entity as the level placed it, for the layer that plays it (`SStaticSoundEntity`'s members, `docs/re/worldcontent-sound-media.md`
/// section 1; the hot spot is the properties record's).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StaticSoundSetup {
    /// The entity the script commands name.
    pub entity: EntityId,
    /// The sound's game-data path (`en_pbs`).
    pub sound: String,
    /// `en_ulSoundFlags` (`SndFlags`, `docs/re/audio.md`): 1 looping, 2 positional (without it the sound is flat), 4 centred
    /// inside the hot spot, 8 on the music slider.
    pub flags: u32,
    /// `en_bAutoPlay`: starts by itself at boot (the script commands are refused for it).
    pub autoplay: bool,
    /// `en_fDelayPlay`: an autoplay sound starts at a random time within this many seconds of the boot.
    pub delay: f32,
    /// `en_fVolume`, clamped to 0 to 1 like the original's creation does.
    pub volume: f32,
    /// `en_fPitch`.
    pub pitch: f32,
    /// `en_fPitchRnd`.
    pub pitch_random: f32,
    /// The distance up to which it is heard at full volume (the properties' hot spot).
    pub hot_spot: f32,
    /// The distance beyond which it is silent (`en_fFallOff`).
    pub fall_off: f32,
    /// Where it is, in the world.
    pub position: Vec3,
    /// Its cone; `None` for a sound heard alike all around.
    #[serde(default)]
    pub cone: Option<SoundCone>,
    /// The sound of an effect entity, not of a static sound entity: no end is scheduled for its play.
    #[serde(default)]
    pub of_effect: bool,
}

/// The cone of a static sound entity ("Cone angle", "Soft angle" and "Outside cone volume" of its properties).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundCone {
    /// The way the entity looks, a unit vector.
    pub forward: Vec3,
    /// The full angle, degrees, inside which the sound has its own volume.
    pub inner: f32,
    /// The full angle, degrees, outside which it has `outside`.
    pub outer: f32,
    /// The volume outside the cone, 0 to 1: the volume itself, not a share of the sound's.
    pub outside: f32,
}

impl SoundCone {
    /// The volume of a sound of `volume` at `source`, as heard at `listener`: `volume` inside the inner angle, `outside`
    /// beyond the outer one, and between them a blend by the cosine of the angle from `forward`.
    #[must_use]
    pub fn volume(&self, source: Vec3, listener: Vec3, volume: f32) -> f32 {
        let toward = (listener - source).normalize_or_zero();
        if toward == Vec3::ZERO {
            return volume;
        }
        let cos = self.forward.dot(toward);
        let full = (self.inner.to_radians() * 0.5).cos();
        let none = (self.outer.to_radians() * 0.5).cos();
        if cos >= full {
            volume
        } else if cos <= none {
            self.outside
        } else {
            self.outside + (volume - self.outside) * (cos - none) / (full - none)
        }
    }
}

impl StaticSoundSetup {
    /// Whether the entity's own flags make its sound loop (bit 0 of `en_ulSoundFlags`).
    #[must_use]
    pub fn loops(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// A script command to a static sound entity that is accepted (an autoplay one refuses them all), in the order the scripts gave them.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum StaticSoundCommand {
    /// `PlayOnce`: play the sound once, from the start (again if it already plays).
    PlayOnce(EntityId),
    /// `PlayOnceWait(fade_in, fade_out)`: play it once, fading in over the first `fade_in`
    /// seconds and out over the last `fade_out` (both already clamped to the sound's length by
    /// the world); the script waits for the end.
    PlayOnceWait(EntityId, f32, f32),
    /// `PlayLooping`: play it in a loop.
    PlayLooping(EntityId),
    /// `Stop`: stop it at once.
    Stop(EntityId),
    /// `StopLooping`: let the loop that is playing finish, then stop.
    StopLooping(EntityId),
}

/// Who a [`ScriptMessage`] is spoken by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Speaker {
    /// `SayNetricsa`: the player's Netricsa.
    Netricsa,
    /// `SayPlayer`: the player's own line.
    Player,
    /// `SayPuppet`.
    Puppet,
}

/// One line a script made a player say (`SayNetricsa`/`SayPlayer`/`SayPuppet`: speech sound,
/// text, how long it stays).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScriptMessage {
    /// The player that says it (`player_entity_id` of its slot).
    pub player: EntityId,
    /// Who speaks.
    pub speaker: Speaker,
    /// The speech sound's resource path, when the script gave one.
    pub sound: Option<String>,
    /// The text.
    pub text: String,
    /// Seconds it stays (`0` when the script gave none).
    pub stay: f32,
    /// A sound played once beside the line, not by its speaker (a found secret's jingle).
    pub jingle: Option<String>,
    /// `ClearConversation`: not a line but the order to stop what the player's two voices are
    /// saying and drop the line on show and every line waiting (the other fields are then empty).
    /// It stays in order with the lines around it, so a script that clears and then speaks in one
    /// breath is heard speaking.
    #[serde(default)]
    pub clear: bool,
    /// The character who says it (`SayPuppet`, T06-069): the sound comes from his own voice, where he
    /// stands. `None` for the player's and Netricsa's lines, heard in the player's head.
    #[serde(default)]
    pub puppet: Option<EntityId>,
}

impl ScriptMessage {
    /// The order to `player` to stop the conversation ([`Self::clear`]).
    fn clearing(player: EntityId) -> Self {
        Self {
            player,
            speaker: Speaker::Netricsa,
            sound: None,
            text: String::new(),
            stay: 0.0,
            jingle: None,
            clear: true,
            puppet: None,
        }
    }

    /// The id for a line meant for every player (an objective notice): no seat's own.
    #[must_use]
    pub fn everyone() -> EntityId {
        EntityId::new(u32::MAX, 0)
    }

    /// Whether the player of `slot` is to see and hear this line: a line to a seat is for that
    /// seat (T08-055), one to nobody in particular is for all.
    #[must_use]
    pub fn is_for(&self, slot: u32) -> bool {
        super::player_slot_of(self.player).is_none_or(|s| s == slot)
    }
}

/// What a `CSecretEntity` tells the player who found it (T09-286).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SecretNotice {
    text: String,
    stay: f32,
    speech: Option<String>,
    jingle: Option<String>,
}

/// The text of a translated-string member (`CTransString`): the text itself, or a struct of the lookup key and
/// the text; empty when there is none.
fn translated_text(value: Option<&RecordValue>) -> String {
    match value {
        Some(RecordValue::Text(text)) => text.clone(),
        // A translated string: the lookup key, then the text.
        Some(RecordValue::Struct(parts)) => parts
            .iter()
            .find_map(|p| match &p.value {
                RecordValue::Text(text) if p.name == "2" => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The notice the record of a secret carries: its translated message and stay, the line Netricsa
/// speaks and, where the record says so, the happy jingle.
fn secret_notice(record: &Record) -> SecretNotice {
    let member = |name: &str| record.find(&MemberKey::named("CSecretEntity", name));
    let file = |name: &str| match member(name) {
        Some(RecordValue::File(path) | RecordValue::Text(path)) if !path.is_empty() => {
            Some(path.clone())
        }
        _ => None,
    };
    let text = translated_text(member("en_strMessage"));
    let stay = match member("en_fMessageStay") {
        Some(RecordValue::Float(v)) => *v as f32,
        _ => 0.0,
    };
    let happy = !matches!(member("en_bPlayHappyMusic"), Some(RecordValue::Int(0)));
    SecretNotice {
        text,
        stay,
        speech: file("en_pbsSpeechSound"),
        jingle: happy.then(|| file("en_pbsHappyMusic")).flatten(),
    }
}

/// One of an objective's three announcements (`secrets-objectives-beacons.md` section 3.2): the line
/// Netricsa says, with the jingle that goes before it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ObjectiveLine {
    /// The spoken text (`en_strObj*ToSay`); empty means nothing is announced.
    say: String,
    /// Whether the change is announced at all (the notify flag; always on for the activation).
    notify: bool,
    /// How long the line stays.
    stay: f32,
    /// The speech sound added to the line.
    speech: Option<String>,
    /// The jingle played first, and the seconds before the line follows it.
    jingle: Option<String>,
    jingle_period: f32,
}

/// What a `CMissionObjectiveEntity` announces when it is activated, accomplished and failed.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ObjectiveNotice {
    activated: ObjectiveLine,
    accomplished: ObjectiveLine,
    failed: ObjectiveLine,
    /// `en_fNetricsaIconAppearingPeriod`: seconds between the icon and the line.
    icon_period: f32,
}

/// The announcements an objective record carries.
fn objective_notice(record: &Record) -> ObjectiveNotice {
    let member = |name: &str| record.find(&MemberKey::named("SMissionObjectiveEntity", name));
    let float = |name: &str| match member(name) {
        Some(RecordValue::Float(v)) => *v as f32,
        _ => 0.0,
    };
    let flag = |name: &str| !matches!(member(name), None | Some(RecordValue::Int(0)));
    let file = |name: &str| match member(name) {
        Some(RecordValue::File(path) | RecordValue::Text(path)) if !path.is_empty() => {
            Some(path.clone())
        }
        _ => None,
    };
    let line = |say: &str,
                notify: Option<&str>,
                stay: &str,
                speech: &str,
                jingle: Option<(&str, &str, &str)>| {
        ObjectiveLine {
            say: translated_text(member(say)),
            notify: notify.is_none_or(flag),
            stay: float(stay),
            speech: file(speech),
            jingle: jingle.and_then(|(on, sound, _)| flag(on).then(|| file(sound)).flatten()),
            jingle_period: jingle.map_or(0.0, |(_, _, period)| float(period)),
        }
    };
    ObjectiveNotice {
        activated: line(
            "en_strObjAddedToSay",
            None,
            "en_fObjAddedStay",
            "en_pbsObjAdded",
            None,
        ),
        accomplished: line(
            "en_strObjAccomplishedToSay",
            Some("en_bNotifyObjAccomplished"),
            "en_fObjAccomplishedStay",
            "en_pbsObjAccomplished",
            Some((
                "en_bPlayHappyMusic",
                "en_pbsHappyMusic",
                "en_fHappyMusicPeriod",
            )),
        ),
        failed: line(
            "en_strObjFailedToSay",
            Some("en_bNotifyObjFailed"),
            "en_fObjFailedStay",
            "en_pbsObjFailed",
            Some(("en_bPlaySadMusic", "en_pbsSadMusic", "en_fSadMusicPeriod")),
        ),
        icon_period: float("en_fNetricsaIconAppearingPeriod"),
    }
}

/// The mission objectives' and navigation beacons' states as a chapter began: the two lists of
/// the chapter save that a death and a chapter restart give back (`chapter-restore-players.md`
/// section 3, T09-210).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ObjectiveSave {
    objectives: BTreeMap<EntityId, Objective>,
    beacons: BTreeMap<EntityId, bool>,
}

/// The most objectives of one [`MissionSync`] (an entry is 13 bytes; the whole must fit a co-op event).
pub const MAX_SYNC_OBJECTIVES: usize = 40;
/// The most beacons of one [`MissionSync`].
pub const MAX_SYNC_BEACONS: usize = 24;
/// The most players of one [`MissionSync`]'s icon list.
pub const MAX_SYNC_ICONS: usize = 8;

/// What a co-op client needs of the mission to show it (T09-775): it runs no scripts, so without this its Netricsa
/// page lists nothing and the Use key marks no objective or beacon. Level entities, the same ids on every machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissionSync {
    /// Every objective that is not in state 0: its entity, its state (1 to 3) and its slot.
    pub objectives: Vec<(u64, u8, i32)>,
    /// The active beacons.
    pub beacons: Vec<u64>,
    /// The players whose Netricsa icon is up.
    pub icons: Vec<u64>,
}

/// The level-flow state of one [`GameplayWorld`] (module docs).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct LevelFlow {
    kinds: BTreeMap<EntityId, Kind>,
    /// The co-op portals (T08-084).
    pub(super) portals: super::portals::Portals,
    /// The macro runtime's tick at the last [`GameplayWorld::flow_advance`].
    clock: u64,
    /// Each entity's one pending think (module docs).
    thinks: ThinkQueue,
    /// Latent slots ended by thinks since the runtime last asked.
    ended: Vec<EntityId>,
    /// The slots of a group's latent action other than the caller's, until the runtime takes them.
    #[serde(skip)]
    pub(super) superseded: Vec<EntityId>,
    /// `en_fPlayedAnimationLength` of each mover that has one set.
    mover_wait: BTreeMap<EntityId, f32>,
    objectives: BTreeMap<EntityId, Objective>,
    /// The text each objective lists on Netricsa's mission page (`en_strObjAdded`).
    #[serde(default)]
    objective_texts: BTreeMap<EntityId, String>,
    /// What each objective announces.
    #[serde(default)]
    objective_notices: BTreeMap<EntityId, ObjectiveNotice>,
    /// Lines due later (tick, line): a jingle's or the icon's wait before Netricsa speaks.
    #[serde(default)]
    delayed_lines: Vec<(u64, ScriptMessage)>,
    beacons: BTreeMap<EntityId, bool>,
    secrets: BTreeMap<EntityId, bool>,
    secrets_found: u32,
    /// What each secret tells its finder.
    secret_notices: BTreeMap<EntityId, SecretNotice>,
    /// `en_bAutoStart` of each effect; an effect with it set refuses `Start`/`Stop`.
    effect_auto: BTreeMap<EntityId, bool>,
    effects: BTreeMap<EntityId, EffectState>,
    /// The emitting flag of each effect.
    emitting: BTreeMap<EntityId, bool>,
    /// How often a script has started each effect: a start of one that runs begins it afresh.
    effect_starts: BTreeMap<EntityId, u32>,
    /// The clock tick each effect was last started at: after a load, a one-shot that is over stays over.
    effect_started_at: BTreeMap<EntityId, u64>,
    /// A guest's: the effects that the host's scripts started before the guest was told of any (T08-159). Not saved: no guest saves.
    #[serde(skip)]
    effects_before: std::collections::BTreeSet<EntityId>,
    /// A guest's: the host has told of its effects.
    #[serde(skip)]
    effects_told: bool,
    /// The effects with a sound of their own, and whether it loops.
    effect_sounds: BTreeMap<EntityId, bool>,
    /// The effects that hang on each parent: they end when it is destroyed.
    #[serde(default)]
    effect_children: BTreeMap<EntityId, Vec<EntityId>>,
    /// Each particle effect entity that names a `.pfx` file, in record order.
    effect_setups: Vec<ParticleEffectSetup>,
    /// The length in seconds of each static sound entity's sound, once known.
    sound_lengths: BTreeMap<EntityId, f32>,
    /// Static models and puppets a script made disappear and have not appeared again.
    pub(super) hidden: BTreeSet<EntityId>,
    /// Every static model entity by its serial (`CEntity.1`), for `register_mover_parts`.
    pub(super) static_serial: BTreeMap<u32, EntityId>,
    /// The autoplay flag of each static sound; one with it set refuses every sound command.
    sound_auto: BTreeMap<EntityId, bool>,
    sounds: BTreeMap<EntityId, StaticSoundMode>,
    /// Each static sound entity as placed, in record order.
    sound_setups: Vec<StaticSoundSetup>,
    /// Accepted sound commands the audio layer has not taken yet.
    sound_commands: Vec<StaticSoundCommand>,
    /// The reverb regions the level places, in record order (T09-426).
    sound_environments: Vec<SoundEnvironmentBox>,
    /// Entities `EnableUsage` switched on (door `DF_CAN_BE_USED`, static model and puppet flags).
    pub(super) usage: BTreeSet<EntityId>,
    messages: Vec<ScriptMessage>,
    /// The objectives the level shows on the scanner and marks in the world (`en_bVisibleOnScanner`).
    scanner_objectives: BTreeSet<EntityId>,
    /// The beacons that only give a direction (`en_bDirectionOnly`, T09-291).
    direction_only_beacons: BTreeSet<EntityId>,
    /// Whether a player's Netricsa icon is shown (`ShowNetricsaIcon`/`HideNetricsaIcon`).
    icon_shown: BTreeSet<EntityId>,
    /// Script actions no handler took, by `"Name on Class"` (a diagnostic for the data-gated
    /// campaign count: the runtime's own table counts by name only).
    unsupported_by_class: BTreeMap<String, usize>,
}

/// The sound an effect entity carries (`ep_pesSound`, a `CParticleEffectSound`,
/// `docs/re/worldcontent-effects.md` sections 1 and 2), as the sound entity it is played like (T09-292): `position`
/// is the effect's, `autoplay` its auto start. `None` when it names no sound.
fn effect_sound(
    record: &Record,
    entity: EntityId,
    autoplay: bool,
    position: Vec3,
) -> Option<StaticSoundSetup> {
    let Some(RecordValue::Struct(members)) =
        record.find(&MemberKey::named("CEffectProperties", "10"))
    else {
        return None;
    };
    let member = |name: &str| members.iter().find(|m| m.name == name).map(|m| &m.value);
    let number = |name: &str, or: f32| match member(name) {
        Some(RecordValue::Float(v)) => *v as f32,
        Some(RecordValue::Int(v)) => *v as f32,
        _ => or,
    };
    let Some(RecordValue::File(sound)) = member("pes_pbsSound") else {
        return None;
    };
    Some(StaticSoundSetup {
        of_effect: true,
        entity,
        sound: sound.clone(),
        flags: number("pes_ulFlags", 2.0) as u32,
        autoplay,
        delay: 0.0,
        volume: number("pes_fVolume", 1.0).clamp(0.0, 1.0),
        pitch: number("pes_fPitch", 1.0),
        pitch_random: number("pes_fRndPitch", 0.0).clamp(0.0, 1.0),
        hot_spot: number("pes_fHotSpot", 5.0).max(0.0),
        fall_off: number("pes_fFallOff", 10.0).max(0.0),
        position,
        cone: None,
    })
}

impl GameplayWorld {
    /// Read the level-flow entities from the records just spawned. Called by
    /// [`Self::spawn_records`].
    pub(super) fn collect_level_flow(&mut self, records: &[Record], report: &SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let kind = match record.class.as_str() {
                "SMissionObjectiveEntity" => Kind::Objective,
                "SNavigationalBeaconEntity" => Kind::Beacon,
                "CSecretEntity" => Kind::Secret,
                "CPortalEntity" => Kind::Portal,
                "CEffectEntity" => Kind::Effect,
                "SStaticSoundEntity" => Kind::StaticSound,
                "SBarrierFieldEntity" => Kind::Barrier,
                "CForceFieldEntity" => Kind::ForceField,
                "CTextEffectEntity" => Kind::TextEffect,
                "CStaticModelEntity" => {
                    if let Some(serial) = super::mover_parts::serial_of(record) {
                        self.flow.static_serial.insert(serial, id);
                    }
                    continue;
                }
                // T09-426: a reverb preset over a box (`crate::sound_environment`).
                "CEnvSFXEntity" => {
                    if let Some(region) = self.sound_environment_of(record, id) {
                        self.flow.sound_environments.push(region);
                    }
                    continue;
                }
                _ => continue,
            };
            let flow = &mut self.flow;
            flow.kinds.insert(id, kind);
            if kind == Kind::Portal {
                self.flow.portals.add(id, record, report);
            }
            let flow = &mut self.flow;
            match kind {
                Kind::Objective => {
                    flow.objectives.insert(
                        id,
                        Objective {
                            state: ObjectiveState::None,
                            slot: -1,
                        },
                    );
                    let text = translated_text(record.find(&MemberKey::named(
                        "SMissionObjectiveEntity",
                        "en_strObjAdded",
                    )));
                    if !text.is_empty() {
                        flow.objective_texts.insert(id, text);
                    }
                    flow.objective_notices.insert(id, objective_notice(record));
                    if matches!(
                        record.find(&MemberKey::named(
                            "SMissionObjectiveEntity",
                            "en_bVisibleOnScanner"
                        )),
                        Some(RecordValue::Int(v)) if *v != 0
                    ) {
                        flow.scanner_objectives.insert(id);
                    }
                }
                Kind::Beacon => {
                    flow.beacons.insert(id, false);
                    if matches!(
                        record.find(&MemberKey::named(
                            "SNavigationalBeaconEntity",
                            "en_bDirectionOnly"
                        )),
                        Some(RecordValue::Int(v)) if *v != 0
                    ) {
                        flow.direction_only_beacons.insert(id);
                    }
                }
                Kind::Secret => {
                    flow.secrets.insert(id, false);
                    flow.secret_notices.insert(id, secret_notice(record));
                }
                Kind::Effect => {
                    if let Some(&parent) = record.parent.and_then(|p| self.entity_of_record.get(&p))
                    {
                        flow.effect_children.entry(parent).or_default().push(id);
                    }
                    let auto = matches!(
                        record.find(&MemberKey::named("CEffectEntity", "en_bAutoStart")),
                        Some(RecordValue::Int(v)) if *v != 0
                    );
                    flow.effect_auto.insert(id, auto);
                    // `OnBoot`: an auto-start effect starts at once.
                    flow.effects.insert(
                        id,
                        if auto {
                            EffectState::Started
                        } else {
                            EffectState::Idle
                        },
                    );
                    flow.emitting.insert(id, auto);
                    if auto {
                        flow.effect_started_at.insert(id, flow.clock);
                    }
                    if let Some(RecordValue::File(effect)) =
                        record.find(&MemberKey::named("CEffectProperties", "1"))
                    {
                        let stretch = match record.find(&MemberKey::named("CEffectProperties", "2"))
                        {
                            Some(RecordValue::Float(v)) => *v as f32,
                            _ => 1.0,
                        };
                        flow.effect_setups.push(ParticleEffectSetup {
                            entity: id,
                            effect: effect.clone(),
                            stretch,
                            auto_start: auto,
                            serial: super::mover_parts::serial_of(record),
                        });
                    }
                    // T09-292: its own sound, played as a sound entity's while the effect runs.
                    if let Ok(transform) = self.model.world_transform(id)
                        && let Some(setup) =
                            effect_sound(record, id, auto, Vec3::from(transform.translation))
                    {
                        flow.effect_sounds.insert(id, setup.loops());
                        flow.sound_setups.push(setup);
                    }
                }
                Kind::StaticSound => {
                    let auto = matches!(
                        record.find(&MemberKey::named("SStaticSoundEntity", "5")),
                        Some(RecordValue::Int(v)) if *v != 0
                    );
                    flow.sound_auto.insert(id, auto);
                    flow.sounds.insert(id, StaticSoundMode::Stopped);
                    let number = |owner: &str, name: &str| match record
                        .find(&MemberKey::named(owner, name))
                    {
                        Some(RecordValue::Float(v)) => Some(*v as f32),
                        Some(RecordValue::Int(v)) => Some(*v as f32),
                        _ => None,
                    };
                    let entity = "SStaticSoundEntity";
                    if let Some(RecordValue::File(sound)) =
                        record.find(&MemberKey::named(entity, "3"))
                        && let Some(transform) = self.model.world_transform(id).ok()
                    {
                        let t = transform.translation;
                        flow.sound_setups.push(StaticSoundSetup {
                            of_effect: false,
                            entity: id,
                            sound: sound.clone(),
                            flags: number(entity, "4").map_or(0, |v| v as u32),
                            autoplay: auto,
                            delay: number(entity, "17").unwrap_or(0.0).max(0.0),
                            volume: number(entity, "22").unwrap_or(1.0).clamp(0.0, 1.0),
                            pitch: number(entity, "20").unwrap_or(1.0),
                            pitch_random: number(entity, "21").unwrap_or(0.0).clamp(0.0, 1.0),
                            hot_spot: number("SStaticSoundProperties", "5")
                                .unwrap_or(0.0)
                                .max(0.0),
                            fall_off: number(entity, "23").unwrap_or(0.0).max(0.0),
                            position: Vec3::new(t[0], t[1], t[2]),
                            cone: {
                                let properties = "SStaticSoundProperties";
                                let inner =
                                    number(properties, "17").unwrap_or(360.0).clamp(0.0, 360.0);
                                (inner < 360.0).then(|| SoundCone {
                                    forward: Quat::from_array(transform.rotation) * Vec3::NEG_Z,
                                    inner,
                                    outer: number(properties, "18")
                                        .unwrap_or(360.0)
                                        .clamp(inner, 360.0),
                                    outside: number(properties, "9").unwrap_or(0.0).clamp(0.0, 1.0),
                                })
                            },
                        });
                    }
                }
                Kind::Portal | Kind::Barrier | Kind::ForceField | Kind::TextEffect => {}
            }
        }
    }

    // ---- the macro runtime's clock and the entities' thinks -------------------------------

    /// The runtime reached `tick` ([`crate::macros::MacroHost::advance`]): run every entity think
    /// due by then, and return the latent slots they ended.
    pub(super) fn flow_advance(&mut self, tick: u64) -> Vec<EntityId> {
        self.flow.clock = tick;
        while let Some(think) = self.flow.thinks.pop_due(tick) {
            match think.state {
                THINK_WAIT_MOVER => {
                    // `WaitMoverToEndMoving`: a length other than "none" schedules the finish.
                    let len = self
                        .flow
                        .mover_wait
                        .get(&think.entity)
                        .copied()
                        .unwrap_or(NO_WAIT);
                    if len >= 0.0 {
                        let due = due_tick_after(think.due_tick, len, TRIGGER_TICK_HZ);
                        self.flow.thinks.set(think.entity, due, THINK_ANIM_FINISHED);
                    }
                }
                THINK_ANIM_FINISHED => self.flow.ended.push(think.entity),
                THINK_SOUND_STOP => {
                    // The end of a `PlayOnce`: stopped unless something else was played since.
                    if let Some(mode) = self.flow.sounds.get_mut(&think.entity)
                        && *mode == StaticSoundMode::Once
                    {
                        *mode = StaticSoundMode::Stopped;
                    }
                }
                THINK_SOUND_WAIT_END => {
                    // `OnPlayFadingSoundEnd`: end the latent slot, state back to 0.
                    self.flow
                        .sounds
                        .insert(think.entity, StaticSoundMode::Stopped);
                    self.flow.ended.push(think.entity);
                }
                _ => {}
            }
        }
        // T09-082: objective lines whose jingle and icon wait are over.
        if !self.flow.delayed_lines.is_empty() {
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.flow.delayed_lines)
                .into_iter()
                .partition(|(at, _)| *at <= tick);
            self.flow.delayed_lines = later;
            for (_, message) in due {
                self.flow_push_message(message);
            }
        }
        let mut ended = std::mem::take(&mut self.flow.ended);
        // T09-080: the animation commands of static models, characters and cameras.
        ended.extend(self.anim_advance(tick));
        ended
    }

    /// `SetNextThink(THINK_HOP, WaitMoverToEndMoving)`: what entering mover state 1 does.
    fn flow_mover_set_moving(&mut self, id: EntityId) {
        let due = due_tick_after(self.flow.clock, THINK_HOP, TRIGGER_TICK_HZ);
        self.flow.thinks.set(id, due, THINK_WAIT_MOVER);
    }

    /// `GetTextConfig` of a text effect entity, which `SetText` asks for (T09-540): the entity
    /// stands for its configuration. Anything else (a variable bound to nothing too) has none.
    pub(super) fn flow_text_config(&self, target: &MacroValue) -> MacroValue {
        target
            .entity()
            .filter(|t| self.flow.kinds.get(t) == Some(&Kind::TextEffect))
            .map_or(MacroValue::Null, MacroValue::Entity)
    }

    /// `CAnimatedMoverEntity::OnTrigger`'s own latent side (called by `mover_on_trigger`): a
    /// mover that was not moving forgets any wait length and enters state 1.
    pub(super) fn flow_mover_triggered(&mut self, id: EntityId, was_moving: bool) {
        if was_moving {
            return;
        }
        self.flow.mover_wait.insert(id, NO_WAIT);
        self.flow_mover_set_moving(id);
    }

    /// `(last frame - first frame + 1) / frames per second` of the clip current on the mover
    /// (the `PlayAnimWait` length, T07-060): 0 when the id the script passed names none of the
    /// mover's clips (the original's lookup finds nothing), the placeholder length for a mover
    /// whose set was never resolved.
    fn mover_wait_len(&self, id: EntityId) -> f32 {
        if let Some(a) = self.mover_clip(id) {
            return crate::mechanisms::MoverRuntime::play_anim_wait_len(
                a.first_frame as f32,
                a.last_frame as f32,
                a.fps,
            );
        }
        let resolved = self
            .mover_envelopes
            .get(&id)
            .is_some_and(|e| !e.clips.is_empty());
        if resolved {
            0.0
        } else {
            crate::mechanisms::DEFAULT_MOVER_ANIM_LEN
        }
    }

    // ---- the actions ---------------------------------------------------------------------

    /// The level-flow commands (module docs) on `targets`; `None` when the command or the target
    /// class is not one of them, so the caller tries its other routes.
    pub(super) fn level_flow_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        // T09-772 (`SetText(configuration, text, repeat)` of a player or a camera): a title
        // written over the screen; without a configuration the original writes nothing
        // (T09-540). Stand-in: it is shown to everybody as a message line for
        // [`SCRIPT_TEXT_SECONDS`], not with the text effect's own looks and length.
        if name == "SetText" {
            let configured = !matches!(args.first(), None | Some(MacroValue::Null));
            let text = args.get(1).and_then(MacroValue::as_str).unwrap_or("");
            if configured && !text.is_empty() {
                self.flow_push_message(ScriptMessage {
                    player: ScriptMessage::everyone(),
                    speaker: Speaker::Player,
                    sound: None,
                    text: text.to_string(),
                    stay: SCRIPT_TEXT_SECONDS,
                    jingle: None,
                    clear: false,
                    puppet: None,
                });
            }
            return Some(ActionOutcome::Done);
        }
        if targets.iter().all(|t| self.movers.contains_key(t)) {
            return self.flow_mover_action(targets, name, args);
        }
        if targets.iter().all(|t| self.players.contains_key(t)) {
            return self.flow_player_action(targets, name, args);
        }
        if matches!(name, "Disappear" | "Appear") {
            return self.appear_action(targets, name, args);
        }
        if name == "EnableUsage" || name == "DisableUsage" {
            // Door, static model and puppet each set or clear one flag bit.
            let known = |s: &Self, t: &EntityId| {
                s.doors.contains_key(t)
                    || s.puppets.contains_key(t)
                    || s.model.world().class_of(*t).is_ok()
            };
            if targets.iter().all(|t| known(self, t)) {
                for &t in targets {
                    if name == "EnableUsage" {
                        self.flow.usage.insert(t);
                    } else {
                        self.flow.usage.remove(&t);
                    }
                    self.set_ride_usage(t, name == "EnableUsage");
                }
                return Some(ActionOutcome::Done);
            }
            return None;
        }
        let kind = {
            let first = *targets.first()?;
            let kind = *self.flow.kinds.get(&first)?;
            targets
                .iter()
                .all(|t| self.flow.kinds.get(t) == Some(&kind))
                .then_some(kind)?
        };
        match kind {
            Kind::Objective => self.flow_objective_action(targets, name),
            Kind::Beacon => self.flow_beacon_action(targets, name),
            Kind::Secret => self.flow_secret_action(targets, name, args),
            // T08-084 (`crate::entities::portals`): kept always; only a team is moved by it.
            Kind::Portal => self.flow.portals.action(targets, name),
            Kind::Effect => self.flow_effect_action(targets, name),
            Kind::StaticSound => self.flow_sound_action(targets, name, args),
            Kind::Barrier | Kind::ForceField => self.barrier_action(targets, name),
            Kind::TextEffect => None,
        }
    }

    /// `PlayAnim`/`PlayAnimLoop`/`Start`/`Stop`/`PlayAnimWait` of `CAnimatedMoverEntity`
    /// (module docs): the first argument names the clip (T07-060, `mover_play_named`).
    fn flow_mover_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(
            name,
            "PlayAnim" | "PlayAnimLoop" | "PlayAnimWait" | "Start" | "Stop"
        ) {
            return None;
        }
        let clip = args.first().and_then(MacroValue::as_str);
        let mut latent = None;
        for &t in targets {
            match name {
                "PlayAnim" => {
                    self.mover_play_named(t, clip, false);
                    self.flow.mover_wait.insert(t, NO_WAIT);
                    self.flow_mover_set_moving(t);
                }
                "PlayAnimLoop" | "Start" => {
                    self.mover_play_named(t, clip, true);
                    self.flow.mover_wait.insert(t, NO_WAIT);
                    self.flow_mover_set_moving(t);
                }
                "PlayAnimWait" => {
                    self.mover_play_named(t, clip, false);
                    let wait = self.mover_wait_len(t);
                    self.flow.mover_wait.insert(t, wait);
                    self.flow_mover_set_moving(t);
                    latent.get_or_insert(t);
                }
                _ => self.mover_stop(t),
            }
        }
        Some(latent.map_or(ActionOutcome::Done, ActionOutcome::Latent))
    }

    /// `Activate`/`MarkDone`/`MarkFailed` of `CMissionObjectiveEntity` (`secrets-objectives-
    /// beacons.md` section 3.1): no check of the previous state; the slot is the largest slot of
    /// all objectives plus one.
    fn flow_objective_action(&mut self, targets: &[EntityId], name: &str) -> Option<ActionOutcome> {
        if !matches!(name, "Activate" | "MarkDone" | "MarkFailed") {
            return None;
        }
        for &t in targets {
            let next_slot = self
                .flow
                .objectives
                .values()
                .map(|o| o.slot)
                .max()
                .map_or(0, |m| m.max(-1) + 1);
            let Some(o) = self.flow.objectives.get_mut(&t) else {
                continue;
            };
            match name {
                "Activate" => {
                    o.slot = next_slot;
                    o.state = ObjectiveState::Activated;
                }
                "MarkDone" | "MarkFailed" => {
                    if o.state == ObjectiveState::None {
                        o.slot = next_slot;
                    }
                    o.state = if name == "MarkDone" {
                        ObjectiveState::Accomplished
                    } else {
                        ObjectiveState::Failed
                    };
                }
                _ => unreachable!("checked above"),
            }
            self.flow_announce_objective(t, name);
        }
        Some(ActionOutcome::Done)
    }

    /// The state functions `StateActivate`/`StateAccomplished`/`StateFailed` (section 3.2; the
    /// original runs them 0.00001 s after the command, the same tick here): when the spoken text is
    /// set (and, for the two endings, the notify flag), Netricsa says it to the player after the
    /// jingle and the icon's wait. A silent change announces nothing: that is every retail objective
    /// whose record leaves these empty.
    fn flow_announce_objective(&mut self, id: EntityId, command: &str) {
        let Some(notice) = self.flow.objective_notices.get(&id) else {
            return;
        };
        let (line, jingle_wait) = match command {
            "Activate" => (&notice.activated, 0.0),
            "MarkDone" => (&notice.accomplished, notice.accomplished.jingle_period),
            _ => (&notice.failed, notice.failed.jingle_period),
        };
        if line.say.is_empty() || !line.notify {
            return;
        }
        let wait = if line.jingle.is_some() {
            jingle_wait
        } else {
            0.0
        } + notice.icon_period;
        let message = ScriptMessage {
            // T08-055: an objective is the team's: every seat is told.
            player: ScriptMessage::everyone(),
            speaker: Speaker::Netricsa,
            sound: line.speech.clone(),
            text: line.say.clone(),
            stay: line.stay,
            jingle: line.jingle.clone(),
            clear: false,
            puppet: None,
        };
        if wait <= 0.0 {
            self.flow_push_message(message);
        } else {
            let due = due_tick_after(self.flow.clock, wait, TRIGGER_TICK_HZ);
            self.flow.delayed_lines.push((due, message));
        }
    }

    /// Queue a line for the HUD, dropping the oldest when too many are pending.
    pub(crate) fn flow_push_message(&mut self, message: ScriptMessage) {
        if let Some(tap) = &mut self.tap_messages
            && tap.len() < MAX_PENDING_MESSAGES
        {
            tap.push(message.clone());
        }
        if self.flow.messages.len() >= MAX_PENDING_MESSAGES {
            self.flow.messages.remove(0);
        }
        self.flow.messages.push(message);
    }

    /// What a `ClearConversation` to every player does, for a scene that was cut short (T10-196). **Stand-in:** the original's
    /// scripts decide what a user break clears (they get the `UserBreak` event); whether one of a level does is not known.
    pub(crate) fn clear_conversation(&mut self) {
        self.flow_push_message(ScriptMessage::clearing(ScriptMessage::everyone()));
    }

    /// `AddBeacon`/`SetCurrentBeacon` of `CNavigationalBeaconEntity` (section 4).
    fn flow_beacon_action(&mut self, targets: &[EntityId], name: &str) -> Option<ActionOutcome> {
        match name {
            "AddBeacon" => {
                for &t in targets {
                    self.flow.beacons.insert(t, true);
                }
            }
            "SetCurrentBeacon" => {
                for active in self.flow.beacons.values_mut() {
                    *active = false;
                }
                for &t in targets {
                    self.flow.beacons.insert(t, true);
                }
            }
            _ => return None,
        }
        Some(ActionOutcome::Done)
    }

    /// `MarkFulfilled(finder)` of `CSecretEntity` (section 2.1): a second call does nothing; else
    /// the found counter goes up and the finder is told: the jingle, and Netricsa saying the
    /// secret's message as for `SayNetricsa` (T09-286). Without a finder it is the local player.
    fn flow_secret_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if name != "MarkFulfilled" {
            return None;
        }
        let named = match args.first() {
            Some(&MacroValue::Entity(e)) if self.players.contains_key(&e) => Some(e),
            _ => None,
        };
        for &t in targets {
            // With no finder named it is the player closest to the secret.
            let finder = named
                .or_else(|| {
                    let at = self.entity_position(t)?;
                    self.closest_player(at, f32::MAX)
                })
                .unwrap_or_else(|| super::player_entity_id(self.acting_slot));
            let Some(found) = self.flow.secrets.get_mut(&t) else {
                continue;
            };
            if *found {
                continue;
            }
            *found = true;
            self.flow.secrets_found += 1;
            let notice = self
                .flow
                .secret_notices
                .get(&t)
                .cloned()
                .unwrap_or_default();
            self.flow_push_message(ScriptMessage {
                player: finder,
                speaker: Speaker::Netricsa,
                sound: notice.speech,
                text: notice.text,
                stay: notice.stay,
                jingle: notice.jingle,
                clear: false,
                puppet: None,
            });
        }
        Some(ActionOutcome::Done)
    }

    /// `Start`/`Stop`/`Terminate`/`EnableEmitting`/`DisableEmitting` of the effect entity
    /// (`CParticleEffectEntity`): every one is refused (an error line in the original) when auto
    /// start is on. `Start` and `EnableEmitting` set the emitting flag, `Stop`, `Terminate` and
    /// `DisableEmitting` clear it; `Start`, `Stop` and `Terminate` also move the effect to state
    /// 1, 3 and 2 (terminating).
    fn flow_effect_action(&mut self, targets: &[EntityId], name: &str) -> Option<ActionOutcome> {
        let (state, emitting) = match name {
            "Start" => (Some(EffectState::Started), true),
            "Stop" => (Some(EffectState::Stopped), false),
            "Terminate" => (Some(EffectState::Terminating), false),
            "EnableEmitting" => (None, true),
            "DisableEmitting" => (None, false),
            _ => return None,
        };
        for &t in targets {
            if self.flow.effect_auto.get(&t).copied().unwrap_or(false) {
                continue;
            }
            if let Some(state) = state {
                self.flow.effects.insert(t, state);
            }
            if state == Some(EffectState::Started) {
                let starts = self.flow.effect_starts.entry(t).or_default();
                *starts = starts.wrapping_add(1);
                self.flow.effect_started_at.insert(t, self.flow.clock);
            }
            self.flow.emitting.insert(t, emitting);
            // The effect's own sound goes with it (T09-292).
            if let Some(&loops) = self.flow.effect_sounds.get(&t) {
                let (mode, command) = match (emitting, loops) {
                    (true, true) => (StaticSoundMode::Looping, StaticSoundCommand::PlayLooping(t)),
                    (true, false) => (StaticSoundMode::Once, StaticSoundCommand::PlayOnce(t)),
                    (false, _) => (StaticSoundMode::Stopped, StaticSoundCommand::Stop(t)),
                };
                self.flow.sounds.insert(t, mode);
                self.flow.sound_commands.push(command);
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `parent` is destroyed: every effect that hangs on it goes to state 2, terminating, and its sound stops
    /// (`CParticleEffectEntity::ExecuteDestruction`), auto start or not.
    pub(super) fn flow_parent_destroyed(&mut self, parent: EntityId) {
        let Some(effects) = self.flow.effect_children.get(&parent).cloned() else {
            return;
        };
        for id in effects {
            self.flow.effects.insert(id, EffectState::Terminating);
            self.flow.emitting.insert(id, false);
            if self.flow.effect_sounds.contains_key(&id) {
                self.flow.sounds.insert(id, StaticSoundMode::Stopped);
                self.flow.sound_commands.push(StaticSoundCommand::Stop(id));
            }
        }
    }

    /// `PlayOnce`/`PlayLooping`/`Stop`/`StopLooping` of the static sound: refused when autoplay
    /// is on. `StopLooping` only ends a looping sound.
    fn flow_sound_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(
            name,
            "PlayOnce" | "PlayOnceWait" | "PlayLooping" | "Stop" | "StopLooping"
        ) {
            return None;
        }
        let mut latent = None;
        for &t in targets {
            if self.flow.sound_auto.get(&t).copied().unwrap_or(false) {
                continue;
            }
            let length = self.flow.sound_lengths.get(&t).copied();
            let clock = self.flow.clock;
            let mode = self.flow.sounds.entry(t).or_default();
            let command = match name {
                "PlayOnce" => {
                    *mode = StaticSoundMode::Once;
                    // `StatePlayOnce` schedules the stop after the sound's length.
                    if let Some(length) = length {
                        let due = due_tick_after(clock, length, TRIGGER_TICK_HZ);
                        self.flow.thinks.set(t, due, THINK_SOUND_STOP);
                    }
                    StaticSoundCommand::PlayOnce(t)
                }
                "PlayOnceWait" => {
                    // `PlayOnceWait(fade_in, fade_out)`: both at least 0, then at most the
                    // sound's length (`OnPlayWaitingSoundBegin`).
                    let fade = |i: usize| {
                        args.get(i)
                            .and_then(MacroValue::number)
                            .map_or(0.0, |v| (v as f32).max(0.0))
                    };
                    // The time it takes at the entity's pitch (the channel's playing length). Stand-in: the
                    // random part of the pitch, which the sound's player draws, is left out.
                    let pitch = self
                        .flow
                        .sound_setups
                        .iter()
                        .find(|s| s.entity == t)
                        .map_or(1.0, |s| s.pitch.clamp(0.1, 4.0));
                    let length = length.unwrap_or(0.0).max(0.0) / pitch;
                    let (fade_in, fade_out) = (fade(0).min(length), fade(1).min(length));
                    *mode = StaticSoundMode::OnceWait;
                    let due = due_tick_after(clock, length, TRIGGER_TICK_HZ);
                    self.flow.thinks.set(t, due, THINK_SOUND_WAIT_END);
                    latent.get_or_insert(t);
                    StaticSoundCommand::PlayOnceWait(t, fade_in, fade_out)
                }
                "PlayLooping" => {
                    *mode = StaticSoundMode::Looping;
                    StaticSoundCommand::PlayLooping(t)
                }
                "Stop" => {
                    *mode = StaticSoundMode::Stopped;
                    StaticSoundCommand::Stop(t)
                }
                _ => {
                    if *mode == StaticSoundMode::Looping {
                        *mode = StaticSoundMode::Stopped;
                    }
                    StaticSoundCommand::StopLooping(t)
                }
            };
            self.flow.sound_commands.push(command);
        }
        Some(latent.map_or(ActionOutcome::Done, ActionOutcome::Latent))
    }

    /// Tell the world how long (seconds) the sound of static sound entity `entity` is, as read
    /// from the sound file's header: what `PlayOnceWait` waits for and `PlayOnce` ends after.
    /// Unknown lengths count as 0 (module docs).
    pub fn set_static_sound_length(&mut self, entity: EntityId, seconds: f32) {
        if seconds.is_finite() && seconds >= 0.0 {
            self.flow.sound_lengths.insert(entity, seconds);
        }
    }

    /// The length given to [`Self::set_static_sound_length`], if any.
    #[must_use]
    pub fn static_sound_length(&self, entity: EntityId) -> Option<f32> {
        self.flow.sound_lengths.get(&entity).copied()
    }

    /// Whether effect `id` is emitting (`None` when it is not an effect).
    #[must_use]
    pub fn effect_emitting(&self, id: EntityId) -> Option<bool> {
        self.flow.emitting.get(&id).copied()
    }

    /// `SayNetricsa`/`SayPlayer`/`SayPuppet`/`ShowNetricsaIcon`/`HideNetricsaIcon`/`ClearConversation` on a player.
    fn flow_player_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        let speaker = match name {
            "SayNetricsa" => Some(Speaker::Netricsa),
            "SayPlayer" => Some(Speaker::Player),
            "SayPuppet" => Some(Speaker::Puppet),
            "ShowNetricsaIcon" | "HideNetricsaIcon" => None,
            // T09-538 (`CPlayerPuppetEntity::ClearConversation`): the player's two voices are
            // stopped and the line on show goes; lines said after it are heard.
            "ClearConversation" => {
                for &t in targets {
                    self.flow_push_message(ScriptMessage::clearing(t));
                }
                return Some(ActionOutcome::Done);
            }
            _ => return None,
        };
        // T06-069: `SayPuppet` names the character first; one that is not there says nothing.
        let (puppet, args) = match (name, args) {
            ("SayPuppet", [MacroValue::Entity(who), said @ ..]) => (Some(*who), said),
            ("SayPuppet", _) => return Some(ActionOutcome::Done),
            _ => (None, args),
        };
        for &t in targets {
            if let Some(speaker) = speaker {
                // `(sound, text, stay)`: the sound may be absent (`NULL`).
                let sound = args
                    .first()
                    .and_then(MacroValue::as_str)
                    .map(str::to_string);
                let text = args
                    .get(1)
                    .and_then(MacroValue::as_str)
                    .unwrap_or_default()
                    .to_string();
                let stay = args
                    .get(2)
                    .and_then(MacroValue::number)
                    .map_or(0.0, |v| v as f32);
                self.flow_push_message(ScriptMessage {
                    player: t,
                    speaker,
                    sound,
                    text,
                    stay,
                    jingle: None,
                    clear: false,
                    puppet,
                });
            } else if name == "ShowNetricsaIcon" {
                self.flow.icon_shown.insert(t);
            } else {
                self.flow.icon_shown.remove(&t);
            }
        }
        Some(ActionOutcome::Done)
    }

    /// Count a script action no handler took, by name and the class of its first target.
    pub(super) fn note_unsupported_action(&mut self, targets: &[EntityId], name: &str) {
        let registry = self.model.world().registry();
        let class = targets
            .first()
            .and_then(|t| self.model.world().class_of(*t).ok())
            .and_then(|c| registry.class_name(c))
            .unwrap_or("?");
        *self
            .flow
            .unsupported_by_class
            .entry(format!("{name} on {class}"))
            .or_insert(0) += 1;
    }

    /// Script actions no handler took, by `"Name on Class"` (the class of the first target).
    #[must_use]
    pub fn unsupported_actions_by_class(&self) -> &BTreeMap<String, usize> {
        &self.flow.unsupported_by_class
    }

    // ---- what the rest of the game reads -------------------------------------------------

    /// A mission objective's state and slot (`None` for any other entity).
    #[must_use]
    pub fn objective(&self, id: EntityId) -> Option<Objective> {
        self.flow.objectives.get(&id).copied()
    }

    /// Every objective that is not in state 0, by slot (largest first, the Netricsa page's own
    /// order, `secrets-objectives-beacons.md` section 3.3).
    #[must_use]
    pub fn listed_objectives(&self) -> Vec<(EntityId, Objective)> {
        let mut v: Vec<_> = self
            .flow
            .objectives
            .iter()
            .filter(|(_, o)| o.state != ObjectiveState::None)
            .map(|(&id, &o)| (id, o))
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.1.slot));
        v
    }

    /// The text an objective lists on Netricsa's mission page (`en_strObjAdded`, `secrets-objectives-beacons.md`
    /// section 3.3); empty for an objective that has none and for any other entity.
    #[must_use]
    pub fn objective_text(&self, id: EntityId) -> &str {
        self.flow
            .objective_texts
            .get(&id)
            .map_or("", String::as_str)
    }

    /// Whether a navigation beacon is active.
    #[must_use]
    pub fn beacon_active(&self, id: EntityId) -> bool {
        self.flow.beacons.get(&id).copied().unwrap_or(false)
    }

    /// Every active beacon (`SetCurrentBeacon` leaves at most the beacons `AddBeacon` added).
    pub fn active_beacons(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.flow
            .beacons
            .iter()
            .filter(|(_, a)| **a)
            .map(|(&id, _)| id)
    }

    /// Where the Use key's markers belong now: the active beacons, and the open objectives the level shows on the
    /// scanner (T09-092).
    #[must_use]
    pub fn way_markers(&self) -> Vec<WayMarker> {
        let at = |id: EntityId, kind| {
            let position = self.model.world_transform(id).ok()?.translation;
            Some(WayMarker {
                position: Vec3::from(position),
                kind,
            })
        };
        let objectives = self.flow.scanner_objectives.iter().filter(|id| {
            self.flow
                .objectives
                .get(id)
                .is_some_and(|o| o.state == ObjectiveState::Activated)
        });
        self.active_beacons()
            .filter_map(|id| at(id, WayMarkerKind::Beacon))
            .chain(objectives.filter_map(|&id| at(id, WayMarkerKind::Objective)))
            .collect()
    }

    /// What the radar points to (T09-291): the active beacons, and the objectives the level shows on the scanner,
    /// open or failed.
    #[must_use]
    pub fn radar_points(&self) -> Vec<RadarPoint> {
        let at = |id: EntityId, kind, direction_only| {
            let position = self.model.world_transform(id).ok()?.translation;
            Some(RadarPoint {
                position: Vec3::from(position),
                kind,
                direction_only,
            })
        };
        let beacons = self.active_beacons().filter_map(|id| {
            let direction_only = self.flow.direction_only_beacons.contains(&id);
            at(id, RadarKind::Beacon, direction_only)
        });
        let objectives = self.flow.scanner_objectives.iter().filter_map(|&id| {
            let kind = match self.flow.objectives.get(&id)?.state {
                ObjectiveState::Activated => RadarKind::Objective,
                ObjectiveState::Failed => RadarKind::FailedObjective,
                _ => return None,
            };
            at(id, kind, false)
        });
        beacons.chain(objectives).collect()
    }

    /// `gs_ctSecrets`: how many secrets scripts marked fulfilled.
    #[must_use]
    pub const fn secrets_found(&self) -> u32 {
        self.flow.secrets_found
    }

    /// T08-076: a co-op client shows the host's count of secrets found (it runs no scripts, so
    /// it finds none itself); never more than the level has.
    pub fn replica_set_secrets_found(&mut self, found: u32) {
        let total = u32::try_from(self.flow.secrets.len()).unwrap_or(u32::MAX);
        self.flow.secrets_found = found.min(total);
    }

    /// Every secret of the level and whether it is found.
    pub fn secrets(&self) -> impl Iterator<Item = (EntityId, bool)> + '_ {
        self.flow.secrets.iter().map(|(&id, &found)| (id, found))
    }

    /// How many secrets this level has (the total the found counter is shown against).
    #[must_use]
    pub fn secrets_total(&self) -> usize {
        self.flow.secrets.len()
    }

    /// Every particle effect entity of the level that names a `.pfx` file, in record order (the layer that draws
    /// them polls [`Self::effect_state`] and [`Self::effect_emitting`] each frame).
    #[must_use]
    pub fn particle_effects(&self) -> &[ParticleEffectSetup] {
        &self.flow.effect_setups
    }

    /// An effect entity's state, if `id` is one.
    #[must_use]
    pub fn effect_state(&self, id: EntityId) -> Option<EffectState> {
        self.flow.effects.get(&id).copied()
    }

    /// How often a script has started effect `id`. It tells a second `Start` of a running effect,
    /// which plays it from the beginning, from no change.
    #[must_use]
    pub fn effect_starts(&self, id: EntityId) -> u32 {
        self.flow.effect_starts.get(&id).copied().unwrap_or(0)
    }

    /// After a reset of `before` to a chapter the starts count on (T09-931): an effect that ran and is started again at
    /// once is a second start to who watches, and a guest who was told of the effects has been there all along.
    pub(super) fn keep_effect_starts_of(&mut self, before: &Self) {
        self.flow
            .effect_starts
            .clone_from(&before.flow.effect_starts);
        self.flow.effects_told = before.flow.effects_told;
    }

    /// Seconds since effect `id` was last started; `None` when that is not known (it never was, or the save is
    /// older than this). Infinity for a co-op guest whose host started it before the guest came.
    #[must_use]
    pub fn effect_age(&self, id: EntityId) -> Option<f32> {
        if self.flow.effects_before.contains(&id) {
            return Some(f32::INFINITY);
        }
        let started = *self.flow.effect_started_at.get(&id)?;
        Some(self.flow.clock.saturating_sub(started) as f32 / TRIGGER_TICK_HZ as f32)
    }

    /// The state of every effect entity, for the co-op players (T08-089): one byte each, in the order of the level,
    /// which is the same on every machine. Above the state and the emitting flag stands how often scripts started it, modulo
    /// 32 (T08-159); a guest of an older version does not look at those bits, a host of one leaves them 0.
    pub(super) fn effects_net(&self) -> Vec<u8> {
        self.flow
            .effects
            .iter()
            .map(|(id, state)| {
                let state = match state {
                    EffectState::Idle => 0,
                    EffectState::Started => 1,
                    EffectState::Stopped => 2,
                    EffectState::Terminating => 3,
                };
                let emitting = self.flow.emitting.get(id).copied().unwrap_or(false);
                state | u8::from(emitting) << 2 | ((self.effect_starts(*id) & 31) as u8) << 3
            })
            .collect()
    }

    /// Put every effect in the state of the host's, `net` ([`Self::effects_net`]). A list of another length is of
    /// another level and changes nothing.
    pub(super) fn effects_follow(&mut self, net: &[u8]) {
        if net.len() != self.flow.effects.len() {
            return;
        }
        let first = !std::mem::replace(&mut self.flow.effects_told, true);
        for ((id, state), told) in self.flow.effects.iter_mut().zip(net) {
            let was = (
                *state,
                self.flow.effect_starts.get(id).copied().unwrap_or(0),
            );
            *state = match told & 3 {
                0 => EffectState::Idle,
                1 => EffectState::Started,
                2 => EffectState::Stopped,
                _ => EffectState::Terminating,
            };
            self.flow.emitting.insert(*id, told & 4 != 0);
            let starts = u32::from(told >> 3);
            self.flow.effect_starts.insert(*id, starts);
            if *state == EffectState::Started && was != (*state, starts) {
                if first {
                    self.flow.effects_before.insert(*id);
                } else {
                    self.flow.effects_before.remove(id);
                    self.flow.effect_started_at.insert(*id, self.flow.clock);
                }
            }
        }
    }

    /// A static sound entity's last command, if `id` is one.
    #[must_use]
    pub fn static_sound_mode(&self, id: EntityId) -> Option<StaticSoundMode> {
        self.flow.sounds.get(&id).copied()
    }

    /// The reverb preset in effect for a listener at `point` (`SfxEnvironment`; 0 is none): that of the smallest `CEnvSFXEntity` box
    /// that holds it (T09-426).
    #[must_use]
    pub fn sound_environment_at(&self, point: Vec3) -> u8 {
        environment_at(&self.flow.sound_environments, point)
    }

    /// The reverb regions of the level as placed, in record order.
    #[must_use]
    pub fn sound_environments(&self) -> &[SoundEnvironmentBox] {
        &self.flow.sound_environments
    }

    /// One `CEnvSFXEntity` record as a region: its preset and the box of its three edge lengths, centred on its placement.
    fn sound_environment_of(&self, record: &Record, id: EntityId) -> Option<SoundEnvironmentBox> {
        let transform = self.model.world_transform(id).ok()?;
        let owner = "CEnvSFXProperties";
        let preset = match record.find(&MemberKey::named(owner, "1")) {
            Some(RecordValue::Int(v)) => u8::try_from(*v).ok()?,
            _ => 0,
        };
        let edge = |name: &str| match record.find(&MemberKey::named(owner, name)) {
            Some(RecordValue::Float(v)) => (*v as f32).max(0.0) * 0.5,
            Some(RecordValue::Int(v)) => (*v as f32).max(0.0) * 0.5,
            _ => 0.0,
        };
        Some(SoundEnvironmentBox {
            preset,
            placement: transform,
            half_size: [edge("2"), edge("3"), edge("4")],
        })
    }

    /// Every static sound entity of the level as placed (record order), for the layer that plays them.
    #[must_use]
    pub fn static_sounds(&self) -> &[StaticSoundSetup] {
        &self.flow.sound_setups
    }

    /// The secrets `other` has found stay found here (T09-209: a death does not unfind them).
    pub(super) fn keep_secrets_of(&mut self, other: &Self) {
        self.flow.secrets.clone_from(&other.flow.secrets);
        self.flow.secrets_found = other.flow.secrets_found;
    }

    /// Which secrets are found now, for the chapter save (T09-241).
    pub(super) fn secret_save(&self) -> super::chapters::SecretSave {
        super::chapters::SecretSave {
            found: self.flow.secrets.clone(),
            count: self.flow.secrets_found,
        }
    }

    /// Put the secrets back as `save` kept them (T09-241).
    pub(super) fn restore_secrets(&mut self, save: &super::chapters::SecretSave) {
        self.flow.secrets.clone_from(&save.found);
        self.flow.secrets_found = save.count;
    }

    /// The objectives' and beacons' states now, for the chapter save (T09-210).
    pub(super) fn objective_save(&self) -> ObjectiveSave {
        ObjectiveSave {
            objectives: self.flow.objectives.clone(),
            beacons: self.flow.beacons.clone(),
        }
    }

    /// Give each objective and beacon the state `save` kept for it (`CGameInfoEntity::OnBoot`,
    /// `chapter-restore-players.md` section 3.3: by entity id, whatever chapter it belongs to).
    pub(super) fn restore_objectives(&mut self, save: &ObjectiveSave) {
        for (id, saved) in &save.objectives {
            if let Some(objective) = self.flow.objectives.get_mut(id) {
                *objective = *saved;
            }
        }
        for (id, saved) in &save.beacons {
            if let Some(active) = self.flow.beacons.get_mut(id) {
                *active = *saved;
            }
        }
    }

    /// The mission as a co-op host tells it to its clients ([`MissionSync`]).
    #[must_use]
    pub fn mission_sync(&self) -> MissionSync {
        MissionSync {
            objectives: self
                .flow
                .objectives
                .iter()
                .filter_map(|(id, o)| {
                    let state = match o.state {
                        ObjectiveState::None => return None,
                        ObjectiveState::Activated => 1,
                        ObjectiveState::Accomplished => 2,
                        ObjectiveState::Failed => 3,
                    };
                    Some((id.to_u64(), state, o.slot))
                })
                .take(MAX_SYNC_OBJECTIVES)
                .collect(),
            beacons: self
                .active_beacons()
                .take(MAX_SYNC_BEACONS)
                .map(EntityId::to_u64)
                .collect(),
            icons: self
                .flow
                .icon_shown
                .iter()
                .take(MAX_SYNC_ICONS)
                .map(|id| id.to_u64())
                .collect(),
        }
    }

    /// Make this world's mission the host's (a co-op client). An entity this world has no objective or beacon of is
    /// ignored.
    pub fn apply_mission_sync(&mut self, sync: &MissionSync) {
        for objective in self.flow.objectives.values_mut() {
            objective.state = ObjectiveState::None;
        }
        for &(id, state, slot) in &sync.objectives {
            if let Some(o) = self.flow.objectives.get_mut(&EntityId::from_u64(id)) {
                o.state = match state {
                    1 => ObjectiveState::Activated,
                    2 => ObjectiveState::Accomplished,
                    3 => ObjectiveState::Failed,
                    _ => ObjectiveState::None,
                };
                o.slot = slot;
            }
        }
        for active in self.flow.beacons.values_mut() {
            *active = false;
        }
        for &id in &sync.beacons {
            if let Some(active) = self.flow.beacons.get_mut(&EntityId::from_u64(id)) {
                *active = true;
            }
        }
        self.flow.icon_shown = sync.icons.iter().map(|&i| EntityId::from_u64(i)).collect();
    }

    /// Tell the audio layer again where the sounds stand, after a load: the loops that play, and
    /// the stops, so that an auto-starting sound that was switched off does not start again.
    pub(crate) fn replay_sounds(&mut self) {
        let commands = self
            .flow
            .sounds
            .iter()
            .filter_map(|(&id, mode)| match mode {
                StaticSoundMode::Looping => Some(StaticSoundCommand::PlayLooping(id)),
                StaticSoundMode::Stopped => Some(StaticSoundCommand::Stop(id)),
                _ => None,
            });
        self.flow.sound_commands.extend(commands);
    }

    /// Queue a command for the layer that plays the static sounds.
    pub(super) fn push_static_sound(&mut self, command: StaticSoundCommand) {
        self.flow.sound_commands.push(command);
    }

    /// Take the accepted `PlayOnce`/`PlayLooping`/`Stop`/`StopLooping` commands since the last call, in order (the audio layer plays them).
    pub fn take_static_sound_commands(&mut self) -> Vec<StaticSoundCommand> {
        let commands = std::mem::take(&mut self.flow.sound_commands);
        // T06-015b: copied for the co-op clients as they are handed to the audio layer.
        if let Some(tap) = &mut self.tap_statics {
            let room = crate::world_sounds::MAX_QUEUED.saturating_sub(tap.len());
            tap.extend(commands.iter().take(room).copied());
        }
        commands
    }

    /// T06-015b: the static sounds a script left looping, in id order.
    #[must_use]
    pub fn looping_static_sounds(&self) -> Vec<EntityId> {
        self.flow
            .sounds
            .iter()
            .filter(|&(_, &mode)| mode == StaticSoundMode::Looping)
            .map(|(&id, _)| id)
            .collect()
    }

    /// T06-015b: a host's command to a static sound, followed here (a co-op replica runs no
    /// scripts). A loop that already plays is not started again.
    pub fn inject_static_sound(&mut self, command: StaticSoundCommand) {
        use StaticSoundCommand as C;
        let (C::PlayOnce(id)
        | C::PlayOnceWait(id, ..)
        | C::PlayLooping(id)
        | C::Stop(id)
        | C::StopLooping(id)) = command;
        // A broken or hostile host may name any number of entities.
        if self.flow.sounds.len() >= 4096 && !self.flow.sounds.contains_key(&id) {
            return;
        }
        let mode = self.flow.sounds.entry(id).or_default();
        let now = match command {
            C::PlayOnce(_) => StaticSoundMode::Once,
            C::PlayOnceWait(..) => StaticSoundMode::OnceWait,
            C::PlayLooping(_) if *mode == StaticSoundMode::Looping => return,
            C::PlayLooping(_) => StaticSoundMode::Looping,
            C::Stop(_) | C::StopLooping(_) => StaticSoundMode::Stopped,
        };
        *mode = now;
        self.flow.sound_commands.push(command);
    }

    /// Whether `EnableUsage` switched usage on for `id` (and `DisableUsage` has not since).
    #[must_use]
    pub fn usage_enabled(&self, id: EntityId) -> bool {
        self.flow.usage.contains(&id)
    }

    /// The lines scripts made players say since the last [`Self::take_script_messages`].
    #[must_use]
    pub fn script_messages(&self) -> &[ScriptMessage] {
        &self.flow.messages
    }

    /// Lines a loaded game says again (T09-875): those of the conversation that a save found being said, put after
    /// whatever the loaded state had waiting.
    pub fn say_again(&mut self, lines: Vec<ScriptMessage>) {
        self.flow.messages.extend(lines);
    }

    /// Take the pending lines (the HUD layer shows them).
    pub fn take_script_messages(&mut self) -> Vec<ScriptMessage> {
        std::mem::take(&mut self.flow.messages)
    }

    /// Whether `player`'s Netricsa icon is shown right now.
    #[must_use]
    pub fn netricsa_icon_shown(&self, player: EntityId) -> bool {
        self.flow.icon_shown.contains(&player)
    }
}

#[cfg(test)]
#[path = "entities_level_flow_tests.rs"]
mod tests;
