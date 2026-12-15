//! What a puppet's brain senses, and who may become its foe (T09-109).
//!
//! Until this module every puppet looked with the one shared [`crate::ai::AiProfile`]: a sight
//! range of 100 units, every candidate needing a clear line, whatever the puppet was. That is the
//! standard puppet, and only the standard one. The original gives every puppet its own **threat
//! sensitivity** (`EThreatSensitivity`, 1 to 8, the placed record's member 1300), and it decides
//! when and how a player becomes the puppet's foe (`docs/re/brain-senses.md` sections 2 to 4,
//! checked against the decompiled foe manager's search and its tracking step; the spec agrees on
//! every rule used here).
//!
//! **Why it matters** (`Demo_0002`): the 100 kamikazes of the village are placed with
//! `TS_SEETHROUGHWALLS`, and their `.cb` has an active range of 250. In the original a player
//! within 250 units of one is its foe **at once, without a line of sight, a field of view or a
//! see distance**: the group spawned 115 or more units away from the player runs at it from the
//! first frame, and the one that is 10 to 30 units away behind a wall does not stand idle either.
//! Ours gave all of them 100 units of sight with a ray, so they stood at their spawner.
//!
//! # The search ([`look_for_foe`], the foe manager's looking state)
//!
//! For a candidate at the 3-D distance `d` from the puppet, in this order:
//!
//! 1. sensitivity 1 and 2 (`DEADHORSE`, `DAMAGEONLY`) never look: foes come only from damage or a
//!    script; the candidate also has to be one the alignment rule lets the puppet fight
//!    ([`can_be_enemy_to_alignment`]);
//! 2. a candidate at or beyond the `.cb`'s **active range** is ignored (`d >= A`);
//! 3. sensitivity 8 (`SEETHROUGHWALLS`) takes it at once as seen;
//! 4. a candidate nearer than the **sense range** (the `.cb`'s, or the instance's when it is not
//!    negative) is *sensed*: a foe at once, through walls;
//! 5. else sensitivity 3 (`DAMAGEANDSENSE`) stops here; the others need the candidate inside the
//!    **field of view**, nearer than the **see distance** ([`Senses::see_distance`]) and in a clear
//!    line.
//!
//! # Tracking ([`track_foe`])
//!
//! Once a puppet has a foe it asks only whether it can still *see* it: one line-of-sight request
//! per look, with **no range and no field of view** (sensitivity 8: no request, the foe counts as
//! seen). A foe that is out of sight is walked to at its last position and given up after the
//! 60 s rule (`Blackboard::should_forget`).
//!
//! # What blocks a line
//!
//! The level's solid geometry and its closed doors. **A puppet's body does not** (stand-in,
//! labelled): in `Demo_0002` the spawner's pile of kamikazes stood within a unit of each other and
//! every one's ray hit a neighbour (779 failed looks of the old code with the player 10 to 30
//! units away, all blocked by another puppet's body), so a pile of enemies never saw the player it
//! was standing next to. What the original's ray category `character_sees_character` lets through
//! is the open question of T01-362 (`brain-line-of-sight.md`); a crowd that blinds itself is
//! not how the original plays, so bodies are skipped until that spec says otherwise.
//!
//! # The group scream ([`threat_sound_reaction`])
//!
//! A puppet that has had a foe for more than 1.0 s plus its own random draw screams once per foe
//! (`Blackboard::screamed`): every puppet that is **looking for a foe** within 100 units of it
//! (`ggp_fPuppetThreatDistance`) hears **about the screamer's foe**. It is ignored by sensitivity
//! 3 or less, by a puppet with the sound check disabled (791 placed puppets), by a short-sighted
//! one farther than its short sight distance; sensitivity 7 takes the foe at once, the others
//! need a clear line to it. A hearer that cannot see the foe walks to the sound's origin
//! (`BS_EXAMINE_THREAT_SOUND`, T09-118) when a ray to it is clear; see [`EXAMINE_TIMEOUT`].
//!
//! A shot is a threat sound as well: a weapon fired (the player's, a puppet's) is heard
//! within [`WEAPON_FIRE_THREAT_DISTANCE`] about its shooter, and a hearer that cannot see the
//! shooter walks to the shot. A puppet that dies is an emitter too (`OnShouldDie`, radius
//! [`PUPPET_THREAT_DISTANCE`], about the dying puppet, kept as it was when it died: it matters to
//! hearers that may fight it, never to one of its own id or side), and so is the alarm entity
//! (`GameplayWorld::emit_alarm`: the entity's own radius, about nobody: sensitivity 7 walks to it
//! at once, the others after the ray test; no retail world places an alarm, so only a script
//! action would call it). The player counts as a brain for a shot (the original has a player brain
//! class, and the shot's brain argument is the shooter's), so a hearer takes it as the foe.
//!
//! # Numbers
//!
//! The three global senses numbers are the data's own and the only values in it
//! (`rsc-ctl-schema.md`: `ggp_fStandardSeeDistance` 100, `ggp_fShortsightedDistance` 40,
//! `ggp_fCharacterFOV` 360, `ggp_fPuppetThreatDistance` 100), kept as constants like the other
//! global game parameters of this crate.
//!
//! Whom a puppet may fight, and which foe it takes and keeps, is [`crate::foe`] (T09-171): the
//! candidates are players and puppets alike.
//!
//! The foe manager's pace (its sleep between looks) and the initial reaction delay of a first foe
//! are in [`crate::foe`] (T09-047, T09-096).

