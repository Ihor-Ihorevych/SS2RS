//! Turns T09-033's `WeaponEvent::Fired { count, fire_power }` into real hitscan rays
//! ([`crate::hitscan`]) or projectile launches ([`crate::projectile`]) (roadmap T09-035, half (c)
//! of the original `XL` T09-005): [`fire_kind`] says which of the two `weapon_index` is, and
//! [`fire_weapon`] loads that weapon's own data and casts/spawns `count` shots' worth.
//!
//! **Scope.** The six hitscan weapons [`crate::hitscan_data`] loads (the Colt, the Uzi, the minigun,
//! the auto shotgun, the double shotgun, the sniper) and the seven projectile weapons
//! [`crate::projectile_data`] loads (the zap gun, the rocket launcher, the grenade launcher, the
//! plasma rifle, the Klodovik gun, the cannon, the flamer, T09-015), the circular saw's cut
//! ([`crate::circular_saw`]), the beam gun's damage tick ([`crate::beam_gun`]), plus the
//! Serious Bomb, which launches nothing ([`FireKind::SeriousBomb`]). For an index that is not a
//! player weapon [`fire_kind`] returns `None`.
//!
//! ## The placement
//!
//! [`Placement`] is where a shot starts and which way it points
//! (`docs/re/hitscan-shot.md` section 3; `docs/re/projectile-launch.md` section 2.2 says a
//! projectile uses the very same placement). **Simplified by design**: this module takes whatever
//! [`Placement`] the caller gives it — typically the player's own eye, with no muzzle-attachment
//! offset, no walk-bob/view-damping sway (`docs/re/weapon-view.md` section 3, a rendering
//! concern) and no auto-aim of its own ([`fire_weapon_aimed`] has it, T09-236). Because of that, neither the
//! muzzle-behind-a-wall test of `docs/re/hitscan-shot.md` section 5.1 point 2 nor the one of
//! `docs/re/projectile-launch.md` section 2.3 has anything to test against (eye and muzzle
//! coincide here) and neither is implemented — see [`crate::hitscan`]'s own module docs for the
//! first; the second would only ever move a projectile's spawn point by the distance between a
//! muzzle and the eye, which this module's own placement does not have.
//!
//! **A shot from the barrel** (T09-192, T09-212): a caller that knows where the weapon's barrel is can give
//! [`fire_weapon_from`] the muzzle's offset from the eye. Every shot of the weapon then starts there and keeps
//! the view's direction, as the original's `GetShootingPlacement` does (it takes the barrel attachment's
//! position and the owner's view orientation, so the rays run parallel to the line of sight and do **not**
//! converge on the crosshair; only an auto-aimed target bends the direction, T09-236: [`fire_weapon_aimed`]). A projectile, the saw's cut and the beam start at [`muzzle_placement`]; a hitscan pellet at the
//! muzzle itself. The wall test (`docs/re/hitscan-shot.md` section 5.1 point 2, `docs/re/projectile-launch.md`
//! section 2.3) is there, against the static world: when the line from the eye to the muzzle meets a wall,
//! a projectile, the saw and the beam start half a metre in front of it, and every pellet **hits that wall
//! point** and casts nothing else ([`crate::hitscan::wall_hits`]).
//!
//! ## The fire-power split (`docs/re/projectile-launch.md` section 1's table)
//!
//! `WeaponEvent::Fired`'s own `fire_power` is [`crate::weapon_state::WeaponMachine`]'s own charge
//! (0 for a non-charging weapon; the built-up charge, 0 to 1, for the grenade launcher and the
//! cannon; 0 or 1 for the zap gun, whose power is discrete). The spec splits that one
//! number two ways, and this module follows it exactly (`projectile_fire_power`,
//! `launch_velocity_for`, both private below):
//!
//! - the **projectile's own** `fire_power` (what lerps its damage/hot-spot/fall-off pairs) is
//!   **0 for every weapon in scope except the cannon**, which passes its charge through
//!   unchanged (invariant 1: "every projectile weapon passes fire power 0 except the cannon …
//!   and the zap gun");
//! - the **launch velocity** passed to [`crate::projectile::ProjectileSpawn::launch_velocity`] is
//!   `None` (the file's own `bp_fFlyingSpeed`) for the rocket launcher and the plasma rifle
//!   (`docs/re/projectile_data::load_launch_velocity` gives `(0.0, 0.0)` for both), and
//!   `Some(min + (max - min) * charge)` for the grenade launcher and the cannon (section 4).

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::ballistics::ray_hit;
use ss2_physics::query::{ColliderId, Hit, QueryFilter, QueryWorld, SpatialQuery};
use ss2_vfs::Vfs;

