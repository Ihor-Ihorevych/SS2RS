//! A story movie that the whole team watches (T08-171).
//!
//! Every machine plays the movies before and after a level from its own data, so one player could skip his and play on
//! while another still watched. Now the host opens a **showing** for them. It has a number, which goes to every guest with
//! the host's word ([`Notice`], ten times a second at first) and comes back with each player's own ([`Part`]). A press that
//! skips is a vote. The showing ends for everybody at once when
//!
//! * more than half of the players want to skip, or
//! * everybody is through with it or wants to skip, or
//! * the first one had seen all of it [`PATIENCE`] seconds ago (somebody's window has no focus, or his game still loads).
//!
//! Who has nothing to watch (he has no such file, or came in the middle) waits for those who watch, however long their movie
//! is; the same patience runs for him only while nobody does (T08-172).
//!
//! Until then the world stands, and who is through waits. Who comes only when it is over does not see it any more.
//!
//! A guest of a version before this one says nothing of himself: he does not count, and skips for himself as he always did.
//! With a host of such a version every player does.
//!
//! The camera sequences of the scripts run on the host for everybody; there the votes are the skip presses the host gets
//! ([`ss2_game::play::PlaySession::vote_to_skip`]), and only how many there are is told with the same word.

/// The others wait so long for who is not through with the movie, seconds.
const PATIENCE: f32 = 30.0;
/// No showing is longer than this, seconds: whatever went wrong with somebody, the game goes on.
const LONGEST: f32 = 300.0;

/// Who saw less of a movie than this, seconds, had none.
const SEEN: f32 = 1.0;

/// What is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum What {
    /// Nothing yet.
    #[default]
    Nothing,
    /// The movie of the level that is over.
    Outro,
    /// The movies before a level.
    Entry,
    /// A camera sequence of a script.
    Scene,
}

/// The host's word: what is shown, and how many want to skip it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Notice {
    pub number: u8,
    pub what: What,
    pub over: bool,
    /// So many want to skip it, and so many it takes.
    pub have: u8,
    pub need: u8,
}

impl Notice {
    pub(crate) fn word(self) -> u32 {
        let what = match self.what {
            What::Nothing => 0,
            What::Outro => 1,
            What::Entry => 2,
            What::Scene => 3,
        };
        u32::from_le_bytes([
            self.number,
            what | u8::from(self.over) << 7,
            self.have,
            self.need,
        ])
    }

    pub(crate) fn of(word: u32) -> Self {
        let [number, what, have, need] = word.to_le_bytes();
        Self {
            number,
            what: match what & 0x7F {
                1 => What::Outro,
                2 => What::Entry,
                3 => What::Scene,
                // Of a later version.
                _ => What::Nothing,
            },
            over: what & 0x80 != 0,
            have,
            need,
        }
    }
}

/// How one player stands with the showing `number`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Part {
    pub number: u8,
    /// His movie is over, or he has none.
    pub through: bool,
    /// T08-172: he saw nothing of it: he has none, or came in the middle.
    pub unseen: bool,
    /// T08-172: it stands still for him (his window has no focus).
    pub held: bool,
    /// He wants to skip it.
    pub skip: bool,
}

impl Part {
    pub(crate) fn word(self) -> u32 {
        u32::from_le_bytes([
            self.number,
            u8::from(self.through)
                | u8::from(self.skip) << 1
                | u8::from(self.unseen) << 2
                | u8::from(self.held) << 3,
            0,
            0,
        ])
    }

    pub(crate) fn of(word: u32) -> Self {
        let [number, bits, ..] = word.to_le_bytes();
        Self {
            number,
            through: bits & 1 != 0,
            skip: bits & 2 != 0,
            unseen: bits & 4 != 0,
            held: bits & 8 != 0,
        }
    }
}

/// The host's side.
#[derive(Debug, Default)]
pub(crate) struct Showing {
    notice: Notice,
    open: bool,
    /// Seconds since it was opened, and how long somebody has waited for others who do not get on.
    since: f32,
    waited: f32,
}

