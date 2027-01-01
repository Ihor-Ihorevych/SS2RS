//! Saving a level being played and putting it back (T10-045).
//!
//! A save holds what play changes. What the level and the game's data give is not in it: a load
//! needs a session made from the same level the way a fresh one is (spawned, its data resolved),
//! and lays the saved state over it. The walker, the gameplay world with its entities and scripts,
//! the chapter save a death goes back to, the projectiles and the player's own counters are saved.
//!
//! The encoding is MessagePack with field names. A field a later build added is missing from an
//! older save and takes a default (the session's own value here, the type's `Default` below it: a
//! saved struct says `#[serde(default)]`, and the test `a_save_without_a_field_still_loads` keeps
//! that so), so that a rebuild does not throw the player's saves away. A file that is damaged, or
//! whose entity classes differ ([`StateError::Schema`]), is still refused.

use ss2_core::math::Vec3;
use ss2_physics::controller::{WalkConfig, Walker};

use super::{Mode, PlaySession, checkpoint, grenade, rides};
use crate::action_select::ActionRng;
use crate::ai::AiProfile;
use crate::chapter_start::PlayerBoot;
use crate::circular_saw::SawShake;
use crate::combat_fx::FxQueue;
use crate::coop::PlayerSlot;
use crate::debug_viz::ImpactMarks;
use crate::difficulty::CoopScaling;
use crate::entities::GameplayWorld;
use crate::flames::Flames;
use crate::fluids::Breath;
use crate::freefly::FreeFlyCamera;
use crate::hazards::Freezing;
use crate::hitscan::ScatterLcg;
use crate::items::PlayerPickups;
use crate::player::{PlayerVitals, Recharge};
use crate::player_view::PlayerView;
use crate::power_ups::PowerUpTimers;
use crate::projectile::ProjectileWorld;
use crate::rules::GameMode as _;
use crate::rules::SinglePlayerCampaign;
use crate::third_person::ThirdPerson;
use crate::world_sounds::PlayerVoice;

/// Why a saved state could not be written or put back.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// The state could not be encoded.
    #[error("cannot encode the game: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    /// The bytes are not a state of this build.
    #[error("the saved game was made by another build of the game ({0})")]
    Decode(#[from] rmp_serde::decode::Error),
    /// The entity classes are not the ones the state was saved with.
    #[error("the saved game was made by another build of the game (the entity classes differ)")]
    Schema,
}

/// A copy of a session's saved state: [`PlaySession::freeze_state`] takes it on the frame and [`FrozenState::encode`]
/// gives the bytes of [`PlaySession::save_state`] later, on another thread.
pub struct FrozenState(Box<StateOwned>);

impl FrozenState {
    /// The bytes [`PlaySession::save_state`] gave at the moment of the copy.
    ///
    /// # Errors
    /// When a value cannot be encoded.
    pub fn encode(&self) -> Result<Vec<u8>, StateError> {
        Ok(rmp_serde::to_vec_named(&*self.0)?)
    }
}

/// What a save keeps of one player of a team (T09-855); his health, armour, weapons and
/// ammunition go with the file's own record by name (T09-835).
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct SavedSeat {
    slot: u8,
    pub(super) name: String,
    lives: u32,
    pub(super) kills: u32,
    pub(super) score: i64,
    deaths: u32,
}

/// Upper and lower case are the same, as for who may join.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Name every field of [`PlaySession`] once: `saved` goes into a save, `kept` stays as the fresh
/// session made it, and says why that is right (T09-875). The destructuring names them all, so a
/// new field has to be put in one list, and one that is left out has to say why.
macro_rules! session_state {
    (saved: { $($field:ident: $ty:ty,)* } kept: { $($kept:ident: $why:literal,)* }) => {
        #[derive(serde::Serialize)]
        struct StateRef<'a> {
            schema: u64,
            seats: Vec<SavedSeat>,
            $($field: &'a $ty,)*
        }

        /// The same state, owned: a copy taken on the frame that a thread encodes (see [`FrozenState`]).
        #[derive(serde::Serialize)]
        struct StateOwned {
            schema: u64,
            seats: Vec<SavedSeat>,
            $($field: $ty,)*
        }

        /// A field the file does not have (one a later build added) reads as `None`, and the
        /// session keeps the value it was made with.
        #[derive(serde::Deserialize)]
        struct State {
            schema: u64,
            #[serde(default)]
            seats: Vec<SavedSeat>,
            $($field: Option<$ty>,)*
        }

        impl PlaySession {
            fn state_ref(&self) -> StateRef<'_> {
                let PlaySession { $($field,)* $($kept: _,)* } = self;
                StateRef {
                    schema: self.gameplay.class_schema_hash(),
                    seats: self.saved_seats(),
                    $($field,)*
                }
            }

            fn state_owned(&self) -> StateOwned {
                let PlaySession { $($field,)* $($kept: _,)* } = self;
                StateOwned {
                    schema: self.gameplay.class_schema_hash(),
                    seats: self.saved_seats(),
                    $($field: $field.clone(),)*
                }
            }

            fn put_state(&mut self, mut state: State) {
                if let Some(gameplay) = state.gameplay.as_mut() {
                    gameplay.adopt_level_data(&self.gameplay);
                }
                $(
                    if let Some(value) = state.$field {
                        self.$field = value;
                    }
                )*
            }
        }
    };
}

