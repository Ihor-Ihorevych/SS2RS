//! Recordings of a joined co-op game (T08-025b, `docs/REPLAY.md`): everything the host told this machine and every input its
//! player stepped, in the order the game took them in, in the file format of [`ss2_net::replay`].
//!
//! Played back, the file takes the place of the network under the same client loop: a tick of the recording is one tick of the
//! game, with the recorded input, and what the host said before that tick is heard before it. So the played game does what the
//! recorded one did, on the code of the build that plays it. The host's own game is not recorded.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use ss2_game::coop::{MAX_PLAYERS, NetInput, TICK_HZ, held};
use ss2_net::replay::{Limits, Record, Replay, ReplayEnd, ReplayHeader, ReplayWriter};
use ss2_transport::delta::{apply_moved, encode_moved};

use crate::coop_net::{handshake, mod_hash};
use crate::coop_runtime::{ClientLinkEvent, decode_input};

/// What a file of ours ends in.
pub(crate) const EXTENSION: &str = "ss2replay";
/// What an address starts with that names a file and no host.
pub(crate) const ADDRESS: &str = "recording:";
/// How many recordings are kept: a new one takes the place of the oldest.
const KEPT: usize = 10;
/// Where a recording ends by itself, so that a forgotten switch fills no disk (hours of play).
const MOST_BYTES: u64 = 512 * 1024 * 1024;
/// The largest state of the world a file may hold (a snapshot of the largest levels is far below 1 MiB).
const MOST_SNAPSHOT: usize = 4 * 1024 * 1024;
/// How often what was recorded is handed to the system, in ticks: a crash loses no more.
const FLUSH_TICKS: u32 = TICK_HZ;

/// Whether the next game that is joined is recorded (the Network page), and where to.
static WANTED: AtomicBool = AtomicBool::new(false);
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether the games joined from now on are recorded.
pub(crate) fn set_wanted(on: bool) {
    WANTED.store(on, Ordering::Relaxed);
}

/// Where recordings go; without a folder none is made.
pub(crate) fn set_folder(dir: Option<PathBuf>) {
    *FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = dir;
}

/// The recording of a game about to be joined by the player `name`, when he wants one.
pub(crate) fn start(name: &str) -> Option<Recorder> {
    if !WANTED.load(Ordering::Relaxed) {
        return None;
    }
    let dir = FOLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    match Recorder::create(&dir, name) {
        Ok(recorder) => Some(recorder),
        Err(e) => {
            crate::write_trouble::failed(crate::write_trouble::Kind::Recording, &dir, &e);
            None
        }
    }
}

/// The kinds of what a record of the host's words starts with.
mod kind {
    pub(super) const CONNECTED: u8 = 0;
    pub(super) const ANOTHER_HOST: u8 = 1;
    pub(super) const REFUSED: u8 = 2;
    pub(super) const DISCONNECTED: u8 = 3;
    pub(super) const EVENT: u8 = 4;
    /// Host tick, acknowledged input, then the state as it differs from the one before.
    pub(super) const SNAPSHOT: u8 = 5;
    /// The host's word on a showing (T08-171), when it changes.
    pub(super) const WORD: u8 = 6;
}

/// A game being recorded.
pub(crate) struct Recorder {
    writer: Option<ReplayWriter>,
    out: Box<dyn Write + Send>,
    path: PathBuf,
    tick: u32,
    before: Vec<u8>,
    word: Option<u32>,
    bytes: u64,
    /// The folder of a recording whose host has not let the player in yet (T08-185): no old one goes for it, and it does not stay
    /// if he never does.
    waiting: Option<PathBuf>,
}

impl Recorder {
    /// A recording in the folder `dir`, which counts from when the host lets the player in.
    pub(crate) fn create(dir: &Path, name: &str) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let path = dir.join(format!("co-op-{since}.{EXTENSION}"));
        let file = File::create_new(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        tracing::info!("co-op: this game is recorded in {}", path.display());
        crate::write_trouble::fine(crate::write_trouble::Kind::Recording);
        let mut made = Self::over(Box::new(BufWriter::new(file)), path, name)?;
        made.waiting = Some(dir.to_owned());
        Ok(made)
    }

