//! The dedicated server (T08-004): `ss2-app --dedicated` hosts a co-op game nobody plays on this machine, without a
//! window, a GPU or a sound device.
//!
//! It is the same [`App`] as the game's, stepped by a loop of its own instead of the window's, so a server plays by the
//! rules, the level changes and the network of a host at home. What a host's player decides with a key is decided here
//! by a clock: the statistics are left after [`STATISTICS_SECONDS`], a team out of lives goes on from its chapter after
//! [`GAME_OVER_SECONDS`], and after the campaign's end the first level starts again. The world stands while nobody is
//! connected. The server writes down where the game is ([`Place`]), so that it can go on from there after a restart.

use std::collections::BTreeMap;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ss2_game::coop::PlayerSlot;
use ss2_platform_api::{AppControl, AppHandler as _, FrameInfo};

use super::{App, FIRST_LEVEL, Phase};
use crate::coop_runtime::CoopRole;
use crate::play::TEST_ROOM_ID;

/// The server's frame: one step of the game (`TICK_HZ`).
const FRAME: Duration = Duration::from_micros(1_000_000 / ss2_game::coop::TICK_HZ as u64);
/// The frame while nobody is connected (T08-133): the world stands and only a newcomer's first word is waited for. Four ticks, which
/// the host's loop still catches up with.
const RESTING_FRAME: Duration = Duration::from_micros(4 * FRAME.as_micros() as u64);
/// The longest frame the game is told of, after a stall.
const LONGEST_FRAME: Duration = Duration::from_millis(250);
/// How long the players read the statistics of a level before the next one starts (chosen).
const STATISTICS_SECONDS: f32 = 15.0;
/// How long a team lies dead with no lives left before it goes on (chosen).
const GAME_OVER_SECONDS: f32 = 8.0;

/// What can be typed on the server's console.
const ORDERS: &str = "status, kick NUMBER, map LEVEL or quit";

/// `--level last`: go on where the game was when the server ended (T08-140).
const LAST: &str = "last";

/// Where the game of a server is: what it writes down, for the server that is started after it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Place {
    level: String,
    /// The chapter the players have got to; none before the first of them came.
    chapter: Option<String>,
}

impl Place {
    /// The file beside the settings; servers on other ports have others.
    fn file(folder: &Path, port: u16) -> PathBuf {
        folder.join(format!("server-{port}.toml"))
    }

    fn render(&self) -> String {
        let clean = |s: &str| s.replace(['"', '\n', '\r'], "");
        let mut out =
            String::from("# Where the game of this server is (--level last goes on there).\n");
        out.push_str(&format!("level = \"{}\"\n", clean(&self.level)));
        if let Some(chapter) = &self.chapter {
            out.push_str(&format!("chapter = \"{}\"\n", clean(chapter)));
        }
        out
    }

    fn parse(text: &str) -> Option<Self> {
        let value = |key: &str| {
            let mut lines = text.lines().filter_map(|line| line.split_once('='));
            let (_, value) = lines.find(|(k, _)| k.trim() == key)?;
            Some(value.trim().trim_matches('"').to_owned()).filter(|v| !v.is_empty())
        };
        Some(Self {
            level: value("level")?,
            chapter: value("chapter"),
        })
    }
}

/// What the server remembers besides the game.
#[derive(Debug, Default)]
pub(super) struct Dedicated {
    /// The level the server was started with, and starts again after the campaign.
    first: String,
    /// Seconds the statistics have been up, or the team has been out of lives.
    waited: f32,
    /// Where the game was last seen, and the file that says so.
    place: Place,
    place_file: Option<PathBuf>,
    /// T08-162: the players who want the chapter started again, by seat, and the seconds their word still counts.
    votes: BTreeMap<u8, f32>,
    /// Somebody new is among them.
    voted: bool,
}

/// T08-162: what a player writes in the chat of a server to have the chapter started again: nobody sits at the host, whose choice it is.
pub(super) const RESTART_WORD: &str = "!restart";
/// How long such a word counts, seconds.
const VOTE_SECONDS: f32 = 60.0;

