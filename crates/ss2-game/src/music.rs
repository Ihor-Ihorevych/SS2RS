//! The world's dynamic music (roadmap T06-005): which track is wanted and how loud each one is, as a plain state machine.
//!
//! The original's world-info entity keeps **six music slots** (`docs/re/mechanism-classes-world-info.md`, read again in
//! `Sam2Game.dll` as a reference): `Relaxing`, `Tense`, `Fight`, `War`, `Event` and `Continuous`. The level's records give the
//! first four a track and a volume (`ep_pbsRelaxingMusic`/`ep_fRelaxingMusicVol`, and the same for tense, fight and war) and the two
//! times below; `Event` and `Continuous` have no track until a script gives one (`SetMusic`, `ForceMusic`). Each slot has a fade time
//! (relaxing 2 s, tense, fight and war 1 s, event and continuous 0.5 s: the world-info entity's own constants, and what the stored
//! `dm_fFadeInTime` of every world says) and a play flag (looping for all but `Event`, which plays once).
//!
//! * **At the start of a chapter** (`ResetWorldToChapter`) the slots are cleared and the music crossfades to `Relaxing`.
//! * **Every step** (on the host): while an evil puppet that is not a boss-sized thing has a foe, the music goes to `Fight` unless it is
//!   `Fight` or `War` already; when there is no such puppet for [`MusicLevelData::continue_after_fight`] seconds (3 in all worlds) a
//!   `Fight` or `War` crossfades back to `Relaxing`. An `Event` track that has finished crossfades back to `Relaxing` too.
//! * **A crossfade** refuses to leave `Event` or `Continuous`, and to leave `War` before [`MusicLevelData::min_war_duration`] seconds (20
//!   in all worlds) have passed, unless it is forced (`ForceMusic`, the end of an event). Otherwise the old slot's fade target goes to 0
//!   and the new one's to 1, every slot remembers its volume at that moment, and the new slot's track **starts from its beginning, or
//!   resumes if that slot was paused** (a slot is paused, and its volume set to 0, once a fade has run its course, so a track that
//!   comes back after a full fade picks up where it left off; one that comes back while still fading out restarts).
//! * **The fade** is linear in time over the *new* slot's fade time: each slot's volume is `start + (target - start) * t`, the
//!   channel's volume is that times the slot's own volume, clamped to 0 to 1. After the fade time every slot but the current one is
//!   paused. A slot's own volume (`SetMusicVolume`) is applied only while a fade runs (the original does not touch the channels
//!   afterwards).
//! * **Scripts**: `SetMusic(type, sound)` replaces the slot's track for the next time it starts (what plays is not touched; a null sound
//!   changes nothing), `ForceMusic(type[, sound])` sets the track when one is given and crossfades at once (a given but null sound does
//!   nothing at all), `SetMusicVolume(type, volume)` sets the slot's volume. An unknown type name is refused with a warning.
//!
//! What was **not** taken: the original's slots have two sound sources each that alternate; the read code selects the source with a
//! bit mask that always gives the first, so the second is never used and is not modelled. The original replicates the current slot to
//! clients; this engine has one world.
//!
//! The simulation never touches a sound device: the state machine answers [`WorldMusic::view`] with what each slot should be doing
//! (which track, whether it was just (re)started, paused, how loud) and the app plays that (`ss2_audio::MusicPlayer`).

use tracing::warn;

/// The six music slots (`DynamicMusicType`; the numbers are the original's).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum MusicType {
    /// 0: calm; where a level starts.
    Relaxing = 0,
    /// 1: only ever chosen by a script.
    Tense = 1,
    /// 2: an evil puppet has a foe.
    Fight = 2,
    /// 3: a longer fight (only a script chooses it, or a world with a war track).
    War = 3,
    /// 4: a one-shot track a script plays (a jingle); the music goes back to relaxing when it ends.
    Event = 4,
    /// 5: a track a script holds until it says otherwise (a boss fight).
    Continuous = 5,
}

impl MusicType {
    /// The slots in their original order.
    pub const ALL: [MusicType; 6] = [
        Self::Relaxing,
        Self::Tense,
        Self::Fight,
        Self::War,
        Self::Event,
        Self::Continuous,
    ];

    /// The slot a script names (`"Relaxing"`, `"Tense"`, `"Fight"`, `"War"`, `"Event"`, `"Continuous"`, spelled exactly so).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The name scripts use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Relaxing => "Relaxing",
            Self::Tense => "Tense",
            Self::Fight => "Fight",
            Self::War => "War",
            Self::Event => "Event",
            Self::Continuous => "Continuous",
        }
    }

    /// The slot's index, 0 to 5.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    /// The seconds the slot takes to fade in (the new slot's time is used for the whole crossfade).
    fn fade_time(self) -> f32 {
        match self {
            Self::Relaxing => 2.0,
            Self::Tense | Self::Fight | Self::War => 1.0,
            Self::Event | Self::Continuous => 0.5,
        }
    }

    /// Whether the slot's track loops (bit 0 of the original's play flags: all but `Event`).
    fn loops(self) -> bool {
        self != Self::Event
    }
}

