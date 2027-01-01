//! The one-shot events of a co-op game (T08-037): what a client cannot read from a snapshot
//! because it is momentary.
//!
//! **Host.** While a host has remote players seated (and only then: a lone player pays nothing)
//! the session copies what it already makes for its own presentation: the world's sounds, the
//! voices of puppets, the fight's effects, the lines scripts make players say. It also notices
//! what changed between two ticks: a puppet hurt or dead, a player hurt, dead or back, a weapon
//! of a player that fires, a checkpoint, the exit of the level. [`super::take_events`] hands them out as
//! bytes, merged (the same event at the same place in one tick is sent once) and capped
//! ([`MAX_EVENTS_PER_TICK`], the cosmetic ones dropped first, [`MAX_EVENT_BYTES`] each).
//!
//! **Replica.** [`super::apply_event`] turns each event into what the app already reads. The sounds,
//! the voices, the effects and the script lines go **into the queues of the session itself**
//! (`GameplayWorld::take_world_sounds`, `drain_sound_requests`, `take_script_messages`,
//! `PlaySession::take_combat_fx`), so the app plays them with no new code. What has no such queue
//! (a player hurt, a pickup that someone took, a message, ...) waits in
//! [`super::PlaySession::take_replica_events`], for the app to turn into HUD and sound.
//!
//! **Stand-ins.** A puppet's "hit" has no kind in the data: it is a loss of health, heavy from
//! [`HEAVY_HIT`]. A remote player's weapon is reported when it fires, up to twelve times a second
//! (T08-175); one whose sound is a loop (the minigun, the saw, the beam gun) on the first tick the fire key is down and
//! then every [`FIRE_REPEAT`] seconds, and so is every weapon of a host whose app does not tell the shots. The bones of a broken model are not
//! sent. The steps, jumps and landings of other players are not sent: every machine derives them from the
//! replicated body ([`crate::seat_feel`], T08-063); pain and death cries come from the player events.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;

use super::{Reader, Writer};
use crate::combat_fx::{
    BulletTrail, CombatFx, CorpseSink, DeathBurst, ProjectileBurst, ProjectileContact,
    ProjectileSource, PropLanding, PuppetWater, Surface, SurfaceImpact,
};
use crate::coop::PlayerSlot;
use crate::debris::ModelBreak;
use crate::entities::{
    MAX_SYNC_BEACONS, MAX_SYNC_ICONS, MAX_SYNC_OBJECTIVES, MacroAnimMode, MissionSync, NetClip,
    NetClips, ScriptMessage, Speaker, StaticSoundCommand,
};
use crate::model_clips::params_file;
use crate::play::DeathCause;
use crate::projectile::ProjectileId;
use crate::weapon_contact::{BEAM_EVENT, SAW_EVENT};
use crate::world_sounds::WorldSound;
use ss2_physics::query::PhysMaterialId;

/// Revision of the bytes of the events. **Raise it (never lower it) with every new tag and every changed layout**: it is
/// part of the number the connect handshake carries (T08-080). The test `the_event_layout_is_pinned` fails when the
/// bytes change without it.
pub const LAYOUT: u16 = 13;

/// The most bytes of one event (the transport carries at most 900).
pub const MAX_EVENT_BYTES: usize = 900;

/// The most events one [`take_events`](super::take_events) hands out; the cosmetic ones give way
/// first.
pub const MAX_EVENTS_PER_TICK: usize = 48;

/// The longest text of an event, bytes.
const MAX_TEXT: usize = 160;

/// A puppet's loss of health at which its hit counts as heavy.
pub const HEAVY_HIT: f32 = 30.0;

/// Seconds between two reports of a weapon whose key stays down.
pub const FIRE_REPEAT: f32 = 0.2;

