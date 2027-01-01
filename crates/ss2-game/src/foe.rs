//! Who a puppet fights (roadmap T09-171): the choice the original's foe manager makes, for
//! players and puppets alike (`docs/re/foe-manager-numbers.md` sections 2 to 5,
//! `docs/re/brain-senses.md` sections 6 and 7, `docs/re/behavior-entity-classes.md` section 7).
//!
//! * **Sides** ([`may_be_enemies`]): the alignment table
//!   ([`crate::senses::can_be_enemy_to_alignment`]; players are good), never two characters of
//!   one character id. After damage only, two characters of which one may attack its own
//!   alignment may also fight.
//! * **Rank** ([`FoeMemory::assign`]): every reason to fight has a rank ([`Rank`]); a foe is
//!   replaced only by a higher one (or [`Rank::Always`], or a nearer one at most every 2 s), and
//!   an evil puppet that fights a non-player turns on whoever damages it.
//! * **Switches**: players or non-players may be refused (`macDisablePlayerFoes`,
//!   `macDisableNonPlayerFoes`, `CBAPlayerAssigning`). The switch refuses new foes only.
//! * **Search**: one candidate per look, going round the list ([`next_candidate`]).
//!
//! * **Reaction delay** ([`FoeMemory::assign`], [`reaction_delay`], T09-096): a character seen, heard
//!   or sensed-by-sight while the puppet has no foe becomes the foe only after the puppet's
//!   initial reaction period times the difficulty's initial-delay multiplier
//!   ([`FoeMemory::take_due`]); the first candidate keeps the slot.
//!
//! * **Sleep between looks** ([`sleep_time`], T09-047): the foe manager looks, tracks its foe and
//!   searches again only when its sleep is over; damage, a scream and a waiting reaction delay
//!   wake it at once.

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};

use crate::entities::Alignment;
use crate::senses::can_be_enemy_to_alignment;

/// A nearer foe replaces a foe taken as nearer only this long after it.
pub const NEAR_INTERVAL: f32 = 2.0;
/// An evil puppet that does not change foes by itself goes back to the players after fighting
/// somebody else for this long.
pub const PLAYER_SWITCH_SECONDS: f32 = 20.0;
/// The reaction period of a puppet whose behaviour does not give one (`ggp_fDefaultInitialDelay`).
pub const DEFAULT_REACTION_PERIOD: f32 = 0.5;
/// `TrySwitchingToAnotherFoe` looks this many times as far as the current foe.
pub const SWITCH_REACH: f32 = 1.5;

/// A character that can be a foe.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Foe {
    /// A player, by its index in the players the AI is given.
    Player(usize),
    /// Another puppet.
    Puppet(EntityId),
}

impl Foe {
    /// Whether the foe is a player.
    #[must_use]
    pub fn is_player(self) -> bool {
        matches!(self, Self::Player(_))
    }

    /// The player's index, if it is one.
    #[must_use]
    pub fn player(self) -> Option<usize> {
        match self {
            Self::Player(i) => Some(i),
            Self::Puppet(_) => None,
        }
    }
}

/// `FoeHostility`: why a foe is fought.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum Rank {
    /// The lowest.
    #[default]
    Light,
    /// Heard.
    Heard,
    /// Seen.
    Seen,
    /// Sensed (nearer than the sense range).
    Sensed,
    /// It damaged the puppet.
    Damaged,
    /// Nearer than the threat range.
    Near,
    /// Forced by an action.
    Forced,
    /// It touched the puppet.
    Touched,
    /// Hunted (`HuntFoe`).
    Hunting,
    /// Accepted whatever the current foe.
    Always,
}

impl Rank {
    /// The rank of a `FoeHostility` number as an action stores it (0 lowest, 9 `Always`).
    #[must_use]
    pub fn from_hostility(hostility: u32) -> Self {
        const ALL: [Rank; 10] = [
            Rank::Light,
            Rank::Heard,
            Rank::Seen,
            Rank::Sensed,
            Rank::Damaged,
            Rank::Near,
            Rank::Forced,
            Rank::Touched,
            Rank::Hunting,
            Rank::Always,
        ];
        ALL[hostility.min(9) as usize]
    }
}

/// What a puppet's record says about whom it may fight besides its alignment.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Kind {
    /// `en_idPuppet`: two characters of one id never fight.
    pub id: Option<Arc<str>>,
    /// `en_bCanAttackOwnAligment`.
    pub attacks_own: bool,
}