/// What a level's world-info record gives the music (`CWorldInfoProperties`).
#[derive(Clone, Debug, PartialEq)]
pub struct MusicLevelData {
    /// The tracks (game-data paths) and volumes of `Relaxing`, `Tense`, `Fight` and `War`.
    pub tracks: [(Option<String>, f32); 4],
    /// `ep_fContinuePlayAfterFight`: seconds without a fight before the music relaxes (3).
    pub continue_after_fight: f32,
    /// `ep_fMinDurationOfWarMusic`: seconds a `War` track plays before an automatic change may leave it (20).
    pub min_war_duration: f32,
}

impl Default for MusicLevelData {
    fn default() -> Self {
        Self {
            tracks: [(None, 1.0), (None, 1.0), (None, 1.0), (None, 1.0)],
            continue_after_fight: 3.0,
            min_war_duration: 20.0,
        }
    }
}

/// What one slot should be doing.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicSlotView {
    /// The track that was started the last time the slot was (re)started; `None` when nothing was started.
    pub sound: Option<String>,
    /// Counts the starts from the beginning: when it changes the slot's track starts again (any older one is cut off).
    pub generation: u32,
    /// The track is held where it is.
    pub paused: bool,
    /// The channel's volume, 0 to 1 (the fade times the slot's own volume), before the music bus.
    pub gain: f32,
    /// The track loops.
    pub looped: bool,
}

/// What a co-op client needs to hear what the host hears (T08-076): which slot is current and
/// what each slot would start with (what `SetMusic` and `ForceMusic` set) and how loud.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicSync {
    /// The current slot, 0 to 5 ([`MusicType::index`]); `None` before the first crossfade.
    pub current: Option<u8>,
    /// Each slot's track and its own volume.
    pub slots: [(Option<String>, f32); 6],
}

/// All six slots.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicView {
    /// The current slot, `None` before the first crossfade.
    pub current: Option<MusicType>,
    /// The slots, indexed by [`MusicType::index`].
    pub slots: [MusicSlotView; 6],
}

#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Slot {
    /// `dm_pbsMusic`: what starts the next time the slot is started.
    sound: Option<String>,
    /// `dm_fVolumeMultiplier`.
    volume: f32,
    fade: f32,
    looped: bool,
    /// The source's fade: where it is going, where it is, where it was when the fade began.
    target: f32,
    now: f32,
    start: f32,
    /// What was started (and is still the slot's channel).
    played: Option<String>,
    generation: u32,
    paused: bool,
    playing: bool,
    /// The channel's volume.
    gain: f32,
}

impl Slot {
    fn new(kind: MusicType, sound: Option<String>, volume: f32) -> Self {
        Self {
            sound,
            volume,
            fade: kind.fade_time(),
            looped: kind.loops(),
            target: 0.0,
            now: 0.0,
            start: 0.0,
            played: None,
            generation: 0,
            paused: false,
            playing: false,
            gain: 0.0,
        }
    }

    fn channel_volume(&self) -> f32 {
        let v = self.now * self.volume;
        if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
    }
}

/// The argument of `ForceMusic`'s second parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForceSound {
    /// The script gave none: only the crossfade.
    Absent,
    /// The script gave one; `None` is a null (an unset variable): nothing happens at all.
    Given(Option<String>),
}

/// How many script calls reached the music, by command (for tests and the census).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MusicCalls {
    /// `SetMusic` calls.
    pub set_music: u32,
    /// `ForceMusic` calls.
    pub force_music: u32,
    /// `SetMusicVolume` calls.
    pub set_music_volume: u32,
    /// Calls that named a type that does not exist (refused with a warning).
    pub unknown_type: u32,
}

/// The dynamic music of a world. See the module documentation.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WorldMusic {
    calls: MusicCalls,
    slots: [Slot; 6],
    current: Option<MusicType>,
    /// The seconds this state machine has been stepped.
    clock: f64,
    /// When the last crossfade began.
    fade_start: f64,
    /// The last time a puppet had a foe (-100 s before the start).
    last_foe: f64,
    foe_last_step: bool,
    continue_after_fight: f32,
    min_war: f32,
}

impl Default for WorldMusic {
    fn default() -> Self {
        Self::new(&MusicLevelData::default())
    }
}