/// One thing that happened once.
#[derive(Clone, Debug, PartialEq)]
pub enum NetEvent {
    /// A line for the message area.
    Message(String),
    /// A sound at a place, by the name of its file.
    Sound {
        /// The sound file.
        name: String,
        /// Where it is heard.
        at: Vec3,
    },
    /// A phase of a model broke: its destruction sounds (a [`WorldSound::Broke`]).
    Broke {
        /// The `.mdl`.
        model: String,
        /// Where.
        at: Vec3,
    },
    /// A spawn effect's sound (a [`WorldSound::Spawned`]).
    Spawned {
        /// The sound file.
        sound: String,
        /// Where.
        at: Vec3,
    },
    /// A script made a character say something (a [`WorldSound::Voice`]).
    Voice {
        /// The host's entity of the character.
        entity: u64,
        /// The sound file.
        sound: String,
        /// Where.
        at: Vec3,
        /// How loud, 0 to 1.
        volume: f32,
        /// The pitch.
        pitch: f32,
        /// The random variation of the pitch.
        variation: f32,
    },
    /// A projectile delivered its spawnee (a [`WorldSound::Delivered`]).
    Delivered {
        /// The parameter file.
        projectile: String,
        /// Where.
        at: Vec3,
    },
    /// A puppet without shots clicked (a [`WorldSound::Click`]).
    Click {
        /// The sound file.
        sound: String,
        /// Where.
        at: Vec3,
    },
    /// A scheme sound a puppet says.
    PuppetSound {
        /// The host's entity of the puppet.
        entity: u64,
        /// Its parameter file.
        params_path: Option<String>,
        /// The scheme event.
        scheme: String,
        /// Where it stood.
        at: Vec3,
    },
    /// A projectile burst.
    Burst {
        /// The parameter file's key.
        source: u64,
        /// Fire power, 0 to 1.
        fire_power: f32,
        /// Where.
        at: Vec3,
        /// Which way it flew.
        direction: Vec3,
        /// What it touched: point, normal, material.
        contact: Option<(Vec3, Vec3, u16)>,
        /// How fast it flew, which the pieces of its model take (T09-829).
        velocity: Vec3,
    },
    /// A pellet met a surface.
    Impact {
        /// What it met.
        surface: NetSurface,
        /// Where.
        point: Vec3,
        /// The surface's normal.
        normal: Vec3,
        /// Which way the pellet flew.
        direction: Vec3,
        /// Whose shot it was: his own machine shows it by itself (T08-093).
        seat: Option<PlayerSlot>,
    },
    /// A puppet exploded as it died.
    Death {
        /// The host's entity.
        entity: u64,
        /// Its parameter file.
        params_path: String,
        /// Where its model stood.
        transform: ss2_core::math::Mat4,
        /// Its stretch.
        stretch: f32,
        /// The push of the blast.
        impulse: f32,
        /// Its upward share.
        up_ratio: f32,
        /// Full strength up to here.
        hotspot: f32,
        /// Nothing from here.
        falloff: f32,
        /// How fast it moved, which its pieces take (T09-829).
        velocity: Vec3,
    },
    /// A model broke into debris.
    ModelBroke {
        /// The `.mdl`.
        model: String,
        /// Its origin.
        position: Vec3,
        /// Its rotation.
        rotation: Quat,
        /// Its size factor.
        stretch: f32,
        /// How fast it moved, which its pieces take (T09-829).
        velocity: Vec3,
    },
    /// A corpse starts to sink.
    CorpseSink {
        /// Where it lies.
        position: Vec3,
        /// The size of its effect.
        size: f32,
    },
    /// A flame touched a model.
    ModelFlame {
        /// Where.
        point: Vec3,
    },
    /// A puppet died.
    PuppetDied {
        /// The host's entity.
        id: u64,
    },
    /// A puppet was hurt and lives: its hit reaction.
    PuppetHit {
        /// The host's entity.
        id: u64,
        /// A big loss of health ([`HEAVY_HIT`]).
        heavy: bool,
    },
    /// A player took an item: that player's message and sound.
    PickedUp {
        /// Who.
        slot: PlayerSlot,
        /// The item's `.mdl` (its sound scheme's `Pickup`).
        model: String,
    },
    /// A seat's pickup, with what it gave: the HUD line of the client that owns the seat (T08-045).
    ItemTaken {
        /// Who.
        slot: PlayerSlot,
        /// What the item did.
        effect: crate::items::ItemEffect,
        /// The player can take no more of it now (the line says "full").
        full: bool,
    },
    /// A player said something (T10-014b).
    Chat {
        /// Who.
        slot: PlayerSlot,
        /// The words, at most [`MAX_CHAT_CHARS`].
        text: String,
    },
    /// A player marked a place for the team (T09-012).
    Ping {
        /// Who.
        slot: PlayerSlot,
        /// The place.
        at: Vec3,
        /// An enemy stands there.
        enemy: bool,
    },
    /// A player died.
    PlayerDied {
        /// Who.
        slot: PlayerSlot,
        /// Of what (T10-077).
        cause: DeathCause,
    },
    /// A player came back.
    PlayerRespawned {
        /// Who.
        slot: PlayerSlot,
    },
    /// A player was hurt and lives.
    PlayerHurt {
        /// Who.
        slot: PlayerSlot,
        /// How many points were lost.
        amount: u16,
        /// A unit vector towards what hurt them, in the world's frame; `None` for harm with no
        /// direction (T08-079).
        from: Option<Vec3>,
    },
    /// A player's weapon fires: the sound and the flash of it.
    WeaponFired {
        /// Who.
        slot: PlayerSlot,
        /// The weapon in hand.
        weapon: u16,
    },
    /// A player's Serious Bomb went off: the white-out and its sound (T08-048).
    BombExploded {
        /// Who threw it.
        slot: PlayerSlot,
    },
    /// A chapter began: the team's checkpoint.
    Checkpoint,
    /// Every player died (or the team went back to the chapter): the host made its world again
    /// from the level and the chapter's save (T08-057). A key event.
    ChapterRestored {
        /// The chapter the level went back to (the null id: the level has none).
        chapter: u64,
    },
    /// Every player is out of lives (T08-023b): a key event for the clients' "Game over". The
    /// host's own screen decides what comes next; a restore ([`Self::ChapterRestored`]) or a
    /// player's return ends it.
    TeamOutOfLives,
    /// T08-075: a script camera began to play (the host's `current_camera`): the camera entity (the level's own
    /// id, the same on every machine) and the clip it plays. A client plays the clip from its own data. A key event.
    CameraStarted {
        /// The camera entity.
        camera: u64,
        /// The clip's name.
        clip: String,
    },
    /// T08-075: the camera that played stopped (it ended, a break stopped it, or the script did). A key event.
    CameraEnded,
    /// The level is over: the next one's path.
    LevelExit(String),
    /// T09-269: the scripts ended the campaign (`macTheEndSequence`): every screen plays the outro, the
    /// statistics and this ending movie (an install path; empty: none), then goes back to the menu.
    CampaignEnd(String),
    /// A line a script made a player say.
    Say(ScriptMessage),
    /// T09-775: the host's mission (objectives, beacons, Netricsa's icon), told when it changes and with the roster.
    /// A key event.
    Mission(MissionSync),
    /// The names of the seated players (T08-069): sent when seats change and now and then, so a client that loaded
    /// a level or joined late learns them. Each name is at most [`MAX_NAME_CHARS`] characters.
    Roster(Vec<(PlayerSlot, String)>),
    /// Who the players look like (T09-009, [`crate::player_look`]); a seat that is not listed is Sam. Sent with the roster.
    Looks(Vec<(PlayerSlot, String)>),
    /// T08-076: the host's music (which slot plays, what each slot starts with and how loud), told when it
    /// changes and with the roster, so a client that joined late hears what the host's scripts started. A key event.
    Music(crate::music::MusicSync),
    /// T08-023b: the host's difficulty (its index in [`crate::difficulty::Difficulty::ALL`]), sent with the roster:
    /// the difficulty of a co-op game is the host's, and a client's menus (the level statistics, the saves) show it.
    /// A key event.
    Difficulty(u8),
    /// T06-015b: a command a script gave one of the level's sound entities (the level's own id). A key event.
    StaticSound(StaticSoundCommand),
    /// T06-015b: every sound entity the host has looping, told with the roster, so a client that joined late or
    /// missed a command agrees. At most [`MAX_STATIC_LOOPS`]. A key event.
    StaticLoops(Vec<u64>),
    /// T08-077: what the host's scripts play on static models and characters, an entry per entity (no clips: stopped).
    /// Told when it changes and again with the roster; made by `pack_clips`. A key event.
    ScriptClips(Vec<NetClips>),
    /// T06-015b: a prop landed hard (its particles and its sound).
    PropLand {
        /// What it met.
        surface: NetSurface,
        /// Where.
        point: Vec3,
        /// The surface's normal.
        normal: Vec3,
        /// The size of the effect.
        stretch: f32,
        /// How hard, 0 to 1.
        strength: f32,
    },
    /// T08-089: a character's tool flew off as a piece of debris (its club as it dies, its broken shield).
    ToolFlew(crate::puppet_tools::FlungTool),
    /// T08-096: the host turned a player's view (a respawn, a teleport, a ride).
    View {
        /// Whose.
        slot: PlayerSlot,
        /// Radians.
        yaw: f32,
        /// Radians.
        pitch: f32,
    },
    /// T08-093: a one-shot effect: what an enemy appears in, a beam that ends in the air.
    Effect {
        /// The `.pfx` file.
        effect: String,
        /// Where.
        at: Vec3,
        /// Which way it faces.
        rotation: Quat,
        /// Its size factor.
        stretch: f32,
        /// As in [`NetEvent::Impact`].
        seat: Option<PlayerSlot>,
    },
    /// T08-093: a saw or a beam touched a surface.
    Touch {
        /// The beam, else the saw.
        beam: bool,
        /// What it met.
        surface: NetSurface,
        /// Where.
        point: Vec3,
        /// The surface's normal.
        normal: Vec3,
        /// Which way the ray ran.
        direction: Vec3,
        /// As in [`NetEvent::Impact`].
        seat: Option<PlayerSlot>,
    },
    /// T08-093: the tracer of a bullet.
    Trail {
        /// Where it starts.
        start: Vec3,
        /// Which way it flies.
        direction: Vec3,
        /// How far.
        length: f32,
        /// A moving trail, else a static one.
        moving: bool,
        /// As in [`NetEvent::Impact`].
        seat: Option<PlayerSlot>,
    },
    /// T08-093: a diving player breathes out.
    Bubbles {
        /// The eye.
        at: Vec3,
        /// Which way it looks.
        rotation: Quat,
        /// As in [`NetEvent::Impact`].
        seat: Option<PlayerSlot>,
    },
    /// T08-093: a puppet under water breathes out or drowns.
    PuppetWater {
        /// Its parameter file.
        params_path: String,
        /// It drowns, else it breathes out.
        drown: bool,
        /// Its eye.
        at: Vec3,
        /// Which way it looks.
        rotation: Quat,
    },
    /// T08-089: a prop fell into water.
    PropSplash {
        /// Where, at the surface.
        point: Vec3,
        /// The size of the effect.
        stretch: f32,
    },
}

