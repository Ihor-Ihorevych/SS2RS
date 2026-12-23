//! What the game's own rules make audible, as events (roadmap T06-030): the gameplay notes **what happened**, and
//! a presentation layer (the app's sound wiring) decides what to play for it from the data.
//!
//! **Presentation only.** Nothing in the game reads any of this back, and every queue is bounded
//! ([`MAX_QUEUED`], the oldest dropped), so a session nobody listens to does not grow.

use std::collections::VecDeque;

use ss2_core::math::Vec3;
use ss2_format_rsc::ResourceDatabase;
use ss2_physics::query::PhysMaterialId;
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::action_run::SoundRequest;

/// The most events a queue holds.
pub const MAX_QUEUED: usize = 256;
/// The event of a puppet model's sound scheme played when it dies and leaves a body (`PlayDeathSound`).
pub const DEATH_EVENT: &str = "Death";

/// What is heard where a spawner's enemy or item appears, unless the level keeps that spawner
/// quiet (1,763 of the campaign's 3,774 are).
pub const SPAWN_SOUND: &str = "Content/SeriousSam2/Sounds/Vehicles/SpawnPods/SpawnEffect.wav";

/// One thing the game wants heard.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldSound {
    /// A phase of a model broke: the sounds of its destruction configuration play where it stood.
    Broke {
        /// The `.mdl` that broke.
        model: String,
        /// Where.
        position: Vec3,
    },
    /// A spawn effect started, or something a spawner made appeared ([`SPAWN_SOUND`]): the
    /// sound, where it plays.
    Spawned {
        /// The sound file.
        sound: String,
        /// Where.
        position: Vec3,
    },
    /// A script made a character say something (`PlaySound` of a puppet, T09-255): a sound file
    /// from the puppet's own voice, which moves with it.
    Voice {
        /// Who says it.
        entity: EntityId,
        /// The sound file.
        sound: String,
        /// Where the puppet stood.
        position: Vec3,
        /// How loud, 0 to 1.
        volume: f32,
        /// The pitch, 1 as the file is.
        pitch: f32,
        /// The random variation of the pitch (`sndCalcPitch`), 0 for none.
        variation: f32,
    },
    /// A spawnee a projectile carried has appeared: the projectile's burst, where it lands.
    Delivered {
        /// The projectile's parameter file.
        projectile: String,
        /// Where.
        position: Vec3,
    },
    /// The player took an item: `Pickup` of the item model's sound scheme.
    PickedUp {
        /// The item's `.mdl`.
        model: String,
    },
    /// Another seat took an item (T08-063): `Pickup` of the item model's scheme, quieter and only
    /// when near, where the item lay.
    OtherPickup {
        /// The item's `.mdl`.
        model: String,
        /// Where it lay.
        position: Vec3,
    },
    /// Another seat's voice (T08-063): a wound or death cry of the player model's scheme, at that
    /// seat's head (the jumps, landings and steps of other seats are derived by
    /// [`crate::seat_feel`] from what is replicated).
    OtherPlayer {
        /// Whose cry: each character has the voice of its own model (T09-783).
        slot: crate::coop::PlayerSlot,
        /// The scheme event.
        event: &'static str,
        /// Where the head is.
        position: Vec3,
    },
    /// The player's own voice: this event of the player model's sound scheme ([`PlayerVoice`]).
    Player {
        /// The scheme event.
        event: &'static str,
    },
    /// The player put a foot down: `Step` of the material's sound scheme.
    Step {
        /// The physical material underfoot.
        material: PhysMaterialId,
        /// Where.
        position: Vec3,
    },
    /// The player waded a step in shallow water (T07-018): `Step` of the world's shallow-water
    /// material ([`SHALLOW_WATER_MATERIAL`]), at the surface.
    WaterStep {
        /// Where the leg meets the surface.
        position: Vec3,
    },
    /// A shooting puppet had no shots left (T09-246, `ggp_sndNoAmmoClick`): the click plays where it stands.
    Click {
        /// The sound file.
        sound: String,
        /// Where.
        position: Vec3,
    },
    /// The player went under (T07-018): the `Diving` event of its sound scheme loops until it
    /// comes up (`on` false).
    PlayerDiving {
        /// Start or stop.
        on: bool,
    },
}

