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
const ORDERS: &str =
    "status, kick NUMBER, ban NUMBER, map LEVEL, restart, say TEXT, report MARK or quit";
/// The longest mark of a [`Order::Report`].
const LONGEST_MARK: usize = 32;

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
    /// T08-162: what the players voted for last, by seat, and the seconds their word still counts.
    votes: BTreeMap<u8, (Wish, f32)>,
    /// The words of a vote that were written since the last frame.
    asked: Vec<(u8, Word)>,
    /// T08-177: the players may choose the level.
    level_votes: bool,
    /// T08-183: the levels that could not be loaded since the game was last in one, the newest last, and why that one.
    failed: Vec<String>,
    why: String,
    /// The game goes from one level of the campaign to the next, and not where somebody sent it.
    going_on: bool,
    /// What the players are to be told in the next level.
    tell: Option<String>,
    /// The seats of those who are not here now (their line is dead, their game loads): they cannot vote.
    away: Vec<u8>,
}

/// T08-162: what a player writes in the chat of a server to have the chapter started again: nobody sits at the host, whose choice it is.
pub(super) const RESTART_WORD: &str = "!restart";
/// T08-177: this and a player's name: he shall go.
pub(super) const KICK_WORD: &str = "!kick";
/// T08-177: this and a level's name: the game shall go there.
pub(super) const MAP_WORD: &str = "!map";
/// How long such a word counts, seconds.
const VOTE_SECONDS: f32 = 60.0;

/// `--vote-level` (T08-177): the players of the server may choose the level.
const LEVEL_VOTES_FLAG: &str = "--vote-level";
static LEVEL_VOTES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Takes [`LEVEL_VOTES_FLAG`] out of the program's arguments.
pub(crate) fn take_argument(mut args: Vec<String>) -> Vec<String> {
    let before = args.len();
    args.retain(|a| a != LEVEL_VOTES_FLAG);
    let _ = LEVEL_VOTES.set(args.len() < before);
    args
}

/// What was written in the chat, when it is a word of a vote.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Word {
    Restart,
    Kick(String),
    Map(String),
}

/// What somebody votes for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wish {
    Restart,
    /// This level, by its id.
    Level(String),
    /// The player of that name in that seat goes.
    Out(u8, String),
}

fn word(text: &str) -> Option<Word> {
    let text = text.trim();
    let (first, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = rest.trim().to_owned();
    match first.to_ascii_lowercase().as_str() {
        RESTART_WORD if rest.is_empty() => Some(Word::Restart),
        KICK_WORD => Some(Word::Kick(rest)),
        MAP_WORD => Some(Word::Map(rest)),
        _ => None,
    }
}

/// The one of `all` that `wanted` means: the name itself, or the only one that begins with it. `2_1` is not `2_10_...`: after a
/// digit the name has to go on with something else.
fn meant<'a>(wanted: &str, all: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    let wanted = wanted.to_lowercase();
    if let Some(same) = all.clone().find(|n| n.to_lowercase() == wanted) {
        return Some(same);
    }
    let number = wanted.ends_with(|c: char| c.is_ascii_digit());
    let mut begin = all.filter(|n| {
        let name = n.to_lowercase();
        let rest = name.strip_prefix(&wanted);
        rest.is_some_and(|r| !(number && r.starts_with(|c: char| c.is_ascii_digit())))
    });
    begin
        .next()
        .filter(|_| !wanted.is_empty() && begin.next().is_none())
}

impl Wish {
    /// How many of the `seated` have to want it: more than half, without the one who shall go and those who are `away`
    /// (T08-183), and never one alone against another.
    fn needs(&self, seated: &[(u8, String)], away: &[u8]) -> usize {
        let goes = match self {
            Self::Out(slot, _) => Some(*slot),
            _ => None,
        };
        let here = seated.iter().filter(|(s, _)| Some(*s) != goes);
        let more_than_half = here.filter(|(s, _)| !away.contains(s)).count() / 2 + 1;
        more_than_half.max(if goes.is_some() { 2 } else { 1 })
    }

    /// What the server says to `have` votes of the `need` it takes.
    fn told(&self, have: usize, need: usize) -> String {
        let (question, agree) = match self {
            Self::Restart => (
                "Start the chapter again?".to_owned(),
                RESTART_WORD.to_owned(),
            ),
            Self::Level(level) => (format!("Go to {level}?"), format!("{MAP_WORD} {level}")),
            Self::Out(_, name) => (format!("Throw {name} out?"), format!("{KICK_WORD} {name}")),
        };
        if have < need {
            return format!("{question} {have} of {need} votes. To agree, write {agree}");
        }
        match self {
            Self::Restart => "The chapter starts again".to_owned(),
            Self::Level(level) => format!("The game goes to {level}"),
            Self::Out(_, name) => format!("{name} was voted out"),
        }
    }
}