impl Kind {
    /// Read the two members off a placed or template puppet record.
    #[must_use]
    pub fn from_record(record: &Record) -> Self {
        let find = |name: &str| record.find(&MemberKey::named("SPuppetEntity", name));
        Self {
            id: match find("en_idPuppet") {
                Some(RecordValue::Text(id)) if !id.is_empty() => Some(id.as_str().into()),
                _ => None,
            },
            attacks_own: matches!(
                find("en_bCanAttackOwnAligment"),
                Some(RecordValue::Int(v)) if *v != 0
            ),
        }
    }
}

/// One character as the others see it this tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Which character.
    pub foe: Foe,
    /// What is looked at and aimed at: a player's eye, a puppet's eye point.
    pub eye: Vec3,
    /// Where it stands (a player: its eye, which is what the AI is given).
    pub position: Vec3,
    /// Its side.
    pub alignment: Alignment,
    /// Its id and own-side switch.
    pub kind: Kind,
}

/// `CanBecomeMyEnemy`: may `me` (a puppet on side `alignment`) fight `other`? `damaged` is the
/// question asked about whoever damaged it.
#[must_use]
pub fn may_be_enemies(
    me: Foe,
    alignment: Alignment,
    kind: &Kind,
    other: &Candidate,
    damaged: bool,
) -> bool {
    if me == other.foe || (kind.id.is_some() && kind.id == other.kind.id) {
        return false;
    }
    // `gpp_bEnemiesCanFightEachother` is set and every shipped foe table accepts everybody.
    if damaged && !other.foe.is_player() && (kind.attacks_own || other.kind.attacks_own) {
        return true;
    }
    can_be_enemy_to_alignment(alignment, other.alignment)
}

/// The characters of one tick, players first.
#[derive(Clone, Debug, Default)]
pub struct Roster {
    list: Vec<Candidate>,
}

impl Roster {
    /// A roster of `list`.
    #[must_use]
    pub fn new(list: Vec<Candidate>) -> Self {
        Self { list }
    }

    /// The character `foe`, if it is still there.
    #[must_use]
    pub fn get(&self, foe: Foe) -> Option<&Candidate> {
        self.list.iter().find(|c| c.foe == foe)
    }

    /// Every character `me` may fight, in list order.
    pub fn enemies<'a, 'k>(
        &'a self,
        me: Foe,
        alignment: Alignment,
        kind: &'k Kind,
    ) -> impl Iterator<Item = &'a Candidate> + use<'a, 'k> {
        self.list
            .iter()
            .filter(move |c| may_be_enemies(me, alignment, kind, c, false))
    }
}

/// `GetPossibleFoe`: the first character `me` may fight after the one tested last, going round
/// the list; without one, from the place `draw` (`[0, 1)`) picks.
#[must_use]
pub fn next_candidate<'a>(
    roster: &'a Roster,
    me: Foe,
    alignment: Alignment,
    kind: &Kind,
    last: Option<Foe>,
    draw: f32,
) -> Option<&'a Candidate> {
    let count = roster.list.len();
    let start = last
        .and_then(|l| roster.list.iter().position(|c| c.foe == l))
        .map_or_else(|| (draw * count as f32) as usize, |i| i + 1);
    (0..count)
        .map(|i| &roster.list[(start + i) % count])
        .find(|c| may_be_enemies(me, alignment, kind, c, false))
}

/// What the foe manager remembers besides the foe itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FoeMemory {
    /// The rank of the current foe.
    pub rank: Rank,
    /// `en_lafLastAssignedFoe`: whether the last foe was a player; `None` before the first.
    pub last_was_player: Option<bool>,
    /// The candidate tested last.
    pub last_tested: Option<Foe>,
    /// When a nearer foe was taken last.
    near_at: Option<f32>,
    /// `en_henToBeFoe`: the character that becomes the foe at the given AI time, and its rank.
    pending: Option<(Foe, Rank, f32)>,
    /// The AI time of the foe manager's next look (it sleeps between looks, [`sleep_time`]);
    /// saved, so a loaded game looks when the unsaved one would (a save without it looks at once).
    pub look_at: Option<f32>,
    /// What the last look answered while a foe is held: `Some(line of sight)` when the foe was
    /// in view, `None` when it was not. The ticks between two looks repeat it.
    pub last_look: Option<bool>,
    /// The player foe was lost because that player is gone from the list the AI is given (died, left,
    /// out of lives; T09-322): the next look takes the nearest player left at once, with no reaction
    /// delay and without waiting for the sleep. Saved (T09-875): a game saved between the loss and the
    /// next look takes the foe at once, as the unsaved one does.
    pub retarget: bool,
}