use ss2_core::math::Vec3;
use ss2_physics::query::{ColliderId, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_physics::visibility::{Perception, Sight as Line, line_of_sight as cast_line};
use ss2_sim::{MemberKey, Record, RecordValue};

use crate::entities::Alignment;
use crate::hull::PUPPET_LAYER;

/// `ggp_fStandardSeeDistance`.
pub const STANDARD_SEE_DISTANCE: f32 = 100.0;
/// `ggp_fShortsightedDistance`.
pub const SHORTSIGHTED_DISTANCE: f32 = 40.0;
/// `ggp_fCharacterFOV`, degrees: the full opening angle, 360 rejects nothing.
pub const CHARACTER_FOV_DEGREES: f32 = 360.0;
/// `ggp_fPuppetThreatDistance`: how far a screaming puppet is heard.
pub const PUPPET_THREAT_DISTANCE: f32 = 100.0;
/// `ggp_fWeaponFireThreatDistance`: how far a shot is heard.
pub const WEAPON_FIRE_THREAT_DISTANCE: f32 = 100.0;
/// Stand-in: a puppet walking to a sound gives up after this many seconds (the original's go-to-point
/// ends only at the point or on a foe, but its own path following is not ours yet, so a blocked
/// puppet would stand in the examine state for good).
pub const EXAMINE_TIMEOUT: f32 = 60.0;
/// What a long-sighted puppet sees: a distance no level reaches (the original's `3.0e38`).
pub const UNLIMITED_SIGHT: f32 = 3.0e38;
/// A scream comes this long after the foe was assigned, plus the puppet's own draw (`[0, 1]`).
pub const SCREAM_DELAY: f32 = 1.0;

/// `EThreatSensitivity` (`brain-senses.md` section 2): what a puppet's senses do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sensitivity {
    /// 1, `TS_DEADHORSE`: never looks for a foe and ignores every sound.
    DeadHorse,
    /// 2, `TS_DAMAGEONLY`: never looks for a foe and ignores every sound.
    DamageOnly,
    /// 3, `TS_DAMAGEANDSENSE`: a foe only when it is nearer than the sense range.
    DamageAndSense,
    /// 4, `TS_SHORTSIGHTED`: the standard rules with the short-sight distance.
    ShortSighted,
    /// 5, `TS_STANDARD`.
    #[default]
    Standard,
    /// 6, `TS_LONGSIGHTED`: sees without a distance limit.
    LongSighted,
    /// 7, `TS_HEARTHROUGHWALLS`: also hears a foe through walls.
    HearThroughWalls,
    /// 8, `TS_SEETHROUGHWALLS`: any foe candidate inside the active range is seen at once.
    SeeThroughWalls,
}