use crate::beam_gun::{self, BEAM_GUN, BeamParams, BeamTick};
use crate::circular_saw::{self, CIRCULAR_SAW, SawCut, SawParams};
use crate::damage::{Dealer, KillCredit};
use crate::hand_grenade::HandGrenade;
use crate::hitscan::{HitscanHit, ScatterClass, ScatterRng, fire_hitscan, strike_wall, wall_hits};
use crate::hitscan_data::load_hitscan_for_weapon;
use crate::projectile::{
    DamageTarget, DamageType, ProjectileClass, ProjectileId, ProjectileSpawn, ProjectileWorld,
    TargetId,
};
use crate::projectile_data::{load_launch_velocity, load_projectile_for_weapon};

/// The rocket launcher, grenade launcher, plasma rifle and cannon's own `WeaponIndex`
/// (`crate::weapon_data::WEAPON_STEMS`), as already scoped by [`crate::projectile_data`].
const ZAP_GUN: u16 = 1;
const ROCKET_LAUNCHER: u16 = 6;
const GRENADE_LAUNCHER: u16 = 7;
const PLASMA_RIFLE: u16 = 8;
const KLODOVIK_GUN: u16 = 9;
const CANNON: u16 = 10;
/// The Serious Bomb: no shot at all, a fuse and then a world-wide effect (module docs).
pub const SERIOUS_BOMB: u16 = 11;
const FLAMER: u16 = 16;

/// Where a shot starts and which way it points (module docs: the caller's own placement,
/// typically the player's eye).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Where the shot (or the muzzle, for a more detailed caller) is.
    pub position: Vec3,
    /// Which way it points; only the rotation matters (`Vec3::NEG_Z` rotated by this is the aim
    /// direction, this engine's own forward convention, `ss2_core::math` module docs).
    pub orientation: Quat,
    /// How fast the shooter is moving: added to the launch speed of a projectile whose file says
    /// `bp_bAddShooterVelocity` (the Klodovik gun and the flamer, `docs/re/projectile-launch.md`
    /// section 2.1).
    pub velocity: Vec3,
}

/// How far in front of a wall a projectile starts when its muzzle is behind the wall.
const WALL_GIVE: f32 = 0.5;

/// What the line from the eye to the muzzle (`offset` from the eye in the view's own axes) first meets, the static
/// world or a moving body (a door, a prop, a puppet: `samIsShootingFromWall` casts a bullet's ray), and the unit
/// direction to it. `None` when the muzzle is in the open (or on the eye). `exclude` is the shooter's own collider.
fn muzzle_wall(
    eye: Placement,
    offset: Vec3,
    world: &dyn SpatialQuery,
    exclude: Option<ColliderId>,
    bodies: bool,
) -> Option<(Hit, Vec3)> {
    let length = offset.length();
    if !offset.is_finite() || length < 1.0e-4 {
        return None;
    }
    let along = eye.orientation * offset / length;
    let filter = QueryFilter {
        exclude,
        dynamics: bodies,
        front_only: true,
        ..QueryFilter::default()
    };
    ray_hit(world, eye.position, along, length, &filter).map(|hit| (hit, along))
}

/// Where a projectile (or the saw's cut, or the beam) leaves from: the muzzle, `offset` from the eye in the view's
/// own axes (x right, y up, z towards the viewer, as the first-person model is placed), looking where the eye looks
/// (T09-192; the original's `GetShootingPlacement`, `docs/re/projectile-launch.md` section 2.2 and its wall test,
/// section 2.3).
///
/// When the line from the eye to the muzzle meets something, the muzzle is behind it (a corner, a closed door, an
/// enemy up close): the shot starts half a metre in front of it, towards the eye, and never behind the eye. What
/// was met is told with the placement ([`muzzle_placement_walled`]).
#[must_use]
pub fn muzzle_placement(eye: Placement, offset: Vec3, world: &dyn SpatialQuery) -> Placement {
    muzzle_placement_walled(eye, offset, world, None).0
}