/// What was typed on the server's console.
#[derive(Debug, PartialEq, Eq)]
enum Order {
    Status,
    Kick(u8),
    /// As `kick`, and he is kept out for a while (T08-183).
    Ban(u8),
    /// Another level, or the names of all of them.
    Map(Option<String>),
    /// The chapter again (T08-199), or the level where it has none.
    Restart,
    /// A line in the chat, as the server's own word (T08-199).
    Say(String),
    /// The level and the players on one line for a program (T08-199), with the mark it gave: no player's name or chat in the log can
    /// pass for the answer to a mark nobody else knows.
    Report(String),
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
    let line = line.trim();
    if let Some((_, text)) = line
        .split_once(char::is_whitespace)
        .filter(|(first, _)| *first == "say")
    {
        return Some(Order::Say(text.trim_start().to_owned()));
    }
    let mut words = line.split_whitespace();
    let order = match (words.next()?, words.next()) {
        ("restart", None) => Order::Restart,
        ("report", Some(mark))
            if words.next().is_none()
                && mark.len() <= LONGEST_MARK
                && mark.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            Order::Report(mark.to_owned())
        }
        ("status", None) => Order::Status,
        ("quit" | "exit" | "stop", None) => Order::Quit,
        ("kick", Some(slot)) => slot.parse().map_or(Order::Unknown, Order::Kick),
        ("ban", Some(slot)) => slot.parse().map_or(Order::Unknown, Order::Ban),
        ("map", level) => Order::Map(level.map(str::to_owned)),
        _ => Order::Unknown,
    };
    Some(order)
}

