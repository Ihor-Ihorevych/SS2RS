//! A spawn source's own animation (T09-114; `docs/re/spawner-spawn-side.md` section 8): a puppet
//! whose spawn effect configuration names an animation its model has does not let go of a spawnee
//! at once. It finishes the attack it is in, plays the clip standing still, and each release event
//! of the clip (`CPuppetReleaseSpawneeAnimEvent`) serves one spawner that waits for it; the clip
//! is played again while spawners still wait when it ends.
//!
//! No spawner waits for ever. A source that dies or is gone takes its spawners with it
//! (`OnSpawnSourceDied`); a clip that ends without having released anything (the dropship's
//! `Spawn`, 0.07 s) releases one then (**stand-in**); a source that is still attacking after [`BUSY_LIMIT_SECONDS`] starts anyway (**stand-in**).
//!
//! **Stand-ins**: each waiting spawner is served in the order it asked (the original remembers only
//! the last one that asked); the source stands still whether or not the stop chance says so, without
//! the braking time, and is not turned to the throw direction; the prepare animation (none in the
//! data) is not played.

use ss2_sim::EntityId;

use super::{GameplayWorld, Placement, SpawnExtras, State, Think};
use crate::model_clips::BlastKind;

/// How long an attack is waited for before the source starts its spawn animation anyway.
const BUSY_LIMIT_SECONDS: f64 = 10.0;

/// The spawners a source has still to serve, and the clip it plays for them.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in super::super) struct SourceRun {
    /// The spawners waiting in state 1, in the order they asked.
    waiting: Vec<EntityId>,
    /// When the first of them asked, on the spawners' clock.
    since: f64,
    /// The clip being played.
    round: Option<Round>,
}

impl SourceRun {
    /// Whether the source is playing its spawn animation, so its brain is held.
    pub(in super::super) const fn is_playing(&self) -> bool {
        self.round.is_some()
    }
}

/// One play of the spawn animation.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Round {
    clip: String,
    started: f64,
    length: f32,
    /// The release events of the clip already passed.
    passed: usize,
    released: bool,
}

impl GameplayWorld {
    /// The clip `source` plays for a spawnee of `extras` and its length: `None` when the
    /// configuration names no spawn animation or the source's model has no such clip, and then
    /// the spawnee leaves at once.
    fn source_clip(&self, source: EntityId, extras: &SpawnExtras) -> Option<(String, f32)> {
        let id = self.spawn_effect(extras)?.source_animation.as_deref()?;
        let params = self.puppets.get(&source)?.params_path.as_deref()?;
        let (clips, _) = self.anims.puppet_clips.get(params)?;
        let clip = clips.resolve(id).alternatives.into_iter().next()?;
        let seconds = clip.seconds.filter(|s| *s > 0.0)?;
        Some((clip.clip, seconds))
    }

    /// State 1 of spawner `i` with a source that has a spawn animation: wait in the source's
    /// line. `false` when there is no animation to wait for.
    pub(super) fn wait_for_source(&mut self, i: usize, source: EntityId, now: f64) -> bool {
        let rt = &self.spawners[i];
        if self.source_clip(source, &rt.extras).is_none() {
            return false;
        }
        let spawner = rt.entity;
        let run = self.spawn_source_runs.entry(source).or_default();
        if run.waiting.is_empty() && run.round.is_none() {
            run.since = now;
        }
        if !run.waiting.contains(&spawner) {
            run.waiting.push(spawner);
        }
        true
    }

    /// Play the spawn animations on to `end`, releasing what their events release.
    pub(super) fn advance_spawn_sources(&mut self, end: f64, made: &mut Vec<EntityId>) {
        let sources: Vec<EntityId> = self.spawn_source_runs.keys().copied().collect();
        for source in sources {
            let Some(mut run) = self.spawn_source_runs.remove(&source) else {
                continue;
            };
            self.drop_departed(source, &mut run, end);
            let puppet = self.puppets.get(&source);
            if !puppet.is_some_and(|p| p.alive && p.present()) {
                for spawner in run.waiting {
                    if let Some(i) = self.runtime_index(spawner) {
                        self.lose_spawn_source(i, end);
                    }
                }
                continue;
            }
            if run.round.is_none() {
                if run.waiting.is_empty() {
                    continue;
                }
                let attacking = puppet.is_some_and(|p| p.actions.is_attacking());
                if !attacking || end - run.since >= BUSY_LIMIT_SECONDS {
                    self.start_round(source, &mut run, end);
                }
            }
            self.play_round(source, &mut run, end, made);
            if !run.waiting.is_empty() || run.round.is_some() {
                self.spawn_source_runs.insert(source, run);
            }
        }
    }

