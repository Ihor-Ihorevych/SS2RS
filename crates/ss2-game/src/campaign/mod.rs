//! **Campaign flow** (roadmap T09-025, T09-069, `docs/CAMPAIGN.md`): what the players carry from one level into the next.
//!
//! Where the rest of the flow lives: the level list is the app's `Levels` picker (`ss2_vfs::levels`) and the next level is the chapter's own link
//! (`crate::entities::level_id_from_next_level_path`); the level change, its statistics and the outro are the app's; a co-op game follows its host;
//! a save is `crate::save_game`. T09-069 removed the earlier model of a transition state machine, a co-op exit gate, unlock rules and a campaign
//! note, which nothing used.

pub mod carry;

pub use carry::PlayerCarry;

/// The most player slots the rules of a game hold.
pub const MAX_PLAYERS: u8 = 64;