/// The answer to [`Order::Report`]: JSON, with the seat, the name and whether he is away of each player. No `level`: one is loading.
fn report_line(mark: &str, level: &str, players: &[(u8, String, bool)]) -> String {
    let quoted = |text: &str| {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                // The line and paragraph separators too: some programs end a line there.
                c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                    out.push_str(&format!("\\u{:04x}", u32::from(c)));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let players: Vec<String> = players
        .iter()
        .map(|(seat, name, away)| {
            let name = quoted(name);
            format!(r#"{{"seat":{seat},"name":{name},"away":{away}}}"#)
        })
        .collect();
    format!(
        r#"report {mark} {{"level":{},"playing":{},"players":[{}]}}"#,
        quoted(level),
        !level.is_empty(),
        players.join(",")
    )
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

    /// The level `id` could not be loaded (T08-183).
    pub(super) fn did_not_load(&mut self, id: &str, why: &str) {
        self.failed.push(id.to_owned());
        why.clone_into(&mut self.why);
    }

    /// Where the game goes after a level that could not be loaded: on in the campaign (the `levels`, in their order) when it was
    /// on its way there, else back to where it was, else to the first level. `None` when none of these can be loaded either.
    fn after_failure(&self, levels: &[String]) -> Option<Place> {
        let last = self.failed.last()?;
        let begun = |level: &String| Place {
            level: level.clone(),
            chapter: None,
        };
        let later = levels.iter().skip_while(|l| *l != last).skip(1);
        let mut to = later
            .filter(|_| self.going_on)
            .map(begun)
            .chain([self.place.clone(), begun(&self.first)]);
        to.find(|p| !p.level.is_empty() && !self.failed.contains(&p.level))
    }

    /// T08-162: what the player in `slot` wrote; a [`Word`] is a vote.
    pub(super) fn heard(&mut self, slot: PlayerSlot, text: &str) {
        self.asked.extend(word(text).map(|w| (slot.0, w)));
    }

    /// What the word of the player in seat `by` means among the `seated` and the game's `levels`.
    ///
    /// # Errors
    /// Why it is no vote, for the chat.
    fn wish(
        &self,
        by: u8,
        word: Word,
        seated: &[(u8, String)],
        levels: &[String],
    ) -> Result<Wish, String> {
        match word {
            Word::Restart => Ok(Wish::Restart),
            Word::Map(_) if !self.level_votes => {
                Err("This server does not let its players choose the level".to_owned())
            }
            Word::Map(wanted) => meant(&wanted, levels.iter().map(String::as_str))
                .map(|level| Wish::Level(level.to_owned()))
                .ok_or_else(|| {
                    format!("Which level? Write {MAP_WORD} and the beginning of its name, like {MAP_WORD} 1_2")
                }),
            Word::Kick(wanted) => {
                let mut others = seated.iter().filter(|(slot, _)| *slot != by);
                let name = meant(&wanted, others.clone().map(|(_, name)| name.as_str()));
                let found = name.and_then(|n| others.find(|(_, name)| name == n));
                let (slot, name) = found.ok_or_else(|| {
                    format!("Who? Write {KICK_WORD} and the name of another player")
                })?;
                if seated.len() < 3 {
                    return Err("It takes two players to vote a third one out".to_owned());
                }
                Ok(Wish::Out(*slot, name.clone()))
            }
        }
    }

    /// Lets `dt` seconds pass for the votes of the `seated`, and counts the new ones: what the server says to each, and what was
    /// decided.
    fn count(
        &mut self,
        dt: f32,
        seated: &[(u8, String)],
        levels: impl FnOnce() -> Vec<String>,
    ) -> (Vec<String>, Option<Wish>) {
        self.votes.retain(|slot, (wish, left)| {
            *left -= dt;
            let is_there = |s: &u8, n: Option<&String>| {
                seated
                    .iter()
                    .any(|(slot, name)| slot == s && n.is_none_or(|n| n == name))
            };
            let still = match wish {
                Wish::Out(who, name) => is_there(who, Some(name)),
                _ => true,
            };
            *left > 0.0 && still && is_there(slot, None)
        });
        let asked = std::mem::take(&mut self.asked);
        let levels = if asked.is_empty() {
            Vec::new()
        } else {
            levels()
        };
        let mut said = Vec::new();
        for (by, word) in asked {
            if !seated.iter().any(|(slot, _)| *slot == by) {
                continue;
            }
            let wish = match self.wish(by, word, seated, &levels) {
                Ok(wish) => wish,
                Err(why) => {
                    said.push(why);
                    continue;
                }
            };
            let before = self.votes.insert(by, (wish.clone(), VOTE_SECONDS));
            if before.is_some_and(|(b, _)| b == wish) {
                continue;
            }
            let (have, need) = self.state_of(&wish, seated);
            said.push(wish.told(have, need));
            if have >= need {
                self.forget_votes();
                return (said, Some(wish));
            }
        }
        // T08-185: somebody left or went away, and those who want it are enough now.
        let enough = self.votes.values().map(|(wish, _)| wish).find(|wish| {
            let (have, need) = self.state_of(wish, seated);
            have >= need
        });
        if let Some(wish) = enough.cloned() {
            let (have, need) = self.state_of(&wish, seated);
            said.push(wish.told(have, need));
            self.forget_votes();
            return (said, Some(wish));
        }
        (said, None)
    }

    /// How many of the `seated` who are not away want `wish`, and how many it takes.
    fn state_of(&self, wish: &Wish, seated: &[(u8, String)]) -> (usize, usize) {
        let votes = self
            .votes
            .iter()
            .filter(|(slot, _)| !self.away.contains(slot));
        let have = votes.filter(|(_, (w, _))| w == wish).count();
        (have, wish.needs(seated, &self.away))
    }

    fn forget_votes(&mut self) {
        self.votes.clear();
        self.asked.clear();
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
            if self.place_file().is_none() {
                tracing::warn!(
                    "this account has no folder for its options: where the game is cannot be written down"
                );
            }
            tracing::info!("no game of this server is written down: it starts with {wanted}");
        }
        let first = self.level_named(&wanted).ok_or_else(|| {
            let names = self.level_names().join(", ");
            format!("the game has no level {wanted:?}. It has {names}")
        })?;
        self.serve_from(first);
        Ok(())
    }

    fn level_names(&self) -> Vec<String> {
        let all = self.levels.entries().into_iter().map(|e| e.id);
        all.filter(|id| id != TEST_ROOM_ID).collect()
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
            server.going_on = false;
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
            level_votes: LEVEL_VOTES.get().copied().unwrap_or_default(),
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
                // A line that is no UTF-8 is an unknown order, not the console's end.
                for line in std::io::stdin().lock().split(b'\n').map_while(Result::ok) {
                    if say
                        .send(String::from_utf8_lossy(&line).into_owned())
                        .is_err()
                    {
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
            Some(Order::Ban(slot)) => {
                if self.coop.as_mut().and_then(|c| c.ban(slot)).is_none() {
                    tracing::info!("nobody has the number {slot}");
                }
            }
            Some(Order::Map(Some(name))) => match self.level_named(&name) {
                Some(level) => self.change_level(level),
                None => tracing::info!("the game has no level {name:?}: type map for their names"),
            },
            Some(Order::Map(None)) => {
                tracing::info!("the levels: {}", self.level_names().join(", "));
            }
            Some(Order::Restart) => {
                let level = match (&self.phase, &self.dedicated) {
                    (Some(Phase::Playing(p)), _) => p.level_id.clone(),
                    (_, Some(server)) if self.level_end.is_some() => server.place.level.clone(),
                    _ => {
                        tracing::info!("nothing to start again: a level is loading");
                        return;
                    }
                };
                self.start_again(level);
            }
            Some(Order::Say(text)) => match &mut self.phase {
                Some(Phase::Playing(p)) => p.session.chat(PlayerSlot::HOST, &text),
                _ => tracing::info!("nobody hears it: a level is loading"),
            },
            Some(Order::Report(mark)) => {
                let (mut level, mut players) = ("", Vec::new());
                if let Some(Phase::Playing(p)) = &self.phase {
                    level = &p.level_id;
                    players.extend(p.session.seated().into_iter().map(|slot| {
                        let name = p.session.player_name(slot).unwrap_or("").to_owned();
                        (slot.0, name, p.session.is_away(slot))
                    }));
                }
                tracing::info!("{}", report_line(&mark, level, &players));
            }
            Some(Order::Unknown) => tracing::info!("unknown: type {ORDERS}"),
        }
    }

    /// The chapter again, or the `level` from its start where there is none to go back to (the statistics stand there, for example).
    fn start_again(&mut self, level: String) {
        if self.level_end.is_some() || !self.restart_chapter() {
            self.change_level(level);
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
                server.going_on = true;
                self.leave_statistics();
            }
            return;
        }
        match &mut self.phase {
            Some(Phase::Playing(playing)) => {
                let world = playing.session.gameplay();
                let chapter = world.current_chapter().and_then(|c| world.entity_name(c));
                server.is_at(&playing.level_id, chapter);
                server.failed.clear();
                server.going_on = false;
                // Nobody looks at these here; the clients have copies of their own.
                let _ = playing.session.take_combat_fx();
                // T08-146: nor does anyone play the body's grab and throw.
                let _ = playing.session.take_body_terms();
                let _ = playing.session.gameplay_mut().take_effect_events();
                playing.session.set_level_votes(server.level_votes);
                if !playing.session.game_over() {
                    server.waited = 0.0;
                    let named = |slot: PlayerSlot| {
                        let name = playing.session.player_name(slot).unwrap_or("");
                        (slot.0, name.to_owned())
                    };
                    let slots = playing.session.seated();
                    let away = slots.iter().filter(|s| playing.session.is_away(**s));
                    server.away = away.map(|s| s.0).collect();
                    let somebody_hears = slots.len() > server.away.len();
                    // T08-192: who is still loading the level comes in a moment: nothing is decided as if they were not there.
                    let loading = self.coop.as_ref().map(|c| c.loading());
                    let loading = loading.unwrap_or_default();
                    server.away.retain(|slot| !loading.contains(slot));
                    let seated: Vec<_> = slots.into_iter().map(named).collect();
                    if somebody_hears && let Some(line) = server.tell.take() {
                        playing.session.chat(PlayerSlot::HOST, &line);
                    }
                    let levels = || {
                        let all = self.levels.entries().into_iter().map(|e| e.id);
                        all.filter(|id| id != TEST_ROOM_ID).collect()
                    };
                    let (said, decided) = server.count(dt, &seated, levels);
                    for line in said {
                        playing.session.chat(PlayerSlot::HOST, &line);
                    }
                    let here = playing.level_id.clone();
                    match decided {
                        None => {}
                        Some(Wish::Restart) => {
                            tracing::info!("the players start the chapter again");
                            self.start_again(here);
                        }
                        Some(Wish::Level(level)) => {
                            tracing::info!("the players chose the level");
                            self.change_level(level);
                        }
                        Some(Wish::Out(slot, _)) => {
                            let _ = self.coop.as_mut().and_then(|c| c.vote_out(slot));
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
            // T08-183: the server ended here and took everybody's game with it; one that goes on where it was (`--level last`) came
            // back to the same broken level again and again.
            Some(Phase::Picking(_)) => {
                let levels: Vec<String> = (self.levels.entries().into_iter())
                    .map(|e| e.id)
                    .filter(|id| id != TEST_ROOM_ID)
                    .collect();
                if let Some(place) = server.after_failure(&levels) {
                    let failed = server.failed.last().map_or("", String::as_str);
                    server.tell = Some(format!("{failed} could not be loaded"));
                    tracing::info!("the game goes on in {}", place.level);
                    self.start_chapter = place.chapter;
                    self.start_level = Some(place.level);
                } else {
                    let failed = server.failed.last().map_or("the level", String::as_str);
                    self.failure = Some(format!("{failed} did not load: {}", server.why));
                    self.exit = true;
                }
            }
            _ => server.forget_votes(),
        }
    }
}

#[cfg(test)]
#[path = "app_dedicated_tests.rs"]
mod tests;
