//! What a level ends with (T10-020b): the original changes level at the chapter's activation and
//! shows its statistics screen over the change; here the screen stands between the level left and
//! the next one loading. The outro movies before it are `app_movies`'s.

use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_ui::statistics_screen::{Statistics, StatisticsPlayer, StatisticsScreen};

/// The statistics on screen and what follows them.
pub(crate) struct LevelEnd {
    /// The screen.
    pub(crate) screen: StatisticsScreen,
    /// The level to load on "Continue"; `None` to go on in the level as it is.
    pub(crate) next: Option<String>,
    /// The voice of the counting loop while it plays (T10-044).
    pub(crate) loop_voice: Option<ss2_audio_api::VoiceId>,
}

/// The difficulty's own name, as the original's enumeration names it.
/// The name of a difficulty as the original's own string (`ETRSPlayerProfile.Difficulty.*`).
pub(crate) fn difficulty_string(difficulty: Difficulty) -> &'static str {
    match difficulty {
        Difficulty::Tourist => "ETRSPlayerProfile.Difficulty.Tourist=TOURIST",
        Difficulty::Easy => "ETRSPlayerProfile.Difficulty.Easy=EASY",
        Difficulty::Normal => "ETRSPlayerProfile.Difficulty.Normal=NORMAL",
        Difficulty::Hard => "ETRSPlayerProfile.Difficulty.Hard=HARD",
        Difficulty::Serious => "ETRSPlayerProfile.Difficulty.Serious=SERIOUS",
    }
}

pub(crate) fn difficulty_name(difficulty: Difficulty) -> &'static str {
    match difficulty {
        Difficulty::Tourist => "TOURIST",
        Difficulty::Easy => "EASY",
        Difficulty::Normal => "NORMAL",
        Difficulty::Hard => "HARD",
        Difficulty::Serious => "SERIOUS",
    }
}

/// What each player of a co-op game did in the level, by seat; nothing where one plays alone (T10-077).
fn players(session: &PlaySession) -> Vec<StatisticsPlayer> {
    let seats = session.seated();
    if seats.len() < 2 {
        return Vec::new();
    }
    let local = session.local_player();
    seats
        .into_iter()
        .filter_map(|slot| {
            let stats = session.player_stats(slot)?;
            Some(StatisticsPlayer {
                name: session.player_name(slot)?.to_owned(),
                score: stats.score,
                kills: stats.kills,
                deaths: stats.deaths,
                local: slot == local,
            })
        })
        .collect()
}

impl LevelEnd {
    /// The end of the level `session` plays, whose estimated time is `par_seconds`.
    pub(crate) fn new(session: &PlaySession, par_seconds: u32, next: Option<String>) -> Self {
        let level = session.level_statistics(par_seconds);
        let bonuses = level.bonuses();
        Self {
            screen: StatisticsScreen::new(Statistics {
                score: level.score,
                difficulty: difficulty_name(level.difficulty),
                kills: level.kills,
                kills_total: level.kills_total,
                secrets: level.secrets,
                secrets_total: level.secrets_total,
                lives: level.lives,
                playing_seconds: level.playing_seconds,
                par_seconds: level.par_seconds,
                bonuses: [
                    bonuses.difficulty,
                    bonuses.kills,
                    bonuses.secrets,
                    bonuses.lives,
                    bonuses.time,
                ],
                // The medal's rule is the profile's (T01-342).
                medal: None,
                cheated: level.cheated,
            })
            .with_players(players(session)),
            next,
            loop_voice: None,
        }
    }
}