/// [`muzzle_placement`] and what the muzzle was behind, `exclude` being the shooter's own collider. A projectile launched from behind a wall is told
/// it hit something at once, and a projectile that has been told so does not fly: it ends where it was made, half a
/// metre in front of the wall ([`crate::projectile::ProjectileWorld::hit_at_once`]; `docs/re/projectile-launch.md`
/// section 2.3's open question T01-222 is answered by the projectile's boot, which ends one that has an immediate hit
/// unless it pierces; read in the decompiled class, medium).
#[must_use]
pub fn muzzle_placement_walled(
    eye: Placement,
    offset: Vec3,
    world: &dyn SpatialQuery,
    exclude: Option<ColliderId>,
) -> (Placement, Option<Hit>) {
    placement_walled(eye, offset, world, exclude, true)
}

/// [`muzzle_placement_walled`], looking at moving bodies only when `bodies`: the saw's class does no such test of
/// its own, so its cut keeps to the level (T09-819).
fn placement_walled(
    eye: Placement,
    offset: Vec3,
    world: &dyn SpatialQuery,
    exclude: Option<ColliderId>,
    bodies: bool,
) -> (Placement, Option<Hit>) {
    if !offset.is_finite() || offset.length() < 1.0e-4 {
        return (eye, None);
    }
    let (position, walled) = match muzzle_wall(eye, offset, world, exclude, bodies) {
        Some((hit, along)) => (
            eye.position + along * (hit.distance - WALL_GIVE).max(0.0),
            Some(hit),
        ),
        None => (eye.position + eye.orientation * offset, None),
    };
    (Placement { position, ..eye }, walled)
}

/// Which of the two ways `weapon_index` fires; `None` for a weapon neither loader covers yet
/// (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FireKind {
    /// [`crate::hitscan_data::load_hitscan_for_weapon`] + [`crate::hitscan::fire_hitscan`].
    Hitscan,
    /// [`crate::projectile_data::load_projectile_for_weapon`] +
    /// [`crate::projectile::ProjectileWorld::spawn`].
    Projectile,
    /// The Serious Bomb: paying for the shot starts a fuse; nothing is launched
    /// ([`fire_weapon`] returns an empty outcome, the fuse and the blast are
    /// [`crate::play::PlaySession`]'s).
    SeriousBomb,
    /// The circular saw: every shot is one cut of the volume in front
    /// ([`crate::circular_saw::cut`]).
    CircularSaw,
    /// The beam gun: every shot is one damage tick of the beam ([`crate::beam_gun::tick`]).
    Beam,
}

/// Which of the two ways `weapon_index` fires (module docs' own scope).
#[must_use]
pub fn fire_kind(weapon_index: u16) -> Option<FireKind> {
    match weapon_index {
        12 | 4 | 5 | 2 | 3 | 13 => Some(FireKind::Hitscan),
        ZAP_GUN | ROCKET_LAUNCHER | GRENADE_LAUNCHER | PLASMA_RIFLE | KLODOVIK_GUN | CANNON
        | FLAMER => Some(FireKind::Projectile),
        SERIOUS_BOMB => Some(FireKind::SeriousBomb),
        CIRCULAR_SAW => Some(FireKind::CircularSaw),
        BEAM_GUN => Some(FireKind::Beam),
        _ => None,
    }
}

/// `min + (max - min) * power`, `power` clamped to `0..=1`
/// (`docs/re/projectile-launch.md` section 4's own formula, restated here rather than reusing
/// [`crate::projectile::Pair::lerp`] — that type's `at_zero`/`at_one` naming is the projectile
/// file's own damage pairs, not a weapon's launch-velocity members).
#[must_use]
pub fn launch_velocity_lerp(min: f32, max: f32, power: f32) -> f32 {
    min + (max - min) * power.clamp(0.0, 1.0)
}

