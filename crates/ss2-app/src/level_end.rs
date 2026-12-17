//! What a level ends with (T10-020b): the original changes level at the chapter's activation and
//! shows its statistics screen over the change; here the screen stands between the level left and
//! the next one loading. (Its outro movies are not played.)

use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_ui::statistics_screen::{Statistics, StatisticsScreen};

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
pub(crate) fn difficulty_name(difficulty: Difficulty) -> &'static str {
    match difficulty {
        Difficulty::Tourist => "TOURIST",
        Difficulty::Easy => "EASY",
        Difficulty::Normal => "NORMAL",
        Difficulty::Hard => "HARD",
        Difficulty::Serious => "SERIOUS",
    }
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
                // The medal's rule is the profile's (T01-342) and nothing tracks cheats yet.
                medal: None,
                cheated: false,
            }),
            next,
            loop_voice: None,
        }
    }
}
