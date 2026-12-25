//! The world's music in the gameplay world (roadmap T06-005): the level's music records, the world-info entity's three music
//! commands, the step that watches for fights, and what the app reads to play it. The state machine itself is
//! [`crate::music::WorldMusic`] (its module docs say what was read from the original and what was chosen).
//!
//! * **Records.** The tracks and times come from the level's `CWorldInfoEntity` record (`ep_pbs*Music`, `ep_f*MusicVol`,
//!   `ep_fContinuePlayAfterFight`, `ep_fMinDurationOfWarMusic`); a world without that record has no music.
//! * **Scripts.** `SetMusic`, `ForceMusic` and `SetMusicVolume` on the world-info entity ([`GameplayWorld::music_action`]).
//! * **Fights.** [`GameplayWorld::puppet_with_foe_exists`]: the original's `PuppetWithFoeExists` asks whether some puppet of the
//!   world's list that is evil, has less than 8,000 health, is not the worm and has a foe manager with a foe exists (the same look
//!   removes spawned enemies that are out of the game: `entities_purge.rs`).
//! * **Time.** [`GameplayWorld::step_music`] is called once per update with the elapsed time; the sim never touches a device.

use ss2_physics::controller::AirControlOverride;
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport};

use super::{Alignment, GameplayWorld, MemberKey, PuppetRuntime};
use crate::macros::{ActionOutcome, MacroValue};
use crate::music::{ForceSound, MusicLevelData, MusicType, MusicView, WorldMusic};

/// A puppet at or above this much health is not counted as an enemy that has a foe (the original's own limit: indestructible things).
const ENEMY_HEALTH_LIMIT: f32 = 8_000.0;

/// What the gameplay world keeps for the music.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct MusicState {
    /// The state machine.
    music: WorldMusic,
    /// The world-info entity the music commands go to.
    pub(super) world_info: Option<EntityId>,
    /// The record's override of the player's ordinary air-control window (T07-090). Level data:
    /// not saved, taken again from the freshly spawned level ([`GameplayWorld::adopt_level_data`]).
    #[serde(skip)]
    pub(super) air_control: AirControlOverride,
}

/// An evil puppet that is there, and is no indestructible thing and no worm.
pub(super) fn is_living_enemy(p: &PuppetRuntime) -> bool {
    p.present()
        && !p.passive
        && p.alignment == Alignment::Evil
        && p.health < ENEMY_HEALTH_LIMIT
        && !is_worm(p)
}

/// The original's look passes the worm by; we tell it by its parameter file's name.
fn is_worm(p: &PuppetRuntime) -> bool {
    p.params_path
        .as_deref()
        .and_then(|path| path.rsplit(['/', '\\']).next())
        .is_some_and(|file| file.eq_ignore_ascii_case("Worm.ep"))
}

fn text_of(record: &Record, name: &str) -> Option<String> {
    match record.find(&MemberKey::named("CWorldInfoProperties", name))? {
        RecordValue::File(path) | RecordValue::Text(path) if !path.is_empty() => Some(path.clone()),
        _ => None,
    }
}

fn float_of(record: &Record, name: &str, default: f32) -> f32 {
    match record.find(&MemberKey::named("CWorldInfoProperties", name)) {
        Some(RecordValue::Float(f)) if f.is_finite() => *f as f32,
        Some(RecordValue::Int(i)) => *i as f32,
        _ => default,
    }
}

/// The music a world-info record asks for.
fn level_data(record: &Record) -> MusicLevelData {
    let track = |kind: &str| {
        (
            text_of(record, &format!("ep_pbs{kind}Music")),
            float_of(record, &format!("ep_f{kind}MusicVol"), 1.0),
        )
    };
    let defaults = MusicLevelData::default();
    MusicLevelData {
        tracks: [
            track("Relaxing"),
            track("Tense"),
            track("Fight"),
            track("War"),
        ],
        continue_after_fight: float_of(
            record,
            "ep_fContinuePlayAfterFight",
            defaults.continue_after_fight,
        ),
        min_war_duration: float_of(
            record,
            "ep_fMinDurationOfWarMusic",
            defaults.min_war_duration,
        ),
    }
}

