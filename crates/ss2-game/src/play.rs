//! The play session of the playable MVP (T07-031): one loaded level, its collision world, a walker and a free-fly
//! camera, driven by one input frame per rendered frame. The app turns devices into [`PlayInput`] and renders from
//! [`PlaySession::camera`]; nothing here knows about windows or the GPU.
//!
//! - **Walk** (the default): the look turns the camera, the walker ([`ss2_physics::controller`], provisional
//!   numbers) moves along the camera's heading, and the camera sits at the walker's eyes.
//!   [`PlayInput::crouch`] and [`PlayInput::sprint`] (T09-007) pass straight through to the walker's own
//!   [`WalkInput`]; the walker's crouch/footstep/fall-height state is read back through
//!   [`PlaySession::footsteps`] and [`PlaySession::landed_fall_height`]/[`PlaySession::last_fall_damage`].
//! - **Fly**: the [`FreeFlyCamera`] moves freely through walls. Leaving fly mode drops the walker where the camera
//!   is. Crouch and sprint have no effect while flying (`boost` already covers "faster flying").
//!
//! A walker outside the level's enemy heights is put back over the chapter's place (T09-794).
//!
//! **Power-ups** (T09-049, `crate::power_ups` module docs): a pickup starts/extends one of the
//! seven timers; speed and jump feed [`WalkInput::speed_multiplier`]/`jump_multiplier` above,
//! serious damage scales [`PlaySession::fire_weapon_shot`]'s own `damage_multiplier`, serious
//! score scales every `PlaySession::scored` credit, invulnerability short-circuits
//! `PlaySession::apply_damage_to_player` entirely, and invisibility empties the position list
//! [`PlaySession::update`] hands the AI each tick. [`PlaySession::active_power_ups`] is the HUD's
//! own read.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Quat, Vec2, Vec3};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker, WaterPose};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{PhysMaterialId, QueryFilter, QueryWorld, SpatialQuery};
use ss2_render_api::{Aabb, Camera, Projection};
use ss2_sim::SpawnReport;
use ss2_sim::wld_records::ParsedWld;
use ss2_vfs::Vfs;
use ss2_world::nav::{NavGraph, NavMesh};
use ss2_world::scene::{Instance, LevelScene};

use crate::action_select::ActionRng;
use crate::ai::{AttackGeometry, AttackKind};
use crate::aim::{self, AimInput, Foe, Payload, ShotAim, Solution};
use crate::auto_aim::AutoAimAngle;
use crate::circular_saw::{SawCut, SawShake};
use crate::combat_fx::{self, BurningPuppet, CombatFx, FxQueue, Surface, SurfaceImpact};
use crate::damage::{Damage, DamageReceiver, Dealer, KillCredit};
use crate::debug_viz::ImpactMarks;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective, Modifiers};
use crate::enemy_bullets::{self, BulletShot, DrawnPairs, PlayerBody, RayContext, RayEnd};
use crate::entities::{
    AttackTarget, BarrierMover, EffectEvent, EnemyFiles, GameplayError, GameplayWorld, ResetKind,
    USAGE_DISTANCE, UsageTarget,
};
use crate::flames::Flames;
use crate::freefly::{FreeFlyCamera, FreeFlyConfig, FreeFlyInput};
use crate::hitscan::{ScatterLcg, ScatterRng};
use crate::items::{ItemEffect, PickedUp, PlayerPickups, PowerUpIndex};
use crate::level_statistics::LevelStatistics;
use crate::player::{self, PlayerVitals};
use crate::player_hull::PlayerHull;
use crate::player_view::{PlayerView, PlayerViewInput, main_view_fov_y};
use crate::power_ups::{self, PowerUpTimers};
use crate::projectile::{
    self, DamageHit, DamageTarget, DamageType, Explosion, ProjectileSpawn, ProjectileWorld,
    TargetId,
};
use crate::rules::{DeathOutcome, GameMode, SinglePlayerCampaign};
use crate::weapon_contact::{self, Touched, WeaponContact};
use crate::weapon_fire::{self, FireOutcome, Placement};
use crate::weapon_switch::PlayerWeapons;
use crate::weights;
use crate::world_sounds::{Jump, VoiceStep, WorldSound};
use crate::{campaign::PlayerCarry, chapter_start::PlayerBoot};

/// The player's own [`TargetId`] (T09-035; T09-001 gives the spawned puppets their own distinct
/// ids, derived from their [`ss2_sim::EntityId`], so `0` stays free for the player — nothing a
/// level spawns can ever collide with it).
pub const PLAYER_TARGET: TargetId = TargetId(0);

/// [`projectile::apply_explosion`] in the turn of the seat that launched it: what it hurts learns
/// which player that was, whoever's turn the session is in.
fn apply_seat_explosion(
    explosion: &projectile::Explosion,
    physics: &dyn ss2_physics::query::SpatialQuery,
    targets: &mut [&mut dyn crate::projectile::DamageTarget],
) -> Vec<crate::damage::KillCredit> {
    let before = GameplayWorld::blame_seat(u32::from(explosion.shooter));
    let kills = projectile::apply_explosion(explosion, physics, targets);
    GameplayWorld::blame_seat(before);
    kills
}

/// How close the middle of a projectile always has to come to the axis of the player's hull to hit
/// (T09-048), metres: 0.15 m off its surface. One with a bigger body hits as that body touches
/// (T09-940); the many tiny ones keep this reach, a **stand-in**.
pub const ENEMY_SHOT_HIT_RADIUS: f32 = 0.6;

/// How far below its eyes a character's throwing hand is, metres (T09-213). **Stand-in**.
const THROWING_HAND_DROP: f32 = 0.5;

/// An enemy's shot that does not explode on first touch bounces until its life time, as anyone's.
const ENEMY_SHOT_MAX_BOUNCES: u32 = u32::MAX;

/// What an enemy's blast launches (T09-113): a projectile class and how many, or bullets.
#[derive(Clone, Copy, Debug)]
enum EnemyShot {
    Projectile(projectile::ProjectileClass, u32),
    Bullets(BulletShot),
}

/// The scatter generator's own fixed seed (`crate::hitscan` module docs: the original's own
/// sequence is unreproducible by design, so any seed satisfies the spec; a fixed one keeps a
/// whole session's shots deterministic for tests and replays).
const SCATTER_SEED: u64 = 0x5EED;

/// How far below the level's lowest point a puppet or a driven ride may fall before it is out of
/// the level, metres.
pub const FALL_LIMIT: f32 = 100.0;

/// Chosen: how long [`PlaySession::just_died`] reports `true` after the player dies — purely
/// cosmetic. It gates nothing: the respawn waits for the fire key
/// ([`PlaySession::set_respawn_on_fire`]) or, by default, happens at once.
pub const DEATH_MESSAGE_SECONDS: f32 = 2.0;

/// How far forward the player must push to sprint, of 1.
const SPRINT_FORWARD: f32 = 0.7;

/// What the player does this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayInput {
    /// `x` right, `y` up (fly mode and a flown ride, T09-168), `z` forward; each from -1 to 1.
    pub movement: Vec3,
    /// Look change in input units (mouse pixels): `x` positive turns right, `y` positive looks down.
    pub look: Vec2,
    /// Jump (walk mode); a jump starts only on the ground, and only after the key was let go
    /// since the last one: holding it gives one jump, not a hop on every landing (T07-088).
    pub jump: bool,
    /// Crouch (walk mode; T09-007). Held, the walker shrinks; released, it stands back up only
    /// once there is room overhead ([`ss2_physics::controller::WalkInput::crouch`]). No effect
    /// while flying.
    pub crouch: bool,
    /// Sprint (walk mode; T09-007, ×1.5 ground speed, cancelled while crouched). No effect while
    /// flying; `boost` is the fly-mode equivalent.
    pub sprint: bool,
    /// The sprint counts on land only (T09-896): the input of a co-op guest of 0.1.5 or older, whose own game knows no other,
    /// and of any guest of such a host.
    pub sprint_on_land_only: bool,
    /// A co-op guest who has his auto jump switched off (T09-894); the player at this machine in his own game says it with
    /// [`PlaySession::set_auto_jump`].
    pub no_auto_jump: bool,
    /// Faster flying.
    pub boost: bool,
    /// Switch between walking and flying (pressed this frame).
    pub toggle_fly: bool,
    /// The use key was pressed this frame ([`PlaySession::use_object`]).
    pub use_object: bool,
    /// The fire key is held: a ride reads it here (T09-162) and a carried prop's throw
    /// (T09-158); the player's own weapons are stepped by the caller.
    pub fire: bool,
    /// The secondary fire key is held: a ride's secondary attack reads it here (T09-168: the
    /// player's helicopter's machine gun); the player's own weapons are stepped by the caller.
    pub alt_fire: bool,
    /// The "3rd person view" key was pressed this frame (T09-222,
    /// [`PlaySession::toggle_third_person`]).
    pub toggle_view: bool,
}

/// Walking or flying.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    /// On foot, with collision.
    Walk,
    /// Free camera, no collision.
    Fly,
}

/// A session's running stats (T09-050, [`PlaySession::stats`]): kills, play time and score —
/// `docs/re/players-session-classes.md`'s `CGameStats` minus the secrets this codebase does not
/// model yet (module docs on [`PlaySession::stats`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// Puppets killed this session so far.
    pub kills: u32,
    /// (found, total) secrets, when this level has any at all — always `None` today (module
    /// docs on [`PlaySession::stats`]).
    pub secrets: Option<(u32, u32)>,
    /// Sim seconds played so far (not wall-clock time).
    pub time: f32,
    /// The running score (`CGameStats.gs_slScore`,
    /// [`crate::rules::SinglePlayerCampaign::score`]).
    pub score: i64,
}

/// One hit the player took, for a HUD's damage indicator (T10-003, `docs/re/hud-classes-special.md`'s
/// `CDamageHudElement`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerHit {
    /// The damage after the difficulty's multiplier and the armour, in health points.
    pub amount: f32,
    /// The world-space direction from the player **towards** whatever hurt it, unit length; `None` for a hit that
    /// has no direction (no force direction, or drowning, heat and cold, which always flash the bottom edge of
    /// the screen).
    pub towards_source: Option<Vec3>,
}

/// Hits kept for the HUD at most; a session nobody drains does not grow.
const MAX_PENDING_HITS: usize = 16;

/// `ggp_fRayFromViewDistance`: how far the player's view ray looks, metres.
const VIEW_RAY_DISTANCE: f32 = 1000.0;

/// The world as a walker sees it when one collider is not in his way ([`carry_walker`]).
struct Apart<'a> {
    world: &'a dyn SpatialQuery,
    skip: ss2_physics::query::ColliderId,
}

impl Apart<'_> {
    fn without(&self, filter: &QueryFilter) -> QueryFilter {
        QueryFilter {
            exclude: filter.exclude.or(Some(self.skip)),
            ..*filter
        }
    }
}

