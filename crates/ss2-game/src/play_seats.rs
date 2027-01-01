//! Several players in one [`PlaySession`] (T08-035).
//!
//! **How it is built.** The session's per-player fields (walker, camera, vitals, pickups, power-ups,
//! death state, ...) stay plain fields of [`PlaySession`]: they hold the *active* seat. The other
//! seats are parked as a [`PlayerState`] bundle and are swapped in for exactly the time something
//! has to act for them ([`PlaySession::as_player`]). Between two public calls the active seat is
//! always the local player ([`PlaySession::set_local_player`], slot 0 unless a client says
//! otherwise), so every single-player accessor and `update` keep working unchanged on "the player".
//!
//! One tick of several players ([`PlaySession::step_seats`]) runs the world once (with the
//! lowest seat: spawners, scripts, AI, projectiles) and the player-only part of
//! [`PlaySession::update`] for every other seat. Enemies pick the nearest living player
//! (`think_ai` is given every living player), and what an enemy does to its foe is done as that
//! player (`as_player`).
//!
//! **Stand-ins.** Weapons of seats are not stepped here (the owner of `PlayerWeapons` needs the
//! weapon data cache and the VFS, which the app has): the seat keeps the last [`NetInput`] and
//! the weapon the app says it holds ([`PlaySession::set_held_weapon`]). Launch pads and a ride
//! with several seats only work for the lowest seat.

use ss2_core::math::Vec3;
use ss2_physics::controller::Walker;

use super::{Mode, PLAYER_TARGET, PlayInput, PlaySession};
use crate::coop::{self, NetInput, PlayerSlot, held, pressed};
use crate::damage::{Damage, Dealer};
use crate::freefly::{FreeFlyCamera, FreeFlyConfig};
use crate::items::PlayerPickups;
use crate::play::coop_replication::InventoryNet;
use crate::player::{self, PlayerVitals};
use crate::player_view::PlayerView;
use crate::power_ups::PowerUpTimers;
use crate::projectile::DamageType;
use crate::rules::GameMode as _;

/// Everything of a [`PlaySession`] that belongs to one player (the parked form of a seat).
pub(super) struct PlayerState {
    pub(super) walker: Walker,
    pub(super) rider: Option<crate::entities::Riding>,
    pub(super) door_rider: Option<crate::entities::DoorRiding>,
    /// What the ground did to him in his last step (T08-157): his own picture is drawn on by it.
    pub(super) ridden: Vec3,
    pub(super) grip: crate::solid_bodies::Grip,
    pub(super) camera: FreeFlyCamera,
    pub(super) mode: Mode,
    pub(super) respawns: u32,
    pub(super) view: PlayerView,
    pub(super) last_fall_damage: Option<u32>,
    pub(super) zoom_fov_multiplier: f32,
    pub(super) zoom_damage_scale: f32,
    pub(super) fire_before: bool,
    pub(super) throw_wound: Option<f32>,
    pub(super) fire_taken: bool,
    pub(super) boot: Option<crate::chapter_start::PlayerBoot>,
    pub(super) grenade: super::grenade::Throwing,
    pub(super) saw_shake: crate::circular_saw::SawShake,
    pub(super) weapon_contacts: Vec<crate::weapon_contact::WeaponContact>,
    pub(super) body_terms: Vec<&'static str>,
    pub(super) drive: Option<super::rides::RideDrive>,
    pub(super) third_person: crate::third_person::ThirdPerson,
    pub(super) freezing: crate::hazards::Freezing,
    pub(super) vitals: PlayerVitals,
    pub(super) deaths: u32,
    pub(super) serious_bombs_used: u32,
    pub(super) death_message: f32,
    pub(super) fell: i32,
    pub(super) dying: Option<f32>,
    pub(super) abyss_fall: Option<Vec3>,
    pub(super) player_hits: Vec<super::PlayerHit>,
    pub(super) voice: crate::world_sounds::PlayerVoice,
    pub(super) breath: crate::fluids::Breath,
    pub(super) pickups: PlayerPickups,
    pub(super) power_ups: PowerUpTimers,
    pub(super) since_use: f32,
    pub(super) recharge: crate::player::Recharge,
    pub(super) respawn_due: bool,
    pub(super) respawn_at_chapter: bool,
    pub(super) spawn_protection: f32,
}

impl PlayerState {
    /// A player standing at `start`, with the values a level starts a player with.
    pub(super) fn new(start: Vec3) -> Self {
        Self {
            walker: Walker::new(start),
            rider: None,
            door_rider: None,
            ridden: Vec3::ZERO,
            grip: Default::default(),
            camera: FreeFlyCamera::new(start, FreeFlyConfig::default()),
            mode: Mode::Walk,
            respawns: 0,
            view: PlayerView::new(),
            last_fall_damage: None,
            zoom_fov_multiplier: 1.0,
            zoom_damage_scale: 1.0,
            fire_before: false,
            throw_wound: None,
            fire_taken: false,
            boot: None,
            grenade: Default::default(),
            saw_shake: Default::default(),
            weapon_contacts: Vec::new(),
            body_terms: Vec::new(),
            drive: None,
            third_person: Default::default(),
            freezing: Default::default(),
            vitals: PlayerVitals::spawn(player::NOMINAL_HEALTH, player::DEFAULT_START_ARMOR),
            deaths: 0,
            serious_bombs_used: 0,
            death_message: 0.0,
            fell: 0,
            dying: None,
            abyss_fall: None,
            player_hits: Vec::new(),
            voice: Default::default(),
            breath: Default::default(),
            pickups: PlayerPickups::new(),
            power_ups: PowerUpTimers::new(),
            since_use: f32::INFINITY,
            recharge: Default::default(),
            respawn_due: false,
            respawn_at_chapter: false,
            spawn_protection: 0.0,
        }
    }
}

/// Swap each named field of the session with the bundle's.
macro_rules! exchange_fields {
    ($session:expr, $state:expr; $($field:ident),+ $(,)?) => {
        $( std::mem::swap(&mut $session.$field, &mut $state.$field); )+
    };
}

/// How far above or below the place a player is put from a second player's spot may be, metres: the step
/// he walks without a fall (T07-097).
const SPOT_STEP: f32 = 0.6;

