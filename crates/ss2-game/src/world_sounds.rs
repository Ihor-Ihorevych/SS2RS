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

/// What the player hears of a life added, in a game that counts them (T06-069): `ggp_pbsExtraLife` of the
/// `GlobalGameParameters.rsc` that `vfs` serves, and `ggp_pbsExtraScore`, played with it when the life came by score. `None`
/// for one the file does not name.
#[must_use]
pub fn read_extra_life_sounds(vfs: &dyn Vfs) -> [Option<String>; 2] {
    let read = || {
        let path = VfsPath::new(crate::difficulty::GLOBAL_PARAMS_PATH).ok()?;
        let db = ResourceDatabase::from_bytes(&vfs.read(&path).ok()?).ok()?;
        Some(
            ["ggp_pbsExtraLife", "ggp_pbsExtraScore"]
                .map(|name| Some(db.root.find(name)?.as_file()?.to_owned())),
        )
    };
    read().unwrap_or_default()
}

/// The material a wading step sounds and splashes like: the world info's `en_pmaShallowWater`
/// (`docs/re/mechanism-classes-world-info.md`), the same file in every world.
pub const SHALLOW_WATER_MATERIAL: &str = "Content/SeriousSam2/Databases/Materials/ShallowWater.mat";

/// The least time between two cries of pain, seconds. This and the numbers below are the
/// original's (`docs/re/audio.md`, "The player's own cries").
pub const WOUND_GAP: f32 = 1.5;
/// A hit below this many health points is a weak wound; one below [`STRONG_WOUND`] a medium one.
const MEDIUM_WOUND: f32 = 5.0;
/// A hit of this many health points or more is a strong wound.
const STRONG_WOUND: f32 = 25.0;
/// Coming down sooner than this after the last jump began is no landing, seconds.
const LAND_AFTER_JUMP: f32 = 0.4;
/// A player this newly born makes no landing, seconds.
const LAND_AFTER_BIRTH: f32 = 0.5;
/// This soon out of the water, the air under the feet does not make a landing, seconds.
const AIR_AFTER_SWIM: f32 = 0.5;

/// The cry of a wound of `amount` health points out of the water (the scheme event of the player
/// model).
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

/// What the body did in one step of walking, as far as its cries go.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceStep {
    /// The feet are on something.
    pub grounded: bool,
    /// In the water deep enough to swim.
    pub swimming: bool,
    /// Crouch is held.
    pub crouched: bool,
    /// A jump began in this step.
    pub jump: Option<Jump>,
}

/// A jump, as heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    /// With a cry: off the ground, the up-wish at least three quarters.
    Loud,
    /// Without: a low auto-jump, or a jump out of the water.
    Quiet,
}

/// When the player cries out: which event of its sound scheme a wound, a jump or a landing plays,
/// if any. The death cry (`Death`, `DeathWater` under water) has no condition. The water's own
/// events (diving, surfacing, bubbles, the breath warning) come from `crate::fluids::Breath`.
///
/// Stand-ins: a drop of up to 0.45 m that our walker follows without leaving the ground is silent;
/// a co-op client picks its cry of pain by size, also under water (the original is silent there);
/// for another player `crate::seat_feel` takes any quick lift-off for a jump with a cry, a low
/// auto-jump too.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerVoice {
    wound_wait: f32,
    /// Seconds since this body was born.
    age: f32,
    since_jump: Option<f32>,
    since_swim: Option<f32>,
    in_air: bool,
}

impl PlayerVoice {
    /// Time passes.
    pub fn tick(&mut self, dt: f32) {
        self.wound_wait = (self.wound_wait - dt).max(0.0);
        self.age += dt;
        for since in [&mut self.since_jump, &mut self.since_swim]
            .into_iter()
            .flatten()
        {
            *since += dt;
        }
    }

    /// The player was hurt by `amount` health points, `under_water` or not. The retail voices
    /// have no `WoundWater`, so under water nothing is heard.
    pub fn wounded(&mut self, amount: f32, under_water: bool) -> Option<&'static str> {
        if self.wound_wait > 0.0 {
            return None;
        }
        self.wound_wait = WOUND_GAP;
        Some(if under_water {
            "WoundWater"
        } else {
            wound_event(amount)
        })
    }

    /// One step of walking. A landing is coming down from the air, not crouched, long enough after
    /// the last jump began; how long the fall was does not count.
    pub fn moved(&mut self, step: VoiceStep) -> Option<&'static str> {
        if step.jump.is_some() {
            self.since_jump = Some(0.0);
        }
        if step.swimming {
            self.since_swim = Some(0.0);
            self.in_air = false;
        } else if !step.grounded {
            self.in_air |= self.since_swim.is_none_or(|t| t > AIR_AFTER_SWIM);
        }
        if step.jump == Some(Jump::Loud) {
            return Some("Jump");
        }
        if step.swimming || !step.grounded {
            return None;
        }
        let fell = std::mem::take(&mut self.in_air);
        let landed = fell
            && !step.crouched
            && self.age > LAND_AFTER_BIRTH
            && self.since_jump.is_none_or(|t| t > LAND_AFTER_JUMP);
        landed.then_some("Land")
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

    /// The same settings with nothing waiting to be heard, for a world made again (T09-931).
    pub(crate) fn silenced(&self) -> Self {
        Self {
            no_ammo_click: self.no_ammo_click.clone(),
            ..Self::default()
        }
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