    /// A recording into `out`.
    pub(crate) fn over(
        out: Box<dyn Write + Send>,
        path: PathBuf,
        name: &str,
    ) -> Result<Self, String> {
        let writer = ReplayWriter::new(header(name)).map_err(|e| e.to_string())?;
        Ok(Self {
            writer: Some(writer),
            out,
            path,
            tick: 0,
            before: Vec::new(),
            word: None,
            bytes: 0,
            waiting: None,
        })
    }

    /// What the link told the game at once.
    pub(crate) fn heard(&mut self, events: &[ClientLinkEvent], word: Option<u32>) {
        for event in events {
            let mut data = Vec::new();
            match event {
                ClientLinkEvent::Connected { slot } => {
                    if let Some(dir) = self.waiting.take() {
                        make_room(&dir);
                    }
                    data.extend([kind::CONNECTED, *slot]);
                }
                ClientLinkEvent::AnotherHost => data.push(kind::ANOTHER_HOST),
                // The reasons may name a host: they are not kept.
                ClientLinkEvent::Refused { .. } => data.push(kind::REFUSED),
                ClientLinkEvent::Disconnected { .. } => data.push(kind::DISCONNECTED),
                ClientLinkEvent::Event { bytes } => {
                    data.push(kind::EVENT);
                    data.extend_from_slice(bytes);
                }
                ClientLinkEvent::Snapshot {
                    tick,
                    acked_input_tick,
                    bytes,
                } => {
                    data.push(kind::SNAPSHOT);
                    data.extend(tick.to_le_bytes());
                    data.extend(acked_input_tick.to_le_bytes());
                    data.extend(encode_moved(&self.before, bytes));
                    self.before.clone_from(bytes);
                }
            }
            self.put(Record::Event {
                tick: self.tick.into(),
                data,
            });
        }
        if let Some(now) = word.filter(|_| word != self.word) {
            self.word = word;
            let mut data = vec![kind::WORD];
            data.extend(now.to_le_bytes());
            self.put(Record::Event {
                tick: self.tick.into(),
                data,
            });
        }
    }

    /// The game stepped its player's `tick` with the input `bytes`.
    pub(crate) fn stepped(&mut self, tick: u32, bytes: &[u8]) {
        self.tick = tick;
        self.put(Record::Input {
            tick: tick.into(),
            player: 0,
            data: bytes.to_vec(),
        });
        if tick.is_multiple_of(FLUSH_TICKS) {
            self.save();
        }
    }

    fn put(&mut self, record: Record) {
        let Some(writer) = &mut self.writer else {
            return;
        };
        if let Err(e) = writer.push(record) {
            self.stop(&e.to_string());
        }
    }

    /// Hands what is recorded so far to the system.
    fn save(&mut self) {
        let Some(writer) = &mut self.writer else {
            return;
        };
        let bytes = writer.drain();
        self.bytes += bytes.len() as u64;
        if let Err(e) = self.out.write_all(&bytes).and_then(|()| self.out.flush()) {
            crate::write_trouble::failed(crate::write_trouble::Kind::Recording, &self.path, &e);
            self.stop(&e.to_string());
        } else if self.bytes > MOST_BYTES {
            self.stop("it is as long as a recording gets");
        }
    }

    /// The game goes on without a recording; what there is stays.
    fn stop(&mut self, why: &str) {
        tracing::warn!("co-op: the recording ends here: {why}");
        self.finish();
    }