/// The original's offset (right, back) in metres of a player from the chapter's start place, by
/// slot: two rings around it, and (2, 2) for the slots past the table (`docs/re/door-mover-rules.md`
/// section 10). The table's slot 0 is the first player; here that is the host, who stands on the
/// start itself, so a seat of slot 1 or more uses it.
#[must_use]
pub(crate) fn chapter_spot(slot: u8) -> (f32, f32) {
    const TABLE: [(f32, f32); 15] = [
        (-1.0, 0.0),
        (-1.0, 1.0),
        (0.0, 1.0),
        (1.0, 1.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (0.0, -1.0),
        (-1.0, -1.0),
        (-2.0, -1.0),
        (-2.0, 0.0),
        (-2.0, 1.0),
        (-2.0, 2.0),
        (-1.0, 2.0),
        (0.0, 2.0),
        (1.0, 2.0),
    ];
    TABLE.get(usize::from(slot)).copied().unwrap_or((2.0, 2.0))
}

impl PlaySession {
    /// Swap the session's per-player fields with `state`.
    fn exchange(&mut self, state: &mut PlayerState) {
        exchange_fields!(
            self, state;
            walker, rider, door_rider, ridden, grip, camera, mode, respawns, view, last_fall_damage,
            zoom_fov_multiplier, zoom_damage_scale, fire_before, throw_wound, fire_taken, boot,
            grenade, saw_shake, weapon_contacts, body_terms, drive, third_person, freezing,
            vitals, deaths, serious_bombs_used, death_message, fell, dying, abyss_fall, player_hits, voice, breath, pickups,
            power_ups, since_use, recharge, respawn_due, spawn_protection,
            respawn_at_chapter,
        );
    }

    /// T08-079: takes the hits the player in `slot` took and says where the hardest one with a
    /// direction came from. Only of a parked seat: the hits of the seat at play are its own HUD's
    /// ([`PlaySession::take_player_hits`]). Nobody else drains a parked seat's.
    pub(super) fn take_remote_hit_direction(&mut self, slot: PlayerSlot) -> Option<Vec3> {
        let state = self.parked.get_mut(slot.index())?.as_mut()?;
        std::mem::take(&mut state.player_hits)
            .into_iter()
            .filter_map(|h| h.towards_source.map(|d| (h.amount, d)))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, d)| d)
    }

    /// Make `slot` the seat whose state is in the session's fields. A slot nobody sits in is
    /// refused (`false`).
    fn switch_active(&mut self, slot: PlayerSlot) -> bool {
        if slot == self.active {
            return true;
        }
        let Some(mut state) = self.parked.get_mut(slot.index()).and_then(Option::take) else {
            return false;
        };
        self.exchange(&mut state);
        self.parked[self.active.index()] = Some(state);
        // T08-023b: a life given to the seat that was active (an extra-life item, the score)
        // goes to every other seat too.
        let shared = self.game_mode.take_shared_lives();
        if shared > 0 && self.seat_count() > 1 {
            // T09-855: the seat at play had run out: the life is the one its next respawn
            // uses, as for the others ([`Self::share_lives`]).
            let (left, over) = self.game_mode.lives_state();
            if over && left > 0 {
                self.game_mode.set_lives_state(left - 1, false);
            }
            self.share_lives(shared);
        }
        // T08-055: the lives go with the seat.
        let held = self.game_mode.lives_state();
        if let Some(Some(info)) = self.seat_info.get_mut(self.active.index()) {
            info.lives = Some(held);
        }
        let (lives, over) = self
            .seat_info
            .get(slot.index())
            .and_then(Option::as_ref)
            .and_then(|i| i.lives)
            .unwrap_or((self.game_mode.rules().max_lives(), false));
        self.game_mode.set_lives_state(lives, over);
        self.active = slot;
        // T08-052: what this seat fires is its own.
        self.projectiles.set_launch_slot(slot.0);
        self.gameplay.set_acting_slot(u32::from(slot.0));
        true
    }

    /// The lives the seat `slot` has left and whether it has spent them all (T09-775).
    pub(super) fn seat_lives(&self, slot: PlayerSlot) -> (u32, bool) {
        if slot == self.active {
            return self.game_mode.lives_state();
        }
        self.seat_info
            .get(slot.index())
            .and_then(Option::as_ref)
            .and_then(|i| i.lives)
            .unwrap_or((self.game_mode.rules().max_lives(), false))
    }

    /// Give `n` extra lives to every seated player except the active seat, which already has
    /// them (T08-023b). A seat that had run out of lives gets its life as the one its next
    /// respawn uses, so it can come back.
    fn share_lives(&mut self, n: u32) {
        let active = self.active.index();
        let max = self.game_mode.rules().max_lives();
        for (i, seat) in self.seat_info.iter_mut().enumerate() {
            let Some(info) = seat else { continue };
            if i == active {
                continue;
            }
            let (lives, over) = info.lives.unwrap_or((max, false));
            info.lives = Some(if over {
                (n - 1, false)
            } else {
                (lives.saturating_add(n), false)
            });
        }
    }

    /// Run `f` with `slot`'s state in the session's fields, then put the previous seat back.
    /// An empty seat runs nothing and gives `None`.
    pub(super) fn as_player<R>(
        &mut self,
        slot: PlayerSlot,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        let before = self.active;
        if !self.switch_active(slot) {
            return None;
        }
        let out = f(self);
        self.switch_active(before);
        Some(out)
    }

    /// Run `f` as the player of `slot` (its walker, vitals, view and pickups are the session's
    /// for the call), for what the app does on a seat's behalf: firing its weapons, collecting
    /// pickups. An empty seat runs nothing and gives `None`.
    pub fn as_seat<R>(&mut self, slot: PlayerSlot, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        self.as_player(slot, f)
    }

    /// Run `f` as every seated player in turn, lowest slot first.
    pub(super) fn for_each_player(&mut self, mut f: impl FnMut(&mut Self)) {
        for slot in self.seated() {
            self.as_player(slot, &mut f);
        }
    }

    /// Turn the local view by a frame's mouse `look` (the zoom slows it as in [`Self::update`]) and say where it
    /// points now, `(yaw, pitch)` in radians. A co-op frame sends that absolute view with its input (T08-040). Who gets on
    /// or off a ride is turned by the climb alone (T09-897).
    pub fn turn_view(&mut self, look: ss2_core::math::Vec2) -> (f32, f32) {
        if self.climbing() {
            return (self.camera.yaw(), self.camera.pitch());
        }
        let turn = crate::freefly::FreeFlyInput {
            look: look * self.zoom_fov_multiplier,
            ..crate::freefly::FreeFlyInput::default()
        };
        self.camera.update(0.0, &turn);
        self.limit_the_look();
        (self.camera.yaw(), self.camera.pitch())
    }

    /// Turn the local view to `yaw` and `pitch`, radians: a recording that is played (T08-025b).
    pub fn set_view(&mut self, yaw: f32, pitch: f32) {
        self.camera.set_view(yaw, pitch);
    }

    /// The seated slots, lowest first.
    #[must_use]
    pub fn seated(&self) -> Vec<PlayerSlot> {
        self.seat_info
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_some())
            .map(|(i, _)| PlayerSlot(i as u8))
            .collect()
    }

    /// How many players sit in this session.
    #[must_use]
    pub fn seat_count(&self) -> usize {
        self.seat_info.iter().flatten().count()
    }

    /// Whether a seat besides the active one holds a living player (T09-322): a team's foes are not
    /// all dead while one is.
    pub(super) fn another_player_alive(&mut self) -> bool {
        let me = self.active;
        self.seated()
            .into_iter()
            .filter(|slot| *slot != me)
            .any(|slot| self.as_player(slot, |s| s.vitals.is_alive()) == Some(true))
    }

    /// Whether a team plays (the death rules of a team, not of a lone player): more than one seat
    /// has been taken, or the game is a server's, whose first player waits for others (T08-004), or a guest's, who may be
    /// alone there (T08-127).
    pub(super) fn is_coop(&self) -> bool {
        self.host_only || self.replica.is_some() || self.seat_count() > 1
    }

    /// Whether a player of another machine sits in this session.
    #[must_use]
    pub fn has_remote_seats(&self) -> bool {
        self.seated().into_iter().any(|slot| slot != self.local)
    }

    /// T08-004: nobody plays on this machine (a dedicated server). The host's seat is given up
    /// with its body, so nothing hunts it, no trigger feels it and it counts for nothing; the
    /// world is stepped by the lowest seat taken and stands still while there is none. Call it
    /// when the level is made, before anyone is seated.
    pub fn host_only(&mut self) {
        self.host_only = true;
        self.seat_info[self.local.index()] = None;
        self.gameplay.remove_player(self.local.0.into());
        self.push_session_rules();
    }

    /// Whether the active seat has spent its lives (T08-055); a seat out stays dead while the
    /// others play on.
    pub(super) fn seat_out(&self) -> bool {
        self.game_mode.is_game_over()
    }

    /// A seat that ran out of lives comes back with a full set when the team starts the chapter
    /// again (stand-in: the original restores each player's saved lives).
    pub(super) fn revive_if_out(&mut self) {
        if self.seat_out() {
            self.game_mode.continue_after_game_over();
        }
    }

    /// Whether the blasts of one player hurt the others (T08-052; off by default).
    pub fn set_coop_friendly_fire(&mut self, on: bool) {
        self.coop_friendly_fire = on;
    }

    /// Whether a player's shots, blasts and kicks hurt the other players: the session option
    /// `sgp_bFriendlyFire` (the host's [`GameRuleToggles`](crate::rules::GameRuleToggles)) or
    /// [`Self::set_coop_friendly_fire`]. Off by default (T08-023b).
    #[must_use]
    pub fn friendly_fire_on(&self) -> bool {
        self.coop_friendly_fire || self.game_mode.rules().friendly_fire()
    }

    /// Credit a kill worth `score` to the seat `slot` (T08-052).
    pub(super) fn credit_seat(&mut self, slot: u8, score: i64) {
        if let Some(Some(seat)) = self.seat_info.get_mut(usize::from(slot)) {
            seat.kills += 1;
            seat.score += score;
        }
    }

    /// Kills, score and deaths of the player in `slot`, counted on the host since the level
    /// began (T08-052). Credit goes to the seat whose shot made the kill; what no seat fired
    /// (a flame, a prop, a script) goes to the seat that was stepped.
    #[must_use]
    pub fn player_stats(&self, slot: PlayerSlot) -> Option<PlayerStats> {
        let seat = self.seat_info.get(slot.index())?.as_ref()?;
        let deaths = if slot == self.active {
            self.deaths
        } else {
            self.parked.get(slot.index())?.as_deref()?.deaths
        };
        Some(PlayerStats {
            kills: seat.kills,
            score: seat.score,
            deaths,
        })
    }

    /// The slot whose state the session's plain accessors ([`PlaySession::feet`], ...) read.
    #[must_use]
    pub fn local_player(&self) -> PlayerSlot {
        self.local
    }

    /// Make `slot` the player the plain accessors and [`PlaySession::update`] speak for (a client
    /// plays its own slot). A slot nobody sits in is ignored.
    pub fn set_local_player(&mut self, slot: PlayerSlot) {
        if self.switch_active(slot) {
            self.local = slot;
            self.gameplay.set_local_slot(u32::from(slot.0));
        }
    }

    /// The slot of the player at this screen (T08-055): the one the app's own calls are for.
    #[must_use]
    pub fn local_slot(&self) -> u32 {
        u32::from(self.local.0)
    }

    /// The world slot of the active seat, for [`crate::entities::GameplayWorld`] records.
    pub(super) fn active_slot(&self) -> u32 {
        u32::from(self.active.0)
    }

    /// The entity id of the active seat's player.
    pub(super) fn me(&self) -> ss2_sim::EntityId {
        crate::entities::player_entity_id(self.active_slot())
    }

    /// The name `slot` joined with.
    #[must_use]
    pub fn player_name(&self, slot: PlayerSlot) -> Option<&str> {
        self.seat_info
            .get(slot.index())?
            .as_ref()
            .map(|s| s.name.as_str())
    }

    /// Who the player in `slot` looks like (T09-009): a choice of [`crate::player_look`], empty for Sam.
    #[must_use]
    pub fn player_look(&self, slot: PlayerSlot) -> &str {
        self.player_looks.get(&slot.0).map_or("", String::as_str)
    }

    /// Give the player in `slot` another look; the clients hear of it now.
    pub fn set_player_look(&mut self, slot: PlayerSlot, look: &str) {
        let look = crate::player_look::clean_id(look);
        if slot.index() >= coop::MAX_PLAYERS || look == self.player_look(slot) {
            return;
        }
        if look.is_empty() {
            self.player_looks.remove(&slot.0);
        } else {
            self.player_looks.insert(slot.0, look);
        }
        self.coop_roster_now();
    }

    /// Rename a seated player (T08-069): the host's own seat takes the name of the host's player, a replica
    /// takes the names the host tells. Cut to 24 characters; an empty name is ignored. `false` when nobody sits there.
    pub fn set_player_name(&mut self, slot: PlayerSlot, name: &str) -> bool {
        let clean: String = name
            .chars()
            .filter(|c| !c.is_control())
            .take(super::coop_replication::MAX_NAME_CHARS)
            .collect();
        let clean = clean.trim();
        let Some(Some(seat)) = self.seat_info.get_mut(slot.index()) else {
            return false;
        };
        if !clean.is_empty() && seat.name != clean {
            clean.clone_into(&mut seat.name);
            // The clients hear of it now.
            self.coop_roster_now();
        }
        true
    }

    /// Tell the session which weapon slot the app's inventory of `slot` holds (a stand-in for the
    /// seat's own inventory, see the module docs); shown by [`PlaySession::player_info`].
    pub fn set_held_weapon(&mut self, slot: PlayerSlot, weapon: Option<u16>) {
        if let Some(Some(seat)) = self.seat_info.get_mut(slot.index()) {
            seat.held_weapon = weapon;
        }
    }

    /// Tell the session which weapon the left hand of `slot` holds, when it has two (T08-065).
    pub fn set_held_left_weapon(&mut self, slot: PlayerSlot, weapon: Option<u16>) {
        if let Some(Some(seat)) = self.seat_info.get_mut(slot.index()) {
            seat.held_left = weapon;
        }
    }

    /// How deep in water the feet of a body at `feet` stand (T08-065): from the level's own water
    /// boxes, so a replica knows it without being told.
    #[must_use]
    pub fn wading_at(&self, feet: Vec3) -> Option<crate::fluids::Wading> {
        let height = crate::player_hull::PLAYER_HULL_HEIGHT;
        let column = self.gameplay.fluid_at(feet, height)?;
        Some(crate::fluids::Wading {
            surface: column.surface,
            ratio: column.ratio(feet.y, crate::player_hull::PLAYER_HULL_RADIUS, height),
        })
    }

    /// Tell the session what the app's inventory of `slot` owns, for the snapshot (T08-045); only the
    /// weapons and ammunition count, the power-ups are the session's own.
    pub fn set_seat_inventory(&mut self, slot: PlayerSlot, inventory: InventoryNet) {
        if let Some(Some(seat)) = self.seat_info.get_mut(slot.index()) {
            seat.inventory = inventory;
        }
    }

    /// Whether the player in `slot` is not here now: nothing is heard of him, or his game loads (T08-180).
    #[must_use]
    pub fn is_away(&self, slot: PlayerSlot) -> bool {
        self.away.contains(&slot)
    }

    /// The input to step the weapons of `slot` with: the last one the host used, and the fire keys that any tick since the last
    /// call held (T08-182). The app steps the weapons once a frame; a host at under 60 frames a second runs several ticks in
    /// one, and a quick shot that was over by the last of them was never fired. What was pressed in one of them goes where
    /// that one aimed ([`Self::with_aim_of`]) and is judged by what it saw (T08-196).
    pub fn take_weapon_input(&mut self, slot: PlayerSlot) -> Option<NetInput> {
        let seat = self.seat_info.get_mut(slot.index())?.as_mut()?;
        let mut input = seat.last_input;
        input.buttons |= std::mem::take(&mut seat.fired_since);
        if let Some(press) = seat.pressed_at.take() {
            (input.yaw, input.pitch) = (press.yaw, press.pitch);
            (input.view_tick, input.fire_seq) = (press.view_tick, press.fire_seq);
        }
        Some(input)
    }

    /// Run `f` (a shot or a throw of the active seat, inside [`Self::as_seat`]) with the view turned to where `input`, of
    /// [`Self::take_weapon_input`], aims.
    pub fn with_aim_of<R>(&mut self, input: &NetInput, f: impl FnOnce(&mut Self) -> R) -> R {
        let last = self.last_input(self.active);
        if last.is_none_or(|last| (last.yaw, last.pitch) == (input.yaw, input.pitch)) {
            return f(self);
        }
        let (yaw, pitch) = (self.camera.yaw(), self.camera.pitch());
        self.camera.set_view(input.yaw, input.pitch);
        let out = f(self);
        self.camera.set_view(yaw, pitch);
        out
    }

    /// The last input the host used for `slot`.
    #[must_use]
    pub fn last_input(&self, slot: PlayerSlot) -> Option<NetInput> {
        self.seat_info
            .get(slot.index())?
            .as_ref()
            .map(|s| s.last_input)
    }

    /// What can be seen of `slot`'s player from outside: the app draws other players from this.
    #[must_use]
    pub fn player_info(&self, slot: PlayerSlot) -> Option<PlayerInfo> {
        let seat = self.seat_info.get(slot.index())?.as_ref()?;
        let held_weapon = seat.held_weapon;
        let held_left = seat.held_left;
        let mut inventory = seat.inventory;
        if slot == self.active {
            inventory.power_ups = self.power_ups.centis_left(self.play_time);
            return Some(PlayerInfo::of(self, held_weapon, held_left, inventory));
        }
        let p = self.parked.get(slot.index())?.as_deref()?;
        Some(PlayerInfo {
            feet: p.walker.position,
            yaw: p.camera.yaw(),
            pitch: p.camera.pitch(),
            health: p.vitals.health(),
            armor: p.vitals.armor(),
            alive: p.vitals.is_alive(),
            crouched: p.walker.crouched(),
            grounded: p.walker.grounded,
            velocity: p.walker.velocity,
            flying: p.mode == Mode::Fly,
            held_weapon,
            held_left_weapon: held_left,
            wading: self.wading_at(p.walker.position),
            deaths: p.deaths,
            inventory: InventoryNet {
                power_ups: p.power_ups.centis_left(self.play_time),
                ..inventory
            },
        })
    }

    /// Seat a player: a body at the chapter's start with fresh vitals. `false` when the slot is
    /// taken or out of range.
    pub fn seat_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        if slot.index() >= coop::MAX_PLAYERS || self.seat_info[slot.index()].is_some() {
            return false;
        }
        self.seat_info[slot.index()] = Some(SeatInfo::new(name));
        self.take_over_seat(slot.index());
        // T08-051: a new client gets a whole snapshot first.
        self.coop_resync(slot);
        self.parked[slot.index()] = Some(Box::new(PlayerState::new(self.scene.start().position)));
        // Lives given while this was a lone player's session are not a team's to share.
        self.game_mode.take_shared_lives();
        // T08-113: nor do the statistics he froze as he went on alone without lives (also in a loaded game) stand still
        // for a team: its score is one for all.
        self.game_mode.count_again();
        self.player_count = u8::try_from(self.seat_count()).unwrap_or(1).max(1);
        // T09-055: the enemies' strength follows the seats connected right now, on every hit
        // (`push_session_rules`), not a factor frozen into the enemies' health at spawn.
        self.push_session_rules();
        self.as_player(slot, |s| {
            s.respawn();
            // T08-037: no damage for a player who just came in.
            s.protect_boot();
            s.stand_beside_the_start(slot);
        });
        self.claim_saved_seat(slot);
        true
    }

    /// T09-855: who sits in the seat `index` now has his takes as he left them, another does not.
    /// The name is all the session knows of a player.
    pub(super) fn take_over_seat(&mut self, index: usize) {
        let Some(info) = &self.seat_info[index] else {
            return;
        };
        if let Some(before) = self.seat_takers[index].replace(info.name.clone())
            && before != info.name
        {
            self.gameplay
                .forget_takes(u32::try_from(index).unwrap_or(u32::MAX));
        }
    }

    /// T08-076: not on top of each other: the original's table of whole metres around the
    /// chapter's start (`docs/re/door-mover-rules.md` section 10), in the chapter's frame.
    fn stand_beside_the_start(&mut self, slot: PlayerSlot) {
        if slot.0 == 0 {
            return;
        }
        let (a, b) = chapter_spot(slot.0);
        let (sin, cos) = self.camera.yaw().sin_cos();
        let right = Vec3::new(cos, 0.0, -sin);
        let back = Vec3::new(sin, 0.0, cos);
        let offset = right * a + back * b;
        // A spot inside a wall or over nothing: half the way, else where the chapter puts the body.
        // (A chapter that starts in the air, as one that drops him in does, has no floor to ask for.)
        let on_floor = self.floor_near(self.walker.position);
        for scale in [1.0, 0.5] {
            let to = self.walker.position + offset * scale;
            if self.physics_free_at(to) && (!on_floor || self.floor_near(to)) {
                self.teleport(to);
                break;
            }
        }
    }

    /// Whether there is a floor to stand on at `feet`, the height of the place he is put from
    /// give or take [`SPOT_STEP`]: not over a drop or a pit (T07-097).
    fn floor_near(&self, feet: Vec3) -> bool {
        let from = self.walker.position.y;
        let up = Vec3::new(feet.x, from + SPOT_STEP, feet.z);
        let hit = ss2_physics::ballistics::ray_hit(
            &self.physics,
            up,
            Vec3::NEG_Y,
            2.0 * SPOT_STEP,
            &ss2_physics::query::QueryFilter::default(),
        );
        hit.is_some_and(|h| !h.started_overlapping && h.normal.y > 0.5)
    }

    /// A teammate of the player who put the level back to the chapter: he starts it again where
    /// it starts, not where he stood (an ordinary team respawn is in place).
    pub(super) fn boot_at_the_start(&mut self, slot: PlayerSlot) {
        // The world is a new one: what he drove is not to be moved to where he drove it.
        self.drive = None;
        self.forget_the_old_world();
        self.respawn_in_team();
        self.teleport_to_chapter_place(slot);
        self.sync_player_record();
    }

    /// Put the player at play, seat `slot`, where the current chapter puts that seat: its place,
    /// its heading, and the slot's offset around it (`docs/re/door-mover-rules.md` section 10).
    pub(super) fn teleport_to_chapter_place(&mut self, slot: PlayerSlot) {
        let (feet, yaw) = self.start_place();
        self.teleport(feet);
        let (sin, cos) = yaw.sin_cos();
        self.look_at(self.camera.position() + Vec3::new(-sin, 0.0, -cos));
        self.stand_beside_the_start(slot);
    }

    /// Whether a body at `feet` can be put there from where this one stands: nothing of the
    /// level in between.
    fn physics_free_at(&self, feet: Vec3) -> bool {
        let from = self.walker.position + Vec3::Y * 0.9;
        let delta = feet + Vec3::Y * 0.9 - from;
        let distance = delta.length();
        distance < 1e-3
            || ss2_physics::ballistics::ray_hit(
                &self.physics,
                from,
                delta / distance,
                distance + 0.4,
                &ss2_physics::query::QueryFilter::default(),
            )
            .is_none()
    }

    /// A guest's game: the seats the host does not list are nobody's here either (T08-127). That is the seat every session
    /// begins with, on a server nobody plays on, and the seat of one who left.
    pub(super) fn keep_only_seats(&mut self, listed: &[PlayerSlot]) {
        for slot in self.seated() {
            if slot == self.local || slot == self.active || listed.contains(&slot) {
                continue;
            }
            let id = u32::from(slot.0);
            // The host says what becomes of the ride he sat in.
            self.gameplay
                .replica_seat(crate::entities::player_entity_id(id), None);
            self.gameplay.remove_player(id);
            self.seat_info[slot.index()] = None;
            self.parked[slot.index()] = None;
            self.player_count = u8::try_from(self.seat_count()).unwrap_or(1).max(1);
            self.push_session_rules();
        }
    }

    /// Take a seat away with its body. The local player cannot be removed.
    pub fn unseat_player(&mut self, slot: PlayerSlot) {
        if slot == self.local || slot.index() >= coop::MAX_PLAYERS {
            return;
        }
        let was_over = self.game_over();
        self.keep_seat_of_leaver(slot);
        // T08-114: he gets out of what he rides as with the key: a craft is not left on its side, its gun does not
        // go on turning.
        if self.seat_rides(slot) {
            self.as_player(slot, Self::dismount);
        }
        if self.seat_info[slot.index()].take().is_none() {
            return;
        }
        self.away.remove(&slot);
        self.coop_resync(slot);
        self.coop_forget_seat(slot);
        let was_active = self.active == slot;
        if was_active {
            self.switch_active(self.local);
        }
        // T09-855: was he the last one living?
        let lived = self
            .parked
            .get(slot.index())
            .and_then(Option::as_ref)
            .is_some_and(|p| p.vitals.is_alive());
        self.parked[slot.index()] = None;
        // The clients hear of it now.
        self.coop_roster_now();
        self.gameplay.remove_player(slot.0.into());
        self.player_count = u8::try_from(self.seat_count()).unwrap_or(1).max(1);
        self.push_session_rules();
        // The one who leaves may be the last with a life.
        if !was_over && self.is_coop() && self.game_over() {
            self.coop_note(super::coop_replication::NetEvent::TeamOutOfLives);
        }
        if lived && self.seat_count() > 0 {
            let living = self
                .seated()
                .into_iter()
                .any(|s| self.as_player(s, |s| s.vitals.is_alive()) == Some(true));
            if !living {
                // As at the last death: the hunters are told.
                self.gameplay.player_died();
            }
        }
    }

    /// T08-171: the player of `slot` wants to skip the camera sequence that plays. It is skipped at once when more than half of
    /// the players do (the original lets any one of them); whether it was. One who is away does not count (T08-180).
    pub fn vote_to_skip(&mut self, slot: PlayerSlot) -> bool {
        self.note_skip_vote(slot);
        self.count_skip_votes()
    }

    /// How many players want to skip the camera sequence that plays, and how many it takes; `None` while nobody does.
    #[must_use]
    pub fn skip_votes(&self) -> Option<(usize, usize)> {
        let (_, who) = self.skip_votes.as_ref()?;
        let have = who.difference(&self.away).count();
        (have > 0).then(|| (have, self.skip_votes_needed()))
    }

    /// More than half of the players who are there.
    fn skip_votes_needed(&self) -> usize {
        let here = self.seated().into_iter().filter(|s| !self.away.contains(s));
        here.count() / 2 + 1
    }

    fn note_skip_vote(&mut self, slot: PlayerSlot) {
        let Some(camera) = self.gameplay.current_camera().map(|c| c.entity) else {
            return;
        };
        let votes = self
            .skip_votes
            .get_or_insert_with(|| (camera, Default::default()));
        if votes.0 != camera {
            *votes = (camera, Default::default());
        }
        votes.1.insert(slot);
    }

    fn count_skip_votes(&mut self) -> bool {
        let seated = self.seated();
        let needed = self.skip_votes_needed();
        let playing = self.gameplay.current_camera().map(|c| c.entity);
        let Some((camera, who)) = &mut self.skip_votes else {
            return false;
        };
        who.retain(|slot| seated.contains(slot));
        let camera = *camera;
        if playing != Some(camera) || who.is_empty() {
            self.skip_votes = None;
            return false;
        }
        if who.difference(&self.away).count() < needed {
            return false;
        }
        self.skip_votes = None;
        let cut = self.gameplay.camera_user_break(camera);
        if cut {
            // T10-196: what the scene's people were still saying is not left to go on over the game. T10-211: for the whole team,
            // whoever's vote decided.
            self.gameplay.clear_conversation();
        }
        cut
    }

    /// One tick for every seat with `inputs` (a seat without an entry repeats its last input).
    /// The lowest seat steps the world.
    pub fn step_seats(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        let slots = self.seated();
        if self.host_only {
            // Putting the team back at a chapter gives the empty seat its body again.
            self.gameplay.remove_player(self.local.0.into());
            if slots.is_empty() {
                self.coop_tap_refresh();
                return;
            }
        }
        let mut skips = Vec::new();
        let mut pinged = Vec::new();
        let mut acted = Vec::new();
        for (slot, input) in inputs {
            if let Some(Some(seat)) = self.seat_info.get_mut(slot.index())
                && input.is_sane()
            {
                // T08-075: a fire press of any player asks to break the camera (the original's client sends `UserBreak` to the
                // host).
                if input.pressed & !seat.last_input.pressed & pressed::SKIP_CAMERA != 0 {
                    skips.push(*slot);
                }
                // T09-012: a new press of the mark key.
                if input.pressed & !seat.last_input.pressed & pressed::PING != 0 {
                    pinged.push(*slot);
                }
                const FIRE: u16 = held::FIRE | held::ALT_FIRE;
                let fires = input.buttons & !seat.last_input.buttons & FIRE != 0;
                let throws = input.pressed & !seat.last_input.pressed & pressed::GRENADE != 0;
                if fires || throws {
                    seat.pressed_at.get_or_insert(*input);
                }
                seat.last_input = *input;
                seat.fired_since |= input.buttons & FIRE;
                acted.push(*slot);
            }
        }
        for slot in acted {
            self.as_player(slot, |s| {
                if s.spawn_protection == UNTIL_HE_ACTS {
                    s.spawn_protection = SPAWN_PROTECTION;
                }
            });
        }
        for slot in skips {
            self.note_skip_vote(slot);
        }
        self.count_skip_votes();
        // T08-037: copy what the clients need while more than one seat is taken.
        self.coop_tap_refresh();
        // Everybody's record is fresh before the world looks at them (triggers, AI, scripts).
        self.for_each_player(Self::sync_player_record);
        let first = slots.first().copied();
        for slot in slots {
            let Some(input) = self.last_input(slot) else {
                continue;
            };
            let play = play_input_of(&input);
            self.gameplay.net_tap_slot(slot.0);
            self.coop_note_fire(slot, &input, dt);
            self.as_player(slot, |s| {
                s.world_phase = Some(slot) == first;
                // The view is absolute; the weapon key is the app's to read.
                s.camera.set_view(input.yaw, input.pitch);
                // T08-092: his shots go where his own crosshair points (the host's player has his own view).
                if slot != PlayerSlot::HOST {
                    s.set_third_person(input.buttons & held::THIRD_PERSON != 0);
                }
                s.update_inner(&play, dt);
                // T08-052: the world phase holds the prop of its own seat only.
                if Some(slot) != first {
                    s.hold_carried(dt);
                }
                s.world_phase = true;
            });
        }
        for slot in pinged {
            self.ping(slot);
        }
        // T08-042: the targets of this tick, for the shots that were fired at it.
        self.record_lag_tick();
        self.coop_collect();
    }

    /// Put each seated player's record in the world (position, hull, health) for the scripts.
    pub(super) fn sync_player_record(&mut self) {
        let slot = self.active_slot();
        // T09-271: the hull the foes see is the ride's, in a tall ride (the walker's where it is low).
        self.gameplay.set_player_hull(slot, self.hit_hull());
        self.gameplay
            .sync_player(slot, self.feet(), self.vitals.is_alive(), self.health());
    }

    /// A player of a team was just booted (joined, came back, was put to the chapter): no
    /// damage until [`SPAWN_PROTECTION`] after his next action.
    pub(super) fn protect_boot(&mut self) {
        self.spawn_protection = UNTIL_HE_ACTS;
    }

    /// The player `respawn_due` brings back, in a team: no world reset, fresh values (T08-035).
    pub(super) fn respawn_in_team(&mut self) {
        self.respawn_due = false;
        // T08-023: the original's co-op respawn is in place (`sgp_bRespawnInPlaceInCoop`) unless
        // the death was a fall into an abyss: the player comes back where his body lay.
        let died_at = self.walker.position;
        let place = self.game_mode.rules().coop().respawn_place(
            self.abyss_fall.is_some() || self.respawn_at_chapter || self.drive.is_some(),
        );
        self.respawn();
        if place == crate::coop_rules::RespawnPlace::InPlace && died_at.is_finite() {
            self.teleport(died_at);
        } else {
            self.stand_beside_the_start(self.active);
        }
        self.protect_boot();
        self.boot = Some(crate::chapter_start::PlayerBoot::Respawn);
        self.power_ups = PowerUpTimers::new();
        self.throw_wound = None;
        self.fire_taken = self.fire_before;
    }

    /// The seated players that can be hunted now: living and not invisible, with the point the
    /// puppets look at ([`PlaySession::view_target`]).
    pub(super) fn huntable_players(&mut self) -> Vec<(PlayerSlot, Vec3)> {
        let mut out = Vec::new();
        for slot in self.seated() {
            let team = self.is_coop();
            let seen = self.as_player(slot, |s| {
                // A lone player's body is hunted even lying dead, as it always was.
                ((s.vitals.is_alive() || !team)
                    && !s.cheat_notarget
                    && !s.is_power_up_active(crate::items::PowerUpIndex::Invisibility))
                .then(|| s.view_target())
            });
            if let Some(Some(at)) = seen {
                out.push((slot, at));
            }
        }
        out
    }
}