impl Showing {
    /// The movies of `what` begin.
    pub(crate) fn open(&mut self, what: What) {
        // 0 is what somebody has who knows of none.
        let number = self.notice.number.checked_add(1).unwrap_or(1);
        *self = Self {
            notice: Notice {
                number,
                what,
                ..Notice::default()
            },
            open: true,
            ..Self::default()
        };
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// `dt` seconds later, with how each player stands who can say it.
    pub(crate) fn step(&mut self, dt: f32, parts: &[Part]) {
        if !self.open {
            return;
        }
        self.since += dt;
        let here = |p: &&Part| p.number == self.notice.number;
        let count = |f: fn(&Part) -> bool| parts.iter().filter(here).filter(|p| f(p)).count();
        let (have, need) = (count(|p| p.skip), parts.len() / 2 + 1);
        let watched = count(|p| p.through && !p.unseen) > 0;
        let watching = count(|p| !p.through && !p.held) > 0;
        if watched || (!watching && count(|p| p.through) > 0) {
            self.waited += dt;
        }
        self.notice.have = u8::try_from(have).unwrap_or(u8::MAX);
        self.notice.need = u8::try_from(need).unwrap_or(u8::MAX);
        if have >= need
            || count(|p| p.skip || p.through) == parts.len()
            || self.waited >= PATIENCE
            || self.since >= LONGEST
        {
            tracing::info!(
                have,
                players = parts.len(),
                "co-op: the movie is over for everybody"
            );
            self.open = false;
            self.notice.over = true;
        }
    }

    /// What the guests are told: the showing, or while there is none how many (`scene`: so many, of so many) want to skip the
    /// scene that plays.
    pub(crate) fn notice(&self, scene: Option<(u8, u8)>) -> Notice {
        match scene {
            Some((have, need)) if !self.open => Notice {
                what: What::Scene,
                over: false,
                have,
                need,
                ..self.notice
            },
            _ => self.notice,
        }
    }
}

/// One player's side: what the movie on his screen has to do with the showing.
#[derive(Debug, Default)]
pub(crate) struct Seat {
    /// The number of the showing his movie belongs to, once he knows of it, and of the last one that was over for him.
    of: Option<u8>,
    last: Option<u8>,
    /// He pressed a key that skips; his own movie has ended.
    pub skip: bool,
    pub through: bool,
    /// So many seconds of it he saw, and whether it stands still for him.
    pub seen: f32,
    pub held: bool,
}

/// What becomes of the movie on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// It goes on, or its player waits. So many want to skip it, and so many it takes.
    On { have: u8, need: u8 },
    /// It is over for everybody.
    Over,
    /// Nobody watches with him: his own key and its own end count.
    Alone,
}

impl Seat {
    /// Another movie begins.
    pub(crate) fn begin(&mut self) {
        *self = Self {
            last: self.last,
            ..Self::default()
        };
    }

    /// What the host says, whether a movie is on the screen or not.
    pub(crate) fn hear(&mut self, notice: Option<Notice>) {
        // A host who has shown nothing yet began after the one whose last showing that was.
        if notice.is_some_and(|n| n.number == 0) {
            self.last = None;
        }
    }

    /// The movies on the screen are those of `what`, and the host says `notice`.
    pub(crate) fn step(&mut self, what: What, notice: Option<Notice>) -> Next {
        let Some(n) = notice.filter(|n| n.what == what && what != What::Nothing) else {
            // The host has gone on to something else: what he showed is over.
            return match self.of.take() {
                Some(number) if notice.is_some() => {
                    self.last = Some(number);
                    Next::Over
                }
                _ => Next::Alone,
            };
        };
        if self.last == Some(n.number) {
            return Next::Alone;
        }
        if n.over {
            self.of = None;
            self.last = Some(n.number);
            return Next::Over;
        }
        self.of = Some(n.number);
        Next::On {
            have: n.have,
            need: n.need,
        }
    }

    /// Whether showing `number` is already over for him.
    pub(crate) fn is_done_with(&self, number: u8) -> bool {
        self.last == Some(number)
    }

    /// Whether the movie on his screen is the team's.
    pub(crate) fn is_with_others(&self) -> bool {
        self.of.is_some()
    }

    /// What the host is told of this player.
    pub(crate) fn part(&self) -> Part {
        Part {
            number: self.of.unwrap_or(0),
            through: self.through,
            unseen: self.through && self.seen < SEEN,
            held: self.held,
            skip: self.skip,
        }
    }
}

#[cfg(test)]
#[path = "coop_showing_tests.rs"]
mod tests;
