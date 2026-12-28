//! The frame queue of a playing movie: decode a few pictures ahead, show the one that is due, drop the ones that
//! are late (T06-010).
//!
//! The caller owns the clock. For a movie with sound the clock is the audio's play position, so picture and sound
//! cannot drift apart; without sound it is the wall clock since the start. Each frame of the app calls
//! [`Playback::update`] with the clock's time and draws [`Playback::current`] when the call says it changed.

use std::collections::VecDeque;

use crate::ogv::{Movie, MovieInfo, YuvFrame};

/// Pictures kept decoded ahead of the clock.
const LOOKAHEAD: usize = 3;
/// The most pictures one update decodes. A slow machine falls behind and drops frames instead of freezing one
/// frame of the game for a long time.
const MAX_DECODES_PER_UPDATE: usize = 6;

/// A movie and its queue of decoded pictures.
#[derive(Debug)]
pub struct Playback {
    movie: Movie,
    queue: VecDeque<YuvFrame>,
    current: Option<YuvFrame>,
    exhausted: bool,
    dropped: u64,
}

impl Playback {
    /// Start a movie at its first picture.
    #[must_use]
    pub fn new(movie: Movie) -> Self {
        Self {
            movie,
            queue: VecDeque::new(),
            current: None,
            exhausted: false,
            dropped: 0,
        }
    }

    /// What the file says about itself.
    #[must_use]
    pub fn info(&self) -> &MovieInfo {
        self.movie.info()
    }

    /// The movie being played.
    #[must_use]
    pub fn movie(&self) -> &Movie {
        &self.movie
    }

    /// The picture that is on screen now (`None` before the first one is due).
    #[must_use]
    pub fn current(&self) -> Option<&YuvFrame> {
        self.current.as_ref()
    }

    /// Pictures decoded and never shown because the clock had passed them.
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }

    /// Bring the picture up to `clock` (seconds since the start). Returns `true` if [`Playback::current`] is a
    /// new picture. When several pictures are due the last one wins and the earlier ones count as dropped.
    pub fn update(&mut self, clock: f64) -> bool {
        let mut changed = false;
        let mut decodes = 0;
        loop {
            while !self.exhausted
                && self.queue.len() < LOOKAHEAD
                && decodes < MAX_DECODES_PER_UPDATE
            {
                decodes += 1;
                match self.movie.next_frame() {
                    Some(frame) => self.queue.push_back(frame),
                    None => self.exhausted = true,
                }
            }
            if !self.queue.front().is_some_and(|f| f.time <= clock) {
                break;
            }
            if changed {
                self.dropped += 1;
            }
            self.current = self.queue.pop_front();
            changed = true;
        }
        changed
    }

    /// `true` once every picture has been decoded and the last one has been on screen for its time; at once when the decoder
    /// panicked (T07-096: a damaged movie is skipped, not played to a picture that will never come).
    #[must_use]
    pub fn is_finished(&self, clock: f64) -> bool {
        if self.movie.failed() {
            return true;
        }
        if !self.exhausted || !self.queue.is_empty() {
            return false;
        }
        match &self.current {
            Some(last) => clock >= last.time + self.movie.info().frame_seconds(),
            None => true,
        }
    }
}