/// Seconds of no damage for a player just seated, from his first action
/// (`docs/re/players-session-classes.md` 7.5: the multiplayer boot protection). It does not
/// shield him while he rides ([`PlaySession::spawn_protected`]).
pub const SPAWN_PROTECTION: f32 = 3.0;

/// `spawn_protection` of a seat whose client has not acted yet: the time does not run.
pub(super) const UNTIL_HE_ACTS: f32 = f32::MAX;

/// One seat of the session besides its body.
pub(super) struct SeatInfo {
    pub(super) name: String,
    pub(super) last_input: NetInput,
    /// The fire keys held in a tick since the app last stepped the seat's weapons ([`PlaySession::take_weapon_input`]).
    fired_since: u16,
    /// The input of the first tick since then in which a fire key or the grenade's went down.
    pressed_at: Option<NetInput>,
    pub(super) held_weapon: Option<u16>,
    /// The weapon in the left hand of a player with two (T08-065).
    pub(super) held_left: Option<u16>,
    /// The owned weapons and ammunition the app said (T08-045).
    pub(super) inventory: InventoryNet,
    /// What this seat has killed and scored (T08-052).
    pub(super) kills: u32,
    pub(super) score: i64,
    /// T08-055: this seat's lives left and whether it is out of them (`ps_ctLives` is per
    /// player in the original); swapped into the game mode while the seat is the active one.
    /// `None`: a full set, not taken yet.
    pub(super) lives: Option<(u32, bool)>,
    /// T10-077: what this seat last died of.
    pub(super) death: DeathCause,
}

