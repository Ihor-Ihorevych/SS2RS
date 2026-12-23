//! The game info entity: the statistics of the game and the settings it is played with (spec section 5b).
//!
//! Its descriptor is the replicated members of the statistics, then those of the session's settings, then the screen
//! size and the winner. The create body carries what differs from a game with nothing chosen, which is what
//! [`GameInfo::default`] is; an update carries absolute values.

use crate::bits::{Kind, Members, decode_members};

/// The class code of the game info entity.
pub const GAME_INFO: u32 = 0x16;

/// Member kinds, by index.
pub const GAME_INFO_KINDS: [Kind; 40] = {
    use Kind::*;
    [
        U32, U32, // 0, 1 secrets found, secrets there are
        U32, U32, // 2, 3 kills, enemies there are
        U32, // 4 score
        U32, // 5 seconds played
        Bool, Bool, Bool, // 6..8 cheating, saving, statistics frozen
        U32,  // 9 game type
        U32,  // 10 difficulty
        Bool, // 11 friendly fire
        U32, U32, // 12, 13 extra enemy strength, and per player
        U32, U32, U32, // 14..16 most lives, most players, private slots
        Bool, Bool, // 17, 18 voice required, play for statistics
        Bool, Bool, // 19, 20 infinite ammunition, no serious bombs
        Bool, Bool, Bool, // 21..23 weapons, ammunition, health and armour stay in co-op
        U32, U32, // 24, 25 frag limit, time limit
        Bool, Bool, // 26, 27 lives are used, respawn in place
        Bool, // 28 sprinting
        U32, U32, U32,   // 29..31 enemy multiplier, per player, at most
        Bool,  // 32 rocket jumping
        U32,   // 33 seconds of invulnerability after a respawn
        Bool,  // 34 combo weapons
        U32,   // 35 score for an extra life
        Float, // 36 spawner multiplier
        Float, Float, // 37, 38 screen size
        U32,   // 39 winner
    ]
};

/// What a demo says of the game it was recorded in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameInfo {
    /// Enemies killed so far.
    pub kills: i32,
    /// Enemies the level has.
    pub kills_total: i32,
    /// The score.
    pub score: i32,
    /// Seconds played in the level.
    pub seconds_played: i32,
    /// `GT_*`: 1 is single player, 2 co-op.
    pub game_type: i32,
    /// `GD_*`: 1 Tourist, 2 Easy, 3 Normal, 4 Hard, 5 Serious.
    pub difficulty: i32,
    /// Per cent of extra toughness of every enemy.
    pub extra_enemy_strength: i32,
    /// The enemy multiplier; -1 when it was not chosen.
    pub enemy_multiplier: i32,
    /// The "enemy max multiplier", per cent: it scales how many enemies a level may have at once.
    pub enemy_max_multiplier: i32,
}

impl Default for GameInfo {
    fn default() -> Self {
        Self {
            kills: 0,
            kills_total: 0,
            score: 0,
            seconds_played: 0,
            game_type: 1,
            difficulty: 3,
            extra_enemy_strength: 0,
            enemy_multiplier: -1,
            enemy_max_multiplier: 100,
        }
    }
}

impl GameInfo {
    /// Applies one body (create or update) and returns the decoded members.
    pub fn apply(&mut self, body: &[u8]) -> Members {
        let m = decode_members(body, &GAME_INFO_KINDS);
        for (index, value) in &m.values {
            let Some(value) = value.as_u32().map(|v| v as i32) else {
                continue;
            };
            match *index {
                2 => self.kills = value,
                3 => self.kills_total = value,
                4 => self.score = value,
                5 => self.seconds_played = value,
                9 => self.game_type = value,
                10 => self.difficulty = value,
                12 => self.extra_enemy_strength = value,
                29 => self.enemy_multiplier = value,
                31 => self.enemy_max_multiplier = value,
                _ => {}
            }
        }
        m
    }
}