impl GameplayWorld {
    /// Read the level's music from the records just spawned (called by [`Self::spawn_level`]).
    pub(super) fn collect_music(&mut self, records: &[Record], report: &SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            if record.class == "CWorldInfoEntity" {
                self.music = MusicState {
                    music: WorldMusic::new(&level_data(record)),
                    world_info: id,
                    air_control: AirControlOverride::from_record(
                        float_of(record, "ep_fAirControlTimeOverride", -1.0),
                        float_of(record, "ep_fAirControlFactorOverride", -1.0),
                    ),
                };
                return;
            }
        }
    }

    /// The level's override of the player's ordinary air-control window (T07-090): the world-info
    /// record's "air control time" and "air control factor", each unset when negative or absent.
    /// The original's player reads them for every jump and every fall off a ledge.
    #[must_use]
    pub fn air_control_override(&self) -> AirControlOverride {
        self.music.air_control
    }

    /// The music of a chapter restore goes on from the channels of the world `before` it.
    pub(super) fn keep_music_channels(&mut self, before: &Self) {
        self.music.music.continue_from(&before.music.music);
    }

    /// The chapter starts: the music starts over (`ResetWorldToChapter`), before the scripts run.
    pub(super) fn boot_music(&mut self) {
        self.music.music.boot();
    }

    /// `SetMusic`, `ForceMusic` and `SetMusicVolume` on the world-info entity; `None` for anything else.
    pub(super) fn music_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(name, "SetMusic" | "ForceMusic" | "SetMusicVolume") {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        let kind = args.first().and_then(MacroValue::as_str).unwrap_or("");
        let sound = |index: usize| args.get(index).and_then(MacroValue::as_str);
        match name {
            "SetMusic" => self.music.music.set_music(kind, sound(1)),
            "ForceMusic" => {
                let given = if args.len() < 2 {
                    ForceSound::Absent
                } else {
                    ForceSound::Given(sound(1).map(str::to_owned))
                };
                self.music.music.force_music(kind, &given);
            }
            _ => {
                let volume = args.get(1).and_then(MacroValue::number).unwrap_or(1.0);
                self.music.music.set_music_volume(kind, volume as f32);
            }
        }
        Some(ActionOutcome::Done)
    }

    /// Whether an evil puppet has a foe: what makes the music a fight (module docs).
    #[must_use]
    pub fn puppet_with_foe_exists(&self) -> bool {
        self.puppets
            .values()
            .any(|p| is_living_enemy(p) && p.blackboard.foe.is_some())
    }

    /// Advance the world's music by `dt` seconds (once per update, after the scripts ran).
    pub fn step_music(&mut self, dt: f32) {
        // T08-076: a co-op replica plays what the host told it, it does not watch fights itself.
        if self.replica_mode {
            self.music.music.step_follow(dt);
            return;
        }
        // The same look over the world's puppets starts the spawners' count afresh (T09-791).
        if !self.puppets.values().any(is_living_enemy) {
            self.forget_enemy_lag();
        }
        let fight = self.puppet_with_foe_exists();
        self.music.music.step(dt, fight);
    }

    /// What each music slot should be doing, for the app to play.
    #[must_use]
    pub fn music_view(&self) -> MusicView {
        self.music.music.view()
    }

    /// T08-076: the music state a client is told.
    #[must_use]
    pub fn music_sync(&self) -> crate::music::MusicSync {
        self.music.music.sync_state()
    }

    /// T08-076: a client follows the host's music.
    pub fn apply_music_sync(&mut self, sync: &crate::music::MusicSync) {
        self.music.music.apply_sync(sync);
    }

    /// The state machine, for tests and tools that play the part of a script.
    pub fn music_mut(&mut self) -> &mut WorldMusic {
        &mut self.music.music
    }

    /// The world's music, to look at.
    #[must_use]
    pub fn music(&self) -> &WorldMusic {
        &self.music.music
    }

    /// The audio side says the track of slot `kind` has played to its end.
    pub fn music_track_finished(&mut self, kind: MusicType) {
        self.music.music.track_finished(kind);
    }
}