/// What a player died of, as far as the list of the team's deaths tells it (T10-077).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeathCause {
    /// Anything the list has no words of its own for: an enemy, a hazard, a script.
    #[default]
    Other,
    /// The player's own shot or blast.
    Own,
    /// A fall out of the level.
    Abyss,
    /// The ground, too hard.
    Fall,
    /// The cold.
    Cold,
    /// Another player (friendly fire).
    Player(PlayerSlot),
}

impl DeathCause {
    /// The cause that `damage` is. `from` is the seat that dealt it, where that is another player's.
    fn of(damage: &Damage, from: Option<PlayerSlot>) -> Self {
        match (damage.dealer, damage.damage_type) {
            (Dealer::Puppet(PLAYER_TARGET), _) => from.map_or(Self::Own, Self::Player),
            (Dealer::World, DamageType::Abyss) => Self::Abyss,
            (Dealer::World, DamageType::Falling) => Self::Fall,
            (Dealer::World, DamageType::Cold) => Self::Cold,
            _ => Self::Other,
        }
    }
}

impl PlaySession {
    /// What the player in `slot` last died of (T10-077); on a client, what the host said.
    #[must_use]
    pub fn death_cause(&self, slot: PlayerSlot) -> DeathCause {
        self.seat_info
            .get(slot.index())
            .and_then(Option::as_ref)
            .map_or(DeathCause::Other, |seat| seat.death)
    }