session_state! {
    saved: {
        walk: WalkConfig,
        walker: Walker,
        rider: Option<crate::entities::Riding>,
        door_rider: Option<crate::entities::DoorRiding>,
        grip: crate::solid_bodies::Grip,
        camera: FreeFlyCamera,
        mode: Mode,
        floor_limit: f32,
        respawns: u32,
        view: PlayerView,
        last_fall_damage: Option<u32>,
        projectiles: ProjectileWorld,
        seat_takers: [Option<String>; crate::coop::MAX_PLAYERS],
        flames: Flames,
        fire_before: bool,
        throw_wound: Option<f32>,
        fire_taken: bool,
        boot: Option<PlayerBoot>,
        checkpoint: Option<checkpoint::Checkpoint>,
        return_pending: bool,
        grenade: grenade::Throwing,
        saw_shake: SawShake,
        scatter_rng: ScatterLcg,
        drive: Option<rides::RideDrive>,
        ride_rng: ActionRng,
        third_person: ThirdPerson,
        gameplay: GameplayWorld,
        ai_profile: AiProfile,
        freezing: Freezing,
        vitals: PlayerVitals,
        game_mode: SinglePlayerCampaign,
        deaths: u32,
        serious_bombs_used: u32,
        death_message: f32,
        respawn_on_fire: bool,
        dying: Option<f32>,
        abyss_fall: Option<Vec3>,
        voice: PlayerVoice,
        breath: Breath,
        pickups: PlayerPickups,
        kills: u32,
        play_time: f32,
        cheated: bool,
        power_ups: PowerUpTimers,
        player_count: u8,
        coop_scaling: CoopScaling,
        since_use: f32,
        recharge: Recharge,
        auto_aiming: bool,
        auto_aim_hands: bool,
        // T09-780: without it the first tick after a load takes the player for a new one, and every
        // enemy looks around again at once.
        foe_slots: Vec<crate::coop::PlayerSlot>,
        // The moment of grace after a ride (T09-774) still runs in a loaded game.
        spawn_protection: f32,
    }
    kept: {
        fell: "the way the player fell at his last death; nobody can save while dead",
        shake_strength: "the player's option, given again every frame",
        view_bobbing: "the player's option, given again every frame",
        auto_jump: "the player's option, given again every frame",
        level_votes: "the server's option, given again every frame",
        view_ahead: "co-op: how far into the next tick the frame is, told by the app every frame",
        ridden: "how fast the ground carried the walker in the last step, for drawing the view on; set again by the next step",
        replica: "set on a co-op client only; a game that is saved and loaded is never one",
        net_tick: "the host's tick count for co-op, which counts on from the load",
        lag_history: "co-op: the colliders of the last host ticks, filled again as the host runs",
        rewound: "only set inside one rewound shot of a co-op host",
        coop_events: "events for the co-op clients; a host that loads makes them anew (`net_tap`)",
        coop_host: "what a co-op host watches to make its events; it watches again from the load",
        coop_views: "what each co-op client was sent; a client that follows the host into the loaded level is sent it whole",
        skip_votes: "who wants to skip the scene that plays; they press again after a load",
        away: "co-op: who loads or is not heard of; the host says it every tick",
        spectate: "whom a dead player watches; nobody is dead in a save",
        scene: "the level's own, the fresh session has it",
        usage_boxes: "found again in the scene when they are asked for",
        enemy_files: "read from the level's files",
        physics: "the level's static collision; the moving part is made again from the world at the end of `lay_state`",
        zoom_fov_multiplier: "the scope is the app's and a load starts unzoomed (a stand-in: a game saved through the scope comes back out of it)",
        zoom_damage_scale: "the same: the sniper's scale of damage goes with the scope",
        level_boot: "the copy of the fresh level that a chapter reset boots from, taken by `keep_level_boot` before the state is laid",
        restored: "said anew by the load itself",
        world_epoch: "co-op: how often the host made its world again",
        rider_clips: "read from the player's model",
        player_cameras: "read from the player's model",
        difficulty_table: "the game's own data, read when the level is made",
        auto_aim_angle: "the game's own data",
        fx: "the pictures of this frame's fight, shown or dropped within the frame",
        shot_files: "read from the weapons' files, again at the next shot of each",
        weapon_contacts: "what this frame's shots touched, taken within the frame",
        body_terms: "the animation terms of this frame, taken within the frame",
        last_explosions: "what this tick's step made, read within the frame",
        last_kills: "what this tick's step made, read within the frame",
        impact_marks: "the debug marks of shots, which fade in seconds",
        player_hits: "the hits this frame's HUD takes within the frame",
        active: "co-op: whose state the fields hold, always the local player's between two calls",
        host_only: "a dedicated server's flag, given by the app",
        coop_friendly_fire: "the co-op rule, given by the app",
        player_looks: "co-op: who looks like whom, told by the app as the players are seated",
        local: "co-op: the local player's seat, given by the app",
        parked: "the other seats' states: their pickups and weapons go with the file's record by name, and they are seated again as they join",
        seat_info: "who sits where: the app seats the players again",
        world_phase: "true except inside one seat's step of a tick",
        respawn_due: "set and used inside one tick",
        respawn_at_chapter: "set and used inside one tick",
        returning: "what a loaded save kept of players who are not seated again: laid from the file's own `seats` by `lay_state`",
        killer_hits: "the killers' hits of this tick, taken in it",
        cheat_god: "the console's, which says it again",
        cheat_notarget: "the console's, which says it again",
        play_clock: "what `play_time` is rounded from; it starts over from `play_time` (`advance_play_clock`)",
    }
}

