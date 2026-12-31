//! Co-op (T08-077): the clips scripts start on static models and characters. A replica runs no scripts, so the host
//! tells it what plays ([`crate::play::coop_replication::NetEvent::ScriptClips`]); the replica runs its own macro clock
//! so that the clips go on and their animation sounds are heard. Both machines start the level's authored loops on
//! their own, so only what a script (or a ride, a tool) has changed since is told.

use ss2_sim::EntityId;

use super::{MacroAnimMode, MacroAnimation};
use crate::entities::{GameplayWorld, TRIGGER_TICK_HZ};

/// Where a replica's macro clock begins, so that a clip that started long before the client joined still has a tick to
/// start at. A clip older than this counts as this old.
const REPLICA_CLOCK_BASE: u64 = 3600 * TRIGGER_TICK_HZ as u64;

/// One script clip as the host tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct NetClip {
    /// The clip's name.
    pub clip: String,
    /// How it plays.
    pub mode: MacroAnimMode,
    /// The host's macro tick it started at: together with the name it says whether a client has it already.
    pub start: u32,
    /// How long ago that was, seconds.
    pub age: f32,
    /// The start offset into the clip, seconds.
    pub offset: f32,
    /// The clip's length when the host knows it.
    pub seconds: Option<f32>,
    /// How fast it plays.
    pub speed: f32,
}

/// Every script clip of one entity (none: what it played is stopped).
#[derive(Clone, Debug, PartialEq)]
pub struct NetClips {
    /// The host's entity.
    pub entity: u64,
    /// Its clips, oldest first.
    pub clips: Vec<NetClip>,
}

impl GameplayWorld {
    fn net_clip_target(&self, id: EntityId) -> bool {
        self.puppets.contains_key(&id) || self.anims.static_models.contains_key(&id)
    }

    /// The static models and characters whose clips changed since the level's own start.
    pub(crate) fn net_clips_touched(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.anims.touched.iter().copied()
    }

    /// What tells one set of clips of `id` from another; `None` when `id` is gone.
    pub(crate) fn net_clips_key(&self, id: EntityId) -> Option<Vec<(String, u64)>> {
        self.net_clip_target(id).then(|| {
            self.macro_animations(id)
                .iter()
                .map(|a| (a.clip.clone(), a.started_tick))
                .collect()
        })
    }

    /// Whether a client that has heard nothing of `id` needs to: a character whose clips are all over shows none.
    pub(crate) fn net_clips_worth_retelling(&self, id: EntityId) -> bool {
        if self.anims.static_models.contains_key(&id) {
            return true;
        }
        self.puppets.contains_key(&id)
            && self.macro_animations(id).iter().any(|a| {
                let age = self.macro_clock_seconds() - Self::macro_tick_seconds(a.started_tick);
                a.mode != MacroAnimMode::Once
                    || a.seconds
                        .is_none_or(|s| age * a.speed.max(0.01) + a.offset <= s)
            })
    }

    /// The names of the script clips `id` shows now: all of a static model's, and of a character those that are not
    /// over (a once clip that has ended lingers in the list but shows nothing). For tools that compare two worlds.
    #[must_use]
    pub fn script_clips_showing(&self, id: EntityId) -> Vec<String> {
        let character = self.puppets.contains_key(&id);
        self.macro_animations(id)
            .iter()
            .filter(|a| {
                let age = self.macro_clock_seconds() - Self::macro_tick_seconds(a.started_tick);
                !character
                    || a.mode != MacroAnimMode::Once
                    || a.seconds
                        .is_none_or(|s| age * a.speed.max(0.01) + a.offset <= s)
            })
            .map(|a| a.clip.clone())
            .collect()
    }

    /// The clips of `id` for a client.
    pub(crate) fn net_clips(&self, id: EntityId) -> NetClips {
        let now = self.anims.clock;
        NetClips {
            entity: id.to_u64(),
            clips: self
                .macro_animations(id)
                .iter()
                .map(|a| NetClip {
                    clip: a.clip.clone(),
                    mode: a.mode,
                    start: a.started_tick as u32,
                    age: Self::macro_tick_seconds(now.saturating_sub(a.started_tick)),
                    offset: a.offset,
                    seconds: a.seconds,
                    speed: a.speed,
                })
                .collect(),
        }
    }

    /// The replica's side of [`Self::net_clips`]: the entity plays what the host's does. Clips it already has are left
    /// as they are, so being told again starts nothing over.
    pub(crate) fn replica_set_clips(&mut self, told: &NetClips) {
        self.replica_set_clips_of(told, self.anims.clock);
    }

    /// T08-174: a clip told of before the character it is of: an enemy's rise is told in the tick it appears, ahead of the
    /// snapshot that has it. The clips wait for it, a few seconds at most.
    pub(crate) fn replica_waiting_clips(&mut self) {
        const WAIT_TICKS: u64 = 3 * TRIGGER_TICK_HZ as u64;
        if self.anims.replica_waiting.is_empty() {
            return;
        }
        let now = self.anims.clock;
        for (at, told) in std::mem::take(&mut self.anims.replica_waiting) {
            if now.saturating_sub(at) <= WAIT_TICKS {
                self.replica_set_clips_of(&told, at);
            }
        }
    }

    /// Sets the clips `told` when the clock was at `now`.
    fn replica_set_clips_of(&mut self, told: &NetClips, now: u64) {
        /// The most that wait at once.
        const MOST_WAITING: usize = 64;
        let id = self.replica_local_id(told.entity);
        if !self.net_clip_target(id) {
            let waiting = &mut self.anims.replica_waiting;
            waiting.retain(|(_, w)| w.entity != told.entity);
            if !told.clips.is_empty() && waiting.len() < MOST_WAITING {
                waiting.push((now, told.clone()));
            }
            return;
        }
        let key: Vec<(String, u32)> = told
            .clips
            .iter()
            .map(|c| (c.clip.clone(), c.start))
            .collect();
        if self.anims.replica_told.get(&id) == Some(&key) {
            return;
        }
        let list: Vec<MacroAnimation> = told
            .clips
            .iter()
            .map(|c| MacroAnimation {
                clip: c.clip.clone(),
                mode: c.mode,
                loops: None,
                offset: c.offset,
                seconds: c.seconds,
                started_tick: now
                    .saturating_sub((c.age.max(0.0) * TRIGGER_TICK_HZ as f32).round() as u64),
                speed: c.speed,
            })
            .collect();
        if list.is_empty() {
            self.anims.playing.remove(&id);
        } else {
            self.anims.playing.insert(id, list);
        }
        self.anims.replica_told.insert(id, key);
    }

    /// A replica's world is new (it just became one, or it was made again): its clock starts and the level's authored
    /// loops with it. Does nothing to a world whose clock already runs.
    pub(crate) fn replica_start_anims(&mut self) {
        if self.anims.clock >= REPLICA_CLOCK_BASE {
            return;
        }
        self.anims.clock = REPLICA_CLOCK_BASE;
        self.boot_static_animations();
    }

    /// The replica's macro clock goes on by `dt` seconds (no script and no think runs).
    pub(crate) fn replica_advance_anims(&mut self, dt: f32) {
        let ticks = self.anims.replica_part + dt.clamp(0.0, 1.0) * TRIGGER_TICK_HZ as f32;
        let whole = (ticks + 1.0e-3).floor();
        self.anims.replica_part = ticks - whole;
        self.anims.clock += whole as u64;
    }
}
