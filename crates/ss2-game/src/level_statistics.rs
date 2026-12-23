//! The numbers of the statistics screen at a level's end (T10-020b,
//! `docs/re/chapter-restore-players.md` section 5).

use crate::difficulty::Difficulty;

/// What a level ended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelStatistics {
    /// The level's score.
    pub score: i64,
    /// The difficulty played.
    pub difficulty: Difficulty,
    /// Enemies killed.
    pub kills: u32,
    /// Enemies the level has (the `/total` of the kills line).
    pub kills_total: u32,
    /// Secrets found.
    pub secrets: u32,
    /// Secrets the level has.
    pub secrets_total: u32,
    /// Lives left, `None` when the game is played without lives.
    pub lives: Option<u32>,
    /// Seconds played.
    pub playing_seconds: u32,
    /// The level's estimated time (`ETA` of its `.nfo`), seconds; 0 without one.
    pub par_seconds: u32,
    /// A cheat was used in the level: it earns no bonus.
    pub cheated: bool,
}

/// The five bonuses, in the order the screen counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bonuses {
    /// For the difficulty.
    pub difficulty: u32,
    /// Ten a kill.
    pub kills: u32,
    /// Ten per per cent of the secrets.
    pub secrets: u32,
    /// A thousand a life left.
    pub lives: u32,
    /// 10 a second under the estimated time.
    pub time: u32,
}

impl LevelStatistics {
    /// The bonuses these numbers earn.
    #[must_use]
    pub fn bonuses(&self) -> Bonuses {
        if self.cheated {
            return Bonuses::default();
        }
        let secrets = if self.secrets_total == 0 {
            0
        } else {
            let total = u64::from(self.secrets_total);
            // The percentage rounded to the nearest, halves up.
            let percent = (u64::from(self.secrets) * 200 + total) / (total * 2);
            u32::try_from(percent.saturating_mul(10)).unwrap_or(u32::MAX)
        };
        Bonuses {
            difficulty: match self.difficulty {
                Difficulty::Tourist => 1_000,
                Difficulty::Easy => 3_000,
                Difficulty::Normal => 5_000,
                Difficulty::Hard => 7_000,
                Difficulty::Serious => 10_000,
            },
            kills: self.kills.saturating_mul(10),
            secrets,
            lives: self.lives.unwrap_or(0).saturating_mul(1_000),
            time: self
                .par_seconds
                .saturating_sub(self.playing_seconds)
                .saturating_mul(10),
        }
    }
}

/// Seconds of an `hh:mm:ss` string (the `.nfo`'s `ETA`); `None` for anything else.
#[must_use]
pub fn seconds_of_hms(text: &str) -> Option<u32> {
    let mut parts = text.trim().split(':').map(|p| p.parse::<u32>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(
        h.checked_mul(3600)?
            .checked_add(m.checked_mul(60)?.checked_add(s)?)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bonuses_of_the_spec_example() {
        let level = LevelStatistics {
            score: 12_300,
            difficulty: Difficulty::Normal,
            kills: 61,
            kills_total: 63,
            secrets: 4,
            secrets_total: 5,
            lives: Some(2),
            playing_seconds: 700,
            par_seconds: seconds_of_hms("00:15:00").unwrap(),
            cheated: false,
        };
        let b = level.bonuses();
        assert_eq!(
            b,
            Bonuses {
                difficulty: 5_000,
                kills: 610,
                secrets: 800,
                lives: 2_000,
                time: 2_000
            }
        );
        let cheated = LevelStatistics {
            cheated: true,
            ..level
        };
        assert_eq!(cheated.bonuses(), Bonuses::default());
    }

    #[test]
    fn no_secrets_no_lives_and_over_time_give_nothing() {
        let level = LevelStatistics {
            score: 0,
            difficulty: Difficulty::Serious,
            kills: 0,
            kills_total: 0,
            secrets: 0,
            secrets_total: 0,
            lives: None,
            playing_seconds: 100,
            par_seconds: 0,
            cheated: false,
        };
        let b = level.bonuses();
        assert_eq!(
            (b.secrets, b.lives, b.time, b.difficulty),
            (0, 0, 0, 10_000)
        );
        assert_eq!(seconds_of_hms("10:00"), None);
    }
}