impl Sensitivity {
    /// From the stored enumeration value; a value outside 1 to 8 is the standard one.
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            1 => Self::DeadHorse,
            2 => Self::DamageOnly,
            3 => Self::DamageAndSense,
            4 => Self::ShortSighted,
            6 => Self::LongSighted,
            7 => Self::HearThroughWalls,
            8 => Self::SeeThroughWalls,
            _ => Self::Standard,
        }
    }

    /// The level a script names (`macSetThreatSensitivity`), in any case of letters.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            "Dead horse",
            "Damage only",
            "Damage and sense",
            "Short sighted",
            "Standard",
            "Long sighted",
            "Hear through walls",
            "See through walls",
        ]
        .iter()
        .position(|n| n.eq_ignore_ascii_case(name))
        .map(|i| Self::from_raw(i as i64 + 1))
    }

    /// The stored enumeration value.
    #[must_use]
    pub fn raw(self) -> u8 {
        match self {
            Self::DeadHorse => 1,
            Self::DamageOnly => 2,
            Self::DamageAndSense => 3,
            Self::ShortSighted => 4,
            Self::Standard => 5,
            Self::LongSighted => 6,
            Self::HearThroughWalls => 7,
            Self::SeeThroughWalls => 8,
        }
    }

    /// Whether the foe manager looks for a foe at all (3 and up).
    #[must_use]
    pub fn looks_for_foe(self) -> bool {
        self.raw() >= 3
    }
}

/// What a puppet's own record says about its senses (`SPuppetEntity`'s members).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Senses {
    /// The threat sensitivity (member 1300, the default that the brain copies when it is made).
    pub sensitivity: Sensitivity,
    /// `en_fFOVInstanceOverride`: the full field of view in degrees, negative for the global one.
    pub fov_override: f32,
    /// `en_fInstanceShortSightDistance`: negative for the global short-sight distance.
    pub short_sight_distance: f32,
    /// `en_fInstanceSenseRange`: replaces the `.cb`'s sense range when it is not negative.
    pub sense_range: f32,
    /// `en_fAllowedMovingRange`: not negative for a puppet that never leaves its place (it does
    /// not walk to a sound).
    pub allowed_moving_range: f32,
    /// `en_bDisableThreatSoundCheck`: the puppet ignores every threat sound.
    pub sound_check_disabled: bool,
}

impl Default for Senses {
    /// The standard puppet: standard sensitivity, every override off.
    fn default() -> Self {
        Self {
            sensitivity: Sensitivity::Standard,
            fov_override: -1.0,
            short_sight_distance: -1.0,
            sense_range: -1.0,
            allowed_moving_range: -1.0,
            sound_check_disabled: false,
        }
    }
}

impl Senses {
    /// Read the members off a placed (or template) puppet record; any that is missing keeps the
    /// standard value.
    #[must_use]
    pub fn from_record(record: &Record) -> Self {
        let find = |name: &str| record.find(&MemberKey::named("SPuppetEntity", name));
        let float = |name: &str, default: f32| match find(name) {
            Some(RecordValue::Float(v)) => *v as f32,
            _ => default,
        };
        let standard = Self::default();
        Self {
            sensitivity: match find("1300") {
                Some(RecordValue::Int(v)) => Sensitivity::from_raw(*v),
                _ => standard.sensitivity,
            },
            fov_override: float("en_fFOVInstanceOverride", standard.fov_override),
            short_sight_distance: float(
                "en_fInstanceShortSightDistance",
                standard.short_sight_distance,
            ),
            sense_range: float("en_fInstanceSenseRange", standard.sense_range),
            allowed_moving_range: float("en_fAllowedMovingRange", standard.allowed_moving_range),
            sound_check_disabled: matches!(
                find("en_bDisableThreatSoundCheck"),
                Some(RecordValue::Int(v)) if *v != 0
            ),
        }
    }