    /// The active seat died of `damage`, dealt by the seat `from` where that is another player's.
    pub(super) fn note_death_cause(&mut self, damage: &Damage, from: Option<PlayerSlot>) {
        let (me, cause) = (self.active, DeathCause::of(damage, from));
        if let Some(Some(seat)) = self.seat_info.get_mut(me.index()) {
            seat.death = cause;
        }
    }
}

/// What one player has done (T08-052, [`PlaySession::player_stats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerStats {
    /// Puppets this player's shots killed.
    pub kills: u32,
    /// The score those kills were worth.
    pub score: i64,
    /// Times this player died.
    pub deaths: u32,
}

impl SeatInfo {
    pub(super) fn new(name: &str) -> Self {
        Self {
            name: name.chars().take(32).collect(),
            last_input: NetInput::default(),
            fired_since: 0,
            pressed_at: None,
            held_weapon: None,
            held_left: None,
            inventory: InventoryNet::default(),
            kills: 0,
            score: 0,
            lives: None,
            death: DeathCause::Other,
        }
    }
}

/// What can be seen of one player from outside ([`PlaySession::player_info`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerInfo {
    /// Where the feet are.
    pub feet: Vec3,
    /// View yaw, radians.
    pub yaw: f32,
    /// View pitch, radians.
    pub pitch: f32,
    /// Health points.
    pub health: f32,
    /// Armour points.
    pub armor: f32,
    /// Whether the player lives.
    pub alive: bool,
    /// Whether the body is crouched.
    pub crouched: bool,
    /// Whether the body stands on ground.
    pub grounded: bool,
    /// How fast the body moves.
    pub velocity: Vec3,
    /// Whether the player flies the free camera (a debug mode).
    pub flying: bool,
    /// The weapon slot the app said the player holds ([`PlaySession::set_held_weapon`]).
    pub held_weapon: Option<u16>,
    /// The weapon in the left hand, for a player with two (T08-065).
    pub held_left_weapon: Option<u16>,
    /// How deep in water the feet stand (T08-065), from the level's water.
    pub wading: Option<crate::fluids::Wading>,
    /// How many times the player died.
    pub deaths: u32,
    /// What the seat owns (T08-045).
    pub inventory: InventoryNet,
}