impl WorldMusic {
    /// A world's music from its record; nothing plays until [`boot`](Self::boot).
    #[must_use]
    pub fn new(data: &MusicLevelData) -> Self {
        let slot = |kind: MusicType| match data.tracks.get(kind.index()) {
            Some((sound, volume)) => Slot::new(kind, sound.clone(), *volume),
            None => Slot::new(kind, None, 1.0),
        };
        Self {
            calls: MusicCalls::default(),
            slots: MusicType::ALL.map(slot),
            current: None,
            clock: 0.0,
            fade_start: 0.0,
            last_foe: -100.0,
            foe_last_step: false,
            continue_after_fight: data.continue_after_fight,
            min_war: data.min_war_duration,
        }
    }

    /// The chapter starts (`ResetWorldToChapter`): everything that played is stopped, then the music crossfades to `Relaxing`.
    pub fn boot(&mut self) {
        self.stop_all();
        for slot in &mut self.slots {
            slot.target = 0.0;
            slot.now = 0.0;
            slot.start = 0.0;
        }
        self.current = None;
        self.last_foe = self.clock - 100.0;
        self.foe_last_step = false;
        self.crossfade(MusicType::Relaxing, false);
    }

    /// A chapter restore replaces the world's state by the level's fresh one (T06-032): keep
    /// counting where the channels of `before` were, so what [`boot`](Self::boot) starts is told
    /// apart from what still plays, and the rest is stopped.
    pub fn continue_from(&mut self, before: &Self) {
        for (slot, old) in self.slots.iter_mut().zip(&before.slots) {
            slot.generation = old.generation.wrapping_add(u32::from(old.played.is_some()));
        }
    }

    fn stop_all(&mut self) {
        for slot in &mut self.slots {
            if slot.played.take().is_some() {
                slot.generation = slot.generation.wrapping_add(1);
            }
            slot.paused = false;
            slot.playing = false;
            slot.gain = 0.0;
        }
        self.current = None;
    }

    /// How many script calls reached the music.
    #[must_use]
    pub fn calls(&self) -> MusicCalls {
        self.calls
    }

    /// The slot that is current, if any.
    #[must_use]
    pub fn current(&self) -> Option<MusicType> {
        self.current
    }

    /// What every slot should be doing now.
    #[must_use]
    pub fn view(&self) -> MusicView {
        MusicView {
            current: self.current,
            slots: std::array::from_fn(|i| {
                let s = &self.slots[i];
                MusicSlotView {
                    sound: s.played.clone(),
                    generation: s.generation,
                    paused: s.paused,
                    gain: s.gain,
                    looped: s.looped,
                }
            }),
        }
    }

    /// The state a client is told (T08-076).
    #[must_use]
    pub fn sync_state(&self) -> MusicSync {
        MusicSync {
            current: self.current.map(|c| c.index() as u8),
            slots: std::array::from_fn(|i| (self.slots[i].sound.clone(), self.slots[i].volume)),
        }
    }

    /// Follow the host (T08-076): take its tracks and volumes, and crossfade to its current slot
    /// when it is not this one. Idempotent: the same state again changes nothing.
    pub fn apply_sync(&mut self, sync: &MusicSync) {
        for (slot, (sound, volume)) in self.slots.iter_mut().zip(&sync.slots) {
            if sound.is_some() {
                slot.sound.clone_from(sound);
            }
            if volume.is_finite() {
                slot.volume = volume.clamp(0.0, 1.0);
            }
        }
        let wanted = sync
            .current
            .and_then(|i| MusicType::ALL.get(usize::from(i)).copied());
        if let Some(kind) = wanted
            && self.current != Some(kind)
        {
            self.crossfade(kind, true);
        }
    }

    /// One step of a client's music (T08-076): the fades run, but what is playing is the host's
    /// choice ([`apply_sync`](Self::apply_sync)), not this world's own fight watch.
    pub fn step_follow(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 {
            self.clock += f64::from(dt);
        }
        self.fade_volumes();
    }

    /// The track a slot would start with now (what `SetMusic` set), for tests and tools.
    #[must_use]
    pub fn slot_sound(&self, kind: MusicType) -> Option<&str> {
        self.slots[kind.index()].sound.as_deref()
    }

    /// A slot's own volume.
    #[must_use]
    pub fn slot_volume(&self, kind: MusicType) -> f32 {
        self.slots[kind.index()].volume
    }

    /// The audio side says the track of `kind` has played to its end (only a track that does not loop can).
    pub fn track_finished(&mut self, kind: MusicType) {
        let slot = &mut self.slots[kind.index()];
        slot.playing = false;
        slot.paused = false;
    }