/// What was typed on the server's console.
#[derive(Debug, PartialEq, Eq)]
enum Order {
    Status,
    Kick(u8),
    /// Another level, or the names of all of them.
    Map(Option<String>),
    Quit,
    Unknown,
}

/// Ctrl+C, and what a service manager stops a program with, say `quit` (T08-020b): the players are told, and do not wait
/// for a time-out.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn quit_on_signal(say: mpsc::Sender<String>) {
    let quit = move || {
        let _ = say.send("quit".to_owned());
    };
    if let Err(e) = ctrlc::set_handler(quit) {
        tracing::warn!(error = %e, "Ctrl+C will end the server without telling the players");
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn quit_on_signal(_say: mpsc::Sender<String>) {}

fn order(line: &str) -> Option<Order> {
    let mut words = line.split_whitespace();
    let order = match (words.next()?, words.next()) {
        ("status", None) => Order::Status,
        ("quit" | "exit" | "stop", None) => Order::Quit,
        ("kick", Some(slot)) => slot.parse().map_or(Order::Unknown, Order::Kick),
        ("map", level) => Order::Map(level.map(str::to_owned)),
        _ => Order::Unknown,
    };
    Some(order)
}

impl Dedicated {
    /// The game is in `chapter` of `level` now: written down when it is news. A level nobody has begun yet has no chapter.
    fn is_at(&mut self, level: &str, chapter: Option<&str>) {
        let same = self.place.level == level;
        if same && (chapter.is_none() || self.place.chapter.as_deref() == chapter) {
            return;
        }
        self.place = Place {
            level: level.to_owned(),
            chapter: chapter.map(str::to_owned),
        };
        if let Some(file) = &self.place_file
            && let Err(e) =
                crate::write_trouble::write_replacing(file, self.place.render().as_bytes())
        {
            // The next chapter is tried again (T08-162): a disk that was full for a minute is no reason to forget the rest.
            tracing::warn!(error = %e, "cannot write down where the game is: {}", file.display());
        }
    }

    /// T08-162: what the player in `slot` wrote; [`RESTART_WORD`] is a vote.
    pub(super) fn heard(&mut self, slot: PlayerSlot, text: &str) {
        if text.trim().eq_ignore_ascii_case(RESTART_WORD) {
            self.voted |= self.votes.insert(slot.0, VOTE_SECONDS).is_none();
        }
    }

    /// Lets `dt` seconds pass for the votes of the players in `seated`: how many there are and how many it takes, when one is new.
    fn count(&mut self, dt: f32, seated: &[PlayerSlot]) -> Option<(usize, usize)> {
        self.votes.retain(|slot, left| {
            *left -= dt;
            *left > 0.0 && seated.contains(&PlayerSlot(*slot))
        });
        std::mem::take(&mut self.voted).then(|| (self.votes.len(), seated.len() / 2 + 1))
    }

    fn forget_votes(&mut self) {
        self.votes.clear();
        self.voted = false;
    }
}

impl App {
    /// Make this app a server that starts with `level` (the campaign's first one when none is named, where the game was
    /// for [`LAST`]).
    ///
    /// # Errors
    /// There is no game data, or no such level in it.
    pub(super) fn make_dedicated(&mut self, level: Option<String>) -> Result<(), String> {
        if self.levels.vfs().is_none() {
            return Err("a server needs the game's files: name their folder with --data".into());
        }
        let mut wanted = level.unwrap_or_else(|| FIRST_LEVEL.to_owned());
        if wanted.eq_ignore_ascii_case(LAST) {
            wanted = FIRST_LEVEL.to_owned();
            if let Some(place) = self.place_file().and_then(|f| self.last_place(&f)) {
                self.serve_from(FIRST_LEVEL.to_owned());
                self.go_on_at(place);
                return Ok(());
            }
            tracing::info!("no game of this server is written down: it starts with {wanted}");
        }
        let first = self
            .level_named(&wanted)
            .ok_or_else(|| format!("the game has no level {wanted:?}"))?;
        self.serve_from(first);
        Ok(())
    }

    /// The level of that name, however its letters are written.
    fn level_named(&self, name: &str) -> Option<String> {
        let mut entries = self.levels.entries().into_iter();
        entries
            .find(|e| e.id.eq_ignore_ascii_case(name))
            .map(|e| e.id)
    }

    /// The players go to another level, or start this one again (T08-138). They begin it as a level that is chosen, without
    /// the weapons of the one they leave.
    fn change_level(&mut self, level: String) {
        tracing::info!("the game goes to {level}");
        self.drop_pending_carry();
        self.campaign_ending = false;
        self.pending_end_movie = None;
        if let Some(server) = &mut self.dedicated {
            server.waited = 0.0;
        }
        self.start_level = Some(level);
    }

    fn serve_from(&mut self, first: String) {
        self.wizard = None;
        self.movies_on = false;
        self.boot_movies = false;
        // A server's game is nobody's save.
        self.save_dir = None;
        self.start_level = Some(first.clone());
        self.dedicated = Some(Dedicated {
            first,
            place_file: self.place_file(),
            ..Dedicated::default()
        });
    }

    fn place_file(&self) -> Option<PathBuf> {
        let args = match &self.coop_menu_args {
            Some(args) => args,
            None => crate::coop_app::requested()?,
        };
        let CoopRole::Host { port } = args.role else {
            return None;
        };
        Some(Place::file(self.options_path.as_deref()?.parent()?, port))
    }

    /// Where the server before this one had got to, in a level that is there.
    fn last_place(&self, file: &Path) -> Option<Place> {
        let mut place = Place::parse(&std::fs::read_to_string(file).ok()?)?;
        place.level = self.level_named(&place.level)?;
        Some(place)
    }

    fn go_on_at(&mut self, place: Place) {
        tracing::info!(
            "the game goes on in {}, {}",
            place.level,
            place.chapter.as_deref().unwrap_or("from its start")
        );
        self.start_level = Some(place.level.clone());
        self.start_chapter.clone_from(&place.chapter);
        if let Some(server) = &mut self.dedicated {
            server.place = place;
        }
    }

    /// Run the server until it is told to stop.
    pub(super) fn serve(&mut self) -> Result<(), String> {
        let (say, said) = mpsc::channel();
        quit_on_signal(say.clone());
        std::thread::Builder::new()
            .name("ss2-console".into())
            .spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    if say.send(line).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("cannot read the console: {e}"))?;
        tracing::info!("dedicated server: type {ORDERS} (Ctrl+C)");
        let rules = self.game.changed_rules();
        tracing::info!(
            "the rules of the game: {} difficulty, {}",
            self.game.gameplay.difficulty.name(),
            if rules.is_empty() {
                "the rest as usual".to_owned()
            } else {
                rules.join(", ")
            }
        );
        let mut last = Instant::now();
        let mut due = last;
        for index in 0.. {
            while let Ok(line) = said.try_recv() {
                self.obey(&line);
            }
            let now = Instant::now();
            let delta = (now - last).min(LONGEST_FRAME);
            last = now;
            if self.frame(&FrameInfo { index, delta }) == AppControl::Exit {
                break;
            }
            due += self.server_frame();
            let now = Instant::now();
            match due.checked_duration_since(now) {
                Some(left) => std::thread::sleep(left),
                // Behind: the next frame is longer, there is nothing to catch up with sleeping less.
                None => due = now,
            }
        }
        Ok(())
    }

    /// How long the server's next frame is.
    fn server_frame(&self) -> Duration {
        let empty = self.coop.as_ref().is_some_and(|c| c.nobody_connected());
        if empty && self.level_end.is_none() && matches!(self.phase, Some(Phase::Playing(_))) {
            RESTING_FRAME
        } else {
            FRAME
        }
    }

    fn obey(&mut self, line: &str) {
        match order(line) {
            None => {}
            Some(Order::Quit) => self.exit = true,
            Some(Order::Status) => {
                let level = match &self.phase {
                    Some(Phase::Playing(p)) => p.level_id.as_str(),
                    _ => "loading",
                };
                let status = self.coop.as_ref().map(|c| c.status()).unwrap_or_default();
                tracing::info!("{level}: {status}");
                if let Some(Phase::Playing(p)) = &self.phase {
                    for slot in p.session.seated() {
                        let name = p.session.player_name(slot).unwrap_or("");
                        tracing::info!("  {} {name}", slot.0);
                    }
                }
            }
            Some(Order::Kick(slot)) => {
                if self.coop.as_mut().and_then(|c| c.kick(slot)).is_none() {
                    tracing::info!("nobody has the number {slot}");
                }
            }
            Some(Order::Map(Some(name))) => match self.level_named(&name) {
                Some(level) => self.change_level(level),
                None => tracing::info!("the game has no level {name:?}: type map for their names"),
            },
            Some(Order::Map(None)) => {
                let entries = self.levels.entries().into_iter().map(|e| e.id);
                let names: Vec<_> = entries.filter(|id| id != TEST_ROOM_ID).collect();
                tracing::info!("the levels: {}", names.join(", "));
            }
            Some(Order::Unknown) => tracing::info!("unknown: type {ORDERS}"),
        }
    }

    /// What a host's player would decide, once a frame before the game's own step.
    pub(super) fn dedicated_tick(&mut self, dt: f32) {
        let Some(server) = &mut self.dedicated else {
            return;
        };
        if let Some(end) = &mut self.level_end {
            server.forget_votes();
            // T08-171: the statistics' time begins when nobody watches the level's last movie any more.
            if !self.coop.as_ref().is_some_and(|c| c.is_showing()) {
                server.waited += dt;
            }
            if server.waited >= STATISTICS_SECONDS {
                server.waited = 0.0;
                if end.next.is_none() {
                    end.next = Some(server.first.clone());
                    self.campaign_ending = false;
                    self.pending_end_movie = None;
                }
                self.leave_statistics();
            }
            return;
        }
        match &mut self.phase {
            Some(Phase::Playing(playing)) => {
                let world = playing.session.gameplay();
                let chapter = world.current_chapter().and_then(|c| world.entity_name(c));
                server.is_at(&playing.level_id, chapter);
                // Nobody looks at these here; the clients have copies of their own.
                let _ = playing.session.take_combat_fx();
                // T08-146: nor does anyone play the body's grab and throw.
                let _ = playing.session.take_body_terms();
                let _ = playing.session.gameplay_mut().take_effect_events();
                if !playing.session.game_over() {
                    server.waited = 0.0;
                    let Some((have, need)) = server.count(dt, &playing.session.seated()) else {
                        return;
                    };
                    let again = have >= need;
                    let said = if again {
                        "The chapter starts again".to_owned()
                    } else {
                        format!(
                            "Start the chapter again? {have} of {need} votes. To agree, write {RESTART_WORD}"
                        )
                    };
                    playing.session.chat(PlayerSlot::HOST, &said);
                    if again {
                        server.forget_votes();
                        let level = playing.level_id.clone();
                        tracing::info!("the players start the chapter again");
                        if !self.restart_chapter() {
                            self.change_level(level);
                        }
                    }
                    return;
                }
                server.forget_votes();
                server.waited += dt;
                if server.waited >= GAME_OVER_SECONDS {
                    server.waited = 0.0;
                    tracing::info!("the team is out of lives: it goes on from its chapter");
                    self.continue_after_game_over();
                }
            }
            Some(Phase::Picking(_)) => {
                self.failure = Some("the level did not load".into());
                self.exit = true;
            }
            _ => server.forget_votes(),
        }
    }
}

#[cfg(test)]
#[path = "app_dedicated_tests.rs"]
mod tests;