/// The empty click of the global game parameters (`ggp_sndNoAmmoClick`), as the retail file has it.
pub const NO_AMMO_CLICK: &str = "Content/SeriousSam2/Sounds/Weapons/Common/DryFire01.wav";

/// The sound a shot with no shots left makes: `ggp_sndNoAmmoClick` of the `GlobalGameParameters.rsc` that `vfs`
/// serves (a mod's, when one ships it), else [`NO_AMMO_CLICK`].
#[must_use]
pub fn read_no_ammo_click(vfs: &dyn Vfs) -> String {
    let read = || {
        let path = VfsPath::new(crate::difficulty::GLOBAL_PARAMS_PATH).ok()?;
        let db = ResourceDatabase::from_bytes(&vfs.read(&path).ok()?).ok()?;
        let file = db.root.find("ggp_sndNoAmmoClick")?.as_file()?;
        Some(file.to_owned())
    };
    read().unwrap_or_else(|| NO_AMMO_CLICK.to_owned())
}

/// The material a wading step sounds and splashes like: the world info's `en_pmaShallowWater`
/// (`docs/re/mechanism-classes-world-info.md`), the same file in every world.
pub const SHALLOW_WATER_MATERIAL: &str = "Content/SeriousSam2/Databases/Materials/ShallowWater.mat";

/// The least time between two cries of pain, seconds (`OnDamageTaken`).
pub const WOUND_GAP: f32 = 1.5;
/// A hit below this many health points is a weak wound; one below [`STRONG_WOUND`] a medium one.
const MEDIUM_WOUND: f32 = 5.0;
/// A hit of this many health points or more is a strong wound.
const STRONG_WOUND: f32 = 25.0;
/// How long in the air before coming down is a landing, and the least time between two, seconds.
const LAND_AIR: f32 = 0.4;
const LAND_GAP: f32 = 0.5;

/// The cry of a wound of `amount` health points (the scheme event of the player model).
#[must_use]
pub fn wound_event(amount: f32) -> &'static str {
    if amount < MEDIUM_WOUND {
        "WoundWeak"
    } else if amount < STRONG_WOUND {
        "WoundMedium"
    } else {
        "WoundStrong"
    }
}

/// When the player cries out: which event of its sound scheme a wound, a jump or a landing plays,
/// if any. The death cry (`Death`, `DeathWater` under water) has no condition. The water's own
/// events (diving, surfacing, bubbles, the breath warning) come from `crate::fluids::Breath`.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerVoice {
    wound_wait: f32,
    land_wait: f32,
    airborne: f32,
}

impl PlayerVoice {
    /// Time passes.
    pub fn tick(&mut self, dt: f32) {
        self.wound_wait = (self.wound_wait - dt).max(0.0);
        self.land_wait = (self.land_wait - dt).max(0.0);
    }

    /// The player was hurt by `amount` health points.
    pub fn wounded(&mut self, amount: f32) -> Option<&'static str> {
        if self.wound_wait > 0.0 {
            return None;
        }
        self.wound_wait = WOUND_GAP;
        Some(wound_event(amount))
    }

    /// One step of walking: whether the player stands now, and whether it just jumped.
    pub fn moved(&mut self, grounded: bool, jumped: bool, dt: f32) -> Option<&'static str> {
        if !grounded {
            self.airborne += dt;
            return jumped.then_some("Jump");
        }
        let fell = std::mem::take(&mut self.airborne);
        if fell > LAND_AIR && self.land_wait <= 0.0 {
            self.land_wait = LAND_GAP;
            return Some("Land");
        }
        None
    }
}

