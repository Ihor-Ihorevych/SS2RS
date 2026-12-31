//! T08-165: a team has a craft for each of its players.
//!
//! The levels of the original put one rolling ball or hovercraft where the level goes on in one, whoever plays: the
//! others of a team ride along on nothing. Its spawner has rules for more (in `1_4` a ball and a hovercraft for each
//! player, thrown out in a ring), but the check for a multiplier comes before them and answers "one" for every
//! spawner of that kind, so they are never reached.
//!
//! **Ours, not the original's:** once the craft the level made stands still, a copy of it is put beside it for each
//! further player, also for one who comes in later, while the level's own one is there. What the level's script hears
//! and orders stays about its own one: a copy's full seats count as the level's when that has not said so yet, `DropDead`
//! goes to the copies too, and a copy is not counted by the spawner.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};
use ss2_sim::EntityId;

use super::GameplayWorld;
use super::rides_glue::floor_under;
use super::spawners::SpawnerKind;
use crate::rides::RideKind;

/// How long the level's own craft must have been there before the copies are made, seconds: it falls to the floor first,
/// and a script may put somebody into it.
const SETTLE: f32 = 0.75;
/// How long a copy that found no room waits for the next look, seconds.
const NO_ROOM: f32 = 1.0;
/// The smallest body a craft is taken for, metres.
const SMALLEST_BODY: f32 = 0.8;
/// Free space between two craft, metres.
const GAP: f32 = 0.6;
/// How far from the level's own place the copies may stand: rings of places, one craft's width apart.
const RINGS: usize = 4;
/// How much higher or lower than the level's own place the floor of a copy may be, metres.
const STEP: f32 = 1.5;
/// How far down the floor is looked for, metres.
const REACH: f32 = 8.0;

/// The craft of a team, kept by the one the level made.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct TeamCraft {
    /// Where the level's own one came to rest, the way it faced: the copies stand round it.
    home: Option<([f32; 3], [f32; 4])>,
    /// Seconds until the next look.
    wait: f32,
    /// The copies made so far, gone ones too: a wreck is not replaced, as the level's own is not.
    copies: Vec<EntityId>,
}

/// By the level's own craft.
pub(super) type TeamCrafts = BTreeMap<EntityId, TeamCraft>;

impl GameplayWorld {
    /// `made` came out of `spawner`: whether it is the one craft the level puts there for the players (a single ball
    /// or hovercraft of a "misc" spawner that the script starts with `SpawnSimple`).
    pub(super) fn note_team_craft(&mut self, spawner: EntityId, made: EntityId) {
        let single = self
            .spawner_setups
            .get(&spawner)
            .is_some_and(|s| s.limit_type == 4 && s.ct_total <= 1);
        if single
            && !self.arena_level()
            && self.spawner_runs_as(spawner, SpawnerKind::Simple)
            && !self.rides.has_mounts_waiting(made)
            && matches!(
                self.ride_profile(made).map(|p| p.kind),
                Some(RideKind::Ground(m)) if m.hover.is_some() || m.ball_jump.is_some()
            )
        {
            let craft = TeamCraft {
                wait: SETTLE,
                ..TeamCraft::default()
            };
            self.rides.team.insert(made, craft);
        }
    }

    /// The copies of `craft`, if it is one the level made for the players.
    pub(super) fn copies_of(&self, craft: EntityId) -> &[EntityId] {
        self.rides
            .team
            .get(&craft)
            .map_or(&[], |t| t.copies.as_slice())
    }

    /// The craft of the level `copy` was made after.
    pub(super) fn copied_from(&self, copy: EntityId) -> Option<EntityId> {
        self.rides
            .team
            .iter()
            .find(|(_, t)| t.copies.contains(&copy))
            .map(|(original, _)| *original)
    }