/// The most loops of one [`NetEvent::StaticLoops`] (they must fit [`MAX_EVENT_BYTES`]).
pub const MAX_STATIC_LOOPS: usize = 100;

/// The most clips of one entity that are sent (the newest ones).
const MAX_ENTITY_CLIPS: usize = 4;

/// The bytes of an entry of [`NetEvent::ScriptClips`].
fn clips_size(clips: &NetClips) -> usize {
    clips
        .clips
        .iter()
        .map(|c| 4 + clip(&c.clip).len() + 21)
        .sum::<usize>()
        + 9
}

/// `entities` in as few lists as fit [`MAX_EVENT_BYTES`] each, one [`NetEvent::ScriptClips`] a list, in order.
pub(super) fn pack_clips(
    entities: impl IntoIterator<Item = NetClips>,
) -> impl Iterator<Item = Vec<NetClips>> {
    let mut entities = entities.into_iter().map(|mut e| {
        let extra = e.clips.len().saturating_sub(MAX_ENTITY_CLIPS);
        e.clips.drain(..extra);
        e
    });
    let mut held = None;
    std::iter::from_fn(move || {
        let mut list = Vec::new();
        // The tag and the count.
        let mut size = 2;
        while let Some(e) = held.take().or_else(|| entities.next()) {
            if !list.is_empty()
                && (size + clips_size(&e) > MAX_EVENT_BYTES || list.len() == usize::from(u8::MAX))
            {
                held = Some(e);
                break;
            }
            size += clips_size(&e);
            list.push(e);
        }
        (!list.is_empty()).then_some(list)
    })
}

/// The longest thing a player can say, characters (T10-014b; four bytes each at most, within [`MAX_EVENT_BYTES`]).
pub const MAX_CHAT_CHARS: usize = 200;