    /// `GetSeeDistance`: how far the puppet sees a foe candidate.
    #[must_use]
    pub fn see_distance(&self) -> f32 {
        match self.sensitivity {
            Sensitivity::ShortSighted if self.short_sight_distance >= 0.0 => {
                self.short_sight_distance
            }
            Sensitivity::ShortSighted => SHORTSIGHTED_DISTANCE,
            Sensitivity::LongSighted => UNLIMITED_SIGHT,
            _ => STANDARD_SEE_DISTANCE,
        }
    }

    /// `GetFoeSeekingFOVDeg`: the full field of view in degrees.
    #[must_use]
    pub fn field_of_view(&self) -> f32 {
        if self.fov_override >= 0.0 {
            self.fov_override
        } else {
            CHARACTER_FOV_DEGREES
        }
    }

    /// The cosine of half the field of view, what [`ss2_physics::visibility::in_cone`] tests.
    #[must_use]
    pub fn min_cos(&self) -> f32 {
        (self.field_of_view() * 0.5).to_radians().cos()
    }
}

/// The ranges of the puppet's `.cb` the search uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ranges {
    /// `cb_fActiveRange`: a candidate at or beyond it is ignored.
    pub active: f32,
    /// `cb_fSenseRange`: a candidate nearer than it is a foe at once.
    pub sense: f32,
}

impl Ranges {
    /// A puppet without a `.cb` (the stand-in brain): no limit and nothing sensed, as before.
    pub const UNLIMITED: Self = Self {
        active: f32::INFINITY,
        sense: 0.0,
    };
}

/// `CanBeEnemyToMyAlignment(a, b)` (`brain-senses.md` section 7): neutral never fights; a
/// semi-neutral puppet fights only an evil one; nobody fights a semi-neutral one; otherwise the
/// two must differ. Not symmetric.
#[must_use]
pub fn can_be_enemy_to_alignment(a: Alignment, b: Alignment) -> bool {
    use Alignment::{Neutral, SemiNeutral};
    if a == Neutral || b == Neutral {
        return false;
    }
    if a == SemiNeutral {
        return b == Alignment::Evil;
    }
    if b == SemiNeutral {
        return false;
    }
    a != b
}

/// A player the puppet sees as its foe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    /// Its index in the players slice.
    pub index: usize,
    /// Where it is now.
    pub position: Vec3,
    /// Whether a clear line reaches it (false for a foe sensed or seen through walls).
    pub line_of_sight: bool,
}

/// Everything one puppet looks from.
#[derive(Clone, Copy)]
pub struct Looker<'a> {
    /// The puppet's senses.
    pub senses: &'a Senses,
    /// Its `.cb` ranges.
    pub ranges: Ranges,
    /// Where it stands.
    pub position: Vec3,
    /// Where its eyes are (the line of sight starts here).
    pub eye: Vec3,
    /// Its facing, a unit vector (the field of view is centred on it).
    pub forward: Vec3,
    /// Its own collider, which never blocks its own view.
    pub own_collider: ColliderId,
}

/// Whether a clear line (module docs, "What blocks a line") joins the puppet's eyes and `target`.
#[must_use]
pub fn can_see<S: SpatialQuery>(
    look: &Looker<'_>,
    base: &Perception,
    physics: &S,
    target: Vec3,
) -> bool {
    line_of_sight(look, base, physics, target)
}

fn line_of_sight<S: SpatialQuery>(
    look: &Looker<'_>,
    base: &Perception,
    physics: &S,
    target: Vec3,
) -> bool {
    let mut params = base.sight;
    // No range and no cone: a clear line is all the question asks.
    params.max_distance = f32::MAX;
    params.filter.exclude = Some(look.own_collider);
    // The puppets' bodies are not walls (module docs, "What blocks a line").
    params.filter.mask = Layers(params.filter.mask.0 & !PUPPET_LAYER.0);
    cast_line(physics, look.eye, target, None, &params) == Line::Clear
}