/// The events waiting for the presentation.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WorldSounds {
    #[serde(skip)]
    events: VecDeque<WorldSound>,
    /// The death cries of puppets already gone from the roster.
    #[serde(skip)]
    pub(crate) deaths: Vec<SoundRequest>,
    /// The file of the empty click ([`NO_AMMO_CLICK`] while empty).
    no_ammo_click: String,
    /// A copy for the co-op clients (T08-037): `Some` while a host has remote players seated.
    #[serde(skip)]
    tap: Option<Tap>,
}

/// What a co-op host copies of the sounds, with the seat that was active when each was made.
#[derive(Clone, Debug, Default)]
pub struct Tap {
    /// The seat the following sounds are attributed to.
    pub slot: u8,
    /// The sounds, oldest first.
    pub sounds: Vec<(WorldSound, u8)>,
    /// The puppets' voices.
    pub voices: Vec<SoundRequest>,
}

impl WorldSounds {
    /// Add `event`, dropping the oldest when [`MAX_QUEUED`] wait.
    pub fn push(&mut self, event: WorldSound) {
        if let Some(tap) = &mut self.tap
            && tap.sounds.len() < MAX_QUEUED
        {
            tap.sounds.push((event.clone(), tap.slot));
        }
        if self.events.len() >= MAX_QUEUED {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    /// Use `file` for the empty click ([`read_no_ammo_click`]).
    pub fn set_no_ammo_click(&mut self, file: String) {
        self.no_ammo_click = file;
    }

    /// A shot with no shots left clicks at `position`.
    pub fn click_empty(&mut self, position: Vec3) {
        let sound = if self.no_ammo_click.is_empty() {
            NO_AMMO_CLICK.to_owned()
        } else {
            self.no_ammo_click.clone()
        };
        self.push(WorldSound::Click { sound, position });
    }

    /// Add a death cry.
    pub(crate) fn push_death(&mut self, request: SoundRequest) {
        self.tap_voice(&request);
        if self.deaths.len() < MAX_QUEUED {
            self.deaths.push(request);
        }
    }

    /// Copy a puppet's voice for the co-op clients, when tapping.
    pub(crate) fn tap_voice(&mut self, request: &SoundRequest) {
        if let Some(tap) = &mut self.tap
            && tap.voices.len() < MAX_QUEUED
        {
            tap.voices.push(request.clone());
        }
    }

    /// Start or stop copying for the co-op clients (T08-037); stopping drops what was copied.
    pub(crate) fn set_tap(&mut self, on: bool) {
        match (on, self.tap.is_some()) {
            (true, false) => self.tap = Some(Tap::default()),
            (false, true) => self.tap = None,
            _ => {}
        }
    }

    /// Attribute the sounds made from now on to seat `slot`.
    pub(crate) fn set_tap_slot(&mut self, slot: u8) {
        if let Some(tap) = &mut self.tap {
            tap.slot = slot;
        }
    }

    /// What was copied since the last call.
    pub(crate) fn take_tap(&mut self) -> (Vec<(WorldSound, u8)>, Vec<SoundRequest>) {
        self.tap.as_mut().map_or_else(Default::default, |t| {
            (std::mem::take(&mut t.sounds), std::mem::take(&mut t.voices))
        })
    }

    /// How many sounds and voices wait (a replica mutes what a snapshot's own application made).
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.events.len(), self.deaths.len())
    }

    /// Drop what was queued after `pending` was read.
    pub(crate) fn truncate(&mut self, (events, deaths): (usize, usize)) {
        self.events.truncate(events);
        self.deaths.truncate(deaths);
    }

    /// Everything waiting, oldest first.
    pub fn take(&mut self) -> Vec<WorldSound> {
        std::mem::take(&mut self.events).into()
    }
}

#[cfg(test)]
#[path = "world_sounds_tests.rs"]
mod tests;