    fn finish(&mut self) {
        if let Some(writer) = self.writer.take() {
            let rest = writer.finish();
            let done = self.out.write_all(&rest).and_then(|()| self.out.flush());
            match done {
                Ok(()) => tracing::info!("co-op: recorded in {}", self.path.display()),
                Err(e) => tracing::warn!("co-op: the end of the recording is missing: {e}"),
            }
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.finish();
        if self.waiting.is_some() {
            // The file is let go of first: Windows removes none that is open.
            self.out = Box::new(std::io::sink());
            if let Err(e) = std::fs::remove_file(&self.path) {
                tracing::warn!(
                    "co-op: an empty recording stays ({}): {e}",
                    self.path.display()
                );
            }
        }
    }
}

/// What a recording says of the build and the game it was made in.
fn header(name: &str) -> ReplayHeader {
    let ours = handshake();
    ReplayHeader {
        build: format!("ss2rs {}", env!("CARGO_PKG_VERSION")),
        protocol: crate::coop_net::WIRE_REVISION.into(),
        schema_hash: ours.schema_hash,
        tick_hz: TICK_HZ,
        seed: 0,
        map: String::new(),
        players: 1,
        meta: vec![
            ("name".to_owned(), name.chars().take(32).collect()),
            ("mods".to_owned(), format!("{:016x}", mod_hash())),
        ],
    }
}

/// The recordings in `dir`, the oldest first, each with when it was made (milliseconds since 1970). Only files with a name as ours
/// are looked at.
fn ours_in(dir: &Path) -> Vec<(u128, PathBuf)> {
    let mut ours: Vec<(u128, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((number_of(&e.file_name().into_string().ok()?)?, e.path())))
        .collect();
    ours.sort();
    ours
}

/// The recordings there are, the newest first, each with when it was made (T08-025c).
pub(crate) fn all() -> Vec<(PathBuf, std::time::SystemTime)> {
    let folder = FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    folder.as_deref().map(newest_first).unwrap_or_default()
}

fn newest_first(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let made = |ms: u128| {
        let since = std::time::Duration::from_millis(ms.try_into().ok()?);
        std::time::UNIX_EPOCH.checked_add(since)
    };
    let ours = ours_in(dir).into_iter().rev();
    ours.filter_map(|(ms, path)| Some((path, made(ms)?)))
        .collect()
}

/// Deletes the oldest recordings in `dir` beyond the [`KEPT`] newest.
fn make_room(dir: &Path) {
    let ours = ours_in(dir);
    let over = ours.len().saturating_sub(KEPT);
    for (_, path) in ours.into_iter().take(over) {
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!("co-op: an old recording stays ({}): {e}", path.display());
        }
    }
}

/// When a file of ours was made, by its name.
fn number_of(file: &str) -> Option<u128> {
    file.strip_prefix("co-op-")?
        .strip_suffix(EXTENSION)?
        .strip_suffix('.')?
        .parse()
        .ok()
}

/// One thing the host said.
enum Heard {
    Event(ClientLinkEvent),
    Word(u32),
}

/// A recording being played.
#[derive(Default)]
pub(crate) struct Player {
    /// What is left, as it stands in the file: a state of the world is unpacked when its turn comes, for all of them together
    /// would take hundreds of MiB.
    left: VecDeque<Record>,
    /// How many ticks were played, and how many there are.
    ticks: (usize, usize),
    /// The state of the world the next one is told against.
    before: Vec<u8>,
    word: Option<u32>,
    name: String,
    /// The input stepped last, for the view between two ticks.
    last: Option<NetInput>,
    over: bool,
}

/// What a played recording has for the tick the game is about to run.
pub(crate) enum Next {
    /// This input.
    Input(NetInput),
    /// Nothing yet: what the host said before it has to be heard first, or the recording is over.
    Wait,
}