impl SpatialQuery for Apart<'_> {
    fn raycast(
        &self,
        ray: &Ray,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<ss2_physics::query::Hit> {
        self.world.raycast(ray, max_distance, &self.without(filter))
    }

    fn raycast_all(
        &self,
        ray: &Ray,
        max_distance: f32,
        filter: &QueryFilter,
        out: &mut Vec<ss2_physics::query::Hit>,
    ) {
        self.world
            .raycast_all(ray, max_distance, &self.without(filter), out);
    }

    fn shapecast(
        &self,
        shape: &ss2_physics::query::Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<ss2_physics::query::Hit>, ss2_physics::query::QueryError> {
        self.world
            .shapecast(shape, from, delta, &self.without(filter))
    }

    fn overlap(
        &self,
        shape: &ss2_physics::query::Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<ss2_physics::query::Overlap>,
    ) -> Result<(), ss2_physics::query::QueryError> {
        self.world.overlap(shape, at, &self.without(filter), out)
    }
}

/// T09-915: the walker's weight on what hangs from a hinge, after his step: `stood` is whether he
/// stood before it, `fall` his vertical speed then and `gravity` the level's pull (negative) over
/// `dt`. A landing sets it swinging.
pub(crate) fn stand_on_hung(
    walker: &Walker,
    gameplay: &mut GameplayWorld,
    stood: bool,
    fall: f32,
    gravity: f32,
    dt: f32,
) {
    let landed = if !stood && walker.grounded {
        -(fall + gravity * dt)
    } else {
        0.0
    };
    gameplay.hung_stand(
        walker.grounded.then(|| walker.ground_collider()).flatten(),
        walker.position,
        crate::solid_bodies::PLAYER_MASS,
        landed.max(0.0),
    );
}

/// T07-056: the mover's part the walker stood on last tick has moved since; the walker goes with
/// it (a rise or fall at once, a sideways move as a slide that a wall stops), if it still stands
/// on that part. T07-069: the same for a door's hull it stood on. T07-100: the walker is told how
/// fast that ground goes, which it takes along when it jumps or walks off; the part it left is kept in
/// `rider` while it is in the air, and picks it up again if it rises faster than the walker.
pub(crate) fn carry_walker(
    walker: &mut Walker,
    rider: &mut Option<crate::entities::Riding>,
    door_rider: &mut Option<crate::entities::DoorRiding>,
    gameplay: &GameplayWorld,
    walk: &WalkConfig,
    world: &dyn SpatialQuery,
    dt: f32,
) {
    let mut ground = Vec3::ZERO;
    let speed = |moved: Vec3| if dt > 0.0 { moved / dt } else { Vec3::ZERO };
    if let Some(riding) = rider.take()
        && let Some((to, now)) = gameplay.carry_rider(riding, walker.position)
    {
        let moved = to - walker.position;
        let same = |c| gameplay.part_of(c) == Some(riding.part);
        if walker.grounded {
            if walker.ground_collider().is_some_and(same) {
                walker.ride(world, walk, moved);
                ground = speed(moved);
            }
        } else if walker.picked_up(world, walk, moved.y, same) {
            ground = speed(moved);
        }
        *rider = Some(now);
    }
    if let Some(riding) = door_rider.take() {
        let stands = walker.grounded
            && gameplay
                .door_rider_on(walker.ground_collider(), walker.position)
                .is_some();
        if stands && let Some((to, _)) = gameplay.carry_door_rider(riding, walker.position) {
            let moved = to - walker.position;
            match walker.ground_collider() {
                // T09-915: what he stands on has already turned under him, and a slope that has come up
                // against his feet would stop the move along it: it is left out of his way.
                Some(ground) if gameplay.is_hung(ground) => {
                    walker.ride(
                        &Apart {
                            world,
                            skip: ground,
                        },
                        walk,
                        moved,
                    );
                }
                _ => walker.ride(world, walk, moved),
            }
            ground = speed(moved);
        }
    }
    walker.set_ground_velocity(ground);
}

/// One level being played.
pub struct PlaySession {
    scene: Arc<LevelScene>,
    /// The boxes of the usable things the scene places (`None`: it does not place this one), kept because the prompt asks for
    /// them in every frame, and finding one takes a walk over every point of its model (T09-883).
    usage_boxes: RefCell<BTreeMap<ss2_sim::EntityId, Option<Aabb>>>,
    physics: QueryWorld,
    walk: WalkConfig,
    walker: Walker,
    /// The mover's part the walker stood on at the end of the last tick (T07-056): the part's
    /// motion since then carries the walker.
    rider: Option<crate::entities::Riding>,
    /// The door hull the walker stood on at the end of the last tick (T07-069).
    door_rider: Option<crate::entities::DoorRiding>,
    /// What holds the walker among the characters (module `bodies`).
    grip: crate::solid_bodies::Grip,
    camera: FreeFlyCamera,
    mode: Mode,
    floor_limit: f32,
    respawns: u32,
    /// The camera's sway/damping and the weapon's walk-bob state (T09-008), updated from the
    /// walker's own movement each tick.
    view: PlayerView,
    /// This frame's fall-damage hook result (T09-007; see [`PlaySession::last_fall_damage`]).
    last_fall_damage: Option<u32>,
    /// Every hitscan ray or projectile a weapon has fired into this level (T09-035), stepped
    /// every [`PlaySession::update`] against [`PlaySession::physics`] — there are no puppets yet,
    /// so the only things a shot can hit are the level's own walls.
    projectiles: ProjectileWorld,
    /// What the fight looks like, waiting for the presentation ([`PlaySession::take_combat_fx`]).
    fx: FxQueue,
    /// Every puppet the flamer has set on fire (T09-015, `crate::flames`).
    flames: Flames,
    /// The sniper zoom's view multiplier and bullet damage scale (T09-015,
    /// [`Self::set_sniper_zoom`]); 1 and 1 when not zoomed.
    zoom_fov_multiplier: f32,
    /// How strongly shakers move this player's view, 0 to 1 ([`Self::set_shake_strength`]).
    shake_strength: f32,
    /// The player's options "View bobbing" and "Use auto jump" ([`Self::set_view_bobbing`], [`Self::set_auto_jump`]).
    view_bobbing: bool,
    auto_jump: bool,
    /// The players of this server may vote for another level ([`Self::set_level_votes`]).
    pub(crate) level_votes: bool,
    /// Seconds the frame being drawn is past the time the game was stepped to ([`Self::set_view_ahead`]).
    view_ahead: f32,
    /// How fast the ground the walker stood on carried him in the last step, metres a second (T09-882): a co-op host
    /// draws the view on by it as well ([`Self::drawn_ahead`]). Zero when nothing carried him.
    ridden: Vec3,
    zoom_damage_scale: f32,
    /// The fire key last tick, how long a throw has been wound up, and whether the key that
    /// threw is still held (T09-158).
    fire_before: bool,
    throw_wound: Option<f32>,
    fire_taken: bool,
    /// A death or a continue whose weapons and ammunition are still to be given (T09-203).
    boot: Option<PlayerBoot>,
    /// The world as the level file made it, before its scripts booted, which a reset to a chapter
    /// boots from (T09-210); what the current chapter's start saved (T09-209, module
    /// `checkpoint`); the death or fall that goes back to it at the end of this update, and
    /// whether one did.
    level_boot: Option<Box<GameplayWorld>>,
    checkpoint: Option<checkpoint::Checkpoint>,
    return_pending: bool,
    restored: bool,
    /// How many times this host made its world again after a team wipe (T08-057); every co-op
    /// snapshot carries it.
    world_epoch: u8,
    /// The hand grenade's throw data and interval (module `grenade`).
    grenade: grenade::Throwing,
    /// The circular saw's view shake (T09-015g, `crate::circular_saw`).
    saw_shake: SawShake,
    /// What the saw's middle ray met and nobody has taken yet ([`Self::take_weapon_contacts`]).
    weapon_contacts: Vec<WeaponContact>,
    /// The animation terms of the player's own body waiting for the presentation (T09-317: the
    /// grab and throw clips), taken by [`Self::take_body_terms`].
    body_terms: Vec<&'static str>,
    /// This frame's own scatter sequence (`crate::hitscan` module docs); kept across shots so a
    /// held trigger's own pellets do not all land in the same spot.
    scatter_rng: ScatterLcg,
    /// What the shots so far read from the weapons' files.
    shot_files: weapon_fire::ShotFiles,
    /// The ride the player is driving (module `rides`) and the scatter of its bullets.
    drive: Option<rides::RideDrive>,
    ride_rng: ActionRng,
    /// The clips of the player's model, for the lengths of a seat's entering and exiting
    /// sequences (T09-169); `None` until [`PlaySession::resolve_player_cameras`] reads them
    /// (boarding and leaving are then immediate).
    rider_clips: Option<Arc<crate::model_clips::ModelClips>>,
    /// The view behind the player (T09-222, module `third_person`) and his camera parameters.
    third_person: crate::third_person::ThirdPerson,
    player_cameras: crate::third_person::PlayerCameras,
    /// What [`PlaySession::update`]'s own [`ProjectileWorld::step`] call produced this frame
    /// (empty most frames); see [`PlaySession::last_explosions`].
    last_explosions: Vec<Explosion>,
    /// Every puppet an explosion killed this frame (T09-003, for the score work and a future
    /// kill-feed HUD); see [`PlaySession::last_kills`]. Hitscan kills are reported directly
    /// through [`PlaySession::fire_weapon_shot`]'s own `FireOutcome::kills` instead, since firing
    /// is not a per-tick event.
    last_kills: Vec<KillCredit>,
    /// Debug visuals for live shots (T09-039): a fading mark per hitscan pellet
    /// [`PlaySession::fire_weapon_shot`] fires and per [`Explosion`] [`PlaySession::update`]
    /// records, aged in sim seconds, not wall time; see [`PlaySession::impact_marks`].
    impact_marks: ImpactMarks,
    /// The level's own gameplay entities (T09-001): the class registry, the spawned puppets'
    /// damage roster and their stand-in physics colliders. Empty until
    /// [`PlaySession::spawn_gameplay_entities`] is called.
    gameplay: GameplayWorld,
    /// The shared, provisional AI numbers every puppet uses (T09-041, `crate::ai` module docs).
    ai_profile: crate::ai::AiProfile,
    /// What [`SpawnedLevel::read_ahead`] read for [`Self::resolve_enemy_attacks`], until then.
    enemy_files: EnemyFiles,
    /// How frozen the player is (T09-142, `crate::hazards`).
    freezing: crate::hazards::Freezing,
    /// The player's own health and armour (T09-006, `crate::player` module docs): reset by
    /// [`PlaySession::respawn`] from the level's nearest `CChapterInfoEntity`, or the module's
    /// own defaults without one.
    vitals: PlayerVitals,
    /// The game rules / mode manager (T09-002, `crate::rules` module docs): difficulty, the
    /// single-player `sgp_*` toggles (starting with sprint) and the lives/game-over rule a fatal
    /// hit goes through. **Chosen** default of [`crate::rules::GameRules::default`] (single player,
    /// Normal) — no caller wires a campaign's own difficulty or rules into a play session yet; see
    /// [`PlaySession::set_difficulty`]/[`PlaySession::game_mode_mut`].
    game_mode: SinglePlayerCampaign,
    /// How many times the player has died and respawned (T09-006) — distinct from
    /// [`PlaySession::respawns`], which counts falling out of the level, not a kill.
    deaths: u32,
    /// Serious Bombs this player has set off (T09-326): the original counts them for an
    /// achievement, so nothing takes one back.
    serious_bombs_used: u32,
    /// Seconds left to report [`PlaySession::just_died`] (T09-006): set to
    /// [`DEATH_MESSAGE_SECONDS`] on death, counted down by [`PlaySession::update`]'s own `dt`.
    /// Cosmetic only (module docs); does not delay the respawn itself.
    death_message: f32,
    /// The way the player fell when he last died ([`crate::moving_anim::fall_direction`], T09-783).
    fell: i32,
    /// Whether a death waits for the fire key ([`Self::set_respawn_on_fire`]).
    respawn_on_fire: bool,
    /// Seconds the player has lain dead, waiting for that key (module `death`).
    dying: Option<f32>,
    /// Where the player stood when an abyss killed him: the view of that death stays there
    /// (module `death`).
    abyss_fall: Option<Vec3>,
    /// T08-061: the teammate a dead local player chose to watch, and the secondary-fire and jump
    /// keys of the last tick (the next/previous presses); not saved.
    spectate: crate::play::death::SpectateChoice,
    /// Hits the player took that no HUD has taken yet (T10-003, [`PlaySession::take_player_hits`]).
    player_hits: Vec<PlayerHit>,
    /// When the player cries out (T06-030).
    voice: crate::world_sounds::PlayerVoice,
    /// The player's dive clock (T07-018, `crate::fluids`).
    breath: crate::fluids::Breath,
    /// The player's own keys/power-ups/lives/score (T09-016, `crate::items` module docs). A death
    /// takes it back to how it was when the chapter began (module `checkpoint`).
    pickups: PlayerPickups,
    /// Puppets killed this session so far (T09-050, [`Self::stats`]): counted as each kill is
    /// credited (`Self::update`'s own explosion kills, `Self::fire_weapon_shot`'s hitscan/
    /// projectile-launch kills); a death takes it back to the chapter's start (module
    /// `checkpoint`).
    kills: u32,
    /// Sim seconds played so far (T09-050, [`Self::stats`]), summed from every
    /// [`Self::update`]'s own `dt` — not wall-clock time, so it only grows while something
    /// actually calls `update`, exactly matching the HUD's/caller's own notion of "played".
    play_time: f32,
    /// What `play_time` is rounded from, summed in `f64` (T03-108, [`Self::advance_play_clock`]).
    play_clock: f64,
    /// T10-152: the player has flown in this level (the one cheat a player can reach): no bonus and no medal at its end.
    cheated: bool,
    /// T10-134: the console's god mode and notarget (`play_cheats`). Not saved: the console says them again.
    cheat_god: bool,
    cheat_notarget: bool,
    /// The seven power-up timers (T09-049, `crate::power_ups` module docs): each pickup
    /// ([`Self::collect_pickups`]) calls [`PowerUpTimers::receive`] at [`Self::play_time`]; every
    /// effect below reads [`PowerUpTimers::is_active`] at the same clock. A death ends them all
    /// (module `checkpoint`; the original also drops them, which is not modelled: module docs of
    /// `crate::power_ups`).
    power_ups: PowerUpTimers,
    /// How many players this session's spawners scale their count for (T09-018,
    /// [`crate::difficulty::Effective::spawn_count`]); **Chosen** default `1` (single player) —
    /// no caller wires a real co-op player count into a play session yet (there is no net layer
    /// here that would supply one), same status as [`Self::set_coop_scaling`]'s own field below.
    player_count: u8,
    /// The co-op spawn-count/health scaling table (T09-018, `crate::difficulty::CoopScaling`
    /// module docs) this session's spawners and [`Self::effective_difficulty`] use. **Chosen**
    /// default [`CoopScaling::NONE`] — "what the original's data says" (module docs on
    /// `CoopScaling::NONE`), unchanged until a real co-op session supplies its own table.
    coop_scaling: CoopScaling,
    /// The difficulty table the session plays by (T09-031b): [`DifficultyTable::PC`] until
    /// [`Self::load_difficulty_table`] reads the game's own (or a mod's).
    difficulty_table: DifficultyTable,
    /// Seconds since the Use key was last pressed: the way point markers show for a while after it (T09-092).
    since_use: f32,
    /// Tourist's health recharging (T09-031b, [`crate::player::Recharge`]).
    recharge: crate::player::Recharge,
    /// Set when this session is a co-op replica (T08-036, module `coop_replication`).
    replica: Option<coop_replication::ReplicaState>,
    /// Host ticks counted by [`PlaySession::step_seats`] (T08-042, `coop_predict`).
    net_tick: u32,
    /// The target colliders of the last host ticks, for rewound shots (T08-042).
    lag_history: coop_predict::LagHistory,
    /// The targets' colliders a shot is judged against inside `with_rewound_world` (T08-042).
    rewound: Option<Vec<ss2_physics::query::DynamicCollider>>,
    /// Events for the clients, waiting for [`coop_replication::take_events`].
    coop_events: Vec<Vec<u8>>,
    /// What a co-op host watches to make its events (T08-037, module `coop_replication`).
    coop_host: coop_replication::HostEvents,
    /// What a co-op host remembers of what it sent each client, for the relevancy filter and the
    /// byte budget (T08-051); behind a lock because the snapshot is made from `&self`.
    coop_views: std::sync::Mutex<coop_replication::relevancy::CoopViews>,
    /// Seconds a player just seated takes no damage (T08-037); per player.
    spawn_protection: f32,
    /// T08-171: the camera sequence some players want to skip, and who.
    skip_votes: Option<(
        ss2_sim::EntityId,
        std::collections::BTreeSet<crate::coop::PlayerSlot>,
    )>,
    /// T08-180: the players who load or are not heard of: a vote does not wait for them.
    away: std::collections::BTreeSet<crate::coop::PlayerSlot>,
    /// The auto-aim's capture angle over the distance (T09-236, [`crate::auto_aim`]).
    auto_aim_angle: AutoAimAngle,
    /// The player's own auto-aim option (`en_bAutoAiming`).
    auto_aiming: bool,
    /// Whether the weapons in the two hands allow auto-aim ([`PlaySession::set_auto_aim_hands`]).
    auto_aim_hands: bool,
    /// The seat whose state the fields above hold right now, and the local player (module
    /// `seats`; they are the same between two public calls).
    active: crate::coop::PlayerSlot,
    /// T08-004: nobody plays on this machine ([`Self::host_only`], a dedicated server).
    host_only: bool,
    /// T08-052: whether the blasts of one player hurt the others (off by default).
    coop_friendly_fire: bool,
    /// Who each seat looks like (T09-009), by seat; no entry is Sam.
    player_looks: std::collections::BTreeMap<u8, String>,
    local: crate::coop::PlayerSlot,
    /// The other seats' states, by slot, and who sits where.
    parked: Vec<Option<Box<seats::PlayerState>>>,
    seat_info: Vec<Option<seats::SeatInfo>>,
    /// Who last sat in each seat (T09-855): the pickups hidden for it are his, and another who
    /// gets the seat finds them.
    seat_takers: [Option<String>; crate::coop::MAX_PLAYERS],
    /// Whether this call of [`Self::update_inner`] runs the world (false for the later seats
    /// of one tick).
    world_phase: bool,
    /// The slots the AI's player list of this tick stands for, by index.
    foe_slots: Vec<crate::coop::PlayerSlot>,
    /// A seat is due to come back in a team (no world reset).
    respawn_due: bool,
    /// The death of the player at play was one that does not respawn in place (T09-855).
    respawn_at_chapter: bool,
    /// What a loaded save kept of players who have not taken a seat again (T09-855).
    returning: Vec<save::SavedSeat>,
    /// What the level's killers did to the seats this tick, not yet taken by the seat.
    killer_hits: Vec<(crate::coop::PlayerSlot, f32, DamageType)>,
}

/// A level's gameplay entities and navigation mesh, made from the `.wld` bytes alone (T07-091):
/// it needs neither the scene nor a session, so a loading thread can make it while the scene is
/// still being read, for [`PlaySession::adopt_spawned_level`].
pub struct SpawnedLevel {
    gameplay: GameplayWorld,
    report: SpawnReport,
    enemies: EnemyFiles,
}

impl SpawnedLevel {
    fn new(gameplay: GameplayWorld, report: SpawnReport) -> Self {
        Self {
            gameplay,
            report,
            enemies: EnemyFiles::default(),
        }
    }

    /// Read what [`PlaySession::resolve_enemy_attacks`] will want to know from the game's files, while the level's
    /// collision is made, say (T02-048). It changes when they are read and nothing else, and does nothing when this
    /// thread's load has no helpers ([`ss2_core::crew`]).
    pub fn read_ahead(&mut self, vfs: &dyn ss2_vfs::Vfs) {
        self.enemies = self.gameplay.enemy_files(vfs);
    }

    /// Spawn the entities of the world in `wld_bytes` and read its navigation mesh. A mesh that
    /// cannot be read costs the mesh alone (logged).
    ///
    /// # Errors
    /// The bytes could not be read into records.
    pub fn from_wld_bytes(wld_bytes: &[u8]) -> Result<Self, GameplayError> {
        let mut gameplay = GameplayWorld::new();
        let report = gameplay.spawn_level(wld_bytes)?;
        read_nav_graph(&mut gameplay, wld_bytes);
        Ok(Self::new(gameplay, report))
    }

    /// [`Self::from_wld_bytes`] of a world already decoded (T02-045), without the navigation mesh: that
    /// is part of the decoded world (`ss2-format-wld`) the caller reads from the same file, for
    /// [`Self::set_nav_mesh`].
    ///
    /// # Errors
    /// The world could not be read into records.
    pub fn from_parsed(parsed: &ParsedWld<'_>) -> Result<Self, GameplayError> {
        let mut gameplay = GameplayWorld::new();
        let report = gameplay.spawn_level_in(parsed)?;
        Ok(Self::new(gameplay, report))
    }

    /// The level's navigation mesh (`World::nav_mesh`), `None` when it has none.
    pub fn set_nav_mesh(&mut self, mesh: Option<NavMesh>) {
        self.gameplay.set_nav_graph(mesh.map(NavGraph::new));
    }

    /// The navigation mesh of a game played before in the same level ([`LevelGround::nav`]).
    pub fn set_nav_graph(&mut self, nav: Option<NavGraph>) {
        self.gameplay.set_nav_graph(nav);
    }
}

/// What of a level stays the same however it is played, for the next game in it (T02-049,
/// [`PlaySession::into_ground`]).
pub struct LevelGround {
    /// The scene; nothing in play changes it.
    pub scene: Arc<LevelScene>,
    /// The static collision world, as `ss2_world::collision::build_static` made it.
    pub physics: QueryWorld,
    /// The navigation mesh; play only reads it.
    pub nav: Option<NavGraph>,
}

fn read_nav_graph(gameplay: &mut GameplayWorld, wld_bytes: &[u8]) {
    match ss2_world::nav::NavGraph::from_wld_bytes(wld_bytes) {
        Ok(nav) => gameplay.set_nav_graph(nav),
        Err(e) => tracing::warn!(
            error = %e,
            "T07-051: the level's navigation mesh could not be read; AI falls back to the straight line"
        ),
    }
}

impl PlaySession {
    /// Start `scene` walking at its start point; `physics` is its collision world
    /// (`ss2_world::collision::build_static`).
    pub fn new(scene: Arc<LevelScene>, physics: QueryWorld) -> Self {
        let walk = WalkConfig::PROVISIONAL;
        let floor_limit = scene.bounds().map_or(-FALL_LIMIT, |b| b.min.y - FALL_LIMIT);
        let start = scene.start().position;
        let mut session = Self {
            scene,
            usage_boxes: RefCell::default(),
            physics,
            walk,
            walker: Walker::new(start),
            rider: None,
            door_rider: None,
            grip: crate::solid_bodies::Grip::default(),
            camera: FreeFlyCamera::new(start, FreeFlyConfig::default()),
            mode: Mode::Walk,
            floor_limit,
            respawns: 0,
            view: PlayerView::new(),
            last_fall_damage: None,
            projectiles: ProjectileWorld::new(),
            fx: FxQueue::default(),
            flames: Flames::new(),
            saw_shake: SawShake::default(),
            weapon_contacts: Vec::new(),
            body_terms: Vec::new(),
            zoom_fov_multiplier: 1.0,
            shake_strength: 1.0,
            view_bobbing: true,
            auto_jump: true,
            level_votes: false,
            view_ahead: 0.0,
            ridden: Vec3::ZERO,
            zoom_damage_scale: 1.0,
            fire_before: false,
            throw_wound: None,
            fire_taken: false,
            boot: None,
            level_boot: None,
            checkpoint: None,
            return_pending: false,
            restored: false,
            world_epoch: 0,
            grenade: grenade::Throwing::default(),
            scatter_rng: ScatterLcg::new(SCATTER_SEED),
            shot_files: Default::default(),
            drive: None,
            ride_rng: ActionRng::for_key(SCATTER_SEED),
            rider_clips: None,
            third_person: crate::third_person::ThirdPerson::default(),
            player_cameras: crate::third_person::PlayerCameras::default(),
            last_explosions: Vec::new(),
            last_kills: Vec::new(),
            impact_marks: ImpactMarks::new(),
            gameplay: GameplayWorld::new(),
            ai_profile: crate::ai::AiProfile::default(),
            enemy_files: EnemyFiles::default(),
            freezing: crate::hazards::Freezing::default(),
            vitals: PlayerVitals::spawn(player::NOMINAL_HEALTH, player::DEFAULT_START_ARMOR),
            game_mode: SinglePlayerCampaign::default(),
            deaths: 0,
            serious_bombs_used: 0,
            death_message: 0.0,
            fell: 0,
            respawn_on_fire: false,
            dying: None,
            abyss_fall: None,
            spectate: Default::default(),
            player_hits: Vec::new(),
            voice: Default::default(),
            breath: crate::fluids::Breath::default(),
            pickups: PlayerPickups::new(),
            kills: 0,
            play_time: 0.0,
            play_clock: 0.0,
            cheated: false,
            cheat_god: false,
            cheat_notarget: false,
            power_ups: PowerUpTimers::new(),
            player_count: 1,
            coop_scaling: CoopScaling::NONE,
            difficulty_table: DifficultyTable::PC,
            // As at a level's boot in the original: no press yet.
            since_use: f32::INFINITY,
            recharge: crate::player::Recharge::default(),
            replica: None,
            net_tick: 0,
            lag_history: coop_predict::LagHistory::default(),
            rewound: None,
            coop_events: Vec::new(),
            coop_host: Default::default(),
            coop_views: Default::default(),
            spawn_protection: 0.0,
            skip_votes: None,
            away: std::collections::BTreeSet::new(),
            auto_aim_angle: AutoAimAngle::retail(),
            auto_aiming: true,
            auto_aim_hands: false,
            active: crate::coop::PlayerSlot::HOST,
            host_only: false,
            coop_friendly_fire: false,
            player_looks: Default::default(),
            local: crate::coop::PlayerSlot::HOST,
            parked: (0..crate::coop::MAX_PLAYERS).map(|_| None).collect(),
            seat_info: (0..crate::coop::MAX_PLAYERS)
                .map(|i| (i == 0).then(|| seats::SeatInfo::new("Player")))
                .collect(),
            seat_takers: Default::default(),
            world_phase: true,
            foe_slots: Vec::new(),
            respawn_due: false,
            respawn_at_chapter: false,
            returning: Vec::new(),
            killer_hits: Vec::new(),
        };
        // T09-125: a puppet without a floor falls by the level's own gravity.
        session.gameplay.set_gravity(session.scene.gravity);
        session.respawn();
        session
    }

    /// The game is over and another one begins in the same level (T02-049): what is left of this one is the level's own,
    /// as it was before anybody played in it. Everything else goes.
    ///
    /// # Errors
    /// The scene's collision data is broken (it was not when the world was built from it).
    pub fn into_ground(mut self) -> ss2_core::Result<LevelGround> {
        ss2_world::collision::as_built(&self.scene, &mut self.physics)?;
        // A saved game brings the mesh of the build that wrote it: the level's own is in the copy taken before.
        let nav = match &mut self.level_boot {
            Some(level) => level.take_nav_graph(),
            None => self.gameplay.take_nav_graph(),
        };
        Ok(LevelGround {
            nav,
            scene: self.scene,
            physics: self.physics,
        })
    }

    /// Spawn the level's own gameplay entities (T09-001: player start markers, static models,
    /// the world info entity, puppets/enemies as health-and-team bodies, item pickups) from the
    /// level's raw `.wld` bytes, and register the spawned puppets' colliders with this session's
    /// own [`PlaySession::fire_weapon_shot`]/[`PlaySession::update`] physics world so a hitscan
    /// ray or an explosion can actually touch them. Call once, right after [`PlaySession::new`],
    /// before the first [`PlaySession::update`]; calling it again adds a second roster on top of
    /// the first (reload with a fresh [`PlaySession`] instead).
    ///
    /// Also loads the level's own authored navigation mesh (T07-051,
    /// `ss2_world::nav::NavGraph::from_wld_bytes`), if it has one, so `think_ai` can route a
    /// puppet around an obstacle instead of walking straight into it; a `.wld` that does not
    /// parse as a full world (never happens for a real level — the leaner
    /// `ss2_sim::wld_records` reader above already accepted it) only costs the mesh, logged, not
    /// the whole spawn.
    ///
    /// # Errors
    /// The bytes could not be read into records ([`crate::entities::GameplayError`]).
    pub fn spawn_gameplay_entities(
        &mut self,
        wld_bytes: &[u8],
    ) -> Result<SpawnReport, GameplayError> {
        let report = self.gameplay.spawn_level(wld_bytes)?;
        read_nav_graph(&mut self.gameplay, wld_bytes);
        self.finish_spawn();
        Ok(report)
    }

    /// The rest of [`Self::spawn_gameplay_entities`] for entities already spawned (T07-091): they
    /// become this session's own, with its gravity, its difficulty and its collision.
    pub fn adopt_spawned_level(&mut self, spawned: SpawnedLevel) -> SpawnReport {
        let SpawnedLevel {
            gameplay,
            report,
            enemies,
        } = spawned;
        self.gameplay = gameplay;
        self.usage_boxes.get_mut().clear();
        self.enemy_files = enemies;
        self.gameplay.set_gravity(self.scene.gravity);
        // The birth `Self::new` told the empty world it replaces.
        self.gameplay.player_born();
        self.finish_spawn();
        report
    }

    /// What the spawned entities need from the session they are in.
    fn finish_spawn(&mut self) {
        // T07-059: the placements the scene detached for the movers carry their own collision, at their
        // live placement, as moving colliders from here on (instead of the static world).
        self.gameplay.register_mover_parts(&self.scene);
        self.gameplay.place_colliders(&mut self.physics);
        // T09-072: every recognised spawner is idle until a level script's own `SpawnSimple`/
        // `SpawnGroup`/`SpawnMaintainGroup`/`RespawnByGroup`/`SpawnOne` names it
        // (`docs/re/spawner-state-machine.md` section 4, routed by `crate::entities::macro_glue`'s
        // own `WorldHost`) — the scaling those calls use has to be set before the chapter boot
        // runs them, on the first `Self::update` (`GameplayWorld::boot_macros`), so this is set
        // here too (`Self::update` keeps it fresh after). Nothing else starts a spawner: the old
        // "trigger every spawner" stopgap and its fallback for unreferenced ones are gone (they
        // made enemies appear at load that the original never creates), and a placed puppet or
        // item a spawner owns stays a dormant template (`GameplayWorld::dormant_puppet_templates`).
        self.push_session_rules();
    }

    /// Seconds since the Use key was last pressed (infinite before the first press): how strong and how pulsed the
    /// way point markers are ([`crate::way_markers`]).
    #[must_use]
    pub const fn since_use(&self) -> f32 {
        self.since_use
    }

    /// Hand the spawners and every puppet what the session's rules say now (T09-053, T09-055):
    /// the scaling of [`Self::effective_difficulty`], the enemy multiplier and the co-op enemy
    /// strength, all from the seats seated right now. Called wherever those can change, so a
    /// player who joins or leaves is reflected at once.
    pub(crate) fn push_session_rules(&mut self) {
        let players = self.player_count.max(1);
        let rules = self.game_mode.rules();
        let multiplier = rules.enemy_multiplier(players);
        let strength = rules.coop_enemy_strength(players);
        self.gameplay
            .set_spawn_effective(self.effective_difficulty());
        self.gameplay.set_enemy_multiplier(multiplier);
        self.gameplay
            .set_enemy_max_multiplier(rules.toggles().enemy_max_multiplier);
        self.gameplay.set_coop_strength(strength);
        self.gameplay.set_single_player(!self.is_coop());
    }

    /// This session's own [`Effective`] (difficulty modifiers, the co-op scaling table
    /// [`Self::set_coop_scaling`] replaces and [`Self::player_count`] combined, T09-018): what
    /// [`crate::entities::GameplayWorld`]'s
    /// spawners scale their counts by. Built fresh each call so a later
    /// [`Self::set_difficulty`]/[`Self::set_player_count`]/[`Self::set_coop_scaling`] is always
    /// reflected, not cached from whenever the session started.
    #[must_use]
    pub fn effective_difficulty(&self) -> Effective {
        Effective::new(
            self.game_mode.rules().modifiers(),
            &self.coop_scaling,
            self.player_count,
        )
        .unwrap_or_else(|_| {
            // `player_count` is only ever set through `Self::set_player_count`, which refuses an
            // out-of-range count (module docs there) — this branch is unreachable in practice;
            // falling back to a single player keeps this method infallible rather than panicking
            // on a value that could, in principle, still reach here from a future caller.
            Effective::new(self.game_mode.rules().modifiers(), &self.coop_scaling, 1)
                .expect("1 player is always valid")
        })
    }

    /// How many players this session's spawners scale their count for (T09-018, module docs on
    /// [`Self::player_count`]).
    #[must_use]
    pub const fn player_count(&self) -> u8 {
        self.player_count
    }

    /// Set how many players this session's spawners scale their count for. `count` of `0` or
    /// above [`crate::campaign::MAX_PLAYERS`] is ignored (module docs: never produced by
    /// anything in this crate yet, so refusing it keeps [`Self::effective_difficulty`] always
    /// valid rather than silently clamping a caller's mistake).
    pub fn set_player_count(&mut self, count: u8) {
        if (1..=crate::campaign::MAX_PLAYERS).contains(&count) {
            self.player_count = count;
        }
    }

    /// Replace this session's own co-op scaling table (T09-018, `crate::difficulty::CoopScaling`
    /// module docs, [`Self::effective_difficulty`]).
    pub fn set_coop_scaling(&mut self, coop: CoopScaling) {
        self.coop_scaling = coop;
    }

    /// The level's own gameplay entities (T09-001): puppet roster, counts, colliders.
    pub fn gameplay(&self) -> &GameplayWorld {
        &self.gameplay
    }

    /// [`Self::gameplay`], mutably (T07-055): the one hook `ss2-app`'s own door-rendering step
    /// needs to feed a resolved model's real animation length, collider bounds and "has a drawn
    /// model" flag back into the gameplay world (`GameplayWorld::set_door_anim_len`/
    /// `set_door_collider_half_extents`/`set_door_model_resolved`/`set_door_collision`) — every
    /// other caller still goes through [`Self::gameplay`] or this struct's own methods.
    pub fn gameplay_mut(&mut self) -> &mut GameplayWorld {
        &mut self.gameplay
    }

    /// The shared AI numbers every puppet uses (T09-041). Replace it (e.g. in a test, for a
    /// faster attack cadence) with [`PlaySession::set_ai_profile`].
    pub fn ai_profile(&self) -> &crate::ai::AiProfile {
        &self.ai_profile
    }

    /// Replace the shared AI profile (T09-041, `crate::ai` module docs).
    pub fn set_ai_profile(&mut self, profile: crate::ai::AiProfile) {
        self.ai_profile = profile;
    }

    /// Give every spawned puppet its own attacks from its `.ep` file (T09-048,
    /// [`crate::entities::GameplayWorld::resolve_enemy_attacks`]), falling back to the shared
    /// [`ai_profile`](Self::ai_profile) for one whose records do not resolve. Call once after
    /// [`spawn_gameplay_entities`](Self::spawn_gameplay_entities).
    pub fn resolve_enemy_attacks(
        &mut self,
        vfs: &dyn ss2_vfs::Vfs,
    ) -> crate::enemy_attacks::EnemyAttackCounts {
        // T09-143: what the level's triangles are made of, for the friction and bounce of the
        // free bodies (items, thrown props and puppets).
        self.gameplay
            .set_surfaces(vfs, &ss2_world::collision::physical_materials(&self.scene));
        let read = std::mem::take(&mut self.enemy_files);
        self.gameplay
            .resolve_enemies_with(vfs, &self.ai_profile, read)
    }

    /// Give every spawned puppet its own kill score from its `.ep` file (T09-050,
    /// [`crate::entities::GameplayWorld::resolve_kill_scores`], `crate::kill_score` module
    /// docs) — a puppet never resolved this way is credited `0` on a kill, not a guessed number.
    /// Call once after [`spawn_gameplay_entities`](Self::spawn_gameplay_entities), same as
    /// [`Self::resolve_enemy_attacks`].
    pub fn resolve_kill_scores(&mut self, vfs: &dyn ss2_vfs::Vfs) -> usize {
        self.gameplay.resolve_kill_scores(vfs)
    }

    /// Give the level's spawners the tweaks of the game's `spawnertweaks.rsc` (T09-345,
    /// [`crate::spawner_tweaks`]); `level` is the level's id (its world name, the case does not matter). Call
    /// once after [`Self::spawn_gameplay_entities`]. A file that is missing or does not read leaves the
    /// spawners as the level stores them, with a warning. Returns how many spawners a condition matched.
    pub fn load_spawner_tweaks(&mut self, vfs: &dyn Vfs, level: &str) -> usize {
        // T09-560: the three arenas are hard-coded to "no multiplier", whatever the table says.
        self.gameplay
            .set_arena_level(crate::entities::is_arena_level(level));
        // T09-782: how an enemy multiplier paces the spawners.
        match crate::spawner_multiplier::SpawnCurves::read(vfs) {
            Ok(curves) => self.gameplay.set_spawn_curves(curves),
            Err(e) => tracing::warn!("spawning params: {e}; the retail curves are used"),
        }
        // The game's tables call a level by its world, which is not always the id (T09-788).
        let world = crate::chapter_maxes::world_name(vfs, level);
        match crate::chapter_maxes::ChapterMaxes::read(vfs) {
            Ok(maxes) => {
                let (low, high) = maxes
                    .as_ref()
                    .map_or((None, None), |m| m.enemy_heights(&world));
                self.gameplay.set_enemy_heights(low, high);
                let first = self.gameplay.first_chapter_name();
                let limit = maxes.and_then(|m| m.level_limit(&world, first));
                self.gameplay.set_level_spawn_limit(limit);
            }
            Err(e) => tracing::warn!("chapter maxima: {e}; the chapters' own limits are used"),
        }
        match crate::spawner_tweaks::SpawnerTweakTable::read(vfs) {
            Ok(table) => self.gameplay.apply_spawner_tweaks(&table.for_level(&world)),
            Err(e) => {
                tracing::warn!("spawner tweaks: {e}; the spawners keep the level's values");
                0
            }
        }
    }

    /// Load the external `.mac` programs the level's macro entities run (T09-070,
    /// [`crate::entities::GameplayWorld::resolve_macro_files`]); the embedded ones were already
    /// read by [`Self::spawn_gameplay_entities`]. Call once after it, before the first
    /// [`Self::update`] (the scripts' chapter boot); returns what was loaded.
    pub fn resolve_macro_files(
        &mut self,
        vfs: &dyn ss2_vfs::Vfs,
    ) -> crate::macros::MacroLoadReport {
        self.gameplay.resolve_macro_files(vfs);
        self.resolve_static_destruction(vfs);
        self.gameplay.macro_load_report().clone()
    }

    /// Advance by `dt` seconds.
    pub fn update(&mut self, input: &PlayInput, dt: f32) {
        self.world_phase = true;
        self.update_inner(input, dt);
    }

    /// One tick of the active seat; the world too unless a later seat of the same tick
    /// ([`Self::world_phase`]).
    fn update_inner(&mut self, input: &PlayInput, dt: f32) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        // T08-198: whose turn it is outlives a session: after a game joined as the second player it was still
        // that one's in a game played alone, and nobody there was to blame for a hit.
        self.gameplay.set_acting_slot(u32::from(self.active.0));
        // T08-036: a co-op replica never runs the world's part; the host owns it.
        let host = self.replica.is_none();
        let world = self.world_phase && host;
        // T10-096: the original multiplies the turn of the view by the field-of-view multiplier, so the mouse slows down by the zoom factor in the sniper
        // scope (a quarter at the 4x zoom).
        let zoomed_look = PlayInput {
            look: input.look * self.zoom_fov_multiplier,
            ..*input
        };
        let input = &zoomed_look;
        // T09-210: the copy a reset to a chapter boots from, before the first update boots the
        // scripts.
        if world {
            self.keep_level_boot();
            // T09-050: sim seconds played so far (`Self::stats`) — not wall-clock time.
            self.advance_play_clock(dt);
        }
        self.voice.tick(dt);
        self.spawn_protection = (self.spawn_protection - dt).max(0.0);
        self.saw_shake.advance(dt);
        self.grenade.step(dt);
        // T09-072: keep the level's own spawn-count scaling fresh for whatever a script's
        // `SpawnSimple`/`SpawnGroup`/`SpawnMaintainGroup`/`RespawnByGroup` triggers this call
        // (`Self::effective_difficulty`'s own doc: a later difficulty/player-count/co-op change
        // must not be missed) — set before `think_triggers` below, which is what actually runs
        // the scripts (and, on the very first call, the chapter boot).
        if world {
            self.push_session_rules();
        }
        // T09-031b: Tourist's health recharging.
        let recharging = self.game_mode.rules().modifiers().health_recharging();
        if host {
            self.recharge.step(recharging, &mut self.vitals, dt);
        }
        // T09-071: keep the player's own script-visible record (position, alive, health) fresh
        // every tick (`GameplayWorld::sync_player` module docs), before `think_triggers` below —
        // the macro queries a script runs this same tick (`GetClosestPlayer`,
        // `GetAllPlayersInRange`, `GetCharacters`, `IsInside`) must see this frame's position, not
        // last frame's.
        self.sync_player_record();
        // T08-061: a dead player of a team picks whom to watch.
        self.step_spectate(input);
        // T10-020b: a dead player keeps nothing of the input but the key that respawns him.
        let input = &if host {
            self.step_death(input, dt)
        } else if self.vitals.is_alive() {
            *input
        } else {
            // T08-071: the replica's predicted step of a player the host says is dead: the host
            // takes no walking from him (the real run's rewind after rewind of a dead client).
            PlayInput {
                fire: input.fire,
                ..PlayInput::default()
            }
        };
        // T09-158: the fire key winds up and lets go a carried prop.
        if host {
            self.throw_carried(input.fire, dt);
        }
        self.since_use += dt;
        // T09-027b: the use key, before the scripts run so they see `Used` this tick.
        if host && input.use_object && self.vitals.is_alive() {
            self.since_use = 0.0;
            self.use_object();
        }
        // T09-006: count down the cosmetic "you died" state.
        self.death_message = (self.death_message - dt).max(0.0);
        if world {
            // T09-021: the level's own trigger areas and delayed event sends (`crate::triggers`
            // module docs) — the player's feet are the only activator this engine can offer them
            // today, same as the level-exit check just above. T09-070: this also boots (first call)
            // and ticks the level's macro scripts (`crate::macros` module docs).
            self.gameplay.think_triggers(dt, self.feet());
            // T09-195: a script moved the player (applied before the areas are tested again).
            // T08-055: only the seat the script named is moved.
            for (slot, feet, forward) in self.gameplay.take_script_teleports() {
                self.as_player(crate::coop::PlayerSlot(slot as u8), |s| {
                    s.teleport(feet);
                    s.look_at(s.camera.position() + forward);
                });
            }
            // T09-534: `TeleportPlayersToCurentChapter` puts the player where the chapter starts him.
            if self.gameplay.take_chapter_teleport() {
                // The chapter's marker may ride a mover (the cable car of `2_4`) that the same script
                // has just sent to its place: the placement is where the mover is now, not where it
                // stood before this tick's mechanisms (T09-623).
                self.gameplay.place_movers();
                // T09-855: each at his own offset, as the original places them.
                self.for_each_player(|s| s.teleport_to_chapter_place(s.active));
            }
            // T08-084: a team's players step into the co-op portals.
            self.step_portals(dt);
            // T06-005: the world's music follows the fights (after the scripts, which may force a track).
            self.gameplay.step_music(dt);
            // T07-012: advance every door's and animated mover's own state machine
            // (`crate::mechanisms` module docs) — before the collider rebuild just below, so a door
            // that just finished opening this frame already shows as non-blocking to this frame's own
            // walker move and hitscan/explosion sweep.
            // T09-915: in a team's session the swing hangs still.
            let team = self.is_coop();
            self.gameplay.set_hung_still(team);
            self.gameplay.think_mechanisms(dt);
            // T09-018/T07-012: advance every running spawner's Simple procedure and register any new
            // puppet's collider at once — otherwise a spawnee made mid-tick would miss this frame's
            // own hitscan/explosion sweep (`Self::fire_weapon_shot`/the explosion step just below
            // both read `self.physics`'s dynamic colliders, rebuilt from the whole roster here).
            // Always rebuilt now (not only on a new spawn): a door's own box collider
            // (`GameplayWorld::colliders`) moves between blocking and clear every tick it is active.
            // T09-311: a spawner's carrying projectile (capsule, comet, sphere) flies in the world; the
            // spawnee appears where it ends (below, after every way a projectile can end).
            self.gameplay.set_carriers_flown(true);
            let _ = self.gameplay.think_spawners(dt);
            for launch in self.gameplay.take_carrier_launches() {
                let id = self.projectiles.spawn(ProjectileSpawn {
                    class: launch.class,
                    position: projectile::clear_of_floor(
                        &self.physics,
                        launch.position,
                        launch.rise,
                    ),
                    direction: launch.direction,
                    launch_velocity: Some(launch.speed),
                    shooter_velocity: Vec3::ZERO,
                    fire_power: 1.0,
                    owner: TargetId(launch.owner.to_u64() + 1),
                    damage_multiplier: 1.0,
                    homing_target: None,
                    max_bounces: ENEMY_SHOT_MAX_BOUNCES,
                });
                self.projectiles
                    .set_life_after_touch(id, launch.life_after_touch);
                self.projectiles.set_ball(id, launch.ball);
                self.projectiles.set_delivery(id, launch.token);
            }
            // T09-163: what has broken leaves the static world, and its next phase comes.
            self.settle_scenery();
            self.gameplay.place_colliders(&mut self.physics);
            // T09-115: the items fall to the floor and a spawner's throw carries them.
            self.gameplay.step_items(&self.physics, dt);
            // T09-158: and so do the props that have been put down or thrown.
            // T07-064: and those that go into water throw up a splash.
            for splash in self.gameplay.step_props(&self.physics, dt) {
                self.fx.push(CombatFx::PropSplash {
                    point: splash.point,
                    stretch: splash.stretch,
                });
            }
            for landing in self.gameplay.take_prop_landings() {
                self.fx.push(CombatFx::PropLand(landing));
            }
            self.hold_carried(dt);
            // T09-039: age last frame's marks by this frame's own sim `dt` *before* this frame's own
            // explosions (below) add fresh ones at age 0 — otherwise a mark recorded this frame would
            // immediately lose part of its own first second.
            self.impact_marks.advance(dt);
            // T09-004: age every corpse's own cleanup budget every frame, unconditionally (module
            // docs on `GameplayWorld::tick_corpses`: not gated on `puppet_count() > 0` the way
            // `think_ai` below is, so the very last corpse still gets cleaned up).
            // T09-585: the bodies that have not come to rest fall and slide.
            self.gameplay.step_corpses(&self.physics, dt);
            self.gameplay.tick_corpses(dt);
            // T09-035/T09-001: every live projectile flies regardless of walk/fly mode, reading the
            // level's own puppets (if any have been spawned, `spawn_gameplay_entities`) for homing
            // and the owner's own collider; the explosions it returns are then applied to those same
            // puppets (`projectile::apply_explosion`) once the read-only borrow above has ended.
            self.last_explosions = if dt > 0.0 {
                // T09-395: a force field in the level pushes the grenades in the air.
                self.gameplay.push_projectiles(&mut self.projectiles, dt);
                // T07-067: the water lifts and slows those that fall.
                self.gameplay
                    .soak_projectiles(&mut self.projectiles, self.scene.gravity, dt);
                // T08-041: the other living players of a team, each with an id of its own.
                if self.is_coop() {
                    let me = self.active;
                    let mut others = Vec::new();
                    for slot in self.seated().into_iter().filter(|s| *s != me) {
                        let seen = self.as_player(slot, |s| {
                            s.vitals.is_alive().then(|| projectile::SeekPoint {
                                id: TargetId(u64::MAX - u64::from(slot.0)),
                                position: s.shoot_target(),
                                velocity: s.hunted_velocity(),
                            })
                        });
                        others.extend(seen.flatten());
                    }
                    self.projectiles.set_other_players(others);
                } else {
                    self.projectiles.set_other_players(Vec::new());
                }
                // T09-855: who a shot can meet on its way through this step.
                let mut bodies = Vec::new();
                let friends_too = self.friendly_fire_on();
                for slot in self.seated() {
                    let body = self.as_player(slot, |s| {
                        s.vitals.is_alive().then(|| projectile::ShotBody {
                            slot: slot.0,
                            hull: s.hit_hull(),
                            friends_too,
                        })
                    });
                    bodies.extend(body.flatten());
                }
                self.projectiles.set_player_bodies(bodies);
                // Everything that can be hurt, which is asked for only where something flies (T09-935).
                let targets = if self.projectiles.is_empty() {
                    Vec::new()
                } else {
                    self.gameplay.damage_target_refs()
                };
                // T09-015: a homing projectile of a puppet finds the player, one of the player's does not.
                self.projectiles.set_player(Some(projectile::SeekPoint {
                    id: PLAYER_TARGET,
                    position: self.shoot_target(),
                    velocity: self.hunted_velocity(),
                }));
                self.projectiles.set_player_alive(self.vitals.is_alive());
                // The level's materials, for the bounces (read with the level's items).
                if self.projectiles.surface_count() != self.gameplay.surfaces().len() {
                    self.projectiles
                        .set_surfaces(self.gameplay.surfaces().clone());
                }
                // T08-066: the missiles of a remote seat meet the targets where that seat saw them. This is the step of the
                // tick after the last one that was counted (T08-195).
                let (history, now) = (&self.lag_history, self.net_tick.wrapping_add(1));
                let (world, physics) = (&self.gameplay, &self.physics);
                let exploded = self.projectiles.step_lagged(
                    dt,
                    &self.physics,
                    self.scene.gravity,
                    &targets,
                    &|ids| world.world_without(ids, physics),
                    &|lag| {
                        let past = history.at(now, now.saturating_sub(u32::from(lag)))?;
                        Some(past.seen(world))
                    },
                );
                // T07-065: the flamer's flame goes out on touching water, without a burst or damage
                // (only the flamer's file deals `DMT_HEAT`, as below).
                let water = &self.gameplay;
                self.projectiles.remove_where(|class, at| {
                    class.damage_type == projectile::DamageType::Heat
                        && water.fluid_at(at, 0.0).is_some()
                });
                exploded
            } else {
                Vec::new()
            };
            for explosion in &self.last_explosions {
                self.impact_marks.record(explosion.position);
            }
            self.last_kills.clear();
            // T09-328: a flame that flew on through puppets deals its direct damage and sets them on
            // fire like a burst would, but leaves no mark and no burst.
            let touches = self.projectiles.take_touches();
            let applied: Vec<projectile::Explosion> = touches
                .iter()
                .chain(self.last_explosions.iter())
                .copied()
                .collect();
            if !applied.is_empty() {
                let mut targets = self.gameplay.damage_targets_mut();
                let mut shooters: Vec<u8> = Vec::new();
                for explosion in &applied {
                    let before = self.last_kills.len();
                    self.last_kills.extend(apply_seat_explosion(
                        explosion,
                        &self.physics,
                        &mut targets,
                    ));
                    shooters.extend(std::iter::repeat_n(
                        explosion.shooter,
                        self.last_kills.len() - before,
                    ));
                }
                drop(targets);
                // T09-785: a blast of the player's side wears down the projectiles around it.
                let mut missiles = self.projectiles.shootable(PLAYER_TARGET);
                if !missiles.is_empty() {
                    let mut near: Vec<&mut dyn DamageTarget> = missiles
                        .iter_mut()
                        .map(|m| m as &mut dyn DamageTarget)
                        .collect();
                    for blast in applied.iter().filter(|e| e.owner == PLAYER_TARGET) {
                        projectile::apply_explosion(blast, &self.physics, &mut near);
                    }
                    drop(near);
                    self.projectiles.wound(&missiles);
                }
                // T09-050: credit each kill's own `GetKillScore` (`crate::kill_score` module docs)
                // *before* `sync_deaths` destroys the puppet below — `kill_score_of` needs it still
                // here to look up. T09-049: `Self::scored` applies "serious score" on top.
                for (kill, &shooter) in self.last_kills.clone().iter().zip(&shooters) {
                    // T09-868: an enemy blown up by its own or another enemy's shot earns nobody a score.
                    if kill.dealer != Dealer::Puppet(PLAYER_TARGET) {
                        continue;
                    }
                    let score = self.scored_by(shooter, self.gameplay.kill_score_of(kill.victim));
                    self.game_mode.add_score(score);
                    self.credit_seat(shooter, score);
                }
                if self.settle_deaths() > 0 {
                    self.gameplay.place_colliders(&mut self.physics);
                }
                self.for_each_player(Self::hurt_player_with_explosions);
                // T09-015: a flamer projectile that touched a puppet leaves it burning (only the
                // flamer's file deals `DMT_HEAT`, `docs/re/weapon-runtime-behaviour.md` section 3).
                for explosion in &applied {
                    if explosion.damage_type == projectile::DamageType::Heat
                        && let Some(hit) = explosion.direct_hit
                    {
                        // T09-328: what is not a puppet shows the flame of a model at the touch.
                        if self.gameplay.puppet_of_target(hit.target).is_none() {
                            self.fx.push(CombatFx::ModelFlame {
                                point: explosion.position,
                            });
                            continue;
                        }
                        // T09-015l: only a puppet that takes damage from the shooter burns.
                        let Some((feet, burns)) =
                            self.gameplay.burn_facts(hit.target, PLAYER_TARGET)
                        else {
                            continue;
                        };
                        if !burns {
                            continue;
                        }
                        let before = GameplayWorld::blame_seat(u32::from(explosion.shooter));
                        self.flames.ignite(hit.target, explosion.position - feet);
                        GameplayWorld::blame_seat(before);
                        if let Some(entity) = self.gameplay.puppet_of_target(hit.target) {
                            let point = explosion.position;
                            self.fx.push(CombatFx::Ignite { entity, point });
                        }
                    }
                }
            }
            if !self.flames.is_empty() && dt > 0.0 {
                // T09-015l: a puppet in water (above 30 per cent under) puts its fire out.
                let wet: std::collections::BTreeMap<TargetId, f32> = self
                    .flames
                    .burning()
                    .map(|(id, _)| (id, self.gameplay.target_wading(id)))
                    .collect();
                // Read before the step: who lit a fire that kills earns the score.
                let lit: std::collections::BTreeMap<TargetId, u32> = self
                    .flames
                    .burning()
                    .filter_map(|(id, _)| Some((id, self.flames.lit_by(id)?)))
                    .collect();
                let bodies = self.gameplay.body_targets();
                let mut targets = self.gameplay.damage_targets_mut();
                let burned = self.flames.step(
                    dt,
                    PLAYER_TARGET,
                    &mut targets,
                    &|id| wet.get(&id).copied().unwrap_or(0.0),
                    &|id| bodies.contains(&id),
                );
                drop(targets);
                for victim in &burned {
                    let seat = lit.get(victim).map_or(self.active.0, |&s| s as u8);
                    // T09-855: his own Serious Score, as for a shot.
                    let score = self.scored_by(seat, self.gameplay.kill_score_of(*victim));
                    self.game_mode.add_score(score);
                    self.credit_seat(seat, score);
                }
                if self.settle_deaths() > 0 {
                    self.gameplay.place_colliders(&mut self.physics);
                }
            }
            // T09-048: a puppet-owned projectile (an AI's own ranged shot, spawned into
            // `self.projectiles` below on some earlier tick) that has now arrived at the player.
            // `ProjectileWorld::step` above already swept it against every `DamageTarget` it knows
            // (every puppet) — but the player is not one (`PlaySession::fire_weapon_shot`'s own
            // docs: "the player is not a `DynamicCollider` of this session's own collision world"),
            // so arrival here is a proximity check instead (`ProjectileWorld::detonate_on`'s own
            // module docs), not a second physics sweep.
            self.for_each_player(Self::catch_enemy_shots);
            self.for_each_player(Self::catch_friendly_shots);
            // T09-311: the spawnees that carrying projectiles brought appear where those ended.
            let mut delivered = false;
            for (token, at) in self.projectiles.take_deliveries() {
                let Some(id) = self.gameplay.deliver_carried(token, at) else {
                    continue;
                };
                delivered = true;
                // T09-624: a carrier that ended against a ceiling brings its spawnee with its head in
                // the slab, which the floor probe would stand on the roof.
                let ducked = self
                    .gameplay
                    .puppet(id)
                    .filter(|p| p.walks_on_ground())
                    .map(|p| {
                        (
                            p.position,
                            crate::hull::duck_under_ceiling(&self.physics, p.position, p.hull.top),
                        )
                    });
                if let Some((from, to)) = ducked
                    && to != from
                    && let Some(puppet) = self.gameplay.puppet_mut(id)
                {
                    puppet.position = to;
                }
            }
            if delivered {
                self.gameplay.place_colliders(&mut self.physics);
            }
            // T09-041/T09-048: a minimal AI tick — perceive the player, chase, and attack at range
            // (T09-041), each puppet's own melee/shoot record (T09-048, `crate::enemy_attacks`
            // module docs). Runs before this tick's own camera/walker update below, so a puppet
            // reacts to where the player was at the *start* of the tick (`brain-movement.md`'s own
            // "foe's last seen position" model, not a same-tick lookahead). The player's own
            // position is the point they look at to see him (T09-885), not the walker's feet.
            if self.gameplay.puppet_count() > 0 {
                // T09-049: "invisibility" (`crate::power_ups` module docs' own "inferred mechanism" —
                // `foe-manager-numbers.md`'s cheat of the same name refuses the player as a target
                // entirely) — no position at all is handed to `think_ai`, so no puppet can ever
                // choose the player this tick, not even one already in `AiPhase::Chase`/`Attack`
                // from an earlier tick (its own target position is simply not refreshed).
                let hunted = self.huntable_players();
                let new_slots: Vec<crate::coop::PlayerSlot> =
                    hunted.iter().map(|(slot, _)| *slot).collect();
                if new_slots != self.foe_slots && !self.foe_slots.is_empty() {
                    // T08-052: the list shrank or grew; foes stay with their player.
                    let old = std::mem::take(&mut self.foe_slots);
                    self.gameplay.remap_foe_players(|i| {
                        let slot = old.get(i)?;
                        new_slots.iter().position(|s| s == slot)
                    });
                } else if new_slots != self.foe_slots {
                    // T09-322: the first player is there (again). While nobody was, a script named
                    // its hunted players by seat: each moves to its place in the list.
                    self.gameplay.remap_foe_players(|seat| {
                        new_slots.iter().position(|s| usize::from(s.0) == seat)
                    });
                }
                self.gameplay
                    .set_ai_player_slots(new_slots.iter().map(|s| u32::from(s.0)).collect());
                self.foe_slots = new_slots;
                let player_positions: Vec<Vec3> = hunted.iter().map(|(_, at)| *at).collect();
                let attacks =
                    self.gameplay
                        .think_ai(&self.physics, &player_positions, &self.ai_profile, dt);
                // T09-006: an attack that kills the player respawns them at once, with fresh start
                // values (`PlaySession::respawn`); any attack later in the same tick's `attacks` then
                // lands on that fresh, already-alive player — the spec gives no rule for "two hits in
                // one tick, one of them fatal", so this is a **Chosen** simplification, not a reading.
                for attack in &attacks {
                    self.take_enemy_attack(attack);
                }
                // T09-083: a puppet the AI itself killed this tick (a `Die` action: the kamikaze's blast,
                // `crate::action_run::apply_effects`) leaves the roster and is credited to its spawner
                // and its level script now, not at the next explosion or weapon shot, the only other
                // places that settled deaths: a maintain-group spawner refilled, and a script
                // counting `OneKilled`, only after the player happened to fire.
                let _ = self.settle_deaths();
                // T09-115: a thrown puppet follows its arc, whatever its legs just did.
                self.gameplay.step_flights(&self.physics, dt);
                self.gameplay.place_colliders(&mut self.physics);
            }
            // T09-162: who sits where, the riders carried along and the vehicles on patrol.
            self.gameplay.think_rides(&self.physics, dt);
        }
        if self.drive.is_none()
            && let Some(ride) = self.riding()
        {
            self.take_the_wheel(ride);
        }
        // T09-087: what the puppets that died by now blow up in (a Kamikaze that reached the
        // player, or any enemy a weapon just killed).
        if world {
            self.apply_death_explosions();
        }
        // T09-222: the view key.
        if input.toggle_view {
            self.toggle_third_person();
        }
        if input.toggle_fly && self.drive.is_none() {
            self.switch_fly_mode();
        }
        match self.mode {
            // T08-091, T08-167: on a co-op client what the ride does to others is the host's.
            Mode::Walk if self.drive.is_some() && !host => {
                let from = self.ride_rig().map(|(target, _)| target);
                self.sit_in_ride(input, dt);
                self.leave_water();
                self.ridden = self.ride_way(from, dt);
            }
            Mode::Walk if self.drive.is_some() => {
                let from = self.ride_rig().map(|(target, _)| target);
                self.step_ride(input, dt);
                self.leave_water();
                self.ridden = self.ride_way(from, dt);
            }
            Mode::Fly => {
                let fly = FreeFlyInput {
                    movement: input.movement,
                    look: input.look,
                    boost: input.boost,
                    slow: false,
                };
                self.camera.update(dt, &fly);
                self.last_fall_damage = None;
                // No walking, so no walk bob or lean (T09-008); the view-damping spring just
                // relaxes towards rest (no vertical-velocity kicks while flying).
                self.view.update(
                    &PlayerViewInput {
                        wish: Vec2::ZERO,
                        sprinting: false,
                        vertical_velocity: 0.0,
                        swimming: false,
                    },
                    dt,
                );
                self.leave_water();
            }
            Mode::Walk => {
                // The look only (a step of 0 moves nothing), then walk along the new heading.
                let look = FreeFlyInput {
                    look: input.look,
                    ..FreeFlyInput::default()
                };
                self.camera.update(0.0, &look);
                // T07-018: the water over the feet, and the keys that swim up and down in it.
                let fluid = self
                    .gameplay
                    .fluid_at(self.walker.position, crate::player_hull::PLAYER_HULL_HEIGHT);
                // The floor's numbers act only on who stands on it (`docs/re/mat.md`).
                let floor = self
                    .walker
                    .grounded
                    .then(|| self.ground_material(self.walker.position))
                    .flatten();
                let walk = WalkInput {
                    floor_grip: self.gameplay.player_floor_grip(floor),
                    pitch: self.camera.pitch(),
                    rise: f32::from(u8::from(input.jump)) - f32::from(u8::from(input.crouch)),
                    fluid,
                    wish: Vec2::new(input.movement.x, input.movement.z),
                    yaw: self.camera.yaw(),
                    jump: input.jump,
                    crouch: input.crouch,
                    // T09-002: `sgp_bEnableSprinting` is off by default in single player
                    // (`crate::rules` module docs); gate the input on it here so the walker
                    // itself (T09-007) never has to know about game rules.
                    // T01-114: only a push forward sprints, and not under the speed power-up.
                    sprint: input.sprint
                        && input.movement.z > SPRINT_FORWARD
                        && self.game_mode.rules().sprint_enabled()
                        && !self.is_power_up_active(PowerUpIndex::Speed),
                    sprint_in_water: !input.sprint_on_land_only,
                    // T09-049: "serious speed"/"serious jump" (`crate::power_ups` module docs) —
                    // resolved here, once per tick, so the walker itself never has to know about
                    // power-ups either, same convention as sprint just above.
                    speed_multiplier: if self.is_power_up_active(PowerUpIndex::Speed) {
                        power_ups::SPEED_MULTIPLIER
                    } else {
                        1.0
                    } * self.gameplay.player_floor_speed(floor),
                    jump_multiplier: if self.is_power_up_active(PowerUpIndex::Jump) {
                        power_ups::JUMP_SPEED_MULTIPLIER
                    } else {
                        1.0
                    },
                    // T07-089: and its own air-control window (5 s, factor 0.5, speed times 2.2).
                    air_power_up: self
                        .is_power_up_active(PowerUpIndex::Jump)
                        .then_some(power_ups::JUMP_AIR_CONTROL),
                    // T07-090: the level's own numbers for the ordinary window.
                    air_level: self.gameplay.air_control_override(),
                };
                let gravity = self.scene.gravity;
                let walk_config = self.walk_now(input);
                // T09-081: the enabled barrier fields that stop a player are part of the world
                // the walker collides with.
                let fields = self.gameplay.barrier_set();
                let world = fields.around(&self.physics, BarrierMover::Player);
                let stood = self.walker.grounded;
                // T09-915: how fast he was falling, for what he lands on.
                let fall = self.walker.velocity.y;
                // T07-056: the moving ground under the feet carries the walker first.
                let before_carry = self.walker.position;
                carry_walker(
                    &mut self.walker,
                    &mut self.rider,
                    &mut self.door_rider,
                    &self.gameplay,
                    &self.walk,
                    &world,
                    dt,
                );
                self.ridden = Self::way_of(before_carry, self.walker.position, dt);
                // T09-205: the characters' bodies are in the way too.
                bodies::walk_among(
                    &mut self.walker,
                    &mut self.grip,
                    &mut self.gameplay,
                    &self.physics,
                    &world,
                    &walk_config,
                    gravity,
                    &walk,
                    dt,
                );
                // In the air the part he left is kept (T07-100).
                if self.walker.grounded {
                    self.rider = self.gameplay.rider_on(self.walker.ground_collider());
                }
                self.door_rider = self
                    .gameplay
                    .door_rider_on(self.walker.ground_collider(), self.walker.position);
                // T09-915: what hangs from a hinge gives way under his weight, and a landing sets it
                // swinging. Only while he plays alone: a co-op guest's walker is not carried by it, so
                // there it hangs still (`GameplayWorld::set_hung_still`).
                stand_on_hung(&self.walker, &mut self.gameplay, stood, fall, gravity.y, dt);
                self.hear_walk(stood && walk.jump, walk.crouch);
                self.step_water(dt);
                // The fall-damage hook (T09-007): `ss2_game::fall_damage` always returns `None`
                // today (no formula was found, `docs/re/puppet-damage.md`, T01-436 open), but the
                // measurement-to-hook wiring is real.
                self.last_fall_damage = self
                    .walker
                    .landed_fall_height()
                    .and_then(crate::fall_damage::fall_damage);
                if host {
                    self.keep_in_the_level();
                }
                self.camera.set_position(self.walker.eye(&self.walk));
                // The weapon's walk bob/lean and the view's landing-dip damping (T09-008), driven
                // by this tick's wish vector and the walker's own vertical velocity. Sprinting
                // (T09-007) feeds the same sprint factor the walker itself used, cancelled while
                // crouched, so the cosmetic bob matches the real ground-speed bonus.
                self.view.update(
                    &PlayerViewInput {
                        wish: walk.wish,
                        sprinting: walk.sprint && !self.walker.crouched(),
                        vertical_velocity: self.walker.velocity.y,
                        swimming: self.walker.pose() != WaterPose::Land,
                    },
                    dt,
                );
            }
        }
        self.step_third_person(dt);
        if host {
            self.step_hazards(dt);
        } else {
            self.push_by_force_fields(dt);
        }
        // T08-035: a player of a team comes back alone, the world goes on.
        if host && self.respawn_due {
            self.respawn_in_team();
        }
        // T09-209: only here, with nothing of the old world still being worked on.
        if !world {
            return;
        }
        // T09-772: a script's reset of the world to the current chapter.
        if self.gameplay.take_chapter_reset() && self.restart_from_script() {
            return;
        }
        // T09-950: first, so that a player who comes back in this very update comes back to it.
        self.mark_checkpoint();
        if self.return_pending {
            self.return_to_chapter(ResetKind::Death);
            // The team starts the chapter again together.
            if self.is_coop() {
                self.revive_if_out();
                self.protect_boot();
                for slot in self.seated() {
                    if slot != self.active {
                        self.as_player(slot, |s| {
                            s.revive_if_out();
                            s.respawn_in_team();
                        });
                    }
                }
            }
        }
    }

    /// [`GameplayWorld::sync_deaths`], and every enemy that died is one of the level's kills,
    /// whoever or whatever killed it (T09-941); the score and the seat's own kills are only his who did.
    pub(super) fn settle_deaths(&mut self) -> usize {
        let gone = self.gameplay.sync_deaths();
        self.kills += self.gameplay.enemies_just_died();
        gone
    }

    /// A puppet-owned projectile whose body touches this player's hits it (T09-048).
    fn catch_enemy_shots(&mut self) {
        let hull = self.hit_hull();
        while let Some((explosion, way)) = self.projectiles.detonate_on(&hull, None, &self.physics)
        {
            self.take_touch(&explosion, way, None);
        }
    }

    /// What a projectile that touched this player does to him and to those beside him: the direct
    /// damage and the whole range damage, as what a projectile touched takes in
    /// [`projectile::apply_explosion`] (T09-306), from where it came (T09-940).
    fn take_touch(
        &mut self,
        explosion: &Explosion,
        way: Vec3,
        from: Option<crate::coop::PlayerSlot>,
    ) {
        self.impact_marks.record(explosion.position);
        for (amount, damage_type) in [
            (explosion.direct_damage, explosion.damage_type),
            (explosion.area_damage, DamageType::Explosion),
        ] {
            if amount <= 0.0 {
                continue;
            }
            let harm = Damage {
                amount,
                damage_type,
                dealer: Dealer::Puppet(explosion.owner),
                direction: way.normalize_or_zero(),
                point: explosion.position,
            };
            self.apply_damage_from_seat(harm, from);
        }
        self.hurt_others_with_blast(explosion);
    }

    /// T09-855: the blast of a shot that ended on the player at play reaches those beside him.
    fn hurt_others_with_blast(&mut self, explosion: &Explosion) {
        let me = self.active;
        for slot in self.seated() {
            if slot != me {
                self.as_player(slot, |s| s.hurt_player_with_blasts(&[*explosion]));
            }
        }
    }

    /// T08-023b: with friendly fire on, a projectile of another player's seat that reaches this
    /// player's hull hits it as an enemy's does (the original refuses it with the option off:
    /// `ReceivesDamageFrom`). The blast that follows is the explosion path's.
    fn catch_friendly_shots(&mut self) {
        if !self.friendly_fire_on() || !self.vitals.is_alive() {
            return;
        }
        let hull = self.hit_hull();
        let me = Some(self.active.0);
        while let Some((explosion, way)) = self.projectiles.detonate_on(&hull, me, &self.physics) {
            let from = crate::coop::PlayerSlot(explosion.shooter);
            self.take_touch(&explosion, way, Some(from));
        }
    }

    /// T08-023b: with friendly fire on, a hitscan pellet of the active seat that reaches another
    /// seat's body before whatever stopped it hurts that player.
    fn hurt_seats_with_pellets(&mut self, outcome: &FireOutcome) {
        let Some((amount, damage_type)) = outcome.pellet_damage else {
            return;
        };
        if amount <= 0.0 || !self.is_coop() || !self.friendly_fire_on() {
            return;
        }
        let shooter = self.active;
        for slot in self.seated() {
            if slot == shooter {
                continue;
            }
            let Some(Some(hull)) = self.as_player(slot, |s| {
                (s.vitals.is_alive() && s.mode == Mode::Walk).then(|| s.hit_hull())
            }) else {
                continue;
            };
            let (low, high) = hull.bounds();
            let target = Aabb::new(low, high);
            for pellet in &outcome.hitscan {
                let Some(entry) = ray_into_box(pellet.origin, pellet.direction, target) else {
                    continue;
                };
                if entry > pellet.distance {
                    continue;
                }
                let point = pellet.origin + pellet.direction * entry;
                self.as_player(slot, |s| {
                    let harm = Damage {
                        amount,
                        damage_type,
                        dealer: Dealer::Puppet(PLAYER_TARGET),
                        direction: pellet.direction,
                        point,
                    };
                    s.apply_damage_from_seat(harm, Some(shooter));
                });
            }
        }
    }

    /// Which seat `attack` is meant for: the player its attacker's brain hunts, or the one a leap touched.
    fn attack_slot(&self, attack: &crate::ai::AttackEvent) -> crate::coop::PlayerSlot {
        let player = match attack.geometry {
            AttackGeometry::Touch {
                by: crate::foe::Foe::Player(i),
                ..
            } => Some(i),
            _ => self.gameplay.attack_foe_player(attack.attacker),
        };
        player
            .and_then(|i| self.foe_slots.get(i).copied())
            .unwrap_or(self.active)
    }

    /// One attack of a puppet, taken as the seat it is meant for.
    fn take_enemy_attack(&mut self, attack: &crate::ai::AttackEvent) {
        let slot = self.attack_slot(attack);
        self.as_player(slot, |s| s.handle_enemy_attack(attack));
    }

    /// One attack of a puppet at the active player (T09-041/T09-048/T09-113).
    fn handle_enemy_attack(&mut self, attack: &crate::ai::AttackEvent) {
        match attack.kind {
            AttackKind::Melee { damage } => {
                tracing::debug!(
                    attacker = ?attack.attacker,
                    damage,
                    "T09-041/T09-006: enemy melee attack"
                );
                self.land_enemy_blow(attack.attacker, damage, attack.geometry);
            }
            AttackKind::Bullets { shot } => {
                let aim = match attack.geometry {
                    AttackGeometry::Shot(aim) => aim,
                    _ => ShotAim::STAND_IN,
                };
                self.fire_enemy_shot(attack.attacker, EnemyShot::Bullets(shot), aim);
            }
            AttackKind::Shoot {
                projectile,
                blast_count,
            } => {
                tracing::debug!(
                    attacker = ?attack.attacker,
                    ?projectile,
                    blast_count,
                    "T09-048: enemy ranged attack"
                );
                // `enemy-runtime-behavior.md` section 5: a puppet's own shooting chain
                // always launches at fire power 0. `CGenericProjectileProperties`'s own
                // owner is the puppet (`puppet-attacks.md` section 5.3) — its `TargetId`,
                // not the player's — so a kill through this path (T09-003's own path via
                // `detonate_on`, above) can name the real attacker.
                let Some(attacker) = self.gameplay.puppet(attack.attacker) else {
                    return;
                };
                // T09-113: a shot of a real blast leaves from its attachment and is
                // aimed by the blast's own rules.
                if let AttackGeometry::Shot(aim) = attack.geometry {
                    self.fire_enemy_shot(
                        attack.attacker,
                        EnemyShot::Projectile(projectile, blast_count),
                        aim,
                    );
                    return;
                }
                let owner = attacker.target_id();
                let origin = attacker.position;
                let aim_at = match self.gameplay.attack_target(attack.attacker) {
                    AttackTarget::Player => self.shoot_target(),
                    AttackTarget::Puppet { aim, .. } => aim,
                    AttackTarget::Nobody => return,
                };
                let direction = (aim_at - origin).try_normalize().unwrap_or(Vec3::NEG_Z);
                for _ in 0..blast_count.max(1) {
                    self.projectiles.spawn(ProjectileSpawn {
                        class: projectile,
                        position: origin,
                        direction,
                        launch_velocity: None,
                        shooter_velocity: Vec3::ZERO,
                        fire_power: 0.0,
                        owner,
                        damage_multiplier: 1.0,
                        homing_target: None,
                        max_bounces: ENEMY_SHOT_MAX_BOUNCES,
                    });
                }
            }
        }
    }

    /// Run one already-addressed [`Damage`] through T09-003's unified pipeline
    /// ([`PlayerVitals::receive`]) and apply its outcome exactly as [`PlaySession::update`]'s own
    /// AI-attack handling always has (T09-041/T09-006): no push from the damage itself and, on a
    /// fatal hit, count the death and either respawn at once or end the game
    /// ([`crate::rules::GameMode::on_player_death`]). Shared by a melee hit and a ranged shot's
    /// own arrival (T09-048) so the two paths cannot drift apart.
    ///
    /// **T09-049: invulnerability.** `docs/re/players-session-classes.md` section 7.2's own
    /// `IsInvulnerable`: active while [`PowerUpIndex::Invulnerability`] is, or for a short grace
    /// period after leaving a ride (no vehicles exist in this engine, so that second half never
    /// applies here) — while it is, this whole call is a complete no-op: no health/armour
    /// change, no knockback, no death, exactly as if `damage` had never arrived.
    /// Apply every death explosion the world noticed (`GameplayWorld::take_death_explosions`,
    /// T09-087; `enemy_attacks::DeathExplosion`'s docs).
    ///
    /// The radius damage of the original (the damage service `ExplodeState` calls): everything
    /// with a hull within the fall-off distance of the exploding puppet, but the puppet itself,
    /// that a ray from the puppet reaches at one of three points of its hull (the middle and the
    /// two ends of its longest axis; the level and props block it, other characters do not,
    /// T09-140). Of those points the nearest
    /// reached sets the damage: the full amount inside the hot spot, falling linearly to nothing
    /// at the fall-off distance, truncated to a whole number. The record is a `DMT_EXPLOSION` hit
    /// dealt by the puppet, with the blast's impulse in the record: it pushes a prop, and for a
    /// puppet counts towards a knock-out and the body it leaves, without moving a living one.
    ///
    /// The player is the three points of its hull ([`PlayerHull::blast_points`]).
    /// **Stand-ins**: a puppet is its one position; the rays start 0.2 m above the
    /// puppet's feet (the original starts at its placement, whose origin is on the ground here).
    fn apply_death_explosions(&mut self) {
        /// Where the casts start above the exploding puppet's own origin, metres.
        const LIFT: f32 = 0.2;
        let blasts = self.gameplay.take_death_explosions();
        if blasts.is_empty() {
            return;
        }
        for blast in blasts {
            let e = blast.explosion;
            let centre = blast.position + Vec3::Y * LIFT;
            let reaches =
                |physics: &QueryWorld, to: Vec3, victim: Option<&dyn projectile::DamageTarget>| {
                    let delta = to - centre;
                    let distance = delta.length();
                    if distance <= 1e-3 {
                        return true;
                    }
                    match ss2_physics::ballistics::ray_hit(
                        physics,
                        centre,
                        delta / distance,
                        distance,
                        &QueryFilter {
                            // Not what a broken model left where it stood.
                            exclude: Some(blast.collider),
                            ..crate::hull::past_characters()
                        },
                    ) {
                        None => true,
                        Some(hit) => victim.is_some_and(|v| projectile::met(v, &hit)),
                    }
                };
            // The players: for each, the nearest of its hull's three points that the blast reaches.
            for slot in self.seated() {
                self.as_player(slot, |s| {
                    // The player: the nearest of its hull's three points that the blast reaches.
                    let nearest = s
                        .hit_hull()
                        .blast_points()
                        .into_iter()
                        .filter(|p| (*p - centre).length() <= e.falloff)
                        .filter(|p| reaches(&s.physics, *p, None))
                        .map(|p| ((p - centre).length(), p))
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((distance, point)) = nearest {
                        let amount = (e.damage * e.scale_at(distance)).trunc();
                        if amount >= 1.0 {
                            s.apply_damage_to_player(Damage {
                                amount,
                                damage_type: DamageType::Explosion,
                                dealer: Dealer::Puppet(blast.dealer),
                                direction: (point - centre).try_normalize().unwrap_or(Vec3::ZERO),
                                point: centre,
                            });
                        }
                    }
                });
            }
            // The other puppets in range.
            let physics = &self.physics;
            let mut targets = self.gameplay.damage_targets_mut();
            for target in &mut targets {
                // As a projectile's blast: one that takes no range damage does not hear of it.
                if target.target_id() == blast.dealer || !target.takes_area_damage() {
                    continue;
                }
                // The nearest of the target's blast points that the blast reaches (T09-147: a
                // big puppet is met by its body, not only by the point of its placement).
                let mut points = target.blast_points_at(centre);
                points.sort_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)));
                let nearest = points
                    .into_iter()
                    .filter(|p| (*p - centre).length() <= e.falloff)
                    .find(|p| reaches(physics, *p, Some(&**target)))
                    .map(|p| (p - centre).length());
                let Some(distance) = nearest else {
                    continue;
                };
                let at = target.position();
                let amount = (e.damage * e.scale_at(distance)).trunc();
                if amount >= 1.0 {
                    target.receive_damage(projectile::DamageHit {
                        impulse: Some(
                            projectile::tilted_impulse(
                                (at - centre).normalize_or_zero(),
                                e.up_ratio,
                                e.impulse,
                            ) * e.scale_at(distance),
                        ),
                        amount,
                        damage_type: DamageType::Explosion,
                        dealer: if blast.by_thing {
                            projectile::THING_DEALER
                        } else {
                            blast.dealer
                        },
                        direction: (at - centre).try_normalize().unwrap_or(Vec3::ZERO),
                        point: centre,
                    });
                }
            }
            drop(targets);
        }
        if self.settle_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
    }

    /// A melee blow of a puppet lands. One whose attachment is known goes to everything in its
    /// reach ([`Self::land_script_blow`]); what follows is the blow without one, on the foe only
    /// (T09-171). On the player (T09-041, T09-113): damage truncated to a
    /// whole number as `puppet-attacks.md` section 7 step 6 has it, of the blast's damage type
    /// (`DMT_PUNCH`), dealt by the puppet, with the blast's own kick direction (the puppet's
    /// frame turned by `mb_fLaunchHeading` and `mb_fLaunchPitch`); the body is pushed by
    /// `mb_fFoeKickImpulse` along it (T09-801: impulse over the player's mass is added to his speed). A blow with no geometry (a hand-built puppet) keeps the old
    /// stand-in: no type, pushed away from the attacker.
    fn land_enemy_blow(
        &mut self,
        attacker: ss2_sim::EntityId,
        damage: f32,
        geometry: AttackGeometry,
    ) {
        // T09-884: a leap lands on the one it touched, not on the foe it was meant for.
        let (foe, geometry) = match geometry {
            AttackGeometry::Touch { by, blow } => {
                (self.gameplay.target_of(by), AttackGeometry::Blow(blow))
            }
            other => (self.gameplay.attack_target(attacker), other),
        };
        // `puppet-attacks.md` section 7: with a target, a blast hits everything its sphere
        // meets, other enemies, props and every player in it (T09-822).
        if let AttackGeometry::Blow(blow) = geometry
            && blow.origin.is_some()
            && foe != AttackTarget::Nobody
        {
            self.land_script_blow(&crate::entities::ScriptBlow {
                attacker,
                damage,
                blow,
            });
            return;
        }
        let eye = self.camera.position();
        let Some(puppet) = self.gameplay.puppet(attacker) else {
            return;
        };
        let owner = puppet.target_id();
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let away = eye - puppet.position;
        match foe {
            AttackTarget::Player => {}
            AttackTarget::Nobody => return,
            AttackTarget::Puppet {
                target,
                aim,
                position,
                ..
            } => {
                let (damage_type, direction, kick) = match geometry {
                    AttackGeometry::Blow(blow) => (
                        blow.damage_type,
                        rotation * blow.kick_direction_local(),
                        Some(blow.kick_impulse),
                    ),
                    _ => (DamageType::Unset, position - puppet.position, None),
                };
                let direction = direction.try_normalize().unwrap_or(Vec3::ZERO);
                // T09-122: the kick pushes the body, and the damage record carries it as well.
                let impulse = kick.map(|size| direction * size);
                if let Some(impulse) = impulse {
                    self.gameplay.kick_target(target, impulse);
                }
                let hit = DamageHit {
                    impulse,
                    amount: damage.trunc(),
                    damage_type,
                    dealer: owner,
                    direction,
                    point: aim,
                };
                self.gameplay.hurt_target(target, hit);
                return;
            }
        }
        match geometry {
            AttackGeometry::Blow(blow) => {
                let direction = (rotation * blow.kick_direction_local())
                    .try_normalize()
                    .unwrap_or(away);
                self.blow_hits_player(owner, damage, &blow, direction);
            }
            // **Stand-in**: an enemy's hit has a type (it respawns in place, T09-855).
            _ => self.apply_damage_to_player(Damage {
                amount: damage,
                damage_type: DamageType::Piercing,
                dealer: Dealer::World,
                direction: away,
                point: eye,
            }),
        }
    }

    /// A puppet's blast leaves it (T09-112, T09-113): from the blast's attachment (the puppet's
    /// eye without one), aimed by [`crate::aim`] at the player's shoot target (led by the player's own
    /// velocity as the blast's prediction asks, missed by its up/down graph, barrel-clamped),
    /// scattered over the blast's ring with the puppet's own seeded generator. Bullet rays hit at
    /// once (the first thing each meets takes the damage: level geometry, another puppet, or the
    /// player through [`Self::apply_damage_to_player`]); physical bullets and projectiles are
    /// spawned into [`Self::projectiles`]. A solver that finds nothing (a foe the shot cannot
    /// catch, a lob out of reach) fires nothing, as in the original.
    fn fire_enemy_shot(&mut self, attacker: ss2_sim::EntityId, shot: EnemyShot, aim: ShotAim) {
        let foe = self.gameplay.attack_target(attacker);
        let foe_point = match foe {
            AttackTarget::Player => self.shoot_target(),
            AttackTarget::Puppet { aim, .. } => aim,
            AttackTarget::Nobody => return,
        };
        // T09-118: the shot is a threat sound the puppets around hear.
        self.gameplay.emit_puppet_shot(attacker);
        // T09-174: a character foe is led by how it moved over the last tick, as the player is. A rider is not led at
        // all (T09-887): sitting, he has no body of his own that moves.
        let foe_velocity = match (foe, self.mode) {
            (AttackTarget::Player, Mode::Walk) => self.walker.velocity,
            (AttackTarget::Puppet { velocity, .. }, _) => velocity,
            _ => Vec3::ZERO,
        };
        // T09-116: the shooter's bullets pass its ride and its riders.
        let skip = self.gameplay.mount_colliders(attacker);
        // T09-871: a rider's own shots pass its mount as they pass the rider, for the launcher-ignore period.
        let mount = self
            .gameplay
            .ride_of(attacker)
            .and_then(|(ride, _)| self.gameplay.puppet(ride))
            .map(|ride| ride.target_id());
        let Some(puppet) = self.gameplay.puppet_mut(attacker) else {
            return;
        };
        let owner = puppet.target_id();
        let owner_collider = puppet.collider_id();
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        // T09-868: the window the shot may turn in is measured from where the barrel points on the model as it is
        // posed and turned to its foe; without a barrel from where the puppet looks, which a lob's added pitch
        // raises (T09-823).
        let forward = match (aim.origin, puppet.look) {
            (Some(barrel), _) => rotation * barrel.rotation * Vec3::NEG_Z,
            (None, Some(look)) => look.direction(),
            (None, None) => rotation * Quat::from_rotation_x(aim.pitch) * Vec3::NEG_Z,
        };
        // The blast's attachment on the model at the puppet's stretch, else its eye (T09-147).
        let eye = puppet.eye_point(self.ai_profile.eye_height);
        let origin = aim.origin.map_or_else(
            || eye,
            |place| place.transformed(&puppet.world_from_model()).position,
        );
        let draws = match shot {
            EnemyShot::Bullets(b) => b.count,
            EnemyShot::Projectile(..) => 0,
        };
        let rng = puppet
            .blackboard
            .action_rng
            .get_or_insert_with(|| ActionRng::for_key(attacker.to_u64()));
        let mut drawn = DrawnPairs::draw(draws, rng);
        let input = AimInput {
            origin,
            forward,
            foe: Some(Foe {
                target: foe_point,
                velocity: foe_velocity,
            }),
        };
        let payload = match shot {
            EnemyShot::Bullets(b) if b.kind.is_ray() => Payload::Ray,
            EnemyShot::Bullets(b) => Payload::Bullet { speed: b.velocity },
            EnemyShot::Projectile(class, _) if class.falls_under_gravity => Payload::Lob {
                g: self.scene.gravity.length(),
            },
            // A projectile with no speed of its own is shot straight along the clamped aim.
            EnemyShot::Projectile(class, _) if class.flying_speed <= 0.0 => Payload::Ray,
            EnemyShot::Projectile(class, _) => Payload::Flat {
                speed: class.flying_speed,
            },
        };
        let solution = aim::solve(&aim.spec, aim.ratio, payload, &input);
        #[cfg(test)]
        {
            let angles = |v: Vec3| {
                let v = rotation.inverse() * v.normalize_or_zero();
                let heading = crate::facing::heading_of(v).to_degrees();
                (heading, v.y.clamp(-1.0, 1.0).asin().to_degrees())
            };
            crate::action_run::watch::shot(crate::action_run::watch::Shot {
                foe: angles(foe_point - origin),
                barrel: aim.origin.map(|_| angles(forward)),
                window: (aim.spec.decline_heading, aim.spec.decline_pitch),
                off: match solution {
                    Solution::Fire { direction, .. } => {
                        Some(direction.angle_between(foe_point - origin).to_degrees())
                    }
                    Solution::NoSolution => None,
                },
            });
        }
        let Solution::Fire { direction, speed } = solution else {
            tracing::debug!(attacker = ?attacker, "T09-113: the shot has no solution, nothing fires");
            return;
        };
        // `bp_bAddShooterVelocity`: a flat shot also carries how fast the shooter runs along it.
        let speed = match shot {
            EnemyShot::Projectile(class, _)
                if class.add_shooter_velocity && !class.falls_under_gravity =>
            {
                speed.map(|s| aim::with_shooter_velocity(direction, s, puppet.velocity))
            }
            _ => speed,
        };
        let frame = aim::frame_of(direction);
        let ring = aim.spec.ring_at(aim.ratio);
        // T09-116: what stands between the eye and the muzzle is hit; nothing is shot through it.
        let body = PlayerBody::of(&self.hit_hull());
        let nobody = QueryWorld::new();
        let mut ctx = RayContext {
            world: &self.physics,
            owner,
            owner_collider: Some(owner_collider),
            // "Invisibility" only hides the player from the AI's eyes: a bullet still hits.
            player: Some(body),
            bodies: &nobody,
            skip: &skip,
        };
        let wall = enemy_bullets::muzzle_wall(&ctx, eye, origin);
        match shot {
            EnemyShot::Projectile(class, count) => {
                // Behind a wall the projectile is made on the shooter's side of it, and has hit it
                // already (T09-945). The player himself is met in flight.
                let origin = wall.map_or(origin, |w| {
                    w.point() - (origin - eye).normalize_or_zero() * enemy_bullets::WALL_BACK_OFF
                });
                for _ in 0..count.max(1) {
                    let id = self.projectiles.spawn(ProjectileSpawn {
                        class,
                        position: origin,
                        direction,
                        launch_velocity: speed,
                        shooter_velocity: Vec3::ZERO,
                        fire_power: 0.0,
                        owner,
                        damage_multiplier: 1.0,
                        homing_target: None,
                        max_bounces: ENEMY_SHOT_MAX_BOUNCES,
                    });
                    if let Some(enemy_bullets::Struck::Thing(met)) = &wall {
                        let targets = self.gameplay.damage_targets_mut();
                        self.projectiles.hit_from_the_start(id, met, &targets);
                    }
                    if let Some(mount) = mount {
                        self.projectiles.set_launcher_mount(id, mount);
                    }
                }
            }
            EnemyShot::Bullets(b) if !b.kind.is_ray() && wall.is_none() => {
                let class = enemy_bullets::physical_bullet_class(&b);
                for _ in 0..b.count {
                    let (u1, u2) = drawn.next_pair();
                    let local = crate::hitscan::pellet_local_direction(
                        &[],
                        (1.0, 1.0),
                        ring.distance,
                        ring.min,
                        ring.max,
                        u1,
                        u2,
                        0,
                    );
                    let id = self.projectiles.spawn(ProjectileSpawn {
                        class,
                        position: origin,
                        direction: frame * local,
                        launch_velocity: Some(b.velocity),
                        shooter_velocity: Vec3::ZERO,
                        fire_power: 0.0,
                        owner,
                        damage_multiplier: 1.0,
                        homing_target: None,
                        max_bounces: 0,
                    });
                    if let Some(mount) = mount {
                        self.projectiles.set_launcher_mount(id, mount);
                    }
                }
            }
            // A physical bullet whose muzzle is behind a wall hits it as a ray does.
            EnemyShot::Bullets(b) => {
                // Only a bullet that hits at once asks where the characters are, and not behind a wall: most enemies shoot what
                // flies, and a world of all characters was made for each of their shots (T09-935).
                let mut bodies = QueryWorld::new();
                if wall.is_none() {
                    bodies.set_dynamic(
                        self.gameplay
                            .character_colliders()
                            .into_iter()
                            .filter(|c| !skip.contains(&c.id))
                            .collect(),
                    );
                }
                ctx.bodies = &bodies;
                let mut targets = self.gameplay.damage_targets_mut();
                let rays = enemy_bullets::fire_rays(
                    &b,
                    ring,
                    origin,
                    direction,
                    wall,
                    &ctx,
                    &mut drawn,
                    &mut targets,
                );
                drop(targets);
                crate::combat_fx::bullet_effects(b.kind, &rays, &self.gameplay, &mut self.fx);
                for ray in rays {
                    if let RayEnd::Player(hit) = ray.end {
                        self.push_player_by_bullet(hit.direction);
                        tracing::debug!(attacker = ?attacker, amount = hit.amount, "T09-112: enemy bullet hit the player");
                        self.apply_damage_to_player(Damage {
                            amount: hit.amount,
                            damage_type: hit.damage_type,
                            dealer: Dealer::Puppet(hit.dealer),
                            direction: hit.direction,
                            point: hit.point,
                        });
                    }
                }
            }
        }
    }

    /// Whether an enemy's bullet, kick or blow moves the player's body (T09-116, T09-928). None does
    /// while invulnerable or during a cutscene (the brain's `DisablesForceImpulses`), and a seated
    /// player's body is the ride's.
    fn takes_impulses(&self) -> bool {
        self.mode == Mode::Walk
            && self.vitals.is_alive()
            && !self.is_power_up_active(PowerUpIndex::Invulnerability)
            && !self.cheat_god
            && !self.gameplay.player_script_invulnerable(self.active_slot())
            && self.gameplay.current_camera().is_none()
            && self.gameplay.ride_of(self.me()).is_none()
    }

    /// T09-116: a bullet's impulse on the player's body.
    fn push_player_by_bullet(&mut self, direction: Vec3) {
        if self.takes_impulses() {
            self.walker.velocity += enemy_bullets::player_push(direction);
        }
    }

    /// The area damage of every projectile that burst this tick on the level, on a puppet or by
    /// itself reaches the player too (T09-015 the player's own, T09-142 an enemy's): the range
    /// damage of the original, measured to the nearest of the hull's three points
    /// ([`PlayerHull::blast_points`]) that a ray from the blast reaches (the ray meets the level,
    /// its doors, movers and props, not the characters: `wld-physics.md`'s range-damage ray). The
    /// player's own is scaled by the projectile file's `bp_fRangeDamageOwnerMultiplier` (rocket
    /// 0.5, grenade 0.25, cannon ball 0.2, Klodovik 0.1, plasma and zap 1;
    /// `docs/re/projectile-classes.md` section 5.1). A direct hit never comes this way (the
    /// player is no collider a projectile can touch: [`PlaySession::update`] finds a shot that
    /// reaches the hull, and ends it there).
    fn hurt_player_with_explosions(&mut self) {
        let explosions: Vec<Explosion> = self.last_explosions.clone();
        self.hurt_player_with_blasts(&explosions);
    }

    /// [`Self::hurt_player_with_explosions`] of `explosions`.
    fn hurt_player_with_blasts(&mut self, explosions: &[Explosion]) {
        let points = self.hit_hull().blast_points();
        for &explosion in explosions {
            // T08-052: a player's blast is "own" only for the seat that fired it; for any other
            // seat it is friendly fire, which a team has off by default.
            let by_player = explosion.owner == PLAYER_TARGET;
            let own = by_player && explosion.shooter == self.active.0;
            if by_player && !own && !self.friendly_fire_on() {
                continue;
            }
            let reached = points
                .into_iter()
                .map(|p| ((p - explosion.position).length(), p))
                .filter(|&(distance, _)| {
                    distance < explosion.damage_falloff || distance <= explosion.damage_hotspot
                })
                .filter(|&(_, p)| {
                    projectile::blast_reaches(&self.physics, explosion.position, p, None)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((distance, point)) = reached else {
                continue;
            };
            let away = (point - explosion.position)
                .try_normalize()
                .unwrap_or(Vec3::ZERO);
            // T09-944: his own grenade came back to him.
            let direct = explosion.direct_damage * explosion.direct_damage_owner_multiplier;
            let touched = explosion
                .direct_hit
                .is_some_and(|hit| hit.target == PLAYER_TARGET);
            if own && touched && direct > 0.0 {
                self.apply_damage_to_player(Damage {
                    amount: direct,
                    damage_type: explosion.damage_type,
                    dealer: Dealer::Puppet(explosion.owner),
                    direction: away,
                    point: explosion.position,
                });
            }
            let multiplier = if own {
                explosion.range_damage_owner_multiplier
            } else {
                1.0
            };
            let amount = projectile::area_damage_at(
                distance,
                explosion.damage_hotspot,
                explosion.damage_falloff,
                explosion.area_damage,
            ) * multiplier;
            // T09-774: the option's push comes before the difficulty waves the damage off.
            if own && self.game_mode.rules().rocket_jumping_enabled() {
                self.rocket_jump(&explosion, distance, point);
            }
            if amount > 0.0 {
                let harm = Damage {
                    amount,
                    damage_type: DamageType::Explosion,
                    dealer: Dealer::Puppet(explosion.owner),
                    direction: away,
                    point: explosion.position,
                };
                let from = (!own).then_some(crate::coop::PlayerSlot(explosion.shooter));
                self.apply_damage_from_seat(harm, from);
            }
        }
    }

    /// Rocket jumping (T09-774): looking down, the player's own blast throws him
    /// ([`crate::damage::rocket_jump_push`]). Nothing does in a cutscene, in a ride or while flying.
    fn rocket_jump(&mut self, explosion: &Explosion, distance: f32, point: Vec3) {
        if self.mode != Mode::Walk
            || !self.vitals.is_alive()
            || self.gameplay.current_camera().is_some()
            || self.gameplay.ride_of(self.me()).is_some()
        {
            return;
        }
        let area = projectile::area_damage_at(
            distance,
            explosion.damage_hotspot,
            explosion.damage_falloff,
            explosion.area_damage,
        );
        let push =
            crate::damage::rocket_jump_push(self.camera.pitch(), area, point - explosion.position);
        self.walker.velocity += push;
        if push.y > 0.0 {
            self.walker.grounded = false;
        }
    }

    /// T08-097: a launch pad throws a co-op client's own player at once, as the host does ([`Self::step_hazards`]).
    pub(super) fn thrown_by_a_pad(&mut self, dt: f32) {
        if self.mode != Mode::Walk || !self.vitals.is_alive() || dt <= 0.0 {
            return;
        }
        let walker = &self.walker;
        let thrown = self
            .gameplay
            .pad_under(&self.player_hull(), walker.velocity, |s| {
                walker.launched_within(s)
            });
        if let Some((velocity, air)) = thrown {
            self.walker.launch(velocity, air);
        }
    }

    /// T09-346: a force field (a river's current, an updraught) pushes the player along it. A co-op client does it for
    /// its own player as the host does (T08-095).
    fn push_by_force_fields(&mut self, dt: f32) {
        let on_foot = (self.mode == Mode::Walk && self.vitals.is_alive() && dt > 0.0)
            .then(|| (self.player_hull(), self.walker.velocity));
        if let Some(velocity) = self.gameplay.step_force_fields(on_foot, dt) {
            // A push that lifts him off the ground, or the ground's friction would eat it.
            if velocity.y > self.walker.velocity.y + 1.0e-3 {
                self.walker.grounded = false;
            }
            self.walker.velocity = velocity;
        }
    }

    /// T09-142: the level's killers against the player and the puppets, then the freezing zones
    /// against the player (`crate::hazards`). A flying (debug) camera is no player to them.
    fn step_hazards(&mut self, dt: f32) {
        let player = (self.mode == Mode::Walk && self.vitals.is_alive() && dt > 0.0)
            .then(|| self.player_hull());
        let mut hits = self.gameplay.step_killers(None, 0.0);
        let world = self.world_phase;
        if world {
            // T08-035: the killers look at every seat at once; what the others took waits for
            // their own step.
            let mut team: Vec<(u32, PlayerHull)> = Vec::new();
            for slot in self.seated() {
                let hull = self.as_player(slot, |s| {
                    (s.mode == Mode::Walk && s.vitals.is_alive() && dt > 0.0)
                        .then(|| s.player_hull())
                });
                if let Some(Some(hull)) = hull {
                    team.push((slot.0.into(), hull));
                }
            }
            let (mut hurt, killed) = self.gameplay.step_killers_team(&team, dt);
            hits.puppets_killed = killed;
            // T09-056: what the ground under the feet does to whoever stands on it.
            let feet: Vec<(u32, Vec3)> = team.iter().map(|(s, h)| (*s, h.feet)).collect();
            let physics = &self.physics;
            let (burnt, burnt_puppets) = self.gameplay.step_material_damage(&feet, dt, &|at| {
                let ray = Ray::new(at + Vec3::Y * 0.5, Vec3::NEG_Y)?;
                let filter = QueryFilter {
                    dynamics: false,
                    ..QueryFilter::default()
                };
                physics.raycast(&ray, 1.5, &filter).map(|h| h.material)
            });
            hurt.extend(burnt);
            hits.puppets_killed += burnt_puppets;
            let me = self.active;
            self.killer_hits.clear();
            for (slot, amount, damage_type) in hurt {
                let slot = crate::coop::PlayerSlot(slot as u8);
                if slot == me {
                    hits.player.push((amount, damage_type));
                } else {
                    self.killer_hits.push((slot, amount, damage_type));
                }
            }
        } else {
            let me = self.active;
            let mine: Vec<_> = self
                .killer_hits
                .iter()
                .filter(|(slot, _, _)| *slot == me)
                .map(|&(_, a, t)| (a, t))
                .collect();
            self.killer_hits.retain(|(slot, _, _)| *slot != me);
            hits.player = mine;
        }
        if world {
            // T09-660: a puppet that fell out of the level dies.
            hits.puppets_killed += self.gameplay.kill_fallen_puppets(self.floor_limit);
            // T09-794: spawned enemies out of the level's heights, or long without a foe.
            hits.puppets_killed += self.gameplay.remove_lost_enemies();
            // T09-020a: what the boss scripts did to the fight.
            hits.puppets_killed += self.gameplay.take_script_kills();
            // T09-172: the world info's `macAddScore` (no multiplier, no kill counted).
            let points = self.gameplay.take_script_score();
            if points != 0 {
                self.game_mode.add_score(points);
            }
        }
        // T08-055: each seat takes the kicks aimed at it.
        let mut push = self.gameplay.take_player_push_for(self.active_slot());
        if !self.takes_impulses() {
            push = Vec3::ZERO;
        }
        self.walker.velocity += push;
        // A kick's throw lifts him off the ground, or its friction would eat it (T09-287).
        if push.y > 0.0 {
            self.walker.grounded = false;
        }
        // T09-166: a launch pad throws the player (and the puppets that walk onto it).
        // T07-089: the pad's own air-control window goes with the throw. T08-041: in a team the
        // pads look at every seat at once, and each seat is thrown as itself.
        if world {
            let mut team: Vec<(u32, PlayerHull, Vec3)> = Vec::new();
            for slot in self.seated() {
                let on_foot = self.as_player(slot, |s| {
                    (s.mode == Mode::Walk && s.vitals.is_alive() && dt > 0.0)
                        .then(|| (s.player_hull(), s.walker.velocity))
                });
                if let Some(Some((hull, velocity))) = on_foot {
                    team.push((slot.0.into(), hull, velocity));
                }
            }
            for (slot, velocity, air_control) in self.gameplay.step_bouncers_team(&team, dt) {
                self.as_player(crate::coop::PlayerSlot(slot as u8), |s| {
                    s.walker.launch(velocity, air_control);
                });
            }
        }
        self.push_by_force_fields(dt);
        for amount in self
            .gameplay
            .take_script_player_damage_for(self.active_slot())
        {
            hits.player.push((amount, DamageType::Unset));
        }
        // T09-773: a script's `macSetHealth` of a player.
        if let Some(health) = self
            .gameplay
            .take_script_player_health_for(self.active_slot())
            && self.vitals.is_alive()
        {
            if health > 0.0 {
                let armor = self.vitals.armor();
                self.vitals.set_health_armor(health, armor);
            } else {
                hits.player
                    .push((crate::entities::INSTAKILL_DAMAGE, DamageType::Unset));
            }
        }
        for throw in self.gameplay.take_tool_throws() {
            self.launch_tool_throw(throw);
        }
        for throw in self.gameplay.take_picked_throws() {
            self.launch_picked_throw(&throw);
        }
        for blow in self.gameplay.take_script_blows() {
            self.land_script_blow(&blow);
        }
        if hits.puppets_killed > 0 && self.settle_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
        let Some(hull) = player else {
            return;
        };
        let at = hull.feet;
        let deaths = self.deaths;
        for (amount, damage_type) in hits.player {
            self.apply_damage_to_player(Damage {
                amount,
                damage_type,
                dealer: Dealer::World,
                direction: Vec3::ZERO,
                point: at,
            });
            // A death ends it: what is left does not follow the player to its respawn.
            if self.deaths != deaths {
                return;
            }
        }
        let cold = self.gameplay.player_is_freezing(&hull);
        if self.freezing.step(cold, dt) {
            self.apply_damage_to_player(Damage {
                amount: 1.0,
                damage_type: DamageType::Cold,
                dealer: Dealer::World,
                direction: Vec3::ZERO,
                point: at,
            });
        }
    }

    /// Launch what a character was told to throw at a target (T09-020a: the boss arena's
    /// balistas): an arc when the projectile falls, else a straight shot, from the thrower's
    /// eyes to the target's aim point.
    fn launch_tool_throw(&mut self, throw: crate::entities::ToolThrow) {
        let mut class = match &throw.what {
            crate::entities::ThrownTool::Projectile(class) => *class,
            crate::entities::ThrownTool::Item { class, model } => {
                self.throw_item_tool(&throw, class, model.clone());
                return;
            }
        };
        let to = match self.gameplay.puppet(throw.target) {
            Some(target) => target.shoot_target(),
            None => match self.gameplay.entity_position(throw.target) {
                Some(at) => at,
                None => return,
            },
        };
        let Some(from) = self.gameplay.puppet(throw.from) else {
            return;
        };
        // T09-215: from the hand, where the throw clip had it.
        let origin = throw
            .origin
            .unwrap_or_else(|| from.eye_point(self.ai_profile.eye_height));
        let owner = from.target_id();
        let gravity = self.scene.gravity.length();
        let offset = to - origin;
        let flat = Vec3::new(offset.x, 0.0, offset.z);
        let distance = flat.length().max(0.1);
        // T09-262: the original's throw reads the thrower's own throw description (the pitch added to
        // the elevation, the under-hit, the lead and the speed window); a projectile that does not
        // fall flies straight.
        let velocity = if class.falls_under_gravity && gravity > 0.0 {
            let target_velocity = self
                .gameplay
                .puppet(throw.target)
                .map_or(self.walker.velocity, |p| p.velocity);
            let velocity = self
                .gameplay
                .throw_description(throw.from, throw.description.as_deref())
                .launch_velocity(origin, to, target_velocity, gravity);
            // The flight must not end in mid-air.
            let over_ground = Vec3::new(velocity.x, 0.0, velocity.z).length().max(0.1);
            class.life_time = class.life_time.max(distance / over_ground + 1.0);
            velocity
        } else {
            offset.normalize_or_zero() * class.flying_speed.max(1.0)
        };
        let Some(direction) = velocity.try_normalize() else {
            return;
        };
        self.projectiles.spawn(ProjectileSpawn {
            class,
            position: origin,
            direction,
            launch_velocity: Some(velocity.length()),
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner,
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: ENEMY_SHOT_MAX_BOUNCES,
        });
    }

    /// T09-175: a character throws the item it holds ([`crate::entities::PickedThrow`]): it leaves
    /// the hand and flies to the target on the arc of the thrower's own throw description, as
    /// [`Self::throw_item_tool`]'s items do (**stand-in**: the throw animation is not played).
    fn launch_picked_throw(&mut self, throw: &crate::entities::PickedThrow) {
        let Some(thrower) = self.gameplay.puppet(throw.from) else {
            return;
        };
        // Where the item is in the hand (T09-218), else below the eyes.
        let origin = self
            .gameplay
            .held_item_point(throw.item)
            .unwrap_or_else(|| {
                thrower.eye_point(self.ai_profile.eye_height) - Vec3::Y * THROWING_HAND_DROP
            });
        let aim = match self.gameplay.puppet(throw.target) {
            Some(p) => p.shoot_target(),
            None => match self.gameplay.entity_position(throw.target) {
                Some(at) => at,
                None => return,
            },
        };
        let velocity = self
            .gameplay
            .throw_description(throw.from, throw.description.as_deref())
            .launch_velocity(origin, aim, Vec3::ZERO, self.scene.gravity.length());
        self.gameplay
            .throw_picked_item(throw.from, throw.item, velocity);
    }

    /// A character throws a tool that becomes an item (T09-213: the Simbas of `1_2` throw shells,
    /// health and the double shotgun to the player): the item is made at the thrower's hand and
    /// flies to the target on the arc of the thrower's own throw description (T09-215,
    /// `crate::entities::GameplayWorld::throw_item`). It leaves from the tool's attachment as
    /// the throw clip has it at its detach event (T09-215), with the slot that holds the item's
    /// model there (`crate::puppet_tools::ToolSpec::holder`); **stand-in** without one: the hand
    /// is [`THROWING_HAND_DROP`] below the thrower's eyes.
    fn throw_item_tool(
        &mut self,
        throw: &crate::entities::ToolThrow,
        class: &str,
        model: Option<String>,
    ) {
        let (from, target) = (throw.from, throw.target);
        let Some(thrower) = self.gameplay.puppet(from) else {
            return;
        };
        let origin = throw.origin.unwrap_or_else(|| {
            thrower.eye_point(self.ai_profile.eye_height) - Vec3::Y * THROWING_HAND_DROP
        });
        // The target's motion is not led: every item throw of the data leads nothing.
        let aim = match self.gameplay.puppet(target) {
            Some(p) => p.shoot_target(),
            None => match self.gameplay.entity_position(target) {
                Some(at) => at,
                None => return,
            },
        };
        let velocity = self
            .gameplay
            .throw_description(from, throw.description.as_deref())
            .launch_velocity(origin, aim, Vec3::ZERO, self.scene.gravity.length());
        match self
            .gameplay
            .throw_item(class, model.as_deref(), origin, velocity)
        {
            Some(item) => self.gameplay.set_item_stretch(item, throw.stretch),
            None => tracing::warn!(class, "a thrown tool's item class is unknown"),
        }
    }

    /// T09-318: how frozen the player of a co-op client is: the host counts it for the damage it deals, the client for
    /// its own HUD and breath, once for each tick (a replay after a correction does not count again).
    pub(super) fn feel_cold(&mut self, dt: f32) {
        if self.mode == Mode::Walk && self.vitals.is_alive() {
            let cold = self.gameplay.player_is_freezing(&self.player_hull());
            // The point of damage is the host's to deal.
            let _ = self.freezing.step(cold, dt);
        } else {
            self.freezing = crate::hazards::Freezing::default();
        }
    }

    /// How frozen the player is, from 0 to 1 (`crate::hazards`).
    #[must_use]
    pub fn freezing_ratio(&self) -> f32 {
        self.freezing.ratio()
    }

    /// How full the air bar of a diving player is ([`crate::fluids::Breath::air_bar`]); `None`
    /// when there is none to show.
    #[must_use]
    pub fn air_bar(&self) -> Option<f32> {
        self.breath
            .air_bar(crate::fluids::PLAYER_BREATH_SECONDS)
            .filter(|_| self.vitals.is_alive())
    }

    /// The Serious Bomb goes off (T09-015, `CSeriousBombWeaponEntity::Explode`, run when the weapon
    /// machine reports [`crate::weapon_state::WeaponEvent::FuseBurned`]): every living puppet is
    /// hit by a [`projectile::DamageType::SeriousBomb`] hit of the largest amount there is, which
    /// only a puppet told to be invulnerable shrugs off. Kills are scored like any other
    /// (`GetKillScore` per victim) and the dead leave the roster at once. Returns how many puppets
    /// died. The white-out glare (`ggp_fSeriousBombGlarePeriod`, 1 s) is the app's ([`crate::bomb_glare`]) and is not
    /// modelled here.
    pub fn explode_serious_bomb(&mut self) -> usize {
        self.serious_bombs_used = self.serious_bombs_used.saturating_add(1);
        self.kill_every_enemy(projectile::DamageType::SeriousBomb)
    }

    /// How many Serious Bombs the player at play has set off.
    #[must_use]
    pub fn serious_bombs_used(&self) -> u32 {
        self.serious_bombs_used
    }

    /// Hit every enemy with the kill sentinel of `damage_type`. Returns how many died.
    fn kill_every_enemy(&mut self, damage_type: projectile::DamageType) -> usize {
        let centre = self.camera.position();
        let mut kills = Vec::new();
        for target in self.gameplay.damage_targets_mut() {
            // Scenery is not what the bomb is for (T09-163).
            if !target.is_enemy_of_player() {
                continue;
            }
            let id = target.target_id();
            let point = target.position();
            let hit = projectile::DamageHit {
                impulse: None,
                amount: crate::entities::KILL_SENTINEL,
                damage_type,
                dealer: PLAYER_TARGET,
                direction: (point - centre).try_normalize().unwrap_or(Vec3::ZERO),
                point,
            };
            if target.receive_damage(hit) {
                kills.push(id);
            }
        }
        for victim in &kills {
            let score = self.scored(self.gameplay.kill_score_of(*victim));
            self.game_mode.add_score(score);
            self.credit_seat(self.active.0, score);
        }
        if self.settle_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
        kills.len()
    }

    /// Switch between walking and flying, which marks the level as cheated (T10-152).
    fn switch_fly_mode(&mut self) {
        self.cheated = true;
        self.mode = match self.mode {
            Mode::Walk => Mode::Fly,
            Mode::Fly => {
                // Drop the walker where the eyes were.
                self.walker = Walker::new(self.camera.position() - Vec3::Y * self.walk.eye_height);
                Mode::Walk
            }
        };
    }

    /// What the walk just done sounds like (T06-030): a jump, a landing, the footsteps.
    /// `pressed_jump`: the walker stood and was asked to jump.
    fn hear_walk(&mut self, pressed_jump: bool, crouched: bool) {
        let pressed = pressed_jump && self.walker.velocity.y > 0.0;
        let auto = self.walker.auto_jumped();
        // A jump out of the water has no cry. T09-289: a high auto-jump is heard as a jump.
        let jump = if self.walker.jumped_from_water() {
            Some(Jump::Quiet)
        } else if pressed || auto.is_some_and(|s| s >= ss2_physics::controller::LOUD_AUTO_JUMP) {
            Some(Jump::Loud)
        } else {
            auto.map(|_| Jump::Quiet)
        };
        let step = VoiceStep {
            grounded: self.walker.grounded,
            swimming: self.walker.pose() != WaterPose::Land,
            crouched,
            jump,
        };
        if let Some(event) = self.voice.moved(step) {
            self.queue_voice(event);
        }
        // T08-063: another seat's steps are not queued: every machine derives them from the replicated
        // state of the body (`crate::seat_feel`), so they are heard once and alike on host and clients.
        let own = self.active == self.local;
        for step in self.walker.footsteps() {
            // T07-018: a step in shallow water splashes at the surface; deeper, a step is silent.
            let sound = match step.fluid_surface {
                Some(surface) if step.fluid_ratio > crate::fluids::WADE_FROM => {
                    if step.fluid_ratio > crate::fluids::WADE_UP_TO {
                        continue;
                    }
                    let position = Vec3::new(step.position.x, surface, step.position.z);
                    // T07-063: and throws up the shallow water.
                    self.fx.push(CombatFx::Wade {
                        point: position,
                        stretch: 1.0,
                    });
                    WorldSound::WaterStep { position }
                }
                _ => {
                    // T04-110: the ground's own step effect, a puff of dust or grass under the foot.
                    self.fx.push(CombatFx::Step {
                        impact: SurfaceImpact {
                            surface: Surface::World(step.material),
                            point: step.position,
                            normal: Vec3::Y,
                            direction: Vec3::NEG_Y,
                        },
                        stretch: 1.0,
                    });
                    WorldSound::Step {
                        material: step.material,
                        position: step.position,
                    }
                }
            };
            if own {
                self.gameplay.queue_world_sound(sound);
            }
        }
    }

    /// A cry of the player model (T08-063): the own cry is heard as the listener's; another seat's
    /// wound and death cries are placed at its head, its jumps, landings and breath are not queued here.
    fn queue_voice(&mut self, event: &'static str) {
        if self.active == self.local {
            self.gameplay
                .queue_world_sound(WorldSound::Player { event });
        } else if event.starts_with("Wound") || event.starts_with("Death") {
            let position = self.walker.position + Vec3::Y * 1.6;
            self.gameplay.queue_world_sound(WorldSound::OtherPlayer {
                slot: self.active,
                event,
                position,
            });
        }
    }

    /// The player's breath under water (T07-018, `crate::fluids::Breath`): the dive's sounds, and
    /// drowning once the breath is used up.
    fn step_water(&mut self, dt: f32) {
        if !self.vitals.is_alive() {
            // T06-092: he may lie there for good, so the loop does not wait for a respawn.
            self.leave_water();
            return;
        }
        let events = self.breath.step(
            self.walker.fluid_ratio(),
            dt,
            crate::fluids::PLAYER_BREATH_SECONDS,
            player::NOMINAL_HEALTH,
        );
        let own = self.active == self.local;
        let voice = |gameplay: &mut GameplayWorld, event: &'static str| {
            if own {
                gameplay.queue_world_sound(WorldSound::Player { event });
            }
        };
        if events.dived {
            if own {
                self.gameplay
                    .queue_world_sound(WorldSound::PlayerDiving { on: true });
            }
            voice(&mut self.gameplay, "DiveIn");
        }
        if let Some(inhale) = events.surfaced {
            if own {
                self.gameplay
                    .queue_world_sound(WorldSound::PlayerDiving { on: false });
            }
            voice(&mut self.gameplay, "DiveOut");
            voice(&mut self.gameplay, inhale.event());
        }
        if events.bubbles {
            voice(&mut self.gameplay, "UnderWaterBubbles");
            // T07-063: seen as well as heard, at the eye.
            let eye = self.camera.camera();
            self.fx.set_seat(Some(self.active.0));
            self.fx.push(CombatFx::Bubbles {
                position: eye.position,
                rotation: eye.rotation,
            });
            self.fx.set_seat(None);
        }
        if events.warning {
            voice(&mut self.gameplay, "Drown");
        }
        if let Some(amount) = events.drowning {
            let at = self.walker.position;
            self.apply_damage_to_player(Damage {
                amount,
                damage_type: DamageType::Drowning,
                dealer: Dealer::World,
                direction: Vec3::ZERO,
                point: at,
            });
        }
    }

    /// Out of the water at once (flying, a ride, a respawn): the dive ends without a sound but
    /// its loop (T07-018).
    fn leave_water(&mut self) {
        if self.breath.is_under() && self.active == self.local {
            self.gameplay
                .queue_world_sound(WorldSound::PlayerDiving { on: false });
        }
        self.breath.reset();
    }

    fn apply_damage_to_player(&mut self, damage: Damage) {
        self.apply_damage_from_seat(damage, None);
    }

    /// [`Self::apply_damage_to_player`]; `from` is the seat of another player who dealt it (T10-077).
    fn apply_damage_from_seat(&mut self, damage: Damage, from: Option<crate::coop::PlayerSlot>) {
        // T09-576: on Tourist and Easy his own blast does not hurt him at all. T08-160: all players are one dealer, so `from`
        // tells a teammate's.
        if from.is_none()
            && crate::damage::waves_off_own_blast(
                self.game_mode.rules().difficulty(),
                &damage,
                PLAYER_TARGET,
            )
        {
            return;
        }
        // `IsInvulnerable` and `DisablesForceImpulses` of the player brain are both true while the
        // world has a current camera (T09-107): nothing hurts or pushes a player during a cutscene.
        // T09-144: a blocked hit is cancelled unless it is the kill sentinel of a type other than
        // the kill-all cheat and the Serious Bomb: a killer and an abyss kill an invulnerable player.
        // T08-037: a player just seated or just out of a ride has a moment of grace.
        // T09-807: the god cheat stops every hit, the lethal ones too (`trigger-area-rules.md` 6).
        if self.cheat_god {
            return;
        }
        let blocked = self.is_power_up_active(PowerUpIndex::Invulnerability)
            || self.spawn_protected()
            || self.gameplay.current_camera().is_some()
            // T09-773: a script's `BeInvulnerable`.
            || self.gameplay.player_script_invulnerable(self.active_slot());
        if blocked && !crate::entities::pierces_invulnerability(damage.amount, damage.damage_type) {
            return;
        }
        // T09-162: in a seat that shields the player, the ride takes the hit.
        if self.ride_takes(&damage) {
            return;
        }
        let outcome = self
            .vitals
            .receive(self.game_mode.rules().modifiers(), &damage);
        if outcome.scaled_amount > 0.0 && self.player_hits.len() < MAX_PENDING_HITS {
            let directionless = matches!(
                damage.damage_type,
                DamageType::Drowning | DamageType::Heat | DamageType::Cold
            );
            let towards = (-damage.direction).try_normalize();
            self.player_hits.push(PlayerHit {
                amount: outcome.scaled_amount,
                towards_source: if directionless { None } else { towards },
            });
        }
        // T09-122: a hit's damage does not push the player. The original turns damage into a push
        // only in deathmatch; kicks, bullets and the rocket-jumping option have their own.
        // T06-030: the death cry, or a cry of pain.
        let cry = if outcome.died {
            // T07-018: under water, the drowned cry.
            Some(if self.breath.is_under() {
                "DeathWater"
            } else {
                "Death"
            })
        } else if outcome.scaled_amount > 0.0 {
            self.voice
                .wounded(outcome.scaled_amount, self.breath.is_under())
        } else {
            None
        };
        if let Some(event) = cry {
            self.queue_voice(event);
        }
        if outcome.died {
            // T09-855: the original respawns in place only after a death of some other type than
            // `DMT_KILLER`, `DMT_ABYSS` and `DMT_NONE` (a script, the ground's material, a ride's
            // end). A death in the seat one drives goes to the chapter too (**stand-in**).
            self.respawn_at_chapter = matches!(
                damage.damage_type,
                DamageType::Killer | DamageType::Abyss | DamageType::Unset
            ) || self.drive.is_some();
            self.fell = crate::moving_anim::fall_direction(damage.direction, self.camera.yaw());
            self.note_abyss_death(&damage);
            self.note_death_cause(&damage, from);
            // T09-855: a dead rider of a team leaves his seat to the others (the original takes
            // a dead puppet out of the ride's riders).
            if self.is_coop() && self.drive.is_some() {
                self.dismount();
            }
            self.deaths += 1;
            self.death_message = DEATH_MESSAGE_SECONDS;
            // T09-322: `AllFoesDied` only when no player is left; with another one alive the
            // puppets that hunted this player are given the next player when the list is rebuilt.
            if !self.another_player_alive() {
                self.gameplay.player_died();
            }
            match self.game_mode.on_player_death() {
                DeathOutcome::Respawn => {
                    tracing::info!(dealer = ?damage.dealer, "T09-006/T09-002: the player died; respawning");
                    self.die_and_wait();
                }
                DeathOutcome::GameOver => {
                    tracing::info!(dealer = ?damage.dealer, "T09-002: the player died with no lives left; game over");
                    // T10-044: the view sinks over the body as in any death; no fire press respawns.
                    self.lie_dead();
                    // T08-023b: the last player with a life died: the clients are told.
                    if self.is_coop() && self.game_over() {
                        self.coop_note(coop_replication::NetEvent::TeamOutOfLives);
                    }
                }
            }
        }
    }

    /// Put the walker at the current chapter's placement (T09-209, module `checkpoint`; the
    /// level's start before there is a chapter), walking, facing its heading, and give
    /// the player a fresh [`PlayerVitals::spawn`] (T09-006): the start health/armour of the
    /// current chapter, or of the `CChapterInfoEntity` nearest the level's own start point
    /// ([`crate::entities::GameplayWorld::nearest_player_start`]), or
    /// [`player::NOMINAL_HEALTH`]/[`player::DEFAULT_START_ARMOR`] without one (the procedural
    /// test room, or a level this slice could not find a chapter info in).
    pub fn respawn(&mut self) {
        self.dying = None;
        self.abyss_fall = None;
        self.respawn_at_chapter = false;
        if self.drive.is_some() {
            self.dismount();
        }
        let (feet, yaw) = self.start_place();
        let start = self.scene.start();
        self.mode = Mode::Walk;
        self.walker = Walker::new(feet);
        let eye = self.walker.eye(&self.walk);
        self.camera.set_position(eye);
        let (sin, cos) = yaw.sin_cos();
        self.look_at(eye + Vec3::new(-sin, 0.0, -cos));
        self.view = PlayerView::new();
        self.last_fall_damage = None;
        // The chapter the player is in; a level without a chain has the marker at its start.
        let (start_health, start_armor) = match self.gameplay.current_chapter_start() {
            Some(chapter) => (chapter.health as f32, chapter.armor as f32),
            None => self
                .gameplay
                .nearest_player_start(start.position)
                .map_or((player::NOMINAL_HEALTH, player::DEFAULT_START_ARMOR), |p| {
                    (p.start_health, p.start_armor)
                }),
        };
        self.vitals = PlayerVitals::spawn(start_health, start_armor);
        // A new body: its voice starts over.
        self.voice = Default::default();
        self.recharge = crate::player::Recharge::default();
        self.freezing = crate::hazards::Freezing::default();
        self.leave_water();
        // T09-020g: a new player puppet; the world info tells the scripts (`PlayerBorn`).
        self.gameplay.player_born();
    }

    /// **T09-025b**: the next level's own path once a script or a detector area has activated a
    /// chapter that names one ([`crate::entities::GameplayWorld::activated_level_exit`]): the
    /// app's own cue to end this level and start loading the one this path names. Where the
    /// chapter itself is placed means nothing (T09-027a: the original changes level only when
    /// the chapter is triggered or started).
    #[must_use]
    pub fn level_exit(&self) -> Option<&str> {
        self.gameplay.activated_level_exit()
    }

    /// **T09-025b**: raise health/armour to at least `health`/`armor`, clamped exactly as
    /// [`PlayerVitals::spawn`] clamps a fresh one — never lower than what [`Self::respawn`] (or
    /// the level's own chapter start) already set. This is boot type `CBT_LEVEL_CHANGED` column A
    /// cell 2 (`docs/re/chapter-restore-players.md` section 2.1): "health := the larger of the
    /// chapter's and the puppet's current health; armour likewise" — called once, right after
    /// entering the next level, with the carried-over values of the level just left.
    pub fn raise_vitals_floor(&mut self, health: f32, armor: f32) {
        let health = self.vitals.health().max(health);
        let armor = self.vitals.armor().max(armor);
        self.vitals = PlayerVitals::spawn(health, armor);
    }

    /// Move the walker's feet (or, flying, the camera's eyes) to `feet` at once.
    pub fn teleport(&mut self, feet: Vec3) {
        if !feet.is_finite() {
            return;
        }
        if self.drive.is_some() {
            self.dismount();
        }
        self.walker = Walker::new(feet);
        let before = self.camera.position();
        self.camera
            .set_position(feet + Vec3::Y * self.walk.eye_height);
        // T09-932: else what he carries would fly after him, through the walls between.
        if self.replica.is_none() {
            let by = self.camera.position() - before;
            self.gameplay.bring_carried(self.active_slot(), by);
        }
    }

    /// Turn the view so that it looks at `point` from where the eyes are now. The player of a co-op client is told
    /// (T08-096): the view he sends is his own machine's.
    pub fn look_at(&mut self, point: Vec3) {
        if point.is_finite() {
            self.camera.look_at(point);
            self.coop_note_turned();
        }
    }

    /// The sniper zoom's state for this frame (T09-015, [`crate::sniper_zoom::SniperZoom`]): the
    /// main view's field-of-view multiplier ([`Self::rendered_camera`]) and the factor a sniper
    /// bullet's damage is multiplied by ([`Self::fire_weapon_shot`]). `1.0, 1.0` is "not zoomed";
    /// a non-finite or non-positive value is taken as 1.
    pub fn set_sniper_zoom(&mut self, fov_multiplier: f32, damage_scale: f32) {
        let ok = |v: f32| if v.is_finite() && v > 0.0 { v } else { 1.0 };
        self.zoom_fov_multiplier = ok(fov_multiplier);
        self.zoom_damage_scale = ok(damage_scale);
    }

    /// How fast the player is moving (zero when flying with the free camera): what a homing
    /// projectile leads and what a weapon that adds the shooter's velocity (the Klodovik gun, the
    /// flamer) adds.
    fn player_velocity(&self) -> Vec3 {
        match self.mode {
            Mode::Walk => self.walker.velocity,
            Mode::Fly => Vec3::ZERO,
        }
    }

    /// Whether the player's hands are not free for the weapon (T09-158): a prop is carried, or
    /// the fire key that threw it is still held.
    #[must_use]
    pub fn hands_busy(&self) -> bool {
        self.carrying() || self.fire_taken
    }

    /// Whether the active seat carries a prop.
    fn carrying(&self) -> bool {
        self.gameplay.carried_by(self.active_slot()).is_some()
    }

    /// The hands are the active seat's from here on, with their strength (T08-164: each player has his own).
    pub(super) fn use_own_hands(&mut self) {
        self.gameplay.set_carrier_slot(self.active_slot());
        let on = self.is_power_up_active(PowerUpIndex::Strength);
        self.gameplay.set_carrier_proteins(on);
    }

    /// The fire key with a prop in hand: held, it winds the throw up (full after 0.55 s, when
    /// it goes by itself); let go, it throws ([`crate::weights::throw_speed`]).
    fn throw_carried(&mut self, fire: bool, dt: f32) {
        let pressed = fire && !self.fire_before;
        self.fire_before = fire;
        if !fire {
            self.fire_taken = false;
        }
        self.use_own_hands();
        let Some(id) = self.gameplay.carried_prop() else {
            self.throw_wound = None;
            return;
        };
        if pressed {
            self.throw_wound = Some(0.0);
            self.player_sound("ObjectThrowPrepare");
            return;
        }
        let Some(held) = self.throw_wound else { return };
        let held = held + dt;
        let ratio = weights::throw_ratio(held);
        if fire && ratio < 1.0 {
            self.throw_wound = Some(held);
            return;
        }
        let mass = self.gameplay.prop(id).map_or(1.0, |p| p.mass);
        let speed = self.gameplay.carry_limits().throw_speed(mass, ratio);
        let velocity = self.camera().forward() * speed;
        self.gameplay.release_prop(velocity);
        self.player_sound("ObjectThrow");
        self.throw_wound = None;
        self.fire_taken = fire;
    }

    /// Keep the carried prop ahead of the eyes: 2 m, drawing back to 1 m as a throw winds up.
    pub(super) fn hold_carried(&mut self, dt: f32) {
        if !self.carrying() {
            return;
        }
        self.use_own_hands();
        // The view is not held higher than 75 degrees.
        let forward = self.camera().forward();
        let most = 75.0_f32.to_radians();
        let flat = Vec3::new(forward.x, 0.0, forward.z);
        let pitch = forward.y.atan2(flat.length()).min(most);
        let forward = flat.normalize_or_zero() * pitch.cos() + Vec3::Y * pitch.sin();
        let distance = 2.0 - self.throw_wound.map_or(0.0, weights::throw_ratio);
        self.gameplay
            .carry_prop(&self.physics, self.camera.position(), forward, distance, dt);
    }

    /// The player's use action (T09-027b): the nearest thing usage is on for that the view hits
    /// within [`USAGE_DISTANCE`] gets `Used`, or the nearest prop that can be taken is taken
    /// (T09-158). Returns what was used. With a prop in hand it puts the prop down; in a ride it
    /// gets the player out (T09-162); with nothing usable in view it gets the player into the
    /// ride whose free seat the view points nearest to (T09-233).
    pub fn use_object(&mut self) -> Option<ss2_sim::EntityId> {
        // T08-052: what a teammate holds is not for this seat to put down.
        if let Some(id) = self.gameplay.carried_by(self.active_slot()) {
            self.gameplay.empty_hands(self.active_slot());
            return Some(id);
        }
        if self.riding().is_some() {
            return self.use_ride();
        }
        match self.used_in_view() {
            Some(InView::Take(prop)) => {
                let camera = self.camera();
                self.use_own_hands();
                let taken = self
                    .gameplay
                    .take_prop_from(prop, camera.position, camera.forward());
                if taken {
                    self.player_sound("ObjectGrab");
                }
                taken.then_some(prop)
            }
            Some(InView::Use(entity)) => self.gameplay.use_entity(entity).then_some(entity),
            None => self.use_ride(),
        }
    }

    /// An event of the player's sound scheme, to be heard.
    fn player_sound(&mut self, event: &'static str) {
        self.queue_voice(event);
        // The grab and the throw are also played by his body (the original's `ObjectGrab`,
        // `ObjectThrowPrepare` and `ObjectThrow` handlers play the scheme's animation too).
        // T08-146: only the body on this screen is drawn: another seat's terms (a guest's grab, run here for him) were
        // kept in his parked state and taken by nobody, for as long as the game ran.
        if self.active == self.local
            && matches!(event, "ObjectGrab" | "ObjectThrowPrepare" | "ObjectThrow")
        {
            self.body_terms.push(event);
        }
    }

    /// What the player is told the use key would do now, if anything. Asked in every frame, so what the view rests on is worked
    /// out once (T09-883).
    ///
    /// * [`UsePrompt::Ride`]: the ride of [`Self::ride_to_enter`].
    /// * [`UsePrompt::Take`]: the original says so only of a prop whose flags ask for the message (T09-124, T09-176); any other
    ///   that can be taken is taken without a word.
    /// * [`UsePrompt::Use`]: something usage is on for (T09-167).
    /// * [`UsePrompt::Locked`]: a door that cannot be opened (T09-177); a door that can be used says so instead.
    #[must_use]
    pub fn use_prompt(&self) -> Option<UsePrompt> {
        if self.riding().is_some() || !self.vitals.is_alive() {
            return None;
        }
        match self.used_in_view() {
            None => {
                if let Some(ride) = self.ride_in_view() {
                    let tilted = !self.gameplay.ride_is_fixed(ride);
                    return Some(UsePrompt::Ride { tilted });
                }
            }
            Some(InView::Take(prop)) => {
                let says = self.gameplay.prop(prop).is_some_and(|p| p.says_take());
                if says && !self.carrying() {
                    return Some(UsePrompt::Take);
                }
            }
            Some(InView::Use(_)) => {
                if !self.carrying() {
                    return Some(UsePrompt::Use);
                }
            }
        }
        self.locked_door_in_view().then_some(UsePrompt::Locked)
    }

    /// How far the use key reaches from the eye (`CPlayerBrainEntity::GetUsageDistance`, T09-731): the
    /// usage distance, and while the view is behind the player (`RendersIn3rdPerson`) 1.25 times the
    /// distance between the camera and his eyes, because the original measures from the camera, which
    /// is that far behind them; measured from the eye that is the usage distance plus a quarter of it.
    /// (The original's term is not one of speed, as T09-731 first read it.)
    #[must_use]
    pub fn usage_reach(&self) -> f32 {
        if !self.renders_in_third_person() {
            return USAGE_DISTANCE;
        }
        let behind = (self.third_person_camera().position - self.camera.camera().position).length();
        USAGE_DISTANCE + THIRD_PERSON_REACH_FACTOR * behind - behind
    }

    /// Whether the player looks, from at most [`USAGE_DISTANCE`], at a door that answers "The
    /// door is locked" (T09-177, [`GameplayWorld::locked_door`]).
    fn locked_door_in_view(&self) -> bool {
        let camera = self.camera();
        ss2_physics::ballistics::ray_hit(
            &self.physics,
            camera.position,
            camera.forward(),
            self.usage_reach(),
            &ss2_physics::ballistics::ignore_collider(None),
        )
        .is_some_and(|hit| hit.collider.is_some_and(|c| self.gameplay.locked_door(c)))
    }

    /// What the view rests on that the use key works on, within [`USAGE_DISTANCE`]: the nearest
    /// thing usage is on for, or a nearer prop that can be taken.
    fn used_in_view(&self) -> Option<InView> {
        let camera = self.camera();
        let (eye, forward) = (camera.position, camera.forward());
        let reach = self.usage_reach();
        let used = self
            .gameplay
            .usage_targets()
            .into_iter()
            .filter_map(|target| {
                let bounds = self.usage_bounds(&target);
                let distance = ray_into_box(eye, forward, bounds)?;
                (distance <= reach && self.nothing_between(eye, forward, distance))
                    .then_some((distance, target.entity))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((distance, prop)) = self.gameplay.takeable_prop(eye, forward, reach)
            && used.is_none_or(|(d, _)| distance < d)
            // Not through a wall.
            && ss2_physics::ballistics::ray_hit(
                &self.physics,
                eye,
                forward,
                distance,
                &ss2_physics::ballistics::ignore_collider(None),
            )
            .is_none_or(|hit| hit.distance > distance - 0.05)
        {
            return Some(InView::Take(prop));
        }
        used.map(|(_, entity)| InView::Use(entity))
    }

    /// Whether the view ray reaches `distance` along `forward` from `eye` without meeting a wall, a door or any other
    /// collider first (T09-167). The original takes as the use target the first thing the view ray hits, and only
    /// when it is within the usage distance, so nothing can be used through anything. Here the target is a box
    /// round the drawn model, and its own hull may lie a little inside or outside that box: a hit within
    /// [`USE_SIGHT_SLACK`] of the box's face is the object itself.
    fn nothing_between(&self, eye: Vec3, forward: Vec3, distance: f32) -> bool {
        ss2_physics::ballistics::ray_hit(
            &self.physics,
            eye,
            forward,
            distance,
            &ss2_physics::ballistics::ignore_collider(None),
        )
        .is_none_or(|hit| hit.distance >= distance - USE_SIGHT_SLACK)
    }

    /// Whether the use key would use something now (the prompt "press to use", T09-167): the view rests, within
    /// reach and with nothing in between, on something usage is on for (a switch, a door that can be used, a
    /// person). The original shows the same prompt (`ETRSObjectActionMessage.UseButtonToUse`) for every object
    /// whose manipulation flags say it can be used.
    #[must_use]
    pub fn usable_in_view(&self) -> bool {
        self.use_prompt() == Some(UsePrompt::Use)
    }

    /// The box the use ray tests for `target`: a static model's drawn bounds, else a box of a
    /// person's size standing at its position.
    fn usage_bounds(&self, target: &UsageTarget) -> Aabb {
        let placed = *self
            .usage_boxes
            .borrow_mut()
            .entry(target.entity)
            .or_insert_with(|| self.placed_box(target.entity));
        let prop = || {
            let (min, max) = self.gameplay.prop_box(target.entity)?;
            Some(Aabb { min, max })
        };
        placed.or_else(prop).unwrap_or_else(|| {
            let half = Vec3::new(0.75, 0.0, 0.75);
            Aabb {
                min: target.position - half,
                max: target.position + half + Vec3::Y * 2.0,
            }
        })
    }

    /// The box round the model the level's scene draws for `entity`, where the scene places it.
    fn placed_box(&self, entity: ss2_sim::EntityId) -> Option<Aabb> {
        let scene = &self.scene;
        self.gameplay.static_serial_of(entity).and_then(|serial| {
            let is_it = |i: &&Instance| i.entity == Some(serial);
            let still = scene
                .instances
                .iter()
                .find(is_it)
                .or_else(|| scene.movable.instances.iter().find(is_it));
            if let Some(instance) = still {
                let model = scene.models.get(instance.model as usize)?;
                let bounds = model
                    .parts
                    .iter()
                    .filter_map(|p| p.mesh.bounds())
                    .reduce(|a, b| Aabb::new(a.min.min(b.min), a.max.max(b.max)))?;
                return Some(bounds.transformed(instance.transform.matrix()));
            }
            let animated = scene
                .skinned_instances
                .iter()
                .chain(&scene.movable.skinned_instances)
                .find(|i| i.entity == Some(serial))?;
            let model = scene.skinned_models.get(animated.model as usize)?;
            Some(model.bounds()?.transformed(animated.transform.matrix()))
        })
    }

    /// The camera to render from, with no field-of-view override and none of this frame's
    /// sway/bob/damping (T09-008's [`PlaySession::rendered_camera`] applies those).
    pub fn camera(&self) -> Camera {
        self.camera.camera()
    }

    /// The living puppet the straight view ray of `camera` rests on (T09-191,
    /// `ggp_fRayFromViewDistance`).
    #[must_use]
    pub fn aimed_puppet(&self, camera: &Camera) -> Option<crate::entities::AimedPuppet> {
        let hit = ss2_physics::ballistics::ray_hit(
            &self.physics,
            camera.position,
            camera.rotation * Vec3::NEG_Z,
            VIEW_RAY_DISTANCE,
            &ss2_physics::ballistics::ignore_collider(None),
        )?;
        self.gameplay.aimed_puppet(hit.collider?)
    }

    /// How far the straight view ray of `camera` goes before it meets anything, the static world
    /// included (T09-323: the sniper scope's distance readout; `None` when it meets nothing within
    /// the view ray's reach).
    #[must_use]
    pub fn view_ray_distance(&self, camera: &Camera) -> Option<f32> {
        ss2_physics::ballistics::ray_hit(
            &self.physics,
            camera.position,
            camera.rotation * Vec3::NEG_Z,
            VIEW_RAY_DISTANCE,
            &ss2_physics::ballistics::ignore_collider(None),
        )
        .map(|hit| hit.distance)
    }

    /// The camera to actually render from: [`PlaySession::camera`], with the main view's field of
    /// view at `aspect` (width / height, `docs/re/weapon-view.md` section summary point 5,
    /// [`main_view_fov_y`]) and this frame's view-damping offset and strafe-lean roll
    /// ([`PlayerView::camera_damping_offset`], [`PlayerView::camera_roll`]).
    pub fn rendered_camera(&self, aspect: f32) -> Camera {
        let mut camera = self.unshaken_camera(aspect);
        // T08-043: a co-op client's view carries the correction that is still fading (zero elsewhere).
        // In a ride it is the ride that is drawn beside its place, and the view hangs on it (T08-167).
        if self.drive.is_none() {
            camera.position += self.visual_feet() - self.feet();
        }
        // T09-255: a level's shakers (`SShakerEffectEntity`) move whatever view is looking, the
        // third person and a ride's too.
        let shake = self
            .gameplay
            .view_shake(camera.position)
            .scaled(self.shake_strength);
        if !shake.is_still() {
            camera.position += camera.up() * shake.up + camera.forward() * shake.forward;
            camera.rotation *= Quat::from_rotation_z(shake.roll);
        }
        camera
    }

    /// Say how far past the time the game was stepped to the frame about to be drawn is (T03-107): a co-op game is stepped in
    /// ticks of 1/60 s, and a frame at 144 a second ends part way into the next. The view is drawn that far on along the way the
    /// body was going ([`ss2_physics::controller::Walker::lead_after`]); `0` where each frame steps the game to its own end, as a
    /// single-player game does. A number outside 0 to 1/10 is held to it.
    pub fn set_view_ahead(&mut self, seconds: f32) {
        self.view_ahead = if seconds.is_finite() {
            seconds.clamp(0.0, 0.1)
        } else {
            0.0
        };
    }

    /// How far on from the walker's own place the picture has the player on foot (T03-107): where he is by now, between two of the
    /// walker's substeps. His eyes, the view behind him and his body ([`Self::body_placement`]) are drawn on by the same, so that none
    /// shakes against the others; nothing in the game reads it.
    pub(crate) fn drawn_ahead(&self) -> Vec3 {
        let afoot = self.drive.is_none();
        if self.mode == Mode::Walk && self.vitals.is_alive() {
            Self::ahead(&self.walker, self.ridden, afoot, self.view_ahead)
        } else {
            Vec3::ZERO
        }
    }

    /// [`Self::drawn_ahead`] of a living player with this walker, `seconds` past the step.
    pub(super) fn ahead(walker: &Walker, ridden: Vec3, afoot: bool, seconds: f32) -> Vec3 {
        // The ground that carried him goes on as it was going, as far as the frame is past the step (T09-882). In a ride the
        // view is the ride's: drawn on the way that was going.
        let carried = ridden * seconds;
        if afoot {
            walker.lead_after(seconds) + carried
        } else {
            carried
        }
    }

    /// How strongly shakers, the saw and the water move the view of [`Self::rendered_camera`]: 1 as the game made them, 0 not at
    /// all (the "Reduce motion" option, T10-107, T04-193). A number outside 0 to 1 is clamped.
    pub fn set_shake_strength(&mut self, strength: f32) {
        self.shake_strength = strength.clamp(0.0, 1.0);
    }

    /// Whether the view leans as the player goes sideways: his option "View bobbing" (T09-891), given every frame. As in
    /// the original it holds nothing else: the weapon in view and a landing move the picture either way.
    pub fn set_view_bobbing(&mut self, on: bool) {
        self.view_bobbing = on;
    }

    /// Whether the player jumps onto what is in his way by himself: his option "Use auto jump" (T09-891), given every
    /// frame. It holds for the player at this machine in his own game; a co-op guest tells his host with his inputs.
    pub fn set_auto_jump(&mut self, on: bool) {
        self.auto_jump = on;
    }

    /// What the player at this machine says with every input of a co-op game beside his keys (bits of
    /// [`crate::coop::held`]): nothing to a host that has not said that it reads it, whose steps would differ from ours.
    #[must_use]
    pub fn own_choices(&self) -> u16 {
        use crate::coop::held;
        if !self.sprints_in_water() {
            return 0;
        }
        let jump = if self.auto_jump {
            0
        } else {
            held::NO_AUTO_JUMP
        };
        held::SPRINTS_IN_WATER | jump
    }

    /// The numbers the player walks by now with `input`. A co-op guest's legs are the host's work, so what he chose comes with
    /// his input, on both machines (T09-894); a guest of 0.1.5 or older, or of such a host, always has the auto jump.
    /// Saves keep [`Self::walk`] as it was, which 0.1.1 would otherwise read without the auto jump for good.
    pub(crate) fn walk_now(&self, input: &PlayInput) -> WalkConfig {
        let own = self.replica.is_none() && self.active == self.local;
        let wanted = if own {
            self.auto_jump
        } else {
            !input.no_auto_jump
        };
        WalkConfig {
            auto_jump: self.walk.auto_jump && wanted,
            ..self.walk
        }
    }

    /// [`Self::rendered_camera`] before the level's shakers move it.
    fn unshaken_camera(&self, aspect: f32) -> Camera {
        // T10-020b: the view of the player lying dead.
        if let Some(mut camera) = self.death_camera() {
            if let Projection::Perspective { near, .. } = camera.projection {
                camera.projection = Projection::Perspective {
                    fov_y: main_view_fov_y(aspect),
                    near,
                };
            }
            return camera;
        }
        // T09-222: behind the player, nothing of the first person's view animation applies.
        if self.renders_in_third_person() {
            let mut camera = self.third_person_camera();
            camera.position += self.drawn_ahead();
            if let Projection::Perspective { near, .. } = camera.projection {
                camera.projection = Projection::Perspective {
                    fov_y: main_view_fov_y(aspect),
                    near,
                };
            }
            return camera;
        }
        // T09-162: in a ride the view is the camera behind it.
        let mut camera = self.ride_view();
        if let Projection::Perspective { near, .. } = camera.projection {
            camera.projection = Projection::Perspective {
                fov_y: main_view_fov_y(aspect) * self.zoom_fov_multiplier,
                near,
            };
        }
        camera.position += camera.up() * self.view.camera_damping_offset();
        camera.position += self.drawn_ahead();
        // T09-015g: the circular saw shakes the eye while it cuts.
        let shake = self.saw_shake.offset(self.view_time()) * self.shake_strength;
        camera.position += camera.right() * shake.x + camera.up() * shake.y;
        if self.view_bobbing {
            camera.rotation *= Quat::from_rotation_z(-self.view.camera_roll());
        }
        // T07-018: the swim wobble.
        let wobble = self.view.swim_wobble(self.view_time());
        let [heading, pitch, bank] = wobble.map(|turn| turn * self.shake_strength);
        if heading != 0.0 || pitch != 0.0 || bank != 0.0 {
            camera.rotation *= Quat::from_rotation_y(heading)
                * Quat::from_rotation_x(pitch)
                * Quat::from_rotation_z(bank);
        }
        camera
    }

    /// A weapon touched something: queue the `event` of the touched material for the particles
    /// and for the sound (presentation only, [`crate::weapon_contact`]).
    fn touched(&mut self, event: &'static str, touched: Touched) {
        if let Some(contact) = weapon_contact::contact(&self.gameplay, event, touched) {
            self.fx.push(CombatFx::Touch {
                event,
                impact: contact.impact.clone(),
            });
            weapon_contact::push(&mut self.weapon_contacts, contact);
        }
    }

    /// Take what the circular saw has met since the last call (T09-015g,
    /// [`crate::weapon_contact`]): for the sound; nothing in the game changes.
    pub fn take_weapon_contacts(&mut self) -> Vec<WeaponContact> {
        std::mem::take(&mut self.weapon_contacts)
    }

    /// Take the animation terms of the player's body asked for since the last call (T09-317): the
    /// grab and the throw, which the body plays once over everything (nothing in the game changes).
    pub fn take_body_terms(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.body_terms)
    }

    /// This frame's camera sway/damping and weapon walk-bob state (T09-008), for the app to apply
    /// to the viewmodel's own placement.
    pub fn view(&self) -> PlayerView {
        self.view
    }

    /// Walking or flying.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The physical material of the level's ground under `feet`, when there is ground within a
    /// step of them (T06-016: what a puppet's footstep sounds like).
    #[must_use]
    pub fn ground_material(&self, feet: Vec3) -> Option<PhysMaterialId> {
        let ray = Ray::new(feet + Vec3::Y * 0.5, Vec3::NEG_Y)?;
        let filter = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        self.physics.raycast(&ray, 1.5, &filter).map(|h| h.material)
    }

    /// The walker's feet.
    pub fn feet(&self) -> Vec3 {
        self.walker.position
    }

    /// The player's hull this tick, what items, shots and blasts touch ([`crate::player_hull`]):
    /// on the walker's feet, crouched with it; flying, a standing hull hung from the camera.
    #[must_use]
    pub fn player_hull(&self) -> PlayerHull {
        match self.mode {
            Mode::Walk => PlayerHull::posed(self.walker.position, self.walker.crouched()),
            Mode::Fly => {
                PlayerHull::standing(self.camera.position() - Vec3::Y * self.walk.eye_height)
            }
        }
    }

    /// The mover's part the walker stood on at the end of the last tick, if any (T07-056, T07-100: for tools).
    #[must_use]
    pub fn stands_on_part(&self) -> Option<usize> {
        self.rider.filter(|_| self.walker.grounded).map(|r| r.part)
    }

    /// Whether the walker stands on ground.
    pub fn grounded(&self) -> bool {
        self.walker.grounded
    }

    /// This frame's footstep events (T09-007), for audio later — no sound is played here; empty
    /// while flying (`ss2_physics::controller::Walker::footsteps`, only produced while walking).
    pub fn footsteps(&self) -> &[ss2_physics::controller::FootstepEvent] {
        match self.mode {
            Mode::Walk => self.walker.footsteps(),
            Mode::Fly => &[],
        }
    }

    /// How far the walker fell before landing this frame, if it landed this frame (T09-007);
    /// `None` on every other frame, and while flying.
    pub fn landed_fall_height(&self) -> Option<f32> {
        match self.mode {
            Mode::Walk => self.walker.landed_fall_height(),
            Mode::Fly => None,
        }
    }

    /// This frame's fall-damage hook result (T09-007, [`crate::fall_damage::fall_damage`]).
    /// **Always `None` today**: see that module — no fall-damage formula was found in the
    /// decompile (`docs/re/puppet-damage.md`, T01-436 open), so this is a named hook, not a
    /// working formula.
    pub fn last_fall_damage(&self) -> Option<u32> {
        self.last_fall_damage
    }

    /// How many times the walker was put back at the start after falling out.
    pub fn respawns(&self) -> u32 {
        self.respawns
    }

    /// The player's own health and armour (T09-006).
    #[must_use]
    pub fn vitals(&self) -> PlayerVitals {
        self.vitals
    }

    /// Replace the player's health and armour (a harness's way to start a replay from where a
    /// recording's player was: `ss2-app --demo-compare`). Not a game rule: nothing in play calls it.
    pub fn set_vitals(&mut self, health: f32, armor: f32) {
        self.vitals = PlayerVitals::spawn(health, armor);
    }

    /// Current health (T09-006): [`PlayerVitals::health`].
    #[must_use]
    pub fn health(&self) -> f32 {
        self.vitals.health()
    }

    /// Current armour (T09-006): [`PlayerVitals::armor`].
    #[must_use]
    pub fn armor(&self) -> f32 {
        self.vitals.armor()
    }

    /// The player's own keys/power-ups/lives/score (T09-016).
    #[must_use]
    pub fn pickups(&self) -> &PlayerPickups {
        &self.pickups
    }

    /// Whether power-up `index` is active right now (T09-049, `crate::power_ups` module docs);
    /// every effect below ([`Self::update`], [`Self::fire_weapon_shot`],
    /// `Self::apply_damage_to_player`, `Self::scored`) reads this same clock.
    #[must_use]
    pub fn is_power_up_active(&self, index: PowerUpIndex) -> bool {
        self.power_ups.is_active(index, self.play_time)
    }

    /// Every active power-up with its own seconds left (T09-049), in `PowerUpIndex::ALL` order,
    /// for a HUD (`docs/re/hud-classes-simple.md`'s own `CPowerUpHudElement` family).
    #[must_use]
    pub fn active_power_ups(&self) -> Vec<(PowerUpIndex, f32)> {
        self.power_ups.active(self.play_time)
    }

    /// `delta` scaled by [`power_ups::SCORE_MULTIPLIER`] while [`PowerUpIndex::Score`] is active
    /// (T09-049: `ggp_slSeriousScoreMultiplier`, `crate::power_ups` module docs) — every kill's
    /// score goes through this before [`Self::game_mode`]'s own `add_score`, so a kill made during
    /// "serious score" is worth five times as much. A pickup's score does not (T09-834).
    fn scored(&self, delta: i64) -> i64 {
        if self.is_power_up_active(PowerUpIndex::Score) {
            delta.saturating_mul(power_ups::SCORE_MULTIPLIER)
        } else {
            delta
        }
    }

    /// [`Self::scored`] of the player in `slot`, whose shot made the kill.
    fn scored_by(&mut self, slot: u8, delta: i64) -> i64 {
        self.as_player(crate::coop::PlayerSlot(slot), |s| s.scored(delta))
            .unwrap_or(delta)
    }

    /// Touch every item pickup within reach of the player's own position
    /// ([`PlaySession::camera`]'s placement, the same point `PlaySession::update`'s own AI
    /// perception already uses as "where the player is"): grants health/armour/treasure/life/
    /// power-up/key pickups on the spot (through [`Self::vitals`]/[`Self::pickups`]); an
    /// ammunition or weapon pickup is only granted when `weapons` is `Some` (`crate::items`
    /// module docs: this session does not own a [`PlayerWeapons`] itself, `crate::weapon_switch`
    /// module docs — the caller that does, e.g. `ss2-app`, passes its own in here once per
    /// frame). Call once per frame, any time after [`PlaySession::update`] (order with it does
    /// not matter: nothing here reads this frame's own movement, only the camera's current
    /// placement).
    ///
    /// T09-050: each granted pickup's own score (`items::PickedUp::score`,
    /// `item-classes.md` section 5 rule 7) is credited through
    /// [`crate::rules::SinglePlayerCampaign::add_score`] — on top of [`Self::pickups`]'s own
    /// running total ([`PlayerPickups::score`], unchanged, module docs there), which is a plain
    /// tally, not the session's real score; an [`ItemEffect::Life`] pickup *also* grants one life
    /// directly ([`crate::rules::SinglePlayerCampaign::grant_life`]) — [`PlayerPickups::lives`]
    /// (incremented inside [`crate::items::try_apply`]) stays its own separate counter, same as
    /// before this task.
    pub fn collect_pickups(&mut self, weapons: Option<&mut PlayerWeapons>) -> Vec<PickedUp> {
        // T08-045: a co-op client takes nothing itself: the host seat takes the item and says so.
        if self.replica.is_some() {
            return Vec::new();
        }
        self.gameplay.net_tap_slot(self.active.0);
        self.gameplay.set_local_slot(u32::from(self.local.0));
        let mut weapons = weapons;
        if let Some(weapons) = weapons.as_deref_mut() {
            self.sync_weapon_rules(weapons);
        }
        // T09-052: with more than one seat a pickup that stays is hidden for its taker only.
        self.gameplay
            .set_pickup_rules((self.player_count > 1).then(|| self.game_mode.rules().coop()));
        // T10-020b: a body lying where it fell takes nothing.
        if !self.vitals.is_alive() {
            return Vec::new();
        }
        let hull = self.player_hull();
        let picked =
            self.gameplay
                .collect_pickups(&hull, &mut self.vitals, &mut self.pickups, weapons);
        for p in &picked {
            // T09-834: a pickup's score goes to the game info, past the player brain's "serious
            // score" multiplier (`item-classes.md` section 5 rule 7).
            self.game_mode.add_score(i64::from(p.score));
            if let ItemEffect::PowerUp(index) = p.effect {
                // T09-049: start/extend this power-up's own timer ("later end time wins",
                // `crate::power_ups` module docs) — no deathmatch mode exists yet
                // (`crate::rules` module docs), so this is always the single-player duration,
                // same convention as `crate::damage::ReceiveContext::single_player`.
                self.power_ups.receive(index, self.play_time, false);
            }
            if p.effect == ItemEffect::Life {
                self.game_mode.grant_life(1);
            }
        }
        picked
    }

    /// How many times the enemies the session's rules ask for, for this many players.
    #[must_use]
    pub fn enemy_multiplier(&self) -> i32 {
        self.game_mode
            .rules()
            .enemy_multiplier(self.player_count.max(1))
    }

    /// Tell `weapons` what the session's rules say about ammunition (T09-774,
    /// [`crate::weapon_data::Inventory::set_session_rules`]). A co-op client goes by the host's rules (T08-176).
    pub fn sync_weapon_rules(&self, weapons: &mut PlayerWeapons) {
        let rules = self.game_mode.rules();
        weapons
            .ammo_mut()
            .set_session_rules(self.enemy_multiplier(), rules.infinite_ammo());
        // T10-151: whatever gave it (a chapter's start too), nobody keeps a disabled bomb.
        if self.replica.is_none() && self.player_count > 1 && rules.coop().disable_serious_bombs {
            weapons.lose_weapon(crate::weapon_data::SERIOUS_BOMB_INDEX);
        }
    }

    /// How many times the player has died and respawned (T09-006). Distinct from
    /// [`Self::respawns`] (falling out of the level).
    #[must_use]
    pub fn deaths(&self) -> u32 {
        self.deaths
    }

    /// Whether to show a "you died" state right now (T09-006), for the HUD — cosmetic only; the
    /// respawn itself already happened.
    #[must_use]
    pub fn just_died(&self) -> bool {
        self.death_message > 0.0
    }

    /// The hits the player took since the last call, oldest first (T10-003): the HUD's damage edges. Taking
    /// them empties the list; a session nobody asks keeps at most 16 of them.
    pub fn take_player_hits(&mut self) -> Vec<PlayerHit> {
        std::mem::take(&mut self.player_hits)
    }

    /// The difficulty's own modifiers this session scales the player's incoming damage by
    /// (T09-006, [`Self::set_difficulty`]).
    #[must_use]
    pub fn difficulty(&self) -> &Modifiers {
        self.game_mode.rules().modifiers()
    }

    /// Change the difficulty, re-resolved against [`Self::difficulty_table`] (e.g. from a
    /// campaign's own choice, the options screen, or a test wanting a different level's numbers).
    /// Does not itself change the player's current health/armour, nor the health of enemies
    /// already in the level (the original reads the health multiplier when a puppet is made); the
    /// damage the player takes, the enemies' speed and think rate and Tourist's recharging follow
    /// at once. T09-002: use [`Self::game_mode_mut`] for every other rule
    /// (sprint, lives, ...).
    pub fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.game_mode
            .rules_mut()
            .set_difficulty(difficulty, &self.difficulty_table);
        self.push_session_rules();
    }

    /// The difficulty table this session plays by (T09-031b).
    #[must_use]
    pub const fn difficulty_table(&self) -> &DifficultyTable {
        &self.difficulty_table
    }

    /// Read the difficulty table from the `GlobalGameParameters.rsc` that `vfs` serves (a mod's,
    /// when one ships it; [`DifficultyTable::read_or_pc`]) and re-resolve the current difficulty
    /// against it. Call before [`Self::resolve_enemy_attacks`], which gives the enemies their
    /// health by it.
    ///
    /// T09-236: the same file holds the auto-aim's capture angle, read here too.
    pub fn load_difficulty_table(&mut self, vfs: &dyn Vfs) {
        self.auto_aim_angle = AutoAimAngle::read_or_retail(vfs);
        // T09-246: and the click of a shot with no shots left.
        self.gameplay
            .set_no_ammo_click(crate::world_sounds::read_no_ammo_click(vfs));
        self.set_difficulty_table(DifficultyTable::read_or_pc(vfs));
    }

    /// Play by `table` from now on (re-resolving the current difficulty against it).
    pub fn set_difficulty_table(&mut self, table: DifficultyTable) {
        self.difficulty_table = table;
        let level = self.game_mode.rules().difficulty();
        self.set_difficulty(level);
    }

    /// The game rules / mode manager this session is playing under (T09-002): difficulty, the
    /// single-player toggles, lives and the game-over state.
    #[must_use]
    pub fn game_mode(&self) -> &SinglePlayerCampaign {
        &self.game_mode
    }

    /// The game rules / mode manager, mutably — flip a toggle (`set_sprint_enabled`, ...), change
    /// the difficulty, or call `continue_after_game_over` after [`Self::game_over`].
    pub fn game_mode_mut(&mut self) -> &mut SinglePlayerCampaign {
        &mut self.game_mode
    }

    /// Whether the mode has run out of lives (T09-002, [`crate::rules::GameMode::is_game_over`]):
    /// the player stays dead until a caller calls [`Self::continue_after_game_over`] (boot type 4,
    /// `docs/re/chapter-restore-players.md` §2.2) — [`Self::update`] never respawns on its own
    /// once this is true.
    #[must_use]
    pub fn game_over(&self) -> bool {
        if !self.is_coop() {
            return self.game_mode.is_game_over();
        }
        // T08-004: a server nobody is on has nobody who could be out of lives.
        if self.seat_count() == 0 {
            return false;
        }
        // T08-055: a team is over when every seat is out of lives (the active one's are in
        // the game mode, the others' with the seat).
        self.seat_info
            .iter()
            .enumerate()
            .all(|(i, seat)| match seat {
                None => true,
                Some(info) if i == self.active.index() => {
                    let _ = info;
                    self.game_mode.is_game_over()
                }
                Some(info) => info.lives.is_some_and(|(_, over)| over),
            })
    }

    /// "Continue Playing" from the game-over screen (`docs/re/chapter-restore-players.md`
    /// section 5a, T09-802). Alone, it gives no life back: the statistics stop counting
    /// ([`crate::rules::SinglePlayerCampaign::continue_without_lives`]) and the player respawns as after a
    /// death. In a team it fills the lives and puts the level back to the current chapter, with
    /// the treasure taken since (T09-209, T09-210, module `checkpoint`). Calling it without a game
    /// over in progress is harmless (an extra respawn, nothing frozen). A caller that wants a full "new game"
    /// instead (lives, score, weapons and kills all from the chapter, boot type 0) builds a fresh
    /// [`PlaySession`].
    pub fn continue_after_game_over(&mut self) {
        // T09-802: alone, the menu only freezes the statistics and the respawn is a death's.
        if !self.is_coop() {
            self.game_mode.continue_without_lives(self.play_time);
            self.return_to_chapter(ResetKind::Death);
            self.boot = Some(PlayerBoot::Respawn);
            return;
        }
        self.game_mode.continue_after_game_over();
        for info in self.seat_info.iter_mut().flatten() {
            info.lives = None;
        }
        self.return_to_chapter(ResetKind::Continue);
        self.boot = Some(PlayerBoot::Continue);
        if self.is_coop() {
            self.protect_boot();
            for slot in self.seated() {
                if slot != self.active {
                    self.as_player(slot, |s| s.boot_at_the_start(slot));
                }
            }
        }
    }

    /// The death or continue since the last call, whose weapons and ammunition the owner of the
    /// player's inventory has to take from [`Self::boot_inventory`] (health and armour are set
    /// already).
    pub fn take_boot(&mut self) -> Option<PlayerBoot> {
        self.boot.take()
    }

    /// What a player who joins the level gets (boot type 8): the **current** chapter's health,
    /// armour and ammunition, its weapons and, unless it takes the weapons away, the earlier
    /// chapters' (`chapter-restore-players.md` section 1, row 8); `None` for a level without
    /// chapters.
    #[must_use]
    pub fn join_inventory(&self) -> Option<PlayerCarry> {
        let mut chapter = self
            .gameplay
            .current_chapter_start()?
            .clone()
            .for_enemies(self.enemy_multiplier());
        if !chapter.lose_weapons {
            chapter.weapons |= self.gameplay.earlier_chapter_weapons();
        }
        Some(chapter.level_start(None))
    }

    /// What a player who comes in with `carried` gets (T09-933): that, and at least what the **current** chapter and the ones
    /// before it give, as one who joins with nothing does. `left` is the chapter in which he left this level: while that
    /// lasts, it takes no weapon from him a second time, and he has the one in hand that he had. `None` for a level
    /// without chapters.
    #[must_use]
    pub fn return_inventory(
        &self,
        carried: &PlayerCarry,
        left: Option<ss2_sim::EntityId>,
    ) -> Option<PlayerCarry> {
        let mut chapter = self
            .gameplay
            .current_chapter_start()?
            .clone()
            .for_enemies(self.enemy_multiplier());
        if !chapter.lose_weapons {
            chapter.weapons |= self.gameplay.earlier_chapter_weapons();
        }
        let same = left.is_some() && left == self.gameplay.current_chapter();
        chapter.lose_weapons &= !same;
        let mut out = chapter.level_start(Some(carried));
        if same && carried.preferred_weapon.is_some() {
            out.preferred_weapon.clone_from(&carried.preferred_weapon);
        }
        Some(out)
    }

    /// What `boot` gives a player who held `before`, from the current chapter
    /// ([`ChapterStart::reboot`](crate::chapter_start::ChapterStart::reboot)); `None` for a level
    /// without chapters, which leaves the inventory as it is.
    #[must_use]
    pub fn boot_inventory(&self, boot: PlayerBoot, before: &PlayerCarry) -> Option<PlayerCarry> {
        self.boot_inventory_of(self.local_player(), boot, before)
    }

    /// [`Self::boot_inventory`] for the player in `slot` of a co-op game (T09-835).
    #[must_use]
    pub fn boot_inventory_of(
        &self,
        slot: crate::coop::PlayerSlot,
        boot: PlayerBoot,
        before: &PlayerCarry,
    ) -> Option<PlayerCarry> {
        let chapter = self.gameplay.current_chapter_start()?;
        // T09-834: a team's respawn resets no world and takes no weapon: what the player holds, the
        // earlier chapters' and this one's (`chapter-restore-players.md` section 1, boot type 6),
        // which is what a continue gives.
        let boot = if boot == PlayerBoot::Respawn && self.is_coop() {
            PlayerBoot::Continue
        } else {
            boot
        };
        // A death goes back to the weapons the chapter began with; a continue adds to what the
        // player held (`chapter-restore-players.md` section 1, column C).
        let saved = self.saved_carry(slot);
        // A restart gives a player who was not there what one who joins the chapter gets.
        if boot == PlayerBoot::Restart && saved.is_none() && slot != self.local_player() {
            return self.join_inventory();
        }
        let before = match boot {
            PlayerBoot::Respawn => saved.unwrap_or(before),
            PlayerBoot::Continue => before,
            // The player as the chapter began; a chapter without a saved player starts from the chapter.
            PlayerBoot::Restart => saved.unwrap_or(before),
        };
        if boot == PlayerBoot::Restart && saved.is_some() {
            return saved.cloned();
        }
        let chapter = chapter.clone().for_enemies(self.enemy_multiplier());
        Some(chapter.reboot(boot, before, self.gameplay.earlier_chapter_weapons()))
    }

    /// The collision world the level is played in (a developer's layers draw it).
    #[must_use]
    pub fn physics(&self) -> &QueryWorld {
        &self.physics
    }

    /// The level being played.
    pub fn scene(&self) -> &Arc<LevelScene> {
        &self.scene
    }

    /// Every projectile still flying (T09-035), for rendering a marker per live one.
    pub fn projectiles(&self) -> &ProjectileWorld {
        &self.projectiles
    }

    /// What this frame's own [`ProjectileWorld::step`] produced (T09-035): empty on every frame
    /// nothing exploded.
    pub fn last_explosions(&self) -> &[Explosion] {
        &self.last_explosions
    }

    /// Every puppet an explosion killed this frame (T09-003, module docs): empty on every frame
    /// nothing died to one. A hitscan kill is reported through
    /// [`PlaySession::fire_weapon_shot`]'s own `FireOutcome::kills` instead.
    pub fn last_kills(&self) -> &[KillCredit] {
        &self.last_kills
    }

    /// The playing time the statistics tell: the session's clock, standing still while they are frozen
    /// (T09-802).
    fn playing_time(&self) -> f32 {
        self.game_mode.frozen_at().unwrap_or(self.play_time)
    }

    /// A snapshot of this session's own running stats (T09-050, `docs/re/players-session-
    /// classes.md`'s `CGameStats`): kills, play time and the score [`Self::game_mode`] already
    /// tracks. Secrets are not modelled anywhere in this codebase yet (no secret entity or
    /// counter exists — `docs/re/chapter-restore-players.md` section 3.1's own
    /// `scs_asedSecretEntities` has nothing to read from here), so [`Stats::secrets`] is always
    /// `None`: a documented gap, not a guessed total.
    #[must_use]
    pub fn stats(&self) -> Stats {
        Stats {
            kills: self.kills,
            secrets: None,
            time: self.playing_time(),
            score: self.game_mode.score(),
        }
    }

    /// What the level's statistics screen shows now (T10-020b); `par_seconds` is the level's
    /// estimated time (0 without one).
    #[must_use]
    pub fn level_statistics(&self, par_seconds: u32) -> LevelStatistics {
        LevelStatistics {
            score: self.game_mode.score(),
            difficulty: self.game_mode.rules().difficulty(),
            kills: self.kills,
            kills_total: self.gameplay.kills_total(),
            secrets: self.gameplay.secrets_found(),
            secrets_total: u32::try_from(self.gameplay.secrets_total()).unwrap_or(u32::MAX),
            lives: self.game_mode.lives_left(),
            playing_seconds: self.playing_time().max(0.0) as u32,
            par_seconds,
            cheated: self.cheated,
        }
    }

    /// Every still-fading hitscan/explosion impact mark of this level (T09-039), for the caller to
    /// draw on top of the world; see [`crate::debug_viz::ImpactMarks::draw`].
    pub fn impact_marks(&self) -> &ImpactMarks {
        &self.impact_marks
    }

    /// Add an event the presentation worked out itself (T07-065: a puppet's wading step, which comes
    /// from the animation it draws) to those [`Self::take_combat_fx`] hands out.
    pub fn add_combat_fx(&mut self, event: CombatFx) {
        self.fx.push(event);
    }

    /// What happened in the fight since the last call, for the presentation to draw ([`crate::combat_fx`]):
    /// pellets that met a surface, flames that took hold, projectiles that burst and puppets that exploded as they
    /// died. Presentation only: taking them changes nothing in the game.
    pub fn take_combat_fx(&mut self) -> Vec<CombatFx> {
        self.gather_fx();
        self.fx.take()
    }

    /// Move what the projectiles and the world noted of the fight into the queue
    /// [`Self::take_combat_fx`] hands out (a co-op host does this every tick for its clients).
    pub(crate) fn gather_fx(&mut self) {
        for burst in self.projectiles.take_bursts() {
            self.fx.push(CombatFx::Burst(burst));
        }
        for death in self.gameplay.take_death_bursts() {
            self.fx.push(CombatFx::Death(death));
        }
        for sink in self.gameplay.take_corpse_sinks() {
            self.fx.push(CombatFx::CorpseSink(sink));
        }
        for water in self.gameplay.take_water_fx() {
            self.fx.push(CombatFx::PuppetWater(water));
        }
        for broke in self.gameplay.take_model_breaks() {
            self.fx.push(CombatFx::Broke(broke));
        }
        // T09-215: the tools that flew off the characters.
        for flung in self.gameplay.take_flung_tools() {
            self.fx.push(CombatFx::ToolFlew(flung));
        }
    }

    /// Whether the moment of grace of a player just booted or out of a ride shields him now:
    /// never while he rides (`IsInvulnerable` of the player's brain).
    fn spawn_protected(&self) -> bool {
        self.spawn_protection > 0.0 && self.riding().is_none()
    }

    /// The collision world of the level, for presentation that falls on it (T09-160's debris).
    #[must_use]
    pub fn collision_world(&self) -> &QueryWorld {
        &self.physics
    }

    /// Sets puppet `id` alight as a flamer's touch does (for tests and tools). `false` when there is no such puppet.
    pub fn ignite_puppet(&mut self, id: ss2_sim::EntityId) -> bool {
        let Some(puppet) = self.gameplay.puppet(id) else {
            return false;
        };
        let target = puppet.target_id();
        self.flames.ignite(target, Vec3::Y);
        true
    }

    /// The puppets burning right now (T09-015c's flames), for the presentation.
    #[must_use]
    pub fn burning_puppets(&self) -> Vec<BurningPuppet> {
        if self.replica.is_some() {
            return self.gameplay.replica_burning_puppets();
        }
        self.gameplay.burning_puppets(self.flames.burning())
    }

    /// Fire `weapon_index`'s shot (T09-035: `WeaponEvent::Fired`'s own `count`/`fire_power`,
    /// `crate::weapon_fire` module docs for the fire-power split) from the player's own eye
    /// ([`PlaySession::camera`]'s placement; [`Self::fire_weapon_shot_from`] is the one from the barrel), as [`PLAYER_TARGET`] with the "serious damage" power-up's own multiplier
    /// (T09-049, `crate::power_ups::damage_multiplier`; `1.0` while it is not active) and no
    /// collider of its own to exclude (the player is not a
    /// [`ss2_physics::query::DynamicCollider`] of this session's own collision world — there is
    /// nothing to exclude). A hitscan weapon casts its rays and damages whatever `targets` its
    /// pellets hit, plus (T09-001) every living puppet this session's own
    /// [`PlaySession::spawn_gameplay_entities`] spawned — `targets` is for a caller that tracks
    /// further damageables of its own; a dead puppet is destroyed (deferred) and its collider
    /// dropped before this call returns. A projectile weapon is added to
    /// [`PlaySession::projectiles`], stepped from the next [`PlaySession::update`] on.
    ///
    /// # Errors
    /// `weapon_index` is not a weapon [`crate::weapon_fire::fire_kind`] recognises, or its data
    /// cannot be loaded from `vfs`.
    pub fn fire_weapon_shot(
        &mut self,
        weapon_index: u16,
        fire_power: f32,
        count: u32,
        deathmatch: bool,
        vfs: &dyn Vfs,
        targets: &mut [&mut dyn DamageTarget],
    ) -> Result<FireOutcome, String> {
        self.fire_weapon_shot_from(
            weapon_index,
            fire_power,
            count,
            None,
            deathmatch,
            vfs,
            targets,
        )
    }

    /// Read what the shots of every weapon need, and the hand grenade's throw: behind the loading screen, not at the
    /// first shot of each (T03-109).
    pub fn read_shot_files(&mut self, vfs: &dyn Vfs) {
        self.shot_files = weapon_fire::ShotFiles::read_all(vfs, false);
    }

    /// Read the weapons' files anew at their next shots: they may have changed (T02-011b, developer mode).
    pub fn forget_shot_files(&mut self) {
        self.shot_files = Default::default();
    }

    /// [`Self::fire_weapon_shot`] with the weapon's muzzle given (T09-192): `muzzle` is where the barrel of the
    /// weapon in that hand is, from the eye in the view's own axes (x right, y up, -z ahead). Every shot of the
    /// weapon starts there: a projectile, the saw's cut and the beam ([`weapon_fire::muzzle_placement`]) and
    /// each hitscan pellet ([`weapon_fire::fire_weapon_from`], T09-212), so the two hands' shots leave from their own
    /// side. The aim is the view's either way, as in the original: the shots run parallel to the line of sight
    /// and do not converge on the crosshair (module docs of [`crate::weapon_fire`]).
    ///
    /// # Errors
    /// As [`Self::fire_weapon_shot`].
    #[allow(clippy::too_many_arguments)]
    pub fn fire_weapon_shot_from(
        &mut self,
        weapon_index: u16,
        fire_power: f32,
        count: u32,
        muzzle: Option<Vec3>,
        deathmatch: bool,
        vfs: &dyn Vfs,
        targets: &mut [&mut dyn DamageTarget],
    ) -> Result<FireOutcome, String> {
        // T09-222: behind the player, the eye turns to what the crosshair is on.
        let camera = self.aim_camera();
        // T09-118: the shot is a threat sound the puppets around hear.
        self.gameplay.emit_player_shot(camera.position);
        let eye = Placement {
            position: camera.position,
            orientation: camera.rotation,
            velocity: self.player_velocity(),
        };
        // The zoomed sniper shoots from the eye (`docs/re/hitscan-shot.md` section 3, point 5).
        let zoomed = weapon_index == crate::sniper_zoom::SNIPER
            && (self.zoom_fov_multiplier != 1.0 || self.zoom_damage_scale != 1.0);
        let muzzle = muzzle.filter(|_| !zoomed);
        // T09-049: the player's own outgoing-damage multiplier while "serious damage" is active
        // (`crate::power_ups::damage_multiplier`'s own single-player/deathmatch split).
        let damage_multiplier = if self.is_power_up_active(PowerUpIndex::Damage) {
            power_ups::damage_multiplier(deathmatch)
        } else {
            1.0
        };
        // T09-015: a zoomed sniper bullet does the file's zoomed damage, not the plain damage.
        let damage_multiplier = if weapon_index == crate::sniper_zoom::SNIPER {
            damage_multiplier * self.zoom_damage_scale
        } else {
            damage_multiplier
        };
        // T09-236: a shot of a weapon in the hands that may auto-aim bends towards the puppet the
        // view's auto-aim has chosen; the zoomed sniper shoots from the plain eye.
        let aim_at = (!zoomed && !deathmatch)
            .then(|| self.auto_aimed())
            .flatten()
            .map(|a| a.shoot_point);
        // T09-295: the colliders a pellet's thick ray may meet, those of the targets alone.
        // T08-042: inside `with_rewound_world` the targets stand where the shooter saw them.
        // T08-067: on a co-op client what the shot launches is its own predicted missile.
        let predicting = self.begin_predicted_shot().is_some();
        // T09-785: the enemies' rockets and the like can be shot out of the air.
        let mut missiles = self.projectiles.shootable(PLAYER_TARGET);
        // T09-786: a remote player's shot meets them where he saw them.
        self.lag_history.missiles_as_seen(&mut missiles);
        let ids: std::collections::BTreeSet<_> = (self.gameplay.damage_targets_mut().iter())
            .map(|t| t.collider_id())
            .chain(targets.iter().map(|t| t.collider_id()))
            .chain(missiles.iter().map(DamageTarget::collider_id))
            .collect();
        let bodies = self.shot_world(&ids, crate::shot_down::colliders(&missiles));
        // T09-001: the session's own puppets are always in the fight, on top of whatever
        // `targets` the caller tracks itself (disjoint fields of `self`, borrowed separately so
        // this does not conflict with `&self.physics`/`&mut self.projectiles` below).
        let mut all_targets = self.gameplay.damage_targets_mut();
        for t in targets.iter_mut() {
            all_targets.push(&mut **t);
        }
        let sight = crate::shot_down::WithMissiles::new(&self.physics, &missiles);
        all_targets.extend(missiles.iter_mut().map(|m| m as &mut dyn DamageTarget));
        let fired = weapon_fire::fire_weapon_aimed(
            weapon_index,
            fire_power,
            count,
            eye,
            muzzle,
            aim_at,
            PLAYER_TARGET,
            None,
            damage_multiplier,
            deathmatch,
            &mut self.scatter_rng,
            vfs,
            &mut self.shot_files,
            &sight,
            &bodies,
            &mut self.projectiles,
            &mut all_targets,
        );
        drop(all_targets);
        self.projectiles.wound(&missiles);
        if predicting {
            self.end_predicted_shot(fired.as_ref().is_ok_and(|o| !o.spawned.is_empty()));
        }
        let outcome = fired?;
        // T08-093: the shooter's own machine shows what follows by itself.
        let seat = Some(self.active.0);
        self.fx.set_seat(seat);
        // T09-015h: everything the beam met, and its miss effect when that is nothing.
        for tick in &outcome.beams {
            for hit in &tick.hits {
                self.touched(weapon_contact::BEAM_EVENT, hit.touched(tick.direction));
            }
            if let (Some(point), Some(effect)) = (tick.miss_point(), &tick.miss_effect) {
                let event = EffectEvent {
                    effect: effect.clone(),
                    position: point,
                    rotation: tick.miss_rotation(),
                    stretch: 1.0,
                };
                self.gameplay.queue_effect(event, seat);
            }
        }
        // T09-015g: what the saw's middle ray met, for the effect and the sound of its surface
        // (while the colliders are still those the cut saw).
        for hit in outcome.cuts.iter().filter_map(SawCut::middle) {
            self.touched(weapon_contact::SAW_EVENT, hit.touched());
        }
        // T04-054: what the pellets met, while the colliders are still those the shot saw.
        combat_fx::hitscan_impacts(
            &outcome.hitscan,
            &self.physics,
            &self.gameplay,
            &mut self.fx,
        );
        // T09-014: and the tracers they leave.
        combat_fx::hitscan_trails(weapon_index, &outcome.hitscan, &mut self.fx);
        self.fx.set_seat(None);
        // T09-050: credit each hitscan/projectile-launch kill's own `GetKillScore` *before*
        // `sync_deaths` destroys the puppet below (`Self::update`'s own module comment, same
        // reason: `kill_score_of` needs the puppet still here).
        for kill in &outcome.kills {
            let score = self.scored(self.gameplay.kill_score_of(kill.victim));
            self.game_mode.add_score(score);
            self.credit_seat(self.active.0, score);
        }
        if self.settle_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
        // T08-023b: friendly fire on, a pellet that met another player's body hurts him.
        self.hurt_seats_with_pellets(&outcome);
        // T09-039: a fading mark at every hitscan pellet's own end point — the hit point, or the
        // ray's full range when nothing was hit (`crate::hitscan::HitscanHit::point` docs); marking
        // a miss's own end point too is a simplification (module docs), not a limitation of the
        // marker itself.
        for hit in &outcome.hitscan {
            self.impact_marks.record(hit.point);
        }
        // T09-015h: a mark where each thing the beam met was met.
        for hit in outcome.beams.iter().flat_map(|b| &b.hits) {
            self.impact_marks.record(hit.point);
        }
        // T09-015g: each cut shakes the view.
        for cut in &outcome.cuts {
            self.saw_shake.note(cut);
            if let Some(hit) = cut.middle() {
                self.impact_marks.record(hit.point);
            }
        }
        Ok(outcome)
    }
}