/// A state of [`PlaySession::save_state`] that was read and fits this build ([`PlaySession::read_state`]).
pub struct ReadState(Box<State>);

impl std::fmt::Debug for ReadState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadState").finish_non_exhaustive()
    }
}

impl PlaySession {
    /// Every seated player's lives and board, and those a save brought that nobody took yet.
    fn saved_seats(&self) -> Vec<SavedSeat> {
        let seated = self.seated().into_iter().filter_map(|slot| {
            let name = self.player_name(slot)?.to_owned();
            let stats = self.player_stats(slot)?;
            Some(SavedSeat {
                slot: slot.0,
                name,
                lives: self.seat_lives(slot).0,
                kills: stats.kills,
                score: stats.score,
                deaths: stats.deaths,
            })
        });
        seated.chain(self.returning.iter().cloned()).collect()
    }

    /// Remember the player who leaves `slot` for when he comes back to this level (T08-114): his
    /// kills, score and deaths, and at least the full set of lives any joiner gets. The original
    /// makes whoever joins anew and remembers nobody (`docs/re/players-session-classes.md`); that
    /// his board stays his is ours.
    pub(super) fn keep_seat_of_leaver(&mut self, slot: PlayerSlot) {
        const MOST: usize = 16;
        let (Some(name), Some(stats)) = (self.player_name(slot), self.player_stats(slot)) else {
            return;
        };
        let left = SavedSeat {
            slot: slot.0,
            name: name.to_owned(),
            lives: self
                .seat_lives(slot)
                .0
                .max(self.game_mode.rules().max_lives()),
            kills: stats.kills,
            score: stats.score,
            deaths: stats.deaths,
        };
        self.returning.retain(|r| !same_name(&r.name, &left.name));
        self.returning.push(left);
        if self.returning.len() > MOST {
            self.returning.remove(0);
        }
    }

    /// Give the player in `slot` what a loaded save kept of him, or what he left behind
    /// ([`Self::keep_seat_of_leaver`]), once: the player at this screen is matched by his slot
    /// (his lives and deaths are the session's own), another by his name.
    pub(super) fn claim_saved_seat(&mut self, slot: PlayerSlot) {
        let local = self.local;
        let Some(name) = self.player_name(slot) else {
            return;
        };
        let found = if slot == local {
            self.returning.iter().position(|r| r.slot == slot.0)
        } else {
            let same = |r: &SavedSeat| r.slot != local.0 && same_name(&r.name, name);
            self.returning
                .iter()
                .position(|r| r.slot == slot.0 && same(r))
                .or_else(|| self.returning.iter().position(same))
        };
        let Some(found) = found else {
            return;
        };
        let saved = self.returning.remove(found);
        if let Some(info) = self.seat_info[slot.index()].as_mut() {
            info.kills = saved.kills;
            info.score = saved.score;
        }
        if slot != local {
            self.as_player(slot, |s| {
                s.game_mode.set_lives_state(saved.lives, false);
                s.deaths = saved.deaths;
            });
        }
    }

