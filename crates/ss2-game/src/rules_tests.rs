//! Unit tests of `crate::rules` (T09-002).

use super::*;
use crate::difficulty::DifficultyTable;

#[test]
fn single_player_defaults_match_the_spec_s_csamprojectparams() {
    let r = GameRules::default();
    assert_eq!(r.difficulty(), Difficulty::Normal);
    assert!(!r.sprint_enabled());
    assert!(!r.rocket_jumping_enabled());
    assert!(!r.use_combo_weapons());
    assert!(!r.friendly_fire());
    assert!(!r.infinite_ammo());
    assert!(r.use_lives());
    assert_eq!(r.max_lives(), 3);
}

#[test]
fn a_zero_max_lives_is_raised_to_one() {
    let r = GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            max_lives: 0,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    );
    assert_eq!(r.max_lives(), 1);
}

#[test]
fn sprint_toggle_round_trips() {
    let mut r = GameRules::default();
    assert!(!r.sprint_enabled());
    r.set_sprint_enabled(true);
    assert!(r.sprint_enabled());
    r.set_sprint_enabled(false);
    assert!(!r.sprint_enabled());
}

#[test]
fn set_difficulty_changes_the_modifiers_too() {
    let mut r = GameRules::default();
    assert_eq!(*r.modifiers(), *DifficultyTable::PC.get(Difficulty::Normal));
    r.set_difficulty(Difficulty::Serious, &DifficultyTable::PC);
    assert_eq!(r.difficulty(), Difficulty::Serious);
    assert_eq!(
        *r.modifiers(),
        *DifficultyTable::PC.get(Difficulty::Serious)
    );
}

#[test]
fn a_fresh_single_player_campaign_has_max_lives_and_is_not_over() {
    let mode = SinglePlayerCampaign::default();
    assert_eq!(mode.lives_left(), Some(3));
    assert!(!mode.is_game_over());
}

#[test]
fn death_spends_one_life_and_respawns_until_the_last_one_ends_the_game() {
    let mut mode = SinglePlayerCampaign::default();
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(2));
    assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(1));
    assert_eq!(mode.on_player_death(), DeathOutcome::GameOver);
    assert_eq!(mode.lives_left(), Some(0));
    assert!(mode.is_game_over());
}

#[test]
fn a_further_death_after_game_over_stays_game_over_and_never_panics() {
    let mut mode = SinglePlayerCampaign::new(GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            max_lives: 1,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    ));
    assert_eq!(mode.on_player_death(), DeathOutcome::GameOver);
    assert_eq!(mode.on_player_death(), DeathOutcome::GameOver);
    assert_eq!(mode.lives_left(), Some(0));
}

#[test]
fn continue_after_game_over_resets_lives_to_the_cap_boot_type_4() {
    let mut mode = SinglePlayerCampaign::new(GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            max_lives: 2,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    ));
    mode.on_player_death();
    assert_eq!(mode.on_player_death(), DeathOutcome::GameOver);
    mode.continue_after_game_over();
    assert!(!mode.is_game_over());
    assert_eq!(mode.lives_left(), Some(2));
}

#[test]
fn with_lives_off_death_is_always_a_respawn() {
    let mut mode = SinglePlayerCampaign::new(GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            use_lives: false,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    ));
    assert_eq!(mode.lives_left(), None);
    for _ in 0..10 {
        assert_eq!(mode.on_player_death(), DeathOutcome::Respawn);
    }
    assert!(!mode.is_game_over());
}

#[test]
fn death_handling_is_deterministic() {
    let run = || {
        let mut mode = SinglePlayerCampaign::default();
        let mut trace = Vec::new();
        for _ in 0..4 {
            trace.push((
                mode.on_player_death(),
                mode.lives_left(),
                mode.is_game_over(),
            ));
        }
        trace
    };
    assert_eq!(run(), run());
}