/// A request to fight somebody.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    /// Whom.
    pub foe: Foe,
    /// Why.
    pub rank: Rank,
    /// The puppet is evil.
    pub evil: bool,
    /// Players may become foes.
    pub allow_player: bool,
    /// Others may become foes.
    pub allow_non_player: bool,
    /// The AI clock.
    pub now: f32,
    /// Seconds a first foe of a low rank waits ([`reaction_delay`]).
    pub delay: f32,
}

/// How long a puppet takes to react to a character it sees first: its behaviour's
/// `cb_fInitialReactionPeriod` (the default 0.5 s when it has none or it is negative) times the
/// difficulty's `dif_fInitialDelayMultiplier` (`scale`).
#[must_use]
pub fn reaction_delay(period: Option<f32>, scale: f32) -> f32 {
    period
        .filter(|p| *p >= 0.0)
        .unwrap_or(DEFAULT_REACTION_PERIOD)
        * scale
}

/// `CalculateSleepTime`: how long the foe manager sleeps between two looks. `nearest` is the 3-D
/// distance to the nearest character the puppet may fight (`None`: nobody); `active` and `threat`
/// are the behaviour's active and threat ranges (both 0 for a puppet with no behaviour).
/// A puppet looks every 0.1 s with a foe within its threat range, slows down to 0.5 s at the end
/// of its active range, sleeps 5 s beyond it and 1 s when nobody is left.
#[must_use]
pub fn sleep_time(nearest: Option<f32>, active: f32, threat: f32) -> f32 {
    let Some(d) = nearest else {
        return 1.0;
    };
    if d > active {
        5.0
    } else if d < threat || active <= threat {
        0.1
    } else {
        0.1 + 0.4 * ((d - threat) / (active - threat)).clamp(0.0, 1.0)
    }
}

impl FoeMemory {
    /// `AssignFoe` against the foe held now: whether `request` makes its character the foe. A
    /// request for the foe already held only raises its rank and answers `false`.
    pub fn assign(&mut self, current: Option<Foe>, request: Request) -> bool {
        let Request {
            foe,
            rank,
            evil,
            allow_player,
            allow_non_player,
            now,
            delay,
        } = request;
        if current == Some(foe) {
            self.rank = self.rank.max(rank);
            return false;
        }
        if (foe.is_player() && !allow_player) || (!foe.is_player() && !allow_non_player) {
            return false;
        }
        if current.is_some() {
            let both_near = rank == Rank::Near && self.rank == Rank::Near;
            let replaces = rank == Rank::Always || both_near || rank > self.rank;
            let turns_on_damager = evil
                && self.last_was_player == Some(false)
                && rank == Rank::Damaged
                && !matches!(self.rank, Rank::Forced | Rank::Hunting | Rank::Always);
            if !replaces && !turns_on_damager {
                return false;
            }
            if both_near && self.near_at.is_some_and(|t| now - t < NEAR_INTERVAL) {
                return false;
            }
        }
        if rank == Rank::Near {
            self.near_at = Some(now);
        }
        if current.is_none() && rank < Rank::Sensed {
            // The first foe of a low rank is taken after the reaction delay; while one is
            // waiting, the others are dropped.
            if self.pending.is_none() {
                self.pending = Some((foe, rank, now + delay));
            }
            return false;
        }
        self.take(foe, rank);
        true
    }

    /// `AssignFoeNow`: the foe is taken whatever the rank, and nobody else waits for the slot.
    pub fn take(&mut self, foe: Foe, rank: Rank) {
        self.pending = None;
        self.rank = rank;
        self.last_was_player = Some(foe.is_player());
    }

    /// The character waiting for its reaction delay, once the delay is over (`now` strictly past
    /// its end); it is not waiting afterwards.
    pub fn take_due(&mut self, now: f32) -> Option<(Foe, Rank)> {
        let (foe, rank, due) = self.pending?;
        (now > due).then(|| {
            self.pending = None;
            (foe, rank)
        })
    }

    /// Nobody waits any more (the waiting character is gone).
    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    /// The character waiting for its reaction delay is somebody else now (`map` gives it, `None`: it is
    /// gone and nobody waits).
    pub fn remap_pending(&mut self, map: impl Fn(Foe) -> Option<Foe>) {
        self.pending = self
            .pending
            .and_then(|(foe, rank, due)| map(foe).map(|foe| (foe, rank, due)));
    }

    /// The character that waits for its reaction delay.
    #[must_use]
    pub fn pending(&self) -> Option<Foe> {
        self.pending.map(|(foe, ..)| foe)
    }
}

#[cfg(test)]
#[path = "foe_tests.rs"]
mod tests;