/// How far along the ray from `from` towards the unit vector `along` it enters `target` (0 when
/// it starts inside); `None` when it misses.
fn ray_into_box(from: Vec3, along: Vec3, target: Aabb) -> Option<f32> {
    let (mut near, mut far) = (0.0f32, f32::INFINITY);
    for axis in 0..3 {
        if along[axis].abs() < 1.0e-6 {
            if from[axis] < target.min[axis] || from[axis] > target.max[axis] {
                return None;
            }
            continue;
        }
        let a = (target.min[axis] - from[axis]) / along[axis];
        let b = (target.max[axis] - from[axis]) / along[axis];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far).then_some(near)
}

#[path = "coop_replication.rs"]
pub mod coop_replication;

#[path = "coop_predict.rs"]
pub mod coop_predict;

#[path = "coop_debug.rs"]
pub mod coop_debug;

#[path = "play_checkpoint.rs"]
mod checkpoint;
#[path = "play_sizes.rs"]
mod sizes;

#[path = "play_seats.rs"]
mod seats;
pub use seats::{DeathCause, PlayerInfo, PlayerStats};

#[path = "play_save.rs"]
mod save;
pub use save::{FrozenState, ReadState, StateError};

#[path = "play_grenade.rs"]
mod grenade;

#[path = "play_rides.rs"]
mod rides;

