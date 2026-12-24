//! The radar (`CScannerHudElement`, T09-291, `docs/re/hud-classes-special.md` section 3): which characters and way
//! points it shows and where on its dial. Presentation only; nothing here changes the game.
//!
//! The dial looks ahead: what is in front of the player is up. Characters are shown only within [`RANGE`]; a beacon
//! or an objective farther than that is an arrow at the rim that only says which way it is.

use ss2_core::math::Vec3;

use crate::entities::Alignment;

/// How far the radar sees, metres (`shep_fRange`).
pub const RANGE: f32 = 150.0;

/// The game option "puppet radar": off, or where on the screen the radar stands. Off unless chosen, as in the
/// original.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadarPlace {
    /// No radar.
    #[default]
    Off,
    /// Top of the right edge.
    RightTop,
    /// Middle of the right edge.
    RightMiddle,
    /// Bottom of the right edge.
    RightBottom,
    /// Bottom, in the middle.
    CenterBottom,
    /// Middle of the left edge.
    LeftMiddle,
}

impl RadarPlace {
    /// The choices and their words on the options screen, in the original's order.
    pub const WORDS: [(&'static str, Self); 6] = [
        ("off", Self::Off),
        ("right top", Self::RightTop),
        ("right middle", Self::RightMiddle),
        ("right bottom", Self::RightBottom),
        ("center bottom", Self::CenterBottom),
        ("left middle", Self::LeftMiddle),
    ];

    /// The word of this choice.
    #[must_use]
    pub fn word(self) -> &'static str {
        Self::WORDS
            .iter()
            .find(|(_, p)| *p == self)
            .map_or("off", |(w, _)| w)
    }

    /// The choice a word names.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(w, _)| *w == word)
            .map(|&(_, p)| p)
    }

    /// [`RadarPlace::corner`] moved `offset` down (up when negative), the original's "Puppet radar offset Y": a moved
    /// dial is kept between 10 and 405 down the canvas, one that is not moved stands where its place puts it.
    #[must_use]
    pub fn corner_moved(self, offset: i16) -> Option<(f32, f32)> {
        let (x, y) = self.corner()?;
        if offset == 0 {
            return Some((x, y));
        }
        Some((x, (y + f32::from(offset)).clamp(10.0, 405.0)))
    }

    /// The dial's top left corner on the 640 x 480 HUD canvas (`shep_vRightTop` and the four after it); `None` when
    /// the radar is off.
    #[must_use]
    pub const fn corner(self) -> Option<(f32, f32)> {
        match self {
            Self::Off => None,
            Self::RightTop => Some((560.0, 45.0)),
            Self::RightMiddle => Some((560.0, 205.0)),
            Self::RightBottom => Some((560.0, 350.0)),
            Self::CenterBottom => Some((285.0, 405.0)),
            Self::LeftMiddle => Some((0.0, 205.0)),
        }
    }
}

/// A character the radar may show: everyone in the level but the player who looks and what that player rides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadarCharacter {
    /// Where its feet are.
    pub position: Vec3,
    /// Its side.
    pub alignment: Alignment,
    /// Alive and in the level.
    pub present: bool,
    /// Hits do not hurt it: the radar leaves it out.
    pub invulnerable: bool,
}

/// A beacon or objective the radar points to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadarPoint {
    /// Where it is.
    pub position: Vec3,
    /// What it is.
    pub kind: RadarKind,
    /// A beacon that only gives a direction (`ep_bDirectionOnly`): an arrow at the rim however near it is.
    pub direction_only: bool,
}

/// What a mark stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadarKind {
    /// A hostile character.
    Enemy,
    /// A friendly character (and the semi-neutral ones), another player among them.
    Friend,
    /// A neutral character.
    Neutral,
    /// An open mission objective.
    Objective,
    /// A failed mission objective.
    FailedObjective,
    /// The navigation beacon.
    Beacon,
}

impl RadarKind {
    /// Its colour as `0xAARRGGBB` (`shep_colEnemy`, `shep_colNPC`, ...).
    #[must_use]
    pub const fn argb(self) -> u32 {
        match self {
            Self::Enemy => 0xFFFF_0000,
            Self::Friend => 0xF74E_91F1,
            Self::Neutral => 0xFF00_FF34,
            Self::Objective => 0xF7FF_9B30,
            Self::FailedObjective => 0xFFFF_66FF,
            Self::Beacon => 0xFFFF_D800,
        }
    }
}

