//! **Game rules / mode manager** (roadmap T09-002, `docs/re/helper-classes-params.md` §4
//! `CSamProjectParams`, `docs/re/console-config.md`'s single-player settings screen,
//! `docs/re/chapter-restore-players.md`'s boot-type table, `docs/re/game-modes.md`): the session
//! options every mode shares ([`GameRules`], the fields of the original's `sgp_*` struct this
//! slice reads) and a small [`GameMode`] trait so a later survival or deathmatch mode can plug
//! into [`crate::play::PlaySession`]'s death/respawn hook without a rewrite. [`SinglePlayerCampaign`]
//! is the one mode implemented here.
//!
//! ## What is Spec and what is Chosen
//!
//! Every [`GameRules`] default is **Spec**: the exact value `CSamProjectParams`'s constructor
//! writes (`docs/re/helper-classes-params.md` §4's table) for a fresh single-player game —
//! difficulty Normal, lives used with a cap of 3, sprinting and rocket jumping and combo weapons
//! and friendly fire and infinite ammo all off. The *selection* of which eleven of the struct's 34
//! members this slice exposes is **Chosen**: the ones `docs/re/console-config.md`'s single-player
//! settings screen also lists by name (difficulty, lives, combo weapons, sprinting, rocket
//! jumping) plus two more with an obvious, already-wired single-player consumer (friendly fire —
//! unused without a second player, kept for the co-op mode this struct already serves — and
//! infinite ammo). `sgp_iEnemyMultiplier`/`…PerPlayer`/`…MaxMultiplier` (the screen's "enemy
//! multiplier" sliders) are left out: nothing in this crate reads enemy counts by a player-chosen
//! factor yet (`crate::difficulty::CoopScaling` is the *player-count* scaling, a different,
//! already-wired number) — a follow-up, not a guess.
//!
//! ## The death/respawn rule (`docs/re/chapter-restore-players.md` §1, §2.2)
//!
//! The boot-type table's column B (lives) has exactly two cells that matter here: row 2
//! (`CBT_RESPAWN_AFTER_DEATH`) leaves the lives count as it is — **a life is spent earlier, by
//! `ExecuteRespawn`** (the page's own test vector 2: "one life is taken first ... -> 1 left") —
//! and row 4 (`CBT_GAME_OVER_MENU_CONTINUE_PLAYING`) resets lives to the global cap
//! (`sgp_ctMaxLives`). [`SinglePlayerCampaign::on_player_death`] is `ExecuteRespawn`'s spend, and
//! [`SinglePlayerCampaign::continue_after_game_over`] is boot type 4's reset; the "no lives left"
//! -> [`DeathOutcome::GameOver`] edge is this crate's own reading of what spending the last life
//! must mean (the page does not name a boot type for it — the original's game-over menu is a UI
//! state, `docs/re/menu-classes-session.md`, out of scope here, T01-342's medal/unlock page is the
//! nearest spec and does not cover it either).
//!
//! `sgp_bUseLives` off (never the single-player default, **Spec** 1) means deaths never cost a
//! life: [`GameMode::on_player_death`] always answers [`DeathOutcome::Respawn`].
//!
//! ## Win
//!
//! `docs/re/game-modes.md`'s own "what the data does not give" list names win conditions as not
//! in the data for every mode; for single player the only one the specs *do* describe is finishing
//! the campaign's last level, which `crate::campaign::Campaign`/`Progress` already models in full
//! (T09-025) — this module adds no second copy of it.

use crate::difficulty::{Difficulty, DifficultyTable, Modifiers};

/// What happens right after [`crate::player::PlayerVitals::apply_damage`] marks the player dead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathOutcome {
    /// Put the player back at the nearest chapter info (`crate::play::PlaySession::respawn`).
    Respawn,
    /// No lives are left: the level stops responding to death until
    /// [`SinglePlayerCampaign::continue_after_game_over`] is called.
    GameOver,
}

/// The boolean/count `sgp_*` toggles of [`GameRules`], grouped into one small `Copy` value so
/// [`GameRules::new`] takes a handful of arguments, not eight. Each field's own doc comment on
/// [`GameRules`] gives its member name and provenance; [`Self::SINGLE_PLAYER`] is the exact
/// default of a freshly constructed `CSamProjectParams` (`docs/re/helper-classes-params.md` §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameRuleToggles {
    /// `sgp_bEnableSprinting`.
    pub sprint_enabled: bool,
    /// `sgp_bEnableRocketJumping`.
    pub rocket_jumping_enabled: bool,
    /// `sgp_bUseComboWeapons`.
    pub use_combo_weapons: bool,
    /// `sgp_bFriendlyFire`.
    pub friendly_fire: bool,
    /// `sgp_bInfiniteAmmo`.
    pub infinite_ammo: bool,
    /// `sgp_bUseLives`.
    pub use_lives: bool,
    /// `sgp_ctMaxLives`. [`GameRules::new`] raises 0 to 1 (module docs: a game that can never
    /// respawn once is not a reading of any boot type).
    pub max_lives: u32,
}

