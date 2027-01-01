//! The story movies in the running game (T06-011, T06-060): which movie plays when, and what follows it.
//!
//! From the original (read for behaviour): when a level ends, its **outro movie** plays first, then the **statistics**,
//! then the next level loads; when a level has loaded for a new campaign or a level change, the **episode movie** (the
//! first level of an episode has one) and then the level's **intro movie** play before the world starts. A restart, a
//! loaded save and a level picked from the list play no movie. The campaign's end (`macTheEndSequence`) is the last
//! level's outro, the statistics, then the ending movie (`END.ogv`, with the credits); after it the game is finished and the
//! main menu is back (T09-269; the original's credits file, if any, is a stand-in: none is shown, the movie carries them). A movie can be skipped after its first second; the original's `sam_bSkipMovies` switch is
//! `SS2_SKIP_MOVIES=1` here, and a run with a frame limit (`--smoke-frames`, the headless runs) plays none.
//!
//! The pictures, the sound and the skip are [`crate::movie_screen`]'s; this file is the app's side: the queue, the input
//! it takes from the movie, and the step to the next thing.

use ss2_platform_api::{InputEvent, KeyCode, PlatformEvent};

use super::{App, Phase};
use crate::coop_showing::{Next, What};
use crate::movie_screen::{self, MovieEnv, MovieScreen};

#[path = "app_extras.rs"]
pub(crate) mod extras;

/// What comes after the movies of a [`MovieScreen`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MovieAfter {
    /// The level's statistics, then `next` loads (or the game goes on where there is none).
    Statistics { next: Option<String> },
    /// The level that waited behind the movies starts.
    Resume,
    /// Nothing: back to where the player was.
    Nothing,
    /// T09-269: the campaign is over; the main menu.
    MainMenu,
}

/// The movies a level's `.nfo` names (`EPISODE_MOVIE`, `INTRO_MOVIE`, `OUTRO_MOVIE`), each if it names one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LevelMovies {
    pub episode: Option<String>,
    pub intro: Option<String>,
    pub outro: Option<String>,
}