#[path = "play_scenery.rs"]
mod scenery;
#[path = "play_third_person.rs"]
mod third_person_view;

#[path = "play_auto_aim.rs"]
mod auto_aim;
#[path = "play_blows.rs"]
mod blows;
#[path = "play_cheats.rs"]
mod cheats;
#[path = "play_death.rs"]
mod death;
#[path = "play_health_bars.rs"]
mod health_bars;
pub use death::DEATH_VIEW_SECONDS;
#[path = "play_bodies.rs"]
mod bodies;
pub use scenery::{add_destruction_substitutes, register_destruction};

/// How far inside or outside the box round a usable object's drawn model a hit may be and still be the object's own
/// hull and not something standing in front of it ([`PlaySession::nothing_between`]).
const USE_SIGHT_SLACK: f32 = 0.25;

/// The use reach's share of the distance between the camera and the eyes while the view is behind
/// the player ([`PlaySession::usage_reach`]).
const THIRD_PERSON_REACH_FACTOR: f32 = 1.25;

/// What the player is told the use key would do ([`PlaySession::use_prompt`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsePrompt {
    /// Get into a ride; one that is `tilted` too far to get into is righted instead (T09-245).
    Ride {
        /// The key rights it.
        tilted: bool,
    },
    /// Take a prop.
    Take,
    /// Use a thing.
    Use,
    /// Nothing: the door is locked.
    Locked,
}

/// What the use key works on in the player's view ([`PlaySession::use_object`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InView {
    /// A prop to take.
    Take(ss2_sim::EntityId),
    /// Something usage is on for.
    Use(ss2_sim::EntityId),
}

#[cfg(test)]
#[path = "play_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "play_states_tests.rs"]
mod states_tests;

#[cfg(test)]
#[path = "play_swing_tests.rs"]
mod swing_tests;