/// The fire power actually given to the projectile's own damage pairs (module docs' own
/// fire-power split): 0 for every weapon in scope except the cannon.
fn projectile_fire_power(weapon_index: u16, charge: f32) -> f32 {
    // The zap gun's own power is discrete (0 or 1, `WeaponMachine` already applied the rule) and
    // reaches the projectile unchanged.
    if weapon_index == CANNON || weapon_index == ZAP_GUN {
        charge.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The launch velocity to pass to [`crate::projectile::ProjectileSpawn::launch_velocity`]: `None`
/// when both members of [`load_launch_velocity`]'s pair are 0 (invariant 1: every weapon but the
/// three charging ones), `Some(lerp(min, max, charge))` otherwise.
fn resolve_launch_velocity(min: f32, max: f32, charge: f32) -> Option<f32> {
    if min == 0.0 && max == 0.0 {
        None
    } else {
        Some(launch_velocity_lerp(min, max, charge))
    }
}

/// What one [`fire_weapon`] call did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FireOutcome {
    /// Every pellet of every hitscan shot fired this call (empty for a projectile weapon).
    pub hitscan: Vec<HitscanHit>,
    /// The id of every projectile spawned this call (empty for a hitscan weapon).
    pub spawned: Vec<ProjectileId>,
    /// Every cut of the circular saw this call made (empty for every other weapon).
    pub cuts: Vec<SawCut>,
    /// Every damage tick of the beam gun this call made (empty for every other weapon).
    pub beams: Vec<BeamTick>,
    /// Every puppet a hitscan pellet of this call killed (T09-003; always empty for a projectile
    /// weapon — a projectile's own kills, if any, only happen later, when
    /// [`crate::projectile::ProjectileWorld::step`]/[`crate::projectile::apply_explosion`]
    /// actually detonates it).
    pub kills: Vec<KillCredit>,
    /// What one hitscan pellet of this call does to what it hits, and its kind (T08-023b: a
    /// pellet that meets another player's body, with friendly fire on); `None` for any other
    /// weapon.
    pub pellet_damage: Option<(f32, DamageType)>,
}

/// Fire `count` shots of `weapon_index` at `fire_power` (`WeaponEvent::Fired`'s own fields,
/// module docs' fire-power split) from `placement`, into `world`/`projectiles`, damaging whatever
/// `targets` the shot's own collider resolves to.
///
/// `owner`/`owner_exclude` are the shooter's own [`TargetId`]/[`ColliderId`] (the latter excluded
/// from every hitscan ray and the wall test a fuller implementation would run);
/// `damage_multiplier` is the owner's own serious-damage multiplier
/// (`docs/re/hitscan-shot.md` section 5.3; already resolved by the caller, like
/// [`crate::projectile::ProjectileSpawn::damage_multiplier`]). `rng` supplies every hitscan
/// pellet's own scatter pair, in order (ignored for a projectile weapon).
///
/// # Errors
/// `weapon_index` is not a weapon [`fire_kind`] recognises, or its data cannot be loaded from
/// `vfs` (a missing or unreadable `.ep` file).
#[allow(clippy::too_many_arguments)]
pub fn fire_weapon(
    weapon_index: u16,
    fire_power: f32,
    count: u32,
    placement: Placement,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    deathmatch: bool,
    rng: &mut dyn ScatterRng,
    vfs: &dyn Vfs,
    world: &dyn SpatialQuery,
    projectiles: &mut ProjectileWorld,
    targets: &mut [&mut dyn DamageTarget],
) -> Result<FireOutcome, String> {
    fire_weapon_from(
        weapon_index,
        fire_power,
        count,
        placement,
        None,
        owner,
        owner_exclude,
        damage_multiplier,
        deathmatch,
        rng,
        vfs,
        world,
        projectiles,
        targets,
    )
}

/// [`fire_weapon`] with the weapon's barrel given (T09-212): `eye` is where the shooter looks from, `muzzle` where
/// the barrel is, as an offset from the eye in the view's own axes (module docs, "A shot from the barrel").
/// `None` fires from the eye, as [`fire_weapon`] does.
///
/// # Errors
/// As [`fire_weapon`].
#[allow(clippy::too_many_arguments)]
pub fn fire_weapon_from(
    weapon_index: u16,
    fire_power: f32,
    count: u32,
    eye: Placement,
    muzzle: Option<Vec3>,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    deathmatch: bool,
    rng: &mut dyn ScatterRng,
    vfs: &dyn Vfs,
    world: &dyn SpatialQuery,
    projectiles: &mut ProjectileWorld,
    targets: &mut [&mut dyn DamageTarget],
) -> Result<FireOutcome, String> {
    fire_weapon_aimed(
        weapon_index,
        fire_power,
        count,
        eye,
        muzzle,
        None,
        owner,
        owner_exclude,
        damage_multiplier,
        deathmatch,
        rng,
        vfs,
        &mut ShotFiles::default(),
        world,
        &QueryWorld::new(),
        projectiles,
        targets,
    )
}

/// What the shots read from the weapons' files, kept from the first shot of each weapon on: a file was opened, unpacked
/// and parsed anew for every bullet of a minigun, twice for a rocket (T03-104). What could not be read is not kept.
#[derive(Clone, Debug, Default)]
pub struct ShotFiles {
    /// By weapon index, and whether for deathmatch.
    hitscan: BTreeMap<(u16, bool), ScatterClass>,
    /// Each missile, with the speed it is launched at (`load_launch_velocity`).
    missiles: BTreeMap<(u16, bool), (ProjectileClass, (f32, f32))>,
    beam: BTreeMap<bool, BeamParams>,
    saw: BTreeMap<bool, SawParams>,
    /// What the player throws by hand.
    pub(crate) grenade: Option<HandGrenade>,
}

impl ShotFiles {
    /// Every weapon's, and the hand grenade's: for the loading screen, so that no first shot reads a file (T03-109).
    /// What cannot be read is left to its first shot, which says so.
    pub fn read_all(vfs: &dyn Vfs, deathmatch: bool) -> Self {
        let mut files = Self {
            grenade: HandGrenade::load_for(vfs, deathmatch).ok(),
            ..Self::default()
        };
        for weapon in crate::weapon_data::player_weapon_indices() {
            // An error is the shot's to say.
            let _ = files.read(vfs, weapon, deathmatch);
        }
        files
    }

    fn read(&mut self, vfs: &dyn Vfs, weapon: u16, deathmatch: bool) -> Result<(), String> {
        match fire_kind(weapon) {
            Some(FireKind::Hitscan) => {
                self.hitscan(vfs, weapon, deathmatch)?;
            }
            Some(FireKind::Projectile) => {
                self.missile(vfs, weapon, deathmatch)?;
            }
            Some(FireKind::Beam) => {
                self.beam(vfs, deathmatch)?;
            }
            Some(FireKind::CircularSaw) => {
                self.saw(vfs, deathmatch)?;
            }
            Some(FireKind::SeriousBomb) | None => {}
        }
        Ok(())
    }

    fn hitscan(&mut self, vfs: &dyn Vfs, weapon: u16, dm: bool) -> Result<&ScatterClass, String> {
        kept_or_read(&mut self.hitscan, (weapon, dm), || {
            load_hitscan_for_weapon(vfs, weapon, dm)
        })
    }

    fn missile(
        &mut self,
        vfs: &dyn Vfs,
        weapon: u16,
        deathmatch: bool,
    ) -> Result<&(ProjectileClass, (f32, f32)), String> {
        kept_or_read(&mut self.missiles, (weapon, deathmatch), || {
            let class = load_projectile_for_weapon(vfs, weapon, deathmatch)?;
            let speed = load_launch_velocity(vfs, weapon, deathmatch)?;
            Ok((class, speed))
        })
    }

    fn beam(&mut self, vfs: &dyn Vfs, deathmatch: bool) -> Result<&BeamParams, String> {
        kept_or_read(&mut self.beam, deathmatch, || {
            beam_gun::load_beam_params(vfs, deathmatch)
        })
    }

    fn saw(&mut self, vfs: &dyn Vfs, deathmatch: bool) -> Result<&SawParams, String> {
        kept_or_read(&mut self.saw, deathmatch, || {
            circular_saw::load_saw_params(vfs, deathmatch)
        })
    }
}

/// What `kept` has for `key`, or what `read` reads, kept from now on.
fn kept_or_read<K: Ord, V>(
    kept: &mut BTreeMap<K, V>,
    key: K,
    read: impl FnOnce() -> Result<V, String>,
) -> Result<&V, String> {
    use std::collections::btree_map::Entry;
    Ok(match kept.entry(key) {
        Entry::Occupied(there) => there.into_mut(),
        Entry::Vacant(free) => free.insert(read()?),
    })
}

/// [`fire_weapon_from`] with the point the shot is auto-aimed at (T09-236, [`crate::auto_aim`]): when
/// `aim_at` is given, every shot keeps the place it starts from (the muzzle) and points from there at
/// the point, with heading and pitch only (`GetShootingPlacement`). The wall test of a muzzle behind a
/// wall is not bent: it casts nothing else. `bodies` holds the colliders of the `targets` alone, for
/// the thick part of a hitscan pellet's ray ([`fire_hitscan`]); [`fire_weapon_from`] gives none. `files` is what
/// earlier shots read from `vfs`.
///
/// # Errors
/// As [`fire_weapon`].
#[allow(clippy::too_many_arguments)]
pub fn fire_weapon_aimed(
    weapon_index: u16,
    fire_power: f32,
    count: u32,
    eye: Placement,
    muzzle: Option<Vec3>,
    aim_at: Option<Vec3>,
    owner: TargetId,
    owner_exclude: Option<ColliderId>,
    damage_multiplier: f32,
    deathmatch: bool,
    rng: &mut dyn ScatterRng,
    vfs: &dyn Vfs,
    files: &mut ShotFiles,
    world: &dyn SpatialQuery,
    bodies: &dyn SpatialQuery,
    projectiles: &mut ProjectileWorld,
    targets: &mut [&mut dyn DamageTarget],
) -> Result<FireOutcome, String> {
    let shots = count.max(1);
    let kind = fire_kind(weapon_index);
    // The start of the shot. A hitscan pellet starts at the muzzle itself, the rest at the muzzle pushed in front
    // of a wall it may be behind.
    let (placement, behind_wall) = match (muzzle, kind) {
        (Some(offset), Some(FireKind::Hitscan)) => (
            Placement {
                position: eye.position + eye.orientation * offset,
                ..eye
            },
            None,
        ),
        (Some(offset), kind) => placement_walled(
            eye,
            offset,
            world,
            owner_exclude,
            kind != Some(FireKind::CircularSaw),
        ),
        (None, _) => (eye, None),
    };
    // T09-236: the direction becomes the one from the start of the shot to the auto-aimed point.
    let placement = match aim_at {
        Some(point) => Placement {
            orientation: crate::auto_aim::look_at(placement.position, point, placement.orientation),
            ..placement
        },
        None => placement,
    };
    // The wall test of a hitscan shot: the line from the eye to the muzzle meets something.
    let wall = match (muzzle, kind) {
        (Some(offset), Some(FireKind::Hitscan)) => {
            muzzle_wall(eye, offset, world, owner_exclude, true)
        }
        _ => None,
    };
    match kind {
        Some(FireKind::Hitscan) => {
            let class = files.hitscan(vfs, weapon_index, deathmatch)?;
            let mut hitscan = Vec::new();
            for _ in 0..shots {
                if let Some((met, along)) = wall {
                    let mut pellets = wall_hits(class, eye.position, along, met.distance);
                    strike_wall(class, &mut pellets, met, owner, damage_multiplier, targets);
                    hitscan.extend(pellets);
                    continue;
                }
                hitscan.extend(fire_hitscan(
                    class,
                    placement.position,
                    placement.orientation,
                    owner,
                    owner_exclude,
                    damage_multiplier,
                    rng,
                    world,
                    bodies,
                    targets,
                ));
            }
            // T09-003: every pellet that killed its own target, as kill credit for the score work
            // (T09-050) — `hit.target` is only `None` for a pellet that hit nothing a
            // `DamageTarget` owns, which `killed` is already `false` for.
            let kills = hitscan
                .iter()
                .filter(|h| h.killed)
                .filter_map(|h| h.target)
                .map(|victim| KillCredit {
                    victim,
                    dealer: Dealer::Puppet(owner),
                    damage_type: class.damage_type,
                })
                .collect();
            Ok(FireOutcome {
                hitscan,
                kills,
                pellet_damage: Some((
                    (class.damage * damage_multiplier).trunc(),
                    class.damage_type,
                )),
                ..FireOutcome::default()
            })
        }
        Some(FireKind::Projectile) => {
            let &(class, (min, max)) = files.missile(vfs, weapon_index, deathmatch)?;
            let launch_velocity = resolve_launch_velocity(min, max, fire_power);
            let direction = placement.orientation * Vec3::NEG_Z;
            let mut spawned = Vec::new();
            for _ in 0..shots {
                let id = projectiles.spawn(ProjectileSpawn {
                    class,
                    position: placement.position,
                    direction,
                    launch_velocity,
                    // Only a class with `bp_bAddShooterVelocity` (the Klodovik gun, the flamer)
                    // uses it (`docs/re/projectile-launch.md` section 2.1).
                    shooter_velocity: placement.velocity,
                    fire_power: projectile_fire_power(weapon_index, fire_power),
                    owner,
                    damage_multiplier,
                    // A homing class (plasma rifle, Klodovik gun, zap gun) finds its own target
                    // once in flight (`crate::projectile` module docs).
                    homing_target: None,
                    max_bounces: u32::MAX,
                });
                // A muzzle behind something: the projectile has hit it already.
                if let Some(met) = behind_wall {
                    match targets.iter().find(|t| crate::projectile::met(&***t, &met)) {
                        // A piercing one is not ended by a puppet: it flies on and meets it.
                        Some(t) if t.is_puppet() && projectiles.pierces_at_all(id) => {}
                        Some(t) => projectiles.hit_at_once_on(id, t.target_id()),
                        None => projectiles.hit_at_once(id),
                    }
                }
                spawned.push(id);
            }
            Ok(FireOutcome {
                spawned,
                ..FireOutcome::default()
            })
        }
        Some(FireKind::SeriousBomb) => Ok(FireOutcome::default()),
        Some(FireKind::Beam) => {
            let params = files.beam(vfs, deathmatch)?;
            let beams: Vec<BeamTick> = (0..shots)
                .map(|_| {
                    beam_gun::tick(
                        params,
                        placement,
                        owner,
                        owner_exclude,
                        damage_multiplier,
                        world,
                        targets,
                    )
                })
                .collect();
            let kills = beams
                .iter()
                .flat_map(|b| &b.hits)
                .filter(|h| h.killed)
                .filter_map(|h| h.target)
                .map(|victim| KillCredit {
                    victim,
                    dealer: Dealer::Puppet(owner),
                    damage_type: DamageType::Plasma,
                })
                .collect();
            Ok(FireOutcome {
                beams,
                kills,
                ..FireOutcome::default()
            })
        }
        Some(FireKind::CircularSaw) => {
            let params = files.saw(vfs, deathmatch)?;
            let cuts: Vec<SawCut> = (0..shots)
                .map(|_| {
                    circular_saw::cut(
                        params,
                        placement,
                        owner,
                        owner_exclude,
                        damage_multiplier,
                        world,
                        targets,
                    )
                })
                .collect();
            let kills = cuts
                .iter()
                .flat_map(|c| &c.hits)
                .filter(|h| h.killed)
                .filter_map(|h| h.target)
                .map(|victim| KillCredit {
                    victim,
                    dealer: Dealer::Puppet(owner),
                    damage_type: DamageType::Cutting,
                })
                .collect();
            Ok(FireOutcome {
                cuts,
                kills,
                ..FireOutcome::default()
            })
        }
        None => Err(format!(
            "weapon index {weapon_index} is not fired by this module"
        )),
    }
}

#[cfg(test)]
#[path = "weapon_fire_tests.rs"]
mod tests;