/// One mark on the dial.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadarMark {
    /// From the dial's middle in shares of [`RANGE`]: right is `+x`, down (behind the player) is `+y`.
    pub at: (f32, f32),
    /// What it is.
    pub kind: RadarKind,
    /// `Some` for an arrow at the rim: the way it points, radians clockwise from up.
    pub arrow: Option<f32>,
}

/// The radar of one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Radar {
    /// How far the dial and its compass letters are turned, radians clockwise: the player's heading (0 faces -Z).
    pub turn: f32,
    /// The marks, back to front.
    pub marks: Vec<RadarMark>,
}

/// The radar for a player whose feet are at `feet` and who looks along `forward`; `None` when the option is off or
/// the view has no heading (straight up or down).
#[must_use]
pub fn radar(
    place: RadarPlace,
    feet: Vec3,
    forward: Vec3,
    points: &[RadarPoint],
    characters: impl IntoIterator<Item = RadarCharacter>,
) -> Option<Radar> {
    if place == RadarPlace::Off {
        return None;
    }
    let ahead = Vec3::new(forward.x, 0.0, forward.z).try_normalize()?;
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let on_dial = |d: Vec3| (d.dot(right) / RANGE, -d.dot(ahead) / RANGE);
    let mut marks = Vec::new();
    for point in points {
        // Height does not count for these.
        let d = point.position - feet;
        let (x, y) = on_dial(d);
        let far = x.hypot(y);
        let (at, arrow) = if far > 1.0 || point.direction_only {
            // Right above or below there is no direction: the arrow points ahead.
            let (x, y) = if far > 0.0 {
                (x / far, y / far)
            } else {
                (0.0, -1.0)
            };
            ((x, y), Some(x.atan2(-y)))
        } else {
            ((x, y), None)
        };
        marks.push(RadarMark {
            at,
            kind: point.kind,
            arrow,
        });
    }
    for c in characters {
        let d = c.position - feet;
        if !c.present || c.invulnerable || d.length() > RANGE {
            continue;
        }
        let kind = match c.alignment {
            Alignment::Evil => RadarKind::Enemy,
            Alignment::Neutral => RadarKind::Neutral,
            _ => RadarKind::Friend,
        };
        marks.push(RadarMark {
            at: on_dial(d),
            kind,
            arrow: None,
        });
    }
    Some(Radar {
        turn: (-ahead.x).atan2(-ahead.z),
        marks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facing::direction_of;
    use std::f32::consts::{FRAC_PI_2, PI};

    const FEET: Vec3 = Vec3::new(10.0, 2.0, -30.0);

    fn enemy(offset: Vec3) -> RadarCharacter {
        RadarCharacter {
            position: FEET + offset,
            alignment: Alignment::Evil,
            present: true,
            invulnerable: false,
        }
    }

    fn marks(heading: f32, characters: &[RadarCharacter]) -> Vec<RadarMark> {
        radar(
            RadarPlace::RightTop,
            FEET,
            direction_of(heading),
            &[],
            characters.iter().copied(),
        )
        .unwrap()
        .marks
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1.0e-5 && (a.1 - b.1).abs() < 1.0e-5
    }

    #[test]
    fn ahead_is_up_and_right_is_right_at_any_heading() {
        for heading in [0.0, FRAC_PI_2, -2.2, PI] {
            let ahead = direction_of(heading);
            // A turn to the right lowers the heading (positive turns left).
            let right = direction_of(heading - FRAC_PI_2);
            let got = marks(
                heading,
                &[
                    enemy(ahead * 75.0),
                    enemy(-ahead * 30.0),
                    enemy(right * 15.0),
                    enemy(-right * 60.0),
                    enemy(ahead * 30.0 + right * 45.0),
                ],
            );
            let want = [
                (0.0, -0.5),
                (0.0, 0.2),
                (0.1, 0.0),
                (-0.4, 0.0),
                (0.3, -0.2),
            ];
            for (mark, want) in got.iter().zip(want) {
                assert!(near(mark.at, want), "{heading}: {:?} != {want:?}", mark.at);
                assert_eq!(mark.arrow, None);
            }
            assert_eq!(got.len(), want.len());
        }
    }

    #[test]
    fn a_character_out_of_range_dead_or_invulnerable_is_not_shown() {
        let ahead = direction_of(0.0);
        assert_eq!(marks(0.0, &[enemy(ahead * 150.0)]).len(), 1);
        assert!(marks(0.0, &[enemy(ahead * 151.0)]).is_empty());
        // Height counts for a character.
        assert!(marks(0.0, &[enemy(ahead * 120.0 + Vec3::Y * 100.0)]).is_empty());
        let dead = RadarCharacter {
            present: false,
            ..enemy(ahead)
        };
        let shielded = RadarCharacter {
            invulnerable: true,
            ..enemy(ahead)
        };
        assert!(marks(0.0, &[dead, shielded]).is_empty());
    }

    #[test]
    fn each_side_has_its_colour() {
        let kind = |alignment| {
            marks(
                0.0,
                &[RadarCharacter {
                    alignment,
                    ..enemy(Vec3::X)
                }],
            )[0]
            .kind
        };
        assert_eq!(kind(Alignment::Evil), RadarKind::Enemy);
        assert_eq!(kind(Alignment::Good), RadarKind::Friend);
        assert_eq!(kind(Alignment::Neutral), RadarKind::Neutral);
        assert_eq!(kind(Alignment::SemiNeutral), RadarKind::Friend);
    }

    #[test]
    fn a_far_or_direction_only_point_is_an_arrow_at_the_rim() {
        let right = Vec3::X;
        let point = |offset, direction_only| RadarPoint {
            position: FEET + offset,
            kind: RadarKind::Beacon,
            direction_only,
        };
        let got = radar(
            RadarPlace::LeftMiddle,
            FEET,
            direction_of(0.0),
            &[
                point(right * 400.0, false),
                point(right * 30.0 + Vec3::Y * 500.0, false),
                point(-right * 30.0, true),
                point(Vec3::Z * 500.0, false),
            ],
            [],
        )
        .unwrap()
        .marks;
        assert!(near(got[0].at, (1.0, 0.0)));
        assert!((got[0].arrow.unwrap() - FRAC_PI_2).abs() < 1.0e-5);
        // Height does not count: still a dot inside the dial.
        assert!(near(got[1].at, (0.2, 0.0)));
        assert_eq!(got[1].arrow, None);
        assert!(near(got[2].at, (-1.0, 0.0)));
        assert!((got[2].arrow.unwrap() + FRAC_PI_2).abs() < 1.0e-5);
        // Behind: down, pointing down.
        assert!(near(got[3].at, (0.0, 1.0)));
        assert!((got[3].arrow.unwrap().abs() - PI).abs() < 1.0e-5);
    }

    #[test]
    fn the_radar_is_off_unless_chosen() {
        assert_eq!(RadarPlace::default(), RadarPlace::Off);
        assert_eq!(RadarPlace::Off.corner(), None);
        assert_eq!(RadarPlace::Off.corner_moved(50), None);
        assert_eq!(
            RadarPlace::RightTop.corner_moved(0),
            RadarPlace::RightTop.corner()
        );
        assert_eq!(RadarPlace::RightTop.corner_moved(100), Some((560.0, 145.0)));
        assert_eq!(RadarPlace::RightTop.corner_moved(-200), Some((560.0, 10.0)));
        assert_eq!(
            RadarPlace::RightBottom.corner_moved(200),
            Some((560.0, 405.0))
        );
        let none = radar(
            RadarPlace::default(),
            FEET,
            Vec3::NEG_Z,
            &[],
            [enemy(Vec3::X)],
        );
        assert_eq!(none, None);
    }

    #[test]
    fn the_dial_turns_with_the_heading() {
        let turn = |heading| {
            radar(RadarPlace::RightTop, FEET, direction_of(heading), &[], [])
                .unwrap()
                .turn
        };
        assert!(turn(0.0).abs() < 1.0e-6);
        assert!((turn(1.0) - 1.0).abs() < 1.0e-6);
        assert!((turn(-2.0) + 2.0).abs() < 1.0e-6);
    }

    #[test]
    fn every_place_has_its_word() {
        for (word, place) in RadarPlace::WORDS {
            assert_eq!(place.word(), word);
            assert_eq!(RadarPlace::from_word(word), Some(place));
        }
    }
}