impl PlayerInfo {
    fn of(
        s: &PlaySession,
        held_weapon: Option<u16>,
        held_left_weapon: Option<u16>,
        inventory: InventoryNet,
    ) -> Self {
        Self {
            feet: s.walker.position,
            yaw: s.camera.yaw(),
            pitch: s.camera.pitch(),
            health: s.vitals.health(),
            armor: s.vitals.armor(),
            alive: s.vitals.is_alive(),
            crouched: s.walker.crouched(),
            grounded: s.walker.grounded,
            velocity: s.walker.velocity,
            flying: s.mode == Mode::Fly,
            held_weapon,
            held_left_weapon,
            wading: s.wading_at(s.walker.position),
            deaths: s.deaths,
            inventory,
        }
    }
}

/// What the controller needs of one seat's input of this tick.
pub(super) fn play_input_of(n: &NetInput) -> PlayInput {
    let q = |v: i8| (f32::from(v) / 127.0).clamp(-1.0, 1.0);
    PlayInput {
        movement: Vec3::new(q(n.movement[0]), q(n.movement[1]), q(n.movement[2])),
        look: Default::default(),
        jump: n.buttons & held::JUMP != 0,
        crouch: n.buttons & held::CROUCH != 0,
        sprint: n.buttons & held::SPRINT != 0,
        sprint_on_land_only: n.buttons & held::SPRINTS_IN_WATER == 0,
        no_auto_jump: n.buttons & held::NO_AUTO_JUMP != 0,
        boost: false,
        toggle_fly: false,
        use_object: n.pressed & pressed::USE != 0,
        fire: n.buttons & held::FIRE != 0 || n.pressed & pressed::RESPAWN != 0,
        alt_fire: n.buttons & held::ALT_FIRE != 0,
        toggle_view: false,
    }
}