impl GameRuleToggles {
    /// The exact single-player defaults (module docs): every toggle off except `use_lives`, 3
    /// lives.
    pub const SINGLE_PLAYER: Self = Self {
        sprint_enabled: false,
        rocket_jumping_enabled: false,
        use_combo_weapons: false,
        friendly_fire: false,
        infinite_ammo: false,
        use_lives: true,
        max_lives: 3,
    };
}

impl Default for GameRuleToggles {
    fn default() -> Self {
        Self::SINGLE_PLAYER
    }
}

/// The session options every mode shares: the original's `sgp_*` fields of `CSamProjectParams`
/// this slice reads (module docs). Built only by [`Self::new`]/[`Self::single_player_default`], so
/// `max_lives` is never 0 (a 0-life game could never respawn once, which no reading supports).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameRules {
    difficulty: Difficulty,
    modifiers: Modifiers,
    /// `docs/re/console-config.md`'s screen calls it "enable sprinting"; `crate::play::PlaySession`
    /// gates [`crate::play::PlayInput::sprint`] on this before it ever reaches the walker (T09-007
    /// left sprint always enabled for lack of a rules layer; this is that layer).
    toggles: GameRuleToggles,
}

impl GameRules {
    /// Build from `toggles`, computing `modifiers` from `table` and `difficulty`. `toggles.max_lives`
    /// of 0 is raised to 1 (module docs).
    #[must_use]
    pub fn new(difficulty: Difficulty, table: &DifficultyTable, toggles: GameRuleToggles) -> Self {
        Self {
            difficulty,
            modifiers: *table.get(difficulty),
            toggles: GameRuleToggles {
                max_lives: toggles.max_lives.max(1),
                ..toggles
            },
        }
    }

    /// The exact single-player defaults of a freshly constructed `CSamProjectParams`
    /// ([`GameRuleToggles::SINGLE_PLAYER`]), on [`DifficultyTable::PC`].
    #[must_use]
    pub fn single_player_default(difficulty: Difficulty) -> Self {
        Self::new(
            difficulty,
            &DifficultyTable::PC,
            GameRuleToggles::SINGLE_PLAYER,
        )
    }

    /// The difficulty level.
    #[must_use]
    pub const fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    /// The difficulty's own modifiers, already resolved against the table [`Self::new`] was built
    /// with.
    #[must_use]
    pub const fn modifiers(&self) -> &Modifiers {
        &self.modifiers
    }

    /// Change the difficulty, re-resolving the modifiers against `table`.
    pub fn set_difficulty(&mut self, difficulty: Difficulty, table: &DifficultyTable) {
        self.difficulty = difficulty;
        self.modifiers = *table.get(difficulty);
    }

    /// Every toggle, as one value.
    #[must_use]
    pub const fn toggles(&self) -> &GameRuleToggles {
        &self.toggles
    }

    /// Replace every toggle at once (`max_lives` of 0 is raised to 1, as in [`Self::new`]).
    pub fn set_toggles(&mut self, toggles: GameRuleToggles) {
        self.toggles = GameRuleToggles {
            max_lives: toggles.max_lives.max(1),
            ..toggles
        };
    }

    /// `sgp_bEnableSprinting`.
    #[must_use]
    pub const fn sprint_enabled(&self) -> bool {
        self.toggles.sprint_enabled
    }

    /// Set `sgp_bEnableSprinting`.
    pub fn set_sprint_enabled(&mut self, enabled: bool) {
        self.toggles.sprint_enabled = enabled;
    }

    /// `sgp_bEnableRocketJumping`.
    #[must_use]
    pub const fn rocket_jumping_enabled(&self) -> bool {
        self.toggles.rocket_jumping_enabled
    }

    /// Set `sgp_bEnableRocketJumping`.
    pub fn set_rocket_jumping_enabled(&mut self, enabled: bool) {
        self.toggles.rocket_jumping_enabled = enabled;
    }

    /// `sgp_bUseComboWeapons`.
    #[must_use]
    pub const fn use_combo_weapons(&self) -> bool {
        self.toggles.use_combo_weapons
    }

