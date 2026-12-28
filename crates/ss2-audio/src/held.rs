//! Sounds asked to play before their file has been read (roadmap T06-069). The bank gives an id at once and reads the file on
//! its own thread; the original reads a sound the moment it is asked for, so nothing it plays is ever lost to that. Here such a
//! play is kept and starts when the file is there:
//!
//! * a sound that **loops** whenever that is, until it is stopped (its owner believes it is playing);
//! * a **line of speech** ([`Priority::CRITICAL`]) within [`PATIENCE`];
//! * any other sound within [`LATE`]: a shot heard half a second after the shot would be worse than none.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ss2_audio_api::{PlayParams, Priority, SoundId, VoiceId, VoiceUpdate};

/// How late a sound that is over soon may still start. **Chosen.**
const LATE: Duration = Duration::from_millis(300);
/// How long a line of speech waits for its file. **Chosen.**
const PATIENCE: Duration = Duration::from_secs(5);
/// The most plays kept; a further one is lost, as all of them were before. **Chosen.**
const MOST: usize = 256;

/// One play that waits for its file.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    sound: SoundId,
    params: PlayParams,
    since: Instant,
}

impl Waiting {
    fn patience(&self) -> Option<Duration> {
        if self.params.looped {
            None
        } else if self.params.priority == Priority::CRITICAL {
            Some(PATIENCE)
        } else {
            Some(LATE)
        }
    }
}

/// What has become of the file a play waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileState {
    /// Still being read.
    Pending,
    /// It can be played.
    Ready,
    /// It never will be.
    Lost,
}

/// The plays that wait, by the voice their owner was given, and the voices of those that have started.
#[derive(Debug, Default)]
pub(crate) struct Held {
    waiting: BTreeMap<VoiceId, Waiting>,
    started: BTreeMap<VoiceId, VoiceId>,
}

impl Held {
    /// Keep a play for when its file is there.
    pub(crate) fn hold(
        &mut self,
        voice: VoiceId,
        sound: SoundId,
        params: PlayParams,
        now: Instant,
    ) {
        if self.waiting.len() < MOST {
            self.waiting.insert(
                voice,
                Waiting {
                    sound,
                    params,
                    since: now,
                },
            );
        }
    }

    pub(crate) fn is_waiting(&self, voice: VoiceId) -> bool {
        self.waiting.contains_key(&voice)
    }

    /// The engine's voice of a play that was held and has started.
    pub(crate) fn started(&self, voice: VoiceId) -> Option<VoiceId> {
        self.started.get(&voice).copied()
    }

    /// Its owner stopped it before it began.
    pub(crate) fn forget(&mut self, voice: VoiceId) {
        self.waiting.remove(&voice);
    }

    /// Its owner moved it or changed it before it began.
    pub(crate) fn update(&mut self, voice: VoiceId, update: &VoiceUpdate) {
        let Some(play) = self.waiting.get_mut(&voice) else {
            return;
        };
        if let Some(spatial) = &mut play.params.spatial {
            spatial.position = update.position.unwrap_or(spatial.position);
            spatial.velocity = update.velocity.unwrap_or(spatial.velocity);
        }
        play.params.volume = update.volume.unwrap_or(play.params.volume);
        play.params.pitch = update.pitch.unwrap_or(play.params.pitch);
    }

    /// Start what has arrived with `play` and drop what will not come or would come too late.
    pub(crate) fn start(
        &mut self,
        now: Instant,
        state: impl Fn(SoundId) -> FileState,
        mut play: impl FnMut(SoundId, &PlayParams) -> Option<VoiceId>,
    ) {
        let started = &mut self.started;
        self.waiting.retain(|&voice, w| {
            let late = w
                .patience()
                .is_some_and(|p| now.saturating_duration_since(w.since) > p);
            match state(w.sound) {
                _ if late => false,
                FileState::Pending => true,
                FileState::Lost => false,
                FileState::Ready => {
                    if let Some(real) = play(w.sound, &w.params) {
                        started.insert(voice, real);
                    }
                    false
                }
            }
        });
    }

    /// Forget the started voices that `playing` says are over.
    pub(crate) fn sweep(&mut self, playing: impl Fn(VoiceId) -> bool) {
        self.started.retain(|_, real| playing(*real));
    }

    /// How many plays wait and how many started voices are remembered (T03-108).
    pub(crate) fn lens(&self) -> (usize, usize) {
        (self.waiting.len(), self.started.len())
    }

    /// The level is over: nothing waits any more.
    pub(crate) fn clear(&mut self) {
        self.waiting.clear();
        self.started.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound() -> SoundId {
        SoundId::from_raw(7).expect("not zero")
    }

    fn started(held: &mut Held, now: Instant, state: FileState) -> usize {
        let mut count = 0;
        held.start(
            now,
            |_| state,
            |_, _| {
                count += 1;
                Some(VoiceId(count))
            },
        );
        count as usize
    }

    #[test]
    fn a_loop_waits_as_long_as_it_takes_and_a_shot_only_a_moment() {
        let asked = Instant::now();
        let line = PlayParams::sfx().with_priority(Priority::CRITICAL);
        for (params, after, plays) in [
            (PlayParams::sfx(), LATE, 1),
            (PlayParams::sfx(), LATE * 2, 0),
            (line, LATE * 2, 1),
            (line, PATIENCE * 2, 0),
            (PlayParams::sfx().looped(), PATIENCE * 100, 1),
        ] {
            let mut held = Held::default();
            held.hold(VoiceId(1), sound(), params, asked);
            assert_eq!(started(&mut held, asked, FileState::Pending), 0);
            assert!(held.is_waiting(VoiceId(1)));
            assert_eq!(
                started(&mut held, asked + after, FileState::Ready),
                plays,
                "{params:?} after {after:?}"
            );
            assert!(!held.is_waiting(VoiceId(1)));
            assert_eq!(held.started(VoiceId(1)).is_some(), plays == 1);
        }
    }

    #[test]
    fn a_file_that_never_comes_ends_the_wait() {
        let now = Instant::now();
        let mut held = Held::default();
        held.hold(VoiceId(1), sound(), PlayParams::sfx().looped(), now);
        assert_eq!(started(&mut held, now, FileState::Lost), 0);
        assert!(!held.is_waiting(VoiceId(1)));
    }
}