    /// Forget the spawners that no longer wait for `source`: stopped, restarted or given another
    /// one. One still in state 1 goes on: with its new source, or without one.
    fn drop_departed(&mut self, source: EntityId, run: &mut SourceRun, now: f64) {
        run.waiting.retain(|&spawner| {
            let Some(i) = self.runtime_index(spawner) else {
                return false;
            };
            let rt = &self.spawners[i];
            if rt.state != State::Source || rt.think.is_some() {
                return false;
            }
            let next = match self.spawn_sources.get(&spawner) {
                Some(&given) if given == source => return true,
                // Given another source: it asks that one.
                Some(_) => State::Source,
                // Its source was taken from it: it makes the spawnee itself.
                None => State::Spawn,
            };
            self.spawners[i].think = Some((Think::Run(next), now));
            false
        });
    }

    fn start_round(&mut self, source: EntityId, run: &mut SourceRun, now: f64) {
        let clip = run
            .waiting
            .first()
            .and_then(|&s| self.runtime_index(s))
            .and_then(|i| self.source_clip(source, &self.spawners[i].extras));
        // Without the clip (a model read differently since the request) the round is over at
        // once, which releases the first of the line.
        let (clip, length) = clip.unwrap_or_default();
        if let Some(puppet) = self.puppets.get_mut(&source) {
            puppet.actions.interrupt();
        }
        if !clip.is_empty() {
            self.start_script_clip(source, &clip);
        }
        run.round = Some(Round {
            clip,
            started: now,
            length,
            passed: 0,
            released: false,
        });
    }

    /// The release events of `clip` of `source`'s model: seconds into the clip, the attachment
    /// named, and where that is at the event.
    fn release_events(
        &self,
        source: EntityId,
        clip: &str,
    ) -> Vec<(f32, String, Option<crate::model_attach::Placement>)> {
        self.puppets
            .get(&source)
            .and_then(|p| p.params_path.as_deref())
            .and_then(|p| self.anims.puppet_clips.get(p))
            .and_then(|(clips, _)| clips.clip_info(clip))
            .map_or_else(Vec::new, |(c, _)| {
                c.blasts
                    .iter()
                    .filter(|e| e.kind == BlastKind::ReleaseSpawnee)
                    .map(|e| (e.seconds, e.id.clone(), e.place(&e.id)))
                    .collect()
            })
    }

    fn play_round(
        &mut self,
        source: EntityId,
        run: &mut SourceRun,
        end: f64,
        made: &mut Vec<EntityId>,
    ) {
        let Some(mut round) = run.round.take() else {
            return;
        };
        let events = self.release_events(source, &round.clip);
        while let Some((seconds, attachment, place)) = events.get(round.passed) {
            let at = round.started + f64::from(*seconds);
            if at > end {
                break;
            }
            round.passed += 1;
            if !run.waiting.is_empty() {
                let spawner = run.waiting.remove(0);
                self.release_to(spawner, source, Some((attachment, *place)), at, made);
                round.released = true;
            }
        }
        let over = round.started + f64::from(round.length);
        if over > end {
            run.round = Some(round);
            return;
        }
        if !round.released && !run.waiting.is_empty() {
            let spawner = run.waiting.remove(0);
            self.release_to(spawner, source, None, over, made);
        }
        // Those still waiting get the clip once more, with no new wait.
        if !run.waiting.is_empty() {
            self.start_round(source, run, end);
        }
    }

    /// `SpawnReady`: `spawner` makes its spawnee where `source` lets go of it.
    fn release_to(
        &mut self,
        spawner: EntityId,
        source: EntityId,
        event: Option<(&str, Option<crate::model_attach::Placement>)>,
        now: f64,
        made: &mut Vec<EntityId>,
    ) {
        let Some(i) = self.runtime_index(spawner) else {
            return;
        };
        let extras = std::sync::Arc::clone(&self.spawners[i].extras);
        // Where the event's attachment is at the event, else (a clip posed without it) at rest.
        let posed = event.and_then(|(name, place)| {
            let puppet = self.puppets.get(&source)?;
            let place = place.or_else(|| {
                let params = puppet.params_path.as_deref()?;
                self.anims.puppet_clips.get(params)?.0.rest_attachment(name)
            })?;
            let at = place.transformed(&puppet.world_from_model());
            Some(Placement {
                rotation: at.rotation,
                position: at.position,
            })
        });
        match posed.or_else(|| self.source_placement(source, &extras)) {
            Some(at) => self.spawn_one(i, now, made, Some(at)),
            None => self.lose_spawn_source(i, now),
        }
    }
}