/// The foe manager's looking state (module docs): the nearest of `players` the puppet takes as its
/// foe now, if any. `base` carries how a line is cast ([`ss2_physics::visibility::SightParams`]).
#[must_use]
pub fn look_for_foe<S: SpatialQuery>(
    look: &Looker<'_>,
    base: &Perception,
    physics: &S,
    players: &[Vec3],
) -> Option<Sight> {
    let senses = look.senses;
    if !senses.sensitivity.looks_for_foe() {
        return None;
    }
    let sense_range = if senses.sense_range >= 0.0 {
        senses.sense_range
    } else {
        look.ranges.sense
    };
    let mut best: Option<(Sight, f32)> = None;
    for (index, &position) in players.iter().enumerate() {
        if !position.is_finite() {
            continue;
        }
        let d = (position - look.position).length();
        if d >= look.ranges.active {
            continue;
        }
        let candidate = |line_of_sight: bool| Sight {
            index,
            position,
            line_of_sight,
        };
        let found = if senses.sensitivity == Sensitivity::SeeThroughWalls || d < sense_range {
            Some(candidate(false))
        } else if senses.sensitivity != Sensitivity::DamageAndSense
            && ss2_physics::visibility::in_cone(look.eye, look.forward, senses.min_cos(), position)
            && d < senses.see_distance()
            && line_of_sight(look, base, physics, position)
        {
            Some(candidate(true))
        } else {
            None
        };
        if let Some(found) = found
            && best.is_none_or(|(_, best_d)| d < best_d)
        {
            best = Some((found, d));
        }
    }
    best.map(|(sight, _)| sight)
}

/// The foe manager's tracking state: can the puppet still see its foe `index` at `position`?
/// A puppet that sees through walls always does; any other one needs a clear line (no range, no
/// field of view).
#[must_use]
pub fn track_foe<S: SpatialQuery>(
    look: &Looker<'_>,
    base: &Perception,
    physics: &S,
    index: usize,
    position: Vec3,
) -> Option<Sight> {
    if !position.is_finite() {
        return None;
    }
    if look.senses.sensitivity == Sensitivity::SeeThroughWalls {
        return Some(Sight {
            index,
            position,
            line_of_sight: false,
        });
    }
    line_of_sight(look, base, physics, position).then_some(Sight {
        index,
        position,
        line_of_sight: true,
    })
}

/// What a puppet that looks for a foe makes of a scream about the screamer's foe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Nothing: the puppet does not listen, or the scream is beyond what it hears.
    Ignored,
    /// The foe is taken at once, without a line (sensitivity 7).
    Joins,
    /// The foe is taken when a clear line reaches it.
    JoinsIfSeen,
}

/// `ThreatSoundHeard` for a scream (module docs): `distance` is the hearer's 3-D distance to the
/// screamer.
#[must_use]
pub fn threat_sound_reaction(senses: &Senses, distance: f32) -> Heard {
    if senses.sound_check_disabled || senses.sensitivity.raw() < 4 {
        return Heard::Ignored;
    }
    if senses.sensitivity == Sensitivity::ShortSighted && senses.see_distance() < distance {
        return Heard::Ignored;
    }
    if senses.sensitivity == Sensitivity::HearThroughWalls {
        Heard::Joins
    } else {
        Heard::JoinsIfSeen
    }
}

/// Whether `screamer` is heard by a puppet at `hearer` (strictly nearer than the threat distance).
#[must_use]
pub fn within_scream(screamer: Vec3, hearer: Vec3) -> bool {
    within(screamer, hearer, PUPPET_THREAT_DISTANCE)
}

/// Whether a sound of `radius` made at `origin` is heard at `hearer` (strictly nearer).
#[must_use]
pub fn within(origin: Vec3, hearer: Vec3, radius: f32) -> bool {
    (origin - hearer).length() < radius
}

#[cfg(test)]
#[path = "senses_tests.rs"]
mod tests;