    /// Set `sgp_bUseComboWeapons`.
    pub fn set_use_combo_weapons(&mut self, enabled: bool) {
        self.toggles.use_combo_weapons = enabled;
    }

    /// `sgp_bFriendlyFire`.
    #[must_use]
    pub const fn friendly_fire(&self) -> bool {
        self.toggles.friendly_fire
    }

    /// Set `sgp_bFriendlyFire`.
    pub fn set_friendly_fire(&mut self, enabled: bool) {
        self.toggles.friendly_fire = enabled;
    }

    /// `sgp_bInfiniteAmmo`.
    #[must_use]
    pub const fn infinite_ammo(&self) -> bool {
        self.toggles.infinite_ammo
    }

    /// Set `sgp_bInfiniteAmmo`.
    pub fn set_infinite_ammo(&mut self, enabled: bool) {
        self.toggles.infinite_ammo = enabled;
    }

    /// `sgp_bUseLives`.
    #[must_use]
    pub const fn use_lives(&self) -> bool {
        self.toggles.use_lives
    }

    /// `sgp_ctMaxLives`.
    #[must_use]
    pub const fn max_lives(&self) -> u32 {
        self.toggles.max_lives
    }
}

impl Default for GameRules {
    /// [`Self::single_player_default`] on [`Difficulty::default`] (Normal).
    fn default() -> Self {
        Self::single_player_default(Difficulty::default())
    }
}

/// What a mode needs to answer to drive a [`crate::play::PlaySession`]: the rules it is playing
/// under, and what a fatal hit on the player does next. A later survival or deathmatch mode
/// implements this instead of [`SinglePlayerCampaign`] (module docs: nothing else here is specific
/// to single player).
pub trait GameMode {
    /// The rules this mode is playing under.
    fn rules(&self) -> &GameRules;

    /// The player's vitals were just marked dead (`docs/re/chapter-restore-players.md` §2.2,
    /// module docs). Mutates any per-mode state (a spent life) and says what the session does
    /// next.
    fn on_player_death(&mut self) -> DeathOutcome;

    /// Lives left to show on a HUD, or `None` while [`GameRules::use_lives`] is off (unlimited).
    fn lives_left(&self) -> Option<u32>;

    /// Whether the mode is in its game-over state (module docs: no further death is a respawn
    /// until the mode is told to continue).
    fn is_game_over(&self) -> bool;
}

/// The single-player campaign mode (roadmap T09-002): [`GameRules`] plus the one piece of state
/// the original's boot-type table needs that is not a rule — the lives actually left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SinglePlayerCampaign {
    rules: GameRules,
    lives_left: u32,
    game_over: bool,
}

impl SinglePlayerCampaign {
    /// A fresh campaign under `rules`, with a full set of lives and no game over.
    #[must_use]
    pub const fn new(rules: GameRules) -> Self {
        let lives_left = rules.max_lives();
        Self {
            rules,
            lives_left,
            game_over: false,
        }
    }

    /// The rules, mutably (change difficulty or a toggle mid-session).
    pub fn rules_mut(&mut self) -> &mut GameRules {
        &mut self.rules
    }

    /// Boot type 4, `CBT_GAME_OVER_MENU_CONTINUE_PLAYING` (`docs/re/chapter-restore-players.md`
    /// §2.2, column B cell 4): lives reset to [`GameRules::max_lives`], game over cleared. Calling
    /// it without a game over in progress is harmless (lives are simply topped back up).
    pub fn continue_after_game_over(&mut self) {
        self.lives_left = self.rules.max_lives();
        self.game_over = false;
    }
}

impl Default for SinglePlayerCampaign {
    /// [`Self::new`] on [`GameRules::default`].
    fn default() -> Self {
        Self::new(GameRules::default())
    }
}

impl GameMode for SinglePlayerCampaign {
    fn rules(&self) -> &GameRules {
        &self.rules
    }

    fn on_player_death(&mut self) -> DeathOutcome {
        if !self.rules.use_lives() {
            return DeathOutcome::Respawn;
        }
        if self.game_over {
            // Already over; a caller that keeps calling this without `continue_after_game_over`
            // gets the same answer every time, never a panic on an empty life count.
            return DeathOutcome::GameOver;
        }
        self.lives_left = self.lives_left.saturating_sub(1);
        if self.lives_left == 0 {
            self.game_over = true;
            DeathOutcome::GameOver
        } else {
            DeathOutcome::Respawn
        }
    }

    fn lives_left(&self) -> Option<u32> {
        self.rules.use_lives().then_some(self.lives_left)
    }

    fn is_game_over(&self) -> bool {
        self.game_over
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