impl Player {
    /// Opens the file at `path`.
    ///
    /// # Errors
    /// It cannot be read, is no recording, or is one of another version or set of mods.
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&bytes)
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let replay = Replay::parse(bytes, &Limits::default()).map_err(|e| e.to_string())?;
        let made = replay.header();
        let ours = header("");
        if (made.protocol, made.schema_hash, made.tick_hz)
            != (ours.protocol, ours.schema_hash, ours.tick_hz)
        {
            return Err(format!(
                "this recording was made by {}, which this version cannot play",
                made.build
            ));
        }
        let meta = |h: &ReplayHeader, key: &str| {
            let found = h.meta.iter().find(|(k, _)| k == key);
            found.map(|(_, v)| v.clone()).unwrap_or_default()
        };
        if meta(made, "mods") != meta(&ours, "mods") {
            return Err("this recording was made with other mods than are on now".to_owned());
        }
        if !matches!(replay.end(), ReplayEnd::Complete) {
            tracing::warn!("co-op: the recording is cut short: {:?}", replay.end());
        }
        let ticks = replay
            .records()
            .iter()
            .filter(|r| matches!(r, Record::Input { .. }));
        Ok(Self {
            ticks: (0, ticks.count()),
            left: replay.records().iter().cloned().collect(),
            name: meta(made, "name"),
            ..Self::default()
        })
    }

    /// How far it was played and how long it is, in seconds (T08-025e).
    pub(crate) fn seconds(&self) -> (u32, u32) {
        let (played, all) = self.ticks;
        (
            crate::coop_watch::seconds(played),
            crate::coop_watch::seconds(all),
        )
    }

    /// Who recorded it.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// What the host said before the next tick.
    pub(crate) fn poll(&mut self) -> Vec<ClientLinkEvent> {
        let mut out = Vec::new();
        while let Some(record) = self
            .left
            .pop_front_if(|r| !matches!(r, Record::Input { .. }))
        {
            // The other kinds are not written by this version.
            let Record::Event { data, .. } = record else {
                continue;
            };
            match read_heard(&data, &mut self.before) {
                Some(Heard::Event(event)) => out.push(event),
                Some(Heard::Word(word)) => self.word = Some(word),
                None => self.damaged(),
            }
        }
        if self.left.is_empty() && !self.over {
            self.over = true;
            out.push(ClientLinkEvent::Disconnected {
                reason: "the recording is over".to_owned(),
            });
        }
        out
    }

    /// The input of the tick the game runs now.
    pub(crate) fn step(&mut self) -> Next {
        let Some(record) = self
            .left
            .pop_front_if(|r| matches!(r, Record::Input { .. }))
        else {
            return Next::Wait;
        };
        self.ticks.0 += 1;
        match input_of(&record) {
            Some(input) => {
                self.last = Some(input);
                Next::Input(input)
            }
            None => {
                self.damaged();
                Next::Wait
            }
        }
    }

    /// A record that means nothing: what follows cannot be trusted, and the recording is over.
    fn damaged(&mut self) {
        tracing::warn!("co-op: the recording is damaged and ends early");
        self.left.clear();
    }

    /// The host's last word.
    pub(crate) fn word(&self) -> Option<u32> {
        self.word
    }

    /// The input the game runs next, with the view turned `part` (0 to 1) of the way there from the one before.
    pub(crate) fn coming(&self, part: f32) -> Option<NetInput> {
        let next = self.left.iter().find_map(input_of);
        let next = next.or(self.last)?;
        let from = self.last.unwrap_or(next);
        let part = part.clamp(0.0, 1.0);
        let turn = (next.yaw - from.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        Some(NetInput {
            yaw: from.yaw + turn * part,
            pitch: from.pitch + (next.pitch - from.pitch) * part,
            ..next
        })
    }
}

/// Whether the fire and the alternative fire key are down.
pub(crate) fn fire_of(input: NetInput) -> [bool; 2] {
    [held::FIRE, held::ALT_FIRE].map(|key| input.buttons & key != 0)
}

/// The input a record holds, if it is one an honest game can have made.
fn input_of(record: &Record) -> Option<NetInput> {
    let Record::Input { data, .. } = record else {
        return None;
    };
    decode_input(data).filter(NetInput::is_sane)
}

/// One record of what the host said; `None` for a broken one.
fn read_heard(data: &[u8], before: &mut Vec<u8>) -> Option<Heard> {
    let (&kind, rest) = data.split_first()?;
    let number = |at: usize| Some(u32::from_le_bytes(rest.get(at..at + 4)?.try_into().ok()?));
    Some(Heard::Event(match kind {
        kind::CONNECTED => ClientLinkEvent::Connected {
            slot: rest
                .first()
                .copied()
                .filter(|s| usize::from(*s) < MAX_PLAYERS)?,
        },
        kind::ANOTHER_HOST => ClientLinkEvent::AnotherHost,
        kind::REFUSED => ClientLinkEvent::Refused {
            reason: "the host refused the player".to_owned(),
        },
        kind::DISCONNECTED => ClientLinkEvent::Disconnected {
            reason: "the connection of the recorded game was lost".to_owned(),
        },
        kind::EVENT => ClientLinkEvent::Event {
            bytes: rest.to_vec(),
        },
        kind::SNAPSHOT => {
            let bytes = apply_moved(before, rest.get(8..)?)?;
            if bytes.len() > MOST_SNAPSHOT {
                return None;
            }
            before.clone_from(&bytes);
            ClientLinkEvent::Snapshot {
                tick: number(0)?,
                acked_input_tick: number(4)?,
                bytes,
            }
        }
        kind::WORD => return Some(Heard::Word(number(0)?)),
        _ => return None,
    }))
}

#[cfg(test)]
#[path = "coop_tape_tests.rs"]
pub(crate) mod tests;