impl App {
    /// The environment a movie screen runs in this frame.
    fn movie_env(&mut self) -> MovieEnv<'_> {
        let volume = movie_screen::movie_gain(self.game.audio.movie, self.sound.interface_volume());
        MovieEnv {
            volume,
            vfs: self.levels.shared_vfs(),
            audio: self.sound.movie_audio(),
            renderer: self.renderer.as_mut(),
            window: self.window.as_ref().map_or((1280, 720), |w| w.size()),
            focused: self.window_focused,
            style: self.game.accessibility.subtitle_style([1.0; 3]),
            speech: self.game.speech,
        }
    }

    /// Play `movies` (install paths) and then do `after`. With nothing to play, or with movies off, `after` is done at once.
    pub(crate) fn play_movies(&mut self, movies: Vec<String>, after: MovieAfter) {
        let movies: Vec<String> = movies
            .into_iter()
            .filter(|m| !m.trim().is_empty())
            .collect();
        if !self.movies_on || movies.is_empty() || self.levels.vfs().is_none() {
            self.movies_done(after);
            return;
        }
        self.begin_movies(movies, after);
    }

    /// Play `movies` whether or not the story's are on: the player asked for them (T10-091).
    pub(crate) fn begin_movies(&mut self, movies: Vec<String>, after: MovieAfter) {
        tracing::info!(?movies, ?after, "movies begin");
        self.controls.release_all();
        self.drop_held_scope();
        self.capture_cursor(false);
        self.movie = Some(MovieScreen::new(movies));
        self.movie_after = after;
        self.movie_seat.begin();
    }

    /// T08-171: a host's guests watch these movies together, and he with them (one without a screen counts nobody).
    pub(crate) fn show_to_the_team(&mut self, what: What, movies: &[&Option<String>]) {
        let some = |m: &&Option<String>| m.as_ref().is_some_and(|m| !m.trim().is_empty());
        if let Some(coop) = &mut self.coop
            && movies.iter().any(some)
        {
            coop.open_showing(what);
        }
    }

    /// T08-171: tells the host, or a host himself, how this player stands with the movie that is shown.
    pub(crate) fn tell_part(&mut self) {
        let notice = self.coop.as_ref().and_then(|coop| coop.notice());
        self.movie_seat.hear(notice);
        // Who has no movie of his own (none on his disk, or he came in the middle) waits in front of an empty screen.
        if self.dedicated.is_none()
            && self.is_playing()
            && let Some(number) = (self.coop.as_ref()).and_then(|c| c.shown_before_this_level())
            && !self.movie_seat.is_done_with(number)
        {
            self.begin_movies(Vec::new(), MovieAfter::Resume);
        }
        let playing = matches!(self.phase, Some(Phase::Playing(_)));
        let reading = self.level_end.is_some();
        let Some(coop) = self.coop.as_mut().filter(|_| self.dedicated.is_none()) else {
            return;
        };
        let part = if self.movie.is_some() {
            self.movie_seat.part()
        } else {
            coop.part_without_a_movie(playing, reading)
        };
        coop.set_part(part);
    }

    /// The program's opening movies, once, at the first frame of a run that opens on the menu: `Boot_3rdParty.ogv` where the
    /// install has one and then `Boot.ogv` (the original plays the same two, in that order, before its menu). They are
    /// skipped like the story movies, by the same keys, and `SS2_SKIP_MOVIES=1` turns them off too.
    pub(crate) fn start_boot_movies(&mut self) {
        if !self.boot_movies || self.renderer.is_none() {
            return;
        }
        self.boot_movies = false;
        if self.wizard.is_some() || self.start_level.is_some() {
            return;
        }
        let movies = self
            .levels
            .vfs()
            .map(movie_screen::boot_movies)
            .unwrap_or_default();
        self.play_movies(movies, MovieAfter::Nothing);
    }

    /// The movies a level names.
    pub(crate) fn movies_of_level(&self, level_id: &str) -> LevelMovies {
        self.levels.movies_of(level_id)
    }

    /// The level's exit was taken or the scripts asked for the campaign's end: the level's outro, then the statistics,
    /// then (at the end of the campaign) the ending movie.
    pub(crate) fn level_over(&mut self, next: Option<String>, end_movie: Option<String>) {
        // T09-853: the end may come while a menu is up (a co-op game goes on behind the host's): its movies and
        // statistics take the screen.
        self.state.scene = crate::state::Scene::Playing;
        self.hud.close_netricsa();
        self.close_slots();
        if let Some(movie) = end_movie {
            self.campaign_ending = true;
            self.pending_end_movie = Some(movie).filter(|m| !m.trim().is_empty());
        }
        let outro = match &self.phase {
            Some(Phase::Playing(playing)) => self.movies_of_level(&playing.level_id).outro,
            _ => None,
        };
        self.show_to_the_team(What::Outro, &[&outro]);
        self.play_movies(outro.into_iter().collect(), MovieAfter::Statistics { next });
    }

    /// A new campaign or the next level: its episode and intro movies play before the world starts.
    pub(super) fn play_entry_movies(&mut self) {
        if std::mem::take(&mut self.entry_movies)
            && let Some(Phase::Playing(playing)) = &self.phase
        {
            let id = playing.level_id.clone();
            self.entry_movies_for(&id);
        }
    }

    /// The movies of a level that has just loaded for a new campaign or a level change.
    pub(crate) fn entry_movies_for(&mut self, level_id: &str) {
        let movies = self.movies_of_level(level_id);
        self.play_movies(
            movies.episode.into_iter().chain(movies.intro).collect(),
            MovieAfter::Resume,
        );
    }

    /// The movies have all played (or there were none).
    pub(crate) fn movies_done(&mut self, after: MovieAfter) {
        self.menu_keys.clear();
        match after {
            MovieAfter::Statistics { next } => self.show_statistics(next),
            MovieAfter::Resume => {
                self.controls.release_all();
                self.capture_cursor(true);
            }
            MovieAfter::MainMenu => self.finish_campaign(),
            MovieAfter::Nothing => {
                self.controls.release_all();
                self.capture_cursor(matches!(self.phase, Some(Phase::Playing(_))));
            }
        }
    }

    /// The statistics are left and the campaign has ended: its ending movie plays.
    pub(crate) fn play_pending_end_movie(&mut self) {
        match self.pending_end_movie.take() {
            Some(movie) => self.play_movies(vec![movie], MovieAfter::MainMenu),
            None => self.finish_campaign(),
        }
    }

    /// T09-269: the ending movie is over (or skipped, or there is none): the game is finished and the main menu is back.
    /// "Continue" must not drop into the dead boss's arena, so the automatic saves are removed (stand-in: the original's
    /// exact handling of its chapter save at the end is unread; a finished game offers no automatic "Continue" here).
    /// A co-op host's leave drops the session; a client goes back to the Join form.
    pub(crate) fn finish_campaign(&mut self) {
        // The host may have left first, and the session with him.
        let was_client = std::mem::take(&mut self.campaign_of_host)
            || self.coop.as_ref().is_some_and(|c| c.is_client());
        self.campaign_ending = false;
        if !was_client {
            crate::save_writer::flush();
            // T09-912: only the automatic saves of the game that was played: a host's end leaves the single player's.
            for path in self.automatic_saves() {
                let _ = std::fs::remove_file(ss2_game::save_game::backup_path(&path));
                let _ = std::fs::remove_file(path);
            }
            // The saves the player made of that level are his own and stay; "Continue" does not offer them (T09-912).
            // (Not for a custom level played to its end: that is not the campaign's.)
            if let Some(Phase::Playing(playing)) = &self.phase
                && !self.custom_run
            {
                self.mark_campaign_end(&playing.level_id);
            }
        }
        self.leave_game();
        self.state.scene = crate::state::Scene::Menu;
        self.menu.open_main();
        if was_client {
            self.open_coop_menu();
        }
    }

    /// Once a frame while a movie plays.
    pub(crate) fn advance_movie(&mut self, dt: f32) {
        let Some(mut screen) = self.movie.take() else {
            return;
        };
        let ended = screen.update(f64::from(dt), &mut self.movie_env());
        self.movie_seat.through |= ended;
        self.movie_seat.held = screen.is_held();
        if screen.is_seen() {
            self.movie_seat.seen += dt;
        }
        let what = match self.movie_after {
            MovieAfter::Statistics { .. } => What::Outro,
            MovieAfter::Resume => What::Entry,
            MovieAfter::Nothing | MovieAfter::MainMenu => What::Nothing,
        };
        let notice = (self.coop.as_ref())
            .and_then(|coop| coop.notice().filter(|n| !coop.is_before_this_level(n)));
        let finished = match self.movie_seat.step(what, notice) {
            Next::On { have, need } => {
                let seat = &self.movie_seat;
                let note =
                    crate::hud_view::team_note(self.hud.strings(), have, need, seat.skip, ended);
                screen.write(note, &self.movie_env());
                false
            }
            Next::Over => {
                screen.end(&mut self.movie_env());
                ended
            }
            Next::Alone => {
                // He pressed before the host told of it, or the host is gone.
                if std::mem::take(&mut self.movie_seat.skip) {
                    screen.end(&mut self.movie_env());
                }
                ended
            }
        };
        if finished {
            let after = std::mem::replace(&mut self.movie_after, MovieAfter::Nothing);
            self.movies_done(after);
        } else {
            self.movie = Some(screen);
        }
    }

    /// The window got or lost the focus: the movie that plays stands still without it, sound and all.
    pub(crate) fn movie_follows_focus(&mut self) {
        if let Some(mut screen) = self.movie.take() {
            screen.follow_focus(&self.movie_env());
            self.movie = Some(screen);
        }
    }

    /// Drop every movie at once (the game was left).
    pub(crate) fn stop_movies(&mut self) {
        if let Some(mut screen) = self.movie.take() {
            screen.release(&mut self.movie_env());
        }
        self.movie_after = MovieAfter::Nothing;
        self.pending_end_movie = None;
        self.campaign_ending = false;
        self.campaign_of_host = false;
        self.entry_movies = false;
    }

    /// The input while a movie plays. Returns `true` when the event was taken (everything but the window's own events and
    /// the screenshot key).
    pub(crate) fn movie_event(&mut self, event: &PlatformEvent) -> bool {
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        if matches!(
            input,
            InputEvent::Key {
                key: KeyCode::F12,
                ..
            }
        ) {
            return false;
        }
        if movie_screen::is_skip_input(input)
            && let Some(screen) = &mut self.movie
        {
            // T08-171: with others it is a vote.
            if self.movie_seat.is_with_others() {
                self.movie_seat.skip |= self.movie_seat.through || screen.may_be_skipped();
            } else if screen.request_skip() {
                tracing::info!("the movie is skipped");
            }
        }
        true
    }
}