impl coop::CoopHost for PlaySession {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        self.seat_player(slot, name)
    }

    fn remove_player(&mut self, slot: PlayerSlot) {
        self.unseat_player(slot);
        // T09-009: the next one to sit here starts as Sam.
        self.set_player_look(slot, "");
    }

    fn set_host_tick(&mut self, tick: u32) {
        self.set_net_tick(tick);
    }

    fn set_client_ack(&mut self, slot: u8, send_tick: u32, acked_ticks: &[u32]) {
        self.coop_set_client_ack(slot, send_tick, acked_ticks);
    }

    fn resync_client(&mut self, slot: u8) {
        self.coop_resync(PlayerSlot(slot));
    }

    fn say(&mut self, slot: PlayerSlot, text: &str) {
        self.chat(slot, text);
    }

    fn protect_joiner(&mut self, slot: u8) {
        self.as_player(PlayerSlot(slot), |s| {
            s.protect_boot();
        });
    }

    fn let_go(&mut self, slot: PlayerSlot) {
        self.as_player(slot, |s| {
            s.gameplay.empty_hands(u32::from(slot.0));
            // Out of a craft in the air he would fall, maybe to his death: it hovers where he left it.
            if s.riding().is_some_and(|ride| !s.gameplay.ride_flies(ride)) {
                s.dismount();
            }
        });
    }

    fn set_away(&mut self, slot: PlayerSlot, away: bool) {
        if away {
            self.away.insert(slot);
        } else {
            self.away.remove(&slot);
        }
    }

    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        self.step_seats(inputs, dt);
        // Pickups go to whoever touches them. The local player's are the app's (it owns the
        // weapons); the others take what needs no weapon inventory (stand-in, module docs).
        let local = self.local;
        for slot in self.seated() {
            if slot != local {
                self.gameplay.net_tap_slot(slot.0);
                let picked = self
                    .as_player(slot, |s| s.collect_pickups(None))
                    .unwrap_or_default();
                // T08-045: the seat's client is told what each one gave, for its HUD line.
                for p in picked {
                    super::coop_replication::queue_event(
                        self,
                        &super::coop_replication::NetEvent::ItemTaken {
                            slot,
                            effect: p.effect,
                            full: p.full,
                        },
                    );
                }
            }
        }
    }

    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        super::coop_replication::encode_snapshot_budgeted(self, viewer)
    }

    fn snapshots(&self, viewers: &[PlayerSlot]) -> Vec<Vec<u8>> {
        super::coop_replication::encode_snapshots_budgeted(self, viewers)
    }

    fn take_events(&mut self) -> Vec<Vec<u8>> {
        super::coop_replication::take_events(self)
    }
}

#[cfg(test)]
#[path = "play_coop_rules_tests.rs"]
mod rules_tests;

/// T08-119: a team of four.
#[cfg(test)]
#[path = "play_four_tests.rs"]
mod four_tests;
