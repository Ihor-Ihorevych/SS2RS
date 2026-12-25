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
//! [`SinglePlayerCampaign::continue_after_game_over`] is boot type 4's reset, which only a co-op
//! team gets here (**stand-in**): nothing in the original asks for that boot type, and its "Continue
//! playing" is [`SinglePlayerCampaign::continue_without_lives`]. The game over is a
//! death with **no life left** (T09-571): `ExecuteRespawn` refuses a dead player with fewer than
//! one life, and the death screen then reads "Game over" instead of "Press fire to respawn", so
//! three lives are three respawns and the fourth death ends the game (the original's game-over
//! menu is a UI state, `docs/re/menu-classes-session.md`).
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
    /// `sgp_iEnemyMultiplier` (T09-053): the session's enemy multiplier; below 1 means "not set"
    /// (default -1), read as 1.
    pub enemy_multiplier: i32,
    /// `sgp_iEnemyMultiplierPerPlayer` (T09-053): per cent of one more enemy per player in a co-op
    /// game (default -1, "not set", read as 0).
    pub enemy_multiplier_per_player: i32,
    /// `sgp_iEnemyMaxMultiplier` (T09-053): the "enemy max multiplier" slider, per cent (default
    /// 100): scales how many enemies a level may have at once under a multiplier (T09-788,
    /// [`crate::chapter_maxes`]).
    pub enemy_max_multiplier: i32,
    /// `sgp_iExtraEnemyStrength` (T09-055): per cent of extra toughness of every enemy (default 0).
    pub extra_enemy_strength: i32,
    /// `sgp_iEnemyStrengthPerPlayer` (T09-055): per cent of extra toughness per extra player in a
    /// co-op game (default 50).
    pub enemy_strength_per_player: i32,
    /// `sgp_bRespawnInPlaceInCoop` (T10-151): in a co-op game a player comes back where he died.
    pub respawn_in_place: bool,
    /// `sgp_bWeaponStaysInCoop` (T10-151): in a co-op game every player can take a weapon once.
    pub weapons_stay: bool,
    /// `sgp_bAmmoStaysInCoop` (T10-151), the same for ammunition.
    pub ammo_stays: bool,
    /// `sgp_bHealthAndArmorStayInCoop` (T10-151), the same for health and armour.
    pub health_armor_stay: bool,
    /// `sgp_bDisableSeriousBombs` (T10-151): in a co-op game nobody gets a Serious Bomb.
    pub disable_serious_bombs: bool,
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
        enemy_multiplier: -1,
        enemy_multiplier_per_player: -1,
        enemy_max_multiplier: 100,
        extra_enemy_strength: 0,
        enemy_strength_per_player: 50,
        respawn_in_place: true,
        weapons_stay: true,
        ammo_stays: true,
        health_armor_stay: true,
        disable_serious_bombs: false,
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
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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

    /// The rules only a co-op game has (T10-151).
    #[must_use]
    pub fn coop(&self) -> crate::coop_rules::CoopRules {
        let t = &self.toggles;
        crate::coop_rules::CoopRules {
            friendly_fire: t.friendly_fire,
            respawn_in_place: t.respawn_in_place,
            enemy_strength_per_player: u32::try_from(t.enemy_strength_per_player).unwrap_or(0),
            weapons_stay: t.weapons_stay,
            ammo_stays: t.ammo_stays,
            health_armor_stay: t.health_armor_stay,
            disable_serious_bombs: t.disable_serious_bombs,
        }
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

    /// `GetEnemyMultiplier()` for a game with `players` seated (T09-053): how many times over a
    /// spawner makes its enemies. See [`crate::coop_rules::enemy_multiplier`]; 1 with the defaults.
    #[must_use]
    pub fn enemy_multiplier(&self, players: u8) -> i32 {
        crate::coop_rules::enemy_multiplier(
            self.toggles.enemy_multiplier,
            self.toggles.enemy_multiplier_per_player,
            players,
        )
    }

    /// The enemy-strength settings for `players` seated (T09-055), as [`crate::damage`] reads them
    /// on every hit.
    #[must_use]
    pub fn coop_enemy_strength(&self, players: u8) -> crate::damage::CoopEnemyStrength {
        crate::damage::CoopEnemyStrength {
            players: u32::from(players.max(1)),
            extra_enemy_strength: self.toggles.extra_enemy_strength,
            enemy_strength_per_player: self.toggles.enemy_strength_per_player,
        }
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

/// `ggp_slExtraLifeScore` (T09-050, `docs/re/helper-classes-params.md`'s global game params
/// table: "score for an extra life", 10,000; `docs/re/item-classes-vitals.md` section 4): a
/// single-player extra life every this many points of [`SinglePlayerCampaign::score`].
pub const EXTRA_LIFE_SCORE: i64 = 10_000;

/// The single-player campaign mode (roadmap T09-002): [`GameRules`] plus the two pieces of state
/// the original's boot-type table needs that are not rules — the lives actually left (T09-002)
/// and the running score (T09-050, `CGameStats.gs_slScore`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SinglePlayerCampaign {
    rules: GameRules,
    lives_left: u32,
    game_over: bool,
    score: i64,
    /// Lives added since [`Self::take_lives_added`] last asked (for the HUD's message; not saved).
    #[serde(skip)]
    lives_added: u32,
    /// Whether the last life added came from the score's threshold (the HUD pulses the score then; not saved).
    #[serde(skip)]
    last_life_by_score: bool,
    /// Lives added since [`Self::take_shared_lives`] last asked: in co-op every added life is
    /// given to every seat, and the session hands these on (T08-023b; not saved).
    #[serde(skip)]
    shared_lives: u32,
    /// The statistics stand still since this playing time, in seconds
    /// ([`Self::continue_without_lives`]).
    frozen: Option<f32>,
}

impl SinglePlayerCampaign {
    /// A fresh campaign under `rules`, with a full set of lives, no game over and a score of 0.
    #[must_use]
    pub const fn new(rules: GameRules) -> Self {
        let lives_left = rules.max_lives();
        Self {
            rules,
            lives_left,
            game_over: false,
            score: 0,
            lives_added: 0,
            last_life_by_score: false,
            shared_lives: 0,
            frozen: None,
        }
    }

    /// The rules, mutably (change difficulty or a toggle mid-session).
    pub fn rules_mut(&mut self) -> &mut GameRules {
        &mut self.rules
    }

    /// Boot type 4, `CBT_GAME_OVER_MENU_CONTINUE_PLAYING` (`docs/re/chapter-restore-players.md`
    /// §2.2, column B cell 4): lives reset to [`GameRules::max_lives`], game over cleared. Calling
    /// it without a game over in progress is harmless (lives are simply topped back up). The
    /// score is **not** touched (column B cell 4 is "nothing is set" for every one of lives,
    /// score and secrets — only cell 3, a level restart, zeroes score and secrets).
    pub fn continue_after_game_over(&mut self) {
        self.lives_left = self.rules.max_lives();
        self.game_over = false;
    }

    /// "Continue playing" of a single player out of lives (T09-802, `chapter-restore-players.md`
    /// section 5a): he goes on with none and comes back from every death, but from `playing_time`
    /// on the statistics are frozen: no score, no extra life, no playing time. Without a game over
    /// it does nothing.
    pub fn continue_without_lives(&mut self, playing_time: f32) {
        if self.game_over {
            self.game_over = false;
            self.frozen.get_or_insert(playing_time);
        }
    }

    /// The playing time the statistics stopped at, while they are frozen
    /// ([`Self::continue_without_lives`]).
    #[must_use]
    pub const fn frozen_at(&self) -> Option<f32> {
        self.frozen
    }

    /// Frozen statistics count again from now on (T08-113). The playing time takes in what passed meanwhile.
    pub fn count_again(&mut self) {
        self.frozen = None;
    }

    /// A chapter's saved statistics took the place of frozen ones: they stay frozen
    /// (`chapter-restore-players.md` section 5a), at `playing_time`.
    pub fn move_frozen(&mut self, playing_time: f32) {
        if let Some(frozen) = &mut self.frozen {
            *frozen = playing_time;
        }
    }

    /// The lives left and whether none are (T08-055: a team keeps each seat's own, swapped in
    /// as the seat takes its turn).
    #[must_use]
    pub const fn lives_state(&self) -> (u32, bool) {
        (self.lives_left, self.game_over)
    }

    /// Put a seat's lives back ([`Self::lives_state`]).
    pub fn set_lives_state(&mut self, lives_left: u32, game_over: bool) {
        self.lives_left = lives_left;
        self.game_over = game_over;
    }

    /// The running score so far (`CGameStats.gs_slScore`, T09-050); `0` for a fresh campaign.
    #[must_use]
    pub const fn score(&self) -> i64 {
        self.score
    }

    /// Put the running score back to `score` (T09-241: "Restart Chapter" takes the chapter's saved one).
    pub fn set_score(&mut self, score: i64) {
        self.score = score;
    }

    /// Add `delta` to the running score (a kill's own [`crate::kill_score`] or a pickup's
    /// [`crate::items::PickedUp::score`], both non-negative in every call site today) and grant
    /// one extra life for every multiple of [`EXTRA_LIFE_SCORE`] just crossed
    /// (`item-classes-vitals.md` section 4) — returns how many were granted (0 most of the
    /// time), for a caller that wants to log or announce it. A `delta` that somehow took the
    /// score back down past a threshold never *takes back* a life (`.max(0)` on the crossing
    /// count): the rule only ever grants.
    pub fn add_score(&mut self, delta: i64) -> u32 {
        if self.frozen.is_some() {
            return 0;
        }
        let before = self.score.max(0) / EXTRA_LIFE_SCORE;
        self.score = self.score.saturating_add(delta);
        let after = self.score.max(0) / EXTRA_LIFE_SCORE;
        let granted = u32::try_from((after - before).max(0)).unwrap_or(u32::MAX);
        self.lives_left = self.lives_left.saturating_add(granted);
        self.lives_added = self.lives_added.saturating_add(granted);
        self.shared_lives = self.shared_lives.saturating_add(granted);
        if granted > 0 {
            self.last_life_by_score = true;
        }
        granted
    }

    /// Grant `n` extra lives directly, with no score attached (the extra-life pickup item itself,
    /// `item-classes-vitals.md` section 4's `ItemEffect::Life` — distinct from the
    /// score-threshold rule [`Self::add_score`] also grants; a pickup's own fixed score still
    /// goes through `add_score` separately, so the two can both fire on the same pickup).
    pub fn grant_life(&mut self, n: u32) {
        if self.frozen.is_some() {
            return;
        }
        self.lives_left += n;
        self.lives_added += n;
        self.shared_lives += n;
        self.last_life_by_score = false;
    }

    /// Whether the last life added came from the score rather than a pickup.
    #[must_use]
    pub const fn last_life_by_score(&self) -> bool {
        self.last_life_by_score
    }

    /// The lives added since this was last called, for a team to hand to the other seats
    /// (T08-023b: the original gives an extra life, by item or by score, to every player).
    pub fn take_shared_lives(&mut self) -> u32 {
        std::mem::take(&mut self.shared_lives)
    }

    /// How many lives were added, by score or directly, since this was last called (T10-099: the
    /// HUD says "EXTRA LIFE!"). Lives given back by a continue or taken by a death do not count.
    pub fn take_lives_added(&mut self) -> u32 {
        std::mem::take(&mut self.lives_added)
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
        // The original refuses a respawn only to a dead player with no life left, and a respawn
        // takes one: three lives are three respawns, the fourth death is the game over.
        // Frozen statistics let him come back with no life left; a life he has is still taken.
        if self.lives_left == 0 && self.frozen.is_some() {
            DeathOutcome::Respawn
        } else if self.lives_left == 0 {
            self.game_over = true;
            DeathOutcome::GameOver
        } else {
            self.lives_left -= 1;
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