    /// One copy at most for each craft that has fewer than there are players.
    pub(super) fn make_team_craft<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        if self.replica_mode || self.rides.team.is_empty() {
            return;
        }
        let there = |puppets: &BTreeMap<EntityId, super::PuppetRuntime>, id: &EntityId| {
            puppets.get(id).is_some_and(|p| p.alive)
        };
        let puppets = &self.puppets;
        self.rides
            .team
            .retain(|id, t| there(puppets, id) || t.copies.iter().any(|c| there(puppets, c)));
        let players = self.players.len();
        let mut due = Vec::new();
        for (&id, team) in &mut self.rides.team {
            let Some(own) = self.puppets.get(&id).filter(|p| p.present()) else {
                continue;
            };
            team.wait -= dt;
            if team.wait > 0.0 {
                continue;
            }
            if team.home.is_none() {
                if self.flights.contains_key(&id) || self.rides.falling.contains_key(&id) {
                    continue;
                }
                let (_, turn, _) = own.model_transform.to_scale_rotation_translation();
                team.home = Some((own.position.to_array(), turn.to_array()));
            }
            if team.copies.len() + 1 < players {
                due.push(id);
            }
        }
        for id in due {
            // Somebody of the level's sits in it: it is his.
            if self
                .riders_of(id)
                .iter()
                .any(|r| !self.players.contains_key(r))
            {
                self.rides.team.remove(&id);
                continue;
            }
            let copy = self.copy_craft(physics, id);
            if let Some(team) = self.rides.team.get_mut(&id) {
                match copy {
                    Some(copy) => team.copies.push(copy),
                    None => team.wait = NO_ROOM,
                }
            }
        }
    }

    /// A copy of the level's craft `id` near the place that one came to rest at.
    fn copy_craft<S: SpatialQuery>(&mut self, physics: &S, id: EntityId) -> Option<EntityId> {
        let (home, turn) = self.rides.team.get(&id)?.home?;
        let (home, turn) = (Vec3::from_array(home), Quat::from_array(turn));
        let spawner = *self.spawned_by.get(&id)?;
        let template = std::sync::Arc::clone(&self.spawner_setups.get(&spawner)?.template);
        let hull = self.puppets.get(&id)?.hull;
        let body = hull.radius.max(hull.reach).max(SMALLEST_BODY);
        let at = self.room_for_craft(physics, home, turn, body)?;
        let copy = self.spawn_copy(&template, at, turn.to_array())?;
        self.spawned_by.insert(copy, spawner);
        Some(copy)
    }

    /// A free place for a craft with a body of `body` metres: `home` itself when its craft has gone, else the nearest
    /// beside, before or behind it with no wall on the way, nothing in it and the floor at about the same height.
    fn room_for_craft<S: SpatialQuery>(
        &self,
        physics: &S,
        home: Vec3,
        turn: Quat,
        body: f32,
    ) -> Option<Vec3> {
        let craft: Vec<Vec3> = self.crafts_of_the_level();
        let level = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        let ball = Shape::Sphere { radius: body * 0.9 };
        let floor = |at: Vec3| floor_under(physics, at + Vec3::Y * body, REACH + body);
        let ground = floor(home)?;
        let above = home.y - ground;
        let middle = |floor: f32| floor + body + 0.1;
        let from = Vec3::new(home.x, middle(ground), home.z);
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
        let right = flat(turn * Vec3::X).try_normalize().unwrap_or(Vec3::X);
        let ahead = flat(turn * Vec3::NEG_Z)
            .try_normalize()
            .unwrap_or(Vec3::NEG_Z);
        let width = 2.0 * body + GAP;
        let sides = [
            -right,
            right,
            -ahead,
            (-right - ahead).normalize_or_zero(),
            (right - ahead).normalize_or_zero(),
            (-right + ahead).normalize_or_zero(),
            (right + ahead).normalize_or_zero(),
            ahead,
        ];
        let around =
            (1..=RINGS).flat_map(|ring| sides.map(|side| home + side * (width * ring as f32)));
        std::iter::once(home).chain(around).find_map(|to| {
            let clear = craft
                .iter()
                .chain(self.players.values().map(|p| &p.position))
                .all(|o| flat(*o - to).length() >= width || (o.y - to.y).abs() > 2.0 * body + STEP);
            if !clear {
                return None;
            }
            let height = floor(to).filter(|y| (y - ground).abs() <= STEP)?;
            let at = Vec3::new(to.x, middle(height), to.z);
            let way = physics.shapecast(&ball, from, at - from, &level);
            let mut inside = Vec::new();
            let looked = physics.overlap(&ball, at, &QueryFilter::default(), &mut inside);
            (matches!(way, Ok(None)) && looked.is_ok() && inside.is_empty())
                .then(|| Vec3::new(to.x, height + above, to.z))
        })
    }

    /// Where every vehicle of the level that is there stands.
    fn crafts_of_the_level(&self) -> Vec<Vec3> {
        self.puppets
            .iter()
            .filter(|(_, p)| p.alive)
            .filter(|(id, _)| {
                self.ride_profile(**id)
                    .is_some_and(|p| matches!(p.kind, RideKind::Ground(_) | RideKind::Air(_)))
            })
            .map(|(_, p)| p.position)
            .collect()
    }
}

#[cfg(test)]
#[path = "entities_team_craft_tests.rs"]
mod tests;