/// `q` as a rotation; none at all when it is not one.
fn unit_turn(q: Quat) -> Quat {
    if q.length_squared() > 1e-6 && q.is_finite() {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// The longest music track path of a [`NetEvent::Music`], bytes (six of them must fit [`MAX_EVENT_BYTES`]).
const MAX_MUSIC_PATH: usize = 110;

/// The longest player name of a [`NetEvent::Roster`], characters.
pub const MAX_NAME_CHARS: usize = 24;

/// The surface a shot met, as sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetSurface {
    /// The static level: the physical material.
    World(u16),
    /// A puppet: its parameter file.
    Puppet(String),
    /// A prop, a door or a mover: its model.
    Model(String),
}

impl NetSurface {
    fn of(surface: &Surface) -> Self {
        match surface {
            Surface::World(m) => Self::World(m.0),
            Surface::Puppet(s) => Self::Puppet(s.clone()),
            Surface::Model(s) => Self::Model(s.clone()),
        }
    }

    fn local(&self) -> Surface {
        match self {
            Self::World(m) => Surface::World(PhysMaterialId(*m)),
            Self::Puppet(s) => Surface::Puppet(s.clone()),
            Self::Model(s) => Surface::Model(s.clone()),
        }
    }
}

/// The steps of a sent speed in a metre a second; it reaches 511 of them on each axis.
const VELOCITY_STEPS: f32 = 64.0;

/// The byte of a player's seat, 255 for nobody's.
fn write_seat(w: &mut Writer, seat: Option<PlayerSlot>) {
    w.u8(seat.map_or(u8::MAX, |s| s.0));
}

fn read_seat(r: &mut Reader<'_>) -> Option<Option<PlayerSlot>> {
    let seat = r.u8()?;
    Some((seat != u8::MAX).then_some(PlayerSlot(seat)))
}

fn write_turn(w: &mut Writer, turn: Quat) {
    for c in turn.to_array() {
        w.i16((c * 32767.0).round() as i16);
    }
}

fn read_turn(r: &mut Reader<'_>) -> Option<Quat> {
    let mut axis = || Some(f32::from(r.i16()?) / 32767.0);
    Some(unit_turn(Quat::from_xyzw(
        axis()?,
        axis()?,
        axis()?,
        axis()?,
    )))
}

fn write_velocity(w: &mut Writer, velocity: Vec3) {
    for v in velocity.to_array() {
        w.i16((v * VELOCITY_STEPS).round() as i16);
    }
}

fn read_velocity(r: &mut Reader<'_>) -> Option<Vec3> {
    let mut axis = || Some(f32::from(r.i16()?) / VELOCITY_STEPS);
    Some(Vec3::new(axis()?, axis()?, axis()?))
}

fn write_surface(w: &mut Writer, surface: &NetSurface) {
    match surface {
        NetSurface::World(m) => {
            w.u8(0);
            w.u16(*m);
        }
        NetSurface::Puppet(s) => {
            w.u8(1);
            w.string(clip(s));
        }
        NetSurface::Model(s) => {
            w.u8(2);
            w.string(clip(s));
        }
    }
}

fn read_surface(r: &mut Reader<'_>) -> Option<NetSurface> {
    Some(match r.u8()? {
        0 => NetSurface::World(r.u16()?),
        1 => NetSurface::Puppet(r.string()?),
        2 => NetSurface::Model(r.string()?),
        _ => return None,
    })
}

/// What an app reads from a replica: the same type as what crosses the network.
pub type ReplicaEvent = NetEvent;

fn clip(text: &str) -> &str {
    if text.len() <= MAX_TEXT {
        return text;
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

impl NetEvent {
    /// The game files the event names, for the caches that keep what they read of one.
    pub(super) fn file_names(&self) -> Vec<&str> {
        let of_surface = |surface| match surface {
            &NetSurface::World(_) => None,
            NetSurface::Puppet(name) | NetSurface::Model(name) => Some(name.as_str()),
        };
        match self {
            Self::Sound { name, .. } => vec![name],
            Self::Broke { model, .. }
            | Self::ModelBroke { model, .. }
            | Self::PickedUp { model, .. } => vec![model],
            Self::Spawned { sound, .. } | Self::Voice { sound, .. } | Self::Click { sound, .. } => {
                vec![sound]
            }
            Self::Delivered { projectile, .. } => vec![projectile],
            Self::PuppetSound {
                params_path,
                scheme,
                ..
            } => params_path
                .iter()
                .map(String::as_str)
                .chain([scheme.as_str()])
                .collect(),
            Self::Death { params_path, .. } => vec![params_path],
            Self::Impact { surface, .. }
            | Self::PropLand { surface, .. }
            | Self::Touch { surface, .. } => of_surface(surface).into_iter().collect(),
            Self::ToolFlew(tool) => vec![&tool.model],
            Self::Effect { effect, .. } => vec![effect],
            Self::Say(line) => [&line.sound, &line.jingle]
                .into_iter()
                .filter_map(|name| name.as_deref())
                .collect(),
            Self::Music(music) => (music.slots.iter())
                .filter_map(|(track, _)| track.as_deref())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Whether losing this event costs the game something (a cosmetic one is dropped first when a
    /// tick has too many).
    #[must_use]
    pub fn is_key(&self) -> bool {
        !matches!(
            self,
            Self::Sound { .. }
                | Self::Broke { .. }
                | Self::Spawned { .. }
                | Self::Voice { .. }
                | Self::Delivered { .. }
                | Self::Click { .. }
                | Self::PuppetSound { .. }
                | Self::Burst { .. }
                | Self::Impact { .. }
                | Self::Death { .. }
                | Self::ModelBroke { .. }
                | Self::CorpseSink { .. }
                | Self::ModelFlame { .. }
                | Self::PuppetHit { .. }
                | Self::WeaponFired { .. }
                | Self::PropLand { .. }
                | Self::ToolFlew { .. }
                | Self::PropSplash { .. }
                | Self::Effect { .. }
                | Self::Touch { .. }
                | Self::Trail { .. }
                | Self::Bubbles { .. }
                | Self::PuppetWater { .. }
        )
    }

    /// Whether the event is worth nothing once it is over (T08-189): a sound, a spark, a flash. What somebody says is worth
    /// hearing late, and a corpse sinks late rather than never.
    #[must_use]
    pub fn is_of_the_moment(&self) -> bool {
        !self.is_key() && !matches!(self, Self::Voice { .. } | Self::CorpseSink { .. })
    }

    /// The bytes of the event, at most [`MAX_EVENT_BYTES`].
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Self::Message(text) => {
                w.u8(1);
                w.string(clip(text));
            }
            Self::Sound { name, at } => {
                w.u8(2);
                w.string(clip(name));
                w.pos(*at);
            }
            Self::Broke { model, at } => {
                w.u8(3);
                w.string(clip(model));
                w.pos(*at);
            }
            Self::Spawned { sound, at } => {
                w.u8(4);
                w.string(clip(sound));
                w.pos(*at);
            }
            Self::Voice {
                entity,
                sound,
                at,
                volume,
                pitch,
                variation,
            } => {
                w.u8(5);
                w.u64(*entity);
                w.string(clip(sound));
                w.pos(*at);
                w.f32(*volume);
                w.f32(*pitch);
                w.f32(*variation);
            }
            Self::Delivered { projectile, at } => {
                w.u8(6);
                w.string(clip(projectile));
                w.pos(*at);
            }
            Self::Click { sound, at } => {
                w.u8(7);
                w.string(clip(sound));
                w.pos(*at);
            }
            Self::PuppetSound {
                entity,
                params_path,
                scheme,
                at,
            } => {
                w.u8(8);
                w.u64(*entity);
                w.string(clip(params_path.as_deref().unwrap_or("")));
                w.u8(u8::from(params_path.is_some()));
                w.string(clip(scheme));
                w.pos(*at);
            }
            Self::Burst {
                source,
                fire_power,
                at,
                direction,
                contact,
                velocity,
            } => {
                w.u8(9);
                w.u64(*source);
                w.f32(*fire_power);
                w.pos(*at);
                w.dir(*direction);
                w.u8(u8::from(contact.is_some()));
                if let Some((point, normal, material)) = contact {
                    w.pos(*point);
                    w.dir(*normal);
                    w.u16(*material);
                }
                write_velocity(&mut w, *velocity);
            }
            Self::Impact {
                surface,
                point,
                normal,
                direction,
                seat,
            } => {
                w.u8(10);
                write_surface(&mut w, surface);
                w.pos(*point);
                w.dir(*normal);
                w.dir(*direction);
                write_seat(&mut w, *seat);
            }
            Self::View { slot, yaw, pitch } => {
                w.u8(50);
                w.u8(slot.0);
                w.f32(*yaw);
                w.f32(*pitch);
            }
            Self::Effect {
                effect,
                at,
                rotation,
                stretch,
                seat,
            } => {
                w.u8(45);
                w.string(clip(effect));
                w.pos(*at);
                write_turn(&mut w, *rotation);
                w.f32(*stretch);
                write_seat(&mut w, *seat);
            }
            Self::Touch {
                beam,
                surface,
                point,
                normal,
                direction,
                seat,
            } => {
                w.u8(46);
                w.u8(u8::from(*beam));
                write_surface(&mut w, surface);
                w.pos(*point);
                w.dir(*normal);
                w.dir(*direction);
                write_seat(&mut w, *seat);
            }
            Self::Trail {
                start,
                direction,
                length,
                moving,
                seat,
            } => {
                w.u8(47);
                w.pos(*start);
                w.dir(*direction);
                w.f32(*length);
                w.u8(u8::from(*moving));
                write_seat(&mut w, *seat);
            }
            Self::Bubbles { at, rotation, seat } => {
                w.u8(48);
                w.pos(*at);
                write_turn(&mut w, *rotation);
                write_seat(&mut w, *seat);
            }
            Self::PuppetWater {
                params_path,
                drown,
                at,
                rotation,
            } => {
                w.u8(49);
                w.string(clip(params_path));
                w.u8(u8::from(*drown));
                w.pos(*at);
                write_turn(&mut w, *rotation);
            }
            Self::Death {
                entity,
                params_path,
                transform,
                stretch,
                impulse,
                up_ratio,
                hotspot,
                falloff,
                velocity,
            } => {
                w.u8(11);
                w.u64(*entity);
                w.string(clip(params_path));
                w.transform(transform);
                for v in [stretch, impulse, up_ratio, hotspot, falloff] {
                    w.f32(*v);
                }
                write_velocity(&mut w, *velocity);
            }
            Self::ModelBroke {
                model,
                position,
                rotation,
                stretch,
                velocity,
            } => {
                w.u8(12);
                w.string(clip(model));
                w.pos(*position);
                for c in rotation.to_array() {
                    w.f32(c);
                }
                w.f32(*stretch);
                write_velocity(&mut w, *velocity);
            }
            Self::CorpseSink { position, size } => {
                w.u8(13);
                w.pos(*position);
                w.f32(*size);
            }
            Self::ModelFlame { point } => {
                w.u8(14);
                w.pos(*point);
            }
            Self::PuppetDied { id } => {
                w.u8(15);
                w.u64(*id);
            }
            Self::PuppetHit { id, heavy } => {
                w.u8(16);
                w.u64(*id);
                w.u8(u8::from(*heavy));
            }
            Self::PickedUp { slot, model } => {
                w.u8(17);
                w.u8(slot.0);
                w.string(clip(model));
            }
            Self::ItemTaken { slot, effect, full } => {
                w.u8(25);
                w.u8(slot.0);
                w.u8(u8::from(*full));
                w.blob(&rmp_serde::to_vec(effect).unwrap_or_default());
            }
            Self::Chat { slot, text } => {
                w.u8(40);
                w.u8(slot.0);
                w.string(text);
            }
            Self::Ping { slot, at, enemy } => {
                w.u8(39);
                w.u8(slot.0);
                w.pos(*at);
                w.u8(u8::from(*enemy));
            }
            Self::PlayerDied { slot, cause } => {
                w.u8(18);
                w.u8(slot.0);
                let (kind, killer) = match cause {
                    DeathCause::Other => (0, 0),
                    DeathCause::Own => (1, 0),
                    DeathCause::Abyss => (2, 0),
                    DeathCause::Fall => (3, 0),
                    DeathCause::Cold => (4, 0),
                    DeathCause::Player(killer) => (5, killer.0),
                };
                w.u8(kind);
                w.u8(killer);
            }
            Self::PlayerRespawned { slot } => {
                w.u8(19);
                w.u8(slot.0);
            }
            Self::PlayerHurt { slot, amount, from } => {
                w.u8(20);
                w.u8(slot.0);
                w.u16(*amount);
                // T08-079: a tail an older build does not read, left out when there is none.
                if let Some(from) = from {
                    w.dir(*from);
                }
            }
            Self::WeaponFired { slot, weapon } => {
                w.u8(21);
                w.u8(slot.0);
                w.u16(*weapon);
            }
            Self::BombExploded { slot } => {
                w.u8(26);
                w.u8(slot.0);
            }
            Self::Checkpoint => w.u8(22),
            Self::Difficulty(level) => {
                w.u8(44);
                w.u8(*level);
            }
            Self::Music(sync) => {
                w.u8(33);
                w.u8(sync.current.unwrap_or(u8::MAX));
                for (sound, volume) in &sync.slots {
                    let text = sound.as_deref().unwrap_or("");
                    let mut end = text.len().min(MAX_MUSIC_PATH);
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    w.string(&text[..end]);
                    w.f32(*volume);
                }
            }
            Self::TeamOutOfLives => w.u8(30),
            Self::Mission(sync) => {
                w.u8(38);
                let objectives = sync.objectives.len().min(MAX_SYNC_OBJECTIVES);
                w.u8(objectives as u8);
                for &(id, state, slot) in &sync.objectives[..objectives] {
                    w.u64(id);
                    w.u8(state);
                    w.u32(slot as u32);
                }
                for (list, most) in [
                    (&sync.beacons, MAX_SYNC_BEACONS),
                    (&sync.icons, MAX_SYNC_ICONS),
                ] {
                    let count = list.len().min(most);
                    w.u8(count as u8);
                    for &id in &list[..count] {
                        w.u64(id);
                    }
                }
            }
            Self::CameraStarted { camera, clip: name } => {
                w.u8(31);
                w.u64(*camera);
                w.string(clip(name));
            }
            Self::CameraEnded => w.u8(32),
            Self::ChapterRestored { chapter } => {
                w.u8(27);
                w.u64(*chapter);
            }
            Self::LevelExit(path) => {
                w.u8(23);
                w.string(clip(path));
            }
            Self::CampaignEnd(movie) => {
                w.u8(29);
                w.string(clip(movie));
            }
            Self::Roster(names) => {
                w.u8(28);
                w.u8(u8::try_from(names.len().min(32)).unwrap_or(32));
                for (slot, name) in names.iter().take(32) {
                    w.u8(slot.0);
                    let short: String = name.chars().take(MAX_NAME_CHARS).collect();
                    w.string(&short);
                }
            }
            Self::Looks(looks) => {
                w.u8(41);
                w.u8(u8::try_from(looks.len().min(32)).unwrap_or(32));
                for (slot, look) in looks.iter().take(32) {
                    w.u8(slot.0);
                    w.string(clip(look));
                }
            }
            Self::StaticSound(command) => {
                use StaticSoundCommand as C;
                w.u8(34);
                let (kind, id) = match *command {
                    C::PlayOnce(id) => (0, id),
                    C::PlayOnceWait(id, ..) => (1, id),
                    C::PlayLooping(id) => (2, id),
                    C::Stop(id) => (3, id),
                    C::StopLooping(id) => (4, id),
                };
                w.u8(kind);
                w.u64(id.to_u64());
                if let C::PlayOnceWait(_, fade_in, fade_out) = *command {
                    w.f32(fade_in);
                    w.f32(fade_out);
                }
            }
            Self::StaticLoops(ids) => {
                w.u8(35);
                let count = ids.len().min(MAX_STATIC_LOOPS);
                w.u8(u8::try_from(count).unwrap_or(0));
                for &id in &ids[..count] {
                    w.u64(id);
                }
            }
            Self::ScriptClips(entities) => {
                w.u8(37);
                let count = entities.len().min(usize::from(u8::MAX));
                w.u8(u8::try_from(count).unwrap_or(0));
                for e in &entities[..count] {
                    w.u64(e.entity);
                    let clips = e.clips.len().min(MAX_ENTITY_CLIPS);
                    w.u8(u8::try_from(clips).unwrap_or(0));
                    for c in &e.clips[..clips] {
                        w.string(clip(&c.clip));
                        w.u8(match c.mode {
                            MacroAnimMode::Once => 0,
                            MacroAnimMode::Stay => 1,
                            MacroAnimMode::Loop => 2,
                        });
                        w.u32(c.start);
                        w.f32(c.age);
                        w.f32(c.offset);
                        // Below zero: the length is not known.
                        w.f32(c.seconds.unwrap_or(-1.0));
                        w.f32(c.speed);
                    }
                }
            }
            Self::ToolFlew(t) => {
                w.u8(42);
                w.string(clip(&t.model));
                w.pos(t.position);
                for v in t.rotation.to_array() {
                    w.f32(v);
                }
                w.f32(t.stretch);
                for v in t.velocity.to_array().into_iter().chain(t.spin.to_array()) {
                    w.f32(v);
                }
                w.f32(t.life);
            }
            Self::PropSplash { point, stretch } => {
                w.u8(43);
                w.pos(*point);
                w.f32(*stretch);
            }
            Self::PropLand {
                surface,
                point,
                normal,
                stretch,
                strength,
            } => {
                w.u8(36);
                write_surface(&mut w, surface);
                w.pos(*point);
                w.dir(*normal);
                w.f32(*stretch);
                w.f32(*strength);
            }
            Self::Say(m) => {
                w.u8(24);
                w.u64(m.player.to_u64());
                w.u8(match m.speaker {
                    Speaker::Netricsa => 0,
                    Speaker::Player => 1,
                    Speaker::Puppet => 2,
                });
                w.string(clip(m.sound.as_deref().unwrap_or("")));
                w.u8(u8::from(m.sound.is_some()));
                w.string(clip(&m.text));
                w.f32(m.stay);
                w.string(clip(m.jingle.as_deref().unwrap_or("")));
                w.u8(u8::from(m.jingle.is_some()));
                w.u8(u8::from(m.clear));
                w.u8(u8::from(m.puppet.is_some()));
                if let Some(puppet) = m.puppet {
                    w.u64(puppet.to_u64());
                }
            }
        }
        debug_assert!(w.0.len() <= MAX_EVENT_BYTES, "an event is too long");
        w.0
    }

    /// The event of `bytes`, `None` for bytes that are not one.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let slot = |r: &mut Reader<'_>| r.u8().map(PlayerSlot);
        Some(match r.u8()? {
            1 => Self::Message(r.string()?),
            2 => Self::Sound {
                name: r.string()?,
                at: r.pos()?,
            },
            3 => Self::Broke {
                model: r.string()?,
                at: r.pos()?,
            },
            4 => Self::Spawned {
                sound: r.string()?,
                at: r.pos()?,
            },
            5 => Self::Voice {
                entity: r.u64()?,
                sound: r.string()?,
                at: r.pos()?,
                volume: r.size()?,
                pitch: r.size()?,
                variation: r.size()?,
            },
            6 => Self::Delivered {
                projectile: r.string()?,
                at: r.pos()?,
            },
            7 => Self::Click {
                sound: r.string()?,
                at: r.pos()?,
            },
            8 => {
                let entity = r.u64()?;
                let path = r.string()?;
                let has = r.u8()? != 0;
                Self::PuppetSound {
                    entity,
                    params_path: has.then_some(path),
                    scheme: r.string()?,
                    at: r.pos()?,
                }
            }
            9 => {
                let source = r.u64()?;
                let fire_power = r.size()?;
                let at = r.pos()?;
                let direction = r.dir()?;
                let contact = if r.u8()? != 0 {
                    Some((r.pos()?, r.dir()?, r.u16()?))
                } else {
                    None
                };
                Self::Burst {
                    source,
                    fire_power,
                    at,
                    direction,
                    contact,
                    velocity: read_velocity(&mut r)?,
                }
            }
            10 => {
                let surface = read_surface(&mut r)?;
                Self::Impact {
                    surface,
                    point: r.pos()?,
                    normal: r.dir()?,
                    direction: r.dir()?,
                    seat: read_seat(&mut r)?,
                }
            }
            50 => Self::View {
                slot: PlayerSlot(r.u8()?),
                yaw: r.f32()?.clamp(-10.0, 10.0),
                pitch: r.f32()?.clamp(-1.6, 1.6),
            },
            45 => Self::Effect {
                effect: r.string()?,
                at: r.pos()?,
                rotation: read_turn(&mut r)?,
                stretch: r.size()?.clamp(0.0, 100.0),
                seat: read_seat(&mut r)?,
            },
            46 => Self::Touch {
                beam: r.u8()? != 0,
                surface: read_surface(&mut r)?,
                point: r.pos()?,
                normal: r.dir()?,
                direction: r.dir()?,
                seat: read_seat(&mut r)?,
            },
            47 => Self::Trail {
                start: r.pos()?,
                direction: r.dir()?,
                length: r.size()?.clamp(0.001, 1.0e4),
                moving: r.u8()? != 0,
                seat: read_seat(&mut r)?,
            },
            48 => Self::Bubbles {
                at: r.pos()?,
                rotation: read_turn(&mut r)?,
                seat: read_seat(&mut r)?,
            },
            49 => Self::PuppetWater {
                params_path: r.string()?,
                drown: r.u8()? != 0,
                at: r.pos()?,
                rotation: read_turn(&mut r)?,
            },
            11 => Self::Death {
                entity: r.u64()?,
                params_path: r.string()?,
                transform: r.transform()?,
                stretch: r.size()?,
                impulse: r.size()?,
                up_ratio: r.size()?,
                hotspot: r.size()?,
                falloff: r.size()?,
                velocity: read_velocity(&mut r)?,
            },
            12 => Self::ModelBroke {
                model: r.string()?,
                position: r.pos()?,
                rotation: {
                    let q = Quat::from_xyzw(r.size()?, r.size()?, r.size()?, r.size()?);
                    if q.length_squared() > 1.0e-6 && q.normalize().is_finite() {
                        q.normalize()
                    } else {
                        Quat::IDENTITY
                    }
                },
                stretch: r.size()?,
                velocity: read_velocity(&mut r)?,
            },
            13 => Self::CorpseSink {
                position: r.pos()?,
                size: r.size()?,
            },
            14 => Self::ModelFlame { point: r.pos()? },
            15 => Self::PuppetDied { id: r.u64()? },
            16 => Self::PuppetHit {
                id: r.u64()?,
                heavy: r.u8()? != 0,
            },
            17 => Self::PickedUp {
                slot: slot(&mut r)?,
                model: r.string()?,
            },
            25 => Self::ItemTaken {
                slot: slot(&mut r)?,
                full: r.u8()? != 0,
                effect: super::read_blob(r.blob()?)?,
            },
            40 => Self::Chat {
                slot: slot(&mut r)?,
                text: r.string()?,
            },
            39 => Self::Ping {
                slot: slot(&mut r)?,
                at: r.pos()?,
                enemy: r.u8()? != 0,
            },
            18 => Self::PlayerDied {
                slot: slot(&mut r)?,
                cause: match (r.u8()?, slot(&mut r)?) {
                    (0, _) => DeathCause::Other,
                    (1, _) => DeathCause::Own,
                    (2, _) => DeathCause::Abyss,
                    (3, _) => DeathCause::Fall,
                    (4, _) => DeathCause::Cold,
                    (5, killer) => DeathCause::Player(killer),
                    _ => return None,
                },
            },
            19 => Self::PlayerRespawned {
                slot: slot(&mut r)?,
            },
            20 => Self::PlayerHurt {
                slot: slot(&mut r)?,
                amount: r.u16()?,
                from: r.dir(),
            },
            21 => Self::WeaponFired {
                slot: slot(&mut r)?,
                weapon: r.u16()?,
            },
            26 => Self::BombExploded {
                slot: slot(&mut r)?,
            },
            22 => Self::Checkpoint,
            44 => Self::Difficulty(r.u8()?),
            33 => {
                let current = r.u8()?;
                let mut slots: [(Option<String>, f32); 6] = Default::default();
                for slot in &mut slots {
                    let text = r.string()?;
                    slot.0 = (!text.is_empty()).then_some(text);
                    slot.1 = r.size()?;
                }
                Self::Music(crate::music::MusicSync {
                    current: (current != u8::MAX).then_some(current),
                    slots,
                })
            }
            30 => Self::TeamOutOfLives,
            38 => {
                let mut sync = MissionSync::default();
                let count = usize::from(r.u8()?);
                if count > MAX_SYNC_OBJECTIVES {
                    return None;
                }
                for _ in 0..count {
                    let (id, state) = (r.u64()?, r.u8()?);
                    sync.objectives.push((id, state, r.u32()? as i32));
                }
                for (list, most) in [
                    (&mut sync.beacons, MAX_SYNC_BEACONS),
                    (&mut sync.icons, MAX_SYNC_ICONS),
                ] {
                    let count = usize::from(r.u8()?);
                    if count > most {
                        return None;
                    }
                    for _ in 0..count {
                        list.push(r.u64()?);
                    }
                }
                Self::Mission(sync)
            }
            34 => {
                use StaticSoundCommand as C;
                let kind = r.u8()?;
                let id = EntityId::from_u64(r.u64()?);
                Self::StaticSound(match kind {
                    0 => C::PlayOnce(id),
                    1 => C::PlayOnceWait(id, r.size()?, r.size()?),
                    2 => C::PlayLooping(id),
                    3 => C::Stop(id),
                    4 => C::StopLooping(id),
                    _ => return None,
                })
            }
            35 => {
                let n = usize::from(r.u8()?);
                if n > MAX_STATIC_LOOPS {
                    return None;
                }
                Self::StaticLoops((0..n).map(|_| r.u64()).collect::<Option<_>>()?)
            }
            37 => {
                let n = r.u8()?;
                let mut entities = Vec::new();
                for _ in 0..n {
                    let entity = r.u64()?;
                    let count = usize::from(r.u8()?);
                    if count > MAX_ENTITY_CLIPS {
                        return None;
                    }
                    let mut clips = Vec::with_capacity(count);
                    for _ in 0..count {
                        let name = r.string()?;
                        let mode = match r.u8()? {
                            0 => MacroAnimMode::Once,
                            1 => MacroAnimMode::Stay,
                            2 => MacroAnimMode::Loop,
                            _ => return None,
                        };
                        let start = r.u32()?;
                        let age = r.size()?;
                        let offset = r.size()?;
                        let seconds = r.size()?;
                        clips.push(NetClip {
                            clip: name,
                            mode,
                            start,
                            age,
                            offset,
                            seconds: (seconds >= 0.0).then_some(seconds),
                            speed: r.size()?,
                        });
                    }
                    entities.push(NetClips { entity, clips });
                }
                Self::ScriptClips(entities)
            }
            36 => Self::PropLand {
                surface: read_surface(&mut r)?,
                point: r.pos()?,
                normal: r.dir()?,
                stretch: r.size()?,
                strength: r.size()?,
            },
            31 => Self::CameraStarted {
                camera: r.u64()?,
                clip: r.string()?,
            },
            32 => Self::CameraEnded,
            28 => {
                let n = r.u8()?;
                let mut names = Vec::new();
                for _ in 0..n.min(32) {
                    let slot = PlayerSlot(r.u8()?);
                    let name: String = r.string()?.chars().take(MAX_NAME_CHARS).collect();
                    names.push((slot, name));
                }
                Self::Roster(names)
            }
            42 => {
                let model = r.string()?;
                let position = r.pos()?;
                let q = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                Self::ToolFlew(crate::puppet_tools::FlungTool {
                    model,
                    position,
                    rotation: unit_turn(Quat::from_array(q)),
                    stretch: r.size()?.clamp(0.0, 100.0),
                    velocity: Vec3::new(r.size()?, r.size()?, r.size()?).clamp_length_max(500.0),
                    spin: Vec3::new(r.size()?, r.size()?, r.size()?).clamp_length_max(500.0),
                    life: r.size()?.clamp(0.0, 60.0),
                })
            }
            43 => Self::PropSplash {
                point: r.pos()?,
                stretch: r.size()?,
            },
            41 => {
                let n = r.u8()?;
                let mut looks = Vec::new();
                for _ in 0..n.min(32) {
                    looks.push((PlayerSlot(r.u8()?), r.string()?));
                }
                Self::Looks(looks)
            }
            27 => Self::ChapterRestored { chapter: r.u64()? },
            23 => Self::LevelExit(r.string()?),
            29 => Self::CampaignEnd(r.string()?),
            24 => {
                let player = EntityId::from_u64(r.u64()?);
                let speaker = match r.u8()? {
                    0 => Speaker::Netricsa,
                    1 => Speaker::Player,
                    _ => Speaker::Puppet,
                };
                let sound = r.string()?;
                let has_sound = r.u8()? != 0;
                let text = r.string()?;
                let stay = r.size()?;
                let jingle = r.string()?;
                let has_jingle = r.u8()? != 0;
                Self::Say(ScriptMessage {
                    player,
                    speaker,
                    sound: has_sound.then_some(sound),
                    text,
                    stay,
                    jingle: has_jingle.then_some(jingle),
                    clear: r.u8()? != 0,
                    puppet: match r.u8()? {
                        0 => None,
                        _ => Some(EntityId::from_u64(r.u64()?)),
                    },
                })
            }
            _ => return None,
        })
    }

    /// The event for a sound the world made, `None` for the ones that are not sent (the steps and
    /// the breath of players).
    #[must_use]
    pub fn from_sound(sound: &WorldSound, slot: u8) -> Option<Self> {
        Some(match sound {
            WorldSound::Broke { model, position } => Self::Broke {
                model: model.clone(),
                at: *position,
            },
            WorldSound::Spawned { sound, position } => Self::Spawned {
                sound: sound.clone(),
                at: *position,
            },
            WorldSound::Voice {
                entity,
                sound,
                position,
                volume,
                pitch,
                variation,
            } => Self::Voice {
                entity: entity.to_u64(),
                sound: sound.clone(),
                at: *position,
                volume: *volume,
                pitch: *pitch,
                variation: *variation,
            },
            WorldSound::Delivered {
                projectile,
                position,
            } => Self::Delivered {
                projectile: projectile.clone(),
                at: *position,
            },
            WorldSound::Click { sound, position } => Self::Click {
                sound: sound.clone(),
                at: *position,
            },
            // T08-173: whoever took it: his own machine plays it as his, the others where he is.
            WorldSound::PickedUp { model } | WorldSound::OtherPickup { model, .. } => {
                Self::PickedUp {
                    slot: PlayerSlot(slot),
                    model: model.clone(),
                }
            }
            WorldSound::Player { .. }
            | WorldSound::OtherPlayer { .. }
            | WorldSound::Step { .. }
            | WorldSound::WaterStep { .. }
            | WorldSound::PlayerDiving { .. } => return None,
        })
    }

    /// The event for an effect of the fight, `None` for the kinds that are not sent. `speed` says how fast what burst or
    /// exploded was moving, `seat` whose machine shows it already.
    #[must_use]
    pub fn from_fx(
        fx: &CombatFx,
        seat: Option<PlayerSlot>,
        speed: &dyn Fn(&CombatFx) -> Vec3,
    ) -> Option<Self> {
        Some(match fx {
            CombatFx::Burst(b) => Self::Burst {
                source: b.source.0,
                fire_power: b.fire_power,
                at: b.position,
                direction: b.direction,
                contact: b.contact.map(|c| (c.point, c.normal, c.material.0)),
                velocity: speed(fx),
            },
            CombatFx::PropLand(l) => Self::PropLand {
                surface: NetSurface::of(&l.surface),
                point: l.point,
                normal: l.normal,
                stretch: l.stretch,
                strength: l.strength,
            },
            CombatFx::Impact(i) => Self::Impact {
                surface: NetSurface::of(&i.surface),
                point: i.point,
                normal: i.normal,
                direction: i.direction,
                seat,
            },
            CombatFx::Touch { event, impact } => Self::Touch {
                beam: *event == BEAM_EVENT,
                surface: NetSurface::of(&impact.surface),
                point: impact.point,
                normal: impact.normal,
                direction: impact.direction,
                seat,
            },
            CombatFx::Trail(t) => Self::Trail {
                start: t.start,
                direction: t.direction,
                length: t.length,
                moving: t.moving,
                seat,
            },
            CombatFx::Bubbles { position, rotation } => Self::Bubbles {
                at: *position,
                rotation: *rotation,
                seat,
            },
            CombatFx::PuppetWater(w) => Self::PuppetWater {
                params_path: params_file(&w.params_path).to_owned(),
                drown: w.drown,
                at: w.position,
                rotation: w.rotation,
            },
            CombatFx::Death(d) => Self::Death {
                entity: d.entity.to_u64(),
                params_path: params_file(&d.params_path).to_owned(),
                transform: d.transform,
                stretch: d.stretch,
                impulse: d.impulse,
                up_ratio: d.up_ratio,
                hotspot: d.hotspot,
                falloff: d.falloff,
                velocity: speed(fx),
            },
            CombatFx::Broke(b) => Self::ModelBroke {
                model: b.model.clone(),
                position: b.position,
                rotation: b.rotation,
                stretch: b.stretch,
                velocity: b.velocity,
            },
            CombatFx::CorpseSink(s) => Self::CorpseSink {
                position: s.position,
                size: s.size,
            },
            CombatFx::ModelFlame { point } => Self::ModelFlame { point: *point },
            CombatFx::ToolFlew(t) => Self::ToolFlew(t.clone()),
            CombatFx::PropSplash { point, stretch } => Self::PropSplash {
                point: *point,
                stretch: *stretch,
            },
            _ => return None,
        })
    }

    /// The player whose own machine has shown this by itself, if any (T08-093).
    pub(super) fn shown_by(&self) -> Option<PlayerSlot> {
        match self {
            Self::Impact { seat, .. }
            | Self::Effect { seat, .. }
            | Self::Touch { seat, .. }
            | Self::Trail { seat, .. }
            | Self::Bubbles { seat, .. } => *seat,
            _ => None,
        }
    }

    /// The effect this event stands for on a replica, `None` for the other kinds. `local` maps
    /// the host's entity to the replica's own.
    #[must_use]
    pub fn to_fx(&self, local: &dyn Fn(u64) -> EntityId) -> Option<CombatFx> {
        Some(match self {
            Self::Burst {
                source,
                fire_power,
                at,
                direction,
                contact,
                velocity: _,
            } => CombatFx::Burst(ProjectileBurst {
                id: ProjectileId(0),
                source: ProjectileSource(*source),
                fire_power: *fire_power,
                position: *at,
                direction: *direction,
                contact: contact.map(|(point, normal, material)| ProjectileContact {
                    point,
                    normal,
                    material: PhysMaterialId(material),
                    collider: None,
                }),
            }),
            Self::Impact {
                surface,
                point,
                normal,
                direction,
                seat: _,
            } => CombatFx::Impact(SurfaceImpact {
                surface: surface.local(),
                point: *point,
                normal: *normal,
                direction: *direction,
            }),
            Self::Touch {
                beam,
                surface,
                point,
                normal,
                direction,
                seat: _,
            } => CombatFx::Touch {
                event: if *beam { BEAM_EVENT } else { SAW_EVENT },
                impact: SurfaceImpact {
                    surface: surface.local(),
                    point: *point,
                    normal: *normal,
                    direction: *direction,
                },
            },
            Self::Trail {
                start,
                direction,
                length,
                moving,
                seat: _,
            } => CombatFx::Trail(BulletTrail {
                start: *start,
                direction: *direction,
                length: *length,
                moving: *moving,
            }),
            Self::Bubbles {
                at,
                rotation,
                seat: _,
            } => CombatFx::Bubbles {
                position: *at,
                rotation: *rotation,
            },
            Self::PuppetWater {
                params_path,
                drown,
                at,
                rotation,
            } => CombatFx::PuppetWater(PuppetWater {
                params_path: params_path.clone(),
                drown: *drown,
                position: *at,
                rotation: *rotation,
            }),
            Self::PropLand {
                surface,
                point,
                normal,
                stretch,
                strength,
            } => CombatFx::PropLand(PropLanding {
                surface: surface.local(),
                point: *point,
                normal: *normal,
                stretch: *stretch,
                strength: *strength,
            }),
            Self::Death {
                entity,
                params_path,
                transform,
                stretch,
                impulse,
                up_ratio,
                hotspot,
                falloff,
                velocity: _,
            } => CombatFx::Death(DeathBurst {
                entity: local(*entity),
                params_path: params_path.clone(),
                transform: *transform,
                stretch: *stretch,
                impulse: *impulse,
                up_ratio: *up_ratio,
                hotspot: *hotspot,
                falloff: *falloff,
            }),
            Self::ModelBroke {
                model,
                position,
                rotation,
                stretch,
                velocity,
            } => CombatFx::Broke(ModelBreak {
                velocity: *velocity,
                ..ModelBreak::new(model.clone(), *position, *rotation, *stretch)
            }),
            Self::CorpseSink { position, size } => CombatFx::CorpseSink(CorpseSink {
                position: *position,
                size: *size,
            }),
            Self::ModelFlame { point } => CombatFx::ModelFlame { point: *point },
            Self::ToolFlew(t) => CombatFx::ToolFlew(t.clone()),
            Self::PropSplash { point, stretch } => CombatFx::PropSplash {
                point: *point,
                stretch: *stretch,
            },
            _ => return None,
        })
    }

    /// The sound this event stands for on a replica's world queue, `None` for the other kinds.
    /// `local` is as in [`Self::to_fx`].
    #[must_use]
    pub fn to_world_sound(&self, local: &dyn Fn(u64) -> EntityId) -> Option<WorldSound> {
        Some(match self {
            Self::Broke { model, at } => WorldSound::Broke {
                model: model.clone(),
                position: *at,
            },
            Self::Spawned { sound, at } => WorldSound::Spawned {
                sound: sound.clone(),
                position: *at,
            },
            Self::Voice {
                entity,
                sound,
                at,
                volume,
                pitch,
                variation,
            } => WorldSound::Voice {
                entity: local(*entity),
                sound: sound.clone(),
                position: *at,
                volume: *volume,
                pitch: *pitch,
                variation: *variation,
            },
            Self::Delivered { projectile, at } => WorldSound::Delivered {
                projectile: projectile.clone(),
                position: *at,
            },
            Self::Click { sound, at } => WorldSound::Click {
                sound: sound.clone(),
                position: *at,
            },
            _ => return None,
        })
    }
}

/// Merges the same event sent twice in one tick and keeps at most [`MAX_EVENTS_PER_TICK`]: the
/// key events always (up to the cap), the cosmetic ones while there is room. Order is kept.
#[must_use]
pub fn merge_and_cap(events: Vec<NetEvent>) -> (Vec<Vec<u8>>, usize) {
    let mut seen = std::collections::BTreeSet::new();
    let mut unique: Vec<(bool, Vec<u8>)> = Vec::new();
    for e in events {
        let bytes = e.encode();
        if bytes.len() <= MAX_EVENT_BYTES && seen.insert(bytes.clone()) {
            unique.push((e.is_key(), bytes));
        }
    }
    let total = unique.len();
    let keys = unique.iter().filter(|(k, _)| *k).count();
    let mut room = MAX_EVENTS_PER_TICK.saturating_sub(keys);
    let mut key_room = MAX_EVENTS_PER_TICK;
    let mut out = Vec::new();
    for (key, bytes) in unique {
        if key {
            if key_room > 0 {
                key_room -= 1;
                out.push(bytes);
            }
        } else if room > 0 {
            room -= 1;
            out.push(bytes);
        }
    }
    let dropped = total - out.len();
    (out, dropped)
}

#[cfg(test)]
#[path = "coop_events_layout_tests.rs"]
mod layout_tests;