    /// A copy of everything [`Self::save_state`] writes, to be encoded elsewhere.
    #[must_use]
    pub fn freeze_state(&self) -> FrozenState {
        FrozenState(Box::new(self.state_owned()))
    }

    /// Everything of the session that play changes, as bytes.
    ///
    /// # Errors
    /// When a value cannot be encoded.
    pub fn save_state(&self) -> Result<Vec<u8>, StateError> {
        Ok(rmp_serde::to_vec_named(&self.state_ref())?)
    }

    /// Read `bytes` as a state of this build, before a level is given up for them. Reading takes most of the time of a
    /// load, so what was read is what [`Self::lay_state`] then puts over the level (T02-049).
    ///
    /// # Errors
    /// When they are not one.
    pub fn read_state(bytes: &[u8]) -> Result<ReadState, StateError> {
        let state = rmp_serde::from_slice::<State>(bytes)?;
        // Every level registers the same classes, so a fresh world stands for the save's level.
        if state.schema != crate::entities::GameplayWorld::new().class_schema_hash() {
            return Err(StateError::Schema);
        }
        Ok(ReadState(Box::new(state)))
    }

    /// Put a state of [`Self::save_state`] over this session, which has to be a session of the same
    /// level with its entities spawned and its data resolved. Nothing changes on an error.
    ///
    /// # Errors
    /// When the bytes are damaged or were written by a build with other types.
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        self.lay_state(ReadState(Box::new(rmp_serde::from_slice(bytes)?)))
    }

    /// [`Self::load_state`] of a state that was read before ([`Self::read_state`]).
    ///
    /// # Errors
    /// When it was written by a build with other types.
    pub fn lay_state(&mut self, state: ReadState) -> Result<(), StateError> {
        // The copy a chapter reset boots from has to be taken while the scripts have not run.
        self.keep_level_boot();
        let mut state = *state.0;
        if state.schema != self.gameplay.class_schema_hash() {
            return Err(StateError::Schema);
        }
        let seats = std::mem::take(&mut state.seats);
        self.put_state(state);
        // The shots' copy of the materials was saved without the colliders' ones too.
        self.projectiles
            .set_surfaces(self.gameplay.surfaces().clone());
        self.returning = seats;
        // T08-083: the copies for the co-op clients are not saved; a host that loads goes on making them.
        self.gameplay.net_tap(self.coop_events_on());
        // T08-022c: the players of the saved co-op game who are not here leave no body to hunt and no share in the
        // enemies' strength; those who are (or come) are seated anew.
        for slot in 1..crate::coop::MAX_PLAYERS {
            // T09-855: the saved takes may be another's than of him who sits here now.
            self.take_over_seat(slot);
            if self.seat_info[slot].is_none() {
                self.gameplay.remove_player(slot as u32);
            }
        }
        self.player_count = u8::try_from(self.seat_count()).unwrap_or(1).max(1);
        for slot in self.seated() {
            self.claim_saved_seat(slot);
        }
        self.restored = false;
        // T09-855: a co-op game saved before this player's first action must not stay unhurtable
        // where nobody waits for that action.
        if self.spawn_protection == super::seats::UNTIL_HE_ACTS {
            self.spawn_protection = super::seats::SPAWN_PROTECTION;
        }
        // The scope is the app's, which starts unzoomed.
        self.zoom_fov_multiplier = 1.0;
        self.zoom_damage_scale = 1.0;
        self.fx = FxQueue::default();
        self.fx.set_tap(self.coop_events_on());
        self.weapon_contacts.clear();
        self.body_terms.clear();
        self.last_explosions.clear();
        self.last_kills.clear();
        self.impact_marks = ImpactMarks::new();
        self.player_hits.clear();
        self.gameplay.replay_sounds();
        // T09-855: the diving loop of a player saved under water, which only the dive started.
        if self.breath.is_under() {
            self.gameplay
                .queue_world_sound(crate::world_sounds::WorldSound::PlayerDiving { on: true });
        }
        // The collision world is the level's with what the gameplay world says on it.
        let solidity = self.gameplay.static_solidity();
        self.physics.set_static_solid(&solidity);
        self.gameplay.place_colliders(&mut self.physics);
        Ok(())
    }
}