    /// `SetMusic(type, sound)`.
    pub fn set_music(&mut self, name: &str, sound: Option<&str>) {
        self.calls.set_music += 1;
        let Some(kind) = self.named(name) else {
            return;
        };
        if let Some(sound) = sound {
            self.slots[kind.index()].sound = Some(sound.to_owned());
        }
    }

    /// `SetMusicVolume(type, volume)`.
    pub fn set_music_volume(&mut self, name: &str, volume: f32) {
        self.calls.set_music_volume += 1;
        if let Some(kind) = self.named(name) {
            self.slots[kind.index()].volume = volume;
        }
    }

    /// `ForceMusic(type[, sound])`.
    pub fn force_music(&mut self, name: &str, sound: &ForceSound) {
        self.calls.force_music += 1;
        let Some(kind) = self.named(name) else {
            return;
        };
        match sound {
            ForceSound::Absent => {}
            ForceSound::Given(None) => return,
            ForceSound::Given(Some(path)) => self.slots[kind.index()].sound = Some(path.clone()),
        }
        self.crossfade(kind, true);
    }

    fn named(&mut self, name: &str) -> Option<MusicType> {
        let kind = MusicType::from_name(name);
        if kind.is_none() {
            self.calls.unknown_type += 1;
            warn!(
                "invalid music type is given in macro: \"{name}\" (use \"Relaxing\", \"Tense\", \"Fight\", \"War\", \"Event\" and \"Continuous\")"
            );
        }
        kind
    }

    /// Move to `kind` (`CrossfadeMusic`). `force` also leaves `Event`, `Continuous` and a young `War`.
    pub fn crossfade(&mut self, kind: MusicType, force: bool) {
        if !force {
            match self.current {
                Some(MusicType::Event | MusicType::Continuous) => return,
                Some(MusicType::War)
                    if (self.clock - self.fade_start) < f64::from(self.min_war) =>
                {
                    return;
                }
                _ => {}
            }
        }
        self.fade_start = self.clock;
        if let Some(old) = self.current {
            self.slots[old.index()].target = 0.0;
        }
        self.current = Some(kind);
        let slot = &mut self.slots[kind.index()];
        slot.target = 1.0;
        if let Some(sound) = slot.sound.clone() {
            slot.gain = slot.channel_volume();
            if slot.paused {
                // Resume where it was held (only a track that still plays can be held).
                slot.paused = false;
            } else {
                // Start from the beginning, cutting off what was still playing there.
                slot.played = Some(sound);
                slot.generation = slot.generation.wrapping_add(1);
                slot.paused = false;
                slot.playing = true;
            }
        }
        for s in &mut self.slots {
            s.start = s.now;
        }
    }

    /// One step of `dt` seconds. `foe_exists`: some evil puppet has a foe ([`MusicLevelData`] docs).
    pub fn step(&mut self, dt: f32, foe_exists: bool) {
        if dt.is_finite() && dt > 0.0 {
            self.clock += f64::from(dt);
        }
        if self.current == Some(MusicType::Event) && !self.slots[MusicType::Event.index()].playing {
            self.crossfade(MusicType::Relaxing, true);
        }
        if foe_exists {
            if !matches!(self.current, Some(MusicType::Fight | MusicType::War)) {
                self.crossfade(MusicType::Fight, false);
            }
            self.foe_last_step = true;
        } else {
            if self.foe_last_step {
                self.last_foe = self.clock;
            }
            self.foe_last_step = false;
            if (self.clock - self.last_foe) > f64::from(self.continue_after_fight)
                && matches!(self.current, Some(MusicType::Fight | MusicType::War))
            {
                self.crossfade(MusicType::Relaxing, false);
            }
        }
        self.fade_volumes();
    }

    /// `FadeDynamicMusicsVolume`: the linear fade of every slot, and the pause of the slots a finished fade left behind.
    fn fade_volumes(&mut self) {
        let Some(current) = self.current else {
            return;
        };
        let fade = self.slots[current.index()].fade;
        let t = ((self.clock - self.fade_start) / f64::from(fade)) as f32;
        if t > 1.0 {
            for (i, slot) in self.slots.iter_mut().enumerate() {
                if i != current.index() && slot.playing {
                    slot.paused = true;
                    slot.now = 0.0;
                }
                // A step longer than the fade (a level's first frame after a long load) must still bring the fade to its end: the
                // current track's volume reaches its target instead of staying at the start's 0 until the next crossfade.
                if (slot.now - slot.target).abs() > f32::EPSILON {
                    slot.now = slot.target;
                    slot.gain = slot.channel_volume();
                }
            }
            return;
        }
        for slot in &mut self.slots {
            slot.now = slot.start + (slot.target - slot.start) * t;
            slot.gain = slot.channel_volume();
        }
    }
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
